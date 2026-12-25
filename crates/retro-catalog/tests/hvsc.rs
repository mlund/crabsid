// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! HVSC as callers see it. The entries are from the real lists.

mod host;

use host::{Fake, abandon, now};
use proptest::prelude::*;
use retro_catalog::{Catalog, Checksum, Entry, Query, TuneId};
use std::io::ErrorKind;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Wake};
use std::time::Duration;

const URL: &str = "https://example.org/C64Music";
const SONGLENGTHS: &str = "https://example.org/C64Music/DOCUMENTS/Songlengths.md5";
const STIL: &str = "https://example.org/C64Music/DOCUMENTS/STIL.txt";

const COMMANDO: &str = "HVSC/MUSICIANS/H/Hubbard_Rob/Commando.sid";
const HAWKEYE: &str = "HVSC/MUSICIANS/T/Tel_Jeroen/Hawkeye.sid";
const ORBYTE: &str = "HVSC/DEMOS/0-9/10_Orbyte.sid";
const SPIJKERHOEK: &str = "HVSC/MUSICIANS/0-9/20CC/van_Santen_Edwin/Spijkerhoek.sid";
const EVERYTHING: [&str; 4] = [ORBYTE, SPIJKERHOEK, COMMANDO, HAWKEYE];

const LENGTHS: &str = "[Database]
; /DEMOS/0-9/10_Orbyte.sid
5f08a730b280e54fd1e75a7046b93fdc=1:17
; /MUSICIANS/H/Hubbard_Rob/Commando.sid
00112233445566778899aabbccddeeff=0:10 1:02.500
; /MUSICIANS/T/Tel_Jeroen/Hawkeye.sid
112233445566778899aabbccddeeff00=0:05(G)
; /MUSICIANS/0-9/20CC/van_Santen_Edwin/Spijkerhoek.sid
2233445566778899aabbccddeeff0011=3:00
";
const TITLES: &[u8] = b"#  STIL v84

/MUSICIANS/H/
COMMENT: Of the folder.
  TITLE: Nothing

/MUSICIANS/H/Hubbard_Rob/Commando.sid
COMMENT: \"I went down to their
         TITLE: office\" (RH)
(#1)
  TITLE: BGM1 [from the arcade game Commando] (0:00)
 ARTIST: Tamayo Kawamoto
  TITLE: Base [from the arcade game Commando] (0:53)
 ARTIST: Sm\xF6rg\xE5s

/MUSICIANS/T/Tel_Jeroen/Hawkeye.sid
(#1)
   NAME: Title music
(#2)
   NAME: You made it!

/MUSICIANS/0-9/20CC/van_Santen_Edwin/Spijkerhoek.sid
  TITLE: Jaws (Part: two)

/MUSICIANS/X/Nobody/Unlisted.sid
  TITLE: Unlisted
";

fn online() -> Fake {
    Fake::default()
        .with(SONGLENGTHS, LENGTHS)
        .with(STIL, TITLES)
}

fn prepared(host: &Fake) -> Catalog<&Fake> {
    let catalog = Catalog::new(host, URL);
    now(catalog.prepare(false)).unwrap();
    catalog
}

fn id(text: &str) -> TuneId {
    text.parse().unwrap()
}

/// The IDs of everything that matches `text`.
fn search(catalog: &Catalog<&Fake>, text: &str) -> Vec<String> {
    let found = catalog.search(&Query::new(text), usize::MAX).unwrap();
    assert_eq!(found.total, found.tunes.len());
    let ids = found.tunes.iter().map(|tune| tune.id.to_string());
    ids.collect()
}

macro_rules! search_tests {
    ($($name:ident: $text:expr => $expected:expr,)*) => {
        $(
            #[test]
            fn $name() {
                let host = online();
                let expected: &[&str] = &$expected;
                assert_eq!(search(&prepared(&host), $text), expected);
            }
        )*
    };
}

search_tests! {
    // Invariant: every tune in Songlengths can be found, whatever STIL knows.
    tunes_that_stil_leaves_out_are_found: "orbyte" => [ORBYTE],
    nothing_finds_everything_by_path: "" => EVERYTHING,
    composer_in_any_order: "rob HUBBARD" => [COMMANDO],
    words_from_path_and_titles: "arcade  hubbard" => [COMMANDO],
    all_words_must_match: "commando hawkeye" => [],
    parts_of_a_path: "musicians/h" => [COMMANDO],
    parts_of_words: "awkey" => [HAWKEYE],
    names_of_later_subsongs: "made it" => [HAWKEYE],
    artists_beyond_ascii: "SM\u{d6}RG\u{c5}S" => [COMMANDO],
    comments_are_not_searched: "office" => [],
    // Invariant: titles never add tunes.
    tunes_only_in_stil_are_not_there: "unlisted" => [],
    // Its words belong to no tune.
    titles_of_folders_are_ignored: "nothing" => [],
}

#[test]
fn long_results_are_cut_but_counted() {
    let host = online();
    let found = prepared(&host).search(&Query::new("musicians"), 1).unwrap();
    assert_eq!((found.total, found.tunes.len()), (3, 1));
    assert_eq!(found.tunes[0].id, id(SPIJKERHOEK));
}

#[test]
fn unprepared_is_not_the_same_as_empty() {
    let host = online();
    let catalog = Catalog::new(&host, URL);
    assert_eq!(catalog.search(&Query::new("commando"), 1), None);
    assert_eq!(catalog.browse(""), None);
    assert_eq!(catalog.tune(&id(COMMANDO)), None);
}

macro_rules! tune_tests {
    ($($name:ident: $id:expr => $title:expr, $author:expr, $about:expr,)*) => {
        $(
            #[test]
            fn $name() {
                let host = online();
                let tune = prepared(&host).tune(&id($id)).unwrap();
                assert_eq!(tune.id, id($id));
                assert_eq!((tune.format, tune.source), ("SID", "HVSC"));
                assert_eq!(tune.title, $title);
                assert_eq!(tune.author.as_deref(), $author);
                assert_eq!(tune.about.as_deref(), $about);
            }
        )*
    };
}

tune_tests! {
    // The first one covered, and not mistaken for title or author.
    cover: COMMANDO => "Commando", Some("Hubbard Rob"), Some("BGM1 [from the arcade game Commando] by Tamayo Kawamoto"),
    named_subsongs: HAWKEYE => "Hawkeye", Some("Tel Jeroen"), Some("Title music"),
    no_known_author: ORBYTE => "10 Orbyte", None, None,
    // What is in brackets is not always a time.
    member_of_a_group: SPIJKERHOEK => "Spijkerhoek", Some("20CC"), Some("Jaws (Part: two)"),
}

#[test]
fn checksums_come_with_the_list() {
    let host = online();
    let checksum = prepared(&host).tune(&id(COMMANDO)).unwrap().checksum;
    let expected = "00112233445566778899aabbccddeeff";
    assert_eq!(checksum.unwrap().to_string(), expected);
}

fn folder(path: &str) -> Entry {
    let name = path.rsplit('/').next().unwrap();
    Entry::Folder {
        path: path.into(),
        name: name.into(),
    }
}

#[test]
fn folders_come_first() {
    let list = format!(
        "{LENGTHS}; /DEMOS/0-9/a/b.sid\n{:032}=0:01\n; /DEMOS/0-9/A.sid\n{:032}=0:01",
        1, 2
    );
    let host = Fake::default().with(SONGLENGTHS, list).with(STIL, TITLES);
    let catalog = prepared(&host);
    let tune = |path| Entry::Tune(catalog.tune(&id(path)).unwrap());
    assert_eq!(catalog.browse("").unwrap(), [folder("HVSC")]);
    let top = [folder("HVSC/DEMOS"), folder("HVSC/MUSICIANS")];
    assert_eq!(catalog.browse("HVSC").unwrap(), top);
    let mixed = [
        folder("HVSC/DEMOS/0-9/a"),
        tune(ORBYTE),
        tune("HVSC/DEMOS/0-9/A.sid"),
    ];
    assert_eq!(catalog.browse("HVSC/DEMOS/0-9").unwrap(), mixed);
}

#[test]
fn missing_folders_are_empty() {
    let host = online();
    let catalog = prepared(&host);
    for path in [
        "HVSC/DEMO",
        "HVSC/",
        "Other",
        "HVSC/DEMOS/0-9/10_Orbyte.sid",
        "/",
    ] {
        assert_eq!(catalog.browse(path).unwrap(), [], "{path}");
    }
}

/// All tunes in and below `folder`.
fn walk(catalog: &Catalog<&Fake>, folder: &str) -> Vec<String> {
    let entries = catalog.browse(folder).unwrap();
    let below = entries.into_iter().flat_map(|entry| match entry {
        Entry::Folder { path, .. } => walk(catalog, &path),
        Entry::Tune(tune) => vec![tune.id.to_string()],
    });
    below.collect()
}

// Invariant: folders lead to every tune.
#[test]
fn every_tune_is_in_a_folder() {
    let host = online();
    let mut tunes = walk(&prepared(&host), "");
    tunes.sort();
    assert_eq!(tunes, EVERYTHING);
}

// An ID ends up in an address, and may come from anywhere.
#[test]
fn only_plain_paths_are_ids() {
    for text in [
        "",
        "HVSC",
        "HVSC/",
        "a.sid",
        "Other/a.sid",
        "HVSC//a.sid",
        "HVSC/../a.sid",
        "HVSC/a.txt",
        "HVSC/./a.sid",
        "HVSC/%2e%2e/a.sid",
        "HVSC/..\\a.sid",
        "HVSC/a?b.sid",
        "HVSC/a#b.sid",
        "HVSC/a\nb.sid",
    ] {
        assert!(text.parse::<TuneId>().is_err(), "{text}");
    }
}

macro_rules! bad_list_tests {
    ($($name:ident: $address:expr, $bytes:expr => $found:expr,)*) => {
        $(
            #[test]
            fn $name() {
                let host = online().with($address, $bytes);
                let catalog = Catalog::new(&host, URL);
                let why = now(catalog.prepare(false)).unwrap_err();
                assert_eq!(why.kind(), ErrorKind::InvalidData);
                let found = catalog.search(&Query::new("commando"), 9);
                assert_eq!(found.map(|it| it.total), $found);
            }
        )*
    };
}

bad_list_tests! {
    login_page_for_tunes: SONGLENGTHS, "<html>Log in</html>" => None,
    tunes_without_paths: SONGLENGTHS, "00112233445566778899aabbccddeeff=0:10" => None,
    // Invariant: titles never remove tunes.
    login_page_for_titles: STIL, "<html>Log in</html>" => Some(1),
}

proptest! {
    // Invariant: IDs survive being text.
    #[test]
    fn ids_and_checksums_survive_being_text(name in "[^/%\\\\?#\\pC]{1,9}", bytes: Vec<u8>) {
        let text = format!("HVSC/{name}.sid");
        prop_assert_eq!(id(&text).to_string(), text);
        let checksum = Checksum::of(&bytes);
        prop_assert_eq!(checksum.to_string().parse(), Ok(checksum));
    }

    #[test]
    fn any_text_may_be_no_checksum(text in "\\PC{0,40}") {
        let _ = text.parse::<Checksum>();
    }

    // Lists come from servers, which may send anything.
    #[test]
    fn damaged_lists_are_no_crash(cut in 0..LENGTHS.len(), junk: Vec<u8>) {
        let list = [&LENGTHS.as_bytes()[..cut], &junk, &LENGTHS.as_bytes()[cut..]].concat();
        let at = cut.min(TITLES.len());
        let titles = [&TITLES[..at], &junk, &TITLES[at..]].concat();
        let host = Fake::default().with(SONGLENGTHS, list).with(STIL, titles);
        let catalog = Catalog::new(&host, URL);
        let _ = now(catalog.prepare(false));
        prop_assert!(!walk(&catalog, "").is_empty());
    }
}

const NEW_LENGTHS: &str = "; /DEMOS/New.sid\n5f08a730b280e54fd1e75a7046b93fdc=0:01\n";
const NEW_TITLES: &str = "/DEMOS/New.sid\n  TITLE: Newer\n";
const NEW: &str = "HVSC/DEMOS/New.sid";

/// A host that has kept the old lists, although the server has new ones.
fn renewed() -> Fake {
    let host = online();
    prepared(&host);
    host.serve(SONGLENGTHS, NEW_LENGTHS);
    host.serve(STIL, NEW_TITLES);
    host.downloads();
    host
}

#[test]
fn lists_are_downloaded_once() {
    let host = online();
    let catalog = prepared(&host);
    assert_eq!(host.downloads(), 2);
    now(catalog.prepare(false)).unwrap();
    assert_eq!(search(&prepared(&host), "arcade"), [COMMANDO]);
    assert_eq!(host.downloads(), 0);
}

#[test]
fn refresh_brings_new_lists_and_keeps_them() {
    let host = renewed();
    let catalog = prepared(&host);
    assert_eq!(search(&catalog, ""), EVERYTHING);
    now(catalog.prepare(true)).unwrap();
    host.go_offline();
    for catalog in [catalog, prepared(&host)] {
        assert_eq!(search(&catalog, ""), [NEW]);
        assert_eq!(search(&catalog, "newer"), [NEW]);
    }
}

macro_rules! failed_refresh_tests {
    ($($name:ident: $tunes:expr, $titles:expr => $tune:expr, $about:expr,)*) => {
        $(
            // Invariant: a failed refresh loses nothing, neither here nor on disk.
            #[test]
            fn $name() {
                let host = renewed();
                let catalog = prepared(&host);
                for (address, bytes) in [(SONGLENGTHS, $tunes), (STIL, $titles)] {
                    match bytes {
                        Some(bytes) => host.serve(address, bytes),
                        None => host.remove(address),
                    }
                }
                assert!(now(catalog.prepare(true)).is_err());
                for catalog in [catalog, prepared(&host)] {
                    let tune = catalog.tune(&id($tune)).unwrap();
                    assert_eq!(tune.about.is_some(), $about);
                }
                // As when a program starts with a refresh.
                let first = Catalog::new(&host, URL);
                assert!(now(first.prepare(true)).is_err());
                assert!(first.tune(&id($tune)).is_some());
            }
        )*
    };
}

const BUSY: Option<&str> = Some("Too many requests");
const GONE: Option<&str> = None;

failed_refresh_tests! {
    offline: GONE, GONE => HAWKEYE, true,
    busy: BUSY, BUSY => HAWKEYE, true,
    // Each list is of use without the other.
    only_new_tunes: Some(NEW_LENGTHS), GONE => NEW, false,
    only_new_titles: BUSY, Some(NEW_TITLES) => COMMANDO, false,
}

// Invariant: a failed refresh loses nothing, even if new lists could not be kept.
#[test]
fn old_kept_lists_do_not_replace_newer_ones() {
    let host = renewed();
    let catalog = prepared(&host);
    host.has_full_disk.set(true);
    now(catalog.prepare(true)).unwrap();
    host.go_offline();
    assert!(now(catalog.prepare(true)).is_err());
    assert_eq!(search(&catalog, "newer"), [NEW]);
}

#[test]
fn next_try_loads_only_what_is_missing() {
    let host = online();
    host.remove(STIL);
    let catalog = Catalog::new(&host, URL);
    assert!(now(catalog.prepare(false)).is_err());
    let query = Query::new("commando");
    assert!(!catalog.search(&query, 9).unwrap().is_complete);
    host.serve(STIL, TITLES);
    host.downloads();
    now(catalog.prepare(false)).unwrap();
    assert_eq!(host.downloads(), 1);
    assert!(catalog.search(&query, 9).unwrap().is_complete);
    assert_eq!(search(&catalog, "arcade"), [COMMANDO]);
}

/// Enough for any operation to finish.
const MANY_WAITS: usize = 50;

// Invariant: the old lists serve during a refresh, and giving up on one at any
// point leaves whole lists behind.
#[test]
fn abandoned_refresh_leaves_whole_lists() {
    let mut were_abandoned = 0;
    for waits in 1..MANY_WAITS {
        let host = renewed();
        let catalog = prepared(&host);
        host.is_slow.set(true);
        were_abandoned += usize::from(abandon(catalog.prepare(true), waits));
        host.is_slow.set(false);
        host.go_offline();
        for catalog in [catalog, prepared(&host)] {
            let tunes = search(&catalog, "");
            assert!(tunes == EVERYTHING || tunes == [NEW], "{waits}: {tunes:?}");
        }
    }
    // Two downloads, each kept.
    assert_eq!(were_abandoned, 4);
}

// Invariant: whoever finishes last, old lists never replace new ones, neither here
// nor on disk.
#[test]
fn slow_start_does_not_undo_a_refresh() {
    for waits in 1..MANY_WAITS {
        let host = online();
        let catalog = Catalog::new(&host, URL);
        host.is_slow.set(true);
        let mut start = pin!(catalog.prepare(false));
        let is_starting = abandon(start.as_mut(), waits);
        host.is_slow.set(false);
        host.serve(SONGLENGTHS, NEW_LENGTHS);
        host.serve(STIL, NEW_TITLES);
        let mut refresh = pin!(catalog.prepare(true));
        let is_refreshing = abandon(refresh.as_mut(), 1);
        if is_starting {
            now(start).unwrap();
        }
        if is_refreshing {
            now(refresh).unwrap();
        }
        host.go_offline();
        for catalog in [&catalog, &prepared(&host)] {
            assert_eq!(search(catalog, "newer"), [NEW], "{waits}");
        }
    }
}

/// Counts how often it was told to look again.
#[derive(Default)]
struct Bell(AtomicUsize);

impl Wake for Bell {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

// Invariant: nobody waits for one who gave up, and all who wait are told.
#[test]
fn next_in_turn_is_woken_when_another_gives_up() {
    let host = online();
    let catalog = Catalog::new(&host, URL);
    host.is_slow.set(true);
    let mut first = Box::pin(catalog.prepare(false));
    assert!(abandon(first.as_mut(), 1));
    host.is_slow.set(false);
    let bells = [(); 2].map(|()| Arc::new(Bell::default()));
    let mut others = [(); 2].map(|()| Box::pin(catalog.prepare(false)));
    for (other, bell) in others.iter_mut().zip(&bells) {
        let waker = bell.clone().into();
        // Being asked twice is no reason to be told twice.
        for _ in 0..2 {
            let mut context = Context::from_waker(&waker);
            assert!(other.as_mut().poll(&mut context).is_pending());
        }
    }
    drop(first);
    assert!(bells.iter().all(|bell| bell.0.load(Ordering::Relaxed) == 1));
    // The one who comes next may have lost interest, too.
    let [gone, last] = others;
    drop(gone);
    now(last).unwrap();
    assert_eq!(search(&catalog, "arcade"), [COMMANDO]);
}

const TUNE_URL: &str = "https://example.org/C64Music/MUSICIANS/H/Hubbard_Rob/Commando.sid";
const DATA_OFFSET: u8 = 0x7C;

/// The smallest file that can be played, unlike others with another `mark`.
fn sid(mark: u8) -> Vec<u8> {
    let mut file = vec![0; usize::from(DATA_OFFSET)];
    file[..4].copy_from_slice(b"PSID");
    file[5] = 2;
    file[7] = DATA_OFFSET;
    // The address to load at, then code.
    file.extend([0, 0x10, mark]);
    file
}

/// A list that has Commando with the checksum of `file`.
fn list_with(file: &[u8]) -> String {
    let checksum = Checksum::of(file);
    format!("; /MUSICIANS/H/Hubbard_Rob/Commando.sid\n{checksum}=0:10\n")
}

fn load(host: &Fake) -> std::io::Result<Vec<u8>> {
    now(Catalog::new(host, URL).load(&id(COMMANDO))).map(|tune| tune.bytes)
}

// A playlist may start with a tune before the lists are here.
#[test]
fn tunes_load_without_lists() {
    let host = Fake::default().with(TUNE_URL, sid(1));
    let tune = now(Catalog::new(&host, URL).load(&id(COMMANDO))).unwrap();
    assert_eq!(tune.bytes, sid(1));
    assert_eq!(tune.name, "Commando.sid");
    assert_eq!(tune.checksum, Checksum::of(&sid(1)));
    assert_eq!(tune.origin, TUNE_URL);
    host.go_offline();
    assert_eq!(load(&host).unwrap(), sid(1));
}

// Invariant: the origin of a tune leads back to it.
#[test]
fn origins_lead_back() {
    let host = online();
    for url in [URL, "https://example.org/C64Music/"] {
        let catalog = Catalog::new(&host, url);
        assert_eq!(catalog.find(TUNE_URL), Some(id(COMMANDO)));
        for other in [
            "https://example.org/C64Music2/a.sid",
            "https://example.org/a.sid",
            URL,
            STIL,
            "",
        ] {
            assert_eq!(catalog.find(other), None, "{other}");
        }
    }
}

macro_rules! wrong_content_tests {
    ($($name:ident: $bytes:expr,)*) => {
        $(
            // Invariant: what is no tune is neither returned nor kept.
            #[test]
            fn $name() {
                let host = Fake::default().with(TUNE_URL, $bytes);
                assert_eq!(load(&host).unwrap_err().kind(), ErrorKind::InvalidData);
                host.serve(TUNE_URL, sid(1));
                assert_eq!(load(&host).unwrap(), sid(1));
            }
        )*
    };
}

wrong_content_tests! {
    login_page: [b"<!DOCTYPE html>".as_slice(), &[b' '; 200]].concat(),
    empty: b"",
    cut_header: b"PSID cut sho",
    cut_before_the_code: &sid(1)[..usize::from(DATA_OFFSET) + 2],
    data_inside_the_header: { let mut file = sid(1); file[7] = 4; file },
}

#[test]
fn both_kinds_of_sid_load() {
    let mut file = sid(1);
    file[0] = b'R';
    let host = Fake::default().with(TUNE_URL, &file);
    assert_eq!(load(&host).unwrap(), file);
}

// Invariant: a tune that has changed is renewed, but the old one is better than none.
#[test]
fn changed_tunes_are_renewed_when_possible() {
    let host = Fake::default().with(TUNE_URL, sid(1)).with(STIL, TITLES);
    host.serve(SONGLENGTHS, list_with(&sid(2)));
    load(&host).unwrap();
    let catalog = prepared(&host);
    let load = || now(catalog.load(&id(COMMANDO))).unwrap().bytes;
    host.remove(TUNE_URL);
    assert_eq!(load(), sid(1));
    host.serve(TUNE_URL, "Log in");
    assert_eq!(load(), sid(1));
    host.serve(TUNE_URL, sid(2));
    assert_eq!(load(), sid(2));
    host.downloads();
    assert_eq!(load(), sid(2));
    assert_eq!(host.downloads(), 0);
}

// Invariant: nothing uncertain replaces what is kept, such as a download cut short.
#[test]
fn cut_downloads_do_not_replace_tunes() {
    let host = Fake::default().with(TUNE_URL, sid(1)).with(STIL, TITLES);
    load(&host).unwrap();
    host.serve(SONGLENGTHS, list_with(&[sid(2), sid(2)].concat()));
    host.serve(TUNE_URL, sid(2));
    let catalog = prepared(&host);
    let load = || now(catalog.load(&id(COMMANDO))).unwrap().bytes;
    assert_eq!(load(), sid(1));
    host.go_offline();
    assert_eq!(load(), sid(1));
}

// The server is newer than the list, or the list is wrong.
#[test]
fn unexpected_tunes_still_play() {
    let host = Fake::default().with(TUNE_URL, sid(1)).with(STIL, TITLES);
    host.serve(SONGLENGTHS, list_with(&sid(2)));
    let catalog = prepared(&host);
    assert_eq!(now(catalog.load(&id(COMMANDO))).unwrap().bytes, sid(1));
    // And are better than nothing without a network.
    host.go_offline();
    assert_eq!(now(catalog.load(&id(COMMANDO))).unwrap().bytes, sid(1));
}

#[test]
fn missing_tunes_say_why() {
    let why = load(&Fake::default()).unwrap_err();
    assert_eq!(why.to_string(), "offline");
}

#[test]
fn lengths_go_by_content() {
    let host = online();
    let catalog = Catalog::new(&host, URL);
    let sum = |text: &str| text.parse::<Checksum>().unwrap();
    let commando = sum("00112233445566778899AABBCCDDEEFF");
    assert_eq!(catalog.lengths(&commando), None);
    now(catalog.prepare(false)).unwrap();
    let millis =
        |lengths: Vec<Duration>| lengths.iter().map(Duration::as_millis).collect::<Vec<_>>();
    assert_eq!(
        catalog.lengths(&commando).map(millis),
        Some(vec![10_000, 62_500])
    );
    let hawkeye = sum("112233445566778899aabbccddeeff00");
    assert_eq!(catalog.lengths(&hawkeye).map(millis), Some(vec![5_000]));
    assert_eq!(catalog.lengths(&Checksum::of(b"")), None);
}
