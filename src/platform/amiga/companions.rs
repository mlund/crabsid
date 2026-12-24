// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Files that a player reads besides the module, such as its samples.

use crate::collection::path_on_disk;
use crate::engine::Module;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use uade::players::Players;
use uade::{CompanionFiles, CompanionPath};

/// Where `Instruments:` is, beside the module.
const INSTRUMENTS: &str = "instruments";

/// What a tune's player may read: its own data, and files beside the module.
///
/// Nearly all of it while the tune starts. A player that asks later is answered
/// on the audio thread, which could be heard.
pub struct Companions {
    players: Players,
    /// Some players read it again, by name, wherever it came from.
    module: Arc<Module>,
    /// Absent for tunes from the network, whose files can only be packed with
    /// them.
    folder: Option<PathBuf>,
}

impl Companions {
    pub fn new(players: Players, module: Arc<Module>) -> Self {
        Self {
            players,
            folder: folder_of(&module.source),
            module,
        }
    }

    fn is_module(&self, path: CompanionPath<'_>) -> bool {
        matches!(path, CompanionPath::Module(path)
            if path.eq_ignore_ascii_case(&file_name(&self.module)))
    }

    fn on_disk(&self, path: CompanionPath<'_>) -> Option<PathBuf> {
        find(self.folder.as_ref()?, &beside(path)?)
    }

    fn packed(&self, path: CompanionPath<'_>) -> Option<&[u8]> {
        self.module.siblings.as_ref()?.find(&beside(path)?)
    }
}

/// Where a file is from the module's folder, if it is there at all.
fn beside(path: CompanionPath<'_>) -> Option<Cow<'_, str>> {
    match path {
        CompanionPath::Module(path) => Some(path.into()),
        CompanionPath::Instrument(path) => Some(format!("{INSTRUMENTS}/{path}").into()),
        _ => None,
    }
}

impl CompanionFiles for Companions {
    fn load(&mut self, path: CompanionPath<'_>) -> Option<Vec<u8>> {
        if self.is_module(path) {
            return Some(self.module.bytes.clone());
        }
        self.players
            .load(path)
            .or_else(|| self.packed(path).map(<[u8]>::to_vec))
            .or_else(|| fs::read(self.on_disk(path)?).ok())
    }

    fn exists(&mut self, path: CompanionPath<'_>) -> bool {
        self.is_module(path)
            || self.players.exists(path)
            || self.packed(path).is_some()
            || self.on_disk(path).is_some()
    }
}

/// The module's own name, by which players derive those of other files.
pub fn file_name(module: &Module) -> String {
    match &module.siblings {
        Some(siblings) => siblings.file_name().to_string(),
        None => last_part(&module.source),
    }
}

/// The last part of a path or URL, without what a web address may add to it.
fn last_part(source: &str) -> String {
    let from_web = path_on_disk(source).is_none();
    let source = match source.split_once(['?', '#']) {
        Some((address, _)) if from_web => address,
        _ => source,
    };
    let name = Path::new(source).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn folder_of(source: &str) -> Option<PathBuf> {
    let folder = Path::new(path_on_disk(source)?).parent()?;
    // A bare file name is in the current folder, which has to be spelt out.
    Some(Path::new(".").join(folder))
}

/// The file at `path` below `folder`. Modules come from anywhere, so none may
/// have a say in reading files elsewhere.
fn find(folder: &Path, path: &str) -> Option<PathBuf> {
    let found =
        Path::new(path)
            .components()
            .try_fold(folder.to_path_buf(), |at, part| match part {
                Component::Normal(name) => child(&at, name),
                _ => None,
            })?;
    found.is_file().then_some(found)
}

/// What `folder` has by that `name`, whatever the case, as on an Amiga.
fn child(folder: &Path, name: &OsStr) -> Option<PathBuf> {
    let exact = folder.join(name);
    if exact.exists() {
        return Some(exact);
    }
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .find(|entry| entry.file_name().eq_ignore_ascii_case(name))
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::TempFolder;
    use crate::engine::testing::module_from;

    fn music() -> TempFolder {
        let folder = TempFolder::new();
        folder.write("secret", "secret");
        folder.write("tunes/mdat.x", "module");
        folder.write("tunes/SMPL.x", "samples");
        folder.write("tunes/Instruments/Drum", "drum");
        folder
    }

    /// The same files as in [`music`], from an archive.
    fn packed() -> Companions {
        let files = [
            ("secret", "secret"),
            ("tunes/mdat.x", "as loaded"),
            ("tunes/SMPL.x", "samples"),
            ("tunes/Instruments/Drum", "drum"),
        ];
        let files = files.map(|(path, text)| (path.into(), text.into()));
        let module = Module::packed("ftp://example.com/a.lha/x", "tunes/mdat.x", files.into());
        Companions::new(Players::all(), Arc::new(module.unwrap()))
    }

    fn companions_of(source: &str) -> Companions {
        let module = module_from(source, b"as loaded");
        Companions::new(Players::all(), Arc::new(module))
    }

    fn companions(folder: &TempFolder) -> Companions {
        let source = folder.path().join("tunes/mdat.x");
        companions_of(source.to_str().unwrap())
    }

    macro_rules! companion_tests {
        ($($name:ident: $path:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let folder = music();
                    let expected: Option<&[u8]> = $expected;
                    for mut companions in [companions(&folder), packed()] {
                        assert_eq!(companions.load($path).as_deref(), expected);
                        assert_eq!(companions.exists($path), expected.is_some());
                    }
                }
            )*
        };
    }

    companion_tests! {
        the_module_itself: CompanionPath::Module("MDAT.x") => Some(b"as loaded"),
        beside_the_module: CompanionPath::Module("smpl.x") => Some(b"samples"),
        in_a_folder_beside_it: CompanionPath::Module("instruments/drum") => Some(b"drum"),
        instruments_volume: CompanionPath::Instrument("DRUM") => Some(b"drum"),
        missing: CompanionPath::Module("smpl.y") => None,
        a_folder_is_not_a_file: CompanionPath::Module("instruments") => None,
        nothing_asked_for: CompanionPath::Module("") => None,
        // Invariant: companions come only from the module's folder.
        no_climbing_out: CompanionPath::Module("../secret") => None,
        no_climbing_out_halfway: CompanionPath::Module("instruments/../../secret") => None,
        no_climbing_out_of_instruments: CompanionPath::Instrument("../../secret") => None,
        no_absolute_paths: CompanionPath::Module("/etc/hosts") => None,
        no_drive_letters: CompanionPath::Module("C:\\Windows\\win.ini") => None,
    }

    #[test]
    fn players_bring_their_own_data() {
        let mut companions = companions_of("https://example.com/ahx.x");
        let waves = CompanionPath::Environment("EaglePlayer/ahx.waves");
        assert!(companions.exists(waves) && companions.load(waves).is_some());
        assert!(companions.folder.is_none());
    }

    // Future Player is silent without it.
    #[test]
    fn module_can_be_read_again_even_from_a_url() {
        let mut companions = companions_of("https://example.com/music/fp.x");
        let module = CompanionPath::Module("FP.x");
        assert!(companions.exists(module));
        assert_eq!(companions.load(module).as_deref(), Some(&b"as loaded"[..]));
    }

    #[test]
    fn file_urls_and_bare_names_have_a_folder() {
        let folder = music();
        let url = format!("file://{}/tunes/mdat.x", folder.path().display());
        let mut companions = companions_of(&url);
        assert!(companions.exists(CompanionPath::Module("smpl.x")));
        assert_eq!(folder_of("mdat.x"), Some("./".into()));
    }
}
