// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Narrowing the list, and what it means for the music, seen as by a frontend.

use super::testing::session;
use super::tests::{list, play_on, playing_name, search, settle};
use super::*;
use crate::arrangement::Column;
use crate::collection::testing::{Gate, Shelf, wait_until};
use proptest::prelude::*;

const TUNES: [&str; 6] = [
    "0 a by Ann.mod",
    "0 b by Bob in Game.mod",
    "0 c by Bob.mod",
    "0 d by Bob.sid",
    "0 e by Ann in Game.sid",
    "0 f by Cleo.sid",
];

/// More than any list here has, but with an end, or a mistake could take all memory.
const ENOUGH: usize = 1000;

fn with(shelves: Vec<Box<dyn Collection>>) -> Session {
    let mut session = session(list(&[]), shelves, sequencer::Start::Idle);
    session.show_facets(true);
    settle(&mut session);
    session
}

fn browsing() -> Session {
    with(vec![Shelf::with_index("Shelf", &TUNES)])
}

/// The letters of the tunes on screen.
fn letters(session: &Session) -> String {
    let rows = session.rows(0..ENOUGH);
    rows.iter()
        .filter_map(|row| row.title.chars().nth(2))
        .collect()
}

fn names(session: &Session, facet: Facet) -> Vec<String> {
    let names = session.names(facet, 0..ENOUGH).into_iter();
    names.map(told).collect()
}

fn told(name: Name) -> String {
    match name {
        Name::All => "*".into(),
        Name::Unknown => String::new(),
        Name::Known(name) => name,
    }
}

fn pick(session: &mut Session, facet: Facet, name: &str) {
    let row = names(session, facet).iter().position(|it| it == name);
    session.pick(facet, row.unwrap());
}

/// What is picked and in force.
fn picked(session: &Session) -> [String; 3] {
    Facet::ALL.map(|facet| {
        let row = session.facet(facet).unwrap().selected;
        names(session, facet).swap_remove(row)
    })
}

fn cursor(session: &Session) -> char {
    let row = session.view().selected.unwrap();
    letters(session).chars().nth(row).unwrap()
}

fn play(session: &mut Session, letter: char) {
    let row = letters(session).find(letter).unwrap();
    session.select(row);
    session.open_selected();
    settle(session);
}

fn next(session: &mut Session) -> char {
    play_on(session);
    let name = playing_name(session);
    assert!(name.starts_with("0 "), "{name}");
    name.chars().nth(2).unwrap()
}

fn sort(session: &mut Session, by: Column, is_reversed: bool) {
    session.sort(Some(Order { by, is_reversed }));
    settle(session);
}

#[test]
fn picks_narrow_the_list_and_what_is_after_them() {
    let mut session = browsing();
    assert_eq!(letters(&session), "abcdef");
    pick(&mut session, Facet::Format, "mod");
    assert_eq!(letters(&session), "abc");
    assert_eq!(names(&session, Facet::Author), ["*", "Ann", "Bob"]);
    pick(&mut session, Facet::Author, "Bob");
    assert_eq!(names(&session, Facet::Album), ["*", "", "Game"]);
    pick(&mut session, Facet::Album, "");
    assert_eq!((letters(&session), session.view().len), ("c".into(), 1));
    session.pick(Facet::Author, 0);
    assert_eq!(letters(&session), "ac");
}

#[test]
fn order_is_kept_within_the_picks() {
    let mut session = browsing();
    sort(&mut session, Column::Title, true);
    pick(&mut session, Facet::Author, "Bob");
    assert_eq!(letters(&session), "dcb");
    sort(&mut session, Column::Format, false);
    assert_eq!(letters(&session), "bcd");
    session.pick(Facet::Author, 0);
    assert_eq!(letters(&session), "abcdef");
}

#[test]
fn rows_past_the_end_pick_the_last() {
    let mut session = browsing();
    session.pick(Facet::Author, 99);
    assert_eq!(picked(&session), ["*", "Cleo", "*"]);
}

#[test]
fn names_are_found_by_their_start() {
    let mut session = browsing();
    assert!(session.jump(Facet::Author, "b"));
    assert_eq!(letters(&session), "bcd");
    assert!(!session.jump(Facet::Author, "x"));
    assert_eq!(letters(&session), "bcd");
}

// Invariant: a search always shows what it found, and costs no pick.
#[test]
fn search_widens_what_it_has_nothing_of() {
    let mut session = browsing();
    pick(&mut session, Facet::Format, "sid");
    pick(&mut session, Facet::Author, "Bob");
    search(&mut session, "Ann");
    assert_eq!(picked(&session), ["sid", "*", "*"]);
    assert_eq!(letters(&session), "e");
    session.close_search();
    assert_eq!(picked(&session), ["sid", "Bob", "*"]);
    assert_eq!(letters(&session), "d");
}

#[test]
fn picks_outlast_a_source_without_them() {
    let shelves = [("One", TUNES[0]), ("Two", TUNES[3])];
    let mut session = with(
        shelves
            .map(|(name, tune)| Shelf::with_index(name, &[tune]))
            .into(),
    );
    pick(&mut session, Facet::Author, "Bob");
    session.tick(1, false);
    settle(&mut session);
    assert_eq!(
        (letters(&session), &*picked(&session)[1]),
        ("a".into(), "*")
    );
    session.tick(1, true);
    settle(&mut session);
    assert_eq!(
        (letters(&session), &*picked(&session)[1]),
        ("d".into(), "Bob")
    );
}

// Invariant: nothing is left out while the facets are out of sight, and it takes no work to
// have them back.
#[test]
fn hidden_facets_narrow_nothing() {
    let gate = Gate::default();
    let mut session = with(vec![Shelf::gated("Shelf", &TUNES, &gate)]);
    pick(&mut session, Facet::Author, "Bob");
    session.show_facets(false);
    assert!(session.facet(Facet::Author).is_none());
    assert!(session.names(Facet::Author, 0..9).is_empty());
    session.pick(Facet::Author, 0);
    assert!(!session.jump(Facet::Author, "a"));
    assert_eq!(letters(&session), "abcdef");
    let before = gate.lookups();
    session.show_facets(true);
    settle(&mut session);
    assert_eq!(gate.lookups(), before);
    assert_eq!(letters(&session), "bcd");
}

// Invariant: picking and drawing look up no more than the rows on screen.
#[test]
fn picks_need_no_lookups() {
    let gate = Gate::default();
    let mut session = with(vec![Shelf::gated("Shelf", &TUNES, &gate)]);
    let before = gate.lookups();
    pick(&mut session, Facet::Format, "sid");
    let _ = (session.view(), session.facet(Facet::Album));
    assert_eq!(session.names(Facet::Author, 1..3).len(), 2);
    assert_eq!(gate.lookups(), before);
}

#[test]
fn late_details_bring_their_names() {
    let gate = Gate::default();
    let mut session = session(
        list(&[]),
        vec![Shelf::gated("stuck", &TUNES, &gate)],
        sequencer::Start::Idle,
    );
    session.show_facets(true);
    while session.facet(Facet::Author).is_none_or(|it| it.len == 1) {
        session.update();
    }
    assert_eq!(names(&session, Facet::Author), ["*", ""]);
    gate.open();
    settle(&mut session);
    assert_eq!(names(&session, Facet::Author), ["*", "Ann", "Bob", "Cleo"]);
}

#[test]
fn folders_have_no_facets() {
    let mut session = with(vec![Shelf::with_index(
        "Shelf",
        &["folder/0 x by Ann.mod", TUNES[0], TUNES[1]],
    )]);
    assert_eq!(session.view().len, 3);
    pick(&mut session, Facet::Author, "Bob");
    assert_eq!(letters(&session), "b");
    session.pick(Facet::Author, 0);
    session.select(0);
    session.open_selected();
    settle(&mut session);
    assert_eq!(letters(&session), "x");
    assert!(session.facet(Facet::Author).is_none());
    session.go_back();
    assert_eq!(names(&session, Facet::Author), ["*", "Ann", "Bob"]);
}

// Invariant: the cursor stays on its tune, and is back on it if that was left out.
#[test]
fn cursor_stays_on_its_tune() {
    let mut session = browsing();
    session.select(3);
    pick(&mut session, Facet::Author, "Bob");
    assert_eq!(cursor(&session), 'd');
    pick(&mut session, Facet::Author, "Ann");
    assert_eq!(cursor(&session), 'a');
    sort(&mut session, Column::Title, true);
    assert_eq!(cursor(&session), 'e');
    session.pick(Facet::Author, 0);
    assert_eq!(cursor(&session), 'd');
}

#[test]
fn music_goes_on_within_the_picks() {
    let mut session = browsing();
    play(&mut session, 'b');
    pick(&mut session, Facet::Album, "Game");
    assert_eq!(playing_name(&session), TUNES[1]);
    assert_eq!(next(&mut session), 'e');
}

// Invariant: looking around leaves the music alone. What is on screen decides again as soon
// as it has the tune.
#[test]
fn music_goes_on_as_it_was_outside_the_picks() {
    let mut session = browsing();
    play(&mut session, 'a');
    pick(&mut session, Facet::Author, "Bob");
    assert_eq!(next(&mut session), 'b');
    pick(&mut session, Facet::Author, "Ann");
    session.update();
    pick(&mut session, Facet::Author, "Bob");
    pick(&mut session, Facet::Format, "sid");
    session.update();
    assert_eq!(next(&mut session), 'c');
}

// Invariant: that one choice of the items lacks the tune says nothing about another.
#[test]
fn music_follows_another_pick_that_has_the_tune() {
    let mut session = browsing();
    play(&mut session, 'b');
    pick(&mut session, Facet::Author, "Ann");
    session.update();
    pick(&mut session, Facet::Author, "Bob");
    session.update();
    sort(&mut session, Column::Title, true);
    assert_eq!(next(&mut session), 'd');
}

/// Plays `a` of Ann's `a` and `e`, and looks at Bob's, which lack it.
fn look_elsewhere(session: &mut Session) {
    pick(session, Facet::Author, "Ann");
    play(session, 'a');
    pick(session, Facet::Author, "Bob");
    session.update();
}

/// Updates until all is there, and sees only Bob's tunes all along.
fn stays_narrowed(session: &mut Session) {
    wait_until(|| {
        assert_eq!(letters(session), "bcd");
        session.update();
        !session.browser.is_busy()
    });
    assert_eq!(letters(session), "bcd");
    assert!(session.facet(Facet::Author).is_some());
}

const BY_TITLE: Option<Order> = Some(Order {
    by: Column::Title,
    is_reversed: false,
});

/// What a frontend may do in between, without an update.
fn sort_while_hidden(session: &mut Session) {
    session.show_facets(false);
    session.sort(BY_TITLE);
    session.show_facets(true);
}

macro_rules! elsewhere_tests {
    ($($name:ident: $act:expr;)*) => {$(
        // Invariant: a list that is still without its names decides nothing about the music.
        #[test]
        fn $name() {
            let two = Shelf::with_index("Two", &["0 z by Zoe.mod"]);
            let mut session = with(vec![Shelf::with_index("Shelf", &TUNES), two]);
            look_elsewhere(&mut session);
            let act: fn(&mut Session) = $act;
            act(&mut session);
            stays_narrowed(&mut session);
            assert_eq!(next(&mut session), 'e');
        }
    )*};
}

elsewhere_tests! {
    music_goes_on_after_the_same_tick: |it| it.tick(0, true);
    music_goes_on_after_another_tick: |it| it.tick(1, false);
    music_goes_on_after_a_refresh: Session::refresh;
    music_goes_on_after_sorting_while_hidden: sort_while_hidden;
}

macro_rules! late_names_tests {
    ($($name:ident: $query:expr, $act:expr;)*) => {$(
        // Invariant: the whole list never shows in place of what is picked, however short.
        #[test]
        fn $name() {
            let mut session = browsing();
            pick(&mut session, Facet::Author, "Bob");
            if let Some(query) = $query {
                search(&mut session, query);
            }
            session.show_facets(false);
            let act: fn(&mut Session) = $act;
            act(&mut session);
            session.show_facets(true);
            stays_narrowed(&mut session);
        }
    )*};
}

late_names_tests! {
    sorted_while_hidden: None::<&str>, |it| it.sort(BY_TITLE);
    searched_while_hidden: None::<&str>, |it| it.search("0");
    searched_again_while_hidden: Some("0"), |it| it.search("0 ");
    refreshed_while_hidden: Some("0"), Session::refresh;
}

// Invariant: the music moves the cursor only from the tune it was on.
#[test]
fn cursor_left_out_is_not_moved_by_the_music() {
    let mut session = browsing();
    play(&mut session, 'a');
    session.select(3);
    pick(&mut session, Facet::Author, "Ann");
    assert_eq!(next(&mut session), 'e');
    session.pick(Facet::Author, 0);
    assert_eq!(cursor(&session), 'd');
}

// Invariant: nothing to pick or play is no problem.
#[test]
fn empty_lists_have_only_all() {
    let mut session = with(vec![Shelf::with_index("Shelf", &[])]);
    for facet in Facet::ALL {
        session.pick(facet, 9);
        assert!(!session.jump(facet, ""));
        assert_eq!(names(&session, facet), ["*"]);
    }
    session.select(7);
    session.open_selected();
    assert_eq!(session.view().selected, None);
}

// Invariant: no pick is left behind, not even one that a search set aside.
#[test]
fn picking_all_forgets_what_was_set_aside() {
    let mut session = browsing();
    pick(&mut session, Facet::Author, "Bob");
    search(&mut session, "Ann");
    session.pick_all();
    session.close_search();
    assert_eq!(letters(&session), "abcdef");
    let view = session.view();
    assert_eq!((view.len, view.total), (6, 6));
}

// Invariant: the whole count is known whatever is left out.
#[test]
fn total_counts_what_is_left_out() {
    let mut session = browsing();
    pick(&mut session, Facet::Author, "Bob");
    let view = session.view();
    assert_eq!((view.len, view.total), (3, 6));
    session.pick_all();
    assert_eq!(letters(&session), "abcdef");
}

#[derive(Debug, Clone)]
enum Act {
    Pick(usize, usize),
    Sort(Option<usize>, bool),
    Tick(usize, bool),
    Search(&'static str),
    Close,
    Select(usize),
}

fn act() -> impl Strategy<Value = Act> {
    let words = prop::sample::select(vec!["Ann", "sid", "Game", "0"]);
    prop_oneof![
        4 => (0..3_usize, 0..5_usize).prop_map(|(facet, row)| Act::Pick(facet, row)),
        2 => (prop::option::of(0..3_usize), any::<bool>()).prop_map(|(by, down)| Act::Sort(by, down)),
        1 => (0..2_usize, any::<bool>()).prop_map(|(source, is_on)| Act::Tick(source, is_on)),
        1 => words.prop_map(Act::Search),
        1 => Just(Act::Close),
        1 => (0..6_usize).prop_map(Act::Select),
    ]
}

fn perform(session: &mut Session, act: Act) {
    const BY: [Column; 3] = [Column::Title, Column::Author, Column::Album];
    match act {
        Act::Pick(facet, row) => session.pick(Facet::ALL[facet], row),
        Act::Sort(by, is_reversed) => session.sort(by.map(|by| Order {
            by: BY[by],
            is_reversed,
        })),
        Act::Tick(source, is_on) => session.tick(source, is_on),
        Act::Search(words) => session.search(words),
        Act::Close => session.close_search(),
        Act::Select(row) => session.select(row),
    }
    settle(session);
    while session.take_notice().is_some() {
        session.dismiss_notice();
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    // Invariant: whatever came before, the list has the tunes with what is picked, in the
    // order that all of them have.
    #[test]
    fn list_is_all_but_what_the_picks_leave_out(acts in prop::collection::vec(act(), 1..12)) {
        let shelves = [("One", &TUNES[..3]), ("Two", &TUNES[3..])];
        let mut session = with(shelves.map(|(name, tunes)| Shelf::with_index(name, tunes)).into());
        for act in acts {
            perform(&mut session, act);
            let left = session.rows(0..ENOUGH);
            let picked = picked(&session);
            session.show_facets(false);
            let mut all = session.rows(0..ENOUGH);
            session.show_facets(true);
            all.retain(|row| {
                let names = [&row.format, &row.author, &row.album];
                names.iter().zip(&picked).all(|(name, it)| it == "*" || name.as_deref().unwrap_or_default() == it)
            });
            prop_assert!(!picked.iter().all(|it| it != "*") || !left.is_empty());
            prop_assert_eq!(left, all);
        }
    }
}
