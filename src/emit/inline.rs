//! Lines of text, and the images and boxes in them.

use std::fmt::Write;
use std::rc::Rc;

use super::{edges, literal, paint, Emitter, HAIRLINE};
use crate::boxes::{BoxNode, ImageBox, Item, Kind};
use crate::breaks;
use crate::style::{Align, Len, LineHeight, Style, VAlign};

impl Emitter<'_> {
    pub(super) fn inline(&mut self, items: &[Item], s: &Style, width: f32) -> String {
        let marker = self.marker.take();
        // A line fits on a page if its letters do: the space below them may stick out.
        // So it goes between the lines, and after the last one.
        let plain = !items.iter().any(|item| matches!(item, Item::Atomic(_)));
        let slack = if plain { self.faces.face(s).below(s) } else { 0.0 };
        let around = std::mem::replace(&mut self.slack, slack);
        // In a line with others a box cannot go on on the next page, so a long one gets a
        // line of its own.
        let mut line = String::new();
        let mut rest = items;
        while let Some(at) = rest.iter().position(|item| self.is_long(item, width)) {
            if at > 0 {
                line.push_str(&self.line(&rest[..at], s, width));
            }
            line.push_str(&self.line(&rest[at..=at], s, width));
            rest = &rest[at + 1..];
        }
        if !rest.is_empty() {
            line.push_str(&self.line(rest, s, width));
        }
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

    /// Whether an item is a box that may be higher than a page.
    fn is_long(&self, item: &Item, width: f32) -> bool {
        matches!(item, Item::Atomic(node) if !matches!(node.kind, Kind::Image(_))
            && self.rough_height(node, self.fit(node, width, width)) > self.page_height / 2.0)
    }

    pub(super) fn line(&mut self, items: &[Item], s: &Style, width: f32) -> String {
        let strut = self.faces.face(s).line_edges(s);
        if let [item @ Item::Atomic(node)] = items {
            // An inline-block filling its line, as Odoo's description cells do.
            // Emitted as a plain block so a long one can still break across pages.
            let own = self.fit(node, width, width);
            let own = if own >= width - 1.0 { width } else { own };
            if (own == width || self.is_long(item, width)) && !matches!(node.kind, Kind::Image(_)) {
                let depth = self.depth(node).unwrap_or(0.0);
                let below = (strut.1 - depth).max(0.0);
                if let Some(code) = self.boxed(node, 0.0, own, width, true) {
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
                        let _ = writeln!(body, "{}", linked(text, href));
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
    pub(super) fn atomic(
        &mut self,
        node: &BoxNode,
        parent: &Style,
        strut: (f32, f32),
        avail: f32,
    ) -> String {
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
    pub(super) fn depth(&self, node: &BoxNode) -> Option<f32> {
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
    pub(super) fn run(
        &mut self,
        text: &str,
        style: &Style,
        strut: (f32, f32),
        width: f32,
        fresh: bool,
    ) -> Vec<String> {
        if style.break_all && style.white_space.wraps() {
            // With a place to break after each letter.
            let text: String = text.chars().flat_map(|c| [c, '\u{200b}']).collect();
            return vec![self.text(&text, style, strut)];
        }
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
                let mut line = String::new();
                let mut used = if fresh && code.is_empty() { 0.0 } else { f32::INFINITY };
                for c in piece.chars() {
                    let wide = self.faces.measure(c.encode_utf8(&mut [0; 4]), style);
                    if used + wide > width {
                        if !line.is_empty() {
                            code.push(self.unbroken(&std::mem::take(&mut line), style, strut));
                        }
                        code.push("linebreak()".into());
                        used = 0.0;
                    }
                    line.push(c);
                    used += wide;
                }
                code.push(self.unbroken(&line, style, strut));
            }
        }
        if !plain.is_empty() {
            code.push(self.text(&plain, style, strut));
        }
        code
    }

    /// The boxes of a word in a text from right to left. Typst takes a box for a sign without
    /// a direction and would move it, so a mark next to it says how its text is read.
    pub(super) fn in_order(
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
    pub(super) fn unbroken(&mut self, text: &str, style: &Style, strut: (f32, f32)) -> String {
        let width = self.pt(self.faces.measure(text, style) + 0.1);
        format!("box(width: {width}, {})", self.text(text, style, strut))
    }

    pub(super) fn text(&mut self, text: &str, style: &Style, strut: (f32, f32)) -> String {
        let mut code = format!("{}({})", self.style(style, strut), literal(text));
        if style.underline {
            code = format!("underline({code})");
        }
        if style.strike {
            code = format!("strike({code})");
        }
        if style.mark.visible() {
            let (above, below) = self.faces.face(style).letters(style);
            code = format!(
                "highlight(fill: {}, top-edge: {}, bottom-edge: {}, {code})",
                paint(style.mark, style.opacity),
                self.pt(above),
                self.pt(-below)
            );
        }
        code
    }

    /// The name of the Typst function that sets text in a style.
    pub(super) fn style(&mut self, style: &Style, strut: (f32, f32)) -> String {
        let face = self.faces.face(style);
        // Every line is at least as high as its block's own text would make it.
        let (top, bottom) = face.line_edges(style);
        let families: Vec<String> = face.families.iter().map(|f| literal(f)).collect();
        let mut code = format!(
            "font: ({},), size: {}, weight: {}, fill: {}, top-edge: {}, bottom-edge: {}",
            families.join(", "),
            self.pt(style.text_size()),
            face.weight,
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

    pub(super) fn image(&mut self, image: &ImageBox, s: &Style, avail: f32) -> String {
        let (w, h) = self.image_size(image, s, avail);
        if w <= 0.0 || h <= 0.0 {
            return String::new();
        }
        if let Some(alt) = &image.alt {
            let mut text = String::new();
            if self.text_width(alt, s) <= w - 2.0 && self.faces.face(s).height(s) <= h {
                let plain =
                    Style { line_height: LineHeight::Normal, valign: VAlign::Baseline, ..s.clone() };
                text = self.text(alt, &plain, (0.0, 0.0));
            }
            // As thin as a viewer can draw it, in light grey.
            return format!(
                "block(width: {}, height: {}, stroke: {HAIRLINE} + rgb(192, 192, 192), {{\n{text}}})\n",
                self.pt(w),
                self.pt(h)
            );
        }
        let fit =
            if image.stretch || s.width.is_some() && s.height.is_some() { "stretch" } else { "contain" };
        let (path, w, h) = (literal(&image.path), self.pt(w), self.pt(h));
        let code = format!("image({path}, width: {w}, height: {h}, fit: \"{fit}\")");
        linked(code, &image.href) + "\n"
    }
}

fn linked(code: String, href: &Option<Rc<str>>) -> String {
    match href {
        Some(url) => format!("link({}, {code})", literal(url)),
        None => code,
    }
}

/// Whether Typst would break inside text without spaces: it does after a hyphen or dash.
pub(super) fn breakable(text: &str) -> bool {
    text.trim_end().contains(['-', '–', '—', '/', '?', '!', '|', '}'])
}
