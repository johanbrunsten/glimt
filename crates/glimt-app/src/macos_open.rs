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
//! Attachments dragged from a mail program are promises: the program writes
//! the file in a folder we name, once it is dropped. winit does not take
//! them, so three methods of its window delegate are wrapped. The folder is
//! private and goes as soon as the file has been read into memory (D-029).
//!
//! Printing goes through AppKit's own panel. A view that is never on screen
//! draws the pages when the system asks for them (D-040).
//!
//! All Objective-C code in Glimt lives in this module.

use crate::app::TopRow;
use crate::commands::{self, Command, Item, Status};
use crate::drops::Incoming;
use crate::print::{Job, Phase};
use crate::strings::{self, mac, Text};
use block2::{DynBlock, RcBlock};
use eframe::egui::{Key, KeyboardShortcut};
use glimt_core::{Detail, PageSize, Strip};
use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::ffi;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Imp, Sel};
use objc2::{class, msg_send, sel, ClassType};
use objc2_foundation::{NSArray, NSString, NSURL};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// As in `packaging/macos/Info.plist`.
const IDENTIFIER: &str = "io.github.johanbrunsten.glimt";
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

/// Puts text on the clipboard, unless `share` of this Mac only: otherwise
/// Universal Clipboard offers it to the user's other devices.
pub fn copy(text: &str, share: bool) -> Result<(), String> {
    const CURRENT_HOST_ONLY: usize = 1;
    let options = if share { 0 } else { CURRENT_HOST_ONLY };
    let (text, kind) = (
        NSString::from_str(text),
        NSString::from_str("public.utf8-plain-text"),
    );
    // SAFETY: standard AppKit selectors with correct signatures. The strings
    // live through the calls.
    let done: bool = unsafe {
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
        if board.is_null() {
            return Err("no pasteboard".into());
        }
        let _: isize = msg_send![board, prepareForNewContentsWithOptions: options];
        msg_send![board, setString: &*text, forType: &*kind]
    };
    done.then_some(()).ok_or("the pasteboard refused".into())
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

/// What the organisation has set for Glimt, if it has: managed preferences,
/// which the user cannot change.
pub fn managed(name: &str) -> Result<Option<bool>, String> {
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFPreferencesAppValueIsForced(key: *const NSString, program: *const NSString) -> u8;
        fn CFPreferencesCopyAppValue(
            key: *const NSString,
            program: *const NSString,
        ) -> *mut AnyObject;
    }
    let (key, program) = (NSString::from_str(name), NSString::from_str(IDENTIFIER));
    // SAFETY: NSString is CFString under another name, and both live through
    // the calls. What is copied is ours to release, which `Retained` does.
    unsafe {
        if CFPreferencesAppValueIsForced(&*key, &*program) == 0 {
            return Ok(None);
        }
        let value = Retained::from_raw(CFPreferencesCopyAppValue(&*key, &*program));
        let value = value.ok_or("it has no value")?;
        let is_number: bool = msg_send![&*value, isKindOfClass: class!(NSNumber)];
        if !is_number {
            return Err("it is not true or false".into());
        }
        Ok(Some(msg_send![&*value, boolValue]))
    }
}

/// The languages the reader has chosen for the system, or for Glimt in the
/// system settings, the most wanted first: "sv-SE".
pub fn languages() -> Vec<String> {
    // SAFETY: a standard Foundation selector with a correct signature.
    let tags: Retained<NSArray<NSString>> =
        unsafe { msg_send![class!(NSLocale), preferredLanguages] };
    tags.iter().map(|tag| tag.to_string()).collect()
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
        Key::Comma => ",".into(),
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
            Item::Do(command) => {
                let text = strings::in_menu_bar(command.text());
                add(parent, &command_entry(*command, &text, target));
            }
            Item::Line => add_line(parent),
            // Without an action AppKit shows it as text.
            Item::Title(text) => {
                let text = strings::in_menu_bar(text);
                add(parent, &entry(&text, None, std::ptr::null_mut(), ("", 0)));
            }
            Item::Menu(name, items) => {
                let name = strings::in_menu_bar(name);
                let child = menu(&name);
                fill(&child, items, target);
                add_menu(parent, &name, &child);
            }
            // Filled by `update_menu`. Kept until the next menu bar is made.
            Item::Recent => {
                let kept = ffi::objc_retain((parent as *const AnyObject).cast_mut());
                ffi::objc_release(RECENT_MENU.swap(kept, Ordering::AcqRel));
            }
        }
    }
}

/// Makes the menu bar at the top of the screen. Call as [`install`].
pub fn install_menu() -> Result<(), String> {
    // SAFETY: on the main thread, as for `install`. Standard AppKit selectors
    // with correct signatures; the methods added match their encodings,
    // "v@:@" (void; self, _cmd, sender), "B@:@" (BOOL on arm64) and "Q@:@"
    // (NSUInteger). The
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
        let quit: Imp = std::mem::transmute::<
            unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize,
            Imp,
        >(should_quit);
        for (selector, imp, types) in [
            (sel!(glimtMenu:), chosen, c"v@:@"),
            (sel!(validateMenuItem:), validate, c"B@:@"),
            (sel!(applicationShouldTerminate:), quit, c"Q@:@"),
        ] {
            if !ffi::class_addMethod(class.cast_mut(), selector, imp, types.as_ptr()).as_bool() {
                return Err("the delegate already handles menus".into());
            }
        }
        make_menu(app, target);
    }
    Ok(())
}

/// Makes the menu bar anew, in the language that is now shown. On the main
/// thread. Does nothing where there is no menu bar, in tests.
pub fn translate_menu() {
    if RECENT_MENU.load(Ordering::Acquire).is_null() {
        return;
    }
    // SAFETY: the menu bar was made by `install_menu`, so the program and its
    // delegate are there.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let target: *mut AnyObject = msg_send![app, delegate];
        if let Some(app) = app.as_ref() {
            make_menu(app, target);
        }
    }
}

/// # Safety
/// On the main thread, after `install_menu` has given `target`, the delegate,
/// its methods.
unsafe fn make_menu(app: &AnyObject, target: *mut AnyObject) {
    let none = std::ptr::null_mut();
    // SAFETY: standard AppKit selectors with correct signatures.
    unsafe {
        let bar = menu("");
        let own = menu(strings::APP_NAME);
        let system = |title: Text, action, key| {
            entry(&strings::in_menu_bar(&title), Some(action), none, key)
        };
        let about = sel!(orderFrontStandardAboutPanel:);
        add(&own, &system(mac::ABOUT, about, ("", 0)));
        add_line(&own);
        fill(&own, commands::PROGRAM, target);
        add_line(&own);
        let services = menu(&mac::SERVICES);
        add_menu(&own, &mac::SERVICES, &services);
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
                let window = menu(&mac::WINDOW);
                let minimize = sel!(performMiniaturize:);
                add(&window, &system(mac::MINIMIZE, minimize, ("m", COMMAND)));
                add(&window, &system(mac::ZOOM, sel!(performZoom:), ("", 0)));
                add_menu(&bar, &mac::WINDOW, &window);
                let _: () = msg_send![app, setWindowsMenu: &*window];
            }
            // AppKit adds Writing Tools, AutoFill, dictation and emoji to a menu
            // named exactly "Edit". There is nothing to write in here, and
            // such tools may send text away, so the name ends with a
            // character that does not show.
            let mut name = name.to_string();
            if name == "Edit" {
                name.push('\u{200b}');
            }
            let child = menu(&name);
            fill(&child, items, target);
            add_menu(&bar, &name, &child);
            if help {
                let _: () = msg_send![app, setHelpMenu: &*child];
            }
        }
        let _: () = msg_send![app, setServicesMenu: &*services];
        let _: () = msg_send![app, setMainMenu: &*bar];
    }
}

/// The menus with what is in them, as the system has them (smoke tests).
pub fn menu_titles() -> Vec<String> {
    // SAFETY: on the main thread, standard selectors with correct signatures.
    unsafe fn titles(menu: &AnyObject) -> Vec<(String, Option<Retained<AnyObject>>)> {
        let items: Retained<NSArray<AnyObject>> = msg_send![menu, itemArray];
        let title = |item: Retained<AnyObject>| {
            let title: Retained<NSString> = msg_send![&*item, title];
            (title.to_string(), msg_send![&*item, submenu])
        };
        items.iter().map(title).collect()
    }
    // SAFETY: as above.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let bar: Option<Retained<AnyObject>> = msg_send![app, mainMenu];
        let menus = bar.map(|bar| titles(&bar)).unwrap_or_default();
        let line = |(name, menu): (String, Option<Retained<AnyObject>>)| {
            let inside = menu.map(|m| titles(&m)).unwrap_or_default();
            let inside: Vec<String> = inside.into_iter().map(|(t, _)| t).collect();
            format!("{name}: {}", inside.join(" | "))
        };
        menus.into_iter().map(line).collect()
    }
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
            add(
                menu,
                &entry(
                    &strings::in_menu_bar(&strings::NO_RECENT),
                    None,
                    none,
                    ("", 0),
                ),
            );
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

/// Pages are being printed, and the reader has asked to quit meanwhile.
static BUSY: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);

/// Whether the reader has asked to quit since the last call, while busy.
pub fn take_quit() -> bool {
    QUIT.swap(false, Ordering::Relaxed)
}

unsafe extern "C-unwind" fn should_quit(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    const CANCEL: usize = 0;
    const NOW: usize = 1;
    if !BUSY.load(Ordering::Relaxed) {
        return NOW;
    }
    QUIT.store(true, Ordering::Relaxed);
    if let Some(ctx) = WAKE.get() {
        ctx.request_repaint();
    }
    CANCEL
}

/// Presses Cmd and a key as if on the keyboard (smoke tests).
pub fn press_key(key: char) {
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

/// Clicks in the window by way of AppKit, so that whatever lies above the
/// content gets the click first (smoke tests).
pub fn click(x: f64, y: f64) {
    let window = WINDOW.load(Ordering::Relaxed);
    if window.is_null() {
        return;
    }
    // SAFETY: on the main thread, with the window that is never released
    // before the program ends; standard selectors with correct signatures.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let number: isize = msg_send![window, windowNumber];
        let frame: Frame = msg_send![window, frame];
        let at = Point(x, frame.1 .1 - y);
        // NSEventTypeMouseMoved, LeftMouseDown, LeftMouseUp
        for (kind, pressure) in [(5usize, 0.0f32), (1, 1.0), (2, 0.0)] {
            let event: *mut AnyObject = msg_send![class!(NSEvent),
                mouseEventWithType: kind, location: at, modifierFlags: 0usize,
                timestamp: 0.0f64, windowNumber: number, context: std::ptr::null_mut::<AnyObject>(),
                eventNumber: 0isize, clickCount: 1isize, pressure: pressure];
            let _: () = msg_send![app, postEvent: event, atStart: false];
        }
    }
}

/// NSPoint and NSSize.
#[repr(C)]
#[derive(Clone, Copy)]
struct Point(f64, f64);
#[repr(C)]
#[derive(Clone, Copy)]
struct Size(f64, f64);
/// NSRect.
#[repr(C)]
#[derive(Clone, Copy)]
struct Frame(Point, Size);

// SAFETY: these are what AppKit declares: two doubles, and a pair of them.
unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
// SAFETY: as above.
unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
// SAFETY: as above.
unsafe impl Encode for Frame {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}

/// The only window.
static WINDOW: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());
/// Between the window buttons and what comes after them.
const AFTER_BUTTONS: f64 = 14.0;

/// Makes the title bar of the window of `view` as high as the row with the
/// tabs, which is drawn under it. On the main thread, once.
pub fn install_top_row(view: std::ptr::NonNull<std::ffi::c_void>) {
    extern "C-unwind" fn no(_: &AnyObject, _: Sel) -> Bool {
        Bool::NO
    }
    // SAFETY: on the main thread with a live NSView. Standard selectors with
    // correct signatures; the added method has the type "B@:" of the one in
    // NSView. The observers live as long as the program.
    unsafe {
        let view: *mut AnyObject = view.as_ptr().cast();
        let window: *mut AnyObject = msg_send![view, window];
        let Some(object) = view.as_ref().filter(|_| !window.is_null()) else {
            return;
        };
        // Otherwise a tab that is dragged takes the window with it.
        ffi::class_addMethod(
            std::ptr::from_ref(object.class()).cast_mut(),
            sel!(mouseDownCanMoveWindow),
            std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel) -> Bool, Imp>(no),
            c"B@:".as_ptr(),
        );
        // An empty toolbar is the system's own way to a higher title bar:
        // it puts the window buttons in the middle of it.
        let toolbar: *mut AnyObject = msg_send![class!(NSToolbar), alloc];
        let toolbar: *mut AnyObject = msg_send![toolbar, initWithIdentifier: &*ns("glimt")];
        let Some(toolbar) = Retained::from_raw(toolbar) else {
            return;
        };
        let _: () = msg_send![&*toolbar, setAllowsUserCustomization: false];
        let frame: Frame = msg_send![window, frame];
        let _: () = msg_send![window, setToolbar: &*toolbar];
        // NSWindowToolbarStyleUnified, NSTitlebarSeparatorStyleNone
        let _: () = msg_send![window, setToolbarStyle: 3isize];
        let _: () = msg_send![window, setTitlebarSeparatorStyle: 1isize];
        // The window keeps its size.
        let _: () = msg_send![window, setFrame: frame, display: false];
        // In full screen it would lie over the pages.
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        for (name, visible) in [
            ("NSWindowWillEnterFullScreenNotification", false),
            ("NSWindowWillExitFullScreenNotification", true),
        ] {
            let toolbar = toolbar.clone();
            let block = RcBlock::new(move |_: *mut AnyObject| {
                let _: () = msg_send![&*toolbar, setVisible: visible];
            });
            let observer: Retained<AnyObject> = msg_send![center,
                addObserverForName: &*ns(name), object: window,
                queue: std::ptr::null_mut::<AnyObject>(), usingBlock: &*block];
            std::mem::forget(observer);
        }
        WINDOW.store(window, Ordering::Relaxed);
    }
}

/// The row at the top of the window as it is now, or nothing without a
/// window (tests).
pub fn top_row() -> Option<TopRow> {
    // In full screen there are no window buttons.
    const WITHOUT: TopRow = TopRow {
        over_panel: true,
        ..TopRow::PLAIN
    };
    let window = WINDOW.load(Ordering::Relaxed);
    if window.is_null() {
        return None;
    }
    // SAFETY: as in `click`.
    unsafe {
        let mask: usize = msg_send![window, styleMask];
        // NSWindowStyleMaskFullScreen; NSWindowZoomButton
        if mask & (1 << 14) != 0 {
            return Some(WITHOUT);
        }
        let button: *mut AnyObject = msg_send![window, standardWindowButton: 2usize];
        if button.is_null() {
            return Some(WITHOUT);
        }
        let bounds: Frame = msg_send![button, bounds];
        let nowhere = std::ptr::null_mut::<AnyObject>();
        let Frame(at, size): Frame = msg_send![button, convertRect: bounds, toView: nowhere];
        let whole: Frame = msg_send![window, frame];
        // The buttons are in the middle of the row.
        let height = 2.0 * (whole.1 .1 - at.1 - size.1 / 2.0);
        Some(TopRow {
            height: (height as f32).clamp(40.0, 72.0),
            buttons: Some((at.0 + size.0 + AFTER_BUTTONS) as f32),
            over_panel: true,
        })
    }
}

/// Does what the user has chosen for a double click on a title bar.
pub fn title_double_clicked() {
    let window = WINDOW.load(Ordering::Relaxed);
    if window.is_null() {
        return;
    }
    // SAFETY: as in `click`.
    unsafe {
        let settings: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let choice: Option<Retained<NSString>> =
            msg_send![settings, stringForKey: &*ns("AppleActionOnDoubleClick")];
        let sender = std::ptr::null_mut::<AnyObject>();
        match choice.map(|c| c.to_string()).as_deref() {
            Some("None") => {}
            Some("Minimize") => {
                let _: () = msg_send![window, performMiniaturize: sender];
            }
            _ => {
                let _: () = msg_send![window, performZoom: sender];
            }
        }
    }
}

/// Folders for attachments are called this, the process id and a number.
const DROP_FOLDER: &str = "glimt-drop-";

/// winit's own methods, called first.
static ENTERED: OnceLock<Imp> = OnceLock::new();
static PERFORM: OnceLock<Imp> = OnceLock::new();
static EXITED: OnceLock<Imp> = OnceLock::new();

type Ask = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool;
type Tell = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject);

/// Lets promised files be dropped on the window of `view`. On the main
/// thread, once.
pub fn install_drops(view: std::ptr::NonNull<std::ffi::c_void>) -> Result<(), String> {
    // What a crash may have left. Not worth waiting for.
    let _ = std::thread::Builder::new().spawn(|| clean_drops(false));
    // SAFETY: on the main thread with a live NSView. The selectors are
    // standard AppKit, and the replacements have the types of the methods
    // that they replace. (winit answers `draggingEntered:` with a bool, where
    // AppKit reads an NSDragOperation; 1 is "copy" in both.)
    unsafe {
        let view: *mut AnyObject = view.as_ptr().cast();
        let window: *mut AnyObject = msg_send![view, window];
        let delegate: *mut AnyObject = msg_send![window, delegate];
        let delegate = delegate.as_ref().ok_or("the window has no delegate")?;
        let wrap = |name: Sel, new: Imp, old: &OnceLock<Imp>| {
            let method = ffi::class_getInstanceMethod(delegate.class(), name);
            if method.is_null() {
                return Err(format!("the window does not implement {name:?}"));
            }
            let before = ffi::method_setImplementation(method.cast_mut(), new);
            let _ = old.set(before.ok_or("no implementation")?);
            Ok(())
        };
        wrap(
            sel!(draggingEntered:),
            std::mem::transmute::<
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize,
                Imp,
            >(drag_entered),
            &ENTERED,
        )?;
        wrap(
            sel!(performDragOperation:),
            std::mem::transmute::<Ask, Imp>(drag_dropped),
            &PERFORM,
        )?;
        wrap(
            sel!(draggingExited:),
            std::mem::transmute::<Tell, Imp>(drag_exited),
            &EXITED,
        )?;
        // Adds to the types that winit has asked for.
        let _: () = msg_send![window, registerForDraggedTypes: &*promise_types()];
    }
    Ok(())
}

/// # Safety
/// On the main thread.
unsafe fn promise_types() -> Retained<NSArray<NSString>> {
    msg_send![class!(NSFilePromiseReceiver), readableDraggedTypes]
}

/// # Safety
/// Called by AppKit, as the others below.
unsafe extern "C-unwind" fn drag_entered(
    this: *mut AnyObject,
    cmd: Sel,
    info: *mut AnyObject,
) -> usize {
    const COPY: usize = 1;
    const GENERIC: usize = 4;
    if let Some(winit) = ENTERED.get() {
        let winit = std::mem::transmute::<Imp, Ask>(*winit);
        if winit(this, cmd, info).as_bool() {
            return COPY;
        }
    }
    let board: *mut AnyObject = msg_send![info, draggingPasteboard];
    let promised: *mut AnyObject = msg_send![board, availableTypeFromArray: &*promise_types()];
    if promised.is_null() {
        return 0;
    }
    crate::drops::hover(true);
    let allowed: usize = msg_send![info, draggingSourceOperationMask];
    if allowed & COPY != 0 {
        COPY
    } else {
        allowed & GENERIC
    }
}

unsafe extern "C-unwind" fn drag_exited(this: *mut AnyObject, cmd: Sel, info: *mut AnyObject) {
    crate::drops::hover(false);
    if let Some(winit) = EXITED.get() {
        std::mem::transmute::<Imp, Tell>(*winit)(this, cmd, info);
    }
}

unsafe extern "C-unwind" fn drag_dropped(
    this: *mut AnyObject,
    cmd: Sel,
    info: *mut AnyObject,
) -> Bool {
    crate::drops::hover(false);
    if let Some(winit) = PERFORM.get() {
        let winit = std::mem::transmute::<Imp, Ask>(*winit);
        if winit(this, cmd, info).as_bool() {
            return Bool::YES;
        }
    }
    let board: *mut AnyObject = msg_send![info, draggingPasteboard];
    match receive_promises(&promises(board)) {
        Ok(count) => Bool::new(count > 0),
        Err(e) => {
            eprintln!("glimt: could not receive what was dropped: {e}");
            Bool::NO
        }
    }
}

/// A folder of our own, gone with this value.
struct DropFolder(PathBuf);

impl DropFolder {
    fn new() -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!("{DROP_FOLDER}{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        // Fails if there is anything there already.
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for DropFolder {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("glimt: could not remove {}: {e}", self.0.display());
        }
    }
}

/// Removes folders for attachments that ended processes have left, and when
/// `closing` those of this one.
pub fn clean_drops(closing: bool) {
    extern "C" {
        fn kill(process: i32, signal: i32) -> i32;
    }
    let own = std::process::id();
    let ended = |process: u32| {
        i32::try_from(process).is_ok_and(|p| {
            // SAFETY: signal 0 only asks whether the process exists.
            p > 0 && unsafe { kill(p, 0) } != 0
        })
    };
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let process = name
            .to_str()
            .and_then(|n| n.strip_prefix(DROP_FOLDER)?.split_once('-')?.0.parse().ok());
        let ours = entry.file_type().is_ok_and(|t| t.is_dir());
        if ours && process.is_some_and(|p| ended(p) || (closing && p == own)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The files promised on the pasteboard.
///
/// # Safety
/// On the main thread, with an NSPasteboard.
unsafe fn promises(board: *mut AnyObject) -> Retained<NSArray<AnyObject>> {
    let kinds = NSArray::from_slice(&[class!(NSFilePromiseReceiver)]);
    let receivers: Option<Retained<NSArray<AnyObject>>> = msg_send![board,
        readObjectsForClasses: &*kinds, options: std::ptr::null_mut::<AnyObject>()];
    receivers.unwrap_or_default()
}

/// Asks for promised files. They arrive later, on another thread. Returns
/// their number.
///
/// # Safety
/// On the main thread, from `performDragOperation:` (AppKit insists), with
/// what [`promises`] gave.
unsafe fn receive_promises(receivers: &NSArray<AnyObject>) -> Result<usize, String> {
    let queue: Retained<AnyObject> = msg_send![class!(NSOperationQueue), new];
    let options: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
    for receiver in receivers.iter() {
        // One each, as two attachments may have the same name. The block
        // keeps it, and AppKit keeps the block until the last file is there.
        let folder = DropFolder::new().map_err(|e| e.to_string())?;
        let url = NSURL::fileURLWithPath(&ns(&folder.0.to_string_lossy()));
        let reader = RcBlock::new(move |file: *mut NSURL, error: *mut AnyObject| {
            let file = file.as_ref().and_then(|f| f.path());
            let file = file.map(|f| PathBuf::from(f.to_string()));
            let contents = if error.is_null() {
                read_promised(&folder, file.as_deref())
            } else {
                let text: Retained<NSString> = msg_send![error, localizedDescription];
                Err(text.to_string())
            };
            let name = file.as_deref().and_then(Path::file_name);
            let name = name.map(|n| n.to_string_lossy()).unwrap_or_default();
            crate::drops::arrive(vec![Incoming::Attachment {
                name: crate::drops::shown_name(&name),
                contents,
            }]);
        });
        let _: () = msg_send![&*receiver, receivePromisedFilesAtDestination: &*url,
            options: &*options, operationQueue: &*queue, reader: &*reader];
    }
    Ok(receivers.len())
}

/// Reads a file that another program has written in `folder`, and removes it.
fn read_promised(folder: &DropFolder, file: Option<&Path>) -> Result<Vec<u8>, String> {
    let file = file.ok_or("no file")?;
    if !file.starts_with(&folder.0) {
        return Err("written somewhere else".into());
    }
    let info = std::fs::symlink_metadata(file).map_err(|e| e.to_string())?;
    if !info.is_file() || info.len() > crate::drops::LARGEST {
        return Err("not a file, or too large".into());
    }
    let contents = std::fs::read(file).map_err(|e| e.to_string());
    let _ = std::fs::remove_file(file);
    contents
}

/// The file that [`rehearse_drop`] promises, and the pasteboard it is on.
static PROMISED: OnceLock<PathBuf> = OnceLock::new();
static BOARD: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());

objc2::define_class!(
    // SAFETY: NSObject has no rules for its subclasses, and this has no state.
    #[unsafe(super(objc2::runtime::NSObject))]
    #[name = "GlimtRehearsal"]
    struct Rehearsal;

    /// The drag, as AppKit describes it to the window.
    impl Rehearsal {
        #[unsafe(method(draggingPasteboard))]
        fn board(&self) -> *mut AnyObject {
            BOARD.load(Ordering::Relaxed)
        }

        #[unsafe(method(draggingSourceOperationMask))]
        fn allowed(&self) -> usize {
            1
        }
    }

    /// The mail program, and AppKit's NSFilePromiseReceiver.
    impl Rehearsal {
        #[unsafe(method_id(filePromiseProvider:fileNameForType:))]
        fn name(&self, _: &AnyObject, _: &NSString) -> Retained<NSString> {
            let name = PROMISED.get().and_then(|p| p.file_name());
            ns(&name.unwrap_or_default().to_string_lossy())
        }

        /// Required, but only called during a drag with the mouse.
        #[unsafe(method(filePromiseProvider:writePromiseToURL:completionHandler:))]
        fn unused(&self, _: &AnyObject, _: &NSURL, done: &DynBlock<dyn Fn(*mut AnyObject)>) {
            done.call((std::ptr::null_mut(),));
        }

        #[unsafe(method(receivePromisedFilesAtDestination:options:operationQueue:reader:))]
        fn write(
            &self,
            folder: &NSURL,
            _: &AnyObject,
            _: &AnyObject,
            reader: &DynBlock<dyn Fn(*mut NSURL, *mut AnyObject)>,
        ) {
            let (Some(from), Some(folder)) = (PROMISED.get(), folder.path()) else {
                return;
            };
            let to = Path::new(&folder.to_string()).join(from.file_name().unwrap_or_default());
            if let Err(e) = std::fs::copy(from, &to) {
                eprintln!("glimt: rehearsed drop: {e}");
            }
            let url = NSURL::fileURLWithPath(&ns(&to.to_string_lossy()));
            reader.call((Retained::as_ptr(&url).cast_mut(), std::ptr::null_mut()));
        }
    }
);

/// Drops `file` on the window much as a mail program does (smoke tests).
/// AppKit only hands over promised files during a drag with the mouse, so
/// that one step is played by [`Rehearsal`].
pub fn rehearse_drop(file: &Path) -> Result<(), String> {
    let _ = PROMISED.set(file.to_path_buf());
    // SAFETY: on the main thread, standard selectors with correct
    // signatures. The objects are kept until the process ends, as the
    // provider and the pasteboard do not keep their delegate.
    unsafe {
        let source: Retained<Rehearsal> = msg_send![Rehearsal::class(), new];
        let source = Retained::into_raw(source).cast::<AnyObject>();
        let provider: *mut AnyObject = msg_send![class!(NSFilePromiseProvider), alloc];
        let provider: *mut AnyObject =
            msg_send![provider, initWithFileType: &*ns("com.adobe.pdf"), delegate: source];
        let provider = provider.as_ref().ok_or("no provider")?;
        let board: Retained<AnyObject> = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
        let written: bool = msg_send![&*board, writeObjects: &*NSArray::from_slice(&[provider])];
        if !written {
            return Err("nothing on the pasteboard".into());
        }
        let board = Retained::into_raw(board);
        BOARD.store(board, Ordering::Relaxed);
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let windows: Retained<AnyObject> = msg_send![app, windows];
        let window: *mut AnyObject = msg_send![&*windows, firstObject];
        let delegate: *mut AnyObject = msg_send![window, delegate];
        let entered: bool = msg_send![delegate, draggingEntered: source];
        let hovering = crate::drops::hovering();
        let _: () = msg_send![delegate, draggingExited: source];
        let found = promises(board).len();
        let source = source.as_ref().ok_or("no source")?;
        let received = receive_promises(&NSArray::from_slice(&[source]))?;
        println!(
            "rehearsed_drop entered={entered} hovering={hovering} promised={found} received={received}"
        );
    }
    Ok(())
}

/// NSRange.
#[repr(C)]
#[derive(Clone, Copy)]
struct Span {
    from: usize,
    count: usize,
}

// SAFETY: this is what Foundation declares.
unsafe impl Encode for Span {
    const ENCODING: Encoding = Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]);
}
// SAFETY: as above.
unsafe impl RefEncode for Span {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

/// CGContext, which is only used through pointers.
#[repr(C)]
struct Canvas([u8; 0]);

// SAFETY: this is how AppKit names the type.
unsafe impl RefEncode for Canvas {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGContext", &[]));
}

type Free = unsafe extern "C" fn(*mut c_void, *const c_void, usize);

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    static kCGColorSpaceSRGB: *const NSString;
    fn CGColorSpaceCreateWithName(name: *const NSString) -> *mut c_void;
    fn CGColorSpaceCreateDeviceGray() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGDataProviderCreateWithData(
        info: *mut c_void,
        data: *const c_void,
        size: usize,
        free: Free,
    ) -> *mut c_void;
    fn CGDataProviderRelease(provider: *mut c_void);
    fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: *mut c_void,
        info: u32,
        provider: *mut c_void,
        decode: *const f64,
        interpolate: bool,
        intent: i32,
    ) -> *mut c_void;
    fn CGImageRelease(image: *mut c_void);
    fn CGContextDrawImage(canvas: *mut Canvas, area: Frame, image: *mut c_void);
    fn CGContextSetShouldAntialias(canvas: *mut Canvas, on: bool);
}

/// What is being printed. One at a time.
static JOB: Mutex<Option<Arc<Job>>> = Mutex::new(None);

fn job() -> Option<Arc<Job>> {
    JOB.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Opens the print panel over the window, for `job`. On the main thread. The
/// pages are then printed on another one, which AppKit starts.
pub fn print(job: &Arc<Job>) -> Result<(), String> {
    let window = WINDOW.load(Ordering::Relaxed);
    if window.is_null() {
        return Err("no window".into());
    }
    let class = pages_class().ok_or("the class exists already")?;
    // SAFETY: on the main thread, standard selectors with correct signatures.
    // The operation keeps the view, and AppKit the operation, until it is
    // done.
    unsafe {
        let shared: *mut AnyObject = msg_send![class!(NSPrintInfo), sharedPrintInfo];
        let info: Retained<AnyObject> = msg_send![shared, copy];
        // The pages find their own place on the paper.
        let _: () = msg_send![&*info, setLeftMargin: 0.0f64];
        let _: () = msg_send![&*info, setRightMargin: 0.0f64];
        let _: () = msg_send![&*info, setTopMargin: 0.0f64];
        let _: () = msg_send![&*info, setBottomMargin: 0.0f64];
        let _: () = msg_send![&*info, setHorizontallyCentered: false];
        let _: () = msg_send![&*info, setVerticallyCentered: false];
        // NSPaperOrientationLandscape
        let _: () = msg_send![&*info, setOrientation: isize::from(job.wide)];
        if let Some(file) = &job.output {
            let url = NSURL::fileURLWithPath(&ns(&file.to_string_lossy()));
            let settings: Retained<AnyObject> = msg_send![&*info, dictionary];
            let _: () = msg_send![&*info, setJobDisposition: &*ns("NSPrintSaveJob")];
            let _: () = msg_send![&*settings, setObject: &*url,
                forKey: &*ns("NSJobSavingURL")];
        }
        let size: Size = msg_send![&*info, paperSize];
        let view: *mut AnyObject = msg_send![class, alloc];
        let view: *mut AnyObject = msg_send![view, initWithFrame: Frame(Point(0.0, 0.0), size)];
        let view = Retained::from_raw(view).ok_or("no view")?;
        let operation: Retained<AnyObject> = msg_send![class!(NSPrintOperation),
            printOperationWithView: &*view, printInfo: &*info];
        // Queues and print servers show the name, and may keep it.
        let _: () = msg_send![&*operation, setJobTitle: &*ns(&strings::PRINT_JOB)];
        let _: () = msg_send![&*operation, setCanSpawnSeparateThread: true];
        // The window says how far it has come.
        let _: () = msg_send![&*operation, setShowsProgressPanel: false];
        let _: () = msg_send![&*operation, setShowsPrintPanel: job.output.is_none()];
        // Copies, pages, paper size, orientation and preview. Not scaling,
        // which the pages would not follow.
        const OPTIONS: usize = 1 | 1 << 1 | 1 << 2 | 1 << 3 | 1 << 17;
        let panel: Retained<AnyObject> = msg_send![&*operation, printPanel];
        let _: () = msg_send![&*panel, setOptions: OPTIONS];
        *JOB.lock().unwrap_or_else(PoisonError::into_inner) = Some(job.clone());
        BUSY.store(true, Ordering::Relaxed);
        let _: () = msg_send![&*operation, runOperationModalForWindow: window,
            delegate: &*view, didRunSelector: sel!(glimtPrinted:success:contextInfo:),
            contextInfo: std::ptr::null_mut::<c_void>()];
    }
    Ok(())
}

/// The view that draws the pages.
fn pages_class() -> Option<&'static AnyClass> {
    static CLASS: OnceLock<Option<&'static AnyClass>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let mut class = ClassBuilder::new(c"GlimtPages", class!(NSView))?;
        // SAFETY: the functions have the types of the methods in NSView, and
        // the last that of a `didRunSelector`.
        unsafe {
            class.add_method(
                sel!(knowsPageRange:),
                knows_pages as extern "C-unwind" fn(_, _, _) -> _,
            );
            class.add_method(
                sel!(locationOfPrintRect:),
                page_corner as extern "C-unwind" fn(_, _, _) -> _,
            );
            class.add_method(
                sel!(rectForPage:),
                page_area as extern "C-unwind" fn(_, _, _) -> _,
            );
            class.add_method(sel!(drawRect:), draw_page as extern "C-unwind" fn(_, _, _));
            class.add_method(
                sel!(glimtPrinted:success:contextInfo:),
                printed as extern "C-unwind" fn(_, _, _, _, _),
            );
        }
        Some(class.register())
    })
}

/// The operation that asks, and its settings.
///
/// # Safety
/// Only while AppKit prints, on the thread that it does so on.
unsafe fn operation() -> Option<(Retained<AnyObject>, Retained<AnyObject>)> {
    let operation: Option<Retained<AnyObject>> =
        msg_send![class!(NSPrintOperation), currentOperation];
    let operation = operation?;
    let info: Option<Retained<AnyObject>> = msg_send![&*operation, printInfo];
    Some((operation, info?))
}

/// The paper as it is chosen now.
fn paper() -> Option<Size> {
    // SAFETY: called when AppKit asks. Standard selectors with correct
    // signatures.
    unsafe { operation().map(|(_, info)| msg_send![&*info, paperSize]) }
}

extern "C-unwind" fn knows_pages(view: &AnyObject, _: Sel, pages: *mut Span) -> Bool {
    let (Some(job), Some(paper)) = (job(), paper()) else {
        return Bool::NO;
    };
    // SAFETY: AppKit gives a valid pointer. The view is ours, and nobody else
    // uses it now.
    unsafe {
        let _: () = msg_send![view, setFrameSize: paper];
        pages.write(Span {
            from: 1,
            count: job.pages,
        });
    }
    Bool::YES
}

/// Every page is in the same place; which one it is, the operation knows.
extern "C-unwind" fn page_area(_: &AnyObject, _: Sel, _: isize) -> Frame {
    Frame(Point(0.0, 0.0), paper().unwrap_or(Size(0.0, 0.0)))
}

/// The corner of the paper. AppKit would add the margins of the printer, which
/// the pages already keep.
extern "C-unwind" fn page_corner(_: &AnyObject, _: Sel, _: Frame) -> Point {
    Point(0.0, 0.0)
}

extern "C-unwind" fn draw_page(_: &AnyObject, _: Sel, _: Frame) {
    // Never unwind into AppKit.
    let _ = std::panic::catch_unwind(|| {
        // SAFETY: called by AppKit. Standard selectors with correct
        // signatures; the canvas is that of the page.
        unsafe {
            let (Some(job), Some((operation, info))) = (job(), operation()) else {
                return;
            };
            let page: isize = msg_send![&*operation, currentPage];
            let Some(page) = usize::try_from(page).ok().and_then(|p| p.checked_sub(1)) else {
                return;
            };
            let quality: isize = msg_send![&*operation, preferredRenderingQuality];
            let detail = if quality == 0 {
                Detail::Paper(None)
            } else {
                Detail::Preview
            };
            if detail != Detail::Preview {
                if job.is_cancelled() {
                    let _: () = msg_send![&*info, setJobDisposition: &*ns("NSPrintCancelJob")];
                    return;
                }
                let range: Span = msg_send![&*operation, pageRange];
                job.set_phase(Phase::Printing {
                    page: job.count_page(),
                    of: range.count.min(job.pages),
                });
            }
            let context: *mut AnyObject = msg_send![class!(NSGraphicsContext), currentContext];
            let canvas: *mut Canvas = msg_send![context, CGContext];
            if canvas.is_null() {
                return;
            }
            let paper: Size = msg_send![&*info, paperSize];
            let room: Frame = msg_send![&*info, imageablePageBounds];
            // From the lower left corner of the paper to the upper left of
            // where the printer can print.
            let (left, top) = (room.0 .0, room.0 .1 + room.1 .1);
            let room = PageSize {
                width: room.1 .0.min(paper.0) as f32,
                height: room.1 .1.min(paper.1) as f32,
            };
            CGContextSetShouldAntialias(canvas, false);
            let _ = job.draw(page, room, detail, |strip| {
                let (l, t, r, b) = strip.area;
                let corner = Point(left + f64::from(l), top - f64::from(b));
                let area = Frame(corner, Size(f64::from(r - l), f64::from(b - t)));
                put(canvas, area, strip);
                Ok(())
            });
        }
    });
}

/// # Safety
/// With a live canvas.
unsafe fn put(canvas: *mut Canvas, area: Frame, strip: Strip) {
    unsafe extern "C" fn free(owner: *mut c_void, _: *const c_void, _: usize) {
        // SAFETY: the box made below. The system calls this once.
        drop(unsafe { Box::from_raw(owner.cast::<Vec<u8>>()) });
    }
    let (width, height) = (strip.width as usize, strip.height as usize);
    let channels = if strip.grey { 1 } else { 3 };
    // The system may keep the picture until the page is done.
    let pixels = Box::new(strip.pixels);
    let (data, size) = (pixels.as_ptr().cast::<c_void>(), pixels.len());
    let provider = CGDataProviderCreateWithData(Box::into_raw(pixels).cast(), data, size, free);
    let space = if strip.grey {
        CGColorSpaceCreateDeviceGray()
    } else {
        CGColorSpaceCreateWithName(kCGColorSpaceSRGB)
    };
    let image = CGImageCreate(
        width,
        height,
        8,
        8 * channels,
        width * channels,
        space,
        0,
        provider,
        std::ptr::null(),
        true,
        0,
    );
    if !image.is_null() {
        CGContextDrawImage(canvas, area, image);
        CGImageRelease(image);
    }
    CGColorSpaceRelease(space);
    CGDataProviderRelease(provider);
}

/// The panel was closed without printing, or all has been handed over.
extern "C-unwind" fn printed(
    _: &AnyObject,
    _: Sel,
    _: *mut AnyObject,
    success: Bool,
    _: *mut c_void,
) {
    let job = JOB.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some(job) = job else { return };
    // Before any page: the reader changed their mind.
    let failed = !success.as_bool() && matches!(job.phase(), Phase::Printing { .. });
    let result = if failed && !job.is_cancelled() {
        Err("the system stopped it".into())
    } else {
        Ok(())
    };
    job.set_phase(Phase::Ended(result));
    BUSY.store(false, Ordering::Relaxed);
    // A window that is hidden does not get to know that the reader has quit.
    if take_quit() {
        // SAFETY: on the main thread, standard selectors.
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, terminate: std::ptr::null_mut::<AnyObject>()];
        }
    }
}
