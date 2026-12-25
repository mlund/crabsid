// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The lists that HVSC publishes about itself.

use crate::{Checksum, TuneId};
use std::collections::HashMap;
use std::io;
use std::time::Duration;

/// What users know the collection by, and its top folder here.
pub const SOURCE: &str = "HVSC";
pub const FORMAT: &str = "SID";
/// Every tune, with its checksum and lengths.
pub const SONGLENGTHS: &str = "DOCUMENTS/Songlengths.md5";
pub const EXTENSION: &str = ".sid";
/// Not in any path of HVSC.
const SPECIAL: [char; 4] = ['%', '\\', '?', '#'];
/// The only top folder that is sorted by composer.
const MUSICIANS: &str = "MUSICIANS/";
/// Before a path in Songlengths, where it is a comment.
const PATH_MARK: &str = "; /";

const SID_MAGIC: [&[u8]; 2] = [b"PSID", b"RSID"];
const SID_DATA_OFFSET: usize = 0x06;
const SID_LOAD_ADDRESS: usize = 0x08;
/// The size of the first version's header; later ones are longer.
const SID_HEADER: usize = 0x76;

/// What some tunes are called or cover.
pub const STIL: &str = "DOCUMENTS/STIL.txt";
/// STIL aligns its labels, which tells them from the same words in a comment.
const LABEL_WIDTH: usize = 8;
const NAME: &str = "   NAME:";
const TITLE: &str = "  TITLE:";
const ARTIST: &str = " ARTIST:";
const AUTHOR: &str = " AUTHOR:";

/// All tunes, sorted by path.
pub struct Songs {
    songs: Vec<Song>,
    by_checksum: HashMap<Checksum, usize>,
}

pub struct Song {
    pub id: TuneId,
    pub checksum: Checksum,
    /// Of each subsong.
    pub lengths: Vec<Duration>,
    /// The path, to search in.
    pub lowercase: String,
}

impl Songs {
    /// Reads `Songlengths.md5`.
    ///
    /// # Errors
    /// If it has no tunes, such as the page of a server that is busy.
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        let text = decode_latin1(bytes);
        let mut path = None;
        let mut songs = vec![];
        for line in text.lines() {
            if let Some(next) = line.strip_prefix(PATH_MARK) {
                path = Some(next.trim_end());
            } else if let Some((checksum, lengths)) = checksum_and_lengths(line) {
                // Each path is for the line below it, and no other.
                let id = path.take().and_then(TuneId::in_hvsc);
                songs.extend(id.map(|id| Song::new(id, checksum, lengths)));
            }
        }
        if songs.is_empty() {
            return Err(wrong(SONGLENGTHS));
        }
        Ok(Self::new(songs))
    }

    fn new(mut songs: Vec<Song>) -> Self {
        songs.sort_by(|a, b| a.path().cmp(b.path()));
        songs.dedup_by(|a, b| a.id == b.id);
        let checksums = songs.iter().map(|song| song.checksum);
        let by_checksum = checksums.enumerate().map(|(at, sum)| (sum, at)).collect();
        Self { songs, by_checksum }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Song> {
        self.songs.iter()
    }

    pub fn get(&self, path: &str) -> Option<&Song> {
        let found = self.songs.binary_search_by(|it| it.path().cmp(path));
        found.ok().map(|at| &self.songs[at])
    }

    pub fn with_checksum(&self, checksum: &Checksum) -> Option<&Song> {
        self.by_checksum.get(checksum).map(|&at| &self.songs[at])
    }

    /// Those in and below `folder`, which is `""` for the top, with their paths from
    /// there.
    pub fn below(&self, folder: &str) -> impl Iterator<Item = (&str, &Song)> {
        let folder = match folder {
            "" => String::new(),
            _ => format!("{folder}/"),
        };
        let start = self.songs.partition_point(|it| it.path() < folder.as_str());
        self.songs[start..]
            .iter()
            .map_while(move |it| Some((it.path().strip_prefix(&folder)?, it)))
    }
}

impl Song {
    fn new(id: TuneId, checksum: Checksum, lengths: Vec<Duration>) -> Self {
        Self {
            lowercase: id.hvsc_path().to_lowercase(),
            id,
            checksum,
            lengths,
        }
    }

    /// Below the top of HVSC, without a `/` in front.
    pub fn path(&self) -> &str {
        self.id.hvsc_path()
    }

    pub fn title(&self) -> String {
        let name = self.path().rsplit('/').next().unwrap_or_default();
        words(&name[..name.len() - EXTENSION.len()])
    }

    /// The composer or group whose folder this is in, as HVSC writes them: turning
    /// `Hubbard Rob` around would do the same to `Mitch and Dane`.
    pub fn author(&self) -> Option<String> {
        let (_letter, rest) = self.path().strip_prefix(MUSICIANS)?.split_once('/')?;
        let (author, _) = rest.split_once('/')?;
        Some(words(author))
    }
}

/// What STIL says about tunes, by path.
pub struct Notes(HashMap<String, Note>);

#[derive(Default)]
pub struct Note {
    /// The first name of a subsong, or else what the tune covers.
    pub about: Option<String>,
    /// Everything but comments, to search in.
    pub lowercase: String,
    /// Whether the last line was the title in `about`, so that its artist is next.
    wants_artist: bool,
}

impl Notes {
    /// Reads `STIL.txt`.
    ///
    /// # Errors
    /// If it is about no tune, such as the page of a server that is busy.
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        let text = decode_latin1(bytes);
        let mut notes = HashMap::new();
        let mut current = None;
        for line in text.lines() {
            if let Some(path) = line.strip_prefix('/') {
                let path = Some(path.trim_end()).filter(|path| is_tune(path));
                current = path.map(|path| notes.entry(path.to_string()).or_default());
            } else if let Some(note) = &mut current {
                Note::add(note, line);
            }
        }
        if notes.is_empty() {
            return Err(wrong(STIL));
        }
        Ok(Self(notes))
    }

    pub fn get(&self, path: &str) -> Option<&Note> {
        self.0.get(path)
    }
}

impl Note {
    fn add(&mut self, line: &str) {
        let Some((label, text)) = line.split_at_checked(LABEL_WIDTH) else {
            return;
        };
        if ![NAME, TITLE, ARTIST, AUTHOR].contains(&label) {
            return;
        }
        let text = text.trim();
        self.lowercase.push_str(&text.to_lowercase());
        self.lowercase.push('\n');
        self.describe(label, text);
    }

    fn describe(&mut self, label: &str, text: &str) {
        let wants_artist = std::mem::take(&mut self.wants_artist);
        match (label, &mut self.about) {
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
/// address or on a disk, such as leading elsewhere.
pub fn is_tune(path: &str) -> bool {
    let is_plain = |part: &str| !matches!(part, "" | "." | "..");
    let is_special = |it: char| it.is_control() || SPECIAL.contains(&it);
    path.to_ascii_lowercase().ends_with(EXTENSION)
        && path.split('/').all(is_plain)
        && !path.contains(is_special)
}

/// Whether a player could make something of `file`, unlike of one cut short.
pub fn is_sid(file: &[u8]) -> bool {
    let has_magic = SID_MAGIC.iter().any(|magic| file.starts_with(magic));
    let word = |at: usize| Some(u16::from_be_bytes(*file.get(at..)?.first_chunk()?));
    let (Some(data_at), Some(load_at)) = (word(SID_DATA_OFFSET), word(SID_LOAD_ADDRESS)) else {
        return false;
    };
    let data_at = usize::from(data_at);
    // Without an address in the header, one precedes the code.
    let code_at = data_at + if load_at == 0 { size_of::<u16>() } else { 0 };
    has_magic && data_at >= SID_HEADER && code_at < file.len()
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

/// Latin-1 has the first letters of Unicode, in the same places.
fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().copied().map(char::from).collect()
}

fn words(name: &str) -> String {
    name.replace('_', " ")
}

pub fn wrong(what: &str) -> io::Error {
    let why = format!("{what} is not what it should be");
    io::Error::new(io::ErrorKind::InvalidData, why)
}
