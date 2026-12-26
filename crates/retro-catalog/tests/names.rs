// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! IDs as text, for links and for storing them.

mod host;

use host::{Fake, now};
use proptest::prelude::*;
use retro_catalog::{Catalog, Source, TuneId};

const COMMANDO: &str = "md5:00112233445566778899aabbccddeeff";

#[test]
fn ids_have_only_one_text() {
    assert_eq!(COMMANDO.parse::<TuneId>().unwrap().to_string(), COMMANDO);
    for text in [
        "",
        "md5:",
        "md5:00112233445566778899AABBCCDDEEFF",
        "at:+2:/a/b.sid",
        "at:9:/a/b.sid",
        "at:2:/ab.sid",
        "at:/a/b.sid",
        "HVSC/a.sid",
    ] {
        let why = text.parse::<TuneId>().unwrap_err();
        assert_eq!(why.to_string(), "not a valid name", "{text}");
    }
}

// Invariant: an ID from anywhere leads to nothing outside the sources.
#[test]
fn foreign_ids_load_nothing() {
    let host = Fake::default();
    let mut catalog = Catalog::new(&host);
    catalog.add(Source::hvsc("/a"));
    catalog.add(Source::files("/b"));
    for text in [
        COMMANDO,
        "at:2:/a/../c.sid",
        "at:2:/b/../c.sid",
        "at:2:/b/..\\c.sid",
        "at:2:/b/c.txt",
        "at:2:/c/c.sid",
    ] {
        let id = text.parse().unwrap();
        assert!(now(catalog.load(&id)).is_err(), "{text}");
        assert_eq!(catalog.tune(&id), None);
    }
    assert_eq!((host.downloads(), host.reads()), (0, vec![]));
}

proptest! {
    // Invariant: IDs survive being text.
    #[test]
    fn ids_survive_being_text(root in "\\PC{0,9}", name in "[^/\\\\\\pC]{1,9}") {
        let host = Fake::default();
        let mut catalog = Catalog::new(&host);
        catalog.add(Source::files(&root));
        let origin = format!("{}/{name}.sid", root.trim_end_matches('/'));
        let id = catalog.find(&origin).unwrap();
        prop_assert_eq!(id.to_string().parse(), Ok(id));
    }

    #[test]
    fn any_text_may_be_no_id(text in "(at:[0-9]{0,2}:)?\\PC{0,20}") {
        let _ = text.parse::<TuneId>();
    }
}
