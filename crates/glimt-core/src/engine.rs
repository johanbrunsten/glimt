//! Engine abstraction. Everything outside this crate talks to PDFs through
//! these traits, so MuPDF can be swapped for another engine (e.g. PDFium)
//! without touching the UI.
//!
//! A document is *not* required to be `Send` (MuPDF's is not, see
//! `tests/thread_safety.rs`); it lives on one thread. That thread prepares
//! pages, and a prepared page can be rasterised on any thread (D-011).

use crate::cancel::CancelToken;
use std::fmt;
use std::ops::Range;
use std::path::Path;

/// Where a document comes from.
#[derive(Debug, Clone, Copy)]
pub enum Source<'a> {
    /// A file on disk, read lazily by the engine.
    Path(&'a Path),
    /// An in-memory PDF (used by the selftest and tests).
    Bytes(&'a [u8]),
}

/// Page dimensions in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

impl PageSize {
    pub const A4: Self = Self {
        width: 595.0,
        height: 842.0,
    };

    /// The largest scale at which the page fits in a `width` x `height`
    /// pixel box, or `None` for degenerate sizes.
    pub fn fit_scale(self, width: u32, height: u32) -> Option<f32> {
        let scale = (width as f32 / self.width).min(height as f32 / self.height);
        (scale.is_finite() && scale > 0.0).then_some(scale)
    }

    /// The whole page in pixels at `scale`.
    pub fn pixels(self, scale: f32) -> PixelRect {
        // Coordinates stay exact in the f32 arithmetic of the engine.
        let px = |points: f32| (points * scale).round().clamp(1.0, 8_388_608.0) as u32;
        PixelRect {
            x: 0,
            y: 0,
            width: px(self.width),
            height: px(self.height),
        }
    }
}

/// A part of a page, in pixels at some scale, from the top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A rendered page: tightly packed, non-premultiplied RGBA8, row-major.
#[derive(Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    /// The RGBA value at `(x, y)`, or `None` when out of bounds.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let p = self.pixels.get(i..i + 4)?;
        Some([p[0], p[1], p[2], p[3]])
    }
}

impl fmt::Debug for RgbaImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RgbaImage({}x{})", self.width, self.height)
    }
}

/// An upright rectangle in points from the page's corner: (left, top, right,
/// bottom).
pub type Area = (f32, f32, f32, f32);

/// Four corners in points from the page's top left corner: top left, top
/// right, bottom right, bottom left as the text is read. Not always an
/// upright rectangle, since text can be rotated.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad(pub [(f32, f32); 4]);

impl Quad {
    /// The smallest upright rectangle around it: (left, top, right, bottom).
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let start = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        self.0.iter().fold(start, |(l, t, r, b), (x, y)| {
            (l.min(*x), t.min(*y), r.max(*x), b.max(*y))
        })
    }
}

/// The text of a page in reading order, and where each character is.
#[derive(Debug, Clone, Default)]
pub struct PageText {
    /// Every line ends with `\n`.
    pub text: String,
    /// Byte offset in `text` and place of each character except `\n`.
    pub chars: Vec<(u32, Quad)>,
}

impl PageText {
    /// The area covered by a byte range of `text`, one piece per line.
    pub fn quads(&self, range: Range<u32>) -> Vec<Quad> {
        let from = self.chars.partition_point(|(at, _)| *at < range.start);
        let mut quads: Vec<Quad> = Vec::new();
        let mut last = range.start;
        for (at, quad) in self.chars[from..]
            .iter()
            .take_while(|(at, _)| *at < range.end)
        {
            let same_line = self
                .text
                .get(last as usize..*at as usize)
                .is_some_and(|between| !between.contains('\n'));
            match quads.last_mut() {
                Some(line) if same_line => {
                    line.0[1] = quad.0[1];
                    line.0[2] = quad.0[2];
                }
                _ => quads.push(*quad),
            }
            last = *at;
        }
        quads
    }
}

/// What a link or an entry in the table of contents leads to.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// A place in the same document.
    Page {
        page: usize,
        /// Distance from the top of the page in points, if given.
        y: Option<f32>,
    },
    /// An address outside the document, as written in it. Not to be trusted.
    Uri(String),
}

/// A link on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// In points from the page's corner: (left, top, right, bottom).
    pub area: (f32, f32, f32, f32),
    pub action: Action,
}

impl Link {
    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        let (left, top, right, bottom) = self.area;
        (left..right).contains(&x) && (top..bottom).contains(&y)
    }
}

/// An entry in the table of contents. Its children follow it, one deeper.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineItem {
    pub title: String,
    pub depth: usize,
    /// Whether the document wants its children to be shown from the start.
    pub open: bool,
    pub action: Option<Action>,
}

/// Errors from the engine. Messages are for logs; the UI maps variants to
/// user-facing Swedish text.
#[derive(Debug)]
pub enum EngineError {
    /// The document could not be opened or parsed.
    Open(String),
    /// The file does not exist.
    NotFound,
    /// The OS refused to let us read the file.
    AccessDenied,
    /// The file is empty.
    Empty,
    /// The file opened but is not a PDF.
    NotPdf,
    /// The document is encrypted and needs a password.
    NeedsPassword,
    /// The supplied password was rejected.
    WrongPassword,
    /// The engine panicked; the job was abandoned.
    Panicked(String),
    /// Page index outside `0..count`.
    PageOutOfRange { index: usize, count: usize },
    /// Rendering failed.
    Render(String),
    /// The job was cancelled before it finished.
    Cancelled,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(m) => write!(f, "could not open document: {m}"),
            Self::NotFound => write!(f, "file not found"),
            Self::AccessDenied => write!(f, "access denied"),
            Self::Empty => write!(f, "file is empty"),
            Self::NotPdf => write!(f, "not a PDF file"),
            Self::NeedsPassword => write!(f, "document requires a password"),
            Self::WrongPassword => write!(f, "wrong password"),
            Self::Panicked(m) => write!(f, "engine panicked: {m}"),
            Self::PageOutOfRange { index, count } => {
                write!(f, "page {index} out of range (document has {count})")
            }
            Self::Render(m) => write!(f, "render failed: {m}"),
            Self::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Opens documents.
pub trait PdfEngine {
    type Document: PdfDocument;

    /// Opens a document. Must not read the whole file up front.
    ///
    /// Encrypted documents give [`EngineError::NeedsPassword`] without a
    /// password and [`EngineError::WrongPassword`] with a bad one.
    fn open(
        &self,
        source: Source<'_>,
        password: Option<&str>,
    ) -> Result<Self::Document, EngineError>;
}

/// An open document.
pub trait PdfDocument {
    type Page: PreparedPage;

    /// Number of pages.
    fn page_count(&self) -> Result<usize, EngineError>;

    /// Size of page `index` in points (1/72 inch), with rotation applied.
    fn page_size(&self, index: usize) -> Result<PageSize, EngineError>;

    /// Interprets page `index` (0-based) so that it can be rasterised.
    fn prepare_page(&self, index: usize, cancel: &CancelToken) -> Result<Self::Page, EngineError>;

    /// The table of contents, in order. Empty if there is none.
    fn outline(&self) -> Result<Vec<OutlineItem>, EngineError> {
        Ok(Vec::new())
    }

    /// The links on page `index`, the topmost last.
    fn links(&self, index: usize) -> Result<Vec<Link>, EngineError> {
        let _ = index;
        Ok(Vec::new())
    }

    /// Renders all of page `index` at `scale` (1.0 = 72 dpi).
    fn render_page(&self, index: usize, scale: f32) -> Result<RgbaImage, EngineError> {
        let cancel = CancelToken::default();
        let page = self.prepare_page(index, &cancel)?;
        page.render(scale, page.size().pixels(scale), &cancel)
    }
}

/// An interpreted page, independent of the document's thread.
pub trait PreparedPage: Send + Sync + 'static {
    /// Size in points, with rotation applied.
    fn size(&self) -> PageSize;

    /// Rasterises `area` of the page at `scale`. Adjacent areas join
    /// without seams.
    fn render(
        &self,
        scale: f32,
        area: PixelRect,
        cancel: &CancelToken,
    ) -> Result<RgbaImage, EngineError>;

    /// Whether rendering at `scale` starts with unpacking a large picture
    /// that all areas of the page then share. Areas rendered at the same
    /// time would each unpack it, so one should go first: [`Self::unpack`].
    ///
    /// `first_view` is true until the reader has seen something sharp. Some
    /// pictures can be read in part, which is then the quickest.
    fn shares_picture(&self, _scale: f32, _first_view: bool) -> bool {
        false
    }

    /// Unpacks the shared picture for all areas rendered at `scale`.
    fn unpack(&self, _scale: f32, _cancel: &CancelToken) -> Result<(), EngineError> {
        Ok(())
    }

    /// Extracts the text. The same page always gives the same text.
    fn text(&self) -> Result<PageText, EngineError>;

    /// Where there are pictures, so that they can be left alone when the
    /// page is shown with other colours.
    fn pictures(&self) -> Result<Vec<Area>, EngineError> {
        Ok(Vec::new())
    }
}
