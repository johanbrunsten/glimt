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
//! The menu bar at the top of the screen is made here too, from the same list
//! as the one in the window on Windows (`commands.rs`). Its entries go to a
//! method added to the same delegate, and what is chosen is queued as above.
//!
//! All Objective-C code in Glimt lives in this module.

use crate::commands::{self, Command, Item, Status};
use crate::strings::{self, mac};
use eframe::egui::{Key, KeyboardShortcut};
use objc2::encode::{Encode, Encoding};
use objc2::ffi;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSArray, NSString, NSURL};
use std::path::PathBuf;
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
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

/// Whether "Reduce motion" is on in the system settings.
pub fn reduced_motion() -> bool {
    // SAFETY: standard AppKit selectors with correct signatures.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        msg_send![workspace, accessibilityDisplayShouldReduceMotion]
    }
}

/// Commands chosen in the menu bar, as tags.
static CHOSEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// Which are possible and which are chosen, for `validateMenuItem:`.
static ENABLED: AtomicU64 = AtomicU64::new(0);
static CHECKED: AtomicU64 = AtomicU64::new(0);
/// The menu with the files last read. Null without a menu bar, in tests.
static RECENT_MENU: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());
static RECENT: Mutex<Vec<String>> = Mutex::new(Vec::new());

const SHIFT: usize = 1 << 17;
const CONTROL: usize = 1 << 18;
const OPTION: usize = 1 << 19;
const COMMAND: usize = 1 << 20;

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

/// An entry that sends `action` to whatever handles it, or to `target`.
///
/// # Safety
/// On the main thread. `target` is null or lives as long as the program.
unsafe fn entry(
    title: &str,
    action: Option<Sel>,
    target: *mut AnyObject,
    (key, modifiers): (&str, usize),
) -> Retained<AnyObject> {
    let item: Retained<AnyObject> = msg_send![class!(NSMenuItem), new];
    let _: () = msg_send![&*item, setTitle: &*ns(title)];
    let _: () = msg_send![&*item, setAction: action];
    let _: () = msg_send![&*item, setTarget: target];
    let _: () = msg_send![&*item, setKeyEquivalent: &*ns(key)];
    let _: () = msg_send![&*item, setKeyEquivalentModifierMask: modifiers];
    item
}

/// # Safety
/// As [`entry`].
unsafe fn command_entry(
    command: Command,
    title: &str,
    target: *mut AnyObject,
) -> Retained<AnyObject> {
    let key = command.shortcuts().first().map(key_equivalent);
    let (key, modifiers) = key.unwrap_or_default();
    let item = entry(title, Some(sel!(glimtMenu:)), target, (&key, modifiers));
    let _: () = msg_send![&*item, setTag: command.tag() as isize];
    item
}

/// A shortcut as AppKit writes it.
fn key_equivalent(shortcut: &KeyboardShortcut) -> (String, usize) {
    let m = shortcut.modifiers;
    let mut mask = 0;
    for (on, bit) in [
        (m.shift, SHIFT),
        (m.ctrl, CONTROL),
        (m.alt, OPTION),
        (m.command || m.mac_cmd, COMMAND),
    ] {
        if on {
            mask |= bit;
        }
    }
    let key = match shortcut.logical_key {
        Key::Tab => "\t".into(),
        Key::Plus => "+".into(),
        Key::Minus => "-".into(),
        // NSF1FunctionKey
        Key::F1 => "\u{F704}".into(),
        key => key.name().to_lowercase(),
    };
    (key, mask)
}

/// # Safety
/// As [`entry`].
unsafe fn menu(title: &str) -> Retained<AnyObject> {
    let menu: Retained<AnyObject> = msg_send![class!(NSMenu), new];
    let _: () = msg_send![&*menu, setTitle: &*ns(title)];
    menu
}

/// # Safety
/// As [`entry`].
unsafe fn add(menu: &AnyObject, item: &AnyObject) {
    let _: () = msg_send![menu, addItem: item];
}

/// # Safety
/// As [`entry`].
unsafe fn add_line(menu: &AnyObject) {
    let line: Retained<AnyObject> = msg_send![class!(NSMenuItem), separatorItem];
    add(menu, &line);
}

/// # Safety
/// As [`entry`].
unsafe fn add_menu(parent: &AnyObject, title: &str, child: &AnyObject) {
    let item = entry(title, None, std::ptr::null_mut(), ("", 0));
    let _: () = msg_send![&*item, setSubmenu: child];
    add(parent, &item);
}

/// # Safety
/// As [`entry`].
unsafe fn fill(parent: &AnyObject, items: &[Item], target: *mut AnyObject) {
    for item in items {
        match item {
            Item::Do(command) => add(parent, &command_entry(*command, command.text(), target)),
            Item::Line => add_line(parent),
            // Without an action AppKit shows it as text.
            Item::Title(text) => {
                add(parent, &entry(text, None, std::ptr::null_mut(), ("", 0)));
            }
            Item::Menu(name, items) => {
                let child = menu(name);
                fill(&child, items, target);
                add_menu(parent, name, &child);
            }
            // Filled by `update_menu`. Kept for the life of the program.
            Item::Recent => {
                let kept = ffi::objc_retain((parent as *const AnyObject).cast_mut());
                RECENT_MENU.store(kept, Ordering::Release);
            }
        }
    }
}

/// Makes the menu bar at the top of the screen. Call as [`install`].
pub fn install_menu() -> Result<(), String> {
    let none = std::ptr::null_mut();
    // SAFETY: on the main thread, as for `install`. Standard AppKit selectors
    // with correct signatures; the two methods added match their encodings,
    // "v@:@" (void; self, _cmd, sender) and "B@:@" (BOOL on arm64). The
    // delegate, the target of our entries, lives as long as the program.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let Some(app) = app.as_ref() else {
            return Err("NSApplication not initialised".into());
        };
        let target: *mut AnyObject = msg_send![app, delegate];
        let Some(delegate) = target.as_ref() else {
            return Err("no application delegate".into());
        };
        let class: *const AnyClass = delegate.class();
        let chosen: Imp = std::mem::transmute::<
            unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject),
            Imp,
        >(menu_chosen);
        let validate: Imp = std::mem::transmute::<
            unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> Bool,
            Imp,
        >(validate_item);
        for (selector, imp, types) in [
            (sel!(glimtMenu:), chosen, c"v@:@"),
            (sel!(validateMenuItem:), validate, c"B@:@"),
        ] {
            if !ffi::class_addMethod(class.cast_mut(), selector, imp, types.as_ptr()).as_bool() {
                return Err("the delegate already handles menus".into());
            }
        }

        let bar = menu("");
        let own = menu(strings::APP_NAME);
        let system = |title, action, key| entry(title, Some(action), none, key);
        let about = sel!(orderFrontStandardAboutPanel:);
        add(&own, &system(mac::ABOUT, about, ("", 0)));
        add_line(&own);
        let services = menu(mac::SERVICES);
        add_menu(&own, mac::SERVICES, &services);
        add_line(&own);
        add(&own, &system(mac::HIDE, sel!(hide:), ("h", COMMAND)));
        let others = sel!(hideOtherApplications:);
        add(
            &own,
            &system(mac::HIDE_OTHERS, others, ("h", COMMAND | OPTION)),
        );
        add(
            &own,
            &system(mac::SHOW_ALL, sel!(unhideAllApplications:), ("", 0)),
        );
        add_line(&own);
        add(&own, &system(mac::QUIT, sel!(terminate:), ("q", COMMAND)));
        add_menu(&bar, strings::APP_NAME, &own);

        for (name, items) in commands::MENUS {
            let help = *name == strings::MENU_HELP;
            if help {
                let window = menu(mac::WINDOW);
                let minimize = sel!(performMiniaturize:);
                add(&window, &system(mac::MINIMIZE, minimize, ("m", COMMAND)));
                add(&window, &system(mac::ZOOM, sel!(performZoom:), ("", 0)));
                add_menu(&bar, mac::WINDOW, &window);
                let _: () = msg_send![app, setWindowsMenu: &*window];
            }
            let child = menu(name);
            fill(&child, items, target);
            add_menu(&bar, name, &child);
            if help {
                let _: () = msg_send![app, setHelpMenu: &*child];
            }
        }
        let _: () = msg_send![app, setServicesMenu: &*services];
        let _: () = msg_send![app, setMainMenu: &*bar];
    }
    Ok(())
}

/// Tells the menu bar what is possible, and which files were last read.
/// Call on the main thread.
pub fn update_menu(status: Status, recent: &[String]) {
    ENABLED.store(status.enabled, Ordering::Relaxed);
    CHECKED.store(status.checked, Ordering::Relaxed);
    let menu = RECENT_MENU.load(Ordering::Acquire);
    let Ok(mut shown) = RECENT.lock() else { return };
    // SAFETY: the menu is kept for the life of the program, and only made
    // when there is a window, whose thread this then is.
    let Some(menu) = (unsafe { menu.as_ref() }) else {
        return;
    };
    // SAFETY: as above, with standard selectors.
    unsafe {
        let count: isize = msg_send![menu, numberOfItems];
        if *shown == recent && count > 0 {
            return;
        }
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let target: *mut AnyObject = msg_send![app, delegate];
        let _: () = msg_send![menu, removeAllItems];
        for (number, path) in recent.iter().enumerate() {
            let name = std::path::Path::new(path).file_name();
            let name = name.map_or_else(|| path.as_str().into(), |n| n.to_string_lossy());
            add(menu, &command_entry(Command::Recent(number), &name, target));
        }
        if recent.is_empty() {
            let none = std::ptr::null_mut();
            add(menu, &entry(strings::NO_RECENT, None, none, ("", 0)));
        }
    }
    *shown = recent.to_vec();
}

/// Takes the commands chosen in the menu bar since the last call.
pub fn take_commands() -> Vec<Command> {
    let tags = match CHOSEN.lock() {
        Ok(mut v) => std::mem::take(&mut *v),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    };
    tags.into_iter().map(Command::from_tag).collect()
}

/// # Safety
/// Called by AppKit with the entry.
unsafe fn tag_of(item: *mut AnyObject) -> Option<usize> {
    let tag: isize = msg_send![item.as_ref()?, tag];
    usize::try_from(tag).ok().filter(|t| *t < 64)
}

unsafe extern "C-unwind" fn menu_chosen(_this: &AnyObject, _cmd: Sel, item: *mut AnyObject) {
    // Nothing here can panic.
    if let (Some(tag), Ok(mut chosen)) = (tag_of(item), CHOSEN.lock()) {
        chosen.push(tag);
    }
    if let Some(ctx) = WAKE.get() {
        ctx.request_repaint();
    }
}

unsafe extern "C-unwind" fn validate_item(
    _this: &AnyObject,
    _cmd: Sel,
    item: *mut AnyObject,
) -> Bool {
    let Some(tag) = tag_of(item) else {
        return Bool::YES;
    };
    let bit = |bits: &AtomicU64| bits.load(Ordering::Relaxed) >> tag & 1 == 1;
    let _: () = msg_send![item, setState: isize::from(bit(&CHECKED))];
    Bool::new(bit(&ENABLED))
}

/// Presses Cmd and a key as if on the keyboard (smoke tests).
pub fn press_key(key: char) {
    #[repr(C)]
    struct Point(f64, f64);
    // SAFETY: NSPoint is two doubles.
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    let text = ns(&key.to_string());
    // SAFETY: on the main thread, standard selectors with correct signatures.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let windows: Retained<AnyObject> = msg_send![app, windows];
        let window: *mut AnyObject = msg_send![&*windows, firstObject];
        let number: isize = msg_send![window, windowNumber];
        // NSEventTypeKeyDown
        let event: *mut AnyObject = msg_send![class!(NSEvent),
            keyEventWithType: 10usize, location: Point(0.0, 0.0), modifierFlags: COMMAND,
            timestamp: 0.0f64, windowNumber: number, context: std::ptr::null_mut::<AnyObject>(),
            characters: &*text, charactersIgnoringModifiers: &*text,
            isARepeat: false, keyCode: 0u16];
        let _: () = msg_send![app, postEvent: event, atStart: false];
    }
}
