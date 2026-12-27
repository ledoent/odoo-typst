//! How HTML and CSS are read. What is expected here was measured on wkhtmltopdf 0.12.6.

mod common;

use common::*;

/// The left end and the baseline of a text.
fn at(out: &Output, text: &str) -> (f64, f64) {
    let t = out.find(text);
    (t.x.round(), t.y.round())
}

#[test]
fn boxes_in_front_of_a_text() {
    // As in the checklists of Odoo's editor.
    let css = "ul{margin:0;padding:0} li{list-style:none;position:relative;margin-left:20px}\
               li:before{content:'';position:absolute;left:-20px;height:14px;width:14px;border:1px solid}\
               .done:after{content:'v';position:absolute;left:-18px}";
    let out = render("<ul><li>open<li class='done'>closed</ul>", css);
    assert_eq!((at(&out, "open").0, at(&out, "closed").0, at(&out, "v").0), (20.0, 20.0, 2.0));
    let boxes = out.shapes.iter().filter(|s| close(s.1, 0.5) || close(s.1, 0.0)).count();
    assert!(boxes >= 2, "{:?}", out.shapes);
    // Also in a flex box, and around the cells of a row.
    let css = ".f{display:-webkit-box}.f:before,tr:before{content:'A'}.f:after,tr:after{content:'Z'}";
    for html in ["<div class='f'><div>m</div></div>", "<table><tr><td>m</table>"] {
        let out = render(html, css);
        assert!(at(&out, "A").0 < at(&out, "m").0 && at(&out, "m").0 < at(&out, "Z").0, "{}", out.all());
    }
}

#[test]
fn page_numbers_are_for_headers_and_footers() {
    let html = "<p><span class='page'>chapter</span> <b class='topage'>four</b></p>";
    let mut req = request(&[html], "");
    assert_eq!(run(&req).all().replace('|', ""), "chapter four");
    req.documents[0].body = "body".into();
    req.documents[0].footer = Some("<div>p<b class='page'></b>of<i class='topage'>x</i></div>".into());
    assert_eq!(run(&req).all().replace('|', ""), "p1of1body");
}

#[test]
fn text_in_a_table_but_not_in_a_cell() {
    let out = render(
        "<div style='display:table'>one<div style='display:table-row'>two\
         <div style='display:table-cell'>three</div></div></div>",
        "",
    );
    assert_eq!(out.all(), "one|two|three");
}

#[test]
fn only_one_header_and_one_footer_change_places() {
    let row = |name| format!("<tr><td>{name}");
    let html = format!(
        "<table><tfoot>{}<tbody>{}<thead>{}<thead>{}<tfoot>{}<tbody>{}</table>",
        row("F1"),
        row("a"),
        row("H1"),
        row("H2"),
        row("F2"),
        row("b")
    );
    assert_eq!(render(&html, "").all(), "H1|a|H2|F2|b|F1");
}

#[test]
fn cells_that_would_overlap() {
    // Each of these made the whole print fail.
    for html in [
        "<table><tr><td>a<td rowspan=2>b<td>c<tr><td colspan=3>d</table>",
        "<table><thead><tr><th rowspan=5>a<th>b<tbody><tr><td>c<td>d</table>",
        "<table><tbody><tr><td rowspan=5>a<td>b<tbody><tr><td>c<td>d</table>",
    ] {
        let mut texts: Vec<_> = render(html, "").texts.into_iter().map(|t| t.text).collect();
        texts.sort();
        assert_eq!(texts, ["a", "b", "c", "d"]);
    }
}

#[test]
fn captions() {
    let html = "<table><caption>Title</caption><tr><td>cell</table>";
    let order = |css| at(&render(html, css), "Title").1 < at(&render(html, css), "cell").1;
    assert!(order("") && !order("table{caption-side:bottom}"));
    assert_eq!(render("<table><caption>Alone</caption></table>", "").all(), "Alone");
}

#[test]
fn numbers_of_a_list() {
    let html = "<ol><li>a<li value=5>b<li>c</ol><ol start=-1><li>d<li>e</ol>\
                <ol type=a start=27><li>f</ol><ol type=I><li>g</ol><ol type=i start=0><li>h</ol>";
    let out = render(html, "");
    let numbers: Vec<_> =
        out.texts.iter().map(|t| t.text.as_str()).filter(|t| t.contains('.')).collect();
    assert_eq!(numbers, ["1.", "5.", "6.", "-1.", "0.", "aa.", "I.", "0."]);
}

#[test]
fn lists_from_right_to_left() {
    let out = render("<ul style='direction:rtl;margin:0'><li>item</ul>", "");
    assert_eq!(out.find("item").right.round(), 360.0);
}

#[test]
fn what_browsers_do_without_a_stylesheet() {
    let out = render("<center><table style='width:100px'><tr><td>x</table></center>", "");
    assert_eq!(at(&out, "x").0, 153.0); // the table is centred, and the text in it is not
    let out = render("<div align='center'><div style='width:100px'>y</div></div>", "");
    assert!((195.0..200.0).contains(&at(&out, "y").0));
    let shapes = render("<hr style='width:200px'>", "").shapes;
    assert!(shapes.iter().any(|s| close(s.1, 100.0) || close(s.1, 100.5)), "{shapes:?}");
    assert_eq!(render("<a href='https://example.com'>x</a>", "").shapes.len(), 1); // underlined
    assert_eq!(render("<a name='x'>x</a>", "").shapes.len(), 0);
}

#[test]
fn old_attributes() {
    let height = |html: &str| render(&format!("{html}<p style='margin:0'>end</p>"), "").find("end").y;
    let plain = height("<table cellspacing=0><tr><td>a</table>");
    assert_eq!(height("<table cellspacing='0px' cellpadding='21px'><tr><td>a</table>"), plain + 40.0);
    let wide = |html: &str| {
        let out = render(html, "");
        out.find("wide").right - out.find("wide").x
    };
    assert!(wide("<font size=7>wide</font>") > 2.5 * wide("<font size=3>wide</font>"));
}

#[test]
fn floats_start_inside_the_box_they_are_in() {
    let html = "<div style='margin:0 30px'><div style='float:left'>L</div>\
                <div style='float:left'>M</div><div style='float:right'>R</div></div>";
    let out = render(html, "");
    assert_eq!((at(&out, "L").0, out.find("R").right.round()), (30.0, 370.0));
    assert!((out.find("M").x - out.find("L").right).abs() < 1.0);
}

#[test]
fn a_margin_does_not_add_to_the_height_of_floats_above() {
    let y = |margin: u32| {
        let below = format!("<p style='clear:both;margin:{margin}px 0'>below</p>");
        at(&render(&format!("<div style='float:left;height:50px'>F</div>{below}"), ""), "below").1
    };
    assert_eq!(y(0), y(30));
    assert_eq!(y(0) + 20.0, y(70));
}

#[test]
fn a_long_word_in_a_narrow_box() {
    let word = "abcdefghijklmnopqrstuvwxyz".repeat(3);
    for css in ["word-wrap:break-word", "word-break:break-word"] {
        let out = render(&format!("<div style='width:100px;{css}'>{word}</div>"), "");
        assert!(out.texts.len() > 3 && out.texts.iter().all(|t| t.right <= 101.0), "{}", out.all());
        // Each line can be found as a whole in the PDF.
        assert_eq!(out.all().replace('|', ""), word);
    }
    let out = render("<div style='width:60px;word-break:break-all'>a bbbbbbbbbbbbbbbbbbbb</div>", "");
    assert!(out.texts[0].text.contains('b'), "{}", out.all()); // the long word starts next to it
}

#[test]
fn an_svg_as_html_has_it() {
    let svg = "<svg width='40' height='20'><text>a&nbsp;b</text><use xlink:href='#x'/></svg>";
    let out = render(svg, "");
    assert_eq!((out.images.len(), out.warnings.len()), (1, 0));
}

#[test]
fn impossible_values_do_not_stop_the_print() {
    let huge = "9".repeat(45);
    for css in [
        format!("width:{huge}px"),
        format!("width:{huge}%"),
        format!("line-height:{huge}"),
        format!("margin:-{huge}cm"),
        format!("font-size:{huge}px"),
        "line-height:+nan;width:inf;opacity:infinity".into(),
        "width:-5px;height:-5px;padding:-5px;font-size:-5px".into(),
    ] {
        render(&format!("<div style='{css}'>x</div>"), "");
    }
    let address = format!("https://example.com/{}", "a".repeat(9000));
    assert_eq!(render(&format!("<a href='{address}'>link</a>"), "").all(), "link");
}

#[test]
fn very_deep_nesting() {
    let deep = |open: &str, close: &str, times| {
        let html = format!("{}x{}<p>end</p>", open.repeat(times), close.repeat(times));
        let out = render(&html, "");
        assert!(out.all().contains('x') && out.all().contains("end"), "{open}");
        out.warnings.len()
    };
    assert_eq!(deep("<table><tr><td>", "</td></tr></table>", 6), 0);
    // Typst has a limit, and time doubles with each float.
    assert_eq!(deep("<table><tr><td>", "</td></tr></table>", 30), 1);
    assert_eq!(deep("<div style='border:1px solid'>", "</div>", 100), 1);
    assert_eq!(deep("<div style='float:left'>a", "</div>", 30), 1);
    assert_eq!(deep("<div>", "</div>", 1000), 1);
}
