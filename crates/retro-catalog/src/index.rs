// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Looking things up in all sources at once. That a file is in several places is
//! found out here each time, so that sources may come and change in any order.

use crate::names::Target;
use crate::sid;
use crate::table::{Row, Table, searchable, title};
use crate::{Checksum, Entry, Found, Location, Query, Source, SourceId, Tune, TuneId};
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::iter;
use std::sync::Arc;
use std::time::Duration;

pub struct Index {
    /// Those that have something to look in.
    shelves: Vec<Shelf>,
    incomplete: Vec<SourceId>,
}

struct Shelf {
    source: SourceId,
    table: Arc<Table>,
}

/// Where a file is: on which shelf, then in which row.
type Place = (usize, usize);

impl Index {
    pub fn new(sources: &[Source]) -> Self {
        let (mut shelves, mut incomplete) = (vec![], vec![]);
        for source in sources {
            let snapshot = source.snapshot();
            if !snapshot.is_complete {
                incomplete.push(source.id().clone());
            }
            let source = source.id().clone();
            shelves.extend(snapshot.table.map(|table| Shelf { source, table }));
        }
        Self {
            shelves,
            incomplete,
        }
    }

    pub fn search(&self, query: &Query, limit: usize) -> Option<Found> {
        let is_wanted = |shelf: &Shelf| query.source.as_ref().is_none_or(|it| shelf.source == *it);
        if !self.shelves.iter().any(is_wanted) {
            return None;
        }
        let text = searchable(&query.text);
        let mut words: Vec<_> = text.split_whitespace().collect();
        // The rarest first, which is most often the longest.
        words.sort_by_key(|word| Reverse(word.len()));
        // Every copy that matches leads to the same place, the first one wanted.
        let mut hits: Vec<Place> = (self.places())
            .filter(|&place| self.matches(self.row(place), &words))
            .filter_map(|place| {
                let mut copies = self.copies(self.row(place).checksum);
                copies.find(|&(shelf, _)| is_wanted(&self.shelves[shelf]))
            })
            .collect();
        hits.sort_unstable();
        hits.dedup();
        let tunes = hits.iter().take(limit);
        let tunes = tunes.filter_map(|&place| self.tune(self.row(place).checksum));
        Some(Found {
            total: hits.len(),
            tunes: tunes.collect(),
            incomplete: self.incomplete.clone(),
        })
    }

    /// Whether every one of `words` is in `row` or in another copy of the file. The
    /// first has to be in `row`, as copies are only looked up if there is a chance;
    /// the copy that has it finds the tune.
    fn matches(&self, row: &Row, words: &[&str]) -> bool {
        let Some((first, others)) = words.split_first() else {
            return true;
        };
        let in_copy = |word| self.copies(row.checksum).any(|it| self.row(it).has(word));
        row.has(first) && others.iter().all(|word| row.has(word) || in_copy(word))
    }

    /// What is in `folder`: other folders first, then by name whatever the case.
    pub fn browse(&self, source: &SourceId, folder: &str) -> Option<Vec<Entry>> {
        let (mut folders, mut tunes) = (BTreeMap::new(), BTreeMap::new());
        let mut last = "";
        for (rest, row) in self.table(source)?.below(folder) {
            // The name itself comes second, as some differ only in case.
            if let Some((name, _)) = rest.split_once('/') {
                // Most are in the same folder as the one before.
                if std::mem::replace(&mut last, name) == name {
                    continue;
                }
                let path = row.path[..row.path.len() - rest.len() + name.len()].to_string();
                let key = (name.to_lowercase(), name);
                let name = name.to_string();
                folders.insert(key, Entry::Folder { path, name });
            } else if let Some(tune) = self.tune(row.checksum) {
                let (path, name) = (row.path.clone(), rest.to_string());
                let entry = Entry::Tune { path, name, tune };
                tunes.insert((rest.to_lowercase(), rest), entry);
            }
        }
        Some(folders.into_values().chain(tunes.into_values()).collect())
    }

    pub fn find(&self, id: &TuneId) -> Option<Tune> {
        self.tune(self.checksum(id)?)
    }

    pub fn checksum(&self, id: &TuneId) -> Option<Checksum> {
        match &id.0 {
            Target::Content(checksum) => Some(*checksum),
            Target::Place(source, path) => Some(self.table(source)?.get(path)?.checksum),
        }
    }

    pub fn lengths(&self, checksum: Checksum) -> Option<Vec<Duration>> {
        let mut rows = self.copies(checksum).map(|place| self.row(place));
        let row = rows.find(|row| !row.lengths.is_empty())?;
        Some(row.lengths.clone())
    }

    pub fn locations(&self, checksum: Checksum) -> Vec<Location> {
        let places = self.copies(checksum);
        places.map(|place| self.location(place)).collect()
    }

    fn table(&self, source: &SourceId) -> Option<&Table> {
        let shelf = self.shelves.iter().find(|shelf| shelf.source == *source)?;
        Some(&shelf.table)
    }

    fn row(&self, (shelf, row): Place) -> &Row {
        &self.shelves[shelf].table.rows()[row]
    }

    fn places(&self) -> impl Iterator<Item = Place> {
        let shelves = self.shelves.iter().enumerate();
        shelves.flat_map(|(at, shelf)| (0..shelf.table.rows().len()).map(move |row| (at, row)))
    }

    /// Every place with the same file, in order.
    fn copies(&self, checksum: Checksum) -> impl Iterator<Item = Place> {
        let shelves = self.shelves.iter().enumerate();
        shelves.flat_map(move |(at, shelf)| {
            let rows = shelf.table.with_checksum(checksum);
            rows.map(move |row| (at, row))
        })
    }

    fn location(&self, place: Place) -> Location {
        let source = self.shelves[place.0].source.clone();
        let path = self.row(place).path.clone();
        Location {
            origin: source.address(&path),
            source,
            path,
        }
    }

    /// Described by the first copy that has a title; others only fill its gaps.
    fn tune(&self, checksum: Checksum) -> Option<Tune> {
        let rows = || self.copies(checksum).map(|place| self.row(place));
        let main = rows().find(|row| row.title.is_some());
        let main = main.or_else(|| rows().next())?;
        let from_any = |text: fn(&Row) -> Option<&String>| {
            let mut rows = iter::once(main).chain(rows());
            rows.find_map(text).cloned()
        };
        Some(Tune {
            id: TuneId::of(checksum),
            title: main.title.clone().unwrap_or_else(|| title(&main.path)),
            author: from_any(|row| row.author.as_ref()),
            about: from_any(|row| row.note.as_ref()?.about.as_ref()),
            format: sid::FORMAT,
            checksum: Some(checksum),
            locations: self.locations(checksum),
        })
    }
}
