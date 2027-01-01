// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The same file in several sources.

mod host;

use host::sid::{named, sid};
use host::{Fake, MUSIC, now, songlengths};
use proptest::prelude::*;
use retro_catalog::{Catalog, Entry, Found, Query, Source, SourceId, TuneId};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

const URL: &str = "https://example.org/C64Music";
const SONGLENGTHS: &str = "https://example.org/C64Music/DOCUMENTS/Songlengths.md5";
const STIL: &str = "https://example.org/C64Music/DOCUMENTS/STIL.txt";
const ONLINE: &str = "https://example.org/C64Music/MUSICIANS/H/Hubbard_Rob/Delta.sid";
const COPY: &str = "/home/me/Music/mine/d.sid";
const OTHER: &str = "/home/me/Other";

/// In HVSC and on disk.
fn delta() -> Vec<u8> {
    named(b"Delta", b"R. Hubbard", b"1987 Thalamus")
}

fn world() -> Fake {
    let songs = [
        ("MUSICIANS/H/Hubbard_Rob/Delta.sid", &delta()[..]),
        ("DEMOS/a.sid", &sid(1)),
    ];
    let notes = "/MUSICIANS/H/Hubbard_Rob/Delta.sid\n  TITLE: Koyaanisqatsi\n";
    let host = Fake::default().with(SONGLENGTHS, songlengths(&songs));
    host.serve(STIL, notes);
    host.serve(ONLINE, delta());
    host.write(COPY, delta());
    // The same path as in HVSC, but another tune.
    host.write("/home/me/Music/DEMOS/a.sid", named(b"Own", b"Me", b""));
    host
}

struct Sources<'a> {
    catalog: Catalog<&'a Fake>,
    hvsc: SourceId,
    music: SourceId,
}

impl<'a> Sources<'a> {
    fn new(host: &'a Fake) -> Self {
        let mut catalog = Catalog::new(host);
        let hvsc = catalog.add(Source::hvsc(URL));
        let music = catalog.add(Source::files(MUSIC));
        Self {
            catalog,
            hvsc,
            music,
        }
    }

    fn prepared(host: &'a Fake) -> Self {
        let sources = Self::new(host);
        for source in [&sources.hvsc, &sources.music] {
            now(sources.catalog.prepare(source, false)).unwrap();
        }
        sources
    }

    fn search(&self, query: &Query) -> Found {
        self.catalog.search(query, usize::MAX).unwrap()
    }

    /// The titles of what matches `text`, in `sources` or anywhere.
    fn titles(&self, text: &str, sources: Option<&[&SourceId]>) -> Vec<String> {
        let mut query = Query::new(text);
        query.sources = sources.map(|those| those.iter().map(|&it| it.clone()).collect());
        let tunes = self.search(&query).tunes;
        tunes.into_iter().map(|tune| tune.title).collect()
    }

    fn delta(&self) -> TuneId {
        self.search(&Query::new("koyaanisqatsi")).tunes[0]
            .id
            .clone()
    }
}

// Invariant: identical files are one tune, wherever they are.
#[test]
fn identical_files_are_one_tune_in_two_places() {
    let host = world();
    let sources = Sources::prepared(&host);
    let found = sources.search(&Query::new("delta"));
    let [tune] = &found.tunes[..] else {
        panic!("{found:?}");
    };
    assert_eq!(tune.author.as_deref(), Some("Hubbard Rob"));
    assert_eq!(tune.about.as_deref(), Some("Koyaanisqatsi"));
    let places = tune
        .locations
        .iter()
        .map(|it| (&it.source, it.origin.as_str()));
    let places: Vec<_> = places.collect();
    assert_eq!(places, [(&sources.hvsc, ONLINE), (&sources.music, COPY)]);
    for origin in [ONLINE, COPY] {
        let id = sources.catalog.find(origin).unwrap();
        assert_eq!(sources.catalog.tune(&id).as_ref(), Some(tune));
    }
}

// Invariant: others are never merged, whatever they are called.
#[test]
fn different_files_stay_apart() {
    let host = world();
    let sources = Sources::prepared(&host);
    assert_eq!(sources.titles("demos/a", None), ["a", "Own"]);
}

macro_rules! word_tests {
    ($($name:ident: $text:expr => $all:expr, $hvsc:expr, $music:expr,)*) => {
        $(
            // Invariant: merging hides nothing, and a source shows only what it has.
            #[test]
            fn $name() {
                let host = world();
                let sources = Sources::prepared(&host);
                let (all, hvsc, music): (&[&str], &[&str], &[&str]) = (&$all, &$hvsc, &$music);
                assert_eq!(sources.titles($text, None), all);
                assert_eq!(sources.titles($text, Some(&[&sources.hvsc])), hvsc);
                assert_eq!(sources.titles($text, Some(&[&sources.music])), music);
                let both = [&sources.music, &sources.hvsc];
                assert_eq!(sources.titles($text, Some(&both)), all);
            }
        )*
    };
}

word_tests! {
    words_of_the_first_place: "koyaanisqatsi" => ["Delta"], ["Delta"], ["Delta"],
    words_of_the_second_place: "thalamus" => ["Delta"], ["Delta"], ["Delta"],
    words_of_both_places: "thalamus koyaanisqatsi mine" => ["Delta"], ["Delta"], ["Delta"],
    words_of_both_in_reverse: "koyaanisqatsi thalamus" => ["Delta"], ["Delta"], ["Delta"],
    words_of_different_tunes: "own thalamus" => [], [], [],
    nothing_is_everything: "" => ["a", "Delta", "Own"], ["a", "Delta"], ["Own", "Delta"],
}

// Invariant: no sources are not the same as all of them.
#[test]
fn nothing_is_found_in_no_sources() {
    let host = world();
    let mut query = Query::new("");
    query.sources = Some(vec![]);
    assert_eq!(Sources::prepared(&host).catalog.search(&query, 9), None);
}

// Invariant: a tune has the lengths that any copy tells, wherever it is found.
#[test]
fn lengths_come_with_the_tune() {
    let host = world();
    let mut catalog = Catalog::new(&host);
    // First, although only the other one tells.
    let music = catalog.add(Source::files(MUSIC));
    let hvsc = catalog.add(Source::hvsc(URL));
    for source in [&music, &hvsc] {
        now(catalog.prepare(source, false)).unwrap();
    }
    let lengths = |text| {
        let mut query = Query::new(text);
        query.sources = Some(vec![music.clone()]);
        let mut found = catalog.search(&query, 9).unwrap();
        found.tunes.remove(0).lengths
    };
    assert_eq!(lengths("mine"), [Duration::from_secs(10)]);
    assert_eq!(lengths("own"), []);
}

#[test]
fn only_a_prepared_source_can_be_searched() {
    let host = world();
    let sources = Sources::new(&host);
    now(sources.catalog.prepare(&sources.music, false)).unwrap();
    let here = |source: &SourceId| {
        let mut query = Query::new("");
        query.sources = Some(vec![source.clone()]);
        sources.catalog.search(&query, 1).is_some()
    };
    assert!(here(&sources.music) && !here(&sources.hvsc));
    let incomplete = || sources.search(&Query::new("own")).incomplete;
    assert_eq!(incomplete(), std::slice::from_ref(&sources.hvsc));
    now(sources.catalog.prepare(&sources.hvsc, false)).unwrap();
    assert_eq!(incomplete(), []);
}

// Titles without the tunes they are for are no reason to trust a search.
#[test]
fn missing_songlengths_leave_a_search_incomplete() {
    let host = world();
    host.remove(SONGLENGTHS);
    let sources = Sources::new(&host);
    now(sources.catalog.prepare(&sources.music, false)).unwrap();
    assert!(now(sources.catalog.prepare(&sources.hvsc, false)).is_err());
    let incomplete = sources.search(&Query::new("own")).incomplete;
    assert_eq!(incomplete, [sources.hvsc]);
}

// Invariant: merging hides nothing, such as an author that HVSC does not name.
#[test]
fn other_copies_fill_the_gaps() {
    let host = world();
    let file = named(b"A Demo", b"Somebody", b"1988 Group");
    host.serve(SONGLENGTHS, songlengths(&[("DEMOS/b.sid", &file)]));
    host.write("/home/me/Music/x.sid", &file);
    let sources = Sources::prepared(&host);
    let tune = sources.search(&Query::new("somebody")).tunes.remove(0);
    assert_eq!(tune.title, "b");
    assert_eq!(tune.author.as_deref(), Some("Somebody"));
    assert_eq!(tune.about.as_deref(), Some("1988 Group"));
}

// Invariant: origins lead back to their tune, also with one folder inside another.
#[test]
fn origins_lead_back_from_nested_folders() {
    const INNER: &str = "/home/me/Music/mine";
    let host = world();
    for roots in [[MUSIC, INNER], [INNER, MUSIC]] {
        let mut catalog = Catalog::new(&host);
        let [first, second] = roots.map(|root| catalog.add(Source::files(root)));
        // The better guess is the closer one, but what is known counts for more.
        let inner = if roots[0] == INNER { &first } else { &second };
        let expected = format!("at:{}:{COPY}", INNER.len());
        assert_eq!(catalog.find(COPY).unwrap().to_string(), expected);
        let outer = if roots[0] == MUSIC { &first } else { &second };
        now(catalog.prepare(outer, false)).unwrap();
        assert!(catalog.tune(&catalog.find(COPY).unwrap()).is_some());
        now(catalog.prepare(inner, false)).unwrap();
        assert_eq!(catalog.find(COPY).unwrap().to_string(), expected);
    }
}

// Invariant: the order in which sources arrive does not matter.
#[test]
fn sources_may_arrive_in_any_order() {
    let host = world();
    let expected = Sources::prepared(&host).search(&Query::new(""));
    let sources = Sources::new(&host);
    for source in [&sources.music, &sources.hvsc] {
        now(sources.catalog.prepare(source, false)).unwrap();
    }
    assert_eq!(sources.search(&Query::new("")), expected);
}

// Invariant: an ID survives places coming and going.
#[test]
fn ids_survive_the_loss_of_any_place() {
    let host = world();
    let id = Sources::prepared(&host).delta();
    host.serve(SONGLENGTHS, songlengths(&[("DEMOS/a.sid", &sid(1))]));
    let sources = Sources::prepared(&host);
    now(sources.catalog.prepare(&sources.hvsc, true)).unwrap();
    assert_eq!(sources.catalog.tune(&id).unwrap().locations.len(), 1);
    assert_eq!(now(sources.catalog.load(&id)).unwrap().origin, COPY);

    let host = world();
    host.delete(COPY);
    let sources = Sources::prepared(&host);
    assert_eq!(sources.catalog.tune(&id).unwrap().locations.len(), 1);
    assert_eq!(now(sources.catalog.load(&id)).unwrap().origin, ONLINE);
}

#[test]
fn sources_with_the_same_root_are_one() {
    let host = world();
    let mut sources = Sources::prepared(&host);
    let again = sources.catalog.add(Source::files("/home/me/Music/"));
    assert_eq!(again, sources.music);
    assert_eq!(sources.titles("own", None), ["Own"]);
}

// Invariant: local bytes are preferred to a download, and never kept.
#[test]
fn local_copies_save_downloads() {
    let host = world();
    let sources = Sources::prepared(&host);
    host.downloads();
    let kept = host.all_kept();
    for id in [sources.delta(), sources.catalog.find(ONLINE).unwrap()] {
        let tune = now(sources.catalog.load(&id)).unwrap();
        assert_eq!(
            (tune.origin.as_str(), tune.name.as_str()),
            (ONLINE, "Delta.sid")
        );
        assert_eq!(tune.bytes, delta());
    }
    assert_eq!((host.downloads(), host.all_kept()), (0, kept));
}

#[test]
fn kept_files_need_not_even_the_disk() {
    let host = world();
    host.delete(MUSIC);
    let mut catalog = Catalog::new(&host);
    catalog.add(Source::hvsc(URL));
    now(catalog.load(&catalog.find(ONLINE).unwrap())).unwrap();
    host.write(COPY, delta());
    let sources = Sources::prepared(&host);
    host.reads();
    now(sources.catalog.load(&sources.delta())).unwrap();
    assert_eq!(host.reads(), [""; 0]);
}

// Invariant: a changed copy is never returned under a content ID.
#[test]
fn changed_copies_are_passed_over() {
    let host = world();
    let sources = Sources::prepared(&host);
    let id = sources.delta();
    host.write(COPY, sid(9));
    assert_eq!(now(sources.catalog.load(&id)).unwrap().bytes, delta());
    // By now it is kept, too.
    host.damage(|bytes| bytes.push(0));
    host.serve(ONLINE, sid(9));
    assert!(now(sources.catalog.load(&id)).is_err());
    host.write(COPY, delta());
    assert_eq!(now(sources.catalog.load(&id)).unwrap().bytes, delta());
}

/// Loads the tune that is at `address` by its content, once `change` was made, and
/// checks that the origin leads back to it.
fn origin_after(sources: &Sources, address: &str, change: impl Fn()) -> String {
    let place = sources.catalog.find(address).unwrap();
    let checksum = sources.catalog.tune(&place).unwrap().checksum;
    let tunes = sources.search(&Query::new("")).tunes;
    let id = tunes.into_iter().find(|it| it.checksum == checksum);
    let id = id.unwrap().id;
    change();
    let tune = now(sources.catalog.load(&id)).unwrap();
    let back = sources.catalog.find(&tune.origin).unwrap();
    let again = now(sources.catalog.load(&back)).unwrap();
    assert_eq!(Some(tune.checksum), checksum);
    assert_eq!((again.checksum, again.bytes), (tune.checksum, tune.bytes));
    tune.origin
}

// Invariant: the origin of what was loaded by content leads back to that content.
#[test]
fn origins_are_not_of_changed_copies() {
    const TWIN: &str = "/home/me/Music/mine/e.sid";
    let host = world();
    host.write(COPY, sid(7));
    host.write(TWIN, sid(7));
    let sources = Sources::prepared(&host);
    let change = || host.write(COPY, sid(9));
    assert_eq!(origin_after(&sources, TWIN, change), TWIN);
}

// The same, where the user's folder comes before HVSC.
#[test]
fn origins_are_not_of_changed_copies_before_hvsc() {
    let host = world();
    let mut catalog = Catalog::new(&host);
    let music = catalog.add(Source::files(MUSIC));
    let hvsc = catalog.add(Source::hvsc(URL));
    let sources = Sources {
        catalog,
        hvsc,
        music,
    };
    for source in [&sources.music, &sources.hvsc] {
        now(sources.catalog.prepare(source, false)).unwrap();
    }
    let change = || host.write(COPY, sid(9));
    // First downloaded, then kept.
    for _ in 0..2 {
        assert_eq!(origin_after(&sources, ONLINE, change), ONLINE);
    }
}

// Invariant: nothing uncertain replaces what is kept.
#[test]
fn wrong_downloads_are_not_kept_for_content() {
    let host = world();
    let sources = Sources::prepared(&host);
    let id = sources.delta();
    host.delete(COPY);
    host.serve(ONLINE, sid(9));
    let kept = host.all_kept();
    assert!(now(sources.catalog.load(&id)).is_err());
    assert_eq!(host.all_kept(), kept);
}

#[test]
fn lost_files_load_from_an_identical_one() {
    let host = world();
    let sources = Sources::prepared(&host);
    let id = sources.catalog.find(COPY).unwrap();
    host.delete(COPY);
    let tune = now(sources.catalog.load(&id)).unwrap();
    // As the caller began with that address.
    assert_eq!((tune.origin.as_str(), tune.bytes), (COPY, delta()));
}

const TITLES: [&str; 3] = ["Red", "Green", "Blue"];
const NAMES: [&str; 4] = ["x/red.sid", "x/one.sid", "blue.sid", "y/green.sid"];

/// Up to three folders, each with some of the tunes called `TITLES` at some of the
/// paths in `NAMES`.
fn folders() -> impl Strategy<Value = Vec<BTreeMap<usize, usize>>> {
    let files = prop::collection::btree_map(0..NAMES.len(), 0..TITLES.len(), 1..4);
    prop::collection::vec(files, 1..4)
}

proptest! {
    // Invariant: merging hides nothing and invents nothing, compared to a search
    // written in the simplest way.
    #[test]
    fn searching_is_complete(folders in folders(), words in prop::sample::subsequence(
        vec!["red", "green", "blue", "one", "x/"], 0..3), is_wanted in any::<[bool; 3]>()
    ) {
        let host = Fake::default();
        let mut catalog = Catalog::new(&host);
        let mut words_of = BTreeMap::<usize, String>::new();
        let mut sources = vec![];
        for (at, files) in folders.iter().enumerate() {
            let root = format!("{OTHER}/{at}");
            for (&name, &tune) in files {
                let file = named(TITLES[tune].as_bytes(), b"", b"");
                host.write(&format!("{root}/{}", NAMES[name]), file);
                let text = format!("{} {} ", NAMES[name], TITLES[tune].to_lowercase());
                words_of.entry(tune).or_default().push_str(&text);
            }
            let source = catalog.add(Source::files(&root));
            now(catalog.prepare(&source, false)).unwrap();
            sources.push(source);
        }
        let titles = |sources: Option<Vec<SourceId>>| {
            let mut query = Query::new(words.join(" "));
            query.sources = sources;
            let found = catalog.search(&query, usize::MAX).unwrap();
            assert_eq!(found.total, found.tunes.len());
            let titles = found.tunes.into_iter().map(|tune| tune.title);
            let set: BTreeSet<_> = titles.collect();
            assert_eq!(set.len(), found.total);
            set
        };
        let matches = |tune: &usize| words.iter().all(|word| words_of[tune].contains(word));
        let expected = |tunes: &mut dyn Iterator<Item = &usize>| -> BTreeSet<String> {
            tunes.filter(|tune| matches(tune)).map(|&tune| TITLES[tune].to_string()).collect()
        };
        prop_assert_eq!(titles(None), expected(&mut words_of.keys()));
        let wanted = folders.iter().zip(&sources).zip(is_wanted);
        let (files, some): (Vec<_>, Vec<_>) =
            wanted.filter_map(|(it, is_wanted)| is_wanted.then_some(it)).unzip();
        if !some.is_empty() {
            let some = some.into_iter().cloned().collect();
            let mut tunes = files.into_iter().flat_map(BTreeMap::values);
            prop_assert_eq!(titles(Some(some)), expected(&mut tunes));
        }
        for (files, source) in folders.iter().zip(sources) {
            prop_assert_eq!(titles(Some(vec![source.clone()])), expected(&mut files.values()));
            prop_assert_eq!(count(&catalog, &source, ""), files.len());
        }
    }
}

/// How many files there are in and below `folder`.
fn count(catalog: &Catalog<&Fake>, source: &SourceId, folder: &str) -> usize {
    let entries = catalog.browse(source, folder).unwrap().into_iter();
    let counts = entries.map(|entry| match entry {
        Entry::Folder { path, .. } => count(catalog, source, &path),
        Entry::Tune { .. } => 1,
    });
    counts.sum()
}
