// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The High Voltage SID Collection, online or as a local copy. The catalog knows
//! all about it; here it gets a disk and a network.

use crate::collection::{Cache, Collection, Entry, Kind, local_path, read, read_folder};
use crate::engine::{Module, TuneInfo};
use retro_catalog::{Catalog, Host, Listing, Query, Source, SourceId, TuneId};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Mutex, PoisonError, TryLockError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use std::{fs, io, thread};

/// Default HVSC mirror.
pub const DEFAULT_URL: &str = "https://hvsc.brona.dk/HVSC/C64Music";

/// What users know the collection by.
const NAME: &str = "HVSC";
/// The folders with music; the rest of HVSC is documents and tools.
const TOP_FOLDERS: [&str; 3] = ["MUSICIANS", "GAMES", "DEMOS"];
const EXTENSION: &str = ".sid";
/// How often to look whether the list of tunes has come.
const GLANCE: Duration = Duration::from_millis(20);

pub struct Hvsc {
    catalog: Catalog<Native>,
    /// HVSC in the catalog.
    source: SourceId,
    /// Without a `/` at the end.
    base_url: String,
    /// Where a local copy is.
    on_disk: Option<PathBuf>,
    /// Held while loading, so that nobody downloads the same lists as well.
    loading: Mutex<()>,
}

/// The network, and what is kept of it on disk. Never waits without blocking.
struct Native(Cache);

impl Host for Native {
    async fn download(&self, address: &str) -> io::Result<Vec<u8>> {
        read(address)
    }

    async fn kept(&self, address: &str) -> Option<Vec<u8>> {
        self.0.kept(address)
    }

    async fn keep(&self, address: &str, bytes: &[u8]) -> io::Result<()> {
        self.0.keep(address, bytes)
    }

    async fn list(&self, _: &str) -> io::Result<Listing> {
        // Only for folders of the user's own, which are not in the catalog yet.
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// The result of a `future` that never waits, as with a [`Native`] host.
fn now<T>(future: impl Future<Output = io::Result<T>>) -> io::Result<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => Err(io::ErrorKind::WouldBlock.into()),
    }
}

impl Hvsc {
    /// HVSC at an `http(s)://` or `file://` URL.
    pub fn new(base_url: &str, cache: Cache) -> Self {
        let base_url = base_url.trim_end_matches('/');
        let on_disk = local_path(base_url).map(PathBuf::from);
        let cache = match on_disk {
            // A local copy is as quick to read as the cache would be.
            Some(_) => Cache::new(None),
            None => cache.section(base_url),
        };
        let mut catalog = Catalog::new(Native(cache));
        Self {
            source: catalog.add(Source::hvsc(base_url)),
            catalog,
            base_url: base_url.to_string(),
            on_disk,
            loading: Mutex::default(),
        }
    }

    /// What is in `folder` once there is a list of tunes, as a user may open one
    /// before anyone has prepared us.
    fn browse(&self, folder: &str) -> io::Result<Vec<retro_catalog::Entry>> {
        loop {
            // Without waiting for the turn, as whoever has it loads titles last.
            if let Some(entries) = self.catalog.browse(&self.source, folder) {
                return Ok(entries);
            }
            let _turn = match self.loading.try_lock() {
                Ok(turn) => turn,
                Err(TryLockError::Poisoned(turn)) => turn.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    thread::sleep(GLANCE);
                    continue;
                }
            };
            let result = now(self.catalog.prepare(&self.source, false));
            let entries = self.catalog.browse(&self.source, folder);
            return entries.ok_or_else(|| result.err().unwrap_or(io::ErrorKind::NotFound.into()));
        }
    }

    /// What a local copy really has, which may be less or more than its list says.
    fn list_on_disk(&self, top: &Path, folder: &str) -> io::Result<Vec<Entry>> {
        let mut entries = read_folder(top, folder, |_| true)?;
        // Only what the catalog could load.
        entries.retain(|entry| entry.kind == Kind::Folder || self.id(&entry.path).is_some());
        Ok(entries)
    }

    /// The catalog's ID of the tune at `path`.
    fn id(&self, path: &str) -> Option<TuneId> {
        self.catalog.find(&format!("{}/{path}", self.base_url))
    }
}

impl Collection for Hvsc {
    fn name(&self) -> &'static str {
        NAME
    }

    fn list(&self, folder: &str) -> io::Result<Vec<Entry>> {
        if folder.is_empty() {
            let folders = TOP_FOLDERS.map(|name| Entry::new("", name, Kind::Folder));
            return Ok(folders.into());
        }
        if let Some(top) = &self.on_disk {
            return self.list_on_disk(top, folder);
        }
        let entries = self.browse(folder)?;
        if entries.is_empty() {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(entries.into_iter().map(entry).collect())
    }

    fn fetch(&self, path: &str) -> io::Result<Module> {
        let id = self.id(path).ok_or(io::ErrorKind::NotFound)?;
        let tune = now(self.catalog.load(&id))?;
        Ok(Module::new(tune.origin, tune.bytes))
    }

    fn locate(&self, source: &str) -> Option<String> {
        self.catalog.find(source)?;
        let path = source.strip_prefix(&self.base_url)?;
        Some(path.trim_start_matches('/').to_string())
    }

    fn prepare(&self, refresh: bool) -> io::Result<()> {
        let _turn = self.loading.lock().unwrap_or_else(PoisonError::into_inner);
        now(self.catalog.prepare(&self.source, refresh))
    }

    fn search(&self, query: &str) -> Option<Vec<Entry>> {
        let found = self.catalog.search(&Query::new(query), usize::MAX)?;
        // Or else a tune may seem not to exist.
        found.incomplete.is_empty().then(|| {
            let locations = found.tunes.iter().flat_map(|tune| &tune.locations);
            locations
                .map(|it| Entry::at(&it.path, Kind::Tune))
                .collect()
        })
    }

    fn label(&self, entry: &Entry) -> String {
        if entry.kind == Kind::Folder {
            return entry.name.clone();
        }
        let tune = self.id(&entry.path).and_then(|id| self.catalog.tune(&id));
        match tune.and_then(|tune| tune.about) {
            Some(about) => format!("{} - {about}", entry.name.trim_end_matches(EXTENSION)),
            None => entry.name.clone(),
        }
    }

    fn song_length(&self, tune: &TuneInfo) -> Option<Duration> {
        let checksum = tune.md5.as_ref()?.parse().ok()?;
        let lengths = self.catalog.lengths(&checksum)?;
        // Subsongs are 1-indexed, the list is 0-indexed
        lengths
            .get(usize::from(tune.subsong.checked_sub(1)?))
            .copied()
    }
}

fn entry(entry: retro_catalog::Entry) -> Entry {
    match entry {
        retro_catalog::Entry::Folder { path, .. } => Entry::at(&path, Kind::Folder),
        retro_catalog::Entry::Tune { path, .. } => Entry::at(&path, Kind::Tune),
    }
}

/// Earlier versions kept the databases straight in crabsid's cache folder, with
/// accented letters garbled.
pub fn remove_outdated_cache(folder: &Path) {
    for name in ["STIL.txt", "Songlengths.md5"] {
        let _ = fs::remove_file(folder.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::{TempFolder, collection_contract_tests};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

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

    fn open(folder: &TempFolder) -> Hvsc {
        Hvsc::new(
            &format!("file://{}/", folder.path().display()),
            Cache::new(None),
        )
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
            assert_eq!(hvsc.search(query), Some(vec![tune()]), "{query}");
        }
        assert_eq!(hvsc.search("Hubbard"), Some(vec![]));
    }

    fn length(hvsc: &Hvsc, subsong: u16, md5: &str) -> Option<Duration> {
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
        let length = |subsong, md5| length(&hvsc, subsong, md5);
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
        assert!(length(&hvsc, 1, MD5).is_some());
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
            assert_eq!(kept.search("new").unwrap().len(), 1);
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
        // Finding nothing would look as if there were no such tune.
        assert_eq!(hvsc.search("smorgas"), None);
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

    fn cached(url: &str, folder: &TempFolder) -> Hvsc {
        Hvsc::new(url, Cache::new(Some(folder.path().to_path_buf())))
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

    #[test]
    fn only_the_outdated_cache_is_removed() {
        let folder = TempFolder::new();
        for name in ["STIL.txt", "Songlengths.md5", "hvsc/keep"] {
            folder.write(name, "x");
        }
        remove_outdated_cache(folder.path());
        let left: Vec<_> = fs::read_dir(folder.path()).unwrap().flatten().collect();
        assert_eq!(left.len(), 1);
        assert!(folder.path().join("hvsc/keep").exists());
    }
}
