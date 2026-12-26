// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Looking things up in all sources at once. That a file is in several places is
//! found out here each time, so that sources may come and change in any order.

use crate::names::Target;
use crate::table::{Row, Table, searchable, title};
use crate::{Checksum, Entry, Found, Location, Query, Source, SourceId, Tune, TuneId};
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::iter;
use std::sync::Arc;
use std::time::Duration;

pub struct Index<'a> {
    /// Those that have something to look in.
    shelves: Vec<Shelf<'a>>,
    incomplete: Vec<&'a Source>,
}

struct Shelf<'a> {
    source: &'a Source,
    table: Arc<Table>,
}

/// Where a file is: on which shelf, then in which row.
type Place = (usize, usize);

impl<'a> Index<'a> {
    pub fn new(sources: &'a [Source]) -> Self {
        let (mut shelves, mut incomplete) = (vec![], vec![]);
        for source in sources {
            let snapshot = source.snapshot();
            if !snapshot.is_complete {
                incomplete.push(source);
            }
            shelves.extend(snapshot.table.map(|table| Shelf { source, table }));
        }
        Self {
            shelves,
            incomplete,
        }
    }

    pub fn search(&self, query: &Query, limit: usize) -> Option<Found> {
        let is_wanted = |shelf: &Shelf| (query.source.as_ref()).is_none_or(|it| shelf.is(it));
        if !self.shelves.iter().any(is_wanted) {
            return None;
        }
        let text = searchable(&query.text);
        let mut words: Vec<_> = text.split_whitespace().collect();
        // The rarest first, which is most often the longest.
        words.sort_by_key(|word| Reverse(word.len()));
        // Every copy that matches leads to the same place, the first one wanted.
        let mut hits: Vec<Place> = (self.places())
            .filter(|&place| is_of_kind(self.row(place), query) && self.matches(place, &words))
            .filter_map(|place| {
                let mut copies = self.copies(place);
                copies.find(|&(shelf, _)| is_wanted(&self.shelves[shelf]))
            })
            .collect();
        hits.sort_unstable();
        hits.dedup();
        let by_shelf = hits.chunk_by(|a, b| a.0 == b.0);
        let tunes = by_shelf.flat_map(|hits| hits.iter().take(limit));
        let tunes = tunes.map(|&place| self.tune(place));
        Some(Found {
            total: hits.len(),
            tunes: tunes.collect(),
            incomplete: self.missed(query.source.as_ref()),
        })
    }

    /// Incomplete sources that may add something to a search of `wanted`, or of all.
    fn missed(&self, wanted: Option<&SourceId>) -> Vec<SourceId> {
        // There is a shelf, or there would be no search.
        let wanted = wanted.and_then(|id| self.shelves.iter().find(|it| it.is(id)));
        let adds = |other: &Source, wanted: &Shelf| {
            let shares = wanted.source.has_checksums() && other.has_checksums();
            shares || wanted.is(other.id())
        };
        let missed = self.incomplete.iter();
        let missed = missed.filter(|source| wanted.is_none_or(|it| adds(source, it)));
        missed.map(|source| source.id().clone()).collect()
    }

    /// Whether every one of `words` is in the row or in another copy of the file. The
    /// first has to be in the row, as copies are only looked up if there is a chance;
    /// the copy that has it finds the tune.
    fn matches(&self, place: Place, words: &[&str]) -> bool {
        let row = self.row(place);
        let Some((first, others)) = words.split_first() else {
            return true;
        };
        let in_copy = |word| self.copies(place).any(|it| self.row(it).has(word));
        row.has(first) && others.iter().all(|word| row.has(word) || in_copy(word))
    }

    /// What is in `folder`: other folders first, then by name whatever the case.
    pub fn browse(&self, source: &SourceId, folder: &str) -> Option<Vec<Entry>> {
        let (mut folders, mut tunes) = (BTreeMap::new(), BTreeMap::new());
        let mut last = "";
        let shelf = self.shelf(source)?;
        for (rest, at) in self.shelves[shelf].table.below(folder) {
            let row = self.row((shelf, at));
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
            } else {
                let tune = self.tune((shelf, at));
                let (path, name) = (row.path.clone(), rest.to_string());
                let entry = Entry::Tune { path, name, tune };
                tunes.insert((rest.to_lowercase(), rest), entry);
            }
        }
        Some(folders.into_values().chain(tunes.into_values()).collect())
    }

    pub fn find(&self, id: &TuneId) -> Option<Tune> {
        Some(self.tune(self.place(id)?))
    }

    /// The first place of the tune, if there is any.
    fn place(&self, id: &TuneId) -> Option<Place> {
        match &id.0 {
            Target::Content(checksum) => self.with_checksum(*checksum).next(),
            Target::Place(source, path) => {
                let shelf = self.shelf(source)?;
                Some((shelf, self.shelves[shelf].table.position(path)?))
            }
        }
    }

    /// Whether there is such a tune, as far as is known.
    pub fn has(&self, id: &TuneId) -> bool {
        self.place(id).is_some()
    }

    pub fn checksum(&self, id: &TuneId) -> Option<Checksum> {
        match &id.0 {
            Target::Content(checksum) => Some(*checksum),
            Target::Place(..) => self.row(self.place(id)?).checksum,
        }
    }

    pub fn lengths(&self, checksum: Checksum) -> Option<Vec<Duration>> {
        let mut rows = self.with_checksum(checksum).map(|place| self.row(place));
        let row = rows.find(|row| !row.lengths.is_empty())?;
        Some(row.lengths.clone())
    }

    pub fn locations(&self, checksum: Checksum) -> Vec<Location> {
        let places = self.with_checksum(checksum);
        places.map(|place| self.location(place)).collect()
    }

    fn shelf(&self, source: &SourceId) -> Option<usize> {
        self.shelves.iter().position(|shelf| shelf.is(source))
    }

    fn row(&self, (shelf, row): Place) -> &Row {
        &self.shelves[shelf].table.rows()[row]
    }

    fn places(&self) -> impl Iterator<Item = Place> {
        let shelves = self.shelves.iter().enumerate();
        shelves.flat_map(|(at, shelf)| (0..shelf.table.rows().len()).map(move |row| (at, row)))
    }

    /// Every place with the same file, in order. Without a checksum, nobody can tell
    /// whether there are others.
    fn copies(&self, place: Place) -> impl Iterator<Item = Place> {
        let checksum = self.row(place).checksum;
        let alone = checksum.is_none().then_some(place);
        let copies = checksum.into_iter();
        copies.flat_map(|it| self.with_checksum(it)).chain(alone)
    }

    fn with_checksum(&self, checksum: Checksum) -> impl Iterator<Item = Place> {
        let shelves = self.shelves.iter().enumerate();
        shelves.flat_map(move |(at, shelf)| {
            let rows = shelf.table.with_checksum(checksum);
            rows.map(move |row| (at, row))
        })
    }

    fn location(&self, place: Place) -> Location {
        let source = self.shelves[place.0].source;
        let path = self.row(place).path.clone();
        Location {
            origin: source.origin(&path),
            source: source.id().clone(),
            path,
        }
    }

    /// Described by the first copy that has a title; others only fill its gaps.
    fn tune(&self, place: Place) -> Tune {
        let copies: Vec<_> = self.copies(place).collect();
        let rows = || copies.iter().map(|&copy| self.row(copy));
        let main = rows().find(|row| row.title.is_some());
        let main = main.or_else(|| rows().next());
        let main = main.unwrap_or_else(|| self.row(place));
        let from_any = |text: fn(&Row) -> Option<&String>| {
            let mut rows = iter::once(main).chain(rows());
            rows.find_map(text).cloned()
        };
        Tune {
            id: self.id(place),
            title: main.title.clone().unwrap_or_else(|| title(&main.path)),
            author: from_any(|row| row.author.as_ref()),
            about: from_any(|row| row.note.as_ref()?.about.as_ref()),
            format: main.format,
            platform: main.platform,
            checksum: main.checksum,
            locations: copies.iter().map(|&copy| self.location(copy)).collect(),
        }
    }

    fn id(&self, place: Place) -> TuneId {
        let row = self.row(place);
        let by_place = || TuneId::at(self.shelves[place.0].source.id(), &row.path);
        row.checksum.map_or_else(by_place, TuneId::of)
    }
}

impl Shelf<'_> {
    fn is(&self, source: &SourceId) -> bool {
        self.source.id() == source
    }
}

/// Whether `row` has the platform and format that are asked for, if any.
fn is_of_kind(row: &Row, query: &Query) -> bool {
    query.platform.is_none_or(|it| row.platform == it)
        && query.format.as_ref().is_none_or(|it| row.format == it)
}
