// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Plays a tune with the Amiga player that UADE has for it.

use super::companions::{Late, file_name, start_with};
use super::resample::Resampler;
use super::scopes::Scopes;
use super::subsongs::Subsongs;
use crate::engine::{Engine, EngineError, Frame, Module, Progress, SILENCE, TuneInfo, Voices};
use std::sync::Arc;
use std::time::Duration;
use uade::players::{BundledPlayer, Players};
use uade::{
    ChannelFrame, EndReason, FRAMES_PER_SECOND, ModuleInfo, Player, SCORE, Song, SongFiles,
    SongOptions, Status, StereoFrame,
};

/// Emulated time a player gets to start; the interface waits meanwhile. AHX,
/// among the slowest, needs one second.
const START_LIMIT: Duration = Duration::from_secs(15);

const HARDWARE: &str = "Amiga";

/// What it takes to start a tune, again for every subsong.
struct Tune {
    module: Arc<Module>,
    /// The file name alone: players derive the names of other files from it,
    /// which are then relative to the module's folder.
    name: String,
    players: Players,
    /// Absent if the module is a player itself.
    player: Option<&'static BundledPlayer>,
    options: SongOptions,
}

impl Tune {
    /// Slow: the player sets itself up in emulated time.
    fn start(&self, number: Option<u32>) -> Result<(Song, Late), EngineError> {
        let bytes = self.module.bytes.as_slice();
        let files = SongFiles {
            score: SCORE,
            player: match self.player {
                Some(player) => player.bytes(),
                None => bytes,
            },
            module: self.player.map(|_| bytes),
            name: &self.name,
        };
        let options = SongOptions {
            subsong: number,
            start_limit: START_LIMIT,
            ..self.options.clone()
        };
        start_with(
            self.players.clone(),
            Arc::clone(&self.module),
            |companions| Song::boot(files, &options, companions),
        )
        .map_err(|why| EngineError::Failed(Box::new(why)))
    }
}

/// A tune on an emulated Amiga.
pub struct UadeEngine {
    tune: Tune,
    /// Absent after a subsong would not start.
    song: Option<Song>,
    /// What the song asked for since it started.
    late: Late,
    subsongs: Subsongs,
    info: TuneInfo,
    sample_rate: u32,
    resampler: Resampler,
    scopes: Scopes,
}

impl UadeEngine {
    /// Starts `module` with `player`.
    pub fn new(
        module: Arc<Module>,
        players: &Players,
        player: &Player,
        subsong: Option<u16>,
        sample_rate: u32,
    ) -> Result<Self, EngineError> {
        let tune = Tune {
            name: file_name(&module),
            module,
            players: players.clone(),
            player: players.get(player.name()),
            options: player.song_options(),
        };
        // Only a tune at its default tells which subsongs there are.
        let (song, late) = tune.start(None)?;
        let range = song.subsongs();
        let subsongs = Subsongs::new(range);
        let current = range.map_or(1, |range| subsongs.subsong(range.current));
        let mut engine = Self {
            info: TuneInfo {
                subsong: current,
                subsongs: subsongs.count(),
                ..tune_info(&tune, &song, player.name())
            },
            tune,
            song: Some(song),
            late,
            subsongs,
            sample_rate,
            resampler: resampler(sample_rate),
            scopes: Scopes::default(),
        };
        if let Some(subsong) = subsong.filter(|subsong| *subsong != current) {
            engine.select_subsong(subsong)?;
        }
        Ok(engine)
    }

    fn progress(&self) -> Result<Progress, EngineError> {
        match self.song.as_ref().map(Song::status) {
            None | Some(Status::Ended(EndReason::SongEnd)) => Ok(Progress::Ended),
            Some(Status::Ended(why)) => Err(EngineError::Failed(
                self.late.explain(&why.to_string()).into(),
            )),
            Some(_) => Ok(Progress::Playing),
        }
    }
}

impl Engine for UadeEngine {
    fn render(&mut self, out: &mut [Frame]) -> Result<Progress, EngineError> {
        for frame in out {
            let source = || next_frame(self.song.as_mut(), &mut self.scopes);
            *frame = self.resampler.next(source);
        }
        self.progress()
    }

    /// Starts all over, as players cannot switch while they play.
    fn select_subsong(&mut self, subsong: u16) -> Result<(), EngineError> {
        if !self.subsongs.contains(subsong) {
            let subsongs = self.subsongs.count();
            return Err(EngineError::NoSuchSubsong { subsong, subsongs });
        }
        self.song = None;
        self.resampler = resampler(self.sample_rate);
        self.scopes = Scopes::default();
        // As asked for, since some players report another.
        self.info.subsong = subsong;
        let (song, late) = self.tune.start(self.subsongs.number(subsong))?;
        self.song = Some(song);
        self.late = late;
        Ok(())
    }

    fn info(&self) -> TuneInfo {
        self.info.clone()
    }

    fn voices(&self) -> Voices {
        self.scopes.voices()
    }
}

fn resampler(sample_rate: u32) -> Resampler {
    Resampler::new(FRAMES_PER_SECOND, f64::from(sample_rate))
}

/// The next frame at the Amiga's own rate; silence once the song is over.
fn next_frame(song: Option<&mut Song>, scopes: &mut Scopes) -> Frame {
    let Some(song) = song else {
        return SILENCE;
    };
    let mut frame = [StereoFrame::default()];
    let mut channels = [ChannelFrame::default()];
    song.render_with_channels(&mut frame, &mut channels);
    scopes.add(channels[0].levels);
    let [StereoFrame { left, right }] = frame;
    [left, right].map(|side| f32::from(side) / -f32::from(i16::MIN))
}

fn tune_info(tune: &Tune, song: &Song, player: &str) -> TuneInfo {
    let written = ModuleInfo::read(&tune.module.bytes);
    let reported = song.info();
    let title = written
        .title
        .or_else(|| named(reported.module_name.as_ref()));
    let player = named(reported.player_name.as_ref()).unwrap_or_else(|| player.to_string());
    TuneInfo {
        title: title.unwrap_or_else(|| tune.name.clone()),
        author: written.author.unwrap_or_default(),
        format: player,
        hardware: HARDWARE.into(),
        ..TuneInfo::default()
    }
}

/// Some players report a name without anything in it. Others may be out to
/// control the user's terminal.
fn named(name: Option<&String>) -> Option<String> {
    let name = name?.replace(char::is_control, "");
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::testing::{FAST, NORMAL, tracker_module};
    use super::*;
    use crate::engine::testing::{SAMPLE_RATE, engine_contract_tests, module, module_from, render};
    use uade::SubsongRange;

    const SECOND: usize = SAMPLE_RATE as usize;

    fn start(speed: u8, subsong: Option<u16>) -> Result<UadeEngine, EngineError> {
        let module = module_from("/music/tune", &tracker_module("Fixture", speed));
        let players = Players::all();
        let catalog = players.catalog();
        let player = catalog.detect(&module.bytes, "tune").unwrap().player;
        UadeEngine::new(Arc::new(module), &players, player, subsong, SAMPLE_RATE)
    }

    fn is_quiet(engine: &UadeEngine) -> bool {
        let voices = engine.voices().voices;
        voices.iter().all(|voice| voice.level == 0.0)
    }

    fn open(subsong: Option<u16>) -> Result<Box<dyn Engine>, EngineError> {
        Ok(Box::new(start(NORMAL, subsong)?))
    }

    engine_contract_tests! {
        contract: open,
    }

    #[test]
    fn tells_about_the_tune() {
        let info = open(None).unwrap().info();
        let expected = TuneInfo {
            title: "Fixture".into(),
            format: "Protracker and family".into(),
            hardware: "Amiga".into(),
            ..TuneInfo::default()
        };
        assert_eq!(info, expected);
    }

    // Channels 0 and 3 are on the left, 1 and 2 on the right.
    #[test]
    fn sounds_different_on_each_side() {
        let out = render(&mut start(NORMAL, None).unwrap(), SECOND, SECOND);
        assert!(out.iter().any(|[left, right]| left != right));
    }

    #[test]
    fn only_the_sounding_channels_move() {
        let mut engine = start(NORMAL, None).unwrap();
        render(&mut engine, SECOND / 2, SECOND / 2);
        let voices = engine.voices().voices;
        let sounding: Vec<_> = voices.iter().map(|voice| voice.level > 0.0).collect();
        assert_eq!(sounding, [true, false, false, false]);
    }

    // Invariant: the buffer is filled, and silent after the end.
    #[test]
    fn end_in_mid_buffer_is_followed_by_silence() {
        let mut engine = start(FAST, None).unwrap();
        let mut out = vec![[f32::NAN; 2]; 3 * SECOND];
        assert_eq!(engine.render(&mut out).unwrap(), Progress::Ended);
        let last = out.iter().rposition(|frame| *frame != SILENCE).unwrap();
        assert!((SECOND / 2..2 * SECOND).contains(&last), "ends at {last}");
        assert!(out.iter().flatten().all(|side| side.is_finite()));
        assert_eq!(render(&mut engine, 100, 100), [SILENCE; 100]);
        assert!(is_quiet(&engine));
    }

    // The fixture has one subsong, but its player goes along with more.
    #[test]
    fn chosen_subsong_reaches_the_player() {
        let mut engine = start(NORMAL, None).unwrap();
        let range = SubsongRange {
            first: 1,
            last: 3,
            current: 1,
        };
        engine.subsongs = Subsongs::new(Some(range));
        engine.select_subsong(3).unwrap();
        assert_eq!(engine.info().subsong, 3);
        let reported = engine.song.as_ref().and_then(Song::subsongs);
        assert_eq!(reported.map(|range| range.current), Some(3));
    }

    // The sample starts with its positive half.
    #[test]
    fn sound_is_not_upside_down() {
        let out = render(&mut start(NORMAL, None).unwrap(), SECOND, SECOND);
        let first = out.iter().find(|frame| **frame != SILENCE).unwrap();
        assert!(first[0] > 0.0, "{first:?}");
    }

    #[test]
    fn reported_names_are_cleaned() {
        let named = |name: &str| named(Some(&name.to_string()));
        assert_eq!(named("\x1b[2J Tune\n").as_deref(), Some("[2J Tune"));
        assert_eq!(named(" \0 "), None);
    }

    // Invariant: a subsong begins the same way each time, even after the end.
    #[test]
    fn restarts_from_the_beginning() {
        let mut engine = start(FAST, None).unwrap();
        let first = render(&mut engine, 2 * SECOND, SECOND);
        engine.select_subsong(1).unwrap();
        assert!(render(&mut engine, 2 * SECOND, SECOND) == first);
    }

    // Invariant: after a failure every method is safe, and may be tried again.
    #[test]
    fn recovers_from_a_failed_subsong() {
        let mut engine = start(NORMAL, None).unwrap();
        render(&mut engine, SECOND, SECOND);
        let tune = std::mem::replace(&mut engine.tune.module, Arc::new(module(b"")));
        assert!(matches!(
            engine.select_subsong(1),
            Err(EngineError::Failed(_))
        ));
        assert_eq!(render(&mut engine, SECOND, SECOND), vec![SILENCE; SECOND]);
        assert_eq!(engine.info().subsong, 1);
        assert!(is_quiet(&engine));
        engine.cycle_hardware();
        engine.tune.module = tune;
        engine.select_subsong(1).unwrap();
        assert!(render(&mut engine, SECOND, SECOND) != vec![SILENCE; SECOND]);
    }
}
