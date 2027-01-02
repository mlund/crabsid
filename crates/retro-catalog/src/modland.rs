// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Modland, the archive of tracker music by format and composer: what it has for the
//! Amiga.

use crate::namesakes::{namesakes, stem};
use crate::table::name;
use crate::unzip::unzip;
use crate::{File, Layout, Names, Platform};
use std::collections::HashMap;
use std::io;
use std::sync::LazyLock;

/// The list of all files, and the only one in its archive.
const LIST: &str = "allmods.zip";
const LIST_INSIDE: &str = "allmods.txt";
/// Twice what there is now.
const LONGEST_LIST: usize = 64 * 1024 * 1024;

const FORMATS: &str = include_str!("formats.txt");
const COMMENT: char = '#';
const SHARED: &str = "shared";

/// Stands for the composer when there is none.
const UNKNOWN: &str = "_unknown";
/// Nothing larger is music for a small computer.
const LARGEST_FILE: u64 = 8 * 1024 * 1024;

pub struct Modland;

/// Before the name of whoever else made the tunes in a folder.
const TOGETHER: &str = "coop-";

impl Layout for Modland {
    fn list(&self) -> &str {
        LIST
    }

    fn folder(&self) -> &str {
        "pub/modules"
    }

    fn read(&self, list: &[u8]) -> io::Result<Vec<File>> {
        let list = unzip(list, LIST_INSIDE, LONGEST_LIST)?;
        let lines = list.split(|&byte| byte == b'\n');
        Ok(lines.filter_map(listed).collect())
    }

    fn tune(&self, path: &str) -> Option<Names> {
        let (folder, format) = format_of(path)?;
        let (_, below_format) = path.split_once('/')?;
        let mut folders = below_format.split('/');
        folders.next_back();
        let composer = folders.next();
        let album = folders.find(|it| !it.starts_with(TOGETHER));
        Some(Names {
            album: album.map(Into::into),
            title: format.title(name(path))?.to_string(),
            author: composer.filter(|it| *it != UNKNOWN).map(Into::into),
            format: folder,
            platform: Platform::Amiga,
        })
    }

    /// Files named like the tune and, if its format shares them, others.
    fn companions<'a>(&self, tune: &str, beside: &[&'a str]) -> Vec<&'a str> {
        let Some((_, format)) = format_of(tune) else {
            return vec![];
        };
        let beside = beside.iter().copied();
        let (tunes, mut others): (Vec<_>, Vec<_>) =
            beside.partition(|it| format.title(it).is_some());
        let mut companions = namesakes(name(tune), others.iter().copied());
        if format.shares {
            others.retain(|name| !companions.contains(name));
            companions.extend(shared(name(tune), &tunes, others));
        }
        companions
    }
}

/// Which of `others`, none of them named like the tune, it may use: those for a
/// variant of it, as `x.ins` is for `x2.dum`, or for none of the `tunes`.
fn shared<'a>(tune: &str, tunes: &[&str], others: Vec<&'a str>) -> Vec<&'a str> {
    let lowercase = tune.to_ascii_lowercase();
    let is_variant = |name: &&str| lowercase.starts_with(&stem(name));
    let (mut shared, mut unclaimed): (Vec<_>, Vec<_>) = others.into_iter().partition(is_variant);
    for tune in tunes {
        let claimed = namesakes(tune, unclaimed.iter().copied());
        unclaimed.retain(|name| !claimed.contains(name));
    }
    shared.extend(unclaimed);
    shared
}

/// How the files of a format are named.
struct Format {
    tags: Vec<&'static str>,
    /// Whether tunes use files that are not named like them.
    shares: bool,
}

impl Format {
    /// What a tune is called whose file has this `name`, such as `tag.title` or
    /// `title.tag`; `None` if it is not that of one.
    fn title<'a>(&self, name: &'a str) -> Option<&'a str> {
        let is_tag = |part: &str| self.tags.iter().any(|tag| part.eq_ignore_ascii_case(tag));
        let after = name.split_once('.').filter(|(first, _)| is_tag(first));
        let before = name.rsplit_once('.').filter(|(_, last)| is_tag(last));
        let before = before.map(|(title, _)| title);
        after.map(|(_, title)| title).or(before)
    }
}

/// By folder.
static BY_FOLDER: LazyLock<HashMap<&str, Format>> = LazyLock::new(|| {
    let lines = FORMATS.lines().filter(|line| !line.starts_with(COMMENT));
    lines.filter_map(format).collect()
});

/// The folder and format in a line of the table.
fn format(line: &'static str) -> Option<(&'static str, Format)> {
    let mut columns = line.split('\t');
    let folder = columns.next()?;
    let tags = columns.next()?.split(' ').collect();
    let shares = columns.next() == Some(SHARED);
    Some((folder, Format { tags, shares }))
}

/// The format that `path` is of, with its name, unless it is of none that plays.
fn format_of(path: &str) -> Option<(&'static str, &'static Format)> {
    let (folder, _) = path.split_once('/')?;
    let (folder, format) = BY_FOLDER.get_key_value(folder)?;
    Some((folder, format))
}

/// Formats of files from elsewhere: those that Modland does not have or tags in another
/// way, and the most common of several that share a tag.
const ELSEWHERE: [(&str, &str); 15] = [
    ("Alcatraz Packer", "alp"),
    ("AMOS", "abk"),
    ("Andrew Parton", "bye"),
    ("Cinemaware", "cin"),
    ("Future Composer 1.3", "fc13"),
    ("Future Composer 1.4", "fc14"),
    ("Jason Brooke", "jcb"),
    ("Jesper Olsen", "jo"),
    ("Martin Walker", "mw"),
    ("OctaMED", "med"),
    // With those that were packed by other programs.
    (
        "Protracker",
        "mod ac1d chan di hmc ksm np2 np3 p41a p4x p5x p60 p60a p6x pha pp10 pp21 pp30 pr1 \
         prom pru2 prun st26 tp3 unic",
    ),
    ("Richard Joseph", "rjp"),
    ("Sierra AGI", "agi"),
    ("Sonix", "smus snx tiny"),
    ("Sound Control", "sct"),
];

/// The title and format that a file called `tag.title` has, wherever it is from. Only
/// with a tag that is known; the format stays open if that could be several.
pub fn tagged(name: &str) -> Option<(&str, Option<&'static str>)> {
    let (tag, title) = name
        .split_once('.')
        .filter(|(_, title)| !title.is_empty())?;
    let is_it = |it: &str| it.eq_ignore_ascii_case(tag);
    if let Some((format, _)) = ELSEWHERE
        .iter()
        .find(|(_, tags)| tags.split(' ').any(is_it))
    {
        return Some((title, Some(format)));
    }
    let formats = BY_FOLDER.iter();
    let mut formats = formats.filter(|(_, format)| format.tags.iter().any(|it| is_it(it)));
    let (format, _) = formats.next()?;
    Some((title, formats.next().is_none().then_some(format)))
}

/// The file in a `line` such as `123<TAB>AHX/Composer/title.ahx`, if it may be of use.
fn listed(line: &[u8]) -> Option<File> {
    let line = str::from_utf8(line).ok()?.trim_end_matches('\r');
    let (size, path) = line.split_once('\t')?;
    format_of(path)?;
    Some(File {
        path: path.to_string(),
        size: size.parse().ok().filter(|&size| size <= LARGEST_FILE)?,
        stamp: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_tell_title_and_format() {
        for (name, expected) in [
            (
                "mod.help tha fool",
                Some(("help tha fool", Some("Protracker"))),
            ),
            ("CUST.title", Some(("title", Some("Delitracker Custom")))),
            ("med.MENU.BIN", Some(("MENU.BIN", Some("OctaMED")))),
            ("p4x.ingame_1", Some(("ingame_1", Some("Protracker")))),
            ("1943.title", None),
            ("mod.", None),
            ("title", None),
        ] {
            assert_eq!(tagged(name), expected, "{name}");
        }
    }
}
