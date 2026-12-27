use std::collections::HashMap;
use std::fmt::Write;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, Result};
use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::{pdf, PdfOptions};

use crate::boxes::{self, Assets, Warnings};
use crate::css::Stylesheet;
use crate::emit::{Emitter, PRELUDE};
use crate::fonts::{Faces, FontLibrary};
use crate::odoo::{self, Page};
use crate::types::RenderRequest;

/// Compiled stylesheets kept between requests. Odoo has two per report layout.
const MAX_SHEETS: usize = 32;

/// How many boxes may be in each other. Typst has a limit of its own, which depends on what
/// boxes they are, so a document that goes over it is tried again with fewer.
const MAX_BOXES: [usize; 4] = [20, 12, 8, 5];

/// More pages than this, and nothing of the print is kept in memory.
const LONG: usize = 5;

pub struct Renderer {
    fonts: FontLibrary,
    library: LazyHash<Library>,
    sheets: Mutex<HashMap<u64, Arc<Stylesheet>>>,
}

pub struct Rendered {
    pub pdf: Vec<u8>,
    /// How many pages each document of the request takes.
    pub pages: Vec<usize>,
    /// What was left out, for the log.
    pub warnings: Vec<String>,
}

pub struct Layout {
    pub document: PagedDocument,
    /// How many pages each document of the request takes.
    pub pages: Vec<usize>,
    pub warnings: Vec<String>,
}

/// Typst memoizes across calls. What the last few prints used makes the next one faster and
/// takes little room, but one long ledger leaves hundreds of megabytes: drop that at once.
fn forget(pages: usize) {
    if pages <= LONG {
        return comemo::evict(5);
    }
    comemo::evict(0);
    // glibc keeps freed memory for itself unless asked.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim has no preconditions and may be called from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

impl Renderer {
    pub fn new(fonts: FontLibrary) -> Self {
        Self { fonts, library: LazyHash::new(Library::default()), sheets: Mutex::default() }
    }

    pub fn render(&self, req: &RenderRequest) -> Result<Rendered> {
        let Layout { document, pages, warnings } = self.layout(req)?;
        let options = PdfOptions {
            ident: Smart::Auto,
            creator: Smart::Custom(Some("odoo-typst".into())),
            ..PdfOptions::default()
        };
        let pdf = pdf(&document, &options).map_err(|e| describe("PDF export", &e))?;
        drop(document);
        forget(pages.iter().sum());
        Ok(Rendered { pdf, pages, warnings })
    }

    /// Everything up to the laid-out pages.
    pub fn layout(&self, req: &RenderRequest) -> Result<Layout> {
        // Page numbers sit in boxes as wide as they are, and how many digits that is
        // only shows once the pages are laid out. Most documents have under ten.
        let (mut digits, mut tries) = (1, 0);
        loop {
            let mut assets = Assets::default();
            let mut warnings = Warnings::default();
            let source = self.source(req, digits, MAX_BOXES[tries], &mut assets, &mut warnings)?;
            let world = ReportWorld::new(self, source, assets);
            let document = match typst::compile::<PagedDocument>(&world).output {
                Ok(document) => document,
                Err(errors) => {
                    tries += 1;
                    let too_deep = errors.iter().any(|e| e.message.contains("depth exceeded"));
                    if too_deep && tries < MAX_BOXES.len() {
                        continue;
                    }
                    return Err(describe("layout", &errors));
                }
            };
            let pages = page_counts(&document, req.documents.len())?;
            let needed = pages.iter().max().map_or(1, |n| n.to_string().len());
            if needed <= digits {
                return Ok(Layout { document, pages, warnings: warnings.0.into_iter().collect() });
            }
            digits = needed;
        }
    }

    /// The Typst program for a request, to see what becomes of a report.
    pub fn program(&self, req: &RenderRequest) -> Result<String> {
        self.source(req, 1, MAX_BOXES[0], &mut Assets::default(), &mut Warnings::default())
    }

    /// The Typst program for a request, with room for `digits` in page numbers and no more
    /// than `max_boxes` in each other.
    fn source(
        &self,
        req: &RenderRequest,
        digits: usize,
        max_boxes: usize,
        assets: &mut Assets,
        warnings: &mut Warnings,
    ) -> Result<String> {
        if req.documents.is_empty() {
            bail!("nothing to render: the request has no documents");
        }
        let page = odoo::page(&req.paperformat).map_err(|e| anyhow!(e))?;
        let sheets: HashMap<&str, _> =
            req.stylesheets.iter().map(|(address, css)| (address.as_str(), self.sheet(css))).collect();
        let sheet = |address: &str| sheets.get(address).cloned();
        let faces =
            Faces::new(&self.fonts, sheets.values().flat_map(|s| s.font_faces.clone()).collect());
        let mut emitter = Emitter::new(&faces, page.scale as f32, digits);
        let mut pages = String::new();
        let height = (page.height - page.top - page.bottom) / page.scale;
        let size = (page.viewport as f32, height as f32);
        for (index, doc) in req.documents.iter().enumerate() {
            // Odoo's script that fills in page numbers only runs in headers and footers.
            let mut code = |html: &str, numbers: bool| {
                let root = boxes::build(html, numbers, max_boxes, &sheet, assets, warnings);
                emitter.document(&root, size, index, page.shrink)
            };
            let header = doc.header.as_deref().map(|html| code(html, true));
            let footer = doc.footer.as_deref().map(|html| code(html, true));
            let body = code(&doc.body, false);
            write_document(&mut pages, index, &page, req, header, footer, &body);
        }
        Ok(format!("{PRELUDE}{}{pages}", emitter.definitions()))
    }

    fn sheet(&self, css: &str) -> Arc<Stylesheet> {
        let mut hasher = DefaultHasher::new();
        css.hash(&mut hasher);
        let key = hasher.finish();
        let mut sheets = self.sheets.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sheet) = sheets.get(&key) {
            return sheet.clone();
        }
        if sheets.len() >= MAX_SHEETS {
            sheets.clear();
        }
        let sheet = Arc::new(Stylesheet::parse(css));
        sheets.insert(key, sheet.clone());
        sheet
    }
}

fn write_document(
    out: &mut String,
    index: usize,
    page: &Page,
    req: &RenderRequest,
    header: Option<String>,
    footer: Option<String>,
    body: &str,
) {
    // wkhtmltopdf paints headers and footers onto the page at a fixed spot, and
    // lets them run over the body if they are too tall. Same here.
    let mut layer = String::new();
    let width = page.width - page.left - page.right;
    let mut paint = |code: Option<String>, y: f64| {
        if let Some(code) = code {
            let _ = writeln!(
                layer,
                "place(top + left, dx: {}pt, dy: {y}pt, block(width: {width}pt, {{\n{code}}}))",
                page.left
            );
        }
    };
    paint(header, page.header_top);
    paint(footer, page.height - page.bottom);
    if req.paperformat.header_line {
        let _ = writeln!(
            layer,
            "place(top + left, dx: {}pt, dy: {}pt, line(length: {width}pt, stroke: 0.5pt))",
            page.left, page.top
        );
    }
    let _ = write!(
        out,
        "#page(width: {}pt, height: {}pt, margin: (top: {}pt, bottom: {}pt, left: {}pt, right: {}pt), \
         header: none, footer: none, background: {{\n{layer}}}, {{\n[#metadata(none)<d{index}-start>]\n{body}[#metadata(none)<d{index}-end>]\n}})\n",
        page.width, page.height, page.top, page.bottom, page.left, page.right
    );
}

/// Pages per document, from where the documents' start marks ended up.
fn page_counts(document: &PagedDocument, documents: usize) -> Result<Vec<usize>> {
    use typst::foundations::Label;
    use typst::introspection::Introspector;
    let introspector = document.introspector();
    let mut starts = Vec::with_capacity(documents + 1);
    for index in 0..documents {
        let label =
            Label::construct(format!("d{index}-start").as_str().into()).map_err(|e| anyhow!("{e}"))?;
        let mark = introspector.query_label(label).map_err(|e| anyhow!("{e}"))?;
        let location = mark.location().ok_or_else(|| anyhow!("document {index} has no position"))?;
        starts.push(introspector.page(location).map_or(1, |p| p.get()));
    }
    starts.push(document.pages().len() + 1);
    Ok(starts.windows(2).map(|w| w[1] - w[0]).collect())
}

fn describe(stage: &str, errors: &[SourceDiagnostic]) -> anyhow::Error {
    let list: Vec<&str> = errors.iter().map(|e| e.message.as_str()).collect();
    anyhow!("{stage} failed: {}", list.join("; "))
}

/// What Typst can see: the generated program, the images it uses, the fonts.
/// Nothing else, so a report cannot read files from the machine.
struct ReportWorld<'a> {
    renderer: &'a Renderer,
    source: Source,
    files: HashMap<FileId, Bytes>,
}

fn file_id(path: &str) -> FileId {
    let path = VirtualPath::new(path).expect("generated paths are valid");
    RootedPath::new(VirtualRoot::Project, path).intern()
}

impl<'a> ReportWorld<'a> {
    fn new(renderer: &'a Renderer, source: String, assets: Assets) -> Self {
        Self {
            renderer,
            source: Source::new(file_id("/main.typ"), source),
            files: assets.files.into_iter().map(|(path, data)| (file_id(&path), data)).collect(),
        }
    }

    fn missing(id: FileId) -> FileError {
        FileError::NotFound(PathBuf::from(format!("{:?}", id.vpath())))
    }
}

impl World for ReportWorld<'_> {
    fn library(&self) -> &LazyHash<Library> {
        &self.renderer.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.renderer.fonts.store.book()
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() {
            Ok(self.source.clone())
        } else {
            Err(Self::missing(id))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.files.get(&id).cloned().ok_or_else(|| Self::missing(id))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.renderer.fonts.store.font(index)
    }

    /// Reports carry their own dates; Typst's clock is not used.
    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}
