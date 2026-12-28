// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Downloads kept on disk, for any collection that has to fetch its files.

use md5::{Digest, Md5};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, io};

/// Extension of a file still being written.
const PARTIAL: &str = "partial";

/// Downloaded files, exactly as they came.
///
/// Problems with the disk are no errors where the file can be downloaded again.
#[derive(Clone)]
pub struct Cache {
    /// Where to keep files; without it, nothing is kept.
    folder: Option<PathBuf>,
    /// Left out of the names of files.
    root: String,
}

impl Cache {
    /// A cache in `folder`, which is made when first needed.
    pub const fn new(folder: Option<PathBuf>) -> Self {
        let root = String::new();
        Self { folder, root }
    }

    /// The same, for a cache that knows addresses below `root` only by the rest of them,
    /// so that nothing in it is lost.
    pub fn below(self, root: &str) -> Self {
        let root = format!("{root}/");
        Self { root, ..self }
    }

    /// A part of its own for `name`.
    pub fn section(&self, name: &str) -> Self {
        Self::new(self.path(name))
    }

    /// The contents of `url`, if they are here.
    pub fn kept(&self, url: &str) -> Option<Vec<u8>> {
        fs::read(self.path(url)?).ok()
    }

    /// Whether there is anything for `url`.
    pub fn has(&self, url: &str) -> bool {
        self.path(url).is_some_and(|path| path.is_file())
    }

    /// Forgets the contents of `url`.
    pub fn remove(&self, url: &str) {
        // Only a loss of space.
        let _ = self.path(url).map(fs::remove_file);
    }

    /// Keeps `bytes` as the contents of `url`.
    pub fn put(&self, url: &str, bytes: &[u8]) {
        // Only a loss of speed: the next start downloads again.
        let _ = self.keep(url, bytes);
    }

    /// As [`put`](Self::put), for what cannot be had again.
    ///
    /// # Errors
    /// If there is a folder, but it does not have `bytes` now.
    pub fn keep(&self, url: &str, bytes: &[u8]) -> io::Result<()> {
        self.path(url).map_or(Ok(()), |path| store(&path, bytes))
    }

    /// Named by a hash, so that no server can choose a path on this disk, and
    /// URLs that differ only in case do not collide.
    fn path(&self, url: &str) -> Option<PathBuf> {
        let name = url.strip_prefix(&self.root).unwrap_or(url);
        let name = format!("{:x}", Md5::digest(name));
        self.folder.as_ref().map(|folder| folder.join(name))
    }
}

/// Writes beside `path` first, as quitting halfway would otherwise leave a cut
/// file that is trusted from then on.
fn store(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let partial = partial(path);
    let result = fs::write(&partial, bytes).and_then(|()| fs::rename(&partial, path));
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

/// A name of its own each time, as the same file may be downloaded twice at once,
/// by this process or another.
fn partial(path: &Path) -> PathBuf {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let unique = COUNT.fetch_add(1, Ordering::Relaxed);
    path.with_extension(format!("{PARTIAL}-{}-{unique}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::TempFolder;

    const URL: &str = "https://example.com/a/tune.sid";
    /// Neither UTF-8 nor free of zeros, so any text conversion shows.
    const BYTES: &[u8] = &[0xE9, 0x00, 0xFF, b'\r', b'\n'];

    fn cache_in(folder: &TempFolder) -> Cache {
        Cache::new(Some(folder.path().join("made/on/demand")))
    }

    // Invariant: what comes out is exactly what went in.
    #[test]
    fn files_stay_across_restarts() {
        let folder = TempFolder::new();
        assert_eq!(cache_in(&folder).kept(URL), None);
        cache_in(&folder).put(URL, BYTES);
        assert_eq!(cache_in(&folder).kept(URL).as_deref(), Some(BYTES));
    }

    // Invariant: what an earlier version kept is found, and the other way around.
    #[test]
    fn addresses_below_a_root_go_by_the_rest() {
        const ROOT: &str = "ftp://example.com/music";
        let folder = TempFolder::new();
        let (old, new) = (cache_in(&folder), cache_in(&folder).below(ROOT));
        old.put("Game/a.lha", BYTES);
        let address = format!("{ROOT}/Game/a.lha");
        assert_eq!(new.kept(&address).as_deref(), Some(BYTES));
        new.put(&address, b"new");
        assert_eq!(old.kept("Game/a.lha").as_deref(), Some(&b"new"[..]));
        // Of somewhere else.
        for other in ["ftp://example.com/musical/a", "ftp://example.com/music"] {
            new.put(other, b"other");
            assert_eq!(old.kept(other).as_deref(), Some(&b"other"[..]));
        }
    }

    #[test]
    fn urls_differing_only_in_case_stay_apart() {
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        cache.put(URL, BYTES);
        cache.put(&URL.to_uppercase(), b"other");
        assert_eq!(cache.kept(URL).as_deref(), Some(BYTES));
    }

    // Invariant: a cached file is complete or absent.
    #[test]
    fn interrupted_write_is_not_mistaken_for_the_file() {
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        let path = cache.path(URL).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(partial(&path), &BYTES[..1]).unwrap();
        assert_eq!(cache.kept(URL), None);
    }

    // Invariant: kept files are whole, even if several downloads end at once.
    #[test]
    fn simultaneous_downloads_do_not_mix() {
        const LENGTHS: [usize; 4] = [1 << 20, 3 << 19, 1 << 19, 1];
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        for _ in 0..20 {
            std::thread::scope(|scope| {
                for (letter, length) in (b'a'..).zip(LENGTHS) {
                    let cache = &cache;
                    scope.spawn(move || cache.put(URL, &vec![letter; length]));
                }
            });
            let kept = fs::read(cache.path(URL).unwrap()).unwrap();
            let expected = LENGTHS[usize::from(kept[0] - b'a')];
            assert!(kept.len() == expected && kept.iter().all(|byte| *byte == kept[0]));
        }
    }

    #[test]
    fn failed_writes_leave_nothing_behind() {
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        // In the way, so that the last step fails.
        fs::create_dir_all(cache.path(URL).unwrap().join("x")).unwrap();
        cache.put(URL, BYTES);
        let left = fs::read_dir(cache.path(URL).unwrap().parent().unwrap()).unwrap();
        assert_eq!(left.count(), 1);
    }

    macro_rules! no_disk_tests {
        ($($name:ident: $cache:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let folder = TempFolder::new();
                    fs::write(folder.path().join("file"), "").unwrap();
                    let cache: Cache = $cache(&folder);
                    cache.put(URL, BYTES);
                    assert_eq!(cache.kept(URL), None);
                }
            )*
        };
    }

    // Without a usable folder, nothing is kept, and nobody has to care.
    no_disk_tests! {
        without_a_folder: |_| Cache::new(None),
        with_an_unusable_folder: |folder: &TempFolder| Cache::new(Some(folder.path().join("file/below"))),
    }
}
