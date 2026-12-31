// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The archives to browse, and the only place that lists them. The catalog knows what
//! is in each, and the core how to get it.

use crabsid_core::Archive;
#[cfg(any(feature = "c64", feature = "amiga"))]
use crabsid_core::KeptBy;
#[cfg(any(feature = "c64", feature = "amiga"))]
use retro_catalog::Source;
#[cfg(feature = "c64")]
use std::{fs, path::Path};

/// The mirror of HVSC to browse unless the user names another.
#[cfg(feature = "c64")]
pub const HVSC: &str = "https://hvsc.brona.dk/HVSC/C64Music";
#[cfg(feature = "amiga")]
const MODLAND: &str = "https://modland.com";
#[cfg(feature = "amiga")]
const UNEXOTICA: &str = "ftp://ftp.exotica.org.uk/pub/exotica/media/audio/UnExoticA";

/// The folders with music; the rest of HVSC is documents and tools.
#[cfg(feature = "c64")]
const HVSC_FOLDERS: [&str; 3] = ["MUSICIANS", "GAMES", "DEMOS"];

/// Below the MUSICIANS folder in HVSC.
#[cfg(feature = "c64")]
const STARTER_TUNES: [&str; 7] = [
    "L/Lft/To_Die_For.sid",
    "M/Mitch_and_Dane/Dane/Hexadecimal_2SID.sid",
    "D/Da_Blondie/Back_to_the_Roots.sid",
    "0-9/20CC/van_Santen_Edwin/Spijkerhoek.sid@1",
    "L/Laxity/Stinsens_Last_Night_of_89.sid@1",
    "M/Mitch_and_Dane/Dane/Wasted_All_These_Years.sid@1",
    "H/Hannula_Antti/Eternity_2SID.sid",
];

/// Everything that this build can play, in the order that users see. HVSC is at an
/// `http(s)://` or `file://` URL.
pub fn all(#[cfg(feature = "c64")] hvsc_url: &str) -> Vec<Archive> {
    vec![
        #[cfg(feature = "c64")]
        hvsc(hvsc_url),
        #[cfg(feature = "amiga")]
        modland(),
        #[cfg(feature = "amiga")]
        unexotica(),
    ]
}

#[cfg(feature = "c64")]
fn hvsc(url: &str) -> Archive {
    Archive::new("HVSC", url, Source::hvsc)
        .kept_in("hvsc", KeptBy::RootAndAddress)
        .with_top(&HVSC_FOLDERS)
        .as_on_disk()
}

#[cfg(feature = "amiga")]
fn modland() -> Archive {
    Archive::new("Modland", MODLAND, Source::modland)
        .kept_in("modland", KeptBy::Address)
        // Titles found by a search say little without.
        .with_authors()
}

#[cfg(feature = "amiga")]
fn unexotica() -> Archive {
    let source = |url: &str| Source::unexotica(url, crabsid_core::amiga_judge());
    Archive::new("UnExoticA", UNEXOTICA, source).kept_in("unexotica", KeptBy::Path)
}

/// What a new playlist has. Always from the default mirror, as playlists outlive the
/// option for another.
pub fn starter_tunes() -> Vec<String> {
    #[cfg(feature = "c64")]
    return STARTER_TUNES
        .map(|tune| format!("{HVSC}/MUSICIANS/{tune}"))
        .into();
    #[cfg(not(feature = "c64"))]
    vec![]
}

/// Removes HVSC's databases as earlier versions kept them: straight in crabsid's cache
/// folder, with accented letters garbled.
#[cfg(feature = "c64")]
pub fn remove_outdated_cache(caches: &Path) {
    for name in ["STIL.txt", "Songlengths.md5"] {
        let _ = fs::remove_file(caches.join(name));
    }
}

#[cfg(test)]
mod tests {
    use crate::cli::Args;
    use clap::Parser;
    use crabsid_core::testing::TempFolder;
    use crabsid_core::{OpenError, Session, Settings, Start};

    const RATE: u32 = 48_000;

    fn settings(args: &[&str]) -> Settings {
        let args = [&["crabsid"], args].concat();
        Args::try_parse_from(args).unwrap().settings(RATE)
    }

    /// A session with nothing of the user's own, which keeps its downloads in `caches`.
    fn open(args: &[&str], caches: &TempFolder, start: Start) -> Result<Session, OpenError> {
        let playlist = caches.path().join("list.m3u");
        let args = [args, &["--playlist", playlist.to_str().unwrap()]].concat();
        let settings = Settings {
            caches: Some(caches.path().into()),
            home: None,
            ..settings(&args)
        };
        Session::open(settings, start)
    }

    #[test]
    fn archives_come_in_order() {
        let caches = TempFolder::new();
        caches.write("list.m3u", "#EXTM3U");
        // Any other start would load the real indexes.
        let session = open(&[], &caches, Start::Only { song: None }).unwrap();
        let rows = session.view().rows.into_iter();
        let names: Vec<_> = rows.map(|(name, _)| name).collect();
        let expected: &[&str] = &[
            #[cfg(feature = "c64")]
            "HVSC",
            #[cfg(feature = "amiga")]
            "Modland",
            #[cfg(feature = "amiga")]
            "UnExoticA",
        ];
        assert_eq!(names, expected);
    }

    /// Whether the tune at `address` is read from `caches`. It may be damaged there, but
    /// no server has it, so a download fails in another way.
    #[cfg(any(feature = "c64", feature = "amiga"))]
    fn is_kept(args: &[&str], caches: &TempFolder, address: &str) -> bool {
        caches.write("list.m3u", address);
        let start = Start::Only { song: None };
        match open(args, caches, start).err() {
            None | Some(OpenError::Tune(_)) => true,
            Some(OpenError::Load(_)) => false,
            Some(OpenError::Playlist(why)) => panic!("{why}"),
        }
    }

    #[cfg(feature = "c64")]
    mod c64 {
        use super::super::{remove_outdated_cache, sid};
        use super::*;
        use std::fs;

        // Invariant: a new playlist holds the same tunes whatever the mirror.
        #[test]
        fn starter_tunes_are_unchanged() {
            const TOP: &str = "https://hvsc.brona.dk/HVSC/C64Music/MUSICIANS/";
            let expected = [
                "L/Lft/To_Die_For.sid",
                "M/Mitch_and_Dane/Dane/Hexadecimal_2SID.sid",
                "D/Da_Blondie/Back_to_the_Roots.sid",
                "0-9/20CC/van_Santen_Edwin/Spijkerhoek.sid@1",
                "L/Laxity/Stinsens_Last_Night_of_89.sid@1",
                "M/Mitch_and_Dane/Dane/Wasted_All_These_Years.sid@1",
                "H/Hannula_Antti/Eternity_2SID.sid",
            ];
            let tunes = settings(&["--hvsc-url", "https://example.com"]).starter_tunes;
            assert_eq!(tunes, expected.map(|tune| [TOP, tune].concat()));
        }

        // Invariant: no version loses what another downloaded, so these paths never change.
        #[test]
        fn hvsc_has_its_place_in_the_cache() {
            for (args, address, path) in [
                (
                    &[][..],
                    "https://hvsc.brona.dk/HVSC/C64Music/GAMES/none.sid",
                    "hvsc/ebf8590d079b20c02a90237151953d60/24d1f85175e990df61dc754eb1d0fdbd",
                ),
                (
                    &["--hvsc-url", "http://127.0.0.1:9/"],
                    "http://127.0.0.1:9/GAMES/none.sid",
                    "hvsc/092a8675843a7a53356ec783016b7cfe/9fa3a1ab8a3510acc84cf4fb85a438b9",
                ),
            ] {
                let caches = TempFolder::new();
                caches.write(path, sid::named(b"Kept", b"", b""));
                assert!(is_kept(args, &caches, address), "{address}");
            }
        }

        #[test]
        fn only_the_outdated_cache_is_removed() {
            let caches = TempFolder::new();
            for name in ["STIL.txt", "Songlengths.md5", "hvsc/keep"] {
                caches.write(name, "x");
            }
            remove_outdated_cache(caches.path());
            let left = fs::read_dir(caches.path()).unwrap();
            assert_eq!(left.count(), 1);
            assert!(caches.path().join("hvsc/keep").exists());
        }
    }

    #[cfg(feature = "amiga")]
    mod amiga {
        use super::super::lha;
        use super::*;
        use crabsid_core::{Archive, KeptBy};
        use retro_catalog::Source;
        use std::fs;
        use std::io::{Cursor, Write};
        use zip::{ZipWriter, write::SimpleFileOptions};

        /// Music by its name alone.
        const DAMAGED_MODULE: &[u8] =
            b"Just some text, longer than the shortest of modules may be.";

        /// The list of a small Modland with one tune.
        fn modland_list() -> Vec<u8> {
            let mut list = ZipWriter::new(Cursor::new(vec![]));
            let options = SimpleFileOptions::default();
            list.start_file("allmods.txt", options).unwrap();
            writeln!(list, "{}\t{MODLAND_TUNE}", DAMAGED_MODULE.len()).unwrap();
            list.finish().unwrap().into_inner()
        }

        const MODLAND_TUNE: &str = "Future Player/None/fp.none";

        /// The list and the tune in the form that the catalog keeps them, which is its own.
        fn kept_modland() -> (Vec<u8>, Vec<u8>) {
            let folder = TempFolder::new();
            let tune = format!("pub/modules/{MODLAND_TUNE}");
            folder.write("allmods.zip", modland_list());
            folder.write(&tune, DAMAGED_MODULE);
            let root = format!("file://{}", folder.path().display());
            folder.write("list.m3u", format!("{root}/{tune}"));
            let copy =
                Archive::new("Copy", &root, Source::modland).kept_in("kept", KeptBy::Address);
            let settings = Settings {
                archives: vec![copy],
                caches: Some(folder.path().into()),
                playlist: folder.path().join("list.m3u"),
                home: None,
                ..settings(&[])
            };
            let opened = Session::open(settings, Start::Only { song: None });
            assert!(matches!(opened.err(), Some(OpenError::Tune(_))));
            let files = fs::read_dir(folder.path().join("kept")).unwrap();
            let files = files.map(|file| fs::read(file.unwrap().path()).unwrap());
            let (lists, tunes): (Vec<_>, Vec<_>) =
                files.partition(|bytes| bytes.starts_with(b"retro-catalog list"));
            (lists.concat(), tunes.concat())
        }

        #[test]
        fn modland_has_its_place_in_the_cache() {
            const ADDRESS: &str = "https://modland.com/pub/modules/Future Player/None/fp.none";
            let caches = TempFolder::new();
            let (list, tune) = kept_modland();
            caches.write("modland/a50a8600d4ab6a25a99d233cb1c0a226", list);
            caches.write("modland/67b256081bf364405f10e564032c8aa8", tune);
            assert!(is_kept(&[], &caches, ADDRESS));
        }

        #[test]
        fn unexotica_has_its_place_in_the_cache() {
            const ADDRESS: &str = "ftp://ftp.exotica.org.uk/pub/exotica/media/audio/UnExoticA/\
                                   Game/Fulton_Douglas/Will_Harveys_Zany_Golf.lha/fp.none";
            let caches = TempFolder::new();
            caches.write(
                "unexotica/a8047c1938d013a810dcf796729ed83c",
                lha::archive(&[("fp.none", DAMAGED_MODULE)]),
            );
            assert!(is_kept(&[], &caches, ADDRESS));
        }
    }
}

// The catalog's own makers of test files.
#[cfg(all(test, feature = "amiga"))]
#[path = "../crates/retro-catalog/tests/lha/mod.rs"]
mod lha;
#[cfg(all(test, feature = "c64"))]
#[path = "../crates/retro-catalog/tests/host/sid.rs"]
mod sid;
