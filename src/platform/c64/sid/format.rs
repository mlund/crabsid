// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Telling SID files from others, and starting them.

use super::sid_file::SidFile;
use super::{ChipModel, SamplingMethod, SidEngine, subsong_count};
use crate::engine::{Engine, EngineError, Format, Module};

/// SID files, with the user's preferences; they apply to every tune played.
#[derive(Debug, Clone, Copy)]
pub struct Sid {
    /// Chip to use instead of the one the file asks for.
    pub chip: Option<ChipModel>,
    /// Sound quality against CPU use.
    pub sampling: SamplingMethod,
    /// Use the EKV transistor-model filter. Only affects the 6581.
    pub ekv_filter: bool,
}

#[cfg(test)]
pub const FAST: Sid = Sid {
    chip: None,
    sampling: SamplingMethod::Fast,
    ekv_filter: false,
};

impl Format for Sid {
    fn head_bytes(&self) -> usize {
        MAGIC[0].len()
    }

    /// Goes by content alone, which always tells.
    fn recognises(&self, _name: &str, head: &[u8]) -> bool {
        is_sid(head)
    }

    fn open(
        &self,
        module: &Module,
        subsong: Option<u16>,
        sample_rate: u32,
    ) -> Result<Box<dyn Engine>, EngineError> {
        if !is_sid(&module.bytes) {
            return Err(EngineError::UnknownFormat);
        }
        // Ours from here on, even if damaged: no other format could do better.
        let file =
            SidFile::parse(&module.bytes).map_err(|why| EngineError::Failed(Box::new(why)))?;
        let subsongs = subsong_count(&file);
        // Headers can be wrong, so only a subsong the user chose is an error.
        let subsong = subsong.unwrap_or_else(|| file.start_song.clamp(1, subsongs));
        if !(1..=subsongs).contains(&subsong) {
            return Err(EngineError::NoSuchSubsong { subsong, subsongs });
        }
        let engine = SidEngine::new(file, subsong, sample_rate, *self)?;
        Ok(Box::new(engine))
    }
}

/// What every SID file starts with one of.
const MAGIC: [&[u8; 4]; 2] = [b"PSID", b"RSID"];

fn is_sid(bytes: &[u8]) -> bool {
    MAGIC.iter().any(|magic| bytes.starts_with(*magic))
}

/// Whether all of `file` can be read, unlike [`Format::recognises`], which also
/// accepts damaged ones.
pub fn is_sound(file: &[u8]) -> bool {
    SidFile::parse(file).is_ok_and(|file| !file.data.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::testing::{SAMPLE_RATE, engine_contract_tests, module, render};
    use crate::engine::{Frame, Progress, SILENCE, Trace, Voices};

    const TWO_CHIP_TUNE: &[u8] = include_bytes!("../../../../tests/Hexadecimal_2SID.sid");
    const PSID_SONGS_OFFSET: usize = 14;

    fn open(subsong: Option<u16>) -> Result<Box<dyn Engine>, EngineError> {
        FAST.open(&module(TWO_CHIP_TUNE), subsong, SAMPLE_RATE)
    }

    engine_contract_tests! {
        contract: open,
    }

    fn open_tune(sid: Sid) -> Box<dyn Engine> {
        sid.open(&module(TWO_CHIP_TUNE), None, SAMPLE_RATE)
            .expect("tune opens")
    }

    fn second_of(engine: &mut dyn Engine) -> Vec<Frame> {
        let frames = SAMPLE_RATE as usize;
        render(engine, frames, frames)
    }

    // Invariant: SID tunes sound the same on both sides.
    #[test]
    fn sid_tune_plays_the_same_on_both_sides() {
        let out = second_of(&mut *open_tune(FAST));
        assert!(out.iter().all(|[left, right]| left == right));
        assert!(out.iter().any(|frame| *frame != out[0]), "no sound");
    }

    #[test]
    fn sid_tune_has_three_voices_per_chip() {
        let mut engine = open_tune(FAST);
        let progress = engine.render(&mut vec![SILENCE; SAMPLE_RATE as usize]);
        assert_eq!(progress.expect("renders"), Progress::Playing);
        let Voices { voices, trace } = engine.voices();
        assert_eq!((voices.len(), trace), (6, Trace::Envelope));
        let mut heard = voices.iter().flat_map(|voice| &voice.scope);
        assert!(heard.any(|level| *level > 0.0));
    }

    // Invariant: the chip choice survives a change of subsong.
    #[test]
    fn chips_are_switched_in_turn_and_survive_a_subsong_change() {
        let sid = Sid {
            chip: Some(ChipModel::Mos6581),
            ..FAST
        };
        let mut engine = open_tune(sid);
        assert_eq!(engine.info().hardware, "2x SID: 6581+6581");
        engine.cycle_hardware();
        assert_eq!(engine.info().hardware, "2x SID: 8580+6581");
        engine.select_subsong(1).expect("restarts");
        assert_eq!(engine.info().hardware, "2x SID: 8580+6581");
        engine.cycle_hardware();
        assert_eq!(engine.info().hardware, "2x SID: 8580+8580");
    }

    // Invariant: the EKV preference applies to every tune opened.
    #[test]
    fn ekv_filter_reaches_the_chips() {
        let with_ekv = |ekv_filter| Sid {
            chip: Some(ChipModel::Mos6581),
            ekv_filter,
            ..FAST
        };
        let plain = second_of(&mut *open_tune(with_ekv(false)));
        assert_ne!(second_of(&mut *open_tune(with_ekv(true))), plain);
    }

    // Invariant: a chip switched away from the 6581 and back is as it was.
    #[test]
    fn ekv_filter_survives_a_round_of_chips() {
        let sid = Sid {
            chip: Some(ChipModel::Mos6581),
            ekv_filter: true,
            ..FAST
        };
        let mut untouched = open_tune(sid);
        let mut cycled = open_tune(sid);
        // Both chips, there and back.
        (0..4).for_each(|_| cycled.cycle_hardware());
        for engine in [&mut untouched, &mut cycled] {
            engine.select_subsong(1).expect("restarts");
        }
        let same = second_of(&mut *untouched) == second_of(&mut *cycled);
        assert!(same, "sounds different");
    }

    macro_rules! refusal_tests {
        ($($name:ident: $bytes:expr => $error:pat,)*) => {
            $(
                #[test]
                fn $name() {
                    let result = FAST.open(&module($bytes), None, SAMPLE_RATE);
                    assert!(matches!(result.err(), Some($error)));
                }
            )*
        };
    }

    refusal_tests! {
        refuses_unknown_content: b"M.K. or whatever" => EngineError::UnknownFormat,
        refuses_empty_file: b"" => EngineError::UnknownFormat,
        refuses_truncated_header: &TWO_CHIP_TUNE[..40] => EngineError::Failed(_),
        refuses_header_without_data: &TWO_CHIP_TUNE[..0x76] => EngineError::Failed(_),
    }

    #[test]
    fn content_tells_and_names_do_not() {
        assert!(FAST.recognises("README.md", b"PSID"));
        assert!(FAST.recognises("mod.x", b"RSID and more"));
        assert!(!FAST.recognises("tune.sid", b"PSI"));
        assert!(FAST.recognises("x", &b"PSID and more"[..FAST.head_bytes()]));
    }

    // Invariant: the subsong is within 1..=subsongs, even if the header lies.
    #[test]
    fn header_without_songs_still_plays_one() {
        let mut bytes = TWO_CHIP_TUNE.to_vec();
        bytes[PSID_SONGS_OFFSET..PSID_SONGS_OFFSET + 4].fill(0);
        let info = FAST
            .open(&module(&bytes), None, SAMPLE_RATE)
            .expect("opens")
            .info();
        assert_eq!((info.subsong, info.subsongs), (1, 1));
    }
}
