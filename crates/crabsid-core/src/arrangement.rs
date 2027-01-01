// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Rows to show, and the order they are in.

use crate::collection::{Details, Kind};
use std::sync::Arc;
use std::time::Duration;

/// A tune or folder, as far as is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// What it is called; the name of its file if nobody knows better.
    pub title: String,
    /// Who made it, often the surname first.
    pub author: Option<String>,
    /// More about it, such as whose music it covers.
    pub about: Option<String>,
    /// The kind of file.
    pub format: Option<String>,
    /// How long the [`subsong`](Self::subsong) lasts, or else the first.
    pub length: Option<Duration>,
    /// The one saved in the playlist.
    pub subsong: Option<u16>,
    /// The collection it is in.
    pub source: Option<String>,
    /// Whether to open or to play it.
    pub kind: Kind,
}

impl Row {
    /// Something of which only the `name` is known.
    pub fn new(name: &str, kind: Kind) -> Self {
        Self {
            title: name.to_string(),
            author: None,
            about: None,
            format: None,
            length: None,
            subsong: None,
            source: None,
            kind,
        }
    }

    /// Adds what a collection knows.
    pub(crate) fn with(self, details: Details) -> Self {
        let subsong = usize::from(self.subsong.unwrap_or(1));
        let length = subsong
            .checked_sub(1)
            .and_then(|it| details.lengths.get(it));
        Self {
            length: length.copied(),
            title: Some(details.title)
                .filter(|title| !title.is_empty())
                .unwrap_or(self.title),
            author: details.author,
            about: details.about,
            format: details.format,
            ..self
        }
    }
}

/// Which item is in which row. Items stay where they are, whatever the order on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrangement(Arc<[usize]>);

impl Arrangement {
    /// The order that `count` items are in by themselves.
    pub fn plain(count: usize) -> Self {
        Self((0..count).collect())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn item(&self, row: usize) -> Option<usize> {
        self.0.get(row).copied()
    }

    pub fn row_of(&self, item: usize) -> Option<usize> {
        self.0.iter().position(|it| *it == item)
    }
}
