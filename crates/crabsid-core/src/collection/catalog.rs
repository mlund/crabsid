// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Collections that the catalog knows all about. Here they get disks and a network,
//! whatever they are.

use super::drive::Drive;
use super::walk::walk;
use super::{
    Cache, Collection, Entry, Finder, Found, Gap, Hit, Kind, PATIENCE, path_on_disk, read,
};
use crate::engine::{Module, TuneInfo};
use retro_catalog::{Catalog, Host, Listing, Query, Source, SourceId, Tune, TuneId};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use std::{io, thread};

/// How often to look whether something to browse has come.
const GLANCE: Duration = Duration::from_millis(20);

/// Lists some folders otherwise than the catalog would, or `None` to leave one to it.
/// What the catalog could not load is left out.
pub type List = dyn Fn(&str) -> Option<io::Result<Vec<Entry>>> + Send + Sync;

/// Somewhere that the catalog can get music from.
pub struct Archive {
    /// What users know it by.
    pub name: String,
    /// What the addresses of its tunes start with, without a `/` at the end.
    pub root: String,
    /// What the catalog makes of the root.
    pub source: fn(&str) -> Source,
    /// For what comes from there.
    pub cache: Cache,
    pub list: Option<Box<List>>,
}

impl Archive {
    /// The music in a folder of the user's own. In the `cache` go only notes about it.
    fn folder(name: String, root: String, cache: Cache) -> Self {
        Self {
            name,
            root,
            source: Source::files,
            cache,
            list: None,
        }
    }
}

/// Adds the user's `folders`, each once. They are called what they are on disk, with a
/// number if that name is `taken` or used before.
pub fn add_folders(
    archives: &mut Vec<Archive>,
    folders: &[PathBuf],
    cache: Option<&Path>,
    taken: &[&str],
) {
    for folder in folders {
        let root = folder.to_string_lossy();
        let root = root.trim_end_matches('/');
        if archives.iter().any(|archive| archive.root == root) {
            continue;
        }
        let name = folder.file_name().unwrap_or(folder.as_os_str());
        let is_taken = |name: &str| {
            taken.contains(&name) || archives.iter().any(|archive| archive.name == name)
        };
        let name = unique(&name.to_string_lossy(), is_taken);
        let cache = Cache::new(cache.map(Path::to_path_buf));
        archives.push(Archive::folder(name, root.to_string(), cache));
    }
}

fn unique(name: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let mut candidate = name.to_string();
    let mut number = 1;
    while is_taken(&candidate) {
        number += 1;
        candidate = format!("{name} {number}");
    }
    candidate
}

/// Collections of all `archives`, in the same order, and what searches them as one. No
/// two may have the same root.
pub fn open(archives: Vec<Archive>) -> (Vec<Box<dyn Collection>>, Box<dyn Finder>) {
    let mut catalog = Catalog::new(Native(archives.iter().map(Root::of).collect()));
    let (mut members, mut lists) = (vec![], vec![]);
    for archive in archives {
        members.push(Member {
            source: catalog.add((archive.source)(&archive.root)),
            name: archive.name,
            root: archive.root,
        });
        lists.push(archive.list);
    }
    let library = Arc::new(Library { catalog, members });
    let shelves = lists.into_iter().enumerate().map(|(member, list)| {
        let library = Arc::clone(&library);
        Box::new(Shelf::new(library, member, list)) as Box<dyn Collection>
    });
    (shelves.collect(), Box::new(Arc::clone(&library)))
}

/// The catalog, and what is in it.
struct Library {
    catalog: Catalog<Native>,
    /// A collection each.
    members: Vec<Member>,
}

struct Member {
    source: SourceId,
    name: String,
    root: String,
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

    /// A tune, shown as what is at its first place.
    fn hit(&self, tune: Tune) -> Option<Hit> {
        let place = tune.locations.first()?;
        let mut members = self.members.iter();
        let collection = members.position(|member| member.source == place.source)?;
        Some(Hit {
            collection,
            entry: Entry::at(&place.path, Kind::Tune),
            tune: tune.id,
        })
    }

    fn load(&self, tune: &TuneId) -> io::Result<Module> {
        let tune = now(self.catalog.load(tune))?;
        Ok(Module::new(tune.origin, tune.bytes))
    }
}

impl Finder for Arc<Library> {
    fn members(&self) -> usize {
        self.members.len()
    }

    fn search(&self, query: &str) -> Found<Hit> {
        let Some(found) = self.catalog.search(&Query::new(query), usize::MAX) else {
            let nothing = |collection| Gap {
                collection,
                is_empty: true,
            };
            return Found {
                hits: vec![],
                gaps: (0..self.members.len()).map(nothing).collect(),
            };
        };
        let hits = found.tunes.into_iter().filter_map(|tune| self.hit(tune));
        Found {
            hits: hits.collect(),
            gaps: self.gaps(&found.incomplete),
        }
    }

    fn fetch(&self, tune: &TuneId) -> io::Result<Module> {
        self.load(tune)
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
    fn of(archive: &Archive) -> Self {
        Self {
            address: archive.root.clone(),
            cache: archive.cache.clone(),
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

/// The result of a `future` that never waits, as with a [`Native`] host.
fn now<T>(future: impl Future<Output = io::Result<T>>) -> io::Result<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => Err(io::ErrorKind::WouldBlock.into()),
    }
}

/// One member of the library.
struct Shelf {
    library: Arc<Library>,
    member: usize,
    list: Option<Box<List>>,
    /// Held while loading, as the catalog would not block whoever comes second.
    loading: Mutex<()>,
}

impl Shelf {
    fn new(library: Arc<Library>, member: usize, list: Option<Box<List>>) -> Self {
        Self {
            library,
            member,
            list,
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
            let result = now(self.catalog().prepare(&self.member().source, false));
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
        self.catalog()
            .find(&format!("{}/{path}", self.member().root))
    }
}

impl Collection for Shelf {
    fn name(&self) -> &str {
        &self.member().name
    }

    fn list(&self, folder: &str) -> io::Result<Vec<Entry>> {
        if let Some(entries) = self.list.as_ref().and_then(|list| list(folder)) {
            let mut entries = entries?;
            entries.retain(|entry| entry.kind == Kind::Folder || self.id(&entry.path).is_some());
            return Ok(entries);
        }
        let entries = self.browse(folder)?;
        // Nothing at the top is only an empty collection.
        if entries.is_empty() && !folder.is_empty() {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(entries)
    }

    fn fetch(&self, path: &str) -> io::Result<Module> {
        let id = self.id(path).ok_or(io::ErrorKind::NotFound)?;
        match self.library.load(&id) {
            Ok(tune) => Ok(tune),
            // On disk may be tunes of other computers with such a name.
            Err(why) if why.kind() == io::ErrorKind::InvalidData => {
                let address = format!("{}/{path}", self.member().root);
                let file = path_on_disk(&address).ok_or(why)?;
                Ok(Module::new(&*address, read(file)?))
            }
            Err(why) => Err(why),
        }
    }

    fn locate(&self, source: &str) -> Option<String> {
        self.catalog().find(source)?;
        let path = source
            .strip_prefix(&self.member().root)?
            .strip_prefix('/')?;
        Some(path.to_string())
    }

    fn prepare(&self, refresh: bool) -> io::Result<()> {
        let _turn = self.loading.lock().unwrap_or_else(PoisonError::into_inner);
        now(self.catalog().prepare(&self.member().source, refresh))
    }

    fn search(&self, query: &str) -> Option<Found> {
        let source = &self.member().source;
        let mut query = Query::new(query);
        query.source = Some(source.clone());
        let found = self.catalog().search(&query, usize::MAX)?;
        // All that are here, even if they are the same.
        let places = found.tunes.iter().flat_map(|tune| &tune.locations);
        let places = places.filter(|place| place.source == *source);
        Some(Found {
            hits: places.map(|it| Entry::at(&it.path, Kind::Tune)).collect(),
            gaps: self.library.gaps(&found.incomplete),
        })
    }

    fn label(&self, entry: &Entry) -> String {
        if entry.kind == Kind::Folder {
            return entry.name.clone();
        }
        let tune = self.id(&entry.path).and_then(|id| self.catalog().tune(&id));
        match tune.and_then(|tune| tune.about) {
            Some(about) => format!("{} - {about}", without_extension(&entry.name)),
            None => entry.name.clone(),
        }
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
        retro_catalog::Entry::Folder { path, .. } => Entry::at(&path, Kind::Folder),
        retro_catalog::Entry::Tune { path, .. } => Entry::at(&path, Kind::Tune),
    }
}

fn without_extension(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::Browser;
    use crate::browser::testing::enter;
    use crate::collection::testing::{TempFolder, collection_contract_tests, wait_until};
    use std::fs;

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

    /// Folders of the user's own, with notes kept in `cache`.
    fn library(folders: &[PathBuf], cache: Option<&TempFolder>) -> Library {
        let mut archives = vec![];
        let cache = cache.map(TempFolder::path);
        add_folders(&mut archives, folders, cache, &[]);
        open(archives)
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

    /// The member and path of each tune that `finder` finds.
    fn places(finder: &dyn Finder, query: &str) -> Vec<(usize, String)> {
        let hits = finder.search(query).hits.into_iter();
        hits.map(|hit| (hit.collection, hit.entry.path)).collect()
    }

    /// Paths of the tunes that `collection` finds.
    fn found(collection: &dyn Collection, query: &str) -> Vec<String> {
        let hits = collection.search(query).unwrap().hits;
        hits.into_iter().map(|entry| entry.path).collect()
    }

    // Invariant: names are only for the screen, and no two are the same.
    #[test]
    fn folders_with_the_same_name_are_numbered() {
        let folders = [
            "/a/Music",
            "/b/Music/",
            "/a/Music/",
            "/c/HVSC",
            "/d/Music",
            "/",
        ];
        let mut archives = vec![];
        add_folders(&mut archives, &folders.map(PathBuf::from), None, &["HVSC"]);
        let names = archives.iter().map(|it| (&*it.name, &*it.root));
        let expected = [
            ("Music", "/a/Music"),
            ("Music 2", "/b/Music"),
            ("HVSC 2", "/c/HVSC"),
            ("Music 3", "/d/Music"),
            ("/", ""),
        ];
        assert_eq!(names.collect::<Vec<_>>(), expected);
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
    fn shared_tunes_are_found_once_at_the_top_and_in_each_folder() {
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
            assert_eq!(finder.search(query).gaps, []);
            assert_eq!(places(&**finder, query), [(member, path.into())], "{query}");
        }
        assert_eq!(
            found(&*collections[0], "shared"),
            ["one/x.sid", "one/y.sid"]
        );
        assert_eq!(found(&*collections[1], "shared"), ["two/z.sid"]);
    }

    /// What plays when the only match for `query` is chosen, if the files are
    /// `changed` once it is on screen.
    fn play_found(folders: &[&TempFolder], query: &str, change: impl Fn()) -> Vec<u8> {
        let folders: Vec<_> = folders.iter().map(|it| it.path().into()).collect();
        let library = library(&folders, None);
        prepare(&library);
        let mut browser = Browser::new(library.0).with_finder(library.1);
        browser.search(query).unwrap();
        assert_eq!(browser.view().rows.len(), 1);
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
        assert_eq!(library.1.search("delta").gaps.len(), 2);
        library.0[0].prepare(false).unwrap();
        let gap = Gap {
            collection: 1,
            is_empty: true,
        };
        assert_eq!(library.1.search("delta").gaps, [gap]);
        assert_eq!(places(&*library.1, "delta"), [(0, "a.sid".into())]);
        // The other might know more words about what is here.
        assert_eq!(library.0[0].search("delta").unwrap().gaps, [gap]);
        let (collections, finder) = library;
        let mut browser = Browser::new(collections).with_finder(finder);
        assert_eq!(browser.search("delta"), Ok(Some("Away".into())));
        browser.close_search();
        enter(&mut browser).unwrap();
        assert_eq!(browser.search("delta"), Ok(None));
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
        add_folders(&mut archives, &[folder.path().into()], Some(&notes), &[]);
        let collection = open(archives).0.remove(0);
        let _ = collection.prepare(false);
        let entries = collection.list("").map_err(|why| why.to_string());
        assert_eq!(entries, Ok(vec![Entry::at("a.sid", Kind::Tune)]));
        assert_eq!(found(&*collection, "delta"), ["a.sid"]);
    }

    /// An archive on a server that is gone, for which `cache` has a list.
    fn offline(cache: &Cache, list: &str) -> Archive {
        const URL: &str = "http://127.0.0.1:9";
        cache.put(&format!("{URL}/DOCUMENTS/Songlengths.md5"), list.as_bytes());
        Archive {
            name: "Archive".into(),
            root: URL.into(),
            source: Source::hvsc,
            cache: cache.clone(),
            list: None,
        }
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
        let mut archives = vec![offline(&Cache::new(Some(kept.path().into())), &list)];
        add_folders(&mut archives, &[folder.path().into()], None, &[]);
        let (collections, finder) = open(archives);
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
        let mut browser = Browser::new(collections).with_finder(finder);
        browser.prepare(false);
        wait_until(|| {
            browser.poll();
            !browser.is_busy()
        });
        assert_eq!(browser.search("delta"), Ok(None));
        let view = browser.view();
        assert_eq!(view.rows.len(), 1);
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
        add_folders(&mut archives, &[folder.path().into()], None, &[]);
        let native = Native(archives.iter().map(Root::of).collect());
        let address = format!("{root}/a.sid");
        assert_eq!(now(native.download(&address)).unwrap(), b"x");
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let stuck = move |_: &crate::collection::drive::Pulse| Ok(wait.recv().is_ok());
        assert!(native.0[0].drive.ask(GLANCE, stuck).is_err());
        assert!(now(native.download(&address)).is_err());
        assert!(now(native.list(&root)).is_err());
        drop(release);
        wait_until(|| now(native.list(&root)).is_ok());
    }
}
