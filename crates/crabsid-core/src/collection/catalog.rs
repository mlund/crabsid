// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Collections that the catalog knows all about. Here they get disks and a network,
//! whatever they are.

use super::drive::Drive;
use super::walk::walk;
use super::{
    Archive, Cache, Collection, Details, Entry, Finder, Found, Gap, Hit, Kind, PATIENCE,
    path_on_disk, read,
};
use crate::engine::{Module, TuneInfo};
use retro_catalog::{Catalog, Folder, Host, Listing, Location, Query, SourceId, Tune, TuneId};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::task::Wake;
use std::task::{Context, Poll, Waker};
use std::thread::Thread;
use std::time::Duration;
use std::{io, thread};

/// How often to look whether something to browse has come.
const GLANCE: Duration = Duration::from_millis(20);

/// Collections of all `archives`, in the same order, and what searches them as one.
/// Those with the root of an earlier one are left out. Downloads go below `caches`.
pub fn open(
    archives: Vec<Archive>,
    caches: Option<&Path>,
) -> (Vec<Box<dyn Collection>>, Box<dyn Finder>) {
    let archives = without_repeated(archives);
    let roots = archives.iter().map(|it| Root::of(it, caches));
    let mut catalog = Catalog::new(Native(roots.collect()));
    let members = archives.into_iter().map(|archive| Member {
        source: catalog.add(archive.source()),
        archive,
    });
    let members: Vec<_> = members.collect();
    let library = Arc::new(Library { catalog, members });
    let shelves = (0..library.members.len()).map(|member| {
        let library = Arc::clone(&library);
        Box::new(Shelf::new(library, member)) as Box<dyn Collection>
    });
    (shelves.collect(), Box::new(Arc::clone(&library)))
}

fn without_repeated(archives: Vec<Archive>) -> Vec<Archive> {
    let mut roots = HashSet::new();
    let mut archives = archives;
    archives.retain(|archive| roots.insert(archive.root.clone()));
    archives
}

/// The catalog, and what is in it.
struct Library {
    catalog: Catalog<Native>,
    /// A collection each.
    members: Vec<Member>,
}

struct Member {
    source: SourceId,
    archive: Archive,
}

impl Library {
    /// Where there may be more, if a search says that these were `incomplete`.
    fn gaps(&self, incomplete: &[SourceId]) -> Vec<Gap> {
        let members = self.members.iter().enumerate();
        let members = members.filter(|(_, member)| incomplete.contains(&member.source));
        let gaps = members.map(|(collection, member)| Gap {
            collection,
            is_empty: !self.has_any(member),
        });
        gaps.collect()
    }

    /// Whether there is anything to search in, yet.
    fn has_any(&self, member: &Member) -> bool {
        // Quick to look into, whether it is there or not.
        const ANY_FOLDER: &str = "-";
        let content = self.catalog.browse(&member.source, ANY_FOLDER);
        content.is_some()
    }

    /// A tune, shown as what is at its first place in one of these `members`.
    fn hit(&self, tune: Tune, members: &[usize]) -> Option<Hit> {
        let places = tune.locations.iter();
        let mut places = places.filter_map(|it| Some((self.position(&it.source)?, it)));
        let (collection, place) = places.find(|(member, _)| members.contains(member))?;
        Some(Hit {
            collection,
            entry: Entry::at(&place.path, Kind::Tune),
            tune: Some(tune.id),
        })
    }

    /// An archive, which can only be opened.
    fn folder_hit(&self, folder: Folder) -> Option<Hit> {
        Some(Hit {
            collection: self.position(&folder.source)?,
            entry: Entry {
                path: folder.path,
                name: folder.name,
                kind: Kind::Archive,
            },
            tune: None,
        })
    }

    /// Which of the collections `source` is.
    fn position(&self, source: &SourceId) -> Option<usize> {
        let mut members = self.members.iter();
        members.position(|member| member.source == *source)
    }

    /// Where `source` is, even if the system spells its path in another way.
    fn locate(&self, source: &str) -> Option<Location> {
        let roots = self.members.iter().map(|it| &it.archive.root);
        let mut respelled = roots.filter_map(|root| respell(source, root));
        let found = self.catalog.locate(source);
        found.or_else(|| respelled.find_map(|it| self.catalog.locate(&it)))
    }

    /// The ID of whatever is at `path` of a member.
    fn id(&self, member: usize, path: &str) -> Option<TuneId> {
        self.catalog.at(&self.members[member].source, path)
    }

    fn load(&self, tune: &TuneId) -> io::Result<Module> {
        let tune = wait(self.catalog.load(tune))?;
        // On disk, a player finds companions itself.
        let is_file = path_on_disk(&tune.origin).is_some_and(|path| path.ends_with(&tune.name));
        if tune.companions.is_empty() && is_file {
            return Ok(Module::new(tune.origin, tune.bytes));
        }
        let companions = tune.companions.into_iter().map(|it| (it.name, it.bytes));
        let main = (tune.name.clone(), tune.bytes);
        let files = [main].into_iter().chain(companions).collect();
        Module::packed(tune.origin, &tune.name, files).ok_or(io::ErrorKind::NotFound.into())
    }

    fn load_at(&self, member: usize, path: &str) -> io::Result<Module> {
        let id = self.id(member, path).ok_or(io::ErrorKind::NotFound)?;
        self.load(&id).or_else(|why| match why.kind() {
            // On disk may be tunes of other computers with such a name.
            io::ErrorKind::InvalidData => {
                let address = format!("{}/{path}", self.members[member].archive.root);
                let bytes = path_on_disk(&address).and_then(|file| read(file).ok());
                Ok(Module::new(address, bytes.ok_or(why)?))
            }
            _ => Err(why),
        })
    }
}

/// The path `source` as the catalog has it, if it is below `root`: with slashes, where
/// Windows has others.
fn respell(source: &str, root: &str) -> Option<String> {
    let path = Path::new(source).strip_prefix(root).ok()?;
    let parts: Option<Vec<_>> = path.iter().map(|part| part.to_str()).collect();
    Some(format!("{root}/{}", parts?.join("/")))
}

impl Finder for Arc<Library> {
    fn members(&self) -> usize {
        self.members.len()
    }

    fn search(&self, query: &str, members: &[usize]) -> Found<Hit> {
        let sources = members.iter().map(|it| self.members[*it].source.clone());
        let mut query = Query::new(query);
        query.sources = Some(sources.collect());
        let Some(found) = self.catalog.search(&query, usize::MAX) else {
            let nothing = |collection| Gap {
                collection,
                is_empty: true,
            };
            return Found {
                hits: vec![],
                gaps: members.iter().copied().map(nothing).collect(),
            };
        };
        let tunes = found
            .tunes
            .into_iter()
            .filter_map(|tune| self.hit(tune, members));
        let folders = found.folders.into_iter();
        let folders = folders.filter_map(|folder| self.folder_hit(folder));
        let mut hits: Vec<_> = tunes.chain(folders).collect();
        // Each collection has its place in the list, whatever is in it.
        hits.sort_by_key(|hit| hit.collection);
        Found {
            hits,
            gaps: self.gaps(&found.incomplete),
        }
    }

    fn identify(&self, source: &str) -> Option<TuneId> {
        let place = self.locate(source)?;
        let id = self.catalog.at(&place.source, &place.path)?;
        Some(self.catalog.tune(&id)?.id)
    }

    fn fetch(&self, tune: &TuneId, collection: usize, path: &str) -> io::Result<Module> {
        self.load(tune).or_else(|why| {
            // Edited files, and those newer than their list, are no longer what was
            // found, but the best there is.
            let is_other = self.id(collection, path).is_some_and(|id| id != *tune);
            match is_other {
                true => self.load_at(collection, path),
                false => Err(why),
            }
        })
    }
}

/// The network and the disks, and what is kept of them. Never waits without blocking.
struct Native(Vec<Root>);

struct Root {
    address: String,
    cache: Cache,
    drive: Drive,
}

impl Root {
    fn of(archive: &Archive, caches: Option<&Path>) -> Self {
        Self {
            address: archive.root.clone(),
            cache: archive.cache(caches),
            drive: Drive::default(),
        }
    }
}

impl Native {
    /// Where `address` is; of folders inside another, the closest.
    fn root(&self, address: &str) -> Option<&Root> {
        let has_it = |root: &&Root| {
            let rest = address.strip_prefix(&root.address);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let roots = self.0.iter().filter(has_it);
        roots.max_by_key(|root| root.address.len())
    }
}

impl Host for Native {
    async fn download(&self, address: &str) -> io::Result<Vec<u8>> {
        match (self.root(address), path_on_disk(address)) {
            (Some(root), Some(path)) => root.drive.read(Path::new(path)),
            _ => read(address),
        }
    }

    async fn kept(&self, address: &str) -> Option<Vec<u8>> {
        self.root(address)?.cache.kept(address)
    }

    async fn keep(&self, address: &str, bytes: &[u8]) -> io::Result<()> {
        let root = self.root(address).ok_or(io::ErrorKind::NotFound)?;
        root.cache.keep(address, bytes)
    }

    async fn list(&self, root: &str) -> io::Result<Listing> {
        let drive = &self.root(root).ok_or(io::ErrorKind::NotFound)?.drive;
        let root = PathBuf::from(root);
        drive.ask(PATIENCE, move |pulse| walk(&root, pulse))
    }
}

/// Wakes a thread that waits.
struct Sleeper(Thread);

impl Wake for Sleeper {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// The result of `future`. A [`Native`] host never makes it wait, but another thread that
/// loads the same may.
fn wait<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Sleeper(thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(result) = future.as_mut().poll(&mut context) {
            return result;
        }
        thread::park();
    }
}

/// One member of the library.
struct Shelf {
    library: Arc<Library>,
    member: usize,
    /// Held while loading, for others to tell, and look at what is here meanwhile.
    loading: Mutex<()>,
}

impl Shelf {
    fn new(library: Arc<Library>, member: usize) -> Self {
        Self {
            library,
            member,
            loading: Mutex::default(),
        }
    }

    fn member(&self) -> &Member {
        &self.library.members[self.member]
    }

    fn catalog(&self) -> &Catalog<Native> {
        &self.library.catalog
    }

    /// What is in `folder` once there is something to look in, as a user may open one
    /// before anyone has prepared us.
    fn browse(&self, folder: &str) -> io::Result<Vec<Entry>> {
        loop {
            // Without waiting for the turn, as there may be something long before the
            // end of it.
            if let Some(entries) = self.look(folder) {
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
            let result = wait(self.catalog().prepare(&self.member().source, false));
            let why = || result.err().unwrap_or(io::ErrorKind::NotFound.into());
            return self.look(folder).ok_or_else(why);
        }
    }

    /// What is in `folder` now.
    fn look(&self, folder: &str) -> Option<Vec<Entry>> {
        let entries = self.catalog().browse(&self.member().source, folder)?;
        Some(entries.into_iter().map(entry).collect())
    }

    /// The catalog's ID of the tune at `path`.
    fn id(&self, path: &str) -> Option<TuneId> {
        self.library.id(self.member, path)
    }
}

impl Collection for Shelf {
    fn name(&self) -> &str {
        &self.member().archive.name
    }

    fn list(&self, folder: &str) -> io::Result<Vec<Entry>> {
        if let Some(entries) = self.member().archive.list(folder) {
            let mut entries = entries?;
            entries.retain(|entry| entry.kind == Kind::Folder || self.id(&entry.path).is_some());
            return Ok(entries);
        }
        let entries = self.browse(folder)?;
        if !entries.is_empty() {
            return Ok(entries);
        }
        // Perhaps an archive, which has to be downloaded first.
        let entries = wait(self.catalog().open(&self.member().source, folder))?;
        Ok(entries.into_iter().map(entry).collect())
    }

    fn fetch(&self, path: &str) -> io::Result<Module> {
        self.library.load_at(self.member, path)
    }

    fn locate(&self, source: &str) -> Option<String> {
        let place = self.library.locate(source)?;
        (place.source == self.member().source).then_some(place.path)
    }

    fn prepare(&self, refresh: bool) -> io::Result<()> {
        let _turn = self.loading.lock().unwrap_or_else(PoisonError::into_inner);
        wait(self.catalog().prepare(&self.member().source, refresh))
    }

    fn search(&self, query: &str) -> Option<Found> {
        let found = self.library.search(query, &[self.member]);
        let hits = found.hits.into_iter().map(|hit| hit.entry).collect();
        let gaps = found.gaps;
        let has_any = self.library.has_any(self.member());
        has_any.then_some(Found { hits, gaps })
    }

    fn describe(&self, path: &str) -> Option<Details> {
        let tune = self.id(path).and_then(|id| self.catalog().tune(&id));
        let Some(tune) = tune else {
            let archive = self.catalog().folder(&self.member().source, path)?;
            return Some(Details {
                title: archive.name,
                author: archive.author,
                ..Details::default()
            });
        };
        Some(Details {
            title: tune.title,
            author: tune.author,
            album: tune.album,
            about: tune.about,
            format: tune.format.map(Into::into),
            lengths: tune.lengths,
        })
    }

    /// An archive is at the top, where its name is enough.
    fn way_to(&self, folder: &str) -> Vec<String> {
        let ends = folder.match_indices('/').map(|(at, _)| at);
        let source = &self.member().source;
        let archive = ends.chain([folder.len()]).find_map(|end| {
            let archive = self.catalog().folder(source, &folder[..end])?;
            Some((archive.name, &folder[end..]))
        });
        let (name, rest) = archive.map_or((None, folder), |(name, rest)| (Some(name), rest));
        // Most have all in a folder of the same name.
        let is_repeated = |step: &str| {
            name.as_ref()
                .is_some_and(|it| *it == step.replace('_', " "))
        };
        let rest = rest.split('/').filter(|it| !it.is_empty());
        let rest: Vec<_> = rest.skip_while(|it| is_repeated(it)).collect();
        name.into_iter()
            .chain(rest.into_iter().map(Into::into))
            .collect()
    }

    fn song_length(&self, tune: &TuneInfo) -> Option<Duration> {
        let checksum = tune.md5.as_ref()?.parse().ok()?;
        let lengths = self.catalog().lengths(&checksum)?;
        // Subsongs are 1-indexed, the list is 0-indexed
        lengths
            .get(usize::from(tune.subsong.checked_sub(1)?))
            .copied()
    }
}

fn entry(entry: retro_catalog::Entry) -> Entry {
    match entry {
        retro_catalog::Entry::Folder { path, name } => folder_entry(path, name),
        retro_catalog::Entry::Tune { path, .. } => Entry::at(&path, Kind::Tune),
    }
}

/// A folder by the name that people know it by.
const fn folder_entry(path: String, name: String) -> Entry {
    let kind = Kind::Folder;
    Entry { path, name, kind }
}

#[cfg(test)]
mod tests {
    use super::super::{KeptBy, add_folders};
    use super::*;
    use crate::browser::Browser;
    use crate::browser::testing::{enter, go_to, search, settle};
    use crate::collection::testing::{DEADLINE, TempFolder, collection_contract_tests, wait_until};
    use retro_catalog::{File, Layout, Names, Platform, Source, Verdict};
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{Receiver, Sender, channel};

    const TITLE: usize = 0x16;
    const AUTHOR: usize = 0x36;
    const CODE: usize = 0x7C;

    /// A tune that can be told from others by its `code`.
    fn sid(title: &str, author: &str, code: u8) -> Vec<u8> {
        let mut file = vec![0; CODE + 4];
        file[..8].copy_from_slice(b"PSID\0\x02\0\x7C");
        file[TITLE..][..title.len()].copy_from_slice(title.as_bytes());
        file[AUTHOR..][..author.len()].copy_from_slice(author.as_bytes());
        file[CODE + 2] = code;
        file
    }

    type Library = (Vec<Box<dyn Collection>>, Box<dyn Finder>);

    /// Folders of the user's own, with notes kept below `caches`.
    fn library(folders: &[PathBuf], caches: Option<&TempFolder>) -> Library {
        let mut archives = vec![];
        add_folders(&mut archives, folders, &[]);
        open(archives, caches.map(TempFolder::path))
    }

    fn open_folder(folder: &TempFolder) -> Box<dyn Collection> {
        library(&[folder.path().to_path_buf()], None).0.remove(0)
    }

    collection_contract_tests! {
        of_a_folder: &sid("", "", 0), open_folder,
    }

    fn prepare(library: &Library) {
        for collection in &library.0 {
            collection.prepare(false).unwrap();
        }
    }

    fn search_all(finder: &dyn Finder, query: &str) -> Found<Hit> {
        let members: Vec<_> = (0..finder.members()).collect();
        finder.search(query, &members)
    }

    /// The member and path of each tune that `finder` finds.
    fn places(finder: &dyn Finder, query: &str) -> Vec<(usize, String)> {
        let hits = search_all(finder, query).hits.into_iter();
        hits.map(|hit| (hit.collection, hit.entry.path)).collect()
    }

    /// Paths of the tunes that `collection` finds.
    fn found(collection: &dyn Collection, query: &str) -> Vec<String> {
        let hits = collection.search(query).unwrap().hits;
        hits.into_iter().map(|entry| entry.path).collect()
    }

    #[test]
    fn tunes_are_found_by_what_the_file_says() {
        let folder = TempFolder::new();
        folder.write("x/1.sid", sid("Commando", "Rob Hubbard", 1));
        folder.write("x/2.sid", sid("Delta", "Rob Hubbard", 2));
        let collection = open_folder(&folder);
        assert_eq!(collection.search("rob"), None);
        collection.prepare(false).unwrap();
        assert_eq!(found(&*collection, "hubbard delta"), ["x/2.sid"]);
        assert_eq!(found(&*collection, "x/ rob"), ["x/1.sid", "x/2.sid"]);
    }

    #[test]
    fn empty_folder_opens() {
        assert_eq!(open_folder(&TempFolder::new()).list("").unwrap(), []);
    }

    // Invariant: a scan is there after a restart, even if the drive is not.
    #[test]
    fn scan_lasts() {
        let (cache, folder) = (TempFolder::new(), TempFolder::new());
        let root = folder.path().join("drive");
        folder.write("drive/a.sid", sid("Delta", "", 1));
        prepare(&library(std::slice::from_ref(&root), Some(&cache)));
        fs::rename(&root, folder.path().join("away")).unwrap();
        let again = library(&[root], Some(&cache));
        assert!(again.0[0].prepare(false).is_err());
        assert_eq!(found(&*again.0[0], "delta"), ["a.sid"]);
    }

    #[test]
    fn refresh_finds_what_is_new() {
        let folder = TempFolder::new();
        folder.write("a.sid", sid("", "", 1));
        let collection = open_folder(&folder);
        collection.prepare(false).unwrap();
        fs::remove_file(folder.path().join("a.sid")).unwrap();
        folder.write("b.sid", sid("", "", 1));
        collection.prepare(true).unwrap();
        assert_eq!(found(&*collection, ""), ["b.sid"]);
    }

    // Invariant: merging hides nothing.
    #[test]
    fn shared_tunes_are_found_once_whatever_is_searched() {
        let (one, two) = (TempFolder::new(), TempFolder::new());
        for name in ["one/x.sid", "one/y.sid"] {
            one.write(name, sid("Shared", "", 1));
        }
        two.write("two/z.sid", sid("Shared", "", 1));
        two.write("two/own.sid", sid("Own", "", 2));
        let library = library(&[one.path().into(), two.path().into()], None);
        prepare(&library);
        let (collections, finder) = &library;
        assert_eq!(finder.members(), 2);
        // Also by where the other copy is.
        for (query, member, path) in [
            ("shared", 0, "one/x.sid"),
            ("z.sid", 0, "one/x.sid"),
            ("own", 1, "two/own.sid"),
        ] {
            assert_eq!(search_all(&**finder, query).gaps, []);
            assert_eq!(places(&**finder, query), [(member, path.into())], "{query}");
        }
        assert_eq!(found(&*collections[0], "shared"), ["one/x.sid"]);
        // Even by words that only the other has.
        for query in ["shared", "x.sid"] {
            let hits = finder.search(query, &[1]).hits;
            let places: Vec<_> = hits
                .iter()
                .map(|it| (it.collection, &*it.entry.path))
                .collect();
            assert_eq!(places, [(1, "two/z.sid")], "{query}");
        }
    }

    /// What plays when the only match for `query` is chosen, if the files are
    /// `changed` once it is on screen.
    fn play_found(folders: &[&TempFolder], query: &str, change: impl Fn()) -> Vec<u8> {
        let folders: Vec<_> = folders.iter().map(|it| it.path().into()).collect();
        let library = library(&folders, None);
        prepare(&library);
        let mut browser = Browser::new(library.0, &[]).with_finder(library.1);
        assert_eq!(search(&mut browser, query), None);
        assert_eq!(browser.view().len, 1);
        change();
        enter(&mut browser).unwrap().unwrap().bytes
    }

    // Invariant: what plays is what was found, as long as any copy of it is left.
    #[test]
    fn found_tune_plays_from_another_copy_if_the_first_was_replaced() {
        let (one, two) = (TempFolder::new(), TempFolder::new());
        let wanted = sid("Wanted", "", 1);
        one.write("a.sid", &wanted);
        two.write("b.sid", &wanted);
        let replace = || one.write("a.sid", sid("Other", "", 2));
        assert_eq!(play_found(&[&one, &two], "wanted", replace), wanted);
    }

    #[test]
    fn found_tune_still_plays_after_its_only_copy_was_edited() {
        let folder = TempFolder::new();
        folder.write("a.sid", sid("Draft", "", 1));
        let edited = sid("Final", "", 2);
        let edit = || folder.write("a.sid", &edited);
        assert_eq!(play_found(&[&folder], "draft", edit), edited);
    }

    // Invariant: a search tells what it could not look into.
    #[test]
    fn missing_folder_is_a_gap() {
        let (here, away) = (TempFolder::new(), PathBuf::from("/nowhere/Away"));
        here.write("a.sid", sid("Delta", "", 1));
        let library = library(&[here.path().into(), away], None);
        assert_eq!(search_all(&*library.1, "delta").gaps.len(), 2);
        library.0[0].prepare(false).unwrap();
        let gap = Gap {
            collection: 1,
            is_empty: true,
        };
        assert_eq!(search_all(&*library.1, "delta").gaps, [gap]);
        assert_eq!(places(&*library.1, "delta"), [(0, "a.sid".into())]);
        // The other might know more words about what is here.
        assert_eq!(library.0[0].search("delta").unwrap().gaps, [gap]);
        let (collections, finder) = library;
        let mut browser = Browser::new(collections, &[]).with_finder(finder);
        let left_out = search(&mut browser, "delta");
        assert_eq!(left_out.as_deref(), Some("Not searched: Away"));
        go_to(&mut browser, 0);
        assert_eq!(search(&mut browser, "delta"), None);
        let note = browser.view().note;
        assert_eq!(note.as_deref(), Some("Partly searched: Away"));
    }

    // Invariant: the user's folders are never written to.
    #[test]
    fn folders_stay_as_they_are() {
        let (cache, folder) = (TempFolder::new(), TempFolder::new());
        folder.write("a.sid", sid("", "", 1));
        let library = library(&[folder.path().into()], Some(&cache));
        prepare(&library);
        library.0[0].fetch("a.sid").unwrap();
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        assert_eq!(fs::read_dir(cache.path()).unwrap().count(), 1);
    }

    // SidMon tunes of the Amiga are also called `.sid`, and play from anywhere else.
    #[test]
    fn playlist_leads_to_tunes_of_other_formats() {
        let folder = TempFolder::new();
        folder.write("sidmon.sid", "an Amiga module");
        let address = folder.path().join("sidmon.sid");
        let address = address.to_str().unwrap();
        let play = |collections: &[_]| {
            let tune = crate::collection::fetch(collections, address);
            tune.map(|it| it.bytes).map_err(|why| why.to_string())
        };
        let expected = Ok(b"an Amiga module".to_vec());
        assert_eq!(play(&[]), expected);
        assert_eq!(play(&[open_folder(&folder)]), expected);
    }

    // As with a full disk: only the next start should be slower.
    #[test]
    fn folder_opens_without_a_place_for_notes() {
        let (cache, folder) = (TempFolder::new(), TempFolder::new());
        cache.write("file", "no folder");
        folder.write("a.sid", sid("Delta", "", 1));
        let mut archives = vec![];
        let notes = cache.path().join("file");
        add_folders(&mut archives, &[folder.path().into()], &[]);
        let collection = open(archives, Some(&notes)).0.remove(0);
        let _ = collection.prepare(false);
        let entries = collection.list("").map_err(|why| why.to_string());
        assert_eq!(entries, Ok(vec![Entry::at("a.sid", Kind::Tune)]));
        assert_eq!(found(&*collection, "delta"), ["a.sid"]);
    }

    /// An archive on a server that is gone, for which `caches` have a list.
    fn offline(caches: &Path, list: &str) -> Archive {
        const URL: &str = "http://127.0.0.1:9";
        let archive =
            Archive::new("Archive", URL, Source::hvsc).kept_in("archive", KeptBy::Address);
        let address = format!("{URL}/DOCUMENTS/Songlengths.md5");
        archive
            .cache(Some(caches))
            .keep(&address, list.as_bytes())
            .unwrap();
        archive
    }

    /// Lists `x.song`, which needs `x.samples`, and does not come to an end before `go`.
    struct Slow {
        started: Sender<()>,
        go: Mutex<Receiver<()>>,
    }

    impl Layout for Slow {
        fn list(&self) -> &str {
            "list"
        }

        fn folder(&self) -> &str {
            "files"
        }

        fn read(&self, _: &[u8]) -> io::Result<Vec<File>> {
            let _ = self.started.send(());
            let _ = self.go.lock().unwrap().recv();
            let file = |path: &str| File {
                path: path.into(),
                size: path.len() as u64,
                stamp: String::new(),
            };
            Ok(["Me/x.song", "Me/x.samples"].map(file).into())
        }

        fn tune(&self, path: &str) -> Option<Names> {
            path.ends_with(".song").then(|| Names {
                album: None,
                title: path.into(),
                author: Some("Me".into()),
                format: "Song",
                platform: Platform::Amiga,
            })
        }

        fn companions<'a>(&self, _: &str, beside: &[&'a str]) -> Vec<&'a str> {
            beside.to_vec()
        }
    }

    /// An archive made up here, at `root`; the first of the channels tells that its list
    /// is being read, and dropping the other lets that end.
    fn made_up(root: &str) -> (Library, Receiver<()>, Sender<()>) {
        let (started, has_started) = channel();
        let (go, may_go) = channel();
        let layout = Mutex::new(Some(Slow {
            started,
            go: Mutex::new(may_go),
        }));
        let archive = Archive::new("Made up", root, move |root| {
            Source::archive(root, layout.lock().unwrap().take().unwrap())
        });
        let library = open(vec![archive], None);
        (library, has_started, go)
    }

    // Invariant: results come in the order of the collections, also where a search finds
    // archives, and only tunes can be played.
    #[test]
    fn found_archives_are_between_the_tunes_of_others() {
        let folders = ["x/starlord_a.sid", "x/starlord_b.sid"].map(|name| {
            let folder = TempFolder::new();
            folder.write(name, sid(name, "", 1));
            folder
        });
        let mut archives = vec![];
        add_folders(&mut archives, &[folders[0].path().into()], &[]);
        let everything = |root: &str| Source::unexotica(root, |_, _| Verdict::Music);
        archives.push(Archive::new("Archives", "ftp://127.0.0.1:9", everything));
        add_folders(&mut archives, &[folders[1].path().into()], &[]);
        let library = open(archives, None);
        prepare(&library);
        let hits = search_all(&*library.1, "starlord").hits;
        assert!(hits.is_sorted_by_key(|hit| hit.collection));
        let kinds = hits.iter().map(|hit| (hit.collection, hit.entry.kind));
        let kinds: std::collections::BTreeSet<_> = kinds.collect();
        let expected = [(0, Kind::Tune), (1, Kind::Archive), (2, Kind::Tune)];
        assert_eq!(kinds, expected.into());
        assert!((hits.iter()).all(|hit| hit.tune.is_some() == (hit.entry.kind == Kind::Tune)));
    }

    /// A folder with the files of the archive.
    fn mirror() -> TempFolder {
        let folder = TempFolder::new();
        folder.write("list", "");
        for path in ["Me/x.song", "Me/x.samples"] {
            folder.write(&format!("files/{path}"), path);
        }
        folder
    }

    // Invariant: the core needs to know nothing about an archive, and companions reach
    // the player.
    #[test]
    fn any_archive_plays() {
        let folder = mirror();
        let ((collections, finder), _, go) = made_up(folder.path().to_str().unwrap());
        drop(go);
        let mut browser = Browser::new(collections, &[]).with_finder(finder);
        go_to(&mut browser, 0);
        for _ in ["browsed to", "found"] {
            let row = browser.rows(0..1, None).remove(0);
            assert_eq!(
                (&*row.title, row.author.as_deref()),
                ("Me/x.song", Some("Me"))
            );
            let tune = enter(&mut browser).unwrap().unwrap();
            assert_eq!(tune.bytes, b"Me/x.song");
            let siblings = tune.siblings.unwrap();
            assert_eq!(siblings.file_name(), "x.song");
            assert_eq!(siblings.find("X.samples"), Some(&b"Me/x.samples"[..]));
            assert_eq!(search(&mut browser, "song"), None);
        }
    }

    // Addresses are escaped, but formats are told by the name.
    #[test]
    fn players_get_the_real_name() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", server.local_addr().unwrap());
        // The list, then the tune.
        let answers = thread::spawn(move || {
            for stream in server.incoming().take(2) {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 1024]).unwrap();
                let answer =
                    b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ntune";
                stream.write_all(answer).unwrap();
            }
        });
        let ((collections, _), _, go) = made_up(&root);
        drop(go);
        let tune = collections[0].fetch("Me/50%.song").unwrap();
        answers.join().unwrap();
        assert_eq!(tune.source, format!("{root}/files/Me/50%25.song"));
        assert_eq!(tune.siblings.unwrap().file_name(), "50%.song");
    }

    // Invariant: a tune asked for while its list loads comes later, instead of failing.
    #[test]
    fn tunes_wait_for_their_list() {
        let folder = mirror();
        let root = folder.path().to_str().unwrap();
        let ((collections, _), has_started, go) = made_up(root);
        let shelf = &collections[0];
        thread::scope(|scope| {
            let loader = scope.spawn(|| shelf.prepare(false));
            has_started.recv_timeout(DEADLINE).unwrap();
            let tune = scope.spawn(|| shelf.fetch("Me/x.song"));
            // Drawing goes on.
            assert_eq!(shelf.search("x"), None);
            thread::sleep(GLANCE);
            assert!(!tune.is_finished());
            drop(go);
            assert!(loader.join().unwrap().is_ok());
            assert_eq!(tune.join().unwrap().unwrap().bytes, b"Me/x.song");
        });
    }

    // The first milestone of the catalog, as users meet it.
    #[test]
    fn archive_and_folder_are_one_without_a_network() {
        use md5::{Digest, Md5};
        let (kept, folder) = (TempFolder::new(), TempFolder::new());
        let shared = sid("Shared", "Tester", 1);
        folder.write("mine/shared.sid", &shared);
        folder.write("mine/own.sid", sid("Own", "Tester", 2));
        let checksum = Md5::digest(&shared);
        let list = format!("; /MUSICIANS/T/Tester/Shared.sid\n{checksum:x}=1:00\n");
        let mut archives = vec![offline(kept.path(), &list)];
        add_folders(&mut archives, &[folder.path().into()], &[]);
        let (collections, finder) = open(archives, Some(kept.path()));
        // It has no titles, as they were never kept.
        assert!(collections[0].prepare(false).is_err());
        collections[1].prepare(false).unwrap();
        let expected = [(0, "MUSICIANS/T/Tester/Shared.sid"), (1, "mine/own.sid")];
        assert_eq!(
            places(&*finder, "tester"),
            expected.map(|(at, path)| (at, path.to_string()))
        );
        let tune = collections[0].fetch(expected[0].1).unwrap();
        assert_eq!(tune.bytes, shared);
        assert_eq!(
            tune.source,
            "http://127.0.0.1:9/MUSICIANS/T/Tester/Shared.sid"
        );
    }

    /// Makes the browser behave as with `~/Music`, part of which macOS refuses.
    #[cfg(unix)]
    #[test]
    fn partly_readable_folder_is_only_noted() {
        use std::os::unix::fs::PermissionsExt;
        let folder = TempFolder::new();
        folder.write("Music/a.sid", sid("Delta", "", 1));
        let closed = folder.path().join("Music/closed.sid");
        fs::write(&closed, "x").unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&closed).is_ok() {
            // Nothing is closed to root.
            return;
        }
        let (collections, finder) = library(&[folder.path().join("Music")], None);
        let mut browser = Browser::new(collections, &[]).with_finder(finder);
        browser.prepare(false);
        settle(&mut browser);
        assert_eq!(search(&mut browser, "delta"), None);
        let view = browser.view();
        assert_eq!(view.len, 1);
        let note = view.note.unwrap();
        assert!(note.starts_with("Partly searched: Music ("), "{note}");
        assert!(note.contains("closed.sid"), "{note}");
    }

    // Invariant: a drive that never answers holds up no tune that is also elsewhere.
    #[test]
    fn stuck_drive_fails_at_once_after_the_first_time() {
        let folder = TempFolder::new();
        folder.write("a.sid", "x");
        let root = folder.path().to_str().unwrap().to_string();
        let mut archives = vec![];
        add_folders(&mut archives, &[folder.path().into()], &[]);
        let native = Native(archives.iter().map(|it| Root::of(it, None)).collect());
        let address = format!("{root}/a.sid");
        assert_eq!(wait(native.download(&address)).unwrap(), b"x");
        let (release, held) = std::sync::mpsc::channel::<()>();
        let stuck = move |_: &crate::collection::drive::Pulse| Ok(held.recv().is_ok());
        assert!(native.0[0].drive.ask(GLANCE, stuck).is_err());
        assert!(wait(native.download(&address)).is_err());
        assert!(wait(native.list(&root)).is_err());
        drop(release);
        wait_until(|| wait(native.list(&root)).is_ok());
    }

    // Invariant: the cursor stays on its tune, wherever that is found now.
    #[test]
    fn cursor_stays_on_a_shared_tune() {
        let (one, two) = (TempFolder::new(), TempFolder::new());
        one.write("z.sid", sid("Shared", "", 1));
        two.write("a.sid", sid("Own", "", 2));
        two.write("z.sid", sid("Shared", "", 1));
        let library = library(&[one.path().into(), two.path().into()], None);
        prepare(&library);
        let mut browser = Browser::new(library.0, &[]).with_finder(library.1);
        assert_eq!(search(&mut browser, "sid"), None);
        let titles = |browser: &Browser| {
            let rows = browser.rows(0..9, None).into_iter();
            rows.map(|row| row.title).collect::<Vec<_>>()
        };
        let selected =
            |browser: &Browser| titles(browser)[browser.view().selected.unwrap()].clone();
        let row = titles(&browser).iter().position(|it| it == "Shared");
        browser.select(row.unwrap());
        let (list, row) = browser.enter().unwrap();
        let playing = list.track(row);
        browser.tick(0, false);
        crate::browser::testing::arrival(&mut browser).unwrap();
        assert_eq!(titles(&browser), ["Own", "Shared"]);
        let rows = browser
            .rows(0..9, playing.as_ref().map(|it| (it, "")))
            .into_iter();
        let marks: Vec<_> = rows.map(|row| row.is_playing).collect();
        assert_eq!(marks, [false, true]);
        assert_eq!(selected(&browser), "Shared");
    }

    // Invariant: however the system spells a path, it leads to the tune.
    #[test]
    fn paths_are_located_in_any_spelling() {
        let folder = TempFolder::new();
        folder.write("sub/a.sid", sid("Delta", "", 1));
        let library = library(&[folder.path().into()], None);
        prepare(&library);
        let root = folder.path().display();
        let native = folder.path().join("sub").join("a.sid");
        for source in [
            format!("{root}/sub/a.sid"),
            format!("{root}/./sub//a.sid"),
            native.display().to_string(),
        ] {
            let path = library.0[0].locate(&source);
            assert_eq!(path.as_deref(), Some("sub/a.sid"), "{source}");
            assert!(library.1.identify(&source).is_some(), "{source}");
        }
        let outside = format!("{root}x/sub/a.sid");
        assert_eq!(library.0[0].locate(&outside), None);
    }

    #[test]
    fn source_that_is_back_has_no_problem() {
        let folder = TempFolder::new();
        let root = folder.path().join("drive");
        let library = library(&[root], None);
        let mut browser = Browser::new(library.0, &[]).with_finder(library.1);
        browser.prepare(false);
        settle(&mut browser);
        assert!(browser.sources()[0].note.is_some());
        folder.write("drive/a.sid", sid("Delta", "", 1));
        browser.tick(0, false);
        browser.tick(0, true);
        settle(&mut browser);
        assert_eq!(browser.view().len, 1);
        assert_eq!(search(&mut browser, "delta"), None);
        assert_eq!(browser.view().len, 1);
        assert_eq!(browser.sources()[0].note, None);
    }
}
