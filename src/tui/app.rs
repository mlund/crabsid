// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Application state and logic.

use crate::browser::Browser;
use crate::engine::{EngineError, Module};
use crate::player::{Event, Player};
use crate::playlist::Playlist;
use ratatui::widgets::ListState;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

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

/// Browser state for playlist navigation.
pub struct PlaylistBrowser {
    pub playlist: Playlist,
    pub state: ListState,
}

impl PlaylistBrowser {
    pub fn new(playlist: Playlist) -> Self {
        let mut state = ListState::default();
        if !playlist.is_empty() {
            state.select(Some(0));
        }
        Self { playlist, state }
    }

    pub fn selected_index(&self) -> usize {
        self.state.selected().unwrap_or(0)
    }

    pub fn select_next(&mut self) {
        let len = self.playlist.len();
        if len == 0 {
            return;
        }
        let i = self.selected_index();
        self.state.select(Some((i + 1).min(len - 1)));
    }

    fn is_at_end(&self) -> bool {
        self.selected_index() + 1 >= self.playlist.len()
    }

    pub fn select_prev(&mut self) {
        self.state
            .select(Some(self.selected_index().saturating_sub(1)));
    }
}

/// Voices drawn before the first tune says how many it has.
const IDLE_VOICES: usize = 3;

/// TUI application state holding the player and display data.
pub struct App {
    pub player: Player,
    pub paused: bool,
    /// The tune has ended. Remembered until another starts, since a pause or an
    /// error popup may delay moving on.
    ended: bool,
    pub vu_meter: VuMeter,
    pub voice_scopes: VoiceScopes,
    pub playlist_browser: PlaylistBrowser,
    pub playlist_path: PathBuf,
    pub browser: Browser,
    pub browser_focus: BrowserFocus,
    pub current_source: Option<String>,
    pub popup: Popup,
    pub playlist_modified: bool,
    pub color_scheme: usize,
    pub song_elapsed: Duration,
    pub song_resumed_at: Instant,
    pub song_timeout: Duration,
    pub default_timeout: Duration,
}

impl App {
    /// Creates the application, and loads the collections' indexes.
    pub fn new(config: TuiConfig) -> Self {
        let browser_focus = if config.focus_collections {
            BrowserFocus::Collections
        } else {
            BrowserFocus::Playlist
        };

        let mut app = Self {
            player: config.player,
            paused: false,
            ended: false,
            vu_meter: VuMeter::with_voice_count(IDLE_VOICES),
            voice_scopes: VoiceScopes::with_voice_count(IDLE_VOICES),
            playlist_browser: PlaylistBrowser::new(config.playlist),
            playlist_path: config.playlist_path,
            browser: config.browser,
            browser_focus,
            current_source: None,
            popup: Popup::None,
            playlist_modified: config.playlist_modified,
            color_scheme: config.color_scheme.min(SCHEMES.len().saturating_sub(1)),
            song_elapsed: Duration::ZERO,
            song_resumed_at: Instant::now(),
            song_timeout: Duration::from_secs(config.playtime_secs),
            default_timeout: Duration::from_secs(config.playtime_secs),
        };
        // No popup, which would pause the music: only a search needs to say
        // why it cannot be done.
        let _ = app.browser.prepare(false);
        app.update_song_timeout();
        if let Some(why) = config.start_error {
            app.skip_first(&why);
        }
        app
    }

    /// Reports that the first playlist entry cannot be played. The next one
    /// starts when the user has read it, as after any other tune.
    fn skip_first(&mut self, why: &str) {
        self.ended = true;
        self.show_error(format!("Skipped: {why}"));
        self.give_up_after_last();
    }

    pub fn scheme(&self) -> &ColorScheme {
        &SCHEMES[self.color_scheme]
    }

    /// Returns total elapsed play time (excludes paused time).
    pub fn song_elapsed_total(&self) -> Duration {
        if self.paused {
            self.song_elapsed
        } else {
            self.song_elapsed + self.song_resumed_at.elapsed()
        }
    }

    /// Resets the song timer for a new song/subsong.
    fn reset_song_timer(&mut self) {
        self.song_elapsed = Duration::ZERO;
        self.song_resumed_at = Instant::now();
    }

    /// Times a tune or subsong that has just started.
    fn start_song_clock(&mut self) {
        self.ended = false;
        self.update_song_timeout();
        self.reset_song_timer();
    }

    /// Looks up how long the current subsong lasts, falling back to default_timeout.
    fn update_song_timeout(&mut self) {
        let known = self.browser.song_length(self.player.info());
        self.song_timeout = known.unwrap_or(self.default_timeout);
    }

    pub fn update(&mut self) {
        let snapshot = self.player.poll();
        self.vu_meter.update(&snapshot.voices);
        self.voice_scopes.update(&snapshot.voices);
        self.paused = snapshot.paused;

        match snapshot.event {
            Some(Event::Ended) => self.ended = true,
            Some(Event::Failed(why)) => self.show_error(format!("Playback error: {why}")),
            None => {}
        }

        // An open error popup holds the queue so the message can be read.
        let held = self.paused || matches!(self.popup, Popup::Error(_));
        if !held && (self.ended || self.song_elapsed_total() >= self.song_timeout) {
            self.advance_song();
        }
    }

    /// Advances to next subsong, or next tune in the list if at last subsong.
    fn advance_song(&mut self) {
        if self.has_next_song() {
            self.next_song();
        } else {
            // Reset timer before attempting load to prevent infinite loop if all files fail
            self.reset_song_timer();
            match self.browser_focus {
                BrowserFocus::Playlist => {
                    self.playlist_browser.select_next();
                    self.load_playlist_selected();
                    self.give_up_after_last();
                }
                BrowserFocus::Collections => {
                    let next = self.browser.next_tune();
                    self.play_found(next);
                }
            }
        }
    }

    /// Forgets that the tune ended if the last entry just failed: there is
    /// nothing to move on to, and trying again would only repeat the error.
    fn give_up_after_last(&mut self) {
        let failed = matches!(self.popup, Popup::Error(_));
        if failed && self.playlist_browser.is_at_end() {
            self.ended = false;
        }
    }

    pub fn toggle_pause(&mut self) {
        // Read the clock before the state that decides whether it runs.
        let elapsed = self.song_elapsed_total();
        self.player.toggle_pause();
        self.paused = self.player.is_paused();
        self.song_elapsed = elapsed;
        self.song_resumed_at = Instant::now();
    }

    fn has_next_song(&self) -> bool {
        let tune = self.player.info();
        tune.subsong < tune.subsongs
    }

    pub fn next_song(&mut self) {
        self.goto_song(self.player.info().subsong.saturating_add(1));
    }

    pub fn prev_song(&mut self) {
        self.goto_song(self.player.info().subsong.saturating_sub(1));
    }

    /// Restarts at `song`; does nothing if the tune has no such subsong.
    pub fn goto_song(&mut self, song: u16) {
        match self.player.select_subsong(song) {
            Ok(()) => {}
            Err(EngineError::NoSuchSubsong { .. }) => return,
            Err(why) => self.show_error(format!("Init error: {why}")),
        }
        self.start_song_clock();
    }

    /// Steps the emulated hardware; pressing 's' repeatedly visits every variant.
    pub fn cycle_hardware(&mut self) {
        self.player.cycle_hardware();
    }

    pub fn toggle_browser_focus(&mut self) {
        self.browser_focus = match self.browser_focus {
            BrowserFocus::Playlist => BrowserFocus::Collections,
            BrowserFocus::Collections => BrowserFocus::Playlist,
        };
    }

    pub fn browser_next(&mut self) {
        match self.browser_focus {
            BrowserFocus::Playlist => self.playlist_browser.select_next(),
            BrowserFocus::Collections => self.browser.select_next(),
        }
    }

    pub fn browser_prev(&mut self) {
        match self.browser_focus {
            BrowserFocus::Playlist => self.playlist_browser.select_prev(),
            BrowserFocus::Collections => self.browser.select_prev(),
        }
    }

    pub fn browser_back(&mut self) {
        if self.browser_focus == BrowserFocus::Collections {
            self.browser.up();
        }
    }

    pub fn load_selected(&mut self) {
        match self.browser_focus {
            BrowserFocus::Playlist => self.load_playlist_selected(),
            BrowserFocus::Collections => {
                match self.browser.enter() {
                    // Whatever was playing is not affected.
                    Err(why) => self.notify(format!("Could not open: {why}")),
                    selected => self.play_found(selected),
                }
            }
        }
    }

    pub fn load_playlist_selected(&mut self) {
        let start_idx = self.playlist_browser.selected_index();
        let len = self.playlist_browser.playlist.len();
        if len == 0 {
            return;
        }

        for offset in 0..len {
            let idx = (start_idx + offset) % len;
            let entry = &self.playlist_browser.playlist.entries[idx];
            let subsong = entry.subsong;

            match self.browser.fetch(&entry.source) {
                Ok(module) => {
                    if self.play_module(module, subsong) {
                        self.playlist_browser.state.select(Some(idx));
                        return;
                    }
                }
                Err(e) => self.show_error(format!("Skipped: {e}")),
            }
            // Stop if error popup is showing
            if matches!(self.popup, Popup::Error(_)) {
                self.playlist_browser.state.select(Some(idx));
                return;
            }
        }
    }

    /// Plays what the browser came up with, if that was a tune.
    fn play_found(&mut self, found: io::Result<Option<Module>>) {
        match found {
            Ok(Some(module)) => {
                self.play_module(module, None);
            }
            Ok(None) => {}
            Err(why) => self.show_error(format!("Skipped: {why}")),
        }
    }

    /// Attempts to play a module. Returns false, with a popup, if it cannot.
    fn play_module(&mut self, module: Module, subsong: Option<u16>) -> bool {
        if let Err(why) = self.player.play_from_playlist(&module, subsong) {
            self.show_error(format!("Skipped: {why}"));
            return false;
        }
        self.start_song_clock();
        self.current_source = Some(module.source);
        true
    }

    pub fn add_current_to_playlist(&mut self) {
        let Some(source) = &self.current_source else {
            return;
        };
        let subsong = Some(self.player.info().subsong);
        self.playlist_browser.playlist.add(source, subsong);
        self.playlist_modified = true;
    }

    pub fn remove_from_playlist(&mut self) {
        if self.browser_focus != BrowserFocus::Playlist {
            return;
        }
        let idx = self.playlist_browser.selected_index();
        self.playlist_browser.playlist.remove(idx);

        let len = self.playlist_browser.playlist.len();
        if len > 0 && idx >= len {
            self.playlist_browser.state.select(Some(len - 1));
        }
        self.playlist_modified = true;
    }

    pub fn save_playlist(&self) {
        if let Err(e) = self.playlist_browser.playlist.save(&self.playlist_path) {
            eprintln!("Failed to save playlist: {e}");
        }
    }

    /// Renews the collections' indexes, such as titles and song lengths.
    pub fn refresh_collections(&mut self) {
        if let Err(why) = self.browser.prepare(true) {
            self.notify(format!("Refresh failed: {why}"));
        }
        self.update_song_timeout();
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
        // Pause playback so user can read the error
        if !self.player.is_paused() {
            self.toggle_pause();
        }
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
    use crate::collection::testing::Shelf;
    use crate::engine::{Engine, Frame, Progress, TuneInfo, Voices};
    use crossterm::event::KeyCode;

    /// What a file's first byte makes the fake engine do.
    const STEADY: u8 = b'0';
    const ENDS: u8 = b'1';
    const CRASHES: u8 = b'2';
    const WILL_NOT_OPEN: u8 = b'3';

    const ENDS_TWICE: u8 = b'4';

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

    fn open(module: &Module) -> Result<Box<dyn Engine>, EngineError> {
        match module.bytes[0] {
            WILL_NOT_OPEN => Err(EngineError::Failed("will not open".into())),
            kind => Ok(Box::new(Fake(kind, 1))),
        }
    }

    /// An app playing the first of `kinds`, with one playlist entry for each.
    /// `name` keeps tests running at the same time out of each other's files.
    fn app_playing(name: &str, kinds: &[u8]) -> App {
        let mut app = App::new(config(playlist_of(name, kinds), Browser::new(vec![])));
        app.load_selected();
        app
    }

    /// An app whose first playlist entry could not be started.
    fn app_failing_to_start(name: &str, kinds: &[u8]) -> App {
        let config = config(playlist_of(name, kinds), Browser::new(vec![]));
        App::new(TuiConfig {
            start_error: Some("not supported".into()),
            ..config
        })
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

    fn config(playlist: Playlist, browser: Browser) -> TuiConfig {
        TuiConfig {
            player: Player::new(Box::new(|module, _| open(module))),
            focus_collections: playlist.is_empty(),
            start_error: None,
            playlist,
            playlist_path: PathBuf::new(),
            playlist_modified: false,
            browser,
            playtime_secs: 180,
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
        let mut app = App::new(config(Playlist::default(), Browser::new(shelves)));
        app.load_selected();
        app
    }

    #[test]
    fn search_says_what_it_left_out() {
        let shelves = vec![
            Shelf::with_index("broken", &["one"]),
            Shelf::with_index("Fine", &["one"]),
        ];
        let mut app = App::new(config(Playlist::default(), Browser::new(shelves)));
        press(
            &mut app,
            &[KeyCode::Char('/'), KeyCode::Char('o'), KeyCode::Enter],
        );
        let Popup::Error(message) = &app.popup else {
            panic!("no message");
        };
        assert_eq!(message, "Not searched: broken: broken");
        assert_eq!(app.browser.view().title, "Search: o (1 found)");
    }

    fn press(app: &mut App, keys: &[KeyCode]) {
        for key in keys {
            assert!(handle_key(app, *key).is_none());
        }
    }

    /// One callback from the sound card.
    fn play_buffer(app: &App) {
        app.player.audio_source()(&mut [[0.0; 2]]);
    }

    fn dismiss_error(app: &mut App) {
        assert!(matches!(app.popup, Popup::Error(_)), "no error shown");
        app.close_popup();
        app.toggle_pause();
        app.update();
    }

    macro_rules! assert_playing {
        ($app:expr, $kind:expr) => {
            assert_eq!($app.player.info().title, $kind.to_string())
        };
    }

    #[test]
    fn end_of_tune_starts_the_next() {
        let mut app = app_playing("end", &[ENDS, STEADY]);
        app.update();
        assert_playing!(app, ENDS);
        play_buffer(&app);
        app.update();
        assert_playing!(app, STEADY);
    }

    #[test]
    fn every_subsong_plays_before_the_next_tune() {
        let mut app = app_playing("subsongs", &[ENDS_TWICE, STEADY]);
        app.song_elapsed = Duration::from_secs(100);
        play_buffer(&app);
        app.update();
        // One end must move one step, however often the display updates.
        app.update();
        assert_playing!(app, ENDS_TWICE);
        assert_eq!(app.player.info().subsong, 2);
        assert!(app.song_elapsed_total() < Duration::from_secs(100));
        play_buffer(&app);
        app.update();
        assert_playing!(app, STEADY);
    }

    // An end reported while an error is open must not be forgotten.
    #[test]
    fn end_behind_an_error_still_starts_the_next() {
        let mut app = app_playing("behind", &[ENDS, WILL_NOT_OPEN, STEADY]);
        app.browser_next();
        play_buffer(&app);
        app.load_selected();
        app.update();
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn bad_entry_after_an_end_can_be_skipped() {
        let mut app = app_playing("skip", &[ENDS, WILL_NOT_OPEN, STEADY]);
        play_buffer(&app);
        app.update();
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn bad_last_entry_is_tried_only_once() {
        let mut app = app_playing("last", &[ENDS, WILL_NOT_OPEN]);
        play_buffer(&app);
        app.update();
        dismiss_error(&mut app);
        assert!(matches!(app.popup, Popup::None), "tried again");
    }

    // Such as a SID tune, in a build without the C64.
    #[test]
    fn bad_first_entry_at_startup_can_be_skipped() {
        let mut app = app_failing_to_start("startup", &[WILL_NOT_OPEN, STEADY]);
        app.update();
        assert_eq!(app.playlist_browser.selected_index(), 0);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
        assert_eq!(app.playlist_browser.selected_index(), 1);
    }

    #[test]
    fn only_entry_failing_at_startup_leaves_the_player_idle() {
        let mut app = app_failing_to_start("startup-only", &[WILL_NOT_OPEN]);
        dismiss_error(&mut app);
        assert!(matches!(app.popup, Popup::None));
        assert_playing!(app, "");
    }

    #[test]
    fn pause_holds_even_if_the_tune_just_ended() {
        let mut app = app_playing("pause", &[ENDS, STEADY]);
        play_buffer(&app);
        app.toggle_pause();
        app.update();
        assert!(app.player.is_paused());
        app.toggle_pause();
        app.update();
        assert_playing!(app, STEADY);
    }

    #[test]
    fn crash_shows_an_error_and_pauses() {
        let mut app = app_playing("crash", &[CRASHES, STEADY]);
        play_buffer(&app);
        app.update();
        assert!(matches!(&app.popup, Popup::Error(why) if why.contains("crashed")));
        assert!(app.paused && app.player.is_paused());
        assert_playing!(app, CRASHES);
    }

    #[test]
    fn tunes_in_a_folder_play_one_after_another() {
        let mut app = app_browsing(&["1 ends", "0 steady"]);
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        assert_playing!(app, ENDS);
        play_buffer(&app);
        app.update();
        assert_playing!(app, STEADY);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 steady"));
    }

    // Lengths come from the collections, also for the tune playing at the start.
    #[test]
    fn known_song_length_moves_on() {
        let mut app = app_browsing(&["0 first", "2 second"]);
        assert_eq!(app.song_timeout, Shelf::LENGTH);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(app.song_timeout, Shelf::LENGTH);
        app.song_elapsed = Shelf::LENGTH;
        app.update();
        assert_playing!(app, CRASHES);
        assert!(app.song_elapsed_total() < Shelf::LENGTH);
    }

    #[test]
    fn bad_tune_in_a_folder_can_be_skipped() {
        let mut app = app_browsing(&["1 a", "3 b", "broken", "0 c"]);
        choose(&mut app, "1 a*");
        play_buffer(&app);
        app.update();
        dismiss_error(&mut app);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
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
        assert!(!app.player.is_paused());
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
        app.update();
        assert_eq!(app.current_source.as_deref(), Some("Shelf://1 qs"));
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
        assert!(!app.player.is_paused());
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
