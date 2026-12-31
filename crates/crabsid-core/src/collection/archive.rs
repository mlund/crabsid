// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What there is to browse, as the frontend and the user name it.

use super::{Cache, Entry, Kind, local_path, read_folder};
use retro_catalog::Source;
use std::io;
use std::path::{Path, PathBuf};

/// Where notes about the user's own folders go, below the caches.
const MUSIC_CACHE: &str = "music";

/// Somewhere to get music from: all of it a frontend has to know. The catalog does
/// the rest, with a disk and a network from here.
///
/// ```
/// use crabsid_core::{Archive, KeptBy};
/// use retro_catalog::Source;
///
/// let hvsc = Archive::new("HVSC", "https://example.com/C64Music", Source::hvsc)
///     .kept_in("hvsc", KeptBy::RootAndAddress);
/// ```
pub struct Archive {
    pub(super) name: String,
    /// What the addresses of its tunes start with, without a `/` at the end.
    pub(super) root: String,
    source: Box<dyn Fn(&str) -> Source + Send + Sync>,
    /// The folder for what comes from there.
    kept: Option<(String, KeptBy)>,
    top: Vec<String>,
    is_as_on_disk: bool,
    /// File names may say little alone.
    pub(super) shows_authors: bool,
}

/// What finds a download again. A change loses all that users have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptBy {
    /// Its full address.
    Address,
    /// Its path below the root, which so may move to another server.
    Path,
    /// Its full address, in a folder for each root, as for mirrors.
    RootAndAddress,
}

impl Archive {
    /// Shown as `name`. The addresses of all its tunes start with `root`, which `source`
    /// gets without any `/` at the end.
    ///
    /// Of several with one root, a session has only the first.
    pub fn new(
        name: &str,
        root: &str,
        source: impl Fn(&str) -> Source + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            root: root.trim_end_matches('/').into(),
            source: Box::new(source),
            kept: None,
            top: vec![],
            is_as_on_disk: false,
            shows_authors: false,
        }
    }

    /// Keeps downloads in this `folder` of [`Settings::caches`](crate::Settings::caches).
    /// Otherwise nothing is kept.
    #[must_use]
    pub fn kept_in(self, folder: &str, by: KeptBy) -> Self {
        let kept = Some((folder.into(), by));
        Self { kept, ..self }
    }

    /// Shows these `folders` at the top, and no others. They need no index, so nobody
    /// has to wait for it there.
    #[must_use]
    pub fn with_top(self, folders: &[&str]) -> Self {
        let top = folders.iter().map(ToString::to_string).collect();
        Self { top, ..self }
    }

    /// If the root is a `file://` URL, shows folders as they really are, which may be
    /// less or more than the index says. Nothing is kept, as the disk is as quick.
    #[must_use]
    pub fn as_on_disk(self) -> Self {
        Self {
            is_as_on_disk: true,
            ..self
        }
    }

    /// Shows authors beside the names of files.
    #[must_use]
    pub fn with_authors(self) -> Self {
        Self {
            shows_authors: true,
            ..self
        }
    }

    /// What the catalog makes of the root.
    pub(super) fn source(&self) -> Source {
        (self.source)(&self.root)
    }

    /// For what comes from there, below `caches`.
    pub(crate) fn cache(&self, caches: Option<&Path>) -> Cache {
        let nothing = Cache::new(None);
        if self.on_disk().is_some() {
            return nothing;
        }
        let Some((folder, by)) = &self.kept else {
            return nothing;
        };
        let cache = Cache::new(caches.map(|caches| caches.join(folder)));
        match by {
            KeptBy::Address => cache,
            KeptBy::Path => cache.below(&self.root),
            KeptBy::RootAndAddress => cache.section(&self.root),
        }
    }

    /// Where to look for folders, instead of in the index.
    fn on_disk(&self) -> Option<&Path> {
        let path = local_path(&self.root).filter(|_| self.is_as_on_disk);
        path.map(Path::new)
    }

    /// Lists a folder that is not shown as the catalog would.
    pub(super) fn list(&self, folder: &str) -> Option<io::Result<Vec<Entry>>> {
        if folder.is_empty() && !self.top.is_empty() {
            let folders = self.top.iter();
            let folders = folders.map(|name| Entry::new("", name, Kind::Folder));
            return Some(Ok(folders.collect()));
        }
        let top = self.on_disk()?;
        Some(read_folder(top, folder, |_| true))
    }
}

/// Adds the user's `folders`, each once. They are called what they are on disk, with a
/// number if that name is `taken` or used before.
pub fn add_folders(archives: &mut Vec<Archive>, folders: &[PathBuf], taken: &[&str]) {
    for folder in folders {
        let root = folder.to_string_lossy();
        let root = root.trim_end_matches('/');
        if archives.iter().any(|archive| archive.root == root) {
            continue;
        }
        let name = folder.file_name().unwrap_or(folder.as_os_str());
        let is_taken = |name: &str| {
            taken.contains(&name) || archives.iter().any(|archive| archive.name == name)
        };
        let name = unique(&name.to_string_lossy(), is_taken);
        let archive = Archive::new(&name, root, Source::files);
        // Only notes: the music is here already.
        archives.push(archive.kept_in(MUSIC_CACHE, KeptBy::Address));
    }
}

fn unique(name: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let mut candidate = name.to_string();
    let mut number = 1;
    while is_taken(&candidate) {
        number += 1;
        candidate = format!("{name} {number}");
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::{TempFolder, collection_contract_tests};
    use crate::collection::{Collection, Gap};
    use crate::engine::TuneInfo;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;
    use std::{fs, thread};

    const STIL: &str = "DOCUMENTS/STIL.txt";
    const SONGLENGTHS: &str = "DOCUMENTS/Songlengths.md5";

    /// The smallest file that counts as sound.
    const SID: &[u8] = &{
        let mut file = [0; 0x80];
        file[0] = b'P';
        file[1] = b'S';
        file[2] = b'I';
        file[3] = b'D';
        // Version 2, whose data starts at 0x7C.
        file[5] = 2;
        file[7] = 0x7C;
        file
    };

    collection_contract_tests! {
        on_disk: SID, open,
    }

    const TUNE: &str = "MUSICIANS/A/Ahlen/Smorgas.sid";
    const MD5: &str = "00112233445566778899aabbccddeeff";

    /// A local copy with one tune, whose title has a Latin-1 letter.
    fn small_hvsc(title: &[u8]) -> TempFolder {
        let folder = TempFolder::new();
        let stil = [
            b"/",
            TUNE.as_bytes(),
            b"\n  TITLE: ",
            title,
            b"\n ARTIST: Ahlen\n",
        ]
        .concat();
        folder.write(STIL, stil);
        folder.write(
            SONGLENGTHS,
            format!("[Database]\n; /{TUNE}\n{MD5}=0:10 1:02.500\n"),
        );
        folder.write(TUNE, SID);
        folder
    }

    fn open(folder: &TempFolder) -> Box<dyn Collection> {
        hvsc(&format!("file://{}/", folder.path().display()), None)
    }

    fn archive(url: &str) -> Archive {
        Archive::new("HVSC", url, Source::hvsc)
            .kept_in("hvsc", KeptBy::RootAndAddress)
            .with_top(&["MUSICIANS", "GAMES", "DEMOS"])
            .as_on_disk()
    }

    fn hvsc(url: &str, caches: Option<&Path>) -> Box<dyn Collection> {
        let archives = vec![archive(url)];
        crate::collection::open(archives, caches).0.remove(0)
    }

    fn tune() -> Entry {
        Entry::at(TUNE, Kind::Tune)
    }

    #[test]
    fn titles_and_search_come_with_the_index() {
        let folder = small_hvsc(b"Sm\xF6rg\xE5s");
        let hvsc = open(&folder);
        assert_eq!(hvsc.label(&tune()), "Smorgas.sid");
        assert_eq!(hvsc.search("ahlen"), None);
        hvsc.prepare(false).unwrap();
        assert_eq!(hvsc.label(&tune()), "Smorgas - Sm\u{f6}rg\u{e5}s by Ahlen");
        for query in ["AHLEN", "sm\u{f6}rg", "musicians/a"] {
            assert_eq!(hvsc.search(query), Some(vec![tune()].into()), "{query}");
        }
        assert_eq!(hvsc.search("Hubbard"), Some(vec![].into()));
    }

    fn length(hvsc: &dyn Collection, subsong: u16, md5: &str) -> Option<Duration> {
        hvsc.song_length(&TuneInfo {
            subsong,
            md5: Some(md5.into()),
            ..TuneInfo::default()
        })
    }

    #[test]
    fn lengths_go_by_content_and_subsong() {
        let folder = small_hvsc(b"x");
        let hvsc = open(&folder);
        hvsc.prepare(false).unwrap();
        let length = |subsong, md5| length(&*hvsc, subsong, md5);
        assert_eq!(length(1, MD5), Some(Duration::from_secs(10)));
        assert_eq!(length(2, MD5), Some(Duration::from_millis(62_500)));
        assert_eq!(length(3, MD5), None);
        assert_eq!(length(0, MD5), None);
        assert_eq!(length(1, "other"), None);
        assert_eq!(hvsc.song_length(&TuneInfo::default()), None);
    }

    // Invariant: a failed refresh keeps the index there was.
    #[test]
    fn failed_refresh_keeps_the_index() {
        let folder = small_hvsc(b"Old");
        let hvsc = open(&folder);
        hvsc.prepare(false).unwrap();
        fs::remove_dir_all(folder.path().join("DOCUMENTS")).unwrap();
        assert!(hvsc.prepare(true).is_err());
        assert_eq!(hvsc.label(&tune()), "Smorgas - Old by Ahlen");
        assert!(length(&*hvsc, 1, MD5).is_some());
    }

    // Invariant: the old index serves for as long as a refresh takes.
    #[test]
    fn index_can_be_used_during_a_slow_refresh() {
        const LONG: Duration = Duration::from_millis(300);
        let folder = TempFolder::new();
        let url = serve(&[INDEX, INDEX]);
        let kept = cached(&url, &folder);
        kept.prepare(false).unwrap();
        // The same address again, but now nobody answers.
        let server = TcpListener::bind(url.trim_start_matches("http://")).unwrap();
        thread::scope(|scope| {
            let refresh = scope.spawn(|| kept.prepare(true));
            let client = server.accept().unwrap();
            let closing = scope.spawn(move || {
                thread::sleep(LONG);
                drop(client);
                drop(server);
            });
            assert_eq!(kept.label(&Entry::at("a.sid", Kind::Tune)), "a - New");
            assert_eq!(kept.search("new").unwrap().hits.len(), 1);
            assert!(!refresh.is_finished(), "waited for the refresh");
            closing.join().unwrap();
            assert!(refresh.join().unwrap().is_err());
        });
        assert_eq!(kept.label(&Entry::at("a.sid", Kind::Tune)), "a - New");
    }

    // A local copy may lack some tunes, and have others of the user's own.
    #[test]
    fn local_folders_show_what_is_on_disk() {
        const OWN: &str = "MUSICIANS/A/Ahlen/Own.sid";
        let folder = small_hvsc(b"Title");
        fs::remove_file(folder.path().join(TUNE)).unwrap();
        folder.write(OWN, SID);
        folder.write("MUSICIANS/A/Ahlen/notes.txt", "x");
        let hvsc = open(&folder);
        hvsc.prepare(false).unwrap();
        let own = Entry::at(OWN, Kind::Tune);
        assert_eq!(hvsc.list("MUSICIANS/A/Ahlen").unwrap(), [own]);
        assert_eq!(hvsc.fetch(OWN).unwrap().bytes, SID);
    }

    // Only titles are missing without STIL, which the user should still be told.
    #[test]
    fn folders_open_without_titles() {
        const LIST: &[u8] =
            b"; /MUSICIANS/A/Ahlen/Smorgas.sid\n00112233445566778899aabbccddeeff=0:10\n";
        let folder = TempFolder::new();
        let hvsc = cached(&serve(&[LIST]), &folder);
        assert_eq!(hvsc.list("MUSICIANS/A/Ahlen").unwrap(), [tune()]);
        assert!(hvsc.list("MUSICIANS/B").is_err());
        assert!(hvsc.prepare(false).is_err());
        assert_eq!(hvsc.label(&tune()), "Smorgas.sid");
        let found = hvsc.search("smorgas").unwrap();
        assert_eq!(found.hits, [tune()]);
        // Or else it may seem as if there were no other.
        let gap = Gap {
            collection: 0,
            is_empty: false,
        };
        assert_eq!(found.gaps, [gap]);
    }

    // The user should not wait for titles that the folder does not need.
    #[test]
    fn folders_open_while_titles_load() {
        let folder = TempFolder::new();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let hvsc = cached(&url, &folder);
        thread::scope(|scope| {
            let start = scope.spawn(|| hvsc.prepare(false));
            let (mut lengths, _) = server.accept().unwrap();
            let opening = scope.spawn(|| hvsc.list("MUSICIANS/A/Ahlen"));
            let list = format!("; /{TUNE}\n{MD5}=0:10\n");
            answer(&mut lengths, list.as_bytes());
            let titles = server.accept().unwrap();
            assert_eq!(opening.join().unwrap().unwrap(), [tune()]);
            assert!(!start.is_finished());
            drop((titles, server));
            assert!(start.join().unwrap().is_err());
        });
    }

    #[test]
    fn tunes_play_without_a_list_of_them() {
        let folder = TempFolder::new();
        let hvsc = cached(&serve(&[b"No such file", b"No such file", SID]), &folder);
        assert!(hvsc.list("MUSICIANS").is_err());
        assert_eq!(hvsc.fetch(TUNE).unwrap().bytes, SID);
    }

    /// Serves as either database.
    const INDEX: &[u8] = b"/a.sid\n  TITLE: New\n; /a.sid\n00112233445566778899aabbccddeeff=0:10\n";

    /// Answers one web request with each of `bodies`, then stops listening.
    fn serve(bodies: &'static [&'static [u8]]) -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        thread::spawn(move || {
            for body in bodies {
                let (mut client, _) = server.accept().unwrap();
                answer(&mut client, body);
            }
        });
        format!("http://{address}")
    }

    fn answer(client: &mut TcpStream, body: &[u8]) {
        let _ = client.read(&mut [0; 4096]);
        let length = body.len();
        let head =
            format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n");
        client.write_all(&[head.as_bytes(), body].concat()).unwrap();
    }

    fn cached(url: &str, folder: &TempFolder) -> Box<dyn Collection> {
        hvsc(url, Some(folder.path()))
    }

    #[test]
    fn played_tunes_need_no_network_even_after_a_failed_refresh() {
        let folder = TempFolder::new();
        let url = serve(&[SID]);
        let first = cached(&url, &folder).fetch(TUNE).unwrap();
        assert_eq!(first.source, format!("{url}/{TUNE}"));
        assert_eq!(first.bytes, SID);
        assert!(cached(&url, &folder).prepare(true).is_err());
        assert_eq!(cached(&url, &folder).fetch(TUNE).unwrap().bytes, SID);
    }

    #[test]
    fn refresh_lasts_and_keeps_tunes() {
        let folder = TempFolder::new();
        let url = serve(&[SID, INDEX, INDEX]);
        cached(&url, &folder).fetch(TUNE).unwrap();
        cached(&url, &folder).prepare(true).unwrap();
        // From here on without network, as after a restart.
        let again = cached(&url, &folder);
        again.prepare(false).unwrap();
        assert_eq!(again.label(&Entry::at("a.sid", Kind::Tune)), "a - New");
        assert_eq!(again.fetch(TUNE).unwrap().bytes, SID);
    }

    // As when a folder is opened during the start; the lists are large.
    #[test]
    fn simultaneous_loads_share_one_download() {
        let folder = TempFolder::new();
        let url = serve(&[INDEX, INDEX]);
        let hvsc = cached(&url, &folder);
        thread::scope(|scope| {
            let threads = [(); 4].map(|()| scope.spawn(|| hvsc.prepare(false)));
            assert!(threads.into_iter().all(|it| it.join().unwrap().is_ok()));
        });
    }

    // A login page or an error message must not take the tune's place for good.
    #[test]
    fn other_answers_are_not_mistaken_for_a_tune() {
        let folder = TempFolder::new();
        let url = serve(&[b"<!DOCTYPE html>", b"", b"PSID cut sho", SID]);
        for _ in 0..3 {
            assert!(cached(&url, &folder).fetch(TUNE).is_err());
        }
        assert_eq!(cached(&url, &folder).fetch(TUNE).unwrap().bytes, SID);
    }

    // Invariant: a failed refresh loses neither the index nor the cache.
    #[test]
    fn refresh_refuses_an_index_without_entries() {
        const BUSY: &[u8] = b"Too many requests";
        let folder = TempFolder::new();
        let url = serve(&[SID, INDEX, INDEX, BUSY, BUSY]);
        let hvsc = cached(&url, &folder);
        hvsc.fetch(TUNE).unwrap();
        hvsc.prepare(false).unwrap();
        assert!(hvsc.prepare(true).is_err());
        assert_eq!(hvsc.label(&Entry::at("a.sid", Kind::Tune)), "a - New");
        assert_eq!(cached(&url, &folder).fetch(TUNE).unwrap().bytes, SID);
    }

    #[test]
    fn refresh_leaves_other_mirrors_alone() {
        let folder = TempFolder::new();
        let other = serve(&[SID]);
        let url = serve(&[INDEX, INDEX]);
        cached(&other, &folder).fetch(TUNE).unwrap();
        cached(&url, &folder).prepare(true).unwrap();
        assert_eq!(cached(&other, &folder).fetch(TUNE).unwrap().bytes, SID);
    }

    // Invariant: names are only for the screen, and no two are the same.
    #[test]
    fn folders_with_the_same_name_are_numbered() {
        let folders = [
            "/a/Music",
            "/b/Music/",
            "/a/Music/",
            "/c/HVSC",
            "/d/Music",
            "/",
        ];
        let mut archives = vec![];
        add_folders(&mut archives, &folders.map(PathBuf::from), &["HVSC"]);
        let names = archives.iter().map(|it| (&*it.name, &*it.root));
        let expected = [
            ("Music", "/a/Music"),
            ("Music 2", "/b/Music"),
            ("HVSC 2", "/c/HVSC"),
            ("Music 3", "/d/Music"),
            ("/", ""),
        ];
        assert_eq!(names.collect::<Vec<_>>(), expected);
    }

    /// The names of files below `folder`.
    fn files(folder: &Path) -> Vec<String> {
        let mut files = vec![];
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name().into_string().unwrap();
            match entry.path().is_dir() {
                true => files.extend(files_in(&name, &entry.path())),
                false => files.push(name),
            }
        }
        files
    }

    fn files_in(name: &str, folder: &Path) -> Vec<String> {
        let below = files(folder).into_iter();
        below.map(|file| format!("{name}/{file}")).collect()
    }

    // Invariant: a change of version loses no downloads. By the MD5 of `http://a`, of
    // `http://a/x` and of `x`.
    macro_rules! place_tests {
        ($($name:ident: $by:expr => $path:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let caches = TempFolder::new();
                    let archive = Archive::new("", "http://a/", Source::hvsc).kept_in("in", $by);
                    archive.cache(Some(caches.path())).keep("http://a/x", b"").unwrap();
                    assert_eq!(files(caches.path()), [$path]);
                }
            )*
        };
    }

    place_tests! {
        address_is_a_place: KeptBy::Address => "in/d84b21f2273fee2c45076e52451bc4a7",
        path_is_a_place: KeptBy::Path => "in/9dd4e461268c8034f5c8564e155c67a6",
        each_root_has_places:
            KeptBy::RootAndAddress => "in/82795f11d2315ac2703b14c5f8020886/d84b21f2273fee2c45076e52451bc4a7",
    }

    #[test]
    fn nothing_is_kept_without_a_place() {
        const ADDRESS: &str = "http://a/x";
        let caches = TempFolder::new();
        let homeless = Archive::new("", "http://a", Source::hvsc);
        for (archive, caches) in [
            (homeless, Some(caches.path())),
            (archive("http://a"), None),
            (archive("file:///a"), Some(caches.path())),
        ] {
            let cache = archive.cache(caches);
            cache.keep(ADDRESS, b"").unwrap();
            assert_eq!(cache.kept(ADDRESS), None);
        }
        assert!(files(caches.path()).is_empty());
    }

    // Invariant: each root is there once, or a search would find its tunes in the wrong
    // collection.
    #[test]
    fn repeated_roots_are_left_out() {
        let folder = small_hvsc(b"Title");
        let url = format!("file://{}", folder.path().display());
        let named = |name, url: &str| Archive::new(name, url, Source::hvsc);
        let archives = vec![
            named("One", &url),
            named("Again", &format!("{url}/")),
            named("Other", "file:///nowhere"),
        ];
        let (collections, finder) = crate::collection::open(archives, None);
        let names: Vec<_> = collections.iter().map(|it| it.name()).collect();
        assert_eq!(names, ["One", "Other"]);
        assert_eq!(finder.members(), 2);
        collections[0].prepare(false).unwrap();
        assert_eq!(finder.search("title", 9).hits[0].collection, 0);
    }

    #[test]
    fn archives_can_change_threads() {
        fn check<T: Send>() {}
        check::<Archive>();
    }
}
