//! MuPDF implementation of the engine traits (statically linked via the
//! `mupdf` crate, without JavaScript, HTML/EPUB, OCR or system fonts).

use crate::engine::{EngineError, PageSize, PdfDocument, PdfEngine, RgbaImage, Source};
use mupdf::{Colorspace, Matrix};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

/// Largest side of a rendered page in pixels. Guards against absurd
/// MediaBoxes or zoom levels allocating gigabytes.
const MAX_RENDER_SIDE: f32 = 16_384.0;

/// The MuPDF engine. Stateless; MuPDF's context is per thread inside the
/// `mupdf` crate.
#[derive(Debug, Default, Clone, Copy)]
pub struct MuPdfEngine;

/// An open MuPDF document. Not `Send`: keep it on the thread that opened it.
pub struct MuPdfDocument {
    doc: mupdf::Document,
}

impl PdfEngine for MuPdfEngine {
    type Document = MuPdfDocument;

    fn open(
        &self,
        source: Source<'_>,
        password: Option<&str>,
    ) -> Result<MuPdfDocument, EngineError> {
        let mut doc = match source {
            Source::Path(path) => {
                check_readable(path)?;
                let s = path
                    .to_str()
                    .ok_or_else(|| EngineError::Open("path is not valid UTF-8".into()))?;
                mupdf::Document::open(s).map_err(|e| {
                    // Classify only after a failure: MuPDF repairs many files
                    // whose header is missing or misplaced.
                    if has_pdf_header(path) {
                        EngineError::Open(e.to_string())
                    } else {
                        EngineError::NotPdf
                    }
                })?
            }
            Source::Bytes(bytes) => mupdf::Document::from_bytes(bytes, "application/pdf")
                .map_err(|e| EngineError::Open(e.to_string()))?,
        };
        if !doc.is_pdf() {
            return Err(EngineError::NotPdf);
        }

        let open_err = |e: mupdf::Error| EngineError::Open(e.to_string());
        if doc.needs_password().map_err(open_err)? {
            let password = password.ok_or(EngineError::NeedsPassword)?;
            // A NUL byte cannot be part of a valid password (C string).
            if password.contains('\0') || !doc.authenticate(password).map_err(open_err)? {
                return Err(EngineError::WrongPassword);
            }
        }
        Ok(MuPdfDocument { doc })
    }
}

/// Reports missing, unreadable and empty files as such, instead of through
/// MuPDF's untyped error strings.
fn check_readable(path: &Path) -> Result<(), EngineError> {
    let io = |e: std::io::Error| match e.kind() {
        ErrorKind::NotFound => EngineError::NotFound,
        ErrorKind::PermissionDenied => EngineError::AccessDenied,
        _ => EngineError::Open(e.to_string()),
    };
    // Metadata first: opening a directory fails with "access denied" on Windows.
    if std::fs::metadata(path).map_err(io)?.is_dir() {
        return Err(EngineError::NotPdf);
    }
    let len = File::open(path)
        .and_then(|f| f.metadata())
        .map_err(io)?
        .len();
    if len == 0 {
        return Err(EngineError::Empty);
    }
    Ok(())
}

/// Whether `%PDF-` occurs in the first KiB, where readers look for it.
fn has_pdf_header(path: &Path) -> bool {
    let mut head = Vec::with_capacity(1024);
    File::open(path)
        .and_then(|f| f.take(1024).read_to_end(&mut head))
        .is_ok()
        && head.windows(5).any(|w| w == b"%PDF-")
}

impl MuPdfDocument {
    fn load_page(&self, index: usize) -> Result<mupdf::Page, EngineError> {
        let count = self.page_count()?;
        match i32::try_from(index) {
            Ok(n) if index < count => self
                .doc
                .load_page(n)
                .map_err(|e| EngineError::Render(e.to_string())),
            _ => Err(EngineError::PageOutOfRange { index, count }),
        }
    }
}

fn size_of(page: &mupdf::Page) -> Result<PageSize, EngineError> {
    let b = page
        .bounds()
        .map_err(|e| EngineError::Render(e.to_string()))?;
    Ok(PageSize {
        width: b.x1 - b.x0,
        height: b.y1 - b.y0,
    })
}

impl PdfDocument for MuPdfDocument {
    fn page_count(&self) -> Result<usize, EngineError> {
        let n = self
            .doc
            .page_count()
            .map_err(|e| EngineError::Open(e.to_string()))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    fn page_size(&self, index: usize) -> Result<PageSize, EngineError> {
        size_of(&self.load_page(index)?)
    }

    fn render_page(&self, index: usize, scale: f32) -> Result<RgbaImage, EngineError> {
        let render = |e: mupdf::Error| EngineError::Render(e.to_string());
        let page = self.load_page(index)?;
        let size = size_of(&page)?;
        let longest = size.width.max(size.height) * scale;
        if !scale.is_finite() || scale <= 0.0 || !longest.is_finite() {
            return Err(EngineError::Render(format!("invalid scale {scale}")));
        }
        let scale = if longest > MAX_RENDER_SIDE {
            scale * MAX_RENDER_SIDE / longest
        } else {
            scale
        };

        let pixmap = page
            .to_pixmap(
                &Matrix::new_scale(scale, scale),
                &Colorspace::device_rgb(),
                false,
                true,
            )
            .map_err(render)?;
        pixmap_to_rgba(&pixmap)
    }
}

/// Converts a MuPDF RGB(A) pixmap with arbitrary stride to packed RGBA8.
fn pixmap_to_rgba(pixmap: &mupdf::Pixmap) -> Result<RgbaImage, EngineError> {
    let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let n = usize::from(pixmap.n());
    let stride = usize::try_from(pixmap.stride())
        .map_err(|_| EngineError::Render("negative pixmap stride".into()))?;
    if n != 3 && n != 4 {
        return Err(EngineError::Render(format!(
            "unexpected component count {n}"
        )));
    }
    let samples = pixmap.samples();
    let mut pixels = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = samples
            .get(y * stride..y * stride + w * n)
            .ok_or_else(|| EngineError::Render("pixmap shorter than expected".into()))?;
        for px in row.chunks_exact(n) {
            pixels.extend_from_slice(&[px[0], px[1], px[2], if n == 4 { px[3] } else { 255 }]);
        }
    }
    Ok(RgbaImage {
        width: w as u32,
        height: h as u32,
        pixels,
    })
}
