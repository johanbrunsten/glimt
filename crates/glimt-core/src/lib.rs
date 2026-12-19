//! Glimt core: the PDF engine abstraction and its MuPDF implementation.
//! Later milestones add the text index and search here; nothing in this
//! crate depends on the UI.

pub mod cancel;
pub mod engine;
pub mod mupdf_engine;
mod mupdf_raw;
pub mod selftest;
pub mod worker;

pub use cancel::CancelToken;
pub use engine::{
    EngineError, PageSize, PdfDocument, PdfEngine, PixelRect, PreparedPage, RgbaImage, Source,
};
pub use mupdf_engine::{MuPdfDocument, MuPdfEngine, MuPdfPage};
pub use worker::{DocumentWorker, Event, RenderJob};
