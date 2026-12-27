//! How wide boxes are, and about how high.

use super::{edges, Emitter};
use crate::boxes::{BoxNode, ImageBox, Item, Kind};
use crate::breaks;
use crate::style::{whole, Display, Float, Len, Position, Style};
use crate::table::{preferred, Spec};

impl Emitter<'_> {
    /// The narrowest and the preferred border-box width of a box.
    pub(super) fn intrinsic(&self, node: &BoxNode) -> (f32, f32) {
        if let Some(known) = node.intrinsic.get() {
            return known;
        }
        let result = self.measure(node);
        node.intrinsic.set(Some(result));
        result
    }

    pub(super) fn measure(&self, node: &BoxNode) -> (f32, f32) {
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
                let spacing = grid.spacing_total();
                let words = |caption: &BoxNode| self.outer(caption).0 - extra;
                let caption = table.captions.iter().map(words).fold(0.0, f32::max);
                let min = (min + spacing).max(caption);
                (min, (max.max(grid.wanted) + spacing).max(min))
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
    pub(super) fn outer(&self, node: &BoxNode) -> (f32, f32) {
        let (min, max) = self.intrinsic(node);
        let margin = |i: usize| node.style.margin[i].and_then(Len::fixed).unwrap_or(0.0);
        let extra = margin(1) + margin(3);
        (min + extra, max + extra)
    }

    pub(super) fn measure_flow(&self, kids: &[BoxNode]) -> (f32, f32) {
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

    pub(super) fn measure_inline(&self, items: &[Item], s: &Style) -> (f32, f32) {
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
                    if style.break_all {
                        let letters =
                            text.chars().map(|c| self.text_width(c.encode_utf8(&mut [0; 4]), style));
                        min = letters.fold(min.max(word), f32::max);
                        word = 0.0;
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
    pub(super) fn text_width(&self, text: &str, style: &Style) -> f32 {
        self.faces.measure(text, style).round()
    }

    /// Used border-box width, and left offset, of a box in normal flow.
    pub(super) fn block_width(&self, node: &BoxNode, avail: f32) -> (f32, f32) {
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
    pub(super) fn constrain(&self, node: &BoxNode, avail: f32, auto: f32) -> f32 {
        let s = &node.style;
        if matches!(node.kind, Kind::Image(_)) {
            return auto;
        }
        let edges = edges(s, avail);
        let extra = edges[1] + edges[3];
        let border_box = |len: Len| {
            let px = len.resolve(avail);
            if s.border_box {
                px.max(extra)
            } else {
                px + extra
            }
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
    pub(super) fn fit(&self, node: &BoxNode, avail: f32, room: f32) -> f32 {
        let (min, max) = self.intrinsic(node);
        self.constrain(node, avail, max.min(min.max(room)))
    }

    /// About how high a box is, without finding out how its lines break.
    pub(super) fn rough_height(&self, node: &BoxNode, width: f32) -> f32 {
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
                    [0, 2]
                        .map(|i| k.style.margin[i].and_then(Len::fixed).unwrap_or(0.0))
                        .iter()
                        .sum::<f32>()
                };
                kids.iter().map(|k| self.rough_height(k, inner) + margins(k)).sum()
            }
            Kind::Flex(kids) if s.box_vertical => kids.iter().map(|k| self.rough_height(k, inner)).sum(),
            Kind::Flex(kids) => {
                let slots = self.slots(kids, inner).0;
                let heights =
                    kids.iter().zip(&slots).map(|(kid, slot)| self.rough_height(kid, slot.width));
                heights.fold(0.0, f32::max)
            }
            Kind::Table(table) => {
                let grid = self.grid(node, table);
                let captions = table.captions.iter().map(|c| self.rough_height(c, inner));
                let rows = self.rough_rows(table, &grid, &grid.widths(inner, s.rtl));
                captions.chain(rows).sum()
            }
            Kind::Image(image) => self.image_size(image, s, inner).1,
        };
        content.max(s.height.and_then(Len::fixed).unwrap_or(0.0)) + edges[0] + edges[2]
    }

    /// How far a box and what is in it reach to the right, from the left edge of the
    /// box around it.
    pub(super) fn reach(&self, node: &BoxNode, avail: f32, in_line: bool) -> f32 {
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

    /// The size of an image's content box: CSS size, else natural size, within the
    /// limits and keeping proportions.
    pub(super) fn image_size(&self, image: &ImageBox, s: &Style, avail: f32) -> (f32, f32) {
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
}
