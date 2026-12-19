//! Cancelling a job that another thread is running.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

type Hook = Box<dyn Fn() + Send>;

/// Shared between the thread doing a job and the one that may cancel it.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<Inner>);

#[derive(Default)]
struct Inner {
    cancelled: AtomicBool,
    hook: Mutex<Option<Hook>>,
}

impl CancelToken {
    /// Asks the job to stop. Returns at once.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        if let Some(hook) = &*self.hook() {
            hook();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    /// Runs `job` with `hook` installed. `hook` is called by `cancel`, or
    /// here if that has already happened, and never after `job` is done.
    pub fn with_hook<T>(&self, hook: impl Fn() + Send + 'static, job: impl FnOnce() -> T) -> T {
        struct Uninstall<'a>(&'a CancelToken);
        impl Drop for Uninstall<'_> {
            fn drop(&mut self) {
                *self.0.hook() = None;
            }
        }
        *self.hook() = Some(Box::new(hook));
        let _uninstall = Uninstall(self);
        if self.is_cancelled() {
            if let Some(hook) = &*self.hook() {
                hook();
            }
        }
        job()
    }

    fn hook(&self) -> MutexGuard<'_, Option<Hook>> {
        self.0.hook.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn hook_runs_only_during_the_job() {
        let calls = Arc::new(AtomicUsize::new(0));
        let hook = || {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
            }
        };
        let token = CancelToken::default();
        token.with_hook(hook(), || {});
        token.cancel();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        // Cancelled before the job started.
        token.with_hook(hook(), || assert_eq!(calls.load(Ordering::SeqCst), 1));
        // Cancelled while it runs.
        let token = CancelToken::default();
        token.with_hook(hook(), || token.cancel());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
