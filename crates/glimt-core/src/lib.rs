//! Glimt core: the PDF engine abstraction and its MuPDF implementation.
//! Also the text index and search. Nothing in this crate depends on the UI.

pub mod cancel;
pub mod engine;
pub mod index;
pub mod mupdf_engine;
mod mupdf_raw;
pub mod print;
pub mod select;
pub mod selftest;
mod similar;
pub mod worker;

pub use cancel::CancelToken;
pub use engine::{
    Action, Area, EngineError, Link, OutlineItem, PageSize, PageText, PdfDocument, PdfEngine,
    PixelRect, PreparedPage, Quad, RgbaImage, Source,
};
pub use index::{Hit, IndexedPage, Query};
pub use mupdf_engine::{MuPdfDocument, MuPdfEngine, MuPdfPage};
pub use print::{Detail, PagePrinter, Placement, Strip};
pub use similar::Similar;
pub use worker::{
    finish_threads, DocumentWorker, Event, FileStamp, Input, PageHits, RenderJob, SearchProgress,
};
