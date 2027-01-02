// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Modland, the archive of tracker music by format and composer: what it has for the
//! Amiga.

use crate::namesakes::{namesakes, stem};
use crate::table::name;
use crate::unzip::unzip;
use crate::{Checksum, File, Layout, Names, Platform};
use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;
use std::{io, mem};

/// The list of all files, and the only one in its archive.
const LIST: &str = "allmods.zip";
const LIST_INSIDE: &str = "allmods.txt";
/// Twice what there is now.
const LONGEST_LIST: usize = 64 * 1024 * 1024;

const FORMATS: &str = include_str!("formats.txt");
/// Games and demos that tunes are from, as UnExoticA has the same files. Made by an
/// example of crabsid-core.
const ALBUMS: &str = include_str!("modland_albums.txt");
/// Composers whom HVSC and UnExoticA write in another way, mostly with the surname first.
/// Made by an example of crabsid-core.
const AUTHORS: &str = include_str!("modland_authors.txt");
const COMMENT: char = '#';
const SHARED: &str = "shared";

/// Stands for the composer when there is none.
const UNKNOWN: &str = "_unknown";
/// Nothing larger is music for a small computer.
const LARGEST_FILE: u64 = 8 * 1024 * 1024;

pub struct Modland;

/// Before the name of whoever else made the tunes in a folder.
const TOGETHER: &str = "coop-";
/// Between a game and one of its tunes, as in `some game - level 1`.
const PART: &str = " - ";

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
        let game = folders.find(|it| !it.starts_with(TOGETHER));
        let album = BY_PATH.get(path).map(|it| it.album).or(game);
        Some(Names {
            album: album.map(Into::into),
            title: format.title(name(path))?.to_string(),
            author: composer.filter(|it| *it != UNKNOWN).map(known_as),
            format: folder,
            platform: Platform::Amiga,
        })
    }

    fn checksum(&self, path: &str) -> Option<Checksum> {
        BY_PATH.get(path).map(|it| it.checksum)
    }

    /// Tunes of one composer that start with the same name are from the same game.
    fn compare(&self, tunes: &mut [Names]) {
        let games = games(tunes);
        for tune in tunes {
            let start = start_of(tune);
            let game = start.as_ref().and_then(|start| games.get(start));
            if let Some(game) = game.filter(|game| game.is_better_for(tune)) {
                tune.album = Some(game.name.clone());
            }
            let is_of_game = game.is_some_and(|it| tune.album.as_ref() == Some(&it.name));
            let part = part(tune, is_of_game).map(Into::into);
            tune.title = part.unwrap_or_else(|| mem::take(&mut tune.title));
        }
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

/// A composer with the start of a title, both in simple letters.
type Start = (String, String);

/// `None` if the title has no parts, or starts with the composer.
fn start_of(tune: &Names) -> Option<Start> {
    let (start, _) = tune.title.split_once(PART)?;
    let author = tune.author.as_deref().unwrap_or_default();
    let is_game = !letters(start).is_empty() && !is_same_name(start, author);
    is_game.then(|| (letters(author), letters(start)))
}

/// What tunes with the same start are from.
struct Game {
    name: String,
    /// Whether a list or a folder has the name, and not only the titles.
    is_listed: bool,
}

impl Game {
    /// Than the album that `tune` has. One that fits its title stays, as of a sequel.
    fn is_better_for(&self, tune: &Names) -> bool {
        let (Some(album), Some((_, start))) = (&tune.album, start_of(tune)) else {
            return true;
        };
        self.is_listed && !is_about(&letters(album), &start)
    }
}

/// Every start that tells a game: one that is in a known album, or that several have.
fn games(tunes: &[Names]) -> HashMap<Start, Game> {
    let mut alike: HashMap<Start, Vec<&Names>> = HashMap::new();
    for tune in tunes {
        if let Some(start) = start_of(tune) {
            alike.entry(start).or_default().push(tune);
        }
    }
    let games = alike.into_iter();
    games
        .filter_map(|(start, tunes)| Some((game(&start.1, &tunes)?, start)))
        .map(|(game, start)| (start, game))
        .collect()
}

/// What all `tunes` with this `start` are from. The same file may be in several games, so
/// most of them decide.
fn game(start: &str, tunes: &[&Names]) -> Option<Game> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let albums = tunes.iter().filter_map(|tune| tune.album.as_deref());
    for album in albums.filter(|album| is_about(&letters(album), start)) {
        *counts.entry(album).or_default() += 1;
    }
    let listed = counts.into_iter().max_by_key(|(_, count)| *count);
    let listed = listed.map(|(album, _)| album);
    let title = || tunes[0].title.split_once(PART).map(|(start, _)| start);
    let name = listed.or_else(|| title().filter(|_| tunes.len() > 1))?;
    Some(Game {
        name: name.to_string(),
        is_listed: listed.is_some(),
    })
}

/// Whether `album` may be a longer or the same name for what titles `start` with.
fn is_about(album: &str, start: &str) -> bool {
    /// Fewer letters are in too many names.
    const TELLING: usize = 4;
    album == start || start.len() >= TELLING && album.contains(start)
}

/// The title without the album it starts with, or without its first part if that
/// `is_game`.
fn part(tune: &Names, is_game: bool) -> Option<&str> {
    let album = letters(tune.album.as_deref()?);
    let mut parts = tune.title.match_indices(PART).map(|(at, _)| at);
    let end = parts.find(|end| letters(&tune.title[..*end]) == album);
    let first = || tune.title.find(PART).filter(|_| is_game);
    Some(&tune.title[end.or_else(first)? + PART.len()..])
}

fn is_same_name(a: &str, b: &str) -> bool {
    letters(a) == letters(b) || words(a) == words(b)
}

/// The words of a name in no particular order, as some write the surname first. Split as
/// in the example that makes [`AUTHORS`].
fn words(name: &str) -> Vec<String> {
    let words = name.split(|it: char| !it.is_alphanumeric());
    let mut words: Vec<_> = words.filter(|it| !it.is_empty()).map(letters).collect();
    words.sort();
    words
}

/// A name without what people write in different ways.
fn letters(name: &str) -> String {
    let letters = name.chars().filter(|it| it.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// A tune that `UnExoticA` has, too.
struct Shared {
    checksum: Checksum,
    album: &'static str,
}

/// By the path of the tune here.
static BY_PATH: LazyLock<HashMap<&str, Shared>> = LazyLock::new(|| {
    let shared = |(path, rest): (_, &'static str)| {
        let (checksum, album) = rest.split_once('\t')?;
        let checksum = checksum.parse().ok()?;
        Some((path, Shared { checksum, album }))
    };
    pairs(ALBUMS).into_iter().filter_map(shared).collect()
});
/// The names of composers elsewhere by those here.
static BY_COMPOSER: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| pairs(AUTHORS));

/// What is before and after the tab in each line of a `list`.
fn pairs(list: &'static str) -> HashMap<&'static str, &'static str> {
    let lines = list.lines().filter(|line| !line.starts_with(COMMENT));
    lines.filter_map(|line| line.split_once('\t')).collect()
}

/// The name of a composer that is the same in all sources.
fn known_as(composer: &str) -> String {
    let name = BY_COMPOSER.get(composer).copied();
    name.unwrap_or(composer).to_string()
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

    // A file without a tune would be a typo, or a change of Modland's.
    #[test]
    fn listed_albums_are_of_tunes() {
        assert!(BY_PATH.len() > 2000);
        for (path, shared) in BY_PATH.iter() {
            let names = Modland.tune(path).unwrap();
            assert_eq!(names.album.as_deref(), Some(shared.album), "{path}");
        }
    }

    // Invariant: a composer has one name, by which nobody else here goes.
    #[test]
    fn listed_composers_have_one_name() {
        assert!(BY_COMPOSER.len() > 300);
        for (here, elsewhere) in BY_COMPOSER.iter() {
            assert_eq!(words(here), words(elsewhere));
            assert!(!BY_COMPOSER.contains_key(elsewhere), "{elsewhere}");
        }
    }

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
