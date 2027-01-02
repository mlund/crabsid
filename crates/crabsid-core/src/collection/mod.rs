// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The seam between places that hold music and the rest of the program.
//! Callers see only [`Collection`], so a new archive never reaches the UI.

mod archive;
mod cache;
mod catalog;
mod drive;
#[cfg(feature = "ftp")]
mod ftp;
mod local;
mod walk;

use crate::engine::{Module, TuneInfo};
use drive::Drive;
use std::fs::{self, DirEntry};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

pub use archive::{Archive, KeptBy, add_folders};
use cache::Cache;
pub use catalog::open;
pub use local::LocalFiles;
pub use retro_catalog::TuneId;

/// Somewhere music is kept, as a tree of folders.
///
/// Paths are relative to the top, `/`-separated, without a `/` at either end;
/// the top itself is `""`.
///
/// What may be slow is called from other threads, so that nobody waits for it.
/// Everything else must answer at once, even meanwhile.
pub trait Collection: Send + Sync {
    /// Shown to the user.
    fn name(&self) -> &str;

    /// What is in `folder`, sorted for browsing. May be slow.
    fn list(&self, folder: &str) -> io::Result<Vec<Entry>>;

    /// Loads a tune. Its `source` must lead back to the same tune later, through
    /// [`fetch`]. May be slow.
    fn fetch(&self, path: &str) -> io::Result<Module>;

    /// The path of a tune's `source`, if it is from this collection.
    fn locate(&self, source: &str) -> Option<String>;

    /// Loads the index, if there is one; `refresh` replaces any saved copies.
    /// What an earlier call loaded survives an error. May be slow.
    fn prepare(&self, _refresh: bool) -> io::Result<()> {
        Ok(())
    }

    /// Tunes, or folders of them, matching `query`, or `None` without an index to search.
    /// May be slow.
    fn search(&self, _query: &str) -> Option<Found> {
        None
    }

    /// What the index knows about the tune at `path`.
    fn describe(&self, _path: &str) -> Option<Details> {
        None
    }

    /// The steps from the top to `folder`, as people know them.
    fn way_to(&self, folder: &str) -> Vec<String> {
        let steps = folder.split('/').filter(|it| !it.is_empty());
        steps.map(Into::into).collect()
    }

    /// How long the current subsong lasts, wherever the tune came from.
    fn song_length(&self, _tune: &TuneInfo) -> Option<Duration> {
        None
    }
}

/// Searches several collections as one, so that a tune in more than one of them is
/// found once, by all that any of them knows about it.
pub trait Finder: Send + Sync {
    /// How many it searches: the first ones of the browser.
    fn members(&self) -> usize;

    /// What matches `query` in these `members`, in their order. Words about it may be from
    /// any. May be slow.
    fn search(&self, query: &str, members: &[usize]) -> Found<Hit>;

    /// The tune that the file or URL `source` is, as a search has it.
    fn identify(&self, source: &str) -> Option<TuneId>;

    /// Loads exactly this tune, from any place that still has it, or else whatever is at
    /// `path` of a member now. May be slow.
    fn fetch(&self, tune: &TuneId, collection: usize, path: &str) -> io::Result<Module>;
}

/// A tune that a [`Finder`] found, or an archive of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The first of the members asked for that has it.
    pub collection: usize,
    /// Where it is there.
    pub entry: Entry,
    /// What it is, as the file there may be replaced. `None` for an archive, which has to
    /// be opened first.
    pub tune: Option<TuneId>,
}

/// What came of a search.
#[derive(Debug, PartialEq, Eq)]
pub struct Found<T = Entry> {
    pub hits: Vec<T>,
    /// Where there may be more.
    pub gaps: Vec<Gap>,
}

/// A collection that could not be fully searched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    /// Its place among those of the browser.
    pub collection: usize,
    /// Whether there was nothing at all to search in.
    pub is_empty: bool,
}

/// All there is.
impl<T> From<Vec<T>> for Found<T> {
    fn from(hits: Vec<T>) -> Self {
        Self { hits, gaps: vec![] }
    }
}

/// What is known about a tune.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
    pub title: String,
    pub author: Option<String>,
    /// What it belongs to, such as a game.
    pub album: Option<String>,
    pub about: Option<String>,
    pub format: Option<String>,
    /// Of each subsong.
    pub lengths: Vec<Duration>,
}

/// Something in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub kind: Kind,
}

/// What a name in a folder stands for. The order is the one for browsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Something to open.
    Folder,
    /// Something to play.
    Tune,
}

impl Entry {
    pub fn new(folder: &str, name: &str, kind: Kind) -> Self {
        Self {
            path: join(folder, name),
            name: name.to_string(),
            kind,
        }
    }

    /// What is at `path`, for an index that knows only that.
    pub fn at(path: &str, kind: Kind) -> Self {
        Self {
            path: path.to_string(),
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            kind,
        }
    }
}

/// The path of `name` in `folder`.
fn join(folder: &str, name: &str) -> String {
    match folder {
        "" => name.to_string(),
        _ => format!("{folder}/{name}"),
    }
}

/// Loads the tune a playlist or the user names, from the collection it belongs
/// to or else straight from the URL or file.
pub fn fetch(collections: &[Box<dyn Collection>], source: &str) -> io::Result<Module> {
    let found = collections
        .iter()
        .find_map(|collection| Some((collection, collection.locate(source)?)));
    match found {
        Some((collection, path)) => collection.fetch(&path),
        None => Ok(Module::new(source, read(source)?)),
    }
}

/// How long a server or drive may take for each step, such as sending some more. The whole
/// may take longer, as some connections are slow.
const PATIENCE: Duration = Duration::from_secs(15);

/// The contents of a URL or a file.
pub fn read(source: &str) -> io::Result<Vec<u8>> {
    if let Some(path) = path_on_disk(source) {
        return Drive::default().read(Path::new(path));
    }
    #[cfg(feature = "ftp")]
    if let Some(address) = source.strip_prefix("ftp://") {
        return ftp::download(address, PATIENCE);
    }
    download(source, PATIENCE)
}

/// A tune on disk, whatever its path looks like.
pub fn read_file(path: &Path) -> io::Result<Module> {
    let bytes = Drive::default().read(path)?;
    Ok(Module::new(path.to_string_lossy(), bytes))
}

fn download(url: &str, patience: Duration) -> io::Result<Vec<u8>> {
    let limits = ureq::Agent::config_builder()
        .timeout_connect(Some(patience))
        .timeout_recv_response(Some(patience))
        .timeout_per_read(Some(patience))
        .build();
    let request = limits.new_agent().get(url);
    let response = request.call().map_err(no_answer)?;
    let mut bytes = Vec::new();
    let mut body = response.into_body().into_reader();
    (body.read_to_end(&mut bytes)).map_err(|why| no_answer(why.into()))?;
    Ok(bytes)
}

/// As an error of the system's, which tells whether the server was silent.
fn no_answer(why: ureq::Error) -> io::Error {
    match why {
        ureq::Error::Timeout(_) => io::Error::new(io::ErrorKind::TimedOut, why),
        _ => io::Error::other(why),
    }
}

/// Whether `source` is a URL of any kind, and not a path.
pub fn is_url(source: &str) -> bool {
    source.contains("://")
}

/// The path that `source` stands for, unless it is on the network.
pub fn path_on_disk(source: &str) -> Option<&str> {
    if is_url(source) {
        local_path(source)
    } else {
        Some(source)
    }
}

/// The path in a `file://` URL.
pub fn local_path(url: &str) -> Option<&str> {
    let path = url.strip_prefix("file://")?;
    Some(if cfg!(windows) {
        from_drive(path)
    } else {
        path
    })
}

/// Drops the slash that URLs put before a drive, as in `/C:/music`.
fn from_drive(path: &str) -> &str {
    match path.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &path[1..],
        _ => path,
    }
}

/// Lists `folder` below `top` on disk, with the files that are `wanted`.
/// Leaves out hidden files, and names that a playlist cannot hold: those with
/// line breaks or invalid Unicode.
pub fn read_folder(
    top: &Path,
    folder: &str,
    wanted: impl Fn(&Path) -> bool + Send + 'static,
) -> io::Result<Vec<Entry>> {
    let (path, folder) = (below(top, folder)?, folder.to_string());
    let entries = Drive::default().ask(PATIENCE, move |pulse| {
        let mut entries = vec![];
        for file in fs::read_dir(path)?.flatten() {
            pulse.beat()?;
            entries.extend(entry_of(&file, &folder, &wanted));
        }
        Ok(entries)
    });
    entries.map(sorted)
}

fn entry_of(file: &DirEntry, folder: &str, wanted: impl Fn(&Path) -> bool) -> Option<Entry> {
    let name = file.file_name().into_string().ok()?;
    if name.starts_with('.') || name.contains(['\n', '\r']) {
        return None;
    }
    // Follows links, which music folders often are.
    let path = file.path();
    let metadata = fs::metadata(&path).ok()?;
    let kind = if metadata.is_dir() {
        Kind::Folder
    } else if metadata.is_file() && wanted(&path) {
        Kind::Tune
    } else {
        return None;
    };
    Some(Entry::new(folder, &name, kind))
}

/// Where `path` is on disk, refusing any that would leave `top`.
fn below(top: &Path, path: &str) -> io::Result<PathBuf> {
    let stays = Path::new(path)
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if !stays {
        let why = format!("{path} is outside the folder");
        return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    }
    // Part by part, for the system's own separators.
    Ok(path
        .split('/')
        .filter(|part| !part.is_empty())
        .fold(top.to_path_buf(), |at, part| at.join(part)))
}

/// Folders first, then by name whatever the case.
pub fn sorted(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort_by_cached_key(|entry| (entry.kind, entry.name.to_lowercase()));
    entries
}

#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Instant;

    /// Far more than anything here takes, so that a hang is a failed test.
    pub const DEADLINE: Duration = Duration::from_secs(2);

    /// Calls `poll` until it is true.
    pub fn wait_until(mut poll: impl FnMut() -> bool) {
        let start = Instant::now();
        while !poll() {
            assert!(start.elapsed() < DEADLINE, "nothing happened");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Holds up everything called "stuck" until the test opens it.
    #[derive(Clone, Default)]
    pub struct Gate(
        Arc<(Mutex<bool>, Condvar)>,
        Arc<AtomicUsize>,
        Arc<AtomicUsize>,
    );

    impl Gate {
        /// Lets everyone through, now and later.
        pub fn open(&self) {
            *self.0.0.lock().unwrap() = true;
            self.0.1.notify_all();
        }

        /// Lets nobody through from now on.
        pub fn close(&self) {
            *self.0.0.lock().unwrap() = false;
        }

        /// How many have come so far, whether they are through or not.
        pub fn guests(&self) -> usize {
            self.1.load(Ordering::SeqCst)
        }

        /// How often a shelf was asked what it knows about a tune.
        pub fn lookups(&self) -> usize {
            self.2.load(Ordering::SeqCst)
        }

        /// Waits until that many have come.
        pub fn wait_for_guests(&self, count: usize) {
            wait_until(|| self.guests() >= count);
        }

        /// Waits if `name` is stuck.
        pub fn pass(&self, name: &str) {
            if name.contains("stuck") {
                self.1.fetch_add(1, Ordering::SeqCst);
                let (is_open, opened) = &*self.0;
                let guard = is_open.lock().unwrap();
                let _ = opened.wait_timeout_while(guard, DEADLINE, |is_open| !*is_open);
            }
        }
    }

    /// A collection in memory. Anything with "broken" in its name fails,
    /// "crash" panics, and each tune contains its own path. Names tell the rest: as in
    /// "long tune by me.mod".
    pub struct Shelf {
        name: &'static str,
        paths: Vec<&'static str>,
        has_index: bool,
        ready: AtomicBool,
        gate: Gate,
    }

    impl Shelf {
        /// How long each tune lasts, once there is an index.
        pub const LENGTH: Duration = Duration::from_secs(7);

        /// Without an index, so that it cannot be searched.
        pub fn plain(name: &'static str, paths: &[&'static str]) -> Box<dyn Collection> {
            Self::boxed(name, paths, false, &Gate::default())
        }

        /// Once prepared, it can be searched and marks its tunes with a `*`.
        pub fn with_index(name: &'static str, paths: &[&'static str]) -> Box<dyn Collection> {
            Self::boxed(name, paths, true, &Gate::default())
        }

        fn is_ready(&self) -> bool {
            self.ready.load(Ordering::SeqCst)
        }

        /// As [`with_index`](Self::with_index), with a `gate`.
        pub fn gated(
            name: &'static str,
            paths: &[&'static str],
            gate: &Gate,
        ) -> Box<dyn Collection> {
            Self::boxed(name, paths, true, gate)
        }

        fn boxed(
            name: &'static str,
            paths: &[&'static str],
            has_index: bool,
            gate: &Gate,
        ) -> Box<dyn Collection> {
            Box::new(Self {
                name,
                paths: paths.to_vec(),
                has_index,
                ready: AtomicBool::new(false),
                gate: gate.clone(),
            })
        }
    }

    fn check(name: &str) -> io::Result<()> {
        assert!(!name.contains("crash"), "crashes on purpose");
        match name.contains("broken") {
            true => Err(io::Error::other("broken")),
            false => Ok(()),
        }
    }

    impl Collection for Shelf {
        fn name(&self) -> &str {
            self.name
        }

        fn list(&self, folder: &str) -> io::Result<Vec<Entry>> {
            self.gate.pass(folder);
            check(folder)?;
            Ok(level(folder, self.paths.iter().copied()))
        }

        fn fetch(&self, path: &str) -> io::Result<Module> {
            self.gate.pass(path);
            check(path)?;
            if !self.paths.contains(&path) {
                return Err(io::ErrorKind::NotFound.into());
            }
            let source = format!("{}://{path}", self.name);
            Ok(Module::new(source, path.into()))
        }

        fn locate(&self, source: &str) -> Option<String> {
            let path = source.strip_prefix(self.name)?.strip_prefix("://")?;
            Some(path.to_string())
        }

        fn prepare(&self, _: bool) -> io::Result<()> {
            self.gate.pass(self.name);
            check(self.name)?;
            self.ready.store(self.has_index, Ordering::SeqCst);
            Ok(())
        }

        fn search(&self, query: &str) -> Option<Found> {
            let found = self.paths.iter().filter(|path| path.contains(query));
            let hits: Vec<_> = found.map(|path| Entry::at(path, Kind::Tune)).collect();
            self.is_ready().then(|| hits.into())
        }

        fn describe(&self, path: &str) -> Option<Details> {
            let name = Entry::at(path, Kind::Tune).name;
            let after = |mark| {
                let (_, rest) = name.split_once(mark)?;
                let ends = [" by ", " in ", "."].into_iter();
                let end = ends.filter_map(|it| rest.find(it)).min();
                Some(rest[..end.unwrap_or(rest.len())].to_string())
            };
            self.gate.2.fetch_add(1, Ordering::SeqCst);
            self.is_ready().then(|| Details {
                title: format!("{name}*"),
                author: after(" by "),
                album: after(" in "),
                format: after("."),
                lengths: vec![Self::LENGTH * if name.contains("long") { 2 } else { 1 }],
                ..Details::default()
            })
        }

        fn song_length(&self, _: &TuneInfo) -> Option<Duration> {
            self.is_ready().then_some(Self::LENGTH)
        }
    }

    /// What is right below `folder` of a [`Shelf`] with these `paths`.
    fn level<'a>(folder: &str, paths: impl Iterator<Item = &'a str>) -> Vec<Entry> {
        let below = |path: &'a str| match folder {
            "" => Some(path),
            _ => path.strip_prefix(folder)?.strip_prefix('/'),
        };
        let names: BTreeSet<_> = paths
            .filter_map(below)
            .map(|rest| match rest.split_once('/') {
                Some((name, _)) => (name, Kind::Folder),
                None => (rest, Kind::Tune),
            })
            .collect();
        let entries = names
            .into_iter()
            .map(|(name, kind)| Entry::new(folder, name, kind));
        sorted(entries.collect())
    }

    /// A folder of its own for each test, removed afterwards.
    pub struct TempFolder(PathBuf);

    impl Default for TempFolder {
        fn default() -> Self {
            Self::new()
        }
    }

    impl TempFolder {
        /// An empty one.
        pub fn new() -> Self {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let unique = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("crabsid-test-{}-{unique}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&path).unwrap();
            // macOS reaches its temporary folder through a link.
            let path = path.canonicalize().unwrap();
            // Windows marks such paths, and then takes no slashes in them.
            let path = path.to_string_lossy();
            Self(path.strip_prefix(r"\\?\").unwrap_or(&path).into())
        }

        /// Where it is.
        pub fn path(&self) -> &Path {
            &self.0
        }

        /// Writes `bytes` to `name`, making the folders it needs.
        pub fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(test)]
    /// A folder for [`collection_contract_tests`], full of copies of `tune`.
    pub fn music(tune: &[u8]) -> TempFolder {
        let folder = TempFolder::new();
        folder.write("MUSICIANS/b.sid", tune);
        folder.write("MUSICIANS/A.sid", tune);
        folder.write("MUSICIANS/Zed/deep.sid", [tune, b"deep"].concat());
        folder.write("MUSICIANS/.hidden.sid", tune);
        folder.write("MUSICIANS/notes.txt", "no music");
        folder
    }

    /// What every collection must do, whatever is behind it. `$open` makes one
    /// of a folder with copies of `$tune`.
    #[cfg(test)]
    macro_rules! collection_contract_tests {
        ($($name:ident: $tune:expr, $open:expr,)*) => {
            $(mod $name {
                use super::*;
                use $crate::collection::testing::music;
                use $crate::collection::{Entry, Kind, fetch};

                #[test]
                fn lists_folders_first_then_tunes() {
                    let folder = music($tune);
                    let entries = $open(&folder).list("MUSICIANS").unwrap();
                    let expected = [
                        ("MUSICIANS/Zed", "Zed", Kind::Folder),
                        ("MUSICIANS/A.sid", "A.sid", Kind::Tune),
                        ("MUSICIANS/b.sid", "b.sid", Kind::Tune),
                    ];
                    let expected = expected.map(|(path, name, kind)| Entry {
                        path: path.into(),
                        name: name.into(),
                        kind,
                    });
                    assert_eq!(entries, expected);
                }

                #[test]
                fn top_leads_to_the_tunes() {
                    let folder = music($tune);
                    let collection = $open(&folder);
                    let top = collection.list("").unwrap();
                    let musicians = top.iter().find(|entry| entry.name == "MUSICIANS").unwrap();
                    assert_eq!(collection.list(&musicians.path).unwrap().len(), 3);
                }

                // Invariant: a tune's source loads the same tune again.
                #[test]
                fn source_leads_back_to_the_tune() {
                    let folder = music($tune);
                    let collections = [Box::from($open(&folder)) as Box<dyn Collection>];
                    let path = "MUSICIANS/Zed/deep.sid";
                    let tune = collections[0].fetch(path).unwrap();
                    assert!(tune.bytes.ends_with(b"deep"));
                    assert_eq!(collections[0].locate(&tune.source).as_deref(), Some(path));
                    for collections in [&collections[..], &[]] {
                        let again = fetch(collections, &tune.source).unwrap();
                        assert_eq!((again.source, again.bytes), (tune.source.clone(), tune.bytes.clone()));
                    }
                }

                #[test]
                fn missing_things_are_errors() {
                    let folder = music($tune);
                    let collection = $open(&folder);
                    assert!(collection.list("GAMES/none").is_err());
                    assert!(collection.fetch("GAMES/none.sid").is_err());
                    assert_eq!(collection.locate("https://example.com/tune.sid"), None);
                }
            })*
        };
    }
    #[cfg(test)]
    pub(crate) use collection_contract_tests;
}

#[cfg(test)]
mod tests {
    use super::testing::TempFolder;
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Instant;

    // Playlists name files outside every collection.
    #[test]
    fn drives_lose_the_slash_of_a_url() {
        for (path, expected) in [
            ("/C:/HVSC", "C:/HVSC"),
            ("C:/HVSC", "C:/HVSC"),
            ("/music", "/music"),
            ("//server/music", "//server/music"),
        ] {
            assert_eq!(from_drive(path), expected);
        }
    }

    #[test]
    fn url_of_a_folder_leads_to_it() {
        let folder = TempFolder::new();
        folder.write("tune", "x");
        let path = folder.path().to_str().unwrap().replace('\\', "/");
        // Two slashes, and a third that the path has already, except on Windows.
        let url = format!("file:///{}/tune", path.trim_start_matches('/'));
        assert_eq!(read(&url).unwrap(), b"x");
    }

    #[test]
    fn unclaimed_files_are_read_directly() {
        let folder = TempFolder::new();
        folder.write("notes.txt", "no music");
        let path = folder.path().join("notes.txt");
        let module = fetch(&[], path.to_str().unwrap()).unwrap();
        assert_eq!(module.bytes, b"no music");
    }

    /// Serves a file with a byte every `pause`, but only as many as `sent`.
    fn slow_server(pause: Duration, sent: usize) -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let _ = client.read(&mut [0; 4096]);
            let head = "HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n";
            let _ = client.write_all(head.as_bytes());
            for _ in 0..sent {
                std::thread::sleep(pause);
                let _ = client.write_all(b"x");
            }
            // Says no more, until the other side hangs up.
            let _ = client.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = client.read(&mut [0]);
        });
        url
    }

    const SHORT: Duration = Duration::from_millis(300);

    // Invariant: a server that stalls is given up.
    #[test]
    fn stalled_download_is_an_error() {
        let start = Instant::now();
        let why = download(&slow_server(Duration::ZERO, 4), SHORT).unwrap_err();
        assert_eq!(why.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn slow_download_completes() {
        let pause = SHORT / 5;
        assert_eq!(
            download(&slow_server(pause, 8), SHORT).unwrap(),
            b"xxxxxxxx"
        );
    }
}
