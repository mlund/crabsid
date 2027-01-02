// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! `UnExoticA`, whose tunes are in archives, with a judge that only looks at names.

mod host;
mod lha;

use host::{Fake, MUSIC, now};
use lha::{archive, joined, latin1_archive, newer_archive};
use proptest::prelude::*;
use retro_catalog::{
    Catalog, Checksum, Entry, Found, Host, Listing, Loaded, Platform, Query, Source, SourceId,
    TuneId, Verdict,
};
use std::collections::HashMap;
use std::io;

const ROOT: &str = "ftp://example.org/pub/UnExoticA";
/// In the bundled index, but without a list of their songs.
const LORD: &str = "Game/Robotham_Paul/Starlord.lha";
const SPACE: &str = "Game/Robotham_Paul/Space_1889.lha";
const ASHES: &str = "Game/Robotham_Paul/Ashes_of_Empire.lha";
const DAWN: &str = "Game/Robotham_Paul/Dawn_Patrol.lha";
const LORD_NAME: &str = "Starlord";
const APART: &str = ":unsure";

const TEXT: &[u8] = b"some music";

/// `fp.x` is music, and `x.fp` perhaps.
fn judge(name: &str, bytes: &[u8]) -> Verdict {
    match (name.starts_with("fp."), name.ends_with(".fp")) {
        _ if bytes.is_empty() => Verdict::No,
        (true, _) => Verdict::Music,
        (_, true) => Verdict::Perhaps,
        _ => Verdict::No,
    }
}

struct Unexotica<H> {
    catalog: Catalog<H>,
    source: SourceId,
}

impl<H: Host> Unexotica<H> {
    /// As after a start. Without preparation, as it needs none.
    fn new(host: H) -> Self {
        let mut catalog = Catalog::new(host);
        let source = catalog.add(Source::unexotica(ROOT, judge));
        Self { catalog, source }
    }

    fn open(&self, folder: &str) -> io::Result<Vec<Entry>> {
        now(self.catalog.open(&self.source, folder))
    }

    fn browse(&self, folder: &str) -> Vec<Entry> {
        self.catalog.browse(&self.source, folder).unwrap()
    }

    fn load(&self, path: &str) -> io::Result<Loaded> {
        let id = self.catalog.at(&self.source, path);
        now(self.catalog.load(&id.ok_or(io::ErrorKind::NotFound)?))
    }

    fn search(&self, query: &Query) -> Found {
        self.catalog.search(query, usize::MAX).unwrap()
    }
}

/// A server where `LORD` has these bytes.
fn serving(golf: impl AsRef<[u8]>) -> Fake {
    Fake::default().with(&address(LORD), golf)
}

fn address(path: &str) -> String {
    format!("{ROOT}/{path}")
}

fn lord(path: &str) -> String {
    format!("{LORD}/{path}")
}

/// An archive of files with these names.
fn named(names: &[&str]) -> Vec<u8> {
    let files: Vec<_> = names.iter().map(|name| (*name, TEXT)).collect();
    archive(&files)
}

fn path(entry: &Entry) -> &str {
    match entry {
        Entry::Folder { path, .. } | Entry::Tune { path, .. } => path,
    }
}

fn folder(path: &str, name: &str) -> Entry {
    let (path, name) = (path.into(), name.into());
    Entry::Folder { path, name }
}

/// What is in `folder` of an archive with these files. Folders end with a `/`.
fn listed(names: &[&str], folder: &str) -> io::Result<Vec<String>> {
    let host = serving(named(names));
    let entries = Unexotica::new(&host).open(format!("{LORD}/{folder}").trim_end_matches('/'))?;
    let inside = |entry: &Entry| {
        let end = match entry {
            Entry::Folder { .. } => "/",
            Entry::Tune { .. } => "",
        };
        let path = path(entry).strip_prefix(LORD).unwrap();
        format!("{}{end}", &path[1..])
    };
    Ok(entries.iter().map(inside).collect())
}

macro_rules! listing_tests {
    ($($name:ident: $files:expr, $folder:expr => $expected:expr,)*) => {
        $(
            #[test]
            fn $name() {
                assert_eq!(listed(&$files, $folder).unwrap(), $expected);
            }
        )*
    };
}

listing_tests! {
    folders_first: ["fp.a", "More/fp.b"], "" => ["More/", "fp.a"],
    folders_can_be_opened: ["fp.a", "More/fp.b"], "More" => ["More/fp.b"],
    // Nearly every archive has one, named after itself.
    lone_folders_are_skipped: ["Golf/In/fp.a"], "" => ["Golf/In/fp.a"],
    only_music_is_shown: ["fp.a", "smpl.a", "Texts/readme"], "" => ["fp.a"],
    lone_folders_end_where_tunes_part: ["A/B/C1/fp.a", "A/B/C2/fp.a"], "" => ["A/B/C1/", "A/B/C2/"],
    lone_folders_end_at_a_tune: ["A/B/fp.a", "A/B/C/fp.a"], "" => ["A/B/C/", "A/B/fp.a"],
    lone_folders_below_others_are_skipped: ["A/B/fp.a", "fp.b"], "A" => ["A/B/fp.a"],
    volumes_are_folders: ["fp.a", "DH0:fp.a"], "DH0" => ["DH0/fp.a"],
    no_nameless_folders: ["/fp.a", "Golf//fp.b"], "" => ["Golf/", "fp.a"],
    archives_inside_are_nothing_special: ["fp.a", "x.lha/fp.b"], "x.lha" => ["x.lha/fp.b"],
    whatever_the_case: ["fp.b", "fp.C", "fp.a"], "" => ["fp.a", "fp.b", "fp.C"],
}

// Invariant: files that are only perhaps music are apart, not hidden.
listing_tests! {
    perhaps_is_apart: ["a.fp", "fp.a", "readme"], "" => ["fp.a", ":unsure/"],
    perhaps_alone_is_apart: ["Golf/a.fp"], "" => [":unsure/"],
    perhaps_is_only_at_the_top: ["A/a.fp", "A/fp.a", "fp.b"], "A" => ["A/fp.a"],
    perhaps_is_from_all_folders: ["A/b.fp", "a.fp", "fp.a", "readme"], APART => ["A/b.fp", "a.fp"],
}

#[test]
fn names_are_for_people() {
    let host = serving(named(&["fp.a_b", "D_E/fp.a", "a.fp"]));
    let unexotica = Unexotica::new(&host);
    let tops = [folder("Demo", "Demo"), folder("Game", "Game")];
    assert_eq!(unexotica.browse(""), tops);
    let composer = folder("Game/Robotham_Paul", "Robotham Paul");
    assert!(unexotica.browse("Game").contains(&composer));
    let archives = [
        folder(ASHES, "Ashes of Empire"),
        folder(DAWN, "Dawn Patrol"),
        folder("Game/Robotham_Paul/MegaTraveller_2.lha", "MegaTraveller 2"),
        folder(SPACE, "Space 1889"),
        folder(LORD, LORD_NAME),
    ];
    assert_eq!(unexotica.browse("Game/Robotham_Paul"), archives);

    let inside = unexotica.open(LORD).unwrap();
    // Whoever packed these chose their names.
    assert_eq!(inside[0], folder(&lord("D_E"), "D_E"));
    assert_eq!(inside[2], folder(&lord(APART), "Perhaps music"));
    let Entry::Tune { name, tune, .. } = &inside[1] else {
        panic!("{inside:?}");
    };
    assert_eq!((&**name, &*tune.title), ("fp.a_b", "a b"));
    assert_eq!(tune.author.as_deref(), Some("Robotham Paul"));
    assert_eq!(
        (tune.format, tune.platform),
        (Some("Future Player"), Platform::Amiga)
    );
}

#[test]
fn archive_without_music_says_so() {
    let why = listed(&["readme"], "").unwrap_err();
    assert_eq!(why.to_string(), "nothing here can be played");
}

// Invariant: paths with `..` lead nowhere.
#[test]
fn missing_things_are_not_found() {
    let host = serving(named(&["fp.a"]));
    let unexotica = Unexotica::new(&host);
    let is_missing = |why: io::Error| why.kind() == io::ErrorKind::NotFound;
    let inside = [lord("None"), lord(".."), lord(APART), lord("")];
    for folder in ["Game/Nobody", "Games", "Game/../x.lha", r"Game\..\..\x.lha"]
        .into_iter()
        .chain(inside.iter().map(String::as_str))
    {
        assert!(is_missing(unexotica.open(folder).unwrap_err()), "{folder}");
    }
    let inside = [lord("fp.b"), lord("../fp.a"), lord("")];
    for path in ["Game", LORD, "../x.lha/fp.a", r"Game\..\..\x.lha/fp.a"]
        .into_iter()
        .chain(inside.iter().map(String::as_str))
    {
        assert!(is_missing(unexotica.load(path).unwrap_err()), "{path}");
    }
}

#[test]
fn folders_can_be_opened_like_those_of_other_sources() {
    let host = serving(named(&[]));
    let unexotica = Unexotica::new(&host);
    for folder in ["", "Game", "Game/Robotham_Paul"] {
        assert_eq!(unexotica.open(folder).unwrap(), unexotica.browse(folder));
    }
}

/// Panics if anyone wants to download something.
struct Cautious;

impl Host for Cautious {
    async fn download(&self, address: &str) -> io::Result<Vec<u8>> {
        panic!("{address}")
    }
    async fn kept(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
    async fn keep(&self, _: &str, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    async fn list(&self, _: &str) -> io::Result<Listing> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

// Invariant: nothing is downloaded before an archive is opened.
#[test]
fn looking_around_needs_no_network() {
    let unexotica = Unexotica::new(Cautious);
    for refresh in [false, true] {
        now(unexotica.catalog.prepare(&unexotica.source, refresh)).unwrap();
    }
    for folder in ["", "Game", "Game/Robotham_Paul"] {
        assert!(!unexotica.browse(folder).is_empty());
    }
    // Only opening tells what is in there.
    assert!(unexotica.browse(LORD).is_empty());
    assert_eq!(unexotica.search(&Query::new("starlord")).total, 1);
}

fn found(query: &Query) -> Vec<String> {
    let found = Unexotica::new(Cautious).search(query);
    assert_eq!((found.tunes, found.incomplete), (vec![], vec![]));
    assert_eq!(found.total, found.folders.len());
    found.folders.into_iter().map(|it| it.path).collect()
}

macro_rules! search_tests {
    ($($name:ident: $query:expr => $expected:expr,)*) => {
        $(
            #[test]
            fn $name() {
                assert_eq!(found(&$query), $expected);
            }
        )*
    };
}

fn of_format(format: &str) -> Query {
    let mut query = Query::new("starlord");
    query.format = Some(format.into());
    query
}

fn for_platform(platform: Platform) -> Query {
    let mut query = Query::new("starlord");
    query.platform = Some(platform);
    query
}

search_tests! {
    by_title: Query::new("StarLord") => [LORD],
    by_file_name: Query::new("starlord.lha") => [LORD],
    by_composer: Query::new("CALLET NEPTUNE") => [
        "Game/Callet_Charles/Operation_Neptune.lha",
        "Game/Callet_Charles/Project_Neptune.lha",
    ],
    by_path: Query::new("robotham_paul/spa") => [SPACE],
    by_words_in_any_order: Query::new("lord paul") => [LORD],
    without_matches: Query::new("no such game") => [""; 0],
    // Tracks from CDs, which no player for an Amiga plays.
    without_cd_audio: Query::new("_cdda") => [""; 0],
    by_platform: for_platform(Platform::Amiga) => [LORD],
    without_other_platforms: for_platform(Platform::C64) => [""; 0],
    // Nobody knows the formats of what is in an archive.
    without_formats: of_format("Protracker") => [""; 0],
    without_an_empty_format: of_format("") => [""; 0],
}

#[test]
fn found_archives_open() {
    let host = serving(named(&["fp.a"]));
    let unexotica = Unexotica::new(&host);
    let found = unexotica.search(&Query::new("starlord")).folders.remove(0);
    assert_eq!(found.name, LORD_NAME);
    assert_eq!(found.author.as_deref(), Some("Robotham Paul"));
    let folder_at = |path: &str| unexotica.catalog.folder(&unexotica.source, path);
    assert_eq!(folder_at(LORD).as_ref(), Some(&found));
    assert_eq!(folder_at("Game/Nobody"), None);
    let entries = now(unexotica.catalog.open(&found.source, &found.path)).unwrap();
    assert_eq!(path(&entries[0]), lord("fp.a"));
}

// Invariant: a search never returns a `TuneId` that is an archive, and nothing else does.
#[test]
fn archives_are_no_tunes() {
    let unexotica = Unexotica::new(Cautious);
    let everything = unexotica.search(&Query::default());
    assert!(everything.tunes.len() > 8000);
    assert_eq!(everything.folders.len(), 53);
    for folder in everything.folders {
        let address = address(&folder.path);
        assert_eq!(unexotica.catalog.at(&unexotica.source, &folder.path), None);
        assert_eq!(unexotica.catalog.find(&address), None);
        // Such as one that a program has saved.
        let id = format!("at:{}:{address}", ROOT.len());
        assert_eq!(unexotica.catalog.tune(&id.parse().unwrap()), None);
    }
}

#[test]
fn limits_count_archives() {
    let found = Unexotica::new(Cautious).catalog;
    let found = found.search(&Query::new("cd32"), 3).unwrap();
    assert_eq!(found.folders.len(), 3);
    assert!(found.total > 3);
}

#[test]
fn one_search_finds_archives_and_tunes() {
    let host = serving(named(&["fp.a"]));
    host.write(
        &format!("{MUSIC}/golf.sid"),
        host::sid::named(b"Starlord", b"Me", b"1987"),
    );
    let Unexotica { mut catalog, .. } = Unexotica::new(&host);
    let files = catalog.add(Source::files(MUSIC));
    now(catalog.prepare(&files, false)).unwrap();
    let found = catalog.search(&Query::new("starlord"), 10).unwrap();
    assert_eq!(found.tunes.len(), 1);
    assert_eq!(found.total, 1 + found.folders.len());
}

/// Asserts that all in the archive that is music loads, by what its address finds.
fn assert_all_load(host: &Fake, folder: &str) {
    let unexotica = Unexotica::new(host);
    for entry in unexotica.open(folder).unwrap() {
        let Entry::Tune { path, tune, .. } = entry else {
            assert_all_load(host, path(&entry));
            continue;
        };
        let origin = &tune.locations[0].origin;
        assert_eq!(unexotica.catalog.find(origin).as_ref(), Some(&tune.id));
        let place = unexotica.catalog.locate(origin).unwrap();
        assert_eq!((&place.path, &place.origin), (&path, origin));
        let loaded = now(unexotica.catalog.load(&tune.id)).unwrap();
        assert_eq!(&loaded.origin, origin);
        assert!(!origin.contains(char::is_control));
        assert!(!loaded.bytes.is_empty());
        let id: TuneId = tune.id.to_string().parse().unwrap();
        assert_eq!(id, tune.id);
    }
}

macro_rules! address_tests {
    ($($name:ident: $file:expr,)*) => {
        $(
            #[test]
            fn $name() {
                assert_all_load(&serving(named(&[$file])), LORD);
            }
        )*
    };
}

// Invariant: every tune that is shown loads, and its address leads back to it.
address_tests! {
    plain: "fp.a",
    in_folders: "A/B/fp.a",
    only_perhaps: "A/a.fp",
    percent: "fp.100%25",
    question_mark: "fp.what?",
    hash: "fp.#1",
    at_sign: "fp.a@3",
    backslash: "a\\fp.b",
    space_at_the_end: "fp.a ",
    tab_at_the_end: "fp.a\t",
    line_break: "fp.a\nb",
}

/// Names of music, some in folders, with letters such as accents, spaces and signs.
fn odd_names() -> impl Strategy<Value = String> {
    let folder = prop::option::of(r"(DH0:)?[^\pC/:\\]{0,3}[/:]");
    let file = r"fp\.[^\pC/:\\]{0,4}|[^\pC/:\\]{0,4}\.fp";
    (folder, file).prop_map(|(folder, file)| folder.unwrap_or_default() + &file)
}

proptest! {
    #[test]
    fn oddly_named_tunes_load(names in prop::collection::vec(odd_names(), 1..5)) {
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        assert_all_load(&serving(named(&names)), LORD);
    }
}

#[test]
fn address_is_that_on_the_server() {
    let host = serving(named(&["Golf/fp.a b#1"]));
    let tune = Unexotica::new(&host).load(&lord("Golf/fp.a b#1")).unwrap();
    assert_eq!(tune.origin, address(&lord("Golf/fp.a b%231")));
    assert_eq!((&*tune.name, &*tune.bytes), ("fp.a b#1", TEXT));
}

#[test]
fn other_addresses_are_not_from_here() {
    let unexotica = Unexotica::new(Cautious);
    let above = address("../x.lha/fp.a");
    let escaped = address("%2E%2E/x.lha/fp.a");
    for address in [
        "/music/fp.a",
        ROOT,
        "ftp://x.org/x.lha/fp.a",
        &above,
        &escaped,
    ] {
        assert_eq!(unexotica.catalog.find(address), None, "{address}");
    }
}

#[test]
fn archives_newer_than_the_index_play() {
    const NEW: &str = "Game/Me/New Game!.LHA";
    // As requests have to be.
    let host = Fake::default().with(&address("Game/Me/New%20Game%21.LHA"), named(&["fp.a"]));
    assert_all_load(&host, NEW);
}

/// The companions of a tune, by name.
fn companions(tune: Loaded) -> HashMap<String, Vec<u8>> {
    let companions = tune.companions.into_iter();
    companions.map(|it| (it.name, it.bytes)).collect()
}

// Invariant: no archive holds us up. Going through folders one by one takes far too long.
#[test]
fn endless_folders_open() {
    const DEPTH: usize = 30_000;
    let folders = b"a\xFF".repeat(DEPTH);
    let host = serving(newer_archive(&folders, b"fp.a", TEXT));
    let entries = Unexotica::new(&host).open(LORD).unwrap();
    assert!(path(&entries[0]).ends_with("/a/a/fp.a"));
}

// Invariant: a tune comes with every file below its folder, under the same names.
#[test]
fn tunes_come_with_all_below_their_folder() {
    let host = serving(joined(&[
        &archive(&[
            ("A/fp.a", TEXT),
            ("A/smpl.a", b"samples"),
            ("A/Instruments/x/bass", b"bass"),
            ("A/readme", b""),
            ("AB/smpl.a", b"of others"),
            ("smpl.a", b"above"),
        ]),
        &latin1_archive(b"A/Instruments/fl\xFBte", b"accented"),
        &archive(&[("A/Instruments/fl%fbte", b"literal")]),
    ]));
    let tune = Unexotica::new(&host).load(&lord("A/fp.a")).unwrap();
    let expected: [(&str, &[u8]); 5] = [
        ("smpl.a", b"samples"),
        ("Instruments/x/bass", b"bass"),
        ("readme", b""),
        ("Instruments/fl\u{fb}te", b"accented"),
        ("Instruments/fl%fbte", b"literal"),
    ];
    let expected = expected.map(|(name, bytes)| (name.to_string(), bytes.to_vec()));
    assert_eq!(companions(tune), HashMap::from(expected));
}

// Invariant: of files with the same name, only the first can be told by its path.
#[test]
fn first_of_two_files_counts() {
    let host = serving(archive(&[
        ("DH0:/fp.a", b"first"),
        ("DH0:fp.a", b"second"),
        ("fp.b", b""),
        ("fp.b", TEXT),
    ]));
    let unexotica = Unexotica::new(&host);
    let entries = unexotica.open(LORD).unwrap();
    assert_eq!(entries.len(), 1);
    let tune = unexotica.load(path(&entries[0])).unwrap();
    assert_eq!(tune.bytes, b"first");
    assert!(tune.companions.is_empty());
}

#[test]
fn newer_archives_open() {
    let host = serving(newer_archive(b"Golf\xFFIn\xFF", b"fp.\xFB", TEXT));
    let entries = Unexotica::new(&host).open(LORD).unwrap();
    assert_eq!(path(&entries[0]), lord("Golf/In/fp.\u{fb}"));
    assert_all_load(&host, LORD);
}

// Invariant: an archive is downloaded once, also across restarts and refreshes.
#[test]
fn opened_archives_stay() {
    let bytes = named(&["fp.a", "fp.b"]);
    let host = serving(&bytes);
    assert_eq!(Unexotica::new(&host).open(LORD).unwrap().len(), 2);
    assert_eq!(host.downloads(), 1);

    let later = Unexotica::new(&host);
    now(later.catalog.prepare(&later.source, true)).unwrap();
    assert_eq!(later.open(LORD).unwrap().len(), 2);
    assert_eq!(later.load(&lord("fp.b")).unwrap().bytes, TEXT);
    assert_eq!(host.downloads(), 0);
    // As it came, and by the name that earlier versions of a program may know.
    assert_eq!(host.all_kept(), [address(LORD)]);
    assert_eq!(now((&host).kept(&address(LORD))), Some(bytes));
}

/// What a server or a disk may have instead of `sound`.
fn damaged(sound: &[u8]) -> [Vec<u8>; 4] {
    let mut flipped = sound.to_vec();
    // The last byte only ends the archive.
    flipped[sound.len() - 2] ^= 1;
    let cut = sound[..sound.len() / 2].to_vec();
    [b"<html>Busy</html>".to_vec(), vec![], cut, flipped]
}

// Invariant: only a sound archive is kept, and a damaged one is downloaded again.
#[test]
fn damaged_downloads_are_not_kept() {
    let sound = named(&["fp.a"]);
    for bad in damaged(&sound) {
        let host = serving(bad);
        let unexotica = Unexotica::new(&host);
        assert!(unexotica.open(LORD).is_err());
        assert!(unexotica.load(&lord("fp.a")).is_err());
        assert!(host.all_kept().is_empty());
        host.serve(&address(LORD), &sound);
        assert_eq!(unexotica.open(LORD).unwrap().len(), 1);
    }
}

// Each file in it is sound, but some may be missing.
#[test]
fn downloads_cut_between_files_are_not_kept() {
    let sound = named(&["fp.a", "fp.b"]);
    let first = named(&["fp.a"]);
    let host = serving(&first[..first.len() - 1]);
    let unexotica = Unexotica::new(&host);
    assert_eq!(unexotica.open(LORD).unwrap().len(), 1);
    assert!(host.all_kept().is_empty());
    host.serve(&address(LORD), &sound);
    assert_eq!(unexotica.open(LORD).unwrap().len(), 2);
    assert_eq!(host.all_kept(), [address(LORD)]);
}

#[test]
fn archives_damaged_on_disk_are_downloaded_again() {
    let sound = named(&["fp.a"]);
    for bad in damaged(&sound) {
        let host = serving(&sound);
        let unexotica = Unexotica::new(&host);
        unexotica.open(LORD).unwrap();
        host.damage(|bytes| bytes.clone_from(&bad));
        assert_eq!(unexotica.open(LORD).unwrap().len(), 1);
        // The new download took its place.
        host.go_offline();
        assert_eq!(unexotica.open(LORD).unwrap().len(), 1);
    }
}

// Not every program writes an end, but the index has the size.
#[test]
fn archives_without_an_end_are_kept_if_they_are_as_long_as_they_should_be() {
    const SIZE: usize = 98321;
    let without_end = |length| {
        let mut bytes = archive(&[("fp.a", &vec![1; length])]);
        bytes.pop();
        bytes
    };
    let length = SIZE - without_end(0).len();
    for (length, is_kept) in [(length, true), (length - 1, false), (length + 1, false)] {
        let host = serving(without_end(length));
        assert_eq!(Unexotica::new(&host).open(LORD).unwrap().len(), 1);
        assert_eq!(host.all_kept().len(), usize::from(is_kept));
        host.go_offline();
        assert_eq!(Unexotica::new(&host).open(LORD).is_ok(), is_kept);
    }
}

// Earlier programs kept these, and each file in one is sound.
#[test]
fn archives_cut_between_files_on_disk_are_downloaded_again() {
    let host = serving_after_a_cut();
    let unexotica = Unexotica::new(&host);
    assert_eq!(unexotica.open(LORD).unwrap().len(), 2);
    // The new download took its place.
    host.go_offline();
    assert_eq!(unexotica.open(LORD).unwrap().len(), 2);
}

#[test]
fn archives_cut_between_files_on_disk_do_without_a_better_one() {
    let host = serving_after_a_cut();
    host.serve(&address(LORD), b"<html>Busy</html>");
    let unexotica = Unexotica::new(&host);
    assert_eq!(unexotica.open(LORD).unwrap().len(), 1);
    host.go_offline();
    assert_eq!(unexotica.open(LORD).unwrap().len(), 1);
}

/// A server with two files in `LORD`, of which only the first is on disk.
fn serving_after_a_cut() -> Fake {
    let host = serving(named(&["fp.a", "fp.b"]));
    Unexotica::new(&host).open(LORD).unwrap();
    let first = named(&["fp.a"]);
    host.damage(|bytes| *bytes = first[..first.len() - 1].to_vec());
    host
}

// The limit on what is unpacked is far above what there is.
#[test]
fn large_archives_open() {
    let host = serving(archive(&[("fp.a", &vec![1; 2 * 1024 * 1024])]));
    assert_eq!(Unexotica::new(&host).open(LORD).unwrap().len(), 1);
}

#[test]
fn full_disks_are_no_problem() {
    let host = serving(named(&["fp.a"]));
    host.has_full_disk.set(true);
    assert_all_load(&host, LORD);
}

// A program tells by this that there is no use in trying others.
#[test]
fn silence_is_passed_on() {
    let host = serving(named(&["fp.a"]));
    host.is_silent.set(true);
    let why = Unexotica::new(&host).open(LORD).unwrap_err();
    assert_eq!(why.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn copies_on_disk_have_names_as_they_are() {
    let host = Fake::default();
    host.write("/mirror/Game/Me/New Game.lha", named(&["fp.a"]));
    let mut catalog = Catalog::new(&host);
    let source = catalog.add(Source::unexotica("/mirror", judge));
    let entries = now(catalog.open(&source, "Game/Me/New Game.lha"));
    assert_eq!(entries.unwrap().len(), 1);
}

#[test]
fn opening_prepares_other_sources() {
    let host = Fake::default();
    host.write(
        &format!("{MUSIC}/a.sid"),
        host::sid::named(b"A", b"Me", b""),
    );
    let mut catalog = Catalog::new(&host);
    let files = catalog.add(Source::files(MUSIC));
    assert_eq!(catalog.browse(&files, ""), None);
    assert_eq!(now(catalog.open(&files, "")).unwrap().len(), 1);
    let why = now(catalog.open(&files, "None")).unwrap_err();
    assert_eq!(why.kind(), io::ErrorKind::NotFound);
    host.delete(MUSIC);
    let mut catalog = Catalog::new(&host);
    let hvsc = catalog.add(Source::hvsc("https://example.org"));
    let why = now(catalog.open(&hvsc, "")).unwrap_err();
    assert_eq!(why.to_string(), "offline");
}

/// Title, album and checksum of what a search finds.
fn songs(query: &str) -> Vec<(String, String, Option<Checksum>)> {
    let found = Unexotica::new(Cautious).search(&Query::new(query));
    let tunes = found.tunes.into_iter();
    let songs = tunes.map(|it| (it.title, it.album.unwrap(), it.checksum));
    songs.collect()
}

#[test]
fn listed_songs_need_no_opening() {
    let known = |title: &str, checksum: &str| {
        let checksum = checksum.parse().unwrap();
        (title.into(), "Hate 2".into(), Some(checksum))
    };
    let expected = [
        known("Hate 2", "28d017fff75b387ecdbc21ebd7a25462"),
        known("hate 2-intro", "7fa1c3b238fd07fea0a4f47065c803f2"),
        known("Hate 2", "3ef131e606810021bd16785b9b25f74e"),
        known("hate 2-intro", "f7ca89c6ec291c53dfc8f537b78c72a9"),
    ];
    assert_eq!(songs("aho_mika/hate_2"), expected);
}

// Invariant: an album has all its songs, also those of another, and each loads from its
// own archive, with what it needs there.
#[test]
fn albums_share_songs() {
    let shared = songs("time_runners tens");
    let tens: Checksum = "127dad664b24bdc67bbb0873aa1fdbac".parse().unwrap();
    let shared = shared
        .iter()
        .filter(|(.., checksum)| *checksum == Some(tens));
    let albums: Vec<_> = shared.map(|(_, album, _)| album.as_str()).collect();
    assert_eq!(
        albums,
        ["Time Runners 26", "Time Runners 27", "Time Runners 28"]
    );
    let found = Unexotica::new(Cautious).search(&Query::new("time_runners tens"));
    for tune in found.tunes {
        assert_eq!(tune.locations.len(), 1);
        let archive = tune.album.unwrap().replace(' ', "_");
        assert!(tune.locations[0].path.contains(&archive));
        assert!(tune.id.to_string().contains(&archive));
    }
}
