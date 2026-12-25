// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Application state and logic.

use crate::browser::{Browser, News, Origin, Trouble, Turn};
use crate::collection::Kind;
use crate::engine::{EngineError, Module};
use crate::player::{Event, Player};
use crate::playlist::{Playlist, PlaylistEntry};
use ratatui::widgets::ListState;
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::theme::{ColorScheme, SCHEMES};
use super::widgets::{VoiceScopes, VuMeter};
use super::{Start, TuiConfig};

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
    /// The entry to play next, apart from the selected one: looking around must
    /// not change the order. None until something has played from here.
    next: Option<usize>,
    /// The entry the user chose, until it arrives. If it never does, the queue
    /// goes on as before.
    chosen: Option<usize>,
}

impl PlaylistBrowser {
    pub fn new(playlist: Playlist) -> Self {
        let mut state = ListState::default();
        if !playlist.is_empty() {
            state.select(Some(0));
        }
        Self {
            playlist,
            state,
            next: None,
            chosen: None,
        }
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

    /// The entry to play next; the last one repeats.
    fn upcoming(&self) -> usize {
        let next = self.next.unwrap_or_else(|| self.selected_index() + 1);
        next.min(self.playlist.len().saturating_sub(1))
    }

    /// Takes the selected entry out of turn.
    fn choose(&mut self) -> Option<(&PlaylistEntry, Turn)> {
        let index = self.selected_index();
        self.chosen = Some(index);
        if self.next == Some(index) {
            self.next = Some(index + 1);
        }
        self.entry(index)
    }

    /// Takes the entry whose turn it is. The selection follows, unless the user
    /// has moved it.
    fn advance(&mut self) -> Option<(&PlaylistEntry, Turn)> {
        let index = self.upcoming();
        if self.selected_index() + 1 == index {
            self.state.select(Some(index));
        }
        self.chosen = None;
        self.next = Some(index + 1);
        self.entry(index)
    }

    fn entry(&self, index: usize) -> Option<(&PlaylistEntry, Turn)> {
        let entry = self.playlist.entries.get(index)?;
        let turn = Turn {
            subsong: entry.subsong,
            is_last: self.upcoming() == index,
        };
        Some((entry, turn))
    }

    /// Notes that the entry taken last is here.
    const fn arrived(&mut self) {
        if let Some(index) = self.chosen.take() {
            self.next = Some(index + 1);
        }
    }

    fn remove_selected(&mut self) {
        let index = self.selected_index();
        self.playlist.remove(index);
        let len = self.playlist.len();
        if len > 0 && index >= len {
            self.state.select(Some(len - 1));
        }
        for place in [&mut self.next, &mut self.chosen].into_iter().flatten() {
            if index < *place {
                *place -= 1;
            }
        }
    }

    pub fn select_prev(&mut self) {
        self.state
            .select(Some(self.selected_index().saturating_sub(1)));
    }
}

/// How far the current tune is. The end is remembered until another starts, since
/// a pause, a download or an error popup may delay moving on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Playing,
    Ended,
    /// Nothing follows, unless the user asks for it.
    Stopped,
}

enum Untold {
    Trouble(Trouble),
    /// The current tune broke off.
    Crash(String),
}

/// Voices drawn before the first tune says how many it has.
const IDLE_VOICES: usize = 3;

/// TUI application state holding the player and display data.
pub struct App {
    pub player: Player,
    pub paused: bool,
    stage: Stage,
    /// Whether the user paused after asking for that tune.
    keep_paused: bool,
    /// What has to be told once no popup is open.
    untold: VecDeque<Untold>,
    pub vu_meter: VuMeter,
    pub voice_scopes: VoiceScopes,
    pub playlist_browser: PlaylistBrowser,
    pub playlist_path: PathBuf,
    pub browser: Browser,
    pub browser_focus: BrowserFocus,
    /// The panel whose tunes play on, wherever the user looks.
    playing_from: BrowserFocus,
    pub current_source: Option<String>,
    pub popup: Popup,
    pub playlist_modified: bool,
    pub color_scheme: usize,
    pub song_elapsed: Duration,
    pub song_resumed_at: Instant,
    pub default_timeout: Duration,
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
            player: config.player,
            paused: false,
            stage: Stage::Playing,
            keep_paused: false,
            untold: VecDeque::new(),
            vu_meter: VuMeter::with_voice_count(IDLE_VOICES),
            voice_scopes: VoiceScopes::with_voice_count(IDLE_VOICES),
            playlist_browser: PlaylistBrowser::new(config.playlist),
            playlist_path: config.playlist_path,
            browser: config.browser,
            browser_focus,
            playing_from: browser_focus,
            current_source: None,
            popup: Popup::None,
            playlist_modified: config.playlist_modified,
            color_scheme: config.color_scheme.min(SCHEMES.len().saturating_sub(1)),
            song_elapsed: Duration::ZERO,
            song_resumed_at: Instant::now(),
            default_timeout: Duration::from_secs(config.playtime_secs),
        };
        app.browser.prepare(false);
        if let Start::Playlist(subsong) = config.start {
            app.start_playlist(subsong);
        }
        app
    }

    /// Starts with the first entry, as if another tune had just ended: if it
    /// cannot be played, the next one is.
    fn start_playlist(&mut self, subsong: Option<u16>) {
        self.playlist_browser.next = Some(0);
        self.playing_from = BrowserFocus::Playlist;
        if let Some((entry, mut turn)) = self.playlist_browser.advance() {
            turn.subsong = subsong.or(turn.subsong);
            self.stage = Stage::Ended;
            self.browser.load(&entry.source, turn);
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
        self.stage = Stage::Playing;
        self.reset_song_timer();
    }

    /// How long the current subsong may play, whenever its length gets known.
    pub fn song_timeout(&self) -> Duration {
        let known = self.browser.song_length(self.player.info());
        known.unwrap_or(self.default_timeout)
    }

    pub fn update(&mut self) {
        let snapshot = self.player.poll();
        self.vu_meter.update(&snapshot.voices);
        self.voice_scopes.update(&snapshot.voices);
        self.paused = snapshot.paused;

        match snapshot.event {
            Some(Event::Ended) => self.stage = Stage::Ended,
            Some(Event::Failed(why)) => self.untold.push_back(Untold::Crash(why)),
            None => {}
        }

        self.receive_news();

        // An error, open or yet to be told, holds the queue so it can be read.
        let held = self.paused || self.has_error() || !self.untold.is_empty();
        if !held && self.is_over() {
            self.advance_song();
        }
    }

    const fn has_error(&self) -> bool {
        matches!(self.popup, Popup::Error(_))
    }

    fn is_over(&self) -> bool {
        match self.stage {
            Stage::Playing => self.song_elapsed_total() >= self.song_timeout(),
            Stage::Ended => true,
            Stage::Stopped => false,
        }
    }

    /// Acts on what the browser came up with. Music starts behind any popup but
    /// an error; whatever needs a popup waits until there is none.
    fn receive_news(&mut self) {
        if self.has_error() {
            return;
        }
        match self.browser.poll() {
            Some(News::Tune(module, origin)) => self.play_module(module, origin),
            Some(News::Trouble(trouble)) => self.untold.push_back(Untold::Trouble(trouble)),
            None => {}
        }
        if matches!(self.popup, Popup::None)
            && let Some(untold) = self.untold.pop_front()
        {
            self.tell(untold);
        }
    }

    fn tell(&mut self, untold: Untold) {
        match untold {
            Untold::Crash(why) => self.show_error(format!("Playback error: {why}")),
            Untold::Trouble(Trouble::Skipped(why, origin)) => self.skip(&why, origin),
            Untold::Trouble(Trouble::Problem(why)) => self.notify(why),
        }
    }

    /// Reports a tune that cannot be played. The next one starts when the user
    /// has read it.
    fn skip(&mut self, why: &io::Error, origin: Origin) {
        self.show_error(format!("Skipped: {why}"));
        // After the last entry there is nothing to move on to, and trying again
        // would only repeat the error.
        let was_last = matches!(origin, Origin::Playlist(turn) if turn.is_last);
        if was_last && self.is_over() {
            self.stage = Stage::Stopped;
        }
    }

    /// Advances to next subsong, or next tune in the list if at last subsong.
    fn advance_song(&mut self) {
        if self.has_next_song() {
            self.next_song();
            return;
        }
        // Either the next one already, or one that the user would rather have.
        if self.browser.is_tune_coming() {
            return;
        }
        // Once, even if the next tune fails.
        self.reset_song_timer();
        match self.playing_from {
            BrowserFocus::Playlist => {
                if let Some((entry, turn)) = self.playlist_browser.advance() {
                    self.browser.load(&entry.source, turn);
                }
            }
            BrowserFocus::Collections => self.browser.next_tune(),
        }
        if self.browser.is_tune_coming() {
            self.stage = Stage::Ended;
        }
    }

    pub fn toggle_pause(&mut self) {
        self.flip_pause();
        self.keep_paused = self.paused && self.browser.is_tune_coming();
    }

    fn flip_pause(&mut self) {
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
            // Asking for music, like choosing a tune.
            Ok(()) => self.keep_paused = false,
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

    /// Stops the loading, if there is any, or else closes the search.
    pub fn cancel(&mut self) {
        match self.browser.cancel() {
            Some(Kind::Tune) => self.stay_with_this_tune(),
            Some(Kind::Folder) => {}
            None => self.browser.close_search(),
        }
    }

    /// Keeps the next one from loading right away again.
    fn stay_with_this_tune(&mut self) {
        match self.stage {
            // The user gave up a choice, so the queue goes on as before.
            Stage::Playing if self.is_over() => self.reset_song_timer(),
            Stage::Ended => self.stage = Stage::Stopped,
            _ => {}
        }
    }

    pub fn load_selected(&mut self) {
        let opened = match self.browser_focus {
            BrowserFocus::Playlist => {
                if let Some((entry, turn)) = self.playlist_browser.choose() {
                    self.browser.load(&entry.source, turn);
                }
                Some(Kind::Tune)
            }
            BrowserFocus::Collections => self.browser.enter(),
        };
        // Choosing a tune is asking for music.
        self.keep_paused &= opened != Some(Kind::Tune);
    }

    fn play_module(&mut self, module: Module, origin: Origin) {
        let (panel, subsong) = match origin {
            Origin::Playlist(turn) => {
                self.playlist_browser.arrived();
                (BrowserFocus::Playlist, turn.subsong)
            }
            Origin::Chosen | Origin::Next => (BrowserFocus::Collections, None),
        };
        self.playing_from = panel;
        if let Err(why) = self.player.play_from_playlist(&module, subsong) {
            let trouble = Trouble::Skipped(io::Error::other(why.to_string()), origin);
            self.untold.push_back(Untold::Trouble(trouble));
            return;
        }
        self.start_song_clock();
        self.current_source = Some(module.source);
        if self.keep_paused {
            self.flip_pause();
        }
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
        self.playlist_browser.remove_selected();
        self.playlist_modified = true;
    }

    pub fn save_playlist(&self) {
        if let Err(e) = self.playlist_browser.playlist.save(&self.playlist_path) {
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
        // Pause playback so user can read the error
        if !self.player.is_paused() {
            self.flip_pause();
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
    use crate::collection::Collection;
    use crate::collection::testing::{Gate, Shelf, wait_until};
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

    fn open(module: &Module, subsong: Option<u16>) -> Result<Box<dyn Engine>, EngineError> {
        match module.bytes[0] {
            WILL_NOT_OPEN => Err(EngineError::Failed("will not open".into())),
            kind => Ok(Box::new(Fake(kind, subsong.unwrap_or(1)))),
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
        let config = config(playlist_of(name, kinds), Browser::new(vec![]));
        let mut app = App::new(TuiConfig {
            start: Start::Playlist(subsong),
            ..config
        });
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

    fn config(playlist: Playlist, browser: Browser) -> TuiConfig {
        TuiConfig {
            player: Player::new(Box::new(open)),
            focus_collections: playlist.is_empty(),
            start: Start::AsIs,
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
        app.player.audio_source()(&mut [[0.0; 2]]);
    }

    fn dismiss_error(app: &mut App) {
        assert!(matches!(app.popup, Popup::Error(_)), "no error shown");
        app.close_popup();
        dismiss_pause(app);
    }

    fn dismiss_pause(app: &mut App) {
        app.toggle_pause();
        settle(app);
    }

    macro_rules! assert_playing {
        ($app:expr, $kind:expr) => {
            assert_eq!($app.player.info().title, $kind.to_string())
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
        app.song_elapsed = Duration::from_secs(100);
        play_buffer(&app);
        settle(&mut app);
        // One end must move one step, however often the display updates.
        settle(&mut app);
        assert_playing!(app, ENDS_TWICE);
        assert_eq!(app.player.info().subsong, 2);
        assert!(app.song_elapsed_total() < Duration::from_secs(100));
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
        assert_eq!(app.player.info().subsong, 2);
        assert_eq!(app.playlist_browser.selected_index(), 0);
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
        assert_eq!(app.playlist_browser.selected_index(), 0);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
        assert_eq!(app.playlist_browser.selected_index(), 1);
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
        app.toggle_pause();
        settle(&mut app);
        assert!(app.player.is_paused());
        app.toggle_pause();
        settle(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn crash_shows_an_error_and_pauses() {
        let mut app = app_playing("crash", &[CRASHES, STEADY]);
        play_buffer(&app);
        settle(&mut app);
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
        settle(&mut app);
        assert_playing!(app, STEADY);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 steady"));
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
        assert_eq!(app.song_timeout(), Duration::from_secs(180));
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
        app.song_elapsed = Shelf::LENGTH;
        settle(&mut app);
        assert_playing!(app, CRASHES);
        assert!(app.song_elapsed_total() < Shelf::LENGTH);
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
        assert!(app.current_source.is_none(), "did not wait");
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
        assert_eq!(app.current_source.as_deref(), Some("Shelf://1 a"));
        gate.open();
        settle(&mut app);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://2 stuck"));
    }

    #[test]
    fn slow_playlist_entry_plays_its_subsong() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "4 stuck"]);
        let playlist = &mut app.playlist_browser.playlist;
        playlist.add("Shelf://4 stuck", Some(2));
        press_at_once(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        assert_eq!(app.browser.loading(), Some("4 stuck"));
        gate.open();
        settle(&mut app);
        assert_playing!(app, ENDS_TWICE);
        assert_eq!(app.player.info().subsong, 2);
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
        assert!(app.player.is_paused());
        // But choosing a tune is asking for music.
        press(&mut app, &[KeyCode::Enter]);
        assert!(!app.player.is_paused());
    }

    fn add_to_playlist(app: &mut App, names: &[&str]) {
        for name in names {
            let source = format!("Shelf://{name}");
            app.playlist_browser.playlist.add(&source, None);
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
                assert!(app.has_error() && app.player.is_paused());
            }
        )*};
    }

    typing_survives_tests! {
        typing_survives_a_tune_that_does_not_open: "0 a", &[KeyCode::Down, KeyCode::Enter];
        typing_survives_a_crash: "2 a", &[];
    }

    /// Ends the current tune, and gives the next one time to start.
    fn play_on(app: &mut App) {
        app.song_elapsed = Shelf::LENGTH;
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
                assert_eq!(app.current_source, Some(next));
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

    // As after a start with files on the command line.
    #[test]
    fn playlist_continues_after_tab_when_a_file_plays_already() {
        let mut playlist = Playlist::default();
        for tune in ["0 a", "0 b"] {
            playlist.add(&format!("Shelf://{tune}"), None);
        }
        let shelf = Shelf::with_index("Shelf", &["0 a", "0 b"]);
        let mut app = App::new(config(playlist, Browser::new(vec![shelf])));
        update_until(&mut app, |app| app.song_timeout() == Shelf::LENGTH);
        press(&mut app, &[KeyCode::Tab]);
        play_on(&mut app);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 b"));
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
        assert_eq!(app.current_source.as_deref(), Some("Shelf://one/0 a"));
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
                let entries = &app.playlist_browser.playlist.entries;
                let left: Vec<_> = entries.iter().map(|entry| &entry.source[8..]).collect();
                assert_eq!(left, $left);
                assert_eq!(app.playlist_browser.selected_index(), $cursor);
                play_on(&mut app);
                let next = format!("Shelf://{}", $next);
                assert_eq!(app.current_source, Some(next));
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
        assert!(app.playlist_browser.playlist.is_empty());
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
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 c"));
    }

    #[test]
    fn scrolling_during_a_download_keeps_the_order() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck", "0 c", "0 d"]);
        add_to_playlist(&mut app, &["0 a", "0 stuck", "0 c", "0 d"]);
        press(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        app.song_elapsed = Shelf::LENGTH;
        app.update();
        press_at_once(&mut app, &[KeyCode::Down]);
        gate.open();
        settle(&mut app);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 stuck"));
        play_on(&mut app);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 c"));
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
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 b"));
    }

    #[test]
    fn cursor_follows_the_music_unless_moved() {
        let mut app = app_behind(&Gate::default(), &["0 a", "0 b", "0 c", "0 d"]);
        add_to_playlist(&mut app, &["0 a", "0 b", "0 c", "0 d"]);
        for focus in [BrowserFocus::Collections, BrowserFocus::Playlist] {
            app.browser_focus = focus;
            let row = |app: &App| match focus {
                BrowserFocus::Collections => app.browser.view().selected.unwrap(),
                BrowserFocus::Playlist => app.playlist_browser.selected_index(),
            };
            press(&mut app, &[KeyCode::Enter]);
            play_on(&mut app);
            assert_eq!(row(&app), 1);
            press(&mut app, &[KeyCode::Down, KeyCode::Down]);
            play_on(&mut app);
            assert_eq!(row(&app), 3);
            assert_eq!(app.current_source.as_deref(), Some("Shelf://0 c"));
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
        app.song_elapsed = Shelf::LENGTH;
        settle(&mut app);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 b"));
    }

    #[test]
    fn broken_last_entry_is_reported_once() {
        let mut app = app_behind(&Gate::default(), &["0 a"]);
        add_to_playlist(&mut app, &["0 a", "broken"]);
        press(&mut app, &[KeyCode::Tab, KeyCode::Enter]);
        app.song_elapsed = Shelf::LENGTH;
        settle(&mut app);
        dismiss_error(&mut app);
        app.song_elapsed = Shelf::LENGTH;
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
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 z"));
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
        assert_eq!(app.current_source.as_deref(), Some("Shelf://4 stuck"));
        assert!(!app.player.is_paused());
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
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 stuck"));
        assert!(!app.player.is_paused());
    }

    // Invariant: after a cancel, the music goes on as before.
    #[test]
    fn cancelling_a_choice_leaves_the_clock_alone() {
        const PLAYED: Duration = Duration::from_millis(500);
        assert!(PLAYED < Shelf::LENGTH);
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        app.song_elapsed = PLAYED;
        press_at_once(&mut app, &[KeyCode::Esc]);
        assert!(app.song_elapsed_total() >= PLAYED);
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
        assert_eq!(app.current_source.as_deref(), Some("Shelf://1 a"));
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
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 stuck"));
        assert!(!app.player.is_paused());
    }

    #[test]
    fn looking_around_does_not_change_where_a_tune_is_from() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "folder/0 b"]);
        let playlist = &mut app.playlist_browser.playlist;
        playlist.add("Shelf://2 stuck broken", None);
        press_at_once(&mut app, &[KeyCode::Tab, KeyCode::Enter, KeyCode::Tab]);
        press_at_once(&mut app, &[KeyCode::Up, KeyCode::Enter]);
        play_buffer(&app);
        gate.open();
        settle(&mut app);
        dismiss_error(&mut app);
        // It was the last entry, so nothing follows.
        assert_eq!(app.current_source.as_deref(), Some("Shelf://1 a"));
    }

    // The failed tune was not from the playlist, which is at its end.
    #[test]
    fn failure_counts_for_the_list_it_came_from() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 stuck broken", "2 z"]);
        app.playlist_browser.playlist.add("Shelf://0 last", None);
        play_buffer(&app);
        app.update();
        press_at_once(&mut app, &[KeyCode::Tab]);
        gate.open();
        settle(&mut app);
        press_at_once(&mut app, &[KeyCode::Esc, KeyCode::Tab]);
        dismiss_pause(&mut app);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://2 z"));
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
        app.song_elapsed = Shelf::LENGTH;
        gate.open();
        update_for_long(&mut app);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://1 a"));
        assert_eq!(app.browser.loading(), None);
    }

    // Such as a tune without an end, stopped by the clock.
    #[test]
    fn cancelling_after_the_time_is_up_starts_the_clock_again() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        app.song_elapsed = Shelf::LENGTH;
        app.update();
        press_at_once(&mut app, &[KeyCode::Esc]);
        app.update();
        assert_eq!(app.browser.loading(), None);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://0 a"));
        assert!(app.song_elapsed_total() < Shelf::LENGTH);
    }

    #[test]
    fn end_of_a_tune_waits_for_the_one_the_user_chose() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 b", "2 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        play_buffer(&app);
        update_for_long(&mut app);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://1 a"));
        gate.open();
        settle(&mut app);
        assert_eq!(app.current_source.as_deref(), Some("Shelf://2 stuck"));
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
        settle(&mut app);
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
