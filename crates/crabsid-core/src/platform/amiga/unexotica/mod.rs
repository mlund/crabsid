// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! UnExoticA, the archive of Amiga game and demo music.

mod ftp;
mod names;
#[cfg(test)]
mod testing;

use super::Uade;
use crate::collection::{Cache, Collection, Entry, Kind, level};
use crate::engine::{Format, LARGEST_FILE, Module};
use std::collections::HashSet;
use std::io;
use uade::lha;

/// Every archive there was at the last crawl, by `uade-rs unexotica index`:
/// the server has no such list.
const INDEX: &str = include_str!("index.txt");
const COMMENT: char = '#';
/// Before the size of an archive.
const SEPARATOR: char = '\t';

const SERVER: &str = "ftp.exotica.org.uk";
/// The archive's top on the server.
const TOP: &str = "/pub/exotica/media/audio/UnExoticA";

/// The folder for files that only their suffix makes music, as it does many
/// instruments. No file can be in a real one: `:` ends the name of a volume.
const UNSURE: &str = ":unsure";

/// Gets a file by its path below the archive's top.
type Download = Box<dyn Fn(&str) -> io::Result<Vec<u8>> + Send + Sync>;

/// Archives are folders here, with their tunes in them.
pub struct Unexotica {
    cache: Cache,
    download: Download,
    /// Paths of all archives.
    archives: Vec<&'static str>,
    uade: Uade,
}

/// Path and contents.
type File = (String, Vec<u8>);

/// Downloads from the real server.
pub fn from_server(path: &str) -> io::Result<Vec<u8>> {
    ftp::download(SERVER, &format!("{TOP}/{path}"))
}

impl Unexotica {
    pub fn new(cache: Cache, download: Download) -> Self {
        Self {
            cache,
            download,
            archives: archives(INDEX),
            uade: Uade::new(),
        }
    }

    fn unpack(&self, archive: &str) -> io::Result<Vec<File>> {
        self.cache.get(archive, || (self.download)(archive), files)
    }

    /// The music in `folder`, which is in `archive` or the archive itself.
    fn tunes(&self, folder: &str, archive: &str) -> io::Result<Vec<Entry>> {
        let files = self.unpack(archive)?;
        let sure = paths(archive, &files, |name, bytes| {
            self.uade.recognises(name, bytes)
        });
        let unsure = paths(archive, &files, |name, bytes| {
            self.uade.may_play(name, bytes) && !self.uade.recognises(name, bytes)
        });
        if sure.is_empty() && unsure.is_empty() {
            return Err(io::Error::other("nothing here can be played"));
        }
        let unsure_folder = format!("{archive}/{UNSURE}");
        if folder == unsure_folder {
            return Ok(unsure.iter().map(|p| Entry::at(p, Kind::Tune)).collect());
        }
        let mut entries = skip_lone_folders(folder, &sure);
        if folder == archive && !unsure.is_empty() {
            // Last, as few of these are music.
            entries.push(Entry::at(&unsure_folder, Kind::Folder));
        }
        Ok(entries)
    }
}

impl Collection for Unexotica {
    fn name(&self) -> &'static str {
        "UnExoticA"
    }

    fn list(&self, folder: &str) -> io::Result<Vec<Entry>> {
        let entries = match split(folder) {
            Some((archive, _)) => self.tunes(folder, archive)?,
            None => level(folder, self.archives.iter().copied(), Kind::Folder),
        };
        if entries.is_empty() {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(entries)
    }

    fn fetch(&self, path: &str) -> io::Result<Module> {
        let (archive, inside) = split(path).ok_or(io::ErrorKind::NotFound)?;
        let source = format!("{}{}", address(), encode(path));
        Module::packed(source, inside, self.unpack(archive)?).ok_or(io::ErrorKind::NotFound.into())
    }

    fn locate(&self, source: &str) -> Option<String> {
        let path = decode(source.strip_prefix(&address())?)?;
        split(&path).is_some().then_some(path)
    }

    fn search(&self, query: &str) -> Option<Vec<Entry>> {
        let query = query.to_lowercase();
        let matches = |path: &str| {
            let text = format!("{path}\n{}", title(path).unwrap_or_default());
            text.to_lowercase().contains(&query)
        };
        let found = self.archives.iter().filter(|path| matches(path));
        Some(found.map(|path| Entry::at(path, Kind::Folder)).collect())
    }

    fn label(&self, entry: &Entry) -> String {
        match split(&entry.path) {
            Some((_, "")) => title(&entry.path).unwrap_or_else(|| entry.name.clone()),
            Some((_, UNSURE)) => "Perhaps music".into(),
            // Whoever packed these chose their names.
            Some(_) => entry.name.clone(),
            None => words(&entry.name),
        }
    }
}

/// Paths in the collection of those `files` that are `music` by name and
/// content, and small enough to open.
fn paths(archive: &str, files: &[File], music: impl Fn(&str, &[u8]) -> bool) -> Vec<String> {
    let fits = |(path, bytes): &&File| {
        let name = path.rsplit('/').next().unwrap_or(path);
        bytes.len() as u64 <= LARGEST_FILE && music(name, bytes)
    };
    let path = |(path, _): &File| format!("{archive}/{path}");
    files.iter().filter(fits).map(path).collect()
}

/// What is in `folder`, or in the first one below it with more than a folder:
/// nearly every archive has all its files in one.
fn skip_lone_folders(folder: &str, tunes: &[String]) -> Vec<Entry> {
    let below = |folder: &str| level(folder, tunes.iter().map(String::as_str), Kind::Tune);
    let mut entries = below(folder);
    while let [only] = entries.as_slice()
        && only.kind == Kind::Folder
    {
        entries = below(&only.path);
    }
    entries
}

/// What all sources start with.
fn address() -> String {
    format!("ftp://{SERVER}{TOP}/")
}

/// Escapes only what an address or a line in a playlist cannot hold, as people
/// read them.
fn encode(path: &str) -> String {
    let inner = path.trim_end().len();
    let escape = |(at, letter): (usize, char)| {
        let special = matches!(letter, '%' | '?' | '#' | '\\') || letter.is_control();
        if special || at >= inner {
            let mut bytes = [0; 4];
            let bytes = letter.encode_utf8(&mut bytes).bytes();
            bytes.map(|byte| format!("%{byte:02X}")).collect()
        } else {
            letter.to_string()
        }
    };
    path.char_indices().map(escape).collect()
}

fn decode(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (byte, rest) = hex_byte(part)?;
        bytes.push(byte);
        bytes.extend(rest.as_bytes());
    }
    String::from_utf8(bytes).ok()
}

/// The byte that `text` starts with as two digits, and the rest.
fn hex_byte(text: &str) -> Option<(u8, &str)> {
    let (digits, rest) = text.split_at_checked(2)?;
    Some((u8::from_str_radix(digits, 16).ok()?, rest))
}

/// What is in an `archive`. Of files with the same name, only the first can be
/// told by its path.
fn files(archive: &[u8]) -> io::Result<Vec<File>> {
    let members = lha::unpack(archive).map_err(io::Error::other)?;
    let names = names::names(archive)?;
    let mut seen = HashSet::new();
    let files = names
        .into_iter()
        .zip(members.into_iter().map(|member| member.data));
    Ok(files
        .filter(|(path, _)| seen.insert(path.clone()))
        .collect())
}

fn archives(index: &'static str) -> Vec<&'static str> {
    index
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with(COMMENT))
        .map(|line| line.split_once(SEPARATOR).map_or(line, |(path, _)| path))
        .filter(|path| !is_cd_audio(path))
        .collect()
}

/// Tracks from a game's CD, which no player here plays.
fn is_cd_audio(archive: &str) -> bool {
    let stem = archive.rsplit_once('.').map_or(archive, |(stem, _)| stem);
    stem.to_ascii_lowercase().ends_with("_cdda")
}

/// Game and composer of an `archive`, as people write them.
fn title(archive: &str) -> Option<String> {
    let (folder, file) = archive.rsplit_once('/')?;
    let (_, composer) = folder.rsplit_once('/')?;
    let (game, _) = file.rsplit_once('.')?;
    Some(format!("{} - {}", words(game), words(composer)))
}

fn words(name: &str) -> String {
    name.replace('_', " ")
}

/// The archive that `path` leads to or into, and the rest of the path.
fn split(path: &str) -> Option<(&str, &str)> {
    let ends = path.match_indices('/').map(|(at, _)| at);
    ends.chain([path.len()])
        .find(|&end| is_archive(&path[..end]))
        .map(|end| (&path[..end], path[end..].trim_start_matches('/')))
}

fn is_archive(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.ends_with(".lha") || path.ends_with(".lzh")
}

#[cfg(test)]
mod tests {
    use super::super::Uade;
    use super::super::companions::Companions;
    use super::super::testing::{NORMAL, tracker_module};
    use super::testing::{archive, latin1_archive, newer_archive};
    use super::*;
    use crate::browser::Browser;
    use crate::browser::testing::enter;
    use crate::collection::fetch;
    use crate::collection::testing::TempFolder;
    use crate::engine::Format;
    use crate::engine::SILENCE;
    use crate::engine::testing::{SAMPLE_RATE, render};
    use crate::playlist::Playlist;
    use std::sync::Arc;
    use uade::players::Players;
    use uade::{CompanionFiles, CompanionPath};

    /// In the bundled index.
    const GOLF: &str = "Game/Fulton_Douglas/Will_Harveys_Zany_Golf.lha";

    /// The archive as it is when every download gives `bytes`.
    fn serving(bytes: Vec<u8>) -> Unexotica {
        Unexotica::new(Cache::new(None), Box::new(move |_| Ok(bytes.clone())))
    }

    fn find(collection: &Unexotica, folder: &str, name: &str) -> Entry {
        let entries = collection.list(folder).unwrap();
        let found = entries.iter().find(|entry| entry.name == name);
        found
            .unwrap_or_else(|| panic!("no {name} in {folder}"))
            .clone()
    }

    #[test]
    fn leads_from_the_top_to_a_playing_tune() {
        let tune = tracker_module("Zany", NORMAL);
        let collection = serving(archive(&[("mod.golf", &tune)]));
        let mut folder = String::new();
        for part in GOLF.split('/') {
            let entry = find(&collection, &folder, part);
            assert_eq!(entry.kind, Kind::Folder);
            folder = entry.path;
        }
        let entry = find(&collection, &folder, "mod.golf");
        assert_eq!(entry.kind, Kind::Tune);
        let module = collection.fetch(&entry.path).unwrap();
        let engine = Uade::new().open(&module, None, SAMPLE_RATE).ok().unwrap();
        assert_eq!(engine.info().title, "Zany");
    }

    /// Content that no format has, but which a name may still claim.
    const TEXT: &[u8] = b"Just some text, longer than the shortest of modules may be.";

    /// What is in `folder` of an archive with these files, as (path, kind).
    fn listed(names: &[&str], folder: &str) -> io::Result<Vec<(String, Kind)>> {
        let files: Vec<_> = names.iter().map(|name| (*name, TEXT)).collect();
        let entries = serving(archive(&files)).list(&format!("{GOLF}{folder}"))?;
        let inside = |entry: Entry| (entry.path.replace(GOLF, ""), entry.kind);
        Ok(entries.into_iter().map(inside).collect())
    }

    macro_rules! listing_tests {
        ($($name:ident: $files:expr, $folder:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let expected = $expected.map(|(path, kind): (&str, _)| (path.to_string(), kind));
                    assert_eq!(listed(&$files, $folder).unwrap(), expected);
                }
            )*
        };
    }

    // A name such as `fp.a` makes a file a tune.
    listing_tests! {
        folders_first: ["fp.a", "More/fp.b"], "" => [("/More", Kind::Folder), ("/fp.a", Kind::Tune)],
        folders_can_be_opened: ["fp.a", "More/fp.b"], "/More" => [("/More/fp.b", Kind::Tune)],
        // Nearly every archive has one, named after itself.
        lone_folders_are_skipped: ["Golf/In/fp.a"], "" => [("/Golf/In/fp.a", Kind::Tune)],
        only_music_is_shown: ["fp.a", "smpl.a", "Texts/readme"], "" => [("/fp.a", Kind::Tune)],
        volumes_are_folders: ["fp.a", "DH0:fp.a"], "/DH0" => [("/DH0/fp.a", Kind::Tune)],
        no_nameless_folders: ["/fp.a", "Golf//fp.b"], "" => [("/Golf", Kind::Folder), ("/fp.a", Kind::Tune)],
        archives_inside_are_nothing_special: ["fp.a", "x.lha/fp.b"], "/x.lha" => [("/x.lha/fp.b", Kind::Tune)],
    }

    const APART: &str = "/:unsure";

    // Suffixes also match instruments, so these are out of the way.
    listing_tests! {
        suffixes_are_apart: ["a.fp", "fp.a", "readme"], "" => [("/fp.a", Kind::Tune), (APART, Kind::Folder)],
        suffixes_alone_are_apart: ["Golf/a.fp"], "" => [(APART, Kind::Folder)],
        suffixes_are_only_at_the_top: ["A/a.fp", "A/fp.a", "fp.b"], "/A" => [("/A/fp.a", Kind::Tune)],
        suffixes_from_all_folders: ["A/b.fp", "a.fp", "fp.a", "readme"], APART => [("/A/b.fp", Kind::Tune), ("/a.fp", Kind::Tune)],
    }

    #[test]
    fn unsure_tunes_load() {
        let collection = serving(archive(&[("Golf/a.fp", TEXT)]));
        let entries = collection.list(&format!("{GOLF}{APART}")).unwrap();
        let module = collection.fetch(&entries[0].path).unwrap();
        assert_eq!(module.bytes, TEXT);
        assert_eq!(
            collection.locate(&module.source).as_ref(),
            Some(&entries[0].path)
        );
    }

    #[test]
    fn archive_without_music_says_so() {
        let why = listed(&["readme"], "").unwrap_err();
        assert_eq!(why.to_string(), "nothing here can be played");
    }

    #[test]
    fn missing_things_are_errors() {
        let collection = serving(archive(&[("fp.a", TEXT)]));
        for folder in ["Game/Nobody", "Games", &format!("{GOLF}/None")] {
            assert!(collection.list(folder).is_err(), "{folder}");
        }
        for path in ["Game", GOLF, &format!("{GOLF}/fp.b")] {
            assert!(collection.fetch(path).is_err(), "{path}");
        }
    }

    // Invariant: every tune that is listed can be loaded.
    #[test]
    fn oddly_named_tunes_load() {
        let collection = serving(archive(&[("DH0:/fp.a", b"first"), ("DH0:fp.a", b"second")]));
        let entries = collection.list(GOLF).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(collection.fetch(&entries[0].path).unwrap().bytes, b"first");
    }

    /// Every tune in an archive with these files.
    fn sources(collection: &Unexotica) -> Vec<String> {
        let entries = collection.list(GOLF).unwrap();
        let source = |entry: &Entry| collection.fetch(&entry.path).unwrap().source;
        entries.iter().map(source).collect()
    }

    #[test]
    fn source_is_the_address_on_the_server() {
        let collection = serving(archive(&[("Golf/fp.a b#1", TEXT)]));
        let expected = "ftp://ftp.exotica.org.uk/pub/exotica/media/audio/UnExoticA/Game/Fulton_Douglas/Will_Harveys_Zany_Golf.lha/Golf/fp.a b%231";
        assert_eq!(sources(&collection), [expected]);
    }

    #[test]
    fn other_sources_are_not_from_here() {
        let collection = serving(archive(&[]));
        for source in [
            "/music/fp.a",
            "ftp://ftp.exotica.org.uk/pub/x",
            "ftp://example.com/x.lha/fp.a",
        ] {
            assert_eq!(collection.locate(source), None, "{source}");
        }
    }

    macro_rules! playlist_tests {
        ($($name:ident: $file:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    survives_a_playlist($file);
                }
            )*
        };
    }

    /// Saves the tune in a playlist, and loads what that names.
    fn survives_a_playlist(file: &str) {
        let collection = serving(archive(&[(file, TEXT)]));
        let entries = collection.list(GOLF).unwrap();
        let tune = collection.fetch(&entries[0].path).unwrap();

        let folder = TempFolder::new();
        let path = folder.path().join("list.m3u");
        let mut playlist = Playlist::default();
        playlist.add(&tune.source, Some(2));
        playlist.save(&path).unwrap();
        let saved = Playlist::load(&path).unwrap().entries.remove(0);

        assert_eq!(saved.subsong, Some(2));
        let again = fetch(&[Box::new(collection)], &saved.source).unwrap();
        assert_eq!((again.source, again.bytes), (tune.source, tune.bytes));
    }

    // Invariant: a tune's source leads back to it, whatever its name.
    playlist_tests! {
        plain: "fp.a",
        in_folders: "A/B/fp.a",
        percent: "fp.100%25",
        question_mark: "fp.what?",
        hash: "fp.#1",
        at_sign: "fp.a@3",
        backslash: "a\\fp.b",
        space_at_the_end: "fp.a ",
        tab_at_the_end: "fp.a\t",
        line_break: "fp.a\nb",
        accents: "fp.\u{e9}\u{a0}",
    }

    /// A collection that keeps its downloads in `folder`.
    fn keeping(folder: &TempFolder, download: Download) -> Unexotica {
        Unexotica::new(Cache::new(Some(folder.path().into())), download)
    }

    fn offline() -> Download {
        Box::new(|_| Err(io::Error::other("offline")))
    }

    // Invariant: an archive is downloaded once and for all.
    #[test]
    fn opened_archives_stay_across_restarts_and_refreshes() {
        let folder = TempFolder::new();
        let bytes = archive(&[("fp.a", TEXT)]);
        let online = keeping(&folder, Box::new(move |_| Ok(bytes.clone())));
        assert_eq!(online.list(GOLF).unwrap().len(), 1);
        let later = keeping(&folder, offline());
        later.prepare(true).unwrap();
        assert_eq!(later.fetch(&format!("{GOLF}/fp.a")).unwrap().bytes, TEXT);
    }

    // Invariant: only a sound archive is kept.
    #[test]
    fn damaged_downloads_are_not_kept() {
        let folder = TempFolder::new();
        let sound = archive(&[("fp.a", TEXT)]);
        let mut corrupt = sound.clone();
        // The last byte only ends the archive.
        let last = corrupt.len() - 2;
        corrupt[last] ^= 1;
        let cut = sound[..sound.len() / 2].to_vec();
        for bad in [b"<html>Busy</html>".to_vec(), vec![], cut, corrupt] {
            let collection = keeping(&folder, Box::new(move |_| Ok(bad.clone())));
            assert!(collection.list(GOLF).is_err());
        }
        let collection = keeping(&folder, Box::new(move |_| Ok(sound.clone())));
        assert_eq!(collection.list(GOLF).unwrap().len(), 1);
    }

    // Invariant: nothing is downloaded until an archive is opened.
    #[test]
    fn browsing_needs_no_network() {
        let collection = Unexotica::new(Cache::new(None), Box::new(|path| panic!("{path}")));
        for folder in ["", "Game", "Game/Fulton_Douglas"] {
            assert!(!collection.list(folder).unwrap().is_empty());
        }
    }

    /// Paths of what a search finds.
    fn found(query: &str) -> Vec<String> {
        let entries = serving(vec![]).search(query).unwrap();
        assert!(entries.iter().all(|entry| entry.kind == Kind::Folder));
        entries.into_iter().map(|entry| entry.path).collect()
    }

    macro_rules! search_tests {
        ($($name:ident: $query:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(found($query), $expected);
                }
            )*
        };
    }

    const IMMORTAL: &str = "Game/Fulton_Douglas/Immortal.lha";

    search_tests! {
        by_title: "Zany Golf" => [GOLF],
        by_file_name: "zany_golf" => [GOLF],
        by_composer: "FULTON DOUGLAS" => [IMMORTAL, GOLF],
        by_path: "fulton_douglas/imm" => [IMMORTAL],
        without_matches: "no such game" => [""; 0],
        // Tracks from CDs, which no player here plays.
        without_cd_audio: "_cdda" => [""; 0],
    }

    macro_rules! label_tests {
        ($($name:ident: $path:expr, $kind:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let entry = Entry::at($path, $kind);
                    assert_eq!(serving(vec![]).label(&entry), $expected);
                }
            )*
        };
    }

    label_tests! {
        archives_tell_the_composer: GOLF, Kind::Folder => "Will Harveys Zany Golf - Fulton Douglas",
        composers_read_like_names: "Game/Fulton_Douglas", Kind::Folder => "Fulton Douglas",
        files_keep_their_names: "Game/A_B/C.lha/D_E/fp.a_b", Kind::Tune => "fp.a_b",
        unsure_tunes_say_so: "Game/A_B/C.lha/:unsure", Kind::Folder => "Perhaps music",
        folders_inside_keep_their_names: "Game/A_B/C.lha/D_E", Kind::Folder => "D_E",
    }

    #[test]
    fn found_archives_open() {
        let collection = serving(archive(&[("Golf/fp.a", TEXT)]));
        let mut browser = Browser::new(vec![Box::new(collection)]);
        browser.search("zany golf").unwrap();
        assert!(enter(&mut browser).unwrap().is_none());
        assert_eq!(enter(&mut browser).unwrap().unwrap().bytes, TEXT);
        browser.up();
        assert_eq!(browser.view().title, "Search: zany golf (1 found)");
    }

    /// Asks the real server, so run it by hand with `--ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn real_tune_in_two_files_plays() {
        let collection = Unexotica::new(Cache::new(None), Box::new(from_server));
        let folder = "Game/Huelsbeck_Chris/Monkey_Island.lha";
        let entries = collection.list(folder).unwrap();
        assert_eq!(entries.len(), 1);
        let module = collection.fetch(&entries[0].path).unwrap();
        let mut engine = Uade::new().open(&module, None, SAMPLE_RATE).ok().unwrap();
        let sound = render(&mut *engine, SAMPLE_RATE as usize, 512);
        assert!(sound.iter().any(|frame| *frame != SILENCE));
    }

    // Comments in the index are no folders.
    #[test]
    fn top_has_games_and_demos() {
        let entries = serving(vec![]).list("").unwrap();
        let names: Vec<_> = entries.into_iter().map(|entry| entry.name).collect();
        assert_eq!(names, ["Demo", "Game"]);
    }

    // Invariant: whatever happens on disk, an archive opens while online.
    #[test]
    fn damaged_archives_on_disk_are_downloaded_again() {
        let folder = TempFolder::new();
        let bytes = archive(&[("fp.a", TEXT)]);
        let collection = keeping(&folder, Box::new(move |_| Ok(bytes.clone())));
        collection.list(GOLF).unwrap();
        for file in std::fs::read_dir(folder.path()).unwrap().flatten() {
            std::fs::write(file.path(), "").unwrap();
        }
        assert_eq!(collection.list(GOLF).unwrap().len(), 1);
        // The new download took its place.
        assert_eq!(keeping(&folder, offline()).list(GOLF).unwrap().len(), 1);
    }

    // Players ask for files by names in Latin-1, as on an Amiga.
    #[test]
    fn accented_names_are_readable() {
        let bytes = latin1_archive(b"Instruments/fl\xFBte", b"wave");
        let collection = serving([&bytes[..bytes.len() - 1], &archive(&[("fp.a", TEXT)])].concat());
        let module = collection.fetch(&format!("{GOLF}/fp.a")).unwrap();
        let mut companions = Companions::new(Players::all(), Arc::new(module));
        let instrument = companions.load(CompanionPath::Instrument("fl\u{fb}te"));
        assert_eq!(instrument.as_deref(), Some(&b"wave"[..]));
    }

    // Invariant: files with different names stay apart.
    #[test]
    fn percent_signs_are_no_accents() {
        let accented = latin1_archive(b"fp.\xFB", b"accented");
        let literal = archive(&[("fp.%fb", b"literal")]);
        let collection = serving([&accented[..accented.len() - 1], &literal].concat());
        for (name, expected) in [("fp.\u{fb}", "accented"), ("fp.%fb", "literal")] {
            let module = collection.fetch(&format!("{GOLF}/{name}")).unwrap();
            assert_eq!(module.bytes, expected.as_bytes(), "{name}");
        }
    }

    // Newer archives have folder and name apart from each other.
    #[test]
    fn newer_archives_open() {
        let bytes = newer_archive(b"Golf\xFFIn\xFF", b"fp.\xFB", TEXT);
        let entries = serving(bytes).list(GOLF).unwrap();
        assert_eq!(
            entries,
            [Entry::at(&format!("{GOLF}/Golf/In/fp.\u{fb}"), Kind::Tune)]
        );
    }

    // Invariant: every tune that is listed loads, and is small enough to open.
    #[test]
    fn only_the_first_of_two_files_counts() {
        let files = [("fp.a", &b""[..]), ("fp.a", TEXT), ("fp.b", TEXT)];
        let entries = serving(archive(&files)).list(GOLF).unwrap();
        assert_eq!(entries, [Entry::at(&format!("{GOLF}/fp.b"), Kind::Tune)]);
    }

    #[test]
    fn huge_files_are_not_music() {
        let huge = vec![1; LARGEST_FILE as usize + 1];
        let entries = serving(archive(&[("fp.a", &huge), ("fp.b", TEXT)])).list(GOLF);
        assert_eq!(
            entries.unwrap(),
            [Entry::at(&format!("{GOLF}/fp.b"), Kind::Tune)]
        );
    }
}
