// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Tunes that can be loaded, and lists of them, which may be long.

use crate::arrangement::Arrangement;
use crate::collection::{self, Collection, Entry, Finder, Kind, TuneId};
use crate::engine::Module;
use crate::playlist::extract_filename;
use std::io;
use std::sync::Arc;

/// Tells a tune from any other.
#[derive(Clone, PartialEq, Eq)]
enum Id {
    Entry {
        collection: usize,
        path: String,
        /// What was found there, if the user searched everywhere.
        tune: Option<TuneId>,
    },
    Source(String),
}

/// A tune that can be loaded, wherever it is.
#[derive(Clone)]
pub struct Track {
    /// That of its file.
    name: String,
    id: Id,
}

impl Track {
    /// What a playlist names, by path or URL.
    pub fn from_source(source: &str) -> Self {
        Self {
            name: extract_filename(source),
            id: Id::Source(source.to_string()),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The collection it was chosen from, and where it is there.
    pub fn place(&self) -> Option<(usize, &str)> {
        match &self.id {
            Id::Entry {
                collection, path, ..
            } => Some((*collection, path)),
            Id::Source(_) => None,
        }
    }

    /// What a playlist calls it, if it was chosen there.
    pub fn source(&self) -> Option<&str> {
        match &self.id {
            Id::Source(source) => Some(source),
            Id::Entry { .. } => None,
        }
    }

    pub fn fetch(
        &self,
        collections: &[Box<dyn Collection>],
        finder: Option<&dyn Finder>,
    ) -> io::Result<Module> {
        match &self.id {
            Id::Entry {
                collection,
                path,
                tune,
            } => {
                let found = finder.zip(tune.as_ref());
                found.map_or_else(
                    || collections[*collection].fetch(path),
                    |(finder, tune)| finder.fetch(tune, *collection, path),
                )
            }
            Id::Source(source) => collection::fetch(collections, source),
        }
    }
}

/// The same tune, whatever it is called there.
impl PartialEq for Track {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// Where a list is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Top,
    Folder {
        collection: usize,
        path: String,
    },
    Results {
        query: String,
        /// The collections that were searched.
        sources: Vec<usize>,
    },
}

impl Place {
    /// Whether the user would say so, whatever is ticked by now.
    pub fn is_like(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Results { query, .. }, Self::Results { query: it, .. }) => query == it,
            _ => self == other,
        }
    }
}

/// Something in a list.
#[derive(Clone)]
pub struct Item {
    pub collection: usize,
    pub entry: Entry,
    /// Which tune it is, if a [`Finder`] found it.
    pub tune: Option<TuneId>,
}

impl Item {
    fn track(&self) -> Track {
        Track {
            name: self.entry.name.clone(),
            id: Id::Entry {
                collection: self.collection,
                path: self.entry.path.clone(),
                tune: self.tune.clone(),
            },
        }
    }

    /// Whether `track` is the one that is here.
    fn is(&self, track: &Track) -> bool {
        let found = match &track.id {
            Id::Entry { tune, .. } => tune,
            Id::Source(_) => return false,
        };
        self.has(track) && self.tune == *found
    }

    /// Whether `track` is the same tune, though it may be elsewhere.
    pub fn is_copy(&self, track: &Track) -> bool {
        match &track.id {
            Id::Entry { tune, .. } => tune.is_some() && self.tune == *tune,
            Id::Source(_) => false,
        }
    }

    /// Whether `track` is here, however the user came upon it.
    fn has(&self, track: &Track) -> bool {
        track.place() == Some((self.collection, &self.entry.path))
    }
}

/// What is in a place, in the order on screen, where some may be left out. Copies share the
/// items.
#[derive(Clone)]
pub struct List {
    place: Place,
    items: Arc<[Item]>,
    arrangement: Arrangement,
}

impl List {
    pub fn new(place: Place, items: Vec<Item>) -> Self {
        Self {
            place,
            arrangement: Arrangement::plain(items.len()),
            items: items.into(),
        }
    }

    /// The tunes `names` in a folder of the first collection.
    #[cfg(test)]
    pub fn of_tunes(folder: &str, names: &[&str]) -> Self {
        let item = |name: &&str| Item {
            collection: 0,
            entry: Entry::at(name, Kind::Tune),
            tune: None,
        };
        let path = folder.to_string();
        let place = Place::Folder {
            collection: 0,
            path,
        };
        Self::new(place, names.iter().map(item).collect())
    }

    pub const fn place(&self) -> &Place {
        &self.place
    }

    pub const fn arrangement(&self) -> &Arrangement {
        &self.arrangement
    }

    /// How many are on screen.
    pub fn len(&self) -> usize {
        self.arrangement.len()
    }

    /// All there are, in the order that they have by themselves.
    pub fn items(&self) -> impl ExactSizeIterator<Item = &Item> {
        self.items.iter()
    }

    /// The same in another order, or only some of it.
    pub fn arranged(&self, arrangement: Arrangement) -> Self {
        Self {
            arrangement,
            ..self.clone()
        }
    }

    /// Whether both show the same in the same order.
    pub fn is(&self, other: &Self) -> bool {
        self.shares_items(other) && self.arrangement == other.arrangement
    }

    /// Whether both have the very same items, in whatever order.
    pub fn shares_items(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.items, &other.items)
    }

    pub fn item(&self, row: usize) -> Option<&Item> {
        self.items.get(self.arrangement.item(row)?)
    }

    /// Which item `track` is, wherever it is on screen.
    pub fn position(&self, track: &Track) -> Option<usize> {
        self.items.iter().position(|item| item.has(track))
    }

    /// Which item is the same as `other` of another list, or a copy of it elsewhere.
    pub fn find(&self, other: &Item) -> Option<usize> {
        let other = other.track();
        self.position(&other).or_else(|| self.copy_of(&other))
    }

    fn copy_of(&self, track: &Track) -> Option<usize> {
        self.items.iter().position(|item| item.is_copy(track))
    }

    /// The tune in `row`, unless there is a folder.
    pub fn track(&self, row: usize) -> Option<Track> {
        let item = self.item(row)?;
        (item.entry.kind == Kind::Tune).then(|| item.track())
    }

    /// Where exactly this tune is, or a copy of it, if it is on screen.
    pub fn row_of(&self, track: &Track) -> Option<usize> {
        let item = self.items.iter().position(|item| item.is(track));
        let item = item.or_else(|| self.copy_of(track))?;
        self.arrangement.row_of(item)
    }

    /// The next tune after `row`, and its row. The first follows the last.
    pub fn after(&self, row: usize) -> Option<(usize, Track)> {
        let mut rows = (row + 1..self.len()).chain(0..=row);
        rows.find_map(|row| Some((row, self.track(row)?)))
    }
}
