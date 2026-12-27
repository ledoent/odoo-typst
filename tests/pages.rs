//! Nothing may be lost where a page ends. Typst draws what it cannot break off the paper.

mod common;

use common::*;

/// `count` lines of text, each with a word of its own.
fn lines(name: &str, count: usize) -> String {
    (0..count).map(|n| format!("{name}{n}<br>")).collect()
}

/// Assert that every line is there once, and on the paper.
fn assert_all(out: &Output, name: &str, count: usize) {
    for n in 0..count {
        let word = format!("{name}{n}");
        let found: Vec<_> = out.texts.iter().filter(|t| t.text == word).collect();
        assert_eq!(found.len(), 1, "{word} in {}", out.all());
        let y = found[0].y;
        assert!((0.0..401.0).contains(&y), "{word} is off the page, at {y}");
    }
}

#[test]
fn a_cell_higher_than_a_page_next_to_a_short_one() {
    for style in ["", "vertical-align:middle", "height:30px", "page-break-inside:avoid"] {
        let html = format!("<table><tr><td>{}<td style='{style}'>short</table>end", lines("L", 50));
        let out = render(&html, "");
        assert_all(&out, "L", 50);
        assert_eq!((out.pages, out.find("short").page, out.find("end").page), (3, 1, 3), "{style}");
    }
}

#[test]
fn a_row_that_fits_on_a_page_moves_there_whole() {
    let html = format!("{}<table><tr><td>{}<td>short</table>", lines("before", 15), lines("L", 10));
    let out = render(&html, "");
    assert_all(&out, "L", 10);
    assert_eq!((out.find("L0").page, out.find("short").page), (2, 2));
}

#[test]
fn a_cell_that_spans_rows_goes_on_with_them() {
    let rows: String = (1..50).map(|n| format!("<tr><td>R{n}")).collect();
    let html = format!("<table><tr><td rowspan=50>{}<td>R0{rows}</table>", lines("L", 30));
    let out = render(&html, "");
    assert_all(&out, "R", 50);
    assert_all(&out, "L", 30);
}

#[test]
fn a_row_nearly_as_high_as_a_page_below_a_header() {
    let html = format!("<table><thead><tr><th>Head<tbody><tr><td>{}</table>", lines("L", 19));
    let out = render(&html, "");
    assert_all(&out, "L", 19);
}

#[test]
fn a_header_higher_than_a_page_is_there_once() {
    let html =
        format!("<table><thead><tr><th>{}<tbody><tr><td>{}</table>", lines("H", 25), lines("L", 5));
    let out = render(&html, "");
    assert_all(&out, "H", 25);
    assert_all(&out, "L", 5);
}

#[test]
fn boxes_higher_than_a_page() {
    for style in [
        "position:relative;top:5px",
        "-webkit-transform:translate(5px,0)",
        "height:100px",
        "height:900px",
        "min-height:900px",
        "position:absolute;top:10px;left:0",
        "display:inline-block;width:50%",
        "display:-webkit-box",
        "float:left;width:50%",
        "page-break-inside:avoid;border:1px solid",
        "box-shadow:0 0 5px red",
    ] {
        let html = format!("<div style='{style}'><div>{}</div></div>", lines("L", 45));
        let out = render(&html, "");
        assert_all(&out, "L", 45);
        assert_eq!(out.find("L44").page, 3, "{style}");
    }
}

#[test]
fn marked_text_goes_on_on_the_next_line_and_page() {
    let words: String = (0..400).map(|n| format!("word{n} ")).collect();
    let out = render(&format!("<p>Note: <span style='background:yellow'>{words}</span></p>"), "");
    assert!(out.pages > 1);
    assert_eq!(out.find("Note").y, out.texts[1].y); // it does not start a new line
    let text = out.all();
    assert!((0..400).all(|n| text.contains(&format!("word{n}"))));
    let highest = out.shapes.iter().map(|s| s.4).fold(0.0, f64::max);
    assert!(!out.shapes.is_empty() && highest < 25.0, "{highest}");
}

#[test]
fn page_breaks_inside_boxes_of_any_kind() {
    for style in ["", "position:relative;top:5px", "height:100px", "min-height:300px"] {
        let html = format!("<div style='{style}'><p>one<p style='page-break-before:always'>two</div>");
        assert_eq!(render(&html, "").find("two").page, 2, "{style}");
    }
    let out = render("<table><tr><td><p>one<p style='page-break-before:always'>two</table>", "");
    assert!(out.find("one").y < 50.0, "{}", out.find("one").y);
    assert_eq!(out.find("two").page, 2);
}

#[test]
fn a_box_with_a_fixed_place_is_drawn_once() {
    // What is beside a float is laid out twice, to see where it fits.
    let html = "<div style='float:left;width:50px'>F</div>\
                <div style='border:1px solid'>x<div style='position:fixed;top:300px'>FIXED</div></div>";
    assert_eq!(render(html, "").all().matches("FIXED").count(), 1);
}
