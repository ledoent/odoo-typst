//! Boxes below each other: margins, floats, positions, and what is drawn around them.

use std::fmt::Write;

use super::{edges, paint, Container, Emitter};
use crate::boxes::{BoxNode, Kind};
use crate::style::{Color, Display, Float, Len, Position, Shadow, Style};

/// Collapsing vertical margins: the largest positive plus the smallest negative.
#[derive(Clone, Copy, Default)]
pub(super) struct Margin {
    pub(super) pos: f32,
    pub(super) neg: f32,
}

impl Margin {
    pub(super) fn add(&mut self, px: f32) {
        self.pos = self.pos.max(px);
        self.neg = self.neg.min(px);
    }
    pub(super) fn join(&mut self, other: Margin) {
        self.add(other.pos);
        self.add(other.neg);
    }
    pub(super) fn value(self) -> f32 {
        self.pos + self.neg
    }
}

pub(super) struct Part {
    pub(super) gap: f32,
    pub(super) break_before: bool,
    /// Drawn without taking space, like an absolutely positioned box.
    pub(super) overlay: bool,
    pub(super) code: String,
}

/// Floats that are still open, and what flows beside them.
pub(super) struct Band {
    /// The floats on either side, with their widths, in the order they come in.
    pub(super) left: Vec<(f32, String)>,
    pub(super) right: Vec<(f32, String)>,
    pub(super) items: Vec<(f32, String, String)>,
    pub(super) gap: f32,
    pub(super) break_before: bool,
}

/// How deep blocks beside floats may be in each other. Every level is laid out twice, narrow
/// and wide.
const MAX_BESIDE: usize = 4;

impl Band {
    fn width(&self, side: Float) -> f32 {
        let floats = if side == Float::Left { &self.left } else { &self.right };
        floats.iter().map(|(width, _)| width).sum()
    }
}

/// Block formatting state: one stack of boxes with collapsing margins.
#[derive(Default)]
pub(super) struct Stack {
    pub(super) width: f32,
    pub(super) parts: Vec<Part>,
    pub(super) margin: Margin,
    /// The margin above the first box, kept apart because it may belong to the
    /// parent instead.
    pub(super) first_margin: Option<Margin>,
    pub(super) break_next: bool,
    pub(super) band: Option<Band>,
    /// The next box goes below the floats of the band.
    pub(super) clears: bool,
}

pub(super) struct Flowed {
    pub(super) code: String,
    pub(super) top: Margin,
    pub(super) bottom: Margin,
    pub(super) empty: bool,
    /// Page breaks asked for by the first and the last box inside.
    pub(super) breaks: (bool, bool),
}

#[derive(Default)]
pub(super) struct Solid {
    pub(super) args: String,
    pub(super) body: String,
    pub(super) min_height: Option<f32>,
    pub(super) shift: Option<(f32, f32)>,
    /// By which shares of its own size to move it.
    pub(super) translate: Option<(Len, Len)>,
    /// With the radius of the box, and how opaque it is.
    pub(super) shadow: Option<(Shadow, f32, f32)>,
    pub(super) hidden: bool,
    /// Not to be broken across pages if it fits on one.
    pub(super) whole: bool,
    /// May be higher than a page, so nothing may keep it in one piece.
    pub(super) long: bool,
    /// Margins of the content that reach outside the box.
    pub(super) top: Margin,
    pub(super) bottom: Margin,
    pub(super) breaks: (bool, bool),
}

impl Emitter<'_> {
    /// Lay out a list of boxes; margins at the ends are handed back.
    pub(super) fn contents(&mut self, kids: &[BoxNode], width: f32) -> Flowed {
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

    pub(super) fn flow(&mut self, kids: &[BoxNode], x: f32, width: f32, stack: &mut Stack) {
        for kid in kids {
            let s = kid.style.clone();
            // Typst draws a placed box on one page. What would run off that is better in the
            // wrong place than lost.
            let runs_off = |own: f32| self.rough_height(kid, own) > self.page_height;
            if s.position == Position::Fixed
                || s.position == Position::Absolute && !runs_off(self.fit(kid, width, width))
            {
                self.positioned(kid, x, width, stack);
                continue;
            }
            if s.float != Float::None {
                self.float(kid, x, width, stack);
                continue;
            }
            if s.clear {
                match &kid.kind {
                    Kind::Flow(inner) if inner.is_empty() => self.close_band(stack),
                    _ => stack.clears = stack.band.is_some(),
                }
            }
            stack.break_next |= s.break_before;
            let margin = |i: usize| s.margin[i].map_or(0.0, |m| m.resolve(width));
            stack.margin.add(margin(0));

            let known = matches!(s.height, Some(Len::Pct(_))) && self.parent_height.is_some();
            if let (Kind::Flow(inner), true) = (&kid.kind, s.is_transparent() && !known) {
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
    pub(super) fn leaf(&mut self, node: &BoxNode, x: f32, avail: f32, stack: &mut Stack) {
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
        let clears = std::mem::take(&mut stack.clears) && !stack.break_next;
        if let Some(band) = stack.band.as_mut().filter(|_| clears) {
            // Its margin does not add to the height of the floats.
            band.items.push((stack.margin.value(), "false".to_string(), wide_code));
            stack.margin = bottom;
            stack.break_next = wide.breaks.1;
            return self.close_band(stack);
        }
        if let Some(band) = &stack.band {
            let (left, right) = (band.width(Float::Left), band.width(Float::Right));
            let start = x.max(left);
            let room = (x + avail).min(stack.width - right) - start;
            let (min, _) = self.outer(node);
            if min <= room && self.beside < MAX_BESIDE {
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
                let fixed = self.fixed.len();
                self.beside += 1;
                let narrow = self.solid(node, narrow_width, room);
                self.beside -= 1;
                self.fixed.truncate(fixed); // they were added with the wide one
                self.marker = used;
                let narrow = narrow
                    .map_or(String::new(), |n| self.at(start - left + narrow_offset, narrow_width, &n));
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

    pub(super) fn at(&self, x: f32, width: f32, solid: &Solid) -> String {
        let (x, w) = (self.pt(x), self.pt(width));
        let args = &solid.args;
        let make = match solid.min_height {
            Some(h) if solid.long => format!("least({}, breakable: true, ", self.pt(h)),
            Some(h) => format!("least({}{}, ", self.pt(h), self.may_break(h)),
            None if solid.whole => "whole(room, ".to_string(),
            None => "at(".to_string(),
        };
        let mut code = format!("{make}{x}, {w}{args}, {{\n{}}})", solid.body);
        if let Some((shadow, radius, opacity)) = solid.shadow {
            code = self.shaded(code, &x, width, shadow, radius, opacity);
        }
        if let Some((dx, dy)) = solid.translate.filter(|_| !solid.long) {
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
    pub(super) fn shaded(
        &self,
        code: String,
        x: &str,
        width: f32,
        s: Shadow,
        radius: f32,
        opacity: f32,
    ) -> String {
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

    pub(super) fn wrap(&self, mut code: String, solid: &Solid) -> String {
        if let Some((dx, dy)) = solid.shift {
            let (dx, dy, back_x, back_y) = (self.pt(dx), self.pt(dy), self.pt(-dx), self.pt(-dy));
            code = match solid.long {
                // `move` would keep it in one piece.
                true => format!("pad(left: {dx}, right: {back_x}, {{ v({dy})\n{code}\nv({back_y}) }})"),
                false => format!("move(dx: {dx}, dy: {dy}, {code})"),
            };
        }
        if solid.hidden {
            code = format!("hide({code})");
        }
        code
    }

    /// The argument that lets a box of this height go on on the next page.
    pub(super) fn may_break(&self, height: f32) -> &'static str {
        if height > self.page_height / 2.0 {
            ", breakable: true"
        } else {
            ""
        }
    }

    /// A box with everything that belongs inside its border. `None` when it has
    /// neither content nor size.
    pub(super) fn solid(&mut self, node: &BoxNode, width: f32, avail: f32) -> Option<Solid> {
        let s = node.style.clone();
        let mut solid = Solid::default();
        let mut fixed_height = match s.height.filter(|_| !std::mem::take(&mut self.natural)) {
            Some(Len::Pct(p)) => self.parent_height.map(|h| (h * p / 100.0).trunc()),
            other => other.and_then(Len::fixed),
        };
        let mut min_height = s.min_height.and_then(Len::fixed).filter(|h| *h > 0.0);
        let block = !matches!(node.kind, Kind::Table(_) | Kind::Image(_));
        let moved = s.position == Position::Relative || s.translate != (Len::ZERO, Len::ZERO);
        let has_break = node.has_page_break();
        if block && (fixed_height.is_some() || min_height.is_some() || moved) {
            solid.long = has_break || self.rough_height(node, width) > self.page_height / 2.0;
        }
        if solid.long && !(s.clip && fixed_height.is_some_and(|h| h <= self.page_height)) {
            // What runs out of a box of a given height ends with the page here, so this one
            // grows with its content.
            min_height = fixed_height.take().or(min_height).filter(|_| !has_break);
        }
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
        let inner_height =
            fixed_height.map(|h| if s.border_box { (h - edges[0] - edges[2]).max(0.0) } else { h });
        // Typst repeats an inset on each page a block goes on to. Padding is there once.
        let split = fixed_height.is_none() && block;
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
                empty = table.rows.is_empty() && table.captions.is_empty();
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
        let outer = |h: f32| if s.border_box { h } else { h + edges[0] + edges[2] };
        let height = fixed_height.map(outer);
        solid.min_height = min_height.filter(|_| height.is_none()).map(outer);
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
        // Half the box is as round as it gets.
        let most = (width / 2.0).min(height.map_or(f32::INFINITY, |h| h / 2.0));
        let radius = s.radius.map(|r| r.resolve(width).min(most));
        if radius.iter().any(|r| *r > 0.0) {
            let names = ["top-left", "top-right", "bottom-right", "bottom-left"];
            let corners = names.iter().zip(radius).map(|(name, r)| format!("{name}: {}", self.pt(r)));
            let _ = write!(args, ", radius: ({})", corners.collect::<Vec<_>>().join(", "));
        }
        // A table that runs into its row count would otherwise never fit.
        if let Some(h) = height.filter(|_| block) {
            let clip = if s.clip { ", clip: true" } else { "" };
            let _ = write!(args, ", height: {}, breakable: false{clip}", self.pt(h));
        } else {
            solid.whole = s.break_inside_avoid && !node.has_page_break();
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
        solid.shadow = s.shadow.map(|shadow| (shadow, radius[0], s.opacity));
        // Content taller than a fixed height runs over the edge, and does not push
        // what follows down.
        solid.body = match height {
            Some(_) if block => {
                format!("over({}, {{\n{body}}})\n", self.pt(inner))
            }
            _ => body,
        };
        Some(solid)
    }

    pub(super) fn sides(&self, [top, right, bottom, left]: [f32; 4]) -> String {
        format!(
            "(top: {}, right: {}, bottom: {}, left: {})",
            self.pt(top),
            self.pt(right),
            self.pt(bottom),
            self.pt(left)
        )
    }

    /// A bullet or number before a box that is `room` wide and starts at `x`.
    pub(super) fn marker(&mut self, marker: &str, style: &Style, x: f32, room: f32) -> String {
        let gap = 0.5 * style.font_size;
        let dx = if style.rtl { x + room + gap } else { x - self.faces.measure(marker, style) - gap };
        let text = self.text(marker, style, (0.0, 0.0));
        format!("place(left, dx: {}, {text})\n", self.pt(dx))
    }

    /// `x` and `room` say where it would be without a position.
    pub(super) fn positioned(&mut self, node: &BoxNode, x: f32, room: f32, stack: &mut Stack) {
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
                format!(
                    "place(top + left, dx: {}, dy: {}, {body})",
                    self.pt(dx),
                    self.pt(edge[0] + top + margin(0))
                )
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

    /// `x` and `avail` say where the box around it is.
    pub(super) fn float(&mut self, node: &BoxNode, x: f32, avail: f32, stack: &mut Stack) {
        let s = node.style.clone();
        let clears = std::mem::take(&mut stack.clears) || s.clear;
        if clears || stack.band.as_ref().is_some_and(|b| !b.items.is_empty()) {
            self.close_band(stack);
        }
        let margin = |i: usize| s.margin[i].map_or(0.0, |m| m.resolve(avail));
        let width = self.fit(node, avail, avail - margin(3) - margin(1));
        let Some(mut solid) = self.solid(node, width, avail) else {
            return;
        };
        // A float keeps its content's margins to itself.
        let top = margin(0) + std::mem::take(&mut solid.top).value();
        let bottom = margin(2) + std::mem::take(&mut solid.bottom).value();
        // The first one starts at the edge of the box around it, and others next to that.
        let edge = |stack: &Stack| {
            let taken = |side| stack.band.as_ref().map_or(0.0, |band| band.width(side));
            let outside = if s.float == Float::Left { x } else { stack.width - x - avail };
            ((outside - taken(s.float)).max(0.0), taken(Float::Left) + taken(Float::Right))
        };
        let outer = margin(3) + width + margin(1);
        let (mut outside, taken) = edge(stack);
        if stack.band.is_some() && taken + outside + outer > stack.width {
            self.close_band(stack);
            outside = edge(stack).0;
        }
        let before = if s.float == Float::Left { outside } else { 0.0 };
        let outer = outer + outside;
        let body = self.at(before + margin(3), width, &solid);
        let code = format!("{{ {}{body}\n{} }}", self.gap(top, false), self.gap(bottom, false));
        if stack.band.is_none() {
            stack.band = Some(Band {
                left: Vec::new(),
                right: Vec::new(),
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
        let band = stack.band.as_mut().expect("set above");
        if s.float == Float::Left {
            band.left.push((outer, code));
        } else {
            // The next float to the right goes left of the ones before it.
            band.right.insert(0, (outer, code));
        }
    }

    /// Floats next to each other.
    fn row(&self, floats: Vec<(f32, String)>) -> String {
        if floats.is_empty() {
            return "none".to_string();
        }
        let (widths, codes): (Vec<_>, Vec<_>) =
            floats.into_iter().map(|(width, code)| (self.pt(width), code)).unzip();
        format!("grid(columns: ({},), {})", widths.join(", "), codes.join(", "))
    }

    pub(super) fn close_band(&mut self, stack: &mut Stack) {
        let Some(band) = stack.band.take() else { return };
        let (left, right) = (band.width(Float::Left), band.width(Float::Right));
        let middle = (stack.width - left - right).max(0.0);
        let columns = format!("({}, {}, {})", self.pt(left), self.pt(middle), self.pt(right));
        let items = band.items.into_iter().fold(String::new(), |mut out, (gap, narrow, wide)| {
            let narrow = if narrow.is_empty() { "none" } else { &narrow };
            let _ = writeln!(out, "({}, {narrow}, {wide}),", self.pt(gap));
            out
        });
        let (left, right) = (self.row(band.left), self.row(band.right));
        let code = format!("beside({columns}, {left}, {right}, ({items}))");
        stack.parts.push(Part { gap: band.gap, break_before: band.break_before, overlay: false, code });
    }

    /// A box whose vertical margins do not collapse with anything outside.
    pub(super) fn boxed(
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
}
