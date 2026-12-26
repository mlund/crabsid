// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What earlier versions kept of Modland: each file by itself, under its path on the
//! server. Users may have no network to download it all again.

use crate::collection::{Cache, wait};
use retro_catalog::address::decode;
use retro_catalog::{Catalog, Host, Listing, Query, Source, SourceId};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::io;

const LIST: &str = "allmods.zip";
const FILES: &str = "pub/modules/";

/// Turns what the `cache` has in the old form into the new one, for Modland at `root`.
/// Nothing old goes before all of it is stored.
pub fn convert(cache: &Cache, root: &str) {
    if !cache.has(LIST) {
        return;
    }
    let old = OldCache::new(cache, root);
    if old.convert().is_ok() && !old.has_failed.get() {
        old.remove();
    }
}

/// Stands in for the server, so that the catalog makes of the old files what it would of
/// new ones: tunes with all they need, or none.
struct OldCache<'a> {
    cache: &'a Cache,
    root: &'a str,
    /// Tells what is there in the new form already, and still good.
    new: Catalog<NewCache<'a>>,
    modland: SourceId,
    /// The list in its new form, stored last.
    list: RefCell<Option<Vec<u8>>>,
    /// The old files that were read.
    used: RefCell<BTreeSet<String>>,
    /// Whether something could not be stored.
    has_failed: Cell<bool>,
}

impl<'a> OldCache<'a> {
    fn new(cache: &'a Cache, root: &'a str) -> Self {
        let mut new = Catalog::new(NewCache(cache));
        let modland = new.add(Source::modland(root));
        Self {
            cache,
            root,
            new,
            modland,
            list: RefCell::default(),
            used: RefCell::default(),
            has_failed: Cell::new(false),
        }
    }

    fn convert(&self) -> io::Result<()> {
        let mut catalog = Catalog::new(self);
        let modland = catalog.add(Source::modland(self.root));
        wait(catalog.prepare(&modland, false))?;
        for path in self.tunes(&catalog, &modland) {
            // Those without all of their files did not play offline before, either.
            let _ = catalog
                .at(&modland, &path)
                .map(|id| wait(catalog.load(&id)));
        }
        // Some may be older than the list, but nobody knows which. After a refresh all
        // count as old: they play, but are renewed if there is a network.
        wait(catalog.prepare(&modland, true))?;
        self.store_list();
        Ok(())
    }

    /// The paths of all tunes that are here.
    fn tunes(&self, catalog: &Catalog<&Self>, modland: &SourceId) -> Vec<String> {
        let found = catalog.search(&Query::new(""), usize::MAX);
        let tunes = found.into_iter().flat_map(|found| found.tunes);
        let places = tunes.flat_map(|tune| tune.locations);
        let paths = places.filter(|it| it.source == *modland).map(|it| it.path);
        paths
            .filter(|path| self.cache.has(&format!("{FILES}{path}")))
            .collect()
    }

    fn store_list(&self) {
        let list = self.list.take();
        // One that is there in the new form is newer.
        let needed = list.filter(|_| wait(self.new.prepare(&self.modland, false)).is_err());
        if let Some(list) = needed {
            self.store(&self.list_address(), &list);
        }
    }

    /// Whether the tune is there in the new form, and so newer. Damaged ones don't count,
    /// as the old files go.
    fn has_new(&self, address: &str) -> bool {
        let tune = self.new.find(address);
        tune.is_some_and(|id| wait(self.new.load(&id)).is_ok())
    }

    fn store(&self, address: &str, bytes: &[u8]) {
        if self.cache.keep(address, bytes).is_err() {
            self.has_failed.set(true);
        }
    }

    fn list_address(&self) -> String {
        format!("{}/{LIST}", self.root)
    }

    /// The list goes last, as without it nobody would look for the others.
    fn remove(&self) {
        let used = self.used.take();
        let files = used.iter().filter(|path| *path != LIST);
        files.for_each(|path| self.cache.remove(path));
        self.cache.remove(LIST);
    }
}

impl Host for &OldCache<'_> {
    async fn download(&self, address: &str) -> io::Result<Vec<u8>> {
        let path = address.strip_prefix(self.root);
        let path = path.and_then(|path| decode(path.strip_prefix('/')?));
        let path = path.ok_or(io::ErrorKind::NotFound)?;
        let bytes = self.cache.kept(&path).ok_or(io::ErrorKind::NotFound)?;
        self.used.borrow_mut().insert(path);
        Ok(bytes)
    }

    async fn kept(&self, _: &str) -> Option<Vec<u8>> {
        None
    }

    async fn keep(&self, address: &str, bytes: &[u8]) -> io::Result<()> {
        if address == self.list_address() {
            self.list.replace(Some(bytes.to_vec()));
        } else if !self.has_new(address) {
            self.store(address, bytes);
        }
        Ok(())
    }

    async fn list(&self, _: &str) -> io::Result<Listing> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// What is kept in the new form, without a network.
struct NewCache<'a>(&'a Cache);

impl Host for NewCache<'_> {
    async fn download(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }

    async fn kept(&self, address: &str) -> Option<Vec<u8>> {
        self.0.kept(address)
    }

    async fn keep(&self, _: &str, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    async fn list(&self, _: &str) -> io::Result<Listing> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::TempFolder;
    use crate::collection::{Collection, fetch, open};
    use crate::platform::amiga::modland;
    use crate::platform::amiga::testing::listing;

    /// Nobody listens there.
    const OFFLINE: &str = "http://127.0.0.1:1";
    const SONG: &str = "TFMX/Me/mdat.a b";
    const SAMPLES: &str = "TFMX/Me/smpl.a b";
    const OTHER: &str = "AHX/Me/c.ahx";
    const ALL: [(&str, &[u8]); 3] = [
        (SONG, b"old tune"),
        (SAMPLES, b"old wave"),
        (OTHER, b"other"),
    ];

    /// A cache as earlier versions left it, with a list of all files, but only `files`.
    fn old_cache(files: &[(&str, &[u8])]) -> (TempFolder, Cache) {
        let folder = TempFolder::new();
        let cache = Cache::new(Some(folder.path().join("modland")));
        fill(&cache, files);
        (folder, cache)
    }

    fn fill(cache: &Cache, files: &[(&str, &[u8])]) {
        cache.put(LIST, &listing(&ALL));
        for (path, bytes) in files {
            cache.put(&format!("{FILES}{path}"), bytes);
        }
    }

    /// Modland at `root`, as after a start.
    fn start(root: &str, caches: &TempFolder) -> Box<dyn Collection> {
        open(vec![modland(root, Some(caches.path()))]).0.remove(0)
    }

    /// The tune and its samples, by what a playlist has of it.
    fn song(root: &str, caches: &TempFolder) -> io::Result<[Vec<u8>; 2]> {
        let address = format!("{root}/{FILES}TFMX/Me/mdat.a%20b");
        let module = fetch(&[start(root, caches)], &address)?;
        let siblings = module.siblings.unwrap();
        let samples = siblings.find("smpl.a b").unwrap().to_vec();
        Ok([module.bytes.to_vec(), samples])
    }

    const OLD: [&[u8]; 2] = [b"old tune", b"old wave"];

    #[test]
    fn old_tunes_play_offline_from_a_playlist() {
        let (caches, cache) = old_cache(&ALL);
        for _ in ["converted", "after a restart"] {
            assert_eq!(song(OFFLINE, &caches).unwrap(), OLD);
        }
        let collection = start(OFFLINE, &caches);
        assert_eq!(collection.fetch(OTHER).unwrap().bytes, b"other");
        assert_eq!(collection.search("").unwrap().hits.len(), 2);
        // Nothing takes space twice.
        for path in [LIST, "pub/modules/TFMX/Me/smpl.a b"] {
            assert!(!cache.has(path), "{path}");
        }
    }

    #[test]
    fn tunes_without_their_samples_are_no_tunes() {
        let (caches, _) = old_cache(&ALL[..1]);
        assert!(song(OFFLINE, &caches).is_err());
    }

    // Invariant: nothing old goes before all of it is stored.
    #[test]
    fn old_files_stay_if_the_new_ones_cannot_be_stored() {
        let (caches, cache) = old_cache(&ALL);
        // A folder is in the way.
        let taken = cache.section(&format!("{OFFLINE}/{FILES}AHX/Me/c.ahx"));
        taken.put("x", b"");
        start(OFFLINE, &caches);
        for path in [SONG, SAMPLES, OTHER] {
            assert!(cache.has(&format!("{FILES}{path}")), "{path}");
        }
        assert!(cache.has(LIST));
        assert_eq!(song(OFFLINE, &caches).unwrap(), OLD);
    }

    // As when an earlier version ran again.
    #[test]
    fn newer_tunes_stay() {
        let (caches, cache) = old_cache(&ALL);
        start(OFFLINE, &caches);
        fill(&cache, &[(SONG, b"odd tune"), (SAMPLES, b"odd wave")]);
        assert_eq!(song(OFFLINE, &caches).unwrap(), OLD);
        assert!(!cache.has(LIST));
    }

    /// Cuts what is kept for `address`, as a failing disk may.
    fn cut(cache: &Cache, address: &str) {
        let bytes = cache.kept(address).unwrap();
        cache.put(address, &bytes[..bytes.len() / 2]);
    }

    // Invariant: nothing old goes unless there is something new that plays.
    #[test]
    fn damaged_new_files_are_replaced() {
        let song_address = format!("{OFFLINE}/{FILES}{SONG}");
        let list_address = format!("{OFFLINE}/{LIST}");
        for damaged in [
            &[&song_address][..],
            &[&list_address],
            &[&song_address, &list_address],
        ] {
            let (caches, cache) = old_cache(&ALL);
            start(OFFLINE, &caches);
            damaged.iter().for_each(|address| cut(&cache, address));
            fill(&cache, &ALL);
            for _ in ["converted", "after a restart"] {
                assert_eq!(song(OFFLINE, &caches).unwrap(), OLD, "{damaged:?}");
                let collection = start(OFFLINE, &caches);
                collection.prepare(false).unwrap();
            }
            assert!(!cache.has(LIST));
        }
    }

    // Some old files were kept before the list, and may have been corrected since.
    #[test]
    fn old_tunes_are_renewed_when_there_is_a_network() {
        let server = TempFolder::new();
        server.write("pub/modules/AHX/Me/c.ahx", "newer");
        let (caches, _) = old_cache(&ALL);
        let root = format!("file://{}", server.path().display());
        let tune = start(&root, &caches).fetch(OTHER).unwrap();
        assert_eq!(tune.bytes, b"newer");
    }

    #[test]
    fn damaged_lists_lose_nothing() {
        let (caches, cache) = old_cache(&ALL);
        cache.put(LIST, b"damaged");
        start(OFFLINE, &caches);
        assert!(cache.has("pub/modules/AHX/Me/c.ahx"));
    }
}
