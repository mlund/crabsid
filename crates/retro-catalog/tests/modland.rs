// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What Modland has for the Amiga, by a small list like its own.

mod host;

use host::{Fake, now};
use proptest::collection::vec;
use proptest::prelude::*;
use retro_catalog::{Catalog, Entry, Loaded, Platform, Query, Source, SourceId, Tune};
use std::io::{self, Cursor, Write};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const URL: &str = "https://modland.com";

/// A list as Modland packs it, of files with their sizes.
fn listing(files: &[(&str, usize)]) -> Vec<u8> {
    let lines = files.iter().map(|(path, size)| format!("{size}\t{path}\n"));
    packed("allmods.txt", lines.collect::<String>().as_bytes())
}

fn packed(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    zip.start_file(name, SimpleFileOptions::default()).unwrap();
    zip.write_all(bytes).unwrap();
    zip.finish().unwrap().into_inner()
}

struct Modland<'a> {
    catalog: Catalog<&'a Fake>,
    source: SourceId,
}

impl<'a> Modland<'a> {
    fn new(host: &'a Fake) -> Self {
        let mut catalog = Catalog::new(host);
        let source = catalog.add(Source::modland(URL));
        Self { catalog, source }
    }

    fn with_list(host: &'a Fake, list: &[u8]) -> io::Result<Self> {
        host.serve(&format!("{URL}/allmods.zip"), list);
        let modland = Self::new(host);
        now(modland.catalog.prepare(&modland.source, false))?;
        Ok(modland)
    }

    /// With these files on the server, which each contain their own path.
    fn with_files(host: &'a Fake, paths: &[&str]) -> Self {
        for path in paths {
            let address = path.replace(' ', "%20");
            host.serve(&format!("{URL}/pub/modules/{address}"), path);
        }
        let files: Vec<_> = paths.iter().map(|path| (*path, path.len())).collect();
        Self::with_list(host, &listing(&files)).unwrap()
    }

    fn tunes(&self, query: &str) -> Vec<Tune> {
        let found = self.catalog.search(&Query::new(query), usize::MAX);
        found.unwrap().tunes
    }

    fn paths(&self, query: &str) -> Vec<String> {
        let tunes = self.tunes(query).into_iter();
        tunes.map(|tune| tune.locations[0].path.clone()).collect()
    }

    fn browse(&self, folder: &str) -> Vec<(String, bool)> {
        let entries = self.catalog.browse(&self.source, folder).unwrap();
        let entry = |entry| match entry {
            Entry::Folder { path, .. } => (path, FOLDER),
            Entry::Tune { path, .. } => (path, TUNE),
        };
        entries.into_iter().map(entry).collect()
    }

    fn load(&self, path: &str) -> io::Result<Loaded> {
        let id = self.catalog.at(&self.source, path);
        now(self.catalog.load(&id.ok_or(io::ErrorKind::NotFound)?))
    }
}

const FOLDER: bool = true;
const TUNE: bool = false;
const AHX: &str = "AHX/Me/a.ahx";

macro_rules! listing_tests {
    ($($name:ident: $files:expr, $folder:expr => $expected:expr,)*) => {
        $(
            // Invariant: only what a player here plays is shown.
            #[test]
            fn $name() {
                let expected = $expected.map(|(path, kind): (&str, bool)| (path.to_string(), kind));
                let host = Fake::default();
                assert_eq!(Modland::with_files(&host, &$files).browse($folder), expected);
            }
        )*
    };
}

listing_tests! {
    formats_are_at_the_top: [AHX, "Protracker/Me/b.mod"], "" => [("AHX", FOLDER), ("Protracker", FOLDER)],
    folders_first: [AHX, "AHX/Me/coop-You/b.ahx"], "AHX/Me" => [("AHX/Me/coop-You", FOLDER), (AHX, TUNE)],
    tags_may_come_first: ["TFMX/Me/mdat.a", "TFMX/Me/smpl.a"], "TFMX/Me" => [("TFMX/Me/mdat.a", TUNE)],
    tags_in_any_case: ["TFMX/Me/MDAT.a", "TFMX/Me/b.Mdat"], "TFMX/Me" => [("TFMX/Me/b.Mdat", TUNE), ("TFMX/Me/MDAT.a", TUNE)],
    unknown_formats_are_left_out: [AHX, "Fasttracker 2/Me/b.xm"], "" => [("AHX", FOLDER)],
    tags_count_only_in_their_format: [AHX, "FamiTracker/Me/b.ftm", "AHX/Me/b.mod"], "AHX/Me" => [(AHX, TUNE)],
    bare_tags_are_no_names: [AHX, "AHX/Me/ahx"], "AHX/Me" => [(AHX, TUNE)],
    folders_without_tunes_are_left_out: [AHX, "AHX/You/readme.txt"], "AHX" => [("AHX/Me", FOLDER)],
    paths_that_lead_elsewhere_are_left_out: [AHX, "AHX//b.ahx", "AHX/../b.ahx", "/AHX/b.ahx"], "AHX" => [("AHX/Me", FOLDER)],
    named_twice_shown_once: [AHX, AHX], "AHX/Me" => [(AHX, TUNE)],
}

#[test]
fn huge_files_are_not_music() {
    const LARGEST: usize = 8 * 1024 * 1024;
    let host = Fake::default();
    let list = listing(&[(AHX, LARGEST), ("AHX/Me/b.ahx", LARGEST + 1)]);
    let modland = Modland::with_list(&host, &list).unwrap();
    assert_eq!(modland.paths(""), [AHX]);
}

const TURRICAN: &str = "TFMX/Chris Huelsbeck/mdat.Turrican 2";
const KATAKIS: &str = "TFMX/Chris Huelsbeck/mdat.Katakis";
const SAMPLES: &str = "TFMX/Chris Huelsbeck/smpl.Turrican 2";

macro_rules! search_tests {
    ($($name:ident: $query:expr => $expected:expr,)*) => {
        $(
            #[test]
            fn $name() {
                let host = Fake::default();
                let modland = Modland::with_files(&host, &[TURRICAN, KATAKIS, SAMPLES, AHX]);
                assert_eq!(modland.paths($query), $expected);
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

macro_rules! name_tests {
    ($($name:ident: $path:expr => $title:expr, $author:expr, $format:expr;)*) => {
        $(
            #[test]
            fn $name() {
                let host = Fake::default();
                let tune = Modland::with_files(&host, &[$path]).tunes("").remove(0);
                let author: Option<&str> = $author;
                assert_eq!((tune.title.as_str(), tune.author.as_deref()), ($title, author));
                assert_eq!((tune.format, tune.platform), (Some($format), Platform::Amiga));
            }
        )*
    };
}

name_tests! {
    title_after_the_tag: TURRICAN => "Turrican 2", Some("Huelsbeck Chris"), "TFMX";
    title_before_the_tag: "Protracker/Me/a.b.mod" => "a.b", Some("Me"), "Protracker";
    joint_work_goes_by_the_first: "AHX/Me/coop-You/a.ahx" => "a", Some("Me"), "AHX";
    unknown_composers_are_left_out: "AHX/_unknown/a.ahx" => "a", None, "AHX";
    without_a_composer: "Ashley Hogg/ash.a" => "a", None, "Ashley Hogg";
}

macro_rules! part_tests {
    ($($name:ident: $tune:expr, $others:expr => $expected:expr,)*) => {
        $(
            #[test]
            fn $name() {
                let files: Vec<&str> = [$tune].into_iter().chain($others).collect();
                let host = Fake::default();
                let tune = Modland::with_files(&host, &files).load($tune).unwrap();
                let names: Vec<_> = tune.companions.iter().map(|it| it.name.as_str()).collect();
                assert_eq!(names, $expected);
            }
        )*
    };
}

const SONG: &str = "Pierre Adane Packer/Me/Pang/1.pap";

part_tests! {
    most_tunes_are_alone: AHX, ["AHX/Me/b.ahx"] => [""; 0],
    namesakes_by_what_follows_the_tag: "TFMX/Me/mdat.a", ["AHX/Me/a.nt", "TFMX/Me/smpl.a", "TFMX/Me/smpl.b", "TFMX/Me/mdat.b"] => ["smpl.a"],
    namesakes_by_what_precedes_the_tag: "Richard Joseph/Me/a.sng", ["Richard Joseph/Me/a.ins", "Richard Joseph/Me/b.sng", "Richard Joseph/Me/b.ins"] => ["a.ins"],
    longer_namesakes: "Startrekker AM/Me/a.mod", ["Startrekker AM/Me/a.mod.nt"] => ["a.mod.nt"],
    files_of_no_tune_are_for_all: SONG, ["Pierre Adane Packer/Me/Pang/2.pap", "Pierre Adane Packer/Me/Pang/smp.set"] => ["smp.set"],
    other_folders_do_not_count: SONG, ["Pierre Adane Packer/Me/smp.set", "Pierre Adane Packer/Me/Pang/In/smp.set", "Pierre Adane Packer/Me/Pang 2/smp.set"] => [""; 0],
    // Archives of the same music, for one.
    most_formats_share_nothing: AHX, ["AHX/Me/all.zip", "AHX/Me/instr/a"] => [""; 0],
    variants_use_the_same_samples: "Infogrames/Me/mus2b.dum", ["Infogrames/Me/mus2.dum", "Infogrames/Me/mus2.ins", "Infogrames/Me/venise.dum", "Infogrames/Me/venise.ins"] => ["mus2.ins"],
    tunes_are_no_companions: "OctaMED MMD1/Me/a.mmd1", ["OctaMED MMD1/Me/a.med"] => [""; 0],
}

// A folder full of texts must not push out what the tune needs.
#[test]
fn namesakes_come_before_what_is_shared() {
    const SONG: &str = "Synth Pack/Me/a.osp";
    let texts: Vec<_> = (0..100).map(|i| format!("Synth Pack/Me/{i}.txt")).collect();
    let files = texts.iter().map(String::as_str);
    let files: Vec<_> = files.chain([SONG, "Synth Pack/Me/a.nt"]).collect();
    let host = Fake::default();
    let companions = Modland::with_files(&host, &files)
        .load(SONG)
        .unwrap()
        .companions;
    assert_eq!(companions[0].name, "a.nt");
}

macro_rules! address_tests {
    ($($name:ident: $address:expr => $expected:expr,)*) => {
        $(
            #[test]
            fn $name() {
                let host = Fake::default();
                let place = Modland::new(&host).catalog.locate($address);
                assert_eq!(place.map(|it| it.path).as_deref(), $expected);
            }
        )*
    };
}

address_tests! {
    as_a_web_browser_has_it: "https://modland.com/pub/modules/AHX/A%20b/c%231.ahx" => Some("AHX/A b/c#1.ahx"),
    elsewhere: "https://example.com/pub/modules/AHX/A/c.ahx" => None,
    on_disk: "/pub/modules/AHX/A/c.ahx" => None,
    the_list: "https://modland.com/allmods.zip" => None,
    // These play without us, so leave them alone.
    other_formats: "https://modland.com/pub/modules/HVSC/GAMES/A-F/a.sid" => None,
    companions: "https://modland.com/pub/modules/TFMX/A/smpl.a" => None,
}

macro_rules! damage_tests {
    ($($name:ident: $list:expr,)*) => {
        $(
            #[test]
            fn $name() {
                assert!(Modland::with_list(&Fake::default(), &$list[..]).is_err());
            }
        )*
    };
}

damage_tests! {
    nothing: [],
    login_page: b"<html>Please log in</html>",
    without_a_list: packed("other.txt", b"1\tAHX/Me/a.ahx"),
    without_tunes: listing(&[("AHX/Me/a.txt", 1)]),
    cut_short: listing(&[(AHX, 1)])[..50],
}

#[test]
fn odd_lines_are_skipped() {
    let list = b"\n\t\nAHX/Me/a.ahx\n-1\tAHX/Me/b.ahx\n1\tAHX/Me/\xFF.ahx\n1\tAHX/Me/a.ahx\r\n";
    let host = Fake::default();
    let modland = Modland::with_list(&host, &packed("allmods.txt", list)).unwrap();
    assert_eq!(modland.paths(""), [AHX]);
}

/// Follows every folder.
fn all_listed(modland: &Modland, folder: &str) -> Vec<String> {
    let entries = modland.browse(folder).into_iter();
    let below = |(path, kind): (String, bool)| match kind {
        FOLDER => all_listed(modland, &path),
        TUNE => vec![path],
    };
    entries.flat_map(below).collect()
}

proptest! {
    // Invariant: browsing and searching find the same tunes, and each loads.
    #[test]
    fn every_tune_shown_loads(
        paths in vec("(AHX|TFMX|Nintendo)(/(Me|a\\.ahx)){0,2}/(mdat|smpl|a|b)\\.(a|b|ahx)", 1..30)
    ) {
        let host = Fake::default();
        let mut paths: Vec<_> = paths.iter().map(String::as_str).collect();
        paths.push(AHX);
        let modland = Modland::with_files(&host, &paths);
        let mut listed = all_listed(&modland, "");
        listed.sort();
        prop_assert_eq!(&listed, &modland.paths(""));
        for path in listed {
            prop_assert_eq!(modland.load(&path).unwrap().bytes, path.as_bytes());
        }
    }

    // Invariant: no download makes it crash.
    #[test]
    fn damage_is_no_crash(at in 0..200_usize, byte: u8, end in 0..200_usize) {
        let mut zip = listing(&[(AHX, 1), (TURRICAN, 2)]);
        let last = zip.len() - 1;
        zip[at.min(last)] = byte;
        let _ = Modland::with_list(&Fake::default(), &zip);
        let _ = Modland::with_list(&Fake::default(), &zip[..end.min(last)]);
    }
}

macro_rules! album_tests {
    ($($name:ident: $files:expr => $expected:expr,)*) => {
        $(
            #[test]
            fn $name() {
                let host = Fake::default();
                let tunes = Modland::with_files(&host, &$files).tunes("");
                let names: Vec<_> = tunes.iter().map(|it| (it.album.as_deref(), &*it.title)).collect();
                assert_eq!(names, $expected);
            }
        )*
    };
}

album_tests! {
    folders_are_albums: ["AHX/Me/coop-You/Game/a.ahx"] => [(Some("Game"), "a")],
    games_come_before_their_tunes:
        ["AHX/Me/some game - 1.ahx", "Protracker/Me/Some Game - end - 2.mod"] =>
        [(Some("some game"), "1"), (Some("some game"), "end - 2")],
    one_tune_makes_no_game: ["AHX/Me/a - b.ahx", "AHX/Me/c - b.ahx"] => [(None, "a - b"), (None, "c - b")],
    games_are_of_one_composer: ["AHX/Me/a - b.ahx", "AHX/You/a - c.ahx"] => [(None, "a - b"), (None, "a - c")],
    composers_are_no_games: ["AHX/Me/me - b.ahx", "AHX/Me/me - c.ahx"] => [(None, "me - b"), (None, "me - c")],
    composers_are_no_games_in_any_order:
        ["AHX/Danny Burke/danny burke - b.ahx", "AHX/Danny Burke/danny burke - c.ahx"] =>
        [(None, "danny burke - b"), (None, "danny burke - c")],
    composers_are_no_games_with_other_hyphens:
        ["AHX/Jean Marc Grignon/Jean Marc Grignon - b.ahx", "AHX/Jean Marc Grignon/Jean Marc Grignon - c.ahx"] =>
        [(None, "Jean Marc Grignon - b"), (None, "Jean Marc Grignon - c")],
    composers_are_no_games_with_other_spaces:
        ["AHX/Some-One/someone - b.ahx", "AHX/Some-One/someone - c.ahx"] =>
        [(None, "someone - b"), (None, "someone - c")],
    symbols_are_no_games: ["AHX/Me/!! - b.ahx", "AHX/Me/## - c.ahx"] => [(None, "!! - b"), (None, "## - c")],
    folders_come_before_names: ["AHX/Me/Game/a - b.ahx", "AHX/Me/Game/a - c.ahx"] =>
        [(Some("Game"), "a - b"), (Some("Game"), "a - c")],
    short_folders_are_games_too: ["AHX/Me/Elf/elf - 1.ahx", "AHX/Me/elf - 2.ahx"] =>
        [(Some("Elf"), "1"), (Some("Elf"), "2")],
    most_decide_but_sequels_stay:
        ["AHX/Me/Hero 1/hero - a.ahx", "AHX/Me/Hero 1/hero - b.ahx", "AHX/Me/Hero 2/hero - c.ahx", "AHX/Me/hero - d.ahx"] =>
        [(Some("Hero 1"), "a"), (Some("Hero 1"), "b"), (Some("Hero 2"), "hero - c"), (Some("Hero 1"), "d")],
    // In the bundled list.
    games_by_checksum: ["Darius Zendeh/Mark II/rtype-level7.dz"] => [(Some("R-Type"), "rtype-level7")],
    without_the_game_twice: ["BP SoundMon 2/Allister Brimble/alien breed - end.bp"] => [(Some("Alien Breed"), "end")],
    up_to_the_dash_that_ends_the_game:
        ["OctaMED MMD0/Brian Johnston/lemmings 2 - the tribes - egyptian.mmd0"] =>
        [(Some("Lemmings 2-The Tribes"), "egyptian")],
}

// Invariant: one game is one album, also if only some of its tunes are in the list.
#[test]
fn games_are_not_split() {
    let host = Fake::default();
    let folder = "OctaMED MMD0/Barry Leitch";
    let listed = ["title", "mission2"].map(|it| format!("{folder}/universal monsters - {it}.mmd0"));
    let new = format!("{folder}/Universal Monsters - new.mmd0");
    let tunes = Modland::with_files(&host, &[&listed[0], &listed[1], &new]).tunes("");
    for tune in tunes {
        assert_eq!(
            tune.album.as_deref(),
            Some("Universal Monsters"),
            "{}",
            tune.title
        );
        assert!(!tune.title.contains(" - "), "{}", tune.title);
    }
}

// Invariant: a tune is found by its album, also where its path does not have it.
#[test]
fn albums_are_searched() {
    let host = Fake::default();
    let path = "Darius Zendeh/Mark II/rtype-level7.dz";
    assert_eq!(
        Modland::with_files(&host, &[path, AHX]).paths("r-type"),
        [path]
    );
}

// Invariant: a composer has one name in all sources, and is found by either.
#[test]
fn composers_have_one_name() {
    const BURKE: &str = "Protracker/Danny Burke/a.mod";
    let host = Fake::default();
    let modland = Modland::with_files(&host, &[BURKE, "Protracker/Nobody Else/b.mod"]);
    let authors = modland.tunes("").into_iter().map(|it| it.author.unwrap());
    assert_eq!(authors.collect::<Vec<_>>(), ["Burke Danny", "Nobody Else"]);
    for query in ["danny burke", "burke danny"] {
        assert_eq!(modland.paths(query), [BURKE]);
    }
}
