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
use mupdf::{
    ColorParams, Colorspace, Context, Cookie, Device, DisplayList, Document, Image, Matrix,
    NativeDevice, Page, Rect,
};
use mupdf_sys as sys;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null_mut, NonNull};
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::Once;
use std::time::Duration;

/// MuPDF's cache of decoded images and fonts may hold 256 MB, fixed by the
/// `mupdf` crate. It is shrunk to this share of that (64 MB) after each job.
const STORE_PERCENT: u32 = 25;
const STORE: usize = 256 << 20;
/// Never more than this, whatever the pages hold.
const MAX_STORE_PERCENT: u32 = 50;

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
raw_pointer!(raw_image, Image, sys::fz_image);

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

/// A picture that is slow to unpack, as in scanned pages.
///
/// MuPDF unpacks only the part of a picture that it draws, anew for each
/// part. That saves little, since everything above the part must be read
/// anyway. These pictures are therefore unpacked whole, once, and stay in
/// MuPDF's cache for the other parts of the page (decision D-026).
#[derive(Debug, Clone, Copy, PartialEq)]
struct SlowPicture {
    width: i32,
    height: i32,
    /// Bytes per pixel.
    colours: i64,
    /// Size on the page, in points.
    drawn: (f32, f32),
    middle: (f32, f32),
    /// Bytes in the file.
    packed: usize,
    /// Fax compression, common for drawings. Reading only as far as needed is
    /// then the quickest way to a first view (D-027).
    fax: bool,
}

/// Slow pictures of the pages in memory, in bytes as in the file.
static PACKED: AtomicUsize = AtomicUsize::new(0);

/// The slow pictures of a page, counted in [`PACKED`].
#[derive(Default)]
pub struct SlowPictures(Vec<SlowPicture>);

impl SlowPictures {
    fn new(pictures: Vec<SlowPicture>) -> Self {
        let pictures = Self(pictures);
        PACKED.fetch_add(pictures.packed(), Ordering::Relaxed);
        pictures
    }

    fn packed(&self) -> usize {
        self.0.iter().map(|p| p.packed).sum()
    }

    /// Whether one of them should be unpacked whole to be drawn at `scale`.
    pub fn any_shared(&self, scale: f32, first_view: bool) -> bool {
        self.0
            .iter()
            .any(|p| p.is_shared(scale) && !(p.fax && first_view))
    }

    /// The middle of each picture that should be unpacked, in points.
    pub fn middles(&self, scale: f32) -> impl Iterator<Item = (f32, f32)> + '_ {
        let shared = self.0.iter().filter(move |p| p.is_shared(scale));
        shared.map(|p| p.middle)
    }
}

impl Drop for SlowPictures {
    fn drop(&mut self) {
        PACKED.fetch_sub(self.packed(), Ordering::Relaxed);
    }
}

/// How far to shrink MuPDF's cache. The packed pictures of pages in memory
/// count as part of it but cannot be thrown out, so there must be room for an
/// unpacked one beside them.
fn store_percent() -> u32 {
    let needed = PACKED.load(Ordering::Relaxed) + *WHOLE_BYTES.end() as usize;
    let percent = u32::try_from(needed.saturating_mul(100) / STORE).unwrap_or(u32::MAX);
    percent.clamp(STORE_PERCENT, MAX_STORE_PERCENT)
}

/// Unpacked pictures of other sizes are left to MuPDF: small ones are quick,
/// and large ones would push everything else out of its cache.
const WHOLE_BYTES: std::ops::RangeInclusive<i64> = 1_000_000..=40_000_000;

impl SlowPicture {
    /// MuPDF halves pictures `halvings` times when they are drawn small.
    fn fits(&self, halvings: i32) -> bool {
        let pixels = i64::from(self.width) * i64::from(self.height);
        WHOLE_BYTES.contains(&((pixels * self.colours) >> (2 * halvings.clamp(0, 6))))
    }

    /// Whether the picture is unpacked whole when drawn at `scale`.
    fn is_shared(&self, scale: f32) -> bool {
        // As in `fz_get_pixmap_from_image`.
        let (w, h) = ((self.drawn.0 * scale) as i32, (self.drawn.1 * scale) as i32);
        let (w, h) = (w.min(self.width), h.min(self.height));
        let mut halvings = 0;
        if w > 0 && h > 0 {
            while self.width >> (halvings + 1) >= w + 2
                && self.height >> (halvings + 1) >= h + 2
                && halvings < 6
            {
                halvings += 1;
            }
        }
        self.fits(halvings)
    }
}

/// Collects the slow pictures of a page.
#[derive(Default)]
struct Finder(Vec<SlowPicture>);

impl NativeDevice for Finder {
    fn fill_image(&mut self, image: &Image, ctm: Matrix, _alpha: f32, _: ColorParams) {
        let (ctx, raw) = (context(), raw_image(image));
        // SAFETY: the image is valid during this call. Both functions only
        // read it and cannot throw.
        let (kind, packed) = unsafe {
            (
                sys::fz_compressed_image_type(ctx, raw),
                sys::fz_image_size(ctx, raw),
            )
        };
        let is = |other: i64| i64::from(kind) == other;
        let fax = is(sys::FZ_IMAGE_FAX.into());
        if !fax && !is(sys::FZ_IMAGE_JPEG.into()) {
            return;
        }
        let int = |v: u32| i32::try_from(v).unwrap_or(0);
        let picture = SlowPicture {
            width: int(image.width()),
            height: int(image.height()),
            colours: i64::from(image.n()),
            packed,
            fax,
            drawn: (ctm.a.hypot(ctm.b), ctm.c.hypot(ctm.d)),
            middle: (ctm.e + (ctm.a + ctm.c) / 2.0, ctm.f + (ctm.b + ctm.d) / 2.0),
        };
        // Those that are never unpacked whole need no attention.
        if (0..=6).any(|halvings| picture.fits(halvings)) && self.0.len() < 64 {
            self.0.push(picture);
        }
    }
}

/// The slow pictures among those that `list` draws.
pub fn slow_pictures(list: &DisplayList) -> Result<SlowPictures, EngineError> {
    let error = |e: mupdf::Error| EngineError::Render(e.to_string());
    let finder = Rc::new(RefCell::new(Finder::default()));
    let device = Device::from_native(finder.clone()).map_err(error)?;

    list.run(&device, &Matrix::IDENTITY, Rect::INF)
        .map_err(error)?;
    drop(device);
    let found = std::mem::take(&mut finder.borrow_mut().0);
    Ok(SlowPictures::new(found))
}

thread_local! {
    /// The slow pictures of the page that this thread is drawing.
    static DRAWING: RefCell<Vec<SlowPicture>> = const { RefCell::new(Vec::new()) };
}

extern "C" {
    /// What MuPDF does unless told otherwise. Exported by its library but
    /// missing in its headers.
    fn fz_default_image_decode(
        arg: *mut c_void,
        width: c_int,
        height: c_int,
        halvings: c_int,
        area: *mut sys::fz_irect,
    );
}

/// Makes MuPDF unpack slow pictures whole. To be called before anything is
/// drawn.
pub fn share_slow_pictures() {
    static ONCE: Once = Once::new();
    // SAFETY: the context is valid. The setting is shared by the contexts of
    // all threads, and none of them draws yet.
    ONCE.call_once(|| unsafe {
        sys::fz_tune_image_decode(context(), Some(choose_area), null_mut());
    });
}

/// Asked by MuPDF which part of a picture to unpack. `area` is what it needs.
///
/// # Safety
/// Only to be called by MuPDF, with a valid `area`.
unsafe extern "C" fn choose_area(
    arg: *mut c_void,
    width: c_int,
    height: c_int,
    halvings: c_int,
    area: *mut sys::fz_irect,
) {
    // Must not panic: the caller is C.
    let whole = DRAWING
        .try_with(|drawing| {
            drawing.try_borrow().is_ok_and(|pictures| {
                pictures
                    .iter()
                    .any(|p| (p.width, p.height) == (width, height) && p.fits(halvings))
            })
        })
        .unwrap_or(false);
    // SAFETY: `area` is valid, and MuPDF's own choice takes the same
    // arguments.
    unsafe {
        if whole {
            *area = sys::fz_irect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            };
        } else {
            fz_default_image_decode(arg, width, height, halvings, area);
        }
    }
}

/// Sets [`DRAWING`] for as long as it exists.
struct Drawing;

impl Drawing {
    fn of(pictures: &SlowPictures, unpack: bool) -> Self {
        let whole = pictures.0.iter().filter(|p| unpack || !p.fax).copied();
        DRAWING.with(|drawing| *drawing.borrow_mut() = whole.collect());
        Self
    }
}

impl Drop for Drawing {
    fn drop(&mut self) {
        DRAWING.with(|drawing| drawing.borrow_mut().clear());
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
/// `slow` is what [`slow_pictures`] found in it; with `unpack` all of those in
/// `area` are unpacked whole, unless they already are.
pub fn rasterize(
    list: &DisplayList,
    slow: &SlowPictures,
    unpack: bool,
    ctm: &Matrix,
    area: PixelRect,
    cookie: &Cookie,
) -> Result<RgbaImage, EngineError> {
    let int = |v: u32| i32::try_from(v).map_err(|_| EngineError::Render("area too large".into()));
    let (x, y) = (int(area.x)?, int(area.y)?);
    let (w, h) = (int(area.width)?, int(area.height)?);
    let (right, bottom) = (int(area.x + area.width)?, int(area.y + area.height)?);
    let bytes = area.width as usize * area.height as usize * 4;

    let _drawing = Drawing::of(slow, unpack);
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
    unsafe { sys::fz_shrink_store(context(), store_percent()) };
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

    fn picture(width: i32, height: i32, colours: i64) -> SlowPicture {
        SlowPicture {
            width,
            height,
            colours,
            drawn: (595.0, 842.0),
            middle: (297.5, 421.0),
            packed: 20 << 20,
            fax: false,
        }
    }

    #[test]
    fn slow_pictures_are_unpacked_whole_only_on_their_page() {
        let part = || sys::fz_irect {
            x0: 1000,
            y0: 1000,
            x1: 1500,
            y1: 1500,
        };
        let asked = |halvings| {
            let mut area = part();
            // SAFETY: a valid area.
            unsafe { choose_area(null_mut(), 2480, 3508, halvings, &mut area) };
            (area.x0, area.y0, area.x1, area.y1)
        };
        let unchanged = (1000, 1000, 1500, 1500);
        assert_eq!(asked(0), unchanged);
        {
            let _drawing = Drawing::of(&SlowPictures::new(vec![picture(2480, 3508, 3)]), false);
            assert_eq!(asked(0), (0, 0, 2480, 3508));
            assert_eq!(asked(3), unchanged, "small once halved");
        }
        let mut fax = picture(2480, 3508, 1);
        fax.fax = true;
        let fax = SlowPictures::new(vec![fax]);
        for unpack in [false, true] {
            let _drawing = Drawing::of(&fax, unpack);
            assert_eq!(asked(0) == (0, 0, 2480, 3508), unpack);
        }
        assert!(fax.any_shared(4.0, false) && !fax.any_shared(4.0, true));
        assert_eq!(asked(0), unchanged);
    }

    #[test]
    fn huge_pictures_are_left_alone_until_drawn_small() {
        let a4 = picture(2480, 3508, 3);
        assert!(a4.is_shared(4.0) && a4.is_shared(2.0) && !a4.is_shared(0.6 / 2.0));
        let huge = picture(9920, 14032, 3);
        assert!(!huge.is_shared(8.0) && huge.is_shared(4.0));
    }

    #[test]
    fn cache_has_room_beside_packed_pictures_but_not_without_end() {
        let few = SlowPictures::new(vec![picture(2480, 3508, 3); 2]);
        let percent = store_percent();
        assert!((26..MAX_STORE_PERCENT).contains(&percent), "{percent}");
        let many = SlowPictures::new(vec![picture(2480, 3508, 3); 50]);
        assert_eq!(store_percent(), MAX_STORE_PERCENT);
        drop((few, many));
    }
}
