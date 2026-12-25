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
/// Problems with the disk are never errors: the file is downloaded again.
pub struct Cache {
    /// Where to keep files; without it, nothing is kept.
    folder: Option<PathBuf>,
}

impl Cache {
    /// A cache in `folder`, which is made when first needed.
    pub const fn new(folder: Option<PathBuf>) -> Self {
        Self { folder }
    }

    /// A part of its own for `name`, which can be cleared separately.
    pub fn section(&self, name: &str) -> Self {
        Self::new(self.path(name))
    }

    /// What `parse` makes of the contents of `url`, using `download` only if
    /// they are not here yet, or damaged. Nothing that `parse` refuses is kept:
    /// servers may answer with something else, such as a login page.
    pub fn get<T>(
        &self,
        url: &str,
        download: impl FnOnce() -> io::Result<Vec<u8>>,
        parse: impl Fn(&[u8]) -> io::Result<T>,
    ) -> io::Result<T> {
        let kept = self.path(url).and_then(|path| fs::read(path).ok());
        if let Some(parsed) = kept.and_then(|bytes| parse(&bytes).ok()) {
            return Ok(parsed);
        }
        let bytes = download()?;
        let parsed = parse(&bytes)?;
        self.put(url, &bytes);
        Ok(parsed)
    }

    /// Keeps `bytes` as the contents of `url`.
    pub fn put(&self, url: &str, bytes: &[u8]) {
        if let Some(path) = self.path(url) {
            // Only a loss of speed: the next start downloads again.
            let _ = store(&path, bytes);
        }
    }

    /// Whether `url` has been here since before `other` came.
    #[allow(dead_code, reason = "not every collection renews files one by one")]
    pub fn is_older(&self, url: &str, other: &str) -> bool {
        let kept_at = |url| fs::metadata(self.path(url)?).ok()?.modified().ok();
        matches!((kept_at(url), kept_at(other)), (Some(at), Some(other)) if at < other)
    }

    /// Keeps `files`, given with their URLs, and forgets everything else. They are
    /// safe on disk first, as the program may end at any time.
    pub fn renew(&self, files: &[(&str, &[u8])]) {
        for (url, bytes) in files {
            self.put(url, bytes);
        }
        let kept: Vec<_> = files.iter().filter_map(|(url, _)| self.path(url)).collect();
        self.clear_except(&kept);
    }

    fn clear_except(&self, kept: &[PathBuf]) {
        let Some(files) = self
            .folder
            .as_ref()
            .and_then(|path| fs::read_dir(path).ok())
        else {
            return;
        };
        for path in files
            .flatten()
            .map(|file| file.path())
            .filter(|path| is_ours(path) && !is_being_written(path) && !kept.contains(path))
        {
            let _ = fs::remove_file(path);
        }
    }

    /// Named by a hash, so that no server can choose a path on this disk, and
    /// URLs that differ only in case do not collide.
    fn path(&self, url: &str) -> Option<PathBuf> {
        let name = format!("{:x}", Md5::digest(url));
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
    path.with_extension(format!("{}{unique}", own_partial()))
}

/// Whether another thread is at it, which would lose its download.
fn is_being_written(path: &Path) -> bool {
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    extension.starts_with(&own_partial())
}

/// How the extensions of this process's partial files start.
fn own_partial() -> String {
    format!("{PARTIAL}-{}-", std::process::id())
}

/// Whether [`Cache`] made this file; anything else in the folder is left alone.
fn is_ours(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let (hash, extension) = name.split_once('.').unwrap_or((&name, PARTIAL));
    hash.len() == 2 * Md5::output_size()
        && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        && extension.starts_with(PARTIAL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::TempFolder;
    use std::cell::Cell;

    const URL: &str = "https://example.com/a/tune.sid";
    /// Neither UTF-8 nor free of zeros, so any text conversion shows.
    const BYTES: &[u8] = &[0xE9, 0x00, 0xFF, b'\r', b'\n'];

    /// Gets `url`, and says whether that took a download.
    fn get(cache: &Cache, url: &str, bytes: &[u8]) -> (Vec<u8>, bool) {
        let downloaded = Cell::new(false);
        let download = || {
            downloaded.set(true);
            Ok(bytes.to_vec())
        };
        let got = cache.get(url, download, whole);
        (got.unwrap(), downloaded.get())
    }

    /// Refuses only empty files.
    fn whole(bytes: &[u8]) -> io::Result<Vec<u8>> {
        match bytes {
            b"" => Err(io::Error::other("empty")),
            _ => Ok(bytes.to_vec()),
        }
    }

    fn cache_in(folder: &TempFolder) -> Cache {
        Cache::new(Some(folder.path().join("made/on/demand")))
    }

    // Invariant: what comes out is exactly what went in.
    #[test]
    fn second_get_needs_no_download() {
        let folder = TempFolder::new();
        assert_eq!(get(&cache_in(&folder), URL, BYTES), (BYTES.to_vec(), true));
        // A new cache, as after a restart.
        assert_eq!(
            get(&cache_in(&folder), URL, b"new"),
            (BYTES.to_vec(), false)
        );
    }

    #[test]
    fn urls_differing_only_in_case_stay_apart() {
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        get(&cache, URL, BYTES);
        let other = URL.to_uppercase();
        assert_eq!(get(&cache, &other, b"other"), (b"other".to_vec(), true));
        assert_eq!(get(&cache, URL, b"new"), (BYTES.to_vec(), false));
    }

    // Invariant: a failed download is never cached.
    #[test]
    fn failed_download_is_tried_again() {
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        assert!(
            cache
                .get(URL, || Err(io::Error::other("offline")), whole)
                .is_err()
        );
        assert_eq!(get(&cache, URL, BYTES), (BYTES.to_vec(), true));
    }

    // Invariant: a file that cannot be used is never kept, nor trusted.
    #[test]
    fn unusable_files_are_downloaded_again() {
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        assert!(cache.get(URL, || Ok(vec![]), whole).is_err());
        assert_eq!(get(&cache, URL, BYTES), (BYTES.to_vec(), true));
        fs::write(cache.path(URL).unwrap(), "").unwrap();
        assert_eq!(get(&cache, URL, BYTES), (BYTES.to_vec(), true));
        assert_eq!(get(&cache, URL, b"new"), (BYTES.to_vec(), false));
    }

    // Invariant: a cached file is complete or absent.
    #[test]
    fn interrupted_write_is_not_mistaken_for_the_file() {
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        let path = cache.path(URL).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(partial(&path), &BYTES[..1]).unwrap();
        assert_eq!(get(&cache, URL, BYTES), (BYTES.to_vec(), true));
        assert_eq!(get(&cache, URL, b"new"), (BYTES.to_vec(), false));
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
    fn renewing_forgets_downloads_but_nothing_else() {
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        cache.renew(&[]);
        get(&cache, URL, BYTES);
        let path = cache.path(URL).unwrap();
        let long_word = "z".repeat(32);
        let strangers = ["notes.txt", "cafe", &long_word].map(|name| path.with_file_name(name));
        let strangers = [&strangers[..], &[path.with_extension("txt")]].concat();
        for stranger in &strangers {
            fs::write(stranger, "mine").unwrap();
        }
        let left_by_a_crash = path.with_extension("partial-0-0");
        let being_written = partial(&path);
        for half in [&left_by_a_crash, &being_written] {
            fs::write(half, "half").unwrap();
        }
        cache.renew(&[]);
        assert!(strangers.iter().all(|stranger| stranger.exists()));
        assert!(!left_by_a_crash.exists() && being_written.exists());
        assert_eq!(get(&cache, URL, b"new"), (b"new".to_vec(), true));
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

    #[test]
    fn renewing_keeps_what_is_new() {
        let folder = TempFolder::new();
        let cache = cache_in(&folder);
        get(&cache, "old", BYTES);
        cache.renew(&[(URL, b"new")]);
        assert_eq!(get(&cache, URL, BYTES), (b"new".to_vec(), false));
        assert_eq!(get(&cache, "old", b"newer"), (b"newer".to_vec(), true));
    }

    macro_rules! no_disk_tests {
        ($($name:ident: $cache:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let folder = TempFolder::new();
                    fs::write(folder.path().join("file"), "").unwrap();
                    let cache: Cache = $cache(&folder);
                    for _ in 0..2 {
                        assert_eq!(get(&cache, URL, BYTES), (BYTES.to_vec(), true));
                    }
                    cache.renew(&[]);
                }
            )*
        };
    }

    // Without a usable folder, everything still loads.
    no_disk_tests! {
        without_a_folder: |_| Cache::new(None),
        with_an_unusable_folder: |folder: &TempFolder| Cache::new(Some(folder.path().join("file/below"))),
    }
}
