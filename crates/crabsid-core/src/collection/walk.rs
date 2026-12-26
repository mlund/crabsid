// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What is in a folder of the user's own, for the catalog to choose from.

use super::drive::Pulse;
use super::join;
use retro_catalog::{File, Listing};
use std::fs::{self, DirEntry, Metadata, ReadDir};
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// All files in and below `root`, without hidden ones. Links are left out, as they may
/// lead anywhere, even back; only `root` itself may be one.
pub fn walk(root: &Path, pulse: &Pulse) -> io::Result<Listing> {
    let mut walk = Walk {
        listing: Listing::default(),
        folders: vec![],
    };
    let drive = drive(root)?;
    // Unlike any below it, as there is nothing to say without the root.
    walk.look_into("", fs::read_dir(root)?, pulse)?;
    while let Some(folder) = walk.folders.pop() {
        pulse.beat()?;
        match fs::read_dir(root.join(&folder)) {
            Ok(entries) => walk.look_into(&folder, entries, pulse)?,
            Err(why) => walk.miss(&folder, &why),
        }
    }
    // What was on a drive that has just been pulled out is not gone.
    if self::drive(root)? != drive {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(walk.listing)
}

/// Tells a drive from the empty folder that it may leave in its place.
#[cfg(unix)]
fn drive(root: &Path) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(root).map(|it| it.dev())
}

/// Elsewhere, the root goes with its drive.
#[cfg(not(unix))]
fn drive(root: &Path) -> io::Result<()> {
    fs::metadata(root).map(drop)
}

struct Walk {
    listing: Listing,
    /// Yet to be looked into.
    folders: Vec<String>,
}

impl Walk {
    fn look_into(&mut self, folder: &str, entries: ReadDir, pulse: &Pulse) -> io::Result<()> {
        for entry in entries {
            pulse.beat()?;
            match entry {
                Ok(entry) => self.look_at(folder, &entry),
                // Nobody knows which one that was.
                Err(why) => self.miss(folder, &why),
            }
        }
        Ok(())
    }

    fn look_at(&mut self, folder: &str, entry: &DirEntry) {
        // A playlist could not hold any other name.
        let Ok(name) = entry.file_name().into_string() else {
            return;
        };
        if name.starts_with('.') {
            return;
        }
        let path = join(folder, &name);
        // Of a link itself, which is neither a folder nor a file.
        match entry.metadata() {
            Ok(it) if it.is_dir() => self.folders.push(path),
            Ok(it) if it.is_file() => self.listing.files.push(file(path, &it)),
            Ok(_) => {}
            Err(why) => self.miss(&path, &why),
        }
    }

    /// Notes that `path` is there but refuses, unless it has just been removed.
    fn miss(&mut self, path: &str, why: &io::Error) {
        if why.kind() != io::ErrorKind::NotFound {
            self.listing.unreadable.push(path.to_string());
        }
    }
}

fn file(path: String, metadata: &Metadata) -> File {
    let changed = metadata.modified().map(stamp);
    File {
        path,
        size: metadata.len(),
        // Without the time, there is still the size.
        stamp: changed.unwrap_or_default(),
    }
}

fn stamp(time: SystemTime) -> String {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_nanos().to_string(),
        Err(why) => format!("-{}", why.duration().as_nanos()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::drive::Drive;
    use crate::collection::testing::{DEADLINE, TempFolder};

    fn list(root: &Path) -> io::Result<Listing> {
        let root = root.to_path_buf();
        Drive::default().ask(DEADLINE, move |pulse| walk(&root, pulse))
    }

    /// The paths of all files, and of what is unreadable, each sorted.
    fn paths(root: &Path) -> (Vec<String>, Vec<String>) {
        let mut listing = list(root).unwrap();
        listing.unreadable.sort();
        let mut files: Vec<_> = listing.files.into_iter().map(|it| it.path).collect();
        files.sort();
        (files, listing.unreadable)
    }

    fn only(files: &[&str]) -> (Vec<String>, Vec<String>) {
        (files.iter().map(ToString::to_string).collect(), vec![])
    }

    #[test]
    fn finds_all_but_hidden_files() {
        let folder = TempFolder::new();
        for name in ["b", "a/c.sid", "a/z/deep", ".hidden", ".git/x", "a/._c.sid"] {
            folder.write(name, "x");
        }
        fs::create_dir(folder.path().join("empty")).unwrap();
        assert_eq!(paths(folder.path()), only(&["a/c.sid", "a/z/deep", "b"]));
    }

    #[test]
    fn missing_root_is_an_error() {
        let folder = TempFolder::new();
        folder.write("file", "x");
        assert!(list(&folder.path().join("none")).is_err());
        assert!(list(&folder.path().join("file")).is_err());
    }

    // Invariant: a drive that is pulled out does not pass for an empty one.
    #[test]
    fn root_that_goes_meanwhile_is_an_error() {
        let folder = TempFolder::new();
        let root = folder.path().join("drive");
        folder.write("drive/a/tune.sid", "x");
        folder.write("drive/b/tune.sid", "x");
        let pull_out = || {
            let _ = fs::remove_dir_all(&root);
            Ok(())
        };
        assert!(walk(&root, &Pulse(&pull_out)).is_err());
    }

    // Invariant: a changed file has another stamp or size, and no other has.
    #[test]
    fn stamps_tell_changes() {
        let folder = TempFolder::new();
        folder.write("tune", "old");
        let first = list(folder.path()).unwrap();
        assert_eq!(first.files[0].size, 3);
        assert_eq!(list(folder.path()).unwrap(), first);
        let path = folder.path().join("tune");
        let file = fs::File::options().write(true).open(path).unwrap();
        // Even one from before 1970, as some archives have.
        for time in [UNIX_EPOCH - DEADLINE, UNIX_EPOCH + DEADLINE] {
            file.set_modified(time).unwrap();
            let next = list(folder.path()).unwrap();
            assert_ne!(next.files[0].stamp, first.files[0].stamp);
        }
        file.set_modified(UNIX_EPOCH - DEADLINE).unwrap();
        let before = list(folder.path()).unwrap();
        file.set_modified(UNIX_EPOCH + DEADLINE).unwrap();
        assert_ne!(list(folder.path()).unwrap(), before);
    }

    #[cfg(unix)]
    mod on_unix {
        use super::*;
        use std::os::unix::fs::{PermissionsExt, symlink};
        use std::path::PathBuf;

        // Invariant: nothing outside the folder is read, and nothing twice.
        #[test]
        fn links_are_left_out() {
            let folder = TempFolder::new();
            folder.write("outside/tune.sid", "x");
            folder.write("top/own.sid", "x");
            let at = |path: &str| folder.path().join(path);
            symlink(at("outside"), at("top/folder")).unwrap();
            symlink(at("outside/tune.sid"), at("top/tune.sid")).unwrap();
            symlink(at("top"), at("top/again")).unwrap();
            symlink(at("nowhere"), at("top/broken")).unwrap();
            assert_eq!(paths(&at("top")), only(&["own.sid"]));
            symlink(at("top"), at("link")).unwrap();
            assert_eq!(paths(&at("link")), only(&["own.sid"]));
        }

        /// Closed until dropped, so that the folder can be removed.
        struct Closed(PathBuf);

        impl Closed {
            fn new(path: PathBuf) -> Self {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
                Self(path)
            }
        }

        impl Drop for Closed {
            fn drop(&mut self) {
                fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700)).unwrap();
            }
        }

        // Invariant: what cannot be looked at is not taken for gone.
        #[test]
        fn closed_folders_are_named() {
            let folder = TempFolder::new();
            folder.write("a/closed/tune.sid", "x");
            folder.write("b.sid", "x");
            let closed = Closed::new(folder.path().join("a/closed"));
            if fs::read_dir(&closed.0).is_ok() {
                // Nothing is closed to root.
                return;
            }
            let expected = (vec!["b.sid".to_string()], vec!["a/closed".to_string()]);
            assert_eq!(paths(folder.path()), expected);
        }
    }
}
