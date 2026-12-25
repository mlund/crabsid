// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The High Voltage SID Collection, online or as a local copy, with titles
//! from STIL and song lengths from Songlengths.

use super::sid;
use crate::collection::{Cache, Collection, Entry, Kind, local_path, read, read_folder, sorted};
use crate::engine::{Module, TuneInfo};
use std::collections::HashMap;
use std::mem::swap;
use std::path::Path;
use std::sync::{PoisonError, RwLock, RwLockReadGuard};
use std::time::Duration;
use std::{fs, io, thread};

/// Default HVSC mirror.
pub const DEFAULT_URL: &str = "https://hvsc.brona.dk/HVSC/C64Music";

const STIL: &str = "DOCUMENTS/STIL.txt";
const SONGLENGTHS: &str = "DOCUMENTS/Songlengths.md5";
/// The folders with music; the rest of HVSC is documents and tools.
const TOP_FOLDERS: [&str; 3] = ["MUSICIANS", "GAMES", "DEMOS"];
const EXTENSION: &str = ".sid";
const MD5_DIGITS: usize = 32;

/// Whether a file has the content it should.
type Check = fn(&[u8]) -> bool;

pub struct Hvsc {
    /// Without a `/` at the end.
    base_url: String,
    cache: Cache,
    /// Locked only to look something up or to swap, never while loading.
    index: RwLock<Index>,
}

#[derive(Default)]
struct Index {
    stil: Option<StilDatabase>,
    lengths: Option<SonglengthsDatabase>,
}

impl Hvsc {
    /// HVSC at an `http(s)://` or `file://` URL.
    pub fn new(base_url: &str, cache: Cache) -> Self {
        let base_url = base_url.trim_end_matches('/').to_string();
        Self {
            // A local copy is as quick to read as the cache would be.
            cache: match local_path(&base_url) {
                Some(_) => Cache::new(None),
                // A refresh must not empty what other mirrors have filled.
                None => cache.section(&base_url),
            },
            base_url,
            index: RwLock::default(),
        }
    }

    fn index(&self) -> RwLockReadGuard<'_, Index> {
        self.index.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts what there is of `new` in the place of the old.
    fn replace_index(&self, mut new: Index) {
        let mut index = self.index.write().unwrap_or_else(PoisonError::into_inner);
        if new.stil.is_some() {
            swap(&mut index.stil, &mut new.stil);
        }
        if new.lengths.is_some() {
            swap(&mut index.lengths, &mut new.lengths);
        }
        // Freeing the old ones takes a while, and nobody should wait for it.
        drop(index);
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base_url)
    }

    /// Reads a file that only changes with a new HVSC release, so worth keeping.
    fn file(&self, path: &str, is_right: Check) -> io::Result<Vec<u8>> {
        let url = self.url(path);
        let check = |bytes: &[u8]| checked(path, bytes, is_right);
        self.cache.get(&url, || read(&url), check)
    }

    fn download(&self, path: &str, is_right: Check) -> io::Result<Vec<u8>> {
        checked(path, &read(&self.url(path))?, is_right)
    }

    /// A folder's page, as fresh as possible: without network, the last one
    /// seen still leads to the tunes that are kept.
    fn page(&self, path: &str) -> io::Result<Vec<u8>> {
        let url = self.url(path);
        match self.download(path, is_listing) {
            Ok(page) => {
                self.cache.put(&url, &page);
                Ok(page)
            }
            Err(why) => {
                let check = |bytes: &[u8]| checked(path, bytes, is_listing);
                self.cache.get(&url, || Err(why), check)
            }
        }
    }

    /// A database as it came, and parsed.
    fn database<T>(
        &self,
        path: &str,
        is_right: Check,
        refresh: bool,
        parse: fn(&str) -> T,
    ) -> io::Result<(Vec<u8>, T)> {
        let bytes = if refresh {
            self.download(path, is_right)
        } else {
            self.file(path, is_right)
        }?;
        let parsed = parse(&decode_latin1(&bytes));
        Ok((bytes, parsed))
    }

    /// Starts the cache over with new databases, since tunes may be new too.
    /// Only now that they are here: without network, the old files are all
    /// there is.
    fn renew_cache(&self, stil: &[u8], lengths: Option<&[u8]>) {
        let (stil_url, lengths_url) = (self.url(STIL), self.url(SONGLENGTHS));
        let mut files = vec![(stil_url.as_str(), stil)];
        files.extend(lengths.map(|lengths| (lengths_url.as_str(), lengths)));
        self.cache.renew(&files);
    }
}

impl Collection for Hvsc {
    fn name(&self) -> &'static str {
        "HVSC"
    }

    fn list(&self, folder: &str) -> io::Result<Vec<Entry>> {
        if folder.is_empty() {
            let folders = TOP_FOLDERS.map(|name| Entry::new("", name, Kind::Folder));
            return Ok(folders.into());
        }
        if let Some(top) = local_path(&self.base_url) {
            return read_folder(Path::new(top), folder, |path| {
                is_sid(&path.to_string_lossy())
            });
        }
        let page = self.page(&format!("{folder}/"))?;
        Ok(parse_listing(&page, folder))
    }

    fn fetch(&self, path: &str) -> io::Result<Module> {
        let bytes = self.file(path, sid::is_sound)?;
        Ok(Module::new(self.url(path), bytes))
    }

    fn locate(&self, source: &str) -> Option<String> {
        let path = source.strip_prefix(&self.base_url)?.strip_prefix('/')?;
        Some(path.to_string())
    }

    fn prepare(&self, refresh: bool) -> io::Result<()> {
        // About 9 MB, so both at once.
        let (stil, lengths) = thread::scope(|scope| {
            // Under the same name, so that a crash is handled as one in here.
            let name = thread::current().name().unwrap_or_default().to_string();
            let thread = thread::Builder::new().name(name);
            let stil = thread.spawn_scoped(scope, || {
                self.database(STIL, is_stil, refresh, StilDatabase::parse)
            });
            let load = |refresh| {
                let parse = SonglengthsDatabase::parse;
                self.database(SONGLENGTHS, is_songlengths, refresh, parse)
            };
            // Not worth reporting: without lengths, songs play for the default
            // time. Old ones are better than none.
            let lengths = load(refresh).or_else(|_| load(false)).ok();
            let crashed = |_| Err(io::Error::other("STIL could not be read"));
            let stil = stil.and_then(|stil| stil.join().unwrap_or_else(crashed));
            (stil, lengths)
        });
        if refresh && let Ok((stil, _)) = &stil {
            self.renew_cache(stil, lengths.as_ref().map(|(bytes, _)| bytes.as_slice()));
        }
        let (stil, why) = match stil {
            Ok((_, stil)) => (Some(stil), Ok(())),
            Err(why) => (None, Err(why)),
        };
        self.replace_index(Index {
            stil,
            lengths: lengths.map(|(_, lengths)| lengths),
        });
        why
    }

    fn search(&self, query: &str) -> Option<Vec<Entry>> {
        let index = self.index();
        let mut paths = index.stil.as_ref()?.search(query);
        paths.sort_unstable();
        Some(paths.into_iter().map(entry_in_stil).collect())
    }

    fn label(&self, entry: &Entry) -> String {
        let index = self.index();
        let title = index
            .stil
            .as_ref()
            .filter(|_| entry.kind == Kind::Tune)
            .and_then(|stil| stil.get(&format!("/{}", entry.path))?.title.as_ref());
        match title {
            Some(title) => format!("{} - {title}", entry.name.trim_end_matches(EXTENSION)),
            None => entry.name.clone(),
        }
    }

    fn song_length(&self, tune: &TuneInfo) -> Option<Duration> {
        let index = self.index();
        let lengths = index.lengths.as_ref()?.get(tune.md5.as_ref()?)?;
        // Subsongs are 1-indexed, the slice is 0-indexed
        lengths
            .get(usize::from(tune.subsong.checked_sub(1)?))
            .copied()
    }
}

/// Earlier versions kept the databases straight in crabsid's cache folder, with
/// accented letters garbled.
pub fn remove_outdated_cache(folder: &Path) {
    for name in ["STIL.txt", "Songlengths.md5"] {
        let _ = fs::remove_file(folder.join(name));
    }
}

/// Servers may answer with a login page or a message instead of the file.
fn checked(path: &str, bytes: &[u8], is_right: Check) -> io::Result<Vec<u8>> {
    if is_right(bytes) {
        return Ok(bytes.to_vec());
    }
    Err(io::Error::other(format!("{path} is not what it should be")))
}

/// STIL writes paths with a `/` in front.
fn entry_in_stil(path: &str) -> Entry {
    Entry::at(path.trim_start_matches('/'), Kind::Tune)
}

/// Whether there is at least one entry; the parser ignores anything else.
fn is_stil(bytes: &[u8]) -> bool {
    bytes
        .split(|&byte| byte == b'\n')
        .any(|line| line.starts_with(b"/") && line.trim_ascii_end().ends_with(b".sid"))
}

/// HVSC has no empty folders, so anything without entries is another page.
fn is_listing(page: &[u8]) -> bool {
    !parse_listing(page, "").is_empty()
}

/// Whether there is at least one entry, which starts with an MD5 sum.
fn is_songlengths(bytes: &[u8]) -> bool {
    bytes.split(|&byte| byte == b'\n').any(|line| {
        line.split_at_checked(MD5_DIGITS)
            .is_some_and(|(md5, rest)| {
                md5.iter().all(u8::is_ascii_hexdigit) && rest.starts_with(b"=")
            })
    })
}

fn is_sid(name: &str) -> bool {
    name.to_lowercase().ends_with(EXTENSION)
}

/// Latin-1 maps directly to Unicode code points (each byte == codepoint).
fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// Metadata for a SID file from STIL.
#[derive(Debug, Clone, Default)]
pub struct StilEntry {
    pub title: Option<String>,
    pub artist: Option<String>,
}

/// Parsed STIL database mapping paths to metadata.
#[derive(Debug, Default)]
pub struct StilDatabase {
    entries: HashMap<String, StilEntry>,
    // Precomputed lowercase haystack per entry; HVSC has ~50k entries and rebuilding
    // these per keystroke produces hundreds of thousands of allocations.
    search_index: Vec<(String, String)>,
}

impl StilDatabase {
    fn parse(content: &str) -> Self {
        let mut entries = HashMap::new();
        let mut current_path: Option<String> = None;
        let mut current_entry = StilEntry::default();

        for line in content.lines() {
            if line.starts_with('/') && line.ends_with(".sid") {
                if let Some(path) = current_path.take() {
                    entries.insert(path, current_entry);
                }
                current_path = Some(line.to_string());
                current_entry = StilEntry::default();
                continue;
            }

            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix("TITLE:") {
                current_entry.title = Some(rest.trim().to_string());
            } else if let Some(rest) = trimmed.strip_prefix("ARTIST:") {
                current_entry.artist = Some(rest.trim().to_string());
            }
        }

        if let Some(path) = current_path {
            entries.insert(path, current_entry);
        }

        let search_index = build_search_index(&entries);
        Self {
            entries,
            search_index,
        }
    }

    /// Looks up STIL info for a given HVSC path.
    pub fn get(&self, path: &str) -> Option<&StilEntry> {
        self.entries.get(path)
    }

    /// Searches paths, titles, and artists for entries containing the query (case-insensitive).
    pub fn search(&self, query: &str) -> Vec<&str> {
        let query_lower = query.to_lowercase();
        self.search_index
            .iter()
            .filter(|(_, haystack)| haystack.contains(&query_lower))
            .map(|(path, _)| path.as_str())
            .collect()
    }
}

fn build_search_index(entries: &HashMap<String, StilEntry>) -> Vec<(String, String)> {
    entries
        .iter()
        .map(|(path, entry)| {
            let mut haystack = path.to_lowercase();
            if let Some(t) = &entry.title {
                haystack.push('\n');
                haystack.push_str(&t.to_lowercase());
            }
            if let Some(a) = &entry.artist {
                haystack.push('\n');
                haystack.push_str(&a.to_lowercase());
            }
            (path.clone(), haystack)
        })
        .collect()
}

/// Song lengths database mapping MD5 hashes to per-subsong durations.
#[derive(Debug, Default)]
pub struct SonglengthsDatabase {
    entries: HashMap<String, Vec<Duration>>,
}

impl SonglengthsDatabase {
    fn parse(content: &str) -> Self {
        let mut entries = HashMap::new();
        for line in content.lines() {
            if line.starts_with(';') || line.starts_with('[') || line.trim().is_empty() {
                continue;
            }
            // Format: <md5>=<time1> <time2> ...
            if let Some((hash, times)) = line.split_once('=') {
                let durations: Vec<Duration> = times
                    .split_whitespace()
                    .filter_map(parse_duration)
                    .collect();
                if !durations.is_empty() {
                    entries.insert(hash.to_lowercase(), durations);
                }
            }
        }
        Self { entries }
    }

    /// Looks up song durations by MD5 hash. Expects lowercase hex (matches `TuneInfo::md5`).
    pub fn get(&self, md5: &str) -> Option<&[Duration]> {
        self.entries.get(md5).map(|v| v.as_slice())
    }
}

/// Parses duration string "mm:ss" or "mm:ss.mmm" into Duration.
fn parse_duration(s: &str) -> Option<Duration> {
    // Strip trailing attributes such as "(G)" or "(M)" that HVSC appends to durations.
    let s = s.split('(').next()?.trim();
    let (mins, rest) = s.split_once(':')?;
    let mins: u64 = mins.parse().ok()?;

    let (secs, millis) = if let Some((s, ms)) = rest.split_once('.') {
        let secs: u64 = s.parse().ok()?;
        let millis: u64 = ms.parse().ok()?;
        (secs, millis)
    } else {
        (rest.parse().ok()?, 0)
    };

    Some(Duration::from_millis(mins * 60_000 + secs * 1000 + millis))
}

/// Extracts href value from an HTML line, filtering navigation/special links.
fn extract_href(line: &str) -> Option<&str> {
    if line.contains("Parent Directory") {
        return None;
    }

    let (_, rest) = line.split_once("href=\"")?;
    let (href, _) = rest.split_once('"')?;

    // Apache listings include sort links and parent refs we don't want.
    let is_navigation =
        href.starts_with('?') || href.starts_with('/') || href.starts_with("http") || href == "../";

    if is_navigation { None } else { Some(href) }
}

/// Parses an Apache-style directory listing.
fn parse_listing(page: &[u8], folder: &str) -> Vec<Entry> {
    let html = String::from_utf8_lossy(page);
    let entries = html.lines().filter_map(|line| {
        let href = extract_href(line)?;
        match href.strip_suffix('/') {
            Some(name) => Some(Entry::new(folder, name, Kind::Folder)),
            None => is_sid(href).then(|| Entry::new(folder, href, Kind::Tune)),
        }
    });
    sorted(entries.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::{TempFolder, collection_contract_tests};
    use std::io::{Read, Write};
    use std::net::TcpListener;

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

    macro_rules! stil_tests {
        ($($name:ident: $path:expr => ($title:expr, $artist:expr),)*) => {
            const STIL_CONTENT: &str = r#"
/MUSICIANS/H/Hubbard_Rob/Commando.sid
  TITLE: Commando
 ARTIST: Rob Hubbard

/MUSICIANS/H/Hubbard_Rob/Delta.sid
  TITLE: Delta
"#;

            $(
                #[test]
                fn $name() {
                    let db = StilDatabase::parse(STIL_CONTENT);
                    let entry = db.get($path).unwrap();
                    assert_eq!(entry.title.as_deref(), $title);
                    assert_eq!(entry.artist.as_deref(), $artist);
                }
            )*
        };
    }

    stil_tests! {
        stil_with_artist: "/MUSICIANS/H/Hubbard_Rob/Commando.sid" => (Some("Commando"), Some("Rob Hubbard")),
        stil_title_only: "/MUSICIANS/H/Hubbard_Rob/Delta.sid" => (Some("Delta"), None),
    }

    macro_rules! href_tests {
        ($($name:ident: $line:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(extract_href($line), $expected);
                }
            )*
        };
    }

    href_tests! {
        href_directory: r#"<a href="A/">A/</a>"# => Some("A/"),
        href_file: r#"<a href="Commando.sid">Commando.sid</a>"# => Some("Commando.sid"),
        href_skip_sort: r#"<a href="?C=N;O=D">Name</a>"# => None,
        href_skip_parent: r#"<a href="../">Parent Directory</a>"# => None,
    }

    #[test]
    fn directory_listing_filters_non_sid() {
        let html = r#"
<a href="0-9/">0-9/</a>
<a href="tune.sid">tune.sid</a>
<a href="readme.txt">readme.txt</a>
"#;
        let entries = parse_listing(html.as_bytes(), "TEST");
        let expected = [
            Entry::new("TEST", "0-9", Kind::Folder),
            Entry::new("TEST", "tune.sid", Kind::Tune),
        ];
        assert_eq!(entries, expected);
        assert_eq!(entries[1].path, "TEST/tune.sid");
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
        entry_in_stil(TUNE)
    }

    #[test]
    fn titles_and_search_come_with_the_index() {
        let folder = small_hvsc(b"Sm\xF6rg\xE5s");
        let hvsc = open(&folder);
        assert_eq!(hvsc.label(&tune()), "Smorgas.sid");
        assert_eq!(hvsc.search("ahlen"), None);
        hvsc.prepare(false).unwrap();
        assert_eq!(hvsc.label(&tune()), "Smorgas - Sm\u{f6}rg\u{e5}s");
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
        assert_eq!(hvsc.label(&tune()), "Smorgas - Old");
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
            let clients = [server.accept().unwrap(), server.accept().unwrap()];
            let closing = scope.spawn(move || {
                thread::sleep(LONG);
                drop(clients);
                drop(server);
            });
            assert_eq!(kept.label(&entry_in_stil("/a.sid")), "a - New");
            assert_eq!(kept.search("new").unwrap().len(), 1);
            assert!(!refresh.is_finished(), "waited for the refresh");
            closing.join().unwrap();
            assert!(refresh.join().unwrap().is_err());
        });
        assert_eq!(kept.label(&entry_in_stil("/a.sid")), "a - New");
    }

    #[test]
    fn missing_lengths_are_not_an_error() {
        let folder = small_hvsc(b"Title");
        fs::remove_file(folder.path().join(SONGLENGTHS)).unwrap();
        let hvsc = open(&folder);
        hvsc.prepare(false).unwrap();
        assert_eq!(hvsc.label(&tune()), "Smorgas - Title");
    }

    /// Serves as either database.
    const INDEX: &[u8] = b"/a.sid\n  TITLE: New\n00112233445566778899aabbccddeeff=0:10\n";

    /// Answers one web request with each of `bodies`, then stops listening.
    fn serve(bodies: &'static [&'static [u8]]) -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        thread::spawn(move || {
            for body in bodies {
                let (mut client, _) = server.accept().unwrap();
                let _ = client.read(&mut [0; 4096]);
                let length = body.len();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n"
                );
                client.write_all(&[head.as_bytes(), body].concat()).unwrap();
            }
        });
        format!("http://{address}")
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
    fn refresh_renews_the_index_and_forgets_tunes() {
        let folder = TempFolder::new();
        let url = serve(&[SID, INDEX, INDEX]);
        cached(&url, &folder).fetch(TUNE).unwrap();
        cached(&url, &folder).prepare(true).unwrap();
        assert!(cached(&url, &folder).fetch(TUNE).is_err());
        // From here on without network, as after a restart.
        let again = cached(&url, &folder);
        again.prepare(false).unwrap();
        assert_eq!(again.label(&entry_in_stil("/a.sid")), "a - New");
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
        assert_eq!(hvsc.label(&entry_in_stil("/a.sid")), "a - New");
        assert_eq!(cached(&url, &folder).fetch(TUNE).unwrap().bytes, SID);
    }

    // Some mirrors have no song lengths, which must not undo the rest.
    #[test]
    fn renewed_titles_last_and_old_lengths_stay() {
        let folder = TempFolder::new();
        const NEW_TITLES: &[u8] = b"/a.sid\n  TITLE: Newer\n";
        let url = serve(&[INDEX, INDEX, NEW_TITLES, NEW_TITLES]);
        cached(&url, &folder).prepare(false).unwrap();
        cached(&url, &folder).prepare(true).unwrap();
        let again = cached(&url, &folder);
        again.prepare(false).unwrap();
        assert_eq!(again.label(&entry_in_stil("/a.sid")), "a - Newer");
        assert_eq!(length(&again, 1, MD5), Some(Duration::from_secs(10)));
    }

    const PAGE: &[u8] = b"<a href=\"Tune.sid\">Tune.sid</a>";

    // Otherwise the tunes kept for offline use could not be reached.
    #[test]
    fn visited_folder_opens_without_network() {
        let folder = TempFolder::new();
        let url = serve(&[PAGE, b"<a href=\"New.sid\">New.sid</a>", b"Log in"]);
        let names = || {
            let entries = cached(&url, &folder).list("GAMES").unwrap();
            entries
                .into_iter()
                .map(|entry| entry.path)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(), ["GAMES/Tune.sid"]);
        // With a network, what the server says now comes first.
        assert_eq!(names(), ["GAMES/New.sid"]);
        assert_eq!(names(), ["GAMES/New.sid"]);
        assert_eq!(names(), ["GAMES/New.sid"]);
        assert!(cached(&url, &folder).list("DEMOS").is_err());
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

    // Invariant: a failed listing keeps the folder, so it must be an error.
    #[test]
    fn page_without_music_is_not_a_folder() {
        let folder = TempFolder::new();
        let url = serve(&[b"<a href=\"/login\">Log in</a>"]);
        assert!(cached(&url, &folder).list("GAMES").is_err());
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
