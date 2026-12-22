//! Does everything the viewer does with a file, for `scripts/torture.py`:
//! opens it, lists outline and links, renders pages at three sizes, extracts
//! text and searches. Damaged files may fail, but must not end the process.
//!
//!     torture FILE [MAX_PAGES]
//!
//! Exit code 0: handled, whether it opened or not. 3: took too long.
//! Anything else: a crash, or a panic that was caught (101).

use glimt_core::{finish_threads, DocumentWorker, EngineError, Event, MuPdfEngine, Query};
use glimt_core::{PageSize, PixelRect, RenderJob};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(40);

fn main() {
    let code = run();
    finish_threads(Duration::from_secs(5));
    std::process::exit(code);
}

fn run() -> i32 {
    let mut args = std::env::args_os().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: torture FILE [MAX_PAGES]");
        return 2;
    };
    let max_pages = args
        .next()
        .and_then(|n| n.to_str()?.parse().ok())
        .unwrap_or(20);
    let started = Instant::now();
    let worker = match DocumentWorker::spawn(MuPdfEngine, PathBuf::from(path), || {}) {
        Ok(worker) => worker,
        Err(e) => {
            eprintln!("thread: {e}");
            return 2;
        }
    };
    // From here on, large pictures are unpacked whole.
    worker.first_view_done();
    let mut waiting: HashSet<RenderJob> = HashSet::new();
    let (mut pages, mut shown, mut failed) = (0, 0, 0);
    let (mut indexed, mut outlined, mut panicked) = (false, false, false);
    let mut passwords = ["", "glimt"].iter();
    loop {
        let Some(left) = LIMIT.checked_sub(started.elapsed()) else {
            println!("timeout pages={pages} shown={shown} left={}", waiting.len());
            return 3;
        };
        let Some(event) = worker.wait_event(left) else {
            continue;
        };
        match event {
            Event::NeedsPassword { .. } => match passwords.next() {
                Some(p) => worker.submit_password((*p).into()),
                None => {
                    println!("password");
                    return 0;
                }
            },
            Event::Opened {
                page_count,
                first_size,
                ..
            } => {
                pages = page_count;
                let shown = 0..page_count.min(max_pages);
                for page in shown.clone() {
                    waiting.extend(jobs(page, first_size));
                }
                worker.want(waiting.iter().copied().collect());
                worker.want_links(shown.clone().collect());
                worker.want_text(shown.collect());
                worker.search(Query::new("e", false), 0);
            }
            Event::Rendered { job, .. } => {
                waiting.remove(&job);
                shown += 1;
            }
            Event::PageFailed { page, error } => {
                waiting.retain(|j| j.page != page);
                failed += 1;
                panicked |= matches!(error, EngineError::Panicked(_));
            }
            Event::Outline { .. } => outlined = true,
            Event::Indexed { .. } => indexed = true,
            Event::Failed(error) => {
                println!("rejected: {error}");
                return match error {
                    EngineError::Panicked(_) => 101,
                    _ => 0,
                };
            }
            _ => {}
        }
        if outlined && waiting.is_empty() && (indexed || pages > 2000) {
            println!("pages={pages} shown={shown} failed={failed}");
            return if panicked { 101 } else { 0 };
        }
    }
}

/// The whole page small, and the upper left part of it in two larger sizes.
fn jobs(page: usize, size: PageSize) -> [RenderJob; 3] {
    let small = 256.0 / size.width.max(size.height);
    let corner = |scale| {
        let large = size.pixels(scale);
        let corner = PixelRect {
            width: large.width.min(1024),
            height: large.height.min(1024),
            ..large
        };
        RenderJob::new(page, scale, corner)
    };
    [
        RenderJob::new(page, small, size.pixels(small)),
        corner(1.0),
        corner(2.0),
    ]
}
