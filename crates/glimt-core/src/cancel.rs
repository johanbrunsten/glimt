//! Cancelling a job that another thread is running, or that takes too long.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

type Hook = Box<dyn Fn() + Send>;

/// Shared between the thread doing a job and the one that may cancel it.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<Inner>);

#[derive(Default)]
struct Inner {
    cancelled: AtomicBool,
    expired: AtomicBool,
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

    /// Whether the job was stopped by [`with_limit`](Self::with_limit).
    pub fn is_expired(&self) -> bool {
        self.0.expired.load(Ordering::SeqCst)
    }

    /// Runs `job`, and the hook installed in it once `limit` has passed.
    pub fn with_limit<T>(&self, limit: Duration, job: impl FnOnce() -> T) -> T {
        let _entry = TIMER.add(Instant::now() + limit, self);
        job()
    }

    fn expire(&self) {
        self.0.expired.store(true, Ordering::SeqCst);
        if let Some(hook) = &*self.hook() {
            hook();
        }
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

/// Stops jobs that take too long. One thread for the whole program, started
/// with the first job; it never calls the engine.
static TIMER: Timer = Timer {
    state: Mutex::new(TimerState {
        jobs: Vec::new(),
        started: false,
        next_id: 0,
    }),
    changed: Condvar::new(),
};

struct Timer {
    state: Mutex<TimerState>,
    changed: Condvar,
}

struct TimerState {
    jobs: Vec<(u64, Instant, CancelToken)>,
    started: bool,
    next_id: u64,
}

/// A job that is being timed.
struct Entry(u64);

impl Drop for Entry {
    fn drop(&mut self) {
        TIMER.lock().jobs.retain(|(id, ..)| *id != self.0);
    }
}

impl Timer {
    fn lock(&self) -> MutexGuard<'_, TimerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&'static self, deadline: Instant, token: &CancelToken) -> Entry {
        let mut state = self.lock();
        if !state.started {
            // Without the thread jobs have no limit, which is no disaster.
            state.started = std::thread::Builder::new()
                .name("glimt-timer".into())
                .spawn(|| self.run())
                .is_ok();
        }
        let id = state.next_id;
        state.next_id += 1;
        // The thread wakes for the earliest deadline.
        let earliest = state.jobs.iter().all(|(_, at, _)| *at > deadline);
        state.jobs.push((id, deadline, token.clone()));
        drop(state);
        if earliest {
            self.changed.notify_one();
        }
        Entry(id)
    }

    fn run(&self) {
        let mut state = self.lock();
        loop {
            let now = Instant::now();
            let mut late = Vec::new();
            state.jobs.retain(|(_, at, token)| {
                let keep = *at > now;
                if !keep {
                    late.push(token.clone());
                }
                keep
            });
            if !late.is_empty() {
                drop(state);
                late.iter().for_each(CancelToken::expire);
                state = self.lock();
                continue;
            }
            let next = state.jobs.iter().map(|(_, at, _)| *at).min();
            state = match next {
                Some(at) => self
                    .changed
                    .wait_timeout(state, at - now)
                    .map_or_else(|e| e.into_inner().0, |(state, _)| state),
                None => self
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// A job that checks a flag, as MuPDF does.
    #[test]
    fn a_job_that_takes_too_long_is_stopped() {
        let run = |limit: u64, needs: u64| {
            let token = CancelToken::default();
            let stop = Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            let t = Instant::now();
            token.with_limit(Duration::from_millis(limit), || {
                token.with_hook(
                    move || flag.store(true, Ordering::SeqCst),
                    || {
                        while !stop.load(Ordering::SeqCst)
                            && t.elapsed() < Duration::from_millis(needs)
                        {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    },
                );
            });
            assert!(!token.is_cancelled());
            (token.is_expired(), t.elapsed())
        };
        std::thread::scope(|s| {
            let long = s.spawn(|| run(60_000, 200));
            let (expired, took) = run(50, 60_000);
            assert!(expired && took >= Duration::from_millis(50) && took.as_secs() < 30);
            assert!(matches!(long.join(), Ok((false, _))));
        });
    }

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
