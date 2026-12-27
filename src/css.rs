//! Stylesheet parsing and selector matching.
//!
//! Only the cascade lives here: which declarations apply to an element, in
//! which order. What a declaration means is `style.rs`.
//!
//! Odoo's report stylesheets are written around the limits of wkhtmltopdf's
//! WebKit (2011). They hold modern rules for the on-screen preview next to older
//! ones for print, and the print result depends on the modern ones being
//! ignored. So this ignores what that engine ignores: `var()`, `calc()`, rules
//! with selectors it cannot parse, and `min-width` media queries, which it
//! evaluates against a page of no width.

use std::collections::HashMap;
use std::sync::Arc;

use cssparser::{Parser, Token};
use scraper::selector::{Parser as SelParser, Simple};
use scraper::ElementRef;
use selectors::context::{
    MatchingContext, MatchingForInvalidation, MatchingMode, NeedsSelectorFlags, QuirksMode,
    SelectorCaches,
};
use selectors::matching::matches_selector;
use selectors::parser::{Component, ParseRelative, Selector, SelectorList};

#[derive(Debug, Clone, PartialEq)]
pub struct Decl {
    pub prop: String,
    pub value: String,
    pub important: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pseudo {
    None,
    Before,
    After,
}

struct Rule {
    selector: Selector<Simple>,
    pseudo: Pseudo,
    order: u32,
    decls: Arc<Vec<Decl>>,
}

/// An `@font-face` rule: a family has a font of this weight and slant.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFace {
    /// In lower case.
    pub family: String,
    pub weight: u16,
    pub italic: bool,
}

/// How deep `@media` rules may be in each other.
const MAX_NESTING: usize = 16;

#[derive(Default)]
pub struct Stylesheet {
    rules: Vec<Rule>,
    by_id: HashMap<String, Vec<u32>>,
    by_class: HashMap<String, Vec<u32>>,
    by_tag: HashMap<String, Vec<u32>>,
    universal: Vec<u32>,
    pub font_faces: Vec<FontFace>,
}

impl Stylesheet {
    pub fn parse(css: &str) -> Self {
        let mut sheet = Self::default();
        sheet.add_rules(css, 0);
        sheet
    }

    fn add_rules(&mut self, css: &str, nesting: usize) {
        let mut p = Parser::new(css);
        loop {
            p.skip_whitespace();
            let start = p.position();
            let at_rule = match p.next() {
                Err(_) => return,
                Ok(Token::AtKeyword(name)) => Some(name.to_ascii_lowercase()),
                Ok(Token::CDO | Token::CDC | Token::CurlyBracketBlock) => continue,
                Ok(_) => None,
            };
            let has_block = loop {
                match p.next_including_whitespace() {
                    Err(_) => break false,
                    Ok(Token::CurlyBracketBlock) => break true,
                    Ok(Token::Semicolon) if at_rule.is_some() => break false,
                    Ok(_) => {}
                }
            };
            if !has_block {
                continue;
            }
            let prelude = p.slice_from(start).trim_end_matches('{').trim();
            let mut body = "";
            let _ = p.parse_nested_block(|b| -> Result<(), cssparser::ParseError<()>> {
                let from = b.position();
                while b.next().is_ok() {}
                body = b.slice_from(from);
                Ok(())
            });
            match at_rule.as_deref() {
                None => self.add_style_rule(prelude, body),
                Some("media") if nesting < MAX_NESTING && media_applies(&prelude["@media".len()..]) => {
                    self.add_rules(body, nesting + 1)
                }
                Some("font-face") => self.add_font_face(body),
                Some(_) => {}
            }
        }
    }

    fn add_style_rule(&mut self, prelude: &str, body: &str) {
        let decls = Arc::new(parse_declarations(body));
        let prelude = strip_comments(prelude);
        // One selector that the old engine cannot read costs the whole rule.
        let selectors: Option<Vec<_>> =
            split_top_level(&prelude, ',').into_iter().map(parse_selector).collect();
        for (list, pseudo) in selectors.filter(|_| !decls.is_empty()).into_iter().flatten() {
            for selector in list.slice() {
                let index = self.rules.len() as u32;
                self.bucket(selector).push(index);
                let (selector, decls) = (selector.clone(), decls.clone());
                self.rules.push(Rule { selector, pseudo, order: index, decls });
            }
        }
    }

    /// The index bucket for a selector, from its rightmost compound.
    fn bucket(&mut self, selector: &Selector<Simple>) -> &mut Vec<u32> {
        let (mut id, mut class, mut tag) = (None, None, None);
        for component in selector.iter() {
            match component {
                Component::ID(v) => id = Some(v.0.to_string()),
                Component::Class(v) => class = Some(v.0.to_string()),
                Component::LocalName(v) => tag = Some(v.lower_name.0.to_string()),
                _ => {}
            }
        }
        match (id, class, tag) {
            (Some(k), _, _) => self.by_id.entry(k).or_default(),
            (_, Some(k), _) => self.by_class.entry(k).or_default(),
            (_, _, Some(k)) => self.by_tag.entry(k).or_default(),
            _ => &mut self.universal,
        }
    }

    fn add_font_face(&mut self, body: &str) {
        let mut face = FontFace { family: String::new(), weight: 400, italic: false };
        for d in parse_declarations(body) {
            match d.prop.as_str() {
                "font-family" => face.family = unquote(&d.value).to_lowercase(),
                "font-weight" if d.value == "bold" => face.weight = 700,
                "font-weight" => face.weight = d.value.parse().unwrap_or(400),
                "font-style" => face.italic = d.value != "normal",
                _ => {}
            }
        }
        self.font_faces.push(face);
    }
}

/// What the old engine can select by and no element on paper ever is.
const NEVER: &[&str] = &[
    "hover",
    "active",
    "focus",
    "visited",
    "target",
    "enabled",
    "disabled",
    "checked",
    "indeterminate",
    "default",
    "valid",
    "invalid",
    "required",
    "optional",
    "read-only",
    "read-write",
    "in-range",
    "out-of-range",
    "selection",
    "first-line",
    "first-letter",
];

/// Read one selector. Nothing if the old engine could not.
fn parse_selector(text: &str) -> Option<(SelectorList<Simple>, Pseudo)> {
    let (text, pseudo) = split_pseudo_element(text.trim());
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(':') {
        out.push_str(&rest[..at]);
        let after = rest[at..].trim_start_matches(':');
        let end = after.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(after.len());
        let (name, colons) = (&after[..end], &rest[at..rest.len() - after.len()]);
        rest = &after[end..];
        let is_text = out.ends_with('\\') || out.rfind('[') > out.rfind(']');
        match name {
            _ if is_text => out.extend([colons, name]),
            // Newer than that engine.
            "is" | "where" | "has" => return None,
            "not" if !is_simple(rest.strip_prefix('(')?) => return None,
            "link" => out.push_str("[href]"),
            // A class that nothing has. It counts as much, and `:not()` of it is always true.
            _ if NEVER.contains(&name) || name.starts_with("-webkit-") => out.push_str(".\\:never"),
            _ => out.extend([colons, name]),
        }
    }
    out.push_str(rest);
    let list = SelectorList::parse(&SelParser, &mut Parser::new(&out), ParseRelative::No).ok()?;
    Some((list, pseudo))
}

/// Whether `:not(` is followed by a single tag, class or the like, and not by several.
fn is_simple(argument: &str) -> bool {
    let argument = argument.split(['(', ')']).next().unwrap_or("").trim();
    if argument.starts_with('[') {
        return argument.find(']') == Some(argument.len() - 1);
    }
    let after = argument.trim_start_matches(':').get(1..).unwrap_or("");
    !argument.starts_with(":not") && !after.contains(['.', '#', ':', '[', ',', ' ', '>', '+', '~'])
}

/// Origin, specificity, sheet and order. The built-in sheet comes first and loses to the
/// author sheets whatever its specificity; those compete with each other on specificity.
type Priority = (u8, u32, usize, u32);

/// The stylesheets of one document.
pub struct Cascade {
    sheets: Vec<Arc<Stylesheet>>,
    caches: SelectorCaches,
}

impl Cascade {
    pub fn new(sheets: Vec<Arc<Stylesheet>>) -> Self {
        Self { sheets, caches: SelectorCaches::default() }
    }

    /// The declarations that apply to an element, weakest first. `hints` are the
    /// HTML attributes that act like styles (`width`, `align`, ...): they beat the
    /// built-in sheet and lose to everything else.
    pub fn declarations(
        &mut self,
        el: ElementRef,
        pseudo: Pseudo,
        hints: &str,
        inline: &str,
    ) -> Vec<Decl> {
        let value = el.value();
        let mut hits: Vec<(Priority, &Rule)> = Vec::new();
        for (n, sheet) in self.sheets.iter().enumerate() {
            let mut candidates: Vec<u32> = sheet.universal.clone();
            let mut add = |found: Option<&Vec<u32>>| candidates.extend(found.into_iter().flatten());
            add(sheet.by_tag.get(value.name()));
            if let Some(id) = value.id() {
                add(sheet.by_id.get(id));
            }
            for class in value.classes() {
                add(sheet.by_class.get(class));
            }
            for index in candidates {
                let rule = &sheet.rules[index as usize];
                if rule.pseudo != pseudo {
                    continue;
                }
                let mut ctx = MatchingContext::new(
                    MatchingMode::Normal,
                    None,
                    &mut self.caches,
                    QuirksMode::NoQuirks,
                    NeedsSelectorFlags::No,
                    MatchingForInvalidation::No,
                );
                if matches_selector(&rule.selector, 0, None, &el, &mut ctx) {
                    let origin = u8::from(n > 0);
                    hits.push(((origin, rule.selector.specificity(), n, rule.order), rule));
                }
            }
        }
        hits.sort_by_key(|(key, _)| *key);

        let (hints, inline) = (parse_declarations(hints), parse_declarations(inline));
        let (built_in, author) = hits.split_at(hits.partition_point(|((origin, ..), _)| *origin == 0));
        let of = |hits: &[(_, &Rule)]| -> Vec<Decl> {
            hits.iter().flat_map(|(_, r)| r.decls.iter().cloned()).collect()
        };
        let ordered = of(built_in).into_iter().chain(hints).chain(of(author)).chain(inline);
        let (important, normal): (Vec<_>, Vec<_>) = ordered.partition(|d| d.important);
        normal.into_iter().chain(important).collect()
    }
}

/// Parse `prop: value; ...`, dropping anything malformed. That includes nested rules,
/// which the old engine skips together with what follows them up to the next `;`.
pub fn parse_declarations(body: &str) -> Vec<Decl> {
    split_top_level(body, ';')
        .into_iter()
        .filter_map(|decl| {
            let decl = strip_comments(decl);
            let (prop, value) = decl.split_once(':')?;
            let prop = prop.trim();
            let valid = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
            if prop.is_empty() || !prop.chars().all(valid) {
                return None;
            }
            let mut value = value.trim();
            let mut important = false;
            if let Some(at) = value.rfind('!') {
                if value[at + 1..].trim().eq_ignore_ascii_case("important") {
                    important = true;
                    value = value[..at].trim_end();
                }
            }
            let too_new = ["var(", "calc(", "min(", "max(", "clamp("];
            if value.is_empty() || prop.starts_with("--") || too_new.iter().any(|f| value.contains(f)) {
                return None;
            }
            Some(Decl { prop: prop.to_ascii_lowercase(), value: normalize(value), important })
        })
        .flat_map(|decl| if decl.prop == "font" { font_parts(&decl) } else { vec![decl] })
        .collect()
}

/// A value with single blanks, and in lower case but for strings and addresses.
fn normalize(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut verbatim_until = None;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match verbatim_until {
            _ if c == '\\' => {
                out.push(c);
                out.extend(chars.next());
            }
            Some(end) => {
                out.push(c);
                verbatim_until = Some(end).filter(|end| c != *end);
            }
            None if c.is_ascii_whitespace() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            None => {
                out.push(c.to_ascii_lowercase());
                match c {
                    '"' | '\'' => verbatim_until = Some(c),
                    '(' if out.ends_with("url(") => verbatim_until = Some(')'),
                    _ => {}
                }
            }
        }
    }
    out
}

/// What `font: italic bold 12px/1.5 Lato, sans-serif` stands for. Nothing if it has no
/// size and family: then it is not valid, or names a font of the window system.
fn font_parts(font: &Decl) -> Vec<Decl> {
    const NAMES: [&str; 5] = ["font-style", "font-weight", "font-size", "line-height", "font-family"];
    let part = |(prop, value): (&str, &str)| Decl {
        prop: prop.into(),
        value: value.into(),
        important: font.important,
    };
    if matches!(font.value.as_str(), "inherit" | "initial") {
        return NAMES.map(|name| part((name, &font.value))).into();
    }
    let value = font.value.replace(" /", "/").replace("/ ", "/");
    let mut values = ["normal"; 5];
    let mut rest = value.as_str();
    while let Some((word, after)) = rest.split_once(' ') {
        rest = after;
        match word {
            "normal" | "small-caps" => {}
            "italic" | "oblique" => values[0] = word,
            "bold" | "bolder" | "lighter" => values[1] = word,
            _ if word.len() == 3 && word.parse::<u16>().is_ok() => values[1] = word,
            _ => {
                let (size, height) = word.split_once('/').unwrap_or((word, "normal"));
                (values[2], values[3], values[4]) = (size, height, rest);
                return NAMES.into_iter().zip(values).map(part).collect();
            }
        }
    }
    Vec::new()
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let comment = &rest[start + 2..];
        rest = comment.find("*/").map_or("", |end| &comment[end + 2..]);
    }
    out.push_str(rest);
    out
}

/// Split on a separator that is not inside brackets, quotes or a comment.
pub fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut quote, mut start) = (0i32, None, 0);
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (_, '\\') => {
                chars.next();
            }
            (Some(q), _) => {
                if c == q {
                    quote = None;
                }
            }
            (None, '"' | '\'') => quote = Some(c),
            (None, '/') if s[i..].starts_with("/*") => {
                let end = s[i + 2..].find("*/").map_or(s.len(), |e| i + 2 + e + 2);
                while chars.peek().is_some_and(|(j, _)| *j < end) {
                    chars.next();
                }
            }
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth -= 1,
            (None, _) if c == sep && depth <= 0 => {
                parts.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

pub fn unquote(s: &str) -> String {
    s.trim().trim_matches(['"', '\'']).to_string()
}

fn split_pseudo_element(selector: &str) -> (String, Pseudo) {
    for (suffix, pseudo) in [
        ("::before", Pseudo::Before),
        (":before", Pseudo::Before),
        ("::after", Pseudo::After),
        (":after", Pseudo::After),
    ] {
        if let Some(base) = selector.strip_suffix(suffix) {
            let base = if base.is_empty() || base.ends_with([' ', '>', '+', '~']) {
                format!("{base}*")
            } else {
                base.to_string()
            };
            return (base, pseudo);
        }
    }
    (selector.to_string(), Pseudo::None)
}

/// Whether a media query list matches in the old engine: as `screen`, since Odoo
/// never asks wkhtmltopdf for `print`, and with a viewport of zero width.
fn media_applies(query: &str) -> bool {
    query.to_ascii_lowercase().split(',').any(|q| {
        let q = q.trim();
        let (q, wanted) = q.strip_prefix("not ").map_or((q, true), |q| (q, false));
        let matches = q.trim_start_matches("only ").split(" and ").all(|part| {
            let part = part.trim();
            matches!(part, "" | "all" | "screen") || part.starts_with("(max-width")
        });
        matches == wanted
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use scraper::Html;

    fn winner(css: &str, html: &str, target: &str, prop: &str) -> Option<String> {
        let doc = Html::parse_document(html);
        let sheets = vec![Arc::new(Stylesheet::default()), Arc::new(Stylesheet::parse(css))];
        let mut cascade = Cascade::new(sheets);
        let el = doc.select(&scraper::Selector::parse(target).unwrap()).next().unwrap();
        let inline = el.attr("style").unwrap_or("");
        cascade
            .declarations(el, Pseudo::None, "", inline)
            .into_iter()
            .rev()
            .find(|d| d.prop == prop)
            .map(|d| d.value)
    }

    #[test]
    fn specificity_then_order_then_importance() {
        let html = "<p id='a' class='b' style='color: teal'>x</p>";
        assert_eq!(winner("p{color:red}.b{color:blue}", html, "p", "color").unwrap(), "teal");
        assert_eq!(winner(".b{color:blue!important}#a{color:red}", html, "p", "color").unwrap(), "blue");
        let html = "<p id='a' class='b'>x</p>";
        assert_eq!(winner("#a{color:red}.b{color:blue}", html, "p", "color").unwrap(), "red");
        assert_eq!(winner(".b{color:red}.b{color:blue}", html, "p", "color").unwrap(), "blue");
    }

    #[test]
    fn unsupported_selector_does_not_drop_its_list() {
        let html = "<a class='b'>x</a>";
        let css = "a:hover, a::selection, .b { color: red }";
        assert_eq!(winner(css, html, "a", "color").unwrap(), "red");
    }

    #[test]
    fn selectors_odoo_uses() {
        let html =
            "<div class='o_table_standard'><table class='t'><tr><td>1</td><td>2</td></tr></table></div>";
        let css = ".o_table_standard table:not(.o_ignore_layout_styling) td:first-child{color:red}";
        assert_eq!(winner(css, html, "td", "color").unwrap(), "red");
        assert_eq!(winner(css, html, "td:last-child", "color"), None);
        let css = ".table>:not(caption)>*>*{color:red}";
        let html = "<table class='table'><tr><td>1</td></tr></table>";
        assert_eq!(winner(css, html, "td", "color").unwrap(), "red");
    }

    #[test]
    fn media_queries_match_as_in_wkhtmltopdf() {
        let html = "<p>x</p>";
        let color = |css| winner(css, html, "p", "color");
        assert_eq!(color("@media (min-width:1px){p{color:red}}"), None);
        assert_eq!(color("@media screen and (max-width:300px){p{color:red}}").unwrap(), "red");
        assert_eq!(color("@media print{p{color:red}}"), None);
        assert_eq!(color("@media not print{p{color:red}}").unwrap(), "red");
        assert_eq!(color("@media not screen{p{color:red}}"), None);
        let deep = |n| format!("{}p{{color:red}}{}", "@media all{".repeat(n), "}".repeat(n));
        assert_eq!(winner(&deep(5), html, "p", "color").unwrap(), "red");
        assert_eq!(winner(&deep(10_000), html, "p", "color"), None);
        assert_eq!(color("@media (prefers-reduced-motion:reduce){p{color:red}}"), None);
    }

    #[test]
    fn what_the_old_engine_cannot_parse_is_ignored() {
        let html = "<p>x</p>";
        let color = |css| winner(css, html, "p", "color");
        assert_eq!(color("p{color:red;color:var(--c)}").unwrap(), "red");
        assert_eq!(color("p{color:red}p:focus-visible,p{color:blue}").unwrap(), "red");
    }

    #[test]
    fn a_selector_the_old_engine_cannot_read_drops_the_rule() {
        let html = "<p class='x y'><a href='#'>x</a></p>";
        let color = |css, tag| winner(css, html, tag, "color");
        for unknown in [
            ":focus-visible",
            ":is(p)",
            "p:has(a)",
            "::marker",
            ":not(.a, .b)",
            ":not(.a.b)",
            ":not(:not(p))",
        ] {
            let css = format!("p, {unknown} {{ color: red }}");
            assert_eq!(winner(&css, html, "p", "color"), None, "{unknown}");
        }
        assert_eq!(color("; p { color: red }", "p"), None);
        assert_eq!(color("p { color: red };", "p").unwrap(), "red");
        // Known, but never true on paper.
        assert_eq!(color("p:hover, p::selection { color: red }", "p"), None);
        assert_eq!(color("p:not(:hover) { color: red }", "p").unwrap(), "red");
        assert_eq!(color("p:not(:first-child) { color: red }", "p"), None);
        assert_eq!(color("a:link { color: red }", "a").unwrap(), "red");
        assert_eq!(color("a[href='a:hover'], a[href='#'] { color: red }", "a").unwrap(), "red");
        // It counts as much as a class.
        assert_eq!(color("p:not(:hover) { color: red } p { color: blue }", "p").unwrap(), "red");
    }

    #[test]
    fn values_come_with_single_blanks_and_in_lower_case() {
        let value = |css| parse_declarations(css).remove(0).value;
        assert_eq!(value("Margin: 1PX\n\t  Auto"), "1px auto");
        assert_eq!(value("content: 'A  \\'B' ATTR(Title)"), "'A  \\'B' attr(title)");
        assert_eq!(value("background: URL(A  B.png) RED"), "url(A  B.png) red");
        assert_eq!(value("color: /*/ red; */ blue"), "blue");
    }

    #[test]
    fn nested_rules_are_skipped_up_to_the_next_semicolon() {
        // Measured on wkhtmltopdf 0.12.6.1.
        let html = "<p class='b'><i>x</i></p>";
        let size = |css| winner(css, html, "p", "font-size");
        assert_eq!(size("p { &.b { font-size: 40px; } }"), None);
        assert_eq!(size("p { &.b { color: red; font-size: 40px; } }"), None);
        assert_eq!(size("p { i { color: red; } font-size: 40px; }"), None);
        assert_eq!(size("p { i { color: red; } color: red; font-size: 40px; }").unwrap(), "40px");
        assert_eq!(size("p { font-size: 40px; i { color: red; } }").unwrap(), "40px");
        assert_eq!(size("i { b { color: red; } } p { font-size: 40px }").unwrap(), "40px");
        assert_eq!(winner("p { i { color: red; } }", html, "i", "color"), None);
    }

    #[test]
    fn values_may_contain_separators() {
        let d = parse_declarations("background:url('data:a;b,c'); /* x: y; */ color : RED !important");
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].value, "url('data:a;b,c')");
        assert_eq!((d[1].prop.as_str(), d[1].value.as_str(), d[1].important), ("color", "red", true));
    }

    #[test]
    fn font_faces_are_collected() {
        let s = Stylesheet::parse(
            "@font-face{font-family:'Lato';src:url('./x/Lato-Bol-webfont.woff?v=1') format('woff'),url(/f/Lato-Bol-webfont.ttf);font-weight:700}",
        );
        assert_eq!(s.font_faces, [FontFace { family: "lato".into(), weight: 700, italic: false }]);
    }

    #[test]
    fn the_short_form_of_a_font() {
        let parts = |css: &str| -> Vec<String> {
            parse_declarations(css).into_iter().map(|d| format!("{}={}", d.prop, d.value)).collect()
        };
        let rest = |style: &str, weight: &str, size: &str, height: &str, family: &str| {
            vec![
                format!("font-style={style}"),
                format!("font-weight={weight}"),
                format!("font-size={size}"),
                format!("line-height={height}"),
                format!("font-family={family}"),
            ]
        };
        assert_eq!(parts("font:10px/20px Arial"), rest("normal", "normal", "10px", "20px", "arial"));
        let long = "font: italic 700 1.2em 'Open Sans', serif";
        assert_eq!(parts(long), rest("italic", "700", "1.2em", "normal", "'Open Sans', serif"));
        for spaced in ["font: 9pt / 1.5 Lato", "font: 9pt/ 1.5 Lato", "font: 9pt /1.5 Lato"] {
            assert_eq!(parts(spaced), rest("normal", "normal", "9pt", "1.5", "lato"));
        }
        assert_eq!(parts("font: inherit")[4], "font-family=inherit");
        assert!(parts("font: menu").is_empty());
    }
}
