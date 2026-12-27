//! Flex rows and columns, the old `-webkit-box` ones.

use super::Emitter;
use crate::boxes::BoxNode;
use crate::style::{Items, Pack, Style};

/// The place of a box in a flex row: its margins, and the width between them.
pub(super) struct Slot {
    pub(super) left: f32,
    pub(super) width: f32,
    pub(super) right: f32,
    min: f32,
    flex: f32,
}

impl Emitter<'_> {
    /// How a row of `width` is shared out, and what is left over.
    pub(super) fn slots(&self, kids: &[BoxNode], width: f32) -> (Vec<Slot>, f32) {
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
        let autos: usize =
            kids.iter().map(|k| [1, 3].iter().filter(|&&i| k.style.margin[i].is_none()).count()).sum();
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
        (slots, remaining.max(0.0))
    }

    pub(super) fn flex(&mut self, kids: &[BoxNode], s: &Style, width: f32) -> String {
        if s.box_vertical {
            return self.flex_column(kids, s, width);
        }
        let (slots, spare) = self.slots(kids, width);
        let mut columns = Vec::new();
        let mut cells = String::new();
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
            // Its own margins count, but those of its content that reach outside it are lost:
            // that is what the old engine does.
            match self.boxed(kid, slot.left, slot.width, width, false) {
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

    pub(super) fn flex_column(&mut self, kids: &[BoxNode], s: &Style, width: f32) -> String {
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
            out.extend(self.boxed(kid, x, w, width, false));
            out.push('\n');
        }
        out
    }
}
