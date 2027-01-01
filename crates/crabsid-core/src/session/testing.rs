// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Sessions without files, networks or sound cards.

use super::{Parts, Session};
use crate::collection::Collection;
use crate::engine::{Engine, EngineError, Frame, Module, Progress, SILENCE, TuneInfo, Voices};
use crate::player::Player;
use crate::playlist::Playlist;
use crate::sequencer::Start;
use std::time::Duration;

// What a tune's first byte makes the fake engine do.
/// Plays on for ever.
pub const STEADY: u8 = b'0';
/// Ends with the first buffer.
pub const ENDS: u8 = b'1';
/// Breaks down in the first buffer.
pub const CRASHES: u8 = b'2';
/// Is refused.
pub const WILL_NOT_OPEN: u8 = b'3';
/// Has two subsongs.
pub const ENDS_TWICE: u8 = b'4';
/// Its second subsong does not start.
pub const BREAKS_OFF: u8 = b'5';

/// For tunes of unknown length.
pub const FALLBACK: Duration = Duration::from_secs(180);

/// The kind and the current subsong.
struct Fake(u8, u16);

impl Engine for Fake {
    fn render(&mut self, _: &mut [Frame]) -> Result<Progress, EngineError> {
        match self.0 {
            ENDS | ENDS_TWICE | BREAKS_OFF => Ok(Progress::Ended),
            CRASHES => Err(EngineError::Failed("crashed".into())),
            _ => Ok(Progress::Playing),
        }
    }

    fn select_subsong(&mut self, subsong: u16) -> Result<(), EngineError> {
        if self.0 == BREAKS_OFF && subsong == 2 {
            return Err(EngineError::Failed("bad subsong".into()));
        }
        self.1 = subsong;
        Ok(())
    }

    fn info(&self) -> TuneInfo {
        TuneInfo {
            title: self.0.to_string(),
            subsong: self.1,
            subsongs: if matches!(self.0, ENDS_TWICE | BREAKS_OFF) {
                2
            } else {
                1
            },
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

/// A session that plays on, with fake tunes.
pub fn session(playlist: Playlist, collections: Vec<Box<dyn Collection>>, start: Start) -> Session {
    Session::assemble(parts(playlist, collections, start))
}

pub(super) fn parts(
    playlist: Playlist,
    collections: Vec<Box<dyn Collection>>,
    start: Start,
) -> Parts {
    Parts {
        player: Player::new(Box::new(open)),
        collections,
        finder: None,
        unticked: vec![],
        playlist,
        default_length: FALLBACK,
        start,
        plays_on: true,
    }
}

/// A session with a single tune of this `kind`, after which nothing follows.
pub fn only(kind: u8) -> Session {
    let mut player = Player::new(Box::new(open));
    let tune = Module::new("", vec![kind]);
    player.play(&tune, None).expect("a kind that opens");
    Session::assemble(Parts {
        player,
        collections: vec![],
        finder: None,
        unticked: vec![],
        playlist: Playlist::default(),
        default_length: FALLBACK,
        start: Start::Playing(0),
        plays_on: false,
    })
}

/// One callback from the sound card.
pub fn play_buffer(session: &Session) {
    session.audio_source()(&mut [SILENCE; 2]);
}
