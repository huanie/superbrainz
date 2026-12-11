mod artist;
mod charts;
mod home;
mod playlist_detail;
mod release;
mod search;

use std::{collections::HashSet, future::Future};

use nsh_core::prelude::*;

pub use artist::artist;
pub use charts::charts;
pub use home::home;
pub use playlist_detail::{all_songs, imported, playlist_detail};
pub use release::release;
pub use search::search;

/// Reusable infinite-scroll list state with task cancellation and generation guards.
pub(crate) struct PagedList<T: Clone + PartialEq + 'static> {
    pub items: Signal<Vec<T>>,
    pub total: Signal<usize>,
    pub offset: Signal<usize>,
    pub loading_more: Signal<bool>,
    pub exhausted: Signal<bool>,
    pub error: Signal<Option<String>>,
    task: Stored<Option<Spawned<()>>>,
    generation: Stored<u64>,
}

impl<T: Clone + PartialEq + 'static> Clone for PagedList<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Clone + PartialEq + 'static> Copy for PagedList<T> {}

impl<T: Clone + PartialEq + 'static> PagedList<T> {
    pub fn new() -> Self {
        Self {
            items: signal(Vec::new()),
            total: signal(0_usize),
            offset: signal(0_usize),
            loading_more: signal(false),
            exhausted: signal(false),
            error: signal(None),
            task: stored(None),
            generation: stored(0_u64),
        }
    }

    pub fn seed(&self, items: Vec<T>, total: usize, api_count: usize) {
        if let Some(task) = self.task.replace(None) {
            task.cancel();
        }
        self.generation.with(|g| *g += 1);
        let resolved_total = total.max(api_count).max(items.len());
        batch(|| {
            self.items.set(items);
            self.total.set(resolved_total);
            self.offset.set(api_count);
            self.exhausted.set(api_count == 0 || api_count >= resolved_total);
            self.loading_more.set(false);
            self.error.set(None);
        });
    }

    pub fn cancel(&self) {
        if let Some(task) = self.task.replace(None) {
            task.cancel();
        }
        self.generation.with(|g| *g += 1);
        batch(|| {
            self.loading_more.set(false);
            self.exhausted.set(false);
            self.error.set(None);
        });
    }

    pub fn load_more<F, Fut>(
        &self,
        force_retry: bool,
        max_offset: usize,
        id_of: impl Fn(&T) -> &str + 'static,
        fetch: F,
    ) where
        F: FnOnce(usize) -> Fut,
        Fut: Future<Output = Result<(Vec<T>, usize), String>> + 'static,
    {
        if self.loading_more.get_untracked()
            || self.exhausted.get_untracked()
            || self.items.with_untracked(Vec::is_empty)
            || (!force_retry && self.error.with_untracked(Option::is_some))
        {
            return;
        }
        let current_offset = self.offset.get_untracked();
        let current_total = self.total.get_untracked();
        if current_offset >= current_total || current_offset > max_offset {
            self.exhausted.set(true);
            return;
        }
        if let Some(task) = self.task.replace(None) {
            task.cancel();
        }
        let request_gen = self.generation.with(|g| {
            *g += 1;
            *g
        });
        batch(|| {
            self.loading_more.set(true);
            self.error.set(None);
        });
        let future = fetch(current_offset);
        let list = *self;
        let task = spawn(async move {
            let result = future.await;
            if list.generation.try_with(|g| *g) != Some(request_gen) {
                return;
            }
            match result {
                Ok((page_items, page_total)) => {
                    let page_len = page_items.len();
                    let next_offset = current_offset + page_len;
                    let next_total = page_total.max(next_offset);
                    let mut grew = false;
                    batch(|| {
                        list.items.update(|existing| {
                            let before = existing.len();
                            let mut seen: HashSet<String> =
                                existing.iter().map(|cur| id_of(cur).to_owned()).collect();
                            for item in page_items {
                                if seen.insert(id_of(&item).to_owned()) {
                                    existing.push(item);
                                }
                            }
                            grew = existing.len() > before;
                        });
                        list.offset.set(next_offset);
                        list.total.set(next_total);
                        if page_len == 0
                            || !grew
                            || next_offset >= next_total
                            || next_offset > max_offset
                        {
                            list.exhausted.set(true);
                        }
                        list.loading_more.set(false);
                        list.error.set(None);
                    });
                }
                Err(message) => {
                    batch(|| {
                        list.error.set(Some(message));
                        list.loading_more.set(false);
                    });
                }
            }
        });
        self.task.replace(Some(task));
    }
}
