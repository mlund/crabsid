// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Music in folders of the user's own, which publish no lists.

use crate::records::{self, Content, Record};
use crate::shared::Shared;
use crate::sid::{self, Header, is_sid};
use crate::source::Snapshot;
use crate::table::{Note, Row, Table, searchable};
use crate::{Checksum, File, Host, Listing, SourceId};
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::sync::Arc;

/// Names the records below a root, where no tune can have that name.
const RECORDS: &str = ".retro-catalog";

/// A folder, as the last scan found it.
#[derive(Default)]
pub struct Files(Shared<State>);

#[derive(Clone, Default)]
struct State {
    /// `None` until something was saved or scanned.
    last: Option<Arc<Scan>>,
    /// Whether `last` is also what the host has. Not known once a save was given up.
    is_saved: bool,
    /// How the last scan since the start ended, if one did.
    outcome: Option<Outcome>,
}

struct Scan {
    /// Sorted by path, with each path once.
    records: Vec<Record>,
    /// Of those that are music.
    table: Arc<Table>,
    /// Whether everything could be read.
    is_complete: bool,
}

/// The address of something that could not be read, if there was any.
type Outcome = Result<(), String>;

impl Files {
    pub fn snapshot(&self) -> Snapshot {
        let last = self.0.get().last;
        Snapshot {
            is_complete: last.as_ref().is_some_and(|scan| scan.is_complete),
            table: last.map(|scan| scan.table.clone()),
        }
    }

    /// Shows what was saved, then looks for changes: once, or whenever `refresh` asks.
    pub async fn prepare(&self, host: &impl Host, id: &SourceId, refresh: bool) -> io::Result<()> {
        if self.0.get().last.is_none() {
            self.use_saved(host, id).await;
        }
        if refresh || self.0.get().outcome.is_none() {
            self.scan(host, id).await?;
        }
        let outcome = self.0.get().outcome.unwrap_or(Ok(()));
        outcome.map_err(|address| {
            let why = format!("some files could not be read, such as {address}");
            io::Error::other(why)
        })
    }

    async fn use_saved(&self, host: &impl Host, id: &SourceId) {
        let saved = host.kept(&id.address(RECORDS)).await;
        if let Some((records, is_complete)) = saved.and_then(|bytes| records::decode(&bytes)) {
            let scan = Arc::new(Scan::new(records, is_complete));
            self.0.update(|state| {
                state.last = Some(scan);
                state.is_saved = true;
            });
        }
    }

    /// Replaces the last scan, if there is one, only once the new one is saved: they
    /// must not differ.
    async fn scan(&self, host: &impl Host, id: &SourceId) -> io::Result<()> {
        let listing = host.list(id.folder()).await?;
        let State { last, is_saved, .. } = self.0.get();
        let old = last.as_ref().map(|scan| &scan.records[..]);
        if old.is_some_and(|old| !old.is_empty()) && listing == Listing::default() {
            return Err(empty(id));
        }
        let (records, outcome) = look_through(host, id, listing, old.unwrap_or_default()).await;
        let is_complete = outcome.is_ok();
        let is_same = |scan: &Scan| scan.is_complete == is_complete && scan.records == records;
        let new = if is_saved && last.as_deref().is_some_and(is_same) {
            last
        } else {
            let bytes = records::encode(&records, is_complete);
            let scan = Some(Arc::new(Scan::new(records, is_complete)));
            self.0.update(|state| {
                state.is_saved = false;
                // Better than nothing, if it cannot be saved.
                state.last = state.last.take().or_else(|| scan.clone());
            });
            host.keep(&id.address(RECORDS), &bytes).await?;
            scan
        };
        self.0.update(|state| {
            state.last = new;
            state.is_saved = true;
            state.outcome = Some(outcome);
        });
        Ok(())
    }
}

/// Some systems leave an empty folder where a drive was, and nobody can tell that from
/// one whose files were all deleted.
fn empty(id: &SourceId) -> io::Error {
    let why = format!("{} is empty, as if its drive were missing", id.folder());
    io::Error::new(io::ErrorKind::NotFound, why)
}

impl Scan {
    fn new(records: Vec<Record>, is_complete: bool) -> Self {
        let table = Arc::new(Table::new(records.iter().filter_map(row).collect()));
        Self {
            records,
            table,
            is_complete,
        }
    }
}

/// Records of what is in `listing`, where only what is not in `old` is read. Old ones
/// stay if their files may still be there.
async fn look_through(
    host: &impl Host,
    id: &SourceId,
    listing: Listing,
    old: &[Record],
) -> (Vec<Record>, Outcome) {
    let mut unreadable = listing.unreadable;
    let mut new = BTreeMap::new();
    for file in listing.files.into_iter().filter(can_be_music) {
        let path = file.path.clone();
        match look_at(host, id, file, old).await {
            Ok(record) => drop(new.insert(path, record)),
            Err(_) => unreadable.push(path),
        }
    }
    for record in behind(old, &unreadable) {
        let place = new.entry(record.path.clone());
        place.or_insert_with(|| record.clone());
    }
    let first = unreadable.first().map(|path| id.address(path));
    (new.into_values().collect(), first.map_or(Ok(()), Err))
}

async fn look_at(
    host: &impl Host,
    id: &SourceId,
    file: File,
    old: &[Record],
) -> io::Result<Record> {
    if let Some(record) = unchanged(&file, old) {
        return Ok(record.clone());
    }
    let bytes = host.download(&id.address(&file.path)).await?;
    Ok(record(file, &bytes))
}

/// Those of `old` that are, or are in, something `unreadable`.
fn behind<'a>(old: &'a [Record], unreadable: &[String]) -> impl Iterator<Item = &'a Record> {
    // A lost drive makes as many as there are files.
    let unreadable: HashSet<_> = unreadable.iter().map(String::as_str).collect();
    let is_unreadable = move |path: &str| unreadable.contains(path);
    let old = old.iter();
    old.filter(move |record| with_folders(&record.path).any(&is_unreadable))
}

fn unchanged<'a>(file: &File, old: &'a [Record]) -> Option<&'a Record> {
    let at = old.binary_search_by(|record| record.path.cmp(&file.path));
    let record = &old[at.ok()?];
    (record.size == file.size && record.stamp == file.stamp).then_some(record)
}

/// `path` and every folder that it is in, up to the root, which is `""`.
fn with_folders(path: &str) -> impl Iterator<Item = &str> {
    let folders = path.match_indices('/').map(|(at, _)| &path[..at]);
    folders.chain(["", path])
}

fn record(file: File, bytes: &[u8]) -> Record {
    let tune = is_sid(bytes).then(|| Content {
        checksum: Checksum::of(bytes),
        header: Header::of(bytes),
    });
    Record {
        path: file.path,
        size: file.size,
        stamp: file.stamp,
        tune,
    }
}

fn row(record: &Record) -> Option<Row> {
    let Content { checksum, header } = record.tune.as_ref()?;
    let (title, author) = (header.title.clone(), header.author.clone());
    let mut row = Row::sid(&record.path, title, author, *checksum);
    row.note = header.released.as_ref().map(|released| {
        Arc::new(Note {
            about: Some(released.clone()),
            lowercase: searchable(released),
        })
    });
    Some(row)
}

/// Whether it is worth reading, as a folder may hold anything.
fn can_be_music(file: &File) -> bool {
    file.size <= sid::MAX_SIZE && sid::is_path(&file.path)
}
