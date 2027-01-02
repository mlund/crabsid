// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Files that Modland and `UnExoticA` both have, by the lists that come with us.

mod host;
mod lha;

use host::{Fake, now};
use retro_catalog::{
    Catalog, Checksum, File, Layout, Names, Platform, Query, Source, SourceId, Tune, Verdict,
};
use std::io::{self, Cursor, Write};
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

// Invariant: a tune never plays as something else, whatever an archive has by now.
#[test]
fn other_files_do_not_help_out() {
    let host = world();
    let both = Both::prepared(&host);
    host.remove(TITLE_ADDRESS);
    let title = both.title(&[&both.modland]);
    assert!(now(both.catalog.load(&title.id)).is_err());
}

/// An archive where every file is thought to be `MIRRORED`, and of the same album.
struct Mirror;

const MIRRORED: &[u8] = b"music";

impl Layout for Mirror {
    fn list(&self) -> &str {
        "list"
    }

    fn folder(&self) -> &str {
        ""
    }

    fn read(&self, list: &[u8]) -> io::Result<Vec<File>> {
        let list = str::from_utf8(list).map_err(io::Error::other)?;
        let file = |path: &str| File {
            path: path.into(),
            size: MIRRORED.len() as u64,
            stamp: String::new(),
        };
        Ok(list.lines().map(file).collect())
    }

    fn tune(&self, path: &str) -> Option<Names> {
        Some(Names {
            title: path.into(),
            album: Some("Album".into()),
            author: None,
            format: "Any",
            platform: Platform::Amiga,
        })
    }

    fn checksum(&self, _: &str) -> Option<Checksum> {
        Some(Checksum::of(MIRRORED))
    }

    fn companions<'a>(&self, _: &str, _: &[&'a str]) -> Vec<&'a str> {
        vec![]
    }
}

macro_rules! fallback_tests {
    ($($name:ident: $files:expr => $expected:expr;)*) => {$(
        // Invariant: a tune plays if anyone has it, and only then.
        #[test]
        fn $name() {
            const ROOTS: [&str; 2] = ["https://one.org", "https://two.org"];
            let host = Fake::default();
            let mut catalog = Catalog::new(&host);
            let sources = ROOTS.map(|root| {
                host.serve(&format!("{root}/list"), "a\nb");
                let source = catalog.add(Source::archive(root, Mirror));
                now(catalog.prepare(&source, false)).unwrap();
                source
            });
            let files: &[(&str, &[u8])] = &$files;
            for (address, bytes) in files {
                host.serve(address, bytes);
            }
            let tune = catalog.at(&sources[0], "a").unwrap();
            let loaded = now(catalog.load(&tune)).ok().map(|it| it.origin);
            assert_eq!(loaded.as_deref(), $expected);
        }
    )*};
}

fallback_tests! {
    copies_beside_it_help_out: [("https://one.org/b", MIRRORED)] => Some("https://one.org/b");
    copies_elsewhere_help_out: [("https://two.org/a", MIRRORED)] => Some("https://two.org/a");
    changed_copies_are_passed_over: [
        ("https://one.org/b", b"other"),
        ("https://two.org/a", MIRRORED),
    ] => Some("https://two.org/a");
    only_changed_copies_are_none: [("https://one.org/b", b"other")] => None;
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
