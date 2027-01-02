// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Sorting, and what it means for the music, seen as by a frontend.

use super::testing::session;
use super::tests::{list, names, play_on, playing_name, search, settle};
use super::*;
use crate::arrangement::Column;
use crate::collection::testing::{Gate, Shelf, TempFolder};
use proptest::prelude::*;
use retro_catalog::Source;

const SONGLENGTHS: &str = "[Database]
; /MUSICIANS/X/Zed/1.sid
00112233445566778899aabbccddeeff=0:10
; /MUSICIANS/X/Ann/2.sid
00112233445566778899aabbccddeefe=0:10
";

const fn by(by: Column) -> Option<Order> {
    Some(Order {
        by,
        is_reversed: false,
    })
}

const fn down(by: Column) -> Option<Order> {
    Some(Order {
        by,
        is_reversed: true,
    })
}

/// In a folder with `tunes`, whose details are there, and with a playlist of `entries`.
fn browsing(gate: &Gate, tunes: &[&'static str], entries: &[&str]) -> Session {
    let shelf = Shelf::gated("Shelf", tunes, gate);
    let mut session = session(list(entries), vec![shelf], sequencer::Start::Idle);
    settle(&mut session);
    session
}

fn in_folder(tunes: &[&'static str]) -> Session {
    browsing(&Gate::default(), tunes, &[])
}

fn with_playlist(entries: &[&'static str]) -> Session {
    browsing(&Gate::default(), entries, entries)
}

fn sort(session: &mut Session, order: Option<Order>) {
    session.sort(order);
    settle(session);
}

/// Titles without the mark of the fake.
fn titles(rows: Vec<Row>) -> Vec<String> {
    let titles = rows.into_iter().map(|row| row.title);
    titles.map(|it| it.trim_end_matches('*').into()).collect()
}

fn on_screen(session: &Session) -> Vec<String> {
    titles(session.rows(0..usize::MAX))
}

fn playlist(session: &Session) -> Vec<String> {
    titles(session.playlist_rows(0..usize::MAX))
}

/// What plays after the current tune, and after that, and so on.
fn next(session: &mut Session, count: usize) -> Vec<String> {
    let mut heard = vec![];
    for _ in 0..count {
        play_on(session);
        heard.push(playing_name(session).to_string());
    }
    heard
}

/// Plays the row that says `title`.
fn play(session: &mut Session, title: &str) {
    start(session, title);
    settle(session);
}

fn start(session: &mut Session, title: &str) {
    let row = on_screen(session).iter().position(|it| it == title);
    session.select(row.unwrap());
    session.open_selected();
}

fn play_entry(session: &mut Session, title: &str) {
    let row = playlist(session).iter().position(|it| it == title);
    session.play_entry(row.unwrap());
    settle(session);
}

/// The orders of a folder; the top one is how it comes.
macro_rules! order_tests {
    ($($name:ident: $tunes:expr, $order:expr => $rows:expr;)*) => {$(
        #[test]
        fn $name() {
            let mut session = in_folder(&$tunes);
            sort(&mut session, $order);
            assert_eq!(on_screen(&session), $rows);
            sort(&mut session, None);
            assert_eq!(on_screen(&session), on_screen(&in_folder(&$tunes)));
        }
    )*};
}

// Invariant: folders come first, by name; unknown things last, either way; and equal
// rows stay as they were.
order_tests! {
    titles_ignore_case: ["0 B", "0 a", "0 c"], by(Column::Title) => ["0 a", "0 B", "0 c"];
    titles_backwards: ["0 B", "0 a", "0 c"], down(Column::Title) => ["0 c", "0 B", "0 a"];
    authors:
        ["0 1 by zed", "0 2", "0 3 by Ann", "0 4 by zed"], by(Column::Author)
        => ["0 3 by Ann", "0 1 by zed", "0 4 by zed", "0 2"];
    authors_backwards:
        ["0 1 by zed", "0 2", "0 3 by Ann", "0 4 by zed"], down(Column::Author)
        => ["0 1 by zed", "0 4 by zed", "0 3 by Ann", "0 2"];
    formats: ["0 1.sid", "0 2.mod", "0 3"], by(Column::Format)
        => ["0 2.mod", "0 1.sid", "0 3"];
    lengths: ["0 1 long", "0 2", "0 3"], by(Column::Length) => ["0 2", "0 3", "0 1 long"];
    lengths_backwards:
        ["0 1", "0 long 2"], down(Column::Length) => ["0 long 2", "0 1"];
    folders_stay_on_top:
        ["a/0", "b/0", "0 c", "0 d"], down(Column::Title) => ["a", "b", "0 d", "0 c"];
}

// Invariant: an archive is sorted as if it was a tune.
#[test]
fn archives_go_among_the_tunes() {
    let row = |name: &str, author: &str, kind| Row {
        author: Some(author.into()),
        ..Row::new(name, kind)
    };
    let rows = [
        row("a", "z", Kind::Tune),
        row("b", "y", Kind::Archive),
        row("c", "x", Kind::Tune),
    ];
    for (order, expected) in [
        (by(Column::Title), [0, 1, 2]),
        (by(Column::Author), [2, 1, 0]),
        (down(Column::Title), [2, 1, 0]),
    ] {
        let arrangement = Arrangement::sorted(rows.clone().into_iter(), order);
        assert_eq!(
            [0, 1, 2].map(|row| arrangement.item(row).unwrap()),
            expected
        );
    }
}

#[test]
fn folders_go_by_name_whatever_the_order() {
    let folders = ["b", "a"].map(|name| Row::new(name, Kind::Folder));
    for order in [by(Column::Author), down(Column::Title)] {
        let arrangement = Arrangement::sorted(folders.clone().into_iter(), order);
        assert_eq!(arrangement.item(0), Some(1));
    }
}

#[test]
fn order_that_comes_too_late_changes_nothing() {
    let mut session = in_folder(&["x/0 a", "x/0 b"]);
    session.open_selected();
    settle(&mut session);
    session.sort(down(Column::Title));
    session.go_back();
    settle(&mut session);
    assert_eq!(names(&session), ["x"]);
}

#[test]
fn results_are_sorted_by_their_source() {
    let shelves = ["Zoo", "Ape"].map(|name| Shelf::with_index(name, &["0 x", "0 y"]));
    let mut session = session(list(&[]), shelves.into(), sequencer::Start::Idle);
    settle(&mut session);
    sort(&mut session, by(Column::Source));
    search(&mut session, "0");
    let sources = session
        .rows(0..4)
        .into_iter()
        .map(|row| row.source.unwrap());
    assert_eq!(sources.collect::<Vec<_>>(), ["Ape", "Ape", "Zoo", "Zoo"]);
}

#[test]
fn order_lasts_for_what_is_opened_later() {
    let mut session = in_folder(&["x/0 a", "x/0 b", "0 c", "0 d"]);
    sort(&mut session, down(Column::Title));
    assert_eq!(session.view().order, down(Column::Title));
    session.open_selected();
    settle(&mut session);
    assert_eq!(on_screen(&session), ["0 b", "0 a"]);
    sort(&mut session, by(Column::Title));
    session.go_back();
    settle(&mut session);
    assert_eq!(on_screen(&session), ["x", "0 c", "0 d"]);
    search(&mut session, "0");
    assert_eq!(on_screen(&session), ["0 a", "0 b", "0 c", "0 d"]);
}

// Invariant: the cursor stays on its item, whatever moves.
#[test]
fn cursor_stays_on_its_tune() {
    let mut session = in_folder(&["0 a", "0 b", "0 c"]);
    session.select(0);
    sort(&mut session, down(Column::Title));
    assert_eq!(session.view().selected, Some(2));
    play(&mut session, "0 b");
    play_on(&mut session);
    assert_eq!(playing_name(&session), "0 a");
    assert_eq!(session.view().selected, Some(2));
}

#[test]
fn cursor_stays_on_its_entry() {
    let mut session = with_playlist(&["0 b", "0 a", "0 c"]);
    session.select_entry(0);
    session.sort_playlist(by(Column::Title));
    assert_eq!(session.selected_entry(), Some(1));
    session.remove_entry(0);
    assert_eq!(session.selected_entry(), Some(0));
    session.add("Shelf://0 a", None);
    settle(&mut session);
    assert_eq!(playlist(&session), ["0 a", "0 b", "0 c"]);
    assert_eq!(session.selected_entry(), Some(1));
    session.remove_entry(1);
    assert_eq!(session.selected_entry(), Some(1));
    session.select_entry(9);
    assert_eq!(session.selected_entry(), Some(1));
    session.remove_entry(1);
    assert_eq!(session.selected_entry(), Some(0));
    session.remove_entry(0);
    assert_eq!(session.selected_entry(), None);
}

#[test]
fn cursor_follows_the_playlist_unless_moved() {
    let mut session = with_playlist(&["0 b", "0 a", "0 c"]);
    session.sort_playlist(by(Column::Title));
    play_entry(&mut session, "0 a");
    session.select_entry(0);
    play_on(&mut session);
    assert_eq!(session.selected_entry(), Some(1));
    session.select_entry(0);
    play_on(&mut session);
    assert_eq!(session.selected_entry(), Some(0));
}

// Invariant: what follows is the next row on screen.
#[test]
fn folder_plays_on_as_sorted() {
    let mut session = in_folder(&["0 a", "0 b", "0 c", "0 d", "x/0"]);
    play(&mut session, "0 b");
    sort(&mut session, down(Column::Title));
    assert_eq!(playing_name(&session), "0 b");
    assert_eq!(next(&mut session, 3), ["0 a", "0 d", "0 c"]);
    sort(&mut session, None);
    assert_eq!(next(&mut session, 1), ["0 d"]);
}

#[test]
fn playlist_plays_on_as_sorted() {
    let mut session = with_playlist(&["0 b", "0 d", "0 a", "0 c"]);
    play_entry(&mut session, "0 b");
    session.sort_playlist(by(Column::Title));
    assert_eq!(session.queue_row(), Some(1));
    // The last repeats, as ever.
    assert_eq!(next(&mut session, 3), ["0 c", "0 d", "0 d"]);
    session.sort_playlist(None);
    assert_eq!(next(&mut session, 2), ["0 a", "0 c"]);
}

// Only from where the music comes: the user may look around in any order.
#[test]
fn sorting_another_place_changes_nothing() {
    let mut session = browsing(
        &Gate::default(),
        &["0 a", "0 b", "0 c", "x/0 y"],
        &["0 c", "0 b", "0 a"],
    );
    play(&mut session, "0 a");
    session.select(0);
    session.open_selected();
    settle(&mut session);
    sort(&mut session, down(Column::Title));
    session.sort_playlist(by(Column::Title));
    assert_eq!(next(&mut session, 1), ["0 b"]);
    session.go_back();
    settle(&mut session);
    assert_eq!(next(&mut session, 1), ["0 a"]);
}

#[test]
fn results_play_on_although_the_folder_has_the_same_tune() {
    let mut session = in_folder(&["0 a x", "0 b", "0 c x"]);
    search(&mut session, "x");
    play(&mut session, "0 a x");
    session.close_search();
    settle(&mut session);
    assert_eq!(next(&mut session, 1), ["0 c x"]);
}

#[test]
fn folder_opened_again_is_the_same_place() {
    let mut session = in_folder(&["0 a", "0 b", "0 c"]);
    play(&mut session, "0 b");
    session.go_back();
    session.open_selected();
    settle(&mut session);
    sort(&mut session, down(Column::Title));
    assert_eq!(next(&mut session, 1), ["0 a"]);
}

// Invariant: sorting leaves a tune on its way alone, and it goes on from there.
#[test]
fn tune_on_its_way_arrives_after_sorting() {
    let gate = Gate::default();
    let mut session = browsing(
        &gate,
        &["0 a", "0 stuck", "0 z"],
        &["0 z", "0 stuck", "0 a"],
    );
    start(&mut session, "0 stuck");
    session.sort(down(Column::Title));
    session.update();
    assert_eq!(session.loading(), Some("0 stuck*"));
    gate.open();
    settle(&mut session);
    assert_eq!(playing_name(&session), "0 stuck");
    assert_eq!(next(&mut session, 1), ["0 a"]);

    session.play_entry(1);
    session.sort_playlist(by(Column::Title));
    settle(&mut session);
    assert_eq!(playing_name(&session), "0 stuck");
    assert_eq!(next(&mut session, 1), ["0 z"]);
}

// Invariant: sorting leaves the music alone.
#[test]
fn sorting_neither_restarts_nor_resumes() {
    let mut session = with_playlist(&["0 b", "0 a"]);
    play_entry(&mut session, "0 b");
    session.skip_ahead(Duration::from_secs(3));
    session.toggle_pause();
    session.sort_playlist(by(Column::Title));
    sort(&mut session, down(Column::Title));
    assert!(session.is_paused());
    assert!(session.elapsed() >= Duration::from_secs(3));
    assert_eq!(playing_name(&session), "0 b");
}

#[test]
fn playlist_goes_on_after_its_current_entry_was_removed() {
    let mut session = with_playlist(&["0 a", "0 d", "0 b", "0 c"]);
    session.sort_playlist(by(Column::Title));
    play_entry(&mut session, "0 b");
    session.remove_entry(1);
    session.sort_playlist(down(Column::Title));
    assert_eq!(playlist(&session), ["0 d", "0 c", "0 a"]);
    // The one that was next still is.
    assert_eq!(next(&mut session, 2), ["0 c", "0 a"]);
}

// Invariant: what the user gave up does not come back by sorting.
#[test]
fn passed_entry_stays_passed() {
    let orders = [by(Column::Title), down(Column::Title), None];
    for count in 1..=orders.len() {
        let mut session = with_playlist(&["0 b", "0 a", "0 c", "0 d", "0 e"]);
        play_entry(&mut session, "0 b");
        session.play_entry(1);
        session.cancel();
        // Goes, and the others keep their places.
        session.remove_entry(4);
        for order in &orders[..count] {
            session.sort_playlist(*order);
        }
        let expected = match count {
            1 => ["0 c", "0 d"],
            // After "0 b" comes only the one given up, as the last.
            2 => ["0 a", "0 a"],
            _ => ["0 c", "0 d"],
        };
        assert_eq!(next(&mut session, 2), expected, "{count}");
    }
}

#[test]
fn passed_entry_stays_passed_while_others_play() {
    let mut session = with_playlist(&["0 a", "0 c", "0 b", "0 d"]);
    play_entry(&mut session, "0 a");
    session.play_entry(1);
    session.cancel();
    session.sort_playlist(by(Column::Title));
    assert_eq!(next(&mut session, 2), ["0 b", "0 d"]);
    session.sort_playlist(down(Column::Title));
    assert_eq!(next(&mut session, 1), ["0 b"]);
    // Until the user asks for it.
    play_entry(&mut session, "0 c");
    assert_eq!(playing_name(&session), "0 c");
    play_entry(&mut session, "0 d");
    assert_eq!(next(&mut session, 1), ["0 c"]);
}

#[test]
fn unplayed_playlist_starts_at_its_first_row() {
    let shelf = Shelf::with_index("Shelf", &["0 b", "0 a"]);
    let entries = list(&["0 b", "0 a"]);
    let mut session = session(entries, vec![shelf], sequencer::Start::Playlist(None));
    session.sort_playlist(by(Column::Title));
    settle(&mut session);
    assert_eq!(playing_name(&session), "0 a");
}

#[test]
fn subsongs_of_a_tune_are_entries_of_their_own() {
    let mut entries = list(&["4 x", "0 a"]);
    entries.entries[0].subsong = Some(2);
    entries.add("Shelf://4 x", Some(1));
    let shelf = Shelf::with_index("Shelf", &["4 x", "0 a"]);
    let mut session = session(entries, vec![shelf], sequencer::Start::Idle);
    settle(&mut session);
    session.sort_playlist(by(Column::Title));
    let subsongs = session.playlist_rows(0..3).into_iter();
    let subsongs: Vec<_> = subsongs.map(|row| row.subsong).collect();
    assert_eq!(subsongs, [None, Some(2), Some(1)]);
    session.play_entry(1);
    settle(&mut session);
    assert_eq!(session.info().subsong, 2);
    play_on(&mut session);
    assert_eq!((session.queue_row(), session.info().subsong), (Some(2), 1));
}

// Invariant: sorting never changes what is saved.
#[test]
fn saved_playlist_keeps_its_order() {
    let folder = TempFolder::new();
    let (path, other) = (folder.path().join("a.m3u"), folder.path().join("b.m3u"));
    let mut session = with_playlist(&["0 b", "0 c", "0 a"]);
    session.playlist_path.clone_from(&path);
    session.sort_playlist(by(Column::Title));
    assert!(!session.is_modified());
    session.remove_entry(2);
    session.add("Shelf://0 B", None);
    settle(&mut session);
    assert_eq!(playlist(&session), ["0 a", "0 b", "0 B"]);
    session.save_playlist().unwrap();
    list(&["0 b", "0 a", "0 B"]).save(&other).unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        std::fs::read(&other).unwrap()
    );
    // Another starts in its own order.
    session.open_playlist(&path).unwrap();
    settle(&mut session);
    assert_eq!(session.playlist_order(), None);
    assert_eq!(playlist(&session), ["0 b", "0 a", "0 B"]);
}

// Invariant: what an index tells shows at once, and sorts.
#[test]
fn late_details_sort_again() {
    let gate = Gate::default();
    let tunes = ["0 1 by zed", "0 2 by ann"];
    let shelf = Shelf::gated("stuck", &tunes, &gate);
    let mut entries = Playlist::default();
    for tune in tunes {
        entries.add(&format!("stuck://{tune}"), None);
    }
    let mut session = session(entries, vec![shelf], sequencer::Start::Idle);
    while session.view().len == 0 {
        session.update();
    }
    session.sort(by(Column::Author));
    session.sort_playlist(by(Column::Author));
    for _ in 0..3 {
        session.update();
        assert_eq!(names(&session), tunes);
    }
    gate.open();
    settle(&mut session);
    assert_eq!(on_screen(&session), ["0 2 by ann", "0 1 by zed"]);
    assert_eq!(playlist(&session), ["0 2 by ann", "0 1 by zed"]);
}

// As without a start that loads them.
#[test]
fn index_that_comes_with_a_folder_sorts_again() {
    let folder = TempFolder::new();
    folder.write("DOCUMENTS/Songlengths.md5", SONGLENGTHS);
    let stil = "/MUSICIANS/X/Ann/2.sid\n  TITLE: Zoolook\n";
    folder.write("DOCUMENTS/STIL.txt", stil);
    let root = format!("file://{}", folder.path().display());
    let tunes = ["Zed/1.sid", "Ann/2.sid"];
    let mut entries = Playlist::default();
    for tune in tunes {
        entries.add(&format!("{root}/MUSICIANS/X/{tune}"), None);
    }
    let archive = Archive::new("HVSC", &root, Source::hvsc);
    let (collections, finder) = collection::open(vec![archive], None);
    let mut session = Session::assemble(Parts {
        player: Player::new(Box::new(|_, _| Err(EngineError::UnknownFormat))),
        collections,
        finder: Some(finder),
        unticked: vec![],
        playlist: entries,
        default_length: Duration::from_secs(1),
        start: sequencer::Start::Idle,
        plays_on: false,
    });
    session.sort_playlist(by(Column::Author));
    assert_eq!(playlist(&session), ["1.sid", "2.sid"]);
    session.tick_only(0);
    settle(&mut session);
    let rows = session.playlist_rows(0..2).into_iter();
    let known: Vec<_> = rows.map(|row| (row.author.unwrap(), row.about)).collect();
    let expected = [("Ann".into(), Some("Zoolook".into())), ("Zed".into(), None)];
    assert_eq!(known, expected);
}

// Invariant: a frame costs only the rows on screen.
#[test]
fn only_rows_on_screen_are_looked_up() {
    let gate = Gate::default();
    let names = (0..500).map(|i| &*format!("0 {i:03}").leak());
    let names: Vec<&'static str> = names.collect();
    let session = browsing(&gate, &names, &names);
    let before = gate.lookups();
    assert_eq!(titles(session.rows(100..103)), ["0 100", "0 101", "0 102"]);
    assert_eq!(titles(session.playlist_rows(498..510)), ["0 498", "0 499"]);
    let _ = (session.view(), session.selected_entry());
    assert_eq!(gate.lookups() - before, 5);
}

#[test]
fn rows_tell_what_is_known() {
    let mut session = with_playlist(&["0 long x by me.mod"]);
    let expected = Row {
        album: None,
        title: "0 long x by me.mod*".into(),
        author: Some("me.mod".into()),
        about: None,
        format: Some("mod".into()),
        length: Some(Shelf::LENGTH * 2),
        subsong: None,
        source: Some("Shelf".into()),
        kind: Kind::Tune,
        is_playing: false,
    };
    assert_eq!(session.rows(0..9), std::slice::from_ref(&expected));
    assert_eq!(session.playlist_rows(0..9), [expected]);
    session.add("https://example.invalid/b.sid", Some(2));
    let unknown = Row {
        subsong: Some(2),
        ..Row::new("b.sid", Kind::Tune)
    };
    assert_eq!(session.playlist_rows(1..9), [unknown]);
}

/// What a user may do to a playlist or a folder; numbers are rows.
#[derive(Debug, Clone)]
enum Act {
    Sort(Option<Order>),
    Play(usize),
    GiveUp(usize),
    /// Whatever would follow, if anything.
    GiveUpNext,
    Remove(usize),
    Select(usize),
    End,
}

fn acts() -> impl Strategy<Value = Vec<Act>> {
    let columns = [
        Column::Title,
        Column::Author,
        Column::Format,
        Column::Length,
    ];
    let order = (proptest::sample::select(columns.to_vec()), any::<bool>());
    let order = order.prop_map(|(by, is_reversed)| Order { by, is_reversed });
    let row = 0..8_usize;
    let act = prop_oneof![
        3 => proptest::option::weighted(0.8, order).prop_map(Act::Sort),
        2 => row.clone().prop_map(Act::Play),
        1 => row.clone().prop_map(Act::GiveUp),
        2 => Just(Act::GiveUpNext),
        1 => row.clone().prop_map(Act::Remove),
        1 => row.prop_map(Act::Select),
        4 => Just(Act::End),
    ];
    proptest::collection::vec(act, 1..25)
}

const TUNES: [&str; 8] = [
    "0 d by x.mod",
    "0 a",
    "0 long c by y.sid",
    "0 f by x.sid",
    "0 b by z",
    "0 long h",
    "0 e.mod",
    "0 g by y.mod",
];

/// The same by names alone: what plays, and where the cursor is.
#[derive(Debug)]
struct Model {
    rows: Vec<String>,
    playing: String,
    /// What was next when what played was removed; nothing at the end.
    instead: Option<String>,
    /// Those given up when it was their turn.
    passed: Vec<String>,
    cursor: Option<String>,
}

impl Model {
    fn new(rows: Vec<String>, playing: &str, cursor: usize) -> Self {
        Self {
            cursor: Some(rows[cursor].clone()),
            rows,
            playing: playing.into(),
            instead: None,
            passed: vec![],
        }
    }

    fn row(&self, title: &str) -> Option<usize> {
        self.rows.iter().position(|it| it == title)
    }

    /// The first from `row` on that was not given up.
    fn from(&self, row: usize) -> Option<String> {
        let mut rest = self.rows.iter().skip(row);
        rest.find(|it| !self.passed.contains(it)).cloned()
    }

    /// What follows, unless this is the end.
    fn next(&self) -> Option<String> {
        match self.row(&self.playing) {
            Some(row) => self.from(row + 1),
            None => self.instead.clone(),
        }
    }

    fn give_up(&mut self, title: &str) {
        if self.next().as_deref() == Some(title) {
            self.passed.push(title.into());
            self.instead = self.from(self.row(title).unwrap());
        }
    }

    fn remove(&mut self, row: usize) {
        let next = self.next();
        let gone = self.rows.remove(row);
        self.instead = match next {
            Some(next) if next == gone => self.from(row),
            other => other,
        };
        if self.cursor.as_ref() == Some(&gone) {
            self.cursor = self.rows.get(row).or(self.rows.last()).cloned();
        }
    }

    /// The user chose it.
    fn play(&mut self, title: String) {
        self.playing = title;
        self.passed.clear();
    }

    /// It was its turn.
    fn start(&mut self, title: String) {
        self.passed.retain(|it| *it != title);
        self.playing = title;
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    // Invariants: what follows is the next row on screen, sorting loses and repeats
    // nothing, and the cursor stays on its tune, whatever the user does.
    #[test]
    fn folder_keeps_its_order_whatever_happens(acts in acts()) {
        let mut session = in_folder(&TUNES);
        session.select(0);
        play(&mut session, TUNES[1]);
        session.select(0);
        let mut model = Model::new(on_screen(&session), TUNES[1], 0);
        for act in acts {
            match act {
                Act::Sort(order) => {
                    sort(&mut session, order);
                    model.rows = on_screen(&session);
                }
                Act::Play(row) => {
                    session.select(row);
                    session.open_selected();
                    settle(&mut session);
                    model.play(model.rows[row].clone());
                    model.cursor = Some(model.playing.clone());
                }
                Act::GiveUp(row) => {
                    session.select(row);
                    session.open_selected();
                    session.cancel();
                    model.cursor = Some(model.rows[row].clone());
                }
                Act::GiveUpNext | Act::Remove(_) => continue,
                Act::Select(row) => {
                    session.select(row);
                    model.cursor = Some(model.rows[row].clone());
                }
                Act::End => {
                    play_on(&mut session);
                    let next = model.next().unwrap_or_else(|| model.rows[0].clone());
                    if model.cursor.as_ref() == Some(&model.playing) {
                        model.cursor = Some(next.clone());
                    }
                    model.start(next);
                }
            }
            check(&model, on_screen(&session), playing_name(&session), session.view().selected)?;
        }
    }

    #[test]
    fn playlist_keeps_its_order_whatever_happens(acts in acts()) {
        let mut session = with_playlist(&TUNES);
        session.play_entry(0);
        settle(&mut session);
        session.select_entry(4);
        let mut model = Model::new(playlist(&session), TUNES[0], 4);
        for act in acts {
            let len = model.rows.len();
            match act {
                Act::Sort(order) => {
                    session.sort_playlist(order);
                    settle(&mut session);
                    model.rows = playlist(&session);
                }
                Act::Play(row) => {
                    session.play_entry(row % len);
                    settle(&mut session);
                    model.play(model.rows[row % len].clone());
                }
                Act::GiveUp(row) => {
                    session.play_entry(row % len);
                    session.cancel();
                    model.give_up(&model.rows[row % len].clone());
                }
                Act::GiveUpNext => {
                    if let Some(next) = model.next() {
                        session.play_entry(model.row(&next).unwrap());
                        session.cancel();
                        model.give_up(&next);
                    }
                }
                Act::Remove(row) if len > 1 => {
                    session.remove_entry(row % len);
                    model.remove(row % len);
                }
                Act::Remove(_) => continue,
                Act::Select(row) => {
                    session.select_entry(row % len);
                    model.cursor = Some(model.rows[row % len].clone());
                }
                Act::End => {
                    play_on(&mut session);
                    let end = len - 1;
                    let next = model.next().unwrap_or_else(|| model.rows[end].clone());
                    let cursor = model.cursor.as_ref().and_then(|it| model.row(it));
                    if cursor.map(|row| row + 1) == model.row(&next) {
                        model.cursor = Some(next.clone());
                    }
                    model.start(next);
                }
            }
            check(&model, playlist(&session), playing_name(&session), session.selected_entry())?;
        }
        let saved = session.playlist().entries.iter().map(|it| it.display_name.clone());
        let expected = TUNES.iter().filter(|it| model.rows.iter().any(|row| row == *it));
        prop_assert!(saved.eq(expected.copied()));
    }
}

fn check(
    model: &Model,
    rows: Vec<String>,
    playing: &str,
    cursor: Option<usize>,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(&rows, &model.rows);
    prop_assert_eq!(playing, &*model.playing);
    prop_assert_eq!(cursor.map(|row| &rows[row]), model.cursor.as_ref());
    Ok(())
}
