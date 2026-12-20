//! The text with positions of the pages near the screen.

use glimt_core::{DocumentWorker, PageText};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub struct Texts {
    pages: HashMap<usize, Arc<PageText>>,
    /// Pages last asked for.
    asked: Vec<usize>,
}

impl Texts {
    pub fn get(&self, page: usize) -> Option<&PageText> {
        self.pages.get(&page).map(Arc::as_ref)
    }

    /// Asks for `wanted`, most urgent first, and forgets pages that `keep`
    /// does not accept.
    pub fn want(
        &mut self,
        worker: &DocumentWorker,
        mut wanted: Vec<usize>,
        keep: impl Fn(usize) -> bool,
    ) {
        self.pages
            .retain(|page, _| keep(*page) || wanted.contains(page));
        wanted.retain(|page| !self.pages.contains_key(page));
        if wanted != self.asked {
            self.asked.clone_from(&wanted);
            worker.want_text(wanted);
        }
    }

    pub fn receive(&mut self, page: usize, text: Arc<PageText>) {
        self.pages.insert(page, text);
        // If it has been asked for anew since, the answer is the same.
        self.asked.retain(|p| *p != page);
    }
}
