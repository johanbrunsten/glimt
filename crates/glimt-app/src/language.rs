//! The language of the interface (D-035): what the reader has chosen, else
//! the first of the system's languages that Glimt has, else English.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Swedish,
    English,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::Swedish, Self::English];

    /// As in the settings file and in the tags of the systems.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Swedish => "sv",
            Self::English => "en",
        }
    }

    /// What it calls itself, so that it can be found by who reads only that.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Swedish => "Svenska",
            Self::English => "English",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.code() == code)
    }

    /// `tags` are such as "sv-SE", the most wanted first.
    fn preferred<S: AsRef<str>>(tags: impl IntoIterator<Item = S>) -> Self {
        let mut known = tags.into_iter().filter_map(|tag| {
            let code = tag.as_ref().split(['-', '_']).next()?;
            Self::from_code(&code.to_ascii_lowercase())
        });
        known.next().unwrap_or(Self::English)
    }

    pub fn of_system() -> Self {
        Self::preferred(system_languages())
    }
}

#[cfg(not(test))]
mod now {
    use super::Language;
    use std::sync::atomic::{AtomicBool, Ordering};

    static ENGLISH: AtomicBool = AtomicBool::new(false);

    pub fn current() -> Language {
        if ENGLISH.load(Ordering::Relaxed) {
            Language::English
        } else {
            Language::Swedish
        }
    }

    pub fn set(language: Language) {
        ENGLISH.store(language == Language::English, Ordering::Relaxed);
    }
}

/// Tests run at the same time, so each has its own, at first Swedish.
#[cfg(test)]
mod now {
    use super::Language;
    use std::cell::Cell;

    thread_local!(static NOW: Cell<Language> = const { Cell::new(Language::Swedish) });

    pub fn current() -> Language {
        NOW.get()
    }

    pub fn set(language: Language) {
        NOW.set(language);
    }
}

pub use now::current;

/// Shows everything in `chosen` from now on. `None` follows the system.
pub fn choose(chosen: Option<Language>) {
    now::set(chosen.unwrap_or_else(Language::of_system));
}

#[cfg(target_os = "macos")]
fn system_languages() -> Vec<String> {
    crate::macos_open::languages()
}

#[cfg(windows)]
fn system_languages() -> Vec<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserPreferredUILanguages(
            flags: u32,
            count: *mut u32,
            names: *mut u16,
            size: *mut u32,
        ) -> i32;
    }
    const MUI_LANGUAGE_NAME: u32 = 0x8;
    let mut names = [0u16; 512];
    let (mut count, mut size) = (0u32, names.len() as u32);
    // SAFETY: `size` is the room in `names`, in characters, and all three live
    // through the call.
    let ok = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut size)
    };
    if ok == 0 {
        return Vec::new();
    }
    // Each ends with a zero, and the list with one more.
    let names = names.split(|c| *c == 0).take_while(|n| !n.is_empty());
    names.map(String::from_utf16_lossy).collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_languages() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_known_language_of_the_system_is_used() {
        for (tags, wanted) in [
            (&["sv-SE"][..], Language::Swedish),
            (&["sv"], Language::Swedish),
            (&["en-SE", "sv-SE"], Language::English),
            (&["nb-NO", "SV_FI", "en-GB"], Language::Swedish),
            (&["de-DE"], Language::English),
            // Not Swedish, though it begins alike.
            (&["svx"], Language::English),
            (&[], Language::English),
        ] {
            assert_eq!(Language::preferred(tags), wanted, "{tags:?}");
        }
    }

    #[test]
    fn the_system_tells_its_languages() {
        if cfg!(any(windows, target_os = "macos")) {
            let tags = system_languages();
            assert!(
                !tags.is_empty() && tags.iter().all(|t| t.len() >= 2),
                "{tags:?}"
            );
        }
    }
}
