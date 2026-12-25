// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Files that a player reads besides the module, such as its samples.

use crate::collection::path_on_disk;
use crate::engine::{LARGEST_FILE, Module};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use uade::players::Players;
use uade::{CompanionFiles, CompanionPath};

/// Where `Instruments:` is, beside the module.
const INSTRUMENTS: &str = "instruments";

/// Limits on what is read before anyone asks; [`LARGEST_FILE`] is another, for
/// namesakes and instruments each. Few tunes have more than one file named like
/// them.
const MOST_FILES: usize = 256;
const MOST_NAMESAKES: usize = 8;

/// What a tune's player may read: its own data, and files beside the module.
pub struct Companions {
    players: Players,
    /// Some players read it again, by name, wherever it came from.
    module: Arc<Module>,
    /// Absent for tunes from the network, whose files can only be packed with
    /// them.
    folder: Option<PathBuf>,
    /// Present once the tune has started. Shared only until then.
    nearby: Arc<OnceLock<Nearby>>,
    late: Late,
}

impl Companions {
    pub fn new(players: Players, module: Arc<Module>) -> Self {
        Self {
            players,
            folder: folder_of(&module.source),
            module,
            nearby: Arc::default(),
            late: Late::default(),
        }
    }

    fn is_module(&self, path: CompanionPath<'_>) -> bool {
        matches!(path, CompanionPath::Module(path)
            if path.eq_ignore_ascii_case(&file_name(&self.module)))
    }

    fn on_disk(&self, path: CompanionPath<'_>) -> Option<PathBuf> {
        find(self.folder.as_ref()?, &beside(path)?)
    }

    fn unpacked(&self, path: CompanionPath<'_>) -> Option<Vec<u8>> {
        let Some(nearby) = self.nearby.get() else {
            return fs::read(self.on_disk(path)?).ok();
        };
        let path = beside(path)?;
        let found = nearby.get(&path).cloned();
        if found.is_none() && self.folder.is_some() {
            self.late.0.get_or_init(|| path.into_owned());
        }
        found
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

/// Starts a tune with its companions, which may read the disk until `start`
/// returns. From then on they are asked on the audio thread, and answer from
/// memory alone.
pub fn start_with<T, E>(
    players: Players,
    module: Arc<Module>,
    start: impl FnOnce(Companions) -> Result<T, E>,
) -> Result<(T, Late), E> {
    let companions = Companions::new(players, module);
    let late = companions.late.clone();
    let nearby = Arc::clone(&companions.nearby);
    let folder = companions.folder.clone();
    let name = file_name(&companions.module);
    let started = start(companions)?;
    let files = folder.map(|folder| Nearby::read(&folder, &name));
    // Set only here, so it cannot have been before.
    let _ = nearby.set(files.unwrap_or_default());
    Ok((started, late))
}

/// The first file asked for once a tune had started, that might have been on disk.
#[derive(Clone, Default)]
pub struct Late(Arc<OnceLock<String>>);

impl Late {
    /// Adds to `why` a tune broke off what it may have lacked.
    pub fn explain(&self, why: &str) -> String {
        match self.0.get() {
            Some(file) => format!("{why}, after asking too late for {file}"),
            None => why.to_string(),
        }
    }
}

/// Files read before anyone asked, by [`key`].
#[derive(Default)]
struct Nearby(BTreeMap<String, Vec<u8>>);

impl Nearby {
    /// Reads what a tune is most likely to ask for, within limits: files named
    /// like the module, and the instruments. As any of them may be unrelated,
    /// neither kind takes the other's room.
    fn read(folder: &Path, module: &str) -> Self {
        let mut nearby = Self::default();
        let instruments = child(folder, INSTRUMENTS.as_ref());
        let instruments = instruments.iter().flat_map(|folder| {
            let names = file_names(folder).into_iter();
            names.map(|name| (folder.join(&name), format!("{INSTRUMENTS}/{name}")))
        });
        let files = namesakes(module, file_names(folder))
            .into_iter()
            .map(|name| (folder.join(&name), name));
        nearby.add(files);
        nearby.add(instruments.take(MOST_FILES - MOST_NAMESAKES));
        nearby
    }

    /// Reads as many of `files` as there is room for.
    fn add(&mut self, files: impl Iterator<Item = (PathBuf, String)>) {
        let mut room = LARGEST_FILE;
        for (file, path) in files {
            if let (Some(key), Some(bytes)) = (key(&path), read_within(&file, room)) {
                room -= bytes.len() as u64;
                self.0.entry(key).or_insert(bytes);
            }
        }
    }

    fn get(&self, path: &str) -> Option<&Vec<u8>> {
        self.0.get(&key(path)?)
    }
}

/// The same for every way to write a path, as the Amiga does not tell upper from
/// lower case. None if it leads out of the folder.
fn key(path: &str) -> Option<String> {
    let parts = Path::new(path).components().map(|part| match part {
        Component::Normal(name) => Some(name.to_str()?.to_ascii_lowercase()),
        _ => None,
    });
    Some(parts.collect::<Option<Vec<_>>>()?.join("/"))
}

/// In order, so that the limits always leave out the same.
fn file_names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let names = entries.filter_map(|entry| entry.file_name().into_string().ok());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

/// Which of `names` share the module's: `mod.x.nt` has all of `mod.x`, `smpl.x`
/// what is after its dot, and `x.ins` what is before that of `x.mod`. The other
/// side tells the format, which a whole folder may share, so the rarer comes first.
fn namesakes(module: &str, names: Vec<String>) -> Vec<String> {
    let lower = |name: &str| name.to_ascii_lowercase();
    let before = |name: &str| lower(name.rsplit_once('.').map_or(name, |(stem, _)| stem));
    let after = |name: &str| name.split_once('.').map(|(_, stem)| lower(stem));
    let whole = format!("{}.", lower(module));

    let others = names
        .into_iter()
        .filter(|name| lower(name) != lower(module));
    let (mut found, others): (Vec<_>, Vec<_>) =
        others.partition(|name| lower(name).starts_with(&whole));
    let (mut rare, others): (Vec<_>, Vec<_>) = others
        .into_iter()
        .partition(|name| before(name) == before(module));
    let is_alike = |name: &String| after(name).is_some() && after(name) == after(module);
    let mut common: Vec<_> = others.into_iter().filter(is_alike).collect();
    if common.len() < rare.len() {
        std::mem::swap(&mut rare, &mut common);
    }
    found.extend(rare.into_iter().chain(common));
    found.truncate(MOST_NAMESAKES);
    found
}

/// Pipes and the like are left alone, as reading them might never end.
fn read_within(file: &Path, room: u64) -> Option<Vec<u8>> {
    let is_wanted = fs::metadata(file).is_ok_and(|it| it.is_file() && it.len() <= room);
    let mut bytes = vec![];
    // It may have grown since.
    let file = is_wanted.then(|| File::open(file).ok())??;
    file.take(room).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

impl CompanionFiles for Companions {
    fn load(&mut self, path: CompanionPath<'_>) -> Option<Vec<u8>> {
        if self.is_module(path) {
            return Some(self.module.bytes.clone());
        }
        self.players
            .load(path)
            .or_else(|| self.packed(path).map(<[u8]>::to_vec))
            .or_else(|| self.unpacked(path))
    }

    fn exists(&mut self, path: CompanionPath<'_>) -> bool {
        self.is_module(path)
            || self.players.exists(path)
            || self.packed(path).is_some()
            || match self.nearby.get() {
                Some(nearby) => beside(path).is_some_and(|path| nearby.get(&path).is_some()),
                None => self.on_disk(path).is_some(),
            }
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

    /// Companions of a tune that has started, and what it asked for since.
    fn started(folder: &TempFolder, module: &str) -> (Companions, Late) {
        let source = folder.path().join(module);
        let module = module_from(source.to_str().unwrap(), b"as loaded");
        start_with(Players::all(), Arc::new(module), Ok::<_, ()>).unwrap()
    }

    // Invariant: nothing reads the disk once a tune has started. Without the
    // files there, whatever still comes was in memory.
    macro_rules! late_tests {
        ($($name:ident: $path:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let folder = music();
                    folder.write("tunes/unrelated", "unrelated");
                    folder.write("tunes/other.y", "unrelated");
                    let (mut companions, _) = started(&folder, "tunes/mdat.x");
                    drop(folder);
                    let expected: Option<&[u8]> = $expected;
                    assert_eq!(companions.load($path).as_deref(), expected);
                    assert_eq!(companions.exists($path), expected.is_some());
                }
            )*
        };
    }

    late_tests! {
        late_instrument_with_a_slash: CompanionPath::Instrument("/drum") => Some(b"drum"),
        late_module: CompanionPath::Module("MDAT.x") => Some(b"as loaded"),
        late_namesake: CompanionPath::Module("smpl.X") => Some(b"samples"),
        late_instrument: CompanionPath::Instrument("DRUM") => Some(b"drum"),
        late_instrument_by_path: CompanionPath::Module("instruments/drum") => Some(b"drum"),
        late_unrelated: CompanionPath::Module("unrelated") => None,
        late_unrelated_with_a_dot: CompanionPath::Module("other.y") => None,
        late_missing: CompanionPath::Module("smpl.y") => None,
        late_climbing_out: CompanionPath::Module("../secret") => None,
        late_player_data: CompanionPath::Environment("nothing") => None,
    }

    #[test]
    fn late_file_is_not_looked_for() {
        let folder = music();
        let (mut companions, late) = started(&folder, "tunes/mdat.x");
        assert_eq!(late.explain("crashed"), "crashed");
        folder.write("tunes/new", "new");
        for name in ["new", "newer"] {
            assert!(companions.load(CompanionPath::Module(name)).is_none());
        }
        assert_eq!(
            late.explain("crashed"),
            "crashed, after asking too late for new"
        );
    }

    #[test]
    fn packed_files_come_at_any_time() {
        let files = [("a/mdat.x", "module"), ("a/other", "other")];
        let files = files.map(|(path, text)| (path.into(), text.into()));
        let module = Module::packed("ftp://example.com/a.lha/x", "a/mdat.x", files.into());
        let module = Arc::new(module.unwrap());
        let (mut companions, late) = start_with(Players::all(), module, Ok::<_, ()>).unwrap();
        let other = companions.load(CompanionPath::Module("other"));
        assert_eq!(other.as_deref(), Some(&b"other"[..]));
        // It could not have been anywhere else.
        assert!(companions.load(CompanionPath::Module("missing")).is_none());
        assert_eq!(late.explain("crashed"), "crashed");
    }

    // Many names are alike only for their format, on either side of the dot.
    #[test]
    fn namesakes_are_found_in_a_full_folder() {
        for (module, wanted) in [
            ("x.mod", "x.ins"),
            ("mod.x", "smp.x"),
            ("mod.x", "mod.x.nt"),
        ] {
            let folder = TempFolder::new();
            for i in 0..100 {
                folder.write(&module.replace('x', &i.to_string()), "another");
            }
            folder.write(module, "module");
            folder.write(wanted, "samples");
            let nearby = Nearby::read(folder.path(), module);
            assert!(nearby.0.contains_key(wanted), "{wanted}");
            assert!(nearby.0.len() <= MOST_FILES);
        }
    }

    #[test]
    fn too_much_is_left_out() {
        let folder = music();
        let large = vec![0; LARGEST_FILE as usize];
        folder.write("tunes/big.x", &large);
        folder.write("tunes/Instruments/Large", &large);
        for i in 0..2 * MOST_FILES {
            folder.write(&format!("tunes/Instruments/more {i}"), "more");
        }
        let nearby = Nearby::read(&folder.path().join("tunes"), "mdat.x").0;
        let size: usize = nearby.values().map(Vec::len).sum();
        assert!(size as u64 <= LARGEST_FILE);
        assert!((MOST_FILES - MOST_NAMESAKES..=MOST_FILES).contains(&nearby.len()));
        for (path, is_there) in [
            ("smpl.x", true),
            ("big.x", false),
            ("instruments/drum", true),
            ("instruments/large", false),
        ] {
            assert_eq!(nearby.contains_key(path), is_there, "{path}");
        }
    }

    // Invariant: neither kind of file takes the other's room.
    #[test]
    fn namesakes_and_instruments_both_have_room() {
        for crowd in ["mdat.", "Instruments/"] {
            let folder = music();
            // Leaves room for the samples, but for nothing else.
            let large = vec![0; LARGEST_FILE as usize - b"samples".len()];
            folder.write(&format!("tunes/{crowd}0"), large);
            let nearby = Nearby::read(&folder.path().join("tunes"), "mdat.x").0;
            for path in ["smpl.x", "instruments/drum"] {
                assert!(nearby.contains_key(path), "{path} beside {crowd}");
            }
        }
    }

    // Invariant: the limit is on all files of a kind together.
    #[test]
    fn files_share_the_room() {
        let folder = TempFolder::new();
        let half = vec![0; LARGEST_FILE as usize / 2];
        for name in ["a.x", "b.x", "c.x"] {
            folder.write(name, &half);
        }
        let nearby = Nearby::read(folder.path(), "mdat.x").0;
        assert_eq!(nearby.into_keys().collect::<Vec<_>>(), ["a.x", "b.x"]);
    }

    // Invariant: what was read lives no longer than the tune.
    #[test]
    fn files_go_with_the_tune() {
        let (companions, late) = started(&music(), "tunes/mdat.x");
        let nearby = Arc::downgrade(&companions.nearby);
        drop(companions);
        assert!(nearby.upgrade().is_none());
        assert_eq!(late.explain("crashed"), "crashed");
    }

    #[test]
    fn tune_that_does_not_start_reads_nothing() {
        let folder = music();
        let source = folder.path().join("tunes/mdat.x");
        let module = Arc::new(module_from(source.to_str().unwrap(), b""));
        let outcome = start_with(Players::all(), module, |_| Err::<(), _>("no"));
        assert_eq!(outcome.err(), Some("no"));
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
