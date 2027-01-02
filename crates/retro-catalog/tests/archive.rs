// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Archives that publish a list of their files, but no checksums, by one made up here.

mod host;

use host::{Fake, abandon, now, songlengths};
use md5::{Digest, Md5};
use proptest::prelude::*;
use retro_catalog::{
    Catalog, Entry, File, Found, Host, Layout, Loaded, Names, Platform, Query, Source, SourceId,
    TuneId,
};
use std::io;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

const ROOT: &str = "https://example.org";
const LIST: &str = "https://example.org/lists/all.txt";
const HEADER: &str = "FILES";

/// Has tunes such as `Format/Composer/title.tune`, which need every file with the same
/// title. They are in the folder with this name.
struct Shelves(&'static str);

impl Layout for Shelves {
    fn list(&self) -> &str {
        "lists/all.txt"
    }

    fn folder(&self) -> &str {
        self.0
    }

    fn read(&self, list: &[u8]) -> io::Result<Vec<File>> {
        let list = str::from_utf8(list).map_err(io::Error::other)?;
        let lines = list.strip_prefix(HEADER).ok_or(io::ErrorKind::Other)?;
        let files = lines.lines().filter_map(|line| {
            let (size, path) = line.split_once(' ')?;
            Some(File {
                path: path.into(),
                size: size.parse().ok()?,
                stamp: String::new(),
            })
        });
        Ok(files.collect())
    }

    fn tune(&self, path: &str) -> Option<Names> {
        let title = path.strip_suffix(".tune")?.rsplit('/').next()?;
        Some(Names {
            album: None,
            title: title.into(),
            author: path.rsplit('/').nth(1).map(Into::into),
            format: if path.starts_with("Rare/") {
                "Rare"
            } else {
                "Usual"
            },
            platform: Platform::Amiga,
        })
    }

    fn companions<'a>(&self, tune: &str, beside: &[&'a str]) -> Vec<&'a str> {
        let name = tune.rsplit('/').next().unwrap_or(tune);
        let title = name.trim_end_matches("tune");
        let beside = beside.iter().copied();
        beside.filter(|name| name.starts_with(title)).collect()
    }
}

const SONG: &str = "Usual/Me/song.tune";
const SAMPLES: &str = "Usual/Me/song.samples";
const OTHER: &str = "Rare/You/other.tune";

fn address(path: &str) -> String {
    format!("{ROOT}/files/{path}")
}

fn list(files: &[(&str, &[u8])]) -> String {
    let lines = files
        .iter()
        .map(|(path, bytes)| format!("\n{} {path}", bytes.len()));
    [HEADER.to_string()].into_iter().chain(lines).collect()
}

/// Puts these files on the server, and a list of them.
fn publish(host: &Fake, files: &[(&str, &[u8])]) {
    host.serve(LIST, list(files));
    for (path, bytes) in files {
        host.serve(&address(path), bytes);
    }
}

const FILES: &[(&str, &[u8])] = &[
    (SONG, b"old tune"),
    (SAMPLES, b"old wave"),
    (OTHER, b"other"),
];
/// As long as the old ones, but the list has another file as well.
const NEWER: &[(&str, &[u8])] = &[
    (SONG, b"new tune"),
    (SAMPLES, b"new wave"),
    (OTHER, b"other"),
    ("Rare/You/new.tune", b"new"),
];

fn world() -> Fake {
    let host = Fake::default();
    publish(&host, FILES);
    host
}

struct Archive<'a> {
    catalog: Catalog<&'a Fake>,
    source: SourceId,
}

impl<'a> Archive<'a> {
    /// As after a start.
    fn new(host: &'a Fake) -> Self {
        let mut catalog = Catalog::new(host);
        let source = catalog.add(Source::archive(ROOT, Shelves("files")));
        Self { catalog, source }
    }

    fn prepared(host: &'a Fake) -> Self {
        let archive = Self::new(host);
        archive.prepare(false).unwrap();
        archive
    }

    fn prepare(&self, refresh: bool) -> io::Result<()> {
        now(self.catalog.prepare(&self.source, refresh))
    }

    fn id(&self, path: &str) -> TuneId {
        self.catalog.at(&self.source, path).unwrap()
    }

    fn load(&self, path: &str) -> io::Result<Loaded> {
        now(self.catalog.load(&self.id(path)))
    }

    fn search(&self, query: &Query) -> Option<Found> {
        self.catalog.search(query, usize::MAX)
    }

    fn paths(&self, text: &str) -> Vec<String> {
        paths(&self.search(&Query::new(text)).unwrap())
    }
}

fn paths(found: &Found) -> Vec<String> {
    let places = found
        .tunes
        .iter()
        .map(|tune| tune.locations[0].path.clone());
    places.collect()
}

/// The contents of a tune and its companions.
fn contents(tune: &Loaded) -> Vec<&[u8]> {
    let companions = tune.companions.iter().map(|it| &*it.bytes);
    [&*tune.bytes].into_iter().chain(companions).collect()
}

const OLD_SONG: [&[u8]; 2] = [b"old tune", b"old wave"];
const NEW_SONG: [&[u8]; 2] = [b"new tune", b"new wave"];

#[test]
fn tunes_tell_what_their_path_does() {
    let host = world();
    let archive = Archive::prepared(&host);
    let tune = archive
        .search(&Query::new("SONG me"))
        .unwrap()
        .tunes
        .remove(0);
    assert_eq!(
        (tune.title.as_str(), tune.author.as_deref()),
        ("song", Some("Me"))
    );
    assert_eq!(
        (tune.format, tune.platform, tune.checksum),
        (Some("Usual"), Platform::Amiga, None)
    );
    assert_eq!(tune.id, archive.id(SONG));
    assert_eq!(tune.locations[0].origin, address(SONG));
}

#[test]
fn only_tunes_are_shown() {
    let host = world();
    let archive = Archive::prepared(&host);
    assert_eq!(archive.paths(""), [OTHER, SONG]);
    let entries = archive.catalog.browse(&archive.source, "Usual/Me").unwrap();
    let [Entry::Tune { path, .. }] = &entries[..] else {
        panic!("{entries:?}");
    };
    assert_eq!(path, SONG);
}

macro_rules! filter_tests {
    ($($name:ident: $change:expr => $expected:expr,)*) => {
        $(
            #[test]
            fn $name() {
                let host = world();
                let mut archive = Archive::new(&host);
                let hvsc = "https://example.org/hvsc";
                let songs = [("GAMES/a.sid", &b"any"[..])];
                host.serve(&format!("{hvsc}/DOCUMENTS/Songlengths.md5"), songlengths(&songs));
                let hvsc = archive.catalog.add(Source::hvsc(hvsc));
                // Without the notes, which are not on the server.
                let _ = now(archive.catalog.prepare(&hvsc, false));
                archive.prepare(false).unwrap();
                let mut query = Query::default();
                let change: fn(&mut Query) = $change;
                change(&mut query);
                assert_eq!(paths(&archive.search(&query).unwrap()), $expected);
            }
        )*
    };
}

filter_tests! {
    everything: |_| {} => [OTHER, SONG, "GAMES/a.sid"],
    by_platform: |it| it.platform = Some(Platform::Amiga) => [OTHER, SONG],
    by_other_platform: |it| it.platform = Some(Platform::C64) => ["GAMES/a.sid"],
    by_format: |it| it.format = Some("Rare".into()) => [OTHER],
    by_format_of_none: |it| it.format = Some("rare".into()) => [""; 0],
    by_both: |it| {
        it.platform = Some(Platform::C64);
        it.format = Some("Rare".into());
    } => [""; 0],
}

// Invariant: a source with many tunes does not hide those of another.
#[test]
fn limit_is_for_each_source() {
    let host = world();
    let (archive, other) = with_mirror(&host);
    let found = archive.catalog.search(&Query::default(), 1).unwrap();
    assert_eq!(
        (found.total, paths(&found)),
        (4, vec![OTHER.into(), OTHER.into()])
    );
    let sources = found.tunes.iter().map(|tune| &tune.locations[0].source);
    assert_eq!(sources.collect::<Vec<_>>(), [&archive.source, &other]);
}

const ELSEWHERE: &str = "https://example.com/mirror";

/// The archive, and another with the same files.
fn with_mirror(host: &Fake) -> (Archive<'_>, SourceId) {
    host.serve(&format!("{ELSEWHERE}/lists/all.txt"), list(FILES));
    let mut archive = Archive::prepared(host);
    let mirror = Source::archive(ELSEWHERE, Shelves("files"));
    let mirror = archive.catalog.add(mirror);
    now(archive.catalog.prepare(&mirror, false)).unwrap();
    (archive, mirror)
}

// Invariant: nothing is taken for the same without proof.
#[test]
fn tunes_without_checksums_never_merge() {
    let host = world();
    let (archive, _) = with_mirror(&host);
    let tunes = archive.search(&Query::new("song")).unwrap().tunes;
    let places: Vec<_> = tunes.iter().map(|tune| tune.locations.len()).collect();
    assert_eq!(places, [1, 1]);
    assert_ne!(tunes[0].id, tunes[1].id);
}

#[test]
fn tunes_come_with_their_companions() {
    let host = world();
    let tune = Archive::prepared(&host).load(SONG).unwrap();
    assert_eq!(
        (tune.name.as_str(), tune.origin),
        ("song.tune", address(SONG))
    );
    assert_eq!(tune.companions[0].name, "song.samples");
    assert_eq!(tune.companions.len(), 1);
    assert_eq!(tune.bytes, b"old tune");
}

#[test]
fn companions_are_limited_and_from_the_same_folder() {
    let host = Fake::default();
    let names = (0..100).map(|i| format!("Usual/Me/song.{i:02}"));
    let names: Vec<_> = names.chain(["Usual/Me/In/song.x".into()]).collect();
    let mut files: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), &b"x"[..]))
        .collect();
    files.push((SONG, b"tune"));
    publish(&host, &files);
    let companions = Archive::prepared(&host).load(SONG).unwrap().companions;
    assert_eq!(companions.len(), 16);
    assert!(companions.iter().all(|it| it.name != "song.x"));
}

#[test]
fn missing_things_are_errors() {
    let host = world();
    let archive = Archive::prepared(&host);
    for path in [
        SAMPLES,
        "Usual",
        "",
        "Usual/../song.tune",
        "/song.tune",
        "./song.tune",
    ] {
        assert_eq!(archive.catalog.at(&archive.source, path), None, "{path}");
        assert_eq!(archive.catalog.find(&address(path)), None, "{path}");
    }
    assert!(archive.load("Usual/Me/none.tune").is_err());
}

macro_rules! incomplete_tests {
    ($($name:ident: $path:expr, $answer:expr,)*) => {
        $(
            // Invariant: a tune is complete or an error, and nothing wrong is kept.
            #[test]
            fn $name() {
                let host = world();
                match $answer {
                    Some(answer) => host.serve(&address($path), answer),
                    None => host.remove(&address($path)),
                }
                assert!(Archive::new(&host).load(SONG).is_err());
                publish(&host, FILES);
                let tune = Archive::new(&host).load(SONG).unwrap();
                assert_eq!(contents(&tune), OLD_SONG);
            }
        )*
    };
}

incomplete_tests! {
    tune_is_missing: SONG, None::<&str>,
    companion_is_missing: SAMPLES, None::<&str>,
    tune_is_a_login_page: SONG, Some("<html>Please log in</html>"),
    companion_is_a_login_page: SAMPLES, Some("<html>Please log in</html>"),
}

// Invariant: what has been played once needs no network.
#[test]
fn played_tunes_stay_across_restarts() {
    let host = world();
    Archive::new(&host).load(SONG).unwrap();
    host.go_offline();
    host.downloads();
    let archive = Archive::new(&host);
    assert_eq!(contents(&archive.load(SONG).unwrap()), OLD_SONG);
    assert_eq!(host.downloads(), 0);
    assert!(archive.load(OTHER).is_err());
}

#[test]
fn damaged_tunes_are_downloaded_again() {
    let host = world();
    Archive::new(&host).load(SONG).unwrap();
    host.damage(|bytes| *bytes.last_mut().unwrap() ^= 1);
    assert_eq!(contents(&Archive::new(&host).load(SONG).unwrap()), OLD_SONG);
}

#[test]
fn refresh_renews_tunes_of_the_same_size() {
    let host = world();
    Archive::new(&host).load(SONG).unwrap();
    publish(&host, NEWER);
    // Not before, as nobody has asked.
    assert_eq!(contents(&Archive::new(&host).load(SONG).unwrap()), OLD_SONG);
    Archive::new(&host).prepare(true).unwrap();
    assert_eq!(contents(&Archive::new(&host).load(SONG).unwrap()), NEW_SONG);
    host.go_offline();
    assert_eq!(contents(&Archive::new(&host).load(SONG).unwrap()), NEW_SONG);
}

/// The samples are corrected, but the list has nothing to tell of it.
fn correct_samples(host: &Fake) {
    host.serve(&address(SAMPLES), "new wave");
}
const CORRECTED: [&[u8]; 2] = [b"old tune", b"new wave"];

#[test]
fn refresh_finds_corrections_that_the_list_does_not_tell() {
    let host = world();
    let archive = Archive::new(&host);
    archive.load(SONG).unwrap();
    correct_samples(&host);
    assert_eq!(contents(&archive.load(SONG).unwrap()), OLD_SONG);
    archive.prepare(true).unwrap();
    assert_eq!(contents(&archive.load(SONG).unwrap()), CORRECTED);
}

/// `body` as it was kept before refreshes were counted.
fn sealed(format: &str, body: &[u8]) -> Vec<u8> {
    let format = format!("retro-catalog {format} 1\n");
    [format.as_bytes(), &Md5::digest(body), body].concat()
}

// Users may have no network after an upgrade.
#[test]
fn lists_from_before_refreshes_counted_are_still_good() {
    let host = Fake::default();
    now((&host).keep(LIST, &sealed("list", list(FILES).as_bytes()))).unwrap();
    let archive = Archive::prepared(&host);
    assert_eq!(
        archive
            .catalog
            .search(&Query::new("song"), 1)
            .unwrap()
            .total,
        1
    );
}

#[test]
fn refresh_counts_after_a_restart() {
    let host = world();
    Archive::new(&host).load(SONG).unwrap();
    for sample in ["1st wave", "2nd wave"] {
        host.serve(&address(SAMPLES), sample);
        Archive::new(&host).prepare(true).unwrap();
        let tune = Archive::new(&host).load(SONG).unwrap();
        assert_eq!(tune.companions[0].bytes, sample.as_bytes());
    }
}

#[test]
fn refresh_renews_each_tune_only_once() {
    let host = world();
    let archive = Archive::new(&host);
    archive.load(SONG).unwrap();
    archive.prepare(true).unwrap();
    archive.load(SONG).unwrap();
    host.downloads();
    archive.load(SONG).unwrap();
    Archive::new(&host).load(SONG).unwrap();
    assert_eq!(host.downloads(), 0);
}

#[test]
fn failed_corrections_leave_the_old_tune() {
    let host = world();
    let archive = Archive::new(&host);
    archive.load(SONG).unwrap();
    archive.prepare(true).unwrap();
    host.serve(&address(SONG), "new tune");
    host.serve(&address(SAMPLES), "<html>Busy</html>");
    assert_eq!(contents(&archive.load(SONG).unwrap()), OLD_SONG);
    host.go_offline();
    assert_eq!(contents(&Archive::new(&host).load(SONG).unwrap()), OLD_SONG);
}

// Invariant: a tune and its companions are of the same version.
#[test]
fn old_tunes_stay_until_all_of_the_new_one_is_here() {
    let host = world();
    Archive::new(&host).load(SONG).unwrap();
    publish(&host, NEWER);
    Archive::new(&host).prepare(true).unwrap();
    for (path, answer) in [
        (SONG, None),
        (SAMPLES, None),
        (SAMPLES, Some("<html>Busy</html>")),
    ] {
        publish(&host, NEWER);
        match answer {
            Some(answer) => host.serve(&address(path), answer),
            None => host.remove(&address(path)),
        }
        let tune = Archive::new(&host).load(SONG).unwrap();
        assert_eq!(contents(&tune), OLD_SONG);
    }
}

// The list may have moved on, but what is kept is complete, and all of one version.
#[test]
fn kept_tunes_play_whatever_became_of_them() {
    let changes: [&[(&str, &[u8])]; 3] = [
        &[(SONG, b"new tune"), (SAMPLES, b"longer wave")],
        &[
            (SONG, b"old tune"),
            (SAMPLES, b"old wave"),
            ("Usual/Me/song.more", b""),
        ],
        &[(OTHER, b"other")],
    ];
    for files in changes {
        let host = world();
        Archive::new(&host).load(SONG).unwrap();
        host.go_offline();
        host.serve(LIST, list(files));
        Archive::new(&host).prepare(true).unwrap();
        let tune = Archive::new(&host).load(SONG).unwrap();
        assert_eq!(contents(&tune), OLD_SONG);
    }
}

#[test]
fn renamed_companions_need_no_refresh() {
    let host = world();
    Archive::prepared(&host);
    host.go_offline();
    publish(
        &host,
        &[(SONG, b"old tune"), ("Usual/Me/song.waves", b"waves")],
    );
    let tune = Archive::new(&host).load(SONG).unwrap();
    assert_eq!(contents(&tune), [&b"old tune"[..], b"waves"]);
}

// A session may begin before the network is there.
#[test]
fn unanswered_requests_for_a_list_do_not_count() {
    let host = world();
    Archive::prepared(&host);
    let archive = Archive::prepared(&host);
    host.go_offline();
    assert!(archive.prepare(true).is_err());
    publish(&host, &[(SONG, b"much better")]);
    assert_eq!(archive.load(SONG).unwrap().bytes, b"much better");
}

// They may be large, and no better the next time.
#[test]
fn broken_lists_are_asked_for_once() {
    let host = world();
    host.serve(LIST, "<html>Busy</html>");
    let archive = Archive::new(&host);
    for _ in 0..3 {
        assert_eq!(archive.load(OTHER).unwrap().bytes, b"other");
    }
    // The list, then the tune each time, as it is not kept.
    assert_eq!(host.downloads(), 1 + 3);
    publish(&host, FILES);
    archive.prepare(false).unwrap();
}

// Otherwise every tune of a playlist would make the user wait.
#[test]
fn silent_servers_hold_up_only_one_kept_tune() {
    let host = world();
    let archive = Archive::new(&host);
    let load_all = || [SONG, OTHER].map(|path| archive.load(path).unwrap().bytes);
    let old = load_all();
    archive.prepare(true).unwrap();
    host.downloads();
    host.is_silent.set(true);
    assert_eq!(load_all(), old);
    assert_eq!(host.downloads(), 1);

    host.is_silent.set(false);
    correct_samples(&host);
    archive.prepare(true).unwrap();
    assert_eq!(contents(&archive.load(SONG).unwrap()), CORRECTED);
}

// Any file that arrives tells that the server is back.
#[test]
fn downloads_end_the_silence() {
    const NEW: &str = "Usual/You/uncached.tune";
    let host = Fake::default();
    publish(&host, &[FILES, &[(NEW, b"uncached")]].concat());
    let archive = Archive::new(&host);
    for path in [SONG, OTHER] {
        archive.load(path).unwrap();
    }
    archive.prepare(true).unwrap();
    correct_samples(&host);
    host.is_silent.set(true);
    archive.load(OTHER).unwrap();
    assert_eq!(contents(&archive.load(SONG).unwrap()), OLD_SONG);

    host.is_silent.set(false);
    assert_eq!(archive.load(NEW).unwrap().bytes, b"uncached");
    assert_eq!(contents(&archive.load(SONG).unwrap()), CORRECTED);
}

// Each may count without the other.
#[test]
fn refreshes_of_two_programs_both_count() {
    let host = world();
    let [first, second] = [Archive::prepared(&host), Archive::prepared(&host)];
    first.prepare(true).unwrap();
    first.load(SONG).unwrap();
    correct_samples(&host);
    second.prepare(true).unwrap();
    assert_eq!(contents(&second.load(SONG).unwrap()), CORRECTED);
}

// Each request may take as long as the user's patience.
#[test]
fn silent_servers_are_asked_once() {
    let host = world();
    Archive::prepared(&host);
    let archive = Archive::prepared(&host);
    host.downloads();
    host.is_silent.set(true);
    assert!(archive.load(SONG).is_err());
    assert_eq!(host.downloads(), 1);
}

// Invariant: a new list is used, whenever the user gives up on it.
#[test]
fn abandoned_lists_are_not_lost() {
    for waits in 0..12 {
        let host = Fake::default();
        publish(&host, &[(OTHER, b"other")]);
        Archive::prepared(&host);
        let archive = Archive::prepared(&host);
        publish(&host, FILES);
        host.is_slow.set(true);
        abandon(archive.catalog.load(&archive.id(SONG)), waits);
        host.is_slow.set(false);
        assert_eq!(contents(&archive.load(SONG).unwrap()), OLD_SONG, "{waits}");
    }
}

#[test]
fn only_what_may_add_something_is_missed() {
    let host = world();
    let mut archive = Archive::prepared(&host);
    let hvsc = archive.catalog.add(Source::hvsc("https://hvsc.example"));
    let music = archive.catalog.add(Source::files("/music"));
    let incomplete = |sources| {
        let mut query = Query::new("");
        query.sources = sources;
        archive.catalog.search(&query, 1).unwrap().incomplete
    };
    assert_eq!(incomplete(None), [hvsc.clone(), music.clone()]);
    // Files without a checksum are never the same as others.
    let own = archive.source.clone();
    assert_eq!(incomplete(Some(vec![own.clone()])), []);
    // Words for what is in HVSC may be in the other, even before either is here.
    assert_eq!(incomplete(Some(vec![own, hvsc.clone()])), [hvsc, music]);
}

// Only web servers want escapes.
#[test]
fn archives_on_disk_are_read_as_they_are() {
    const MIRROR: &str = "/mirror";
    const PATH: &str = "Usual/A b/50%.tune";
    for root in [MIRROR.to_string(), format!("file://{MIRROR}")] {
        let host = Fake::default();
        host.write(&format!("{root}/lists/all.txt"), list(&[(PATH, b"x")]));
        host.write(&format!("{root}/files/{PATH}"), "x");
        let mut catalog = Catalog::new(&host);
        let source = catalog.add(Source::archive(&root, Shelves("files")));
        let id = catalog.at(&source, PATH).unwrap();
        let tune = now(catalog.load(&id)).unwrap();
        assert_eq!(
            (tune.bytes, catalog.find(&tune.origin)),
            (b"x".to_vec(), Some(id))
        );
    }
}

#[test]
fn files_may_be_right_below_the_root() {
    let host = Fake::default();
    host.serve(LIST, list(&[(SONG, b"x")]));
    let address = format!("{ROOT}/{SONG}");
    host.serve(&address, "x");
    let mut catalog = Catalog::new(&host);
    catalog.add(Source::archive(ROOT, Shelves("")));
    let id = catalog.find(&address).unwrap();
    assert_eq!(now(catalog.load(&id)).unwrap().origin, address);
}

#[test]
fn replaced_tunes_that_left_the_list_play() {
    let host = world();
    Archive::prepared(&host);
    host.serve(&address(SONG), "much better");
    host.serve(LIST, list(&[(OTHER, b"other")]));
    let tune = Archive::new(&host).load(SONG).unwrap();
    assert_eq!(tune.bytes, b"much better");
}

#[test]
fn damaged_lists_lose_no_companions() {
    let host = Fake::default();
    publish(&host, &FILES[..2]);
    Archive::prepared(&host);
    host.damage(|bytes| bytes.truncate(bytes.len() - SAMPLES.len() - 3));
    let tune = Archive::new(&host).load(SONG).unwrap();
    assert_eq!(contents(&tune), OLD_SONG);
}

/// Loads the song, with a `change` and a refresh once that has waited `waits` times.
fn refreshed_meanwhile(host: &Fake, waits: usize, change: impl Fn(&Fake)) -> Loaded {
    let archive = Archive::prepared(host);
    let id = archive.id(SONG);
    let mut load = pin!(archive.catalog.load(&id));
    let mut context = Context::from_waker(Waker::noop());
    for wait in 0.. {
        host.is_slow.set(true);
        if let Poll::Ready(tune) = load.as_mut().poll(&mut context) {
            return tune.unwrap();
        }
        if wait == waits {
            change(host);
            host.is_slow.set(false);
            archive.prepare(true).unwrap();
        }
    }
    unreachable!()
}

// Invariant: nor does a refresh in the middle of a download mix anything.
#[test]
fn refresh_during_a_load_mixes_nothing() {
    for waits in 0..12 {
        let host = world();
        let tune = refreshed_meanwhile(&host, waits, |host| publish(host, NEWER));
        let files = contents(&tune);
        assert!(files == OLD_SONG || files == NEW_SONG, "{waits}: {files:?}");
    }
}

#[test]
fn unlisted_changes_during_a_load_mix_nothing() {
    for waits in 0..12 {
        let host = world();
        let tune = refreshed_meanwhile(&host, waits, |host| {
            host.serve(&address(SONG), "new tune");
            host.serve(&address(SAMPLES), "new wave");
        });
        let files = contents(&tune);
        assert!(files == OLD_SONG || files == NEW_SONG, "{waits}: {files:?}");
    }
}

// The same, whenever the user gives up on a renewal.
#[test]
fn abandoned_renewals_mix_nothing() {
    let mut waits = 0;
    loop {
        let host = world();
        Archive::new(&host).load(SONG).unwrap();
        publish(&host, NEWER);
        Archive::new(&host).prepare(true).unwrap();
        host.is_slow.set(true);
        host.answers_late.set(true);
        let archive = Archive::new(&host);
        let gave_up = abandon(archive.catalog.load(&archive.id(SONG)), waits);
        host.is_slow.set(false);
        host.answers_late.set(false);
        host.go_offline();
        let tune = Archive::new(&host).load(SONG).unwrap();
        assert!([OLD_SONG, NEW_SONG].contains(&[contents(&tune)[0], contents(&tune)[1]]));
        // Nor does it hold up anyone else.
        assert!(archive.load(SONG).is_ok());
        if !gave_up {
            break;
        }
        waits += 1;
    }
    assert!(waits > 3, "{waits}");
}

// A playlist may name what is newer than the list here.
#[test]
fn new_and_replaced_tunes_need_no_refresh() {
    let host = world();
    Archive::prepared(&host);
    publish(
        &host,
        &[
            (SONG, b"much better"),
            (SAMPLES, b"old wave"),
            ("a/new.tune", b"new"),
        ],
    );
    assert_eq!(
        Archive::new(&host).load("a/new.tune").unwrap().bytes,
        b"new"
    );
    host.serve(LIST, list(FILES));
    Archive::new(&host).prepare(true).unwrap();
    publish(&host, &[(SONG, b"much better"), (SAMPLES, b"old wave")]);
    assert_eq!(
        Archive::new(&host).load(SONG).unwrap().bytes,
        b"much better"
    );
}

// Invariant: a tune that is on the server plays, whatever the list says.
#[test]
fn unlisted_tunes_come_alone_and_are_not_kept() {
    for answer in [
        None,
        Some(HEADER.to_string()),
        Some(list(&[(OTHER, b"other")])),
    ] {
        let host = world();
        host.remove(LIST);
        if let Some(answer) = answer {
            host.serve(LIST, answer);
        }
        let tune = Archive::new(&host).load(SONG).unwrap();
        assert_eq!(contents(&tune), OLD_SONG[..1]);
        assert!(!host.all_kept().contains(&address(SONG)));
    }
}

// The list is long, and a server in trouble has no better one.
#[test]
fn tunes_in_trouble_ask_for_a_new_list_only_once() {
    // With a list that was here before, and with one that has just come.
    for is_kept in [true, false] {
        let host = world();
        if is_kept {
            Archive::prepared(&host);
        }
        host.serve(&address(OTHER), "<html>Busy</html>");
        host.downloads();
        let archive = Archive::new(&host);
        for _ in 0..3 {
            assert!(archive.load(OTHER).is_err());
        }
        // One for each try, as the list has nothing new.
        assert_eq!(host.downloads(), 1 + 3);
    }
}

// Invariant: a failed refresh changes nothing.
#[test]
fn failed_refresh_keeps_the_old_list() {
    for answer in [None, Some("<html>Busy</html>"), Some(HEADER)] {
        let host = world();
        let archive = Archive::prepared(&host);
        match answer {
            Some(answer) => host.serve(LIST, answer),
            None => host.remove(LIST),
        }
        assert!(archive.prepare(true).is_err());
        assert_eq!(archive.paths(""), [OTHER, SONG]);
        // Also after a restart, even if that begins with a refresh.
        let again = Archive::new(&host);
        assert!(again.prepare(true).is_err());
        assert_eq!(again.paths(""), [OTHER, SONG]);
    }
}

#[test]
fn list_is_downloaded_once() {
    let host = world();
    host.has_full_disk.set(true);
    let archive = Archive::prepared(&host);
    archive.prepare(false).unwrap();
    assert_eq!(host.downloads(), 1);
    host.has_full_disk.set(false);
    let archive = Archive::prepared(&host);
    archive.prepare(false).unwrap();
    Archive::prepared(&host);
    assert_eq!(host.downloads(), 1);
}

#[test]
fn without_a_list_there_is_nothing() {
    let host = Fake::default();
    let archive = Archive::new(&host);
    assert!(archive.prepare(false).is_err());
    assert_eq!(archive.search(&Query::default()), None);
    assert_eq!(archive.catalog.browse(&archive.source, ""), None);
}

#[test]
fn paths_that_lead_elsewhere_are_left_out() {
    let host = Fake::default();
    let files = ["a//b.tune", "a/../b.tune", "/a/b.tune", "./b.tune", OTHER];
    publish(&host, &files.map(|path| (path, &b"x"[..])));
    assert_eq!(Archive::prepared(&host).paths(""), [OTHER]);
}

#[test]
fn addresses_are_escaped_as_needed() {
    let host = Fake::default();
    const PATH: &str = "Usual/A b/main#1.tune";
    host.serve(LIST, list(&[(PATH, b"x")]));
    let requested = "Usual/A%20b/main%231.tune";
    host.serve(&address(requested), "x");
    let archive = Archive::prepared(&host);
    assert_eq!(
        archive.load(PATH).unwrap().origin,
        address("Usual/A b/main%231.tune")
    );
    // Also as a web browser has it.
    let place = archive.catalog.locate(&address(requested)).unwrap();
    assert_eq!(
        (place.path.as_str(), &place.source),
        (PATH, &archive.source)
    );
}

proptest! {
    // Invariant: an address leads back to its tune, also before there is a list.
    #[test]
    fn origins_lead_back(title in "[a-z#%?@\\\\ \u{e9}\u{a0}0-9]{1,8}", is_prepared: bool) {
        let host = Fake::default();
        let path = format!("Usual/Me/{title}.tune");
        publish(&host, &[(&path, b"x")]);
        let archive = Archive::new(&host);
        let origin = archive.catalog.locate(&address("a.tune")).unwrap().origin;
        prop_assert_eq!(origin, address("a.tune"));
        if is_prepared {
            archive.prepare(false).unwrap();
            let tune = archive.search(&Query::default()).unwrap().tunes.remove(0);
            let place = &tune.locations[0];
            let found = archive.catalog.locate(&place.origin);
            prop_assert_eq!(found.as_ref(), Some(place));
            prop_assert_eq!(archive.catalog.find(&place.origin), Some(tune.id));
        }
        let id = archive.id(&path);
        prop_assert_eq!(id.to_string().parse(), Ok(id));
    }
}
