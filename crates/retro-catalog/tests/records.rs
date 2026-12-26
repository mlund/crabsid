// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What is saved about folders, and what a later scan makes of it.

mod host;

use host::sid::{named, sid};
use host::{Fake, Folder, MUSIC, abandon, now};
use proptest::prelude::*;
use retro_catalog::{Catalog, Checksum, Host, Listing, Query, Source};
use std::io;
use std::pin::pin;

const RED: &str = "/home/me/Music/a/red.sid";
const GREEN: &str = "/home/me/Music/a/green.sid";
const BLUE: &str = "/home/me/Music/blue.sid";
const NEW: &str = "/home/me/Music/new.sid";
/// Enough for any operation to finish.
const MANY_WAITS: usize = 50;

fn tune(title: &str) -> Vec<u8> {
    named(title.as_bytes(), b"", b"")
}

fn disk() -> Fake {
    let host = Fake::default();
    host.write(RED, tune("Red"));
    host.write(GREEN, tune("Green"));
    host.write(BLUE, tune("Blue"));
    host
}

/// The titles of all tunes, or nothing if there is nothing to search.
fn titles<H: Host>(folder: &Folder<H>) -> Option<Vec<String>> {
    let tunes = folder.search("")?.tunes;
    Some(tunes.into_iter().map(|tune| tune.title).collect())
}

fn has(folder: &Folder<&Fake>, expected: &[&str]) -> bool {
    titles(folder) == some(expected)
}

/// The titles after a restart without the folder, as when its drive is missing.
fn after_restart(host: &Fake) -> Option<Vec<String>> {
    let missing = MissingDrive(host);
    let folder = Folder::new(&missing);
    assert!(now(folder.prepare(false)).is_err());
    titles(&folder)
}

/// Has what another host kept, but none of its files.
struct MissingDrive<'a>(&'a Fake);

impl Host for &MissingDrive<'_> {
    async fn download(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }
    async fn kept(&self, address: &str) -> Option<Vec<u8>> {
        self.0.kept(address).await
    }
    async fn keep(&self, _: &str, _: &[u8]) -> io::Result<()> {
        panic!("nothing new to keep")
    }
    async fn list(&self, _: &str) -> io::Result<Listing> {
        Err(io::ErrorKind::NotFound.into())
    }
}

fn some(titles: &[&str]) -> Option<Vec<String>> {
    Some(titles.iter().map(ToString::to_string).collect())
}

const ALL: [&str; 3] = ["Green", "Red", "Blue"];

#[test]
fn a_scan_outlives_a_restart() {
    let host = disk();
    Folder::prepared(&host);
    assert_eq!(after_restart(&host), some(&ALL));
}

// Everything that a search or a list shows, not only what the tests above look at.
#[test]
fn saved_tunes_are_the_same() {
    let host = disk();
    host.write(NEW, named(b"\xC5", b"Rob <?>", b"19?? Me"));
    host.write("/home/me/Music/nameless.sid", sid(7));
    let all = || Folder::prepared(&host).search("");
    let expected = all();
    host.reads();
    assert_eq!(all(), expected);
    assert_eq!(host.reads(), [""; 0]);
}

#[test]
fn only_changed_files_are_read_again() {
    let host = disk();
    // Even what turned out to be no music.
    host.write("/home/me/Music/broken.sid", "PSID");
    let folder = Folder::prepared(&host);
    assert_eq!(host.reads().len(), 4);
    host.write(RED, tune("Redder"));
    host.write(NEW, tune("New"));
    now(folder.prepare(true)).unwrap();
    assert_eq!(host.reads(), [RED, NEW]);
    assert!(has(&folder, &["Green", "Redder", "Blue", "New"]));
}

#[test]
fn deleted_files_go_away() {
    let host = disk();
    let folder = Folder::prepared(&host);
    host.delete(RED);
    now(folder.prepare(true)).unwrap();
    assert!(has(&folder, &["Green", "Blue"]));
    assert_eq!(after_restart(&host), some(&["Green", "Blue"]));
}

macro_rules! unreadable_tests {
    ($($name:ident: $locked:expr, $changed:expr => $titles:expr, $named:expr,)*) => {
        $(
            // Invariant: only what is confirmed gone is removed.
            #[test]
            fn $name() {
                let host = disk();
                let folder = Folder::prepared(&host);
                host.lock($locked);
                host.write($changed, tune("Changed"));
                host.write(NEW, tune("New"));
                let why = now(folder.prepare(true)).unwrap_err();
                assert!(why.to_string().contains($named), "{why}");
                // Everything else is new, here and after a restart.
                assert_eq!(titles(&folder), some(&$titles));
                assert_eq!(after_restart(&host), some(&$titles));
                // Neither is it forgotten that something is missing.
                host.unlock();
                now(folder.prepare(true)).unwrap();
                assert!(titles(&folder).unwrap().contains(&"Changed".to_string()));
                // And what is gone for good does go.
                host.delete($locked);
                now(folder.prepare(true)).unwrap();
                assert!(!titles(&folder).unwrap().contains(&"Changed".to_string()));
            }
        )*
    };
}

unreadable_tests! {
    folder_without_permission: "/home/me/Music/a", RED => ["Green", "Red", "Blue", "New"], "/home/me/Music/a",
    file_without_permission: BLUE, BLUE => ["Green", "Red", "Blue", "New"], BLUE,
}

// A folder such as `ab` is not in `a`.
#[test]
fn unreadable_folders_protect_only_their_own() {
    let host = disk();
    host.write("/home/me/Music/ab.sid", tune("Neighbour"));
    host.write("/home/me/Music/ab/c.sid", tune("Other"));
    let folder = Folder::prepared(&host);
    host.lock("/home/me/Music/a");
    host.delete("/home/me/Music/ab");
    assert!(now(folder.prepare(true)).is_err());
    assert!(has(&folder, &ALL));
}

// As macOS always does with some folders.
#[test]
fn first_scan_passes_over_unreadable_folders() {
    let host = disk();
    host.lock("/home/me/Music/a");
    let folder = Folder::new(&host);
    for _ in 0..2 {
        assert!(now(folder.prepare(false)).is_err());
        assert!(has(&folder, &["Blue"]));
    }
    // It would not get any better by itself.
    assert_eq!(host.lists(), 1);
}

/// Whether a search says that `folder` may have more.
fn may_have_more<H: Host>(folder: &Folder<H>) -> bool {
    let found = folder.catalog.search(&Query::new(""), 1).unwrap();
    !found.incomplete.is_empty()
}

// Invariant: a search never claims to cover what could not be read.
#[test]
fn unreadable_folders_leave_a_search_incomplete() {
    let host = disk();
    host.lock("/home/me/Music/a");
    let folder = Folder::new(&host);
    assert!(now(folder.prepare(false)).is_err());
    assert!(has(&folder, &["Blue"]) && may_have_more(&folder));
    host.unlock();
    now(folder.prepare(true)).unwrap();
    assert!(has(&folder, &ALL) && !may_have_more(&folder));
}

// The same after a restart, even if the folder is not there to scan again, and with
// nothing else new to save.
#[test]
fn saved_scans_tell_whether_they_are_whole() {
    let host = disk();
    let folder = Folder::prepared(&host);
    let missing = MissingDrive(&host);
    let saved_as_partial = || {
        let folder = Folder::new(&missing);
        assert!(now(folder.prepare(false)).is_err());
        assert_eq!(titles(&folder), some(&ALL));
        may_have_more(&folder)
    };
    assert!(!saved_as_partial());
    host.lock("/home/me/Music/a");
    assert!(now(folder.prepare(true)).is_err());
    assert!(saved_as_partial());
    host.unlock();
    now(folder.prepare(true)).unwrap();
    assert!(!saved_as_partial());
}

// Invariant: a failed scan changes nothing.
#[test]
fn missing_folder_keeps_the_last_scan() {
    let host = disk();
    let folder = Folder::prepared(&host);
    host.delete(MUSIC);
    assert!(now(folder.prepare(true)).is_err());
    assert!(has(&folder, &ALL));
    assert_eq!(after_restart(&host), some(&ALL));
}

// Invariant: a drive that is not there does not pass for an empty one.
#[test]
fn folder_left_by_a_drive_keeps_the_last_scan() {
    let host = disk();
    let folder = Folder::prepared(&host);
    host.leaves_folders.set(true);
    host.delete(MUSIC);
    assert!(now(folder.prepare(true)).is_err());
    assert!(has(&folder, &ALL));
    assert_eq!(after_restart(&host), some(&ALL));
    // Anything else there shows that the tunes are gone.
    host.write("/home/me/Music/notes.txt", "x");
    now(folder.prepare(true)).unwrap();
    assert!(has(&folder, &[]));
}

// Invariant: what is here and what is saved never differ for good.
#[test]
fn failed_save_keeps_the_last_scan() {
    let host = disk();
    let folder = Folder::prepared(&host);
    host.write(NEW, tune("New"));
    host.has_full_disk.set(true);
    let why = now(folder.prepare(true)).unwrap_err();
    assert_eq!(why.kind(), io::ErrorKind::StorageFull);
    assert!(has(&folder, &ALL));
    assert_eq!(after_restart(&host), some(&ALL));
    host.has_full_disk.set(false);
    now(folder.prepare(true)).unwrap();
    assert!(has(&folder, &["Green", "Red", "Blue", "New"]));
}

#[test]
fn nothing_new_needs_no_saving() {
    let host = disk();
    Folder::prepared(&host);
    host.has_full_disk.set(true);
    now(Folder::prepared(&host).prepare(true)).unwrap();
}

#[test]
fn empty_folders_are_searched_too() {
    let host = Fake::default();
    host.write("/home/me/Music/cover.png", "PNG");
    assert!(has(&Folder::prepared(&host), &[]));
    assert_eq!(after_restart(&host), some(&[]));
}

#[test]
fn saved_tunes_are_of_use_during_the_scan() {
    let host = disk();
    Folder::prepared(&host);
    host.write(NEW, tune("New"));
    host.is_slow.set(true);
    let folder = Folder::new(&host);
    let mut start = pin!(folder.prepare(false));
    // Reading what was saved, then the listing.
    assert!(abandon(start.as_mut(), 2));
    assert!(has(&folder, &ALL));
    let found = folder.catalog.search(&Query::new(""), 1).unwrap();
    assert_eq!(found.incomplete, []);
}

// Invariant: giving up at any point leaves a whole scan, here and saved.
#[test]
fn abandoned_scans_leave_whole_ones() {
    let new = ["Green", "Blue", "New"];
    let mut were_abandoned = 0;
    for waits in 1..MANY_WAITS {
        let host = disk();
        let folder = Folder::prepared(&host);
        host.delete(RED);
        host.write(NEW, tune("New"));
        host.is_slow.set(true);
        were_abandoned += usize::from(abandon(folder.prepare(true), waits));
        host.is_slow.set(false);
        for titles in [titles(&folder), after_restart(&host)] {
            assert!(
                titles == some(&ALL) || titles == some(&new),
                "{waits}: {titles:?}"
            );
        }
    }
    // The listing, one file, and saving.
    assert_eq!(were_abandoned, 3);
}

// Invariant: a later scan replaces what an abandoned one has saved, even if all is
// as it was before both.
#[test]
fn abandoned_save_does_not_outlive_a_later_scan() {
    let host = disk();
    let folder = Folder::prepared(&host);
    host.write(NEW, tune("New"));
    host.answers_late.set(true);
    assert!(abandon(folder.prepare(true), 1));
    host.answers_late.set(false);
    host.delete(NEW);
    now(folder.prepare(true)).unwrap();
    assert!(has(&folder, &ALL));
    assert_eq!(after_restart(&host), some(&ALL));
}

// Invariant: the scan that looked last wins, here and saved.
#[test]
fn slow_scan_does_not_undo_a_later_one() {
    for waits in 1..MANY_WAITS {
        let host = disk();
        let folder = Folder::new(&host);
        host.is_slow.set(true);
        let mut start = pin!(folder.prepare(false));
        let is_starting = abandon(start.as_mut(), waits);
        host.is_slow.set(false);
        host.delete(RED);
        host.write(NEW, tune("New"));
        let mut refresh = pin!(folder.prepare(true));
        let is_refreshing = abandon(refresh.as_mut(), 1);
        if is_starting {
            // Fails if it had yet to read what is gone now.
            let _ = now(start);
        }
        if is_refreshing {
            now(refresh).unwrap();
        }
        let expected = some(&["Green", "Blue", "New"]);
        assert_eq!(titles(&folder), expected, "{waits}");
        assert_eq!(after_restart(&host), expected, "{waits}");
    }
}

#[test]
fn whoever_waited_for_a_scan_does_not_repeat_it() {
    let host = disk();
    let folder = Folder::new(&host);
    host.is_slow.set(true);
    let mut first = pin!(folder.prepare(false));
    assert!(abandon(first.as_mut(), 1));
    host.is_slow.set(false);
    let mut second = pin!(folder.prepare(false));
    assert!(abandon(second.as_mut(), 1));
    now(first).unwrap();
    now(second).unwrap();
    assert_eq!(host.lists(), 1);
    now(folder.prepare(true)).unwrap();
    assert_eq!(host.lists(), 1);
}

// Invariant: a slow source holds up no other.
#[test]
fn stuck_drives_hold_up_nobody_else() {
    let host = disk();
    host.write("/net/other.sid", tune("Other"));
    host.stuck.replace(Some("/net".into()));
    let mut folder = Folder::new(&host);
    let net = folder.catalog.add(Source::files("/net"));
    let mut stuck = pin!(folder.catalog.prepare(&net, false));
    assert!(abandon(stuck.as_mut(), MANY_WAITS));
    now(folder.prepare(false)).unwrap();
    assert!(has(&folder, &ALL));
}

// Invariant: records belong to a root, whatever the folder is called.
#[test]
fn folders_with_the_same_name_stay_apart() {
    const ROOTS: [&str; 2] = ["/home/me/Music", "/net/Music"];
    let host = disk();
    host.write("/net/Music/other.sid", tune("Other"));
    let titles_in = |roots: &[&str]| {
        host.reads();
        let mut catalog = Catalog::new(&host);
        for root in roots {
            let source = catalog.add(Source::files(root));
            now(catalog.prepare(&source, false)).unwrap();
        }
        let found = catalog.search(&Query::new(""), usize::MAX).unwrap();
        let titles = found.tunes.into_iter().map(|tune| tune.title);
        titles.collect::<Vec<_>>()
    };
    assert_eq!(titles_in(&ROOTS), ["Green", "Red", "Blue", "Other"]);
    assert_eq!(
        titles_in(&[ROOTS[1], ROOTS[0]]),
        ["Other", "Green", "Red", "Blue"]
    );
    assert_eq!(titles_in(&ROOTS[1..]), ["Other"]);
    assert_eq!(host.reads(), [""; 0]);
}

#[test]
fn records_of_another_version_are_made_again() {
    let host = disk();
    Folder::prepared(&host);
    // The first letter of what tells the format.
    host.damage(|bytes| bytes[0] ^= 1);
    assert_eq!(after_restart(&host), None);
    assert!(has(&Folder::prepared(&host), &ALL));
    assert_eq!(after_restart(&host), some(&ALL));
}

proptest! {
    // Invariant: damaged records never crash or give wrong tunes.
    #[test]
    fn damaged_records_count_as_none(at: prop::sample::Index, change in 0..=u8::MAX, cut: bool) {
        let host = disk();
        Folder::prepared(&host);
        host.damage(|bytes| {
            let at = at.index(bytes.len());
            match cut {
                true => bytes.truncate(at),
                false => bytes[at] ^= change,
            }
        });
        let expected = if !cut && change == 0 { some(&ALL) } else { None };
        prop_assert_eq!(after_restart(&host), expected);
    }

    // Invariant: after any changes, a scan has what a first one would have.
    #[test]
    fn later_scans_are_as_good_as_new(
        steps in prop::collection::vec((0..4usize, 0..4u8), 1..12), restart: bool
    ) {
        const PATHS: [&str; 4] = [RED, GREEN, BLUE, NEW];
        let host = disk();
        let mut folder = Folder::prepared(&host);
        for (path, mark) in steps {
            match mark {
                0 => host.delete(PATHS[path]),
                _ => host.write(PATHS[path], sid(mark)),
            }
            host.write("/home/me/Music/notes.txt", "");
            if restart {
                folder = Folder::new(&host);
            }
            now(folder.prepare(true)).unwrap();
            for path in PATHS {
                let id = folder.catalog.find(path).unwrap();
                let known = folder.catalog.tune(&id).map(|tune| tune.checksum.unwrap());
                let there = now(folder.catalog.load(&id)).ok();
                let there = there.map(|tune| Checksum::of(&tune.bytes));
                prop_assert_eq!(known, there);
            }
        }
    }
}
