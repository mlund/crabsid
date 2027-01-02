// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Whole screens, as users see them.

use super::*;
use crate::tui::TuiConfig;
use crate::tui::app::{Popup, Visual};
use crate::tui::input::handle_key;
use crabsid_core::testing::{Collection, First, Gate, Shelf, session, wait_until};
use crabsid_core::{Facet, Playlist, Voice, VoiceGroup, Voices};
use crossterm::event::KeyCode;
use ratatui::{Terminal, backend::TestBackend};
use std::time::Instant;

const TUNES: [&str; 3] = ["0 one by Zed", "0 two by Ann", "4 three"];

/// An app with a shelf for each of `names`, all with the same [`TUNES`], which the
/// playlist has too.
fn app(names: &[&'static str]) -> App {
    let shelves = names.iter().map(|name| Shelf::with_index(name, &TUNES));
    let mut playlist = Playlist::default();
    for tune in TUNES {
        playlist.add(&format!("{}://{tune}", names[0]), None);
    }
    let mut app = App::new(TuiConfig {
        session: session(playlist, shelves.collect(), First::Idle),
        color_scheme: 0,
        visual: Visual::Vu,
        columns: false,
        mouse: true,
    });
    wait_until(|| {
        app.update();
        !app.session.sources().iter().any(|it| it.is_loading)
    });
    app
}

pub fn press(app: &mut App, keys: &[KeyCode]) {
    for key in keys {
        assert!(handle_key(app, *key).is_none());
        wait_until(|| {
            app.update();
            app.session.loading().is_none()
        });
    }
}

const SID: VoiceGroup = VoiceGroup {
    name: "SID",
    size: 3,
};
const PAULA: VoiceGroup = VoiceGroup {
    name: "Paula",
    size: 4,
};

/// As loud as their numbers, and with a wave each.
fn give_voices(app: &mut App, count: u8, group: VoiceGroup) {
    let voice = |i: u8| Voice {
        level: f32::from(i + 1) / f32::from(count),
        scope: vec![1.0, 0.0],
    };
    let voices = Voices {
        voices: (0..count).map(voice).collect(),
        group,
        ..Voices::default()
    };
    for _ in 0..50 {
        app.vu_meter.update(&voices);
        app.voice_scopes.update(&voices);
    }
}

/// From the playlist, where the app starts, to the first source.
fn to_sources(app: &mut App) {
    press(app, &[KeyCode::Tab]);
    press(app, &[KeyCode::Up; 20]);
}

pub fn screen(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| _ = draw(frame, app)).unwrap();
    text(&terminal)
}

fn text(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let Rect { width, height, .. } = buffer.area;
    let row = |y| (0..width).map(move |x| buffer[(x, y)].symbol()).collect();
    let rows: Vec<String> = (0..height).map(row).collect();
    rows.join("\n")
}

/// Plays the last entry of the playlist, where the app starts.
fn play_last(app: &mut App) {
    press(app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
}

fn type_in(app: &mut App, query: &str) {
    press(app, &[KeyCode::Char('/')]);
    press(app, &query.chars().map(KeyCode::Char).collect::<Vec<_>>());
}

fn search(app: &mut App, query: &str) {
    type_in(app, query);
    press(app, &[KeyCode::Enter]);
}

const PATIENCE: Duration = Duration::from_secs(5);

fn trimmed(app: &App, width: u16, height: u16) -> String {
    let screen = screen(app, width, height);
    let lines: Vec<_> = screen.lines().map(str::trim_end).collect();
    lines.join("\n")
}

macro_rules! screen_tests {
    ($($name:ident: $width:expr, $height:expr, $steps:expr => $screen:expr;)*) => {$(
        #[test]
        fn $name() {
            let mut app = app(&["HVSC", "Modland"]);
            let steps: fn(&mut App) = $steps;
            steps(&mut app);
            let expected = $screen.trim_matches('\n');
            // Sorting goes on behind the scenes.
            let started = Instant::now();
            while trimmed(&app, $width, $height) != expected && started.elapsed() < PATIENCE {
                app.update();
                // The clock must not tell how slow the computer is.
                if !app.session.is_paused() && app.session.source().is_some() {
                    app.session.play_song(1);
                }
            }
            let screen = trimmed(&app, $width, $height);
            assert!(screen == expected, "\n{screen}");
        }
    )*};
}

screen_tests! {
    before_the_first_tune: 80, 24, |_| {} => r"
 (\/)  ╔═╗ ╦═╗ ╔═╗ ╔╗  ╔═╗ ╦ ╔╦╗                │ / Search all sources
( °°)  ║   ╠╦╝ ╠═╣ ╠╩╗ ╚═╗ ║  ║║                ├───────────────────────────────
 /||\  ╚═╝ ╩╚═ ╩ ╩ ╚═╝ ╚═╝ ╩ ═╩╝                │
                      By Wombat                 │
                                                │
                                                │
                                                │
                                                │        1      2      3
─────────────────┲━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┷━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 SOURCES         ┃  Album        Author       Title                         Time
 [x] HVSC        ┃>              Zed          0 one by Zed*                 0:07
 [x] Modland     ┃               Ann          0 two by Ann*                 0:07
                 ┃               –            4 three*                      0:07
 Playlist (3)    ┃
                 ┃
                 ┃
                 ┃
                 ┃
                 ┃
                 ┃
                 ┃
                 ┃
─────────────────┺━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 ? Help  Tab Switch  / Search  o Sort  a Add  b Columns  q Quit  v Visual
";
    results_of_two_sources: 80, 20, |it| {
        play_last(it);
        search(it, "0");
        give_voices(it, 9, SID);
        press(it, &[KeyCode::Char('o'), KeyCode::Char('o')]);
    } => r"
 ▶ 52                                           │ / 0                   4 found
                                                ├───────────────────────────────
   9 voices                                     │                       ▂▂ ▅▅ ▇▇
   HVSC                                         │            ▂▂ ▅▅ ▇▇   ██ ██ ██
   Song  [-] ◀  1 / 2  ▶ [+]                    │ ▂▂ ▅▅ ▇▇   ██ ██ ██   ██ ██ ██
   0:00 ────────────────────────────────── 0:07 │  SID 1      SID 2      SID 3
─────────────────┲━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┷━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 SOURCES         ┃  Album        Author ▲     Title                         Time
 [x] HVSC        ┃               Ann          0 two by Ann*                 0:07
 [x] Modland     ┃               Ann          0 two by Ann*                 0:07
                 ┃>              Zed          0 one by Zed*                 0:07
 Playlist (3)    ┃               Zed          0 one by Zed*                 0:07
                 ┃
                 ┃
                 ┃
                 ┃
                 ┃
                 ┃
─────────────────┺━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 Esc Clear search  ? Help  Tab Switch  / Search  o Sort  a Add  b Columns
";
    scopes_of_three_sids: 80, 20, |it| {
        play_last(it);
        give_voices(it, 9, SID);
        it.visual = Visual::Scopes;
    } => r"
 ▶ 52                                           │ / Search all sources
                                                ├───────────────────────────────
   9 voices                                     │ 1 ⠉⠉⠉⡇    2 ⠉⠉⠉⡇    3 ⠉⠉⠉⡇
   HVSC                                         │      ⢸⣀⣀⣀      ⢸⣀⣀⣀      ⢸⣀⣀⣀
   Song  [-] ◀  1 / 2  ▶ [+]                    │ 4 ⠉⠉⠉⡇    5 ⠉⠉⠉⡇    6 ⠉⠉⠉⡇
   0:00 ────────────────────────────────── 0:07 │      ⢸⣀⣀⣀      ⢸⣀⣀⣀      ⢸⣀⣀⣀
                                                │ 7 ⠉⠉⠉⡇    8 ⠉⠉⠉⡇    9 ⠉⠉⠉⡇
                                                │      ⢸⣀⣀⣀      ⢸⣀⣀⣀      ⢸⣀⣀⣀
─────────────────┲━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┷━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 SOURCES         ┃  Album        Author       Title                         Time
 [x] HVSC        ┃               Zed          0 one by Zed*                 0:07
 [x] Modland     ┃               Ann          0 two by Ann*                 0:07
                 ┃▶              –            4 three*                      0:07
 Playlist (3)    ┃
                 ┃
                 ┃
                 ┃
                 ┃
─────────────────┺━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 ? Help  Tab Switch  / Search  o Sort  a Add  b Columns  q Quit  v Visual
";
    channels_of_an_amiga: 80, 16, |it| {
        play_last(it);
        give_voices(it, 4, PAULA);
        it.visual = Visual::Scopes;
    } => r"
 ▶ 52                                           │ / Search all sources
                                                ├ Paula channels ───────────────
   4 voices                                     │ 1 ⠉⠉⠉⠉⠉⢹       2 ⠉⠉⠉⠉⠉⢹
   HVSC                                         │         ⣇⣀⣀⣀⣀⣀         ⣇⣀⣀⣀⣀⣀
   Song  [-] ◀  1 / 2  ▶ [+]                    │ 3 ⠉⠉⠉⠉⠉⢹       4 ⠉⠉⠉⠉⠉⢹
   0:00 ────────────────────────────────── 0:07 │         ⣇⣀⣀⣀⣀⣀         ⣇⣀⣀⣀⣀⣀
─────────────────┲━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┷━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 SOURCES         ┃  Album        Author       Title                         Time
 [x] HVSC        ┃               Zed          0 one by Zed*                 0:07
 [x] Modland     ┃               Ann          0 two by Ann*                 0:07
                 ┃▶              –            4 three*                      0:07
 Playlist (3)    ┃
                 ┃
                 ┃
─────────────────┺━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 ? Help  Tab Switch  / Search  o Sort  a Add  b Columns  q Quit  v Visual
";
    one_source_without_a_visual: 76, 16, |it| {
        play_last(it);
        to_sources(it);
        press(it, &[KeyCode::Char('v'), KeyCode::Enter]);
        press(it, &[KeyCode::Char('o'); 3]);
        press(it, &[KeyCode::Char('O'), KeyCode::Char(' ')]);
    } => r"
 ‖ 52                                         │ / Search HVSC
                                              └─────────────────────────────
   3 voices
   HVSC
   Song  [-] ◀  1 / 2  ▶ [+]
   0:00 ─────────────────────────────────────────────────────── 0:07 paused
─────────────────┲━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 SOURCES         ┃  Album        Author       Title ▼                   Time
 [x] HVSC        ┃▶              –            4 three*                  0:07
 [ ] Modland     ┃               Ann          0 two by Ann*             0:07
                 ┃               Zed          0 one by Zed*             0:07
 Playlist (3)    ┃
                 ┃
                 ┃
─────────────────┺━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 ? Help  Tab Switch  / Search  o Sort  a Add  b Columns  q Quit  v Visual
";
    nothing_ticked: 80, 14, |it| {
        to_sources(it);
        press(it, &[KeyCode::Char('x'), KeyCode::Down, KeyCode::Char('x')]);
    } => r"
 (\/)  ╔═╗ ╦═╗ ╔═╗ ╔╗  ╔═╗ ╦ ╔╦╗                │ / Tick a source to search
( °°)  ║   ╠╦╝ ╠═╣ ╠╩╗ ╚═╗ ║  ║║                ├───────────────────────────────
 /||\  ╚═╝ ╩╚═ ╩ ╩ ╚═╝ ╚═╝ ╩ ═╩╝                │
                      By Wombat                 │
                                                │
                                                │        1      2      3
━━━━━━━━━━━━━━━━━┱──────────────────────────────┴───────────────────────────────
 SOURCES         ┃
 [ ] HVSC        ┃  Tick a source to browse
>[ ] Modland     ┃
                 ┃
 Playlist (3)    ┃
━━━━━━━━━━━━━━━━━┹──────────────────────────────────────────────────────────────
 ? Help  Tab Switch  x Tick  Enter Show only this  / Search  q Quit
";
    typing_in_a_narrow_window: 50, 14, |it| {
        search(it, "0");
        press(it, &[KeyCode::Char('o'); 3]);
        type_in(it, "a rather long search");
    } => r"
                              │…ather long search_
                              └───────────────────




─────────────────┲━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 SOURCES         ┃  Title ▲                   Time
 [x] HVSC        ┃> 0 one by Zed*             0:07
 [x] Modland     ┃  0 one by Zed*             0:07
                 ┃  0 two by Ann*             0:07
 Playlist (3)    ┃  0 two by Ann*             0:07
─────────────────┺━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 Esc Clear search  ? Help  Tab Switch  / Search
";
    sources_in_a_very_narrow_window: 49, 14, to_sources => r"
                               │ / Search all sou
                               └─────────────────




━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 SOURCES
>[x] HVSC
 [x] Modland

 Playlist (3)
━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 ? Help  Tab Switch  x Tick
";
}

/// What is on the screen of an app after some `keys`.
fn after(keys: &[KeyCode], width: u16, height: u16) -> String {
    let mut app = app(&["HVSC"]);
    press(&mut app, keys);
    screen(&app, width, height)
}

// Invariant: an order without a column on screen is still told.
#[test]
fn hidden_order_is_told_below_the_list() {
    let sort = [KeyCode::Char('o'); 4];
    assert!(after(&sort, 50, 14).contains(" by format "));
    assert!(!after(&sort, 100, 14).contains(" by format "));
}

#[test]
fn song_line_is_only_there_for_several() {
    assert!(!after(&[KeyCode::Enter], 80, 24).contains("Song"));
    let last = [KeyCode::Down, KeyCode::Down, KeyCode::Enter];
    assert!(after(&last, 80, 24).contains("Song  [-] \u{25c0}  1 / 2  \u{25b6} [+]"));
}

#[test]
fn empty_playlist_says_how_to_fill_it() {
    let keys = [KeyCode::Backspace; 3];
    assert!(after(&keys, 80, 24).contains("Nothing here yet"));
}

// Invariant: where a tune is from shows its end, in line with the rest.
#[test]
fn long_origin_is_cut_in_front() {
    let folder = format!("/{}end", "long/".repeat(20));
    let mut playlist = Playlist::default();
    playlist.add(&format!("{folder}/0 a"), None);
    let app = App::new(TuiConfig {
        session: session(playlist, vec![], First::Playing(0)),
        color_scheme: 0,
        visual: Visual::Vu,
        columns: false,
        mouse: true,
    });
    let screen = screen(&app, 80, 24);
    let origin = screen.lines().nth(3).unwrap();
    assert!(origin.starts_with("   \u{2026}"), "{screen}");
    assert!(origin.contains("long/end\u{2502}"), "{screen}");
}

// In a folder, all are from the same one.
#[test]
fn sources_are_told_only_where_they_differ() {
    let shelves = ["One", "Two"].map(|name| Shelf::with_index(name, &["a/0 x", "a/0 y"]));
    let mut app = with(Playlist::default(), shelves.into());
    let has = |app: &App, width, text: &str| screen(app, width, 24).contains(text);
    assert!(has(&app, 100, "Source") && has(&app, 50, "a/ - Two"));
    press(&mut app, &[KeyCode::Enter]);
    assert!(has(&app, 100, "One \u{203a} a"));
    assert!(!has(&app, 100, "Source") && !has(&app, 50, " - One"));
    search(&mut app, "0");
    assert!(has(&app, 100, "Source"));
}

// Also where the keys do not go, as the list shows what is selected beside it.
#[test]
fn selection_stands_out() {
    let app = app(&["HVSC"]);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| _ = draw(frame, &app)).unwrap();
    let buffer = terminal.backend().buffer();
    let color = |x, y| buffer[(x, y)].bg;
    let (selected, other) = (app.scheme().highlight_bg, app.scheme().background);
    // The playlist, its first entry, and the second.
    let colors = [color(2, 12), color(21, 10), color(21, 11)];
    assert_eq!(colors, [selected, selected, other]);
}

/// An idle app whose sources have loaded.
pub fn with(playlist: Playlist, shelves: Vec<Box<dyn Collection>>) -> App {
    let mut app = App::new(TuiConfig {
        session: session(playlist, shelves, First::Idle),
        color_scheme: 0,
        visual: Visual::Vu,
        columns: false,
        mouse: true,
    });
    wait_until(|| {
        app.update();
        !app.session.sources().iter().any(|it| it.is_loading)
    });
    app
}

// Invariant: loading a tune hides no problem of a source.
#[test]
fn problem_of_a_source_shows_while_a_tune_loads() {
    let gate = Gate::default();
    let shelves = vec![
        Shelf::gated("Fine", &["0 stuck"], &gate),
        Shelf::with_index("broken", &["0 a"]),
    ];
    let mut playlist = Playlist::default();
    playlist.add("Fine://0 stuck", None);
    let mut app = with(playlist, shelves);
    let last = |app: &App| screen(app, 80, 24).lines().last().unwrap().to_string();
    handle_key(&mut app, KeyCode::Enter);
    assert!(last(&app).contains("Esc Cancel  Loading 0 stuck"));
    for key in [KeyCode::Tab, KeyCode::Up] {
        handle_key(&mut app, key);
    }
    // What Esc stops stays named beside it.
    let both = "Esc Cancel  Loading 0 stuck...  broken: ";
    assert!(last(&app).contains(both), "{}", last(&app));
    gate.open();
}

// Invariant: results tell sources apart that the side column tells apart.
#[test]
fn results_tell_similar_sources_apart() {
    let names = ["Commodore 64 Music", "Commodore 64 Music 2"];
    let shelves = names.map(|name| Shelf::with_index(name, &["0 same"]));
    let mut app = with(Playlist::default(), shelves.into());
    search(&mut app, "0");
    let screen = screen(&app, 100, 24);
    for source in ["Comm\u{2026}usic", "Comm\u{2026}ic 2"] {
        assert!(screen.contains(&format!("0:07 {source}")), "{screen}");
    }
}

// Invariant: the lower the window, the less about the tune, with the time to the last.
#[test]
fn low_windows_keep_the_time() {
    let mut app = app(&["HVSC"]);
    play_last(&mut app);
    for (height, [kind, origin, song]) in [
        (9, [false, false, false]),
        (10, [true, false, false]),
        (11, [true, true, false]),
        (12, [true, true, true]),
    ] {
        let screen = screen(&app, 80, height);
        // There is a source of that name, too.
        let has = |text: &str| screen.lines().any(|line| line.starts_with(text));
        let shown = [has("   3 voices"), has("   HVSC"), has("   Song")];
        assert_eq!(shown, [kind, origin, song], "{screen}");
        assert!(has("   0:0"), "{screen}");
    }
}

macro_rules! popup_tests {
    ($($name:ident: $popup:expr => $($text:expr),+;)*) => {$(
        #[test]
        fn $name() {
            let mut app = app(&["HVSC"]);
            app.popup = $popup;
            let screen = screen(&app, 80, 24);
            $(assert!(screen.contains($text), "{screen}");)+
        }
    )*};
}

// Invariant: a popup shows all that it has to say in a usual window.
popup_tests! {
    help_is_complete: Popup::Help =>
        "\u{250c} Help ", "SPC  Play/pause", "Clear filters\u{2502}",
        "seven voices mix four into one.";
    error_tells_why: Popup::Error("no such file".into()) =>
        "\u{250c} Error ", "no such file";
    question_has_its_answers: Popup::SaveConfirm =>
        "\u{250c} Save Playlist? ", "Y/Enter = Save    N = Discard";
    quitting_is_a_question: Popup::Quit => "\u{250c} Quit? ", "Y/Enter = Quit    N = Stay";
    colors_are_named: Popup::ColorScheme => "\u{250c} Color Scheme ", "Dark Primary";
}

#[test]
fn cursor_is_marked_far_down_a_list() {
    let names = (0..99).map(|i| &*format!("0 number {i:02}").leak());
    let names: Vec<&'static str> = names.collect();
    let shelves = vec![Shelf::with_index("Shelf", &names)];
    let mut app = with(Playlist::default(), shelves);
    press(&mut app, &[KeyCode::Down; 50]);
    let screen = screen(&app, 80, 24);
    let marked = screen.lines().find(|line| line.contains("\u{2503}> "));
    assert!(marked.unwrap().contains("0 number 50*"), "{screen}");
}

// Invariant: a page is what is on screen, and ends where the list does.
#[test]
fn pages_are_as_high_as_the_list() {
    let names = (0..50).map(|i| &*format!("0 number {i:02}").leak());
    let names: Vec<&'static str> = names.collect();
    let mut app = with(
        Playlist::default(),
        vec![Shelf::with_index("Shelf", &names)],
    );
    for height in [24, 40] {
        let shown = show(&mut app, 80, height).matches("0 number").count();
        let page = app.screen.list;
        assert!(page > 9 && page == shown, "{page} of {shown}");
        let mut rows = vec![];
        for key in [KeyCode::PageDown, KeyCode::PageUp, KeyCode::PageUp] {
            press(&mut app, &[key]);
            rows.push(app.session.view().selected.unwrap());
        }
        assert_eq!(rows, [page, 0, 0]);
        press(&mut app, &[KeyCode::PageDown; 9]);
        assert_eq!(app.session.view().selected, Some(49));
        press(&mut app, &[KeyCode::PageUp; 9]);
    }
}

// Invariant: where the user is shows its end, in line with the rows.
#[test]
fn long_path_is_cut_in_front() {
    const PATH: &str = "a folder with a long name/and one with another/0 x";
    let mut app = with(
        Playlist::default(),
        vec![Shelf::with_index("Shelf", &[PATH])],
    );
    press(&mut app, &[KeyCode::Enter; 2]);
    let screen = screen(&app, 60, 20);
    assert!(screen.contains("\u{2503}  \u{2026}"), "{screen}");
    assert!(
        screen.contains("\u{203a} and one with another\n"),
        "{screen}"
    );
}

// Invariant: the cursor is on screen, however many sources there are.
#[test]
fn many_sources_scroll() {
    let names = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L"];
    let mut app = app(&names);
    assert!(screen(&app, 80, 16).contains(" Playlist (3)"));
    to_sources(&mut app);
    for name in names {
        let screen = screen(&app, 80, 16);
        assert!(screen.contains(&format!(">[x] {name}")), "{screen}");
        press(&mut app, &[KeyCode::Down]);
    }
    assert!(screen(&app, 80, 16).contains(">Playlist (3)"));
}

#[test]
fn bottom_line_tells_what_is_wrong_with_a_source() {
    let shelves = vec![Shelf::with_index("broken", &TUNES)];
    let mut app = App::new(TuiConfig {
        session: session(Playlist::default(), shelves, First::Idle),
        color_scheme: 0,
        visual: Visual::Off,
        columns: false,
        mouse: true,
    });
    wait_until(|| {
        app.update();
        let source = &app.session.sources()[0];
        source.note.is_some() && !source.is_loading
    });
    let last = |app: &App| screen(app, 80, 24).lines().last().unwrap().to_string();
    assert!(last(&app).contains("? Help"));
    press(&mut app, &[KeyCode::Tab]);
    assert!(last(&app).starts_with(" broken: "), "{}", last(&app));
    let screen = screen(&app, 80, 24);
    assert!(screen.contains(">[x] broken!"), "{screen}");
}

// Invariant: names of any length and script stay in their columns.
#[test]
fn wide_names_stay_in_their_columns() {
    const WIDE: &str = "0 \u{30bc}\u{30eb}\u{30c0}\u{306e}\u{4f1d}\u{8aac}\u{306e}\u{4e16}\u{754c}\u{3078}\u{3088}\u{3046}\u{3053}\u{305d} by \u{8fd1}\u{85e4}";
    let shelves = vec![Shelf::with_index("Shelf", &[WIDE, "0 short by Ann"])];
    let mut app = App::new(TuiConfig {
        session: session(Playlist::default(), shelves, First::Idle),
        color_scheme: 0,
        visual: Visual::Vu,
        columns: false,
        mouse: true,
    });
    wait_until(|| {
        app.update();
        app.session
            .rows(0..1)
            .iter()
            .any(|row| row.author.is_some())
    });
    press(&mut app, &[KeyCode::Enter]);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| _ = draw(frame, &app)).unwrap();
    let buffer = terminal.backend().buffer();
    // The time ends in the last column of both, and the post is where it was.
    for row in 10..12 {
        assert_eq!(buffer[(79, row)].symbol(), "7");
        assert_eq!(buffer[(17, row)].symbol(), "\u{2503}");
    }
    assert_eq!(buffer[(48, 0)].symbol(), "\u{2502}");
}

/// Everything that may be on screen.
fn states() -> Vec<App> {
    let keys: [&[KeyCode]; 8] = [
        &[],
        &[KeyCode::Enter],
        &[KeyCode::Tab],
        &[KeyCode::Tab, KeyCode::Up],
        &[KeyCode::Char('h')],
        &[KeyCode::Char('c')],
        &[KeyCode::Char('/'), KeyCode::Char('x')],
        &[KeyCode::Char('/'), KeyCode::Char('0'), KeyCode::Enter],
    ];
    let state = |keys: &[KeyCode]| {
        let mut app = app(&["HVSC", "Modland"]);
        press(&mut app, keys);
        app
    };
    keys.into_iter().map(state).collect()
}

// Invariant: drawing never panics, whatever the window and the tune.
#[test]
fn anything_can_be_drawn_at_any_size() {
    let mut states = states();
    let sizes = (0..60).chain([75, 76, 80, 200]);
    for (i, (width, voices)) in sizes.zip((0..20).cycle()).enumerate() {
        let app = &mut states[i % 8];
        give_voices(app, voices, if i % 2 == 0 { SID } else { PAULA });
        for height in (0..30).chain([50, 100]) {
            app.visual = [Visual::Vu, Visual::Scopes, Visual::Off][usize::from(height) % 3];
            screen(app, width, height);
        }
    }
}

// Invariant: the search field is about the list on screen, and Esc closes no search that
// is out of sight.
#[test]
fn search_waits_while_the_playlist_shows() {
    let mut app = app(&["HVSC", "Modland"]);
    search(&mut app, "0");
    let found = "/ 0                   4 found";
    assert!(screen(&app, 80, 24).contains(found));
    press(&mut app, &[KeyCode::Tab, KeyCode::Down, KeyCode::Down]);
    assert!(app.is_playlist());
    for key in [KeyCode::Esc, KeyCode::Tab, KeyCode::Esc, KeyCode::Tab] {
        assert!(screen(&app, 80, 24).contains("/ Search all sources"));
        press(&mut app, &[key]);
    }
    press(&mut app, &[KeyCode::Up]);
    assert!(screen(&app, 80, 24).contains(found));
    press(&mut app, &[KeyCode::Esc]);
    assert!(!screen(&app, 80, 24).contains(found));
}

// Invariant: an album is told once, in its column or else after the title.
#[test]
fn hidden_albums_follow_the_title() {
    let shelf = Shelf::with_index("Shelf", &["0 a in Game"]);
    let app = with(Playlist::default(), vec![shelf]);
    let after_title = |width| screen(&app, width, 24).contains("0 a in Game* - Game");
    assert!(after_title(50) && !after_title(100));
    assert!(screen(&app, 100, 24).contains(" Game  "));
}

// Titles are more useful than sources where there is no room for both.
#[test]
fn hidden_sources_leave_titles_alone() {
    let shelves = ["One", "Two"].map(|name| Shelf::with_index(name, &["0 a"]));
    let app = with(Playlist::default(), shelves.into());
    let screen = screen(&app, 80, 24);
    assert!(
        screen.contains("0 a*") && !screen.contains("0 a* -"),
        "{screen}"
    );
}

#[test]
fn player_names_the_author_from_the_list() {
    let screen = after(&[KeyCode::Enter], 80, 24);
    let player: Vec<_> = screen.lines().take(2).collect();
    assert!(player[1].contains("Zed"), "{screen}");
}

pub const NAMED: [&str; 4] = [
    "0 a by Ann.mod",
    "0 b by Bob in Game.mod",
    "0 c by Bob.sid",
    "0 d by Cleo.sid",
];

/// With columns, on a screen of this size. Starts in the list.
pub fn with_columns(shelves: Vec<Box<dyn Collection>>, width: u16, height: u16) -> App {
    let mut app = with(Playlist::default(), shelves);
    press(&mut app, &[KeyCode::Char('b')]);
    fit(&mut app, width, height);
    app
}

/// Draws as the app does, before it reads a key.
/// Draws as the app does, and returns what the user sees.
pub fn show(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| super::show(frame, app)).unwrap();
    text(&terminal)
}

/// Draws, and waits for the names.
pub fn fit(app: &mut App, width: u16, height: u16) {
    show(app, width, height);
    wait_until(|| {
        app.update();
        !app.shows_names() || app.session.facet(Facet::Format).is_some()
    });
}

pub fn named() -> Vec<Box<dyn Collection>> {
    vec![Shelf::with_index("Shelf", &NAMED)]
}

/// Which of the tunes are there, wherever their names are cut.
pub fn tunes(app: &App) -> String {
    let rows = app.session.rows(0..99).into_iter();
    rows.filter_map(|row| row.title.chars().nth(2)).collect()
}

#[test]
fn columns_are_above_the_list() {
    let mut app = with_columns(named(), 80, 24);
    press(&mut app, &[KeyCode::Tab, KeyCode::Tab, KeyCode::Down]);
    assert_eq!(app.focus, Focus::Names(Facet::Format));
    let screen = trimmed(&app, 80, 24);
    let lines: Vec<_> = screen.lines().skip(7).take(8).collect();
    let expected = [
        " SOURCES         ┃  Format (2)        ┃  Author (2)        │  Album (1)",
        " [x] Shelf       ┃  All               ┃  All               │  All",
        "                 ┃> mod               ┃  Ann               │  (none)",
        " Playlist (0)    ┃  sid               ┃  Bob               │  Game",
        "                 ┃                    ┃                    │",
        "                 ┡━━━━━━━━━━━━━━━━━━━━┹────────────────────┴────────",
        "                 │  Album        Author       Title",
        "                 │               Ann          0 a by Ann.mod*",
    ];
    for (line, start) in lines.iter().zip(expected) {
        assert!(line.starts_with(start), "{start}\n{screen}");
    }
}

macro_rules! column_key_tests {
    ($($name:ident: $keys:expr => $focus:expr, $tunes:expr;)*) => {$(
        // All start in the formats.
        #[test]
        fn $name() {
            use KeyCode::*;
            let mut app = with_columns(named(), 80, 24);
            press(&mut app, &[Tab, Tab]);
            press(&mut app, &$keys);
            assert_eq!((app.focus, &*tunes(&app)), ($focus, $tunes));
            // Letters were nothing else.
            assert!(matches!(app.popup, Popup::None) && app.columns);
            assert!(app.visual == Visual::Vu);
        }
    )*};
}

column_key_tests! {
    moving_narrows_at_once: [Down, Down] => Focus::Names(Facet::Format), "cd";
    columns_narrow_each_other: [Down, Right, Down, Down] => Focus::Names(Facet::Author), "b";
    left_goes_back: [Right, Right, Left] => Focus::Names(Facet::Author), "abcd";
    sideways_ends_at_the_sides: [Left, Right, Right, Right] => Focus::Names(Facet::Album), "abcd";
    typing_finds_a_name: [Right, Char('C'), Char('l')] => Focus::Names(Facet::Author), "d";
    letters_are_no_keys: [Right, Char('q'), Char('v'), Char('b')] =>
        Focus::Names(Facet::Author), "abcd";
    pages_reach_the_ends: [Right, PageDown] => Focus::Names(Facet::Author), "d";
    pages_come_back: [Right, PageDown, PageUp] => Focus::Names(Facet::Author), "abcd";
    enter_goes_to_the_list: [Down, Enter] => Focus::List, "ab";
    tab_goes_to_the_list: [Down, Tab] => Focus::List, "ab";
    tab_returns_to_the_last_column: [Right, Tab, Tab, Tab, Char('b')] =>
        Focus::Names(Facet::Author), "bc";
}

// Invariant: nothing is left out while the user cannot see why, and the picks last.
#[test]
fn small_window_leaves_nothing_out() {
    let mut app = with_columns(named(), 80, 24);
    press(&mut app, &[KeyCode::Tab, KeyCode::Tab, KeyCode::Down]);
    assert_eq!(tunes(&app), "ab");
    fit(&mut app, 80, 19);
    assert_eq!((tunes(&app).as_str(), app.focus), ("abcd", Focus::List));
    assert!(!screen(&app, 80, 19).contains("Format (2)"));
    assert!(matches!(app.popup, Popup::None));
    fit(&mut app, 80, 24);
    assert_eq!(tunes(&app), "ab");
}

#[test]
fn asking_for_columns_without_room_is_answered() {
    let app = with_columns(named(), 80, 19);
    assert!(screen(&app, 80, 19).contains("too small for the columns"));
}

// Invariant: looking at the playlist undoes no picks, or other tunes would be next.
#[test]
fn playlist_has_no_columns_but_keeps_the_picks() {
    let mut app = with_columns(named(), 80, 24);
    press(
        &mut app,
        &[
            KeyCode::Tab,
            KeyCode::Tab,
            KeyCode::Down,
            KeyCode::Tab,
            KeyCode::Tab,
            KeyCode::Down,
        ],
    );
    assert!(app.is_playlist());
    fit(&mut app, 80, 24);
    assert!(!screen(&app, 80, 24).contains("Format (2)"));
    assert_eq!(tunes(&app), "ab");
    press(&mut app, &[KeyCode::Tab]);
    assert_eq!(app.focus, Focus::List);
}

// Invariant: only folders need a line that tells where the user is.
#[test]
fn only_folders_have_a_title() {
    let shelf = Shelf::with_index("Shelf", &["folder/0 x", "0 a"]);
    let mut app = with_columns(vec![shelf], 80, 24);
    let has_title = |app: &App| screen(app, 80, 24).contains("Shelf \u{203a} folder");
    assert!(!has_title(&app) && screen(&app, 80, 24).contains("Author (0)"));
    press(&mut app, &[KeyCode::Enter]);
    assert!(has_title(&app) && !screen(&app, 80, 24).contains("Author ("));
}

// The app starts in the playlist if that has anything.
#[test]
fn columns_come_from_the_playlist_with_one_key() {
    let mut app = app(&["HVSC"]);
    assert!(app.is_playlist());
    for _ in 0..2 {
        press(&mut app, &[KeyCode::Char('b')]);
        fit(&mut app, 80, 24);
        assert!(screen(&app, 80, 24).contains("Author (2)"));
        // Back in the playlist, the columns are still on, but not to be seen.
        press(&mut app, &[KeyCode::Tab, KeyCode::Tab, KeyCode::Tab]);
        app.focus = Focus::Side;
        press(&mut app, &[KeyCode::Down; 3]);
        assert!(app.is_playlist());
    }
}

// Invariant: whoever wants the columns sees them from the start, whatever plays.
#[test]
fn columns_are_there_from_the_start() {
    let mut playlist = Playlist::default();
    playlist.add("Shelf://0 a by Ann.mod", None);
    let mut app = App::new(TuiConfig {
        session: session(playlist, named(), First::Playlist(None)),
        color_scheme: 0,
        visual: Visual::Vu,
        columns: true,
        mouse: true,
    });
    assert!(!app.is_playlist());
    fit(&mut app, 80, 24);
    // Their names follow when the source has loaded.
    wait_until(|| {
        app.update();
        screen(&app, 80, 24).contains("Author (3)")
    });
    assert!(app.session.source().is_some());
}

macro_rules! focus_tests {
    ($($name:ident: $keys:expr => $top:expr, $middle:expr, $bottom:expr;)*) => {$(
        // Invariant: only the lines around the panel in use are thick.
        #[test]
        fn $name() {
            let mut app = with_columns(named(), 80, 24);
            press(&mut app, &$keys);
            let screen = screen(&app, 80, 24);
            // Below the player, below the names, and above the footer.
            let found = [6, 12, 22].map(|line| {
                screen.lines().nth(line).unwrap()
            });
            assert_eq!(found, [$top, $middle, $bottom], "{screen}");
        }
    )*};
}

focus_tests! {
    thick_around_the_list: [] =>
        "─────────────────┬────────────────────┬─────────┴──────────┬────────────────────",
        "                 ┢━━━━━━━━━━━━━━━━━━━━┷━━━━━━━━━━━━━━━━━━━━┷━━━━━━━━━━━━━━━━━━━━",
        "─────────────────┺━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━";
    thick_around_the_side: [KeyCode::Tab] =>
        "━━━━━━━━━━━━━━━━━┱────────────────────┬─────────┴──────────┬────────────────────",
        "                 ┠────────────────────┴────────────────────┴────────────────────",
        "━━━━━━━━━━━━━━━━━┹──────────────────────────────────────────────────────────────";
    thick_around_the_first_column: [KeyCode::Tab, KeyCode::Tab] =>
        "─────────────────┲━━━━━━━━━━━━━━━━━━━━┱─────────┴──────────┬────────────────────",
        "                 ┡━━━━━━━━━━━━━━━━━━━━┹────────────────────┴────────────────────",
        "─────────────────┴──────────────────────────────────────────────────────────────";
    thick_around_the_second_column: [KeyCode::Tab, KeyCode::Tab, KeyCode::Right] =>
        "─────────────────┬────────────────────┲━━━━━━━━━┷━━━━━━━━━━┱────────────────────",
        "                 ├────────────────────┺━━━━━━━━━━━━━━━━━━━━┹────────────────────",
        "─────────────────┴──────────────────────────────────────────────────────────────";
    thick_around_the_last_column: [KeyCode::Tab, KeyCode::Tab, KeyCode::Right, KeyCode::Right] =>
        "─────────────────┬────────────────────┬─────────┴──────────┲━━━━━━━━━━━━━━━━━━━━",
        "                 ├────────────────────┴────────────────────┺━━━━━━━━━━━━━━━━━━━━",
        "─────────────────┴──────────────────────────────────────────────────────────────";
}

// Invariant: Shift+Tab undoes Tab, with and without columns.
#[test]
fn shift_tab_goes_back() {
    let mut app = with_columns(named(), 80, 24);
    press(&mut app, &[KeyCode::Tab, KeyCode::Tab, KeyCode::Right]);
    for height in [24, 19] {
        fit(&mut app, 80, height);
        let mut stops = vec![];
        for _ in 0..4 {
            stops.push(app.focus);
            press(&mut app, &[KeyCode::Tab]);
        }
        for stop in stops.into_iter().rev() {
            press(&mut app, &[KeyCode::BackTab]);
            assert_eq!(app.focus, stop);
        }
    }
}

// Invariant: keys never lead to columns that are not on screen.
#[test]
fn tab_skips_hidden_columns() {
    let mut app = with_columns(named(), 80, 19);
    // That there is no room.
    press(&mut app, &[KeyCode::Esc]);
    for (key, focus) in [
        (KeyCode::Tab, Focus::Side),
        (KeyCode::Tab, Focus::List),
        (KeyCode::BackTab, Focus::Side),
        (KeyCode::BackTab, Focus::List),
    ] {
        press(&mut app, &[key]);
        assert_eq!(app.focus, focus);
    }
}

// Invariant: a name has all of its column but a gap before the line.
#[test]
fn long_names_are_cut_at_the_gap() {
    const FITS: &str = "0 a by Abcdefghijklmnopq";
    const LONGER: &str = "0 b by Bcdefghijklmnopqrs";
    let app = with_columns(vec![Shelf::with_index("Shelf", &[FITS, LONGER])], 80, 24);
    let screen = screen(&app, 80, 24);
    for name in ["Abcdefghijklmnopq", "Bcdefghijklm\u{2026}pqrs"] {
        assert!(
            screen.contains(&format!("\u{2502}  {name} \u{2502}")),
            "{screen}"
        );
    }
}

// Invariant: a key right after the window got smaller is not for columns that are gone.
#[test]
fn keys_after_shrinking_are_for_the_list() {
    let mut app = with_columns(named(), 80, 24);
    press(&mut app, &[KeyCode::Tab, KeyCode::Tab]);
    assert_eq!(app.focus, Focus::Names(Facet::Format));
    show(&mut app, 80, 19);
    assert!(handle_key(&mut app, KeyCode::Char('q')).is_none());
    assert!(matches!(app.popup, Popup::Quit));
    assert_eq!(app.focus, Focus::List);
}

/// Searches for what is there after typing `text`.
pub fn submit(app: &mut App, text: &str) {
    let keys: Vec<_> = text.chars().map(KeyCode::Char).collect();
    press(
        app,
        &[&[KeyCode::Char('/')][..], &keys, &[KeyCode::Enter]].concat(),
    );
    fit(app, 80, 24);
}

fn last_line(app: &App) -> String {
    screen(app, 80, 24).lines().last().unwrap().into()
}

// Invariant: nobody has to guess why tunes are missing, or how to get them back.
#[test]
fn filters_tell_what_they_leave_out() {
    let mut app = with_columns(named(), 80, 24);
    assert!(app.filters().is_empty());
    assert!(!last_line(&app).contains("Clear"));
    press(&mut app, &[KeyCode::Tab, KeyCode::Tab, KeyCode::Right]);
    press(&mut app, &[KeyCode::Char('b')]);
    assert!(screen(&app, 80, 24).contains("\u{2500} 2 of 4 \u{b7} Author: Bob \u{2500}"));
    submit(&mut app, "0");
    let screen = screen(&app, 80, 24);
    assert!(screen.contains("2 of 4 found"), "{screen}");
    assert!(last_line(&app).contains("Esc Clear search  * Clear filters"));
    press(&mut app, &[KeyCode::Char('*')]);
    assert_eq!(tunes(&app), "abcd");
    assert_eq!(app.query().as_deref(), Some("0"));
}

macro_rules! clearing_tests {
    ($($name:ident: $keys:expr => $filters:expr;)*) => {$(
        #[test]
        fn $name() {
            let mut app = with_columns(named(), 80, 24);
            // Of sid, by Bob.
            press(&mut app, &[KeyCode::Tab, KeyCode::Tab, KeyCode::Char('s')]);
            press(&mut app, &[KeyCode::Right, KeyCode::Char('b')]);
            press(&mut app, &$keys);
            let facets: Vec<_> = app.filters().into_iter().map(|(facet, _)| facet).collect();
            let expected: &[Facet] = &$filters;
            assert_eq!(facets, expected);
        }
    )*};
}

clearing_tests! {
    picks_are_filters: [] => [Facet::Format, Facet::Author];
    home_clears_only_its_column: [KeyCode::Home] => [Facet::Format];
    home_is_only_for_columns: [KeyCode::Enter, KeyCode::Home] => [Facet::Format, Facet::Author];
    star_clears_all_from_a_column: [KeyCode::Char('*')] => [];
    star_clears_all_from_the_list: [KeyCode::Enter, KeyCode::Char('*')] => [];
}

// Invariant: the playlist has no filters, so nothing there may clear those of the sources.
#[test]
fn star_in_the_playlist_clears_nothing() {
    let mut app = with_columns(named(), 80, 24);
    press(&mut app, &[KeyCode::Tab, KeyCode::Tab, KeyCode::Char('s')]);
    press(&mut app, &[KeyCode::BackTab, KeyCode::Down]);
    assert!(app.is_playlist() && app.filters().is_empty());
    press(&mut app, &[KeyCode::Char('*'), KeyCode::Up]);
    assert_eq!(app.filters().len(), 1);
}

// Invariant: a search can be corrected, and nothing searched for is no search.
#[test]
fn searches_start_with_the_last_one() {
    let mut app = with_columns(named(), 80, 24);
    submit(&mut app, "0 a");
    assert_eq!(tunes(&app), "a");
    press(&mut app, &[KeyCode::Char('/'), KeyCode::Backspace]);
    press(&mut app, &[KeyCode::Char('b'), KeyCode::Enter]);
    assert_eq!(app.query().as_deref(), Some("0 b"));
    press(&mut app, &[KeyCode::Char('/')]);
    press(&mut app, &[KeyCode::Backspace; 3]);
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!((app.query(), tunes(&app).as_str()), (None, "abcd"));
    submit(&mut app, "0 a");
    press(&mut app, &[KeyCode::Esc, KeyCode::Char('/')]);
    assert!(matches!(&app.popup, Popup::Search(query) if query.is_empty()));
}

// Invariant: whatever the footer names fits, and the most useful is there at 80 columns.
#[test]
fn footers_name_the_next_steps() {
    let mut app = with_columns(named(), 80, 24);
    for (key, expected) in [
        (None, " ? Help  Shift+Tab Filters  / Search"),
        (Some(KeyCode::BackTab), " ? Help  a-z Find a name  Home All"),
        (Some(KeyCode::BackTab), " ? Help  Tab Switch  x Tick"),
    ] {
        press(&mut app, &key.into_iter().collect::<Vec<_>>());
        let line = last_line(&app);
        assert!(line.starts_with(expected), "{line}");
    }
}

// Invariant: what is filtered is cut before it hides the whole line.
#[test]
fn long_filters_leave_some_of_the_line() {
    const TUNE: &str = "0 a by Someone with a very long name in A game with a very long name.mod";
    let mut app = with_columns(vec![Shelf::with_index("Shelf", &[TUNE])], 80, 24);
    press(&mut app, &[KeyCode::Tab, KeyCode::Tab]);
    for letter in ['m', 's', 'a'] {
        press(&mut app, &[KeyCode::Char(letter), KeyCode::Right]);
    }
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(app.filters().len(), 3);
    let screen = screen(&app, 80, 24);
    let line = screen.lines().nth(22).unwrap();
    assert!(
        line.contains("\u{2501} 1 \u{b7} Format: mod \u{b7} Author: Some"),
        "{screen}"
    );
    assert!(line.ends_with("\u{2026}name \u{2501}"), "{screen}");
    assert_eq!(line.chars().count(), 80);
}
