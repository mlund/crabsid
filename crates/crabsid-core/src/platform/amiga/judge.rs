// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Tells the catalog what is music in an archive that has other files, too.

use super::Uade;
use crate::engine::{Format, LARGEST_FILE};
use retro_catalog::Verdict;

/// Tells music for the Amiga by the name of a file and its contents, as
/// [`Source::unexotica`](retro_catalog::Source::unexotica) wants it. Takes a moment to
/// make.
pub fn judge() -> impl Fn(&str, &[u8]) -> Verdict + Send + Sync + 'static {
    let uade = Uade::new();
    move |name, bytes| verdict(&uade, name, bytes)
}

/// Samples and a format without a player, whose names may end like those of others.
const NO_MUSIC: [&str; 2] = ["8svx.", "mxtx."];

fn verdict(uade: &Uade, name: &str, bytes: &[u8]) -> Verdict {
    if bytes.len() as u64 > LARGEST_FILE {
        Verdict::No
    } else if uade.recognises(name, bytes) {
        Verdict::Music
    } else if NO_MUSIC.iter().any(|it| name.starts_with(it)) {
        Verdict::No
    } else if uade.may_play(name, bytes) {
        // Many instruments have such names, too.
        Verdict::Perhaps
    } else {
        Verdict::No
    }
}

#[cfg(test)]
mod tests {
    use super::super::companions::Companions;
    use super::super::testing::{NORMAL, survives_a_playlist, tracker_module};
    use super::lha::{archive as lha, joined, latin1_archive};
    use super::*;
    use crate::browser::Browser;
    use crate::browser::testing::{enter, rows, search};
    use crate::collection::testing::TempFolder;
    use crate::collection::{Archive, Collection, Finder, KeptBy, Kind, open};
    use crate::engine::testing::{SAMPLE_RATE, render};
    use crate::engine::{Module, SILENCE};
    use retro_catalog::Source;
    use std::sync::Arc;
    use uade::players::Players;
    use uade::{CompanionFiles, CompanionPath};

    const ROOT: &str = "ftp://ftp.exotica.org.uk/pub/exotica/media/audio/UnExoticA";
    /// Nobody answers there.
    const OFFLINE: &str = "ftp://127.0.0.1:9/UnExoticA";
    /// In the catalog's index.
    const GOLF: &str = "Game/Robotham_Paul/Starlord.lha";
    const TEXT: &[u8] = b"Just some text, longer than the shortest of modules may be.";

    fn archive(root: &str) -> Archive {
        let source = |root: &str| Source::unexotica(root, judge());
        Archive::new("UnExoticA", root, source).kept_in("unexotica", KeptBy::Path)
    }

    /// Folders for downloads, where an earlier version kept `golf`.
    fn kept(golf: &[u8]) -> TempFolder {
        let caches = TempFolder::new();
        let cache = archive(ROOT).cache(Some(caches.path()));
        cache.keep(&format!("{ROOT}/{GOLF}"), golf).unwrap();
        caches
    }

    /// As after a start without a network.
    fn offline(caches: &TempFolder) -> (Box<dyn Collection>, Box<dyn Finder>) {
        let (mut collections, finder) = open(vec![archive(OFFLINE)], Some(caches.path()));
        (collections.remove(0), finder)
    }

    fn browser(caches: &TempFolder) -> Browser {
        let (collection, finder) = offline(caches);
        Browser::new(vec![collection], &[]).with_finder(finder)
    }

    fn title(module: &Module) -> String {
        let engine = Uade::new().open(module, None, SAMPLE_RATE).ok().unwrap();
        engine.info().title
    }

    /// Selects the row called `name`, and opens it.
    fn choose(browser: &mut Browser, name: &str) -> Option<Module> {
        let rows = rows(browser);
        let row = rows.iter().position(|(label, _)| label == name);
        browser.select(row.unwrap_or_else(|| panic!("no {name} in {rows:?}")));
        enter(browser).unwrap()
    }

    // Invariant: a song needs no opening of its archive, which is only read to play it.
    #[test]
    fn found_songs_play() {
        let caches = kept(&lha(&[
            ("Starlord/mars1.dat", &tracker_module("Zany", NORMAL)),
            ("Starlord/mars2.dat", TEXT),
        ]));
        let mut browser = browser(&caches);
        search(&mut browser, "starlord");
        let songs = ["mars1.dat", "mars2.dat"].map(|name| (name.into(), Kind::Tune));
        assert_eq!(rows(&browser), songs);
        let first = browser.rows(0..1, None).remove(0);
        let known = (first.author.as_deref(), first.album.as_deref());
        assert_eq!(known, (Some("Robotham Paul"), Some("Starlord")));
        let (list, row) = browser.enter().unwrap();
        // The folder in the archive, of the same name, is not worth telling.
        let origin = browser.origin(&list.track(row).unwrap());
        assert_eq!(origin.as_deref(), Some("UnExoticA \u{203a} Starlord"));
        assert_eq!(title(&choose(&mut browser, "mars1.dat").unwrap()), "Zany");
        assert_eq!(choose(&mut browser, "mars2.dat").unwrap().bytes, TEXT);
    }

    // Invariant: what earlier versions downloaded opens without a network, and stays.
    #[test]
    fn opened_archives_stay_across_versions_restarts_and_refreshes() {
        let caches = kept(&lha(&[("fp.a", TEXT)]));
        for _ in ["update", "restart"] {
            let (collection, _) = offline(&caches);
            collection.prepare(true).unwrap();
            assert_eq!(
                collection.fetch(&format!("{GOLF}/fp.a")).unwrap().bytes,
                TEXT
            );
        }
    }

    #[test]
    fn archives_that_cannot_be_had_are_errors() {
        let (collection, _) = offline(&TempFolder::new());
        assert!(collection.fetch(&format!("{GOLF}/fp.a")).is_err());
        for folder in ["Game/Nobody", "Games"] {
            assert!(collection.list(folder).is_err(), "{folder}");
        }
    }

    // Invariant: a tune's source leads back to it, whatever its name.
    #[test]
    fn oddly_named_tunes_survive_a_playlist() {
        // Backslashes end folders, and letters are in Latin-1.
        for (name, path) in [
            ("A/B/fp.a", "A/B/fp.a"),
            ("fp.#1 @3?", "fp.#1 @3?"),
            ("fp.\u{e9}\nb ", "fp.\u{c3}\u{a9}\nb "),
            ("a\\fp.b", "a/fp.b"),
        ] {
            let caches = kept(&lha(&[(name, TEXT)]));
            let (collection, _) = offline(&caches);
            survives_a_playlist(collection, &format!("{GOLF}/{path}"), Some(2));
        }
    }

    // Players ask for files by names in Latin-1, as on an Amiga.
    #[test]
    fn players_find_instruments_with_accents() {
        let instrument = latin1_archive(b"Golf/Instruments/fl\xFBte", b"wave");
        let golf = joined(&[&instrument, &lha(&[("Golf/fp.a", TEXT)])]);
        let caches = kept(&golf);
        let (collection, _) = offline(&caches);
        let module = collection.fetch(&format!("{GOLF}/Golf/fp.a")).unwrap();
        let mut companions = Companions::new(Players::all(), Arc::new(module));
        let found = companions.load(CompanionPath::Instrument("fl\u{fb}te"));
        assert_eq!(found.as_deref(), Some(&b"wave"[..]));
    }

    macro_rules! judge_tests {
        ($($name:ident: $file:expr, $content:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(judge()($file, $content), $expected);
                }
            )*
        };
    }

    judge_tests! {
        content_is_enough: "x", &tracker_module("", NORMAL) => Verdict::Music,
        prefixes_are_enough: "fp.title", TEXT => Verdict::Music,
        suffixes_are_not: "title.fp", TEXT => Verdict::Perhaps,
        samples_are_no_music: "8svx.fp", TEXT => Verdict::No,
        texts_are_no_music: "readme", TEXT => Verdict::No,
        // Players would refuse it.
        huge_files_are_no_music: "fp.title", &vec![1; LARGEST_FILE as usize + 1] => Verdict::No,
        largest_files_are: "fp.title", &vec![1; LARGEST_FILE as usize] => Verdict::Music,
    }

    /// Asks the real server, so run it by hand with `--ignored`, and with FTP.
    #[test]
    #[ignore = "needs the network"]
    fn real_tune_in_two_files_plays() {
        let collection = open(vec![archive(ROOT)], None).0.remove(0);
        let path = "Game/Huelsbeck_Chris/Monkey_Island.lha/Monkey_Island/mdat.Monkey_Island";
        let module = collection.fetch(path).unwrap();
        let mut engine = Uade::new().open(&module, None, SAMPLE_RATE).ok().unwrap();
        let sound = render(&mut *engine, SAMPLE_RATE as usize, 512);
        assert!(sound.iter().any(|frame| *frame != SILENCE));
    }
}

/// The catalog's own writer of test archives.
#[cfg(test)]
#[path = "../../../../retro-catalog/tests/lha/mod.rs"]
mod lha;
