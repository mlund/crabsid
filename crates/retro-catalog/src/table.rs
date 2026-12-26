// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The tunes of a source, in the one form that everything is looked up in.

use crate::Checksum;
use std::sync::Arc;
use std::time::Duration;

/// Sorted by path, with each path once.
pub struct Table {
    rows: Vec<Row>,
    /// Every row, sorted by checksum. Smaller and quicker to make than a hash map.
    by_checksum: Vec<(Checksum, usize)>,
}

#[derive(Clone)]
pub struct Row {
    /// Below the root of the source, without a `/` in front.
    pub path: String,
    /// Path, title and author, to search in.
    lowercase: String,
    /// What the source calls it, if anything.
    pub title: Option<String>,
    pub author: Option<String>,
    pub note: Option<Arc<Note>>,
    pub checksum: Checksum,
    /// Of each subsong, if known.
    pub lengths: Vec<Duration>,
}

/// More about a tune than its names.
#[derive(Default)]
pub struct Note {
    /// To show.
    pub about: Option<String>,
    /// To search in.
    pub lowercase: String,
}

impl Table {
    pub fn new(mut rows: Vec<Row>) -> Self {
        rows.sort_by(|a, b| a.path.cmp(&b.path));
        rows.dedup_by(|a, b| a.path == b.path);
        let checksums = rows.iter().enumerate();
        let mut by_checksum: Vec<_> = checksums.map(|(at, row)| (row.checksum, at)).collect();
        by_checksum.sort_unstable();
        Self { rows, by_checksum }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn get(&self, path: &str) -> Option<&Row> {
        let found = self
            .rows
            .binary_search_by(|row| row.path.as_str().cmp(path));
        found.ok().map(|at| &self.rows[at])
    }

    /// Where in `rows` files with this checksum are, sorted by path.
    pub fn with_checksum(&self, checksum: Checksum) -> impl Iterator<Item = usize> {
        let start = self.by_checksum.partition_point(|(it, _)| *it < checksum);
        let those = self.by_checksum[start..].iter();
        those
            .take_while(move |(it, _)| *it == checksum)
            .map(|(_, at)| *at)
    }

    /// Those in and below `folder`, which is `""` for the top, with their paths from
    /// there.
    pub fn below(&self, folder: &str) -> impl Iterator<Item = (&str, &Row)> {
        let folder = match folder {
            "" => String::new(),
            _ => format!("{folder}/"),
        };
        let start = self.rows.partition_point(|row| row.path < folder);
        self.rows[start..]
            .iter()
            .map_while(move |row| Some((row.path.strip_prefix(&folder)?, row)))
    }
}

impl Row {
    /// One without a note or lengths, but which can be found by all it has.
    pub fn new(
        path: &str,
        title: Option<String>,
        author: Option<String>,
        checksum: Checksum,
    ) -> Self {
        let names = [title.as_deref(), author.as_deref()].map(Option::unwrap_or_default);
        Self {
            lowercase: searchable(&[path, names[0], names[1]].join("\n")),
            path: path.to_string(),
            title,
            author,
            note: None,
            checksum,
            lengths: vec![],
        }
    }

    /// Whether `word`, in lower case, is in anything known about the tune.
    pub fn has(&self, word: &str) -> bool {
        // The note last, as most searches need no more.
        self.lowercase.contains(word)
            || (self.note.as_ref()).is_some_and(|note| note.lowercase.contains(word))
    }
}

/// `text` as it is searched in and for, whatever the case.
pub fn searchable(text: &str) -> String {
    // The one letter whose lower case depends on where in a word it is.
    text.to_lowercase().replace('\u{3c2}', "\u{3c3}")
}

/// `path` without its folder.
pub fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// What a file is called for people, from its name.
pub fn title(path: &str) -> String {
    let name = name(path);
    words(name.rsplit_once('.').map_or(name, |(stem, _)| stem))
}

/// Archives have no spaces in names.
pub fn words(name: &str) -> String {
    name.replace('_', " ")
}
