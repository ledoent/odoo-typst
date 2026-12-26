//! Width solving and Typst code generation.
//!
//! Every width is decided here, from the box tree and real text widths, the way
//! the old WebKit decides it. Typst gets boxes of known width and does what it is
//! good at: breaking lines, stacking them, splitting pages, writing the PDF.
//!
//! Text only ever reaches Typst as an escaped string literal in code mode, so
//! nothing in a report can be read as markup or run as code.

use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

use crate::breaks;
use crate::boxes::{BoxNode, Cell, ImageBox, Item, Kind, Table};
use crate::fonts::Faces;
use crate::style::{
    whole, Align, Border, Color, Display, Float, Items, Len, LineHeight, LineStyle, Pack, Position, Shadow,
    Style, VAlign,
};
use crate::table::{add_spans, distribute, distribute_fixed, place, preferred, Column, Placed, Span, Spec};

/// Helpers the generated code calls.
pub const PRELUDE: &str = r##"
// A paragraph may leave a single line on either page.
#set text(hyphenate: false, overhang: false, costs: (widow: 0%, orphan: 0%))
#set par(leading: 0pt, spacing: 0pt, first-line-indent: 0pt)
#set block(spacing: 0pt)
#set grid(inset: 0pt, stroke: none, align: top + left)
#let at(x, w, ..args) = pad(left: x, block(width: w, ..args))
// A box that moves to the next page rather than break, unless it is higher than a page:
// Typst would let the rest run off the paper.
#let whole(x, w, ..args) = layout(size => {
  let fits = measure(block(width: w, ..args)).height <= size.height
  pad(left: x, block(width: w, breakable: not fits, ..args))
})
// A box moved by a share of its own size.
#let shifted(w, x, y, body) = context {
  let h = measure(body).height
  move(dx: x.length + x.ratio * w, dy: y.length + y.ratio * h, body)
}
// A box with a soft shadow: a few faint ones on top of each other, `sizes` saying how far
// each sticks out. None for a box higher than a page.
#let shaded(limit, x, w, dx, dy, radius, sizes, color, body) = context {
  let h = measure(body).height
  // `place` counts from the top of the box it is in, so the two get a box of their own.
  if h <= limit {
    block({
      for e in sizes {
        place(top + left, dx: x + dx - e, dy: dy - e, rect(width: calc.max(0pt, w + 2 * e), height: calc.max(0pt, h + 2 * e), radius: calc.max(0pt, radius + e), fill: color))
      }
      body
    })
  } else { body }
}
#let tall(limit, w, body) = measure(block(width: w, body)).height > limit
#let strut(top, bottom) = box(width: 0pt, height: top + bottom, baseline: bottom)
// A box at least `h` high.
#let minh(h, body) = context {
  let need = measure(body).height
  if need < h { block(height: h, breakable: false, body) } else { body }
}
// Content in a box of fixed height, which it may run out of. Typst would lay it out
// in the height there is, and stack what does not fit on one spot.
#let over(w, body) = place(top + left, block(width: w, height: 100000pt, body))
// A box whose bottom edge is `y` below the top of the box it is in.
#let hang(x, y, body) = place(top + left, dx: x, dy: y - 100000pt, block(height: 100000pt, align(bottom, body)))
// A table that is to be `h` high: `rows` says which rows take what is left.
#let stretch(h, rows, make) = context {
  let plain = make(auto)
  if measure(plain).height >= h { plain } else { block(height: h, breakable: false, make(rows)) }
}
// An inline-block hung from the top of its line, or with its middle `up` above the
// baseline. Its margins may be negative, and then it takes less room than it covers.
#let hung(w, above, below, top: none, up: 0pt, body) = context {
  let h = calc.max(0pt, measure(block(width: w, body)).height + above + below)
  let shift = if top != none { h - top } else { h / 2 - up }
  box(width: w, height: h, baseline: (at: bottom, shift: shift), place(std.top + left, dy: above, block(width: w, height: 100000pt, body)))
}
// An inline-block with a height of its own. The line goes by its text, which is where
// it would be in a box as high as the text, `plain`, `below` being its distance there.
#let sized(w, below, plain, body) = context {
  let more = measure(body).height - measure(plain).height
  box(width: w, baseline: (at: bottom, shift: below + more), align(left, body))
}
// An inline-block alone on its line, `depth` being its last baseline's distance
// from the bottom: the line is never lower than the text around it would be.
#let alone(top, depth, below, body) = context {
  let above = measure(body).height - depth
  if above < top { v(top - above) }
  body
  if below > 0pt { v(below) }
}
// Floats, and the blocks after them: each block is narrow while it starts beside
// the floats and wide once past them. `items` holds (gap, narrow, wide).
#let beside(widths, left, right, items) = context {
  let height = calc.max(measure(left).height, measure(right).height)
  let (y, n) = (0pt, 0)
  while n < items.len() and y + items.at(n).at(0) < height {
    y += items.at(n).at(0) + measure(items.at(n).at(1)).height
    n += 1
  }
  grid(columns: widths, left, for (gap, narrow, _) in items.slice(0, n) { v(gap); narrow }, right)
  let height = calc.max(height, y)
  for (i, (gap, _, wide)) in items.slice(n).enumerate() {
    if i == 0 { v(calc.max(0pt, y + gap - height)) } else { v(gap) }
    wide
  }
}
"##;

/// wkhtmltopdf paints the borders of a collapsed table even when they are 0px wide,
/// and viewers show a line of no width as thin as they can. Odoo's plain tables get
/// their faint grid that way. This is one dot at 600 dpi.
const HAIRLINE: &str = "0.12pt";

/// What a box with a position needs to know about the box around it.
#[derive(Clone, Copy, Default)]
struct Container {
    /// The height inside it, if that is a given one.
    height: Option<f32>,
    /// How far the inside of its border is from where its content is placed: down, and
    /// outwards to the right, down from the bottom, and outwards to the left.
    edge: [f32; 4],
}

pub struct Emitter<'a> {
    faces: &'a Faces<'a>,
    /// Points per CSS pixel.
    scale: f32,
    /// Text styles in use, as Typst definitions, by the code that makes them.
    styles: HashMap<String, usize>,
    /// Boxes positioned against the page, in paint order.
    fixed: Vec<String>,
    /// The document being written, for page numbers.
    document: usize,
    /// How many digits to keep room for in a page number.
    page_digits: usize,
    /// The height of a page in CSS pixels.
    page_height: f32,
    /// The box around the current one.
    container: Container,
    /// The parent's, if it is known: what percentages are of.
    parent_height: Option<f32>,
    /// A list item's bullet or number, until its first line comes.
    marker: Option<String>,
    /// What the lines of the current paragraph leave out at the bottom.
    slack: f32,
    /// Leave out the height that the next box is given.
    natural: bool,
}

/// Collapsing vertical margins: the largest positive plus the smallest negative.
#[derive(Clone, Copy, Default)]
struct Margin {
    pos: f32,
    neg: f32,
}

impl Margin {
    fn add(&mut self, px: f32) {
        self.pos = self.pos.max(px);
        self.neg = self.neg.min(px);
    }
    fn join(&mut self, other: Margin) {
        self.add(other.pos);
        self.add(other.neg);
    }
    fn value(self) -> f32 {
        self.pos + self.neg
    }
}

struct Part {
    gap: f32,
    break_before: bool,
    /// Drawn without taking space, like an absolutely positioned box.
    overlay: bool,
    code: String,
}

/// Floats that are still open, and what flows beside them.
struct Band {
    left: (f32, String),
    right: (f32, String),
    items: Vec<(f32, String, String)>,
    gap: f32,
    break_before: bool,
}

/// Block formatting state: one stack of boxes with collapsing margins.
#[derive(Default)]
struct Stack {
    width: f32,
    parts: Vec<Part>,
    margin: Margin,
    /// The margin above the first box, kept apart because it may belong to the
    /// parent instead.
    first_margin: Option<Margin>,
    break_next: bool,
    band: Option<Band>,
}

struct Flowed {
    code: String,
    top: Margin,
    bottom: Margin,
    empty: bool,
    /// Page breaks asked for by the first and the last box inside.
    breaks: (bool, bool),
}

impl<'a> Emitter<'a> {
    pub fn new(faces: &'a Faces<'a>, scale: f32, page_digits: usize) -> Self {
        let (styles, fixed) = Default::default();
        Self { faces, scale, styles, fixed, document: 0, page_digits, page_height: 0.0, container: Container::default(), parent_height: None, marker: None, slack: 0.0, natural: false }
    }

    /// Code for a whole document laid out for pages of `width` by `height` pixels. If something in it
    /// sticks out and `shrink` allows, it is laid out that much wider and drawn smaller.
    pub fn document(
        &mut self,
        root: &BoxNode,
        (width, height): (f32, f32),
        index: usize,
        shrink: bool,
    ) -> String {
        let reach = self.reach(root, width, false).ceil();
        if shrink && reach > width + 1.0 {
            let scale = self.scale;
            // The old engine goes no further than twice the width of the paper, and
            // starts from 1.25 times that.
            let wider = reach.min(width * 1.6);
            self.scale = scale * width / wider;
            let page = (wider, height * wider / width);
            let code = self.document(root, page, index, false);
            self.scale = scale;
            return code;
        }
        self.document = index;
        self.page_height = height;
        self.fixed.clear();
        // The old engine drops the margin above the first box of a page.
        let flowed = self.contents(std::slice::from_ref(root), width);
        format!("{}{}", self.fixed.concat(), flowed.code)
    }

    /// The text style definitions the documents so far refer to.
    pub fn definitions(&self) -> String {
        let mut defs: Vec<_> = self.styles.iter().collect();
        defs.sort_by_key(|(_, n)| **n);
        defs.iter().fold(String::new(), |mut out, (code, n)| {
            let _ = writeln!(out, "#let s{n} = text.with({code})");
            out
        })
    }

    fn pt(&self, px: f32) -> String {
        // Three decimals are well below what a printer or a screen resolves.
        let v = (px * self.scale * 1000.0).round() / 1000.0;
        format!("{v}pt")
    }

    fn gap(&self, px: f32, weak: bool) -> String {
        if px == 0.0 {
            return String::new();
        }
        format!("v({}{})\n", self.pt(px), if weak { ", weak: true" } else { "" })
    }

    // ── Content widths ──────────────────────────────────────────────────────

    /// The narrowest and the preferred border-box width of a box.
    fn intrinsic(&self, node: &BoxNode) -> (f32, f32) {
        if let Some(known) = node.intrinsic.get() {
            return known;
        }
        let result = self.measure(node);
        node.intrinsic.set(Some(result));
        result
    }

    fn measure(&self, node: &BoxNode) -> (f32, f32) {
        let s = &node.style;
        let edges = edges(s, 0.0);
        let extra = edges[1] + edges[3];
        if let Kind::Image(image) = &node.kind {
            let (w, _) = self.image_size(image, s, f32::INFINITY);
            // One that follows the width around it does not keep that from shrinking.
            let follows = [s.width, s.max_width, s.min_width, s.height, s.max_height, s.min_height]
                .iter()
                .any(|len| matches!(len, Some(Len::Pct(_))));
            return (if follows { 0.0 } else { w + extra }, w + extra);
        }
        let (mut min, mut max) = match &node.kind {
            Kind::Inline(items) => self.measure_inline(items, s),
            Kind::Flow(kids) => self.measure_flow(kids),
            Kind::Flex(kids) => {
                let widths = kids.iter().map(|k| self.outer(k));
                if s.box_vertical {
                    widths.fold((0.0, 0.0), |a, b| (f32::max(a.0, b.0), f32::max(a.1, b.1)))
                } else {
                    widths.fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1))
                }
            }
            Kind::Table(table) => {
                let grid = self.grid(node, table);
                let (min, max) = match &grid.fixed {
                    Some(specs) => {
                        let given = |s: &Spec| if let Spec::Fixed(w) = s { *w } else { 0.0 };
                        let min = specs.iter().map(given).sum::<f32>();
                        // As wide as it can be if it is to fill what is around it.
                        (min, if matches!(s.width, Some(Len::Pct(_))) { 15000.0 } else { min })
                    }
                    None => preferred(&grid.cols),
                };
                (min + grid.spacing_total(), max.max(grid.wanted) + grid.spacing_total())
            }
            Kind::Image(_) => unreachable!("returned above"),
        };
        min += extra;
        max += extra;
        let border_box = |px: f32| if s.border_box { px.max(extra) } else { px + extra };
        let is_table = matches!(node.kind, Kind::Table(_));
        let is_cell = s.display == Display::Cell;
        if let Some(Len::Px(w)) = s.width.filter(|_| !is_cell) {
            let w = border_box(w);
            (min, max) = if is_table { (min, min.max(w)) } else { (w, w) };
        }
        if is_table {
            return (min, max.max(min)); // see `constrain`
        }
        if let Some(Len::Px(limit)) = s.max_width {
            let limit = border_box(limit);
            (min, max) = (min.min(limit), max.min(limit));
        }
        if let Some(Len::Px(limit)) = s.min_width {
            let limit = border_box(limit);
            (min, max) = (min.max(limit), max.max(limit));
        }
        (min, max.max(min))
    }

    /// Intrinsic widths with horizontal margins.
    fn outer(&self, node: &BoxNode) -> (f32, f32) {
        let (min, max) = self.intrinsic(node);
        let margin = |i: usize| node.style.margin[i].and_then(Len::fixed).unwrap_or(0.0);
        let extra = margin(1) + margin(3);
        (min + extra, max + extra)
    }

    fn measure_flow(&self, kids: &[BoxNode]) -> (f32, f32) {
        let (mut min, mut max, mut floats) = (0f32, 0f32, 0f32);
        for kid in kids {
            if matches!(kid.style.position, Position::Absolute | Position::Fixed) {
                continue;
            }
            let (kid_min, kid_max) = self.outer(kid);
            min = min.max(kid_min);
            if kid.style.float != Float::None {
                floats += kid_max;
                max = max.max(floats);
            } else {
                // Text sits beside a float, so the two add up.
                let beside = if matches!(kid.kind, Kind::Inline(_)) { floats } else { 0.0 };
                max = max.max(beside + kid_max);
                floats = 0.0;
            }
        }
        (min, max)
    }

    fn measure_inline(&self, items: &[Item], s: &Style) -> (f32, f32) {
        let (mut min, mut max) = (0f32, 0f32);
        let indent = s.text_indent.fixed().unwrap_or(0.0);
        // The current line, and the current stretch that cannot be broken.
        let (mut line, mut word) = (indent, indent);
        for item in items {
            match item {
                Item::Text { text, style, .. } => {
                    line += self.text_width(text, style);
                    if !style.white_space.wraps() {
                        word += self.text_width(text, style);
                        continue;
                    }
                    for (n, piece) in text.split(' ').enumerate() {
                        if n > 0 {
                            min = min.max(word);
                            word = 0.0;
                        }
                        for (n, part) in breaks::pieces(piece).enumerate() {
                            if n > 0 {
                                min = min.max(word);
                                word = 0.0;
                            }
                            word += self.text_width(part, style);
                        }
                    }
                }
                Item::Page { style, .. } => {
                    let w = self.text_width(&"0".repeat(self.page_digits), style);
                    line += w;
                    word += w;
                }
                Item::Space(px) => {
                    line += px;
                    word += px;
                }
                Item::Break => {
                    (min, max) = (min.max(word), max.max(line));
                    (line, word) = (0.0, 0.0);
                }
                Item::Strut => {}
                Item::Atomic(node) => {
                    let (kid_min, kid_max) = self.outer(node);
                    min = min.max(word).max(kid_min);
                    word = 0.0;
                    line += kid_max;
                }
            }
        }
        (min.max(word), max.max(line).max(word))
    }

    /// Text width in whole pixels, as the old WebKit has it.
    fn text_width(&self, text: &str, style: &Style) -> f32 {
        self.faces.measure(text, style).round()
    }

    /// Used border-box width, and left offset, of a box in normal flow.
    fn block_width(&self, node: &BoxNode, avail: f32) -> (f32, f32) {
        let s = &node.style;
        let margin = |i: usize| s.margin[i].map(|m| m.resolve(avail));
        let (left, right) = (margin(3), margin(1));
        let fixed_margins = left.unwrap_or(0.0) + right.unwrap_or(0.0);
        let auto = match node.kind {
            Kind::Table(_) => {
                let (min, max) = self.intrinsic(node);
                (avail - fixed_margins).max(min).min(max)
            }
            Kind::Image(_) => self.intrinsic(node).0,
            _ => avail - fixed_margins,
        };
        let width = self.constrain(node, avail, auto);
        let spare = (avail - width - fixed_margins).max(0.0);
        let offset = match (left, right) {
            (None, None) => (spare / 2.0).trunc(),
            (None, Some(_)) => spare,
            // One margin too many: the one at the end of the line gives way.
            (Some(_), Some(right)) if s.rtl => avail - width - right,
            (Some(left), _) => left,
        };
        (width, offset)
    }

    /// Apply `width`, `min-width` and `max-width` to an automatic width.
    fn constrain(&self, node: &BoxNode, avail: f32, auto: f32) -> f32 {
        let s = &node.style;
        if matches!(node.kind, Kind::Image(_)) {
            return auto;
        }
        let edges = edges(s, avail);
        let extra = edges[1] + edges[3];
        let border_box = |len: Len| {
            let px = len.resolve(avail);
            if s.border_box { px.max(extra) } else { px + extra }
        };
        let mut width = s.width.map_or(auto, border_box);
        if matches!(node.kind, Kind::Table(_)) {
            // The old engine ignores `max-width` and `min-width` on tables.
            return width.max(self.intrinsic(node).0);
        }
        if let Some(limit) = s.max_width {
            width = width.min(border_box(limit));
        }
        if let Some(limit) = s.min_width {
            width = width.max(border_box(limit));
        }
        width.max(0.0)
    }

    /// Shrink-to-fit: as wide as the content likes, within `room`. Percentages are
    /// of `avail`, the width of the box around it.
    fn fit(&self, node: &BoxNode, avail: f32, room: f32) -> f32 {
        let (min, max) = self.intrinsic(node);
        self.constrain(node, avail, max.min(min.max(room)))
    }

    /// About how high a box is, without finding out how its lines break.
    fn rough_height(&self, node: &BoxNode, width: f32) -> f32 {
        let s = &node.style;
        let edges = edges(s, width);
        let inner = (width - edges[1] - edges[3]).max(1.0);
        let content = match &node.kind {
            Kind::Inline(items) => {
                let (top, bottom) = self.faces.face(s).line_edges(s);
                let (mut lines, mut line, mut boxes) = (0.0, 0f32, 0.0);
                for item in items {
                    match item {
                        Item::Text { text, style, .. } => line += self.text_width(text, style),
                        Item::Break => {
                            lines += (line / inner).ceil().max(1.0);
                            line = 0.0;
                        }
                        Item::Atomic(node) => boxes += self.rough_height(node, inner),
                        Item::Space(_) | Item::Strut | Item::Page { .. } => {}
                    }
                }
                (lines + (line / inner).ceil().max(1.0)) * (top + bottom) + boxes
            }
            Kind::Flow(kids) => {
                let margins = |k: &BoxNode| {
                    [0, 2].map(|i| k.style.margin[i].and_then(Len::fixed).unwrap_or(0.0)).iter().sum::<f32>()
                };
                kids.iter().map(|k| self.rough_height(k, inner) + margins(k)).sum()
            }
            Kind::Flex(kids) => {
                let share = if s.box_vertical { inner } else { inner / kids.len().max(1) as f32 };
                let heights = kids.iter().map(|k| self.rough_height(k, share));
                if s.box_vertical { heights.sum() } else { heights.fold(0.0, f32::max) }
            }
            Kind::Table(table) => table
                .rows
                .iter()
                .map(|row| {
                    let columns: usize = row.cells.iter().map(|c| c.colspan).sum();
                    let share = |c: &Cell| inner * c.colspan as f32 / columns as f32;
                    row.cells.iter().map(|c| self.rough_height(&c.node, share(c))).fold(0.0, f32::max)
                })
                .sum(),
            Kind::Image(image) => self.image_size(image, s, inner).1,
        };
        content.max(s.height.and_then(Len::fixed).unwrap_or(0.0)) + edges[0] + edges[2]
    }

    /// How far a box and what is in it reach to the right, from the left edge of the
    /// box around it.
    fn reach(&self, node: &BoxNode, avail: f32, in_line: bool) -> f32 {
        let s = &node.style;
        if matches!(s.position, Position::Absolute | Position::Fixed) || s.display == Display::None {
            return 0.0;
        }
        let margin = |i: usize| s.margin[i].map_or(0.0, |m| m.resolve(avail));
        let (width, offset) = if s.float != Float::None || in_line {
            let width = self.fit(node, avail, avail - margin(1) - margin(3));
            let spare = (avail - width - margin(1)).max(margin(3));
            (width, if s.float == Float::Right { spare } else { margin(3) })
        } else {
            // From right to left, what sticks out does so on the left. It is as far.
            let (width, offset) = self.block_width(node, avail);
            (width, if s.rtl { offset.max(margin(1)) } else { offset })
        };
        let edges = edges(s, avail);
        let inner = (width - edges[1] - edges[3]).max(0.0);
        let content = match &node.kind {
            _ if s.clip => 0.0,
            Kind::Flow(kids) => kids.iter().map(|k| self.reach(k, inner, false)).fold(0.0, f32::max),
            Kind::Flex(_) => self.intrinsic(node).0 - edges[1] - edges[3],
            Kind::Inline(items) => {
                let words = if s.break_word { 0.0 } else { self.measure_inline(items, s).0 };
                let boxes = items.iter().map(|item| match item {
                    Item::Atomic(node) => self.reach(node, inner, true),
                    _ => 0.0,
                });
                boxes.fold(words, f32::max)
            }
            Kind::Table(_) | Kind::Image(_) => 0.0,
        };
        offset + width.max(edges[3] + content)
    }

    // ── Blocks ──────────────────────────────────────────────────────────────

    /// Lay out a list of boxes; margins at the ends are handed back.
    fn contents(&mut self, kids: &[BoxNode], width: f32) -> Flowed {
        let mut stack = Stack { width, ..Stack::default() };
        self.flow(kids, 0.0, width, &mut stack);
        self.close_band(&mut stack);
        let empty = stack.parts.is_empty();
        let mut code = String::new();
        let mut started = false;
        for part in &stack.parts {
            if part.break_before && started {
                code.push_str("colbreak(weak: true)\n");
            }
            if started && !part.overlay {
                code.push_str(&self.gap(part.gap, true));
            }
            started |= !part.overlay;
            code.push_str(&part.code);
            code.push('\n');
        }
        let (top, bottom) = match stack.first_margin {
            Some(first) => (first, stack.margin),
            None => (stack.margin, Margin::default()),
        };
        let breaks = (stack.parts.first().is_some_and(|p| p.break_before), stack.break_next);
        Flowed { code, top, bottom, empty, breaks }
    }

    fn flow(&mut self, kids: &[BoxNode], x: f32, width: f32, stack: &mut Stack) {
        for kid in kids {
            let s = kid.style.clone();
            if matches!(s.position, Position::Absolute | Position::Fixed) {
                self.positioned(kid, x, width, stack);
                continue;
            }
            if s.float != Float::None {
                self.float(kid, width, stack);
                continue;
            }
            if s.clear {
                self.close_band(stack);
            }
            stack.break_next |= s.break_before;
            let margin = |i: usize| s.margin[i].map_or(0.0, |m| m.resolve(width));
            stack.margin.add(margin(0));

            let known = matches!(s.height, Some(Len::Pct(_))) && self.parent_height.is_some();
            if let (Kind::Flow(inner), true) = (&kid.kind, is_transparent(&s) && !known) {
                // Nothing to draw: its children join the parent's stack, which is
                // also how their margins collapse with everything around them.
                let (inner_width, offset) = self.block_width(kid, width);
                let first = stack.parts.len();
                if let Some(marker) = &kid.marker {
                    self.marker = Some(self.marker(marker, &s, 0.0, inner_width));
                }
                let around = self.parent_height.take();
                self.flow(inner, x + offset, inner_width, stack);
                self.parent_height = around;
                if let Some(code) = self.marker.take_if(|_| kid.marker.is_some()) {
                    let part = Part { gap: 0.0, break_before: false, overlay: true, code };
                    stack.parts.insert(first, part);
                }
            } else {
                self.leaf(kid, x, width, stack);
            }
            stack.margin.add(margin(2));
            stack.break_next |= s.break_after;
        }
    }

    /// Add a box that is drawn as a unit.
    fn leaf(&mut self, node: &BoxNode, x: f32, avail: f32, stack: &mut Stack) {
        let (width, offset) = self.block_width(node, avail);
        let marker = self.marker.clone();
        let Some(wide) = self.solid(node, width, avail) else {
            return;
        };
        // An own block with no top padding or border passes its first child's
        // margin on to the outside, and likewise at the bottom.
        let (top, bottom) = (wide.top, wide.bottom);
        stack.margin.join(top);
        stack.break_next |= wide.breaks.0;
        let fills = x + offset == 0.0 && width == stack.width;
        let drawn = !wide.args.is_empty()
            || wide.shadow.is_some()
            || wide.translate.is_some()
            || wide.min_height.is_some();
        let wide_code = if fills && !drawn && !wide.whole {
            // Nothing to draw and no width to set. Typst limits how deep boxes can nest.
            self.wrap(format!("{{\n{}}}", wide.body), &wide)
        } else {
            self.at(x + offset, width, &wide)
        };

        let mut beside = None;
        if let Some(band) = &stack.band {
            let (left, right) = (band.left.0, band.right.0);
            let start = x.max(left);
            let room = (x + avail).min(stack.width - right) - start;
            let (min, _) = self.outer(node);
            if min <= room {
                beside = Some((start, room, left));
            } else {
                self.close_band(stack);
            }
        }
        let gap = std::mem::take(&mut stack.margin);
        let break_before = std::mem::take(&mut stack.break_next);
        match beside {
            Some((start, room, left)) if !break_before => {
                let (narrow_width, narrow_offset) = self.block_width(node, room);
                let used = std::mem::replace(&mut self.marker, marker);
                let narrow = self.solid(node, narrow_width, room);
                self.marker = used;
                let narrow = narrow.map_or(String::new(), |n| {
                    self.at(start - left + narrow_offset, narrow_width, &n)
                });
                let band = stack.band.as_mut().expect("checked above");
                band.items.push((gap.value(), narrow, wide_code));
            }
            _ => {
                self.close_band(stack);
                let first = stack.first_margin.is_none();
                if first {
                    stack.first_margin = Some(gap);
                }
                let gap = if first { 0.0 } else { gap.value() };
                stack.parts.push(Part { gap, break_before, overlay: false, code: wide_code });
            }
        }
        stack.margin = bottom;
        stack.break_next = wide.breaks.1;
    }

    fn at(&self, x: f32, width: f32, solid: &Solid) -> String {
        let (x, w) = (self.pt(x), self.pt(width));
        let args = &solid.args;
        let make = if solid.whole { "whole" } else { "at" };
        let mut code = format!("{make}({x}, {w}{args}, {{\n{}}})", solid.body);
        if let Some((shadow, radius, opacity)) = solid.shadow {
            code = self.shaded(code, &x, width, shadow, radius, opacity);
        }
        if let Some((dx, dy)) = solid.translate {
            let len = |len| match len {
                Len::Px(px) => format!("{} + 0%", self.pt(px)),
                Len::Pct(pct) => format!("0pt + {pct}%"),
            };
            code = format!("shifted({w}, {}, {}, {code})", len(dx), len(dy));
        }
        self.wrap(code, solid)
    }

    /// The blur goes from the full colour to nothing over twice its size, half of it
    /// under the box. Typst has no blur, so it is done in steps.
    fn shaded(&self, code: String, x: &str, width: f32, s: Shadow, radius: f32, opacity: f32) -> String {
        let steps = (s.blur.ceil() as usize).clamp(1, 8);
        let sizes = (0..steps).fold(String::new(), |mut out, k| {
            let out_by = s.blur * (1.0 - (2 * k + 1) as f32 / steps as f32);
            let _ = write!(out, "{}, ", self.pt(s.spread + out_by));
            out
        });
        // So much each that all of them together have the colour's own strength.
        let a = 1.0 - (1.0 - (s.color.a * opacity).min(0.999)).powf(1.0 / steps as f32);
        format!(
            "shaded({}, {x}, {}, {}, {}, {}, ({sizes}), {}, {code})",
            self.pt(self.page_height),
            self.pt(width),
            self.pt(s.x),
            self.pt(s.y),
            self.pt(radius),
            paint(Color { a, ..s.color }, 1.0),
        )
    }

    fn wrap(&self, mut code: String, solid: &Solid) -> String {
        if let Some(h) = solid.min_height {
            code = format!("minh({}, {code})", self.pt(h));
        }
        if let Some((dx, dy)) = solid.shift {
            code = format!("move(dx: {}, dy: {}, {code})", self.pt(dx), self.pt(dy));
        }
        if solid.hidden {
            code = format!("hide({code})");
        }
        code
    }

    /// A box with everything that belongs inside its border. `None` when it has
    /// neither content nor size.
    fn solid(&mut self, node: &BoxNode, width: f32, avail: f32) -> Option<Solid> {
        let s = node.style.clone();
        let mut solid = Solid::default();
        let fixed_height = match s.height.filter(|_| !std::mem::take(&mut self.natural)) {
            Some(Len::Pct(p)) => self.parent_height.map(|h| (h * p / 100.0).trunc()),
            other => other.and_then(Len::fixed),
        };
        if s.opacity == 0.0 || !s.visible {
            if fixed_height == Some(0.0) {
                return None;
            }
            solid.hidden = true;
        }

        let mut edges = if matches!(node.kind, Kind::Table(_)) && s.collapse {
            [0.0; 4] // the cells draw the table's own border
        } else {
            edges(&s, avail)
        };
        let inner = (width - edges[1] - edges[3]).max(0.0);
        let inner_height = fixed_height.map(|h| {
            if s.border_box { (h - edges[0] - edges[2]).max(0.0) } else { h }
        });
        // Typst repeats an inset on each page a block goes on to. Padding is there once.
        let split = fixed_height.is_none() && !matches!(node.kind, Kind::Table(_) | Kind::Image(_));
        let pad = |i: usize| s.padding[i].resolve(avail);
        let edge = match split {
            true => [s.border[0].used(), pad(1), -s.border[2].used(), pad(3)],
            false => [-pad(0), pad(1), pad(2), pad(3)],
        };
        let around = (self.container, self.parent_height);
        self.container = Container { height: inner_height, edge };
        self.parent_height = inner_height;
        let mut body = String::new();
        if let Some(marker) = &node.marker {
            self.marker = Some(self.marker(marker, &s, 0.0, inner));
        }
        let mut empty = false;
        match &node.kind {
            Kind::Inline(items) => body.push_str(&self.inline(items, &s, inner)),
            Kind::Flex(kids) => {
                empty = kids.is_empty();
                body.push_str(&self.flex(kids, &s, inner));
            }
            Kind::Table(table) => {
                empty = table.rows.is_empty();
                body.push_str(&self.table(node, table, inner, inner_height));
            }
            Kind::Image(image) => body.push_str(&self.image(image, &s, avail)),
            Kind::Flow(kids) => {
                let flowed = self.contents(kids, inner);
                empty = flowed.empty;
                solid.breaks = flowed.breaks;
                let contained = s.clip || s.display == Display::Cell;
                if contained || edges[0] > 0.0 || flowed.empty {
                    body.push_str(&self.gap(flowed.top.value(), false));
                } else {
                    solid.top = flowed.top;
                }
                body.push_str(&flowed.code);
                if contained || edges[2] > 0.0 {
                    body.push_str(&self.gap(flowed.bottom.value(), false));
                } else {
                    solid.bottom = flowed.bottom;
                }
            }
        }
        (self.container, self.parent_height) = around;
        if let Some(marker) = self.marker.take_if(|_| node.marker.is_some()) {
            body.insert_str(0, &marker); // no line to go with
        }
        let has_edges = edges[0] + edges[2] > 0.0;
        let height = fixed_height.map(|h| if s.border_box { h } else { h + edges[0] + edges[2] });
        if empty && !has_edges && height.unwrap_or(0.0) == 0.0 && s.min_height.is_none() {
            return None;
        }

        let args = &mut solid.args;
        if split && has_edges {
            body = format!("{}{body}{}", self.gap(edges[0], false), self.gap(edges[2], false));
            edges = [0.0, edges[1], 0.0, edges[3]];
        }
        if edges.iter().any(|e| *e > 0.0) {
            let _ = write!(args, ", inset: {}", self.sides(edges));
        }
        if s.background.visible() {
            let _ = write!(args, ", fill: {}", paint(s.background, s.opacity));
        }
        if !matches!(node.kind, Kind::Table(_)) || !s.collapse {
            if let Some(stroke) = self.stroke(&s.border, &s, false) {
                let _ = write!(args, ", stroke: {stroke}");
            }
        }
        if s.radius > 0.0 {
            // Half the box is as round as it gets.
            let radius = s.radius.min(width / 2.0).min(height.map_or(f32::INFINITY, |h| h / 2.0));
            let _ = write!(args, ", radius: {}", self.pt(radius));
        }
        // A table that runs into its row count would otherwise never fit.
        if let Some(h) = height.filter(|_| !matches!(node.kind, Kind::Table(_) | Kind::Image(_))) {
            let clip = if s.clip { ", clip: true" } else { "" };
            let _ = write!(args, ", height: {}, breakable: false{clip}", self.pt(h));
        } else if s.break_inside_avoid {
            solid.whole = true;
        }
        if height.is_none() {
            solid.min_height = s.min_height.and_then(Len::fixed).filter(|h| *h > 0.0);
        }
        if s.position == Position::Relative {
            let offset = |start: usize, end: usize| {
                let side = |i: usize| s.inset[i].and_then(Len::fixed);
                side(start).or(side(end).map(|v| -v)).unwrap_or(0.0)
            };
            let shift = (offset(3, 1), offset(0, 2));
            solid.shift = (shift != (0.0, 0.0)).then_some(shift);
        }
        solid.translate = Some(s.translate).filter(|t| *t != (Len::ZERO, Len::ZERO));
        solid.shadow = s.shadow.map(|shadow| (shadow, s.radius, s.opacity));
        // Content taller than a fixed height runs over the edge, and does not push
        // what follows down.
        solid.body = match height {
            Some(_) if !matches!(node.kind, Kind::Table(_) | Kind::Image(_)) => {
                format!("over({}, {{\n{body}}})\n", self.pt(inner))
            }
            _ => body,
        };
        Some(solid)
    }

    fn sides(&self, [top, right, bottom, left]: [f32; 4]) -> String {
        format!(
            "(top: {}, right: {}, bottom: {}, left: {})",
            self.pt(top),
            self.pt(right),
            self.pt(bottom),
            self.pt(left)
        )
    }

    /// A bullet or number before a box that is `room` wide and starts at `x`.
    fn marker(&mut self, marker: &str, style: &Style, x: f32, room: f32) -> String {
        let gap = 0.5 * style.font_size;
        let dx = if style.rtl { x + room + gap } else { x - self.faces.measure(marker, style) - gap };
        let text = self.text(marker, style, (0.0, 0.0));
        format!("place(left, dx: {}, {text})\n", self.pt(dx))
    }

    /// `x` and `room` say where it would be without a position.
    fn positioned(&mut self, node: &BoxNode, x: f32, room: f32, stack: &mut Stack) {
        let s = node.style.clone();
        let is_fixed = s.position == Position::Fixed;
        let Container { height, edge } = self.container;
        let avail = stack.width + edge[1] + edge[3];
        let around = height.map(|h| h + edge[0] + edge[2]);
        let side = |i: usize| match (s.inset[i], i) {
            // Of the height, which is 0 here if nobody knows it.
            (Some(Len::Pct(_)), 0 | 2) if around.is_none() => Some(0.0),
            (Some(v), 0 | 2) => Some(v.resolve(around.unwrap_or(0.0))),
            (v, _) => v.map(|v| v.resolve(avail)),
        };
        let margin = |i: usize| s.margin[i].map_or(0.0, |m| m.resolve(avail));
        let width = match (s.width, side(3), side(1)) {
            (None, Some(left), Some(right)) => (avail - left - right).max(0.0),
            _ => self.fit(node, avail, avail),
        };
        let Some(solid) = self.solid(node, width, avail) else {
            return;
        };
        let origin = -edge[3];
        let dx = match (side(3), side(1)) {
            (Some(left), right) if right.is_none() || !s.rtl => origin + left + margin(3),
            (_, Some(right)) => origin + avail - right - margin(1) - width,
            _ if s.rtl => x + room - margin(1) - width,
            _ => x + margin(3),
        };
        let body = self.at(0.0, width, &solid);
        let code = match (side(0), side(2)) {
            (Some(top), _) => {
                format!("place(top + left, dx: {}, dy: {}, {body})", self.pt(dx), self.pt(edge[0] + top + margin(0)))
            }
            (None, Some(bottom)) => match height {
                Some(height) => {
                    let y = self.pt(height + edge[2] - bottom - margin(2));
                    format!("hang({}, {y}, {body})", self.pt(dx))
                }
                None => {
                    let dy = self.pt(edge[2] - bottom - margin(2));
                    format!("place(bottom + left, dx: {}, dy: {dy}, {body})", self.pt(dx))
                }
            },
            _ => format!("place(left, dx: {}, {body})", self.pt(dx)),
        };
        if is_fixed {
            self.fixed.push(code + "\n");
        } else {
            let part = Part { gap: 0.0, break_before: false, overlay: true, code };
            // Negative levels are painted first, under the text.
            let index = if s.z_index < 0 { 0 } else { stack.parts.len() };
            stack.parts.insert(index, part);
        }
    }

    fn float(&mut self, node: &BoxNode, avail: f32, stack: &mut Stack) {
        let s = node.style.clone();
        if s.clear || stack.band.as_ref().is_some_and(|b| !b.items.is_empty()) {
            self.close_band(stack);
        }
        let margin = |i: usize| s.margin[i].map_or(0.0, |m| m.resolve(avail));
        let (left, right) = (margin(3), margin(1));
        let width = self.fit(node, avail, avail - left - right);
        let Some(mut solid) = self.solid(node, width, avail) else {
            return;
        };
        // A float keeps its content's margins to itself.
        let top = margin(0) + std::mem::take(&mut solid.top).value();
        let bottom = margin(2) + std::mem::take(&mut solid.bottom).value();
        let outer = left + width + right;
        if let Some(band) = &stack.band {
            if band.left.0 + band.right.0 + outer > stack.width {
                self.close_band(stack);
            }
        }
        let body = self.at(left, width, &solid);
        let code = format!("{{ {}{body}\n{} }}", self.gap(top, false), self.gap(bottom, false));
        if stack.band.is_none() {
            stack.band = Some(Band {
                left: (0.0, String::new()),
                right: (0.0, String::new()),
                items: Vec::new(),
                gap: 0.0,
                break_before: std::mem::take(&mut stack.break_next),
            });
            // The gap above the band is the margin so far; what follows starts anew.
            let band = stack.band.as_mut().expect("just set");
            let above = std::mem::take(&mut stack.margin);
            if stack.first_margin.is_none() {
                stack.first_margin = Some(above);
            } else {
                band.gap = above.value();
            }
        }
        let widths = |a: f32, b: f32| format!("columns: ({}, {})", self.pt(a), self.pt(b));
        let band = stack.band.as_mut().expect("set above");
        let slot = if s.float == Float::Left { &mut band.left } else { &mut band.right };
        slot.1 = match (slot.1.is_empty(), s.float) {
            (true, _) => code,
            (false, Float::Left) => format!("grid({}, {}, {code})", widths(slot.0, outer), slot.1),
            // The next float to the right goes left of the ones before it.
            (false, _) => format!("grid({}, {code}, {})", widths(outer, slot.0), slot.1),
        };
        slot.0 += outer;
    }

    fn close_band(&mut self, stack: &mut Stack) {
        let Some(band) = stack.band.take() else { return };
        let middle = (stack.width - band.left.0 - band.right.0).max(0.0);
        let columns =
            format!("({}, {}, {})", self.pt(band.left.0), self.pt(middle), self.pt(band.right.0));
        let or_none = |code: String| if code.is_empty() { "none".to_string() } else { code };
        let items = band.items.into_iter().fold(String::new(), |mut out, (gap, narrow, wide)| {
            let _ = writeln!(out, "({}, {}, {wide}),", self.pt(gap), or_none(narrow));
            out
        });
        let (left, right) = (or_none(band.left.1), or_none(band.right.1));
        let code = format!("beside({columns}, {left}, {right}, ({items}))");
        stack.parts.push(Part { gap: band.gap, break_before: band.break_before, overlay: false, code });
    }

    // ── Flex rows (`-webkit-box`) ───────────────────────────────────────────

    fn flex(&mut self, kids: &[BoxNode], s: &Style, width: f32) -> String {
        if s.box_vertical {
            return self.flex_column(kids, s, width);
        }
        struct Slot {
            left: f32,
            width: f32,
            right: f32,
            min: f32,
            flex: f32,
        }
        let mut slots: Vec<Slot> = kids
            .iter()
            .map(|kid| {
                let margin = |i: usize| kid.style.margin[i].map(|m| m.resolve(width));
                let (left, right) = (margin(3), margin(1));
                let fixed = left.unwrap_or(0.0) + right.unwrap_or(0.0);
                let w = self.fit(kid, width, (width - fixed).max(0.0));
                // Auto margins are settled against the whole row, sibling or not.
                let spare = (width - w - fixed).max(0.0);
                let (left, right) = match (left, right) {
                    (None, None) => ((spare / 2.0).trunc(), (spare / 2.0).trunc()),
                    (None, Some(r)) => (spare, r),
                    (Some(l), None) => (l, spare),
                    (Some(l), Some(r)) => (l, r),
                };
                Slot { left, width: w, right, min: self.intrinsic(kid).0, flex: kid.style.box_flex }
            })
            .collect();
        // An auto margin next to siblings only gets what they leave.
        let used = |slots: &[Slot]| slots.iter().map(|s| s.left + s.width + s.right).sum::<f32>();
        for (slot, kid) in slots.iter_mut().zip(kids) {
            if kids.len() > 1 {
                if kid.style.margin[3].is_none() {
                    slot.left = 0.0;
                }
                if kid.style.margin[1].is_none() {
                    slot.right = 0.0;
                }
            }
        }
        let mut remaining = width - used(&slots);
        let autos: usize = kids
            .iter()
            .map(|k| [1, 3].iter().filter(|&&i| k.style.margin[i].is_none()).count())
            .sum();
        if kids.len() > 1 && autos > 0 && remaining > 0.0 {
            let share = (remaining / autos as f32).trunc();
            for (slot, kid) in slots.iter_mut().zip(kids) {
                if kid.style.margin[3].is_none() {
                    slot.left = share;
                }
                if kid.style.margin[1].is_none() {
                    slot.right = share;
                }
            }
            remaining = 0.0;
        }

        // Growing adds an equal share per unit of flex to each width; shrinking
        // takes it away, down to the content's minimum.
        for _ in 0..kids.len() {
            let can = |s: &Slot| s.flex > 0.0 && (remaining > 0.0 || s.width > s.min);
            let total: f32 = slots.iter().filter(|s| can(s)).map(|s| s.flex).sum();
            if total <= 0.0 || remaining.abs() < 1.0 {
                break;
            }
            let per_unit = remaining / total;
            for slot in slots.iter_mut().filter(|s| s.flex > 0.0) {
                if remaining < 0.0 && slot.width <= slot.min {
                    continue;
                }
                let target = slot.width + per_unit * slot.flex;
                slot.width = if per_unit < 0.0 { target.max(slot.min) } else { target };
            }
            remaining = width - used(&slots);
        }

        let mut columns = Vec::new();
        let mut cells = String::new();
        let spare = remaining.max(0.0);
        let (lead, between) = match s.box_pack {
            Pack::Center => (spare / 2.0, 0.0),
            Pack::Start | Pack::End if (s.box_pack == Pack::End) == s.rtl => (0.0, 0.0),
            Pack::Start | Pack::End => (spare, 0.0),
            Pack::Between => (0.0, spare / (kids.len().max(2) - 1) as f32),
        };
        if lead > 0.0 {
            columns.push(self.pt(lead));
            cells.push_str("none,\n");
        }
        let align = match s.box_align {
            Items::Stretch | Items::Start => "top",
            Items::Center => "horizon",
            Items::End => "bottom",
        };
        for (kid, slot) in kids.iter().zip(&slots) {
            columns.push(self.pt(slot.left + slot.width + slot.right));
            match self.flex_child(kid, slot.left, slot.width, width) {
                Some(code) => cells.push_str(&code),
                None => cells.push_str("none"),
            }
            cells.push_str(",\n");
        }
        if columns.is_empty() {
            return String::new();
        }
        format!(
            "grid(columns: ({},), column-gutter: {}, align: {align} + left,\n{cells})\n",
            columns.join(", "),
            self.pt(between)
        )
    }

    fn flex_column(&mut self, kids: &[BoxNode], s: &Style, width: f32) -> String {
        let mut out = String::new();
        for kid in kids {
            let margin = |i: usize| kid.style.margin[i].map(|m| m.resolve(width));
            let fixed = margin(3).unwrap_or(0.0) + margin(1).unwrap_or(0.0);
            let room = (width - fixed).max(0.0);
            let w = match s.box_align {
                Items::Stretch => self.constrain(kid, width, room),
                _ => self.fit(kid, width, room),
            };
            let spare = (room - w).max(0.0);
            let x = margin(3).unwrap_or(0.0)
                + match s.box_align {
                    Items::Center => (spare / 2.0).trunc(),
                    Items::End if s.rtl => 0.0,
                    Items::End => spare,
                    _ if s.rtl => spare,
                    _ => 0.0,
                };
            out.extend(self.flex_child(kid, x, w, width));
            out.push('\n');
        }
        out
    }

    /// A child of a flex box. Its own margins count, but those of its content that
    /// reach outside it are lost: that is what the old engine does.
    fn flex_child(&mut self, node: &BoxNode, x: f32, width: f32, avail: f32) -> Option<String> {
        self.boxed(node, x, width, avail, false)
    }

    /// A box whose vertical margins do not collapse with anything outside.
    fn boxed(
        &mut self,
        node: &BoxNode,
        x: f32,
        width: f32,
        avail: f32,
        keep_inner: bool,
    ) -> Option<String> {
        let margin = |i: usize| node.style.margin[i].map_or(0.0, |m| m.resolve(avail));
        let (mut above, mut below) = (margin(0), margin(2));
        let mut solid = self.solid(node, width, avail)?;
        let inner = (std::mem::take(&mut solid.top), std::mem::take(&mut solid.bottom));
        if keep_inner {
            above += inner.0.value();
            below += inner.1.value();
        }
        let body = self.at(x, width, &solid);
        Some(format!("{{ {}{body}\n{} }}", self.gap(above, false), self.gap(below, false)))
    }

    // ── Inline content ──────────────────────────────────────────────────────

    fn inline(&mut self, items: &[Item], s: &Style, width: f32) -> String {
        let marker = self.marker.take();
        // A line fits on a page if its letters do: the space below them may stick out.
        // So it goes between the lines, and after the last one.
        let plain = !items.iter().any(|item| matches!(item, Item::Atomic(_)));
        let slack = if plain { self.faces.face(s).below(s) } else { 0.0 };
        let around = std::mem::replace(&mut self.slack, slack);
        let mut line = self.line(items, s, width);
        self.slack = around;
        if slack > 0.0 {
            let slack = self.pt(slack);
            line = format!("{{ set par(leading: {slack})\n{line}v({slack}) }}\n");
        }
        match marker {
            Some(marker) => format!("block(height: 0pt, sticky: true, {marker})\n{line}"),
            None => line,
        }
    }

    fn line(&mut self, items: &[Item], s: &Style, width: f32) -> String {
        let strut = self.faces.face(s).line_edges(s);
        if let [Item::Atomic(node)] = items {
            // An inline-block filling its line, as Odoo's description cells do.
            // Emitted as a plain block so a long one can still break across pages.
            let fills = self.fit(node, width, width) >= width - 1.0;
            if fills && !matches!(node.kind, Kind::Image(_)) {
                let depth = self.depth(node).unwrap_or(0.0);
                let below = (strut.1 - depth).max(0.0);
                if let Some(code) = self.boxed(node, 0.0, width, width, true) {
                    let (top, depth, below) = (self.pt(strut.0), self.pt(depth), self.pt(below));
                    return format!("alone({top}, {depth}, {below}, {code})\n");
                }
                return String::new();
            }
        }
        let mut body = String::new();
        let indent = s.text_indent.resolve(width);
        if indent != 0.0 {
            let _ = writeln!(body, "h({})", self.pt(indent));
        }
        for (n, item) in items.iter().enumerate() {
            match item {
                Item::Text { text, style, href } => {
                    let fresh = n == 0 || matches!(items[n - 1], Item::Break);
                    for text in self.run(text, style, strut, width, fresh) {
                        match href {
                            Some(url) => {
                                let _ = writeln!(body, "link({}, {text})", literal(url));
                            }
                            None => {
                                let _ = writeln!(body, "{text}");
                            }
                        }
                    }
                }
                Item::Break => body.push_str("linebreak()\n"),
                Item::Strut => {
                    let bottom = strut.1 - self.slack;
                    let _ = writeln!(body, "strut({}, {})", self.pt(strut.0), self.pt(bottom));
                }
                Item::Space(px) => {
                    let _ = writeln!(body, "h({})", self.pt(*px));
                }
                Item::Page { style, total } => {
                    let name = self.style(style, strut);
                    let mark = if *total { "end" } else { "here" };
                    let page = match *total {
                        true => format!("locate(<d{}-{mark}>)", self.document),
                        false => "here()".to_string(),
                    };
                    let _ = writeln!(
                        body,
                        "context {name}(str({page}.page() - locate(<d{}-start>).page() + 1))",
                        self.document
                    );
                }
                Item::Atomic(node) => {
                    let _ = writeln!(body, "strut({}, {})", self.pt(strut.0), self.pt(strut.1));
                    let code = self.atomic(node, s, strut, width);
                    if s.rtl {
                        // Typst would turn the columns of its grids around. They are in the
                        // order they are drawn in already.
                        let _ = writeln!(body, "{{ set text(dir: ltr)\n{code}}}");
                    } else {
                        body.push_str(&code);
                    }
                }
            }
        }
        // Typst breaks next to a run that is in a box of its own, as those with a dash are.
        // Where nothing is to wrap, the line has to be one box.
        let kept = items.iter().try_fold((0.1, false), |(wide, dash), item| match item {
            Item::Text { text, style, .. } if !style.white_space.wraps() => {
                Some((wide + self.faces.measure(text, style) + 0.1, dash || breakable(text)))
            }
            _ => None,
        });
        if let Some((wide, true)) = kept.filter(|_| items.len() > 1) {
            body = format!("box(width: {}, {{\n{body}}})\n", self.pt(wide));
        }
        // Boxes are whole pixels wide, and their text is up to half a pixel wider for
        // every run in it. Without that much room its last letters would wrap.
        let runs = items.iter().filter(|i| matches!(i, Item::Text { .. } | Item::Page { .. }));
        let slack = self.pt(-0.05 - 0.5 * runs.count().clamp(1, 3) as f32);
        if s.rtl {
            body.insert_str(0, "set text(dir: rtl)\n");
        }
        let align = match (s.text_align, s.rtl) {
            (Align::Start, false) | (Align::End, true) => Align::Left,
            (Align::Start, true) | (Align::End, false) => Align::Right,
            (align, _) => align,
        };
        match align {
            Align::Center => format!("pad(x: {slack} / 2, align(center, {{\n{body}}}))\n"),
            Align::Right => format!("pad(left: {slack}, align(right, {{\n{body}}}))\n"),
            Align::Justify if s.rtl => format!("align(right, par(justify: true, {{\n{body}}}))\n"),
            Align::Justify => format!("par(justify: true, {{\n{body}}})\n"),
            _ if s.rtl => format!("pad(right: {slack}, align(left, {{\n{body}}}))\n"),
            _ => format!("pad(right: {slack}, {{\n{body}}})\n"),
        }
    }

    /// An inline-block or image inside a line.
    fn atomic(&mut self, node: &BoxNode, parent: &Style, strut: (f32, f32), avail: f32) -> String {
        let s = node.style.clone();
        let margin = |i: usize| s.margin[i].map_or(0.0, |m| m.resolve(avail));
        let width = self.fit(node, avail, avail);
        // Typst would start a new line for a box that is wider than its line.
        let outer = (margin(3) + width + margin(1)).min(avail);
        let place = match s.valign {
            VAlign::Top => Some(format!("top: {}", self.pt(strut.0))),
            VAlign::Middle => {
                let x_height = self.faces.face(parent).x_height * parent.font_size;
                Some(format!("up: {}", self.pt(x_height / 2.0)))
            }
            _ => None,
        };
        if let (Some(place), false) = (place, matches!(node.kind, Kind::Image(_))) {
            let Some(solid) = self.solid(node, width, avail) else {
                return if outer > 0.0 { format!("h({})\n", self.pt(outer)) } else { String::new() };
            };
            let mut above = solid.top;
            above.add(margin(0));
            let mut below = solid.bottom;
            below.add(margin(2));
            let body = self.at(margin(3), width, &solid);
            return format!(
                "hung({}, {}, {}, {place}, align(left, {body}))\n",
                self.pt(outer),
                self.pt(above.value()),
                self.pt(below.value())
            );
        }
        let Some(code) = self.boxed(node, margin(3), width, avail, true) else {
            return if outer > 0.0 { format!("h({})\n", self.pt(outer)) } else { String::new() };
        };
        // How far the box reaches below the baseline.
        let below = if let Kind::Image(image) = &node.kind {
            let edges = edges(&s, avail);
            let height =
                self.image_size(image, &s, avail).1 + edges[0] + edges[2] + margin(0) + margin(2);
            let x_height = self.faces.face(parent).x_height * parent.font_size;
            match s.valign {
                VAlign::Middle => (height - x_height) / 2.0,
                VAlign::Top => height - strut.0,
                VAlign::Bottom => strut.1,
                VAlign::Shift(px) => -px,
                _ => 0.0,
            }
        } else if let Some(depth) = self.depth(node) {
            let below = depth + margin(2);
            if s.height.is_some() {
                self.natural = true;
                let plain = self.boxed(node, margin(3), width, avail, true);
                self.natural = false;
                return format!(
                    "sized({}, {}, {}, {code})\n",
                    self.pt(outer),
                    self.pt(below),
                    plain.as_deref().unwrap_or("[]")
                );
            }
            below
        } else {
            0.0 // without any text it stands on the line
        };
        // The line's alignment is not that of the boxes within.
        format!(
            "box(width: {}, baseline: (at: bottom, shift: {}), align(left, {code}))\n",
            self.pt(outer),
            self.pt(below)
        )
    }

    /// The distance from a box's last baseline to its bottom edge, were it as high as
    /// its content. Nothing if there is no text in it.
    fn depth(&self, node: &BoxNode) -> Option<f32> {
        let s = &node.style;
        let below = s.padding[2].fixed().unwrap_or(0.0) + s.border[2].used();
        let depth = match &node.kind {
            Kind::Inline(_) => self.faces.face(s).line_edges(s).1,
            Kind::Flow(kids) | Kind::Flex(kids) => kids.iter().rev().find_map(|kid| {
                let margin = kid.style.margin[2].and_then(Len::fixed).unwrap_or(0.0);
                Some(self.depth(kid)? + margin)
            })?,
            _ => return None,
        };
        Some(below + depth)
    }

    /// One text run, made safe against breaks the old engine does not allow and with
    /// the ones it does. `fresh` says that it starts on a new line.
    fn run(
        &mut self,
        text: &str,
        style: &Style,
        strut: (f32, f32),
        width: f32,
        fresh: bool,
    ) -> Vec<String> {
        if !style.white_space.wraps() {
            let mut text = text.replace(' ', "\u{a0}");
            if style.rtl && text.trim_matches('\u{a0}').contains('\u{a0}') {
                // A no-break space makes one number of a date and a time, and turns them around.
                let words = text.trim_matches('\u{a0}');
                let start = text.len() - text.trim_start_matches('\u{a0}').len();
                let end = start + words.len();
                text = format!("{}{}{}", &text[..start], words.replace('\u{a0}', " "), &text[end..]);
            } else if !breakable(&text) {
                return vec![self.text(&text, style, strut)];
            }
            let code = vec![self.unbroken(&text, style, strut)];
            return self.in_order(code, &text, "", style, strut);
        }
        let mut code = Vec::new();
        let mut plain = String::new();
        for (n, word) in text.split(' ').enumerate() {
            if n > 0 {
                plain.push(' ');
            }
            let too_long = |piece: &str| style.break_word && self.text_width(piece, style) > width;
            let fits = !breaks::pieces(word).any(too_long);
            if fits && breaks::is_plain(word) {
                plain.push_str(word);
                continue;
            }
            if !plain.is_empty() {
                code.push(self.text(&std::mem::take(&mut plain), style, strut));
            }
            if style.rtl && fits {
                // The dash after a number stays behind it.
                let turned = word.chars().find_map(breaks::right_to_left) == Some(true);
                let boxes = breaks::pieces(word).map(|piece| match turned {
                    true => self.unbroken(piece, style, strut),
                    false => format!("{{ set text(dir: ltr); {} }}", self.unbroken(piece, style, strut)),
                });
                let boxes = boxes.collect();
                let before = &text[..word.as_ptr() as usize - text.as_ptr() as usize];
                code.extend(self.in_order(boxes, word, before, style, strut));
                continue;
            }
            for piece in breaks::pieces(word) {
                if !(style.break_word && self.text_width(piece, style) > width) {
                    code.push(self.unbroken(piece, style, strut));
                    continue;
                }
                // Only what does not fit on a line of its own is cut anywhere.
                if !(fresh && code.is_empty()) {
                    code.push("linebreak()".into());
                }
                let cut: String = piece.chars().flat_map(|c| [c, '\u{200b}']).collect();
                code.push(self.text(&cut, style, strut));
            }
        }
        if !plain.is_empty() {
            code.push(self.text(&plain, style, strut));
        }
        code
    }

    /// The boxes of a word in a text from right to left. Typst takes a box for a sign without
    /// a direction and would move it, so a mark next to it says how its text is read.
    fn in_order(
        &mut self,
        boxes: Vec<String>,
        word: &str,
        before: &str,
        style: &Style,
        strut: (f32, f32),
    ) -> Vec<String> {
        if !style.rtl {
            return boxes;
        }
        let own = word.chars().find_map(breaks::right_to_left);
        let turned = own.or_else(|| before.chars().rev().find_map(breaks::right_to_left));
        let mut mark = |mark| self.text(mark, style, strut);
        match turned {
            // Left to right, as Latin words are, and the numbers after them.
            Some(false) => {
                let mark = mark("\u{200e}");
                let parts = boxes.into_iter().flat_map(|code| [code, mark.clone()]);
                std::iter::once(mark.clone()).chain(parts).collect()
            }
            // So is a number in itself, but not what is around it.
            _ if own.is_none() && boxes.len() > 1 => {
                let (start, end) = (mark("\u{2066}"), mark("\u{2069}"));
                std::iter::once(start).chain(boxes).chain([end]).collect()
            }
            _ => boxes,
        }
    }

    /// Text that must stay on one line. The width is given because a box is not wider
    /// than the line otherwise.
    fn unbroken(&mut self, text: &str, style: &Style, strut: (f32, f32)) -> String {
        let width = self.pt(self.faces.measure(text, style) + 0.1);
        format!("box(width: {width}, {})", self.text(text, style, strut))
    }

    fn text(&mut self, text: &str, style: &Style, strut: (f32, f32)) -> String {
        let mut code = format!("{}({})", self.style(style, strut), literal(text));
        if style.underline {
            code = format!("underline({code})");
        }
        if style.strike {
            code = format!("strike({code})");
        }
        code
    }

    /// The name of the Typst function that sets text in a style.
    fn style(&mut self, style: &Style, strut: (f32, f32)) -> String {
        let face = self.faces.face(style);
        // Every line is at least as high as its block's own text would make it.
        let (top, bottom) = face.line_edges(style);
        let families: Vec<String> = face.families.iter().map(|f| literal(f)).collect();
        let mut code = format!(
            "font: ({},), size: {}, weight: {}, fill: {}, top-edge: {}, bottom-edge: {}",
            families.join(", "),
            self.pt(style.text_size()),
            style.font_weight.clamp(100, 900),
            paint(style.color, style.opacity),
            self.pt(top.max(strut.0)),
            self.pt(self.slack - bottom.max(strut.1)),
        );
        if style.italic {
            code.push_str(", style: \"italic\"");
        }
        if style.letter_spacing != 0.0 {
            let _ = write!(code, ", tracking: {}", self.pt(style.letter_spacing));
        }
        let shift = match style.valign {
            VAlign::Super => -style.font_size * 0.4,
            VAlign::Sub => style.font_size * 0.24,
            VAlign::Shift(px) => -px,
            _ => 0.0,
        };
        if shift != 0.0 {
            let _ = write!(code, ", baseline: {}", self.pt(shift));
        }
        let next = self.styles.len();
        format!("s{}", self.styles.entry(code).or_insert(next))
    }

    fn image(&mut self, image: &ImageBox, s: &Style, avail: f32) -> String {
        let (w, h) = self.image_size(image, s, avail);
        if w <= 0.0 || h <= 0.0 {
            return String::new();
        }
        if let Some(alt) = &image.alt {
            let mut text = String::new();
            if self.text_width(alt, s) <= w - 2.0 && self.faces.face(s).height(s) <= h {
                let plain = Style { line_height: LineHeight::Normal, valign: VAlign::Baseline, ..s.clone() };
                text = self.text(alt, &plain, (0.0, 0.0));
            }
            // As thin as a viewer can draw it, in light grey.
            return format!(
                "block(width: {}, height: {}, stroke: {HAIRLINE} + rgb(192, 192, 192), {{\n{text}}})\n",
                self.pt(w),
                self.pt(h)
            );
        }
        let fit = if image.stretch || s.width.is_some() && s.height.is_some() { "stretch" } else { "contain" };
        format!(
            "image({}, width: {}, height: {}, fit: \"{fit}\")\n",
            literal(&image.path),
            self.pt(w),
            self.pt(h)
        )
    }

    /// The size of an image's content box: CSS size, else natural size, within the
    /// limits and keeping proportions.
    fn image_size(&self, image: &ImageBox, s: &Style, avail: f32) -> (f32, f32) {
        // The frame around a missing picture has no proportions to keep.
        let (nw, nh) = match &image.alt {
            Some(alt) if alt.is_empty() => (4.0, 4.0),
            Some(alt) => (self.text_width(alt, s).max(4.0), self.faces.face(s).height(s).max(4.0)),
            None => (image.natural.0.max(1.0), image.natural.1.max(1.0)),
        };
        let ratio = nh / nw;
        let len = |l: Option<Len>| match l? {
            Len::Px(px) => Some(px),
            Len::Pct(_) if !avail.is_finite() => None,
            pct => Some(pct.resolve(avail)),
        };
        let css_height = s.height.and_then(Len::fixed);
        let (mut w, mut h) = match (len(s.width), css_height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, if image.alt.is_some() { nh } else { w * ratio }),
            (None, Some(h)) => (if image.alt.is_some() { nw } else { h / ratio }, h),
            (None, None) => (nw, nh),
        };
        let keep = image.alt.is_none() && (s.width.is_none() || s.height.is_none());
        if let Some(limit) = len(s.max_width).filter(|m| w > *m) {
            h = if keep { h * limit / w } else { h };
            w = limit;
        }
        if let Some(limit) = s.max_height.and_then(Len::fixed).filter(|m| h > *m) {
            w = if keep { w * limit / h } else { w };
            h = limit;
        }
        (whole(w), whole(h))
    }

    // ── Tables ──────────────────────────────────────────────────────────────

    fn grid<'t>(&self, node: &BoxNode, table: &'t Table) -> Grid<'t> {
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
                for col in p.col..p.col + p.colspan {
                    let part = grid.joined[col] as f32 / cell.colspan as f32;
                    if specs[col] == Spec::Auto {
                        specs[col] = match cell.node.style.width {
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
                spans.push((cell.colspan, p.col, p.row, Span {
                    col: p.col,
                    count: p.colspan,
                    min,
                    max,
                    spec: own,
                }));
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

    fn table(&mut self, node: &BoxNode, table: &Table, width: f32, height: Option<f32>) -> String {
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

    fn stroke(&self, borders: &[Border; 4], s: &Style, collapsed: bool) -> Option<String> {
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

#[derive(Default)]
struct Solid {
    args: String,
    body: String,
    min_height: Option<f32>,
    shift: Option<(f32, f32)>,
    /// By which shares of its own size to move it.
    translate: Option<(Len, Len)>,
    /// With the radius of the box, and how opaque it is.
    shadow: Option<(Shadow, f32, f32)>,
    hidden: bool,
    /// Not to be broken across pages if it fits on one.
    whole: bool,
    /// Margins of the content that reach outside the box.
    top: Margin,
    bottom: Margin,
    breaks: (bool, bool),
}

struct Grid<'t> {
    rows: usize,
    cells: Vec<(Placed, &'t Cell)>,
    cols: Vec<Column>,
    /// How many columns of the source each column stands for.
    joined: Vec<usize>,
    /// What the columns were given under `table-layout: fixed`.
    fixed: Option<Vec<Spec>>,
    /// The width that would give cells across several columns their percentage.
    wanted: f32,
    /// Collapsed borders per cell; empty in the separate model.
    borders: Vec<[Border; 4]>,
    spacing: (f32, f32),
}

impl Grid<'_> {
    fn spacing_total(&self) -> f32 {
        self.spacing.0 * (self.joined.len() + 1) as f32 + self.rim(3) + self.rim(1)
    }

    /// What the table keeps of its outer border on one side; the cells have the rest.
    fn rim(&self, side: usize) -> f32 {
        let outer = self.cells.iter().zip(&self.borders).filter(|((p, _), _)| match side {
            0 => p.row == 0,
            1 => p.col + p.colspan == self.joined.len(),
            2 => p.row + p.rowspan == self.rows,
            _ => p.col == 0,
        });
        let half = outer.map(|(_, b)| b[side].used()).fold(0.0, f32::max) / 2.0;
        if matches!(side, 0 | 3) { half.floor() } else { half.ceil() }
    }

    /// Padding and border of a cell. Neighbours share a collapsed border in whole
    /// pixels, and the odd one goes to the cell on the right or below.
    fn cell_edges(&self, index: usize, avail: f32) -> [f32; 4] {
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
fn collapse_borders(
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
fn resolve(mut b: Border, s: &Style) -> Border {
    b.color = b.color.or(Some(s.color));
    b
}

/// Padding plus border per side.
fn edges(s: &Style, avail: f32) -> [f32; 4] {
    std::array::from_fn(|i| s.padding[i].resolve(avail) + s.border[i].used())
}

/// Whether Typst would break inside text without spaces: it does after a hyphen or dash.
fn breakable(text: &str) -> bool {
    text.trim_end().contains(['-', '–', '—', '/', '?', '!', '|', '}'])
}

/// Whether a block draws nothing and only positions its children.
fn is_transparent(s: &Style) -> bool {
    !s.background.visible()
        && s.border.iter().all(|b| b.used() == 0.0)
        && s.padding.iter().all(|p| *p == Len::ZERO)
        && s.height.and_then(Len::fixed).is_none()
        && s.min_height.and_then(Len::fixed).is_none_or(|h| h == 0.0)
        && !s.clip
        && s.position == Position::Static
        && s.opacity > 0.0
        && s.visible
        && !s.break_inside_avoid
        && s.translate == (Len::ZERO, Len::ZERO)
        && s.shadow.is_none()
}

fn paint(c: Color, opacity: f32) -> String {
    let alpha = c.a * opacity;
    if alpha >= 1.0 {
        format!("rgb({}, {}, {})", c.r, c.g, c.b)
    } else {
        format!("rgb({}, {}, {}, {}%)", c.r, c.g, c.b, (alpha * 1000.0).round() / 10.0)
    }
}

/// A Typst string literal.
pub fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
