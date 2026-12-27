//! Renders small documents, for the tests to look where things end up on the page.
//!
//! Only Typst's embedded fonts are used, so results do not depend on the machine.
#![allow(dead_code)] // no test uses all of it

use odoo_typst::fonts::FontLibrary;
use odoo_typst::renderer::{Layout, Renderer};
use odoo_typst::types::{Document, PaperFormat, RenderRequest};
use typst::layout::{Frame, FrameItem, Point};

/// One CSS pixel is 0.75pt, on a page 400 by 400 pixels with no margins.
pub fn paper() -> PaperFormat {
    PaperFormat {
        format: "custom".into(),
        page_width: 400.0 / 96.0 * 25.4 + 1e-6,
        page_height: 400.0 / 96.0 * 25.4,
        margin_top: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        margin_right: 0.0,
        header_spacing: 0.0,
        dpi: 96.0,
        disable_shrinking: true,
        ..PaperFormat::default()
    }
}

#[derive(Debug, Clone)]
pub struct Text {
    pub page: usize,
    /// Left end and baseline, in CSS pixels.
    pub x: f64,
    pub y: f64,
    pub right: f64,
    pub text: String,
}

#[derive(Default)]
pub struct Output {
    pub texts: Vec<Text>,
    /// (page, x, y, width, height)
    pub images: Vec<(usize, f64, f64, f64, f64)>,
    /// The same for lines and boxes.
    pub shapes: Vec<(usize, f64, f64, f64, f64)>,
    pub pages: usize,
    pub warnings: Vec<String>,
}

impl Output {
    pub fn find(&self, text: &str) -> &Text {
        self.texts
            .iter()
            .find(|t| t.text.contains(text))
            .unwrap_or_else(|| panic!("{text:?} not in {:#?}", self.texts))
    }
    pub fn all(&self) -> String {
        self.texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("|")
    }
}

pub fn walk(frame: &Frame, at: Point, page: usize, out: &mut Output) {
    let px = |pt: typst::layout::Abs| pt.to_pt() / 0.75;
    for (offset, item) in frame.items() {
        let p = at + *offset;
        match item {
            FrameItem::Group(group) => {
                let shift = Point::new(group.transform.tx, group.transform.ty);
                walk(&group.frame, p + shift, page, out);
            }
            FrameItem::Text(t) => out.texts.push(Text {
                page,
                x: px(p.x),
                y: px(p.y),
                right: px(p.x + t.width()),
                text: t.text.to_string(),
            }),
            FrameItem::Image(_, size, _) => {
                out.images.push((page, px(p.x), px(p.y), px(size.x), px(size.y)));
            }
            FrameItem::Shape(shape, _) => {
                let size = shape.geometry.bbox(None).size();
                out.shapes.push((page, px(p.x), px(p.y), px(size.x), px(size.y)));
            }
            _ => {}
        }
    }
}

pub const BASE: &str = "*{box-sizing:border-box} body{margin:0;line-height:20px}";
pub const LINKS: &str =
    "<link rel='stylesheet' href='/base.css'><link rel='stylesheet' href='/test.css'>";

pub fn request(bodies: &[&str], css: &str) -> RenderRequest {
    RenderRequest {
        documents: bodies
            .iter()
            .map(|b| Document { body: format!("{LINKS}{b}"), header: None, footer: None })
            .collect(),
        stylesheets: [("/base.css", BASE), ("/test.css", css)]
            .map(|(address, css)| (address.to_string(), css.to_string()))
            .into(),
        paperformat: paper(),
    }
}

pub fn run(req: &RenderRequest) -> Output {
    let renderer = Renderer::new(FontLibrary::new(&[], false).unwrap());
    let Layout { document, warnings, .. } = renderer.layout(req).unwrap_or_else(|e| panic!("{e:#}"));
    let mut out = Output { pages: document.pages().len(), warnings, ..Output::default() };
    for (n, page) in document.pages().iter().enumerate() {
        walk(&page.frame, Point::zero(), n + 1, &mut out);
    }
    out
}

pub fn render(body: &str, css: &str) -> Output {
    run(&request(&[body], css))
}

pub fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.6
}
