// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The lists that HVSC publishes about itself.

use crate::shared::Shared;
use crate::sid::{self, decode_latin1};
use crate::source::Snapshot;
use crate::table::{Note, Row, Table, searchable, title, words};
use crate::{Checksum, Host, SourceId, wrong};
use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

/// Every tune, with its checksum and lengths.
const SONGLENGTHS: &str = "DOCUMENTS/Songlengths.md5";
/// Not in any path of HVSC.
const SPECIAL: [char; 3] = ['%', '?', '#'];
/// The only top folder that is sorted by composer.
const MUSICIANS: &str = "MUSICIANS/";
/// Before a path in Songlengths, where it is a comment.
const PATH_MARK: &str = "; /";

/// What some tunes are called or cover.
const STIL: &str = "DOCUMENTS/STIL.txt";
/// STIL aligns its labels, which tells them from the same words in a comment.
const LABEL_WIDTH: usize = 8;
const NAME: &str = "   NAME:";
const TITLE: &str = "  TITLE:";
const ARTIST: &str = " ARTIST:";
const AUTHOR: &str = " AUTHOR:";

/// HVSC, as far as its lists are here.
#[derive(Default)]
pub struct Hvsc(Shared<Lists>);

/// Only `table` says which tunes there are; `notes` are in it, too.
#[derive(Clone, Default)]
struct Lists {
    table: Option<Arc<Table>>,
    /// For the next table.
    notes: Option<Arc<Notes>>,
}

/// What STIL says about tunes, by path.
struct Notes(HashMap<String, Arc<Note>>);

/// One of the lists.
struct List<T> {
    path: &'static str,
    parse: fn(&[u8]) -> io::Result<T>,
    is_here: fn(&Lists) -> bool,
    put: fn(&mut Lists, T),
}

const SONGS: List<Vec<Row>> = List {
    path: SONGLENGTHS,
    parse: parse_songs,
    is_here: |lists| lists.table.is_some(),
    put: Lists::put_songs,
};

const NOTES: List<Notes> = List {
    path: STIL,
    parse: Notes::parse,
    is_here: |lists| lists.notes.is_some(),
    put: Lists::put_notes,
};

impl Hvsc {
    pub fn snapshot(&self) -> Snapshot {
        let lists = self.0.get();
        Snapshot {
            is_complete: lists.table.is_some() && lists.notes.is_some(),
            table: lists.table,
        }
    }

    /// Loads the lists that are not here yet, or with `refresh` all.
    pub async fn prepare(&self, host: &impl Host, id: &SourceId, refresh: bool) -> io::Result<()> {
        let songs = self.load(host, id, refresh, &SONGS).await;
        // The songs are already of use while the notes load.
        songs.and(self.load(host, id, refresh, &NOTES).await)
    }

    /// Puts a list in its place, where only a refresh replaces one that is there.
    async fn load<T>(
        &self,
        host: &impl Host,
        id: &SourceId,
        refresh: bool,
        list: &List<T>,
    ) -> io::Result<()> {
        let address = id.address(list.path);
        let is_here = || (list.is_here)(&self.0.get());
        let put = |new| self.0.update(|lists| (list.put)(lists, new));
        let use_kept = async || {
            put((list.parse)(&host.kept(&address).await?).ok()?);
            Some(())
        };
        if !refresh && (is_here() || use_kept().await.is_some()) {
            return Ok(());
        }
        let result = download(host, &address, list.parse).await.map(put);
        if refresh && result.is_err() && !is_here() {
            use_kept().await;
        }
        result
    }
}

/// Nothing that `parse` refuses is kept: servers may answer with something else,
/// such as a login page.
async fn download<T>(
    host: &impl Host,
    address: &str,
    parse: fn(&[u8]) -> io::Result<T>,
) -> io::Result<T> {
    let bytes = host.download(address).await?;
    let list = parse(&bytes)?;
    // Only a loss of speed, as the list can be had again.
    let _ = host.keep(address, &bytes).await;
    Ok(list)
}

impl Lists {
    fn put_songs(&mut self, mut songs: Vec<Row>) {
        for song in &mut songs {
            let notes = self.notes.as_ref();
            song.note = notes.and_then(|notes| notes.0.get(&song.path).cloned());
        }
        self.table = Some(Arc::new(Table::new(songs)));
    }

    fn put_notes(&mut self, notes: Notes) {
        self.notes = Some(Arc::new(notes));
        if let Some(table) = self.table.take() {
            self.put_songs(table.rows().to_vec());
        }
    }
}

/// Reads `Songlengths.md5`.
///
/// # Errors
/// If it has no tunes, such as the page of a server that is busy.
fn parse_songs(bytes: &[u8]) -> io::Result<Vec<Row>> {
    let text = decode_latin1(bytes);
    let mut path = None;
    let mut songs = vec![];
    for line in text.lines() {
        if let Some(next) = line.strip_prefix(PATH_MARK) {
            path = Some(next.trim_end());
        } else if let Some((checksum, lengths)) = checksum_and_lengths(line) {
            // Each path is for the line below it, and no other.
            let path = path.take().filter(|path| is_tune(path));
            songs.extend(path.map(|path| song(path, checksum, lengths)));
        }
    }
    if songs.is_empty() {
        return Err(wrong(SONGLENGTHS));
    }
    Ok(songs)
}

fn song(path: &str, checksum: Checksum, lengths: Vec<Duration>) -> Row {
    let mut row = Row::new(path, Some(title(path)), author(path), checksum);
    row.lengths = lengths;
    row
}

/// The composer or group whose folder `path` is in, as HVSC writes them: turning
/// `Hubbard Rob` around would do the same to `Mitch and Dane`.
fn author(path: &str) -> Option<String> {
    let (_letter, rest) = path.strip_prefix(MUSICIANS)?.split_once('/')?;
    let (author, _) = rest.split_once('/')?;
    Some(words(author))
}

/// What is known about a tune while reading on.
#[derive(Default)]
struct Draft {
    /// About the first name of a subsong, or else what the tune covers. Words are
    /// from everything but comments.
    note: Note,
    /// Whether the last line was the title in `about`, so that its artist is next.
    wants_artist: bool,
}

impl Notes {
    /// Reads `STIL.txt`.
    ///
    /// # Errors
    /// If it is about no tune, such as the page of a server that is busy.
    fn parse(bytes: &[u8]) -> io::Result<Self> {
        let text = decode_latin1(bytes);
        let mut notes = HashMap::<_, Draft>::new();
        let mut current = None;
        for line in text.lines() {
            if let Some(path) = line.strip_prefix('/') {
                let path = Some(path.trim_end()).filter(|path| is_tune(path));
                current = path.map(|path| notes.entry(path.to_string()).or_default());
            } else if let Some(draft) = &mut current {
                draft.add(line);
            }
        }
        if notes.is_empty() {
            return Err(wrong(STIL));
        }
        let notes = notes.into_iter();
        let notes = notes.map(|(path, draft)| (path, Arc::new(draft.note)));
        Ok(Self(notes.collect()))
    }
}

impl Draft {
    fn add(&mut self, line: &str) {
        let Some((label, text)) = line.split_at_checked(LABEL_WIDTH) else {
            return;
        };
        if ![NAME, TITLE, ARTIST, AUTHOR].contains(&label) {
            return;
        }
        let text = text.trim();
        self.note.lowercase.push_str(&searchable(text));
        self.note.lowercase.push('\n');
        self.describe(label, text);
    }

    fn describe(&mut self, label: &str, text: &str) {
        let wants_artist = std::mem::take(&mut self.wants_artist);
        match (label, &mut self.note.about) {
            (NAME, about @ None) => *about = Some(text.to_string()),
            (TITLE, about @ None) => {
                *about = Some(without_time(text).to_string());
                self.wants_artist = true;
            }
            (ARTIST, Some(about)) if wants_artist => *about = format!("{about} by {text}"),
            _ => (),
        }
    }
}

/// `title` without where in the tune it is, as in `Jaws (1:07)`.
fn without_time(title: &str) -> &str {
    let is_time = |text: &str| {
        text.contains(':')
            && text
                .chars()
                .all(|it| it.is_ascii_digit() || ":-.".contains(it))
    };
    match title.strip_suffix(')').and_then(|it| it.rsplit_once(" (")) {
        Some((title, time)) if is_time(time) => title,
        _ => title,
    }
}

/// Whether `path` leads to a tune, and nothing in it has a meaning of its own in an
/// address.
pub fn is_tune(path: &str) -> bool {
    sid::is_path(path) && !path.contains(SPECIAL)
}

/// What is in a line such as `<md5>=1:17 0:10.500`.
fn checksum_and_lengths(line: &str) -> Option<(Checksum, Vec<Duration>)> {
    let (checksum, lengths) = line.split_once('=')?;
    let lengths = lengths.split_whitespace().filter_map(length).collect();
    Some((checksum.parse().ok()?, lengths))
}

/// The time in `text`, such as `1:17`, `1:17.500` or, in old lists, `1:17(G)`.
fn length(text: &str) -> Option<Duration> {
    let (minutes, seconds) = text.split('(').next()?.split_once(':')?;
    let (seconds, millis) = seconds.split_once('.').unwrap_or((seconds, "0"));
    // Small enough that no sum of them overflows.
    let [minutes, seconds, millis] = [minutes, seconds, millis].map(|it| it.parse::<u32>().ok());
    let seconds = u64::from(minutes?) * 60 + u64::from(seconds?);
    Some(Duration::from_secs(seconds) + Duration::from_millis(millis?.into()))
}
