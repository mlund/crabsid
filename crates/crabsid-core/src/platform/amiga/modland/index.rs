// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What Modland has for the Amiga, from the list it publishes.
//!
//! Knows nothing of networks or disks, so that a frontend without threads or
//! files, such as a browser, can get the bytes in its own way.

use crate::collection::{Entry, Kind, level};
use crate::engine::LARGEST_FILE;
use crate::platform::amiga::namesakes::{namesakes, stem};
use std::collections::HashMap;
use std::io::{self, Cursor, Read};
use std::sync::LazyLock;
use zip::ZipArchive;

const FORMATS: &str = include_str!("formats.txt");
const COMMENT: char = '#';
const SHARED: &str = "shared";

/// The only file in the archive that Modland publishes.
const LIST: &str = "allmods.txt";
/// Twice what there is now, as a damaged archive may claim to hold anything.
const LONGEST_LIST: u64 = 64 * 1024 * 1024;

/// A few more than any tune has now.
const MOST_COMPANIONS: usize = 16;

/// All tunes that can be played, and what they need.
pub struct Index {
    /// By path, each only once.
    files: Vec<Listed>,
}

/// A file on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: String,
    /// In bytes.
    pub size: u64,
}

struct Listed {
    file: File,
    /// Or else something that a tune may need.
    is_tune: bool,
    /// The path, to search in.
    lowercase: String,
}

impl Index {
    /// Reads Modland's `allmods.zip`.
    ///
    /// # Errors
    /// If it is anything else, such as the page of a server that is busy.
    pub fn parse(zip: &[u8]) -> io::Result<Self> {
        let list = unpack(zip, LONGEST_LIST)?;
        let lines = list.split(|&byte| byte == b'\n');
        let mut files: Vec<_> = lines.filter_map(listed).collect();
        if !files.iter().any(|it| it.is_tune) {
            return Err(io::Error::other("the list of tunes has none"));
        }
        files.sort_unstable_by(|a, b| a.file.path.cmp(&b.file.path));
        files.dedup_by(|a, b| a.file.path == b.file.path);
        Ok(Self { files })
    }

    /// What is in `folder`, sorted for browsing.
    pub fn list(&self, folder: &str) -> Vec<Entry> {
        let paths = self.tunes().map(|it| it.file.path.as_str());
        level(folder, paths, Kind::Tune)
    }

    /// Tunes with every word of `query` in their path, whatever the case.
    pub fn search(&self, query: &str) -> Vec<Entry> {
        let query = query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        self.tunes()
            .filter(|it| words.iter().all(|word| it.lowercase.contains(word)))
            .map(|it| Entry::at(&it.file.path, Kind::Tune))
            .collect()
    }

    /// Every file it takes to play `tune`, itself first; `None` if it is not here.
    pub fn parts(&self, tune: &str) -> Option<Vec<File>> {
        let it = self.find(tune).filter(|it| it.is_tune)?;
        let (folder, name) = tune.rsplit_once('/')?;
        let companions = self
            .companions(folder, name)
            .into_iter()
            .filter_map(|name| self.find(&format!("{folder}/{name}")));
        let parts = [it].into_iter().chain(companions);
        Some(parts.map(|it| it.file.clone()).collect())
    }

    /// Paths from `folder` of what the tune there may need: files named like it and,
    /// if its format shares them, others.
    fn companions(&self, folder: &str, tune: &str) -> Vec<&str> {
        let (tunes, others): (Vec<_>, Vec<_>) = self.beside(folder).partition(|(_, it)| it.is_tune);
        let others: Vec<_> = others.into_iter().map(|(name, _)| name).collect();
        let mut companions = namesakes(tune, others.iter().copied());
        if format_of(folder).is_some_and(|format| format.shares) {
            let tunes = tunes.into_iter().map(|(name, _)| name);
            let mut shared = shared(tune, tunes, others);
            shared.retain(|name| !companions.contains(name));
            companions.extend(shared);
        }
        companions.truncate(MOST_COMPANIONS);
        companions
    }

    fn find(&self, path: &str) -> Option<&Listed> {
        let found = self
            .files
            .binary_search_by(|it| it.file.path.as_str().cmp(path));
        found.ok().map(|at| &self.files[at])
    }

    /// Files right in `folder`, with their names.
    fn beside(&self, folder: &str) -> impl Iterator<Item = (&str, &Listed)> {
        let folder = format!("{folder}/");
        let start = self.files.partition_point(|it| it.file.path < folder);
        self.files[start..]
            .iter()
            .map_while(move |it| Some((it.file.path.strip_prefix(&folder)?, it)))
            .filter(|(name, _)| !name.contains('/'))
    }

    fn tunes(&self) -> impl Iterator<Item = &Listed> {
        self.files.iter().filter(|it| it.is_tune)
    }
}

/// Which of `others` a tune may use although they are not named like it: those for a
/// variant of it, as `x.ins` is for `x2.dum`, or for none of the `tunes`.
fn shared<'a>(
    tune: &str,
    tunes: impl Iterator<Item = &'a str>,
    others: Vec<&'a str>,
) -> Vec<&'a str> {
    let tune = tune.to_ascii_lowercase();
    let (mut shared, mut unclaimed): (Vec<_>, Vec<_>) = others
        .into_iter()
        .partition(|name| tune.starts_with(&stem(name)));
    for tune in tunes {
        let claimed = namesakes(tune, unclaimed.iter().copied());
        unclaimed.retain(|name| !claimed.contains(name));
    }
    shared.extend(unclaimed);
    shared
}

/// The list in `zip`, unless it has more bytes than `most`.
fn unpack(zip: &[u8], most: u64) -> io::Result<Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(zip))?;
    let mut list = vec![];
    let file = archive.by_name(LIST)?;
    file.take(most + 1).read_to_end(&mut list)?;
    if list.len() as u64 > most {
        return Err(io::Error::other("the list of tunes is too long"));
    }
    Ok(list)
}

/// How the files of a format are named.
struct Format {
    tags: Vec<&'static str>,
    /// Whether tunes use files that are not named like them.
    shares: bool,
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

/// The format that `path` is of, unless it is of none that plays here.
fn format_of(path: &str) -> Option<&'static Format> {
    BY_FOLDER.get(path.split('/').next()?)
}

/// Whether a file at `path` is a tune, as far as its name tells.
pub fn is_tune(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let has_tag = |format: &Format| format.tags.iter().any(|tag| has_tag(name, tag));
    is_plain(path) && path.contains('/') && format_of(path).is_some_and(has_tag)
}

/// The file in a `line` such as `123<TAB>AHX/Composer/title.ahx`, if it may be of use.
fn listed(line: &[u8]) -> Option<Listed> {
    let line = str::from_utf8(line).ok()?.trim_end_matches('\r');
    let (size, path) = line.split_once('\t')?;
    if format_of(path).is_none() || !path.contains('/') || !is_plain(path) {
        return None;
    }
    let size = size.parse().ok().filter(|&size| size <= LARGEST_FILE)?;
    Some(Listed {
        is_tune: is_tune(path),
        lowercase: path.to_lowercase(),
        file: File {
            path: path.to_string(),
            size,
        },
    })
}

/// Whether no part of `path` has a meaning of its own to servers.
fn is_plain(path: &str) -> bool {
    path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// Whether `name` is like `tag.title` or `title.tag`.
fn has_tag(name: &str, tag: &str) -> bool {
    let is_tag = |part: &str| part.eq_ignore_ascii_case(tag);
    name.split_once('.').is_some_and(|(first, _)| is_tag(first))
        || name.rsplit_once('.').is_some_and(|(_, last)| is_tag(last))
}

#[cfg(test)]
pub mod testing {
    use std::io::{Cursor, Write};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    /// A list as Modland packs it, of files with their sizes.
    pub fn listing(files: &[(&str, usize)]) -> Vec<u8> {
        let lines = files.iter().map(|(path, size)| format!("{size}\t{path}\n"));
        packed("allmods.txt", lines.collect::<String>().as_bytes())
    }

    pub fn packed(name: &str, bytes: &[u8]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(vec![]));
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
        zip.finish().unwrap().into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{listing, packed};
    use super::*;
    use proptest::collection::vec;
    use proptest::prelude::*;

    /// An index of these files, none of them empty.
    fn index(paths: &[&str]) -> Index {
        let files: Vec<_> = paths.iter().map(|path| (*path, 1)).collect();
        Index::parse(&listing(&files)).unwrap()
    }

    macro_rules! listing_tests {
        ($($name:ident: $files:expr, $folder:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let expected = $expected.map(|(path, kind)| Entry::at(path, kind));
                    assert_eq!(index(&$files).list($folder), expected);
                }
            )*
        };
    }

    const AHX: &str = "AHX/Me/a.ahx";

    // Invariant: only what a player here plays is shown.
    listing_tests! {
        formats_are_at_the_top: [AHX, "Protracker/Me/b.mod"], "" => [("AHX", Kind::Folder), ("Protracker", Kind::Folder)],
        folders_first: [AHX, "AHX/Me/coop-You/b.ahx"], "AHX/Me" => [("AHX/Me/coop-You", Kind::Folder), (AHX, Kind::Tune)],
        tags_may_come_first: ["TFMX/Me/mdat.a", "TFMX/Me/smpl.a"], "TFMX/Me" => [("TFMX/Me/mdat.a", Kind::Tune)],
        tags_in_any_case: ["TFMX/Me/MDAT.a", "TFMX/Me/b.Mdat"], "TFMX/Me" => [("TFMX/Me/b.Mdat", Kind::Tune), ("TFMX/Me/MDAT.a", Kind::Tune)],
        unknown_formats_are_left_out: [AHX, "Fasttracker 2/Me/b.xm"], "" => [("AHX", Kind::Folder)],
        tags_count_only_in_their_format: [AHX, "FamiTracker/Me/b.ftm", "AHX/Me/b.mod"], "AHX/Me" => [(AHX, Kind::Tune)],
        bare_tags_are_no_names: [AHX, "AHX/Me/ahx"], "AHX/Me" => [(AHX, Kind::Tune)],
        folders_without_tunes_are_left_out: [AHX, "AHX/You/readme.txt"], "AHX" => [("AHX/Me", Kind::Folder)],
        paths_that_lead_elsewhere_are_left_out: [AHX, "AHX//b.ahx", "AHX/../b.ahx", "/AHX/b.ahx"], "AHX" => [("AHX/Me", Kind::Folder)],
        named_twice_shown_once: [AHX, AHX], "AHX/Me" => [(AHX, Kind::Tune)],
        missing_folders_are_empty: [AHX], "AHX/M" => [("", Kind::Tune); 0],
    }

    #[test]
    fn huge_files_are_not_music() {
        let largest = LARGEST_FILE as usize;
        let files = [(AHX, largest), ("AHX/Me/b.ahx", largest + 1)];
        let entries = Index::parse(&listing(&files)).unwrap().list("AHX/Me");
        assert_eq!(entries, [Entry::at(AHX, Kind::Tune)]);
    }

    const TURRICAN: &str = "TFMX/Chris Huelsbeck/mdat.Turrican 2";
    const KATAKIS: &str = "TFMX/Chris Huelsbeck/mdat.Katakis";

    macro_rules! search_tests {
        ($($name:ident: $query:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let smpl = "TFMX/Chris Huelsbeck/smpl.Turrican 2";
                    let found = index(&[TURRICAN, KATAKIS, smpl, AHX]).search($query);
                    assert_eq!(found, $expected.map(|path| Entry::at(path, Kind::Tune)));
                }
            )*
        };
    }

    search_tests! {
        by_title: "turrican" => [TURRICAN],
        by_composer: "HUELSBECK" => [KATAKIS, TURRICAN],
        by_format: "ahx" => [AHX],
        by_composer_and_title: "turrican  chris" => [TURRICAN],
        words_must_all_match: "turrican ahx" => [""; 0],
        words_do_not_span_tunes: "a.ahx tfmx" => [""; 0],
    }

    macro_rules! part_tests {
        ($($name:ident: $tune:expr, $others:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let files: Vec<&str> = [$tune].into_iter().chain($others).collect();
                    let parts = index(&files).parts($tune).unwrap();
                    let paths: Vec<_> = parts.iter().map(|part| part.path.as_str()).collect();
                    let expected: Vec<&str> = [$tune].into_iter().chain($expected).collect();
                    assert_eq!(paths, expected);
                }
            )*
        };
    }

    const SONG: &str = "Pierre Adane Packer/Me/Pang/1.pap";

    part_tests! {
        most_tunes_are_alone: AHX, ["AHX/Me/b.ahx"] => [""; 0],
        namesakes_by_what_follows_the_tag: "TFMX/Me/mdat.a", ["AHX/Me/a.nt", "TFMX/Me/smpl.a", "TFMX/Me/smpl.b", "TFMX/Me/mdat.b"] => ["TFMX/Me/smpl.a"],
        namesakes_by_what_precedes_the_tag: "Richard Joseph/Me/a.sng", ["Richard Joseph/Me/a.ins", "Richard Joseph/Me/b.sng", "Richard Joseph/Me/b.ins"] => ["Richard Joseph/Me/a.ins"],
        longer_namesakes: "Startrekker AM/Me/a.mod", ["Startrekker AM/Me/a.mod.nt"] => ["Startrekker AM/Me/a.mod.nt"],
        files_of_no_tune_are_for_all: SONG, ["Pierre Adane Packer/Me/Pang/2.pap", "Pierre Adane Packer/Me/Pang/smp.set"] => ["Pierre Adane Packer/Me/Pang/smp.set"],
        other_folders_do_not_count: SONG, ["Pierre Adane Packer/Me/smp.set", "Pierre Adane Packer/Me/Pang/In/smp.set", "Pierre Adane Packer/Me/Pang 2/smp.set"] => [""; 0],
        // Archives of the same music, for one.
        most_formats_share_nothing: AHX, ["AHX/Me/all.zip", "AHX/Me/instr/a"] => [""; 0],
        variants_use_the_same_samples: "Infogrames/Me/mus2b.dum", ["Infogrames/Me/mus2.dum", "Infogrames/Me/mus2.ins", "Infogrames/Me/venise.dum", "Infogrames/Me/venise.ins"] => ["Infogrames/Me/mus2.ins"],
        tunes_are_no_companions: "OctaMED MMD1/Me/a.mmd1", ["OctaMED MMD1/Me/a.med"] => [""; 0],
    }

    #[test]
    fn parts_tell_their_size() {
        let parts = Index::parse(&listing(&[(AHX, 1234)])).unwrap().parts(AHX);
        let path = AHX.to_string();
        assert_eq!(parts.unwrap(), [File { path, size: 1234 }]);
    }

    #[test]
    fn only_tunes_have_parts() {
        let index = index(&["TFMX/Me/mdat.a", "TFMX/Me/smpl.a"]);
        for path in ["TFMX/Me/smpl.a", "TFMX/Me", "", "TFMX/Me/mdat.b"] {
            assert_eq!(index.parts(path), None, "{path}");
        }
    }

    // A folder full of texts must not turn one tune into hundreds of downloads.
    #[test]
    fn companions_are_limited() {
        const SONG: &str = "Synth Pack/Me/a.osp";
        let texts: Vec<_> = (0..100).map(|i| format!("Synth Pack/Me/{i}.txt")).collect();
        let files: Vec<_> = texts
            .iter()
            .map(String::as_str)
            .chain([SONG, "Synth Pack/Me/a.nt"])
            .collect();
        let parts = index(&files).parts(SONG).unwrap();
        assert_eq!(parts.len(), 1 + MOST_COMPANIONS);
        assert_eq!(parts[1].path, "Synth Pack/Me/a.nt");
    }

    macro_rules! damage_tests {
        ($($name:ident: $bytes:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    assert!(Index::parse(&$bytes[..]).is_err());
                }
            )*
        };
    }

    damage_tests! {
        nothing: [],
        login_page: b"<html>Please log in</html>",
        without_a_list: packed("other.txt", b"1\tAHX/Me/a.ahx"),
        without_tunes: listing(&[("AHX/Me/a.txt", 1)]),
        cut_short: listing(&[(AHX, 1)])[..60],
    }

    // Invariant: no download takes more memory than there may be.
    #[test]
    fn long_lists_are_refused() {
        let zip = packed(LIST, b"12345");
        assert_eq!(unpack(&zip, 5).unwrap(), b"12345");
        assert!(unpack(&zip, 4).is_err());
    }

    #[test]
    fn odd_lines_are_skipped() {
        let list = b"\n\t\nAHX/Me/a.ahx\n-1\tAHX/Me/b.ahx\n1\tAHX/Me/\xFF.ahx\n1\tAHX/Me/a.ahx\r\n";
        let entries = Index::parse(&packed(LIST, list)).unwrap().list("AHX/Me");
        assert_eq!(entries, [Entry::at(AHX, Kind::Tune)]);
    }

    /// Follows every folder.
    fn all_listed(index: &Index, folder: &str) -> Vec<String> {
        let entries = index.list(folder).into_iter();
        let below = |entry: Entry| match entry.kind {
            Kind::Folder => all_listed(index, &entry.path),
            Kind::Tune => vec![entry.path],
        };
        entries.flat_map(below).collect()
    }

    proptest! {
        // Invariant: browsing and searching find the same tunes, and each has its parts.
        #[test]
        fn every_tune_shown_has_parts(
            paths in vec("(AHX|TFMX|Nintendo)(/(Me|a\\.ahx)){0,2}/(mdat|smpl|a|b)\\.(a|b|ahx)", 1..30)
        ) {
            let sizes: Vec<_> = paths.iter().map(|path| (path.as_str(), 1)).collect();
            if let Ok(index) = Index::parse(&listing(&sizes)) {
                let mut listed = all_listed(&index, "");
                listed.sort();
                let mut found: Vec<_> = index.search("").into_iter().map(|it| it.path).collect();
                found.sort();
                prop_assert_eq!(&listed, &found);
                for path in listed {
                    let parts = index.parts(&path).unwrap();
                    prop_assert_eq!(&parts[0].path, &path);
                    prop_assert!(parts.iter().all(|part| paths.contains(&part.path)));
                }
            }
        }

        // Invariant: no download makes it crash.
        #[test]
        fn damage_is_no_crash(at in 0..200_usize, byte: u8, end in 0..200_usize) {
            let mut zip = listing(&[(AHX, 1), (TURRICAN, 2)]);
            let last = zip.len() - 1;
            zip[at.min(last)] = byte;
            let _ = Index::parse(&zip);
            let _ = Index::parse(&zip[..end.min(last)]);
        }
    }
}
