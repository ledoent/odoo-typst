//! Renders small documents and checks where things end up on the page.
//!
//! Only Typst's embedded fonts are used, so results do not depend on the machine.

use odoo_typst::fonts::FontLibrary;
use odoo_typst::renderer::{Layout, Renderer};
use odoo_typst::types::{Document, PaperFormat, RenderRequest};
use typst::layout::{Frame, FrameItem, Point};

/// One CSS pixel is 0.75pt, on a page 400 by 400 pixels with no margins.
fn paper() -> PaperFormat {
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
struct Text {
    page: usize,
    /// Left end and baseline, in CSS pixels.
    x: f64,
    y: f64,
    right: f64,
    text: String,
}

#[derive(Default)]
struct Output {
    texts: Vec<Text>,
    /// (page, x, y, width, height)
    images: Vec<(usize, f64, f64, f64, f64)>,
    /// The same for lines and boxes.
    shapes: Vec<(usize, f64, f64, f64, f64)>,
    pages: usize,
    warnings: Vec<String>,
}

impl Output {
    fn find(&self, text: &str) -> &Text {
        self.texts
            .iter()
            .find(|t| t.text.contains(text))
            .unwrap_or_else(|| panic!("{text:?} not in {:#?}", self.texts))
    }
    fn all(&self) -> String {
        self.texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("|")
    }
}

fn walk(frame: &Frame, at: Point, page: usize, out: &mut Output) {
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

const BASE: &str = "*{box-sizing:border-box} body{margin:0;line-height:20px}";
const LINKS: &str = "<link rel='stylesheet' href='/base.css'><link rel='stylesheet' href='/test.css'>";

fn request(bodies: &[&str], css: &str) -> RenderRequest {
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

fn run(req: &RenderRequest) -> Output {
    let renderer = Renderer::new(FontLibrary::from_files(&[]));
    let Layout { document, warnings, .. } = renderer.layout(req).unwrap_or_else(|e| panic!("{e:#}"));
    let mut out = Output { pages: document.pages().len(), warnings, ..Output::default() };
    for (n, page) in document.pages().iter().enumerate() {
        walk(&page.frame, Point::zero(), n + 1, &mut out);
    }
    out
}

fn render(body: &str, css: &str) -> Output {
    run(&request(&[body], css))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.6
}

#[test]
fn text_is_never_read_as_typst() {
    // Each of these broke or ran as code in the first version.
    for nasty in [
        "\\#panic(\"x\")",
        "#panic()",
        "`code",
        "```",
        "*a* _b_",
        "$x$",
        "@ref <lab>",
        "// gone",
        "/* gone */",
        "\"quoted\" \\ \\n",
        "= not a heading",
        "- not a list",
        "{ } [ ] ( )",
        "~ -- ---",
        "'it''s'",
        "https://example.com/#a",
    ] {
        let html = format!("<p>{}</p>", nasty.replace('<', "&lt;"));
        let out = render(&html, "");
        let text: String = out.texts.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(text, nasty);
    }
}

#[test]
fn a_footer_does_not_get_the_styles_of_the_body() {
    // OCA's financial reports set the footer's font size in the body's stylesheet, where
    // wkhtmltopdf's footer, a page of its own, never sees it.
    let mut req = request(&["<p>Body</p>"], ".small{font-size:4px !important}");
    req.paperformat.margin_bottom = 20.0;
    let wide = |out: &Output, text| out.find(text).right - out.find(text).x;
    req.documents[0].footer = Some("<p class='small'>Footer</p>".into());
    let normal = wide(&run(&req), "Footer");
    req.documents[0].footer = Some(format!("{LINKS}<p class='small'>Footer</p>"));
    assert!(close(wide(&run(&req), "Footer"), normal / 4.0));
    req.documents[0].footer = Some("<link rel='stylesheet' href='/gone.css'>Footer".into());
    assert_eq!(run(&req).warnings, ["stylesheet not in the request: /gone.css"]);
}

#[test]
fn an_embedded_logo_is_drawn_at_its_css_size() {
    // A 64x32 SVG as Odoo's image_data_uri() gives it.
    let svg = "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI2NCIgaGVpZ2h0PSIzMiI+PHJlY3Qgd2lkdGg9IjY0IiBoZWlnaHQ9IjMyIi8+PC9zdmc+";
    let html = format!("<img class='logo' src='data:image/svg+xml;base64,{svg}'>");
    let out = render(&html, "");
    assert!(close(out.images[0].3, 64.0) && close(out.images[0].4, 32.0), "{:?}", out.images);
    let out = render(&html, ".logo{max-height:16px;max-width:300px}");
    assert!(close(out.images[0].3, 32.0) && close(out.images[0].4, 16.0), "{:?}", out.images);
    assert!(out.warnings.is_empty());
}

#[test]
fn a_colspan_in_the_first_row() {
    let html = "<table style='width:100%'><tr><td colspan='2'>Title</td></tr><tr><td>A</td><td style='text-align:right'>B</td></tr></table>";
    let out = render(html, "table{border-collapse:collapse}td{padding:0}");
    assert!(close(out.find("Title").x, 0.0));
    assert!(close(out.find("B").right, 400.0), "{:?}", out.texts);
}

#[test]
fn alignment_and_padding() {
    let out = render(
        "<div class='box'><p>Right</p></div>",
        ".box{padding:10px 30px}p{margin:0;text-align:right}",
    );
    assert!(close(out.find("Right").right, 370.0));
    let out = render("<p style='text-align:center'>Mid</p>", "");
    let t = out.find("Mid");
    assert!(close((t.x + t.right) / 2.0, 200.0));
}

#[test]
fn margins_collapse() {
    let css = "p{margin:16px 0}.wrap{margin-bottom:30px}";
    let out = render("<p>a</p><p>b</p><div class='wrap'><p>c</p></div><p>d</p>", css);
    let y = |t| out.find(t).y;
    assert!(close(y("b") - y("a"), 36.0), "siblings");
    assert!(close(y("c") - y("b"), 36.0), "through a parent");
    assert!(close(y("d") - y("c"), 50.0), "the larger one wins");
    let out = render("<p>a</p><div class='pad'><p>b</p></div>", "p{margin:16px 0}.pad{padding:4px 0}");
    let y = |t| out.find(t).y;
    assert!(close(y("b") - y("a"), 56.0), "padding keeps them apart: {}", y("b") - y("a"));
}

#[test]
fn a_flex_row_of_equal_columns() {
    // Bootstrap's .row > .col as the autoprefixed report CSS has it.
    let css = ".row{display:-webkit-box}.row>*{width:100%}.col{-webkit-box-flex:1}";
    let out = render("<div class='row'><div class='col'>One</div><div class='col'>Two two</div><div class='col'>Three</div></div>", css);
    assert!(close(out.find("One").x, 0.0));
    assert!((out.find("Two").x - 133.3).abs() < 1.0);
    assert!((out.find("Three").x - 266.6).abs() < 1.0);
}

#[test]
fn an_auto_margin_pushes_a_column_right() {
    let css = ".row{display:-webkit-box}.c5{width:41.66666667%}.ms{margin-left:auto}";
    let out = render("<div class='row'><div class='c5 ms'>Address</div></div>", css);
    assert!((out.find("Address").x - 234.0).abs() < 1.0, "{:?}", out.texts);
}

#[test]
fn a_float_with_text_beside_and_below() {
    let css = "p{margin:0}.f{float:right;width:100px;height:50px;background:#eee}";
    let html =
        "<div class='f'>Total</div><p>one</p><p>two</p><p>three</p><p style='text-align:right'>four</p>";
    let out = render(html, css);
    let total = out.find("Total");
    assert!(close(total.x, 300.0));
    assert!(close(total.y, out.find("one").y), "starts level with the float");
    // The fourth line begins at 60px, under the float, and has the full width.
    assert!(close(out.find("four").right, 400.0));
    assert!(close(out.find("four").y - out.find("one").y, 60.0));
}

#[test]
fn what_follows_a_float_row_clears_it() {
    let css = "p{margin:0}.f{float:right;width:100px;height:50px}.after{clear:both}";
    let out = render("<div class='f'>Total</div><p>one</p><p class='after'>below</p>", css);
    assert!(close(out.find("below").y - out.find("one").y, 50.0));
}

#[test]
fn vertical_align_in_cells() {
    let css = "table{border-collapse:collapse}td{padding:0}.m{vertical-align:middle}.b{vertical-align:bottom}.t{vertical-align:top}";
    let html = "<table><tr><td>a<br>b<br>c</td><td class='t'>top</td><td class='m'>mid</td><td class='b'>bot</td></tr></table>";
    let out = render(html, css);
    assert!(close(out.find("top").y, out.find("a").y));
    assert!(close(out.find("mid").y, out.find("b").y));
    assert!(close(out.find("bot").y, out.find("c").y));
}

#[test]
fn nowrap_text_stays_on_one_line() {
    let css = "div{width:60px}.n{white-space:nowrap}";
    let out = render("<div><span class='n'>INV-draft one two three</span></div>", css);
    let first = out.texts[0].y;
    assert!(out.texts.iter().all(|t| close(t.y, first)), "{:?}", out.texts);
    // Nor does it break between elements, or after a dash.
    let body = "<div class='n'>from <b>10/25 07:19</b> - <b>10/25 08:19</b></div>";
    let out = render(body, css);
    assert!(out.texts.iter().all(|t| close(t.y, out.texts[0].y)), "{:?}", out.texts);
    assert!(close(out.texts[0].x, 0.0));
}

#[test]
fn an_empty_clearfix_ends_a_row_of_floats() {
    // As in the delivery slip, whose table came out beside the order's details.
    let css = "p{margin:0}.f{float:left;width:100px;height:50px}\
        .c::after{display:block;clear:both;content:''}";
    let out = render("<div class='c'><div class='f'>Order</div></div><p>below</p>", css);
    assert!(close(out.find("below").x, 0.0));
    assert!(close(out.find("below").y - out.find("Order").y, 50.0));
}

#[test]
fn a_box_moved_by_half_its_height() {
    let css = "p{margin:0}.o{position:relative;height:200px}\
        .i{position:absolute;top:50%;-webkit-transform:translateY(-50%)}";
    let out = render("<div class='o'><div class='i'><p>one</p><p>two</p></div></div>", css);
    let plain = render("<p>one</p>", css);
    // 40px of text in the middle of 200px.
    assert!(close(out.find("one").y - plain.find("one").y, 80.0), "{:?}", out.texts);
}

#[test]
fn a_shadow_takes_no_room() {
    let css = "p{margin:0}.s{box-shadow:-3px 3px 9px 0 rgba(0,0,0,.5);height:50px}";
    let out = render("<div class='s'><p>one</p></div><p>two</p>", css);
    assert!(close(out.find("one").x, 0.0));
    assert!(close(out.find("two").y - out.find("one").y, 50.0));
}

#[test]
fn a_shadow_lies_under_its_box() {
    // Text above the box, a margin beside it, and one box with nothing else to draw.
    let css = "p{margin:0 0 30px}.s{margin-left:40px;box-shadow:-3px 5px 9px 0 rgba(0,0,0,.5)}";
    for size in ["width:100px;height:50px", "width:100px", ""] {
        let html = format!("<p>one</p><div class='s' style='{size}'>two<br>three</div>");
        let out = render(&html, css);
        let (width, height) = match size {
            "" => (360.0, 40.0),
            "width:100px" => (100.0, 40.0),
            _ => (100.0, 50.0),
        };
        assert!(!out.shapes.is_empty(), "no shadow for {size:?}");
        for (_, x, y, w, h) in &out.shapes {
            assert!(close(x + w / 2.0, 40.0 + width / 2.0 - 3.0), "{size:?} {:?}", out.shapes);
            assert!(close(y + h / 2.0, 50.0 + height / 2.0 + 5.0), "{size:?} {:?}", out.shapes);
        }
    }
    // A box as wide as the page has the same.
    let out = render("<p>one</p><div style='box-shadow:0 0 4px #000'>two</div>", css);
    assert!(!out.shapes.is_empty());
    assert!(out.shapes.iter().all(|(_, _, y, _, h)| close(y + h / 2.0, 60.0)), "{:?}", out.shapes);
}

#[test]
fn a_long_word_is_cut_only_when_asked() {
    let html = "<div>ABCDEFGHIJKLMNOPQRSTUVWXYZ</div>";
    assert_eq!(render(html, "div{width:60px}").texts.len(), 1);
    let out = render(html, "div{width:60px;word-wrap:break-word}");
    assert!(out.texts.len() > 1);
    assert!(out.texts.iter().all(|t| t.right <= 61.0), "{:?}", out.texts);
}

#[test]
fn page_numbers_restart_for_each_record() {
    let tall = "<div style='height:300px'>x</div><div style='height:300px'>y</div>";
    let mut req = request(&[tall, "<p>short</p>"], "");
    for (n, doc) in req.documents.iter_mut().enumerate() {
        doc.header = Some(format!("<div>Head {n}</div>"));
        doc.footer =
            Some("<div>Page <span class='page'></span> of <span class='topage'></span></div>".into());
    }
    req.paperformat.margin_top = 10.0;
    req.paperformat.header_spacing = 10.0;
    req.paperformat.margin_bottom = 10.0;
    let out = run(&req);
    assert_eq!(out.pages, 3);
    let page =
        |n| -> String { out.texts.iter().filter(|t| t.page == n).map(|t| t.text.as_str()).collect() };
    for (n, head, foot) in
        [(1, "Head 0", "Page 1 of 2"), (2, "Head 0", "Page 2 of 2"), (3, "Head 1", "Page 1 of 1")]
    {
        assert!(page(n).contains(head) && page(n).contains(foot), "page {n}: {}", page(n));
    }
    let renderer = Renderer::new(FontLibrary::from_files(&[]));
    let rendered = renderer.render(&req).unwrap();
    assert_eq!(rendered.pages, [2, 1]);
    assert!(rendered.pdf.starts_with(b"%PDF-"));
}

#[test]
fn table_headers_repeat_and_rows_stay_whole() {
    let rows: String = (0..30).map(|n| format!("<tr><td>row {n}<br>more {n}</td></tr>")).collect();
    let html = format!("<table><thead><tr><th>Header</th></tr></thead><tbody>{rows}</tbody></table>");
    let out = render(&html, "table{border-collapse:collapse}td,th{padding:0}");
    assert!(out.pages >= 3);
    assert_eq!(out.texts.iter().filter(|t| t.text == "Header").count(), out.pages);
    for n in 0..30 {
        let find = |t: String| out.texts.iter().find(|x| x.text == t).unwrap().page;
        assert_eq!(find(format!("row {n}")), find(format!("more {n}")));
    }
    // Odoo turns repeating off this way for very long descriptions.
    let html = html.replace("<thead>", "<thead style='display: table-row-group'>");
    let out = render(&html, "");
    assert_eq!(out.texts.iter().filter(|t| t.text == "Header").count(), 1);
}

#[test]
fn page_breaks_work_inside_nested_blocks() {
    let css = ".pad{padding:5px}.new{page-break-before:always}.end{page-break-after:always}";
    let html = "<div class='pad'><div class='pad'><p>one</p><p class='new'>two</p><p class='end'>three</p></div></div><p>four</p>";
    let out = render(html, css);
    assert_eq!(out.pages, 3);
    let page = |t| out.find(t).page;
    assert_eq!((page("one"), page("two"), page("three"), page("four")), (1, 2, 2, 3));
}

#[test]
fn an_unused_page_break_adds_no_page() {
    assert_eq!(render("<p>a</p><p style='page-break-after:always'></p>", "").pages, 1);
}

#[test]
fn a_full_width_inline_block_keeps_the_line_height_of_its_line() {
    // Odoo's description cells: a 16px-high box on a 20px line.
    let css = "table{border-collapse:collapse;width:100%}td{padding:0;vertical-align:top}.d{display:inline-block;width:100%;line-height:16px}";
    let html =
        "<table><tr><td><span class='d'>Desc</span></td><td>Qty</td></tr><tr><td>next</td></tr></table>";
    let out = render(html, css);
    assert!(close(out.find("Desc").y, out.find("Qty").y), "{:?}", out.texts);
    assert!(close(out.find("next").y - out.find("Desc").y, 20.0));
}

#[test]
fn absolute_boxes_and_hidden_text() {
    let css = ".rel{position:relative;height:100px}.abs{position:absolute;top:30px;right:10px;width:50px}.o{opacity:0}.h0{height:0}";
    let out = render(
        "<div class='rel'>in<div class='abs'>abs</div></div><h3 class='o h0'>title</h3><p>after</p>",
        css,
    );
    assert!(close(out.find("abs").x, 340.0));
    assert!(close(out.find("abs").y - out.find("in").y, 30.0), "{:?}", out.texts);
    assert!(!out.all().contains("title"));
}

#[test]
fn lists_have_markers() {
    let out = render(
        "<ol><li>first</li><li>second</li></ol><ul style='list-style:none'><li>bare</li></ul>",
        "",
    );
    assert!(out.all().contains("1.") && out.all().contains("2."));
    assert!(out.find("1.").x < out.find("first").x);
    assert!(close(out.find("1.").y, out.find("first").y));
    assert!(!out.all().contains('•'));
}

#[test]
fn bad_requests_are_errors() {
    let renderer = Renderer::new(FontLibrary::from_files(&[]));
    assert!(renderer.layout(&request(&[], "")).is_err());
    let mut req = request(&["<p>x</p>"], "");
    req.paperformat.format = "A99".into();
    assert!(renderer.layout(&req).is_err());
}

#[test]
fn empty_and_broken_html_still_gives_a_page() {
    for html in
        ["", "<div>", "<table></table>", "<table><tr></tr></table>", "<td>loose</td>", "<p></p></div>"]
    {
        assert_eq!(render(html, "").pages, 1, "{html}");
    }
}

// ── What wkhtmltopdf's engine does differently from a browser ───────────────
// Each of these was measured with wkhtmltopdf 0.12.6.1 (patched Qt).

#[test]
fn margins_of_content_in_a_flex_child_are_lost() {
    let css =
        ".row{display:-webkit-box;margin:10px 0}.row>*{-webkit-box-flex:1}p,h2{margin:0;font-size:16px}";
    let y = |html: &str, text: &str| {
        let out = render(html, css);
        out.find(text).y - out.find("A").y
    };
    let html = "<p>A</p><div class='row'><div><h2 style='margin:30px 0'>B</h2></div></div><p>C</p>";
    assert!(close(y(html, "B"), 30.0), "only the row's own margin: {}", y(html, "B"));
    assert!(close(y(html, "C"), 60.0));
    let html = "<p>A</p><div class='row'><div style='margin:30px 0'>B</div></div><p>C</p>";
    assert!(close(y(html, "B"), 60.0), "the child's own margin counts");
    let html = "<p>A</p><div class='row'><div style='padding-top:1px'><h2 style='margin:30px 0'>B</h2></div></div>";
    assert!(close(y(html, "B"), 61.0), "padding holds the margin in");
}

#[test]
fn the_margin_at_the_top_of_the_page_is_lost() {
    let y = |html: &str| render(html, "p{margin:0}").find("A").y;
    let plain = y("<p>A</p>");
    assert!(close(y("<div><p style='margin-top:40px'>A</p></div>"), plain));
    assert!(close(y("<body style='overflow:hidden'><p style='margin-top:40px'>A</p></body>"), plain));
    assert!(close(y("<p style='padding-top:40px'>A</p>"), plain + 40.0));
}

#[test]
fn a_page_height_of_zero_changes_nothing() {
    let rows: String = (0..30).map(|n| format!("<p>line {n}</p>")).collect();
    let page = |style: &str| format!("<html {style}><body {style}>{rows}</body></html>");
    let (zero, auto) = (render(&page("style='height:0'"), ""), render(&page(""), ""));
    assert_eq!(zero.pages, auto.pages);
    assert_eq!(zero.find("line 29").y, auto.find("line 29").y);
}

#[test]
fn a_fixed_height_does_not_grow_with_its_content() {
    let out = render("<div style='height:10px'><p>a</p><p>b</p></div><p>c</p>", "p{margin:0}");
    assert!(close(out.find("b").y - out.find("a").y, 20.0), "content runs over the edge");
    assert!(close(out.find("c").y - out.find("a").y, 10.0), "what follows does not move");
}

#[test]
fn max_width_does_not_apply_to_tables() {
    let html =
        "<table style='width:100%;max-width:200px'><tr><td>a</td><td align='right'>b</td></tr></table>";
    let out = render(html, "table{border-collapse:collapse}td{padding:0}");
    assert!(close(out.find("b").right, 400.0));
}

#[test]
fn text_is_drawn_in_whole_pixel_sizes() {
    let width = |size: &str| {
        let out = render(&format!("<p style='font-size:{size}'>mmmmmmmmmm</p>"), "");
        out.texts[0].right - out.texts[0].x
    };
    assert_eq!(width("14.4px"), width("14px"));
    assert!(width("14.5px") > width("14px"));
}

// ── Found in Odoo's own reports ─────────────────────────────────────────────

#[test]
fn a_flex_child_with_a_margin_has_its_percentage_of_the_row() {
    // `col-2 offset-3`: 16.67% wide, after a gap of 25%.
    let css = ".row{display:-webkit-box}.c{width:25%;margin-left:50%;text-align:right}";
    let out = render("<div class='row'><div class='c'>End</div></div>", css);
    assert!(close(out.find("End").right, 300.0), "{:?}", out.texts);
}

#[test]
fn a_div_shown_as_a_table_keeps_its_content() {
    // The total of a sale order: `div#total {display: table}` with a plain <div> in it.
    let css =
        "#total{display:table;width:100%}table{border-collapse:collapse;margin-left:auto}td{padding:0}";
    let html = "<div id='total'><div><table><tr><td>Total</td></tr></table></div></div><p>next</p>";
    let out = render(html, css);
    assert!(close(out.find("Total").right, 400.0), "{:?}", out.texts);
    assert!(out.find("next").y > out.find("Total").y);
    let html =
        "<div style='display:table-row'><div style='display:table-cell'>a</div><span>b</span></div>";
    let out = render(&format!("<div style='display:table'>{html}</div>"), "");
    assert!(close(out.find("a").y, out.find("b").y));
}

#[test]
fn inline_blocks_in_centred_text() {
    // The contact line in the footer: items with a margin after all but the last.
    let css = "ul{padding:0;margin:0;text-align:center}li{display:inline-block}li:not(:last-child){margin-right:8px}";
    let out = render("<ul><li>one</li><li>two</li></ul>", css);
    let (one, two) = (out.find("one"), out.find("two"));
    assert!((two.x - one.right - 8.0).abs() < 1.1, "{one:?} {two:?}");
    assert!(((one.x + two.right) / 2.0 - 200.0).abs() < 1.1);
    let below = render("<p style='margin:0'>one</p>", "");
    assert!(close(one.y, below.find("one").y), "an inline-block sits on the line's baseline");
}

#[test]
fn a_box_as_wide_as_its_text_does_not_wrap_it() {
    // Widths are whole pixels and text is not, so there may be a fraction too little.
    for word in ["hello@example.com", "https://example.com", "WAVE To", "12/24/2026", "fi ffi"] {
        for size in 10..20 {
            let html = format!(
                "<div><span style='display:inline-block;font-size:{size}px'>{word}</span> x</div>"
            );
            let out = render(&html, "div{word-wrap:break-word}");
            assert!(out.texts.iter().all(|t| close(t.y, out.texts[0].y)), "{size}px {:?}", out.texts);
        }
    }
}

#[test]
fn long_documents_have_room_for_their_page_numbers() {
    let tall = "<div style='height:390px'>x</div>".repeat(11);
    let mut req = request(&[&tall], "");
    req.documents[0].footer = Some("<div style='text-align:right'><b style='display:inline-block'><span class='page'></span></b>|</div>".into());
    req.paperformat.margin_bottom = 2.0;
    let out = run(&req);
    assert_eq!(out.pages, 11);
    let last: Vec<_> = out.texts.iter().filter(|t| t.page == 11 && t.text != "x").collect();
    assert!(last.iter().any(|t| t.text == "11") && last.iter().all(|t| close(t.y, last[0].y)));
}

#[test]
fn what_is_higher_than_a_page_breaks_even_if_told_not_to() {
    let lines: String = (0..60).map(|n| format!("line{n}<br>")).collect();
    let css = "body{margin:0} div,td{line-height:20px;padding:0} .keep{page-break-inside:avoid}";
    for html in [
        format!("<div>first</div><div class=keep>{lines}</div><div>last</div>"),
        format!("<div>first</div><table><tr><td>{lines}</td></tr></table><div>last</div>"),
    ] {
        let out = render(&html, css);
        assert_eq!(out.texts.iter().filter(|t| t.text.contains("line")).count(), 60);
        assert!(out.texts.iter().all(|t| t.y <= 400.0), "{:#?}", out.texts);
        assert_eq!((out.pages, out.find("last").page), (4, 4));
    }
    // One that fits on a page moves to the next one as a whole.
    let lines: String = (0..15).map(|n| format!("line{n}<br>")).collect();
    let html = format!("<div style=height:200px>first</div><div class=keep>{lines}</div>");
    assert_eq!(render(&html, css).find("line0").page, 2);
}

#[test]
fn only_the_first_line_is_indented() {
    let html = "<div style='text-indent:30px'><p>one<br>two</p><div>three</div></div>";
    let out = render(html, "p{margin:0}");
    assert!(close(out.find("one").x, 30.0) && close(out.find("two").x, 0.0), "{:?}", out.texts);
    assert!(close(out.find("three").x, 30.0), "children inherit it: {:?}", out.texts);
}

#[test]
fn a_missing_picture_is_an_empty_frame() {
    let picture = "<img src='data:image/png;base64,' style='width:100px;height:50px'>";
    let out = render(&format!("<div>{picture}</div><div>below</div>"), "");
    let (_, x, y, width, height) = out.shapes[0];
    assert!(x < 1.5 && y < 1.5, "{:?}", out.shapes);
    assert!((width - 100.0).abs() < 2.5 && (height - 50.0).abs() < 2.5, "{:?}", out.shapes);
    assert!(out.images.is_empty() && out.find("below").y > 50.0);
}

#[test]
fn a_fixed_table_does_not_look_at_its_content() {
    let row = "<tr><td>a</td><td>Unbreakablelongword</td><td>c</td></tr>";
    let html =
        format!("<table><tr><td style='width:200px'>x</td><td>y</td><td>z</td></tr>{row}</table>");
    let css = "table{table-layout:fixed;width:400px;border-collapse:collapse}td{padding:0}";
    let out = render(&html, css);
    assert!(close(out.find("y").x, 200.0) && close(out.find("z").x, 300.0), "{:?}", out.texts);
    assert!(close(out.find("c").x, 300.0));
}

#[test]
fn a_page_that_is_too_wide_is_drawn_smaller() {
    let html = "<div style='width:500px;text-align:right'>end</div>";
    let mut req = request(&[html], "");
    assert!(close(run(&req).find("end").right, 500.0));
    req.paperformat.disable_shrinking = false;
    let (small, wide) = (run(&req), run(&request(&["<div>end</div>"], "")));
    let end = small.find("end");
    assert!(end.right <= 400.5 && end.right > 380.0, "{end:?}");
    let plain = wide.find("end");
    assert!(end.right - end.x < (plain.right - plain.x) * 0.85, "the text shrinks too");
}

#[test]
fn a_box_can_be_placed_from_the_bottom() {
    let css = ".in{position:relative;height:100px}.low{position:absolute;bottom:10px;left:20px}";
    let html = "<div class='in'><div class='low'>one<br>low</div></div><div>after</div>";
    let out = render(html, css);
    let (low, after) = (out.find("low"), out.find("after"));
    assert!(close(low.x, 20.0) && close(after.y - low.y, 30.0), "{low:?} {after:?}");
}

#[test]
fn a_percentage_of_a_known_height() {
    let html = "<div style='height:200px'><div style='height:50%'>half</div>rest</div>";
    let out = render(html, "");
    assert!(close(out.find("rest").y - out.find("half").y, 100.0));
    let html = "<div style='height:200px'><div><div style='height:50%'>half</div>rest</div></div>";
    let out = render(html, "");
    assert!(close(out.find("rest").y - out.find("half").y, 20.0), "of an unknown one: none");
}

#[test]
fn a_box_in_a_line_goes_by_its_text() {
    let line = |css: &str| {
        render(
            &format!("<div>a <span style='display:inline-block;{css}'>box</span></div><div>after</div>"),
            "",
        )
    };
    let gap = |out: &Output, from: &str| out.find("after").y - out.find(from).y;
    // As high as it is told to be, with its text on the line it is in.
    let out = line("height:40px;padding-top:5px");
    assert!(close(out.find("a ").y, out.find("box").y) && close(gap(&out, "box"), 35.0));
    let out = line("vertical-align:top;font-size:10px");
    assert!(out.find("box").y < out.find("a ").y, "{:?}", out.texts);
    // More negative margin than height: it takes no room at all.
    let out = line("vertical-align:top;margin-top:-60px");
    assert!(close(gap(&out, "a "), 20.0) && close(gap(&out, "box"), 80.0), "{:?}", out.texts);
}

#[test]
fn a_box_wider_than_its_line_does_not_start_a_new_one() {
    let html = "<div>a</div><div><span class='wide'>box</span></div><div>after</div>";
    for align in ["top", "baseline"] {
        let css = format!(
            ".wide{{display:inline-block;margin-left:250px;width:300px;vertical-align:{align}}}"
        );
        let out = render(html, &css);
        assert!(close(out.find("after").y - out.find("a").y, 40.0), "{align} {:?}", out.texts);
        assert!(close(out.find("box").x, 250.0));
    }
}

#[test]
fn words_break_where_the_old_engine_breaks_them() {
    let lines = |word: &str| {
        let out = render(&format!("<div>{word}</div>"), "div{width:30px}");
        let mut rows: Vec<_> = out.texts.iter().map(|t| t.y.round() as i64).collect();
        rows.dedup();
        rows.len()
    };
    assert_eq!(lines("first-second"), 2);
    assert_eq!(lines("what?indeed"), 2);
    for whole in ["either/or/both", "name@example", "12.345.678", "-\u{feff}1234567"] {
        assert_eq!(lines(whole), 1, "{whole}");
    }
}

#[test]
fn text_from_an_attribute() {
    let out = render("<i data-icon='work'></i>", "i:before{content:attr(data-icon) '_f'}");
    assert_eq!(out.all(), "work_f");
}

#[test]
fn padding_is_not_repeated_on_the_next_page() {
    let lines: String = (0..30).map(|n| format!("line{n}<br>")).collect();
    let out = render(&format!("<div style='padding:30px 0'>{lines}</div>after"), "");
    let first = |page| out.texts.iter().find(|t| t.page == page).unwrap();
    assert!(close(first(1).y - first(2).y, 30.0), "{:?} {:?}", first(1), first(2));
}

#[test]
fn positions_count_from_the_inside_of_the_border() {
    let html = "<div class='in'>text<b style='top:0;left:200px'>one</b><b style='bottom:0;right:0'>two</b></div>";
    for height in ["", "height:100px"] {
        let css = format!(
            ".in{{position:relative;padding:10px 20px;border:4px solid;{height}}}b{{position:absolute}}"
        );
        let out = render(html, &css);
        let (text, one, two) = (out.find("text"), out.find("one"), out.find("two"));
        assert!(
            close(text.x, 24.0) && close(one.x, 204.0) && close(two.right, 396.0),
            "{:?}",
            out.texts
        );
        assert!(close(text.y - one.y, 10.0), "{:?}", out.texts);
        let bottom = if height.is_empty() { 10.0 } else { 62.0 };
        assert!(close(two.y - text.y, bottom), "{:?}", out.texts);
    }
}

#[test]
fn a_bullet_stays_with_its_text() {
    let css = "ul{margin:0;padding-left:30px}p{margin:0 0 7px}";
    // The first line of the last item is the first that does not fit.
    for list in ["<ul><li>item one two</li></ul>", "<ul><li><p>item one two</p></li></ul>"] {
        for height in (340..400).step_by(5) {
            let out = render(&format!("<div style='height:{height}px'>x</div>{list}"), css);
            let (bullet, item) = (out.find("•"), out.find("item"));
            assert!(bullet.page == item.page && close(bullet.y, item.y), "{height} {:?}", out.texts);
        }
    }
}

#[test]
fn a_paragraph_may_leave_one_line_behind() {
    let html = "<div style='height:370px'>x</div><div>one<br>two<br>three</div>";
    let out = render(html, "");
    assert_eq!((out.find("one").page, out.find("two").page, out.find("three").page), (1, 2, 2));
}

#[test]
fn only_the_letters_of_a_line_have_to_fit() {
    // 6 of the 40 pixels are below the letters (16 + 5 px, so 9.5 above and below).
    let css = "p{margin:0;line-height:40px}";
    let page = |height: i32| {
        let html = format!("<div style='height:{height}px'>x</div><p>one<br>two</p>");
        let out = render(&html, css);
        assert!(out.find("two").page > 1 || close(out.find("two").y - out.find("one").y, 40.0));
        out.find("two").page
    };
    assert_eq!((page(320), page(325), page(340)), (1, 1, 2));
}

#[test]
fn right_to_left() {
    let css = "body{direction:rtl}p{margin:0}td{padding:0;width:50px}table{border-spacing:0}\
        .f{display:-webkit-box}.i{display:inline-block;width:60px}.l{direction:ltr}.e{text-align:end}\
        ul{margin:0;padding:0 40px 0 0;list-style:decimal}";
    let right = |html: &str, text: &str| render(html, css).find(text).right;
    let left = |html: &str, text: &str| render(html, css).find(text).x;
    // Text starts on the right, and so do narrow blocks and tables.
    assert!(close(right("<p>one</p>", "one"), 400.0));
    assert!(close(right("<div style='width:100px'>one</div>", "one"), 400.0));
    assert!(close(left("<p class='e'>one</p>", "one"), 0.0));
    assert!(close(left("<p style='text-align:left'>one</p>", "one"), 0.0));
    assert!(close(left("<p class='l'>one</p>", "one"), 0.0));
    // The first column is the rightmost, also with a cell across two.
    let table = "<table><tr><td>one</td><td>two</td><td>three</td></tr>\
        <tr><td colspan='2'>four</td><td>five</td></tr></table>";
    assert!(close(right(table, "one"), 400.0));
    assert!(close(right(table, "two"), 350.0));
    assert!(close(right(table, "three"), 300.0));
    assert!(close(right(table, "four"), 400.0));
    assert!(close(right(table, "five"), 300.0));
    // The same for the boxes of a row, and those within a line.
    let row = "<div class='f'><div>one</div><div style='-webkit-box-flex:1'>two</div></div>";
    assert!(close(right(row, "one"), 400.0));
    assert!(right(row, "two") < 380.0);
    let line = "<p><span class='i'>one</span><span class='i'>two</span></p>";
    assert!(close(right(line, "one"), 400.0));
    assert!(close(right(line, "two"), 340.0));
    // A table within a line is turned around once, not twice.
    let within = format!("<p>before <span class='i' style='width:200px'>{table}</span></p>");
    assert!(right(&within, "one") > right(&within, "two"));
    // The number of a list item stands to the right of it.
    let list = "<ul><li>one</li></ul>";
    assert!(close(right(list, "one"), 360.0));
    assert!(left(list, "1.") > 360.0);
    // By attribute as well.
    let out = render("<p dir='rtl'>one</p><p>two</p>", "");
    assert!(close(out.find("one").right, 400.0) && close(out.find("two").x, 0.0));
}

#[test]
fn right_to_left_words_stay_in_order() {
    // Latin words among Arabic ones are still read from left to right, also those that may
    // not break. Without an Arabic font here, only the Latin ones are looked at.
    let css = "body{direction:rtl}.n{white-space:nowrap}";
    for class in ["", "n"] {
        let html = format!("<p class='{class}'>Shop/Demo/04 +1 555-555-5556 and/or 12/26/2026</p>");
        let out = render(&html, css);
        let mut texts = out.texts.clone();
        texts.sort_by(|a, b| a.x.total_cmp(&b.x));
        let shown: String = texts.iter().map(|t| t.text.as_str()).collect();
        let shown = shown.replace(['\u{200e}', '\u{2066}', '\u{2069}'], "").replace('\u{a0}', " ");
        assert_eq!(shown, "Shop/Demo/04 +1 555-555-5556 and/or 12/26/2026");
    }
    // Nor are they cut up by marks, or nobody could search for them.
    assert_eq!(render("<p>\u{5d0} WH/OUT/00018</p>", css).find("WH").text, "WH/OUT/00018");
    // A number that may break after its dashes keeps its order after Hebrew too.
    let out = render("<p>\u{5d0} 555-666-7777</p>", css);
    assert!(out.find("555-").x < out.find("666-").x && out.find("666-").x < out.find("7777").x);
    // The date before the time, from the right, whether the text may wrap or not.
    for class in ["", "n"] {
        let html = format!("<p class='{class}'>\u{5d0} 12/26/2026 10:57</p>");
        let out = render(&html, css);
        assert_eq!(out.texts.iter().map(|t| t.y).fold(0.0, f64::max), out.texts[0].y);
        assert!(out.find("10:57").x < out.find("12/26/2026").x, "{class}: {:?}", out.texts);
    }
    // A margin on the left of a Hebrew word is before the next one.
    let gap = |margin: &str| {
        let out = render(&format!("<p><b style='margin-{margin}:20px'>\u{5d0}</b>12</p>"), css);
        400.0 - out.find("12").right
    };
    assert!(close(gap("left"), gap("right")) && gap("left") > 25.0);
    // The first letter decides, where it is asked to.
    let auto = |text: &str| render(&format!("<p dir='auto'>{text}</p>"), css).texts[0].x;
    assert!(close(auto("[A1] \u{5d0}"), 0.0));
    assert!(auto("[1] \u{5d0} A") > 100.0);
}

#[test]
fn a_box_with_a_minimum_height_is_as_wide_as_any() {
    let css =
        "p{margin:0}.m{min-height:100px}.r{text-align:right}td{height:90px;padding:0}table{width:100%}";
    let out = render("<div class='m'><p class='r'>one</p></div><p>two</p>", css);
    assert!(close(out.find("one").right, 400.0));
    assert!(close(out.find("two").y - out.find("one").y, 100.0));
    // Higher than that, because its text wraps.
    let long = format!("<div class='m'>{}</div><p>two</p>", "word ".repeat(80));
    let out = render(&long, css);
    let last = out.texts.iter().filter(|t| t.text.contains("word")).map(|t| t.y).fold(0.0, f64::max);
    assert!(last > 100.0 && close(out.find("two").y - last, 20.0), "{last}");
    let out = render("<table><tr><td class='r'>one</td></tr></table>", css);
    assert!(out.find("one").right > 390.0);
}
