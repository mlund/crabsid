// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Where music comes from.

use crate::archive::{Archive, Layout};
use crate::hvsc::{self, Hvsc};
use crate::local::Files;
use crate::modland::Modland;
use crate::sid;
use crate::table::Table;
use crate::turns::Turns;
use crate::{Host, Loaded};
use std::io;
use std::sync::Arc;

/// Names a [`Source`] by its root, so that what is kept for it stays with it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceId(Arc<str>);

/// Somewhere to get music from, for [`Catalog::add`](crate::Catalog::add).
pub struct Source {
    id: SourceId,
    /// Whole preparations take turns: an old one that ends late must not replace a
    /// new one, neither here nor where the host keeps it.
    turns: Turns,
    kind: Kind,
}

enum Kind {
    Hvsc(Hvsc),
    Files(Files),
    Archive(Archive),
}

/// What a source has now.
pub struct Snapshot {
    /// `None` until there is something to look in.
    pub table: Option<Arc<Table>>,
    /// If not, there may be more to find later.
    pub is_complete: bool,
}

impl SourceId {
    pub(crate) fn new(root: &str) -> Self {
        Self(root.into())
    }

    /// Without a `/` at the end.
    pub(crate) fn root(&self) -> &str {
        &self.0
    }

    /// The root as a folder to look into: the top of a disk is nothing but a `/`.
    pub(crate) fn folder(&self) -> &str {
        if self.0.is_empty() { "/" } else { &self.0 }
    }

    /// Of what is at `path`.
    pub(crate) fn address(&self, path: &str) -> String {
        format!("{}/{path}", self.0)
    }
}

impl Source {
    /// The High Voltage SID Collection; `url` is that of the folder with `DOCUMENTS`
    /// in it.
    pub fn hvsc(url: &str) -> Self {
        Self::new(url, Kind::Hvsc(Hvsc::default()))
    }

    /// The music in and below a folder of the user's own; `root` is its full path, or
    /// whatever else the [`Host`] knows it by.
    pub fn files(root: &str) -> Self {
        Self::new(root, Kind::Files(Files::default()))
    }

    /// The tunes in Modland that are for the Amiga, by format and composer; `url` is that
    /// of the server.
    pub fn modland(url: &str) -> Self {
        Self::archive(url, Modland)
    }

    /// An archive that publishes a list of its files; `root` is what all its addresses
    /// start with.
    pub fn archive(root: &str, layout: impl Layout + 'static) -> Self {
        Self::new(root, Kind::Archive(Archive::new(layout)))
    }

    /// Without them, no file is known to be the same as one elsewhere.
    pub(crate) const fn has_checksums(&self) -> bool {
        !matches!(self.kind, Kind::Archive(_))
    }

    fn new(root: &str, kind: Kind) -> Self {
        Self {
            id: SourceId::new(root.trim_end_matches('/')),
            turns: Turns::default(),
            kind,
        }
    }

    pub(crate) const fn id(&self) -> &SourceId {
        &self.id
    }

    pub(crate) async fn prepare(&self, host: &impl Host, refresh: bool) -> io::Result<()> {
        let _turn = self.turns.take().await;
        match &self.kind {
            Kind::Hvsc(hvsc) => hvsc.prepare(host, &self.id, refresh).await,
            Kind::Files(files) => files.prepare(host, &self.id, refresh).await,
            Kind::Archive(archive) => archive.prepare(host, &self.id, refresh).await,
        }
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        match &self.kind {
            Kind::Hvsc(hvsc) => hvsc.snapshot(),
            Kind::Files(files) => files.snapshot(),
            Kind::Archive(archive) => archive.snapshot(),
        }
    }

    /// The path of what is at `origin`, if that can be a tune in here.
    pub(crate) fn locate(&self, origin: &str) -> Option<String> {
        let path = origin.strip_prefix(self.id.root())?.strip_prefix('/')?;
        let path = match &self.kind {
            Kind::Archive(archive) => archive.locate(path)?,
            Kind::Hvsc(_) | Kind::Files(_) => path.to_string(),
        };
        self.is_tune(&path).then_some(path)
    }

    /// The address of the tune at `path`, for a playlist; [`locate`](Self::locate) leads
    /// back.
    pub(crate) fn origin(&self, path: &str) -> String {
        match &self.kind {
            Kind::Archive(archive) => archive.origin(&self.id, path),
            Kind::Hvsc(_) | Kind::Files(_) => self.id.address(path),
        }
    }

    /// The tune at `path`, if this source has its own way to load it.
    pub(crate) async fn load(&self, host: &impl Host, path: &str) -> Option<io::Result<Loaded>> {
        match &self.kind {
            Kind::Archive(archive) => Some(archive.load(host, &self.id, &self.turns, path).await),
            Kind::Hvsc(_) | Kind::Files(_) => None,
        }
    }

    /// Whether `path` can be that of a tune, and leads nowhere else.
    pub(crate) fn is_tune(&self, path: &str) -> bool {
        match &self.kind {
            Kind::Hvsc(_) => hvsc::is_tune(path),
            Kind::Files(_) => sid::is_path(path),
            Kind::Archive(archive) => archive.is_tune(path),
        }
    }

    /// Whether its files are the user's own, which are read where they are.
    pub(crate) const fn is_local(&self) -> bool {
        matches!(self.kind, Kind::Files(_))
    }
}
