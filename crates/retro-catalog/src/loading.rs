// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Getting at the files themselves.

use crate::names::Target;
use crate::sid::is_sid;
use crate::table::name;
use crate::{Catalog, Checksum, Host, Loaded, Source, SourceId, TuneId, wrong};
use std::io;

/// One of several places with the same file.
struct Copy {
    is_local: bool,
    address: String,
}

impl<H: Host> Catalog<H> {
    /// Loads a tune: what was kept, or an identical local copy, or else a download.
    /// Local files are never kept.
    ///
    /// An ID from [`find`](Self::find) needs no preparation, but only that can tell when
    /// a tune has changed. For any other ID, the origin is that of the first location;
    /// if you began with an address, hold on to that one.
    ///
    /// # Errors
    /// If the tune is nowhere to be had, or its address has something else.
    pub async fn load(&self, id: &TuneId) -> io::Result<Loaded> {
        match &id.0 {
            Target::Content(checksum) => self.load_content(*checksum).await,
            Target::Place(source, path) => self.load_place(source, path).await,
        }
    }

    /// Only what has this checksum, wherever it is.
    async fn load_content(&self, checksum: Checksum) -> io::Result<Loaded> {
        let copies = self.copies(checksum);
        let first = copies.first().ok_or(io::ErrorKind::NotFound)?;
        let bytes = match self.at_hand(&copies, checksum).await {
            Some(bytes) => bytes,
            None => self.download_exact(&copies, checksum).await?,
        };
        Ok(loaded(first.address.clone(), bytes))
    }

    /// Best what is known to be there, but whatever is there will do.
    async fn load_place(&self, source: &SourceId, path: &str) -> io::Result<Loaded> {
        let known = self.source(source).filter(|it| it.is_tune(path));
        let source = known.ok_or(io::ErrorKind::NotFound)?;
        let address = source.id().address(path);
        let expected = self.index().checksum(&TuneId::at(source.id(), path));
        let bytes = match source.is_local() {
            true => self.local_file(&address, expected).await?,
            false => self.online_file(&address, expected).await?,
        };
        Ok(loaded(address, bytes))
    }

    /// Everywhere that a file with this checksum is known to be.
    fn copies(&self, checksum: Checksum) -> Vec<Copy> {
        let locations = self.index().locations(checksum).into_iter();
        let copies = locations.map(|it| Copy {
            is_local: self.source(&it.source).is_some_and(Source::is_local),
            address: it.origin,
        });
        copies.collect()
    }

    /// The file from one of `copies` that needs no network, those kept first.
    async fn at_hand(&self, copies: &[Copy], checksum: Checksum) -> Option<Vec<u8>> {
        let online = copies.iter().filter(|copy| !copy.is_local);
        let local = copies.iter().filter(|copy| copy.is_local);
        for copy in online.chain(local) {
            let bytes = self.without_network(copy).await;
            if let Some(bytes) = bytes.filter(|it| Checksum::of(it) == checksum) {
                return Some(bytes);
            }
        }
        None
    }

    async fn without_network(&self, copy: &Copy) -> Option<Vec<u8>> {
        if copy.is_local {
            self.host.download(&copy.address).await.ok()
        } else {
            self.host.kept(&copy.address).await
        }
    }

    async fn download_exact(&self, copies: &[Copy], checksum: Checksum) -> io::Result<Vec<u8>> {
        let mut why = io::ErrorKind::NotFound.into();
        for copy in copies.iter().filter(|copy| !copy.is_local) {
            match self.host.download(&copy.address).await {
                Ok(bytes) if Checksum::of(&bytes) == checksum => {
                    self.keep(&copy.address, &bytes).await;
                    return Ok(bytes);
                }
                Ok(_) => why = wrong(&copy.address),
                Err(error) => why = error,
            }
        }
        Err(why)
    }

    /// The user's own file, even if it has changed, or else one like it was.
    async fn local_file(&self, address: &str, was: Option<Checksum>) -> io::Result<Vec<u8>> {
        let why = match self.host.download(address).await {
            Ok(bytes) if is_sid(&bytes) => return Ok(bytes),
            Ok(_) => wrong(address),
            Err(error) => error,
        };
        let Some(was) = was else {
            return Err(why);
        };
        let same = self.load_content(was).await;
        same.map(|tune| tune.bytes).map_err(|_| why)
    }

    async fn online_file(&self, address: &str, expected: Option<Checksum>) -> io::Result<Vec<u8>> {
        if let Some(checksum) = expected
            && let Some(bytes) = self.at_hand(&self.copies(checksum), checksum).await
        {
            return Ok(bytes);
        }
        self.tune_file(address, expected).await
    }

    /// The file at `address`, best with the `expected` checksum. Without one that has
    /// it, an old file is better than a new one, which may have been cut short.
    async fn tune_file(&self, address: &str, expected: Option<Checksum>) -> io::Result<Vec<u8>> {
        let is_right = |bytes: &[u8]| expected.is_none_or(|it| Checksum::of(bytes) == it);
        let kept = self.host.kept(address).await;
        let kept = kept.filter(|bytes| is_sid(bytes));
        if let Some(kept) = kept.as_ref().filter(|bytes| is_right(bytes)) {
            return Ok(kept.clone());
        }
        match self.host.download(address).await {
            // If not as listed, the server may be newer than the list.
            Ok(new) if is_sid(&new) && (is_right(&new) || kept.is_none()) => {
                self.keep(address, &new).await;
                Ok(new)
            }
            Ok(_) => kept.ok_or_else(|| wrong(address)),
            Err(why) => kept.ok_or(why),
        }
    }

    /// A failure is only a loss of speed, as downloads can be had again.
    async fn keep(&self, address: &str, bytes: &[u8]) {
        let _ = self.host.keep(address, bytes).await;
    }
}

fn loaded(origin: String, bytes: Vec<u8>) -> Loaded {
    Loaded {
        name: name(&origin).to_string(),
        checksum: Checksum::of(&bytes),
        origin,
        bytes,
    }
}
