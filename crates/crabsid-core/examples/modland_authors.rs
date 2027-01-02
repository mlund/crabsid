// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Lists the composers whom Modland writes in another way than HVSC and `UnExoticA`, such
//! as with the surname last, for `retro-catalog` to bundle, so that each has one name:
//!
//! ```sh
//! cargo run --release -p crabsid-core --example modland_authors -- lists > new.txt &&
//!     mv new.txt crates/retro-catalog/src/modland_authors.txt
//! ```
//!
//! The old list is part of the build, so it stays until the new one is complete.
//!
//! `lists` is a folder with Modland's `allmods.zip`, and `Songlengths.md5` and `STIL.txt` of
//! HVSC.

use retro_catalog::{Catalog, Host, Listing, Query, Source, SourceId, Tune, Verdict};
use std::collections::{BTreeMap, BTreeSet};
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::{env, fs, io, path::PathBuf};

/// A folder with the lists of all sources.
struct Lists(PathBuf);

impl Host for Lists {
    async fn download(&self, address: &str) -> io::Result<Vec<u8>> {
        let name = address.rsplit('/').next().unwrap_or(address);
        fs::read(self.0.join(name))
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

fn main() {
    let lists = env::args().nth(1).expect("the folder of the lists");
    let mut catalog = Catalog::new(Lists(lists.into()));
    let modland = catalog.add(Source::modland("modland"));
    let others = [
        catalog.add(Source::hvsc("hvsc")),
        catalog.add(Source::unexotica("unexotica", |_, _| Verdict::No)),
    ];
    for source in others.iter().chain([&modland]) {
        now(catalog.prepare(source, false)).expect("all lists");
    }
    let names = others
        .iter()
        .flat_map(|it| names(&catalog, it, |tune| tune.author.as_deref()));
    let names: BTreeSet<String> = names.collect();
    let by_words: BTreeMap<_, _> = names.iter().map(|name| (words(name), name)).collect();

    println!("# Composers in Modland, tab, how HVSC and UnExoticA write them.");
    println!("# Made by the example `modland_authors` of crabsid-core.");
    for composer in self::names(&catalog, &modland, composer) {
        let other = by_words
            .get(&words(&composer))
            .filter(|_| !names.contains(&composer));
        if let Some(name) = other {
            println!("{composer}\t{name}");
        }
    }
}

fn names(
    catalog: &Catalog<Lists>,
    source: &SourceId,
    name: impl Fn(&Tune) -> Option<&str>,
) -> BTreeSet<String> {
    let mut query = Query::default();
    query.sources = Some(vec![source.clone()]);
    let found = catalog.search(&query, usize::MAX).expect("a list");
    let names = found
        .tunes
        .iter()
        .filter_map(|tune| name(tune).map(Into::into));
    names.collect()
}

/// As Modland has it, below the format.
fn composer(tune: &Tune) -> Option<&str> {
    tune.locations[0].path.split('/').nth(1)
}

/// The words of a name in any order.
fn words(name: &str) -> Vec<String> {
    let words = name
        .split(|it: char| !it.is_alphanumeric())
        .filter(|it| !it.is_empty());
    let mut words: Vec<_> = words.map(str::to_lowercase).collect();
    words.sort();
    words
}
