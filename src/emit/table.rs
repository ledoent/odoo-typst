//! Tables: column widths, borders, and the grid that is drawn.

use std::fmt::Write;
use std::rc::Rc;

use super::{edges, paint, Container, Emitter, HAIRLINE};
use crate::boxes::{BoxNode, Cell, Kind, Table};
use crate::style::{Border, Len, LineStyle, Style, VAlign};
use crate::table::{add_spans, distribute, distribute_fixed, place, Column, Placed, Span, Spec};

impl Emitter<'_> {
    pub(super) fn grid<'t>(&self, node: &BoxNode, table: &'t Table) -> Grid<'t> {
        let s = &node.style;
        let spans: Vec<Vec<(usize, usize)>> = table
            .rows
            .iter()
            .map(|r| r.cells.iter().map(|c| (c.colspan, c.rowspan)).collect())
            .collect();
        let (mut placed, mut joined) = place(&spans);
        let ncols = joined.len();
        // Where the cells are drawn, and not the order they come in.
        if s.rtl {
            joined.reverse();
            for p in &mut placed {
                p.col = ncols - p.col - p.colspan;
            }
        }
        let cells: Vec<(Placed, &Cell)> =
            placed.iter().map(|p| (*p, &table.rows[p.source.0].cells[p.source.1])).collect();
        let borders = if s.collapse { collapse_borders(s, table, &cells, ncols) } else { Vec::new() };
        let spacing = if s.collapse { (0.0, 0.0) } else { s.border_spacing };
        let mut grid = Grid {
            rows: table.rows.len(),
            cells,
            cols: vec![Column::default(); ncols],
            joined,
            borders,
            spacing,
            fixed: None,
            wanted: 0.0,
        };

        let mut source = 0;
        let mut order: Vec<_> = grid.cols.iter_mut().zip(&grid.joined).collect();
        if s.rtl {
            order.reverse();
        }
        for (col, joined) in order {
            match table.col_styles.get(source).and_then(|c| c.width) {
                Some(Len::Px(w)) if w > 0.0 => col.spec = Spec::Fixed(w),
                Some(Len::Pct(p)) if p > 0.0 => col.spec = Spec::Percent(p),
                _ => {}
            }
            source += joined;
        }
        let spec = |i: usize| {
            let cs = &grid.cells[i].1.node.style;
            let edges = grid.cell_edges(i, 0.0);
            let extra = edges[1] + edges[3];
            match cs.width {
                Some(Len::Px(w)) if w > 0.0 => {
                    Spec::Fixed(if cs.border_box { w.max(extra) } else { w + extra })
                }
                Some(Len::Pct(p)) if p > 0.0 => Spec::Percent(p),
                _ => Spec::Auto,
            }
        };
        if s.fixed_layout && s.width.is_some() {
            // Only `<col>` and the first row count, and `<col>` goes first. A width is
            // taken as it is, without the padding.
            let mut specs: Vec<Spec> = grid.cols.iter().map(|c| c.spec).collect();
            for (p, cell) in grid.cells.iter().filter(|c| c.0.row == 0) {
                let columns = specs.iter_mut().zip(&grid.joined).skip(p.col).take(p.colspan);
                for (spec, joined) in columns {
                    let part = *joined as f32 / cell.colspan as f32;
                    if *spec == Spec::Auto {
                        *spec = match cell.node.style.width {
                            Some(Len::Px(w)) if w > 0.0 => Spec::Fixed((w * part).trunc()),
                            Some(Len::Pct(p)) if p > 0.0 => Spec::Percent(p * part),
                            _ => Spec::Auto,
                        };
                    }
                }
            }
            grid.fixed = Some(specs);
            return grid;
        }

        let mut cols = grid.cols.clone();
        let mut spans = Vec::new();
        for (i, (p, cell)) in grid.cells.iter().enumerate() {
            let cs = &cell.node.style;
            let edges = grid.cell_edges(i, 0.0);
            let own = crate::emit::edges(cs, 0.0);
            // `intrinsic` counted the cell's own borders; collapsed ones differ.
            let fix = edges[1] + edges[3] - own[1] - own[3];
            let (min, max) = self.intrinsic(&cell.node);
            let (min, mut max) = (min + fix, max + fix);
            let own = match spec(i) {
                Spec::Auto if p.colspan == 1 => grid.cols[p.col].spec,
                own => own,
            };
            if let Spec::Fixed(w) = own {
                max = min.max(w); // however much it would like for its text
            }
            let filled = !matches!(&cell.node.kind, Kind::Flow(kids) if kids.is_empty())
                || cs.border.iter().any(|b| b.used() > 0.0)
                || cs.padding.iter().any(|p| *p != Len::ZERO);
            let col = &mut cols[p.col];
            col.empty &= !filled;
            col.min = col.min.max(if filled { 1.0 } else { 0.0 });
            col.max = col.max.max(1.0);
            if p.colspan == 1 {
                col.min = col.min.max(min);
                col.max = col.max.max(max);
                col.spec = col.spec.merge(own);
            } else {
                spans.push((
                    cell.colspan,
                    p.col,
                    p.row,
                    Span { col: p.col, count: p.colspan, min, max, spec: own },
                ));
            }
        }
        for col in &mut cols {
            col.max = col.max.max(col.min);
        }
        // What is left over in whole pixels goes by the order the columns come in.
        if s.rtl {
            cols.reverse();
            for (_, col, _, span) in &mut spans {
                *col = ncols - span.col - span.count;
                span.col = *col;
            }
        }
        // From narrow to wide, and among equals the last one first.
        spans.sort_by_key(|(n, col, row, _)| (*n, std::cmp::Reverse((*col, *row))));
        let spans: Vec<Span> = spans.into_iter().map(|(.., span)| span).collect();
        let wanted = add_spans(&mut cols, &spans, grid.spacing.0);
        if s.rtl {
            cols.reverse();
        }
        grid.wanted = wanted;
        grid.cols = cols;
        grid
    }

    pub(super) fn table(
        &mut self,
        node: &BoxNode,
        table: &Table,
        width: f32,
        height: Option<f32>,
    ) -> String {
        let s = node.style.clone();
        let mut out = String::new();
        for caption in &table.captions {
            out.extend(self.boxed(caption, 0.0, width, width, true));
            out.push('\n');
        }
        let grid = self.grid(node, table);
        if grid.cells.is_empty() {
            return out;
        }
        let total = width - grid.spacing_total();
        let turned = |list: &[f32]| list.iter().rev().copied().collect::<Vec<f32>>();
        let widths = match &grid.fixed {
            Some(specs) if s.rtl => {
                let specs: Vec<Spec> = specs.iter().rev().copied().collect();
                let joined: Vec<usize> = grid.joined.iter().rev().copied().collect();
                turned(&distribute_fixed(&specs, &joined, total, grid.spacing.0))
            }
            Some(specs) => distribute_fixed(specs, &grid.joined, total, grid.spacing.0),
            None if s.rtl => {
                let cols: Vec<Column> = grid.cols.iter().rev().copied().collect();
                turned(&distribute(&cols, total))
            }
            None => distribute(&grid.cols, total),
        };
        let mut cells: Vec<Vec<String>> = vec![Vec::new(); table.rows.len()];
        let mut measured = false;

        // What is left of a given height goes to the rows that ask for a share, or else
        // to those that ask for nothing.
        let row_height = |r: usize| {
            let cells = table.rows[r].cells.iter().filter(|c| c.rowspan == 1);
            table.rows[r].style.height.or_else(|| cells.filter_map(|c| c.node.style.height).next())
        };
        let gaps = grid.spacing.1 * (table.rows.len() + 1) as f32 + grid.rim(0) + grid.rim(2);
        let height = height.map(|h| h - gaps).filter(|h| *h > 0.0);
        let heights: Vec<Option<Len>> = (0..table.rows.len()).map(row_height).collect();
        let some_share = heights.iter().any(|h| matches!(h, Some(Len::Pct(_))));
        let shares: Vec<Option<f32>> = heights
            .iter()
            .map(|h| match h {
                Some(Len::Pct(p)) => Some(*p),
                None if !some_share => Some(1.0),
                _ => None,
            })
            .collect();
        let all_shares: f32 = shares.iter().flatten().sum();
        let shared = shares.iter().all(Option::is_some);
        let around = (self.container, self.parent_height);
        for (i, (p, cell)) in grid.cells.iter().enumerate() {
            let cs = cell.node.style.clone();
            let edges = grid.cell_edges(i, width);
            let gaps = grid.spacing.0 * (p.colspan - 1) as f32;
            let outer: f32 = widths[p.col..p.col + p.colspan].iter().sum::<f32>() + gaps;
            let inner = (outer - edges[1] - edges[3]).max(0.0);

            // Only known for sure if every row takes a share.
            let inside = height
                .filter(|_| shared && p.rowspan == 1 && all_shares > 0.0)
                .and_then(|h| Some(h * shares[p.row]? / all_shares - edges[0] - edges[2]));
            let pad = |i: usize| cs.padding[i].resolve(width);
            self.container = Container { height: inside, edge: [-pad(0), pad(1), pad(2), pad(3)] };
            self.parent_height = inside;
            let mut body = String::new();
            if let Kind::Flow(kids) = &cell.node.kind {
                let flowed = self.contents(kids, inner);
                body.push_str(&self.gap(flowed.top.value(), false));
                body.push_str(&flowed.code);
                body.push_str(&self.gap(flowed.bottom.value(), false));
            } else if let Some(code) = self.boxed(&cell.node, 0.0, inner, inner, true) {
                body.push_str(&code);
            }
            let (row, group) = (&table.rows[p.row].style, &table.rows[p.row].group);
            let height = cs.height.or(row.height).and_then(Len::fixed).unwrap_or(0.0);
            if height > 0.0 {
                let pad = if cs.border_box { edges[0] + edges[2] } else { 0.0 };
                let (w, h) = (self.pt(inner), self.pt((height - pad).max(0.0)));
                body = format!("minh({h}, block(width: {w}, {{ {body} }}))");
            }
            if cs.opacity == 0.0 || !cs.visible {
                body = format!("hide({{ {body} }})");
            }

            let mut args = format!("x: {}, y: {}", p.col, p.row);
            if p.colspan > 1 {
                let _ = write!(args, ", colspan: {}", p.colspan);
            }
            if p.rowspan > 1 {
                let _ = write!(args, ", rowspan: {}", p.rowspan);
            }
            let _ = write!(args, ", inset: {}", self.sides(edges));
            let background = [&cs, row, group].into_iter().find(|s| s.background.visible());
            if let Some(from) = background {
                let _ = write!(args, ", fill: {}", paint(from.background, from.opacity));
            }
            let borders = if s.collapse { &grid.borders[i] } else { &cs.border };
            if let Some(stroke) = self.stroke(borders, &cs, s.collapse) {
                let _ = write!(args, ", stroke: {stroke}");
            }
            match cs.valign {
                VAlign::Middle => args.push_str(", align: horizon + left"),
                VAlign::Bottom => args.push_str(", align: bottom + left"),
                _ => {}
            }
            // Rows move to the next page whole, unless one is higher than a page.
            if self.rough_height(&cell.node, outer) < self.page_height / 4.0 {
                args.push_str(", breakable: false");
            } else {
                let limit = self.pt(self.page_height - edges[0] - edges[2]);
                let _ = write!(args, ", breakable: tall({limit}, {}, {{\n{body}}})", self.pt(inner));
                measured = true;
            }
            cells[p.row].push(format!("grid.cell({args}, {{\n{body}}}),\n"));
        }

        (self.container, self.parent_height) = around;

        let columns: Vec<String> = widths.iter().map(|w| self.pt(*w)).collect();
        let stretch = height.filter(|_| all_shares > 0.0);
        if let Some(h) = stretch {
            let share = |s: &Option<f32>| s.map_or("auto".to_string(), |s| format!("{s}fr"));
            let rows: Vec<String> = shares.iter().map(share).collect();
            let h = self.pt(h + grid.spacing.1 * (table.rows.len() - 1) as f32);
            let _ = write!(out, "stretch({h}, ({},), rows => ", rows.join(", "));
        }
        let _ = write!(out, "grid(columns: ({},)", columns.join(", "));
        if stretch.is_some() {
            out.push_str(", rows: rows");
        }
        let (gx, gy) = grid.spacing;
        if gx > 0.0 || gy > 0.0 {
            // The spacing also goes around the outside.
            let _ = write!(out, ", column-gutter: {}, row-gutter: {}", self.pt(gx), self.pt(gy));
        }
        out.push_str(",\n");
        let repeat = if table.header_rows < table.rows.len() { table.header_rows } else { 0 };
        if repeat > 0 {
            let _ = writeln!(out, "grid.header({}),", cells[..repeat].concat().concat());
        }
        out.push_str(&cells[repeat..].concat().concat());
        out.push_str(if stretch.is_some() { "))\n" } else { ")\n" });
        if measured {
            out = format!("context {{\n{out}}}\n");
        }
        let rim = [0, 1, 2, 3].map(|side| grid.rim(side) + if side % 2 == 0 { gy } else { gx });
        if rim.iter().any(|r| *r > 0.0) {
            let [top, right, bottom, left] = rim.map(|r| self.pt(r));
            out = format!(
                "pad(top: {top}, right: {right}, bottom: {bottom}, left: {left}, {{\n{out}}})\n"
            );
        }
        out
    }

    pub(super) fn stroke(&self, borders: &[Border; 4], s: &Style, collapsed: bool) -> Option<String> {
        const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
        let mut sides = Vec::new();
        for (i, side) in SIDES.iter().enumerate() {
            let b = borders[i];
            let color = b.color.unwrap_or(s.color);
            let (color, thickness) = if b.used() > 0.0 {
                (color, self.pt(b.used()))
            } else if let Some((width, color)) = s.edge_lines[i] {
                (color, self.pt(width))
            } else if collapsed && b.style != LineStyle::None {
                (color, HAIRLINE.to_string())
            } else {
                continue;
            };
            if !color.visible() {
                continue;
            }
            let dash = match b.style {
                LineStyle::Dashed => ", dash: \"dashed\"",
                LineStyle::Dotted => ", dash: \"dotted\"",
                _ => "",
            };
            let color = paint(color, s.opacity);
            sides.push(format!("{side}: (paint: {color}, thickness: {thickness}{dash})"));
        }
        (!sides.is_empty()).then(|| format!("({},)", sides.join(", ")))
    }
}

pub(super) struct Grid<'t> {
    pub(super) rows: usize,
    pub(super) cells: Vec<(Placed, &'t Cell)>,
    pub(super) cols: Vec<Column>,
    /// How many columns of the source each column stands for.
    pub(super) joined: Vec<usize>,
    /// What the columns were given under `table-layout: fixed`.
    pub(super) fixed: Option<Vec<Spec>>,
    /// The width that would give cells across several columns their percentage.
    pub(super) wanted: f32,
    /// Collapsed borders per cell; empty in the separate model.
    pub(super) borders: Vec<[Border; 4]>,
    pub(super) spacing: (f32, f32),
}

impl Grid<'_> {
    pub(super) fn spacing_total(&self) -> f32 {
        self.spacing.0 * (self.joined.len() + 1) as f32 + self.rim(3) + self.rim(1)
    }

    /// What the table keeps of its outer border on one side; the cells have the rest.
    pub(super) fn rim(&self, side: usize) -> f32 {
        let outer = self.cells.iter().zip(&self.borders).filter(|((p, _), _)| match side {
            0 => p.row == 0,
            1 => p.col + p.colspan == self.joined.len(),
            2 => p.row + p.rowspan == self.rows,
            _ => p.col == 0,
        });
        let half = outer.map(|(_, b)| b[side].used()).fold(0.0, f32::max) / 2.0;
        if matches!(side, 0 | 3) {
            half.floor()
        } else {
            half.ceil()
        }
    }

    /// Padding and border of a cell. Neighbours share a collapsed border in whole
    /// pixels, and the odd one goes to the cell on the right or below.
    pub(super) fn cell_edges(&self, index: usize, avail: f32) -> [f32; 4] {
        let style = &self.cells[index].1.node.style;
        match self.borders.get(index) {
            Some(borders) => std::array::from_fn(|i| {
                let half = borders[i].used() / 2.0;
                let first = matches!(i, 0 | 3);
                style.padding[i].resolve(avail) + if first { half.ceil() } else { half.floor() }
            }),
            None => edges(style, avail),
        }
    }
}

/// Resolve `border-collapse: collapse`: the widest border on each edge wins, and
/// on a tie the more specific box does.
pub(super) fn collapse_borders(
    s: &Style,
    table: &Table,
    cells: &[(Placed, &Cell)],
    ncols: usize,
) -> Vec<[Border; 4]> {
    let nrows = table.rows.len();
    // Past the last cell there may be one empty column, from a colspan too wide.
    let last = cells.iter().map(|(p, _)| p.col + 1).max().unwrap_or(0);
    let mut owner = vec![vec![usize::MAX; ncols]; nrows];
    for (i, (p, _)) in cells.iter().enumerate() {
        for row in owner.iter_mut().skip(p.row).take(p.rowspan) {
            row[p.col..p.col + p.colspan].fill(i);
        }
    }
    let own = |i: usize, side: usize| -> Border {
        let (p, cell) = &cells[i];
        let last_row = p.row + p.rowspan - 1;
        let row = &table.rows[if side == 2 { last_row } else { p.row }];
        let group_edge = |r: usize, next: Option<usize>| {
            next.is_none_or(|n| !Rc::ptr_eq(&table.rows[r].group, &table.rows[n].group))
        };
        let (at_row, at_group, at_table) = match side {
            0 => {
                let above = p.row.checked_sub(1);
                (true, group_edge(p.row, above), p.row == 0)
            }
            2 => {
                let below = Some(last_row + 1).filter(|r| *r < nrows);
                (true, group_edge(last_row, below), last_row + 1 == nrows)
            }
            1 => [p.col + p.colspan >= last; 3].into(),
            _ => [p.col == 0; 3].into(),
        };
        let mut best = resolve(cell.node.style.border[side], &cell.node.style);
        let mut consider = |applies: bool, s: &Style| {
            let b = resolve(s.border[side], s);
            if applies && b.used() > best.used() {
                best = b;
            }
        };
        consider(at_row, &row.style);
        consider(at_group, &row.group);
        consider(at_table, s);
        best
    };
    let wider = |a: Border, b: Border| if b.used() > a.used() { b } else { a };
    (0..cells.len())
        .map(|i| {
            let p = &cells[i].0;
            std::array::from_fn(|side| {
                let neighbour = match side {
                    0 => p.row.checked_sub(1).map(|r| owner[r][p.col]),
                    1 => owner[p.row].get(p.col + p.colspan).copied(),
                    2 => owner.get(p.row + p.rowspan).map(|r| r[p.col]),
                    _ => p.col.checked_sub(1).map(|c| owner[p.row][c]),
                };
                match neighbour.filter(|n| *n != usize::MAX) {
                    // The upper or left cell wins a tie, so both sides agree.
                    Some(n) if side == 0 || side == 3 => wider(own(n, (side + 2) % 4), own(i, side)),
                    Some(n) => wider(own(i, side), own(n, (side + 2) % 4)),
                    None => own(i, side),
                }
            })
        })
        .collect()
}

/// Pin a border's colour, before it is drawn for another box.
pub(super) fn resolve(mut b: Border, s: &Style) -> Border {
    b.color = b.color.or(Some(s.color));
    b
}
