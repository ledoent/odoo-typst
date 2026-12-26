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

/// An `@font-face` rule: which file provides a family at a weight and style.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFace {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub files: Vec<String>,
}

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
        sheet.add_rules(css);
        sheet
    }

    fn add_rules(&mut self, css: &str) {
        let mut p = Parser::new(css);
        loop {
            p.skip_whitespace();
            let start = p.position();
            let at_rule = match p.next() {
                Err(_) => return,
                Ok(Token::AtKeyword(name)) => Some(name.to_ascii_lowercase()),
                Ok(Token::CDO | Token::CDC | Token::Semicolon) => continue,
                Ok(Token::CurlyBracketBlock) => continue,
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
                Some("media") if media_applies(&prelude["@media".len()..]) => self.add_rules(body),
                Some("font-face") => self.add_font_face(body),
                Some(_) => {}
            }
        }
    }

    fn add_style_rule(&mut self, prelude: &str, body: &str) {
        let decls = parse_declarations(body);
        if decls.is_empty() || TOO_NEW.iter().any(|name| prelude.contains(name)) {
            return;
        }
        let decls = Arc::new(decls);
        for text in split_top_level(prelude, ',') {
            // The parser here knows no `:hover` and the like, which are valid but
            // never match in print. They must not take the rest of their list down
            // with them, so each selector is parsed alone.
            let (text, pseudo) = split_pseudo_element(text.trim());
            let mut input = Parser::new(&text);
            let Ok(list) = SelectorList::parse(&SelParser, &mut input, ParseRelative::No) else {
                continue;
            };
            for selector in list.slice() {
                let index = self.rules.len() as u32;
                self.bucket(selector).push(index);
                self.rules.push(Rule {
                    selector: selector.clone(),
                    pseudo,
                    order: index,
                    decls: decls.clone(),
                });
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
        let mut face =
            FontFace { family: String::new(), weight: 400, italic: false, files: Vec::new() };
        for d in parse_declarations(body) {
            match d.prop.as_str() {
                "font-family" => face.family = unquote(&d.value),
                "font-weight" => {
                    face.weight = match d.value.trim() {
                        "bold" => 700,
                        v => v.parse().unwrap_or(400),
                    }
                }
                "font-style" => face.italic = d.value.trim() != "normal",
                "src" => {
                    for part in d.value.split("url(").skip(1) {
                        let url = unquote(part.split(')').next().unwrap_or("").trim());
                        let path = url.split(['?', '#']).next().unwrap_or("");
                        if let Some(name) = path.rsplit('/').next().filter(|n| !n.is_empty()) {
                            face.files.push(name.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
        if !face.family.is_empty() && !face.files.is_empty() {
            self.font_faces.push(face);
        }
    }
}

/// Selector syntax the old engine rejects, and with it the whole rule.
const TOO_NEW: &[&str] = &[
    ":is(", ":where(", ":has(", ":focus-visible", ":focus-within", ":placeholder-shown",
    "::placeholder", "::marker", "::file-selector-button", ":-moz-", "::-moz-", ":-ms-", "::-ms-",
];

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
        // (important, sheet, specificity, order) sorts by cascade priority. The
        // built-in sheet comes first and loses to the author sheets whatever its
        // specificity; author sheets compete with each other on specificity.
        let mut hits: Vec<((u8, u32, usize, u32), &Rule)> = Vec::new();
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
            Some(Decl { prop: prop.to_ascii_lowercase(), value: value.to_string(), important })
        })
        .flat_map(|decl| if decl.prop == "font" { font_parts(&decl) } else { vec![decl] })
        .collect()
}

/// What `font: italic bold 12px/1.5 Lato, sans-serif` stands for. Nothing if it has no
/// size and family: then it is not valid, or names a font of the window system.
fn font_parts(font: &Decl) -> Vec<Decl> {
    let names = ["font-style", "font-weight", "font-size", "line-height", "font-family"];
    let mut values = ["normal"; 5].map(String::from);
    if matches!(font.value.as_str(), "inherit" | "unset") {
        values = std::array::from_fn(|_| font.value.clone());
    } else {
        let mut rest = font.value.as_str();
        loop {
            let Some((word, after)) = rest.split_once(char::is_whitespace) else {
                return Vec::new();
            };
            rest = after.trim_start();
            match word {
                "normal" | "small-caps" => {}
                "italic" | "oblique" => values[0] = word.into(),
                "bold" | "bolder" | "lighter" => values[1] = word.into(),
                _ if word.len() == 3 && word.parse::<u16>().is_ok() => values[1] = word.into(),
                _ => {
                    // `12px/1.5`, also with spaces around the slash.
                    let (size, mut height) = word.split_once('/').unwrap_or((word, ""));
                    values[2] = size.into();
                    if let Some(after) = rest.strip_prefix('/') {
                        rest = after.trim_start();
                        height = "";
                    }
                    if height.is_empty() && (word.ends_with('/') || font.value.contains(" /")) {
                        let Some((next, after)) = rest.split_once(char::is_whitespace) else {
                            return Vec::new();
                        };
                        (height, rest) = (next, after.trim_start());
                    }
                    if !height.is_empty() {
                        values[3] = height.into();
                    }
                    values[4] = rest.into();
                    break;
                }
            }
        }
    }
    let parts = names.into_iter().zip(values);
    parts.map(|(prop, value)| Decl { prop: prop.into(), value, important: font.important }).collect()
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start..].find("*/").map_or("", |end| &rest[start + end + 2..]);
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
        q.split(" and ").all(|part| {
            let part = part.trim().trim_start_matches("only ").trim();
            matches!(part, "" | "all" | "screen") || part.starts_with("(max-width")
        })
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
        assert_eq!(
            winner(".b{color:blue!important}#a{color:red}", html, "p", "color").unwrap(),
            "blue"
        );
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
        let html = "<div class='o_table_standard'><table class='t'><tr><td>1</td><td>2</td></tr></table></div>";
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
        assert_eq!((d[1].prop.as_str(), d[1].value.as_str(), d[1].important), ("color", "RED", true));
    }

    #[test]
    fn font_faces_are_collected() {
        let s = Stylesheet::parse(
            "@font-face{font-family:'Lato';src:url('./x/Lato-Bol-webfont.woff?v=1') format('woff'),url(/f/Lato-Bol-webfont.ttf);font-weight:700}",
        );
        assert_eq!(s.font_faces[0].family, "Lato");
        assert_eq!(s.font_faces[0].weight, 700);
        assert_eq!(s.font_faces[0].files, ["Lato-Bol-webfont.woff", "Lato-Bol-webfont.ttf"]);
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
        assert_eq!(parts("font:10px/20px Arial"), rest("normal", "normal", "10px", "20px", "Arial"));
        let long = "font: italic 700 1.2em 'Open Sans', serif";
        assert_eq!(parts(long), rest("italic", "700", "1.2em", "normal", "'Open Sans', serif"));
        for spaced in ["font: 9pt / 1.5 Lato", "font: 9pt/ 1.5 Lato", "font: 9pt /1.5 Lato"] {
            assert_eq!(parts(spaced), rest("normal", "normal", "9pt", "1.5", "Lato"));
        }
        assert_eq!(parts("font: inherit")[4], "font-family=inherit");
        assert!(parts("font: menu").is_empty());
    }
}
