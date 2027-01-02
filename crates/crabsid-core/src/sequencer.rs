// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What plays, what plays next, and when.
//!
//! Knows nothing of panels, cursors or folders, so looking around cannot change
//! the order. Entries of the playlist go by their rows on screen. It loads nothing either: it names the track to load, and is told
//! what came of it.

use crate::arrangement::Arrangement;
use crate::engine::{EngineError, Frame, Module, TuneInfo, Voices};
use crate::list::{List, Track};
use crate::player::{Event, Player};
use crate::playlist::{Playlist, PlaylistEntry};
use std::io;
use std::time::{Duration, Instant};

/// What plays first.
#[derive(Clone, Copy)]
pub enum Start {
    /// Nothing, until the user chooses.
    Idle,
    /// The first playlist entry, at this subsong instead of its own.
    Playlist(Option<u16>),
    /// The player has this entry already.
    Playing(usize),
}

/// The next track to load, and where the music moves to.
pub struct Step {
    pub track: Track,
    pub cue: Cue,
}

/// For a cursor to follow the music by.
pub enum Cue {
    /// On to this playlist entry.
    Entry(usize),
    /// On from this track in a listing.
    After(Track),
}

/// What the user picked.
pub enum Choice {
    /// A playlist entry.
    Entry(usize),
    /// The tune in this row; the others play on from there.
    Listing { list: List, row: usize },
}

/// Why a tune that was on its way does not play.
#[derive(Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It was due, or came from the playlist, or does not open.
    Skipped(String),
    /// The user's choice in a listing cannot be loaded; the music plays on.
    NotLoaded(String),
}

/// How far the current tune is. The end is remembered until another starts, since
/// a pause, a download or an error may delay moving on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Playing,
    Ended,
    /// Nothing follows, unless the user asks for it.
    Stopped,
}

/// Tracks that play one after another.
enum Queue {
    /// The playlist, before its first entry has had its turn.
    Unplayed,
    Playlist {
        /// The entry whose turn came last, unless it has been removed since.
        last: Option<usize>,
        /// The entry to play next, which is never a passed one; past the end once the last
        /// has played.
        next: usize,
        /// Entries whose turn was over although they never played, as the user gave them
        /// up.
        passed: Vec<usize>,
    },
    /// The row of the latest one that played, or was about to.
    Listing {
        list: List,
        row: usize,
        /// The last one on screen without this very tune, as looking for it is slow.
        without: Option<List>,
    },
}

/// What the player has.
struct Current {
    track: Track,
    /// Its file or URL.
    source: String,
    /// That of the playlist it is from, if it still is there.
    row: Option<usize>,
}

/// A track on its way.
struct Pending {
    track: Track,
    /// The subsong the user asked for.
    asked: Option<u16>,
    /// The subsong saved with it, which the tune may lack by now.
    saved: Option<u16>,
    /// What to go on with, if the user chose it.
    chosen: Option<Queue>,
}

impl Pending {
    const fn new(track: Track) -> Self {
        Self {
            track,
            asked: None,
            saved: None,
            chosen: None,
        }
    }

    fn entry(entry: &PlaylistEntry) -> Self {
        Self {
            saved: entry.subsong,
            ..Self::new(Track::from_source(&entry.source))
        }
    }
}

impl Queue {
    /// The playlist, once it is this entry's turn.
    const fn from(row: usize) -> Self {
        Self::Playlist {
            last: Some(row),
            next: row + 1,
            passed: vec![],
        }
    }

    /// The row of the playlist to play next; past the end once the last has played.
    const fn next(&self) -> Option<usize> {
        match *self {
            Self::Unplayed => Some(0),
            Self::Playlist { next, .. } => Some(next),
            Self::Listing { .. } => None,
        }
    }

    /// It is the turn of the playlist entry in `row`. Those passed over stay so.
    fn turn_to(&mut self, row: usize) {
        let Self::Playlist { last, next, passed } = self else {
            *self = Self::from(row);
            return;
        };
        passed.retain(|it| *it != row);
        (*last, *next) = (Some(row), row + 1);
        self.skip_passed();
    }

    fn skip_passed(&mut self) {
        if let Self::Playlist { next, passed, .. } = self {
            while passed.contains(next) {
                *next += 1;
            }
        }
    }

    /// Passes over `row` if it is next.
    fn pass(&mut self, row: usize) {
        if self.next() != Some(row) {
            return;
        }
        if let Self::Playlist { passed, .. } = self {
            passed.push(row);
            self.skip_passed();
            return;
        }
        *self = Self::Playlist {
            last: None,
            next: row + 1,
            passed: vec![row],
        };
    }

    /// Keeps its place although the playlist entry in `row` is gone.
    fn forget(&mut self, row: usize) {
        let Self::Playlist { last, next, passed } = self else {
            return;
        };
        let moved = |other| without(row, other);
        *next -= usize::from(row < *next);
        *last = last.and_then(moved);
        *passed = passed.iter().filter_map(|it| moved(*it)).collect();
        self.skip_passed();
    }

    /// Goes on after the same entry of the playlist when its rows have moved from `old` to
    /// `new`. If that entry is gone, the next one stays the next.
    fn rearrange(&mut self, old: &Arrangement, new: &Arrangement) {
        let Self::Playlist { last, next, passed } = self else {
            return;
        };
        let moved = |row: usize| new.row_of(old.item(row)?);
        *last = last.and_then(moved);
        *passed = passed.iter().filter_map(|it| moved(*it)).collect();
        *next = match *last {
            Some(last) => last + 1,
            // Past the end stays there.
            None => moved(*next).unwrap_or(new.len()),
        };
        self.skip_passed();
    }

    /// Goes on in `list` if that is where the music comes from and still has the tune.
    fn follow(&mut self, list: &List) {
        let Self::Listing {
            list: old,
            row,
            without,
        } = self
        else {
            return;
        };
        let is_known = without.as_ref().is_some_and(|it| it.shares_items(list));
        if is_known || !old.place().is_like(list.place()) || old.is(list) {
            return;
        }
        if let Some(moved) = old.track(*row).and_then(|track| list.row_of(&track)) {
            *old = list.clone();
            *row = moved;
            *without = None;
        } else {
            *without = Some(list.clone());
        }
    }
}

/// Where the row `other` is once `row` is gone.
fn without(row: usize, other: usize) -> Option<usize> {
    (other != row).then(|| other - usize::from(other > row))
}

/// Play time, without pauses.
struct Clock {
    before: Duration,
    /// None while paused.
    since: Option<Instant>,
}

impl Clock {
    fn start() -> Self {
        Self {
            before: Duration::ZERO,
            since: Some(Instant::now()),
        }
    }

    fn elapsed(&self) -> Duration {
        self.before + self.since.map_or(Duration::ZERO, |since| since.elapsed())
    }

    fn restart(&mut self) {
        self.before = Duration::ZERO;
        self.since = self.since.map(|_| Instant::now());
    }

    fn run(&mut self, runs: bool) {
        self.before = self.elapsed();
        self.since = runs.then(Instant::now);
    }
}

/// Plays a playlist, or a folder, to its end.
///
/// The one place that changes the player and the playlist, so that the order
/// stays right whatever happens to either.
pub struct Sequencer {
    player: Player,
    playlist: Playlist,
    /// Of the playlist on screen, in which it plays.
    arrangement: Arrangement,
    /// For tunes whose length is not known.
    default_length: Duration,
    stage: Stage,
    clock: Clock,
    /// Where the tunes come from. None until one has been chosen.
    active: Option<Queue>,
    /// The subsong the user asked for, until a track has been taken for it.
    asked: Option<u16>,
    pending: Option<Pending>,
    /// The track whose turn it was when the user chose another. It comes back if
    /// that one never plays.
    replaced: Option<Pending>,
    /// Whether the user paused after asking for the track on its way.
    keep_paused: bool,
    /// Tracks that would not play, until another does.
    failed: Vec<Track>,
    /// Where the current tune came from.
    current: Option<Current>,
}

impl Sequencer {
    pub fn new(player: Player, playlist: Playlist, default_length: Duration, start: Start) -> Self {
        let (active, stage, asked, current) = match start {
            Start::Idle => (None, Stage::Playing, None, None),
            // As if another tune had just ended: if the first cannot be played,
            // the next one is.
            Start::Playlist(asked) => (Some(Queue::Unplayed), Stage::Ended, asked, None),
            Start::Playing(index) => {
                let entry = playlist.entries.get(index);
                let current = entry.map(|entry| Current {
                    track: Track::from_source(&entry.source),
                    source: entry.source.clone(),
                    row: Some(index),
                });
                (Some(Queue::from(index)), Stage::Playing, None, current)
            }
        };
        Self {
            player,
            arrangement: Arrangement::plain(playlist.len()),
            playlist,
            default_length,
            stage,
            clock: Clock::start(),
            active,
            asked,
            pending: None,
            replaced: None,
            keep_paused: false,
            failed: vec![],
            current,
        }
    }

    /// Moves on if the current subsong is over: to the next subsong, or else to
    /// the next track, which has to be loaded. `known` is the subsong's length.
    /// Call it as often as you like, but not while the user reads an error.
    ///
    /// # Errors
    /// The next subsong does not start.
    pub fn advance(&mut self, known: Option<Duration>) -> Result<Option<Step>, EngineError> {
        if self.paused() || !self.is_over(known) {
            return Ok(None);
        }
        if self.has_next_song() {
            self.next_song()?;
            return Ok(None);
        }
        // Either the next one already, or one that the user would rather have.
        if self.pending.is_some() {
            return Ok(None);
        }
        // Once, even if the next tune fails.
        self.clock.restart();
        let step = self.take_next();
        match (&step, self.stage) {
            (Some(_), _) => self.stage = Stage::Ended,
            (None, Stage::Ended) => self.stage = Stage::Stopped,
            (None, _) => {}
        }
        Ok(step)
    }

    /// Plays the tune that was on its way, or says why not.
    pub fn arrived(&mut self, tune: io::Result<Module>) -> Result<(), Trouble> {
        let Some(pending) = self.pending.take() else {
            return Ok(());
        };
        let Pending { track, chosen, .. } = pending;
        let outcome = match tune {
            Ok(module) => {
                // Even if it does not open: the user went on to where it is.
                self.active = chosen.or(self.active.take());
                self.replaced = None;
                let source = module.source.clone();
                let outcome = self.play(&module, pending.asked, pending.saved);
                if outcome.is_ok() {
                    self.current = Some(Current {
                        track: track.clone(),
                        source,
                        row: self.queue_row(),
                    });
                }
                outcome
            }
            Err(why) if matches!(chosen, Some(Queue::Listing { .. })) => {
                Err(Trouble::NotLoaded(why.to_string()))
            }
            Err(why) => Err(Trouble::Skipped(why.to_string())),
        };
        if outcome.is_ok() {
            self.failed.clear();
        } else {
            self.failed.push(track);
        }
        outcome
    }

    fn play(
        &mut self,
        module: &Module,
        asked: Option<u16>,
        saved: Option<u16>,
    ) -> Result<(), Trouble> {
        self.player
            .play_saved(module, asked, saved)
            .map_err(|why| Trouble::Skipped(why.to_string()))?;
        self.begin();
        if self.keep_paused {
            self.flip_pause();
        }
        Ok(())
    }

    /// A tune or subsong has just started.
    fn begin(&mut self) {
        self.stage = Stage::Playing;
        self.clock.restart();
        self.clock.run(!self.player.is_paused());
    }

    /// Takes the track whose turn it is.
    fn take_next(&mut self) -> Option<Step> {
        // Even if there is nothing to play, so that no later tune gets it.
        let asked = self.asked.take();
        if let Some(pending) = self.replaced.take() {
            let track = pending.track.clone();
            self.pending = Some(pending);
            // The cursor has been there already.
            let cue = Cue::After(track.clone());
            return Some(Step { track, cue });
        }
        let upcoming = self.upcoming();
        let (pending, cue) = match self.active.as_mut()? {
            queue @ (Queue::Unplayed | Queue::Playlist { .. }) => {
                let row = upcoming?;
                queue.turn_to(row);
                let pending = Pending::entry(self.entry(row)?);
                (pending, Cue::Entry(row))
            }
            Queue::Listing { list, row, without } => {
                let from = list.track(*row)?;
                let (next, track) = list.after(*row)?;
                *row = next;
                *without = None;
                if track == from {
                    return None;
                }
                (Pending::new(track), Cue::After(from))
            }
        };
        let track = pending.track.clone();
        self.pending = Some(Pending { asked, ..pending });
        Some(Step { track, cue })
    }

    /// The row of the playlist to play now. The last one repeats, unless it has failed:
    /// trying again would only repeat the error.
    fn upcoming(&self) -> Option<usize> {
        let next = self.active.as_ref()?.next()?;
        let end = self.playlist.len().checked_sub(1)?;
        let last_track = Track::from_source(&self.entry(end)?.source);
        let is_dead_end = next > end && self.failed.contains(&last_track);
        (!is_dead_end).then_some(next.min(end))
    }

    /// The playlist entry in `row`.
    pub fn entry(&self, row: usize) -> Option<&PlaylistEntry> {
        self.playlist.entries.get(self.arrangement.item(row)?)
    }

    fn is_over(&self, known: Option<Duration>) -> bool {
        match self.stage {
            Stage::Playing => self.clock.elapsed() >= self.length(known),
            Stage::Ended => true,
            Stage::Stopped => false,
        }
    }

    /// How long the current subsong may play.
    pub fn length(&self, known: Option<Duration>) -> Duration {
        known.unwrap_or(self.default_length)
    }

    fn has_next_song(&self) -> bool {
        let tune = self.info();
        tune.subsong < tune.subsongs
    }

    fn next_song(&mut self) -> Result<(), EngineError> {
        self.goto_song(self.info().subsong.saturating_add(1))
    }

    /// Restarts at `song`; does nothing if the tune has no such subsong.
    ///
    /// # Errors
    /// The subsong does not start. Others still may.
    pub fn goto_song(&mut self, song: u16) -> Result<(), EngineError> {
        let outcome = self.player.select_subsong(song);
        match outcome {
            Err(EngineError::NoSuchSubsong { .. }) => return Ok(()),
            // Asking for music, like choosing a tune.
            Ok(()) => self.keep_paused = false,
            Err(_) => {}
        }
        self.begin();
        outcome
    }

    pub const fn paused(&self) -> bool {
        self.clock.since.is_none()
    }

    /// Takes a track out of turn. The queue moves there once it arrives; if it
    /// never does, the old one goes on.
    pub fn choose(&mut self, choice: Choice) -> Option<Track> {
        let pending = match choice {
            Choice::Entry(row) => self.take_entry(row)?,
            Choice::Listing { list, row } => {
                let track = list.track(row)?;
                Pending {
                    chosen: Some(Queue::Listing {
                        list,
                        row,
                        without: None,
                    }),
                    ..Pending::new(track)
                }
            }
        };
        let (track, saved) = (pending.track.clone(), pending.saved);
        if let Some(old) = self.pending.replace(pending)
            && old.chosen.is_none()
        {
            self.replaced = Some(old);
        }
        // Choosing it as well makes it the user's to give up.
        self.replaced
            .take_if(|old| old.track == track && old.saved == saved);
        // Choosing a tune is asking for music.
        self.keep_paused = false;
        Some(track)
    }

    fn take_entry(&mut self, row: usize) -> Option<Pending> {
        let pending = Pending::entry(self.entry(row)?);
        // Its turn is over, too, even if it never arrives.
        if let Some(queue) = &mut self.active {
            queue.pass(row);
        }
        Some(Pending {
            chosen: Some(Queue::from(row)),
            ..pending
        })
    }

    /// The track on its way will not arrive, as the user wished. `known` is the
    /// length of the current subsong.
    pub fn cancel(&mut self, known: Option<Duration>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        // Keeps the next one from loading right away again. A choice given up is
        // no reason to stop.
        match self.stage {
            Stage::Playing if self.is_over(known) => self.clock.restart(),
            Stage::Ended if pending.chosen.is_none() => self.stage = Stage::Stopped,
            _ => {}
        }
    }

    /// Adds an entry to the playlist, unless it is there already.
    pub fn add(&mut self, source: &str, subsong: Option<u16>) -> bool {
        let is_new = self.playlist.add(source, subsong);
        if is_new {
            self.arrangement.push();
        }
        is_new
    }

    /// Makes `playlist` what comes next, from its start. A choice from a folder
    /// still goes first; anything else on its way is not wanted any more, which
    /// this tells.
    pub fn replace_playlist(&mut self, playlist: Playlist) -> bool {
        self.arrangement = Arrangement::plain(playlist.len());
        self.playlist = playlist;
        self.move_current(|_| None);
        self.active = Some(Queue::Unplayed);
        self.asked = None;
        self.replaced = None;
        self.failed.clear();
        if self.stage == Stage::Stopped && self.player.has_more() {
            // There is something to follow it again.
            self.begin();
        } else if self.current.is_none() {
            // Opening a list is not asking for music.
            self.stage = Stage::Stopped;
        }
        let is_unwanted =
            |pending: &mut Pending| !matches!(pending.chosen, Some(Queue::Listing { .. }));
        self.pending.take_if(is_unwanted).is_some()
    }

    /// The entry whose turn came last, if the playlist is what plays.
    pub const fn queue_row(&self) -> Option<usize> {
        match self.active {
            Some(Queue::Playlist { last, .. }) => last,
            _ => None,
        }
    }

    /// Lets nothing follow a tune that has ended.
    pub fn stop_at_end(&mut self) {
        if self.stage == Stage::Ended {
            self.stage = Stage::Stopped;
        }
    }

    /// Whether there is no music, and none follows unless the user asks for it.
    pub fn is_finished(&self) -> bool {
        // Without a queue, nothing has been chosen yet.
        let is_over = self.stage == Stage::Stopped || self.active.is_none();
        is_over && self.pending.is_none() && !self.player.has_more()
    }

    /// Whether the engine may end the tune, or just did, whatever the clock says. It
    /// may even play on after the queue has stopped.
    pub fn is_eventful(&self) -> bool {
        self.player.is_eventful()
    }

    /// Whether the clock moves the queue on.
    pub fn is_timed(&self) -> bool {
        let has_music = self.current.is_some() || self.active.is_some();
        has_music && self.stage == Stage::Playing && !self.paused()
    }

    /// Adds the current subsong to the playlist, unless it is there already.
    pub fn add_current(&mut self) -> bool {
        let subsong = self.info().subsong;
        let source = self.source().map(ToString::to_string);
        source.is_some_and(|source| self.add(&source, Some(subsong)))
    }

    /// Removes the playlist entry in `row`, if there is one. The others keep their order.
    pub fn remove(&mut self, row: usize) -> bool {
        let Some(item) = self.arrangement.item(row) else {
            return false;
        };
        self.playlist.remove(item);
        self.arrangement.remove(row);
        for queue in self.queues() {
            queue.forget(row);
        }
        self.move_current(|other| without(row, other));
        true
    }

    /// Shows the playlist in another order, and plays on in it.
    pub fn arrange(&mut self, new: Arrangement) {
        if new == self.arrangement {
            return;
        }
        let old = std::mem::replace(&mut self.arrangement, new.clone());
        for queue in self.queues() {
            queue.rearrange(&old, &new);
        }
        self.move_current(|row| new.row_of(old.item(row)?));
    }

    /// Plays on in the order of `list` if the music comes from the same place.
    pub fn follow(&mut self, list: &List) {
        for queue in self.queues() {
            queue.follow(list);
        }
    }

    /// What the music goes on with, now and if the tune on its way arrives.
    fn queues(&mut self) -> impl Iterator<Item = &mut Queue> {
        let chosen = self.pending.as_mut().and_then(|it| it.chosen.as_mut());
        [self.active.as_mut(), chosen].into_iter().flatten()
    }

    /// Lasts until the user asks for music, even if another tune arrives.
    pub fn toggle_pause(&mut self) {
        self.flip_pause();
        self.keep_paused = self.paused() && self.pending.is_some();
    }

    /// Lasts until another tune arrives, if the user does not end it.
    pub fn pause(&mut self) {
        if !self.paused() {
            self.flip_pause();
        }
    }

    fn flip_pause(&mut self) {
        self.player.toggle_pause();
        self.clock.run(!self.player.is_paused());
    }

    /// What to show now, and why the tune broke off if it just did.
    pub fn poll(&mut self) -> (Voices, Option<String>) {
        let snapshot = self.player.poll();
        let crash = match snapshot.event {
            Some(Event::Failed(why)) => Some(why),
            Some(Event::Ended) => {
                self.stage = Stage::Ended;
                None
            }
            None => None,
        };
        (snapshot.voices, crash)
    }

    /// As it is saved.
    pub const fn playlist(&self) -> &Playlist {
        &self.playlist
    }

    pub const fn arrangement(&self) -> &Arrangement {
        &self.arrangement
    }

    /// Steps the emulated hardware to its next variant.
    pub fn cycle_hardware(&mut self) {
        self.player.cycle_hardware();
    }

    /// How long the current subsong has played, without pauses.
    pub fn elapsed(&self) -> Duration {
        self.clock.elapsed()
    }

    /// The callback for the audio thread.
    pub fn audio_source(&self) -> impl FnMut(&mut [Frame]) + Send + 'static {
        self.player.audio_source()
    }

    /// One callback from the sound card.
    #[cfg(test)]
    pub fn play_buffer(&self) {
        self.audio_source()(&mut [Frame::default(); 2]);
    }

    /// Whether a track has to arrive, or be cancelled.
    #[cfg(test)]
    pub const fn is_waiting(&self) -> bool {
        self.pending.is_some()
    }

    #[cfg(any(test, feature = "testing"))]
    pub fn skip_ahead(&mut self, by: Duration) {
        self.clock.before += by;
    }

    pub const fn info(&self) -> &TuneInfo {
        self.player.info()
    }

    /// Where the current tune came from.
    pub fn source(&self) -> Option<&str> {
        self.current.as_ref().map(|it| it.source.as_str())
    }

    /// The current tune, as it was chosen.
    pub fn track(&self) -> Option<&Track> {
        self.current.as_ref().map(|it| &it.track)
    }

    /// As [`track`](Self::track), with its [`source`](Self::source).
    pub fn playing(&self) -> Option<(&Track, &str)> {
        self.track().zip(self.source())
    }

    /// The row of the playlist that the current tune is from, if it is. Unlike
    /// [`queue_row`](Self::queue_row), this never is an entry yet to arrive.
    pub fn playing_row(&self) -> Option<usize> {
        self.current.as_ref()?.row
    }

    /// Keeps the current tune at its entry when the rows of the playlist move.
    fn move_current(&mut self, moved: impl FnOnce(usize) -> Option<usize>) {
        if let Some(current) = &mut self.current {
            current.row = current.row.and_then(moved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::testing::module_from;
    use crate::engine::{Engine, Frame, Progress};

    /// Has two subsongs if its name says so.
    struct Fake {
        subsong: u16,
        subsongs: u16,
        crashes: bool,
    }

    impl Engine for Fake {
        fn render(&mut self, _: &mut [Frame]) -> Result<Progress, EngineError> {
            if self.crashes {
                return Err(EngineError::Failed("crashed".into()));
            }
            Ok(Progress::Ended)
        }

        fn select_subsong(&mut self, subsong: u16) -> Result<(), EngineError> {
            self.subsong = subsong;
            Ok(())
        }

        fn info(&self) -> TuneInfo {
            TuneInfo {
                subsong: self.subsong,
                subsongs: self.subsongs,
                ..TuneInfo::default()
            }
        }

        fn voices(&self) -> Voices {
            Voices::default()
        }
    }

    fn open(module: &Module, subsong: Option<u16>) -> Result<Box<dyn Engine>, EngineError> {
        let subsongs = if module.source.contains("two") { 2 } else { 1 };
        let subsong = subsong.unwrap_or(1);
        if module.source.contains("bad") {
            return Err(EngineError::Failed("bad".into()));
        }
        if subsong > subsongs {
            return Err(EngineError::NoSuchSubsong { subsong, subsongs });
        }
        let crashes = module.source.contains("crashes");
        Ok(Box::new(Fake {
            subsong,
            subsongs,
            crashes,
        }))
    }

    /// A sequencer, and what it wants loaded. Tunes arrive when told to: those
    /// called "lost" cannot be loaded, and those called "bad" do not open.
    struct Desk {
        sequencer: Sequencer,
        wanted: Option<Track>,
    }

    impl Desk {
        fn with(entries: &[&str], start: Start) -> Self {
            let mut playlist = Playlist::default();
            for entry in entries {
                playlist.add(entry, None);
            }
            Self::of(playlist, start)
        }

        fn of(playlist: Playlist, start: Start) -> Self {
            let player = Player::new(Box::new(open));
            let sequencer = Sequencer::new(player, playlist, Duration::from_secs(180), start);
            Self {
                sequencer,
                wanted: None,
            }
        }

        fn starting(entries: &[&str]) -> Self {
            let mut desk = Self::with(entries, Start::Playlist(None));
            desk.time_is_up();
            desk.arrive().unwrap();
            desk
        }

        /// The current subsong's time is up.
        fn time_is_up(&mut self) {
            let step = self.sequencer.advance(Some(Duration::ZERO)).unwrap();
            self.wanted = step.map(|step| step.track).or(self.wanted.take());
        }

        fn arrive(&mut self) -> Result<(), Trouble> {
            let Some(track) = self.wanted.take() else {
                return Ok(());
            };
            let name = track.name();
            self.sequencer.arrived(if name.contains("lost") {
                Err(io::Error::other("lost"))
            } else {
                Ok(module_from(name, b""))
            })
        }

        fn choose(&mut self, entry: usize) {
            self.wanted = self.sequencer.choose(Choice::Entry(entry));
        }

        fn choose_in(&mut self, folder: &[&str], current: usize) {
            let list = List::of_tunes("folder", folder);
            let choice = Choice::Listing { list, row: current };
            self.wanted = self.sequencer.choose(choice);
        }

        fn cancel(&mut self) {
            self.wanted = None;
            self.sequencer.cancel(None);
        }

        /// What plays after the current subsong, or still does.
        fn next(&mut self) -> &str {
            self.time_is_up();
            self.arrive().unwrap();
            self.playing()
        }

        fn playing(&self) -> &str {
            self.sequencer.source().unwrap_or_default()
        }
    }

    #[test]
    fn playlist_plays_in_order_and_repeats_its_last() {
        let mut desk = Desk::starting(&["a", "b", "c"]);
        assert_eq!(desk.playing(), "a");
        assert_eq!([(); 3].map(|()| desk.next().to_string()), ["b", "c", "c"]);
    }

    #[test]
    fn every_subsong_plays_before_the_next_tune() {
        let mut desk = Desk::starting(&["two", "b"]);
        assert_eq!(desk.next(), "two");
        assert_eq!(desk.sequencer.info().subsong, 2);
        assert_eq!(desk.next(), "b");
    }

    // Invariant: the music goes on where it was while the list on screen lacks the tune,
    // and follows as soon as one has it.
    #[test]
    fn lists_without_the_tune_are_left_alone() {
        let mut desk = Desk::with(&[], Start::Idle);
        desk.choose_in(&["a", "b"], 0);
        desk.arrive().unwrap();
        let without = List::of_tunes("folder", &["x", "y"]);
        for _ in 0..2 {
            desk.sequencer.follow(&without);
        }
        assert_eq!(desk.next(), "b");
        desk.sequencer
            .follow(&List::of_tunes("folder", &["b", "z"]));
        assert_eq!(desk.next(), "z");
    }

    // Invariant: that a list lacks one tune says nothing about the next.
    #[test]
    fn lists_with_the_next_tune_are_followed_then() {
        let mut desk = Desk::with(&[], Start::Idle);
        desk.choose_in(&["a", "b", "c"], 0);
        desk.arrive().unwrap();
        let list = List::of_tunes("folder", &["b", "z"]);
        desk.sequencer.follow(&list);
        assert_eq!(desk.next(), "b");
        desk.sequencer.follow(&list);
        assert_eq!(desk.next(), "z");
    }

    // Invariant: the end of a tune moves on once, however long loading takes.
    #[test]
    fn slow_tune_is_not_passed_over() {
        let mut desk = Desk::starting(&["a", "b", "c"]);
        for _ in 0..3 {
            desk.time_is_up();
        }
        desk.arrive().unwrap();
        assert_eq!(desk.playing(), "b");
    }

    #[test]
    fn nothing_starts_by_itself() {
        let mut desk = Desk::with(&["a"], Start::Idle);
        assert_eq!(desk.next(), "");
    }

    #[test]
    fn playlist_goes_on_from_the_entry_the_player_has() {
        let mut desk = Desk::with(&["a", "b", "c", "d"], Start::Playing(1));
        assert!(desk.sequencer.advance(None).unwrap().is_none());
        assert_eq!(desk.next(), "c");
    }

    // Invariant: a tune that just failed is not what follows.
    #[test]
    fn broken_last_entry_is_tried_only_once() {
        for broken in ["lost", "bad"] {
            let mut desk = Desk::starting(&["a", broken]);
            desk.time_is_up();
            assert_eq!(desk.arrive(), Err(Trouble::Skipped(broken.into())));
            desk.time_is_up();
            assert!(desk.wanted.is_none());
        }
    }

    #[test]
    fn broken_entry_is_passed() {
        for broken in ["lost", "bad"] {
            let mut desk = Desk::with(&[broken, "b"], Start::Playlist(None));
            desk.time_is_up();
            assert_eq!(desk.arrive(), Err(Trouble::Skipped(broken.into())));
            assert_eq!(desk.next(), "b");
        }
    }

    #[test]
    fn folder_plays_in_order_and_starts_over() {
        let mut desk = Desk::with(&["a"], Start::Idle);
        desk.choose_in(&["x", "y", "z"], 1);
        desk.arrive().unwrap();
        assert_eq!(desk.playing(), "y");
        assert_eq!([(); 3].map(|()| desk.next().to_string()), ["z", "x", "y"]);
    }

    #[test]
    fn only_tune_in_a_folder_plays_once() {
        let mut desk = Desk::with(&["a"], Start::Idle);
        desk.choose_in(&["x"], 0);
        desk.arrive().unwrap();
        desk.time_is_up();
        assert!(desk.wanted.is_none());
    }

    #[test]
    fn broken_tunes_in_a_folder_are_passed() {
        let mut desk = Desk::with(&[], Start::Idle);
        desk.choose_in(&["x", "bad", "lost", "y"], 0);
        desk.arrive().unwrap();
        for broken in ["bad", "lost"] {
            desk.time_is_up();
            assert_eq!(desk.arrive(), Err(Trouble::Skipped(broken.into())));
        }
        assert_eq!(desk.next(), "y");
    }

    #[test]
    fn music_goes_on_from_the_list_chosen_last() {
        let mut desk = Desk::starting(&["a", "b", "c"]);
        desk.choose_in(&["x", "y"], 0);
        desk.arrive().unwrap();
        assert_eq!(desk.next(), "y");
        desk.choose(1);
        desk.arrive().unwrap();
        assert_eq!(desk.next(), "c");
    }

    type Pick = fn(&mut Desk);

    // Invariant: a choice that never arrives leaves the queue as it was.
    macro_rules! lost_choice_tests {
        ($($name:ident: $pick:expr => $trouble:expr;)*) => {$(
            #[test]
            fn $name() {
                let pick: Pick = $pick;
                for gives_up in [true, false] {
                    let mut desk = Desk::starting(&["a", "b", "c", "lost"]);
                    pick(&mut desk);
                    if gives_up {
                        desk.cancel();
                    } else {
                        assert_eq!(desk.arrive(), Err($trouble("lost".into())));
                    }
                    assert_eq!(desk.playing(), "a");
                    assert_eq!(desk.next(), "b");
                    // The same goes for a folder.
                    desk.choose_in(&["x", "y"], 0);
                    desk.arrive().unwrap();
                    pick(&mut desk);
                    if gives_up {
                        desk.cancel();
                    } else {
                        desk.arrive().unwrap_err();
                    }
                    assert_eq!(desk.next(), "y");
                }
            }
        )*};
    }

    lost_choice_tests! {
        lost_entry_changes_nothing: |desk| desk.choose(3) => Trouble::Skipped;
        lost_tune_in_a_folder_changes_nothing:
            |desk| desk.choose_in(&["z", "lost"], 1) => Trouble::NotLoaded;
    }

    // Its turn is over too.
    #[test]
    fn next_entry_is_passed_once_given_up() {
        let mut desk = Desk::starting(&["a", "b", "c"]);
        desk.choose(1);
        desk.cancel();
        assert_eq!(desk.next(), "c");
    }

    #[test]
    fn first_entry_is_passed_once_given_up() {
        let mut desk = Desk::with(&["a", "b"], Start::Playlist(None));
        desk.choose(0);
        desk.cancel();
        assert_eq!(desk.next(), "b");
    }

    #[test]
    fn broken_last_entry_is_not_tried_after_it_was_chosen() {
        let mut desk = Desk::starting(&["a", "lost"]);
        desk.choose(1);
        desk.arrive().unwrap_err();
        desk.time_is_up();
        assert!(desk.wanted.is_none());
    }

    #[test]
    fn choosing_nothing_changes_nothing() {
        let mut desk = Desk::starting(&["a", "b"]);
        desk.choose(2);
        assert!(desk.wanted.is_none());
        assert_eq!(desk.next(), "b");
    }

    #[test]
    fn cancelled_next_tune_does_not_come_back() {
        let mut desk = Desk::starting(&["a", "b", "c"]);
        desk.time_is_up();
        desk.cancel();
        desk.time_is_up();
        assert!(desk.wanted.is_none());
        desk.choose(1);
        desk.arrive().unwrap();
        assert_eq!(desk.next(), "c");
    }

    #[test]
    fn choice_given_up_after_the_end_starts_the_clock_again() {
        let mut desk = Desk::starting(&["a", "b"]);
        desk.choose(1);
        desk.sequencer.skip_ahead(Duration::from_secs(200));
        desk.cancel();
        assert!(desk.sequencer.elapsed() < Duration::from_secs(1));
        // But one given up before leaves it alone.
        desk.choose(1);
        desk.sequencer.skip_ahead(Duration::from_secs(100));
        desk.cancel();
        assert!(desk.sequencer.elapsed() >= Duration::from_secs(100));
    }

    // Invariant: removing entries keeps the order of the rest, also while one of
    // them loads.
    macro_rules! removal_tests {
        ($($name:ident: $removed:expr => $next:expr;)*) => {$(
            #[test]
            fn $name() {
                // Chosen, or in turn.
                for chosen in [true, false] {
                    let mut desk = Desk::starting(&["a", "b", "c", "d"]);
                    if chosen {
                        desk.choose(1);
                    } else {
                        desk.time_is_up();
                    }
                    desk.sequencer.remove($removed);
                    desk.arrive().unwrap();
                    assert_eq!(desk.playing(), "b");
                    assert_eq!(desk.next(), $next);
                }
            }
        )*};
    }

    removal_tests! {
        removing_an_earlier_entry: 0 => "c";
        removing_the_one_that_loads: 1 => "c";
        removing_the_one_after: 2 => "d";
        removing_the_last: 3 => "c";
        removing_none: 4 => "c";
    }

    #[test]
    fn emptied_playlist_plays_nothing() {
        let mut desk = Desk::starting(&["a"]);
        desk.sequencer.remove(0);
        desk.time_is_up();
        assert!(desk.wanted.is_none());
    }

    /// A small generator, so that a failure can be repeated.
    struct Dice(u32);

    impl Dice {
        fn below(&mut self, count: usize) -> usize {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 16) as usize % count
        }
    }

    /// The playlist by name instead of position.
    struct Model {
        entries: Vec<String>,
        rest: Vec<String>,
    }

    impl Model {
        fn after(&self, index: usize) -> Vec<String> {
            self.entries[index + 1..].to_vec()
        }

        fn remove(&mut self, index: usize) {
            let gone = self.entries.remove(index);
            self.rest.retain(|name| *name != gone);
        }

        fn next(&mut self) -> String {
            if self.rest.is_empty() {
                return self.entries.last().unwrap().clone();
            }
            self.rest.remove(0)
        }
    }

    // Invariant: whatever the user does, the order is that of the playlist.
    #[test]
    fn order_survives_anything() {
        for seed in 0..200 {
            let mut dice = Dice(seed);
            let names: Vec<_> = (0..12).map(|i| format!("tune {i}")).collect();
            let entries: Vec<_> = names.iter().map(String::as_str).collect();
            let mut desk = Desk::starting(&entries);
            let rest = names[1..].to_vec();
            let mut model = Model {
                entries: names,
                rest,
            };
            while model.entries.len() > 1 {
                let index = dice.below(model.entries.len());
                match dice.below(4) {
                    0 => {
                        desk.sequencer.remove(index);
                        model.remove(index);
                    }
                    1 => {
                        desk.choose(index);
                        desk.cancel();
                        if model.rest.first() == Some(&model.entries[index]) {
                            model.rest.remove(0);
                        }
                    }
                    2 => {
                        desk.choose(index);
                        model.rest = model.after(index);
                        let other = dice.below(model.entries.len());
                        desk.sequencer.remove(other);
                        model.remove(other);
                        desk.arrive().unwrap();
                    }
                    _ => assert_eq!(desk.next(), model.next(), "seed {seed}"),
                }
            }
        }
    }

    // Invariant: a pause holds until the user asks for music.
    #[test]
    fn pause_holds_until_the_user_asks_for_music() {
        let mut desk = Desk::starting(&["a", "b", "two"]);
        desk.sequencer.toggle_pause();
        desk.time_is_up();
        assert!(desk.sequencer.paused() && desk.wanted.is_none());
        desk.sequencer.toggle_pause();
        // While a tune loads.
        desk.time_is_up();
        desk.sequencer.toggle_pause();
        desk.arrive().unwrap();
        assert_eq!(desk.playing(), "b");
        assert!(desk.sequencer.paused());
        // Choosing a tune, or a subsong, is asking.
        desk.choose(2);
        desk.arrive().unwrap();
        assert!(!desk.sequencer.paused());
        desk.choose(0);
        desk.sequencer.toggle_pause();
        desk.sequencer.goto_song(2).unwrap();
        assert!(!desk.sequencer.paused());
        desk.arrive().unwrap();
        assert!(!desk.sequencer.paused());
    }

    #[test]
    fn added_entry_is_the_last_row() {
        let mut desk = Desk::starting(&["a", "b"]);
        assert!(desk.sequencer.add("c", None));
        desk.choose(2);
        desk.arrive().unwrap();
        assert_eq!(desk.playing(), "c");
    }

    // Such as for an error.
    #[test]
    fn pause_by_the_program_ends_with_the_next_tune() {
        let mut desk = Desk::starting(&["a", "b"]);
        desk.choose(1);
        for _ in 0..2 {
            desk.sequencer.pause();
            assert!(desk.sequencer.paused());
        }
        desk.arrive().unwrap();
        assert!(!desk.sequencer.paused());
    }

    #[test]
    fn clock_stands_still_during_a_pause() {
        let mut desk = Desk::starting(&["a"]);
        desk.sequencer.skip_ahead(Duration::from_secs(5));
        desk.sequencer.pause();
        let elapsed = desk.sequencer.elapsed();
        assert!(elapsed >= Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(desk.sequencer.elapsed(), elapsed);
        desk.sequencer.toggle_pause();
        assert!(desk.sequencer.elapsed() >= elapsed);
    }

    #[test]
    fn end_is_remembered_and_crashes_are_told() {
        let mut desk = Desk::starting(&["a", "b"]);
        desk.sequencer.play_buffer();
        assert_eq!(desk.sequencer.poll().1, None);
        let step = desk.sequencer.advance(None).unwrap();
        assert!(matches!(
            step,
            Some(Step {
                cue: Cue::Entry(1),
                ..
            })
        ));
        desk.choose_in(&["crashes"], 0);
        desk.arrive().unwrap();
        desk.sequencer.play_buffer();
        assert_eq!(desk.sequencer.poll().1, Some("crashed".into()));
    }

    // Invariant: the user gets the subsong asked for, or is told why not. A saved
    // one is only a hint.
    #[test]
    fn subsong_asked_for_is_strict_and_a_saved_one_is_not() {
        let mut playlist = Playlist::default();
        playlist.add("two", Some(9));
        playlist.add("two", Some(2));
        let mut desk = Desk::of(playlist.clone(), Start::Playlist(None));
        desk.time_is_up();
        desk.arrive().unwrap();
        assert_eq!(desk.sequencer.info().subsong, 1);

        let mut desk = Desk::of(playlist.clone(), Start::Playlist(Some(2)));
        desk.time_is_up();
        desk.arrive().unwrap();
        assert_eq!(desk.sequencer.info().subsong, 2);

        let mut desk = Desk::of(playlist, Start::Playlist(Some(3)));
        desk.time_is_up();
        let why = "no subsong 3; the tune has 2".to_string();
        assert_eq!(desk.arrive(), Err(Trouble::Skipped(why)));
        // It was for the first tune alone.
        assert_eq!(desk.next(), "two");
        assert_eq!(desk.sequencer.info().subsong, 2);
    }

    #[test]
    fn choice_given_up_after_the_end_lets_the_queue_go_on() {
        let mut desk = Desk::starting(&["a", "b"]);
        desk.choose_in(&["x", "y"], 0);
        desk.sequencer.play_buffer();
        desk.sequencer.poll();
        desk.cancel();
        assert_eq!(desk.next(), "b");
    }

    #[test]
    fn broken_last_entry_is_remembered_until_another_tune_plays() {
        let mut desk = Desk::starting(&["a", "lost"]);
        desk.choose(1);
        desk.arrive().unwrap_err();
        desk.choose_in(&["also lost"], 0);
        desk.arrive().unwrap_err();
        desk.time_is_up();
        assert!(desk.wanted.is_none());
    }

    #[test]
    fn subsong_of_the_tune_at_the_start_can_be_added() {
        let mut playlist = Playlist::default();
        playlist.add("two", None);
        let mut player = Player::new(Box::new(open));
        player.play(&module_from("two", b""), Some(2)).unwrap();
        let length = Duration::from_secs(180);
        let mut sequencer = Sequencer::new(player, playlist, length, Start::Playing(0));
        assert!(sequencer.add_current());
        assert!(!sequencer.add_current());
        assert_eq!(sequencer.playlist().entries[1].subsong, Some(2));
    }

    // Invariant: a choice that never arrives passes nothing over.
    #[test]
    fn tune_comes_back_after_the_choice_that_replaced_it() {
        for gives_up in [true, false] {
            let mut desk = Desk::starting(&["a", "b", "c"]);
            desk.time_is_up();
            for _ in 0..2 {
                desk.choose_in(&["lost"], 0);
            }
            if gives_up {
                desk.cancel();
            } else {
                desk.arrive().unwrap_err();
            }
            assert_eq!(desk.next(), "b");
            assert_eq!(desk.next(), "c");
        }
    }

    #[test]
    fn tune_does_not_come_back_after_a_choice_that_plays() {
        let mut desk = Desk::starting(&["a", "b", "c"]);
        desk.time_is_up();
        desk.choose_in(&["x", "y"], 0);
        desk.arrive().unwrap();
        assert_eq!(desk.next(), "y");
    }

    // The user went on to where it is.
    #[test]
    fn tune_does_not_come_back_after_a_choice_that_does_not_open() {
        let mut desk = Desk::starting(&["a", "b", "c"]);
        desk.time_is_up();
        desk.choose_in(&["bad", "y"], 0);
        desk.arrive().unwrap_err();
        assert_eq!(desk.next(), "y");
    }

    // The same file, but not the same entry.
    #[test]
    fn tune_comes_back_after_another_of_its_subsongs_is_given_up() {
        let mut playlist = Playlist::default();
        for (source, subsong) in [("a", None), ("two", Some(1)), ("c", None), ("two", Some(2))] {
            playlist.add(source, subsong);
        }
        let mut desk = Desk::of(playlist, Start::Playing(0));
        desk.time_is_up();
        desk.choose(3);
        desk.cancel();
        assert_eq!(desk.next(), "two");
        assert_eq!(desk.sequencer.info().subsong, 1);
    }

    #[test]
    fn tune_does_not_come_back_once_given_up_itself() {
        let mut desk = Desk::starting(&["a", "b", "c"]);
        desk.time_is_up();
        desk.choose(1);
        desk.cancel();
        assert_eq!(desk.next(), "c");
    }

    // Invariant: the subsong asked for is for the first tune alone.
    #[test]
    fn subsong_asked_for_is_not_kept_for_later() {
        let start = Start::Playlist(Some(2));
        let mut desk = Desk::with(&[], start);
        desk.time_is_up();
        desk.choose_in(&["x", "two"], 0);
        desk.arrive().unwrap();
        assert_eq!(desk.next(), "two");
        assert_eq!(desk.sequencer.info().subsong, 1);

        let mut desk = Desk::with(&["two"], start);
        desk.time_is_up();
        desk.choose_in(&["x"], 0);
        desk.cancel();
        assert_eq!(desk.next(), "two");
        assert_eq!(desk.sequencer.info().subsong, 2);
    }
}
