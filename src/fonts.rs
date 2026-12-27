//! Fonts: loading, CSS family matching, line metrics and text measuring.
//!
//! Column and shrink-to-fit widths are computed before Typst runs, so text is
//! measured here with the same fonts and the same shaper Typst uses.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{ensure, Result};
use rustybuzz::UnicodeBuffer;
use typst::foundations::Bytes;
use typst::layout::Abs;
use typst::text::{Font, FontInstance, FontStretch, FontStyle, FontVariant, FontVariations, FontWeight};
use typst_kit::fonts::{self, FontStore};

use crate::css::FontFace;
use crate::style::{whole, LineHeight, Style};
use crate::woff;

/// What the CSS generic families, and the ones browsers alias, stand for.
const GENERIC: &[(&str, &[&str])] = &[
    (
        "sans-serif",
        &[
            "Liberation Sans",
            "DejaVu Sans",
            "Arial",
            "Helvetica",
            "Noto Sans CJK JP",
            "Noto Sans CJK SC",
        ],
    ),
    // The fonts Odoo's stylesheet would load from its own server for other scripts.
    (
        "odoo unicode support noto",
        &["Noto Sans", "Noto Sans Arabic", "Noto Sans Hebrew", "Noto Sans Telugu"],
    ),
    ("arial", &["Arial", "Liberation Sans"]),
    ("helvetica", &["Helvetica", "Arial", "Liberation Sans"]),
    ("verdana", &["Verdana", "Liberation Sans", "DejaVu Sans"]),
    ("serif", &["Liberation Serif", "DejaVu Serif", "Times New Roman", "Libertinus Serif"]),
    ("times new roman", &["Times New Roman", "Liberation Serif"]),
    ("monospace", &["Liberation Mono", "DejaVu Sans Mono", "Courier New"]),
    ("courier new", &["Courier New", "Liberation Mono"]),
];

pub struct FontLibrary {
    pub store: FontStore,
}

impl FontLibrary {
    /// Fonts from the given directories first, then the system's, then Typst's own.
    ///
    /// A directory without fonts is an error: every report would come out in another font,
    /// and nothing would say so.
    pub fn new(dirs: &[PathBuf], system: bool) -> Result<Self> {
        let mut store = FontStore::new();
        // Typst doesn't read WOFF. Most come with the same font in another format.
        let mut packed = Vec::new();
        for dir in dirs {
            let known = packed.len();
            unpack_all(dir, &mut packed);
            let found: Vec<_> = fonts::scan(dir).collect();
            ensure!(!found.is_empty() || packed.len() > known, "no fonts in {}", dir.display());
            store.extend(found);
        }
        packed.retain(|font| !store.book().contains_family(&font.info().family.to_lowercase()));
        store.extend(packed.into_iter().map(|font| {
            let info = font.info().clone();
            (font, info)
        }));
        if system {
            store.extend(fonts::system());
        }
        store.extend(fonts::embedded());
        Ok(Self { store })
    }

    /// The installed families a CSS `font-family` list maps to, best first.
    fn families(&self, css: &[String]) -> Vec<String> {
        let book = self.store.book();
        let mut out: Vec<String> = Vec::new();
        // Odoo's own names for some fonts have underscores: `Open_Sans`, `Noto_Sans_Mono`.
        let mut add = |name: &str| {
            let name = name.to_lowercase();
            let found = [name.replace('_', " "), name].into_iter().find(|n| book.contains_family(n));
            if let Some(name) = found.filter(|n| !out.contains(n)) {
                out.push(name);
            }
        };
        for family in css.iter().map(String::as_str).chain(["sans-serif"]) {
            let family = family.to_lowercase();
            match GENERIC.iter().find(|(generic, _)| *generic == family) {
                Some((_, names)) => names.iter().for_each(|n| add(n)),
                None => add(&family),
            }
        }
        if out.is_empty() {
            out.push("libertinus serif".into());
        }
        out
    }
}

/// The fonts in the WOFF files of a folder and those below it.
fn unpack_all(dir: &Path, out: &mut Vec<Font>) {
    let mut paths: Vec<_> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            unpack_all(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "woff") {
            let font = std::fs::read(&path).ok().and_then(|data| woff::unpack(&data));
            match font.and_then(|font| Font::new(Bytes::new(font), 0)) {
                Some(font) => out.push(font),
                None => tracing::warn!("cannot read the font {}", path.display()),
            }
        }
    }
}

/// A resolved font for one combination of family, weight and slant.
pub struct Face {
    pub families: Vec<String>,
    /// The weight there is a font for.
    pub weight: u16,
    /// The face of the first family, then the fallbacks.
    instances: Vec<FontInstance>,
    /// Em-relative ascent and descent, as browsers use them for line boxes.
    ascent: f32,
    descent: f32,
    line_gap: f32,
    pub x_height: f32,
    /// Advances in em, by word: reports repeat the same few words a lot.
    widths: RefCell<HashMap<String, f32>>,
}

impl Face {
    /// The width of a piece of text in em. No line breaking, no trimming.
    fn width_em(&self, text: &str) -> f32 {
        if let Some(w) = self.widths.borrow().get(text) {
            return *w;
        }
        let mut total = 0.0;
        // Split into runs that one font covers, as the real shaper would.
        let mut run = String::new();
        let mut current = 0;
        for c in text.chars() {
            let font =
                self.instances.iter().position(|f| f.ttf().glyph_index(c).is_some()).unwrap_or(current);
            if font != current && !run.is_empty() {
                total += shape(&self.instances[current], &run);
                run.clear();
            }
            current = font;
            run.push(c);
        }
        if !run.is_empty() {
            total += shape(&self.instances[current], &run);
        }
        self.widths.borrow_mut().insert(text.to_string(), total);
        total
    }

    /// How far letters reach above and below the baseline, in whole pixels.
    pub fn letters(&self, style: &Style) -> (f32, f32) {
        let size = style.text_size();
        // FreeType first rounds to 1/64.
        let up = |em: f32| ((em * size * 64.0).round() / 64.0).ceil();
        (up(self.ascent), up(self.descent))
    }

    /// The height of a line of text without extra room, in whole pixels.
    pub fn height(&self, style: &Style) -> f32 {
        let (ascent, descent) = self.letters(style);
        ascent + descent
    }

    /// Distances from the baseline to the top and bottom of a line box, in whole
    /// pixels as the old WebKit has them.
    pub fn line_edges(&self, style: &Style) -> (f32, f32) {
        let size = style.text_size();
        let (ascent, descent) = self.letters(style);
        let height = match style.line_height {
            LineHeight::Normal => {
                let spacing = (self.ascent + self.descent + self.line_gap) * size;
                spacing.round().max(ascent + descent)
            }
            LineHeight::Number(n) => whole(n * size),
            LineHeight::Px(px) => px,
        };
        let top = ascent + ((height - ascent - descent) / 2.0).trunc();
        (top, height - top)
    }

    /// The empty space at the bottom of a line, below its letters.
    pub fn below(&self, style: &Style) -> f32 {
        (self.line_edges(style).1 - self.letters(style).1).max(0.0)
    }
}

fn shape(font: &FontInstance, text: &str) -> f32 {
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let glyphs = rustybuzz::shape(font.rusty(), &[], buffer);
    let units: i32 = glyphs.glyph_positions().iter().map(|p| p.x_advance).sum();
    units as f32 / font.units_per_em() as f32
}

/// What a face is chosen by: the families asked for, the weight, and whether it is italic.
type FaceKey = (Rc<Vec<String>>, u16, bool);

/// Per-render cache of resolved faces.
pub struct Faces<'a> {
    library: &'a FontLibrary,
    /// What the stylesheets have fonts for. A folder may hold more weights than that, which
    /// a browser would not know about.
    declared: Vec<FontFace>,
    cache: RefCell<HashMap<FaceKey, Rc<Face>>>,
}

impl<'a> Faces<'a> {
    pub fn new(library: &'a FontLibrary, declared: Vec<FontFace>) -> Self {
        Self { library, declared, cache: RefCell::default() }
    }

    /// The weight of a family's font that comes closest to the wanted one, by the rules of CSS.
    fn weight(&self, families: &[String], wanted: u16, italic: bool) -> u16 {
        let main = families.first().map(|f| f.to_lowercase()).unwrap_or_default();
        let of_family = || self.declared.iter().filter(|f| f.family == main);
        let slanted = of_family().any(|f| f.italic == italic);
        let weights = of_family().filter(|f| !slanted || f.italic == italic).map(|f| f.weight);
        // Light text rather gets a lighter font, bold text a bolder one, and 400 and 500 each
        // other's.
        let distance = |have: u16| match wanted {
            _ if have == wanted => (0, 0),
            400 | 500 if matches!(have, 400 | 500) => (1, 0),
            0..=500 if have < wanted => (2, wanted - have),
            0..=500 => (3, have - wanted),
            _ if have > wanted => (2, have - wanted),
            _ => (3, wanted - have),
        };
        weights.min_by_key(|have| distance(*have)).unwrap_or(wanted)
    }

    pub fn face(&self, style: &Style) -> Rc<Face> {
        let key = (style.font_family.clone(), style.font_weight, style.italic);
        if let Some(face) = self.cache.borrow().get(&key) {
            return face.clone();
        }
        let families = self.library.families(&style.font_family);
        let weight = self.weight(&style.font_family, style.font_weight, style.italic);
        let variant = FontVariant::new(
            if style.italic { FontStyle::Italic } else { FontStyle::Normal },
            FontWeight::from_number(weight),
            FontStretch::NORMAL,
        );
        let book = self.library.store.book();
        let instances: Vec<FontInstance> = families
            .iter()
            .filter_map(|f| self.library.store.font(book.select(f, variant)?))
            .map(|f| f.instantiate(variant, Abs::pt(12.0), &FontVariations::default()))
            .collect();
        let main = instances.first().expect("Typst's embedded fonts are always loaded");
        let upem = main.units_per_em() as f32;
        // `hhea`, as WebKit and FreeType do. Typst itself prefers the OS/2 typo
        // values, which for Lato are much smaller.
        let hhea = main.ttf().tables().hhea;
        let face = Rc::new(Face {
            ascent: hhea.ascender as f32 / upem,
            descent: -hhea.descender as f32 / upem,
            line_gap: hhea.line_gap.max(0) as f32 / upem,
            x_height: main.metrics().x_height.get() as f32,
            families,
            weight,
            instances,
            widths: RefCell::default(),
        });
        self.cache.borrow_mut().insert(key, face.clone());
        face
    }

    /// The width of text in CSS pixels, not rounded.
    pub fn measure(&self, text: &str, style: &Style) -> f32 {
        let spacing = style.letter_spacing * text.chars().count() as f32;
        self.face(style).width_em(text) * style.text_size() + spacing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_without_fonts_is_an_error() {
        for dir in ["/does/not/exist", concat!(env!("CARGO_MANIFEST_DIR"), "/src")] {
            let error = FontLibrary::new(&[dir.into()], false).err().expect("an error");
            assert_eq!(error.to_string(), format!("no fonts in {dir}"));
        }
        assert!(FontLibrary::new(&[], false).is_ok());
    }

    #[test]
    fn only_declared_weights_are_used() {
        let library = FontLibrary::new(&[], false).unwrap();
        let face = |weight, italic| FontFace { family: "open_sans".into(), weight, italic };
        let faces = Faces::new(&library, vec![face(400, false), face(700, false), face(400, true)]);
        let weight = |wanted, italic| faces.weight(&["Open_Sans".into(), "Lato".into()], wanted, italic);
        assert_eq!([300, 400, 500, 600, 900].map(|w| weight(w, false)), [400, 400, 400, 700, 700]);
        assert_eq!(weight(700, true), 400);
        assert_eq!(faces.weight(&["Lato".into()], 600, false), 600);
    }

    #[test]
    fn underscores_in_a_family_are_spaces() {
        let fonts = FontLibrary::new(&[], false).unwrap();
        assert_eq!(fonts.families(&["DejaVu_Sans_Mono".into()]), ["dejavu sans mono"]);
    }
}
