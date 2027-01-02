// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Lists the songs in a mirror of `UnExoticA`, for `retro-catalog` to bundle, as they are
//! unknown until an archive is opened:
//!
//! ```sh
//! cargo run --release -p crabsid-core --example unexotica_songs -- ~/Music/UnExoticA > new.txt &&
//!     mv new.txt crates/retro-catalog/src/unexotica_songs.txt
//! ```
//!
//! The old list is part of the build, so it stays until the new one is complete.
//!
//! Only reads. What is missing or damaged is told, and can still be opened in the app.

use crabsid_core::amiga_judge;
use retro_catalog::{Catalog, Entry, Host, Listing, Source, SourceId};
use std::path::Path;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::{env, fs, io, thread};

const THREADS: usize = 4;

/// Files on disk, which never make anyone wait.
struct Disk;

impl Host for Disk {
    async fn download(&self, address: &str) -> io::Result<Vec<u8>> {
        fs::read(address)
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

fn now<T>(future: impl Future<Output = T>) -> T {
    let mut context = Context::from_waker(Waker::noop());
    match pin!(future).poll(&mut context) {
        Poll::Ready(result) => result,
        Poll::Pending => unreachable!("files do not wait"),
    }
}

/// How the catalog calls the folder of files that may not be music.
const UNSURE: &str = ":unsure";

struct Mirror {
    catalog: Catalog<Disk>,
    source: SourceId,
}

impl Mirror {
    /// Paths of the songs in `folder`, and of those in folders there. What is only perhaps
    /// a song is often an instrument, so it counts only if there is nothing else.
    fn songs(&self, folder: &str) -> io::Result<Vec<String>> {
        let (mut songs, mut unsure) = (vec![], vec![]);
        for entry in now(self.catalog.open(&self.source, folder))? {
            match entry {
                Entry::Folder { path, .. } if path.ends_with(UNSURE) => {
                    unsure = self.songs(&path)?;
                }
                Entry::Folder { path, .. } => songs.extend(self.songs(&path)?),
                Entry::Tune { path, .. } => songs.push(path),
            }
        }
        if songs.is_empty() {
            return Ok(unsure);
        }
        if !unsure.is_empty() {
            eprintln!("{folder}: {} left out", unsure.len());
        }
        Ok(songs)
    }

    /// The lines about `archive`.
    fn lines(&self, archive: &str) -> io::Result<String> {
        let mut songs = match self.songs(archive) {
            // That there is none is worth telling.
            Err(why) if why.kind() == io::ErrorKind::Other => return Ok(format!("{archive}\n")),
            songs => songs?,
        };
        songs.sort();
        songs.dedup();
        let mut lines = format!("{archive}\n");
        for path in songs {
            let id = self.catalog.at(&self.source, &path);
            let id = id.ok_or(io::ErrorKind::InvalidInput)?;
            let song = now(self.catalog.load(&id))?;
            let inside = path.strip_prefix(archive).unwrap_or(&path);
            let inside = inside.trim_start_matches('/');
            lines += &format!("\t{}\t{inside}\n", song.checksum);
        }
        Ok(lines)
    }
}

fn main() {
    let root = env::args().nth(1).expect("the folder of the mirror");
    let root = Path::new(&root).to_str().expect("a readable path");
    let mut catalog = Catalog::new(Disk);
    let source = catalog.add(Source::unexotica(root, amiga_judge()));
    let mirror = Mirror { catalog, source };
    println!("# Songs in each archive of UnExoticA: tab, MD5, tab, path in it.");
    println!("# Made by the example `unexotica_songs` of crabsid-core.");
    let archives = archives(root, "");
    let lines = |archive: &String| {
        mirror.lines(archive).unwrap_or_else(|why| {
            eprintln!("{archive}: {why}");
            String::new()
        })
    };
    let lines = &lines;
    thread::scope(|scope| {
        let parts = archives.chunks(archives.len().div_ceil(THREADS).max(1));
        let parts =
            parts.map(|part| scope.spawn(move || part.iter().map(lines).collect::<String>()));
        for part in parts.collect::<Vec<_>>() {
            print!("{}", part.join().expect("no crash"));
        }
    });
}

/// The archives below `folder` of the mirror at `root`, in the order of their paths.
fn archives(root: &str, folder: &str) -> Vec<String> {
    let entries = fs::read_dir(format!("{root}/{folder}")).expect("a readable folder");
    let names = entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
    let mut names: Vec<_> = names.filter(|name| !name.starts_with('.')).collect();
    names.sort();
    let below = |name: String| {
        let path = format!("{folder}/{name}");
        let path = path.trim_start_matches('/');
        match Path::new(&format!("{root}/{path}")).is_dir() {
            true => archives(root, path),
            false if path.ends_with(".lha") => vec![path.to_string()],
            false => vec![],
        }
    };
    names.into_iter().flat_map(below).collect()
}
