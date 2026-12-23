// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The seam between playback engines and the rest of the program. Callers see
//! only [`Engine`], so a new music format never reaches the UI or audio code.

mod sid;

use std::error::Error;
use std::path::Path;
use std::{fmt, fs, io};

pub use sid::{ChipModel, SamplingMethod, SidSettings};

/// One stereo sample, left then right, each within ±1.0.
pub type Frame = [f32; 2];

/// What plays before a frame has been rendered, and whenever nothing does.
pub const SILENCE: Frame = [0.0; 2];

/// A started tune.
///
/// Implementations only make sound. Pausing, reporting errors and staying
/// silent afterwards belong to [`Player`](crate::player::Player), so that every
/// engine behaves alike.
pub trait Engine: Send {
    /// Fills `out` at the device's sample rate; an engine with a rate of its
    /// own resamples. Frames after the end of the tune must be silent.
    fn render(&mut self, out: &mut [Frame]) -> Result<Progress, EngineError>;

    /// Restarts at `subsong`, which the caller has checked against [`TuneInfo`].
    /// May be slow; the audio thread is not kept waiting. After an error the tune
    /// is silent and may be asked to try again, so every other method must still
    /// be safe to call.
    fn select_subsong(&mut self, subsong: u16) -> Result<(), EngineError>;

    /// Steps to the next variant of the emulated hardware, if there are any.
    /// Must be quick: it happens between two audio buffers, so the music plays on.
    fn cycle_hardware(&mut self) {}

    /// Describes the tune as it is playing now.
    fn info(&self) -> TuneInfo;

    /// What each voice is doing, for meters and scopes.
    fn voices(&self) -> Voices;
}

/// Whether a tune has more to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// There is more to come.
    Playing,
    /// The tune reached its end.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "SID tunes never report an end; Amiga ones do")
    )]
    Ended,
}

/// What a tune says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuneInfo {
    pub title: String,
    pub author: String,
    pub released: String,
    /// Always within `1..=subsongs`, whatever the format counts from.
    pub subsong: u16,
    pub subsongs: u16,
    /// The emulated hardware, as shown to the user; empty if not worth showing.
    pub hardware: String,
    /// Identifies the file in song-length databases.
    pub md5: Option<String>,
}

impl Default for TuneInfo {
    fn default() -> Self {
        Self {
            title: String::new(),
            author: String::new(),
            released: String::new(),
            subsong: 1,
            subsongs: 1,
            hardware: String::new(),
            md5: None,
        }
    }
}

/// All voices at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Voices {
    pub voices: Vec<Voice>,
    pub trace: Trace,
}

impl Voices {
    /// The same voices, making no sound.
    pub fn silenced(mut self) -> Self {
        for voice in &mut self.voices {
            voice.level = 0.0;
            voice.scope.fill(0.0);
        }
        self
    }
}

/// One voice's meter and scope.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Voice {
    /// Loudness in `0.0..=1.0`.
    pub level: f32,
    /// Recent history, oldest first, in the range of its [`Trace`].
    pub scope: Vec<f32>,
}

/// What the scopes show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Trace {
    /// Loudness over time, `0.0..=1.0`.
    #[default]
    Envelope,
    /// The sound itself, `-1.0..=1.0`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "SID scopes show envelopes; Amiga ones will not")
    )]
    Waveform,
}

/// A music file, not yet recognised.
#[derive(Debug, Clone)]
pub struct Module {
    /// Path or URL it came from: some formats load companion files next to it.
    pub source: String,
    pub bytes: Vec<u8>,
}

impl Module {
    /// Reads a file from disk.
    pub fn read(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        Ok(Self {
            source: path.to_string_lossy().into_owned(),
            bytes: fs::read(path)?,
        })
    }
}

/// Why a tune cannot be played.
#[derive(Debug)]
pub enum EngineError {
    /// No engine recognises the file.
    UnknownFormat,
    /// The tune has no such subsong.
    NoSuchSubsong { subsong: u16, subsongs: u16 },
    /// The engine gave up, for reasons of its own.
    Failed(Box<dyn Error + Send + Sync>),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownFormat => write!(f, "not a supported music file"),
            Self::NoSuchSubsong { subsong, subsongs } => {
                write!(f, "no subsong {subsong}; the tune has {subsongs}")
            }
            Self::Failed(why) => write!(f, "{why}"),
        }
    }
}

impl Error for EngineError {}

/// How to play, whatever the tune.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// The sound card's rate, so that nothing is resampled twice.
    pub sample_rate: u32,
    pub sid: SidSettings,
}

/// Enough of a file for [`recognises`] to tell.
pub const HEAD_BYTES: usize = 4096;

/// Whether some engine plays files that start with `head`.
pub fn recognises(head: &[u8]) -> bool {
    sid::recognises(head)
}

/// Whether some engine can read all of `file`, unlike [`recognises`], which
/// also accepts damaged ones.
pub fn is_sound(file: &[u8]) -> bool {
    sid::is_sound(file)
}

/// Starts `module` with the engine that recognises its content. File names are
/// not consulted: Amiga music often has none that help.
pub fn open(
    module: &Module,
    subsong: Option<u16>,
    settings: &Settings,
) -> Result<Box<dyn Engine>, EngineError> {
    if sid::recognises(&module.bytes) {
        return sid::open(module, subsong, settings.sample_rate, settings.sid);
    }
    Err(EngineError::UnknownFormat)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_CHIP_TUNE: &[u8] = include_bytes!("../../tests/Hexadecimal_2SID.sid");
    const PSID_SONGS_OFFSET: usize = 14;

    const SETTINGS: Settings = Settings {
        sample_rate: 44_100,
        sid: SidSettings {
            chip: None,
            sampling: SamplingMethod::Fast,
            ekv_filter: false,
        },
    };

    fn module(bytes: &[u8]) -> Module {
        Module {
            source: String::new(),
            bytes: bytes.to_vec(),
        }
    }

    macro_rules! open_tune {
        ($settings:expr) => {
            open(&module(TWO_CHIP_TUNE), None, $settings).expect("tune opens")
        };
    }

    macro_rules! render {
        ($engine:expr) => {{
            let mut out = vec![SILENCE; 44_100];
            assert_eq!(
                $engine.render(&mut out).expect("renders"),
                Progress::Playing
            );
            out
        }};
    }

    // Invariant: SID tunes sound the same on both sides.
    #[test]
    fn sid_tune_plays_the_same_on_both_sides() {
        let out = render!(open_tune!(&SETTINGS));
        assert!(out.iter().all(|[left, right]| left == right));
        assert!(out.iter().any(|frame| *frame != out[0]), "no sound");
    }

    #[test]
    fn sid_tune_has_three_voices_per_chip() {
        let mut engine = open_tune!(&SETTINGS);
        render!(engine);
        let Voices { voices, trace } = engine.voices();
        assert_eq!((voices.len(), trace), (6, Trace::Envelope));
        let mut heard = voices.iter().flat_map(|voice| &voice.scope);
        assert!(heard.any(|level| *level > 0.0));
        let mut all = voices.iter().flat_map(|voice| &voice.scope);
        assert!(all.all(|level| (0.0..=1.0).contains(level)));
    }

    // Invariant: the chip choice survives a change of subsong.
    #[test]
    fn chips_are_switched_in_turn_and_survive_a_subsong_change() {
        let settings = Settings {
            sid: SidSettings {
                chip: Some(ChipModel::Mos6581),
                ..SETTINGS.sid
            },
            ..SETTINGS
        };
        let mut engine = open_tune!(&settings);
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
        let with_ekv = |ekv_filter| Settings {
            sid: SidSettings {
                chip: Some(ChipModel::Mos6581),
                ekv_filter,
                ..SETTINGS.sid
            },
            ..SETTINGS
        };
        let plain = render!(open_tune!(&with_ekv(false)));
        assert_ne!(render!(open_tune!(&with_ekv(true))), plain);
    }

    // Invariant: a chip switched away from the 6581 and back is as it was.
    #[test]
    fn ekv_filter_survives_a_round_of_chips() {
        let settings = Settings {
            sid: SidSettings {
                chip: Some(ChipModel::Mos6581),
                ekv_filter: true,
                ..SETTINGS.sid
            },
            ..SETTINGS
        };
        let mut untouched = open_tune!(&settings);
        let mut cycled = open_tune!(&settings);
        // Both chips, there and back.
        (0..4).for_each(|_| cycled.cycle_hardware());
        for engine in [&mut untouched, &mut cycled] {
            engine.select_subsong(1).expect("restarts");
        }
        assert!(render!(untouched) == render!(cycled), "sounds different");
    }

    macro_rules! refusal_tests {
        ($($name:ident: $bytes:expr, $subsong:expr => $error:pat,)*) => {
            $(
                #[test]
                fn $name() {
                    let result = open(&module($bytes), $subsong, &SETTINGS);
                    assert!(matches!(result.err(), Some($error)));
                }
            )*
        };
    }

    refusal_tests! {
        refuses_unknown_content: b"M.K. or whatever", None => EngineError::UnknownFormat,
        refuses_empty_file: b"", None => EngineError::UnknownFormat,
        refuses_truncated_header: &TWO_CHIP_TUNE[..40], None => EngineError::Failed(_),
        refuses_header_without_data: &TWO_CHIP_TUNE[..0x76], None => EngineError::Failed(_),
        refuses_subsong_zero: TWO_CHIP_TUNE, Some(0) => EngineError::NoSuchSubsong { .. },
        refuses_subsong_past_the_last: TWO_CHIP_TUNE, Some(u16::MAX) => EngineError::NoSuchSubsong { .. },
    }

    // Invariant: the subsong is within 1..=subsongs, even if the header lies.
    #[test]
    fn header_without_songs_still_plays_one() {
        let mut bytes = TWO_CHIP_TUNE.to_vec();
        bytes[PSID_SONGS_OFFSET..PSID_SONGS_OFFSET + 4].fill(0);
        let info = open(&module(&bytes), None, &SETTINGS)
            .expect("opens")
            .info();
        assert_eq!((info.subsong, info.subsongs), (1, 1));
    }
}
