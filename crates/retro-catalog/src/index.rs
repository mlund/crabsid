// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Looking things up in the lists, once they are here.

use crate::hvsc::{self, Note, Notes, Song, Songs};
use crate::{Checksum, Entry, Found, Tune, TuneId};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// Both lists, each replaced on its own. Only `songs` says which tunes there are.
#[derive(Clone, Default)]
pub struct Index {
    pub songs: Option<Arc<Songs>>,
    pub notes: Option<Arc<Notes>>,
}

impl Index {
    pub fn search(&self, text: &str, limit: usize) -> Option<Found> {
        let text = text.to_lowercase();
        let words: Vec<_> = text.split_whitespace().collect();
        let (mut total, mut tunes) = (0, vec![]);
        for song in self.songs.as_ref()?.iter() {
            if self.matches(song, &words) {
                total += 1;
                if tunes.len() < limit {
                    tunes.push(self.tune(song));
                }
            }
        }
        Some(Found {
            total,
            tunes,
            is_complete: self.notes.is_some(),
        })
    }

    /// Whether every one of `words` is in the path or the notes.
    fn matches(&self, song: &Song, words: &[&str]) -> bool {
        let in_note = |word| {
            self.note(song)
                .is_some_and(|it| it.lowercase.contains(word))
        };
        // The path first, as most searches need no more.
        let mut words = words.iter();
        words.all(|word| song.lowercase.contains(word) || in_note(*word))
    }

    fn note(&self, song: &Song) -> Option<&Note> {
        self.notes.as_ref()?.get(song.path())
    }

    /// What is in `folder`: other folders first, then by name whatever the case.
    pub fn browse(&self, folder: &str) -> Option<Vec<Entry>> {
        let songs = self.songs.as_ref()?;
        if folder.is_empty() {
            return Some(vec![Entry::folder("", hvsc::SOURCE)]);
        }
        let Some(path) = path_in_hvsc(folder) else {
            return Some(vec![]);
        };
        let (mut folders, mut tunes) = (BTreeMap::new(), BTreeMap::new());
        for (rest, song) in songs.below(path) {
            // The name itself comes second, as some differ only in case.
            if let Some((name, _)) = rest.split_once('/') {
                folders.insert((name.to_lowercase(), name), Entry::folder(folder, name));
            } else {
                tunes.insert((rest.to_lowercase(), rest), Entry::Tune(self.tune(song)));
            }
        }
        Some(folders.into_values().chain(tunes.into_values()).collect())
    }

    pub fn find(&self, id: &TuneId) -> Option<Tune> {
        self.song(id).map(|song| self.tune(song))
    }

    pub fn checksum(&self, id: &TuneId) -> Option<Checksum> {
        Some(self.song(id)?.checksum)
    }

    pub fn lengths(&self, checksum: &Checksum) -> Option<Vec<Duration>> {
        let song = self.songs.as_ref()?.with_checksum(checksum)?;
        Some(song.lengths.clone())
    }

    fn song(&self, id: &TuneId) -> Option<&Song> {
        self.songs.as_ref()?.get(id.hvsc_path())
    }

    fn tune(&self, song: &Song) -> Tune {
        Tune {
            id: song.id.clone(),
            title: song.title(),
            author: song.author(),
            about: self.note(song).and_then(|note| note.about.clone()),
            format: hvsc::FORMAT,
            source: hvsc::SOURCE,
            checksum: Some(song.checksum),
        }
    }
}

/// Where `folder` is in HVSC, whose top is `""`.
fn path_in_hvsc(folder: &str) -> Option<&str> {
    match folder.strip_prefix(hvsc::SOURCE)? {
        "" => Some(""),
        path => path.strip_prefix('/').filter(|path| !path.is_empty()),
    }
}
