use std::collections::HashMap;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct RenderRequest {
    /// One entry per record. Each starts on a new page, with its own header,
    /// footer and page numbers.
    pub documents: Vec<Document>,
    /// Compiled stylesheets, by the address the pages' `<link>`s have for them.
    #[serde(default)]
    pub stylesheets: HashMap<String, String>,
    #[serde(default)]
    pub paperformat: PaperFormat,
}

#[derive(Debug, Deserialize)]
/// Body, header and footer are separate pages, as in wkhtmltopdf: each has only the
/// styles it links to or carries itself.
pub struct Document {
    pub body: String,
    pub header: Option<String>,
    pub footer: Option<String>,
}

/// The fields of `report.paperformat`, with the same names and units.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PaperFormat {
    pub format: String,
    pub orientation: String,
    /// Millimetres, used when `format` is `custom`.
    pub page_width: f64,
    pub page_height: f64,
    pub margin_top: f64,
    pub margin_bottom: f64,
    pub margin_left: f64,
    pub margin_right: f64,
    pub header_spacing: f64,
    pub header_line: bool,
    pub dpi: f64,
    pub disable_shrinking: bool,
}

impl Default for PaperFormat {
    fn default() -> Self {
        Self {
            format: "A4".into(),
            orientation: "Portrait".into(),
            page_width: 0.0,
            page_height: 0.0,
            margin_top: 40.0,
            margin_bottom: 20.0,
            margin_left: 7.0,
            margin_right: 7.0,
            header_spacing: 35.0,
            header_line: false,
            dpi: 90.0,
            disable_shrinking: false,
        }
    }
}
