//! Computed style: turning cascaded declarations into the values layout needs.
//!
//! Like the engine it stands in for (see `css.rs`), this lays out in whole CSS
//! pixels: fixed lengths are truncated as they are read. Modern flexbox is
//! unknown to that engine, so only its `-webkit-box` ancestor exists here.

use std::rc::Rc;

use crate::boxes::decode_data_uri;
use crate::css::{split_top_level, unquote, Decl};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Len {
    Px(f32),
    Pct(f32),
}

impl Len {
    pub const ZERO: Len = Len::Px(0.0);

    pub fn resolve(self, base: f32) -> f32 {
        match self {
            Len::Px(px) => px,
            Len::Pct(pct) => whole(pct / 100.0 * base),
        }
    }

    /// The part known before the containing block is: nothing, for percentages.
    pub fn fixed(self) -> Option<f32> {
        match self {
            Len::Px(px) => Some(px),
            Len::Pct(_) => None,
        }
    }
}

/// Truncate to whole pixels, forgiving a float that landed just short of one.
pub fn whole(px: f32) -> f32 {
    (px + 0.01f32.copysign(px)).trunc()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Color {
    pub const BLACK: Color = Color { r: 0, g: 0, b: 0, a: 1.0 };
    pub const NONE: Color = Color { r: 0, g: 0, b: 0, a: 0.0 };

    pub fn visible(self) -> bool {
        self.a > 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    None,
    Block,
    ListItem,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Table,
    InlineTable,
    HeaderGroup,
    RowGroup,
    FooterGroup,
    Row,
    Cell,
    Caption,
    ColGroup,
    Col,
}

impl Display {
    pub fn is_inline_level(self) -> bool {
        use Display::*;
        matches!(self, Inline | InlineBlock | InlineFlex | InlineTable)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// The side the text starts from, and the other one.
    Start,
    End,
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VAlign {
    Baseline,
    Top,
    Middle,
    Bottom,
    Sub,
    Super,
    Shift(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhiteSpace {
    Normal,
    NoWrap,
    Pre,
    PreWrap,
    PreLine,
}

impl WhiteSpace {
    pub fn collapses(self) -> bool {
        matches!(self, Self::Normal | Self::NoWrap | Self::PreLine)
    }
    pub fn keeps_newlines(self) -> bool {
        matches!(self, Self::Pre | Self::PreWrap | Self::PreLine)
    }
    pub fn wraps(self) -> bool {
        !matches!(self, Self::NoWrap | Self::Pre)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Float {
    None,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pack {
    Start,
    Center,
    End,
    Between,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Items {
    Stretch,
    Start,
    Center,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStyle {
    None,
    Solid,
    Dashed,
    Dotted,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    /// Declared width. Use `used()`: a border with no style takes no space.
    pub width: f32,
    pub style: LineStyle,
    /// `None` means the element's text colour.
    pub color: Option<Color>,
}

impl Border {
    pub fn used(self) -> f32 {
        if self.style == LineStyle::None {
            0.0
        } else {
            self.width
        }
    }
}

/// Lines along the edges of a box that are not borders: width and colour by side.
pub type EdgeLines = [Option<(f32, Color)>; 4];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineHeight {
    Normal,
    Number(f32),
    Px(f32),
}

/// Side order everywhere: top, right, bottom, left.
#[derive(Debug, Clone)]
pub struct Style {
    // Inherited
    pub color: Color,
    pub font_family: Rc<Vec<String>>,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub line_height: LineHeight,
    pub text_align: Align,
    /// Right to left, as Arabic and Hebrew are written.
    pub rtl: bool,
    pub white_space: WhiteSpace,
    pub transform: Transform,
    pub letter_spacing: f32,
    pub text_indent: Len,
    pub visible: bool,
    pub collapse: bool,
    pub border_spacing: (f32, f32),
    pub list_marker: Marker,
    /// Words too long for their line may be cut anywhere.
    pub break_word: bool,
    /// Decorations reach descendants without being inherited in the CSS sense;
    /// for output the effect is the same.
    pub underline: bool,
    pub strike: bool,
    /// Product of the opacities of the element and its ancestors.
    pub opacity: f32,

    // Not inherited
    pub edge_lines: EdgeLines,
    pub display: Display,
    pub width: Option<Len>,
    pub min_width: Option<Len>,
    pub max_width: Option<Len>,
    pub height: Option<Len>,
    pub min_height: Option<Len>,
    pub max_height: Option<Len>,
    pub border_box: bool,
    /// `table-layout: fixed`
    pub fixed_layout: bool,
    pub margin: [Option<Len>; 4],
    pub padding: [Len; 4],
    pub border: [Border; 4],
    pub radius: f32,
    pub background: Color,
    pub valign: VAlign,
    pub float: Float,
    pub clear: bool,
    pub position: Position,
    pub inset: [Option<Len>; 4],
    /// `-webkit-transform: translate()`: percentages are of the box itself.
    pub translate: (Len, Len),
    pub shadow: Option<Shadow>,
    pub z_index: i32,
    pub clip: bool,
    // `-webkit-box-*`
    pub box_vertical: bool,
    pub box_reverse: bool,
    pub box_flex: f32,
    pub box_pack: Pack,
    pub box_align: Items,
    pub break_before: bool,
    pub break_after: bool,
    pub break_inside_avoid: bool,
    /// As written: `content_text` turns it into text.
    pub content: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transform {
    None,
    Upper,
    Lower,
    Capitalize,
}

/// A `box-shadow`, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    None,
    Disc,
    Circle,
    Square,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

const NO_BORDER: Border = Border { width: 3.0, style: LineStyle::None, color: None };

impl Default for Style {
    fn default() -> Self {
        Style {
            color: Color::BLACK,
            font_family: Rc::new(vec!["sans-serif".into()]),
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            line_height: LineHeight::Normal,
            text_align: Align::Start,
            rtl: false,
            white_space: WhiteSpace::Normal,
            transform: Transform::None,
            letter_spacing: 0.0,
            text_indent: Len::ZERO,
            visible: true,
            collapse: false,
            border_spacing: (0.0, 0.0),
            list_marker: Marker::Disc,
            break_word: false,
            underline: false,
            strike: false,
            opacity: 1.0,

            display: Display::Inline,
            width: None,
            min_width: None,
            max_width: None,
            height: None,
            min_height: None,
            max_height: None,
            border_box: false,
            fixed_layout: false,
            margin: [Some(Len::ZERO); 4],
            padding: [Len::ZERO; 4],
            border: [NO_BORDER; 4],
            radius: 0.0,
            background: Color::NONE,
            edge_lines: [None; 4],
            valign: VAlign::Baseline,
            float: Float::None,
            clear: false,
            position: Position::Static,
            inset: [None; 4],
            translate: (Len::ZERO, Len::ZERO),
            shadow: None,
            z_index: 0,
            clip: false,
            box_vertical: false,
            box_reverse: false,
            box_flex: 0.0,
            box_pack: Pack::Start,
            box_align: Items::Stretch,
            break_before: false,
            break_after: false,
            break_inside_avoid: false,
            content: None,
        }
    }
}

impl Style {
    /// The style a child starts from: inherited values kept, the rest reset.
    pub fn inherit(&self) -> Style {
        Style {
            color: self.color,
            font_family: self.font_family.clone(),
            font_size: self.font_size,
            font_weight: self.font_weight,
            italic: self.italic,
            line_height: self.line_height,
            text_align: self.text_align,
            rtl: self.rtl,
            white_space: self.white_space,
            transform: self.transform,
            letter_spacing: self.letter_spacing,
            text_indent: self.text_indent,
            visible: self.visible,
            collapse: self.collapse,
            border_spacing: self.border_spacing,
            list_marker: self.list_marker,
            break_word: self.break_word,
            underline: self.underline,
            strike: self.strike,
            opacity: self.opacity,
            ..Style::default()
        }
    }

    pub fn compute(parent: &Style, decls: &[Decl], root_font: f32) -> Style {
        let mut s = parent.inherit();

        // `em` in every other property refers to the element's own font size, so
        // that has to be known first.
        for d in decls.iter().filter(|d| d.prop == "font-size") {
            s.set_font_size(&d.value, parent, root_font);
        }
        for d in decls.iter().filter(|d| d.prop != "font-size") {
            s.apply(&d.prop, d.value.trim(), parent, root_font);
        }

        let last = |prop| decls.iter().rev().find(|d| d.prop == prop).map(|d| d.value.trim());
        if let Some(images) = last("background-image") {
            let or_empty = |prop| last(prop).unwrap_or("");
            s.edge_lines =
                edge_lines(images, or_empty("background-position"), or_empty("background-size"));
        }

        // CSS 2.1 9.7: floats and positioned boxes are block-level.
        if s.out_of_flow() {
            s.display = match s.display {
                Display::Inline | Display::InlineBlock => Display::Block,
                Display::InlineTable => Display::Table,
                Display::InlineFlex => Display::Flex,
                d => d,
            };
        }
        s
    }

    /// Whether the box floats or is positioned, so that others ignore it.
    pub fn out_of_flow(&self) -> bool {
        self.float != Float::None || matches!(self.position, Position::Absolute | Position::Fixed)
    }

    /// The size text is drawn and measured at. The old engine only draws whole pixel
    /// sizes, while `em` lengths still follow the exact one.
    pub fn text_size(&self) -> f32 {
        (self.font_size + 0.5).floor()
    }

    fn set_font_size(&mut self, value: &str, parent: &Style, root: f32) {
        let v = value.trim();
        self.font_size = match v {
            "inherit" => parent.font_size,
            "smaller" => parent.font_size / 1.2,
            "larger" => parent.font_size * 1.2,
            "xx-small" => 9.0,
            "x-small" => 10.0,
            "small" => 13.0,
            "medium" | "initial" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            _ => match raw_len(v, parent.font_size, root) {
                Some(Len::Px(px)) => px,
                Some(Len::Pct(pct)) => pct / 100.0 * parent.font_size,
                None => return,
            },
        };
    }

    fn apply(&mut self, prop: &str, v: &str, parent: &Style, root: f32) {
        let em = self.font_size;
        let len = |v: &str| parse_len(v, em, root);
        let px = |v: &str| parse_len(v, em, root).and_then(Len::fixed);

        if matches!(v, "inherit" | "unset") {
            self.inherit_one(prop, parent, v == "unset");
            return;
        }
        // An unknown keyword leaves the earlier value alone, as a browser would.
        macro_rules! set {
            ($field:expr, $value:expr) => {
                if let Some(x) = $value {
                    $field = x;
                }
            };
        }
        match prop {
            "color" => set!(self.color, parse_color(v, parent.color)),
            "background-color" => set!(self.background, parse_color(v, self.color)),
            "background" => {
                // Only the colour layer matters for a printed report.
                self.background = split_top_level(v, ' ')
                    .into_iter()
                    .find_map(|p| parse_color(p, self.color))
                    .unwrap_or(Color::NONE);
            }
            "opacity" => {
                if let Some(o) = parse_number(v) {
                    self.opacity = parent.opacity * o.clamp(0.0, 1.0);
                }
            }
            "visibility" => self.visible = v == "visible",

            "font-family" => {
                self.font_family = Rc::new(split_top_level(v, ',').into_iter().map(unquote).collect())
            }
            "font-weight" => set!(self.font_weight, parse_weight(v, parent.font_weight)),
            "font-style" => self.italic = v == "italic" || v.starts_with("oblique"),
            "line-height" => set!(
                self.line_height,
                match v {
                    "normal" => Some(LineHeight::Normal),
                    _ => match parse_number(v) {
                        Some(n) => Some(LineHeight::Number(n)),
                        None => len(v).map(|l| LineHeight::Px(l.resolve(em))),
                    },
                }
            ),
            "text-align" => set!(
                self.text_align,
                match v {
                    "start" | "initial" | "-webkit-auto" => Some(Align::Start),
                    "end" => Some(Align::End),
                    "left" | "-webkit-left" => Some(Align::Left),
                    "center" | "-webkit-center" => Some(Align::Center),
                    "right" | "-webkit-right" => Some(Align::Right),
                    "justify" => Some(Align::Justify),
                    _ => None,
                }
            ),
            "direction" => set!(
                self.rtl,
                match v {
                    "rtl" => Some(true),
                    "ltr" | "initial" => Some(false),
                    _ => None,
                }
            ),
            "white-space" => set!(
                self.white_space,
                match v {
                    "normal" | "initial" => Some(WhiteSpace::Normal),
                    "nowrap" => Some(WhiteSpace::NoWrap),
                    "pre" => Some(WhiteSpace::Pre),
                    "pre-wrap" | "break-spaces" => Some(WhiteSpace::PreWrap),
                    "pre-line" => Some(WhiteSpace::PreLine),
                    _ => None,
                }
            ),
            "text-transform" => {
                self.transform = match v {
                    "uppercase" => Transform::Upper,
                    "lowercase" => Transform::Lower,
                    "capitalize" => Transform::Capitalize,
                    _ => Transform::None,
                }
            }
            "letter-spacing" => {
                self.letter_spacing = raw_len(v, em, root).and_then(Len::fixed).unwrap_or(0.0)
            }
            "text-indent" => set!(self.text_indent, len(v)),
            "word-wrap" | "overflow-wrap" => self.break_word = v == "break-word",
            "word-break" => self.break_word |= v == "break-all",
            "text-decoration" => {
                if v.contains("underline") {
                    self.underline = true;
                }
                if v.contains("line-through") {
                    self.strike = true;
                }
                if v == "none" {
                    self.underline = parent.underline;
                    self.strike = parent.strike;
                }
            }
            "list-style" | "list-style-type" => {
                for word in v.split_whitespace() {
                    set!(self.list_marker, parse_marker(word));
                }
            }

            "display" => set!(self.display, parse_display(v)),
            "width" => set!(self.width, size(v, &len)),
            "min-width" => set!(self.min_width, size(v, &len)),
            "max-width" => set!(self.max_width, size(v, &len)),
            "height" => set!(self.height, size(v, &len)),
            "min-height" => set!(self.min_height, size(v, &len)),
            "max-height" => set!(self.max_height, size(v, &len)),
            "box-sizing" => self.border_box = v == "border-box",
            "table-layout" => self.fixed_layout = v == "fixed",

            "margin" => {
                if let Some(sides) = four(v, |p| size(p, &len)) {
                    self.margin = sides;
                }
            }
            "margin-top" => set!(self.margin[0], size(v, &len)),
            "margin-right" | "-webkit-margin-end" => set!(self.margin[1], size(v, &len)),
            "margin-bottom" => set!(self.margin[2], size(v, &len)),
            "margin-left" | "-webkit-margin-start" => set!(self.margin[3], size(v, &len)),
            "padding" => {
                if let Some(sides) = four(v, len) {
                    self.padding = sides;
                }
            }
            "padding-top" => set!(self.padding[0], len(v)),
            "padding-right" | "-webkit-padding-end" => set!(self.padding[1], len(v)),
            "padding-bottom" => set!(self.padding[2], len(v)),
            "padding-left" | "-webkit-padding-start" => set!(self.padding[3], len(v)),

            "border-collapse" => self.collapse = v == "collapse",
            "border-spacing" => {
                let mut parts = v.split_whitespace().filter_map(px);
                if let Some(x) = parts.next() {
                    self.border_spacing = (x, parts.next().unwrap_or(x));
                }
            }
            // The old engine only knows the first name, and only reports that shift a box
            // by its own size use it. Turning and scaling are not supported.
            "-webkit-transform" => self.translate = translate(v, len).unwrap_or((Len::ZERO, Len::ZERO)),
            "box-shadow" => self.shadow = shadow(v, self.color, len),
            "border-radius" => {
                let first = v.split([' ', '/']).next().unwrap_or("");
                // 50% is only ever used for circles; any large radius draws one.
                self.radius = match len(first) {
                    Some(Len::Px(px)) => px,
                    Some(Len::Pct(pct)) if pct > 0.0 => 1e4,
                    _ => 0.0,
                };
            }
            _ if prop.starts_with("border") => self.apply_border(prop, v, &px),

            "vertical-align" => set!(
                self.valign,
                match v {
                    "baseline" | "initial" => Some(VAlign::Baseline),
                    "top" | "text-top" => Some(VAlign::Top),
                    "middle" => Some(VAlign::Middle),
                    "bottom" | "text-bottom" => Some(VAlign::Bottom),
                    "sub" => Some(VAlign::Sub),
                    "super" => Some(VAlign::Super),
                    _ => len(v).map(|l| VAlign::Shift(l.resolve(em * 1.2))),
                }
            ),
            "float" => {
                self.float = match v {
                    "left" => Float::Left,
                    "right" => Float::Right,
                    _ => Float::None,
                }
            }
            "clear" => self.clear = v != "none",
            "position" => {
                self.position = match v {
                    "relative" => Position::Relative,
                    "absolute" => Position::Absolute,
                    "fixed" => Position::Fixed,
                    _ => Position::Static,
                }
            }
            "top" => set!(self.inset[0], size(v, &len)),
            "right" => set!(self.inset[1], size(v, &len)),
            "bottom" => set!(self.inset[2], size(v, &len)),
            "left" => set!(self.inset[3], size(v, &len)),
            "z-index" => self.z_index = v.parse().unwrap_or(0),
            "overflow" | "overflow-x" | "overflow-y" => self.clip = v == "hidden",

            "-webkit-box-orient" => self.box_vertical = matches!(v, "vertical" | "block-axis"),
            "-webkit-box-direction" => self.box_reverse = v == "reverse",
            "-webkit-box-flex" => set!(self.box_flex, parse_number(v)),
            "-webkit-box-pack" => {
                self.box_pack = match v {
                    "center" => Pack::Center,
                    "end" => Pack::End,
                    "justify" => Pack::Between,
                    _ => Pack::Start,
                }
            }
            "-webkit-box-align" => {
                self.box_align = match v {
                    "start" | "baseline" => Items::Start,
                    "center" => Items::Center,
                    "end" => Items::End,
                    _ => Items::Stretch,
                }
            }

            "page-break-before" => self.break_before = is_page_break(v),
            "page-break-after" => self.break_after = is_page_break(v),
            "page-break-inside" => self.break_inside_avoid = v.starts_with("avoid"),
            "content" => {
                self.content = content_text(v, |_| None).map(|_| v.to_string());
            }
            _ => {}
        }
    }

    fn apply_border(&mut self, prop: &str, v: &str, px: &dyn Fn(&str) -> Option<f32>) {
        let rest = prop.trim_start_matches("border").trim_start_matches('-');
        let (sides, aspect): (&[usize], &str) = match rest.split_once('-') {
            None => match rest {
                "" => (&[0, 1, 2, 3], ""),
                "top" => (&[0], ""),
                "right" => (&[1], ""),
                "bottom" => (&[2], ""),
                "left" => (&[3], ""),
                "width" | "style" | "color" => (&[0, 1, 2, 3], rest),
                _ => return,
            },
            Some(("top", a)) => (&[0], a),
            Some(("right", a)) => (&[1], a),
            Some(("bottom", a)) => (&[2], a),
            Some(("left", a)) => (&[3], a),
            _ => return,
        };
        let color = self.color;
        let parts = split_top_level(v, ' ');
        let parts: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
        if aspect.is_empty() {
            // The shorthand resets whatever it does not mention.
            let mut b = NO_BORDER;
            for p in &parts {
                if let Some(style) = parse_line_style(p) {
                    b.style = style;
                } else if let Some(w) = border_width(p, px) {
                    b.width = w;
                } else if let Some(c) = parse_color(p, color) {
                    b.color = Some(c);
                }
            }
            for &i in sides {
                self.border[i] = b;
            }
            return;
        }
        for (n, &i) in sides.iter().enumerate() {
            // One to four values, in the usual top/right/bottom/left order.
            let pick = match (parts.len(), n) {
                (0, _) => return,
                (1, _) => 0,
                (2, n) => n % 2,
                (3, 3) => 1,
                (_, n) => n.min(parts.len() - 1),
            };
            let p = parts[pick];
            match aspect {
                "width" => self.border[i].width = border_width(p, px).unwrap_or(self.border[i].width),
                "style" => self.border[i].style = parse_line_style(p).unwrap_or(self.border[i].style),
                "color" => self.border[i].color = parse_color(p, color).or(self.border[i].color),
                _ => {}
            }
        }
    }

    fn inherit_one(&mut self, prop: &str, parent: &Style, unset: bool) {
        // Everything in `inherit()` is already the parent's value.
        let source = if unset { &Style::default() } else { parent };
        match prop {
            "color" => self.color = parent.color,
            "font-weight" => self.font_weight = parent.font_weight,
            "font-style" => self.italic = parent.italic,
            "font-family" => self.font_family = parent.font_family.clone(),
            "text-align" => self.text_align = parent.text_align,
            "direction" => self.rtl = parent.rtl,
            "line-height" => self.line_height = parent.line_height,
            "white-space" => self.white_space = parent.white_space,
            "background-color" | "background" => self.background = source.background,
            "vertical-align" => self.valign = source.valign,
            "width" => self.width = source.width,
            "height" => self.height = source.height,
            "display" => self.display = source.display,
            "border" => self.border = source.border,
            "border-color" => {
                for i in 0..4 {
                    self.border[i].color = source.border[i].color;
                }
            }
            "border-width" => {
                for i in 0..4 {
                    self.border[i].width = source.border[i].width;
                }
            }
            "border-style" => {
                for i in 0..4 {
                    self.border[i].style = source.border[i].style;
                }
            }
            "margin" => self.margin = source.margin,
            "padding" => self.padding = source.padding,
            _ => {}
        }
    }
}

/// Odoo's *boxed* tables draw their inner lines as one-pixel images, stretched along
/// an edge of the cell. Other background images are not supported.
fn edge_lines(images: &str, positions: &str, sizes: &str) -> EdgeLines {
    let (positions, sizes) = (split_top_level(positions, ','), split_top_level(sizes, ','));
    let mut lines = EdgeLines::default();
    // The first image is on top.
    for (i, image) in split_top_level(images, ',').into_iter().enumerate().rev() {
        let Some(color) = one_pixel(image) else { continue };
        let position = positions[i % positions.len()];
        let has = |word| position.split_whitespace().any(|p| p == word);
        let size: Vec<&str> = sizes[i % sizes.len()].split_whitespace().collect();
        let px = |v: &str| v.strip_suffix("px")?.parse::<f32>().ok();
        match size[..] {
            [w, "100%"] => {
                if let Some(w) = px(w) {
                    lines[if has("right") { 1 } else { 3 }] = Some((w, color));
                }
            }
            ["100%", h] => {
                if let Some(h) = px(h) {
                    lines[if has("bottom") { 2 } else { 0 }] = Some((h, color));
                }
            }
            _ => {}
        }
    }
    lines
}

/// The colour of a GIF of one pixel.
fn one_pixel(image: &str) -> Option<Color> {
    let url = image.trim().strip_prefix("url(")?.strip_suffix(')')?;
    let (bytes, _) = decode_data_uri(url.trim_matches(['"', '\'', ' ']))?;
    let is_gif = bytes.get(..3)?.eq_ignore_ascii_case(b"gif");
    let one_by_one = bytes.get(6..10)? == [1, 0, 1, 0];
    let palette = bytes.get(13..16).filter(|_| bytes[10] & 0x80 != 0)?;
    (is_gif && one_by_one).then(|| Color { r: palette[0], g: palette[1], b: palette[2], a: 1.0 })
}

fn is_page_break(v: &str) -> bool {
    matches!(v, "always" | "left" | "right")
}

/// `None` is a parse failure, `Some(None)` is `auto` / `none`.
fn size(v: &str, len: &dyn Fn(&str) -> Option<Len>) -> Option<Option<Len>> {
    match v {
        "auto" | "none" | "initial" => Some(None),
        _ => len(v).map(Some),
    }
}

fn four<T: Copy>(v: &str, parse: impl Fn(&str) -> Option<T>) -> Option<[T; 4]> {
    let parts: Option<Vec<T>> =
        split_top_level(v, ' ').into_iter().filter(|p| !p.is_empty()).map(parse).collect();
    Some(match parts?.as_slice() {
        [a] => [*a; 4],
        [a, b] => [*a, *b, *a, *b],
        [a, b, c] => [*a, *b, *c, *b],
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => return None,
    })
}

fn parse_display(v: &str) -> Option<Display> {
    Some(match v {
        "none" => Display::None,
        "block" => Display::Block,
        "list-item" => Display::ListItem,
        "inline" => Display::Inline,
        "inline-block" => Display::InlineBlock,
        "-webkit-box" => Display::Flex,
        "-webkit-inline-box" => Display::InlineFlex,
        "table" => Display::Table,
        "inline-table" => Display::InlineTable,
        "table-header-group" => Display::HeaderGroup,
        "table-row-group" => Display::RowGroup,
        "table-footer-group" => Display::FooterGroup,
        "table-row" => Display::Row,
        "table-cell" => Display::Cell,
        "table-caption" => Display::Caption,
        "table-column-group" => Display::ColGroup,
        "table-column" => Display::Col,
        _ => return None,
    })
}

fn parse_marker(v: &str) -> Option<Marker> {
    Some(match v {
        "none" => Marker::None,
        "disc" => Marker::Disc,
        "circle" => Marker::Circle,
        "square" => Marker::Square,
        "decimal" => Marker::Decimal,
        "lower-alpha" | "lower-latin" => Marker::LowerAlpha,
        "upper-alpha" | "upper-latin" => Marker::UpperAlpha,
        "lower-roman" => Marker::LowerRoman,
        "upper-roman" => Marker::UpperRoman,
        _ => return None,
    })
}

fn parse_line_style(v: &str) -> Option<LineStyle> {
    Some(match v {
        "none" | "hidden" => LineStyle::None,
        "dashed" => LineStyle::Dashed,
        "dotted" => LineStyle::Dotted,
        "solid" | "double" | "groove" | "ridge" | "inset" | "outset" => LineStyle::Solid,
        _ => return None,
    })
}

fn border_width(v: &str, px: &dyn Fn(&str) -> Option<f32>) -> Option<f32> {
    match v {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        _ => px(v),
    }
}

fn parse_weight(v: &str, parent: u16) -> Option<u16> {
    match v {
        "normal" | "initial" => Some(400),
        "bold" => Some(700),
        "bolder" => Some(match parent {
            0..=349 => 400,
            350..=549 => 700,
            _ => 900,
        }),
        "lighter" => Some(match parent {
            0..=549 => 100,
            550..=749 => 400,
            _ => 700,
        }),
        _ => v.parse::<f32>().ok().map(|n| n.clamp(1.0, 1000.0) as u16),
    }
}

pub fn parse_color(v: &str, current: Color) -> Option<Color> {
    let v = v.trim();
    if v.eq_ignore_ascii_case("currentcolor") {
        return Some(current);
    }
    // A bare number would otherwise be read as a hex colour without its `#`.
    if v.is_empty() || v.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-') {
        return None;
    }
    if !v.starts_with('#') && !v.contains('(') && v.chars().any(|c| !c.is_ascii_alphabetic()) {
        return None;
    }
    let bare_hex = !v.starts_with('#') && !v.contains('(') && v.chars().all(|c| c.is_ascii_hexdigit());
    if bare_hex {
        return None;
    }
    let [r, g, b, a] = csscolorparser::parse(v).ok()?.to_rgba8();
    Some(Color { r, g, b, a: a as f32 / 255.0 })
}

fn parse_number(v: &str) -> Option<f32> {
    if v.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None; // "inf", "nan"
    }
    v.parse().ok()
}

/// `translate(x, y)`, `translateX(x)` or `translateY(y)`.
fn translate(v: &str, len: impl Fn(&str) -> Option<Len>) -> Option<(Len, Len)> {
    let (name, args) = v.strip_suffix(')')?.split_once('(')?;
    let (first, second) = args.split_once(',').unwrap_or((args, "0"));
    let (first, second) = (len(first)?, len(second)?);
    match name.trim() {
        "translate" => Some((first, second)),
        "translateX" => Some((first, Len::ZERO)),
        "translateY" => Some((Len::ZERO, first)),
        _ => None,
    }
}

/// The first of the shadows, if it is on the outside.
fn shadow(v: &str, current: Color, len: impl Fn(&str) -> Option<Len>) -> Option<Shadow> {
    let (mut sizes, mut color) = (Vec::new(), current);
    for part in split_top_level(split_top_level(v, ',').first()?, ' ') {
        match len(part).and_then(Len::fixed) {
            Some(px) => sizes.push(px),
            None if part.trim().is_empty() => {}
            None => color = parse_color(part, current)?, // `inset` and `none` end here
        }
    }
    let size = |i: usize| sizes.get(i).copied().unwrap_or(0.0);
    (sizes.len() >= 2 && color.visible()).then(|| Shadow {
        x: size(0),
        y: size(1),
        blur: size(2).max(0.0),
        spread: size(3),
        color,
    })
}

/// Parse a length or percentage, truncating lengths to whole pixels.
pub fn parse_len(v: &str, em: f32, root: f32) -> Option<Len> {
    Some(match raw_len(v, em, root)? {
        Len::Px(px) => Len::Px(whole(px)),
        pct => pct,
    })
}

fn raw_len(v: &str, em: f32, root: f32) -> Option<Len> {
    let v = v.trim().to_ascii_lowercase();
    let is_number =
        |(i, c): &(usize, char)| c.is_ascii_digit() || *c == '.' || (*i == 0 && matches!(c, '-' | '+'));
    let split = v.char_indices().find(|p| !is_number(p)).map_or(v.len(), |(i, _)| i);
    let n: f32 = v[..split].parse().ok()?;
    let factor = match &v[split..] {
        "" if n == 0.0 => 1.0, // only zero may go without a unit
        "%" => return Some(Len::Pct(n)),
        "px" => 1.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "em" => em,
        "rem" => root,
        "ex" => em * 0.5,
        _ => return None,
    };
    Some(Len::Px(n * factor))
}

/// The text of a CSS string, with `\f095`-style escapes decoded.
/// The text a `content` value stands for: strings and `attr()`s in a row.
pub fn content_text<'a>(v: &str, attr: impl Fn(&str) -> Option<&'a str>) -> Option<String> {
    let mut out = String::new();
    let mut rest = v.trim();
    while !rest.is_empty() {
        rest = if rest.starts_with(['"', '\'']) {
            css_string(rest, &mut out)
        } else {
            let (name, after) = rest.strip_prefix("attr(")?.split_once(')')?;
            out.push_str(attr(name.trim()).unwrap_or(""));
            after
        }
        .trim_start();
    }
    (!v.is_empty()).then_some(out)
}

/// Read a string and return what follows it.
fn css_string<'a>(v: &'a str, out: &mut String) -> &'a str {
    let quote = v.chars().next().unwrap_or('"');
    let mut chars = v[quote.len_utf8()..].chars().peekable();
    while let Some(c) = chars.next() {
        if c == quote {
            break;
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = String::new();
        while hex.len() < 6 && chars.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
            hex.extend(chars.next());
        }
        if hex.is_empty() {
            out.extend(chars.next());
            continue;
        }
        chars.next_if(|c| *c == ' ');
        out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
    }
    let left: usize = chars.map(char::len_utf8).sum();
    &v[v.len() - left..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::parse_declarations;

    fn style(css: &str) -> Style {
        Style::compute(&Style::default(), &parse_declarations(css), 16.0)
    }

    #[test]
    fn lengths_are_whole_pixels() {
        assert_eq!(parse_len("1.5rem", 10.0, 16.0), Some(Len::Px(24.0)));
        assert_eq!(parse_len("11mm", 16.0, 16.0), Some(Len::Px(41.0)));
        assert_eq!(parse_len("-.9px", 16.0, 16.0), Some(Len::Px(0.0)));
        assert_eq!(parse_len("25.4mm", 10.0, 16.0), Some(Len::Px(96.0)));
        assert_eq!(parse_len("0", 10.0, 16.0), Some(Len::ZERO));
        assert_eq!(parse_len("12", 10.0, 16.0), None);
        assert_eq!(Len::Pct(41.666_668).resolve(874.0), 364.0);
    }

    #[test]
    fn border_shorthands() {
        let s = style("border-bottom: 1px solid #111827");
        assert_eq!(s.border[2].used(), 1.0);
        assert_eq!(s.border[0].used(), 0.0);
        let s = style("border: 1px solid red; border-top-style: none; border-width: 0 2px");
        assert_eq!(s.border.map(Border::used), [0.0, 2.0, 0.0, 2.0]);
        assert_eq!(style("border: 0 none").border[0].used(), 0.0);
        // Bootstrap 5 tables set the width alone; without a style nothing shows.
        assert_eq!(style("border-width: 1px").border[0].used(), 0.0);
    }

    #[test]
    fn one_pixel_images_along_the_edges() {
        let gif = |rgb: &str| {
            format!("url(\"data:image/gif,GIF89a%01%00%01%00%80%00%00{rgb}%00%00%00,%00%00%00%00%01%00%01%00%00%02%02D%01%00;\")")
        };
        let place = "background-position: right top, left bottom; background-size: 1px 100%, 100% 1px";
        let grey = Color { r: 0xce, g: 0xd4, b: 0xda, a: 1.0 };
        let both = format!("background-image: {0}, {0}; {place}", gif("%CE%D4%DA"));
        assert_eq!(style(&both).edge_lines, [None, Some((1.0, grey)), Some((1.0, grey)), None]);
        let bottom = format!("background-image: none, {}; {place}", gif("%CE%D4%DA"));
        assert_eq!(style(&bottom).edge_lines, [None, None, Some((1.0, grey)), None]);
        assert_eq!(style("background-image: url(x.png)").edge_lines, [None; 4]);
        assert_eq!(style("background-image: url(data:image/gif,GIF)").edge_lines, [None; 4]);
    }

    #[test]
    fn font_size_is_known_before_em_lengths() {
        assert_eq!(style("padding: 1em; font-size: 20px").padding[0], Len::Px(20.0));
        assert_eq!(style("font-size: .9em").font_size, 14.4);
    }

    #[test]
    fn only_the_old_flexbox_exists() {
        // What Odoo's autoprefixer makes of `display: flex`.
        let s = style("display: -webkit-box; display: -webkit-flex; display: flex");
        assert_eq!(s.display, Display::Flex);
        assert_eq!(style("display: block; display: grid").display, Display::Block);
    }

    #[test]
    fn colors_are_not_confused_with_numbers_or_words() {
        assert_eq!(parse_color("1px", Color::BLACK), None);
        assert_eq!(parse_color("solid", Color::BLACK), None);
        assert_eq!(parse_color("add", Color::BLACK), None);
        assert_eq!(parse_color("RGB(255, 0, 0)", Color::BLACK).unwrap().r, 255);
        assert!(!parse_color("transparent", Color::BLACK).unwrap().visible());
    }

    #[test]
    fn content_escapes() {
        let text = |css: &str| {
            content_text(&style(css).content?, |name| (name == "data-icon").then_some("work"))
        };
        assert_eq!(text(r#"content: "\f095""#).unwrap(), "\u{f095}");
        assert_eq!(text(r#"content: attr(data-icon) "_f""#).unwrap(), "work_f");
        assert_eq!(text("content: attr(title)").unwrap(), "");
        assert_eq!(text("content: none"), None);
    }
}
