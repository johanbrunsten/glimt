//! The few MuPDF calls that the `mupdf` crate does not offer safely. All
//! `unsafe` code of this crate is here.
//!
//! Why the crate's own `Device` is not used for drawing: dropping it calls
//! `fz_close_device` outside `fz_try`. If a cancelled job or a damaged page
//! leaves a clip open, that call throws and MuPDF then ends the process
//! ("aborting process from uncaught error"). Here the device is dropped
//! without being closed, which frees everything and cannot throw. Closing
//! only matters for overprint simulation, which is not used.

use crate::cancel::CancelToken;
use crate::engine::{Action, EngineError, Link, OutlineItem, PixelRect, RgbaImage};
use mupdf::{Colorspace, Context, Cookie, DisplayList, Document, Matrix, Page};
use mupdf_sys as sys;
use std::ffi::{c_char, CStr};
use std::ptr::{null_mut, NonNull};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

/// MuPDF's cache of decoded images and fonts may hold 256 MB, fixed by the
/// `mupdf` crate. It is shrunk to this share of that (64 MB) after each job.
const STORE_PERCENT: u32 = 25;

/// Reads the raw pointer out of a `mupdf` wrapper whose field is private.
macro_rules! raw_pointer {
    ($name:ident, $wrapper:ty, $target:ty) => {
        fn $name(wrapper: &$wrapper) -> *mut $target {
            const {
                assert!(size_of::<$wrapper>() == size_of::<*mut $target>());
                assert!(align_of::<$wrapper>() == align_of::<*mut $target>());
            }
            // SAFETY: the wrapper consists of one pointer to `$target`
            // (mupdf 0.8.0, pinned exactly in Cargo.toml). Being the size of
            // a pointer, as asserted above, it has that field at offset 0.
            unsafe { std::ptr::from_ref(wrapper).cast::<*mut $target>().read() }
        }
    };
}

raw_pointer!(raw_context, Context, sys::fz_context);
raw_pointer!(raw_cookie, Cookie, sys::fz_cookie);
raw_pointer!(raw_list, DisplayList, sys::fz_display_list);
raw_pointer!(raw_colorspace, Colorspace, sys::fz_colorspace);
raw_pointer!(raw_document, Document, sys::fz_document);
raw_pointer!(raw_page, Page, sys::fz_page);

/// More entries than this are not a table of contents but a trap.
const MAX_OUTLINE: usize = 100_000;
const MAX_LINKS: usize = 10_000;

/// This thread's MuPDF context.
fn context() -> *mut sys::fz_context {
    raw_context(&Context::get())
}

struct AbortFlag(*const AtomicI32);

// SAFETY: the flag is only accessed atomically, and `with_cookie` keeps the
// cookie alive for as long as the hook that owns this exists.
unsafe impl Send for AbortFlag {}

impl AbortFlag {
    fn set(&self) {
        // SAFETY: see the `Send` impl.
        unsafe { (*self.0).store(1, Ordering::Relaxed) }
    }
}

/// The longest a page may take to interpret, or a part of it to draw. Some
/// damaged files never finish; the others must not wait for them for ever.
const TIME_LIMIT: Duration = Duration::from_secs(30);

/// Runs `job` with a cookie through which `cancel` stops MuPDF. A cancelled
/// job gives [`EngineError::Cancelled`], whatever it returned, and one that
/// reaches [`TIME_LIMIT`] an error.
pub fn with_cookie<T>(
    cancel: &CancelToken,
    job: impl FnOnce(&Cookie) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    let cookie = Cookie::new().map_err(|e| EngineError::Render(e.to_string()))?;
    // SAFETY: the pointer is valid until `cookie` is dropped. MuPDF only
    // reads `abort`, as a plain int; its API documents setting it from
    // another thread.
    let flag = AbortFlag(unsafe { &raw const (*raw_cookie(&cookie)).abort }.cast());
    let result = cancel.with_limit(TIME_LIMIT, || {
        cancel.with_hook(move || flag.set(), || job(&cookie))
    });
    if cancel.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    if cancel.is_expired() {
        return Err(EngineError::Render("takes too long".into()));
    }
    result
}

/// Turns the error out-parameter of a `mupdf_*` function into a `Result`.
fn check(error: *mut sys::mupdf_error_t) -> Result<(), EngineError> {
    match NonNull::new(error) {
        None => Ok(()),
        // SAFETY: a non-null error is a valid one that we now own.
        Some(e) => Err(EngineError::Render(
            unsafe { mupdf::error::ffi_error(e) }.to_string(),
        )),
    }
}

/// Owns a pixmap and, while drawing, its device.
struct Target {
    ctx: *mut sys::fz_context,
    pixmap: *mut sys::fz_pixmap,
    device: *mut sys::fz_device,
}

impl Drop for Target {
    fn drop(&mut self) {
        // SAFETY: both are owned by `self`, may be null, and belong to the
        // context of this thread (`Target` is not `Send`).
        unsafe {
            sys::fz_drop_device(self.ctx, self.device);
            sys::fz_drop_pixmap(self.ctx, self.pixmap);
        }
    }
}

/// Draws the part `area` of `list`, transformed by `ctm`, on white.
pub fn rasterize(
    list: &DisplayList,
    ctm: &Matrix,
    area: PixelRect,
    cookie: &Cookie,
) -> Result<RgbaImage, EngineError> {
    let int = |v: u32| i32::try_from(v).map_err(|_| EngineError::Render("area too large".into()));
    let (x, y) = (int(area.x)?, int(area.y)?);
    let (w, h) = (int(area.width)?, int(area.height)?);
    let (right, bottom) = (int(area.x + area.width)?, int(area.y + area.height)?);
    let bytes = area.width as usize * area.height as usize * 4;

    let ctx = context();
    let rgb = Colorspace::device_rgb();
    let mut target = Target {
        ctx,
        pixmap: null_mut(),
        device: null_mut(),
    };
    let mut error = null_mut();
    // SAFETY: every pointer passed is valid for the call, `ctx` belongs to
    // this thread, and these functions catch MuPDF's exceptions and report
    // them through `error`. A display list may be run on several threads.
    unsafe {
        // With an alpha channel the result is RGBA, which is what we return.
        target.pixmap =
            sys::mupdf_new_pixmap(ctx, raw_colorspace(&rgb), x, y, w, h, true, &mut error);
        check(error)?;
        sys::mupdf_clear_pixmap_with_value(ctx, target.pixmap, 255, &mut error);
        check(error)?;
        let everything = sys::fz_irect {
            x0: x,
            y0: y,
            x1: right,
            y1: bottom,
        };
        target.device = sys::mupdf_new_draw_device(ctx, target.pixmap, everything, &mut error);
        check(error)?;
        let scissor = sys::fz_rect {
            x0: x as f32,
            y0: y as f32,
            x1: right as f32,
            y1: bottom as f32,
        };
        sys::mupdf_display_list_run(
            ctx,
            raw_list(list),
            target.device,
            ctm.into(),
            scissor,
            raw_cookie(cookie),
            &mut error,
        );
        check(error)?;

        let stride = sys::fz_pixmap_stride(ctx, target.pixmap);
        let samples = sys::fz_pixmap_samples(ctx, target.pixmap);
        if samples.is_null() || usize::try_from(stride) != Ok(area.width as usize * 4) {
            return Err(EngineError::Render("unexpected pixmap layout".into()));
        }
        // SAFETY (cont.): an RGBA pixmap of w x h with tight rows.
        let pixels = std::slice::from_raw_parts(samples, bytes).to_vec();
        Ok(RgbaImage {
            width: area.width,
            height: area.height,
            pixels,
        })
    }
}

/// Copies a C string that may be null, which `mupdf`'s own functions for
/// outlines do not expect.
///
/// # Safety
/// `s` is null or a valid C string.
unsafe fn string(s: *const c_char) -> Option<String> {
    // SAFETY: as above.
    (!s.is_null()).then(|| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned())
}

/// Where `uri` leads, given the page and height that MuPDF found for it.
fn action(uri: String, page: i32, y: f32, pages: usize) -> Option<Action> {
    match usize::try_from(page) {
        Ok(page) if page < pages => Some(Action::Page {
            page,
            y: y.is_finite().then_some(y),
        }),
        // "#..." is a place in this document that does not exist.
        _ if uri.is_empty() || uri.starts_with('#') => None,
        _ => Some(Action::Uri(uri)),
    }
}

/// The table of contents of a document with `pages` pages.
pub fn outline(doc: &Document, pages: usize) -> Result<Vec<OutlineItem>, EngineError> {
    let ctx = context();
    let mut error = null_mut();
    let mut items = Vec::new();
    // SAFETY: the document is valid and belongs to this thread, and the call
    // reports exceptions through `error`. The tree stays valid, and is only
    // read, until it is dropped below. PDF documents have one chapter, so
    // the page in it is the page number.
    unsafe {
        let root = sys::mupdf_load_outline(ctx, raw_document(doc), &mut error);
        check(error)?;
        let (mut node, mut parents) = (root.cast_const(), Vec::new());
        while items.len() < MAX_OUTLINE {
            let Some(item) = node.as_ref() else {
                match parents.pop() {
                    Some(next) => node = next,
                    None => break,
                }
                continue;
            };
            let uri = string(item.uri).unwrap_or_default();
            items.push(OutlineItem {
                title: string(item.title).unwrap_or_default(),
                depth: parents.len(),
                open: item.is_open() != 0,
                action: action(uri, item.page.page, item.y, pages),
            });
            if item.down.is_null() {
                node = item.next;
            } else {
                parents.push(item.next.cast_const());
                node = item.down;
            }
        }
        sys::fz_drop_outline(ctx, root);
    }
    Ok(items)
}

/// The links on `page`, whose corner is at `origin`.
pub fn links(
    doc: &Document,
    page: &Page,
    origin: (f32, f32),
    pages: usize,
) -> Result<Vec<Link>, EngineError> {
    let ctx = context();
    let mut error = null_mut();
    let mut links = Vec::new();
    // SAFETY: as in `outline`.
    unsafe {
        let first = sys::mupdf_load_links(ctx, raw_page(page), &mut error);
        check(error)?;
        let mut node = first.cast_const();
        while let Some(link) = node.as_ref().filter(|_| links.len() < MAX_LINKS) {
            node = link.next;
            let Some(uri) = string(link.uri) else {
                continue;
            };
            let (mut to, mut y) = (-1, f32::NAN);
            if sys::fz_is_external_link(ctx, link.uri) == 0 {
                let mut error = null_mut();
                let dest =
                    sys::mupdf_resolve_link_dest(ctx, raw_document(doc), link.uri, &mut error);
                // A broken link is no reason to lose the others.
                if check(error).is_ok() {
                    (to, y) = (dest.loc.page, dest.y);
                }
            }
            let r = link.rect;
            links.extend(action(uri, to, y, pages).map(|action| Link {
                area: (
                    r.x0 - origin.0,
                    r.y0 - origin.1,
                    r.x1 - origin.0,
                    r.y1 - origin.1,
                ),
                action,
            }));
        }
        sys::fz_drop_link(ctx, first);
    }
    Ok(links)
}

/// Keeps MuPDF's cache within bounds. Cheap when it already is.
pub fn limit_store() {
    // SAFETY: the context is valid on this thread; this never throws.
    unsafe { sys::fz_shrink_store(context(), STORE_PERCENT) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Guards the assumptions behind `raw_pointer!`.
    #[test]
    fn raw_pointers_point_at_the_wrapped_objects() {
        let context = Context::get();
        // SAFETY: a valid context, as this very test is to show.
        let level = unsafe { sys::fz_aa_level(raw_context(&context)) };
        assert_eq!(level, context.aa_level());

        let mut cookie = Cookie::new().unwrap_or_else(|e| panic!("{e}"));
        let raw = raw_cookie(&cookie);
        // SAFETY: as above.
        assert_eq!(unsafe { (*raw).abort }, 0);
        cookie.abort();
        // SAFETY: as above.
        assert_eq!(unsafe { (*raw).abort }, 1);
    }
}
