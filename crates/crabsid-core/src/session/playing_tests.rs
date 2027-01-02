// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What a frontend can tell about the current tune.

use super::testing::session;
use super::tests::{list, names, playing_name, search, settle};
use super::*;
use crate::arrangement::Column;
use crate::collection::testing::{Gate, Shelf, TempFolder};
use crate::engine::Formats;
use crate::engine::testing::FakeFormat;

const TUNES: [&str; 5] = ["0 a", "b/0 x", "b/0 y", "stuck/0 z", "3 bad"];

/// With `entries` in the playlist, all from a shelf with the [`TUNES`].
fn open(gate: &Gate, entries: &[&str], start: sequencer::Start) -> Session {
    let shelf = Shelf::gated("Shelf", &TUNES, gate);
    let mut session = session(list(entries), vec![shelf], start);
    settle(&mut session);
    session
}

fn idle() -> Session {
    open(&Gate::default(), &TUNES[..3], sequencer::Start::Idle)
}

/// Plays or opens what is called `name`.
fn choose(session: &mut Session, name: &str) {
    let row = names(session).iter().position(|it| it == name);
    session.select(row.unwrap());
    session.open_selected();
}

fn enter(session: &mut Session, name: &str) {
    choose(session, name);
    settle(session);
}

fn marked(rows: Vec<Row>) -> Vec<usize> {
    let rows = rows.into_iter().enumerate();
    rows.filter_map(|(i, row)| row.is_playing.then_some(i))
        .collect()
}

/// The rows marked in the browser, and in the playlist.
fn marks(session: &Session) -> (Vec<usize>, Vec<usize>) {
    let rows = session.rows(0..usize::MAX);
    (marked(rows), marked(session.playlist_rows(0..usize::MAX)))
}

macro_rules! mark_tests {
    ($($name:ident: $steps:expr => $browser:expr, $playlist:expr;)*) => {$(
        #[test]
        fn $name() {
            let mut session = idle();
            let steps: fn(&mut Session) = $steps;
            steps(&mut session);
            settle(&mut session);
            let expected: (&[usize], &[usize]) = (&$browser, &$playlist);
            let (browser, playlist) = marks(&session);
            assert_eq!((&browser[..], &playlist[..]), expected);
        }
    )*};
}

// The top has the folders `b` and `stuck`, and then `0 a`.
mark_tests! {
    nothing_is_marked_before_the_first_tune: |_| {} => [], [];
    tune_from_a_folder: |it| {
        enter(it, "b");
        enter(it, "0 y*");
    } => [1], [];
    tune_from_the_results: |it| {
        search(it, "0");
        enter(it, "0 x*");
    } => [1], [];
    tune_from_the_results_in_its_folder: |it| {
        search(it, "0");
        enter(it, "0 x*");
        it.close_search();
        enter(it, "b");
    } => [0], [];
    tune_from_another_folder: |it| {
        enter(it, "b");
        enter(it, "0 y*");
        it.go_back();
    } => [], [];
    entry_marks_its_file_in_the_folder_too: |it| it.play_entry(0) => [2], [0];
    mark_moves_with_a_sorted_entry: |it| {
        it.play_entry(0);
        it.sort_playlist(Some(Order { by: Column::Title, is_reversed: true }));
    } => [2], [2];
    removed_entry_leaves_no_mark: |it| {
        it.play_entry(0);
        it.remove_entry(0);
    } => [2], [];
}

#[test]
fn only_the_entry_that_plays_is_marked_among_copies() {
    let mut session = idle();
    assert!(session.add("Shelf://0 a", Some(1)));
    session.play_entry(3);
    settle(&mut session);
    assert_eq!(marks(&session).1, [3]);
}

/// A SID file, told from others by its `code`.
fn sid(code: u8) -> Vec<u8> {
    const HEADER: &[u8] = b"PSID\0\x02\0\x7C";
    const CODE: usize = 0x7C;
    let mut file = vec![0; CODE + 4];
    file[..HEADER.len()].copy_from_slice(HEADER);
    file[CODE + 2] = code;
    file
}

/// With `folder` as a collection, and once more as *Local files*. Its `a.sid` and `b.sid`
/// are the same tune, and the playlist has the latter.
fn with_copies(folder: &TempFolder) -> Session {
    for (name, code) in [("a.sid", 1), ("b.sid", 1), ("c.sid", 2)] {
        folder.write(name, sid(code));
    }
    let mut archives = vec![];
    collection::add_folders(&mut archives, &[folder.path().into()], &[]);
    let (mut collections, finder) = collection::open(archives, None);
    let mut formats = Formats::default();
    formats.add(FakeFormat("PSID"));
    let files = LocalFiles::new(folder.path().into(), Arc::new(formats));
    collections.push(Box::new(files));
    let mut playlist = Playlist::default();
    playlist.add(&folder.path().join("b.sid").to_string_lossy(), None);
    let parts = super::testing::parts(playlist, collections, sequencer::Start::Idle);
    let finder = Some(finder);
    let mut session = Session::assemble(Parts { finder, ..parts });
    settle(&mut session);
    session
}

/// Plays the second of the *Local files*.
fn play_copy(session: &mut Session) {
    session.tick_only(1);
    settle(session);
    session.select(1);
    session.open_selected();
}

// Invariant: a tune is at the top once, in whatever folders and sources it is.
#[test]
fn every_tune_is_at_the_top_once() {
    let folders = [TempFolder::new(), TempFolder::new()];
    for (folder, name, code) in [
        (0, "x/y/a.sid", 1),
        (0, "x/b.sid", 2),
        (1, "z/copy of a.sid", 1),
        (1, "z/c.sid", 3),
    ] {
        folders[folder].write(name, sid(code));
    }
    let roots = folders.each_ref().map(|it| it.path().into());
    let mut archives = vec![];
    collection::add_folders(&mut archives, &roots, &[]);
    let (collections, finder) = collection::open(archives, None);
    let parts = super::testing::parts(Playlist::default(), collections, sequencer::Start::Idle);
    let finder = Some(finder);
    let mut session = Session::assemble(Parts { finder, ..parts });
    settle(&mut session);
    let shown = |session: &Session| {
        let mut names = names(session);
        names.sort();
        names
    };
    assert_eq!(shown(&session), ["a", "b", "c"]);
    session.tick(0, false);
    session.tick(0, true);
    session.tick(0, false);
    settle(&mut session);
    // By the name of its first copy, as in results.
    assert_eq!(shown(&session), ["a", "c"]);
}

macro_rules! copy_tests {
    ($($name:ident: $play:expr;)*) => {$(
        #[test]
        fn $name() {
            let folder = TempFolder::new();
            let mut session = with_copies(&folder);
            let play: fn(&mut Session) = $play;
            play(&mut session);
            settle(&mut session);
            let played = session.source().unwrap();
            assert!(played.ends_with("b.sid"), "{played}");
            session.tick_only(0);
            search(&mut session, "sid");
            settle(&mut session);
            // The copies are one result, by the name of the first.
            assert_eq!(names(&session), ["a", "c"]);
            assert_eq!(marks(&session).0, [0]);
        }
    )*};
}

// Invariant: a result is marked if it is the tune that plays, wherever that was chosen.
copy_tests! {
    copy_from_local_files_marks_the_result: play_copy;
    copy_from_the_playlist_marks_the_result: |it| it.play_entry(0);
}

// Invariant: a mark is where the music comes from, not where it may come from soon.
#[test]
fn tune_on_its_way_is_not_marked() {
    let gate = Gate::default();
    let entries = ["0 a", "stuck/0 z"];
    let mut session = open(&gate, &entries, sequencer::Start::Playlist(None));
    assert_eq!(marks(&session), (vec![2], vec![0]));
    // Chosen, and then because it is next.
    session.play_entry(1);
    session.update();
    assert_eq!(marks(&session).1, [0]);
    assert!(session.cancel());
    session.play_entry(0);
    settle(&mut session);
    session.skip_ahead(super::testing::FALLBACK);
    session.update();
    assert_eq!(session.loading(), Some("0 z"));
    assert_eq!(marks(&session).1, [0]);
    gate.open();
    settle(&mut session);
    assert_eq!(marks(&session).1, [1]);
}

// The same file, once more with another subsong.
#[test]
fn copy_on_its_way_is_not_marked() {
    let gate = Gate::default();
    gate.open();
    let mut session = open(&gate, &["stuck/0 z"], sequencer::Start::Playlist(None));
    assert!(session.add("Shelf://stuck/0 z", Some(1)));
    gate.close();
    session.skip_ahead(super::testing::FALLBACK);
    session.update();
    assert_eq!(session.loading(), Some("0 z"));
    assert_eq!(marks(&session).1, [0]);
    assert!(session.cancel());
    assert_eq!(marks(&session).1, [0]);
    gate.open();
}

#[test]
fn mark_stays_when_a_choice_does_not_open() {
    let entries = ["0 a", "3 bad"];
    let mut session = open(&Gate::default(), &entries, sequencer::Start::Playlist(None));
    session.play_entry(1);
    settle(&mut session);
    assert!(session.take_notice().is_some());
    assert_eq!(playing_name(&session), "0 a");
    assert_eq!(marks(&session).1, [0]);
}

// Invariant: a mark moves with its entry, and goes with its list.
#[test]
fn mark_follows_its_entry() {
    let mut session = idle();
    session.play_entry(1);
    settle(&mut session);
    session.remove_entry(2);
    assert_eq!(marks(&session).1, [1]);
    session.remove_entry(0);
    assert_eq!(marks(&session).1, [0]);
    session.sequencer.replace_playlist(list(&TUNES));
    assert_eq!(marks(&session).1, []);
}

macro_rules! origin_tests {
    ($($name:ident: $steps:expr => $origin:expr;)*) => {$(
        #[test]
        fn $name() {
            let mut session = idle();
            let steps: fn(&mut Session) = $steps;
            steps(&mut session);
            settle(&mut session);
            assert_eq!(session.origin().as_deref(), $origin);
        }
    )*};
}

origin_tests! {
    no_tune_is_from_nowhere: |_| {} => None;
    origin_of_a_tune_at_the_top: |it| enter(it, "0 a*") => Some("Shelf");
    origin_of_a_tune_in_a_folder: |it| {
        enter(it, "b");
        enter(it, "0 y*");
        it.go_back();
    } => Some("Shelf \u{203a} b");
    origin_of_an_entry: |it| it.play_entry(1) => Some("Shelf \u{203a} b");
}

#[test]
fn origin_outside_any_collection_is_a_folder() {
    let mut session = idle();
    for (source, folder) in [
        ("https://a.b/c/d.sid", Some("https://a.b/c")),
        (r"C:\Music\d.sid", Some(r"C:\Music")),
        ("https://a.b/c/d.sid?from=x/y", Some("https://a.b/c")),
        ("/a?/d.sid", Some("/a?")),
        ("/d.sid", Some("/")),
        ("https://a.b?from=x/y", Some("https://a.b")),
        ("https://a.b", Some("https://a.b")),
        ("https://a.b/d.sid", Some("https://a.b")),
        ("file:///d.sid", Some("file:///")),
        ("d.sid", None),
        ("", None),
    ] {
        let track = crate::list::Track::from_source(source);
        assert_eq!(session.browser.origin(&track).as_deref(), folder);
    }
    // Only a slash separates the folders of a collection.
    let track = crate::list::Track::from_source(r"Shelf://b/0 a\b");
    let origin = session.browser.origin(&track);
    assert_eq!(origin.as_deref(), Some("Shelf \u{203a} b"));
    session.search("0");
    settle(&mut session);
    assert_eq!(session.view().query.as_deref(), Some("0"));
    session.close_search();
    assert_eq!(session.view().query, None);
}

// Invariant: whoever the list names as the author is there while it plays, too.
#[test]
fn author_comes_from_the_collection_if_the_file_has_none() {
    let shelf = Shelf::with_index("Shelf", &["0 x by Ann"]);
    let parts = super::testing::parts(Playlist::default(), vec![shelf], sequencer::Start::Idle);
    let mut session = Session::assemble(parts);
    settle(&mut session);
    assert_eq!(session.author(), None);
    session.open_selected();
    settle(&mut session);
    assert_eq!(session.info().author, "");
    assert_eq!(session.author().as_deref(), Some("Ann"));
}
