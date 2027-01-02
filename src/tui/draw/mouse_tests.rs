// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Clicks on what is on screen, wherever that is.

use super::tests::{fit, named, press, screen, show, submit, tunes, with, with_columns};
use crate::tui::TuiConfig;
use crate::tui::app::{App, Focus, Visual};
use crate::tui::handle_events;
use crate::tui::input::handle_key;
use crate::tui::mouse::handle_mouse;
use crate::tui::screen::Target;
use crabsid_core::testing::{Collection, First, Gate, Shelf, session, wait_until};
use crabsid_core::{Column, Facet, Order, Playlist};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use proptest::prelude::*;
use std::time::{Duration, Instant};

const WINDOW: (u16, u16) = (80, 24);
const CLICK: MouseEventKind = MouseEventKind::Down(MouseButton::Left);

/// Where the `nth` of `text` starts.
fn find(app: &App, text: &str, nth: usize) -> (u16, u16) {
    let screen = screen(app, WINDOW.0, WINDOW.1);
    let places = screen.lines().enumerate().flat_map(|(y, line)| {
        line.match_indices(text).map(move |(at, _)| {
            let x = line[..at].chars().count();
            (u16::try_from(x).unwrap(), u16::try_from(y).unwrap())
        })
    });
    let places: Vec<_> = places.collect();
    *places
        .get(nth)
        .unwrap_or_else(|| panic!("no {text}:\n{screen}"))
}

const fn mouse(kind: MouseEventKind, (column, row): (u16, u16)) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn send(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16), now: Instant) {
    let event = MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    // As the app does, which never waits for anything in between.
    show(app, WINDOW.0, WINDOW.1);
    handle_mouse(app, event, now);
    wait_until(|| {
        app.update();
        app.session.loading().is_none()
    });
    fit(app, WINDOW.0, WINDOW.1);
}

fn click(app: &mut App, text: &str) {
    let place = find(app, text, 0);
    // Long after any other.
    app.clicked = None;
    send(app, CLICK, place, Instant::now());
}

/// Clicks twice at the same place, whatever is there by then.
fn click_twice(app: &mut App, text: &str, pause: Duration) {
    let (place, now) = (find(app, text, 0), Instant::now());
    app.clicked = None;
    send(app, CLICK, place, now);
    send(app, CLICK, place, now + pause);
}

const QUICK: Duration = Duration::from_millis(200);
const SLOW: Duration = Duration::from_millis(600);

fn browsing() -> App {
    with_columns(named(), WINDOW.0, WINDOW.1)
}

/// A list far longer than the window, with letters to tell the rows apart.
fn long() -> App {
    let names = (0..200).map(|i| &*format!("0 {i:03} by Author{:02}.mod", i % 40).leak());
    let names: Vec<&'static str> = names.collect();
    with_columns(vec![Shelf::with_index("Shelf", &names)], WINDOW.0, WINDOW.1)
}

fn selected(app: &App) -> Option<usize> {
    app.session.view().selected
}

#[test]
fn one_click_selects_a_tune_and_plays_nothing() {
    let mut app = browsing();
    press(&mut app, &[KeyCode::Tab]);
    click(&mut app, "0 c");
    assert_eq!((app.focus, selected(&app)), (Focus::List, Some(2)));
    assert_eq!(app.session.source(), None);
}

macro_rules! double_click_tests {
    ($($name:ident: $pause:expr => $source:expr;)*) => {$(
        #[test]
        fn $name() {
            let mut app = browsing();
            click_twice(&mut app, "0 c", $pause);
            assert_eq!(app.session.source().is_some(), $source);
        }
    )*};
}

double_click_tests! {
    two_quick_clicks_play: QUICK => true;
    two_slow_clicks_only_select: SLOW => false;
}

// Invariant: two clicks are one double-click only on the same thing.
#[test]
fn clicks_on_two_rows_do_not_play() {
    let mut app = browsing();
    let now = Instant::now();
    for text in ["0 c", "0 b"] {
        let place = find(&app, text, 0);
        send(&mut app, CLICK, place, now);
    }
    assert_eq!((app.session.source(), selected(&app)), (None, Some(1)));
}

// Invariant: a third click is the first of another pair.
#[test]
fn double_clicks_do_not_overlap() {
    let mut app = browsing();
    let (place, now) = (find(&app, "Bob", 0), Instant::now());
    send(&mut app, CLICK, place, now);
    send(&mut app, CLICK, place, now);
    assert_eq!(app.focus, Focus::List);
    send(&mut app, CLICK, place, now);
    assert_eq!(app.focus, Focus::Names(Facet::Author));
}

// Invariant: the row that was clicked stays under the pointer.
#[test]
fn clicked_rows_stay_where_they_are() {
    let mut app = long();
    press(&mut app, &[KeyCode::PageDown; 5]);
    fit(&mut app, WINDOW.0, WINDOW.1);
    let before = screen(&app, WINDOW.0, WINDOW.1);
    let rows: Vec<_> = (before.lines().skip(14).take(8))
        .map(str::to_string)
        .collect();
    for row in rows {
        let title = row
            .split_whitespace()
            .find(|it| it.len() == 3 && it.parse::<u16>().is_ok());
        let title = format!("0 {} by", title.unwrap());
        let place = find(&app, &title, 0);
        click(&mut app, &title);
        assert_eq!(find(&app, &title, 0), place);
        let row = selected(&app).unwrap();
        assert!(app.session.rows(row..row + 1)[0].title.starts_with(&title));
    }
}

// Invariant: the wheel only looks around, and the next key is where the user was.
#[test]
fn wheel_changes_nothing_but_the_view() {
    let mut app = long();
    for (text, expected) in [("0 000", "0 003"), ("Author00", "Author03")] {
        let place = find(&app, text, 0);
        let before = (app.focus, selected(&app), app.filters().len());
        send(&mut app, MouseEventKind::ScrollDown, place, Instant::now());
        assert_eq!(find(&app, expected, 0), place);
        assert_eq!((app.focus, selected(&app), app.filters().len()), before);
        send(&mut app, MouseEventKind::ScrollUp, place, Instant::now());
        assert_eq!(find(&app, text, 0), place);
        send(&mut app, MouseEventKind::ScrollDown, place, Instant::now());
        press(&mut app, &[KeyCode::Down, KeyCode::Up]);
        fit(&mut app, WINDOW.0, WINDOW.1);
        assert_eq!(find(&app, text, 0), place);
    }
}

// Invariant: many steps before the next frame count, each of them.
#[test]
fn steps_of_the_wheel_add_up() {
    let mut app = long();
    let (column, row) = find(&app, "0 000", 0);
    let event = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    show(&mut app, WINDOW.0, WINDOW.1);
    for _ in 0..4 {
        assert!(!handle_mouse(&mut app, event, Instant::now()));
    }
    fit(&mut app, WINDOW.0, WINDOW.1);
    assert_eq!(find(&app, "0 012", 0), (column, row));
}

#[test]
fn names_are_picked_and_all_is_back() {
    let mut app = browsing();
    click(&mut app, "Bob");
    assert_eq!(tunes(&app), "bc");
    assert_eq!(app.focus, Focus::Names(Facet::Author));
    click(&mut app, "Author (");
    assert_eq!((tunes(&app).as_str(), app.filters().len()), ("abcd", 0));
    click_twice(&mut app, "Ann", QUICK);
    assert_eq!((tunes(&app).as_str(), app.focus), ("a", Focus::List));
}

#[test]
fn headings_sort_both_ways_and_not_at_all() {
    let mut app = browsing();
    for is_reversed in [Some(false), Some(true), None, Some(false)] {
        // That of the list, after that of the column.
        let place = find(&app, "Author", 1);
        send(&mut app, CLICK, place, Instant::now());
        let by = Column::Author;
        let order = is_reversed.map(|is_reversed| Order { by, is_reversed });
        assert_eq!(app.session.view().order, order);
    }
    click(&mut app, "Title");
    let order = app.session.view().order.unwrap();
    assert_eq!((order.by, order.is_reversed), (Column::Title, false));
}

fn two() -> Vec<Box<dyn Collection>> {
    vec![
        Shelf::with_index("One", &["0 a by Ann.mod"]),
        Shelf::with_index("Two", &["0 b by Bob.mod"]),
    ]
}

fn ticked(app: &App) -> Vec<bool> {
    let sources = app.session.sources().into_iter();
    sources.map(|it| it.is_ticked).collect()
}

#[test]
fn boxes_tick_and_names_of_sources_do_not() {
    let mut app = with_columns(two(), WINDOW.0, WINDOW.1);
    click(&mut app, "[x] Two");
    // At its first bracket.
    assert_eq!((ticked(&app), app.focus), (vec![true, false], Focus::List));
    click(&mut app, "[ ] Two");
    assert_eq!(ticked(&app), [true, true]);
    click(&mut app, "Two");
    assert_eq!((ticked(&app), app.focus), (vec![true, true], Focus::Side));
    assert_eq!(app.source(), Some(1));
    click_twice(&mut app, "Two", QUICK);
    assert_eq!((ticked(&app), app.focus), (vec![false, true], Focus::List));
}

#[test]
fn playlist_is_a_click_away() {
    let mut app = browsing();
    click(&mut app, "Playlist (");
    assert!(app.is_playlist());
    // After that in the search field.
    let place = find(&app, "Shelf", 1);
    send(&mut app, CLICK, place, Instant::now());
    assert!(!app.is_playlist());
}

// Invariant: another list starts at its own selection.
#[test]
fn views_are_not_held_in_other_lists() {
    let mut app = long();
    let place = find(&app, "0 000", 0);
    for _ in 0..9 {
        send(&mut app, MouseEventKind::ScrollDown, place, Instant::now());
    }
    click(&mut app, "Author01");
    find(&app, "0 001", 0);
}

// Invariant: a popup gets no click that was meant for what is below it, or the other way
// around.
#[test]
fn popups_keep_clicks_from_the_rest() {
    let mut app = browsing();
    let place = find(&app, "0 c", 0);
    press(&mut app, &[KeyCode::Char('q')]);
    send(&mut app, CLICK, place, Instant::now());
    press(&mut app, &[KeyCode::Char('n')]);
    assert_eq!(selected(&app), Some(0));
}

#[test]
fn other_buttons_do_nothing() {
    let mut app = browsing();
    let place = find(&app, "0 c", 0);
    for kind in [
        MouseEventKind::Down(MouseButton::Right),
        MouseEventKind::Up(MouseButton::Left),
        MouseEventKind::Drag(MouseButton::Left),
        MouseEventKind::Moved,
    ] {
        send(&mut app, kind, place, Instant::now());
    }
    assert_eq!(selected(&app), Some(0));
}

#[derive(Debug, Clone)]
enum Act {
    Mouse(MouseEventKind, u16, u16),
    Key(KeyCode),
    Resize(u16, u16),
}

fn act() -> impl Strategy<Value = Act> {
    let kinds = vec![CLICK, MouseEventKind::ScrollDown, MouseEventKind::ScrollUp];
    let letters = ['b', 'o', 'O', 'x', '*'].map(KeyCode::Char);
    let keys = [&letters[..], &[KeyCode::Tab, KeyCode::Down]].concat();
    let (kinds, keys) = (prop::sample::select(kinds), prop::sample::select(keys));
    prop_oneof![
        6 => (kinds, 0..130_u16, 0..40_u16).prop_map(|(kind, x, y)| Act::Mouse(kind, x, y)),
        2 => keys.prop_map(Act::Key),
        1 => (0..130_u16, 0..40_u16).prop_map(|(x, y)| Act::Resize(x, y)),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    // Invariant: a click on a row selects that row, and nothing leads to a crash.
    #[test]
    fn clicks_mean_what_is_there(acts in prop::collection::vec(act(), 1..25)) {
        let mut app = long();
        let (mut width, mut height) = WINDOW;
        for act in acts {
            match act {
                Act::Key(key) => press(&mut app, &[key]),
                Act::Resize(x, y) => (width, height) = (x, y),
                Act::Mouse(kind, column, row) => {
                    app.clicked = None;
                    let has_popup = !matches!(app.popup, crate::tui::app::Popup::None);
                    let target = app.screen.at((column, row).into());
                    let event = MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE };
                    handle_mouse(&mut app, event, Instant::now());
                    if let Some(Target::Row(panel, row)) = target
                        && kind == CLICK
                        && !has_popup
                    {
                        prop_assert!(app.is_on(panel, row), "{panel:?} {row}");
                    }
                }
            }
            app.update();
            show(&mut app, width, height);
        }
    }
}

// Nothing to click is no problem either.
#[test]
fn clicks_before_the_first_frame_do_nothing() {
    let mut app = with(Playlist::default(), named());
    submit(&mut app, "");
    let mut app = with(Playlist::default(), vec![]);
    let event = MouseEvent {
        kind: CLICK,
        column: 3,
        row: 3,
        modifiers: KeyModifiers::NONE,
    };
    assert!(!handle_mouse(&mut app, event, Instant::now()));
}

/// What the loop takes before the next frame, and how many events are left.
fn taken(app: &mut App, events: Vec<Event>) -> usize {
    let mut events = events.into_iter();
    show(app, WINDOW.0, WINDOW.1);
    assert!(handle_events(app, || Ok(events.next())).unwrap().is_none());
    events.len()
}

// Invariant: what a mouse sends does not pile up, but nothing acts on an old screen.
#[test]
fn events_wait_only_for_what_changes_the_screen() {
    let mut app = long();
    let (column, row) = find(&app, "0 000", 0);
    let mouse = |kind| {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let moves = vec![mouse(MouseEventKind::Moved); 50];
    assert_eq!(taken(&mut app, moves), 0);
    let wheel = vec![mouse(MouseEventKind::ScrollDown); 5];
    assert_eq!(taken(&mut app, wheel), 0);
    fit(&mut app, WINDOW.0, WINDOW.1);
    assert_eq!(find(&app, "0 015", 0), (column, row));
    let key = Event::Key(KeyCode::Down.into());
    assert_eq!(taken(&mut app, vec![key.clone(), key.clone()]), 1);
    assert_eq!(taken(&mut app, vec![mouse(CLICK), key.clone()]), 1);
    assert_eq!(taken(&mut app, vec![Event::Resize(80, 24), key]), 1);
}

#[test]
fn mouse_can_be_given_back() {
    let mut app = browsing();
    for is_on in [false, true] {
        press(&mut app, &[KeyCode::Char('m')]);
        assert_eq!(app.mouse, is_on);
    }
}

// Invariant: the selection stays in view while the list grows above it.
#[test]
fn clicked_rows_stay_as_lists_load() {
    let gate = Gate::default();
    let late = (0..100).map(|i| &*format!("0 late{i:03} by Aaa.mod").leak());
    let late: Vec<&'static str> = late.collect();
    let shelves = vec![
        Shelf::gated("stuck", &late, &gate),
        Shelf::with_index(
            "Fast",
            &["0 x by Bob.mod", "0 y by Cleo.mod", "0 z by Dan.mod"],
        ),
    ];
    // Not waiting for both, as the other tests do.
    let mut app = App::new(TuiConfig {
        session: session(Playlist::default(), shelves, First::Idle),
        color_scheme: 0,
        visual: Visual::Vu,
        columns: false,
        mouse: true,
    });
    wait_until(|| {
        app.update();
        app.session.view().len >= 3 && !app.session.sources()[1].is_loading
    });
    app.sort_by(Column::Author);
    wait_until(|| {
        app.update();
        app.session.view().order.is_some() && screen(&app, WINDOW.0, WINDOW.1).contains("0 y")
    });
    show(&mut app, WINDOW.0, WINDOW.1);
    let place = find(&app, "0 y", 0);
    let event = Event::Mouse(mouse(CLICK, place));
    taken(&mut app, vec![event]);
    gate.open();
    wait_until(|| {
        app.update();
        app.session.view().len >= 100 && selected(&app) >= Some(100)
    });
    assert_eq!(find(&app, "0 y", 0), place);
}

// Invariant: the list follows the music after a click, as it does after a key.
#[test]
fn lists_follow_the_music_after_a_click() {
    let names = (0..40).map(|i| &*format!("0 t{i:03} by Me.mod").leak());
    let names: Vec<&'static str> = names.collect();
    let mut playlist = Playlist::default();
    for name in &names {
        playlist.add(&format!("Shelf://{name}"), None);
    }
    let mut app = with(playlist, vec![Shelf::with_index("Shelf", &names)]);
    show(&mut app, WINDOW.0, WINDOW.1);
    let (_, line) = find(&app, "0 t010", 0);
    click_twice(&mut app, "0 t010", QUICK);
    for i in 11..30 {
        let name = format!("0 t{i:03}");
        app.session.skip_ahead(Duration::from_secs(8));
        wait_until(|| {
            app.update();
            // Only then is there anything to skip.
            app.session.source().is_some_and(|it| it.contains(&name))
        });
        assert_eq!(app.session.selected_entry(), Some(i));
        let screen = screen(&app, WINDOW.0, WINDOW.1);
        let row = screen.lines().nth(line.into()).unwrap();
        assert!(row.contains(&name), "{screen}");
    }
}

// Invariant: a box stays under the pointer, or a second click would tick another.
#[test]
fn boxes_stay_where_they_are() {
    const SMALL: (u16, u16) = (80, 12);
    let shelves = ["S1", "S2", "S3", "S4", "S5"].map(|it| Shelf::with_index(it, &["0 a"]));
    let mut app = with(Playlist::default(), shelves.into());
    press(&mut app, &[KeyCode::Tab]);
    press(&mut app, &[KeyCode::Up; 9]);
    let now = Instant::now();
    for (kind, line) in [(MouseEventKind::ScrollDown, 9), (CLICK, 8), (CLICK, 8)] {
        show(&mut app, SMALL.0, SMALL.1);
        handle_mouse(&mut app, mouse(kind, (3, line)), now);
        app.update();
    }
    assert_eq!(ticked(&app), [true; 5]);
    show(&mut app, SMALL.0, SMALL.1);
    handle_mouse(&mut app, mouse(CLICK, (3, 8)), now);
    assert!(ticked(&app)[0] && ticked(&app).contains(&false));
}

// Invariant: two clicks on what has changed in between are not a double-click.
#[test]
fn clicks_on_old_and_new_results_do_not_play() {
    let shelf = Shelf::with_index("Shelf", &["0 cat", "0 dog"]);
    let mut app = with(Playlist::default(), vec![shelf]);
    submit(&mut app, "cat");
    show(&mut app, WINDOW.0, WINDOW.1);
    let (place, now) = (find(&app, "0 cat", 0), Instant::now());
    // Clicked before the results are there, which is why nothing waits here.
    let (slash, back) = (KeyCode::Char('/'), KeyCode::Backspace);
    for key in [slash, back, back, back] {
        handle_key(&mut app, key);
    }
    for key in ['d', 'o', 'g'] {
        handle_key(&mut app, KeyCode::Char(key));
    }
    handle_key(&mut app, KeyCode::Enter);
    send(&mut app, CLICK, place, now);
    assert_eq!(find(&app, "0 dog", 0), place);
    send(&mut app, CLICK, place, now);
    assert_eq!(app.session.source(), None);
}

// Invariant: typing starts anew in a column that was clicked, wherever that was.
#[test]
fn clicks_beside_the_names_go_to_their_column() {
    let mut app = browsing();
    let (column, row) = find(&app, "Game", 0);
    send(&mut app, CLICK, (column, row + 1), Instant::now());
    assert_eq!(app.focus, Focus::Names(Facet::Album));
    press(
        &mut app,
        &[KeyCode::Tab, KeyCode::BackTab, KeyCode::BackTab],
    );
    assert_ne!(app.focus, Focus::List);
}

// Invariant: a click is on what is drawn, also in the first frame without the columns.
#[test]
fn clicks_hit_after_the_columns_are_gone() {
    const SMALL: (u16, u16) = (80, 12);
    let mut app = browsing();
    click(&mut app, "Bob");
    assert_eq!(tunes(&app), "bc");
    let drawn = show(&mut app, SMALL.0, SMALL.1);
    let mut hits = 0;
    for (y, line) in (0..).zip(drawn.lines()) {
        if let Some(Target::Row(Focus::List, row)) = app.screen.at((40, y).into()) {
            let title = &app.session.rows(row..row + 1)[0].title;
            assert!(line.contains(title), "{row} is not {title}:\n{drawn}");
            hits += 1;
        }
    }
    assert!(hits > 1, "{drawn}");
}

// Invariant: what was clicked before the terminal got its mouse back is not for us.
#[test]
fn late_clicks_do_nothing_without_the_mouse() {
    let mut app = browsing();
    let place = find(&app, "0 c", 0);
    press(&mut app, &[KeyCode::Char('m')]);
    for kind in [CLICK, MouseEventKind::ScrollDown] {
        let event = Event::Mouse(mouse(kind, place));
        assert_eq!(taken(&mut app, vec![event.clone(), event]), 0);
    }
    assert_eq!(selected(&app), Some(0));
}

// Invariant: each panel is scrolled for itself.
#[test]
fn panels_scroll_apart() {
    let mut app = long();
    let (list, names) = (find(&app, "0 000", 0), find(&app, "Author00", 0));
    let now = Instant::now();
    send(&mut app, MouseEventKind::ScrollDown, list, now);
    send(&mut app, MouseEventKind::ScrollDown, names, now);
    send(&mut app, MouseEventKind::ScrollDown, names, now);
    assert_eq!(find(&app, "0 003", 0), list);
    assert_eq!(find(&app, "Author06", 0), names);
}

// Invariant: results start at the top, even if the list before them was scrolled.
#[test]
fn results_are_not_scrolled() {
    let mut app = long();
    let place = find(&app, "0 000", 0);
    // Nothing waits here, or the results would be there before the wheel turns.
    for key in ['/', 'b', 'y'].map(KeyCode::Char) {
        handle_key(&mut app, key);
    }
    handle_key(&mut app, KeyCode::Enter);
    send(&mut app, MouseEventKind::ScrollDown, place, Instant::now());
    assert_eq!(app.session.view().query.as_deref(), Some("by"));
    assert_eq!(app.screen.view(Focus::List).unwrap().first, 0);
}

// Invariant: the music may have moved the selection between two clicks.
#[test]
fn double_clicks_play_only_what_was_clicked() {
    const TITLES: [&str; 3] = ["0 one", "0 two", "0 three"];
    let mut playlist = Playlist::default();
    for name in TITLES {
        playlist.add(&format!("Shelf://{name}"), None);
    }
    let mut app = with(playlist, vec![Shelf::with_index("Shelf", &TITLES)]);
    show(&mut app, WINDOW.0, WINDOW.1);
    let (place, now) = (find(&app, TITLES[1], 0), Instant::now());
    send(&mut app, CLICK, place, now);
    // As when the playlist starts over; the list has nowhere to move along with it.
    app.session.select_entry(0);
    send(&mut app, CLICK, place, now);
    assert_eq!(
        (app.session.source(), app.session.selected_entry()),
        (None, Some(1))
    );
}

// Invariant: sources are where they are drawn, in windows of any height and wherever the
// user is among them.
#[test]
fn sources_are_hit_where_they_are_drawn() {
    let names = ["S1", "S2", "S3", "S4", "S5"];
    let shelves = names.map(|it| Shelf::with_index(it, &["0 a"]));
    let mut app = with(Playlist::default(), shelves.into());
    press(&mut app, &[KeyCode::Tab]);
    press(&mut app, &[KeyCode::Up; 9]);
    for height in [12, 13, 24] {
        for key in [KeyCode::Down, KeyCode::Up] {
            for _ in 0..=names.len() {
                let drawn = show(&mut app, 80, height);
                for (y, line) in (0..).zip(drawn.lines()) {
                    check_source(&app, &names, y, line);
                }
                press(&mut app, &[key]);
            }
        }
    }
}

fn check_source(app: &App, names: &[&str], y: u16, line: &str) {
    const BOX: u16 = 2;
    const NAME: u16 = 6;
    let side = |x: u16| app.screen.at((x, y).into());
    let source = names
        .iter()
        .position(|it| line.contains(&format!("] {it} ")));
    if let Some(source) = source {
        assert_eq!(side(BOX), Some(Target::Tick(source)), "{line}");
        assert_eq!(side(NAME), Some(Target::Row(Focus::Side, source)), "{line}");
    } else if line.contains("Playlist (") {
        assert_eq!(side(NAME), Some(Target::Row(Focus::Side, names.len())));
    } else {
        assert!(
            matches!(side(NAME), None | Some(Target::Panel(Focus::Side))),
            "{line}"
        );
    }
}

// Invariant: a source that was clicked stays under the pointer.
#[test]
fn clicked_sources_stay_where_they_are() {
    let shelves = ["S1", "S2", "S3", "S4", "S5"].map(|it| Shelf::with_index(it, &["0 a"]));
    let mut app = with(Playlist::default(), shelves.into());
    press(&mut app, &[KeyCode::Tab]);
    press(&mut app, &[KeyCode::Up; 9]);
    show(&mut app, 80, 12);
    let event = mouse(MouseEventKind::ScrollDown, (3, 9));
    handle_mouse(&mut app, event, Instant::now());
    let before = show(&mut app, 80, 12);
    let line = |text: &str| text.lines().position(|it| it.contains("] S4"));
    let y = u16::try_from(line(&before).unwrap()).unwrap();
    handle_mouse(&mut app, mouse(CLICK, (6, y)), Instant::now());
    let after = show(&mut app, 80, 12);
    assert_eq!((line(&after), app.source()), (line(&before), Some(3)));
}

// Invariant: headings are hit where they are drawn, whatever columns there is room for.
#[test]
fn headings_are_hit_where_they_are_drawn() {
    let headings = [
        ("Album", Column::Album),
        ("Author", Column::Author),
        ("Title", Column::Title),
        ("Format", Column::Format),
        ("Time", Column::Length),
        ("Source", Column::Source),
    ];
    let mut app = with(Playlist::default(), two());
    for width in 30..160 {
        let drawn = show(&mut app, width, 24);
        let Some((y, line)) = (0..)
            .zip(drawn.lines())
            .find(|(_, it)| it.contains("Title"))
        else {
            continue;
        };
        for (text, column) in headings {
            if let Some(at) = line.find(text) {
                let x = u16::try_from(line[..at].chars().count()).unwrap();
                let hit = app.screen.at((x, y).into());
                assert_eq!(hit, Some(Target::Sort(column)), "{width}: {line}");
            }
        }
    }
}

// Invariant: letting a key go is not another press, where terminals tell.
#[test]
fn keys_count_when_pressed() {
    let mut app = browsing();
    let key = KeyEvent::new_with_kind(KeyCode::Down, KeyModifiers::NONE, KeyEventKind::Release);
    assert_eq!(taken(&mut app, vec![Event::Key(key)]), 0);
    assert_eq!(selected(&app), Some(0));
}
