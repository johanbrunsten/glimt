//! Compile-time record of which `mupdf` types are `Send`/`Sync`.
//!
//! The threading model (docs/decisions.md, D-005) depends on these facts.
//! If a `mupdf` upgrade changes any of them this file stops compiling,
//! which forces the decision to be revisited instead of silently relying
//! on stale assumptions.
//!
//! Technique: an inherent associated const on `Probe<T>` exists only when
//! the bound holds; otherwise method resolution falls back to the blanket
//! trait const, which is `false`. Resolved at compile time per type.

use std::marker::PhantomData;

struct Probe<T: ?Sized>(PhantomData<T>);

trait FallbackSend {
    const SEND: bool = false;
}
impl<T: ?Sized> FallbackSend for Probe<T> {}
impl<T: ?Sized + Send> Probe<T> {
    #[allow(dead_code)]
    const SEND: bool = true;
}

trait FallbackSync {
    const SYNC: bool = false;
}
impl<T: ?Sized> FallbackSync for Probe<T> {}
impl<T: ?Sized + Sync> Probe<T> {
    #[allow(dead_code)]
    const SYNC: bool = true;
}

macro_rules! expect {
    ($t:ty, send = $send:literal, sync = $sync:literal) => {
        const _: () = assert!(
            Probe::<$t>::SEND == $send,
            concat!(stringify!($t), ": Send changed, revisit D-005")
        );
        const _: () = assert!(
            Probe::<$t>::SYNC == $sync,
            concat!(stringify!($t), ": Sync changed, revisit D-005")
        );
    };
}

// Sanity check of the probe itself.
expect!(u8, send = true, sync = true);
expect!(std::rc::Rc<u8>, send = false, sync = false);
expect!(std::cell::Cell<u8>, send = true, sync = false);

// mupdf 0.8.0 (MuPDF 1.27.2), checked 2026-12-19.
expect!(mupdf::Document, send = false, sync = false);
expect!(mupdf::Page, send = false, sync = false);
expect!(mupdf::DisplayList, send = true, sync = true);
expect!(mupdf::Pixmap, send = false, sync = false);
expect!(mupdf::Cookie, send = false, sync = false);
expect!(mupdf::TextPage, send = false, sync = false);
expect!(glimt_core::MuPdfDocument, send = false, sync = false);
expect!(glimt_core::MuPdfPage, send = true, sync = true);

#[test]
fn thread_safety_matrix_compiles() {
    // The assertions above are evaluated at compile time; reaching this
    // test means they all hold.
}
