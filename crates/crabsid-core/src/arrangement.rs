// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Rows to show, and the order they are in.

use crate::collection::{Details, Kind};
use std::cmp::Ordering;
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
    /// Whether the music is from here now.
    pub is_playing: bool,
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
            is_playing: false,
        }
    }

    /// Adds what a collection knows, if anything.
    pub(crate) fn with(self, details: Option<Details>) -> Self {
        let Some(details) = details else {
            return self;
        };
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

/// What rows can be sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    /// [`Row::title`]
    Title,
    /// [`Row::author`]
    Author,
    /// [`Row::format`]
    Format,
    /// [`Row::length`]
    Length,
    /// [`Row::source`]
    Source,
}

/// An order to show rows in. Folders come first, by name; where nothing is known, last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Order {
    /// What to compare.
    pub by: Column,
    /// From the last to the first.
    pub is_reversed: bool,
}

/// Which item is in which row. Items stay where they are, whatever the order on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrangement {
    items: Arc<[usize]>,
    /// The row of each item, as the cursor is looked up in every frame.
    rows: Arc<[usize]>,
}

impl Arrangement {
    /// The order that `count` items are in by themselves.
    pub fn plain(count: usize) -> Self {
        let rows: Arc<[usize]> = (0..count).collect();
        Self {
            items: Arc::clone(&rows),
            rows,
        }
    }

    /// `items` has each one once.
    fn of(items: Vec<usize>) -> Self {
        let mut rows = vec![0; items.len()];
        for (row, item) in items.iter().enumerate() {
            rows[*item] = row;
        }
        Self {
            items: items.into(),
            rows: rows.into(),
        }
    }

    /// `rows` in this `order`; those that are equal stay as they come. Without one, no row
    /// is looked at.
    pub fn sorted(rows: impl ExactSizeIterator<Item = Row>, order: Option<Order>) -> Self {
        let Some(order) = order else {
            return Self::plain(rows.len());
        };
        let keys: Vec<_> = rows.map(|row| Key::of(row, order.by)).collect();
        let mut items: Vec<_> = (0..keys.len()).collect();
        items.sort_by(|a, b| keys[*a].compare(&keys[*b], order.is_reversed));
        Self::of(items)
    }

    /// Keeps items of the same group together, in the order of the groups.
    pub fn grouped(&self, groups: impl Iterator<Item = usize>) -> Self {
        let groups: Vec<_> = groups.collect();
        let mut items = self.items.to_vec();
        items.sort_by_key(|item| groups[*item]);
        Self::of(items)
    }

    /// Adds another item in the last row.
    pub fn push(&mut self) {
        let items = self.items.iter().copied();
        *self = Self::of(items.chain([self.len()]).collect());
    }

    /// Leaves out the item in `row`, and counts those after it anew.
    pub fn remove(&mut self, row: usize) {
        let Some(gone) = self.item(row) else {
            return;
        };
        let others = self.items.iter().filter(|item| **item != gone);
        let counted = others.map(|item| item - usize::from(*item > gone));
        *self = Self::of(counted.collect());
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn item(&self, row: usize) -> Option<usize> {
        self.items.get(row).copied()
    }

    /// What is in `row`, or in the last one if there are fewer.
    pub fn nearest(&self, row: usize) -> usize {
        self.item(row).or(self.items.last().copied()).unwrap_or(0)
    }

    pub fn row_of(&self, item: usize) -> Option<usize> {
        self.rows.get(item).copied()
    }
}

/// What to compare of a row.
struct Key {
    kind: Kind,
    /// Nothing, if that is not known.
    value: Option<Value>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    Text(String),
    Length(Duration),
}

impl Key {
    fn of(row: Row, by: Column) -> Self {
        let text = |text: String| Value::Text(text.to_lowercase());
        let value = match by {
            // Little is known of folders but their names.
            _ if row.kind == Kind::Folder => Some(text(row.title)),
            Column::Title => Some(text(row.title)),
            Column::Author => row.author.map(text),
            Column::Format => row.format.map(text),
            Column::Length => row.length.map(Value::Length),
            Column::Source => row.source.map(text),
        };
        Self {
            kind: row.kind,
            value,
        }
    }

    fn compare(&self, other: &Self, is_reversed: bool) -> Ordering {
        let values = match (&self.value, &other.value) {
            (Some(a), Some(b)) if is_reversed && self.kind == Kind::Tune => b.cmp(a),
            (Some(a), Some(b)) => a.cmp(b),
            // Those that are known first.
            (a, b) => b.is_some().cmp(&a.is_some()),
        };
        self.kind.cmp(&other.kind).then(values)
    }
}
