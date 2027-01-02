// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Lists the tunes in a mirror of Modland that `UnExoticA` has, too, with the games and
//! demos they are from, for `retro-catalog` to bundle, as Modland rarely tells:
//!
//! ```sh
//! cargo run --release -p crabsid-core --example modland_albums -- ~/Music/modland > new.txt &&
//!     mv new.txt crates/retro-catalog/src/modland_albums.txt
//! ```
//!
//! The old list is part of the build, so it stays until the new one is complete.
//!
//! Only reads.

use retro_catalog::{Catalog, Checksum, Host, Listing, Query, Source, Verdict};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

/// Nothing has to be loaded, as the catalog has the songs of `UnExoticA` bundled.
struct Nothing;

impl Host for Nothing {
    async fn download(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }

    async fn kept(&self, _: &str) -> Option<Vec<u8>> {
        None
    }

    async fn keep(&self, _: &str, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    async fn list(&self, _: &str) -> io::Result<Listing> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

fn main() {
    let root = env::args().nth(1).expect("the folder of the mirror");
    let root = Path::new(&root);
    let albums = albums();
    let mut catalog = Catalog::new(Nothing);
    let modland = catalog.add(Source::modland("nowhere"));
    println!("# Tunes of Modland that UnExoticA has, too: path, tab, MD5, tab, game or demo.");
    println!("# Made by the example `modland_albums` of crabsid-core.");
    for file in files(root) {
        let path = file.strip_prefix(root).expect("a file below it");
        let path = path.to_str().expect("a readable path").replace('\\', "/");
        let bytes = fs::read(&file).expect("a readable file");
        let checksum = Checksum::of(&bytes);
        let known = albums.get(&checksum);
        if let Some(known) = known.filter(|_| catalog.at(&modland, &path).is_some()) {
            println!("{path}\t{checksum}\t{}", best(known, &path));
        }
    }
}

/// The longest of the `albums` that is in the `path` of their song, or else the first.
fn best<'a>(albums: &'a [String], path: &str) -> &'a str {
    let letters = |name: &str| -> String {
        let letters = name.chars().filter(|it| it.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let path = letters(path);
    let named = albums.iter().filter(|album| path.contains(&letters(album)));
    named.max_by_key(|album| album.len()).unwrap_or(&albums[0])
}

/// Every album that has each song.
fn albums() -> HashMap<Checksum, Vec<String>> {
    let mut catalog = Catalog::new(Nothing);
    catalog.add(Source::unexotica("nowhere", |_, _| Verdict::No));
    let songs = catalog.search(&Query::default(), usize::MAX);
    let songs = songs.expect("bundled songs").tunes.into_iter();
    let mut albums: HashMap<_, Vec<_>> = HashMap::new();
    for (checksum, album) in songs.filter_map(|song| Some((song.checksum?, song.album?))) {
        albums.entry(checksum).or_default().push(album);
    }
    albums
}

/// Every file below `folder`, in the order of their paths.
fn files(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).expect("a readable folder");
    let mut paths: Vec<_> = entries.filter_map(|it| Some(it.ok()?.path())).collect();
    paths.sort();
    let below = |path: PathBuf| match path.is_dir() {
        true => files(&path),
        false => vec![path],
    };
    paths.into_iter().flat_map(below).collect()
}
