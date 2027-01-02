// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Looking things up in all sources at once. That a file is in several places is
//! found out here each time, so that sources may come and change in any order.

use crate::names::Target;
use crate::table::{Row, Table, name, searchable, title};
use crate::{Checksum, Entry, Folder, Found, Location, Query, Source, SourceId, Tune, TuneId};
use std::cmp::Reverse;
use std::collections::HashSet;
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
        let is_wanted = |shelf: &Shelf| query.wants(shelf.source);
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
        let first = by_shelf.flat_map(|hits| hits.iter().copied().take(limit));
        let (folders, tunes): (Vec<_>, Vec<_>) = first.partition(|&it| self.row(it).is_folder);
        Some(Found {
            total: hits.len(),
            tunes: tunes.into_iter().map(|it| self.tune(it)).collect(),
            folders: folders.into_iter().map(|it| self.folder(it)).collect(),
            incomplete: self.missed(query),
        })
    }

    /// Incomplete sources that may add something to the search.
    fn missed(&self, query: &Query) -> Vec<SourceId> {
        let here = self.shelves.iter().map(|shelf| shelf.source);
        let missed = self.incomplete.iter().copied();
        // Only checksums tell that a file elsewhere is the same.
        let has_shared =
            (here.chain(missed.clone())).any(|it| query.wants(it) && it.has_checksums());
        let missed = missed.filter(|it| query.wants(it) || has_shared && it.has_checksums());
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

    /// What is in `folder`, without opening it.
    pub fn browse(&self, source: &SourceId, folder: &str) -> Option<Vec<Entry>> {
        let at = self.shelf(source)?;
        let shelf = &self.shelves[at];
        let subfolder = |name: &str| Entry::Folder {
            path: match folder {
                "" => name.to_string(),
                _ => format!("{folder}/{name}"),
            },
            name: shelf.source.folder_name(name),
        };
        let below = shelf.table.below(folder);
        Some(level(below, subfolder, |name, row| {
            self.entry((at, row), name)
        }))
    }

    /// What a row is in its folder, where it has this `name`.
    fn entry(&self, place: Place, name: &str) -> Entry {
        let row = self.row(place);
        if row.is_folder {
            let Folder { path, name, .. } = self.folder(place);
            return Entry::Folder { path, name };
        }
        Entry::Tune {
            path: row.path.clone(),
            name: name.to_string(),
            tune: Box::new(self.tune(place)),
        }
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
                let place = (shelf, self.shelves[shelf].table.position(path)?);
                (!self.row(place).is_folder).then_some(place)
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
        let rows = self.with_checksum(checksum).map(|place| self.row(place));
        lengths(rows).map(<[_]>::to_vec)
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
    /// whether there are others. Songs of an album stay there, or it would have gaps, and
    /// what they need is packed with them.
    fn copies(&self, place: Place) -> impl Iterator<Item = Place> {
        let row = self.row(place);
        let checksum = row.checksum.filter(|_| row.album.is_none());
        let alone = checksum.is_none().then_some(place);
        let copies = checksum.into_iter();
        let copies = copies.flat_map(|it| self.with_checksum(it));
        let copies = copies.filter(|it| self.row(*it).album.is_none());
        copies.chain(alone)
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

    /// One that has to be opened.
    fn folder(&self, place: Place) -> Folder {
        let row = self.row(place);
        Folder {
            source: self.shelves[place.0].source.id().clone(),
            path: row.path.clone(),
            name: row.title.clone().unwrap_or_default(),
            author: row.author.clone(),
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
            album: from_any(|row| row.album.as_ref()),
            about: from_any(|row| row.note.as_ref()?.about.as_ref()),
            format: main.format,
            platform: main.platform,
            lengths: lengths(rows()).unwrap_or_default().to_vec(),
            checksum: main.checksum,
            locations: copies.iter().map(|&copy| self.location(copy)).collect(),
        }
    }

    fn id(&self, place: Place) -> TuneId {
        let row = self.row(place);
        let by_place = || TuneId::at(self.shelves[place.0].source.id(), &row.path);
        let checksum = row.checksum.filter(|_| row.album.is_none());
        checksum.map_or_else(by_place, TuneId::of)
    }
}

impl Shelf<'_> {
    fn is(&self, source: &SourceId) -> bool {
        self.source.id() == source
    }
}

/// Those of the first copy that has any.
fn lengths<'a>(copies: impl IntoIterator<Item = &'a Row>) -> Option<&'a [Duration]> {
    let mut lengths = copies.into_iter().map(|row| row.lengths.as_slice());
    lengths.find(|lengths| !lengths.is_empty())
}

/// Whether `row` has the platform and format that are asked for, if any.
fn is_of_kind(row: &Row, query: &Query) -> bool {
    query.platform.is_none_or(|it| row.platform == it)
        && (query.format.as_deref()).is_none_or(|it| row.format == Some(it))
}

/// Entries for what is in a folder: other folders first, then by name whatever the case.
/// Whatever is `below` comes with its path from there; a `folder` is made of a name, and
/// the rest of a name and what came with it.
pub fn level<'a, T>(
    below: impl Iterator<Item = (&'a str, T)>,
    folder: impl Fn(&str) -> Entry,
    rest: impl Fn(&str, T) -> Entry,
) -> Vec<Entry> {
    let (mut folders, mut last) = (HashSet::new(), "");
    let mut entries = vec![];
    for (path, it) in below {
        let Some((name, _)) = path.split_once('/') else {
            entries.push(rest(path, it));
            continue;
        };
        // Most are in the same folder as the one before.
        if std::mem::replace(&mut last, name) != name && folders.insert(name) {
            entries.push(folder(name));
        }
    }
    entries.sort_by_cached_key(sort_key);
    entries
}

fn sort_key(entry: &Entry) -> (bool, String, String) {
    let (is_tune, path) = match entry {
        Entry::Folder { path, .. } => (false, path),
        Entry::Tune { path, .. } => (true, path),
    };
    // The name itself comes second, as some differ only in case.
    let name = name(path);
    (is_tune, name.to_lowercase(), name.to_string())
}
