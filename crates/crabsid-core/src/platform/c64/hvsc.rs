// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The High Voltage SID Collection, online or as a local copy. The catalog knows
//! what is in it.

use crate::collection::{Archive, KeptBy};
use retro_catalog::Source;
use std::fs;
use std::path::Path;

/// Default HVSC mirror.
pub const DEFAULT_URL: &str = "https://hvsc.brona.dk/HVSC/C64Music";

/// What users know the collection by.
const NAME: &str = "HVSC";
/// The folders with music; the rest of HVSC is documents and tools.
const TOP_FOLDERS: [&str; 3] = ["MUSICIANS", "GAMES", "DEMOS"];

/// HVSC at an `http(s)://` or `file://` URL.
pub fn archive(base_url: &str) -> Archive {
    Archive::new(NAME, base_url, Source::hvsc)
        .kept_in("hvsc", KeptBy::RootAndAddress)
        .with_top(&TOP_FOLDERS)
        .as_on_disk()
}

/// Earlier versions kept the databases straight in crabsid's cache folder, with
/// accented letters garbled.
pub fn remove_outdated_cache(folder: &Path) {
    for name in ["STIL.txt", "Songlengths.md5"] {
        let _ = fs::remove_file(folder.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::TempFolder;

    #[test]
    fn only_the_outdated_cache_is_removed() {
        let folder = TempFolder::new();
        for name in ["STIL.txt", "Songlengths.md5", "hvsc/keep"] {
            folder.write(name, "x");
        }
        remove_outdated_cache(folder.path());
        let left: Vec<_> = fs::read_dir(folder.path()).unwrap().flatten().collect();
        assert_eq!(left.len(), 1);
        assert!(folder.path().join("hvsc/keep").exists());
    }
}
