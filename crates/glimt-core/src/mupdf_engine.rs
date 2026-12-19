//! MuPDF implementation of the engine traits (statically linked via the
//! `mupdf` crate, without JavaScript, HTML/EPUB, OCR or system fonts).

use crate::engine::{EngineError, PdfDocument, PdfEngine, RgbaImage, Source};
use mupdf::{Colorspace, Matrix};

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

    fn open(&self, source: Source<'_>) -> Result<MuPdfDocument, EngineError> {
        let doc = match source {
            Source::Path(path) => {
                let s = path
                    .to_str()
                    .ok_or_else(|| EngineError::Open("path is not valid UTF-8".into()))?;
                mupdf::Document::open(s)
            }
            Source::Bytes(bytes) => mupdf::Document::from_bytes(bytes, "application/pdf"),
        }
        .map_err(|e| EngineError::Open(e.to_string()))?;

        if doc
            .needs_password()
            .map_err(|e| EngineError::Open(e.to_string()))?
        {
            return Err(EngineError::NeedsPassword);
        }
        Ok(MuPdfDocument { doc })
    }
}

impl PdfDocument for MuPdfDocument {
    fn page_count(&self) -> Result<usize, EngineError> {
        let n = self
            .doc
            .page_count()
            .map_err(|e| EngineError::Open(e.to_string()))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    fn render_page(&self, index: usize, scale: f32) -> Result<RgbaImage, EngineError> {
        let count = self.page_count()?;
        if index >= count {
            return Err(EngineError::PageOutOfRange { index, count });
        }
        let render = |e: mupdf::Error| EngineError::Render(e.to_string());
        let page_no =
            i32::try_from(index).map_err(|_| EngineError::PageOutOfRange { index, count })?;
        let page = self.doc.load_page(page_no).map_err(render)?;

        let bounds = page.bounds().map_err(render)?;
        let longest = (bounds.x1 - bounds.x0).max(bounds.y1 - bounds.y0) * scale;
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
