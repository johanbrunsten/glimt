//! Protection against the system passing on what Glimt has read (D-033).
//! Glimt has no code that uses the network; this is the second lock.

/// Called first of all, before anything has been read.
pub fn protect() {
    #[cfg(windows)]
    let rehearsal = std::env::var("GLIMT_SMOKE_CRASH").ok();
    #[cfg(windows)]
    if rehearsal.as_deref() == Some("bare") {
        crash_reports::crash("fault");
    }

    #[cfg(target_os = "macos")]
    if let Err(e) = network::forbid() {
        eprintln!("glimt: the network could not be blocked: {e}");
    }
    #[cfg(windows)]
    if let Err(e) = crash_reports::limit() {
        eprintln!("glimt: crash reports could not be limited: {e}");
    }

    #[cfg(windows)]
    if let Some(kind) = rehearsal {
        crash_reports::crash(&kind);
    }
}

#[cfg(target_os = "macos")]
mod network {
    use std::ffi::{c_char, c_int, CStr};
    use std::ptr::{null, null_mut};

    /// All but the network. The profiles Apple has names for ("no-network")
    /// end the process on macOS 27.
    ///
    /// The exception is the print service of this computer (D-040). It is a
    /// file, not an address, and is only used once the reader prints.
    const PROFILE: &CStr = c"(version 1)(allow default)(deny network*)\
        (allow network-outbound (literal \"/private/var/run/cupsd\"))";

    // In libSystem. Not in Apple's headers, but what browsers use for this.
    extern "C" {
        fn sandbox_init_with_parameters(
            profile: *const c_char,
            flags: u64,
            parameters: *const *const c_char,
            error: *mut *mut c_char,
        ) -> c_int;
        fn sandbox_free_error(error: *mut c_char);
    }

    /// The system refuses this process the network from now on. It cannot be
    /// undone. Programs that the system starts for us, such as the browser,
    /// are not affected.
    pub fn forbid() -> Result<(), String> {
        let parameters = [null()];
        let mut error = null_mut();
        // SAFETY: the profile ends with a zero, the list of parameters with
        // null, and `error` is a valid place for a pointer.
        let result = unsafe {
            sandbox_init_with_parameters(PROFILE.as_ptr(), 0, parameters.as_ptr(), &mut error)
        };
        if result == 0 {
            return Ok(());
        }
        if error.is_null() {
            return Err(format!("error {result}"));
        }
        // SAFETY: on failure this is a string that we are to free.
        unsafe {
            let text = CStr::from_ptr(error).to_string_lossy().into_owned();
            sandbox_free_error(error);
            Err(text)
        }
    }
}

#[cfg(windows)]
mod crash_reports {
    use std::ffi::c_void;

    type Filter = unsafe extern "system" fn(*const c_void) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetUnhandledExceptionFilter(filter: Option<Filter>) -> Option<Filter>;
    }
    #[link(name = "wer")]
    extern "system" {
        fn WerSetFlags(flags: u32) -> i32;
    }
    const EXCEPTION_EXECUTE_HANDLER: i32 = 1;
    const WER_FAULT_REPORTING_FLAG_NOHEAP: u32 = 1;

    /// Ends the process, instead of Windows Error Reporting taking over.
    unsafe extern "system" fn end(_: *const c_void) -> i32 {
        EXCEPTION_EXECUTE_HANDLER
    }

    /// No report about most crashes. The few kinds that go straight to
    /// Windows (`abort`, damaged heap) get one without the heap, which is
    /// where documents are.
    pub fn limit() -> Result<(), String> {
        // SAFETY: `end` has the right signature and touches nothing.
        unsafe { SetUnhandledExceptionFilter(Some(end)) };
        // SAFETY: takes a number only.
        let result = unsafe { WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP) };
        if result < 0 {
            return Err(format!("WerSetFlags: {result:#x}"));
        }
        Ok(())
    }

    /// For CI, which looks for reports afterwards.
    pub fn crash(kind: &str) {
        match kind {
            // SAFETY: none. Reading here is what is to go wrong.
            "fault" => unsafe {
                std::ptr::read_volatile(std::ptr::without_provenance::<u8>(8));
            },
            "abort" => std::process::abort(),
            _ => {}
        }
    }
}
