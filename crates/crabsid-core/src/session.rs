// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! A player without a face: everything but keys, colours and drawing.
//!
//! The sequencer says what to load, the browser loads it, and problems hold the
//! music until they are read. The order in which these must talk is kept here,
//! so that no frontend can get it wrong.

use crate::arrangement::{Arrangement, Order, Row};
use crate::browser::{Browser, News, Sorting, View};
use crate::collection::{self, Archive, Collection, Finder, Kind, LocalFiles};
use crate::engine::{EngineError, Frame, TuneInfo, Voices};
use crate::facets::{Facet, FacetView, Name};
use crate::platform;
use crate::player::Player;
use crate::playlist::{Playlist, PlaylistEntry};
use crate::sequencer::{self, Choice, Cue, Sequencer, Step, Trouble};
use crate::sources::SourceState;
use std::collections::VecDeque;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use std::{fmt, io};

/// How long a tune plays if nobody knows its length.
const DEFAULT_LENGTH: Duration = Duration::from_secs(180);

/// How soon to look again for something that loads.
const WHILE_LOADING: Duration = Duration::from_millis(50);

/// How soon to look again while a tune plays, as it may end or break down at any
/// time.
const WHILE_PLAYING: Duration = Duration::from_millis(200);

/// Where the program keeps its files, below the user's folders.
const FOLDER: &str = "crabsid";

/// What to play, and with what.
pub struct Settings {
    /// Preferences for each kind of computer.
    pub platforms: platform::Settings,
    /// Of the audio output, which the caller provides.
    pub sample_rate: u32,
    /// What to browse and search, in this order. Without any, there are only the user's
    /// own files.
    pub archives: Vec<Archive>,
    /// Loaded if it exists, and otherwise made with the starter tunes.
    pub playlist: PathBuf,
    /// Lines for a new playlist: addresses, with `@` and a number for a subsong.
    pub starter_tunes: Vec<String>,
    /// Added to the playlist.
    pub files: Vec<PathBuf>,
    /// For tunes whose length is not known.
    pub default_length: Duration,
    /// Where to keep downloads, if anywhere.
    pub caches: Option<PathBuf>,
    /// The folder to browse for the user's own files, if any.
    pub home: Option<PathBuf>,
    /// The names of sources that are not [ticked](Session::tick) at first.
    pub unticked: Vec<String>,
    /// Folders to search for SID tunes, by their full paths. Left out by builds that
    /// cannot play those.
    pub music: Vec<PathBuf>,
}

impl Settings {
    /// The user's own playlist, home and cache, but no archives or starter tunes.
    pub fn new(platforms: platform::Settings, sample_rate: u32) -> Self {
        let config = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        Self {
            platforms,
            sample_rate,
            archives: vec![],
            starter_tunes: vec![],
            playlist: config.join(FOLDER).join("playlist.m3u"),
            files: vec![],
            default_length: DEFAULT_LENGTH,
            caches: dirs::cache_dir().map(|caches| caches.join(FOLDER)),
            home: dirs::home_dir(),
            unticked: vec![],
            music: vec![],
        }
    }
}

/// What plays first. A `song` asked for must exist, while one saved in the
/// playlist is only a hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// Nothing, until the user chooses.
    Idle,
    /// The playlist, without waiting for it. Entries that do not play are told
    /// as notices, and passed.
    Playlist {
        /// Instead of the subsong saved with the first entry.
        song: Option<u16>,
    },
    /// The first of the files, or else of the playlist, before [`Session::open`]
    /// returns. The playlist goes on from there.
    First {
        /// Instead of the subsong saved with it.
        song: Option<u16>,
    },
    /// As [`First`](Self::First), but nothing follows by itself, not even the
    /// next subsong or once the time is up. No index is loaded.
    Only {
        /// Instead of the subsong saved with it.
        song: Option<u16>,
    },
}

/// Why a session cannot begin.
#[derive(Debug)]
pub enum OpenError {
    /// The playlist cannot be read.
    Playlist(io::Error),
    /// The first tune cannot be loaded.
    Load(io::Error),
    /// The first tune cannot be played.
    Tune(EngineError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Playlist(why) => write!(f, "cannot read the playlist: {why}"),
            Self::Load(why) => write!(f, "cannot load the tune: {why}"),
            Self::Tune(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// What came of an [`update`](Session::update).
pub struct Update {
    /// For meters and scopes.
    pub voices: Voices,
    /// When to update again, at the latest. Without it, nothing will happen until
    /// the next command.
    pub again_in: Option<Duration>,
}

/// Something the user has to be told.
struct Notice {
    message: String,
    /// Whether the music waits until it is read.
    pauses: bool,
}

/// Browses, and plays a playlist or a folder to its end.
///
/// # Updating
///
/// Nothing happens between calls to [`update`](Self::update): tunes end and
/// downloads arrive there. Call it after every command, and again when it says.
/// A late call delays the music, but never changes what plays. That goes for a
/// frontend that cannot be seen, too; one that stops while hidden can keep the
/// session on another thread.
///
/// How often to draw is another matter. Meters want more frames than updates.
///
/// # Notices
///
/// Problems wait in line until [`take_notice`](Self::take_notice). Look for one
/// after every update, even if no other is due. Until the last one is taken and
/// [dismissed](Self::dismiss_notice), no other tune starts by itself, so that the
/// user can tell what a message is about.
pub struct Session {
    sequencer: Sequencer,
    browser: Browser,
    /// The selected playlist entry, wherever it is on screen.
    selected: usize,
    /// How the playlist is sorted now.
    playlist_sorting: Sorting,
    playlist_path: PathBuf,
    is_modified: bool,
    /// Whether one tune follows another.
    plays_on: bool,
    /// What the user has yet to be told.
    notices: VecDeque<Notice>,
    /// Whether the user is reading one.
    is_reading: bool,
}

/// What a session is made of.
struct Parts {
    player: Player,
    collections: Vec<Box<dyn Collection>>,
    /// Searches the first of them as one.
    finder: Option<Box<dyn Finder>>,
    unticked: Vec<String>,
    playlist: Playlist,
    default_length: Duration,
    start: sequencer::Start,
    plays_on: bool,
}

impl Session {
    /// Loads the playlist and starts the music.
    ///
    /// May wait for a download, unless it starts with [`Start::Playlist`].
    ///
    /// # Errors
    /// The playlist cannot be read, or a tune that has to play does not.
    pub fn open(settings: Settings, start: Start) -> Result<Self, OpenError> {
        let kit = settings.platforms.install();
        let playlist = Playlist::load_or_create(&settings.playlist, &settings.starter_tunes);
        let mut playlist = playlist.map_err(OpenError::Playlist)?;
        let mut is_modified = false;
        for file in &settings.files {
            is_modified |= playlist.add(&source_of(file), None);
        }

        let formats = Arc::new(kit.formats);
        let mut archives = settings.archives;
        // Some may be remembered from a build that could play them.
        if kit.plays_folders {
            collection::add_folders(&mut archives, &settings.music, &[LocalFiles::NAME]);
        }
        let (mut collections, finder) = collection::open(archives, settings.caches.as_deref());
        if let Some(home) = settings.home {
            collections.push(Box::new(LocalFiles::new(home, Arc::clone(&formats))));
        }
        let rate = settings.sample_rate;
        let mut player = Player::new(Box::new(move |module, subsong| {
            formats.open(module, subsong, rate)
        }));
        let first = match start {
            Start::Idle => sequencer::Start::Idle,
            Start::Playlist { song } => sequencer::Start::Playlist(song),
            Start::First { song } | Start::Only { song } => {
                start_first(&mut player, &settings.files, song, &playlist, &collections)?
                    .map_or(sequencer::Start::Idle, sequencer::Start::Playing)
            }
        };
        let mut session = Self::assemble(Parts {
            player,
            collections,
            finder: Some(finder),
            unticked: settings.unticked,
            playlist,
            default_length: settings.default_length,
            start: first,
            plays_on: !matches!(start, Start::Only { .. }),
        });
        session.playlist_path = settings.playlist;
        session.is_modified = is_modified;
        Ok(session)
    }

    fn assemble(parts: Parts) -> Self {
        let mut browser = Browser::new(parts.collections, &parts.unticked);
        if let Some(finder) = parts.finder {
            browser = browser.with_finder(finder);
        }
        if parts.plays_on {
            browser.prepare(false);
        }
        let sequencer = Sequencer::new(
            parts.player,
            parts.playlist,
            parts.default_length,
            parts.start,
        );
        Self {
            selected: sequencer.queue_row().unwrap_or(0),
            playlist_sorting: None,
            sequencer,
            browser,
            playlist_path: PathBuf::new(),
            is_modified: false,
            plays_on: parts.plays_on,
            notices: VecDeque::new(),
            is_reading: false,
        }
    }

    /// The callback for the audio output. It fills a buffer of any size, at the
    /// sample rate in the [`Settings`], with whatever plays; silence if nothing
    /// does. Meant for one output at a time.
    pub fn audio_source(&self) -> impl FnMut(&mut [Frame]) + Send + 'static {
        self.sequencer.audio_source()
    }

    /// Acts on whatever has happened. Never waits for a download, though a tune
    /// that has arrived may take a moment to start.
    pub fn update(&mut self) -> Update {
        let (voices, crash) = self.sequencer.poll();
        if let Some(why) = crash {
            self.report(format!("Playback error: {why}"), true);
        }
        self.receive_news();
        self.keep_order();
        self.advance();
        Update {
            voices,
            again_in: self.again_in(),
        }
    }

    /// Takes in what has arrived. While the user reads, the music stays as it is.
    fn receive_news(&mut self) {
        while !self.is_reading
            && let Some(news) = self.browser.poll()
        {
            self.receive(news);
        }
    }

    fn receive(&mut self, news: News) {
        match news {
            News::Tune(tune) => match self.sequencer.arrived(tune) {
                Ok(()) => {}
                Err(Trouble::Skipped(why)) => self.report(format!("Skipped: {why}"), true),
                Err(Trouble::NotLoaded(why)) => {
                    self.report(format!("Could not open: {why}"), false);
                }
            },
            News::Problem(why) => self.report(why, false),
        }
    }

    /// Sorts by what is known now, and plays on as shown.
    fn keep_order(&mut self) {
        let sorting = self.browser.sorting_by(self.playlist_order());
        if self.playlist_sorting != sorting {
            self.arrange_playlist(sorting);
        }
        if let Some(list) = self.browser.list() {
            self.sequencer.follow(list);
        }
    }

    fn arrange_playlist(&mut self, sorting: Sorting) {
        self.playlist_sorting = sorting;
        let entries = &self.playlist().entries;
        let rows = entries.iter().map(|entry| self.browser.describe(entry));
        let arrangement = Arrangement::sorted(rows, self.playlist_order());
        self.sequencer.arrange(arrangement);
    }

    /// Moves on if it is time to.
    fn advance(&mut self) {
        if self.is_reading || !self.notices.is_empty() {
            return;
        }
        if !self.plays_on {
            self.sequencer.stop_at_end();
            return;
        }
        match self.sequencer.advance(self.known_length()) {
            Ok(Some(step)) => self.take(step),
            Ok(None) => {}
            Err(why) => self.report_init_error(&why),
        }
    }

    /// Loads what comes next. The cursors follow, unless the user has moved them.
    fn take(&mut self, step: Step) {
        match step.cue {
            Cue::Entry(row) => {
                if self
                    .selected_entry()
                    .is_some_and(|cursor| cursor + 1 == row)
                {
                    self.select_entry(row);
                }
            }
            Cue::After(from) => self.browser.follow(&from, &step.track),
        }
        self.browser.fetch(step.track);
    }

    fn again_in(&self) -> Option<Duration> {
        // Nothing arrives or moves on while the user reads, but the tune may still
        // break down.
        if !self.is_reading {
            if self.browser.is_busy() {
                return Some(WHILE_LOADING);
            }
            if self.plays_on && self.notices.is_empty() && self.sequencer.is_timed() {
                return Some(self.time_left().min(WHILE_PLAYING));
            }
        }
        self.sequencer.is_eventful().then_some(WHILE_PLAYING)
    }

    fn report(&mut self, message: String, pauses: bool) {
        self.notices.push_back(Notice { message, pauses });
    }

    fn report_init_error(&mut self, why: &EngineError) {
        self.report(format!("Init error: {why}"), true);
    }

    /// The next problem to show, if there is one. The music pauses if it is about
    /// that, until the user [resumes](Self::toggle_pause) it or picks a tune.
    pub fn take_notice(&mut self) -> Option<String> {
        let notice = self.notices.pop_front()?;
        self.is_reading = true;
        if notice.pauses {
            self.sequencer.pause();
        }
        Some(notice.message)
    }

    /// The user has read the notice.
    pub const fn dismiss_notice(&mut self) {
        self.is_reading = false;
    }

    /// What plays one after another, unless a folder does; as it is saved.
    pub const fn playlist(&self) -> &Playlist {
        self.sequencer.playlist()
    }

    /// Those of `rows` that the playlist has, as [`rows`](Self::rows).
    pub fn playlist_rows(&self, rows: Range<usize>) -> Vec<Row> {
        let playing = self.sequencer.playing_row();
        let entries = rows.map_while(|row| Some((row, self.sequencer.entry(row)?)));
        entries
            .map(|(row, entry)| Row {
                is_playing: playing == Some(row),
                ..self.browser.describe(entry)
            })
            .collect()
    }

    /// Shows the playlist in another order, and plays on in it. What is saved keeps its
    /// own, which is back with `None` or another playlist.
    pub fn sort_playlist(&mut self, order: Option<Order>) {
        self.arrange_playlist(self.browser.sorting_by(order));
    }

    /// The order of the playlist on screen, if not its own.
    pub fn playlist_order(&self) -> Option<Order> {
        self.playlist_sorting.map(|(order, _)| order)
    }

    /// The selected row of the playlist, if there are any.
    pub fn selected_entry(&self) -> Option<usize> {
        self.sequencer.arrangement().row_of(self.selected)
    }

    /// Selects a row of the playlist, or its last one if there are fewer.
    pub fn select_entry(&mut self, row: usize) {
        self.selected = self.sequencer.arrangement().nearest(row);
    }

    /// The row of the playlist entry whose turn came last, if the playlist is what plays
    /// and still has it.
    pub const fn queue_row(&self) -> Option<usize> {
        self.sequencer.queue_row()
    }

    /// Replaces the playlist, and drops any unsaved changes. The current tune
    /// plays on, and the new list follows from its start. A tune chosen from a
    /// folder that is still on its way plays first, and its folder goes on. If the
    /// music is over, it stays so.
    ///
    /// # Errors
    /// It cannot be read; the old one stays.
    pub fn open_playlist(&mut self, path: &Path) -> io::Result<()> {
        let playlist = Playlist::load(path)?;
        if self.sequencer.replace_playlist(playlist) {
            self.browser.forget_tune();
        }
        self.playlist_path = path.to_path_buf();
        self.is_modified = false;
        self.playlist_sorting = None;
        self.select_entry(0);
        Ok(())
    }

    /// Writes the playlist to where it came from.
    ///
    /// # Errors
    /// It cannot be written, and still counts as modified.
    pub fn save_playlist(&mut self) -> io::Result<()> {
        self.playlist().save(&self.playlist_path)?;
        self.is_modified = false;
        Ok(())
    }

    /// Whether the playlist has unsaved changes.
    pub const fn is_modified(&self) -> bool {
        self.is_modified
    }

    /// Plays the playlist entry in `row`, and the ones after it.
    pub fn play_entry(&mut self, row: usize) {
        self.choose(Choice::Entry(row));
    }

    fn choose(&mut self, choice: Choice) {
        if let Some(track) = self.sequencer.choose(choice) {
            self.browser.fetch(track);
        }
    }

    /// Removes the playlist entry in `row`, if it is there. The others keep their order.
    pub fn remove_entry(&mut self, row: usize) {
        let cursor = self.selected_entry().unwrap_or(0);
        if self.sequencer.remove(row) {
            self.is_modified = true;
            self.select_entry(cursor - usize::from(row < cursor));
        }
    }

    /// Adds a file or URL to the end of the playlist. Says whether it is new.
    /// Relative paths start from the working directory.
    pub fn add(&mut self, source: &str, song: Option<u16>) -> bool {
        // In a saved playlist they would start from its folder.
        let source = if collection::is_url(source) {
            source.to_string()
        } else {
            source_of(Path::new(source))
        };
        let is_new = self.sequencer.add(&source, song);
        self.added(is_new)
    }

    /// Puts a new entry where it belongs on screen.
    fn added(&mut self, is_new: bool) -> bool {
        if is_new {
            self.is_modified = true;
            self.arrange_playlist(self.playlist_sorting);
        }
        is_new
    }

    /// Adds the current subsong to the playlist. Says whether it is new.
    pub fn add_current(&mut self) -> bool {
        let is_new = self.sequencer.add_current();
        self.added(is_new)
    }

    /// All there is to browse and search.
    pub fn sources(&self) -> Vec<SourceState> {
        self.browser.sources()
    }

    /// Browses and searches a source, by its number among the [`sources`](Self::sources),
    /// or leaves it out. Results on screen are searched again. The music plays on.
    pub fn tick(&mut self, source: usize, is_ticked: bool) {
        self.browser.tick(source, is_ticked);
    }

    /// Ticks no other source, and goes to its top.
    pub fn tick_only(&mut self, source: usize) {
        self.browser.tick_only(source);
    }

    /// The folder or search results to choose from.
    pub fn view(&self) -> View {
        self.browser.view()
    }

    /// Those of `rows` that the [`view`](Self::view) has. Titles and the like may be
    /// there only later, so ask each time.
    pub fn rows(&self, rows: Range<usize>) -> Vec<Row> {
        self.browser.rows(rows, self.sequencer.playing())
    }

    /// Sorts what is on screen, and the folders and results that follow; `None` is the
    /// order they have by themselves. It may take a moment. If the music comes from there,
    /// it goes on in the new order, too.
    pub fn sort(&mut self, order: Option<Order>) {
        self.browser.sort(order);
    }

    /// Whether to offer names to narrow the list by. What was picked is in force only
    /// then, so turn it off when they are out of sight.
    pub fn show_facets(&mut self, is_on: bool) {
        self.browser.show_facets(is_on);
    }

    /// `None` where there are no names, as in a folder, or while they are being
    /// collected.
    pub fn facet(&self, facet: Facet) -> Option<FacetView> {
        self.browser.facet(facet)
    }

    /// Those of `rows` that the [`facet`](Self::facet) has.
    pub fn names(&self, facet: Facet, rows: Range<usize>) -> Vec<Name> {
        self.browser.names(facet, rows)
    }

    /// Leaves only tunes with the name in `row`, or the last one if there are fewer. It
    /// lasts for what is shown later, but where no tune has it, it counts as
    /// [`Name::All`].
    pub fn pick(&mut self, facet: Facet, row: usize) {
        self.browser.pick(facet, row);
    }

    /// Leaves everything, also what was picked before a search that has none of it.
    pub fn pick_all(&mut self) {
        self.browser.pick_all();
    }

    /// Picks the first name that starts with `text`, in any case. Says whether there is
    /// any.
    pub fn jump(&mut self, facet: Facet, text: &str) -> bool {
        self.browser.jump(facet, text)
    }

    /// Selects a row of the [`view`](Self::view), or its last one if there are
    /// fewer.
    pub fn select(&mut self, row: usize) {
        self.browser.select(row);
    }

    /// Opens the selected folder, or plays the selected tune and the ones after
    /// it.
    pub fn open_selected(&mut self) {
        if let Some((list, row)) = self.browser.enter() {
            self.choose(Choice::Listing { list, row });
        }
    }

    /// Leaves the folder or the search results.
    pub fn go_back(&mut self) {
        self.browser.up();
    }

    /// Starts looking for what matches `query` in all ticked sources. What cannot be searched is told as a notice; what could be
    /// searched in part, in the view.
    pub fn search(&mut self, query: &str) {
        self.browser.search(query);
    }

    /// Returns to where the search began, if its results are shown.
    pub fn close_search(&mut self) {
        self.browser.close_search();
    }

    /// Renews the collections' indexes, such as titles and song lengths.
    pub fn refresh(&mut self) {
        self.browser.prepare(true);
    }

    /// The name of the folder, results or tune on its way.
    pub fn loading(&self) -> Option<&str> {
        self.browser.loading()
    }

    /// Gives up what is [`loading`](Self::loading). Says whether anything was.
    pub fn cancel(&mut self) -> bool {
        let given_up = self.browser.cancel();
        if given_up == Some(Kind::Tune) {
            self.sequencer.cancel(self.known_length());
        }
        given_up.is_some()
    }

    /// Pauses or resumes the music.
    pub fn toggle_pause(&mut self) {
        self.sequencer.toggle_pause();
    }

    /// Whether the music is paused.
    pub const fn is_paused(&self) -> bool {
        self.sequencer.paused()
    }

    /// Whether there is no music, nor any on its way, until the user asks. True as
    /// well before the first tune, if none starts by itself.
    pub fn is_finished(&self) -> bool {
        self.sequencer.is_finished()
    }

    /// Restarts at a subsong; does nothing if the tune has no such subsong.
    pub fn play_song(&mut self, song: u16) {
        if let Err(why) = self.sequencer.goto_song(song) {
            self.report_init_error(&why);
        }
    }

    /// Steps the emulated hardware to its next variant, if there are any.
    pub fn cycle_hardware(&mut self) {
        self.sequencer.cycle_hardware();
    }

    /// The current tune; blank before the first.
    pub const fn info(&self) -> &TuneInfo {
        self.sequencer.info()
    }

    /// The file or URL of the current tune.
    pub fn source(&self) -> Option<&str> {
        self.sequencer.source()
    }

    /// Who made the current tune, by its file or else by the collections.
    pub fn author(&self) -> Option<String> {
        let author = &self.info().author;
        match author.is_empty() {
            true => self.browser.author(self.sequencer.track()?),
            false => Some(author.clone()),
        }
    }

    /// The folder of the current tune, from its collection down if it is in one.
    pub fn origin(&self) -> Option<String> {
        self.browser.origin(self.sequencer.track()?)
    }

    /// How long the current subsong has played, without pauses.
    pub fn elapsed(&self) -> Duration {
        self.sequencer.elapsed()
    }

    /// How long the current subsong has left, whenever its length gets known.
    pub fn time_left(&self) -> Duration {
        self.length().saturating_sub(self.elapsed())
    }

    /// How long the current subsong lasts, or may play if nobody knows.
    pub fn length(&self) -> Duration {
        self.sequencer.length(self.known_length())
    }

    fn known_length(&self) -> Option<Duration> {
        self.browser.song_length(self.info())
    }

    /// As if the current subsong had played for longer.
    #[cfg(any(test, feature = "testing"))]
    pub fn skip_ahead(&mut self, by: Duration) {
        self.sequencer.skip_ahead(by);
    }
}

/// What a playlist calls `file`, wherever the program is started.
fn source_of(file: &Path) -> String {
    let absolute = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    absolute.to_string_lossy().into_owned()
}

/// Which entry of the playlist is just `file`.
fn row_of(file: &Path, playlist: &Playlist) -> Option<usize> {
    let source = source_of(file);
    let is_file = |entry: &PlaylistEntry| entry.source == source && entry.subsong.is_none();
    playlist.entries.iter().position(is_file)
}

/// Starts the first of `files`, or else of the playlist, and tells which entry
/// that is. With neither, the player stays idle so that the user can pick a tune.
fn start_first(
    player: &mut Player,
    files: &[PathBuf],
    song: Option<u16>,
    playlist: &Playlist,
    collections: &[Box<dyn Collection>],
) -> Result<Option<usize>, OpenError> {
    let (module, saved, row) = if let Some(file) = files.first() {
        (collection::read_file(file), None, row_of(file, playlist))
    } else if let Some(entry) = playlist.entries.first() {
        let module = collection::fetch(collections, &entry.source);
        (module, entry.subsong, Some(0))
    } else {
        return Ok(None);
    };
    let module = module.map_err(OpenError::Load)?;
    let started = player.play_saved(&module, song, saved);
    started.map_err(OpenError::Tune)?;
    Ok(row)
}

#[cfg(test)]
mod facet_tests;
#[cfg(test)]
mod playing_tests;
#[cfg(test)]
mod sorting_tests;
#[cfg(test)]
mod source_tests;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;
