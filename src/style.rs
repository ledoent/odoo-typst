//! Computed style: turning cascaded declarations into the values layout needs.
//!
//! Like the engine it stands in for (see `css.rs`), this lays out in whole CSS
//! pixels: fixed lengths are truncated as they are read. Modern flexbox is
//! unknown to that engine, so only its `-webkit-box` ancestor exists here.

use std::ops::Range;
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

    fn is_negative(self) -> bool {
        matches!(self, Len::Px(n) | Len::Pct(n) if n < 0.0)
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

    /// Whether it only means something inside a table.
    pub fn is_table_part(self) -> bool {
        use Display::*;
        matches!(self, HeaderGroup | RowGroup | FooterGroup | Row | Cell | Caption | ColGroup | Col)
    }

    /// What it becomes for a box that floats, has a position or sits in a flex box.
    pub fn blockified(self) -> Display {
        match self {
            Display::Inline | Display::InlineBlock => Display::Block,
            Display::InlineTable => Display::Table,
            Display::InlineFlex => Display::Flex,
            d => d,
        }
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
    /// Whether the font size goes back to a length.
    pub sized: bool,
    pub font_weight: u16,
    pub italic: bool,
    pub line_height: LineHeight,
    pub text_align: Align,
    /// `-webkit-center`
    pub center_blocks: bool,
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
    pub caption_below: bool,
    /// Words too long for their line may be cut anywhere.
    pub break_word: bool,
    /// All words may.
    pub break_all: bool,
    /// Decorations reach descendants without being inherited in the CSS sense;
    /// for output the effect is the same.
    pub underline: bool,
    pub strike: bool,
    /// Product of the opacities of the element and its ancestors.
    pub opacity: f32,
    /// The background of the inline elements that text is in.
    pub mark: Color,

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
    /// By corner, from the top left one clockwise.
    pub radius: [Len; 4],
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
            sized: false,
            font_weight: 400,
            italic: false,
            line_height: LineHeight::Normal,
            text_align: Align::Start,
            center_blocks: false,
            rtl: false,
            white_space: WhiteSpace::Normal,
            transform: Transform::None,
            letter_spacing: 0.0,
            text_indent: Len::ZERO,
            visible: true,
            collapse: false,
            border_spacing: (0.0, 0.0),
            list_marker: Marker::Disc,
            caption_below: false,
            break_word: false,
            break_all: false,
            underline: false,
            strike: false,
            opacity: 1.0,
            mark: Color::NONE,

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
            radius: [Len::ZERO; 4],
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
            sized: self.sized,
            font_weight: self.font_weight,
            italic: self.italic,
            line_height: self.line_height,
            text_align: self.text_align,
            center_blocks: self.center_blocks,
            rtl: self.rtl,
            white_space: self.white_space,
            transform: self.transform,
            letter_spacing: self.letter_spacing,
            text_indent: self.text_indent,
            visible: self.visible,
            collapse: self.collapse,
            border_spacing: self.border_spacing,
            list_marker: self.list_marker,
            caption_below: self.caption_below,
            break_word: self.break_word,
            break_all: self.break_all,
            underline: self.underline,
            strike: self.strike,
            opacity: self.opacity,
            mark: self.mark,
            ..Style::default()
        }
    }

    pub fn compute(parent: &Style, decls: &[Decl], root_font: f32) -> Style {
        let mut s = parent.inherit();
        (s.underline, s.strike) = (false, false);
        let apply = |s: &mut Style, d: &Decl| match d.value.as_str() {
            "inherit" => s.copy(&d.prop, parent),
            "initial" => s.copy(&d.prop, &Style::default()),
            v => s.apply(&d.prop, v, parent, root_font),
        };
        // The others need these: `em` is the element's own font size, `start` a side, and a
        // border has the colour of the text.
        let is_first =
            |d: &&Decl| matches!(d.prop.as_str(), "direction" | "font-family" | "font-size" | "color");
        decls.iter().filter(is_first).for_each(|d| apply(&mut s, d));
        // Without a size of its own, `monospace` is 13 pixels high where other text is 16.
        if !s.sized && s.is_monospace() != parent.is_monospace() {
            s.font_size *= if s.is_monospace() { 13.0 / 16.0 } else { 16.0 / 13.0 };
        }
        decls.iter().filter(|d| !is_first(d)).for_each(|d| apply(&mut s, d));

        // `background` sets the images too, and the reports only use it for a colour.
        let shorthand = decls.iter().rposition(|d| d.prop == "background").map_or(0, |i| i + 1);
        let last =
            |prop| decls[shorthand..].iter().rev().find(|d| d.prop == prop).map(|d| d.value.as_str());
        if let Some(images) = last("background-image") {
            let or_empty = |prop| last(prop).unwrap_or("");
            s.edge_lines =
                edge_lines(images, or_empty("background-position"), or_empty("background-size"));
        }

        // CSS 2.1 9.7: floats and positioned boxes are block-level.
        if s.out_of_flow() {
            s.display = s.display.blockified();
        }
        let apart = matches!(s.display, Display::Table | Display::InlineTable | Display::InlineBlock);
        if !apart && !s.out_of_flow() {
            s.underline |= parent.underline;
            s.strike |= parent.strike;
        }
        if s.center_blocks && matches!(s.display, Display::Table | Display::InlineTable) {
            // It does not go for what is in a table.
            (s.center_blocks, s.text_align) = (false, Align::Start);
        }
        if s.display != Display::Inline {
            s.mark = Color::NONE;
        } else if s.background.visible() {
            s.mark = s.background;
        }
        // <center> and `align="center"` move whole blocks, not only text.
        let has_no_margins = s.margin[1] == Some(Len::ZERO) && s.margin[3] == Some(Len::ZERO);
        if parent.center_blocks && has_no_margins && !s.display.is_inline_level() && !s.out_of_flow() {
            (s.margin[1], s.margin[3]) = (None, None);
        }
        s
    }

    fn is_monospace(&self) -> bool {
        self.font_family.len() == 1 && self.font_family[0] == "monospace"
    }

    /// Whether the box floats or is positioned, so that others ignore it.
    pub fn out_of_flow(&self) -> bool {
        self.float != Float::None || matches!(self.position, Position::Absolute | Position::Fixed)
    }

    /// Whether a block draws nothing and only positions its children.
    pub fn is_transparent(&self) -> bool {
        !self.background.visible()
            && self.border.iter().all(|b| b.used() == 0.0)
            && self.padding.iter().all(|p| *p == Len::ZERO)
            && self.height.and_then(Len::fixed).is_none()
            && self.min_height.and_then(Len::fixed).is_none_or(|h| h == 0.0)
            && !self.clip
            && self.position == Position::Static
            && self.opacity > 0.0
            && self.visible
            && !self.break_inside_avoid
            && self.translate == (Len::ZERO, Len::ZERO)
            && self.shadow.is_none()
    }

    /// Whether an element in a line looks like a box, and not only like marked text.
    pub fn has_box(&self) -> bool {
        let padded = self.padding.iter().any(|p| p.fixed().is_none_or(|px| px > 0.0));
        self.border.iter().any(|b| b.used() > 0.0) || self.background.visible() && padded
    }

    /// The size text is drawn and measured at. The old engine only draws whole pixel
    /// sizes, while `em` lengths still follow the exact one.
    pub fn text_size(&self) -> f32 {
        (self.font_size + 0.5).floor()
    }

    fn set_font_size(&mut self, v: &str, parent: &Style, root: f32) {
        let size = match v {
            "smaller" => parent.font_size / 1.2,
            "larger" => parent.font_size * 1.2,
            "xx-small" => 9.0,
            "x-small" => 10.0,
            "small" => 13.0,
            "medium" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            _ => match raw_len(v, parent.font_size, root) {
                Some(Len::Px(px)) if px >= 0.0 => px,
                Some(Len::Pct(pct)) if pct >= 0.0 => pct / 100.0 * parent.font_size,
                _ => return,
            },
        };
        self.font_size = size;
        // A keyword or a share of the parent's says nothing about `monospace`.
        let is_length = v.starts_with(|c: char| !c.is_ascii_alphabetic());
        let is_share =
            v.ends_with(['%', 'x']) && !v.ends_with("px") || v.ends_with("em") && !v.ends_with("rem");
        self.sized = if is_share { parent.sized } else { is_length };
    }

    /// Set a property. What the old engine cannot read leaves the earlier value alone.
    fn apply(&mut self, prop: &str, v: &str, parent: &Style, root: f32) {
        let em = self.font_size;
        let len = |v: &str| parse_len(v, em, root);
        let positive = |v: &str| len(v).filter(|l| !l.is_negative());
        let px = |v: &str| positive(v).and_then(Len::fixed);
        // `Some(None)` is no length: `auto` or `none`, whichever the property has.
        let margin = |v: &str| if v == "auto" { Some(None) } else { len(v).map(Some) };
        let size = |v: &str, none: &str| if v == none { Some(None) } else { positive(v).map(Some) };
        let color = self.color;

        macro_rules! set {
            ($field:expr, $value:expr) => {
                if let Some(x) = $value {
                    $field = x;
                }
            };
        }
        match physical(prop, self.rtl) {
            "color" => set!(self.color, parse_color(v, parent.color)),
            "background-color" => set!(self.background, parse_color(v, color)),
            "background" => set!(self.background, background(v, color)),
            "opacity" => {
                set!(self.opacity, parse_number(v).map(|o| parent.opacity * o.clamp(0.0, 1.0)))
            }
            "visibility" => {
                set!(self.visible, pick(v, &[("visible", true), ("hidden", false), ("collapse", false)]))
            }

            "font-size" => self.set_font_size(v, parent, root),
            "font-family" => {
                self.font_family = Rc::new(split_top_level(v, ',').into_iter().map(unquote).collect())
            }
            "font-weight" => set!(self.font_weight, parse_weight(v, parent.font_weight)),
            "font-style" => {
                set!(self.italic, pick(v, &[("normal", false), ("italic", true), ("oblique", true)]))
            }
            "line-height" => set!(
                self.line_height,
                match parse_number(v) {
                    _ if v == "normal" => Some(LineHeight::Normal),
                    Some(n) => Some(LineHeight::Number(n)).filter(|_| n >= 0.0),
                    None => positive(v).map(|l| LineHeight::Px(l.resolve(em))),
                }
            ),
            "text-align" => {
                let align = pick(v.trim_start_matches("-webkit-"), TEXT_ALIGN);
                set!(self.text_align, align);
                if align.is_some() {
                    self.center_blocks = v == "-webkit-center";
                }
            }
            "direction" => set!(self.rtl, pick(v, &[("ltr", false), ("rtl", true)])),
            "white-space" => set!(self.white_space, pick(v, WHITE_SPACE)),
            "text-transform" => set!(self.transform, pick(v, TRANSFORM)),
            "letter-spacing" => {
                let parsed = if v == "normal" { Some(Len::ZERO) } else { raw_len(v, em, root) };
                set!(self.letter_spacing, parsed.and_then(Len::fixed));
            }
            "text-indent" => set!(self.text_indent, len(v)),
            "word-wrap" | "overflow-wrap" => {
                set!(self.break_word, pick(v, &[("normal", false), ("break-word", true)]))
            }
            "word-break" => {
                self.break_word |= v == "break-word";
                let known = [("normal", false), ("break-word", false), ("break-all", true)];
                set!(self.break_all, pick(v, &known));
            }
            "text-decoration" => {
                const KNOWN: [&str; 5] = ["none", "underline", "overline", "line-through", "blink"];
                let words: Vec<&str> = v.split(' ').collect();
                if words.iter().all(|w| KNOWN.contains(w)) {
                    self.underline = words.contains(&"underline");
                    self.strike = words.contains(&"line-through");
                }
            }
            "list-style" | "list-style-type" => {
                for word in v.split(' ') {
                    set!(self.list_marker, pick(word, MARKER));
                }
            }

            "display" => set!(self.display, pick(v, DISPLAY)),
            "width" => set!(self.width, size(v, "auto")),
            "min-width" => set!(self.min_width, size(v, "")),
            "max-width" => set!(self.max_width, size(v, "none")),
            "height" => set!(self.height, size(v, "auto")),
            "min-height" => set!(self.min_height, size(v, "")),
            "max-height" => set!(self.max_height, size(v, "none")),
            "box-sizing" => {
                set!(self.border_box, pick(v, &[("content-box", false), ("border-box", true)]))
            }
            "table-layout" => set!(self.fixed_layout, pick(v, &[("auto", false), ("fixed", true)])),

            "margin" => set!(self.margin, four(v, margin)),
            "margin-top" => set!(self.margin[0], margin(v)),
            "margin-right" => set!(self.margin[1], margin(v)),
            "margin-bottom" => set!(self.margin[2], margin(v)),
            "margin-left" => set!(self.margin[3], margin(v)),
            "padding" => set!(self.padding, four(v, positive)),
            "padding-top" => set!(self.padding[0], positive(v)),
            "padding-right" => set!(self.padding[1], positive(v)),
            "padding-bottom" => set!(self.padding[2], positive(v)),
            "padding-left" => set!(self.padding[3], positive(v)),
            "top" => set!(self.inset[0], margin(v)),
            "right" => set!(self.inset[1], margin(v)),
            "bottom" => set!(self.inset[2], margin(v)),
            "left" => set!(self.inset[3], margin(v)),

            "border-collapse" => {
                set!(self.collapse, pick(v, &[("separate", false), ("collapse", true)]))
            }
            "caption-side" => {
                set!(self.caption_below, pick(v, &[("top", false), ("bottom", true)]))
            }
            "border-spacing" => {
                let (x, y) = v.split_once(' ').unwrap_or((v, v));
                set!(self.border_spacing, px(x).zip(px(y)));
            }
            "border-radius" => {
                set!(self.radius, four(v.split('/').next().unwrap_or(v).trim(), positive))
            }
            "border-top-left-radius" => set!(self.radius[0], corner(v, positive)),
            "border-top-right-radius" => set!(self.radius[1], corner(v, positive)),
            "border-bottom-right-radius" => set!(self.radius[2], corner(v, positive)),
            "border-bottom-left-radius" => set!(self.radius[3], corner(v, positive)),
            _ if prop.starts_with("border") => {
                let Some((sides, part)) = border_parts(prop) else { return };
                let mut new = self.border;
                let read = match part {
                    "" => border(v, color, &px).map(|b| new = [b; 4]),
                    "width" => four(v, |v| border_width(v, &px))
                        .map(|w| (0..4).for_each(|i| new[i].width = w[i])),
                    "style" => four(v, |v| pick(v, LINE_STYLE))
                        .map(|s| (0..4).for_each(|i| new[i].style = s[i])),
                    _ => four(v, |v| parse_color(v, color))
                        .map(|c| (0..4).for_each(|i| new[i].color = Some(c[i]))),
                };
                if read.is_some() {
                    self.border[sides.clone()].copy_from_slice(&new[sides]);
                }
            }
            // The old engine only knows the first name, and only reports that shift a box
            // by its own size use it. Turning and scaling are not supported.
            "-webkit-transform" => self.translate = translate(v, len).unwrap_or((Len::ZERO, Len::ZERO)),
            "box-shadow" => set!(self.shadow, shadow(v, color, len)),

            "vertical-align" => set!(
                self.valign,
                pick(v, VALIGN).or_else(|| Some(VAlign::Shift(len(v)?.resolve(em * 1.2))))
            ),
            "float" => {
                let sides = [("none", Float::None), ("left", Float::Left), ("right", Float::Right)];
                set!(self.float, pick(v, &sides));
            }
            "clear" => {
                let sides = [("none", false), ("left", true), ("right", true), ("both", true)];
                set!(self.clear, pick(v, &sides));
            }
            "position" => set!(self.position, pick(v, POSITION)),
            "z-index" => set!(self.z_index, if v == "auto" { Some(0) } else { v.parse().ok() }),
            "overflow" | "overflow-x" | "overflow-y" => {
                let known = [("visible", false), ("hidden", true), ("auto", true), ("scroll", true)];
                set!(self.clip, pick(v, &known));
            }

            "-webkit-box-orient" => {
                let ways = [
                    ("horizontal", false),
                    ("inline-axis", false),
                    ("vertical", true),
                    ("block-axis", true),
                ];
                set!(self.box_vertical, pick(v, &ways));
            }
            "-webkit-box-direction" => {
                set!(self.box_reverse, pick(v, &[("normal", false), ("reverse", true)]))
            }
            "-webkit-box-flex" => set!(self.box_flex, parse_number(v)),
            "-webkit-box-pack" => set!(self.box_pack, pick(v, BOX_PACK)),
            "-webkit-box-align" => set!(self.box_align, pick(v, BOX_ALIGN)),

            "page-break-before" => set!(self.break_before, pick(v, PAGE_BREAK)),
            "page-break-after" => set!(self.break_after, pick(v, PAGE_BREAK)),
            "page-break-inside" => {
                set!(self.break_inside_avoid, pick(v, &[("auto", false), ("avoid", true)]))
            }
            "content" => self.content = content_text(v, |_| None).map(|_| v.to_string()),
            _ => {}
        }
    }

    /// `inherit` and `initial`: take the value of a property from another style.
    fn copy(&mut self, prop: &str, from: &Style) {
        macro_rules! copy {
            ($($($prop:literal)|+ => $($field:ident $([$side:literal])?),+;)*) => {
                match physical(prop, self.rtl) {
                    $($($prop)|+ => {
                        $(self.$field $([$side])? = from.$field $([$side])?.clone();)+
                    })*
                    _ => {
                        let Some((sides, part)) = border_parts(prop) else { return };
                        for i in sides {
                            let (to, from) = (&mut self.border[i], from.border[i]);
                            match part {
                                "width" => to.width = from.width,
                                "style" => to.style = from.style,
                                "color" => to.color = from.color,
                                _ => *to = from,
                            }
                        }
                    }
                }
            };
        }
        copy! {
            "color" => color;
            "background" | "background-color" => background;
            "opacity" => opacity;
            "visibility" => visible;
            "font-size" => font_size, sized;
            "font-family" => font_family;
            "font-weight" => font_weight;
            "font-style" => italic;
            "line-height" => line_height;
            "text-align" => text_align, center_blocks;
            "direction" => rtl;
            "white-space" => white_space;
            "text-transform" => transform;
            "letter-spacing" => letter_spacing;
            "text-indent" => text_indent;
            "word-wrap" | "overflow-wrap" => break_word;
            "word-break" => break_all;
            "text-decoration" => underline, strike;
            "list-style" | "list-style-type" => list_marker;
            "display" => display;
            "width" => width;
            "min-width" => min_width;
            "max-width" => max_width;
            "height" => height;
            "min-height" => min_height;
            "max-height" => max_height;
            "box-sizing" => border_box;
            "table-layout" => fixed_layout;
            "margin" => margin;
            "margin-top" => margin[0];
            "margin-right" => margin[1];
            "margin-bottom" => margin[2];
            "margin-left" => margin[3];
            "padding" => padding;
            "padding-top" => padding[0];
            "padding-right" => padding[1];
            "padding-bottom" => padding[2];
            "padding-left" => padding[3];
            "top" => inset[0];
            "right" => inset[1];
            "bottom" => inset[2];
            "left" => inset[3];
            "border-collapse" => collapse;
            "border-spacing" => border_spacing;
            "caption-side" => caption_below;
            "border-radius" => radius;
            "-webkit-transform" => translate;
            "box-shadow" => shadow;
            "vertical-align" => valign;
            "float" => float;
            "clear" => clear;
            "position" => position;
            "z-index" => z_index;
            "overflow" => clip;
            "-webkit-box-orient" => box_vertical;
            "-webkit-box-direction" => box_reverse;
            "-webkit-box-flex" => box_flex;
            "-webkit-box-pack" => box_pack;
            "-webkit-box-align" => box_align;
            "page-break-before" => break_before;
            "page-break-after" => break_after;
            "page-break-inside" => break_inside_avoid;
            "content" => content;
        }
    }
}

/// The name of a property that is about the start or the end of a line.
fn physical(prop: &str, rtl: bool) -> &str {
    match (prop, rtl) {
        ("-webkit-margin-start", false) | ("-webkit-margin-end", true) => "margin-left",
        ("-webkit-margin-start", true) | ("-webkit-margin-end", false) => "margin-right",
        ("-webkit-padding-start", false) | ("-webkit-padding-end", true) => "padding-left",
        ("-webkit-padding-start", true) | ("-webkit-padding-end", false) => "padding-right",
        _ => prop,
    }
}

/// Look a keyword up.
fn pick<T: Copy>(v: &str, known: &[(&str, T)]) -> Option<T> {
    known.iter().find(|(name, _)| *name == v).map(|(_, value)| *value)
}

const TEXT_ALIGN: &[(&str, Align)] = &[
    ("start", Align::Start),
    ("auto", Align::Start),
    ("end", Align::End),
    ("left", Align::Left),
    ("center", Align::Center),
    ("right", Align::Right),
    ("justify", Align::Justify),
];
const WHITE_SPACE: &[(&str, WhiteSpace)] = &[
    ("normal", WhiteSpace::Normal),
    ("nowrap", WhiteSpace::NoWrap),
    ("pre", WhiteSpace::Pre),
    ("pre-wrap", WhiteSpace::PreWrap),
    ("pre-line", WhiteSpace::PreLine),
];
const TRANSFORM: &[(&str, Transform)] = &[
    ("none", Transform::None),
    ("uppercase", Transform::Upper),
    ("lowercase", Transform::Lower),
    ("capitalize", Transform::Capitalize),
];
const DISPLAY: &[(&str, Display)] = &[
    ("none", Display::None),
    ("block", Display::Block),
    ("list-item", Display::ListItem),
    ("inline", Display::Inline),
    ("inline-block", Display::InlineBlock),
    ("-webkit-box", Display::Flex),
    ("-webkit-inline-box", Display::InlineFlex),
    ("table", Display::Table),
    ("inline-table", Display::InlineTable),
    ("table-header-group", Display::HeaderGroup),
    ("table-row-group", Display::RowGroup),
    ("table-footer-group", Display::FooterGroup),
    ("table-row", Display::Row),
    ("table-cell", Display::Cell),
    ("table-caption", Display::Caption),
    ("table-column-group", Display::ColGroup),
    ("table-column", Display::Col),
];
const POSITION: &[(&str, Position)] = &[
    ("static", Position::Static),
    ("relative", Position::Relative),
    ("absolute", Position::Absolute),
    ("fixed", Position::Fixed),
];
const VALIGN: &[(&str, VAlign)] = &[
    ("baseline", VAlign::Baseline),
    ("top", VAlign::Top),
    ("text-top", VAlign::Top),
    ("middle", VAlign::Middle),
    ("bottom", VAlign::Bottom),
    ("text-bottom", VAlign::Bottom),
    ("sub", VAlign::Sub),
    ("super", VAlign::Super),
];
const MARKER: &[(&str, Marker)] = &[
    ("none", Marker::None),
    ("disc", Marker::Disc),
    ("circle", Marker::Circle),
    ("square", Marker::Square),
    ("decimal", Marker::Decimal),
    ("lower-alpha", Marker::LowerAlpha),
    ("lower-latin", Marker::LowerAlpha),
    ("upper-alpha", Marker::UpperAlpha),
    ("upper-latin", Marker::UpperAlpha),
    ("lower-roman", Marker::LowerRoman),
    ("upper-roman", Marker::UpperRoman),
];
const LINE_STYLE: &[(&str, LineStyle)] = &[
    ("none", LineStyle::None),
    ("hidden", LineStyle::None),
    ("dashed", LineStyle::Dashed),
    ("dotted", LineStyle::Dotted),
    ("solid", LineStyle::Solid),
    ("double", LineStyle::Solid),
    ("groove", LineStyle::Solid),
    ("ridge", LineStyle::Solid),
    ("inset", LineStyle::Solid),
    ("outset", LineStyle::Solid),
];
const BOX_PACK: &[(&str, Pack)] =
    &[("start", Pack::Start), ("center", Pack::Center), ("end", Pack::End), ("justify", Pack::Between)];
const BOX_ALIGN: &[(&str, Items)] = &[
    ("stretch", Items::Stretch),
    ("start", Items::Start),
    ("baseline", Items::Start),
    ("center", Items::Center),
    ("end", Items::End),
];
const PAGE_BREAK: &[(&str, bool)] =
    &[("auto", false), ("avoid", false), ("always", true), ("left", true), ("right", true)];

/// The sides a border property is about, and what of the border: everything if empty.
fn border_parts(prop: &str) -> Option<(Range<usize>, &str)> {
    let rest = prop.strip_prefix("border")?.trim_start_matches('-');
    let (side, part) = rest.split_once('-').unwrap_or((rest, ""));
    let (sides, part) = match side {
        "top" => (0..1, part),
        "right" => (1..2, part),
        "bottom" => (2..3, part),
        "left" => (3..4, part),
        _ => (0..4, rest),
    };
    matches!(part, "" | "width" | "style" | "color").then_some((sides, part))
}

/// A border from its short form, which resets whatever it does not mention.
fn border(v: &str, current: Color, px: &dyn Fn(&str) -> Option<f32>) -> Option<Border> {
    let mut b = NO_BORDER;
    for word in split_top_level(v, ' ') {
        if let Some(style) = pick(word, LINE_STYLE) {
            b.style = style;
        } else if let Some(width) = border_width(word, px) {
            b.width = width;
        } else {
            b.color = Some(parse_color(word, current)?);
        }
    }
    Some(b)
}

/// The colour of a `background`. Nothing if the old engine would not take all of it.
fn background(v: &str, current: Color) -> Option<Color> {
    const WORDS: [&str; 17] = [
        "none",
        "repeat",
        "repeat-x",
        "repeat-y",
        "no-repeat",
        "space",
        "round",
        "scroll",
        "fixed",
        "local",
        "left",
        "right",
        "top",
        "bottom",
        "center",
        "border-box",
        "padding-box",
    ];
    let mut color = Color::NONE;
    for word in split_top_level(split_top_level(v, ',').last()?, ' ') {
        let image = word.starts_with("url(") || word.starts_with("-webkit-");
        if image || WORDS.contains(&word) || raw_len(word, 0.0, 0.0).is_some() {
            continue;
        }
        color = parse_color(word, current)?;
    }
    Some(color)
}

/// The first radius of a corner: the old engine takes a second one, which is not supported.
fn corner(v: &str, len: impl Fn(&str) -> Option<Len>) -> Option<Len> {
    len(v.split(' ').next()?)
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

/// One to four values, for the sides or corners from the top on.
fn four<T: Copy>(v: &str, parse: impl Fn(&str) -> Option<T>) -> Option<[T; 4]> {
    let parts: Option<Vec<T>> = split_top_level(v, ' ').into_iter().map(parse).collect();
    Some(match parts?.as_slice() {
        [a] => [*a; 4],
        [a, b] => [*a, *b, *a, *b],
        [a, b, c] => [*a, *b, *c, *b],
        [a, b, c, d] => [*a, *b, *c, *d],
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
        "normal" => Some(400),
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
        _ => v.parse().ok().filter(|n| n % 100 == 0 && (100..=900).contains(n)),
    }
}

pub fn parse_color(v: &str, current: Color) -> Option<Color> {
    if v == "currentcolor" {
        return Some(current);
    }
    // The parser knows more than the old engine: hex colours without `#` or with an alpha,
    // `rgb(1 2 3 / 4%)`, and other colour spaces.
    let known = match v.split_once('(') {
        Some((name, args)) => matches!(name, "rgb" | "rgba" | "hsl" | "hsla") && args.contains(','),
        None if v.starts_with('#') => matches!(v.len(), 4 | 7),
        None => v.contains(|c: char| c > 'f') && v.chars().all(|c| c.is_ascii_alphabetic()),
    };
    let [r, g, b, a] = csscolorparser::parse(v).ok().filter(|_| known)?.to_rgba8();
    Some(Color { r, g, b, a: a as f32 / 255.0 })
}

/// Longer than any report, and short enough to calculate with.
const MAX_LEN: f32 = 1e5;

fn parse_number(v: &str) -> Option<f32> {
    let n: f32 = v.parse().ok()?;
    // "inf" and "nan" are numbers for Rust.
    (!v.contains(char::is_alphabetic)).then(|| n.clamp(-MAX_LEN, MAX_LEN))
}

/// `translate(x, y)`, `translateX(x)` or `translateY(y)`.
fn translate(v: &str, len: impl Fn(&str) -> Option<Len>) -> Option<(Len, Len)> {
    let (name, args) = v.strip_suffix(')')?.split_once('(')?;
    let (first, second) = args.split_once(',').unwrap_or((args, "0"));
    let (first, second) = (len(first)?, len(second)?);
    match name.trim() {
        "translate" => Some((first, second)),
        "translatex" => Some((first, Len::ZERO)),
        "translatey" => Some((Len::ZERO, first)),
        _ => None,
    }
}

/// The first of the shadows, if it is on the outside.
fn shadow(v: &str, current: Color, len: impl Fn(&str) -> Option<Len>) -> Option<Option<Shadow>> {
    let (mut sizes, mut color) = (Vec::new(), current);
    for word in split_top_level(split_top_level(v, ',').first()?, ' ') {
        match len(word).and_then(Len::fixed) {
            Some(px) => sizes.push(px),
            None if word == "none" || word == "inset" => return Some(None),
            None => color = parse_color(word, current)?,
        }
    }
    let size = |i: usize| sizes.get(i).copied().unwrap_or(0.0);
    let shadow = Shadow { x: size(0), y: size(1), blur: size(2).max(0.0), spread: size(3), color };
    (sizes.len() >= 2).then(|| Some(shadow).filter(|_| color.visible()))
}

/// Parse a length or percentage, truncating lengths to whole pixels.
pub fn parse_len(v: &str, em: f32, root: f32) -> Option<Len> {
    Some(match raw_len(v, em, root)? {
        Len::Px(px) => Len::Px(whole(px)),
        pct => pct,
    })
}

fn raw_len(v: &str, em: f32, root: f32) -> Option<Len> {
    let is_number =
        |(i, c): &(usize, char)| c.is_ascii_digit() || *c == '.' || (*i == 0 && matches!(c, '-' | '+'));
    let split = v.char_indices().find(|p| !is_number(p)).map_or(v.len(), |(i, _)| i);
    let n = parse_number(&v[..split])?;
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
    Some(Len::Px((n * factor).clamp(-MAX_LEN, MAX_LEN)))
}

/// The text a `content` value stands for: strings and `attr()`s in a row.
pub fn content_text<'a>(v: &str, attr: impl Fn(&str) -> Option<&'a str>) -> Option<String> {
    let mut out = String::new();
    let mut rest = v;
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

/// Read a string, `\f095`-style escapes decoded, and return what follows it.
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
    fn corners_have_their_own_radius() {
        let radius = |css: &str| style(css).radius.map(|r| r.resolve(200.0));
        assert_eq!(radius("border-radius: 1px 2px 3px"), [1.0, 2.0, 3.0, 2.0]);
        assert_eq!(radius("border-radius: 0 0 5% 12px / 3px"), [0.0, 0.0, 10.0, 12.0]);
        assert_eq!(
            radius("border-radius: 4px; border-top-right-radius: 0; border-bottom-left-radius: 1px 9px"),
            [4.0, 0.0, 4.0, 1.0]
        );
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
    fn what_cannot_be_read_leaves_the_earlier_value() {
        let same = |css: &str, more: &str| {
            assert_eq!(
                format!("{:?}", style(css)),
                format!("{:?}", style(&format!("{css};{more}"))),
                "{more}"
            );
        };
        same("float: right", "float: inline-end");
        same("position: relative", "position: sticky");
        same("overflow: hidden", "overflow: clip");
        same("font-style: italic", "font-style: bogus");
        same("font-weight: 700", "font-weight: 650");
        same("text-transform: uppercase", "text-transform: math-auto");
        same("text-decoration: underline", "text-decoration: underline dotted");
        same("width: 5px; height: 5px; padding: 5px", "width: -1px; height: -1px; padding: -1px 0");
        same("margin: 5px; width: 5px", "margin: none; width: none; margin: unset");
        same("color: red", "color: #ff000080; color: rgb(0 0 0); color: oklch(1 0 0)");
        same("border: 1px solid red", "border: 2px solid #ff000080; border-color: rgb(0 0 0)");
        same("background: red", "background: linear-gradient(red, blue)");
        same("border-radius: 1px 2px", "border-radius: a");
    }

    #[test]
    fn inherit_and_initial() {
        let parent =
            style("margin: 1px 2px; border: 3px solid red; width: 9px; color: blue; float: left");
        let child = |css: &str| Style::compute(&parent, &parse_declarations(css), 16.0);
        assert_eq!(child("margin: inherit").margin, parent.margin);
        assert_eq!(child("margin-left: inherit").margin[3], Some(Len::Px(2.0)));
        assert_eq!(
            child("border-top: inherit").border,
            [parent.border[0], NO_BORDER, NO_BORDER, NO_BORDER]
        );
        assert_eq!(child("border: 1px dotted; border-width: inherit").border[2].width, 3.0);
        assert_eq!(
            (child("width: inherit").width, child("width: 1px; width: initial").width),
            (parent.width, None)
        );
        assert_eq!(
            (child("color: initial").color, child("color: inherit").color),
            (Color::BLACK, parent.color)
        );
        assert_eq!(child("float: inherit").float, Float::Left);
        assert_eq!(child("vertical-align: top; vertical-align: initial").valign, VAlign::Baseline);
    }

    #[test]
    fn lines_under_text_stop_at_boxes_of_their_own() {
        let parent = style("text-decoration: underline");
        let child = |css: &str| Style::compute(&parent, &parse_declarations(css), 16.0).underline;
        assert!(child("") && child("text-decoration: none") && child("display: block"));
        assert!(
            !child("display: inline-block") && !child("float: left") && !child("position: absolute")
        );
        assert!(child("display: inline-block; text-decoration: underline"));
    }

    #[test]
    fn a_background_in_a_line_is_behind_its_text() {
        let parent = style("background: yellow");
        let child = |css: &str| Style::compute(&parent, &parse_declarations(css), 16.0).mark;
        assert_eq!(
            (child(""), child("background: red")),
            (parent.background, style("color: red").color)
        );
        assert_eq!(child("display: inline-block"), Color::NONE);
        let bar = "background-image: url('data:image/gif,x'); background: red";
        assert_eq!(style(bar).edge_lines, [None; 4]);
    }

    #[test]
    fn monospace_is_smaller_unless_a_size_is_given() {
        let size = |outer: &str, inner: &str| {
            Style::compute(&style(outer), &parse_declarations(inner), 16.0).font_size
        };
        assert_eq!(size("", "font-family: monospace"), 13.0);
        assert_eq!(size("", "font-family: monospace, serif"), 16.0);
        assert_eq!(size("font-size: 20px", "font-family: monospace"), 20.0);
        assert_eq!(size("", "font-family: monospace; font-size: 20px"), 20.0);
        assert_eq!(size("", "font-family: monospace; font-size: 2em"), 26.0);
    }

    #[test]
    fn start_and_end_are_sides() {
        let css = "-webkit-padding-start: 1px; -webkit-margin-end: 2px";
        let (ltr, rtl) = (style(css), style(&format!("{css}; direction: rtl")));
        assert_eq!((ltr.padding[3], ltr.margin[1]), (Len::Px(1.0), Some(Len::Px(2.0))));
        assert_eq!((rtl.padding[1], rtl.margin[3]), (Len::Px(1.0), Some(Len::Px(2.0))));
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
        assert_eq!(parse_color("rgb(255, 0, 0)", Color::BLACK).unwrap().r, 255);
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
