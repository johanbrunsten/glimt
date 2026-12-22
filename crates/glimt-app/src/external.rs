//! Addresses outside the document. Only a few kinds may be opened, and only
//! after the reader has seen the whole address and agreed.

/// A web or mail address that is safe to hand to the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address(String);

impl Address {
    /// `None` if addresses of this kind are never opened.
    pub fn new(uri: &str) -> Option<Self> {
        let (scheme, rest) = uri.split_once(':')?;
        let scheme = scheme.to_ascii_lowercase();
        let rest_ok = match scheme.as_str() {
            "http" | "https" => rest.strip_prefix("//").is_some_and(|r| {
                // Something that can be a host must follow.
                r.starts_with(|c: char| c.is_alphanumeric() || c == '[')
            }),
            "mailto" => !rest.is_empty(),
            _ => false,
        };
        // Everything unusual is encoded, so that what is shown is what is
        // opened: no invisible or right-to-left characters, no spaces or
        // quotes that a command line could split at.
        rest_ok.then(|| {
            let mut out = scheme + ":";
            for byte in rest.bytes() {
                match byte {
                    b'!' | b'#'..=b';' | b'=' | b'?'..=b'[' | b']' | b'_' | b'a'..=b'z' | b'~' => {
                        out.push(char::from(byte));
                    }
                    _ => out.push_str(&format!("%{byte:02X}")),
                }
            }
            Self(out)
        })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Opens the address in the system's browser or mail program.
#[cfg(target_os = "macos")]
pub fn open(address: &Address) -> Result<(), String> {
    crate::macos_open::open_url(address.as_str())
}

#[cfg(windows)]
pub fn open(address: &Address) -> Result<(), String> {
    use std::ffi::c_void;
    use std::ptr::null;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            window: *const c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    const SW_SHOWNORMAL: i32 = 1;

    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (operation, file) = (wide("open"), wide(address.as_str()));
    // SAFETY: both strings end with a zero and live through the call; the
    // other pointers may be null.
    let result = unsafe {
        ShellExecuteW(
            null(),
            operation.as_ptr(),
            file.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    // Documented: greater than 32 means success.
    if result > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW: {result}"))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn open(_: &Address) -> Result<(), String> {
    Err("not supported on this system".into())
}

/// Whether the user has asked the system for less motion.
#[cfg(target_os = "macos")]
pub fn reduced_motion() -> bool {
    crate::macos_open::reduced_motion()
}

#[cfg(windows)]
pub fn reduced_motion() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(action: u32, size: u32, value: *mut i32, change: u32) -> i32;
    }
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    let mut on = 1;
    // SAFETY: this action writes one BOOL to `value`, which lives through
    // the call.
    let known = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on, 0) };
    known != 0 && on == 0
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn reduced_motion() -> bool {
    false
}

/// Whether no other Glimt of this user is running. macOS never starts a
/// second one from the Finder; Windows starts one for each opened file.
#[cfg(windows)]
pub fn first_instance() -> bool {
    use std::ffi::c_void;
    use std::ptr::null;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attributes: *const c_void, owner: i32, name: *const u16) -> *mut c_void;
    }
    const ERROR_ALREADY_EXISTS: i32 = 183;

    let name: Vec<u16> = "Local\\Glimt-settings\0".encode_utf16().collect();
    // SAFETY: the name ends with a zero and lives through the call. The
    // handle is never closed on purpose: the system does when Glimt ends.
    let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    let error = std::io::Error::last_os_error().raw_os_error();
    handle.is_null() || error != Some(ERROR_ALREADY_EXISTS)
}

#[cfg(not(windows))]
pub fn first_instance() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(uri: &str) -> Option<String> {
        Address::new(uri).map(|a| a.0)
    }

    #[test]
    fn web_and_mail_only() {
        for ok in [
            "https://example.com/a?b=1&c=%20#d",
            "http://[::1]:80/",
            "mailto:nn@example.com?subject=Hej",
        ] {
            assert_eq!(shown(ok).as_deref(), Some(ok));
        }
        assert_eq!(shown("HTTPS://x.se").as_deref(), Some("https://x.se"));
        for bad in [
            "file:///etc/passwd",
            "file://www.example.com",
            "javascript:alert(1)",
            "ftp://example.com",
            "ms-settings:",
            "\\\\server\\share",
            "C:\\Windows\\System32\\calc.exe",
            " https://example.com",
            "https:example.com",
            "https://",
            "https:///x",
            "mailto:",
            "www.example.com",
            "",
        ] {
            assert_eq!(shown(bad), None, "{bad}");
        }
    }

    #[test]
    fn nothing_is_hidden() {
        assert_eq!(
            shown("https://x.se/\u{202e}a b\"\n<å>\\").as_deref(),
            Some("https://x.se/%E2%80%AEa%20b%22%0A%3C%C3%A5%3E%5C")
        );
    }
}
