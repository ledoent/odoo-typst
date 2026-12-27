//! Width solving and Typst code generation.
//!
//! Every width is decided here, from the box tree and real text widths, the way
//! the old WebKit decides it. Typst gets boxes of known width and does what it is
//! good at: breaking lines, stacking them, splitting pages, writing the PDF.
//!
//! Text only ever reaches Typst as an escaped string literal in code mode, so
//! nothing in a report can be read as markup or run as code.

mod blocks;
mod flex;
mod inline;
mod table;
mod widths;

use std::collections::HashMap;
use std::fmt::Write;

use crate::boxes::BoxNode;
use crate::fonts::Faces;
use crate::style::{Color, Style};

/// Helpers the generated code calls.
pub const PRELUDE: &str = include_str!("prelude.typ");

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
    /// How many blocks beside floats this is in.
    beside: usize,
}

impl<'a> Emitter<'a> {
    pub fn new(faces: &'a Faces<'a>, scale: f32, page_digits: usize) -> Self {
        let (styles, fixed) = Default::default();
        Self {
            faces,
            scale,
            styles,
            fixed,
            document: 0,
            page_digits,
            page_height: 0.0,
            container: Container::default(),
            parent_height: None,
            marker: None,
            slack: 0.0,
            natural: false,
            beside: 0,
        }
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
        format!("let room = {}\n{}{}", self.pt(height), self.fixed.concat(), flowed.code)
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
}

/// Padding plus border per side.
fn edges(s: &Style, avail: f32) -> [f32; 4] {
    std::array::from_fn(|i| s.padding[i].resolve(avail) + s.border[i].used())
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
