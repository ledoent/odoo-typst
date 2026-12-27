//! From the HTML tree to the box tree layout works on.

use std::cell::Cell as MemCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use base64::Engine as _;
use scraper::{ElementRef, Html, Node};
use typst::foundations::Bytes;
use typst::visualize::{ExchangeFormat, RasterFormat, RasterImage, SvgImage};

use crate::breaks;
use crate::css::{Cascade, Pseudo, Stylesheet};
use crate::style::{content_text, Display, Float, Len, Marker, Style, Transform};

static UA_SHEET: LazyLock<Arc<Stylesheet>> =
    LazyLock::new(|| Arc::new(Stylesheet::parse(include_str!("ua.css"))));

pub struct BoxNode {
    pub style: Rc<Style>,
    pub kind: Kind,
    pub marker: Option<String>,
    /// Memoized content widths; nested tables would otherwise be measured
    /// again at every level.
    pub intrinsic: MemCell<Option<(f32, f32)>>,
}

impl BoxNode {
    /// Whether anything in this box asks for a new page.
    pub fn has_page_break(&self) -> bool {
        let own =
            |node: &BoxNode| node.style.break_before || node.style.break_after || node.has_page_break();
        match &self.kind {
            Kind::Flow(kids) | Kind::Flex(kids) => kids.iter().any(own),
            Kind::Table(table) => table.rows.iter().flat_map(|r| &r.cells).any(|c| own(&c.node)),
            Kind::Inline(items) => items.iter().any(|i| matches!(i, Item::Atomic(node) if own(node))),
            Kind::Image(_) => false,
        }
    }
}

pub enum Kind {
    /// Block-level children only; loose text sits in an `Inline` child.
    Flow(Vec<BoxNode>),
    Inline(Vec<Item>),
    Flex(Vec<BoxNode>),
    Table(Table),
    Image(ImageBox),
}

pub enum Item {
    Text {
        text: String,
        style: Rc<Style>,
        href: Option<Rc<str>>,
    },
    Break,
    /// An empty line's height.
    Strut,
    Space(f32),
    Atomic(Box<BoxNode>),
    /// `<span class="page">` / `<span class="topage">`, which wkhtmltopdf pages
    /// fill in from JavaScript.
    Page {
        style: Rc<Style>,
        total: bool,
    },
}

pub struct ImageBox {
    pub path: String,
    pub natural: (f32, f32),
    pub stretch: bool,
    /// Set instead of a path when there is no usable picture. The old engine then
    /// draws an empty frame as large as this text.
    pub alt: Option<String>,
}

#[derive(Default)]
pub struct Table {
    pub rows: Vec<Row>,
    /// Leading rows that repeat on every page.
    pub header_rows: usize,
    pub col_styles: Vec<Rc<Style>>,
    pub captions: Vec<BoxNode>,
}

pub struct Row {
    pub style: Rc<Style>,
    pub group: Rc<Style>,
    pub cells: Vec<Cell>,
}

pub struct Cell {
    pub node: BoxNode,
    pub colspan: usize,
    pub rowspan: usize,
}

/// Files the generated document refers to: images decoded from data URIs.
#[derive(Default)]
pub struct Assets {
    pub files: Vec<(String, Bytes)>,
}

/// Things in the source this renderer left out. Reported, never silent.
#[derive(Default)]
pub struct Warnings(pub BTreeSet<String>);

impl Warnings {
    pub fn add(&mut self, message: impl Into<String>) {
        self.0.insert(message.into());
    }
}

pub struct Builder<'a> {
    cascade: Cascade,
    root_font: f32,
    assets: &'a mut Assets,
    warnings: &'a mut Warnings,
}

#[derive(Default)]
struct Flow {
    blocks: Vec<BoxNode>,
    inline: Vec<Item>,
}

/// Build the box tree of one HTML document. `sheet` finds a linked stylesheet.
pub fn build(
    html: &str,
    sheet: &dyn Fn(&str) -> Option<Arc<Stylesheet>>,
    assets: &mut Assets,
    warnings: &mut Warnings,
) -> BoxNode {
    let doc = Html::parse_document(html);
    let mut all = vec![UA_SHEET.clone()];
    let selector = scraper::Selector::parse("link[rel=stylesheet][href], style").expect("valid");
    for el in doc.select(&selector) {
        match el.attr("href") {
            None => all.push(Arc::new(Stylesheet::parse(&el.text().collect::<String>()))),
            Some(address) => match sheet(address) {
                Some(sheet) => all.push(sheet),
                None => warnings.add(format!("stylesheet not in the request: {address}")),
            },
        }
    }
    let mut builder = Builder { cascade: Cascade::new(all), root_font: 16.0, assets, warnings };
    let root = doc.root_element();
    let style = Rc::new(builder.style(root, &Style::default(), Pseudo::None));
    builder.root_font = style.font_size;
    builder.node(root, style, &None)
}

impl Builder<'_> {
    fn style(&mut self, el: ElementRef, parent: &Style, pseudo: Pseudo) -> Style {
        let (hints, inline) = match pseudo {
            Pseudo::None => (attribute_hints(el), el.attr("style").unwrap_or("")),
            _ => (String::new(), ""),
        };
        let decls = self.cascade.declarations(el, pseudo, &hints, inline);
        let mut style = Style::compute(parent, &decls, self.root_font);
        if el.attr("hidden").is_some() {
            style.display = Display::None;
        }
        if matches!(el.value().name(), "html" | "body") {
            // Odoo sets `height: 0` on the page. Its content runs over that and is
            // paginated all the same, so the height means nothing. `overflow` on them
            // is the page's, and does not hold margins in.
            style.height = None;
            style.clip = false;
        }
        style
    }

    /// The box of an element, whatever its outer display type.
    fn node(&mut self, el: ElementRef, mut style: Rc<Style>, href: &Option<Rc<str>>) -> BoxNode {
        if style.clip && matches!(el.value().name(), "html" | "body") {
            // `overflow` here is about the window, not about the box.
            Rc::make_mut(&mut style).clip = false;
        }
        if let Some(image) = self.image(el) {
            return new_node(style, image);
        }
        let kind = match style.display {
            Display::Flex | Display::InlineFlex => Kind::Flex(self.flex_items(el, &style, href)),
            Display::Table | Display::InlineTable => Kind::Table(self.table(el, &style, href)),
            _ => {
                let mut flow = Flow::default();
                self.children(el, &style, &mut flow, href);
                flush(&mut flow, &style);
                Kind::Flow(flow.blocks)
            }
        };
        let marker = (style.display == Display::ListItem).then(|| list_marker(el, &style)).flatten();
        BoxNode { style, kind, marker, intrinsic: MemCell::new(None) }
    }

    fn children(&mut self, el: ElementRef, style: &Rc<Style>, flow: &mut Flow, href: &Option<Rc<str>>) {
        self.generated(el, style, Pseudo::Before, flow);
        for child in el.children() {
            match child.value() {
                Node::Text(text) => flow.inline.push(Item::Text {
                    text: text.to_string(),
                    style: style.clone(),
                    href: href.clone(),
                }),
                Node::Element(_) => {
                    let child = ElementRef::wrap(child).expect("checked to be an element");
                    self.element(child, style, flow, href);
                }
                _ => {}
            }
        }
        self.generated(el, style, Pseudo::After, flow);
    }

    /// `::before` / `::after`: text and icons. Of the empty ones only those that clear
    /// floats count, as in Bootstrap's `clearfix`; the rest draw decorations.
    fn generated(&mut self, el: ElementRef, parent: &Rc<Style>, pseudo: Pseudo, flow: &mut Flow) {
        let style = self.style(el, parent, pseudo);
        if style.display == Display::None {
            return;
        }
        let text = style.content.as_ref().and_then(|v| content_text(v, |name| el.attr(name)));
        match text {
            Some(text) if !text.is_empty() => {
                flow.inline.push(Item::Text { text, style: Rc::new(style), href: None });
            }
            Some(_) if style.clear && !style.display.is_inline_level() => {
                flush(flow, parent);
                flow.blocks.push(new_node(Rc::new(style), Kind::Flow(Vec::new())));
            }
            _ => {}
        }
    }

    fn element(&mut self, el: ElementRef, parent: &Rc<Style>, flow: &mut Flow, href: &Option<Rc<str>>) {
        let style = Rc::new(self.style(el, parent, Pseudo::None));
        if style.display == Display::None {
            return;
        }
        let tag = el.value().name();
        match tag {
            "br" => return flow.inline.push(Item::Break),
            "wbr" => return,
            "input" | "select" | "textarea" | "canvas" | "iframe" | "video" | "audio" | "object"
            | "embed" => return self.warnings.add(format!("<{tag}> is not supported")),
            _ => {}
        }
        let has_class = |name| el.value().classes().any(|c| c == name);
        if tag == "span" && (has_class("page") || has_class("topage")) {
            return flow.inline.push(Item::Page { style, total: has_class("topage") });
        }
        let own_href = (tag == "a")
            .then(|| el.attr("href"))
            .flatten()
            .filter(|h| h.starts_with("http") || h.starts_with("mailto:") || h.starts_with("tel:"))
            .map(Rc::from);
        let href = if own_href.is_some() { &own_href } else { href };

        match style.display {
            Display::Inline if tag != "img" && tag != "svg" => {
                let has_box = style.background.visible() || style.border.iter().any(|b| b.used() > 0.0);
                if has_box {
                    let node = self.node(el, style, href);
                    return flow.inline.push(Item::Atomic(Box::new(node)));
                }
                let edge = |i: usize| {
                    let margin = style.margin[i].and_then(Len::fixed);
                    margin.unwrap_or(0.0) + style.padding[i].fixed().unwrap_or(0.0)
                };
                // Latin words go from left to right in any text.
                let turned = style.rtl && right_to_left(el) != Some(false);
                let (first, last) = if turned { (edge(1), edge(3)) } else { (edge(3), edge(1)) };
                if first != 0.0 {
                    flow.inline.push(Item::Space(first));
                }
                self.children(el, &style, flow, href);
                if last != 0.0 {
                    flow.inline.push(Item::Space(last));
                }
            }
            d if d.is_inline_level() => {
                let node = self.node(el, style, href);
                flow.inline.push(Item::Atomic(Box::new(node)));
            }
            _ => {
                let out_of_flow = style.out_of_flow();
                let node = self.node(el, style, href);
                if !out_of_flow {
                    flush(flow, parent);
                }
                // A float inside a paragraph starts at the line it is on; putting
                // it before the text keeps the paragraph in one piece.
                flow.blocks.push(node);
            }
        }
    }

    fn flex_items(&mut self, el: ElementRef, style: &Rc<Style>, href: &Option<Rc<str>>) -> Vec<BoxNode> {
        let mut items = Vec::new();
        for child in el.children() {
            let mut flow = Flow::default();
            match child.value() {
                Node::Text(text) => {
                    flow.inline.push(Item::Text {
                        text: text.to_string(),
                        style: style.clone(),
                        href: href.clone(),
                    });
                }
                Node::Element(_) => {
                    let child = ElementRef::wrap(child).expect("checked to be an element");
                    let mut child_style = self.style(child, style, Pseudo::None);
                    let page_number = child.value().classes().any(|c| c == "page" || c == "topage");
                    match child_style.display {
                        Display::None => continue,
                        _ if child.value().name() == "br" || page_number => {
                            self.element(child, style, &mut flow, href)
                        }
                        d => {
                            // Flex items are block-level, and `float` has no effect.
                            child_style.float = Float::None;
                            child_style.display = match d {
                                Display::InlineFlex => Display::Flex,
                                Display::InlineTable => Display::Table,
                                Display::Inline | Display::InlineBlock => Display::Block,
                                d => d,
                            };
                            items.push(self.node(child, Rc::new(child_style), href));
                            continue;
                        }
                    }
                }
                _ => continue,
            }
            flush(&mut flow, style);
            items.append(&mut flow.blocks);
        }
        if style.box_reverse != (style.rtl && !style.box_vertical) {
            items.reverse();
        }
        items
    }

    fn table(&mut self, el: ElementRef, style: &Rc<Style>, href: &Option<Rc<str>>) -> Table {
        let mut table = Table::default();
        let (mut head, mut body, mut foot) = (Vec::new(), Vec::new(), Vec::new());
        // `display: table` on something else than a <table>: whatever is not a row
        // sits in a row and a cell of its own, as the total of a sale order does.
        let mut loose = Loose::default();
        for child in el.child_elements() {
            let child_style = Rc::new(self.style(child, style, Pseudo::None));
            match child_style.display {
                Display::Cell => {
                    let cell = self.cell(child, child_style, href);
                    loose.push(cell, style);
                    continue;
                }
                Display::HeaderGroup => self.rows(child, &child_style, &mut head, href),
                Display::FooterGroup => self.rows(child, &child_style, &mut foot, href),
                Display::RowGroup => self.rows(child, &child_style, &mut body, href),
                Display::Row => {
                    let row = self.row(child, child_style, style, href);
                    body.push(row);
                }
                Display::ColGroup | Display::Col => {
                    let is_group = child_style.display == Display::ColGroup;
                    let cols: Vec<_> =
                        if is_group { child.child_elements().collect() } else { vec![child] };
                    for col in cols {
                        let span = col.attr("span").and_then(leading_number).unwrap_or(1);
                        let col_style = Rc::new(self.style(col, style, Pseudo::None));
                        for _ in 0..usize::clamp(span, 1, 100) {
                            table.col_styles.push(col_style.clone());
                        }
                    }
                }
                Display::Caption => table.captions.push(self.node(child, child_style, href)),
                Display::None => {}
                _ => {
                    self.element(child, style, &mut loose.flow, href);
                    continue;
                }
            }
            body.extend(loose.row(style));
        }
        body.extend(loose.row(style));
        table.header_rows = head.len();
        table.rows = head.into_iter().chain(body).chain(foot).collect();
        table
    }

    fn rows(
        &mut self,
        group: ElementRef,
        group_style: &Rc<Style>,
        out: &mut Vec<Row>,
        href: &Option<Rc<str>>,
    ) {
        let mut loose = Loose::default();
        for el in group.child_elements() {
            let style = Rc::new(self.style(el, group_style, Pseudo::None));
            match style.display {
                Display::None => {}
                Display::Cell => {
                    let cell = self.cell(el, style, href);
                    loose.push(cell, group_style);
                }
                Display::Row => {
                    out.extend(loose.row(group_style));
                    let row = self.row(el, style, group_style, href);
                    out.push(row);
                }
                _ => self.element(el, group_style, &mut loose.flow, href),
            }
        }
        out.extend(loose.row(group_style));
    }

    fn row(
        &mut self,
        el: ElementRef,
        style: Rc<Style>,
        group: &Rc<Style>,
        href: &Option<Rc<str>>,
    ) -> Row {
        let mut loose = Loose::default();
        for child in el.child_elements() {
            let cell_style = Rc::new(self.style(child, &style, Pseudo::None));
            match cell_style.display {
                Display::None => {}
                Display::Cell => {
                    let cell = self.cell(child, cell_style, href);
                    loose.push(cell, &style);
                }
                _ => self.element(child, &style, &mut loose.flow, href),
            }
        }
        let cells = loose.cells(&style);
        Row { style, group: group.clone(), cells }
    }

    fn cell(&mut self, el: ElementRef, style: Rc<Style>, href: &Option<Rc<str>>) -> Cell {
        let span = |name| el.attr(name).and_then(leading_number).unwrap_or(1).clamp(1, 1000);
        let (colspan, rowspan) = (span("colspan"), span("rowspan"));
        Cell { colspan, rowspan, node: self.node(el, style, href) }
    }

    fn image(&mut self, el: ElementRef) -> Option<Kind> {
        let (data, is_svg) = match el.value().name() {
            "svg" => {
                let mut svg = el.html();
                if !svg.contains("xmlns=") {
                    svg = svg.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1);
                }
                (svg.into_bytes(), true)
            }
            "img" => {
                let src = el.attr("src").unwrap_or("").trim();
                match decode_data_uri(src) {
                    Some(found) => found,
                    None => {
                        if !src.is_empty() {
                            let shown: String = src.chars().take(80).collect();
                            self.warnings.add(format!("image not embedded, left out: {shown}"));
                        }
                        return Some(missing_image(el));
                    }
                }
            }
            _ => return None,
        };
        let bytes = Bytes::new(data);
        // Decoding here means a broken image costs its place on the page, not the
        // whole document. Typst caches the result, so it is not done twice.
        let (natural, extension) = if is_svg {
            match SvgImage::new(bytes.clone()) {
                Ok(svg) => ((svg.width() as f32, svg.height() as f32), "svg"),
                Err(_) => return Some(self.broken_image(el)),
            }
        } else {
            let decoded = ExchangeFormat::detect(&bytes).and_then(|format| {
                let image =
                    RasterImage::new(bytes.clone(), RasterFormat::Exchange(format), Default::default());
                Some((image.ok()?, format))
            });
            match decoded {
                Some((image, format)) => {
                    let extension = match format {
                        ExchangeFormat::Png => "png",
                        ExchangeFormat::Jpg => "jpg",
                        ExchangeFormat::Gif => "gif",
                        ExchangeFormat::Webp => "webp",
                    };
                    ((image.width() as f32, image.height() as f32), extension)
                }
                None => return Some(self.broken_image(el)),
            }
        };
        let stretch = el.attr("preserveaspectratio").or(el.attr("preserveAspectRatio")) == Some("none");
        let path = match self.assets.files.iter().find(|(_, known)| *known == bytes) {
            Some((path, _)) => path.clone(),
            None => {
                let path = format!("/a{}.{extension}", self.assets.files.len());
                self.assets.files.push((path.clone(), bytes));
                path
            }
        };
        Some(Kind::Image(ImageBox { path, natural, stretch, alt: None }))
    }

    fn broken_image(&mut self, el: ElementRef) -> Kind {
        // Odoo writes `data:image/png;base64,` for a record without a picture.
        if el.attr("src").is_none_or(|src| !src.trim_end().ends_with("base64,")) {
            self.warnings.add("an image could not be decoded, left out");
        }
        missing_image(el)
    }
}

fn missing_image(el: ElementRef) -> Kind {
    let alt = el.attr("alt").unwrap_or("");
    if alt.is_empty() && el.attr("src").unwrap_or("").is_empty() {
        return Kind::Flow(Vec::new());
    }
    let alt = Some(alt.split_whitespace().collect::<Vec<_>>().join(" "));
    Kind::Image(ImageBox { path: String::new(), natural: (0.0, 0.0), stretch: false, alt })
}

/// Read a number the way the old engine does: `100%` is 100.
fn leading_number(v: &str) -> Option<usize> {
    let v = v.trim();
    let digits = v.find(|c: char| !c.is_ascii_digit()).unwrap_or(v.len());
    v[..digits].parse().ok()
}

pub fn new_node(style: Rc<Style>, kind: Kind) -> BoxNode {
    BoxNode { style, kind, marker: None, intrinsic: MemCell::new(None) }
}

/// What is in a table without the rows and cells it should be in. CSS puts them there.
#[derive(Default)]
struct Loose {
    flow: Flow,
    cells: Vec<Cell>,
}

impl Loose {
    fn push(&mut self, cell: Cell, parent: &Rc<Style>) {
        self.end_cell(parent);
        self.cells.push(cell);
    }

    fn end_cell(&mut self, parent: &Rc<Style>) {
        flush(&mut self.flow, parent);
        let content = std::mem::take(&mut self.flow).blocks;
        if !content.is_empty() {
            let style = Rc::new(Style { display: Display::Cell, ..parent.inherit() });
            let node = new_node(style, Kind::Flow(content));
            self.cells.push(Cell { node, colspan: 1, rowspan: 1 });
        }
    }

    fn cells(&mut self, parent: &Rc<Style>) -> Vec<Cell> {
        self.end_cell(parent);
        std::mem::take(&mut self.cells)
    }

    fn row(&mut self, parent: &Rc<Style>) -> Option<Row> {
        let style = Rc::new(Style { display: Display::Row, ..parent.inherit() });
        let cells = self.cells(&style);
        (!cells.is_empty()).then(|| Row { style: style.clone(), group: style, cells })
    }
}

/// Turn pending inline content into an anonymous block.
fn flush(flow: &mut Flow, parent: &Rc<Style>) {
    let items = collapse(std::mem::take(&mut flow.inline));
    if !items.is_empty() {
        let mut style = parent.inherit();
        // Only the first line of the block is indented, not the text after a block in it.
        if flow.blocks.iter().any(|b| !b.style.out_of_flow()) {
            style.text_indent = Len::ZERO;
        }
        flow.blocks.push(new_node(Rc::new(style), Kind::Inline(items)));
    }
}

/// CSS white space processing for one line-breaking context.
fn collapse(items: Vec<Item>) -> Vec<Item> {
    fn trim_trailing_space(out: &mut Vec<Item>) {
        for i in (0..out.len()).rev() {
            match &mut out[i] {
                Item::Text { text, style, .. } if style.white_space.collapses() => {
                    if text.ends_with(' ') {
                        text.pop();
                    }
                    if !text.is_empty() {
                        return;
                    }
                    out.remove(i);
                }
                Item::Space(_) => {}
                _ => return,
            }
        }
    }

    let mut out: Vec<Item> = Vec::new();
    let mut after_space = true;
    for item in items {
        match item {
            Item::Text { text, style, href } => {
                let ws = style.white_space;
                let mut piece = String::new();
                let push = |out: &mut Vec<Item>, piece: &mut String| {
                    if !piece.is_empty() {
                        let text = transform(&std::mem::take(piece), style.transform);
                        out.push(Item::Text { text, style: style.clone(), href: href.clone() });
                    }
                };
                for c in text.chars() {
                    match c {
                        '\n' if ws.keeps_newlines() => {
                            push(&mut out, &mut piece);
                            if ws.collapses() {
                                trim_trailing_space(&mut out);
                            }
                            out.push(Item::Break);
                            after_space = true;
                        }
                        ' ' | '\t' | '\n' | '\r' | '\u{c}' if ws.collapses() => {
                            if !after_space {
                                piece.push(' ');
                                after_space = true;
                            }
                        }
                        '\t' => piece.push_str("        "),
                        '\r' => {}
                        c if c.is_control() => {}
                        c => {
                            piece.push(c);
                            after_space = false;
                        }
                    }
                }
                push(&mut out, &mut piece);
            }
            Item::Break => {
                trim_trailing_space(&mut out);
                out.push(Item::Break);
                after_space = true;
            }
            Item::Space(_) => out.push(item),
            other => {
                after_space = false;
                out.push(other);
            }
        }
    }
    trim_trailing_space(&mut out);
    if out.iter().all(|i| matches!(i, Item::Space(_))) {
        return Vec::new();
    }
    // The last <br> of a block ends its line and does not start another, and a
    // line that is empty between two breaks still has a height.
    let mut lines: Vec<Item> = Vec::new();
    let mut line_is_empty = true;
    for item in out {
        if matches!(item, Item::Break) {
            if line_is_empty {
                lines.push(Item::Strut);
            }
            line_is_empty = true;
        } else {
            line_is_empty = false;
        }
        lines.push(item);
    }
    if matches!(lines.last(), Some(Item::Break)) {
        lines.pop();
    }
    lines
}

fn transform(text: &str, transform: Transform) -> String {
    match transform {
        Transform::None => text.to_string(),
        Transform::Upper => text.to_uppercase(),
        Transform::Lower => text.to_lowercase(),
        Transform::Capitalize => {
            let mut at_start = true;
            text.chars()
                .flat_map(|c| {
                    let upper = at_start && c.is_alphabetic();
                    at_start = c.is_whitespace();
                    if upper {
                        c.to_uppercase().collect::<Vec<_>>()
                    } else {
                        vec![c]
                    }
                })
                .collect()
        }
    }
}

/// Whether the first letter in an element is Hebrew, Arabic or the like. `None` without one.
fn right_to_left(el: ElementRef) -> Option<bool> {
    el.text().flat_map(str::chars).find_map(breaks::right_to_left)
}

/// HTML attributes that behave as styles.
fn attribute_hints(el: ElementRef) -> String {
    use std::fmt::Write;
    let mut css = String::new();
    let tag = el.value().name();
    if matches!(tag, "img" | "svg" | "table" | "td" | "th" | "col" | "hr") {
        for name in ["width", "height"] {
            if let Some(v) = el.attr(name).map(str::trim) {
                let unit = if v.ends_with(|c: char| c.is_ascii_digit()) { "px" } else { "" };
                let _ = write!(css, "{name}:{v}{unit};");
            }
        }
    }
    if let Some(v) = el.attr("dir") {
        let v = match v.to_ascii_lowercase().as_str() {
            "auto" if right_to_left(el) == Some(true) => "rtl".to_string(),
            "auto" => "ltr".to_string(),
            v => v.to_string(),
        };
        let _ = write!(css, "direction:{v};");
    }
    if let Some(v) = el.attr("align") {
        match (tag, v.to_ascii_lowercase().as_str()) {
            ("table", "center") => css.push_str("margin-left:auto;margin-right:auto;"),
            ("table" | "img", side @ ("left" | "right")) => {
                let _ = write!(css, "float:{side};");
            }
            ("img", _) => {}
            (_, side) => {
                let _ = write!(css, "text-align:{side};");
            }
        }
    }
    if let Some(v) = el.attr("valign") {
        let _ = write!(css, "vertical-align:{v};");
    }
    if let Some(v) = el.attr("bgcolor") {
        let _ = write!(css, "background-color:{v};");
    }
    if matches!(tag, "td" | "th") {
        if el.attr("nowrap").is_some() {
            css.push_str("white-space:nowrap;");
        }
        let table = el.ancestors().filter_map(ElementRef::wrap).find(|a| a.value().name() == "table");
        if let Some(table) = table {
            if let Some(v) = table.attr("cellpadding") {
                let _ = write!(css, "padding:{v}px;");
            }
            if table.attr("border").is_some_and(|b| b != "0") {
                css.push_str("border:1px solid;");
            }
        }
    }
    if tag == "table" {
        if let Some(v) = el.attr("cellspacing") {
            let _ = write!(css, "border-spacing:{v}px;");
        }
        if let Some(v) = el.attr("border").filter(|b| *b != "0") {
            let _ = write!(css, "border:{}px solid;", v.parse::<u32>().unwrap_or(1));
        }
    }
    if tag == "font" {
        if let Some(v) = el.attr("color") {
            let _ = write!(css, "color:{v};");
        }
    }
    css
}

fn list_marker(el: ElementRef, style: &Style) -> Option<String> {
    let number = || {
        let is_item = |e: &ElementRef| e.value().name() == "li";
        let before = el.prev_siblings().filter_map(ElementRef::wrap).filter(is_item).count();
        let list = el.parent().and_then(ElementRef::wrap);
        let start = list.and_then(|l| l.attr("start")).and_then(|s| s.parse().ok()).unwrap_or(1);
        start + before
    };
    Some(match style.list_marker {
        Marker::None => return None,
        Marker::Disc => "•".into(),
        Marker::Circle => "◦".into(),
        Marker::Square => "▪".into(),
        Marker::Decimal => format!("{}.", number()),
        Marker::LowerAlpha => format!("{}.", alphabetic(number(), b'a')),
        Marker::UpperAlpha => format!("{}.", alphabetic(number(), b'A')),
        Marker::LowerRoman => format!("{}.", roman(number()).to_lowercase()),
        Marker::UpperRoman => format!("{}.", roman(number())),
    })
}

fn alphabetic(mut n: usize, first: u8) -> String {
    let mut out = Vec::new();
    while n > 0 {
        out.push((first + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    out.into_iter().rev().collect()
}

fn roman(mut n: usize) -> String {
    const DIGITS: &[(usize, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (value, digits) in DIGITS {
        while n >= *value {
            out.push_str(digits);
            n -= value;
        }
    }
    out
}

/// The bytes of a `data:` URI, and whether they are an SVG.
pub fn decode_data_uri(src: &str) -> Option<(Vec<u8>, bool)> {
    let (meta, data) = src.strip_prefix("data:")?.split_once(',')?;
    let bytes = if meta.ends_with(";base64") {
        let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
        let clean = percent_encoding::percent_decode_str(&clean).decode_utf8().ok()?.into_owned();
        base64::engine::general_purpose::STANDARD.decode(clean).ok()?
    } else {
        percent_encoding::percent_decode_str(data).collect()
    };
    // Odoo has labelled SVG logos as PNG before, so look at the content too.
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    let is_svg = meta.starts_with("image/svg") || head.contains("<svg");
    Some((bytes, is_svg))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(html: &str) -> Vec<String> {
        fn walk(node: &BoxNode, out: &mut Vec<String>) {
            match &node.kind {
                Kind::Flow(kids) | Kind::Flex(kids) => kids.iter().for_each(|k| walk(k, out)),
                Kind::Inline(items) => out.push(
                    items
                        .iter()
                        .map(|i| match i {
                            Item::Text { text, .. } => text.as_str(),
                            Item::Break => "|",
                            Item::Strut => "_",
                            Item::Page { total: false, .. } => "#",
                            Item::Page { total: true, .. } => "##",
                            _ => "?",
                        })
                        .collect(),
                ),
                Kind::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| walk(&c.node, out)),
                Kind::Image(_) => out.push("img".into()),
            }
        }
        let (mut assets, mut warnings) = (Assets::default(), Warnings::default());
        let mut out = Vec::new();
        walk(&build(html, &|_| None, &mut assets, &mut warnings), &mut out);
        out
    }

    #[test]
    fn white_space_collapses_across_elements() {
        assert_eq!(text_of("<p>  a <b> b</b>  c </p>"), ["a b c"]);
        assert_eq!(text_of("<div> <p>a</p>\n <p>b</p> </div>"), ["a", "b"]);
        assert_eq!(text_of("<p>$&nbsp;<span>1.00</span></p>"), ["$\u{a0}1.00"]);
    }

    #[test]
    fn line_breaks() {
        assert_eq!(text_of("<p>a <br> b<br></p>"), ["a|b"]);
        assert_eq!(text_of("<p>a<br><br>b</p>"), ["a|_|b"]);
        assert_eq!(text_of("<p><br></p>"), ["_"]);
        assert_eq!(text_of("<p style='white-space:pre-line'>a \n  b</p>"), ["a|b"]);
        assert_eq!(text_of("<pre>a  b\nc</pre>"), ["a  b|c"]);
    }

    #[test]
    fn a_block_inside_an_inline_splits_it() {
        // `<span t-field="...">` around an HTML field gives exactly this.
        assert_eq!(text_of("<div><span>a<p>b</p>c</span></div>"), ["a", "b", "c"]);
    }

    #[test]
    fn page_placeholders() {
        let html = "<div>Page <span class='page'></span> / <span class='topage'></span></div>";
        assert_eq!(text_of(html), ["Page # / ##"]);
    }

    #[test]
    fn hidden_things_are_left_out() {
        assert_eq!(text_of("<p>a<span style='display:none'>b</span><script>c</script></p>"), ["a"]);
    }

    #[test]
    fn unusable_images_are_reported() {
        let (mut assets, mut warnings) = (Assets::default(), Warnings::default());
        build(
            "<img src='/web/image/1'><img src='data:image/png;base64,AAAA'>",
            &|_| None,
            &mut assets,
            &mut warnings,
        );
        assert_eq!(warnings.0.len(), 2);
        assert!(assets.files.is_empty());
    }

    #[test]
    fn markers() {
        assert_eq!(alphabetic(28, b'a'), "ab");
        assert_eq!(roman(1994), "MCMXCIV");
    }
}
