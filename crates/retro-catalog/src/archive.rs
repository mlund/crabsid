// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Archives that publish a list of their files, but no checksums. Some of their tunes
//! need several files.

use crate::address::{decode, encode};
use crate::kept::Kept;
use crate::saved;
use crate::shared::Shared;
use crate::source::Snapshot;
use crate::table::{Row, Table, folder, is_plain, name};
use crate::turns::Turns;
use crate::{Checksum, Companion, File, Host, Loaded, Platform, SourceId, wrong};
use std::io;
use std::sync::Arc;

/// A few more than any tune has now. A folder full of texts must not turn one tune into
/// hundreds of downloads.
const MOST_COMPANIONS: usize = 16;

/// Marks a list that was kept.
const LIST_FORMAT: &[u8] = b"retro-catalog list 2\n";
/// The same, from before refreshes were counted.
const UNCOUNTED: &[u8] = b"retro-catalog list 1\n";

fn is_silence(why: &io::Error) -> bool {
    why.kind() == io::ErrorKind::TimedOut
}

/// Whether another list may lead to the tune that was `found` so: this one may be older
/// than the tune, or name files that are no longer there. A server that is silent would
/// only make the user wait twice.
fn may_be_outdated(found: Option<&io::Result<Files>>) -> bool {
    found.is_none_or(|files| files.as_ref().is_err_and(|why| !is_silence(why)))
}

/// A list that was kept, and how many refreshes there were.
fn opened(kept: &[u8]) -> Option<(&[u8], u64)> {
    if let Some(list) = saved::open(UNCOUNTED, kept) {
        return Some((list.rest(), 0));
    }
    let mut list = saved::open(LIST_FORMAT, kept)?;
    let refreshes = list.number()?;
    Some((list.rest(), refreshes))
}

/// Tells one state of an archive from others. A list may stay the same when files are
/// corrected, so each refresh counts as a new one.
fn edition(list: &[u8], refreshes: u64) -> Checksum {
    let list = Checksum::of(list);
    Checksum::of(&[&list.bytes()[..], &refreshes.to_le_bytes()].concat())
}

/// How an archive that publishes a list of its files is laid out. Paths are below its
/// [`folder`](Self::folder), with `/` between their parts.
pub trait Layout: Send + Sync {
    /// Where the list is, below the root.
    fn list(&self) -> &str;

    /// The folder below the root that the files are in; `""` if that is the root.
    fn folder(&self) -> &str;

    /// Every file in the list that may be of use, in any order.
    ///
    /// # Errors
    /// If it is no list, such as the page of a server that is busy.
    fn read(&self, list: &[u8]) -> io::Result<Vec<File>>;

    /// What a path tells about a tune; `None` if it is not that of one. Paths may come
    /// from anywhere.
    fn tune(&self, path: &str) -> Option<Names>;

    /// That of the tune at `path`, for the few where someone has looked.
    fn checksum(&self, _path: &str) -> Option<Checksum> {
        None
    }

    /// Improves the names of all tunes by what they tell together, such as the album that
    /// several are from.
    fn compare(&self, _tunes: &mut [Names]) {}

    /// Which of the files `beside` a tune it may need, the most important first.
    fn companions<'a>(&self, tune: &str, beside: &[&'a str]) -> Vec<&'a str>;
}

/// What the path of a tune tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    /// What it is called.
    pub title: String,
    /// What it belongs to, such as a game, if the path tells.
    pub album: Option<String>,
    /// Who made it, if known.
    pub author: Option<String>,
    /// The kind of file.
    pub format: &'static str,
    /// What it was made for.
    pub platform: Platform,
}

/// An archive, as far as its list is here.
pub struct Archive {
    layout: Box<dyn Layout>,
    state: Shared<State>,
}

#[derive(Clone, Default)]
struct State {
    list: Option<Arc<List>>,
    /// Whether the server has answered this session with a list, or what it has instead,
    /// so that asking again is of little use.
    has_answered: bool,
    /// Whether a download has timed out since the last one that arrived.
    is_silent: bool,
}

struct List {
    /// Tells it from any other.
    edition: Checksum,
    /// How often the user has asked for a new one.
    refreshes: u64,
    /// Sorted by path, with each path once.
    files: Vec<File>,
    /// Of those that are tunes.
    table: Arc<Table>,
}

/// The files of a tune, itself first.
type Files = Vec<(String, Vec<u8>)>;

impl Archive {
    pub fn new(layout: impl Layout + 'static) -> Self {
        Self {
            layout: Box::new(layout),
            state: Shared::default(),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let list = self.state.get().list;
        Snapshot {
            is_complete: list.is_some(),
            table: list.map(|list| Arc::clone(&list.table)),
        }
    }

    /// Whether `path` can be that of a tune, and leads nowhere else.
    pub fn is_tune(&self, path: &str) -> bool {
        is_plain(path) && self.layout.tune(path).is_some()
    }

    fn folder(&self) -> &str {
        self.layout.folder()
    }

    /// The path in an address that starts below the root.
    pub fn locate(&self, address: &str) -> Option<String> {
        let path = match self.folder() {
            "" => address,
            folder => address.strip_prefix(folder)?.strip_prefix('/')?,
        };
        decode(path)
    }

    /// Loads the list if it is not here yet, or with `refresh` a new one. Only for
    /// whoever has the turn.
    pub async fn prepare(&self, host: &impl Host, id: &SourceId, refresh: bool) -> io::Result<()> {
        // Also before a refresh, which counts from the one before.
        let is_here = self.has_list() || self.use_kept(host, id).await;
        match is_here && !refresh {
            true => Ok(()),
            false => self.renew(host, id, refresh).await,
        }
    }

    fn has_list(&self) -> bool {
        self.state.get().list.is_some()
    }

    /// Whether there was a list to use.
    async fn use_kept(&self, host: &impl Host, id: &SourceId) -> bool {
        let kept = host.kept(&self.list_address(id)).await;
        let list = kept.and_then(|bytes| {
            let (list, refreshes) = opened(&bytes)?;
            self.read(id, list, refreshes).ok()
        });
        let is_here = list.is_some();
        if let Some(list) = list {
            self.put(list);
        }
        is_here
    }

    async fn renew(&self, host: &impl Host, id: &SourceId, refresh: bool) -> io::Result<()> {
        let address = self.list_address(id);
        let bytes = host.download(&address).await?;
        self.state.update(|state| {
            state.has_answered = true;
            state.is_silent = false;
        });
        // Before it is kept, as servers may answer with something else.
        let mut refreshes = self.state.get().list.map_or(0, |list| list.refreshes);
        if refresh {
            // Another program may have had a refresh since we looked.
            let kept = host.kept(&address).await;
            let others = kept.and_then(|kept| Some(opened(&kept)?.1));
            refreshes = refreshes.max(others.unwrap_or(0)) + 1;
        }
        let list = self.read(id, &bytes, refreshes)?;
        // Used before it is kept, as we don't ask again if the caller gives up now.
        self.put(list);
        // Only a loss of speed, as the list can be had again. Sealed, as tunes would
        // lose their companions with a part of it.
        let body = [&refreshes.to_le_bytes(), &bytes[..]].concat();
        let _ = host.keep(&address, &saved::seal(LIST_FORMAT, &body)).await;
        Ok(())
    }

    fn put(&self, list: List) {
        let list = Arc::new(list);
        self.state.update(|state| state.list = Some(list));
    }

    fn list_address(&self, id: &SourceId) -> String {
        id.address(self.layout.list())
    }

    fn read(&self, id: &SourceId, bytes: &[u8], refreshes: u64) -> io::Result<List> {
        let files = self.layout.read(bytes)?;
        let mut files: Vec<_> = files.into_iter().filter(|it| is_plain(&it.path)).collect();
        files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        files.dedup_by(|a, b| a.path == b.path);
        let table = Table::new(self.rows(&files));
        if table.rows().is_empty() {
            return Err(wrong(&self.list_address(id)));
        }
        Ok(List {
            edition: edition(bytes, refreshes),
            refreshes,
            files,
            table: Arc::new(table),
        })
    }

    fn rows(&self, files: &[File]) -> Vec<Row> {
        let tune = |file: &File| Some((file.path.clone(), self.layout.tune(&file.path)?));
        let (paths, mut names): (Vec<_>, Vec<_>) = files.iter().filter_map(tune).unzip();
        self.layout.compare(&mut names);
        let rows = paths.iter().zip(names);
        let row = |(path, names): (&String, _)| {
            let mut row = Row::listed(path, names);
            row.checksum = self.layout.checksum(path);
            row
        };
        rows.map(row).collect()
    }

    /// The tune at `path` with all it needs. A playlist may start with one before
    /// anyone has prepared us, or name one that is newer than the list here.
    pub async fn load(
        &self,
        host: &impl Host,
        id: &SourceId,
        turns: &Turns,
        path: &str,
    ) -> io::Result<Loaded> {
        let list = self.any_list(host, id, turns).await;
        let mut found = self.listed(host, id, list.as_deref(), path).await;
        if may_be_outdated(found.as_ref()) {
            let newer = self.newer_list(host, id, turns, list.as_deref()).await;
            if newer.is_some() {
                found = self.listed(host, id, newer.as_deref(), path).await;
            }
        }
        let files = match found {
            Some(files) => files?,
            None => self.unlisted(host, id, path).await?,
        };
        loaded(self.origin(id, path), files)
    }

    /// What was kept while the tune was listed, or else what the server has at `path`.
    /// Nobody knows whether that is right, or what else it takes.
    async fn unlisted(&self, host: &impl Host, id: &SourceId, path: &str) -> io::Result<Files> {
        if let Some(kept) = self.kept(host, id, path).await {
            return Ok(kept.files);
        }
        let bytes = self.download(host, id, path).await?;
        Ok(vec![(path.to_string(), bytes)])
    }

    async fn kept(&self, host: &impl Host, id: &SourceId, path: &str) -> Option<Kept> {
        Kept::decode(&host.kept(&self.origin(id, path)).await?)
    }

    async fn any_list(&self, host: &impl Host, id: &SourceId, turns: &Turns) -> Option<Arc<List>> {
        if !self.has_list() {
            let _turn = turns.take().await;
            // Whoever had the turn before may have loaded it, or got something else.
            if !self.state.get().has_answered {
                let _ = self.prepare(host, id, false).await;
            }
        }
        self.state.get().list
    }

    /// Another list than `old`, if there may be a newer one.
    async fn newer_list(
        &self,
        host: &impl Host,
        id: &SourceId,
        turns: &Turns,
        old: Option<&List>,
    ) -> Option<Arc<List>> {
        let is_old = |list: &Arc<List>| old.is_some_and(|old| old.edition == list.edition);
        let _turn = turns.take().await;
        let state = self.state.get();
        if state.list.as_ref().is_some_and(is_old) && !state.has_answered {
            let _ = self.renew(host, id, false).await;
        }
        self.state.get().list.filter(|list| !is_old(list))
    }

    /// The files of the tune at `path`; `None` if it is not in the `list`.
    async fn listed(
        &self,
        host: &impl Host,
        id: &SourceId,
        list: Option<&List>,
        path: &str,
    ) -> Option<io::Result<Files>> {
        let list = list?;
        let parts = self.parts(list, path)?;
        Some(self.all_files(host, id, list, &parts).await)
    }

    /// Files kept since before the `list` was renewed may have changed, but will do if
    /// the server cannot give all of the new ones.
    async fn all_files(
        &self,
        host: &impl Host,
        id: &SourceId,
        list: &List,
        parts: &[&File],
    ) -> io::Result<Files> {
        let path = &parts[0].path;
        let mut kept = self.kept(host, id, path).await;
        let is_new = |kept: &mut Kept| kept.edition == list.edition && fits(&kept.files, parts);
        if let Some(kept) = kept.take_if(is_new) {
            return Ok(kept.files);
        }
        // One wait is enough to find that out.
        if let Some(kept) = kept.take_if(|_| self.state.get().is_silent) {
            return Ok(kept.files);
        }
        let files = self.download_all(host, id, parts).await;
        match files.and_then(|files| self.if_current(list, files)) {
            Ok(files) => {
                let new = Kept {
                    edition: list.edition,
                    files,
                };
                // Only a loss of speed. All in one, as an old tune may not fit new samples.
                let _ = host.keep(&self.origin(id, path), &new.encode()).await;
                Ok(new.files)
            }
            Err(why) => kept.map(|kept| kept.files).ok_or(why),
        }
    }

    /// The `files`, unless there is another list by now: some may be from before it, and
    /// others from after.
    fn if_current(&self, list: &List, files: Files) -> io::Result<Files> {
        let current = self.state.get().list;
        let is_current = current.is_some_and(|it| it.edition == list.edition);
        let changed = || io::Error::other("the archive changed while loading");
        is_current.then_some(files).ok_or_else(changed)
    }

    async fn download_all(
        &self,
        host: &impl Host,
        id: &SourceId,
        parts: &[&File],
    ) -> io::Result<Files> {
        let mut files = vec![];
        for part in parts {
            let bytes = self.download(host, id, &part.path).await?;
            // All that gives away a login page: not every format shows in the content.
            if bytes.len() as u64 != part.size {
                let why = format!("{} is not as listed; a refresh may help", part.path);
                return Err(io::Error::new(io::ErrorKind::InvalidData, why));
            }
            files.push((part.path.clone(), bytes));
        }
        Ok(files)
    }

    async fn download(&self, host: &impl Host, id: &SourceId, path: &str) -> io::Result<Vec<u8>> {
        let result = host.download(&id.request(&self.below_root(path))).await;
        match &result {
            Ok(_) => self.state.update(|state| state.is_silent = false),
            Err(why) if is_silence(why) => self.state.update(|state| state.is_silent = true),
            Err(_) => (),
        }
        result
    }

    fn below_root(&self, path: &str) -> String {
        match self.folder() {
            "" => path.to_string(),
            folder => format!("{folder}/{path}"),
        }
    }

    /// The address of what is at `path`, as people read it.
    pub fn origin(&self, id: &SourceId, path: &str) -> String {
        id.address(&self.below_root(&encode(path)))
    }

    /// Every file it takes to play `tune`, itself first; `None` if it is not here.
    fn parts<'a>(&self, list: &'a List, tune: &str) -> Option<Vec<&'a File>> {
        let main = list.file(tune).filter(|_| self.is_tune(tune))?;
        let beside: Vec<_> = list.beside(tune).collect();
        let names: Vec<_> = beside.iter().map(|file| name(&file.path)).collect();
        let companions = self.layout.companions(tune, &names).into_iter();
        let companions = companions.take(MOST_COMPANIONS);
        let files = companions.filter_map(|wanted| {
            let mut beside = beside.iter();
            beside.find(|file| name(&file.path) == wanted).copied()
        });
        Some([main].into_iter().chain(files).collect())
    }
}

impl List {
    fn file(&self, path: &str) -> Option<&File> {
        let at = self.files.binary_search_by(|it| it.path.as_str().cmp(path));
        Some(&self.files[at.ok()?])
    }

    /// The other files in the folder of the one at `path`.
    fn beside(&self, path: &str) -> impl Iterator<Item = &File> {
        let folder = folder(path);
        let start = self.files.partition_point(|it| *it.path < *folder);
        let below = self.files[start..].iter();
        let below = below.take_while(move |it| it.path.starts_with(folder));
        below.filter(move |it| !it.path[folder.len()..].contains('/') && it.path != path)
    }
}

/// Whether `files` can be what is listed as `parts`.
fn fits(files: &Files, parts: &[&File]) -> bool {
    let files = files.iter().map(|(path, bytes)| (path, bytes.len() as u64));
    files.eq(parts.iter().map(|part| (&part.path, part.size)))
}

fn loaded(origin: String, files: Files) -> io::Result<Loaded> {
    let mut files = files.into_iter();
    let (path, bytes) = files.next().ok_or(io::ErrorKind::NotFound)?;
    let companions = files.map(|(path, bytes)| Companion {
        name: name(&path).to_string(),
        bytes,
    });
    Ok(Loaded {
        origin,
        name: name(&path).to_string(),
        checksum: Checksum::of(&bytes),
        bytes,
        companions: companions.collect(),
    })
}
