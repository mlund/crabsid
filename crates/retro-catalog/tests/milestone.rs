// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The first milestone of the catalog, told as one story: HVSC and a folder of the
//! user's own, then a restart without network.

mod host;

use host::sid::named;
use host::{Fake, MUSIC, now, songlengths};
use retro_catalog::{Catalog, Query, Source};

const URL: &str = "https://example.org/C64Music";
const ONLINE: &str = "https://example.org/C64Music/MUSICIANS/H/Hubbard_Rob/Delta.sid";
const SHARED: &str = "/home/me/Music/found/delta-1.sid";
const LOCAL_ONLY: &str = "/home/me/Music/found/lost.sid";

#[test]
fn one_search_finds_shared_and_local_tunes_offline() {
    let delta = named(b"Delta", b"Rob Hubbard", b"1987 Thalamus");
    let lost = named(b"Lost Tune", b"Rob Hubbard", b"1986");
    let host = Fake::default();
    let list = songlengths(&[("MUSICIANS/H/Hubbard_Rob/Delta.sid", &delta)]);
    let notes = "/MUSICIANS/H/Hubbard_Rob/Delta.sid\n  TITLE: Koyaanisqatsi\n";
    host.serve(&format!("{URL}/DOCUMENTS/Songlengths.md5"), list);
    host.serve(&format!("{URL}/DOCUMENTS/STIL.txt"), notes);
    host.write(SHARED, &delta);
    host.write(LOCAL_ONLY, &lost);

    let mut ids = vec![];
    for is_restart in [false, true] {
        if is_restart {
            host.go_offline();
            host.reads();
        }
        let mut catalog = Catalog::new(&host);
        let sources = [Source::hvsc(URL), Source::files(MUSIC)].map(|it| catalog.add(it));
        for source in &sources {
            now(catalog.prepare(source, false)).unwrap();
        }
        // Nothing of what is saved had to be read again.
        assert!(!is_restart || host.reads().is_empty());

        let found = catalog.search(&Query::new("hubbard rob"), 10).unwrap();
        assert_eq!((found.total, found.incomplete), (2, vec![]));
        let [first, second] = &found.tunes[..] else {
            panic!("{:?}", found.tunes);
        };
        assert_eq!([&first.title, &second.title], ["Delta", "Lost Tune"]);

        let origins = first.locations.iter().map(|it| it.origin.as_str());
        assert_eq!(origins.collect::<Vec<_>>(), [ONLINE, SHARED]);
        let tune = now(catalog.load(&first.id)).unwrap();
        assert_eq!(tune.bytes, delta);
        assert_eq!(catalog.lengths(&tune.checksum).unwrap().len(), 1);
        assert_eq!(now(catalog.load(&second.id)).unwrap().bytes, lost);

        ids.push([first.id.clone(), second.id.clone()]);
    }
    assert_eq!(ids[0], ids[1]);
}
