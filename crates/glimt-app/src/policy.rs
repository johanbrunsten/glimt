//! What an organisation has turned off for its computers. It can only make
//! Glimt stricter: a value that is missing, or not zero, changes nothing.
//!
//! Windows: DWORD values in `HKLM\SOFTWARE\Policies\Glimt`. macOS: managed
//! preferences (MDM) for the program's identifier. The names are the same.

/// What the reader cannot turn on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Locks {
    /// Copied text on the reader's other devices.
    pub share: bool,
    pub recent: bool,
    pub places: bool,
    pub reopen: bool,
    pub bookmarks: bool,
    pub print: bool,
}

const SHARE: &str = "ShareCopiedText";
const RECENT: &str = "RecentFiles";
const PLACES: &str = "ReadingPositions";
const REOPEN: &str = "ReopenTabs";
const BOOKMARKS: &str = "Bookmarks";
const PRINT: &str = "Print";

pub fn locks() -> Locks {
    // Smoke tests can add locks, but nothing outside can remove one.
    let rehearsed = std::env::var("GLIMT_SMOKE_LOCK").unwrap_or_default();
    let locked = |name| rehearsed.split(',').any(|n| n == name) || is_off(name, own(name));
    Locks {
        share: locked(SHARE) || system_forbids_sharing(),
        recent: locked(RECENT),
        places: locked(PLACES),
        reopen: locked(REOPEN),
        bookmarks: locked(BOOKMARKS),
        print: locked(PRINT),
    }
}

/// What cannot be read counts as turned off.
fn is_off(name: &str, value: Result<Option<bool>, String>) -> bool {
    match value {
        Ok(value) => value == Some(false),
        Err(e) => {
            eprintln!("glimt: the policy {name} cannot be read: {e}");
            true
        }
    }
}

#[cfg(windows)]
fn own(name: &str) -> Result<Option<bool>, String> {
    registry(r"SOFTWARE\Policies\Glimt", name)
}

#[cfg(target_os = "macos")]
fn own(name: &str) -> Result<Option<bool>, String> {
    crate::macos_open::managed(name)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn own(_: &str) -> Result<Option<bool>, String> {
    Ok(None)
}

/// Windows' own policy for its clipboard. On macOS the system does not share
/// when Handoff is turned off, whatever a program asks for.
fn system_forbids_sharing() -> bool {
    #[cfg(windows)]
    {
        const NAME: &str = "AllowCrossDeviceClipboard";
        is_off(
            NAME,
            registry(r"SOFTWARE\Policies\Microsoft\Windows\System", NAME),
        )
    }
    #[cfg(not(windows))]
    false
}

#[cfg(windows)]
fn registry(key: &str, name: &str) -> Result<Option<bool>, String> {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            root: *mut c_void,
            key: *const u16,
            name: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut u32,
            size: *mut u32,
        ) -> u32;
    }
    /// The number that stands for it, with its sign extended.
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x10;
    const ERROR_FILE_NOT_FOUND: u32 = 2;

    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(key), wide(name));
    let (mut data, mut size) = (0u32, 4u32);
    // SAFETY: both strings end with a zero and live through the call, and
    // `size` is that of `data`. The kind may be null.
    let result = unsafe {
        RegGetValueW(
            std::ptr::without_provenance_mut(HKEY_LOCAL_MACHINE as usize),
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            &mut data,
            &mut size,
        )
    };
    match result {
        0 => Ok(Some(data != 0)),
        ERROR_FILE_NOT_FOUND => Ok(None),
        error => Err(format!("error {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_answer_leaves_the_choice_to_the_reader() {
        assert!(!is_off("a", Ok(None)));
        assert!(!is_off("a", Ok(Some(true))));
        assert!(is_off("a", Ok(Some(false))));
        assert!(is_off("a", Err("wrong type".into())));
    }

    #[test]
    fn nothing_is_locked_where_there_are_no_policies() {
        assert_eq!(own("NoSuchValueInAnyPolicy"), Ok(None));
    }
}
