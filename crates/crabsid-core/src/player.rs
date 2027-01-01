// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Playback shared by the UI and the audio thread, whatever the engine.

use crate::engine::{Engine, EngineError, Frame, Module, Progress, SILENCE, TuneInfo, Voices};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Starts a module at a subsong, or at its own default.
pub type Opener = Box<dyn Fn(&Module, Option<u16>) -> Result<Box<dyn Engine>, EngineError> + Send>;

/// Something that happened on the audio thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The tune played to its end.
    Ended,
    /// The engine broke down, with its message.
    Failed(String),
}

/// The player at one moment, for the display.
#[derive(Debug, Default)]
pub struct Snapshot {
    pub voices: Voices,
    /// Reported once, then gone.
    pub event: Option<Event>,
}

/// Plays one tune at a time; idle and silent until the first.
pub struct Player {
    open: Opener,
    deck: Arc<Mutex<Deck>>,
    /// Kept here so the UI can read it without locking.
    info: TuneInfo,
}

/// What the audio thread shares. Never locked while an engine loads or changes
/// subsong, as either could outlast the sound card's buffer.
#[derive(Default)]
struct Deck {
    /// Absent before the first tune and while a subsong is being set up.
    engine: Option<Box<dyn Engine>>,
    paused: bool,
    /// The tune ended or broke down; unpausing must not bring it back.
    halted: bool,
    event: Option<Event>,
}

impl Deck {
    /// The only way sound leaves the player, so every silent state is silent.
    fn fill(&mut self, out: &mut [Frame]) {
        let audible = self.is_audible();
        let Some(engine) = self.engine.as_mut().filter(|_| audible) else {
            out.fill(SILENCE);
            return;
        };
        match engine.render(out) {
            Ok(Progress::Playing) => {}
            Ok(Progress::Ended) => self.halt(Event::Ended),
            Err(why) => {
                out.fill(SILENCE);
                self.halt(Event::Failed(why.to_string()));
            }
        }
    }

    const fn is_audible(&self) -> bool {
        !self.paused && !self.halted
    }

    fn halt(&mut self, event: Event) {
        self.halted = true;
        self.event = Some(event);
    }

    fn voices(&self) -> Voices {
        let voices = self.engine.as_ref().map(|engine| engine.voices());
        let voices = voices.unwrap_or_default();
        if self.is_audible() {
            voices
        } else {
            voices.silenced()
        }
    }
}

impl Player {
    pub fn new(open: Opener) -> Self {
        Self {
            open,
            deck: Arc::default(),
            info: TuneInfo::default(),
        }
    }

    /// The callback for the audio thread.
    pub fn audio_source(&self) -> impl FnMut(&mut [Frame]) + Send + 'static {
        let deck = Arc::clone(&self.deck);
        move |out| lock(&deck).fill(out)
    }

    /// Replaces the current tune, which plays on until the new one is ready and
    /// is left as it was if there is an error.
    pub fn play(&mut self, module: &Module, subsong: Option<u16>) -> Result<(), EngineError> {
        let engine = (self.open)(module, subsong)?;
        self.info = engine.info();
        let started = Deck {
            engine: Some(engine),
            ..Deck::default()
        };
        // Bound to a name so the old engine is freed after the lock is.
        let _old = std::mem::replace(&mut *self.deck(), started);
        Ok(())
    }

    /// As [`play`](Self::play), at the subsong `asked` for or else the one that
    /// was `saved`. The latter is only a hint: playlists outlive the files they
    /// point to.
    pub fn play_saved(
        &mut self,
        module: &Module,
        asked: Option<u16>,
        saved: Option<u16>,
    ) -> Result<(), EngineError> {
        if asked.is_some() {
            return self.play(module, asked);
        }
        match self.play(module, saved) {
            Err(EngineError::NoSuchSubsong { .. }) => self.play(module, None),
            outcome => outcome,
        }
    }

    /// Restarts the tune at `subsong`. If the engine fails there, the player
    /// stays silent on that subsong until another is chosen.
    pub fn select_subsong(&mut self, subsong: u16) -> Result<(), EngineError> {
        let subsongs = self.info.subsongs;
        if !(1..=subsongs).contains(&subsong) {
            return Err(EngineError::NoSuchSubsong { subsong, subsongs });
        }
        let Some(mut engine) = self.deck().engine.take() else {
            return Ok(());
        };
        let outcome = engine.select_subsong(subsong);
        match outcome {
            Ok(()) => self.info = engine.info(),
            // The engine may not know where it is; the user must be able to
            // step on from here.
            Err(_) => self.info.subsong = subsong,
        }

        let mut deck = self.deck();
        deck.engine = Some(engine);
        deck.event = None;
        deck.halted = outcome.is_err();
        deck.paused &= outcome.is_err();
        outcome
    }

    pub fn toggle_pause(&mut self) {
        let mut deck = self.deck();
        deck.paused = !deck.paused;
    }

    pub fn is_paused(&self) -> bool {
        self.deck().paused
    }

    /// Whether a tune has more to play, even if it is paused.
    pub fn has_more(&self) -> bool {
        let deck = self.deck();
        deck.engine.is_some() && !deck.halted
    }

    /// Whether to [`poll`](Self::poll) again: the tune may end or break down at any
    /// time, or just did.
    pub fn is_eventful(&self) -> bool {
        let deck = self.deck();
        deck.event.is_some() || deck.engine.is_some() && deck.is_audible()
    }

    /// Steps to the engine's next hardware variant, if it has any.
    pub fn cycle_hardware(&mut self) {
        let hardware = self.deck().engine.as_mut().map(|engine| {
            engine.cycle_hardware();
            engine.info().hardware
        });
        self.info.hardware = hardware.unwrap_or_default();
    }

    /// The current tune; blank before the first.
    pub const fn info(&self) -> &TuneInfo {
        &self.info
    }

    /// What to display now, and what happened since the last call.
    pub fn poll(&mut self) -> Snapshot {
        let mut deck = self.deck();
        Snapshot {
            voices: deck.voices(),
            event: deck.event.take(),
        }
    }

    fn deck(&self) -> MutexGuard<'_, Deck> {
        lock(&self.deck)
    }
}

/// A deck left by a panicking engine is still safe to replace, so carry on.
fn lock(deck: &Mutex<Deck>) -> MutexGuard<'_, Deck> {
    deck.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Trace, Voice};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    /// Loud enough that silence can only come from the player.
    const TONE: Frame = [0.5, -0.25];
    const SUBSONGS: u16 = 3;
    const BUFFER: usize = 8;

    type AudioSource = Box<dyn FnMut(&mut [Frame]) + Send>;
    /// Lets the fake play audio while the player waits for it.
    type Tap = Arc<Mutex<Option<AudioSource>>>;

    /// What a [`Fake`] does, chosen by the module's first byte.
    const STEADY: u8 = 0;
    const ENDS: u8 = 1;
    const CRASHES: u8 = 2;
    const WILL_NOT_OPEN: u8 = 3;
    const BAD_SECOND_SUBSONG: u8 = 4;

    /// Four voices and an end.
    struct Fake {
        kind: u8,
        subsong: u16,
        hardware: u8,
        tap: Tap,
    }

    fn failure(why: &str) -> EngineError {
        EngineError::Failed(why.into())
    }

    /// Runs the audio callback as the audio thread could right now. Deadlocks
    /// (and so fails) if the player holds its lock.
    fn pull_from(tap: &Tap) {
        if let Some(source) = tap.lock().unwrap().as_mut() {
            source(&mut [TONE; BUFFER]);
        }
    }

    impl Engine for Fake {
        fn render(&mut self, out: &mut [Frame]) -> Result<Progress, EngineError> {
            out.fill(TONE);
            match self.kind {
                ENDS => Ok(Progress::Ended),
                CRASHES if self.subsong == 1 => Err(failure("crashed")),
                _ => Ok(Progress::Playing),
            }
        }

        fn select_subsong(&mut self, subsong: u16) -> Result<(), EngineError> {
            pull_from(&self.tap);
            if self.kind == BAD_SECOND_SUBSONG && subsong == 2 {
                return Err(failure("bad subsong"));
            }
            self.subsong = subsong;
            Ok(())
        }

        fn cycle_hardware(&mut self) {
            self.hardware += 1;
        }

        fn info(&self) -> TuneInfo {
            TuneInfo {
                title: format!("tune {}", self.kind),
                subsong: self.subsong,
                subsongs: SUBSONGS,
                hardware: self.hardware.to_string(),
                // Some formats name each subsong.
                released: format!("part {}", self.subsong),
                ..TuneInfo::default()
            }
        }

        fn voices(&self) -> Voices {
            let voice = Voice {
                level: 1.0,
                scope: vec![-1.0; 4],
            };
            Voices {
                voices: vec![voice; 4],
                trace: Trace::Waveform,
                ..Voices::default()
            }
        }
    }

    fn module(kind: u8) -> Module {
        crate::engine::testing::module(&[kind])
    }

    fn player_with(tap: &Tap) -> Player {
        let tap = Arc::clone(tap);
        Player::new(Box::new(move |module, subsong| {
            pull_from(&tap);
            match module.bytes[0] {
                WILL_NOT_OPEN => Err(failure("will not open")),
                _ if subsong > Some(SUBSONGS) => Err(EngineError::NoSuchSubsong {
                    subsong: subsong.unwrap(),
                    subsongs: SUBSONGS,
                }),
                kind => Ok(Box::new(Fake {
                    kind,
                    subsong: subsong.unwrap_or(1),
                    hardware: 0,
                    tap: Arc::clone(&tap),
                })),
            }
        }))
    }

    fn playing(kind: u8) -> Player {
        let mut player = player_with(&Tap::default());
        player.play(&module(kind), None).unwrap();
        player
    }

    fn pull(player: &Player) -> Vec<Frame> {
        // Stale data, so that forgetting to write shows up.
        let mut out = vec![[0.9; 2]; BUFFER];
        player.audio_source()(&mut out);
        out
    }

    macro_rules! assert_plays {
        ($player:expr) => {
            assert_eq!(pull(&$player), vec![TONE; BUFFER])
        };
    }

    macro_rules! assert_silent {
        ($player:expr) => {
            assert_eq!(pull(&$player), vec![SILENCE; BUFFER])
        };
    }

    macro_rules! assert_meters {
        ($player:expr, $level:expr, $scope:expr) => {
            let voices = $player.poll().voices;
            assert_eq!(voices.voices.len(), 4);
            assert_eq!(voices.trace, Trace::Waveform);
            for voice in &voices.voices {
                assert_eq!((voice.level, voice.scope[0]), ($level, $scope));
            }
        };
    }

    // Invariant: silence unless a tune is playing.
    #[test]
    fn idle_player_is_silent() {
        let mut player = player_with(&Tap::default());
        assert_silent!(player);
        assert_eq!(player.poll().event, None);
        assert_eq!(player.info(), &TuneInfo::default());
    }

    #[test]
    fn plays_the_tune_and_its_meters() {
        let mut player = playing(STEADY);
        assert_plays!(player);
        assert_meters!(player, 1.0, -1.0);
        assert_eq!(player.info().title, "tune 0");
    }

    // Invariant: silence unless a tune is playing.
    #[test]
    fn paused_player_and_its_meters_are_silent() {
        let mut player = playing(STEADY);
        player.toggle_pause();
        assert!(player.is_paused());
        assert_silent!(player);
        assert_meters!(player, 0.0, 0.0);
        player.toggle_pause();
        assert_plays!(player);
    }

    // Invariant: an end is reported once, and is followed by silence.
    #[test]
    fn end_is_reported_once_then_silent() {
        let mut player = playing(ENDS);
        // The engine's last buffer still holds the tune's tail.
        assert_plays!(player);
        assert_silent!(player);
        assert_eq!(player.poll().event, Some(Event::Ended));
        assert_silent!(player);
        assert_eq!(player.poll().event, None);
        assert_meters!(player, 0.0, 0.0);
    }

    // Invariant: a failure is reported once, and unpausing does not revive it.
    #[test]
    fn crash_stays_silent_until_another_subsong() {
        let mut player = playing(CRASHES);
        assert_silent!(player);
        assert_eq!(player.poll().event, Some(Event::Failed("crashed".into())));
        assert_eq!(player.poll().event, None);
        player.toggle_pause();
        player.toggle_pause();
        assert_silent!(player);
        assert_eq!(player.poll().event, None);
        player.select_subsong(2).unwrap();
        assert_plays!(player);
    }

    // Invariant: a failed play leaves the current tune alone.
    #[test]
    fn failed_play_keeps_the_current_tune() {
        let mut player = playing(STEADY);
        player.select_subsong(2).unwrap();
        let before = player.info().clone();
        assert!(player.play(&module(WILL_NOT_OPEN), None).is_err());
        assert_eq!(player.info(), &before);
        assert_plays!(player);
    }

    // A stale playlist must not keep the program from starting.
    #[test]
    fn playlist_subsong_is_only_a_hint() {
        let mut player = playing(STEADY);
        let missing = Some(SUBSONGS + 1);
        assert!(player.play(&module(STEADY), missing).is_err());
        for (saved, played) in [(missing, 1), (Some(2), 2), (None, 1)] {
            player.play_saved(&module(STEADY), None, saved).unwrap();
            assert_eq!(player.info().subsong, played);
        }
        let broken = player.play_saved(&module(WILL_NOT_OPEN), None, None);
        assert!(broken.is_err());
    }

    // Invariant: the user gets the subsong asked for, or is told why not.
    #[test]
    fn subsong_asked_for_is_no_hint() {
        let mut player = playing(STEADY);
        player
            .play_saved(&module(STEADY), Some(2), Some(3))
            .unwrap();
        assert_eq!(player.info().subsong, 2);
        let missing = Some(SUBSONGS + 1);
        assert!(matches!(
            player.play_saved(&module(STEADY), missing, Some(3)),
            Err(EngineError::NoSuchSubsong { .. })
        ));
        assert_eq!(player.info().subsong, 2);
    }

    // A new tune starts afresh, whatever became of the last one.
    #[test]
    fn play_clears_pause_and_old_events() {
        let mut player = playing(ENDS);
        pull(&player);
        player.toggle_pause();
        player.play(&module(STEADY), Some(3)).unwrap();
        assert_eq!((player.is_paused(), player.poll().event), (false, None));
        assert_eq!(player.info().subsong, 3);
        assert_plays!(player);
    }

    // Invariant: subsongs outside the tune are refused and change nothing.
    #[test]
    fn subsong_out_of_range_changes_nothing() {
        let mut player = playing(STEADY);
        for subsong in [0, SUBSONGS + 1] {
            assert!(matches!(
                player.select_subsong(subsong),
                Err(EngineError::NoSuchSubsong { .. })
            ));
            assert_eq!(player.info().subsong, 1);
            assert_plays!(player);
        }
    }

    #[test]
    fn select_subsong_unpauses() {
        let mut player = playing(STEADY);
        player.toggle_pause();
        player.select_subsong(SUBSONGS).unwrap();
        assert_eq!(player.info().subsong, SUBSONGS);
        assert_plays!(player);
    }

    // The number must move on, or "next" would retry the broken one forever.
    #[test]
    fn subsong_brings_its_own_info() {
        let mut player = playing(STEADY);
        player.select_subsong(3).unwrap();
        assert_eq!(
            (player.info().subsong, &*player.info().released),
            (3, "part 3")
        );
    }

    #[test]
    fn broken_subsong_can_be_stepped_past() {
        let mut player = playing(BAD_SECOND_SUBSONG);
        assert!(player.select_subsong(2).is_err());
        assert_eq!(player.info().subsong, 2);
        assert_silent!(player);
        player.select_subsong(3).unwrap();
        assert_plays!(player);
    }

    #[test]
    fn cycling_hardware_updates_the_info() {
        let mut player = playing(STEADY);
        player.cycle_hardware();
        assert_eq!(player.info().hardware, "1");
        assert_plays!(player);
    }

    // Invariant: the audio thread never waits for an engine to load.
    #[test]
    fn audio_runs_while_an_engine_loads() {
        const DEADLOCK: Duration = Duration::from_secs(5);
        let (done, finished) = mpsc::channel();
        // On its own thread, so a deadlock fails the test instead of hanging it.
        thread::spawn(move || {
            let tap = Tap::default();
            let mut player = player_with(&tap);
            *tap.lock().unwrap() = Some(Box::new(player.audio_source()));
            for _ in 0..2 {
                player.play(&module(STEADY), None).unwrap();
            }
            player.select_subsong(2).unwrap();
            done.send(player.info().subsong).unwrap();
        });
        assert_eq!(finished.recv_timeout(DEADLOCK), Ok(2));
    }
}
