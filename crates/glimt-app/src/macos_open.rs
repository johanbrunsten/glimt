//! macOS "open file" via Apple Events (Finder double-click, "Öppna med",
//! drop on the Dock icon). macOS delivers these to the application
//! delegate's `application:openURLs:`, never as argv.
//!
//! winit 0.30 installs its own delegate and does not implement that method,
//! and replacing the delegate would break winit. So after the event loop is
//! created, and before it runs, we add the method to winit's delegate class
//! with `class_addMethod`. Adding it before `run` matters: on a cold launch
//! AppKit dispatches the open event during `finishLaunching`, before the
//! first window exists. Paths are queued and drained by the UI each frame.
//!
//! All Objective-C code in Glimt lives in this module.

use objc2::ffi;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSArray, NSString, NSURL};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static WAKE: OnceLock<eframe::egui::Context> = OnceLock::new();

/// Hooks `application:openURLs:` into winit's application delegate.
/// Call on the main thread, after the winit `EventLoop` is built and before
/// it runs.
pub fn install() -> Result<(), String> {
    // SAFETY: called on the main thread (winit asserts EventLoop creation
    // there). The message sends use standard AppKit selectors with correct
    // signatures; `class_addMethod` gets a function matching the type
    // encoding "v@:@@" (void; self, _cmd, NSApplication*, NSArray*).
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return Err("NSApplication not initialised".into());
        }
        let delegate: *mut AnyObject = msg_send![app, delegate];
        let Some(delegate) = delegate.as_ref() else {
            return Err("no application delegate (winit changed?)".into());
        };
        let cls: *const AnyClass = delegate.class();
        let imp: Imp = std::mem::transmute::<
            unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject, *mut NSArray<NSURL>),
            Imp,
        >(open_urls);
        let added = ffi::class_addMethod(
            cls.cast_mut(),
            sel!(application:openURLs:),
            imp,
            c"v@:@@".as_ptr(),
        );
        if !added.as_bool() {
            return Err("delegate already implements application:openURLs:".into());
        }
    }
    Ok(())
}

/// Lets the hook wake the UI when files arrive.
pub fn set_repaint_context(ctx: eframe::egui::Context) {
    let _ = WAKE.set(ctx);
}

/// Takes the paths received since the last call.
pub fn take_pending() -> Vec<PathBuf> {
    match PENDING.lock() {
        Ok(mut v) => std::mem::take(&mut *v),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    }
}

unsafe extern "C-unwind" fn open_urls(
    _this: &AnyObject,
    _cmd: Sel,
    _app: *mut AnyObject,
    urls: *mut NSArray<NSURL>,
) {
    // Never unwind into AppKit.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: AppKit passes a valid NSArray<NSURL> (or nil).
        let Some(urls) = (unsafe { urls.as_ref() }) else {
            return;
        };
        let mut paths = Vec::new();
        for url in urls.iter() {
            if !url.isFileURL() {
                continue;
            }
            if let Some(path) = url.path() {
                paths.push(PathBuf::from(path.to_string()));
            }
        }
        for p in &paths {
            eprintln!("glimt: apple-event open: {}", p.display());
        }
        match PENDING.lock() {
            Ok(mut v) => v.extend(paths),
            Err(poisoned) => poisoned.into_inner().extend(paths),
        }
        if let Some(ctx) = WAKE.get() {
            ctx.request_repaint();
        }
    }));
}

/// Opens a web or mail address in the program the user has chosen for it.
pub fn open_url(address: &str) -> Result<(), String> {
    let url = NSURL::URLWithString(&NSString::from_str(address)).ok_or("not a valid address")?;
    // SAFETY: standard AppKit selectors with correct signatures; `url` lives
    // through the call.
    let opened: bool = unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        msg_send![workspace, openURL: &*url]
    };
    if opened {
        Ok(())
    } else {
        Err("no program for the address".into())
    }
}
