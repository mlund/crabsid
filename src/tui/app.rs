// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Application state and logic.

use crate::engine::{EngineError, Module};
use crate::hvsc::{HvscBrowser, HvscEntry};
use crate::player::{Event, Player};
use crate::playlist::{Playlist, extract_filename};
use ratatui::widgets::ListState;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::TuiConfig;
use super::theme::{ColorScheme, SCHEMES};
use super::widgets::{VoiceScopes, VuMeter};

/// Which browser panel has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserFocus {
    Playlist,
    Hvsc,
}

/// Popup dialog state.
#[derive(Debug, Clone)]
pub enum Popup {
    None,
    Help,
    Error(String),
    SaveConfirm,
    HvscSearch,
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
    pub hvsc_browser: HvscBrowser,
    pub browser_focus: BrowserFocus,
    pub current_source: Option<String>,
    pub popup: Popup,
    pub playlist_modified: bool,
    pub color_scheme: usize,
    pub hvsc_search: Option<String>,
    pub hvsc_search_results: Vec<String>,
    pub hvsc_search_index: usize,
    pub song_elapsed: Duration,
    pub song_resumed_at: Instant,
    pub song_timeout: Duration,
    pub default_timeout: Duration,
}

impl App {
    /// Creates the application with all components.
    pub fn new(config: TuiConfig<'_>) -> Self {
        let mut app = Self::offline(config);
        app.hvsc_browser.load_stil();
        app
    }

    /// The application without the song databases, which are downloaded.
    fn offline(config: TuiConfig<'_>) -> Self {
        let browser_focus = if config.focus_hvsc {
            BrowserFocus::Hvsc
        } else {
            BrowserFocus::Playlist
        };

        Self {
            player: config.player,
            paused: false,
            ended: false,
            vu_meter: VuMeter::with_voice_count(IDLE_VOICES),
            voice_scopes: VoiceScopes::with_voice_count(IDLE_VOICES),
            playlist_browser: PlaylistBrowser::new(config.playlist),
            playlist_path: config.playlist_path,
            hvsc_browser: HvscBrowser::new(config.hvsc_url),
            browser_focus,
            current_source: None,
            popup: Popup::None,
            playlist_modified: config.playlist_modified,
            color_scheme: config.color_scheme.min(SCHEMES.len().saturating_sub(1)),
            hvsc_search: None,
            hvsc_search_results: Vec::new(),
            hvsc_search_index: 0,
            song_elapsed: Duration::ZERO,
            song_resumed_at: Instant::now(),
            song_timeout: Duration::from_secs(config.playtime_secs),
            default_timeout: Duration::from_secs(config.playtime_secs),
        }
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
        let tune = self.player.info();
        let known = tune
            .md5
            .as_ref()
            .and_then(|md5| self.hvsc_browser.song_duration(md5, tune.subsong));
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

    /// Advances to next subsong, or next playlist/HVSC entry if at last subsong.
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
                BrowserFocus::Hvsc => {
                    if !self.hvsc_search_results.is_empty() {
                        self.try_next_hvsc_search_result();
                    } else {
                        self.try_next_hvsc_file();
                    }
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
            BrowserFocus::Playlist => BrowserFocus::Hvsc,
            BrowserFocus::Hvsc => BrowserFocus::Playlist,
        };
    }

    pub fn browser_next(&mut self) {
        match self.browser_focus {
            BrowserFocus::Playlist => self.playlist_browser.select_next(),
            BrowserFocus::Hvsc => self.hvsc_browser.select_next(),
        }
    }

    pub fn browser_prev(&mut self) {
        match self.browser_focus {
            BrowserFocus::Playlist => self.playlist_browser.select_prev(),
            BrowserFocus::Hvsc => self.hvsc_browser.select_prev(),
        }
    }

    pub fn browser_back(&mut self) {
        if self.browser_focus == BrowserFocus::Hvsc {
            self.hvsc_browser.go_up();
        }
    }

    pub fn load_selected(&mut self) {
        match self.browser_focus {
            BrowserFocus::Playlist => self.load_playlist_selected(),
            BrowserFocus::Hvsc => self.load_hvsc_selected(),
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
            let source = entry.source.clone();
            let subsong = entry.subsong;

            match entry.load() {
                Ok(module) => {
                    if self.play_module(&module, subsong, source) {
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

    fn load_hvsc_selected(&mut self) {
        let Some(entry) = self.hvsc_browser.enter() else {
            return;
        };

        let source = entry.url(&self.hvsc_browser.base_url);
        match entry.load(&self.hvsc_browser.base_url) {
            Ok(module) => {
                self.play_module(&module, None, source);
            }
            Err(e) => {
                self.show_error(format!("Skipped: {e}"));
            }
        }
    }

    fn try_next_hvsc_file(&mut self) {
        let start = self.hvsc_browser.selected;
        let len = self.hvsc_browser.entries.len();
        let base_url = self.hvsc_browser.base_url.clone();

        for offset in 1..len {
            let idx = (start + offset) % len;
            let entry = &self.hvsc_browser.entries[idx];

            if entry.is_dir {
                continue;
            }

            self.hvsc_browser.selected = idx;
            let source = entry.url(&base_url);
            match entry.load(&base_url) {
                Ok(module) => {
                    if self.play_module(&module, None, source) {
                        return;
                    }
                }
                Err(e) => self.show_error(format!("Skipped: {e}")),
            }
            // Stop if error popup is showing
            if matches!(self.popup, Popup::Error(_)) {
                return;
            }
        }
    }

    /// Attempts to play a module. Returns false, with a popup, if it cannot.
    fn play_module(&mut self, module: &Module, subsong: Option<u16>, source: String) -> bool {
        if let Err(why) = self.player.play_from_playlist(module, subsong) {
            self.show_error(format!("Skipped: {why}"));
            return false;
        }
        self.start_song_clock();
        self.current_source = Some(source);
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

    // HVSC methods
    pub fn refresh_hvsc_cache(&mut self) {
        self.hvsc_browser.refresh_cache();
    }

    pub fn start_hvsc_search(&mut self) {
        if self.browser_focus == BrowserFocus::Hvsc {
            self.hvsc_search = Some(String::new());
            self.hvsc_search_results.clear();
            self.hvsc_search_index = 0;
            self.popup = Popup::HvscSearch;
        }
    }

    pub fn cancel_hvsc_search(&mut self) {
        self.hvsc_search = None;
        self.hvsc_search_results.clear();
    }

    pub fn hvsc_search_input(&mut self, ch: char) {
        if let Some(ref mut query) = self.hvsc_search {
            query.push(ch);
        }
    }

    pub fn hvsc_search_backspace(&mut self) {
        if let Some(ref mut query) = self.hvsc_search {
            query.pop();
        }
    }

    pub fn update_search_results(&mut self) {
        let query = match &self.hvsc_search {
            Some(q) if !q.is_empty() => q.clone(),
            _ => {
                self.hvsc_search_results.clear();
                return;
            }
        };

        if let Some(ref stil) = self.hvsc_browser.stil {
            self.hvsc_search_results = stil.search(&query).into_iter().map(String::from).collect();
            self.hvsc_search_results.sort();
            self.hvsc_search_results.truncate(100);
            self.hvsc_search_index = 0;
        }
    }

    pub fn hvsc_search_next(&mut self) {
        if !self.hvsc_search_results.is_empty() {
            self.hvsc_search_index = (self.hvsc_search_index + 1) % self.hvsc_search_results.len();
        }
    }

    pub fn hvsc_search_prev(&mut self) {
        if !self.hvsc_search_results.is_empty() {
            self.hvsc_search_index = self
                .hvsc_search_index
                .checked_sub(1)
                .unwrap_or(self.hvsc_search_results.len() - 1);
        }
    }

    pub fn hvsc_search_select(&mut self) {
        self.try_load_hvsc_search_result(0);
    }

    fn try_next_hvsc_search_result(&mut self) {
        self.try_load_hvsc_search_result(1);
    }

    /// Tries to load a search result starting from current index + offset.
    fn try_load_hvsc_search_result(&mut self, start_offset: usize) {
        let start = self.hvsc_search_index;
        let len = self.hvsc_search_results.len();
        if len == 0 {
            return;
        }

        for offset in start_offset..len {
            let idx = (start + offset) % len;
            let path = &self.hvsc_search_results[idx];
            let entry = HvscEntry {
                name: extract_filename(path),
                path: path.clone(),
                is_dir: false,
            };
            let source = entry.url(&self.hvsc_browser.base_url);

            match entry.load(&self.hvsc_browser.base_url) {
                Ok(module) => {
                    if self.play_module(&module, None, source) {
                        self.hvsc_search_index = idx;
                        return;
                    }
                }
                Err(e) => self.show_error(format!("Skipped: {e}")),
            }
            // Stop if error popup is showing
            if matches!(self.popup, Popup::Error(_)) {
                self.hvsc_search_index = idx;
                return;
            }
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

    pub fn show_error(&mut self, msg: String) {
        self.popup = Popup::Error(msg);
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
    use super::*;
    use crate::engine::{Engine, Frame, Progress, TuneInfo, Voices};

    /// What a file's only byte makes the fake engine do.
    const STEADY: u8 = 0;
    const ENDS: u8 = 1;
    const CRASHES: u8 = 2;
    const WILL_NOT_OPEN: u8 = 3;

    const ENDS_TWICE: u8 = 4;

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
        let dir = std::env::temp_dir().join(format!("crabsid-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut playlist = Playlist::default();
        for (i, kind) in kinds.iter().enumerate() {
            let path = dir.join(i.to_string());
            std::fs::write(&path, [*kind]).unwrap();
            playlist.add(path.to_str().unwrap(), None);
        }
        let mut app = App::offline(TuiConfig {
            player: Player::new(Box::new(|module, _| open(module))),
            playlist,
            playlist_path: PathBuf::new(),
            focus_hvsc: false,
            playlist_modified: false,
            hvsc_url: "",
            playtime_secs: 180,
            color_scheme: 0,
        });
        app.load_selected();
        app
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
}
