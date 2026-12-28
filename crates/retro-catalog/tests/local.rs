// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Folders of the user's own.

mod host;

use host::sid::{named, sid};
use host::{Fake, Folder, MUSIC, now};
use retro_catalog::{Checksum, Entry, Query, Tune};

const DELTA: &str = "/home/me/Music/Rob/delta.sid";
const OWN: &str = "/home/me/Music/own.sid";

fn delta() -> Vec<u8> {
    named(b"Delta (tune)", b"Rob Hubbard", b"1987 Thal\xE4mus")
}

fn disk() -> Fake {
    let host = Fake::default();
    host.write(DELTA, delta());
    host.write(OWN, sid(1));
    host.write("/home/me/Music/cover.png", "PNG");
    host.write("/home/me/Music2/other.sid", sid(2));
    host
}

/// The paths of everything that matches `text`.
fn search(folder: &Folder<&Fake>, text: &str) -> Vec<String> {
    folder
        .search(text)
        .unwrap()
        .tunes
        .iter()
        .flat_map(paths)
        .collect()
}

fn paths(tune: &Tune) -> Vec<String> {
    let paths = tune.locations.iter().map(|it| it.path.clone());
    paths.collect()
}

macro_rules! search_tests {
    ($($name:ident: $text:expr => $expected:expr,)*) => {
        $(
            #[test]
            fn $name() {
                let host = disk();
                let expected: &[&str] = &$expected;
                assert_eq!(search(&Folder::prepared(&host), $text), expected);
            }
        )*
    };
}

search_tests! {
    everything_is_only_music: "" => ["Rob/delta.sid", "own.sid"],
    path: "ROB/del" => ["Rob/delta.sid"],
    title: "(tune)" => ["Rob/delta.sid"],
    author: "hubbard" => ["Rob/delta.sid"],
    release_beyond_ascii: "THAL\u{c4}MUS 1987" => ["Rob/delta.sid"],
    // Not one word over two fields.
    fields_stay_apart: "hubbard1987" => [],
}

// The last letter has a form of its own in lower case, but only at the end of a word.
#[test]
fn greek_names_are_found_as_written() {
    const TITLE: &str = "\u{3a7}\u{3a1}\u{39f}\u{39d}\u{39f}\u{3a3}";
    let host = Fake::default();
    host.write(&format!("{MUSIC}/{TITLE}.sid"), sid(1));
    let folder = Folder::prepared(&host);
    for text in [TITLE, &TITLE.to_lowercase()] {
        assert_eq!(search(&folder, text).len(), 1, "{text}");
    }
}

#[test]
fn headers_describe_tunes() {
    let host = disk();
    let folder = Folder::prepared(&host);
    let tune = |origin| {
        let id = folder.catalog.find(origin).unwrap();
        folder.catalog.tune(&id).unwrap()
    };
    let named = tune(DELTA);
    assert_eq!(named.title, "Delta (tune)");
    assert_eq!(named.author.as_deref(), Some("Rob Hubbard"));
    assert_eq!(named.about.as_deref(), Some("1987 Thal\u{e4}mus"));
    assert_eq!(
        (named.format, named.checksum),
        (Some("SID"), Some(Checksum::of(&delta())))
    );
    let nameless = tune(OWN);
    assert_eq!(
        (nameless.title.as_str(), nameless.author, nameless.about),
        ("own", None, None)
    );
}

// The format's way to say that nobody knows.
#[test]
fn question_marks_are_no_names() {
    let host = Fake::default();
    host.write(OWN, named(b"<?>", b"<?>", b"19?? <?>"));
    let found = Folder::prepared(&host)
        .catalog
        .search(&Query::default(), 1)
        .unwrap();
    let tune = &found.tunes[0];
    assert_eq!((tune.title.as_str(), &tune.author), ("own", &None));
    assert_eq!(tune.about.as_deref(), Some("19?? <?>"));
}

// Invariant: each file is found in its folder, even one of several copies.
#[test]
fn folders_show_every_copy() {
    let host = disk();
    host.write("/home/me/Music/copy.sid", sid(1));
    let folder = Folder::prepared(&host);
    let entries = folder.catalog.browse(&folder.source, "").unwrap();
    let [
        Entry::Folder { path, .. },
        Entry::Tune { name, tune, .. },
        Entry::Tune {
            path: second,
            tune: same,
            ..
        },
    ] = &entries[..]
    else {
        panic!("{entries:?}");
    };
    assert_eq!([path, name, second], ["Rob", "copy.sid", "own.sid"]);
    assert_eq!(tune, same);
    assert_eq!(paths(tune), ["copy.sid", "own.sid"]);
}

// Invariant: local files are never kept.
#[test]
fn local_tunes_load_from_where_they_are() {
    let host = disk();
    let folder = Folder::prepared(&host);
    let early = folder.catalog.find(DELTA).unwrap();
    let id = folder.catalog.tune(&early).unwrap().id;
    for id in [early, id] {
        let tune = now(folder.catalog.load(&id)).unwrap();
        assert_eq!(
            (tune.origin.as_str(), tune.name.as_str()),
            (DELTA, "delta.sid")
        );
        assert_eq!(tune.bytes, delta());
    }
    let is_file = |address: &String| address.ends_with(".sid");
    assert!(!host.all_kept().iter().any(is_file));
}

// Invariant: a changed file is never returned for its old content, although its
// address still leads to it.
#[test]
fn changed_files_are_not_what_they_were() {
    let host = disk();
    let folder = Folder::prepared(&host);
    let place = folder.catalog.find(OWN).unwrap();
    let content = folder.catalog.tune(&place).unwrap().id;
    host.write(OWN, sid(9));
    assert!(now(folder.catalog.load(&content)).is_err());
    assert_eq!(now(folder.catalog.load(&place)).unwrap().bytes, sid(9));
    host.write(OWN, "Not music any more");
    assert!(now(folder.catalog.load(&place)).is_err());
    host.delete(OWN);
    assert!(now(folder.catalog.load(&place)).is_err());
}

// All of the memory of a C64, after the header and the address to load at.
#[test]
fn the_largest_possible_tune_is_found() {
    const LARGEST: usize = 65_662;
    let host = Fake::default();
    for (name, size) in [("fits", LARGEST), ("too_large", LARGEST + 1)] {
        let mut file = sid(1);
        file.resize(size, 0);
        host.write(&format!("{MUSIC}/{name}.sid"), file);
    }
    assert_eq!(search(&Folder::prepared(&host), ""), ["fits.sid"]);
}

// A folder may hold anything, and nobody wants a film read into memory.
#[test]
fn only_what_can_be_music_is_read() {
    let host = disk();
    host.write(
        "/home/me/Music/huge.sid",
        [sid(3), vec![0; 1 << 17]].concat(),
    );
    host.write("/home/me/Music/broken.sid", "PSID");
    host.write("/home/me/Music/LOUD.SID", sid(4));
    let folder = Folder::prepared(&host);
    assert_eq!(
        search(&folder, ""),
        ["LOUD.SID", "Rob/delta.sid", "own.sid"]
    );
    let read = host.reads();
    assert!(
        !read
            .iter()
            .any(|it| it.contains("huge") || it.contains("png"))
    );
}

#[test]
fn unprepared_folders_have_nothing_to_search() {
    let host = disk();
    let folder = Folder::new(&host);
    assert_eq!(folder.catalog.search(&Query::default(), 1), None);
    assert_eq!(folder.catalog.browse(&folder.source, ""), None);
    host.delete(MUSIC);
    assert!(now(folder.prepare(false)).is_err());
    assert_eq!(folder.catalog.search(&Query::default(), 1), None);
}
