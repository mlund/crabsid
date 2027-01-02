// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Files that Modland and `UnExoticA` both have, by the lists that come with us.

mod host;
mod lha;

use host::{Fake, now};
use retro_catalog::{Catalog, Query, Source, SourceId, Tune, Verdict};
use std::io::{Cursor, Write};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const MODLAND: &str = "https://modland.com";
const UNEXOTICA: &str = "ftp://example.org/pub/UnExoticA";

const TITLE: &str = "AM Composer/Thomas Porschen/krymini title.amc";
const TITLE_ADDRESS: &str =
    "https://modland.com/pub/modules/AM%20Composer/Thomas%20Porschen/krymini%20title.amc";
/// Nowhere else.
const ALONE: &str = "AHX/Me/alone.ahx";
const ARCHIVE: &str = "Game/Porschen_Thomas/Krymini.lha";
const PACKED_TITLE: &str = "Krymini/amc.title";

struct Both<'a> {
    catalog: Catalog<&'a Fake>,
    modland: SourceId,
    unexotica: SourceId,
}

impl<'a> Both<'a> {
    /// As after a start, where Modland has yet to be prepared.
    fn new(host: &'a Fake, is_modland_first: bool) -> Self {
        let mut catalog = Catalog::new(host);
        let add_modland = |catalog: &mut Catalog<_>| catalog.add(Source::modland(MODLAND));
        let early = is_modland_first.then(|| add_modland(&mut catalog));
        let unexotica = catalog.add(Source::unexotica(UNEXOTICA, |_, _| Verdict::Music));
        Self {
            modland: early.unwrap_or_else(|| add_modland(&mut catalog)),
            unexotica,
            catalog,
        }
    }

    fn prepared(host: &'a Fake) -> Self {
        let both = Self::new(host, true);
        now(both.catalog.prepare(&both.modland, false)).unwrap();
        both
    }

    /// Every tune of the game in these `sources`.
    fn game(&self, sources: &[&SourceId]) -> Vec<Tune> {
        let mut query = Query::new("krymini");
        query.sources = Some(sources.iter().map(|&it| it.clone()).collect());
        self.catalog.search(&query, usize::MAX).unwrap().tunes
    }

    fn title(&self, sources: &[&SourceId]) -> Tune {
        let mut tunes = self.game(sources).into_iter();
        let is_title = |tune: &Tune| tune.locations.iter().any(|it| it.path == TITLE);
        tunes.find(is_title).unwrap()
    }
}

/// A list as Modland packs it, of files that are as long as these here.
fn listing(paths: &[&str]) -> Vec<u8> {
    let mut list = ZipWriter::new(Cursor::new(vec![]));
    list.start_file("allmods.txt", SimpleFileOptions::default())
        .unwrap();
    for path in paths {
        writeln!(list, "7\t{path}").unwrap();
    }
    list.finish().unwrap().into_inner()
}

/// Modland with its list, and the archive with a song that tells where it is from.
fn world() -> Fake {
    let archive = lha::archive(&[(PACKED_TITLE, b"archive")]);
    Fake::default()
        .with("https://modland.com/allmods.zip", listing(&[TITLE, ALONE]))
        .with(TITLE_ADDRESS, "modland")
        .with(&format!("{UNEXOTICA}/{ARCHIVE}"), archive)
}

// Invariant: a file that a game has in both sources is one tune, whichever is ticked.
#[test]
fn shared_files_are_one_tune() {
    let host = world();
    let both = Both::prepared(&host);
    let (modland, unexotica) = (&both.modland, &both.unexotica);
    // The game has three songs, one of which Modland has here.
    assert_eq!(both.game(&[unexotica]).len(), 3);
    assert_eq!(both.game(&[modland]).len(), 1);
    assert_eq!(both.game(&[modland, unexotica]).len(), 3);
    for sources in [&[modland][..], &[unexotica], &[modland, unexotica]] {
        let title = both.title(sources);
        assert_eq!(title.id, both.title(&[modland]).id);
        assert_eq!(title.locations.len(), 2);
        assert_eq!(title.album.as_deref(), Some("Krymini"));
    }
}

// Invariant: only what nobody else has needs an archive.
#[test]
fn modland_is_asked_first_in_any_order() {
    for is_modland_first in [true, false] {
        let host = world();
        let both = Both::new(&host, is_modland_first);
        now(both.catalog.prepare(&both.modland, false)).unwrap();
        host.downloads();
        let title = both.title(&[&both.unexotica]);
        assert_eq!(now(both.catalog.load(&title.id)).unwrap().bytes, b"modland");
        assert_eq!(host.downloads(), 1);
    }
}

// Invariant: a tune plays if anyone has it.
#[test]
fn archives_help_out() {
    let host = world();
    let both = Both::prepared(&host);
    host.remove(TITLE_ADDRESS);
    let title = both.title(&[&both.modland]);
    assert_eq!(now(both.catalog.load(&title.id)).unwrap().bytes, b"archive");
    host.go_offline();
    let alone = both.catalog.at(&both.modland, ALONE).unwrap();
    assert!(now(both.catalog.load(&alone)).is_err());
}

// Invariant: a copy helps out from wherever it is, also beside the one that is gone.
#[test]
fn copies_in_the_same_source_help_out() {
    const GONE: &str = "TFMX/Rudolf Stember/mdat.bckid-f5";
    const COPY: &str = "TFMX/Rudolf Stember/mdat.t&f factor5";
    const COPY_ADDRESS: &str =
        "https://modland.com/pub/modules/TFMX/Rudolf%20Stember/mdat.t%26f%20factor5";
    let host = Fake::default()
        .with("https://modland.com/allmods.zip", listing(&[GONE, COPY]))
        .with(COPY_ADDRESS, "modland");
    let both = Both::prepared(&host);
    let gone = both.catalog.at(&both.modland, GONE).unwrap();
    assert_eq!(now(both.catalog.load(&gone)).unwrap().bytes, b"modland");
}

// Invariant: without Modland's list, the archives have all their songs to themselves.
#[test]
fn archives_need_no_modland() {
    let host = world();
    let both = Both::new(&host, true);
    let songs = both.game(&[&both.unexotica]);
    assert_eq!(songs.len(), 3);
    let title = songs
        .iter()
        .find(|it| it.locations[0].path.ends_with("amc.title"));
    let loaded = now(both.catalog.load(&title.unwrap().id)).unwrap();
    assert_eq!(loaded.bytes, b"archive");
}
