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
    pub(super) left: (f32, String),
    pub(super) right: (f32, String),
    pub(super) items: Vec<(f32, String, String)>,
    pub(super) gap: f32,
    pub(super) break_before: bool,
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
    pub(super) fn solid(&mut self, node: &BoxNode, width: f32, avail: f32) -> Option<Solid> {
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
        let inner_height =
            fixed_height.map(|h| if s.border_box { (h - edges[0] - edges[2]).max(0.0) } else { h });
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

    pub(super) fn float(&mut self, node: &BoxNode, avail: f32, stack: &mut Stack) {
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

    pub(super) fn close_band(&mut self, stack: &mut Stack) {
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

/// Whether a block draws nothing and only positions its children.
pub(super) fn is_transparent(s: &Style) -> bool {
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
