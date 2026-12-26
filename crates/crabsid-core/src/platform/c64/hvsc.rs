// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The High Voltage SID Collection, online or as a local copy. The catalog knows
//! what is in it.

use crate::collection::{Archive, Cache, Entry, Kind, local_path, read_folder};
use retro_catalog::Source;
use std::path::{Path, PathBuf};
use std::{fs, io};

/// Default HVSC mirror.
pub const DEFAULT_URL: &str = "https://hvsc.brona.dk/HVSC/C64Music";

/// What users know the collection by.
const NAME: &str = "HVSC";
/// The folders with music; the rest of HVSC is documents and tools.
const TOP_FOLDERS: [&str; 3] = ["MUSICIANS", "GAMES", "DEMOS"];

/// HVSC at an `http(s)://` or `file://` URL.
pub fn archive(base_url: &str, cache: Cache) -> Archive {
    let base_url = base_url.trim_end_matches('/');
    let on_disk = local_path(base_url).map(PathBuf::from);
    let cache = match on_disk {
        // A local copy is as quick to read as the cache would be.
        Some(_) => Cache::new(None),
        None => cache.section(base_url),
    };
    Archive {
        name: NAME.to_string(),
        root: base_url.to_string(),
        source: Box::new(Source::hvsc),
        cache,
        list: Some(Box::new(move |folder| list(on_disk.as_deref(), folder))),
        shows_authors: false,
    }
}

/// The top without the list of tunes, and folders of a local copy as they really are,
/// which may be less or more than its list says.
fn list(on_disk: Option<&Path>, folder: &str) -> Option<io::Result<Vec<Entry>>> {
    if folder.is_empty() {
        let folders = TOP_FOLDERS.map(|name| Entry::new("", name, Kind::Folder));
        return Some(Ok(folders.into()));
    }
    on_disk.map(|top| read_folder(top, folder, |_| true))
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
    use crate::collection::{Collection, Gap};
    use crate::engine::TuneInfo;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::Duration;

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
        hvsc(
            &format!("file://{}/", folder.path().display()),
            Cache::new(None),
        )
    }

    fn hvsc(url: &str, cache: Cache) -> Box<dyn Collection> {
        crate::collection::open(vec![archive(url, cache)])
            .0
            .remove(0)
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
        hvsc(url, Cache::new(Some(folder.path().to_path_buf())))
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
