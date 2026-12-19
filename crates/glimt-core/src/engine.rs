//! Engine abstraction. Everything outside this crate talks to PDFs through
//! these traits, so MuPDF can be swapped for another engine (e.g. PDFium)
//! without touching the UI.
//!
//! Deliberately minimal until the threading spike (M2) shows what the
//! MuPDF types allow. Note: implementations are *not* required to be
//! `Send`; MuPDF's `Document` is not (see `tests/thread_safety.rs`).

use std::fmt;
use std::path::Path;

/// Where a document comes from.
#[derive(Debug, Clone, Copy)]
pub enum Source<'a> {
    /// A file on disk, read lazily by the engine.
    Path(&'a Path),
    /// An in-memory PDF (used by the selftest and tests).
    Bytes(&'a [u8]),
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

/// Errors from the engine. Messages are for logs; the UI maps variants to
/// user-facing Swedish text.
#[derive(Debug)]
pub enum EngineError {
    /// The document could not be opened or parsed.
    Open(String),
    /// The document is encrypted and needs a password.
    NeedsPassword,
    /// Page index outside `0..count`.
    PageOutOfRange { index: usize, count: usize },
    /// Rendering failed.
    Render(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(m) => write!(f, "could not open document: {m}"),
            Self::NeedsPassword => write!(f, "document requires a password"),
            Self::PageOutOfRange { index, count } => {
                write!(f, "page {index} out of range (document has {count})")
            }
            Self::Render(m) => write!(f, "render failed: {m}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Opens documents.
pub trait PdfEngine {
    type Document: PdfDocument;

    /// Opens a document. Must not read the whole file up front.
    fn open(&self, source: Source<'_>) -> Result<Self::Document, EngineError>;
}

/// An open document.
pub trait PdfDocument {
    /// Number of pages.
    fn page_count(&self) -> Result<usize, EngineError>;

    /// Renders page `index` (0-based) at `scale` (1.0 = 72 dpi).
    fn render_page(&self, index: usize, scale: f32) -> Result<RgbaImage, EngineError>;
}
