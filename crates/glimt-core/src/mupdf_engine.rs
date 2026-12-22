//! MuPDF implementation of the engine traits (statically linked via the
//! `mupdf` crate, without JavaScript, HTML/EPUB, OCR or system fonts).

use crate::cancel::CancelToken;
use crate::engine::{
    Area, EngineError, Link, OutlineItem, PageSize, PageText, PdfDocument, PdfEngine, PixelRect,
    PreparedPage, Quad, RgbaImage, Source,
};
use crate::mupdf_raw as raw;
use mupdf::{Device, DisplayList, Matrix, TextPageFlags};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

/// Largest area rendered in one piece (1 GB of pixels). Guards against
/// absurd sizes; the viewer asks for far smaller tiles.
const MAX_RENDER_PIXELS: u64 = 16_384 * 16_384;

/// The MuPDF engine. Stateless; MuPDF's context is per thread inside the
/// `mupdf` crate.
#[derive(Debug, Default, Clone, Copy)]
pub struct MuPdfEngine;

/// An open MuPDF document. Not `Send`: keep it on the thread that opened it.
pub struct MuPdfDocument {
    doc: mupdf::Document,
}

/// A page as a MuPDF display list: drawing operations with their fonts and
/// (still compressed) images.
pub struct MuPdfPage {
    list: DisplayList,
    /// Empty for all but scanned pages and the like.
    slow_pictures: raw::SlowPictures,
    size: PageSize,
    /// Top left corner in page space; normally (0, 0).
    origin: (f32, f32),
}

impl PdfEngine for MuPdfEngine {
    type Document = MuPdfDocument;

    fn open(
        &self,
        source: Source<'_>,
        password: Option<&str>,
    ) -> Result<MuPdfDocument, EngineError> {
        raw::share_slow_pictures();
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
            Source::Bytes([]) => return Err(EngineError::Empty),
            Source::Bytes(bytes) => {
                mupdf::Document::from_bytes(bytes, "application/pdf").map_err(|e| {
                    if is_pdf_header(&bytes[..bytes.len().min(1024)]) {
                        EngineError::Open(e.to_string())
                    } else {
                        EngineError::NotPdf
                    }
                })?
            }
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
        && is_pdf_header(&head)
}

fn is_pdf_header(head: &[u8]) -> bool {
    head.windows(5).any(|w| w == b"%PDF-")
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

fn render_error(e: mupdf::Error) -> EngineError {
    EngineError::Render(e.to_string())
}

fn size_of(bounds: &mupdf::Rect) -> PageSize {
    PageSize {
        width: bounds.x1 - bounds.x0,
        height: bounds.y1 - bounds.y0,
    }
}

impl PdfDocument for MuPdfDocument {
    type Page = MuPdfPage;

    fn page_count(&self) -> Result<usize, EngineError> {
        let n = self
            .doc
            .page_count()
            .map_err(|e| EngineError::Open(e.to_string()))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    fn page_size(&self, index: usize) -> Result<PageSize, EngineError> {
        let page = self.load_page(index)?;
        Ok(size_of(&page.bounds().map_err(render_error)?))
    }

    fn outline(&self) -> Result<Vec<OutlineItem>, EngineError> {
        raw::outline(&self.doc, self.page_count()?)
    }

    fn links(&self, index: usize) -> Result<Vec<Link>, EngineError> {
        let page = self.load_page(index)?;
        let bounds = page.bounds().map_err(render_error)?;
        let origin = (bounds.x0, bounds.y0);
        raw::links(&self.doc, &page, origin, self.page_count()?)
    }

    fn prepare_page(&self, index: usize, cancel: &CancelToken) -> Result<MuPdfPage, EngineError> {
        let page = self.load_page(index)?;
        let bounds = page.bounds().map_err(render_error)?;
        let size = size_of(&bounds);
        if !(size.width > 0.0 && size.height > 0.0) {
            return Err(EngineError::Render(format!("degenerate size {size:?}")));
        }
        let mut list = DisplayList::new(bounds).map_err(render_error)?;
        raw::with_cookie(cancel, |cookie| {
            // A list device has nothing to close, so dropping it is safe
            // (compare `mupdf_raw`).
            let device = Device::from_display_list(&mut list).map_err(render_error)?;
            page.run_with_cookie(&device, &Matrix::IDENTITY, cookie)
                .map_err(render_error)
        })?;
        raw::limit_store();
        // Only a matter of speed.
        let slow_pictures = raw::slow_pictures(&list).unwrap_or_default();
        Ok(MuPdfPage {
            list,
            slow_pictures,
            size,
            origin: (bounds.x0, bounds.y0),
        })
    }
}

impl MuPdfPage {
    fn draw(
        &self,
        scale: f32,
        area: PixelRect,
        unpack: bool,
        cancel: &CancelToken,
    ) -> Result<RgbaImage, EngineError> {
        let (x, y) = self.origin;
        let ctm = Matrix::new(scale, 0.0, 0.0, scale, -x * scale, -y * scale);
        let image = raw::with_cookie(cancel, |cookie| {
            let slow = &self.slow_pictures;
            raw::rasterize(&self.list, slow, unpack, &ctm, area, cookie)
        });
        raw::limit_store();
        image
    }
}

impl PreparedPage for MuPdfPage {
    fn size(&self) -> PageSize {
        self.size
    }

    fn render(
        &self,
        scale: f32,
        area: PixelRect,
        cancel: &CancelToken,
    ) -> Result<RgbaImage, EngineError> {
        let pixels = u64::from(area.width) * u64::from(area.height);
        if !scale.is_finite() || scale <= 0.0 || pixels == 0 || pixels > MAX_RENDER_PIXELS {
            return Err(EngineError::Render(format!(
                "invalid scale {scale} or area {area:?}"
            )));
        }
        self.draw(scale, area, false, cancel)
    }

    fn shares_picture(&self, scale: f32, first_view: bool) -> bool {
        self.slow_pictures.any_shared(scale, first_view)
    }

    fn unpack(&self, scale: f32, cancel: &CancelToken) -> Result<(), EngineError> {
        let whole = self.size.pixels(scale);
        for (x, y) in self.slow_pictures.middles(scale) {
            // Drawing one pixel of a picture unpacks it. `as` saturates.
            let at = |v: f32, origin: f32, length: u32| {
                (((v - origin) * scale) as u32).min(length.saturating_sub(1))
            };
            let pixel = PixelRect {
                x: at(x, self.origin.0, whole.width),
                y: at(y, self.origin.1, whole.height),
                width: 1,
                height: 1,
            };
            self.draw(scale, pixel, true, cancel)?;
        }
        Ok(())
    }

    fn text(&self) -> Result<PageText, EngineError> {
        // Clipped: text outside the page could be found but not seen.
        let page = self
            .list
            .to_text_page(TextPageFlags::CLIP)
            .map_err(render_error)?;
        let mut out = PageText::default();
        let (x, y) = self.origin;
        for block in page.blocks() {
            // Only text blocks have lines.
            for line in block.lines() {
                for c in line.chars() {
                    let Some(value) = c.char() else { continue };
                    let at = u32::try_from(out.text.len())
                        .map_err(|_| EngineError::Render("too much text".into()))?;
                    let q = c.quad();
                    let corner = |p: mupdf::Point| (p.x - x, p.y - y);
                    // A line break inside a line would be taken for its end.
                    out.text.push(if value == '\n' { ' ' } else { value });
                    out.chars
                        .push((at, Quad([q.ul, q.ur, q.lr, q.ll].map(corner))));
                }
                out.text.push('\n');
            }
        }
        raw::limit_store();
        Ok(out)
    }

    fn pictures(&self) -> Result<Vec<Area>, EngineError> {
        let page = self
            .list
            .to_text_page(TextPageFlags::CLIP | TextPageFlags::PRESERVE_IMAGES)
            .map_err(render_error)?;
        let (x, y) = self.origin;
        let areas = page
            .blocks()
            .filter(|b| b.ctm().is_some())
            .map(|b| b.bounds())
            .map(|r| (r.x0 - x, r.y0 - y, r.x1 - x, r.y1 - y))
            .filter(|(l, t, r, b)| l < r && t < b)
            .collect();
        raw::limit_store();
        Ok(areas)
    }
}
