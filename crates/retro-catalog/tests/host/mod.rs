// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! A world in memory.

#![allow(dead_code, reason = "each test file uses other parts of it")]

pub mod sid;

use retro_catalog::{Catalog, Checksum, File, Found, Host, Listing, Query, Source, SourceId};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::future::poll_fn;
use std::io;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// A server, and what was kept from it.
#[derive(Default)]
pub struct Fake {
    server: RefCell<HashMap<String, Vec<u8>>>,
    kept: RefCell<HashMap<String, Vec<u8>>>,
    downloads: Cell<usize>,
    /// Files on disk by address, with the time of the last change.
    disk: RefCell<BTreeMap<String, (Vec<u8>, usize)>>,
    clock: Cell<usize>,
    /// Addresses on disk without permission to read them.
    locked: RefCell<Vec<String>>,
    /// Addresses of files on disk that were read since the last look.
    reads: RefCell<Vec<String>>,
    /// Whether each step first makes the caller wait, as a browser does.
    pub is_slow: Cell<bool>,
    /// Whether the server takes requests, but answers none.
    pub is_silent: Cell<bool>,
    /// Whether nothing more can be kept.
    pub has_full_disk: Cell<bool>,
    /// Whether what is kept is there at once, but the caller only hears of it later.
    pub answers_late: Cell<bool>,
    /// The root of a drive that never answers.
    pub stuck: RefCell<Option<String>>,
    /// Whether a missing drive leaves an empty folder in its place.
    pub leaves_folders: Cell<bool>,
    lists: Cell<usize>,
}

impl Fake {
    pub fn with(self, address: &str, bytes: impl AsRef<[u8]>) -> Self {
        self.serve(address, bytes);
        self
    }

    pub fn serve(&self, address: &str, bytes: impl AsRef<[u8]>) {
        let bytes = bytes.as_ref().to_vec();
        self.server.borrow_mut().insert(address.into(), bytes);
    }

    pub fn remove(&self, address: &str) {
        self.server.borrow_mut().remove(address);
    }

    pub fn go_offline(&self) {
        self.server.borrow_mut().clear();
    }

    /// How many downloads were tried since the last call.
    pub fn downloads(&self) -> usize {
        self.downloads.take()
    }

    /// Puts a file on disk, or a new one in its place.
    pub fn write(&self, address: &str, bytes: impl AsRef<[u8]>) {
        self.clock.update(|time| time + 1);
        let file = (bytes.as_ref().to_vec(), self.clock.get());
        self.disk.borrow_mut().insert(address.into(), file);
    }

    /// Removes everything on disk whose address starts with `start`.
    pub fn delete(&self, start: &str) {
        self.disk
            .borrow_mut()
            .retain(|it, _| !it.starts_with(start));
    }

    /// Takes away the permission to read a file, or a folder and all below it.
    pub fn lock(&self, address: &str) {
        self.locked.borrow_mut().push(address.into());
    }

    pub fn unlock(&self) {
        self.locked.borrow_mut().clear();
    }

    /// Which files on disk were read since the last call.
    pub fn reads(&self) -> Vec<String> {
        self.reads.take()
    }

    /// How many listings were asked for since the last call.
    pub fn lists(&self) -> usize {
        self.lists.take()
    }

    /// The addresses of everything that was kept.
    pub fn all_kept(&self) -> Vec<String> {
        self.kept.borrow().keys().cloned().collect()
    }

    /// Changes everything that was kept, as a bad disk would.
    pub fn damage(&self, change: impl Fn(&mut Vec<u8>)) {
        self.kept.borrow_mut().values_mut().for_each(change);
    }

    fn lock_on(&self, address: &str) -> Option<String> {
        let locked = self.locked.borrow();
        let is_in = |lock: &&String| is_below(address, lock);
        locked.iter().find(is_in).cloned()
    }

    fn read(&self, address: &str) -> Option<io::Result<Vec<u8>>> {
        let bytes = self.disk.borrow().get(address)?.0.clone();
        self.reads.borrow_mut().push(address.into());
        Some(match self.lock_on(address) {
            Some(_) => Err(io::ErrorKind::PermissionDenied.into()),
            None => Ok(bytes),
        })
    }

    /// Files can be listed without permission to read them, unlike folders.
    fn listing(&self, root: &str) -> io::Result<Listing> {
        let mut listing = Listing::default();
        let below =
            |address: &str| Some(address.strip_prefix(root)?.strip_prefix('/')?.to_string());
        for (address, (bytes, time)) in self.disk.borrow().iter() {
            let Some(path) = below(address) else {
                continue;
            };
            match self.lock_on(address).filter(|lock| lock != address) {
                Some(folder) => listing.unreadable.extend(below(&folder)),
                None => listing.files.push(File {
                    path,
                    size: bytes.len() as u64,
                    stamp: time.to_string(),
                }),
            }
        }
        listing.unreadable.dedup();
        match listing == Listing::default() {
            true => Err(io::ErrorKind::NotFound.into()),
            false => Ok(listing),
        }
    }

    async fn wait(&self) {
        let mut is_ready = !self.is_slow.get();
        poll_fn(|_| match std::mem::replace(&mut is_ready, true) {
            true => Poll::Ready(()),
            false => Poll::Pending,
        })
        .await;
    }
}

fn is_below(address: &str, folder: &str) -> bool {
    let rest = address.strip_prefix(folder);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Host for &Fake {
    async fn list(&self, root: &str) -> io::Result<Listing> {
        self.lists.update(|count| count + 1);
        if self.stuck.borrow().as_deref() == Some(root) {
            std::future::pending::<()>().await;
        }
        // As it was when asked.
        let mut listing = self.listing(root);
        if self.leaves_folders.get() {
            listing = Ok(listing.unwrap_or_default());
        }
        self.wait().await;
        listing
    }

    async fn download(&self, address: &str) -> io::Result<Vec<u8>> {
        if let Some(file) = self.read(address) {
            self.wait().await;
            return file;
        }
        self.downloads.set(self.downloads.get() + 1);
        // As the server had it when asked, however long it takes to arrive.
        let bytes = self.server.borrow().get(address).cloned();
        self.wait().await;
        if self.is_silent.get() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        bytes.ok_or_else(|| io::Error::other("offline"))
    }

    async fn kept(&self, address: &str) -> Option<Vec<u8>> {
        // Read when asked and delivered later, as by a browser's storage.
        let bytes = self.kept.borrow().get(address).cloned();
        self.wait().await;
        bytes
    }

    async fn keep(&self, address: &str, bytes: &[u8]) -> io::Result<()> {
        self.wait().await;
        if self.has_full_disk.get() {
            return Err(io::ErrorKind::StorageFull.into());
        }
        self.kept.borrow_mut().insert(address.into(), bytes.into());
        let mut is_told = !self.answers_late.get();
        poll_fn(|_| match std::mem::replace(&mut is_told, true) {
            true => Poll::Ready(Ok(())),
            false => Poll::Pending,
        })
        .await
    }
}

/// The result of `future`, which must not have to wait.
pub fn now<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("had to wait"),
    }
}

/// How far a caller lets `future` come: to its `waits`-th wait, where it gives up.
/// Says whether that was before the end.
pub fn abandon<T>(future: impl Future<Output = T>, waits: usize) -> bool {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    (0..waits).all(|_| future.as_mut().poll(&mut context).is_pending())
}

pub const MUSIC: &str = "/home/me/Music";

/// A catalog with nothing but the folder `MUSIC`.
pub struct Folder<H> {
    pub catalog: Catalog<H>,
    pub source: SourceId,
}

impl<H: Host> Folder<H> {
    pub fn new(host: H) -> Self {
        let mut catalog = Catalog::new(host);
        let source = catalog.add(Source::files(MUSIC));
        Self { catalog, source }
    }

    pub fn prepared(host: H) -> Self {
        let folder = Self::new(host);
        now(folder.prepare(false)).unwrap();
        folder
    }

    pub async fn prepare(&self, refresh: bool) -> io::Result<()> {
        self.catalog.prepare(&self.source, refresh).await
    }

    /// Everything that matches `text`, or `None` if there is nothing to search.
    pub fn search(&self, text: &str) -> Option<Found> {
        self.catalog.search(&Query::new(text), usize::MAX)
    }
}

/// A `Songlengths.md5` with these paths and files, each lasting ten seconds.
pub fn songlengths(songs: &[(&str, &[u8])]) -> String {
    let lines = songs.iter();
    let lines = lines.map(|(path, file)| format!("; /{path}\n{}=0:10\n", Checksum::of(file)));
    lines.collect()
}
