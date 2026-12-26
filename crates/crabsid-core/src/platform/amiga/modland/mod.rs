// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Modland, the archive of tracker music by format and composer.

mod index;

use super::Download;
use crate::collection::{Cache, Collection, Entry, Found, Kind, read};
use crate::engine::Module;
use index::{File, Index, is_tune};
use retro_catalog::address::{decode, encode, encode_for_request};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

const SERVER: &str = "https://modland.com/";
/// The list of all files, on the server.
const LIST: &str = "allmods.zip";
/// Where the files are, on the server.
const FILES: &str = "pub/modules/";
/// Stands for the composer when there is none.
const UNKNOWN: &str = "_unknown";

/// Marks the error of a file that differs from its entry in the list.
const OUTDATED: io::ErrorKind = io::ErrorKind::InvalidData;

/// Path and bytes of a file.
type Contents = (String, Vec<u8>);

pub struct Modland {
    cache: Cache,
    download: Download,
    /// Locked only to look at or to swap, never while loading.
    index: RwLock<Option<Arc<Index>>>,
    /// Held while loading, so that nobody downloads the same list as well.
    loading: Mutex<()>,
    /// Whether this session has asked the server for the list, so that asking again
    /// is of little use.
    has_asked: AtomicBool,
}

/// Downloads from the real server.
pub fn from_server(path: &str) -> io::Result<Vec<u8>> {
    read(&format!("{SERVER}{}", encode_for_request(path)))
}

impl Modland {
    pub fn new(cache: Cache, download: Download) -> Self {
        Self {
            cache,
            download,
            index: RwLock::default(),
            loading: Mutex::default(),
            has_asked: AtomicBool::new(false),
        }
    }

    fn index(&self) -> Option<Arc<Index>> {
        let index = self.index.read().unwrap_or_else(PoisonError::into_inner);
        index.clone()
    }

    /// The index, loaded first if need be: a playlist may start with a tune from
    /// here before anyone has prepared us.
    fn loaded_index(&self) -> io::Result<Arc<Index>> {
        if let Some(index) = self.index() {
            return Ok(index);
        }
        let _turn = self.take_turn();
        // Whoever had the turn before may have loaded it.
        self.index().map_or_else(|| self.load_index(), Ok)
    }

    fn take_turn(&self) -> MutexGuard<'_, ()> {
        self.loading.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn load_index(&self) -> io::Result<Arc<Index>> {
        let index = self
            .cache
            .get(LIST, || self.download_list(), Index::parse)?;
        Ok(self.replace_index(index))
    }

    fn download_list(&self) -> io::Result<Vec<u8>> {
        self.has_asked.store(true, Ordering::Relaxed);
        (self.download)(LIST)
    }

    /// Tunes in the cache stay, for want of a network, but are now older than the list.
    fn renew_index(&self) -> io::Result<Arc<Index>> {
        let list = self.download_list()?;
        let index = Index::parse(&list)?;
        self.cache.put(LIST, &list);
        Ok(self.replace_index(index))
    }

    fn replace_index(&self, index: Index) -> Arc<Index> {
        let index = Arc::new(index);
        let mut current = self.index.write().unwrap_or_else(PoisonError::into_inner);
        let old = current.replace(Arc::clone(&index));
        // Freeing the old one takes a while, and nobody should wait for it.
        drop(current);
        drop(old);
        index
    }

    /// The contents of all `files` of a tune. Those kept since before the list was
    /// renewed may have changed, but will do if the server cannot give all of them.
    fn all_contents(&self, files: &[File]) -> io::Result<Vec<Contents>> {
        let is_old = |file: &File| self.cache.is_older(&address(&file.path), LIST);
        if !files.iter().any(is_old) {
            let download = |address: &str| (self.download)(address);
            return self.kept_or(files, download);
        }
        self.download_all(files).or_else(|why| {
            let kept = self.kept_or(files, |_| Err(io::ErrorKind::NotFound.into()));
            kept.map_err(|_| why)
        })
    }

    /// Keeps nothing until all is here, as an old tune may not fit new samples.
    fn download_all(&self, files: &[File]) -> io::Result<Vec<Contents>> {
        let download = |file: &File| {
            let bytes = (self.download)(&address(&file.path))?;
            Ok((file.path.clone(), checked(file, &bytes)?))
        };
        let contents: Vec<_> = files.iter().map(download).collect::<io::Result<_>>()?;
        for (path, bytes) in &contents {
            self.cache.put(&address(path), bytes);
        }
        Ok(contents)
    }

    /// The contents of `files`, with `download` for those that are not here yet.
    fn kept_or(
        &self,
        files: &[File],
        download: impl Fn(&str) -> io::Result<Vec<u8>>,
    ) -> io::Result<Vec<Contents>> {
        let contents = |file: &File| {
            let address = address(&file.path);
            let check = |bytes: &[u8]| checked(file, bytes);
            let bytes = self.cache.get(&address, || download(&address), check)?;
            Ok((file.path.clone(), bytes))
        };
        files.iter().map(contents).collect()
    }

    /// A newer list than the `old` one, if there may be any.
    fn newer_index(&self, old: &Arc<Index>) -> Option<Arc<Index>> {
        let _turn = self.take_turn();
        let index = self.index()?;
        if !Arc::ptr_eq(&index, old) {
            return Some(index);
        }
        let may_ask = !self.has_asked.load(Ordering::Relaxed);
        may_ask.then(|| self.renew_index().ok()).flatten()
    }

    /// Every file `tune` needs, itself first.
    fn files(&self, tune: &str) -> io::Result<Vec<Contents>> {
        if let Ok(index) = self.loaded_index() {
            let mut found = self.listed_files(tune, &index);
            if may_be_outdated(found.as_ref())
                && let Some(index) = self.newer_index(&index)
            {
                found = self.listed_files(tune, &index).or(found);
            }
            if let Some(files) = found {
                return files;
            }
        }
        // Without a list, the tune may still be there.
        let bytes = (self.download)(&address(tune))?;
        Ok(vec![(tune.to_string(), bytes)])
    }

    /// `None` if `tune` is not in the `index`.
    fn listed_files(&self, tune: &str, index: &Index) -> Option<io::Result<Vec<Contents>>> {
        Some(self.all_contents(&index.parts(tune)?))
    }
}

/// Whether a newer list may give what one had: nothing, or a file of another size.
fn may_be_outdated(found: Option<&io::Result<Vec<Contents>>>) -> bool {
    found.is_none_or(|files| matches!(files, Err(why) if why.kind() == OUTDATED))
}

/// `bytes`, if they can be those of `file`. Servers may answer with a login page
/// instead, which only its size gives away: not every format shows in the content.
fn checked(file: &File, bytes: &[u8]) -> io::Result<Vec<u8>> {
    if bytes.len() as u64 == file.size {
        return Ok(bytes.to_vec());
    }
    let why = format!("{} is not as listed; a refresh may help", file.path);
    Err(io::Error::new(OUTDATED, why))
}

impl Collection for Modland {
    fn name(&self) -> &'static str {
        "Modland"
    }

    fn list(&self, folder: &str) -> io::Result<Vec<Entry>> {
        let entries = self.loaded_index()?.list(folder);
        if entries.is_empty() {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(entries)
    }

    fn fetch(&self, path: &str) -> io::Result<Module> {
        if !is_tune(path) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let source = format!("{SERVER}{FILES}{}", encode(path));
        Module::packed(source, path, self.files(path)?).ok_or(io::ErrorKind::NotFound.into())
    }

    /// Only tunes that play here: any other address is left to be read as it is.
    fn locate(&self, source: &str) -> Option<String> {
        let path = source.strip_prefix(SERVER)?.strip_prefix(FILES)?;
        decode(path).filter(|path| is_tune(path))
    }

    fn prepare(&self, refresh: bool) -> io::Result<()> {
        if refresh {
            let _turn = self.take_turn();
            self.renew_index()?;
        } else {
            self.loaded_index()?;
        }
        Ok(())
    }

    fn search(&self, query: &str) -> Option<Found> {
        Some(self.index()?.search(query).into())
    }

    /// With the composer, without whom titles found by a search say little.
    fn label(&self, entry: &Entry) -> String {
        let composer = composer(&entry.path).filter(|_| entry.kind == Kind::Tune);
        match composer {
            Some(composer) => format!("{} - {composer}", entry.name),
            None => entry.name.clone(),
        }
    }
}

/// Where the file at `path` in the archive is on the server.
fn address(path: &str) -> String {
    format!("{FILES}{path}")
}

/// Whose folder in that of the format the file at `path` is in, if it is known.
fn composer(path: &str) -> Option<&str> {
    let (_, below_format) = path.split_once('/')?;
    let (composer, _) = below_format.split_once('/')?;
    (composer != UNKNOWN).then_some(composer)
}

#[cfg(test)]
mod tests {
    use super::super::Uade;
    use super::super::testing::{NORMAL, offline, survives_a_playlist, tracker_module};
    use super::index::testing::listing;
    use super::*;
    use crate::browser::Browser;
    use crate::browser::testing::enter;
    use crate::collection::testing::{DEADLINE, TempFolder};
    use crate::engine::Format;
    use crate::engine::testing::SAMPLE_RATE;
    use proptest::prelude::*;
    use std::collections::HashMap;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::channel;
    use std::time::{Duration, SystemTime};

    const SONG: &str = "TFMX/Chris Huelsbeck/mdat.Turrican 2";
    const SAMPLES: &str = "TFMX/Chris Huelsbeck/smpl.Turrican 2";
    const AHX: &str = "AHX/_unknown/a.ahx";
    const FOLDER: &str = "TFMX/Chris Huelsbeck";

    /// A server with these files, which each contain their own path.
    fn server(paths: &[&str]) -> Download {
        let files: Vec<_> = paths.iter().map(|path| (*path, path.as_bytes())).collect();
        serving(&files)
    }

    fn serving(files: &[(&str, &[u8])]) -> Download {
        let sizes: Vec<_> = files
            .iter()
            .map(|(path, bytes)| (*path, bytes.len()))
            .collect();
        let files = files
            .iter()
            .map(|(path, bytes)| (format!("{FILES}{path}"), bytes.to_vec()));
        let mut files: HashMap<_, _> = files.collect();
        files.insert(LIST.to_string(), listing(&sizes));
        Box::new(move |path| {
            files
                .get(path)
                .cloned()
                .ok_or(io::ErrorKind::NotFound.into())
        })
    }

    /// A server that answers `path` with `bytes`, and is as `usual` otherwise.
    fn except(path: &'static str, bytes: Option<&'static [u8]>, usual: Download) -> Download {
        Box::new(
            move |wanted| match wanted.strip_prefix(FILES).unwrap_or(wanted) == path {
                true => bytes.map(<[u8]>::to_vec).ok_or(io::Error::other("broken")),
                false => usual(wanted),
            },
        )
    }

    /// Counts how often the list is asked for.
    fn counting(usual: Download) -> (Arc<AtomicUsize>, Download) {
        let lists = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&lists);
        let download = move |path: &str| {
            counter.fetch_add(usize::from(path == LIST), Ordering::Relaxed);
            usual(path)
        };
        (lists, Box::new(download))
    }

    fn uncached(download: Download) -> Modland {
        Modland::new(Cache::new(None), download)
    }

    fn online(paths: &[&str]) -> Modland {
        uncached(server(paths))
    }

    /// As after a start of the program, with what `folder` keeps.
    fn keeping(folder: &TempFolder, download: Download) -> Modland {
        Modland::new(Cache::new(Some(folder.path().into())), download)
    }

    #[test]
    fn folders_open_without_preparation() {
        let entries = online(&[SONG, SAMPLES]).list(FOLDER).unwrap();
        assert_eq!(entries, [Entry::at(SONG, Kind::Tune)]);
    }

    #[test]
    fn missing_things_are_errors() {
        let collection = online(&[SONG, SAMPLES]);
        assert!(collection.list("TFMX/Nobody").is_err());
        for path in [FOLDER, SAMPLES, "TFMX/Nobody/mdat.x"] {
            assert!(collection.fetch(path).is_err(), "{path}");
        }
    }

    #[test]
    fn without_a_list_there_is_nothing() {
        let collection = uncached(offline());
        assert!(collection.list("").is_err());
        assert!(collection.prepare(false).is_err());
        assert!(collection.search("a").is_none());
    }

    #[test]
    fn tunes_come_with_their_companions() {
        let tune = online(&[SONG, SAMPLES]).fetch(SONG).unwrap();
        assert_eq!(tune.bytes, SONG.as_bytes());
        let siblings = tune.siblings.unwrap();
        assert_eq!(siblings.file_name(), "mdat.Turrican 2");
        assert_eq!(siblings.find("SMPL.turrican 2"), Some(SAMPLES.as_bytes()));
    }

    macro_rules! incomplete_tests {
        ($($name:ident: $path:expr, $answer:expr,)*) => {
            $(
                // Invariant: a tune is complete or an error, and nothing wrong is kept.
                #[test]
                fn $name() {
                    let folder = TempFolder::new();
                    let paths = [SONG, SAMPLES];
                    let faulty = except($path, $answer, server(&paths));
                    assert!(keeping(&folder, faulty).fetch(SONG).is_err());
                    let tune = keeping(&folder, server(&paths)).fetch(SONG).unwrap();
                    assert_eq!(tune.siblings.unwrap().find("smpl.Turrican 2"), Some(SAMPLES.as_bytes()));
                }
            )*
        };
    }

    incomplete_tests! {
        tune_is_missing: SONG, None,
        companion_is_missing: SAMPLES, None,
        tune_is_a_login_page: SONG, Some(b"<html>Please log in</html>"),
        companion_is_a_login_page: SAMPLES, Some(b"<html>Please log in</html>"),
    }

    // Invariant: a tune that is on the server plays, whatever the list says.
    #[test]
    fn unlisted_tunes_come_alone() {
        let missing = except(LIST, None, server(&[SONG]));
        let outdated = except(LIST, Some(&[]), server(&[SONG]));
        let usual = server(&[AHX]);
        let newer = move |path: &str| match path.ends_with(SONG) {
            true => Ok(SONG.into()),
            false => usual(path),
        };
        for download in [missing, outdated, Box::new(newer)] {
            let collection = uncached(download);
            assert_eq!(collection.fetch(SONG).unwrap().bytes, SONG.as_bytes());
        }
    }

    #[test]
    fn replaced_tunes_need_no_refresh() {
        let folder = TempFolder::new();
        keeping(&folder, server(&[SONG])).prepare(false).unwrap();
        let later = keeping(&folder, serving(&[(SONG, b"better")]));
        assert_eq!(later.fetch(SONG).unwrap().bytes, b"better");
    }

    /// What a tune and its samples contain.
    fn both(tune: &Module) -> (&[u8], &[u8]) {
        let samples = tune.siblings.as_ref().unwrap().find("smpl.Turrican 2");
        (&tune.bytes, samples.unwrap())
    }

    // A playlist may name what is newer than the list here.
    #[test]
    fn new_tunes_need_no_refresh() {
        let folder = TempFolder::new();
        keeping(&folder, server(&[AHX])).prepare(false).unwrap();
        for download in [server(&[SONG, SAMPLES]), offline()] {
            let tune = keeping(&folder, download).fetch(SONG).unwrap();
            assert_eq!(both(&tune), (SONG.as_bytes(), SAMPLES.as_bytes()));
        }
    }

    const OLD: &[(&str, &[u8])] = &[(SONG, b"old tune"), (SAMPLES, b"old wave")];
    /// As long as the old ones, so the list looks the same.
    const NEW: &[(&str, &[u8])] = &[(SONG, b"new tune"), (SAMPLES, b"new wave")];

    /// A cache with the old tune, from a minute ago.
    fn with_old_tune() -> TempFolder {
        let folder = TempFolder::new();
        keeping(&folder, serving(OLD)).fetch(SONG).unwrap();
        // The same for all, or some would seem to be from before the list.
        let then = SystemTime::now() - Duration::from_secs(60);
        for file in std::fs::read_dir(folder.path()).unwrap().flatten() {
            let file = std::fs::File::options().write(true).open(file.path());
            file.unwrap().set_modified(then).unwrap();
        }
        folder
    }

    #[test]
    fn refresh_renews_tunes_of_the_same_size() {
        let folder = with_old_tune();
        keeping(&folder, serving(NEW)).prepare(true).unwrap();
        // Also after a restart, and then for good.
        for download in [serving(NEW), offline()] {
            let tune = keeping(&folder, download).fetch(SONG).unwrap();
            assert_eq!(both(&tune), (&b"new tune"[..], &b"new wave"[..]));
        }
    }

    // Invariant: a tune and its samples are of the same version.
    #[test]
    fn old_tunes_stay_until_all_of_the_new_one_is_here() {
        let faulty = [
            offline(),
            except(SONG, None, serving(NEW)),
            except(SAMPLES, None, serving(NEW)),
            except(SAMPLES, Some(b"<html>Busy</html>"), serving(NEW)),
        ];
        let folder = with_old_tune();
        keeping(&folder, serving(NEW)).prepare(true).unwrap();
        for download in faulty {
            let tune = keeping(&folder, download).fetch(SONG).unwrap();
            assert_eq!(both(&tune), (&b"old tune"[..], &b"old wave"[..]));
        }
    }

    #[test]
    fn old_tunes_do_not_mix_with_longer_samples() {
        let newer = || serving(&[(SONG, b"new tune"), (SAMPLES, b"longer wave")]);
        let folder = with_old_tune();
        keeping(&folder, newer()).prepare(true).unwrap();
        let faulty = keeping(&folder, except(SONG, None, newer()));
        assert!(faulty.fetch(SONG).is_err());
    }

    #[test]
    fn tunes_are_not_downloaded_again_without_a_refresh() {
        let folder = with_old_tune();
        let tune = keeping(&folder, serving(NEW)).fetch(SONG).unwrap();
        assert_eq!(both(&tune), (&b"old tune"[..], &b"old wave"[..]));
    }

    // The list is long, and a server in trouble has no better one.
    #[test]
    fn wrong_tunes_renew_an_old_list_only_once() {
        let folder = TempFolder::new();
        keeping(&folder, server(&[SONG])).prepare(false).unwrap();
        let faulty = || except(SONG, Some(b"<html>Busy</html>"), server(&[SONG]));
        let (lists, download) = counting(faulty());
        let later = keeping(&folder, download);
        for _ in 0..3 {
            assert!(later.fetch(SONG).is_err());
        }
        assert_eq!(lists.load(Ordering::Relaxed), 1);

        let (lists, download) = counting(faulty());
        assert!(uncached(download).fetch(SONG).is_err());
        assert_eq!(lists.load(Ordering::Relaxed), 1);
    }

    // Invariant: what has been played once needs no network.
    #[test]
    fn played_tunes_stay_across_restarts() {
        let folder = TempFolder::new();
        keeping(&folder, server(&[SONG, SAMPLES]))
            .fetch(SONG)
            .unwrap();
        let tune = keeping(&folder, offline()).fetch(SONG).unwrap();
        assert_eq!(tune.bytes, SONG.as_bytes());
        assert!(tune.siblings.unwrap().find("smpl.Turrican 2").is_some());
    }

    /// A server that is one thing first, and another from the second list on.
    fn changing(before: Download, after: Download) -> Download {
        let lists = Mutex::new(0);
        Box::new(move |path| {
            let mut lists = lists.lock().unwrap();
            *lists += usize::from(path == LIST);
            if *lists < 2 {
                before(path)
            } else {
                after(path)
            }
        })
    }

    #[test]
    fn refresh_finds_new_tunes() {
        let folder = TempFolder::new();
        let download = changing(server(&[SONG]), server(&[SONG, AHX]));
        let collection = keeping(&folder, download);
        collection.prepare(false).unwrap();
        collection.prepare(false).unwrap();
        assert!(collection.search("ahx").unwrap().hits.is_empty());
        collection.prepare(true).unwrap();
        assert_eq!(collection.search("ahx").unwrap().hits.len(), 1);
        // The next start has them too.
        assert_eq!(keeping(&folder, offline()).list("").unwrap().len(), 2);
    }

    // A tune may be replaced by a better version.
    #[test]
    fn refresh_renews_changed_tunes_only() {
        let folder = TempFolder::new();
        let after = except(
            AHX,
            None,
            serving(&[(SONG, b"better"), (AHX, AHX.as_bytes())]),
        );
        let collection = keeping(&folder, changing(server(&[SONG, AHX]), after));
        collection.fetch(SONG).unwrap();
        collection.fetch(AHX).unwrap();
        collection.prepare(true).unwrap();
        assert_eq!(collection.fetch(SONG).unwrap().bytes, b"better");
        assert_eq!(collection.fetch(AHX).unwrap().bytes, AHX.as_bytes());
    }

    // Invariant: a failed refresh changes nothing.
    #[test]
    fn failed_refresh_keeps_the_old_list() {
        for answer in [None, Some(&b"<html>Busy</html>"[..])] {
            let folder = TempFolder::new();
            let after = except(LIST, answer, offline());
            let collection = keeping(&folder, changing(server(&[SONG]), after));
            collection.prepare(false).unwrap();
            assert!(collection.prepare(true).is_err());
            assert_eq!(collection.search("turrican").unwrap().hits.len(), 1);
            assert_eq!(keeping(&folder, offline()).list("").unwrap().len(), 1);
        }
    }

    // Invariant: what is asked while drawing never waits for a download.
    #[test]
    fn loading_holds_up_nobody() {
        let (started, has_started) = channel();
        let (go, may_go) = channel::<()>();
        let may_go = Mutex::new(may_go);
        let usual = server(&[SONG]);
        let collection = Arc::new(Modland::new(
            Cache::new(None),
            Box::new(move |path| {
                started.send(()).unwrap();
                let _ = may_go.lock().unwrap().recv();
                usual(path)
            }),
        ));
        let loader = Arc::clone(&collection);
        let thread = std::thread::spawn(move || loader.prepare(false));
        has_started.recv_timeout(DEADLINE).unwrap();
        assert_eq!(collection.name(), "Modland");
        assert!(collection.search("x").is_none());
        assert_eq!(collection.label(&Entry::at("TFMX", Kind::Folder)), "TFMX");
        assert!(
            collection
                .locate(&format!("{SERVER}{FILES}{SONG}"))
                .is_some()
        );
        drop(go);
        thread.join().unwrap().unwrap();
        assert!(collection.search("x").is_some());
    }

    #[test]
    fn list_is_downloaded_once() {
        let (lists, download) = counting(server(&[SONG]));
        let collection = uncached(download);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| collection.list("").unwrap());
            }
        });
        assert_eq!(lists.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn source_is_the_address_on_the_server() {
        let path = "Protracker/A b/main#1.mod";
        let tune = online(&[path]).fetch(path).unwrap();
        assert_eq!(
            tune.source,
            "https://modland.com/pub/modules/Protracker/A b/main%231.mod"
        );
    }

    macro_rules! address_tests {
        ($($name:ident: $source:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let path = uncached(offline()).locate($source);
                    assert_eq!(path.as_deref(), $expected);
                }
            )*
        };
    }

    address_tests! {
        as_a_web_browser_has_it: "https://modland.com/pub/modules/AHX/A%20b/c%231.ahx" => Some("AHX/A b/c#1.ahx"),
        elsewhere: "https://example.com/pub/modules/AHX/A/c.ahx" => None,
        on_disk: "/pub/modules/AHX/A/c.ahx" => None,
        the_list: "https://modland.com/allmods.zip" => None,
        // These play without us, so leave them alone.
        other_formats: "https://modland.com/pub/modules/HVSC/GAMES/A-F/a.sid" => None,
        companions: "https://modland.com/pub/modules/TFMX/A/smpl.a" => None,
    }

    proptest! {
        // Invariant: a tune's source leads back to it, also from a playlist.
        #[test]
        fn sources_survive_a_playlist(title in "[a-z#%?@\\\\ \u{e9}\u{a0}0-9]{1,8}", subsong: Option<u16>) {
            let path = format!("AHX/Me/{title}.ahx");
            survives_a_playlist(online(&[&path]), &path, subsong);
        }
    }

    // Playlists put the subsong after an `@`.
    #[test]
    fn titles_like_a_subsong_survive_a_playlist() {
        let path = "TFMX/Me/mdat.level@3";
        survives_a_playlist(online(&[path]), path, None);
    }

    macro_rules! label_tests {
        ($($name:ident: $path:expr, $kind:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let collection = uncached(offline());
                    assert_eq!(collection.label(&Entry::at($path, $kind)), $expected);
                }
            )*
        };
    }

    label_tests! {
        tunes_tell_the_composer: SONG, Kind::Tune => "mdat.Turrican 2 - Chris Huelsbeck",
        joint_work_goes_by_the_first: "AHX/Me/coop-You/a.ahx", Kind::Tune => "a.ahx - Me",
        unknown_composers_are_left_out: AHX, Kind::Tune => "a.ahx",
        without_a_composer: "Ashley Hogg/ash.a", Kind::Tune => "ash.a",
        folders_keep_their_names: FOLDER, Kind::Folder => "Chris Huelsbeck",
    }

    #[test]
    fn leads_from_the_top_to_a_playing_tune() {
        let bytes = tracker_module("Zany", NORMAL);
        let download = serving(&[("Protracker/Me/a.mod", &bytes)]);
        let collection = uncached(download);
        let mut browser = Browser::new(vec![Box::new(collection)]);
        for _ in ["Modland", "Protracker", "Me"] {
            assert!(enter(&mut browser).unwrap().is_none());
        }
        let module = enter(&mut browser).unwrap().unwrap();
        let engine = Uade::new().open(&module, None, SAMPLE_RATE).ok().unwrap();
        assert_eq!(engine.info().title, "Zany");
    }

    const TRIES: usize = 3;
    /// Few, to be kind to the server.
    const DOWNLOADS_AT_ONCE: usize = 4;

    /// Some tunes of each format, from all over it.
    fn samples(collection: &Modland) -> Vec<Vec<Entry>> {
        let tunes = collection.search("").unwrap().hits;
        let format = |entry: &Entry| entry.path.split('/').next().unwrap().to_string();
        let formats = tunes.chunk_by(|a, b| format(a) == format(b));
        let some = |tunes: &[Entry]| {
            let step = tunes.len().div_ceil(TRIES);
            tunes.iter().step_by(step).cloned().collect()
        };
        formats.map(some).collect()
    }

    /// Why a tune does not play, if so.
    fn problem(collection: &Modland, uade: &Uade, tune: &Entry) -> Option<String> {
        let module = match collection.fetch(&tune.path) {
            Ok(module) => module,
            Err(why) => return Some(why.to_string()),
        };
        let opened = uade.open(&module, None, SAMPLE_RATE);
        opened.err().map(|why| why.to_string())
    }

    /// Asks the real server, so run it by hand with `--ignored --nocapture`.
    /// Whatever fails here should not be in `formats.txt`.
    #[test]
    #[ignore = "needs the network"]
    fn every_real_format_plays() {
        let collection = uncached(Box::new(from_server));
        collection.prepare(false).unwrap();
        let formats = Mutex::new(samples(&collection));
        let failed = Mutex::new(vec![]);
        std::thread::scope(|scope| {
            for _ in 0..DOWNLOADS_AT_ONCE {
                scope.spawn(|| {
                    let uade = Uade::new();
                    let next = || formats.lock().unwrap().pop();
                    while let Some(tunes) = next() {
                        // The first that plays will do.
                        let fails = |tune: &Entry| {
                            let why = problem(&collection, &uade, tune);
                            why.inspect(|why| println!("{}: {why}", tune.path))
                                .is_some()
                        };
                        if tunes.iter().all(fails) {
                            failed.lock().unwrap().push(tunes[0].path.clone());
                        }
                    }
                });
            }
        });
        let failed = failed.into_inner().unwrap();
        assert!(failed.is_empty(), "{failed:#?}");
    }
}
