//! Glimt core: the PDF engine abstraction and its MuPDF implementation.
//! Later milestones add the text index and search here; nothing in this
//! crate depends on the UI.

pub mod engine;
pub mod mupdf_engine;
pub mod selftest;

pub use engine::{EngineError, PdfDocument, PdfEngine, RgbaImage, Source};
pub use mupdf_engine::{MuPdfDocument, MuPdfEngine};
