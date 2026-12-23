// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The seam between places that hold music and the rest of the program.
//! Callers see only [`Collection`], so a new archive never reaches the UI.

mod cache;
mod hvsc;
mod local;

use crate::engine::{Module, TuneInfo};
use cache::Cache;
use hvsc::Hvsc;
use local::LocalFiles;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use std::{fs, iter};

pub use hvsc::DEFAULT_URL as DEFAULT_HVSC_URL;

/// Somewhere music is kept, as a tree of folders.
///
/// Paths are relative to the top, `/`-separated, without a `/` at either end;
/// the top itself is `""`.
pub trait Collection {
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
    fn prepare(&mut self, _refresh: bool) -> io::Result<()> {
        Ok(())
    }

    /// Tunes matching `query`, or `None` without an index to search.
    fn search(&self, _query: &str) -> Option<Vec<Entry>> {
        None
    }

    /// How to show `entry`, with whatever the index adds to its name.
    fn label(&self, entry: &Entry) -> String {
        entry.name.clone()
    }

    /// How long the current subsong lasts, wherever the tune came from.
    fn song_length(&self, _tune: &TuneInfo) -> Option<Duration> {
        None
    }
}

/// Something in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub kind: Kind,
}

/// What an [`Entry`] is. The order is the one for browsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Folder,
    Tune,
}

impl Entry {
    /// The way into the collection called `name`.
    pub fn top(name: &str) -> Self {
        Self {
            path: String::new(),
            name: name.to_string(),
            kind: Kind::Folder,
        }
    }

    fn new(folder: &str, name: &str, kind: Kind) -> Self {
        let path = match folder {
            "" => name.to_string(),
            _ => format!("{folder}/{name}"),
        };
        Self {
            path,
            name: name.to_string(),
            kind,
        }
    }

    /// The tune at `path`, for an index that knows only that.
    fn tune(path: &str) -> Self {
        Self {
            path: path.to_string(),
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            kind: Kind::Tune,
        }
    }
}

/// Every collection there is, for the current user.
pub fn all(hvsc_url: &str) -> Vec<Box<dyn Collection>> {
    let caches = dirs::cache_dir().map(|folder| folder.join("crabsid"));
    if let Some(folder) = &caches {
        hvsc::remove_outdated_cache(folder);
    }
    let cache = Cache::new(caches.map(|folder| folder.join("hvsc")));
    let hvsc: Box<dyn Collection> = Box::new(Hvsc::new(hvsc_url, cache));
    let local = dirs::home_dir().map(|home| Box::new(LocalFiles::new(home)) as _);
    iter::once(hvsc).chain(local).collect()
}

/// Loads the tune a playlist or the user names, from the collection it belongs
/// to or else straight from the URL or file.
pub fn fetch(collections: &[Box<dyn Collection>], source: &str) -> io::Result<Module> {
    let found = collections
        .iter()
        .find_map(|collection| Some((collection, collection.locate(source)?)));
    match found {
        Some((collection, path)) => collection.fetch(&path),
        None => Ok(Module {
            source: source.to_string(),
            bytes: read(source)?,
        }),
    }
}

/// The contents of a URL or a file.
fn read(source: &str) -> io::Result<Vec<u8>> {
    if !is_url(source) {
        return fs::read(source);
    }
    if let Some(path) = local_path(source) {
        return fs::read(path);
    }
    let response = ureq::get(source).call().map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    response.into_body().into_reader().read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Whether `source` is a URL of any kind, and not a path.
pub fn is_url(source: &str) -> bool {
    source.contains("://")
}

/// The path in a `file://` URL.
fn local_path(url: &str) -> Option<&str> {
    url.strip_prefix("file://")
}

/// Lists `folder` below `top` on disk, with the files that are `wanted`.
/// Leaves out hidden files, and names that a playlist cannot hold: those with
/// line breaks or invalid Unicode.
fn read_folder(top: &Path, folder: &str, wanted: impl Fn(&Path) -> bool) -> io::Result<Vec<Entry>> {
    let entries = fs::read_dir(below(top, folder)?)?
        .flatten()
        .filter_map(|file| {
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
        })
        .collect();
    Ok(sorted(entries))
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
fn sorted(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort_by_cached_key(|entry| (entry.kind, entry.name.to_lowercase()));
    entries
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The smallest file that an engine will open.
    pub const TUNE: &[u8] = &{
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

    /// A collection in memory. Anything with "broken" in its name fails, and
    /// each tune contains its own path.
    pub struct Shelf {
        name: &'static str,
        paths: Vec<&'static str>,
        has_index: bool,
        ready: bool,
    }

    impl Shelf {
        pub const LENGTH: Duration = Duration::from_secs(7);

        pub fn plain(name: &'static str, paths: &[&'static str]) -> Box<dyn Collection> {
            Self::boxed(name, paths, false)
        }

        /// Once prepared, it can be searched and marks its tunes with a `*`.
        pub fn with_index(name: &'static str, paths: &[&'static str]) -> Box<dyn Collection> {
            Self::boxed(name, paths, true)
        }

        fn boxed(
            name: &'static str,
            paths: &[&'static str],
            has_index: bool,
        ) -> Box<dyn Collection> {
            Box::new(Self {
                name,
                paths: paths.to_vec(),
                has_index,
                ready: false,
            })
        }
    }

    fn check(name: &str) -> io::Result<()> {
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
            check(folder)?;
            let below = |path: &&'static str| match folder {
                "" => Some(*path),
                _ => path.strip_prefix(folder)?.strip_prefix('/'),
            };
            let entry = |rest: &str| match rest.split_once('/') {
                Some((name, _)) => (name.to_string(), Kind::Folder),
                None => (rest.to_string(), Kind::Tune),
            };
            let names: BTreeSet<_> = self.paths.iter().filter_map(below).map(entry).collect();
            let entries = names
                .iter()
                .map(|(name, kind)| Entry::new(folder, name, *kind));
            Ok(sorted(entries.collect()))
        }

        fn fetch(&self, path: &str) -> io::Result<Module> {
            check(path)?;
            if !self.paths.contains(&path) {
                return Err(io::ErrorKind::NotFound.into());
            }
            Ok(Module {
                source: format!("{}://{path}", self.name),
                bytes: path.into(),
            })
        }

        fn locate(&self, source: &str) -> Option<String> {
            let path = source.strip_prefix(self.name)?.strip_prefix("://")?;
            Some(path.to_string())
        }

        fn prepare(&mut self, _: bool) -> io::Result<()> {
            check(self.name)?;
            self.ready = self.has_index;
            Ok(())
        }

        fn search(&self, query: &str) -> Option<Vec<Entry>> {
            let found = self.paths.iter().filter(|path| path.contains(query));
            self.ready
                .then(|| found.map(|path| Entry::tune(path)).collect())
        }

        fn label(&self, entry: &Entry) -> String {
            let marked = self.ready && entry.kind == Kind::Tune;
            format!("{}{}", entry.name, if marked { "*" } else { "" })
        }

        fn song_length(&self, _: &TuneInfo) -> Option<Duration> {
            self.ready.then_some(Self::LENGTH)
        }
    }

    /// A folder of its own for each test, removed afterwards.
    pub struct TempFolder(PathBuf);

    impl TempFolder {
        pub fn new() -> Self {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let unique = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("crabsid-test-{}-{unique}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&path).unwrap();
            // macOS reaches its temporary folder through a link.
            Self(path.canonicalize().unwrap())
        }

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
}

#[cfg(test)]
mod tests {
    use super::testing::{TUNE, TempFolder};
    use super::*;

    fn music() -> TempFolder {
        let folder = TempFolder::new();
        folder.write("MUSICIANS/b.sid", TUNE);
        folder.write("MUSICIANS/A.sid", TUNE);
        folder.write("MUSICIANS/Zed/deep.sid", [TUNE, b"deep"].concat());
        folder.write("MUSICIANS/.hidden.sid", TUNE);
        folder.write("MUSICIANS/notes.txt", "no music");
        folder
    }

    fn local_hvsc(folder: &TempFolder) -> Box<dyn Collection> {
        let url = format!("file://{}", folder.path().display());
        Box::new(Hvsc::new(&url, Cache::new(None)))
    }

    fn local_files(folder: &TempFolder) -> Box<dyn Collection> {
        Box::new(LocalFiles::new(folder.path().to_path_buf()))
    }

    /// What every collection must do, whatever is behind it.
    macro_rules! contract_tests {
        ($($name:ident: $open:expr,)*) => {
            $(mod $name {
                use super::*;

                #[test]
                fn lists_folders_first_then_tunes() {
                    let folder = music();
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
                    let folder = music();
                    let collection = $open(&folder);
                    let top = collection.list("").unwrap();
                    let musicians = top.iter().find(|entry| entry.name == "MUSICIANS").unwrap();
                    assert_eq!(collection.list(&musicians.path).unwrap().len(), 3);
                }

                // Invariant: a tune's source loads the same tune again.
                #[test]
                fn source_leads_back_to_the_tune() {
                    let folder = music();
                    let collections = [$open(&folder)];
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
                    let folder = music();
                    let collection = $open(&folder);
                    assert!(collection.list("GAMES/none").is_err());
                    assert!(collection.fetch("GAMES/none.sid").is_err());
                    assert_eq!(collection.locate("https://example.com/tune.sid"), None);
                }
            })*
        };
    }

    contract_tests! {
        hvsc_on_disk: local_hvsc,
        files_on_disk: local_files,
    }

    // Playlists name files outside every collection.
    #[test]
    fn unclaimed_files_are_read_directly() {
        let folder = music();
        let path = folder.path().join("MUSICIANS/notes.txt");
        let module = fetch(&[], path.to_str().unwrap()).unwrap();
        assert_eq!(module.bytes, b"no music");
    }
}
