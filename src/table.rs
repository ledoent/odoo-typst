//! Table column widths and cell placement.
//!
//! The width algorithm follows WebKit's `AutoTableLayout`, rounding included:
//! Odoo's layouts are tuned to it. The usual trick is `w-100` on the description
//! cell, which leaves every other column its minimum width.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spec {
    Auto,
    Fixed(f32),
    Percent(f32),
}

impl Spec {
    /// Combine two cells of one column: percentages beat lengths beat auto.
    pub fn merge(self, other: Spec) -> Spec {
        use Spec::*;
        match (self, other) {
            (Percent(a), Percent(b)) => Percent(a.max(b)),
            (Percent(a), _) | (_, Percent(a)) => Percent(a),
            (Fixed(a), Fixed(b)) => Fixed(a.max(b)),
            (Fixed(a), _) | (_, Fixed(a)) => Fixed(a),
            _ => Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Column {
    pub min: f32,
    pub max: f32,
    pub spec: Spec,
    /// Nothing but empty cells, or none at all: such a column gets no spare width.
    pub empty: bool,
}

impl Default for Column {
    fn default() -> Self {
        Column { min: 0.0, max: 0.0, spec: Spec::Auto, empty: true }
    }
}

/// A cell across several columns, for [`add_spans`].
#[derive(Debug, Clone, Copy)]
pub struct Span {
    pub col: usize,
    pub count: usize,
    pub min: f32,
    pub max: f32,
    pub spec: Spec,
}

/// The narrowest and the preferred width of all columns together.
pub fn preferred(cols: &[Column]) -> (f32, f32) {
    const HUGE: f32 = 1e6;
    let min: f32 = cols.iter().map(|c| c.min).sum();
    let mut max: f32 = cols.iter().map(|c| c.max).sum();
    let (mut from_percent, mut others, mut remaining) = (0f32, 0.0, 100f32);
    for c in cols {
        if let Spec::Percent(p) = c.spec {
            let p = p.min(remaining);
            from_percent = from_percent.max((c.max * 100.0 / p.max(1e-3)).min(HUGE));
            remaining -= p;
        } else {
            others += c.max;
        }
    }
    if remaining < 100.0 {
        let others = if others > 0.0 { (others * 100.0 / remaining.max(1e-3)).min(HUGE) } else { 0.0 };
        max = max.max(from_percent).max(others);
    }
    (min, max.max(min))
}

/// Share out a table's width between its columns.
pub fn distribute(cols: &[Column], total: f32) -> Vec<f32> {
    let mut width: Vec<f32> = cols.iter().map(|c| c.min).collect();
    let mut available = total - width.iter().sum::<f32>();
    let of = |kind: fn(Spec) -> bool| -> Vec<usize> {
        (0..cols.len()).filter(|&i| kind(cols[i].spec)).collect()
    };
    let auto: Vec<usize> = of(|s| s == Spec::Auto).into_iter().filter(|&i| !cols[i].empty).collect();
    let fixed = of(|s| matches!(s, Spec::Fixed(_)));
    let percent = of(|s| matches!(s, Spec::Percent(_)));
    let pct = |i: usize| if let Spec::Percent(p) = cols[i].spec { p } else { 0.0 };
    let total_pct: f32 = percent.iter().map(|&i| pct(i)).sum();

    if available > 0.0 {
        for &i in &percent {
            let w = width[i].max((pct(i) / 100.0 * total).trunc());
            available += width[i] - w;
            width[i] = w;
        }
        if total_pct > 100.0 {
            let mut excess = (total * (total_pct - 100.0) / 100.0).trunc();
            for &i in percent.iter().rev() {
                let cut = excess.min(width[i]);
                excess -= cut;
                let w = cols[i].min.max(width[i] - cut);
                available += width[i] - w;
                width[i] = w;
            }
        }
        if available > 0.0 {
            for &i in &fixed {
                if let Spec::Fixed(w) = cols[i].spec {
                    if w > width[i] {
                        available += width[i] - w;
                        width[i] = w;
                    }
                }
            }
        }
        if available > 0.0 && !auto.is_empty() {
            available += auto.iter().map(|&i| width[i]).sum::<f32>();
            let mut weight: f32 = auto.iter().map(|&i| cols[i].max).sum();
            for &i in &auto {
                let share = if weight > 0.0 { available * cols[i].max / weight } else { 0.0 };
                width[i] = width[i].max(share.trunc());
                available -= width[i];
                weight -= cols[i].max;
            }
        }
        if available > 0.0 {
            let mut weight: f32 = fixed.iter().map(|&i| cols[i].max).sum();
            for &i in &fixed {
                let share = if weight > 0.0 { (available * cols[i].max / weight).trunc() } else { 0.0 };
                width[i] += share;
                available -= share;
                weight -= cols[i].max;
            }
        }
        if available > 0.0 && total_pct < 100.0 {
            let mut weight = total_pct;
            for &i in &percent {
                let share = if weight > 0.0 { (available * pct(i) / weight).trunc() } else { 0.0 };
                width[i] += share;
                available -= share;
                weight -= pct(i);
            }
        }
        if available > 0.0 {
            let mut open: Vec<usize> =
                (0..cols.len()).filter(|&i| !(cols[i].empty && cols[i].spec == Spec::Auto)).collect();
            while let Some(i) = open.pop() {
                let share = (available / (open.len() + 1) as f32).trunc();
                width[i] += share;
                available -= share;
            }
        }
    }
    // Over budget: take it back from the auto columns first, then the fixed ones,
    // then the percentages, never below a column's minimum.
    for group in [&auto, &fixed, &percent] {
        let mut slack: f32 = group.iter().map(|&i| width[i] - cols[i].min).sum();
        for &i in group.iter().rev() {
            if available >= 0.0 || slack <= 0.0 {
                break;
            }
            let own = width[i] - cols[i].min;
            let cut = (available * own / slack).trunc();
            width[i] += cut;
            available -= cut;
            slack -= own;
        }
    }
    width
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    /// Indices into the source rows and their cells.
    pub source: (usize, usize),
    pub row: usize,
    pub col: usize,
    pub colspan: usize,
    pub rowspan: usize,
}

/// Put cells on a grid from their spans, given as `(colspan, rowspan)` per row. `ends` says
/// for each row before which one its group ends: no cell reaches further down.
/// Also says how many columns of the source each column of the grid stands for.
///
/// Columns no cell starts or ends at are joined, so the `colspan="99"` Odoo uses for
/// note lines adds one empty column at most.
pub fn place(rows: &[Vec<(usize, usize)>], ends: &[usize]) -> (Vec<Placed>, Vec<usize>) {
    let mut taken: HashMap<usize, usize> = HashMap::new(); // column -> first free row
    let mut placed = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let mut col = 0;
        for (c, &(colspan, rowspan)) in row.iter().enumerate() {
            let is_taken = |col| taken.get(&col).is_some_and(|&free| free > r);
            while is_taken(col) {
                col += 1;
            }
            let rowspan = rowspan.min(ends[r] - r);
            // Browsers draw a cell over one from a row above. Here it ends before that one.
            let next = col + colspan;
            let colspan = (col..next).find(|x| is_taken(*x)).unwrap_or(next) - col;
            placed.push(Placed { source: (r, c), row: r, col, colspan, rowspan });
            if rowspan > 1 {
                for x in col..col + colspan {
                    taken.insert(x, r + rowspan);
                }
            }
            col = next;
        }
    }
    let mut edges: Vec<usize> = placed.iter().flat_map(|p| [p.col, p.col + p.colspan]).collect();
    edges.sort_unstable();
    edges.dedup();
    let index = |col: usize| edges.partition_point(|&s| s < col);
    for p in &mut placed {
        let end = index(p.col + p.colspan);
        p.col = index(p.col);
        p.colspan = end - p.col;
    }
    (placed, edges.windows(2).map(|w| w[1] - w[0]).collect())
}

/// Widen columns so that cells across several of them fit, narrow ones first. Returns
/// the width the whole table would like for them.
pub fn add_spans(cols: &mut [Column], spans: &[Span], spacing: f32) -> f32 {
    let own: Vec<Column> = cols.to_vec();
    let mut wanted = 0f32;
    let is_pct = |s: Spec| matches!(s, Spec::Percent(_));
    for span in spans {
        let range = span.col..span.col + span.count;
        let gaps = spacing * (span.count - 1) as f32;
        let (mut cell_min, mut cell_max) = (span.min - gaps, span.max - gaps);
        let mut percent = 0f32;
        let mut fixed = 0f32;
        let (mut all_percent, mut all_fixed, mut some_auto) = (true, true, false);
        let (mut have_min, mut have_max) = (0f32, 0f32);
        let mut only_empty = true;
        for i in range.clone() {
            match own[i].spec {
                Spec::Percent(p) => {
                    percent += p;
                    all_fixed = false;
                }
                Spec::Fixed(w) => {
                    fixed += w;
                    all_percent = false;
                }
                Spec::Auto => {
                    some_auto = true;
                    all_fixed = false;
                    match cols[i].spec {
                        Spec::Percent(p) => percent += p,
                        _ => all_percent = false,
                    }
                }
            }
            only_empty &= cols[i].empty;
            have_min += cols[i].min;
            have_max += cols[i].max;
        }
        let share = match span.spec {
            Spec::Percent(p) if percent <= p && !all_percent => Some(p),
            _ => None,
        };
        if let Some(p) = share {
            wanted = wanted.max((have_max.max(cell_max) * 100.0 / p).trunc());
            let mut missing = p - percent;
            let mut weight: f32 =
                range.clone().filter(|&i| !is_pct(cols[i].spec)).map(|i| cols[i].max).sum();
            for i in range.clone() {
                if weight > 0.0 && !is_pct(cols[i].spec) {
                    let part = missing * cols[i].max / weight;
                    weight -= cols[i].max;
                    missing -= part;
                    cols[i].spec = if part > 0.0 { Spec::Percent(part) } else { Spec::Auto };
                }
            }
        }
        if cell_min > have_min {
            if all_fixed {
                for i in range.clone() {
                    let Spec::Fixed(w) = own[i].spec else { continue };
                    if fixed <= 0.0 {
                        break;
                    }
                    let min = cols[i].min.max((cell_min * w / fixed).trunc());
                    fixed -= w;
                    cell_min -= min;
                    cols[i].min = min;
                }
            } else {
                // First what a width was given for, then the rest by what it would like.
                let (mut left_max, mut left_min) = (have_max, have_min);
                let mut done = vec![false; span.count];
                for i in range.clone() {
                    if let (Spec::Fixed(w), true) = (own[i].spec, some_auto && fixed <= cell_min) {
                        let min = cols[i].min.max(w);
                        fixed -= w;
                        left_min -= cols[i].min;
                        left_max -= cols[i].max;
                        cell_min -= min;
                        cols[i].min = min;
                        done[i - span.col] = true;
                    }
                }
                for i in range.clone().filter(|i| !done[i - span.col]) {
                    if left_max < 0.0 || left_min >= cell_min {
                        break;
                    }
                    let part = if left_max > 0.0 { cell_min * cols[i].max / left_max } else { cell_min };
                    let min = cols[i].min.max(part.trunc()).min(cols[i].min + cell_min - left_min);
                    left_max -= cols[i].max;
                    left_min -= cols[i].min;
                    cell_min -= min;
                    cols[i].min = min;
                }
            }
        }
        if share.is_none() && cell_max > have_max {
            for i in range.clone() {
                if have_max < 0.0 {
                    break;
                }
                let part = if have_max > 0.0 { cell_max * cols[i].max / have_max } else { cell_max };
                let max = cols[i].max.max(part.trunc());
                have_max -= cols[i].max;
                cell_max -= max;
                cols[i].max = max;
            }
        }
        for col in &mut cols[range] {
            col.max = col.max.max(col.min);
            if only_empty {
                col.empty = false;
            }
        }
    }
    wanted
}

/// Column widths under `table-layout: fixed`: from the widths given in the first row,
/// whatever the cells hold. `spans` is how many source columns each one stands for.
pub fn distribute_fixed(specs: &[Spec], spans: &[usize], total: f32, spacing: f32) -> Vec<f32> {
    let mut width = vec![0f32; specs.len()];
    let (mut fixed, mut from_percent, mut percent) = (0f32, 0f32, 0f32);
    let mut open = Vec::new();
    for (i, spec) in specs.iter().enumerate() {
        match *spec {
            Spec::Fixed(w) => {
                width[i] = w;
                fixed += w;
            }
            Spec::Percent(p) => {
                width[i] = (total * p / 100.0).trunc();
                from_percent += width[i];
                percent += p;
            }
            Spec::Auto => open.push(i),
        }
    }
    let used = fixed + from_percent;
    if !open.is_empty() && used <= total {
        let mut parts: usize = open.iter().map(|&i| spans[i]).sum();
        let mut left = total - used - spacing * (parts - open.len()) as f32;
        for &i in &open {
            let share = (left * spans[i] as f32 / parts as f32).trunc();
            width[i] = share + spacing * (spans[i] - 1) as f32;
            left -= share;
            parts -= spans[i];
        }
        return width;
    }
    // Nothing takes the rest, or it is too much already: scale what was asked for.
    if used != total {
        if fixed > 0.0 && used < total {
            fixed = 0.0;
            for (w, _) in width.iter_mut().zip(specs).filter(|(_, s)| matches!(s, Spec::Fixed(_))) {
                *w = (*w * total / used).trunc();
                fixed += *w;
            }
        }
        for (w, spec) in width.iter_mut().zip(specs) {
            if let (Spec::Percent(p), true) = (spec, percent > 0.0) {
                *w = (p * (total - fixed).max(0.0) / percent).trunc();
            }
        }
    }
    let mut left = total - width.iter().sum::<f32>();
    let mut count = width.len();
    while left > 0.0 && count > 0 {
        let share = (left / count as f32).trunc();
        count -= 1;
        width[count] += share;
        left -= share;
    }
    width
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(min: f32, max: f32, spec: Spec) -> Column {
        Column { min, max, spec, empty: false }
    }

    #[test]
    fn a_full_width_column_leaves_the_others_their_minimum() {
        // The invoice line table, numbers from wkhtmltopdf's own output.
        let cols = [
            col(80.0, 112.0, Spec::Percent(100.0)),
            col(112.0, 112.0, Spec::Auto),
            col(86.0, 86.0, Spec::Auto),
            col(86.0, 86.0, Spec::Auto),
        ];
        assert_eq!(distribute(&cols, 874.0), [590.0, 112.0, 86.0, 86.0]);
    }

    #[test]
    fn extra_width_goes_by_preferred_width() {
        let cols = [col(10.0, 100.0, Spec::Auto), col(10.0, 300.0, Spec::Auto)];
        assert_eq!(distribute(&cols, 800.0), [200.0, 600.0]);
        assert_eq!(distribute(&cols, 200.0), [50.0, 150.0]);
    }

    #[test]
    fn fixed_columns_keep_their_width_while_others_can_grow() {
        let cols = [col(10.0, 10.0, Spec::Fixed(50.0)), col(10.0, 20.0, Spec::Auto)];
        assert_eq!(distribute(&cols, 200.0), [50.0, 150.0]);
    }

    #[test]
    fn what_is_too_much_is_taken_back_in_whole_pixels() {
        // 100, 90 and 90 are 80 too many. The last gives 80 * 70 / 150 = 37.3, so 37, and
        // the one before the 43 that are left.
        let cols = [
            col(100.0, 100.0, Spec::Percent(10.0)),
            col(10.0, 90.0, Spec::Percent(45.0)),
            col(20.0, 90.0, Spec::Percent(45.0)),
        ];
        assert_eq!(distribute(&cols, 200.0), [100.0, 47.0, 53.0]);
    }

    #[test]
    fn never_narrower_than_the_content() {
        let cols = [col(100.0, 100.0, Spec::Auto), col(100.0, 100.0, Spec::Percent(90.0))];
        assert_eq!(distribute(&cols, 150.0), [100.0, 100.0]);
    }

    #[test]
    fn preferred_width_with_percentages() {
        assert_eq!(preferred(&[col(10.0, 50.0, Spec::Auto), col(5.0, 20.0, Spec::Auto)]), (15.0, 70.0));
        assert_eq!(
            preferred(&[col(10.0, 50.0, Spec::Percent(50.0)), col(5.0, 20.0, Spec::Auto)]).1,
            100.0
        );
        assert!(preferred(&[col(10.0, 50.0, Spec::Percent(100.0)), col(5.0, 20.0, Spec::Auto)]).1 > 1e5);
    }

    /// `place`, with all rows in one group.
    fn placed(rows: &[Vec<(usize, usize)>]) -> (Vec<Placed>, Vec<usize>) {
        place(rows, &vec![rows.len(); rows.len()])
    }

    #[test]
    fn a_wide_colspan_in_any_row_does_not_invent_columns() {
        // First row spans; the April version counted columns from it and failed.
        let (cells, joined) = placed(&[vec![(3, 1)], vec![(1, 1), (1, 1), (1, 1)]]);
        assert_eq!((joined, cells[0].colspan), (vec![1, 1, 1], 3));
        let (cells, joined) = placed(&[vec![(1, 1), (1, 1)], vec![(99, 1)]]);
        assert_eq!((joined, cells[2].colspan), (vec![1, 1, 97], 3));
        let (cells, joined) = placed(&[vec![(2, 1)]]);
        assert_eq!((joined, cells[0].colspan), (vec![2], 1));
    }

    #[test]
    fn rowspans_push_later_cells_aside() {
        let (cells, joined) = placed(&[vec![(1, 2), (1, 1)], vec![(1, 1)]]);
        assert_eq!(joined.len(), 2);
        assert_eq!((cells[2].row, cells[2].col), (1, 1));
        // A rowspan past the end is cut off.
        assert_eq!(placed(&[vec![(1, 5)]]).0[0].rowspan, 1);
    }

    #[test]
    fn rowspans_end_with_their_group() {
        let rows = [vec![(1, 5), (1, 1)], vec![(1, 1), (1, 1)]];
        let (cells, joined) = place(&rows, &[1, 2]);
        assert_eq!((cells[0].rowspan, cells[2].col, joined.len()), (1, 0, 2));
    }

    #[test]
    fn cells_never_overlap() {
        // The second row's cell would run into the one that hangs down in the middle.
        let (cells, _) = placed(&[vec![(1, 1), (1, 2), (1, 1)], vec![(3, 1)]]);
        assert_eq!((cells[3].col, cells[3].colspan), (0, 1));
    }

    fn span(count: usize, min: f32, max: f32, spec: Spec) -> Span {
        Span { col: 0, count, min, max, spec }
    }

    #[test]
    fn spanning_cells_widen_their_columns() {
        // Measured with wkhtmltopdf: a bold heading over cells of 34, 129 and 34 px.
        let mut cols = [34.0, 129.0, 34.0].map(|w| col(w, w, Spec::Auto));
        add_spans(&mut cols, &[span(3, 78.0, 350.0, Spec::Auto)], 0.0);
        assert_eq!(cols.map(|c| c.max), [60.0, 229.0, 61.0]);
        assert_eq!(cols.map(|c| c.min), [34.0, 129.0, 34.0]);
    }

    #[test]
    fn a_percentage_across_columns_is_shared_by_what_they_like() {
        let mut cols = [col(57.0, 57.0, Spec::Auto), col(128.0, 128.0, Spec::Auto)];
        let wanted = add_spans(&mut cols, &[span(2, 30.0, 30.0, Spec::Percent(40.0))], 0.0);
        assert_eq!(wanted, 462.0);
        let Spec::Percent(first) = cols[0].spec else { panic!("{:?}", cols[0]) };
        assert!((first - 40.0 * 57.0 / 185.0).abs() < 0.01, "{first}");
    }

    #[test]
    fn a_column_without_cells_gets_no_spare_width() {
        let cols = [col(10.0, 100.0, Spec::Auto), Column::default()];
        assert_eq!(distribute(&cols, 300.0), [300.0, 0.0]);
        let cols = [col(10.0, 100.0, Spec::Percent(20.0)), Column::default()];
        assert_eq!(distribute(&cols, 300.0), [300.0, 0.0]);
    }

    #[test]
    fn fixed_layout_goes_by_the_first_row_only() {
        use Spec::*;
        let fixed = |specs: &[Spec]| distribute_fixed(specs, &vec![1; specs.len()], 700.0, 0.0);
        assert_eq!(fixed(&[Auto, Auto, Auto]), [233.0, 233.0, 234.0]);
        assert_eq!(fixed(&[Fixed(100.0), Percent(20.0), Auto, Auto]), [100.0, 140.0, 230.0, 230.0]);
        // Nothing left to take the rest: what was given grows in proportion.
        let given = |specs: &[Spec]| distribute_fixed(specs, &[1, 1], 699.0, 0.0);
        assert_eq!(given(&[Fixed(100.0), Fixed(200.0)]), [233.0, 466.0]);
        assert_eq!(given(&[Percent(10.0), Percent(20.0)]), [233.0, 466.0]);
        assert_eq!(distribute_fixed(&[Auto, Auto], &[2, 1], 700.0, 0.0), [466.0, 234.0]);
    }
}
