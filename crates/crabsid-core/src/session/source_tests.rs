// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Which sources are browsed and searched, and what that means for the music, seen as by
//! a frontend.

use super::tests::{list, names, play_on, playing_name, search, settle};
use super::*;
use crate::arrangement::Column;
use crate::collection::testing::{Gate, Shelf, wait_until};

/// Two sources with an index, each with a folder, and one that cannot be searched.
fn shelves(gate: &Gate) -> Vec<Box<dyn Collection>> {
    vec![
        Shelf::gated("Shelf", &["b/0 x", "0 a", "0 c"], gate),
        Shelf::gated("Ape", &["a/0 y", "0 b", "stuck/0 z"], gate),
        Shelf::plain("Files", &["0 d"]),
    ]
}

fn started(collections: Vec<Box<dyn Collection>>, unticked: &[&str]) -> Session {
    let parts = Parts {
        unticked: unticked.iter().map(ToString::to_string).collect(),
        ..super::testing::parts(list(&[]), collections, sequencer::Start::Idle)
    };
    let mut session = Session::assemble(parts);
    session.update();
    session
}

fn open() -> Session {
    let mut session = started(shelves(&Gate::default()), &[]);
    settle(&mut session);
    session
}

fn tick(session: &mut Session, source: usize, is_ticked: bool) {
    session.tick(source, is_ticked);
    settle(session);
}

/// Opens or plays what is called `name`.
fn enter(session: &mut Session, name: &str) {
    select(session, name);
    session.open_selected();
    settle(session);
}

fn select(session: &mut Session, name: &str) {
    let row = names(session).iter().position(|it| it == name);
    session.select(row.unwrap());
}

fn selected(session: &Session) -> Option<String> {
    let row = session.view().selected?;
    names(session).get(row).cloned()
}

fn ticked(session: &Session) -> Vec<bool> {
    let sources = session.sources().into_iter();
    sources.map(|it| it.is_ticked).collect()
}

/// What is on screen after ticking only some of Shelf, Ape and Files.
macro_rules! top_tests {
    ($($name:ident: $ticked:expr => $title:expr, $rows:expr;)*) => {$(
        #[test]
        fn $name() {
            let mut session = open();
            for (source, is_ticked) in $ticked.into_iter().enumerate() {
                session.tick(source, is_ticked);
            }
            let rows: &[&str] = &$rows;
            assert_eq!(names(&session), rows);
            assert_eq!(session.view().title, $title);
            assert!(session.view().is_top);
            assert_eq!(ticked(&session), $ticked);
        }
    )*};
}

top_tests! {
    all_are_side_by_side: [true, true, true]
        => "Collections", ["b", "0 a*", "0 c*", "a", "stuck", "0 b*", "0 d"];
    one_is_left_out: [true, false, true] => "Collections", ["b", "0 a*", "0 c*", "0 d"];
    one_has_its_own_name: [false, true, false] => "Ape", ["a", "stuck", "0 b*"];
    none_shows_nothing: [false, false, false] => "Collections", [];
}

#[test]
fn rows_at_the_top_tell_their_source() {
    let sources = open().rows(0..9).into_iter().map(|row| row.source.unwrap());
    let expected = ["Shelf", "Shelf", "Shelf", "Ape", "Ape", "Ape", "Files"];
    assert_eq!(sources.collect::<Vec<_>>(), expected);
}

// Invariant: the top is one list, in which folders come first.
#[test]
fn sorting_mixes_sources() {
    let mut session = open();
    let order = Order {
        by: Column::Title,
        is_reversed: true,
    };
    session.sort(Some(order));
    settle(&mut session);
    let sorted = ["a", "b", "stuck", "0 d", "0 c*", "0 b*", "0 a*"];
    assert_eq!(names(&session), sorted);
    tick(&mut session, 0, false);
    assert_eq!(names(&session), ["a", "stuck", "0 d", "0 b*"]);
    tick(&mut session, 0, true);
    assert_eq!(names(&session), sorted);
}

#[test]
fn names_say_what_is_not_ticked_at_first() {
    let mut session = started(shelves(&Gate::default()), &["Ape", "Gone"]);
    settle(&mut session);
    assert_eq!(ticked(&session), [true, false, true]);
    assert_eq!(names(&session), ["b", "0 a*", "0 c*", "0 d"]);
    // It was never listed.
    tick(&mut session, 1, true);
    assert_eq!(names(&session).len(), 7);
}

#[test]
fn only_one_goes_to_its_top() {
    let mut session = open();
    enter(&mut session, "b");
    search(&mut session, "0");
    session.select(2);
    session.tick_only(1);
    assert_eq!(names(&session), ["a", "stuck", "0 b*"]);
    assert_eq!(session.view().selected, Some(0));
    assert_eq!(ticked(&session), [false, true, false]);
    session.go_back();
    assert_eq!(session.view().title, "Ape");
}

// Invariant: a source that is slow or fails hides no other.
#[test]
fn sources_arrive_by_themselves() {
    let gate = Gate::default();
    let mut session = started(
        vec![
            Shelf::gated("stuck", &["0 a"], &gate),
            Shelf::with_index("broken", &["0 b"]),
            Shelf::with_index("Ape", &["0 c"]),
        ],
        &[],
    );
    let notes = |session: &Session| {
        let sources = session.sources().into_iter();
        sources
            .map(|it| (it.is_loading, it.note))
            .collect::<Vec<_>>()
    };
    let broken = (false, Some("broken".into()));
    let expected = [(true, None), broken.clone(), (false, None)];
    wait_until(|| {
        session.update();
        notes(&session) == expected
    });
    assert_eq!(names(&session), ["0 a", "0 b", "0 c*"]);
    gate.open();
    settle(&mut session);
    assert_eq!(notes(&session), [(false, None), broken, (false, None)]);
    // Nobody asked for it in particular.
    assert_eq!(session.take_notice(), None);
}

// Lists its top only once the test lets it.
struct Late(Box<dyn Collection>, Gate);

impl Collection for Late {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn list(&self, folder: &str) -> io::Result<Vec<collection::Entry>> {
        self.1.pass("stuck");
        self.0.list(folder)
    }
    fn fetch(&self, path: &str) -> io::Result<crate::engine::Module> {
        self.0.fetch(path)
    }
    fn locate(&self, source: &str) -> Option<String> {
        self.0.locate(source)
    }
}

// Invariant: the cursor stays on its item, whatever moves; but nobody has to move it back
// to the first row after a start.
#[test]
fn cursor_stays_when_a_source_arrives_above() {
    for (row, expected) in [(None, "0 a"), (Some(1), "0 d")] {
        let gate = Gate::default();
        let late = Late(Shelf::plain("Late", &["0 a", "0 b"]), gate.clone());
        let others = Shelf::plain("Here", &["0 c", "0 d"]);
        let mut session = started(vec![Box::new(late), others], &[]);
        wait_until(|| {
            session.update();
            session.view().len == 2
        });
        if let Some(row) = row {
            session.select(row);
        }
        gate.open();
        settle(&mut session);
        assert_eq!(session.view().len, 4);
        assert_eq!(selected(&session).as_deref(), Some(expected));
    }
}

#[test]
fn cursor_stays_when_others_are_ticked() {
    let mut session = open();
    select(&mut session, "0 b*");
    for (source, is_ticked) in [(0, false), (2, false), (0, true)] {
        tick(&mut session, source, is_ticked);
        assert_eq!(selected(&session).as_deref(), Some("0 b*"));
    }
    // It is gone, so the cursor can only stay near.
    tick(&mut session, 1, false);
    assert_eq!(selected(&session).as_deref(), Some("0 c*"));
    // With nothing left, it starts anew in the first row.
    tick(&mut session, 0, false);
    for (source, expected) in [(1, "a"), (0, "b")] {
        tick(&mut session, source, true);
        assert_eq!(selected(&session).as_deref(), Some(expected));
    }
}

#[test]
fn folder_stays_while_its_source_is_ticked() {
    let mut session = open();
    enter(&mut session, "b");
    tick(&mut session, 1, false);
    assert_eq!(session.view().title, "Shelf › b");
    tick(&mut session, 0, false);
    assert!(session.view().is_top);
    assert_eq!(names(&session), ["0 d"]);
}

#[test]
fn folder_on_its_way_from_an_unticked_source_never_opens() {
    let gate = Gate::default();
    let mut session = started(shelves(&gate), &[]);
    settle(&mut session);
    select(&mut session, "stuck");
    session.open_selected();
    session.tick(0, false);
    assert_eq!(session.loading(), Some("stuck"));
    session.tick(1, false);
    assert_eq!(session.loading(), None);
    gate.open();
    settle(&mut session);
    assert!(session.view().is_top);
}

fn found_in(session: &Session) -> Vec<String> {
    let rows = session.rows(0..99).into_iter();
    let mut sources: Vec<_> = rows.map(|row| row.source.unwrap()).collect();
    sources.dedup();
    sources
}

// Invariant: results come only from ticked sources.
#[test]
fn results_follow_the_ticks() {
    let mut session = open();
    search(&mut session, "0");
    assert_eq!(found_in(&session), ["Shelf", "Ape"]);
    select(&mut session, "0 b*");
    tick(&mut session, 0, false);
    assert_eq!(session.view().title, "Search: 0 (3 found)");
    assert_eq!(found_in(&session), ["Ape"]);
    assert_eq!(selected(&session).as_deref(), Some("0 b*"));
    // Neither nothing nor what cannot be searched finds everything.
    tick(&mut session, 1, false);
    assert_eq!(session.view().title, "Search: 0 (0 found)");
    tick(&mut session, 2, false);
    assert_eq!(names(&session), [""; 0]);
    tick(&mut session, 0, true);
    assert_eq!(found_in(&session), ["Shelf"]);
    assert_eq!(session.take_notice(), None);
    session.close_search();
    assert!(session.view().is_top);
}

#[test]
fn search_on_its_way_follows_the_ticks() {
    let mut session = open();
    session.search("0");
    session.tick(1, false);
    // Not even for a moment does it show others.
    wait_until(|| {
        session.update();
        !session.view().is_top
    });
    assert_eq!(found_in(&session), ["Shelf"]);
}

// Invariant: a folder opened from the results leads back to results of what is ticked.
#[test]
fn results_left_behind_follow_the_ticks() {
    let mut session = open();
    enter(&mut session, "b");
    search(&mut session, "0");
    tick(&mut session, 0, false);
    assert_eq!(found_in(&session), ["Ape"]);
    // The folder where the search began is no longer there.
    session.close_search();
    assert!(session.view().is_top);
}

#[test]
fn search_covers_all_ticked_wherever_it_begins() {
    let mut session = open();
    enter(&mut session, "b");
    search(&mut session, "0");
    assert_eq!(found_in(&session), ["Shelf", "Ape"]);
}

#[test]
fn search_in_nothing_is_told() {
    let mut session = open();
    session.tick_only(2);
    search(&mut session, "0");
    let notice = "Search is not available: nothing here can be searched";
    assert_eq!(session.take_notice().as_deref(), Some(notice));
    assert_eq!(names(&session), ["0 d"]);
}

// Invariant: ticks leave the current tune, its clock and a download alone; and what
// follows is from the list the music came from.
#[test]
fn music_plays_on_whatever_is_ticked() {
    let gate = Gate::default();
    let collections = vec![
        Shelf::gated("Shelf", &["0 a", "0 b", "0 stuck"], &gate),
        Shelf::gated("Ape", &["0 c"], &gate),
    ];
    let mut session = started(collections, &[]);
    settle(&mut session);
    enter(&mut session, "0 a*");
    session.skip_ahead(Duration::from_secs(1));
    let elapsed = session.elapsed();
    tick(&mut session, 0, false);
    session.tick_only(1);
    settle(&mut session);
    assert_eq!(playing_name(&session), "0 a");
    assert!(session.elapsed() >= elapsed);
    play_on(&mut session);
    assert_eq!(playing_name(&session), "0 b");
    session.skip_ahead(super::testing::FALLBACK);
    session.update();
    assert_eq!(session.loading(), Some("0 stuck*"));
    session.tick(1, false);
    session.tick_only(0);
    assert_eq!(session.loading(), Some("0 stuck*"));
    gate.open();
    settle(&mut session);
    assert_eq!(playing_name(&session), "0 stuck");
}

// As it is the same list on screen, with more in it.
#[test]
fn music_from_the_top_goes_on_in_what_is_ticked_later() {
    let mut session = open();
    session.tick_only(1);
    enter(&mut session, "0 b*");
    session.tick(2, true);
    play_on(&mut session);
    assert_eq!(session.source(), Some("Files://0 d"));
}

#[test]
fn source_that_fails_is_told_when_asked_for() {
    let mut session = started(vec![Fake::failing(), Shelf::plain("Ape", &["0 a"])], &[]);
    settle(&mut session);
    assert_eq!(session.take_notice(), None);
    assert_eq!(session.sources()[0].note.as_deref(), Some("no answer"));
    for is_ticked in [false, true] {
        tick(&mut session, 0, is_ticked);
        assert_eq!(session.take_notice(), None);
    }
    for _ in 0..2 {
        session.tick_only(0);
        settle(&mut session);
        let notice = session.take_notice();
        assert_eq!(notice.as_deref(), Some("Could not open: no answer"));
        session.dismiss_notice();
    }
}

/// Without tunes to load. Both are told how many indexes were loaded before.
struct Fake {
    list: fn(usize) -> io::Result<Vec<collection::Entry>>,
    prepare: fn(usize) -> io::Result<()>,
    indexes: std::sync::atomic::AtomicUsize,
}

impl Fake {
    fn boxed(
        list: fn(usize) -> io::Result<Vec<collection::Entry>>,
        prepare: fn(usize) -> io::Result<()>,
    ) -> Box<dyn Collection> {
        Box::new(Self {
            list,
            prepare,
            indexes: 0.into(),
        })
    }

    /// As an archive without a network.
    fn failing() -> Box<dyn Collection> {
        Self::boxed(|_| no_answer(), |_| Ok(()))
    }
}

fn no_answer<T>() -> io::Result<T> {
    Err(io::Error::other("no answer"))
}

/// One tune for each of the `indexes`.
fn growing(indexes: usize) -> io::Result<Vec<collection::Entry>> {
    let names = (0..indexes).map(|i| collection::Entry::at(&i.to_string(), Kind::Tune));
    Ok(names.collect())
}

impl Collection for Fake {
    fn name(&self) -> &'static str {
        "Fake"
    }
    fn list(&self, _: &str) -> io::Result<Vec<collection::Entry>> {
        (self.list)(self.indexes.load(std::sync::atomic::Ordering::SeqCst))
    }
    fn fetch(&self, _: &str) -> io::Result<crate::engine::Module> {
        no_answer()
    }
    fn locate(&self, _: &str) -> Option<String> {
        None
    }
    fn prepare(&self, _: bool) -> io::Result<()> {
        let before = self
            .indexes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        (self.prepare)(before)
    }
}

#[test]
fn refresh_shows_what_is_new_at_the_top() {
    for is_ticked in [true, false] {
        let mut session = started(vec![Fake::boxed(growing, |_| Ok(()))], &[]);
        settle(&mut session);
        assert_eq!(names(&session), ["0"]);
        session.tick(0, is_ticked);
        session.refresh();
        settle(&mut session);
        tick(&mut session, 0, true);
        assert_eq!(names(&session), ["0", "1"]);
    }
}

// Invariant: a number that is no source changes nothing but the ticks.
#[test]
fn unknown_source_is_harmless() {
    let mut session = open();
    session.tick(9, false);
    assert_eq!(names(&session).len(), 7);
    session.tick_only(9);
    assert_eq!(ticked(&session), [false; 3]);
}

// Invariant: the cursor stays on its item, however quick the user is.
#[test]
fn cursor_survives_untick_and_tick_during_search() {
    let mut session = open();
    search(&mut session, "0");
    select(&mut session, "0 b*");
    session.tick(0, false);
    session.tick(0, true);
    settle(&mut session);
    assert_eq!(selected(&session).as_deref(), Some("0 b*"));
}

/// Finds things only once the test lets it, after the first time.
struct SlowSearch(Box<dyn Collection>, Gate, std::sync::atomic::AtomicUsize);

impl Collection for SlowSearch {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn list(&self, folder: &str) -> io::Result<Vec<collection::Entry>> {
        self.0.list(folder)
    }
    fn fetch(&self, path: &str) -> io::Result<crate::engine::Module> {
        self.0.fetch(path)
    }
    fn locate(&self, source: &str) -> Option<String> {
        self.0.locate(source)
    }
    fn prepare(&self, refresh: bool) -> io::Result<()> {
        self.0.prepare(refresh)
    }
    fn search(&self, query: &str) -> Option<collection::Found> {
        if self.2.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 {
            self.1.pass("stuck");
        }
        self.0.search(query)
    }
}

#[test]
fn cancel_reaches_the_tune_behind_a_repeated_search() {
    let gate = Gate::default();
    let slow = SlowSearch(Shelf::with_index("Slow", &["0 a"]), gate.clone(), 0.into());
    let others = Shelf::gated("Ape", &["0 stuck"], &gate);
    let mut session = started(
        vec![Box::new(slow), others, Shelf::plain("Files", &[])],
        &[],
    );
    settle(&mut session);
    search(&mut session, "0");
    select(&mut session, "0 stuck*");
    session.open_selected();
    session.update();
    session.tick(2, false);
    session.update();
    for loading in ["results for 0", "0 stuck*"] {
        assert_eq!(session.loading(), Some(loading));
        assert!(session.cancel());
        session.update();
    }
    assert_eq!(session.loading(), None);
    gate.open();
    // What was there was no longer from ticked sources only.
    assert!(session.view().is_top);
}

#[test]
fn music_from_results_follows_the_sort_after_a_tick() {
    let mut session = started(
        vec![
            Shelf::with_index("Shelf", &["0 a", "0 b", "0 c"]),
            Shelf::with_index("Ape", &["0 x"]),
        ],
        &[],
    );
    settle(&mut session);
    search(&mut session, "0");
    enter(&mut session, "0 b*");
    tick(&mut session, 1, false);
    session.sort(Some(Order {
        by: Column::Title,
        is_reversed: true,
    }));
    settle(&mut session);
    assert_eq!(names(&session), ["0 c*", "0 b*", "0 a*"]);
    play_on(&mut session);
    assert_eq!(playing_name(&session), "0 a");
}

#[test]
fn opened_row_keeps_the_cursor() {
    let gate = Gate::default();
    let late = Late(Shelf::plain("Late", &["0 a"]), gate.clone());
    let mut session = started(vec![Box::new(late), Shelf::plain("Here", &["0 b"])], &[]);
    wait_until(|| {
        session.update();
        session.view().len == 1
    });
    session.open_selected();
    gate.open();
    settle(&mut session);
    assert_eq!(names(&session), ["0 a", "0 b"]);
    assert_eq!(selected(&session).as_deref(), Some("0 b"));
}

#[test]
fn failure_of_a_source_left_behind_is_no_news() {
    let gate = Gate::default();
    let late = Late(Fake::failing(), gate.clone());
    let mut session = started(vec![Box::new(late), Shelf::plain("Ape", &["0 a"])], &[]);
    // Listed at once, and again with the index, which is then out of the way.
    wait_until(|| {
        session.update();
        gate.guests() == 2
    });
    session.tick_only(0);
    session.tick_only(1);
    gate.open();
    settle(&mut session);
    assert_eq!(session.take_notice(), None);
    assert_eq!(session.sources()[0].note.as_deref(), Some("no answer"));
}

// Invariant: what the user asks for is told, even if ticks made it start again.
#[test]
fn search_asked_for_tells_what_it_left_out() {
    let broken = Shelf::with_index("broken", &["0 a"]);
    let shelves = vec![
        broken,
        Shelf::with_index("Ape", &["0 b"]),
        Shelf::plain("Files", &[]),
    ];
    let mut session = started(shelves, &[]);
    settle(&mut session);
    let notice = Some("Not searched: broken: broken");
    search(&mut session, "0");
    assert_eq!(session.take_notice().as_deref(), notice);
    session.dismiss_notice();
    tick(&mut session, 2, false);
    assert_eq!(session.take_notice(), None);
    assert_eq!(session.view().note.as_deref(), notice);
    session.search("0");
    session.tick(2, true);
    settle(&mut session);
    assert_eq!(session.take_notice().as_deref(), notice);
}

// As when one file of a folder cannot be read.
#[test]
fn partly_failed_index_still_shows_what_is_new() {
    let mut session = started(vec![Fake::boxed(growing, |_| no_answer())], &[]);
    settle(&mut session);
    let before = names(&session).len();
    session.refresh();
    settle(&mut session);
    assert!(names(&session).len() > before);
    assert!(session.sources()[0].note.is_some());
}

// Invariant: a source that works has no old error beside it.
#[test]
fn index_that_works_after_all_has_no_problem() {
    let prepare = |before| if before == 0 { no_answer() } else { Ok(()) };
    let mut session = started(vec![Fake::boxed(|_| growing(1), prepare)], &[]);
    settle(&mut session);
    assert_eq!(names(&session), ["0"]);
    assert_eq!(session.sources()[0].note, None);
}

#[test]
fn folder_from_the_results_leads_back_to_them() {
    let mut session = open();
    search(&mut session, "0");
    // As an archive among them would.
    let place = crate::list::Place::Folder {
        collection: 1,
        path: "a".into(),
    };
    session.browser.show_folder(place);
    assert_eq!(session.view().title, "Ape › a");
    tick(&mut session, 1, false);
    assert_eq!(session.view().title, "Search: 0 (3 found)");
    assert_eq!(found_in(&session), ["Shelf"]);
}

#[test]
fn cancelled_search_keeps_earlier_results() {
    let mut session = open();
    search(&mut session, "0");
    session.search("x");
    assert!(session.cancel());
    settle(&mut session);
    assert_eq!(session.view().title, "Search: 0 (6 found)");
}

// Invariant: nothing is loaded or looked up again without a reason.
#[test]
fn what_is_known_is_not_asked_again() {
    let gate = Gate::default();
    gate.open();
    let late = Late(Shelf::plain("Late", &["0 a"]), gate.clone());
    let shelf = Shelf::gated("Shelf", &["b/0 x"], &gate);
    let mut session = started(vec![Box::new(late), shelf], &[]);
    settle(&mut session);
    let listed = gate.guests();
    for is_ticked in [false, true] {
        tick(&mut session, 0, is_ticked);
    }
    assert_eq!(gate.guests(), listed);

    session.add("Shelf://b/0 x", None);
    session.sort_playlist(Some(Order {
        by: Column::Title,
        is_reversed: false,
    }));
    let lookups = gate.lookups();
    enter(&mut session, "b");
    assert_eq!(gate.lookups(), lookups);
}

// Invariant: nothing starts from a source that is not ticked, even while its results are
// still on screen.
#[test]
fn results_of_an_unticked_source_cannot_be_opened() {
    let gate = Gate::default();
    let slow = SlowSearch(Shelf::with_index("Slow", &["0 a"]), gate.clone(), 0.into());
    let other = Shelf::with_index("Other", &["0 b"]);
    let mut session = started(vec![Box::new(slow), other], &[]);
    settle(&mut session);
    search(&mut session, "0");
    select(&mut session, "0 b*");
    session.tick(1, false);
    session.open_selected();
    assert_eq!(selected(&session).as_deref(), Some("0 b*"));
    assert_eq!(session.loading(), Some("results for 0"));
    assert!(!session.browser.has_tune());
    // The others can.
    select(&mut session, "0 a");
    session.open_selected();
    assert!(session.browser.has_tune());
    gate.open();
    settle(&mut session);
}
