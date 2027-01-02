// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The tunes of a source, in the one form that everything is looked up in.

use crate::{Checksum, Names, Platform, sid};
use std::sync::Arc;
use std::time::Duration;

/// Sorted by path, with each path once.
pub struct Table {
    rows: Vec<Row>,
    /// Every row that has one, sorted by checksum. Smaller and quicker to make than a
    /// hash map.
    by_checksum: Vec<(Checksum, usize)>,
}

#[derive(Clone)]
pub struct Row {
    /// Whether it is a folder that has to be opened to see what is in it.
    pub is_folder: bool,
    /// Below the root of the source, without a `/` in front.
    pub path: String,
    /// Path, title and author, to search in.
    lowercase: String,
    /// What the source calls it, if anything.
    pub title: Option<String>,
    pub author: Option<String>,
    /// What it belongs to, such as a game.
    pub album: Option<String>,
    pub note: Option<Arc<Note>>,
    /// Only if the source tells, as nobody downloads everything to find out.
    pub checksum: Option<Checksum>,
    pub format: Option<&'static str>,
    pub platform: Platform,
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
        let mut by_checksum: Vec<_> = checksums
            .filter_map(|(at, row)| Some((row.checksum?, at)))
            .collect();
        by_checksum.sort_unstable();
        Self { rows, by_checksum }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Where in `rows` the one at `path` is.
    pub fn position(&self, path: &str) -> Option<usize> {
        let rows = &self.rows;
        rows.binary_search_by(|row| row.path.as_str().cmp(path))
            .ok()
    }

    /// Where in `rows` files with this checksum are, sorted by path.
    pub fn with_checksum(&self, checksum: Checksum) -> impl Iterator<Item = usize> {
        let start = self.by_checksum.partition_point(|(it, _)| *it < checksum);
        let those = self.by_checksum[start..].iter();
        those
            .take_while(move |(it, _)| *it == checksum)
            .map(|(_, at)| *at)
    }

    /// Those in and below `folder`, which is `""` for the top: their paths from there,
    /// and where they are in `rows`.
    pub fn below(&self, folder: &str) -> impl Iterator<Item = (&str, usize)> {
        let folder = match folder {
            "" => String::new(),
            _ => format!("{folder}/"),
        };
        let start = self.rows.partition_point(|row| row.path < folder);
        let rows = self.rows.iter().enumerate().skip(start);
        rows.map_while(move |(at, row)| Some((row.path.strip_prefix(&folder)?, at)))
    }
}

impl Row {
    /// A C64 tune without a note or lengths, but which can be found by all it has.
    pub fn sid(
        path: &str,
        title: Option<String>,
        author: Option<String>,
        checksum: Checksum,
    ) -> Self {
        Self {
            is_folder: false,
            lowercase: words_of(path, [title.as_deref(), author.as_deref()]),
            path: path.to_string(),
            title,
            author,
            album: None,
            note: None,
            checksum: Some(checksum),
            format: Some(sid::FORMAT),
            platform: Platform::C64,
            lengths: vec![],
        }
    }

    /// One of which only the path is known, and what that tells.
    pub fn listed(path: &str, names: Names) -> Self {
        Self {
            is_folder: false,
            lowercase: words_of(path, [Some(&names.title), names.author.as_deref()]),
            path: path.to_string(),
            title: Some(names.title),
            author: names.author,
            album: names.album,
            note: None,
            checksum: None,
            format: Some(names.format),
            platform: names.platform,
            lengths: vec![],
        }
    }

    /// A song that was found in an archive, where its `path` leads to.
    pub fn packed(path: &str, names: Names, format: Option<&'static str>) -> Self {
        Self {
            format,
            ..Self::listed(path, names)
        }
    }

    /// A folder called `title`. Nobody knows the format of what is in it.
    pub fn folder(path: &str, title: String, author: Option<String>, platform: Platform) -> Self {
        Self {
            is_folder: true,
            format: None,
            ..Self::listed(
                path,
                Names {
                    title,
                    author,
                    album: None,
                    format: "",
                    platform,
                },
            )
        }
    }

    /// Whether `word`, in lower case, is in anything known about the tune.
    pub fn has(&self, word: &str) -> bool {
        // The note last, as most searches need no more.
        self.lowercase.contains(word)
            || (self.note.as_ref()).is_some_and(|note| note.lowercase.contains(word))
    }
}

/// The words to find a tune by. Names that are in the path anyway are left out, as large
/// archives have nothing else.
fn words_of(path: &str, names: [Option<&str>; 2]) -> String {
    let names = names.into_iter().flatten();
    let names = names.filter(|name| !path.contains(name));
    let words: Vec<_> = [path].into_iter().chain(names).collect();
    searchable(&words.join("\n"))
}

/// `text` as it is searched in and for, whatever the case.
pub fn searchable(text: &str) -> String {
    // The one letter whose lower case depends on where in a word it is.
    text.to_lowercase().replace('\u{3c2}', "\u{3c3}")
}

/// Whether no part of `path` leads anywhere but further down.
pub fn is_plain(path: &str) -> bool {
    path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// The folder of what is at `path`, with the `/` that ends it.
pub fn folder(path: &str) -> &str {
    &path[..path.len() - name(path).len()]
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
