// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The collections to browse and search: which are ticked, what each has at its top, and
//! why any is missing. Each loads by itself, so that none holds up another.

use crate::browser::News;
use crate::collection::{Collection, Entry};
use crate::list::{Item, List, Place};
use crate::search::items;
use crate::task::Task;
use std::sync::Arc;

/// A collection, as the user chooses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceState {
    /// Its name.
    pub name: String,
    /// Whether it is browsed and searched.
    pub is_ticked: bool,
    /// That it is still loading, or why it is missing.
    pub note: Option<String>,
}

pub struct Sources {
    /// Shared with what is loading.
    collections: Arc<[Box<dyn Collection>]>,
    /// In the same order.
    all: Vec<Source>,
    /// Counts what may have changed what is known, such as an index that arrives.
    edition: usize,
}

struct Source {
    is_ticked: bool,
    index: Index,
    top: Top,
}

/// What is known about a collection's index.
#[derive(Default)]
struct Index {
    loading: Option<Task<()>>,
    /// Whether the user asked for it, and wants to know if it fails.
    is_refresh: bool,
    /// Whether the user asked for it while an old one was still loading.
    refresh_next: bool,
    /// Why there is none.
    problem: Option<String>,
    /// Whether it has been loaded.
    is_here: bool,
    /// Whether this was tried again by itself, which is done only once.
    is_retry: bool,
}

/// What is at the top of a collection.
#[derive(Default)]
struct Top {
    loading: Option<Task<Vec<Entry>>>,
    /// Whether the user went there, and wants to know if it fails.
    is_asked: bool,
    /// Nothing until it has been listed.
    entries: Option<Vec<Entry>>,
    /// Why it could not be.
    problem: Option<String>,
}

const LOADING: &str = "still loading";

impl Index {
    /// Whether it has just arrived, or what to tell if it will not.
    fn poll(&mut self) -> Result<bool, Option<News>> {
        let Some(loading) = self.loading.take() else {
            return Ok(false);
        };
        match loading.poll() {
            Err(loading) => {
                self.loading = Some(loading);
                Ok(false)
            }
            Ok(Ok(())) => {
                self.problem = None;
                self.is_here = true;
                Ok(true)
            }
            Ok(Err(why)) => {
                let news = News::Problem(format!("Refresh failed: {why}"));
                self.problem = Some(why.to_string());
                Err(self.is_refresh.then_some(news))
            }
        }
    }

    fn why_missing(&self) -> Option<&str> {
        match self.loading {
            Some(_) => Some(LOADING),
            None => self.problem.as_deref(),
        }
    }
}

impl Top {
    /// Whether there is something else now, or what to tell if it cannot be listed.
    fn poll(&mut self) -> Result<bool, Option<News>> {
        let Some(loading) = self.loading.take() else {
            return Ok(false);
        };
        match loading.poll() {
            Err(loading) => {
                self.loading = Some(loading);
                Ok(false)
            }
            Ok(Ok(entries)) => {
                self.problem = None;
                self.is_asked = false;
                let is_new = self.entries.as_ref() != Some(&entries);
                self.entries = Some(entries);
                Ok(is_new)
            }
            Ok(Err(why)) => {
                let news = News::Problem(format!("Could not open: {why}"));
                self.problem = Some(why.to_string());
                Err(std::mem::take(&mut self.is_asked).then_some(news))
            }
        }
    }
}

impl Source {
    fn is_loading(&self) -> bool {
        self.index.loading.is_some() || self.top.loading.is_some()
    }

    fn note(&self) -> Option<&str> {
        if self.is_loading() {
            return Some(LOADING);
        }
        let problem = self.index.problem.as_ref().or(self.top.problem.as_ref());
        problem.map(String::as_str)
    }
}

impl Sources {
    /// All but the `unticked` names are ticked. Nothing is loaded yet.
    pub fn new(collections: Vec<Box<dyn Collection>>, unticked: &[String]) -> Self {
        let all = collections.iter().map(|it| Source {
            is_ticked: !unticked.iter().any(|name| name == it.name()),
            index: Index::default(),
            top: Top::default(),
        });
        Self {
            all: all.collect(),
            collections: collections.into(),
            edition: 0,
        }
    }

    pub const fn collections(&self) -> &Arc<[Box<dyn Collection>]> {
        &self.collections
    }

    pub const fn edition(&self) -> usize {
        self.edition
    }

    pub fn states(&self) -> Vec<SourceState> {
        let sources = self.all.iter().zip(self.collections.iter());
        let states = sources.map(|(source, collection)| SourceState {
            name: collection.name().into(),
            is_ticked: source.is_ticked,
            note: source.note().map(Into::into),
        });
        states.collect()
    }

    /// Which are ticked.
    pub fn ticked(&self) -> Vec<usize> {
        let all = 0..self.all.len();
        all.filter(|source| self.is_ticked(*source)).collect()
    }

    pub fn is_ticked(&self, source: usize) -> bool {
        self.all.get(source).is_some_and(|it| it.is_ticked)
    }

    /// What is at the top of all that are ticked, one source after the other.
    pub fn top(&self) -> List {
        let sources = self.all.iter().enumerate();
        let ticked = sources.filter(|(_, source)| source.is_ticked);
        let tops = ticked.flat_map(|(source, it)| {
            let entries = it.top.entries.clone().unwrap_or_default();
            items(source, entries)
        });
        List::new(Place::Top, tops.collect::<Vec<Item>>())
    }

    /// Why each has no index, if so.
    pub fn problems(&self) -> Vec<Option<String>> {
        let problems = self.all.iter().map(|it| it.index.why_missing());
        problems.map(|why| why.map(Into::into)).collect()
    }

    pub fn is_busy(&self) -> bool {
        self.all.iter().any(Source::is_loading)
    }

    pub fn tick(&mut self, source: usize, is_ticked: bool) {
        if let Some(it) = self.all.get_mut(source) {
            it.is_ticked = is_ticked;
            it.top.is_asked &= is_ticked;
            self.try_again(source);
        }
    }

    /// Ticks no other. Tries again if it is missing, and tells if that fails.
    pub fn tick_only(&mut self, source: usize) {
        for (i, it) in self.all.iter_mut().enumerate() {
            it.is_ticked = i == source;
            it.top.is_asked = false;
        }
        let Some(it) = self.all.get_mut(source) else {
            return;
        };
        it.top.is_asked = it.top.entries.is_none();
        self.try_again(source);
    }

    /// Starts loading whatever is missing of `source` if it is ticked.
    fn try_again(&mut self, source: usize) {
        let it = &self.all[source];
        if it.is_ticked && it.index.loading.is_none() && it.index.problem.is_some() {
            self.load_index(source, false);
        }
        self.list_missing(source);
    }

    /// Starts loading every index, or renewing it with `refresh`. Until that is
    /// done, the old ones are used.
    pub fn prepare(&mut self, refresh: bool) {
        for source in 0..self.all.len() {
            let index = &mut self.all[source].index;
            if index.loading.is_none() {
                self.load_index(source, refresh);
            } else if !index.is_refresh {
                index.refresh_next |= refresh;
            }
            self.list_missing(source);
        }
    }

    /// Takes in what has arrived. Tells whether there is something else at the top, and
    /// what the user has to know.
    pub fn poll(&mut self) -> (bool, Option<News>) {
        let mut is_new = false;
        for source in 0..self.all.len() {
            if let Some(news) = self.poll_index(source) {
                return (is_new, Some(news));
            }
            let was_loading = self.all[source].top.loading.is_some();
            let result = self.all[source].top.poll();
            if was_loading && self.all[source].top.loading.is_none() {
                self.opened(source);
                self.retry_index(source);
            }
            match result {
                Ok(is_other) => is_new |= is_other,
                Err(None) => {}
                Err(news) => return (is_new, news),
            }
        }
        (is_new, None)
    }

    fn poll_index(&mut self, source: usize) -> Option<News> {
        let index = &mut self.all[source].index;
        let was_loading = index.loading.is_some();
        let arrived = index.poll();
        let is_over = was_loading && index.loading.is_none();
        let refresh_next = index.refresh_next;
        if is_over {
            // Even a failed one may have brought something.
            self.edition += 1;
            self.list_again(source);
        }
        if is_over && refresh_next {
            self.load_index(source, true);
        }
        arrived.err().flatten()
    }

    /// The top may be here because the index could be loaded after all.
    fn retry_index(&mut self, source: usize) {
        let it = &self.all[source];
        let is_wrong = it.index.problem.is_some() && it.top.problem.is_none();
        if is_wrong && it.index.loading.is_none() && !it.index.is_retry {
            self.load_index(source, false);
            self.all[source].index.is_retry = true;
        }
    }

    /// Something was opened in `source`, which may have loaded its index to look in.
    pub fn opened(&mut self, source: usize) {
        if !self.all[source].index.is_here {
            self.edition += 1;
        }
    }

    fn load_index(&mut self, source: usize, refresh: bool) {
        let collections = Arc::clone(&self.collections);
        let index = &mut self.all[source].index;
        index.is_refresh = refresh;
        index.is_retry = false;
        index.refresh_next = false;
        index.loading = Some(Task::start(move || collections[source].prepare(refresh)));
    }

    /// Starts listing the top if it is ticked, and neither here nor on its way.
    fn list_missing(&mut self, source: usize) {
        let it = &self.all[source];
        if it.is_ticked && it.top.entries.is_none() && it.top.loading.is_none() {
            self.list(source);
        }
    }

    /// An index may have something else at the top, even if only part of it came. What is not on screen can wait.
    fn list_again(&mut self, source: usize) {
        if self.is_ticked(source) {
            self.list(source);
        } else {
            self.all[source].top = Top::default();
        }
    }

    fn list(&mut self, source: usize) {
        const TOP: &str = "";
        let collections = Arc::clone(&self.collections);
        let task = Task::start(move || collections[source].list(TOP));
        self.all[source].top.loading = Some(task);
    }
}
