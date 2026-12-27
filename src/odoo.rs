//! Odoo paper formats, turned into page geometry the way wkhtmltopdf does it.

use crate::types::PaperFormat;

const MM: f64 = 72.0 / 25.4;

/// Millimetres, for the values `report.paperformat.format` can take.
const SIZES: &[(&str, f64, f64)] = &[
    ("A0", 841.0, 1189.0),
    ("A1", 594.0, 841.0),
    ("A2", 420.0, 594.0),
    ("A3", 297.0, 420.0),
    ("A4", 210.0, 297.0),
    ("A5", 148.0, 210.0),
    ("A6", 105.0, 148.0),
    ("A7", 74.0, 105.0),
    ("A8", 52.0, 74.0),
    ("A9", 37.0, 52.0),
    ("B0", 1000.0, 1414.0),
    ("B1", 707.0, 1000.0),
    ("B2", 500.0, 707.0),
    ("B3", 353.0, 500.0),
    ("B4", 250.0, 353.0),
    ("B5", 176.0, 250.0),
    ("B6", 125.0, 176.0),
    ("B7", 88.0, 125.0),
    ("B8", 62.0, 88.0),
    ("B9", 33.0, 62.0),
    ("B10", 31.0, 44.0),
    ("C5E", 163.0, 229.0),
    ("Comm10E", 105.0, 241.0),
    ("DLE", 110.0, 220.0),
    ("Executive", 190.5, 254.0),
    ("Folio", 210.0, 330.0),
    ("Ledger", 431.8, 279.4),
    ("Legal", 215.9, 355.6),
    ("Letter", 215.9, 279.4),
    ("Tabloid", 279.4, 431.8),
];

/// Everything in points, except `viewport` in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Page {
    pub width: f64,
    pub height: f64,
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
    /// Where the header starts, from the top of the page.
    pub header_top: f64,
    /// Points per CSS pixel.
    pub scale: f64,
    /// The width the page is laid out at.
    pub viewport: f64,
    /// Whether to draw content that is wider than that smaller, to make it fit.
    pub shrink: bool,
}

pub fn page(pf: &PaperFormat) -> Result<Page, String> {
    let (mut w, mut h) = if pf.format.eq_ignore_ascii_case("custom") {
        if pf.page_width <= 0.0 || pf.page_height <= 0.0 {
            return Err("a custom paper format needs a page width and height".into());
        }
        (pf.page_width, pf.page_height)
    } else {
        SIZES
            .iter()
            .find(|(name, ..)| name.eq_ignore_ascii_case(&pf.format))
            .map(|(_, w, h)| (*w, *h))
            .ok_or_else(|| format!("unknown paper format {:?}", pf.format))?
    };
    if pf.orientation.eq_ignore_ascii_case("landscape") {
        (w, h) = (h, w);
    }
    let content = w - pf.margin_left - pf.margin_right;
    if content <= 0.0 || h - pf.margin_top - pf.margin_bottom <= 0.0 {
        return Err("the page margins leave no room for content".into());
    }
    // Measured on wkhtmltopdf 0.12.6.1 (patched Qt), the version Odoo asks for:
    // "smart shrinking" lays a page out a quarter wider than its DPI says, and
    // `--zoom` has no effect on the result.
    let dpi = if pf.dpi > 0.0 { pf.dpi } else { 96.0 };
    let per_inch = if pf.disable_shrinking { dpi } else { dpi * 1.25 };
    let viewport = (content / 25.4 * per_inch).floor();
    if viewport < 1.0 {
        return Err("the page is too narrow for its margins".into());
    }
    Ok(Page {
        width: w * MM,
        height: h * MM,
        top: pf.margin_top * MM,
        bottom: pf.margin_bottom * MM,
        left: pf.margin_left * MM,
        right: pf.margin_right * MM,
        header_top: (pf.margin_top - pf.header_spacing) * MM,
        scale: content * MM / viewport,
        viewport,
        shrink: !pf.disable_shrinking,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letter() -> PaperFormat {
        PaperFormat {
            format: "Letter".into(),
            margin_top: 52.0,
            margin_bottom: 32.0,
            margin_left: 0.0,
            margin_right: 0.0,
            header_spacing: 52.0,
            ..PaperFormat::default()
        }
    }

    #[test]
    fn scale_matches_wkhtmltopdf() {
        // 16px text came out of wkhtmltopdf at these sizes.
        let page_90 = page(&letter()).unwrap();
        assert_eq!(page_90.viewport, 956.0);
        assert!((page_90.scale * 16.0 - 10.2427).abs() < 1e-3);
        let page_96 = page(&PaperFormat { dpi: 96.0, ..letter() }).unwrap();
        assert!((page_96.scale * 16.0 - 9.6).abs() < 1e-3);
        let plain = page(&PaperFormat { disable_shrinking: true, ..letter() }).unwrap();
        assert!((plain.scale - 0.8).abs() < 1e-3);
    }

    #[test]
    fn orientation_and_custom_sizes() {
        let p = page(&PaperFormat { orientation: "Landscape".into(), ..letter() }).unwrap();
        assert!((p.width - 792.0).abs() < 0.01);
        let custom = PaperFormat { format: "custom".into(), ..letter() };
        assert!(page(&custom).is_err());
        let custom = PaperFormat { page_width: 100.0, page_height: 150.0, ..custom };
        assert!((page(&custom).unwrap().height - 425.2).abs() < 0.01);
    }

    #[test]
    fn nonsense_is_an_error_not_a_guess() {
        assert!(page(&PaperFormat { format: "A99".into(), ..letter() }).is_err());
        assert!(page(&PaperFormat { margin_left: 300.0, ..letter() }).is_err());
        // Less than a pixel is left.
        assert!(page(&PaperFormat { margin_left: 215.8, ..letter() }).is_err());
    }
}
