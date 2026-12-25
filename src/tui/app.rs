// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Application state and logic.

use crate::browser::{Browser, News};
use crate::collection::Kind;
use crate::engine::{EngineError, Voices};
use crate::sequencer::{Choice, Cue, Sequencer, Step, Trouble};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use super::TuiConfig;
use super::theme::{ColorScheme, SCHEMES};
use super::widgets::{VoiceScopes, VuMeter};

/// Which browser panel has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserFocus {
    Playlist,
    Collections,
}

/// Popup dialog state.
#[derive(Debug, Clone)]
pub enum Popup {
    None,
    Help,
    Error(String),
    SaveConfirm,
    /// Asks what to search for; holds what has been typed.
    Search(String),
    ColorScheme,
}

/// Something the user has to be told.
struct Untold {
    message: String,
    /// Whether the music waits until it is read.
    pauses: bool,
}

/// Voices drawn before the first tune says how many it has.
const IDLE_VOICES: usize = 3;

/// TUI application state: what the user sees and where the user is. The
/// sequencer decides what plays.
pub struct App {
    pub sequencer: Sequencer,
    /// What has to be told once no popup is open.
    untold: VecDeque<Untold>,
    pub vu_meter: VuMeter,
    pub voice_scopes: VoiceScopes,
    /// The selected playlist entry, if there are any.
    playlist_row: usize,
    pub playlist_path: PathBuf,
    pub browser: Browser,
    pub browser_focus: BrowserFocus,
    pub popup: Popup,
    pub playlist_modified: bool,
    pub color_scheme: usize,
}

impl App {
    /// Creates the application, and starts loading the collections' indexes.
    pub fn new(config: TuiConfig) -> Self {
        let browser_focus = if config.focus_collections {
            BrowserFocus::Collections
        } else {
            BrowserFocus::Playlist
        };

        let mut app = Self {
            sequencer: config.sequencer,
            untold: VecDeque::new(),
            vu_meter: VuMeter::with_voice_count(IDLE_VOICES),
            voice_scopes: VoiceScopes::with_voice_count(IDLE_VOICES),
            playlist_row: config.playlist_row,
            playlist_path: config.playlist_path,
            browser: config.browser,
            browser_focus,
            popup: Popup::None,
            playlist_modified: config.playlist_modified,
            color_scheme: config.color_scheme.min(SCHEMES.len().saturating_sub(1)),
        };
        app.browser.prepare(false);
        app
    }

    /// Loads what comes next. The selection follows, unless the user has moved it.
    fn take(&mut self, step: Step) {
        match step.cue {
            Cue::Entry(entry) if self.playlist_row + 1 == entry => self.playlist_row = entry,
            Cue::Entry(_) => {}
            Cue::After(from) => self.browser.follow(&from, &step.track),
        }
        self.browser.fetch(step.track);
    }

    /// The selected row of the playlist.
    pub fn playlist_row(&self) -> Option<usize> {
        (!self.sequencer.playlist().is_empty()).then_some(self.playlist_row)
    }

    pub fn scheme(&self) -> &ColorScheme {
        &SCHEMES[self.color_scheme]
    }

    /// How long the current subsong has left, whenever its length gets known.
    pub fn time_left(&self) -> Duration {
        self.song_timeout().saturating_sub(self.sequencer.elapsed())
    }

    fn song_timeout(&self) -> Duration {
        self.sequencer.length(self.known_length())
    }

    fn known_length(&self) -> Option<Duration> {
        self.browser.song_length(self.sequencer.info())
    }

    pub fn update(&mut self) {
        let (voices, crash) = self.sequencer.poll();
        self.show_voices(&voices);
        if let Some(why) = crash {
            self.tell_later(format!("Playback error: {why}"), true);
        }
        self.receive_news();

        // An error, open or yet to be told, holds the music so it can be read.
        if !self.has_error() && self.untold.is_empty() {
            self.advance();
        }
    }

    fn show_voices(&mut self, voices: &Voices) {
        self.vu_meter.update(voices);
        self.voice_scopes.update(voices);
    }

    fn advance(&mut self) {
        match self.sequencer.advance(self.known_length()) {
            Ok(Some(step)) => self.take(step),
            Ok(None) => {}
            Err(why) => self.show_init_error(&why),
        }
    }

    fn tell_later(&mut self, message: String, pauses: bool) {
        self.untold.push_back(Untold { message, pauses });
    }

    const fn has_error(&self) -> bool {
        matches!(self.popup, Popup::Error(_))
    }

    /// Acts on what the browser came up with. Music starts behind any popup but
    /// an error; whatever needs a popup waits until there is none.
    fn receive_news(&mut self) {
        if self.has_error() {
            return;
        }
        match self.browser.poll() {
            Some(News::Tune(tune)) => match self.sequencer.arrived(tune) {
                Ok(()) => {}
                Err(Trouble::Skipped(why)) => self.tell_later(format!("Skipped: {why}"), true),
                Err(Trouble::NotLoaded(why)) => {
                    self.tell_later(format!("Could not open: {why}"), false);
                }
            },
            Some(News::Problem(why)) => self.tell_later(why, false),
            None => {}
        }
        if matches!(self.popup, Popup::None)
            && let Some(untold) = self.untold.pop_front()
        {
            self.tell(untold);
        }
    }

    fn tell(&mut self, untold: Untold) {
        if untold.pauses {
            self.show_error(untold.message);
        } else {
            self.notify(untold.message);
        }
    }

    pub fn next_song(&mut self) {
        self.goto_song(self.sequencer.info().subsong.saturating_add(1));
    }

    pub fn prev_song(&mut self) {
        self.goto_song(self.sequencer.info().subsong.saturating_sub(1));
    }

    /// Restarts at `song`; does nothing if the tune has no such subsong.
    pub fn goto_song(&mut self, song: u16) {
        if let Err(why) = self.sequencer.goto_song(song) {
            self.show_init_error(&why);
        }
    }

    fn show_init_error(&mut self, why: &EngineError) {
        self.show_error(format!("Init error: {why}"));
    }

    pub fn toggle_browser_focus(&mut self) {
        self.browser_focus = match self.browser_focus {
            BrowserFocus::Playlist => BrowserFocus::Collections,
            BrowserFocus::Collections => BrowserFocus::Playlist,
        };
    }

    pub fn browser_next(&mut self) {
        match self.browser_focus {
            BrowserFocus::Playlist => {
                let last = self.sequencer.playlist().len().saturating_sub(1);
                self.playlist_row = (self.playlist_row + 1).min(last);
            }
            BrowserFocus::Collections => self.browser.select_next(),
        }
    }

    pub fn browser_prev(&mut self) {
        match self.browser_focus {
            BrowserFocus::Playlist => self.playlist_row = self.playlist_row.saturating_sub(1),
            BrowserFocus::Collections => self.browser.select_prev(),
        }
    }

    pub fn browser_back(&mut self) {
        if self.browser_focus == BrowserFocus::Collections {
            self.browser.up();
        }
    }

    /// Stops the loading, if there is any, or else closes the search.
    pub fn cancel(&mut self) {
        match self.browser.cancel() {
            Some(Kind::Tune) => self.sequencer.cancel(self.known_length()),
            Some(Kind::Folder) => {}
            None => self.browser.close_search(),
        }
    }

    pub fn load_selected(&mut self) {
        let choice = match self.browser_focus {
            BrowserFocus::Playlist => Some(Choice::Entry(self.playlist_row)),
            BrowserFocus::Collections => self
                .browser
                .enter()
                .map(|(tracks, current)| Choice::Listing { tracks, current }),
        };
        if let Some(track) = choice.and_then(|choice| self.sequencer.choose(choice)) {
            self.browser.fetch(track);
        }
    }

    pub fn add_current_to_playlist(&mut self) {
        self.playlist_modified |= self.sequencer.add_current();
    }

    pub fn remove_from_playlist(&mut self) {
        if self.browser_focus != BrowserFocus::Playlist {
            return;
        }
        self.playlist_modified |= self.sequencer.remove(self.playlist_row);
        let last = self.sequencer.playlist().len().saturating_sub(1);
        self.playlist_row = self.playlist_row.min(last);
    }

    pub fn save_playlist(&self) {
        if let Err(e) = self.sequencer.playlist().save(&self.playlist_path) {
            eprintln!("Failed to save playlist: {e}");
        }
    }

    /// Renews the collections' indexes, such as titles and song lengths.
    pub fn refresh_collections(&mut self) {
        self.browser.prepare(true);
    }

    pub fn start_search(&mut self) {
        if self.browser_focus == BrowserFocus::Collections {
            self.popup = Popup::Search(String::new());
        }
    }

    /// Searches for what was typed into the search popup, and closes it.
    pub fn finish_search(&mut self) {
        let Popup::Search(query) = std::mem::replace(&mut self.popup, Popup::None) else {
            return;
        };
        if query.is_empty() {
            return;
        }
        match self.browser.search(&query) {
            Ok(None) => {}
            Ok(Some(left_out)) => self.notify(format!("Not searched: {left_out}")),
            Err(why) => self.notify(format!("Search is not available: {why}")),
        }
    }

    // Color scheme methods
    pub fn open_color_picker(&mut self) {
        self.popup = Popup::ColorScheme;
    }

    pub fn next_color_scheme(&mut self) {
        self.color_scheme = (self.color_scheme + 1) % SCHEMES.len();
    }

    pub fn prev_color_scheme(&mut self) {
        self.color_scheme = self
            .color_scheme
            .checked_sub(1)
            .unwrap_or(SCHEMES.len() - 1);
    }

    // Popup methods
    pub fn show_help(&mut self) {
        self.popup = Popup::Help;
    }

    /// Shows a problem that has nothing to do with the music, which plays on.
    fn notify(&mut self, msg: String) {
        self.popup = Popup::Error(msg);
    }

    pub fn show_error(&mut self, msg: String) {
        self.notify(msg);
        // So that the user can read it.
        self.sequencer.pause();
    }

    pub fn close_popup(&mut self) {
        self.popup = Popup::None;
    }

    pub fn request_quit(&mut self) -> bool {
        if self.playlist_modified {
            self.popup = Popup::SaveConfirm;
            false
        } else {
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::input::handle_key;
    use super::*;
    use crate::collection::Collection;
    use crate::collection::testing::{Gate, Shelf, wait_until};
    use crate::engine::{Engine, Frame, Module, Progress, TuneInfo};
    use crate::player::Player;
    use crate::playlist::Playlist;
    use crate::sequencer::Start;
    use crossterm::event::KeyCode;

    /// What a file's first byte makes the fake engine do.
    const STEADY: u8 = b'0';
    const ENDS: u8 = b'1';
    const CRASHES: u8 = b'2';
    const WILL_NOT_OPEN: u8 = b'3';

    const ENDS_TWICE: u8 = b'4';

    /// For tunes of unknown length.
    const FALLBACK: Duration = Duration::from_secs(180);

    /// The kind and the current subsong.
    struct Fake(u8, u16);

    impl Engine for Fake {
        fn render(&mut self, _: &mut [Frame]) -> Result<Progress, EngineError> {
            match self.0 {
                ENDS | ENDS_TWICE => Ok(Progress::Ended),
                CRASHES => Err(EngineError::Failed("crashed".into())),
                _ => Ok(Progress::Playing),
            }
        }

        fn select_subsong(&mut self, subsong: u16) -> Result<(), EngineError> {
            self.1 = subsong;
            Ok(())
        }

        fn info(&self) -> TuneInfo {
            TuneInfo {
                title: self.0.to_string(),
                subsong: self.1,
                subsongs: if self.0 == ENDS_TWICE { 2 } else { 1 },
                ..TuneInfo::default()
            }
        }

        fn voices(&self) -> Voices {
            Voices::default()
        }
    }

    fn open(module: &Module, subsong: Option<u16>) -> Result<Box<dyn Engine>, EngineError> {
        match module.bytes[0] {
            WILL_NOT_OPEN => Err(EngineError::Failed("will not open".into())),
            kind => {
                let tune = Fake(kind, subsong.unwrap_or(1));
                let (subsong, subsongs) = (tune.1, tune.info().subsongs);
                if subsong > subsongs {
                    return Err(EngineError::NoSuchSubsong { subsong, subsongs });
                }
                Ok(Box::new(tune))
            }
        }
    }

    /// An app playing the first of `kinds`, with one playlist entry for each.
    /// `name` keeps tests running at the same time out of each other's files.
    fn app_playing(name: &str, kinds: &[u8]) -> App {
        let mut app = App::new(config(playlist_of(name, kinds), Browser::new(vec![])));
        app.load_selected();
        settle(&mut app);
        app
    }

    /// An app that starts with its playlist.
    fn app_starting(name: &str, kinds: &[u8], subsong: Option<u16>) -> App {
        let playlist = playlist_of(name, kinds);
        let mut app = App::new(TuiConfig {
            sequencer: sequencer(playlist, Start::Playlist(subsong)),
            ..config(Playlist::default(), Browser::new(vec![]))
        });
        app.update();
        settle(&mut app);
        app
    }

    fn playlist_of(name: &str, kinds: &[u8]) -> Playlist {
        let dir = std::env::temp_dir().join(format!("crabsid-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut playlist = Playlist::default();
        for (i, kind) in kinds.iter().enumerate() {
            let path = dir.join(i.to_string());
            std::fs::write(&path, [*kind]).unwrap();
            playlist.add(path.to_str().unwrap(), None);
        }
        playlist
    }

    fn sequencer(playlist: Playlist, start: Start) -> Sequencer {
        Sequencer::new(Player::new(Box::new(open)), playlist, FALLBACK, start)
    }

    fn config(playlist: Playlist, browser: Browser) -> TuiConfig {
        TuiConfig {
            focus_collections: playlist.is_empty(),
            playlist_row: 0,
            sequencer: sequencer(playlist, Start::Idle),
            playlist_path: PathBuf::new(),
            playlist_modified: false,
            browser,
            color_scheme: 0,
        }
    }

    /// An app in a folder with `tunes`, named after what they make the engine
    /// do. The other collection cannot be searched.
    fn app_browsing(tunes: &[&'static str]) -> App {
        let shelves = vec![
            Shelf::with_index("Shelf", tunes),
            Shelf::plain("Plain", &["0"]),
        ];
        let mut app = app_with_index(shelves);
        press(&mut app, &[KeyCode::Enter]);
        app
    }

    /// An app whose collections are ready, with one of them having an index.
    fn app_with_index(shelves: Vec<Box<dyn Collection>>) -> App {
        let mut app = App::new(config(Playlist::default(), Browser::new(shelves)));
        update_until(&mut app, |app| app.song_timeout() == Shelf::LENGTH);
        app
    }

    #[test]
    fn search_says_what_it_left_out() {
        let shelves = vec![
            Shelf::with_index("broken", &["one"]),
            Shelf::with_index("Fine", &["one"]),
        ];
        let mut app = app_with_index(shelves);
        wait_until(|| {
            app.close_popup();
            search(&mut app, "o");
            matches!(&app.popup, Popup::Error(why) if why == "Not searched: broken: broken")
        });
        assert_eq!(app.browser.view().title, "Search: o (1 found)");
    }

    /// Presses keys as someone who waits for each to have its effect.
    fn press(app: &mut App, keys: &[KeyCode]) {
        for key in keys {
            press_at_once(app, &[*key]);
            settle(app);
        }
    }

    fn press_at_once(app: &mut App, keys: &[KeyCode]) {
        for key in keys {
            assert!(handle_key(app, *key).is_none());
        }
    }

    fn update_until(app: &mut App, done: impl Fn(&App) -> bool) {
        wait_until(|| {
            app.update();
            done(app)
        });
    }

    /// Updates until nothing is left to arrive, or an error holds it up.
    fn settle(app: &mut App) {
        update_until(app, |app| {
            app.browser.loading().is_none() || app.has_error()
        });
    }

    /// One callback from the sound card.
    fn play_buffer(app: &App) {
        app.sequencer.play_buffer();
    }

    fn dismiss_error(app: &mut App) {
        assert!(matches!(app.popup, Popup::Error(_)), "no error shown");
        app.close_popup();
        dismiss_pause(app);
    }

    fn dismiss_pause(app: &mut App) {
        app.sequencer.toggle_pause();
        settle(app);
    }

    macro_rules! assert_playing {
        ($app:expr, $kind:expr) => {
            assert_eq!($app.sequencer.info().title, $kind.to_string())
        };
    }

    #[test]
    fn end_of_tune_starts_the_next() {
        let mut app = app_playing("end", &[ENDS, STEADY]);
        settle(&mut app);
        assert_playing!(app, ENDS);
        play_buffer(&app);
        settle(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn every_subsong_plays_before_the_next_tune() {
        let mut app = app_playing("subsongs", &[ENDS_TWICE, STEADY]);
        app.sequencer.skip_ahead(Duration::from_secs(100));
        play_buffer(&app);
        settle(&mut app);
        // One end must move one step, however often the display updates.
        settle(&mut app);
        assert_playing!(app, ENDS_TWICE);
        assert_eq!(app.sequencer.info().subsong, 2);
        assert!(app.sequencer.elapsed() < Duration::from_secs(100));
        play_buffer(&app);
        settle(&mut app);
        assert_playing!(app, STEADY);
    }

    // An end reported while an error is open must not be forgotten.
    #[test]
    fn end_behind_an_error_still_starts_the_next() {
        let mut app = app_playing("behind", &[ENDS, WILL_NOT_OPEN, STEADY]);
        app.browser_next();
        play_buffer(&app);
        app.load_selected();
        settle(&mut app);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn bad_entry_after_an_end_can_be_skipped() {
        let mut app = app_playing("skip", &[ENDS, WILL_NOT_OPEN, STEADY]);
        play_buffer(&app);
        settle(&mut app);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn bad_last_entry_is_tried_only_once() {
        let mut app = app_playing("last", &[ENDS, WILL_NOT_OPEN]);
        play_buffer(&app);
        settle(&mut app);
        dismiss_error(&mut app);
        assert!(matches!(app.popup, Popup::None), "tried again");
    }

    #[test]
    fn playlist_starts_by_itself_at_the_wanted_subsong() {
        let app = app_starting("starts", &[ENDS_TWICE, STEADY], Some(2));
        assert_playing!(app, ENDS_TWICE);
        assert_eq!(app.sequencer.info().subsong, 2);
        assert_eq!(app.playlist_row, 0);
    }

    #[test]
    fn missing_subsong_asked_for_is_told_and_skipped() {
        let mut app = app_starting("strict", &[ENDS_TWICE, STEADY], Some(3));
        settle(&mut app);
        assert!(matches!(&app.popup, Popup::Error(why) if why.contains("no subsong 3")));
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    // As after files on the command line.
    #[test]
    fn playlist_goes_on_from_the_file_that_plays() {
        let kinds = [CRASHES, CRASHES, ENDS, STEADY];
        let playlist = playlist_of("file", &kinds);
        let mut app = App::new(TuiConfig {
            sequencer: sequencer(playlist, Start::Playing(2)),
            playlist_row: 2,
            focus_collections: false,
            ..config(Playlist::default(), Browser::new(vec![]))
        });
        assert_eq!(app.playlist_row(), Some(2));
        press(&mut app, &[KeyCode::Tab]);
        app.sequencer.skip_ahead(FALLBACK);
        settle(&mut app);
        assert_playing!(app, STEADY);
        assert_eq!(app.playlist_row(), Some(3));
    }

    #[test]
    fn empty_playlist_starts_nothing() {
        let app = app_starting("empty", &[], None);
        assert_playing!(app, "");
    }

    // Such as a SID tune, in a build without the C64.
    #[test]
    fn bad_first_entry_at_startup_can_be_skipped() {
        let mut app = app_starting("startup", &[WILL_NOT_OPEN, STEADY], None);
        settle(&mut app);
        assert_eq!(app.playlist_row, 0);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
        assert_eq!(app.playlist_row, 1);
    }

    #[test]
    fn only_entry_failing_at_startup_leaves_the_player_idle() {
        let mut app = app_starting("startup-only", &[WILL_NOT_OPEN], None);
        dismiss_error(&mut app);
        assert!(matches!(app.popup, Popup::None));
        assert_playing!(app, "");
    }

    #[test]
    fn pause_holds_even_if_the_tune_just_ended() {
        let mut app = app_playing("pause", &[ENDS, STEADY]);
        play_buffer(&app);
        app.sequencer.toggle_pause();
        settle(&mut app);
        assert!(app.sequencer.paused());
        app.sequencer.toggle_pause();
        settle(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn crash_shows_an_error_and_pauses() {
        let mut app = app_playing("crash", &[CRASHES, STEADY]);
        play_buffer(&app);
        settle(&mut app);
        assert!(matches!(&app.popup, Popup::Error(why) if why.contains("crashed")));
        assert!(app.sequencer.paused());
        assert_playing!(app, CRASHES);
    }

    #[test]
    fn tunes_in_a_folder_play_one_after_another() {
        let mut app = app_browsing(&["1 ends", "0 steady"]);
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        assert_playing!(app, ENDS);
        play_buffer(&app);
        settle(&mut app);
        assert_playing!(app, STEADY);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 steady"));
    }

    // Invariant: no key and no frame waits for an index.
    #[test]
    fn everything_works_while_an_index_loads() {
        let gate = Gate::default();
        let shelf = Shelf::gated("stuck", &["0 a"], &gate);
        let mut app = App::new(config(Playlist::default(), Browser::new(vec![shelf])));
        press(
            &mut app,
            &[KeyCode::Char('r'), KeyCode::Enter, KeyCode::Enter],
        );
        assert_playing!(app, STEADY);
        assert_eq!(app.song_timeout(), FALLBACK);
        gate.open();
        update_until(&mut app, |app| app.song_timeout() == Shelf::LENGTH);
        assert_eq!(app.browser.view().rows, [("0 a*".into(), Kind::Tune)]);
    }

    // Lengths come from the collections, also for the tune playing at the start.
    #[test]
    fn known_song_length_moves_on() {
        let mut app = app_browsing(&["0 first", "2 second"]);
        assert_eq!(app.song_timeout(), Shelf::LENGTH);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(app.song_timeout(), Shelf::LENGTH);
        app.sequencer.skip_ahead(Shelf::LENGTH);
        settle(&mut app);
        assert_playing!(app, CRASHES);
        assert!(app.sequencer.elapsed() < Shelf::LENGTH);
    }

    #[test]
    fn bad_tune_in_a_folder_can_be_skipped() {
        let mut app = app_browsing(&["1 a", "3 b", "broken", "0 c"]);
        choose(&mut app, "1 a*");
        play_buffer(&app);
        settle(&mut app);
        dismiss_error(&mut app);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    // Invariant: no key and no frame waits for a collection.
    #[test]
    fn everything_works_while_a_tune_loads() {
        let gate = Gate::default();
        let shelf = Shelf::gated("Shelf", &["0 steady", "1 stuck"], &gate);
        let mut app = app_with_index(vec![shelf]);
        press(&mut app, &[KeyCode::Enter]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        for key in "sh?c+-1r".chars().map(KeyCode::Char) {
            press_at_once(&mut app, &[key, KeyCode::Esc]);
            press_at_once(&mut app, &[KeyCode::Up, KeyCode::Down, KeyCode::Enter]);
            app.update();
        }
        assert!(app.sequencer.source().is_none(), "did not wait");
        gate.open();
        settle(&mut app);
        assert_playing!(app, ENDS);
    }

    #[test]
    fn escape_cancels_before_it_closes_a_search() {
        let gate = Gate::default();
        let shelf = Shelf::gated("Shelf", &["0 steady", "1 stuck"], &gate);
        let mut app = app_with_index(vec![shelf]);
        search(&mut app, "stuck");
        press_at_once(&mut app, &[KeyCode::Enter, KeyCode::Esc]);
        assert!(app.browser.loading().is_none());
        assert_eq!(app.browser.view().title, "Search: stuck (1 found)");
        press(&mut app, &[KeyCode::Esc]);
        assert_eq!(app.browser.view().title, "Collections (/ to search)");
    }

    /// An app playing the first of `tunes` in a folder, where everything
    /// "stuck" waits for `gate`.
    fn app_behind(gate: &Gate, tunes: &[&'static str]) -> App {
        let shelf = Shelf::gated("Shelf", tunes, gate);
        let mut app = app_with_index(vec![shelf]);
        press(&mut app, &[KeyCode::Enter]);
        choose(&mut app, &format!("{}*", tunes[0]));
        app
    }

    /// Many frames, long enough for anything that is on its way to arrive.
    fn update_for_long(app: &mut App) {
        for _ in 0..50 {
            app.update();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    // Invariant: the end of a tune moves on once, however long that takes.
    #[test]
    fn slow_next_tune_is_not_passed_over() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 stuck", "2 z"]);
        play_buffer(&app);
        update_for_long(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://1 a"));
        gate.open();
        settle(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://2 stuck"));
    }

    #[test]
    fn slow_playlist_entry_plays_its_subsong() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "4 stuck"]);
        app.sequencer.add("Shelf://4 stuck", Some(2));
        press_at_once(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        assert_eq!(app.browser.loading(), Some("4 stuck"));
        gate.open();
        settle(&mut app);
        assert_playing!(app, ENDS_TWICE);
        assert_eq!(app.sequencer.info().subsong, 2);
    }

    #[test]
    fn next_tune_starts_behind_a_popup() {
        let mut app = app_browsing(&["1 a", "0 b"]);
        choose(&mut app, "1 a*");
        press(&mut app, &[KeyCode::Char('h')]);
        play_buffer(&app);
        settle(&mut app);
        assert_playing!(app, STEADY);
        assert!(matches!(app.popup, Popup::Help));
    }

    #[test]
    fn pause_holds_when_a_tune_arrives() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "1 stuck"]);
        press_at_once(
            &mut app,
            &[KeyCode::Down, KeyCode::Enter, KeyCode::Char(' ')],
        );
        gate.open();
        settle(&mut app);
        assert_playing!(app, ENDS);
        assert!(app.sequencer.paused());
        // But choosing a tune is asking for music.
        press(&mut app, &[KeyCode::Enter]);
        assert!(!app.sequencer.paused());
    }

    fn add_to_playlist(app: &mut App, names: &[&str]) {
        for name in names {
            let source = format!("Shelf://{name}");
            app.sequencer.add(&source, None);
        }
    }

    // Invariant: a message never takes the place of an open popup.
    macro_rules! typing_survives_tests {
        ($($name:ident: $first:expr, $keys:expr;)*) => {$(
            #[test]
            fn $name() {
                let gate = Gate::default();
                let mut app = app_behind(&gate, &[$first, "3 stuck"]);
                press_at_once(&mut app, $keys);
                press_at_once(&mut app, &[KeyCode::Char('/'), KeyCode::Char('x')]);
                play_buffer(&app);
                gate.open();
                settle(&mut app);
                assert!(matches!(&app.popup, Popup::Search(query) if query == "x"));
                press_at_once(&mut app, &[KeyCode::Esc]);
                app.update();
                assert!(app.has_error() && app.sequencer.paused());
            }
        )*};
    }

    typing_survives_tests! {
        typing_survives_a_tune_that_does_not_open: "0 a", &[KeyCode::Down, KeyCode::Enter];
        typing_survives_a_crash: "2 a", &[];
    }

    /// Ends the current tune, and gives the next one time to start.
    fn play_on(app: &mut App) {
        app.sequencer.skip_ahead(Shelf::LENGTH);
        settle(app);
    }

    // Invariant: looking around never changes what plays next.
    macro_rules! queue_order_tests {
        ($($name:ident: $keys:expr => $next:expr;)*) => {$(
            #[test]
            fn $name() {
                let tunes = ["0 a", "0 b", "0 c", "0 d", "other/0 x", "other/0 y"];
                let mut app = app_behind(&Gate::default(), &tunes);
                add_to_playlist(&mut app, &tunes[..4]);
                press(&mut app, &$keys);
                play_on(&mut app);
                let next = format!("Shelf://{}", $next);
                assert_eq!(app.sequencer.source(), Some(&*next));
            }
        )*};
    }

    queue_order_tests! {
        playlist_goes_on_wherever_the_cursor_is:
            [KeyCode::Tab, KeyCode::Enter, KeyCode::Down, KeyCode::Down] => "0 b";
        folder_goes_on_wherever_the_cursor_is: [KeyCode::Down, KeyCode::Down] => "0 b";
        folder_goes_on_after_the_user_left_it: [KeyCode::Left] => "0 b";
        playlist_continues_after_tab:
            [KeyCode::Tab, KeyCode::Down, KeyCode::Enter, KeyCode::Tab] => "0 c";
        folder_continues_after_tab:
            [KeyCode::Down, KeyCode::Enter, KeyCode::Tab] => "0 c";
        folder_continues_after_the_playlist_played:
            [KeyCode::Tab, KeyCode::Enter, KeyCode::Tab, KeyCode::Down, KeyCode::Enter,
             KeyCode::Tab] => "0 c";
    }

    #[test]
    fn looking_elsewhere_starts_nothing_after_an_only_tune() {
        let mut app = app_browsing(&["one/0 a", "two/0 b", "two/0 c"]);
        choose(&mut app, "one");
        choose(&mut app, "0 a*");
        press(&mut app, &[KeyCode::Left]);
        choose(&mut app, "two");
        for _ in 0..3 {
            play_on(&mut app);
        }
        assert_eq!(app.sequencer.source(), Some("Shelf://one/0 a"));
    }

    // "0 b" plays. Removing any entry, that one too, keeps the order of the rest.
    macro_rules! removal_tests {
        ($($name:ident: $removed:expr => $left:expr, cursor $cursor:expr, then $next:expr;)*) => {$(
            #[test]
            fn $name() {
                let tunes = ["0 a", "0 b", "0 c", "0 d"];
                let mut app = app_behind(&Gate::default(), &tunes);
                add_to_playlist(&mut app, &tunes);
                press(&mut app, &[KeyCode::Tab, KeyCode::Down, KeyCode::Enter, KeyCode::Up]);
                press(&mut app, &[KeyCode::Down; $removed]);
                press(&mut app, &[KeyCode::Backspace]);
                let entries = &app.sequencer.playlist().entries;
                let left: Vec<_> = entries.iter().map(|entry| &entry.source[8..]).collect();
                assert_eq!(left, $left);
                assert_eq!(app.playlist_row, $cursor);
                play_on(&mut app);
                let next = format!("Shelf://{}", $next);
                assert_eq!(app.sequencer.source(), Some(&*next));
            }
        )*};
    }

    removal_tests! {
        removing_an_earlier_entry: 0 => ["0 b", "0 c", "0 d"], cursor 0, then "0 c";
        removing_the_playing_entry: 1 => ["0 a", "0 c", "0 d"], cursor 1, then "0 c";
        removing_the_next_entry: 2 => ["0 a", "0 b", "0 d"], cursor 2, then "0 d";
        removing_the_last_entry: 3 => ["0 a", "0 b", "0 c"], cursor 2, then "0 c";
    }

    #[test]
    fn only_entry_can_be_removed() {
        let mut app = app_behind(&Gate::default(), &["0 a"]);
        add_to_playlist(&mut app, &["0 a"]);
        press(
            &mut app,
            &[KeyCode::Tab, KeyCode::Enter, KeyCode::Backspace],
        );
        assert!(app.sequencer.playlist().is_empty());
        play_on(&mut app);
        assert_eq!(app.browser.loading(), None);
    }

    // The user gave it up, so its turn is over too.
    #[test]
    fn cancelled_choice_of_the_next_entry_is_passed_over() {
        let gate = Gate::default();
        let tunes = ["0 a", "0 stuck", "0 c"];
        let mut app = app_behind(&gate, &tunes);
        add_to_playlist(&mut app, &tunes);
        press(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter, KeyCode::Esc]);
        play_on(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 c"));
    }

    #[test]
    fn scrolling_during_a_download_keeps_the_order() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck", "0 c", "0 d"]);
        add_to_playlist(&mut app, &["0 a", "0 stuck", "0 c", "0 d"]);
        press(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        app.sequencer.skip_ahead(Shelf::LENGTH);
        app.update();
        press_at_once(&mut app, &[KeyCode::Down]);
        gate.open();
        settle(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 stuck"));
        play_on(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 c"));
    }

    // Invariant: after a cancel, the queue goes on as before.
    #[test]
    fn cancelled_choice_does_not_move_the_queue() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 b", "0 c", "0 stuck"]);
        add_to_playlist(&mut app, &["0 a", "0 b", "0 c", "0 stuck"]);
        press(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Down]);
        press_at_once(&mut app, &[KeyCode::Enter, KeyCode::Esc]);
        play_on(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 b"));
    }

    #[test]
    fn cursor_follows_the_music_unless_moved() {
        let mut app = app_behind(&Gate::default(), &["0 a", "0 b", "0 c", "0 d"]);
        add_to_playlist(&mut app, &["0 a", "0 b", "0 c", "0 d"]);
        for focus in [BrowserFocus::Collections, BrowserFocus::Playlist] {
            app.browser_focus = focus;
            let row = |app: &App| match focus {
                BrowserFocus::Collections => app.browser.view().selected.unwrap(),
                BrowserFocus::Playlist => app.playlist_row,
            };
            press(&mut app, &[KeyCode::Enter]);
            play_on(&mut app);
            assert_eq!(row(&app), 1);
            press(&mut app, &[KeyCode::Down, KeyCode::Down]);
            play_on(&mut app);
            assert_eq!(row(&app), 3);
            assert_eq!(app.sequencer.source(), Some("Shelf://0 c"));
        }
    }

    #[test]
    fn failed_choice_does_not_stop_the_queue() {
        let mut app = app_behind(&Gate::default(), &["0 a", "0 b"]);
        add_to_playlist(&mut app, &["0 a", "0 b", "broken"]);
        press(
            &mut app,
            &[KeyCode::Tab, KeyCode::Down, KeyCode::Down, KeyCode::Enter],
        );
        dismiss_error(&mut app);
        press(&mut app, &[KeyCode::Up, KeyCode::Up]);
        app.sequencer.skip_ahead(Shelf::LENGTH);
        settle(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 b"));
    }

    #[test]
    fn broken_last_entry_is_reported_once() {
        let mut app = app_behind(&Gate::default(), &["0 a"]);
        add_to_playlist(&mut app, &["0 a", "broken"]);
        press(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        app.sequencer.skip_ahead(Shelf::LENGTH);
        settle(&mut app);
        dismiss_error(&mut app);
        app.sequencer.skip_ahead(Shelf::LENGTH);
        settle(&mut app);
        assert!(!app.has_error());
    }

    #[test]
    fn scrolling_while_an_entry_fails_does_not_stop_the_queue() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "0 z"]);
        add_to_playlist(&mut app, &["1 a", "2 stuck broken", "0 z"]);
        press(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        play_buffer(&app);
        app.update();
        press_at_once(&mut app, &[KeyCode::Down]);
        gate.open();
        settle(&mut app);
        dismiss_error(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 z"));
    }

    #[test]
    fn pause_for_an_error_ends_with_the_chosen_tune() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["2 a", "4 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        play_buffer(&app);
        app.update();
        assert!(app.has_error());
        press_at_once(&mut app, &[KeyCode::Esc]);
        gate.open();
        settle(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://4 stuck"));
        assert!(!app.sequencer.paused());
    }

    #[test]
    fn pause_that_ended_does_not_come_back_with_the_tune() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        let keys = [
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Char(' '),
            KeyCode::Char(' '),
        ];
        press_at_once(&mut app, &keys);
        gate.open();
        settle(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 stuck"));
        assert!(!app.sequencer.paused());
    }

    // Invariant: after a cancel, the music goes on as before.
    #[test]
    fn cancelling_a_choice_leaves_the_clock_alone() {
        const PLAYED: Duration = Duration::from_millis(500);
        assert!(PLAYED < Shelf::LENGTH);
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        app.sequencer.skip_ahead(PLAYED);
        press_at_once(&mut app, &[KeyCode::Esc]);
        assert!(app.sequencer.elapsed() >= PLAYED);
    }

    // The error is about a folder, but the user should have time to read it.
    #[test]
    fn open_error_holds_the_queue() {
        let mut app = app_behind(&Gate::default(), &["1 a", "broken/x", "2 z"]);
        press(&mut app, &[KeyCode::Up; 3]);
        choose(&mut app, "broken");
        assert!(app.has_error());
        play_buffer(&app);
        update_for_long(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://1 a"));
        assert_eq!(app.browser.loading(), None);
    }

    #[test]
    fn failed_refresh_is_reported() {
        let shelves = vec![Shelf::with_index("broken", &["0 a"])];
        let mut app = App::new(config(Playlist::default(), Browser::new(shelves)));
        press_at_once(&mut app, &[KeyCode::Char('r')]);
        update_until(&mut app, App::has_error);
        assert!(matches!(&app.popup, Popup::Error(why) if why == "Refresh failed: broken"));
    }

    #[test]
    fn picking_a_subsong_ends_the_pause() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        let keys = [
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Char(' '),
            KeyCode::Char('1'),
        ];
        press_at_once(&mut app, &keys);
        gate.open();
        settle(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 stuck"));
        assert!(!app.sequencer.paused());
    }

    #[test]
    fn looking_around_does_not_change_where_a_tune_is_from() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "folder/0 b"]);
        app.sequencer.add("Shelf://2 stuck broken", None);
        press_at_once(&mut app, &[KeyCode::Tab, KeyCode::Enter, KeyCode::Tab]);
        press_at_once(&mut app, &[KeyCode::Up, KeyCode::Enter]);
        play_buffer(&app);
        gate.open();
        settle(&mut app);
        dismiss_error(&mut app);
        // It was the last entry, so nothing follows.
        assert_eq!(app.sequencer.source(), Some("Shelf://1 a"));
    }

    // The failed tune was not from the playlist, which is at its end.
    #[test]
    fn failure_counts_for_the_list_it_came_from() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 stuck broken", "2 z"]);
        app.sequencer.add("Shelf://0 last", None);
        play_buffer(&app);
        app.update();
        press_at_once(&mut app, &[KeyCode::Tab]);
        gate.open();
        settle(&mut app);
        press_at_once(&mut app, &[KeyCode::Esc, KeyCode::Tab]);
        dismiss_pause(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://2 z"));
    }

    // Invariant: what arrives never takes the place of an open popup.
    #[test]
    fn news_waits_until_a_popup_is_closed() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck broken"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        press_at_once(&mut app, &[KeyCode::Char('/'), KeyCode::Char('x')]);
        gate.open();
        update_for_long(&mut app);
        assert!(matches!(&app.popup, Popup::Search(query) if query == "x"));
        press_at_once(&mut app, &[KeyCode::Esc]);
        settle(&mut app);
        assert!(matches!(&app.popup, Popup::Error(why) if why.contains("broken")));
    }

    #[test]
    fn cancelling_the_next_tune_leaves_the_player_idle() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 stuck", "2 z"]);
        play_buffer(&app);
        app.update();
        press_at_once(&mut app, &[KeyCode::Esc]);
        // Not even once the time is up.
        app.sequencer.skip_ahead(Shelf::LENGTH);
        gate.open();
        update_for_long(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://1 a"));
        assert_eq!(app.browser.loading(), None);
    }

    // Such as a tune without an end, stopped by the clock.
    #[test]
    fn cancelling_after_the_time_is_up_starts_the_clock_again() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        app.sequencer.skip_ahead(Shelf::LENGTH);
        app.update();
        press_at_once(&mut app, &[KeyCode::Esc]);
        app.update();
        assert_eq!(app.browser.loading(), None);
        assert_eq!(app.sequencer.source(), Some("Shelf://0 a"));
        assert!(app.sequencer.elapsed() < Shelf::LENGTH);
    }

    #[test]
    fn end_of_a_tune_waits_for_the_one_the_user_chose() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 b", "2 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        play_buffer(&app);
        update_for_long(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://1 a"));
        gate.open();
        settle(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://2 stuck"));
    }

    fn choose(app: &mut App, label: &str) {
        let rows = app.browser.view().rows;
        let wanted = rows.iter().position(|(row, _)| row == label).unwrap();
        press(app, &vec![KeyCode::Down; wanted]);
        press(app, &[KeyCode::Enter]);
    }

    #[test]
    fn unreadable_folder_is_reported() {
        let mut app = app_browsing(&["broken/0"]);
        press(&mut app, &[KeyCode::Enter]);
        assert!(matches!(&app.popup, Popup::Error(why) if why.contains("broken")));
        assert!(!app.sequencer.paused());
        assert_eq!(app.browser.view().title, "Shelf");
    }

    fn search(app: &mut App, query: &str) {
        press(app, &[KeyCode::Char('/')]);
        for ch in query.chars() {
            press(app, &[KeyCode::Char(ch)]);
        }
        press(app, &[KeyCode::Enter]);
    }

    #[test]
    fn search_finds_plays_and_closes() {
        let mut app = app_browsing(&["0 x", "1 qr", "1 qs"]);
        // Typed letters must not act as shortcuts, such as quitting.
        search(&mut app, "qq");
        assert_eq!(app.browser.view().title, "Search: qq (0 found)");
        press(
            &mut app,
            &[KeyCode::Char('/'), KeyCode::Char('q'), KeyCode::Char('x')],
        );
        press(
            &mut app,
            &[KeyCode::Backspace, KeyCode::Enter, KeyCode::Enter],
        );
        assert_eq!(app.browser.view().title, "Search: q (2 found)");
        play_buffer(&app);
        settle(&mut app);
        assert_eq!(app.sequencer.source(), Some("Shelf://1 qs"));
        press(&mut app, &[KeyCode::Esc]);
        assert_eq!(app.browser.view().title, "Shelf");
    }

    #[test]
    fn abandoned_or_empty_search_changes_nothing() {
        let mut app = app_browsing(&["0 x"]);
        search(&mut app, "");
        assert_eq!(app.browser.view().title, "Shelf");
        press(
            &mut app,
            &[KeyCode::Char('/'), KeyCode::Char('x'), KeyCode::Esc],
        );
        assert!(matches!(app.popup, Popup::None));
        assert_eq!(app.browser.view().title, "Shelf");
    }

    #[test]
    fn impossible_search_says_so_and_the_music_plays_on() {
        let mut app = app_browsing(&["0 x"]);
        press(
            &mut app,
            &[KeyCode::Enter, KeyCode::Left, KeyCode::Down, KeyCode::Enter],
        );
        search(&mut app, "0");
        assert!(matches!(app.popup, Popup::Error(_)));
        assert!(!app.sequencer.paused());
    }

    #[test]
    fn found_tune_can_be_added_to_the_playlist_and_played_from_there() {
        let mut app = app_browsing(&["0 x", "1 y"]);
        press(
            &mut app,
            &[
                KeyCode::Enter,
                KeyCode::Char('a'),
                KeyCode::Down,
                KeyCode::Enter,
            ],
        );
        assert_playing!(app, ENDS);
        press(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        assert_playing!(app, STEADY);
    }
}
