// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The Commodore Amiga: music in the formats that UADE has players for.

mod address;
mod companions;
mod engine;
mod modland;
mod namesakes;
mod resample;
mod scopes;
mod subsongs;
mod unexotica;

use super::Kit;
use crate::collection::Cache;
use crate::engine::{Engine, EngineError, Format, LARGEST_FILE, Module};
use companions::{Companions, file_name};
use engine::UadeEngine;
use modland::Modland;
use std::io;
use std::path::Path;
use std::sync::Arc;
use uade::players::Players;
use uade::{NotDetected, PlayerCatalog};
use unexotica::Unexotica;

/// Gets a file by its path on the server of an archive.
type Download = Box<dyn Fn(&str) -> io::Result<Vec<u8>> + Send + Sync>;

/// Sets up the Amiga. Downloads are kept below `caches`, if given.
pub fn install(caches: Option<&Path>, kit: &mut Kit) {
    let cache = Cache::new(caches.map(|folder| folder.join("unexotica")));
    let archive = Unexotica::new(cache, Box::new(unexotica::from_server));
    kit.collections.push(Box::new(archive));
    let cache = Cache::new(caches.map(|folder| folder.join("modland")));
    let archive = Modland::new(cache, Box::new(from_modland));
    kit.collections.push(Box::new(archive));
    kit.formats.add(Uade::new());
}

#[cfg(not(test))]
use modland::from_server as from_modland;

/// Sessions load every index as they start, and no test should need the network.
#[cfg(test)]
fn from_modland(_: &str) -> io::Result<Vec<u8>> {
    Err(io::Error::other("tests are offline"))
}

/// Enough of a file to tell most formats by.
const HEAD_BYTES: usize = 64 * 1024;

/// Every format that UADE knows.
struct Uade {
    players: Players,
    /// Kept, as it takes some parsing.
    catalog: PlayerCatalog,
}

impl Uade {
    fn new() -> Self {
        let players = Players::all();
        let catalog = players.catalog();
        Self { players, catalog }
    }

    /// Also by a name such as `title.fp`, which is no more than a hint.
    fn may_play(&self, name: &str, bytes: &[u8]) -> bool {
        self.catalog.detect(bytes, name).is_ok()
    }
}

impl Format for Uade {
    fn head_bytes(&self) -> usize {
        HEAD_BYTES
    }

    /// By content, or by a name such as `fp.title`. Not by one such as
    /// `title.fp`, although it would open: `README.md` and `go.mod` look
    /// just the same.
    fn recognises(&self, name: &str, head: &[u8]) -> bool {
        let prefix = name.find('.').map_or("", |dot| &name[..=dot]);
        self.catalog.detect(head, prefix).is_ok()
    }

    fn open(
        &self,
        module: &Module,
        subsong: Option<u16>,
        sample_rate: u32,
    ) -> Result<Box<dyn Engine>, EngineError> {
        if module.bytes.len() as u64 > LARGEST_FILE {
            return Err(EngineError::UnknownFormat);
        }
        let name = file_name(module);
        let module = Arc::new(module.clone());
        let mut companions = Companions::new(self.players.clone(), Arc::clone(&module));
        let found = self
            .catalog
            .detect_with_companions(&module.bytes, &name, &mut companions)
            .map_err(refusal)?;
        let engine = UadeEngine::new(module, &self.players, found.player, subsong, sample_rate)?;
        Ok(Box::new(engine))
    }
}

fn refusal(why: NotDetected) -> EngineError {
    match why {
        // Music, but the user has to unpack it.
        NotDetected::Packed => EngineError::Failed(Box::new(why)),
        _ => EngineError::UnknownFormat,
    }
}

#[cfg(test)]
mod testing {
    use super::Download;
    use crate::collection::testing::TempFolder;
    use crate::collection::{Collection, fetch};
    use crate::playlist::Playlist;
    use std::io;

    pub fn offline() -> Download {
        Box::new(|_| Err(io::Error::other("offline")))
    }

    /// Saves the tune at `path` in a playlist, and loads what that names.
    pub fn survives_a_playlist(
        collection: impl Collection + 'static,
        path: &str,
        subsong: Option<u16>,
    ) {
        let tune = collection.fetch(path).unwrap();
        let folder = TempFolder::new();
        let file = folder.path().join("list.m3u");
        let mut playlist = Playlist::default();
        playlist.add(&tune.source, subsong);
        playlist.save(&file).unwrap();
        let saved = Playlist::load(&file).unwrap().entries.remove(0);

        assert_eq!(saved.subsong, subsong);
        let again = fetch(&[Box::new(collection)], &saved.source).unwrap();
        assert_eq!((again.source, again.bytes), (tune.source, tune.bytes));
    }

    /// Ends after about 1.4 and 7.8 seconds.
    pub const FAST: u8 = 1;
    pub const NORMAL: u8 = 6;

    const ROWS: usize = 64;
    const BYTES_PER_NOTE: usize = 4;
    const CHANNELS: usize = 4;
    /// In bytes; a whole wave is as many words.
    const HALF_WAVE: usize = 16;
    /// A looped sample at full volume; lengths are in words.
    const LOOPED: [u8; 8] = [0, 16, 0, 64, 0, 0, 0, 16];
    const UNUSED: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 1];

    /// A `ProTracker` module made here, so that nobody else has rights to it:
    /// one pattern with one long note on the first channel.
    pub fn tracker_module(title: &str, speed: u8) -> Vec<u8> {
        let mut module = title.as_bytes().to_vec();
        module.resize(20, 0);
        for sample in 0..31 {
            module.extend([0; 22]);
            module.extend(if sample == 0 { LOOPED } else { UNUSED });
        }
        // One position, and no restart; it plays pattern 0.
        module.extend([1, 127]);
        module.extend([0; 128]);
        module.extend(b"M.K.");
        let mut pattern = [0; ROWS * CHANNELS * BYTES_PER_NOTE];
        // Sample 1 at period $1AC, with effect F to set the speed.
        pattern[..BYTES_PER_NOTE].copy_from_slice(&[0x01, 0xAC, 0x1F, speed]);
        module.extend(pattern);
        // Signed, so the positive half comes first.
        module.extend([0x60; HALF_WAVE]);
        module.extend([0xA0; HALF_WAVE]);
        module
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{NORMAL, tracker_module};
    use super::*;
    use crate::engine::testing::{SAMPLE_RATE, module_from};
    use crate::platform::Settings;

    const TEXT: &[u8] = b"Just some text, longer than the shortest of modules may be.";

    const WAVE: &[u8] = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x44\xAC\0\0\x44\xAC\0\0\x01\0\x08\0data\x04\0\0\0\0\0\0\0";
    /// The size leaves out these first 8 bytes.
    const PACKED: &[u8] = b"XPKF\0\0\0\x08SQSH\0\0\0\0";

    fn tune() -> Vec<u8> {
        tracker_module("Fixture", NORMAL)
    }

    macro_rules! listing_tests {
        ($($name:ident: $file:expr, $content:expr => $listed:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(Uade::new().recognises($file, $content), $listed);
                }
            )*
        };
    }

    listing_tests! {
        content_is_enough: "no extension", &tune() => true,
        content_beats_a_misleading_name: "README.md", &tune() => true,
        prefix_is_enough: "fp.title", TEXT => true,
        prefix_in_capitals: "FP.title", TEXT => true,
        // Invariant: no file is listed for its suffix alone.
        no_suffix: "title.fp", TEXT => false,
        no_markdown: "README.md", TEXT => false,
        no_javascript: "main.js", TEXT => false,
        no_go_modules: "go.mod", TEXT => false,
        no_databases: "Thumbs.db", TEXT => false,
        no_bare_prefix: "fp", TEXT => false,
        no_empty_files: "fp.title", b"" => false,
        no_wave_files: "fp.wav", WAVE => false,
    }

    #[test]
    fn is_among_the_platforms() {
        let kit = Settings::default().install(None);
        assert!(kit.formats.recognises("x", &tune()));
    }

    #[test]
    fn long_modules_are_listed_by_their_head() {
        let mut tune = tune();
        // As if the first sample were as long as they come.
        const WORDS: u16 = u16::MAX;
        tune[42..44].copy_from_slice(&WORDS.to_be_bytes());
        tune.resize(tune.len() + 2 * usize::from(WORDS), 0);
        assert!(Uade::new().recognises("x", &tune[..HEAD_BYTES]));
    }

    macro_rules! opening_tests {
        ($($name:ident: $file:expr, $content:expr => $expected:pat,)*) => {
            $(
                #[test]
                fn $name() {
                    let module = module_from($file, &$content[..]);
                    let result = Uade::new().open(&module, None, SAMPLE_RATE);
                    let title = result.map(|engine| engine.info().title);
                    assert!(matches!(title.as_deref(), $expected), "{title:?}");
                }
            )*
        };
    }

    // A player has seen the file, and found it wanting, wherever this is `Failed`.
    // Invariant: content comes first, then prefix, then suffix.
    opening_tests! {
        content_opens: "/music/x", tune() => Ok("Fixture"),
        content_opens_whatever_the_name: "/music/md.fp", tune() => Ok("Fixture"),
        content_opens_from_a_url: "https://example.com/x", tune() => Ok("Fixture"),
        prefix_opens: "/music/md.title", TEXT => Err(EngineError::Failed(_)),
        suffix_opens: "/music/title.md", TEXT => Err(EngineError::Failed(_)),
        suffix_opens_from_a_url: "https://example.com/title.md?raw=1", TEXT => Err(EngineError::Failed(_)),
        question_marks_may_be_in_file_names: "/music/title.md?raw=1", TEXT => Err(EngineError::UnknownFormat),
        huge_is_passed_on: "/music/md.title", [1; LARGEST_FILE as usize + 1] => Err(EngineError::UnknownFormat),
        folders_do_not_count: "/md.music/title", TEXT => Err(EngineError::UnknownFormat),
        unknown_is_passed_on: "/music/a.txt", TEXT => Err(EngineError::UnknownFormat),
        empty_is_passed_on: "/music/fp.title", b"" => Err(EngineError::UnknownFormat),
        wave_files_are_passed_on: "/music/fp.wav", WAVE => Err(EngineError::UnknownFormat),
        packed_is_final: "/music/x", PACKED => Err(EngineError::Failed(_)),
    }

    #[test]
    fn untitled_modules_go_by_their_file_name() {
        let module = module_from("/music/mod.secret", &tracker_module("", NORMAL));
        let engine = Uade::new().open(&module, None, SAMPLE_RATE).ok().unwrap();
        assert!(
            engine.info().title.contains("secret"),
            "{:?}",
            engine.info()
        );
    }
}
