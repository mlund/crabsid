// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Searching some or all collections, and telling what had to be left out.

use crate::collection::{Collection, Entry, Finder, Found, Gap, Hit};
use crate::list::{Item, List, Place};
use std::io;
use std::sync::Arc;

/// What to search for, and in what.
pub struct Search {
    pub collections: Arc<[Box<dyn Collection>]>,
    pub finder: Option<Arc<dyn Finder>>,
    /// Why each collection has no index, if so. From before the search, as an index that
    /// arrives meanwhile may still be left out.
    pub problems: Vec<Option<String>>,
    pub query: String,
    /// The only collection to search, or else all.
    pub scope: Option<usize>,
}

pub struct Results {
    pub list: List,
    /// What was searched only in part, if anything.
    pub note: Option<String>,
    /// What could not be searched, if anything.
    pub left_out: Option<String>,
}

/// What is gathered from several collections.
#[derive(Default)]
struct Matches {
    items: Vec<Item>,
    /// Whether there was anything to search in.
    is_searched: bool,
    gaps: Vec<Gap>,
}

impl Search {
    /// May be slow.
    ///
    /// # Errors
    /// Why there is nothing to search in.
    pub fn run(self) -> io::Result<Results> {
        let mut matches = Matches::default();
        match self.scope {
            Some(collection) => self.search_one(&mut matches, collection),
            None => self.search_all(&mut matches),
        }
        // Of any other collection, only words about what is in this one are missing.
        let is_left_out =
            |gap: &Gap| gap.is_empty && self.scope.is_none_or(|scope| scope == gap.collection);
        let (left_out, partial): (Vec<_>, Vec<_>) =
            matches.gaps.iter().partition(|it| is_left_out(it));
        if !matches.is_searched {
            let why = left_out.iter().find_map(|gap| self.problem(*gap));
            return Err(io::Error::other(
                why.unwrap_or("nothing here can be searched").to_string(),
            ));
        }
        let note = self.name_all(&partial, " (", ")");
        let left_out = self.name_all(&left_out, ": ", "");
        Ok(Results {
            list: List::new(self.place(), matches.items),
            note: note.map(|names| format!("Partly searched: {names}")),
            left_out,
        })
    }

    /// Where the results are.
    pub fn place(&self) -> Place {
        Place::Results {
            query: self.query.clone(),
            scope: self.scope,
        }
    }

    fn search_all(&self, matches: &mut Matches) {
        let members = self.finder.as_ref().map_or(0, |finder| {
            matches.add_members(finder.members(), finder.search(&self.query));
            finder.members()
        });
        for collection in members..self.collections.len() {
            self.search_one(matches, collection);
        }
    }

    fn search_one(&self, matches: &mut Matches, collection: usize) {
        if let Some(found) = self.collections[collection].search(&self.query) {
            matches.add(collection, found);
        } else if self.problems[collection].is_some() {
            // Any other has nothing to search in, and never will.
            matches.gaps.push(Gap {
                collection,
                is_empty: true,
            });
        }
    }

    /// As [`explain`](Self::explain), for all `gaps`, if there are any.
    fn name_all(&self, gaps: &[Gap], before: &str, after: &str) -> Option<String> {
        let names = gaps.iter().map(|gap| self.explain(*gap, before, after));
        let names: Vec<_> = names.collect();
        (!names.is_empty()).then(|| names.join(", "))
    }

    /// The name, and the reason between `before` and `after` if there is one.
    fn explain(&self, gap: Gap, before: &str, after: &str) -> String {
        let name = self.collections[gap.collection].name();
        self.problem(gap).map_or_else(
            || name.to_string(),
            |why| format!("{name}{before}{why}{after}"),
        )
    }

    fn problem(&self, gap: Gap) -> Option<&str> {
        self.problems[gap.collection].as_deref()
    }
}

impl Matches {
    fn add(&mut self, collection: usize, found: Found) {
        self.is_searched = true;
        self.items.extend(items(collection, found.hits));
        self.gaps.extend(found.gaps);
    }

    /// Adds what is in the first `members` collections.
    fn add_members(&mut self, members: usize, found: Found<Hit>) {
        let left_out = found.gaps.iter().filter(|gap| gap.is_empty).count();
        self.is_searched |= left_out < members;
        self.items.extend(found.hits.into_iter().map(Item::from));
        self.gaps.extend(found.gaps);
    }
}

impl From<Hit> for Item {
    fn from(hit: Hit) -> Self {
        Self {
            collection: hit.collection,
            entry: hit.entry,
            tune: hit.tune,
        }
    }
}

/// What is known by its place alone.
pub fn items(collection: usize, entries: Vec<Entry>) -> impl Iterator<Item = Item> {
    entries.into_iter().map(move |entry| Item {
        collection,
        entry,
        tune: None,
    })
}
