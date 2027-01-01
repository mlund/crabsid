// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The seam between playback engines and the rest of the program. Callers see
//! only [`Engine`], so a new music format never reaches the UI or audio code.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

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
    #[allow(dead_code, reason = "not every format knows where a tune ends")]
    Ended,
}

/// What a tune says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuneInfo {
    /// What it is called.
    pub title: String,
    /// Who wrote it.
    pub author: String,
    /// When and by whom it was released, or what else the file says about that.
    pub released: String,
    /// Always within `1..=subsongs`, whatever the format counts from.
    pub subsong: u16,
    /// How many there are; at least one.
    pub subsongs: u16,
    /// The kind of tune, as shown to the user.
    pub format: String,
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
            format: String::new(),
            hardware: String::new(),
            md5: None,
        }
    }
}

/// All voices at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Voices {
    /// In the order of the hardware.
    pub voices: Vec<Voice>,
    /// What their scopes show.
    pub trace: Trace,
    /// What they belong to.
    pub group: VoiceGroup,
}

/// Hardware that makes several voices. A tune may use more than one of its kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VoiceGroup {
    /// As shown to the user.
    pub name: &'static str,
    /// How many voices each has.
    pub size: usize,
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
    #[allow(dead_code, reason = "the choice is up to each format")]
    Waveform,
}

/// A music file, not yet recognised.
#[derive(Debug, Clone)]
pub struct Module {
    /// Path or URL it came from: some formats load companion files next to it.
    pub source: String,
    pub bytes: Vec<u8>,
    /// The files it was packed with, if it is from an archive.
    #[allow(dead_code, reason = "only formats with several files need it")]
    pub siblings: Option<Siblings>,
}

/// The files of an archive, and which of them is the module.
#[derive(Debug, Clone)]
#[allow(dead_code, reason = "only formats with several files need it")]
pub struct Siblings {
    path: String,
    /// Shared, as every subsong starts from a copy of the module.
    files: Arc<[(String, Vec<u8>)]>,
}

#[allow(dead_code, reason = "only formats with several files need it")]
impl Siblings {
    /// The module's own name.
    pub fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// The file at `path` below the module's folder, whatever the case, as on
    /// an Amiga. Paths are compared as they are, so `..` leads nowhere.
    pub fn find(&self, path: &str) -> Option<&[u8]> {
        let folder = &self.path[..self.path.len() - self.file_name().len()];
        let wanted = format!("{folder}{path}");
        let exact = self.files.iter().find(|(name, _)| *name == wanted);
        let similar = || {
            let mut files = self.files.iter();
            files.find(|(name, _)| name.eq_ignore_ascii_case(&wanted))
        };
        exact.or_else(similar).map(|(_, bytes)| bytes.as_slice())
    }
}

impl Module {
    /// A module that has to do without other files, unless `source` is on disk.
    pub fn new(source: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            source: source.into(),
            bytes,
            siblings: None,
        }
    }

    /// The module at `path` among the `files` of an archive, if it is there.
    #[allow(dead_code, reason = "only collections of archives need it")]
    pub fn packed(
        source: impl Into<String>,
        path: &str,
        files: Vec<(String, Vec<u8>)>,
    ) -> Option<Self> {
        let (_, bytes) = files.iter().find(|(name, _)| name == path)?;
        Some(Self {
            source: source.into(),
            bytes: bytes.clone(),
            siblings: Some(Siblings {
                path: path.to_string(),
                files: files.into(),
            }),
        })
    }
}

/// Why a tune cannot be played.
#[derive(Debug)]
pub enum EngineError {
    /// No engine recognises the file.
    UnknownFormat,
    /// The tune has no such subsong.
    NoSuchSubsong {
        /// The one asked for.
        subsong: u16,
        /// How many there are.
        subsongs: u16,
    },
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

/// Nothing larger is listed: all the music here fits a small computer's memory,
/// while a film may well have a name like a tune's.
pub const LARGEST_FILE: u64 = 8 * 1024 * 1024;

/// A family of music files, and how to start one. Holds the user's preferences
/// for them, so that nobody else has to know what there is to prefer.
pub trait Format: Send + Sync {
    /// How much of a file [`recognises`](Self::recognises) needs. Every file in
    /// a folder is read this far before the folder shows, so ask for little.
    fn head_bytes(&self) -> usize;

    /// Whether to list a file as music, from its name and its beginning, which
    /// may be longer than asked for, or shorter if the file is.
    /// Must be quick: it is asked about every file in a folder.
    fn recognises(&self, name: &str, head: &[u8]) -> bool;

    /// Starts `module` at `subsong`, or at its own default. May be slow.
    ///
    /// # Errors
    ///
    /// [`EngineError::UnknownFormat`] means "not mine", and the next format is
    /// asked. Anything else is final, so a damaged file must not claim it.
    fn open(
        &self,
        module: &Module,
        subsong: Option<u16>,
        sample_rate: u32,
    ) -> Result<Box<dyn Engine>, EngineError>;
}

/// The formats this build plays; the first to accept a file wins.
#[derive(Default)]
pub struct Formats(Vec<Box<dyn Format>>);

impl Formats {
    /// Adds a format, to be asked after those already here.
    pub fn add(&mut self, format: impl Format + 'static) {
        self.0.push(Box::new(format));
    }

    /// How much of a file [`recognises`](Self::recognises) needs.
    pub fn head_bytes(&self) -> usize {
        let needs = self.0.iter().map(|format| format.head_bytes());
        needs.max().unwrap_or(0)
    }

    /// Whether any format would list the file.
    pub fn recognises(&self, name: &str, head: &[u8]) -> bool {
        self.0.iter().any(|format| format.recognises(name, head))
    }

    /// Starts `module` with the first format that does not pass it on.
    pub fn open(
        &self,
        module: &Module,
        subsong: Option<u16>,
        sample_rate: u32,
    ) -> Result<Box<dyn Engine>, EngineError> {
        self.0
            .iter()
            .map(|format| format.open(module, subsong, sample_rate))
            .find(|result| !matches!(result, Err(EngineError::UnknownFormat)))
            .unwrap_or(Err(EngineError::UnknownFormat))
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;

    pub const SAMPLE_RATE: u32 = 44_100;

    /// Accepts files whose content starts with its tag, and lists those whose
    /// name does, too. Damaged ones contain "broken".
    pub struct FakeFormat(pub &'static str);

    impl Format for FakeFormat {
        fn head_bytes(&self) -> usize {
            self.0.len()
        }

        fn recognises(&self, name: &str, head: &[u8]) -> bool {
            name.starts_with(self.0) || head.starts_with(self.0.as_bytes())
        }

        fn open(
            &self,
            module: &Module,
            _: Option<u16>,
            _: u32,
        ) -> Result<Box<dyn Engine>, EngineError> {
            if !module.bytes.starts_with(self.0.as_bytes()) {
                return Err(EngineError::UnknownFormat);
            }
            if module.bytes.ends_with(b"broken") {
                return Err(EngineError::Failed(self.0.into()));
            }
            Ok(Box::new(FakeEngine(self.0, || Ok(Progress::Playing))))
        }
    }

    /// Silent, with a title and what rendering comes to.
    pub struct FakeEngine(pub &'static str, pub fn() -> Result<Progress, EngineError>);

    impl Engine for FakeEngine {
        fn render(&mut self, out: &mut [Frame]) -> Result<Progress, EngineError> {
            out.fill(SILENCE);
            (self.1)()
        }

        fn select_subsong(&mut self, _: u16) -> Result<(), EngineError> {
            Ok(())
        }

        fn info(&self) -> TuneInfo {
            TuneInfo {
                title: self.0.to_string(),
                ..TuneInfo::default()
            }
        }

        fn voices(&self) -> Voices {
            Voices::default()
        }
    }

    pub fn module(bytes: &[u8]) -> Module {
        module_from("", bytes)
    }

    pub fn module_from(source: &str, bytes: &[u8]) -> Module {
        Module::new(source, bytes.to_vec())
    }

    /// Renders `frames` in buffers of `size`, which start out as noise, so that
    /// any frame left alone is noticed.
    pub fn render(engine: &mut dyn Engine, frames: usize, size: usize) -> Vec<Frame> {
        let mut out = vec![[f32::NAN; 2]; frames];
        for buffer in out.chunks_mut(size) {
            engine.render(buffer).expect("renders");
        }
        out
    }

    /// What every engine must do, whatever it plays. `$open` starts a tune that
    /// sounds within a second, at an optional subsong.
    macro_rules! engine_contract_tests {
        ($($name:ident: $open:expr,)*) => {
            $(mod $name {
                use super::*;
                use $crate::engine::testing::{SAMPLE_RATE, render};
                use $crate::engine::{EngineError, SILENCE, Trace};

                const SECOND: usize = SAMPLE_RATE as usize;

                // Invariant: the whole buffer is filled, within range.
                #[test]
                fn every_frame_is_filled() {
                    let out = render(&mut *$open(None).expect("opens"), SECOND, SECOND);
                    assert!(out.iter().flatten().all(|side| (-1.0..=1.0).contains(side)));
                    assert!(out.iter().any(|frame| *frame != SILENCE), "no sound");
                }

                // Invariant: the sound card's buffer size cannot be heard.
                #[test]
                fn buffer_size_makes_no_difference() {
                    let whole = render(&mut *$open(None).expect("opens"), SECOND, SECOND);
                    let mut engine = $open(None).expect("opens");
                    let mut parts = vec![];
                    for size in [1, 441, 1024].into_iter().cycle() {
                        let left = whole.len() - parts.len();
                        if left == 0 {
                            break;
                        }
                        let frames = left.min(size);
                        parts.extend(render(&mut *engine, frames, frames));
                    }
                    assert!(parts == whole);
                }

                // Invariant: the subsong is always within 1..=subsongs.
                #[test]
                fn subsongs_count_from_one() {
                    let info = $open(None).expect("opens").info();
                    assert!((1..=info.subsongs).contains(&info.subsong));
                    for subsong in [1, info.subsongs] {
                        let mut engine = $open(Some(subsong)).expect("opens");
                        assert_eq!(engine.info().subsong, subsong);
                        engine.select_subsong(1).expect("restarts");
                        assert_eq!(engine.info().subsong, 1);
                    }
                    let beyond = info.subsongs.checked_add(1).unwrap_or(0);
                    for subsong in [0, beyond] {
                        let refusal = $open(Some(subsong)).err();
                        assert!(matches!(refusal, Some(EngineError::NoSuchSubsong { .. })));
                    }
                }

                #[test]
                fn voices_stay_within_their_range() {
                    let mut engine = $open(None).expect("opens");
                    render(&mut *engine, SECOND, SECOND);
                    let shown = engine.voices();
                    let range = match shown.trace {
                        Trace::Envelope => 0.0..=1.0,
                        Trace::Waveform => -1.0..=1.0,
                    };
                    assert!(!shown.voices.is_empty());
                    for voice in &shown.voices {
                        assert!((0.0..=1.0).contains(&voice.level));
                        assert!(voice.scope.iter().all(|value| range.contains(value)));
                    }
                }
            })*
        };
    }
    pub(crate) use engine_contract_tests;
}

#[cfg(test)]
mod tests {
    use super::testing::{FakeFormat, SAMPLE_RATE, module};
    use super::*;

    fn formats() -> Formats {
        let mut formats = Formats::default();
        formats.add(FakeFormat("AB"));
        formats.add(FakeFormat("A"));
        formats
    }

    macro_rules! choice_tests {
        ($($name:ident: $bytes:expr => $expected:pat,)*) => {
            $(
                #[test]
                fn $name() {
                    let result = formats().open(&module($bytes), None, SAMPLE_RATE);
                    let title = result.map(|engine| engine.info().title);
                    assert!(matches!(title.as_deref(), $expected), "{title:?}");
                }
            )*
        };
    }

    choice_tests! {
        first_match_wins: b"ABC" => Ok("AB"),
        unknown_files_are_passed_on: b"AC" => Ok("A"),
        nobody_knows_the_file: b"C" => Err(EngineError::UnknownFormat),
    }

    // Invariant: a damaged file never reaches a format further down.
    #[test]
    fn other_errors_are_final() {
        let result = formats().open(&module(b"AB broken"), None, SAMPLE_RATE);
        let why = result.err().expect("is refused");
        assert_eq!(why.to_string(), "AB");
    }

    #[test]
    fn any_format_may_list_a_file_by_name_or_content() {
        let formats = formats();
        for (name, head) in [("AB.x", "?"), ("A.x", "?"), ("x", "AB"), ("x", "A")] {
            assert!(formats.recognises(name, head.as_bytes()), "{name} {head}");
        }
        assert!(!formats.recognises("x.A", b"?"));
        assert!(!Formats::default().recognises("A", b"A"));
    }

    #[test]
    fn the_most_demanding_format_decides_how_much_is_read() {
        let mut formats = Formats::default();
        assert_eq!(formats.head_bytes(), 0);
        for (tag, needed) in [("AB", 2), ("ABCD", 4), ("A", 4)] {
            formats.add(FakeFormat(tag));
            assert_eq!(formats.head_bytes(), needed);
        }
    }
}
