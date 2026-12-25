// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Finds and loads music for old computers, wherever it is kept.
//!
//! A [`Catalog`] hides where tunes come from: search or browse it, and load what you
//! find by its [`TuneId`]. So far it has the C64 tunes of HVSC.
//!
//! It has no threads, files or networks of its own. Those are up to your [`Host`],
//! so that the same catalog works in a browser, which may not block.
//!
//! ```
//! use retro_catalog::{Catalog, Host, Query};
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
//!     async fn keep(&self, _: &str, _: &[u8]) {}
//! }
//!
//! # async fn example() -> io::Result<()> {
//! let catalog = Catalog::new(Web, "https://example.org/HVSC/C64Music");
//! catalog.prepare(false).await?;
//! if let Some(found) = catalog.search(&Query::new("hubbard commando"), 10) {
//!     for tune in found.tunes {
//!         println!("{}: {} bytes", tune.title, catalog.load(&tune.id).await?.bytes.len());
//!     }
//! }
//! # Ok(())
//! # }
//! ```

#![deny(missing_docs)]

mod hvsc;
mod index;
mod names;
mod turns;

pub use names::{Checksum, ParseError, TuneId};

use hvsc::{Notes, Songs};
use index::Index;
use std::io;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use turns::Turns;

/// What the catalog needs from the world around it.
#[expect(async_fn_in_trait, reason = "browsers cannot promise `Send`")]
pub trait Host {
    /// The contents of `address`, which starts with a URL given to the catalog.
    ///
    /// # Errors
    /// If there is nothing there, or no way to get it.
    async fn download(&self, address: &str) -> io::Result<Vec<u8>>;
    /// What was last kept for `address`, if it is still here.
    async fn kept(&self, address: &str) -> Option<Vec<u8>>;
    /// Keeps `bytes` for `address`, replacing any others. A failure only costs speed.
    async fn keep(&self, address: &str, bytes: &[u8]);
}

/// Music from every source.
pub struct Catalog<H> {
    host: H,
    /// Without a `/` at the end.
    hvsc_url: String,
    /// Locked only to look at or to swap, and never while waiting.
    index: RwLock<Index>,
    /// For loading lists: an old one that arrives late must not replace a new one,
    /// neither here nor where the host keeps it.
    turns: Turns,
}

/// What to search for.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Query {
    /// Words that must all be there.
    pub text: String,
}

impl Query {
    /// Anything with these words.
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// How many there are.
    pub total: usize,
    /// The first of them.
    pub tunes: Vec<Tune>,
    /// If not, a later search may find more, as some lists are not here yet.
    pub is_complete: bool,
}

/// A tune, as far as the lists tell.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tune {
    /// What to [`load`](Catalog::load) it by.
    pub id: TuneId,
    /// What it is called.
    pub title: String,
    /// Who made it, as the source writes it: often the surname first.
    pub author: Option<String>,
    /// More about it, such as the name of a subsong, or whose music it covers.
    pub about: Option<String>,
    /// The kind of file.
    pub format: &'static str,
    /// The collection it is from, to show or to thank.
    pub source: &'static str,
    /// Of its file, if the source publishes that.
    pub checksum: Option<Checksum>,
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
}

/// Something in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Something to open.
    Folder {
        /// What to [`browse`](Catalog::browse).
        path: String,
        /// The last part of the path.
        name: String,
    },
    /// Something to play.
    Tune(Tune),
}

impl Entry {
    fn folder(parent: &str, name: &str) -> Self {
        let path = match parent {
            "" => name.to_string(),
            _ => format!("{parent}/{name}"),
        };
        let name = name.to_string();
        Self::Folder { path, name }
    }
}

impl<H: Host> Catalog<H> {
    /// An empty one, until [`prepare`](Self::prepare). `hvsc_url` is that of the
    /// folder with `DOCUMENTS` in it.
    pub fn new(host: H, hvsc_url: &str) -> Self {
        Self {
            host,
            hvsc_url: hvsc_url.trim_end_matches('/').to_string(),
            index: RwLock::default(),
            turns: Turns::default(),
        }
    }

    /// Loads the lists that are not here yet, from what was kept if possible;
    /// `refresh` downloads all of them again. Until that is done, or if it is given
    /// up, everything else goes by the old ones.
    ///
    /// Calls take turns, so keep polling or drop one that has begun.
    ///
    /// # Errors
    /// Why a list could not be had. Others may be new, and old ones stay.
    pub async fn prepare(&self, refresh: bool) -> io::Result<()> {
        let _turn = self.turns.take().await;
        let songs = self.load_list(hvsc::SONGLENGTHS, refresh, Songs::parse, |it| &mut it.songs);
        // Already of use while the other list loads.
        let songs = songs.await;
        let notes = self.load_list(hvsc::STIL, refresh, Notes::parse, |it| &mut it.notes);
        songs.and(notes.await)
    }

    /// Puts the list at `path` in its `place` in the index, where only a refresh
    /// replaces one that is there.
    async fn load_list<T>(
        &self,
        path: &str,
        refresh: bool,
        parse: fn(&[u8]) -> io::Result<T>,
        place: fn(&mut Index) -> &mut Option<Arc<T>>,
    ) -> io::Result<()> {
        let address = self.address(path);
        let is_here = || place(&mut self.index()).is_some();
        let put = |list| self.update(|index| *place(index) = Some(Arc::new(list)));
        let use_kept = async || {
            let list = parse(&self.host.kept(&address).await?).ok()?;
            put(list);
            Some(())
        };
        if !refresh && (is_here() || use_kept().await.is_some()) {
            return Ok(());
        }
        let result = self.download_list(&address, parse).await.map(put);
        if refresh && result.is_err() && !is_here() {
            use_kept().await;
        }
        result
    }

    /// Nothing that `parse` refuses is kept: servers may answer with something else,
    /// such as a login page.
    async fn download_list<T>(
        &self,
        address: &str,
        parse: fn(&[u8]) -> io::Result<T>,
    ) -> io::Result<T> {
        let bytes = self.host.download(address).await?;
        let list = parse(&bytes)?;
        self.host.keep(address, &bytes).await;
        Ok(list)
    }

    /// Tunes with every word of the query in their path, names, or what they cover,
    /// sorted by path; at most `limit`. `None` until there is a list to search.
    pub fn search(&self, query: &Query, limit: usize) -> Option<Found> {
        self.index().search(&query.text, limit)
    }

    /// What is in `folder`, sorted for people; `""` is the top. Empty if there is no
    /// such folder, and `None` until there is a list to look in.
    pub fn browse(&self, folder: &str) -> Option<Vec<Entry>> {
        self.index().browse(folder)
    }

    /// What the lists tell about a tune, if they have it.
    pub fn tune(&self, id: &TuneId) -> Option<Tune> {
        self.index().find(id)
    }

    /// The tune that came from `origin`, if that is an address in a collection.
    pub fn find(&self, origin: &str) -> Option<TuneId> {
        let path = origin.strip_prefix(&self.hvsc_url)?.strip_prefix('/')?;
        TuneId::in_hvsc(path)
    }

    /// How long each subsong of the file with this checksum lasts, wherever the file
    /// is from.
    pub fn lengths(&self, checksum: &Checksum) -> Option<Vec<Duration>> {
        self.index().lengths(checksum)
    }

    /// Loads a tune, from what was kept if that is still right. Needs no lists, but
    /// only they can tell when a tune has changed.
    ///
    /// # Errors
    /// If the tune is nowhere to be had, or its address has something else.
    pub async fn load(&self, id: &TuneId) -> io::Result<Loaded> {
        let path = id.hvsc_path();
        let origin = self.address(path);
        let bytes = self.tune_file(&origin, self.index().checksum(id)).await?;
        Ok(Loaded {
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            checksum: Checksum::of(&bytes),
            origin,
            bytes,
        })
    }

    /// The file at `address`, best with the `expected` checksum. Without one that has
    /// it, an old file is better than a new one, which may have been cut short.
    async fn tune_file(&self, address: &str, expected: Option<Checksum>) -> io::Result<Vec<u8>> {
        let is_right = |bytes: &[u8]| expected.is_none_or(|it| Checksum::of(bytes) == it);
        let kept = self.host.kept(address).await;
        let kept = kept.filter(|bytes| hvsc::is_sid(bytes));
        if let Some(kept) = kept.as_ref().filter(|bytes| is_right(bytes)) {
            return Ok(kept.clone());
        }
        match self.host.download(address).await {
            // If not as listed, the server may be newer than the list.
            Ok(new) if hvsc::is_sid(&new) && (is_right(&new) || kept.is_none()) => {
                self.host.keep(address, &new).await;
                Ok(new)
            }
            Ok(_) => kept.ok_or_else(|| hvsc::wrong(address)),
            Err(why) => kept.ok_or(why),
        }
    }

    /// The index as it is now, for as long as the caller likes.
    fn index(&self) -> Index {
        let index = self.index.read().unwrap_or_else(PoisonError::into_inner);
        index.clone()
    }

    fn update(&self, change: impl FnOnce(&mut Index)) {
        let mut new = self.index.write().unwrap_or_else(PoisonError::into_inner);
        let old = new.clone();
        change(&mut new);
        // Freeing the old one takes a while, and nobody should wait for it.
        drop(new);
        drop(old);
    }

    /// Where the file at `path` in HVSC is.
    fn address(&self, path: &str) -> String {
        format!("{}/{path}", self.hvsc_url)
    }
}
