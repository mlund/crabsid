// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Finds and loads music for old computers, wherever it is kept.
//!
//! A [`Catalog`] hides where tunes come from: add each [`Source`], prepare it, then
//! search or browse, and load what you find by its [`TuneId`]. Sources are
//! HVSC, with its C64 tunes, Modland and UnExoticA, with their Amiga tunes, folders of the
//! user's own, and any archive that publishes a list of its files, once you describe its
//! [`Layout`].
//!
//! It has no threads, files or networks of its own. Those are up to your [`Host`],
//! so that the same catalog works in a browser, which may not block.
//!
//! ```
//! use retro_catalog::{Catalog, Host, Listing, Query, Source};
//! use std::io;
//!
//! # async fn fetch(_: &str) -> io::Result<Vec<u8>> { Err(io::ErrorKind::NotFound.into()) }
//! struct Web;
//!
//! impl Host for Web {
//!     async fn download(&self, address: &str) -> io::Result<Vec<u8>> {
//!         fetch(address).await
//!     }
//!     // Keeping nothing is slow, but works.
//!     async fn kept(&self, _: &str) -> Option<Vec<u8>> {
//!         None
//!     }
//!     async fn keep(&self, _: &str, _: &[u8]) -> io::Result<()> {
//!         Ok(())
//!     }
//!     // Without files of its own.
//!     async fn list(&self, _: &str) -> io::Result<Listing> {
//!         Err(io::ErrorKind::Unsupported.into())
//!     }
//! }
//!
//! # async fn example() -> io::Result<()> {
//! let mut catalog = Catalog::new(Web);
//! let hvsc = catalog.add(Source::hvsc("https://example.org/HVSC/C64Music"));
//! catalog.prepare(&hvsc, false).await?;
//! if let Some(found) = catalog.search(&Query::new("hubbard commando"), 10) {
//!     for tune in found.tunes {
//!         println!("{}: {} bytes", tune.title, catalog.load(&tune.id).await?.bytes.len());
//!     }
//! }
//! # Ok(())
//! # }
//! ```

#![deny(missing_docs)]

pub mod address;
mod archive;
mod hvsc;
mod index;
mod kept;
mod lha;
mod loading;
mod local;
mod modland;
mod names;
mod namesakes;
mod records;
mod saved;
mod shared;
mod sid;
mod source;
mod table;
mod turns;
mod unexotica;
mod unzip;

pub use archive::{Layout, Names};
pub use names::{Checksum, ParseError, TuneId};
pub use namesakes::namesakes;
pub use source::{Source, SourceId};

use index::Index;
use std::io;
use std::time::Duration;

/// What the catalog needs from the world around it.
#[expect(async_fn_in_trait, reason = "browsers cannot promise `Send`")]
pub trait Host {
    /// The contents of `address`, which starts with the root of a source: a URL, or a
    /// file from a [`list`](Self::list). Should give up on a server or drive that does
    /// not answer, as others may have the same.
    ///
    /// # Errors
    /// If there is nothing there, or no way to get it. [`io::ErrorKind::TimedOut`] if
    /// nobody answers, which saves the user from waiting for more of the same.
    async fn download(&self, address: &str) -> io::Result<Vec<u8>>;
    /// What was last kept for `address`, if it is still here. Addresses only name what
    /// is kept: nothing goes into the user's own folders.
    async fn kept(&self, address: &str) -> Option<Vec<u8>>;
    /// Keeps `bytes` for `address`, replacing any others: all of them or none. A host
    /// that never keeps anything may say that it did. Of several calls for an address,
    /// the last one must win, even if the caller gave up on an earlier one.
    ///
    /// # Errors
    /// If they are not kept, in which case the earlier ones should still be.
    async fn keep(&self, address: &str, bytes: &[u8]) -> io::Result<()>;
    /// The files below `root`, that of a [`Source::files`]: a folder on disk, or what a
    /// user picked in a browser.
    ///
    /// # Errors
    /// If `root` itself cannot be looked at, such as when its drive is missing.
    async fn list(&self, root: &str) -> io::Result<Listing>;
}

/// The files of a [`Host`], in any order. Paths start below the root, and have `/`
/// between their parts on any system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    /// All of them, music or not.
    pub files: Vec<File>,
    /// Files and folders that are there but could not be looked at, so that nobody
    /// takes what is in them for gone.
    pub unreadable: Vec<String>,
}

/// A file in a [`Listing`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Below the root.
    pub path: String,
    /// In bytes.
    pub size: u64,
    /// Another one when the file has changed, such as the time of that.
    pub stamp: String,
}

/// What music was made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Platform {
    /// The Commodore 64.
    C64,
    /// The Commodore Amiga.
    Amiga,
}

/// Music from every source.
pub struct Catalog<H> {
    host: H,
    /// In the order in which their copies of a tune are listed.
    sources: Vec<Source>,
}

/// What to search for.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Query {
    /// Words that must all be there.
    pub text: String,
    /// Only what is in these, although the words may be from elsewhere. `None` is all
    /// sources.
    pub sources: Option<Vec<SourceId>>,
    /// Only music for this one.
    pub platform: Option<Platform>,
    /// Only files of this kind, as in [`Tune::format`].
    pub format: Option<String>,
}

impl Query {
    /// Anything with these words.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    fn wants(&self, source: &Source) -> bool {
        let sources = self.sources.as_ref();
        sources.is_none_or(|those| those.contains(source.id()))
    }
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// How many there are.
    pub total: usize,
    /// The first of them from each source.
    pub tunes: Vec<Tune>,
    /// Archives with tunes in them, to [`open`](Catalog::open). They count in `total`, and
    /// towards the limit of their source.
    pub folders: Vec<Folder>,
    /// Those of which something is not here yet or could not be read, so that a later
    /// search may find more.
    /// This can be any, as words may come from every place of a tune.
    pub incomplete: Vec<SourceId>,
}

/// A folder that a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Folder {
    /// What it is in.
    pub source: SourceId,
    /// What to [`open`](Catalog::open).
    pub path: String,
    /// What to call it.
    pub name: String,
    /// Who made what is in it, if known.
    pub author: Option<String>,
}

/// Whether a file is music, for a [`Source::unexotica`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It is.
    Music,
    /// Little speaks for it, such as the end of its name. Such files are kept apart.
    Perhaps,
    /// It is not, or too large to play. Others may still need it.
    No,
}

/// A tune, as far as the sources tell. Identical files are one tune.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tune {
    /// What to [`load`](Catalog::load) it by.
    pub id: TuneId,
    /// What it is called.
    pub title: String,
    /// Who made it, as the source writes it: often the surname first.
    pub author: Option<String>,
    /// What it belongs to, such as a game or a demo, if known.
    pub album: Option<String>,
    /// More about it, such as the name of a subsong, or whose music it covers.
    pub about: Option<String>,
    /// The kind of file, if known.
    pub format: Option<&'static str>,
    /// What it was made for.
    pub platform: Platform,
    /// How long each subsong lasts, if any copy tells; otherwise empty.
    pub lengths: Vec<Duration>,
    /// Of its file, if the source tells. Without one, copies elsewhere are other tunes.
    pub checksum: Option<Checksum>,
    /// Everywhere it is, in the order in which the sources were added.
    pub locations: Vec<Location>,
}

/// One of the places where a tune is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Location {
    /// What it is in.
    pub source: SourceId,
    /// Where it is there, as in [`browse`](Catalog::browse).
    pub path: String,
    /// Its address, for a playlist; [`find`](Catalog::find) leads back.
    pub origin: String,
}

/// A tune, ready to play.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Loaded {
    /// Its address, for a playlist; [`find`](Catalog::find) leads back.
    pub origin: String,
    /// Of the file, from which players may tell its format.
    pub name: String,
    /// The file, exactly as it came.
    pub bytes: Vec<u8>,
    /// Of `bytes`.
    pub checksum: Checksum,
    /// What else it takes to play it, such as its samples.
    pub companions: Vec<Companion>,
}

/// A file that a tune needs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Companion {
    /// Its path from the folder of the tune, which most often is only a name.
    pub name: String,
    /// The file, exactly as it came.
    pub bytes: Vec<u8>,
}

/// Something in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Something to open.
    Folder {
        /// What to [`browse`](Catalog::browse) or [`open`](Catalog::open).
        path: String,
        /// What to call it, which may be more readable than the path.
        name: String,
    },
    /// Something to play.
    Tune {
        /// Where it is in the source.
        path: String,
        /// The last part of the path.
        name: String,
        /// The same for each copy of a file.
        tune: Box<Tune>,
    },
}

impl<H: Host> Catalog<H> {
    /// An empty one, without any source.
    pub const fn new(host: H) -> Self {
        let sources = vec![];
        Self { host, sources }
    }

    /// Adds a source, which has nothing until [`prepare`](Self::prepare). One with the
    /// same root as an earlier one is that one.
    pub fn add(&mut self, source: Source) -> SourceId {
        let id = source.id().clone();
        if self.source(&id).is_none() {
            self.sources.push(source);
        }
        id
    }

    /// Gets what is not here yet, from what was kept if possible; `refresh` looks for
    /// anything new. For files, the first call always does, but has what was kept
    /// ready before that; if it finds nothing at all where there were tunes, that counts
    /// as a missing drive. Until that is done, or if it is given up, everything else goes by
    /// what there was.
    ///
    /// Calls for one source take turns, so keep polling or drop one that has begun.
    ///
    /// # Errors
    /// Why something could not be had. The rest may be new, and what there was stays.
    pub async fn prepare(&self, source: &SourceId, refresh: bool) -> io::Result<()> {
        let source = self.source(source).ok_or(io::ErrorKind::NotFound)?;
        source.prepare(&self.host, refresh).await
    }

    /// Tunes with every word of the query in the path or names of any of their copies,
    /// or in what they cover; at most `limit` of each source, as one with many must not
    /// hide the others. Sorted by source, then by path. `None` if there is nothing to
    /// search, such as before any source is here.
    pub fn search(&self, query: &Query, limit: usize) -> Option<Found> {
        self.index().search(query, limit)
    }

    /// What is in `folder` of a source, sorted for people; `""` is the top. Empty if
    /// there is no such folder or only [`open`](Self::open) can tell, and `None` until
    /// there is something to look in.
    pub fn browse(&self, source: &SourceId, folder: &str) -> Option<Vec<Entry>> {
        self.index().browse(source, folder)
    }

    /// As [`browse`](Self::browse), but downloads what it takes: the source, if there is
    /// nothing to look in yet, or an archive that is a folder here.
    ///
    /// # Errors
    /// [`io::ErrorKind::NotFound`] if there is no such folder. Otherwise why it could not
    /// be had, or that nothing in it is music.
    pub async fn open(&self, source: &SourceId, folder: &str) -> io::Result<Vec<Entry>> {
        let known = self.source(source).ok_or(io::ErrorKind::NotFound)?;
        let entries = match known.open(&self.host, folder).await {
            Some(entries) => entries?,
            None => self.browse_prepared(source, folder).await?,
        };
        // Nothing at the top is only an empty source.
        if entries.is_empty() && !folder.is_empty() {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(entries)
    }

    async fn browse_prepared(&self, source: &SourceId, folder: &str) -> io::Result<Vec<Entry>> {
        if let Some(entries) = self.browse(source, folder) {
            return Ok(entries);
        }
        let result = self.prepare(source, false).await;
        // There may be something even if not all could be had.
        let why = || result.err().unwrap_or(io::ErrorKind::NotFound.into());
        self.browse(source, folder).ok_or_else(why)
    }

    /// What is known about a tune, if anything.
    pub fn tune(&self, id: &TuneId) -> Option<Tune> {
        self.index().find(id).or_else(|| match &id.0 {
            names::Target::Place(source, path) => self.source(source)?.describe(path),
            names::Target::Content(_) => None,
        })
    }

    /// What the `path` of an archive in a source tells about it, without opening it.
    pub fn folder(&self, source: &SourceId, path: &str) -> Option<Folder> {
        self.source(source)?.folder(path)
    }

    /// Whatever is at `origin`, if that can be a tune in one of the sources, which
    /// need not be prepared. The ID stays with the address, even if the file changes;
    /// [`tune`](Self::tune) has that of the content.
    pub fn find(&self, origin: &str) -> Option<TuneId> {
        let place = self.locate(origin)?;
        Some(TuneId::at(&place.source, &place.path))
    }

    /// As [`find`](Self::find), but tells the place.
    pub fn locate(&self, origin: &str) -> Option<Location> {
        let index = self.index();
        let places = self.sources.iter().filter_map(|source| {
            let path = source.locate(origin)?;
            let is_known = index.has(&TuneId::at(source.id(), &path));
            // With a folder inside another, the closer one is the better guess.
            let rank = (is_known, source.id().root().len());
            Some((rank, source, path))
        });
        let (_, source, path) = places.max_by_key(|(rank, ..)| *rank)?;
        Some(Location {
            source: source.id().clone(),
            origin: source.origin(&path),
            path,
        })
    }

    /// Whatever is at `path` of a source, if that can be a tune, as in
    /// [`find`](Self::find).
    pub fn at(&self, source: &SourceId, path: &str) -> Option<TuneId> {
        let source = self.source(source)?;
        source.is_tune(path).then(|| TuneId::at(source.id(), path))
    }

    /// How long each subsong of the file with this checksum lasts, wherever the file
    /// is from.
    pub fn lengths(&self, checksum: &Checksum) -> Option<Vec<Duration>> {
        self.index().lengths(*checksum)
    }

    fn source(&self, id: &SourceId) -> Option<&Source> {
        self.sources.iter().find(|source| source.id() == id)
    }

    /// Everything that is here now.
    fn index(&self) -> Index<'_> {
        Index::new(&self.sources)
    }
}

/// For something else at an address, such as a login page.
fn wrong(address: &str) -> io::Error {
    let why = format!("{address} is not what it should be");
    io::Error::new(io::ErrorKind::InvalidData, why)
}
