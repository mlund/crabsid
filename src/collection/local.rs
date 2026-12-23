// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The user's own files.

use super::{Collection, Entry, below, read_folder};
use crate::engine::{self, Module};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// A folder on disk, and everything below it.
pub struct LocalFiles {
    top: PathBuf,
}

impl LocalFiles {
    pub const fn new(top: PathBuf) -> Self {
        Self { top }
    }
}

impl Collection for LocalFiles {
    fn name(&self) -> &'static str {
        "Local files"
    }

    /// Goes by content, since file names say little about old music.
    fn list(&self, folder: &str) -> io::Result<Vec<Entry>> {
        read_folder(&self.top, folder, |path| {
            head(path).is_ok_and(|head| engine::recognises(&head))
        })
    }

    fn fetch(&self, path: &str) -> io::Result<Module> {
        Module::read(below(&self.top, path)?)
    }

    fn locate(&self, source: &str) -> Option<String> {
        let path = Path::new(source).strip_prefix(&self.top).ok()?;
        let parts: Option<Vec<_>> = path.iter().map(|part| part.to_str()).collect();
        let path = parts?.join("/");
        below(&self.top, &path).is_ok().then_some(path)
    }
}

fn head(path: &Path) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    let most = engine::HEAD_BYTES as u64;
    File::open(path)?.take(most).read_to_end(&mut head)?;
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::super::testing::TempFolder;
    use super::*;
    use crate::engine::TuneInfo;

    #[test]
    fn shows_music_whatever_its_name() {
        let folder = TempFolder::new();
        folder.write("no extension", "RSID and more");
        folder.write("fake.sid", "not music");
        folder.write("empty.sid", "");
        let files = LocalFiles::new(folder.path().to_path_buf());
        let names: Vec<_> = files
            .list("")
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["no extension"]);
    }

    // A playlist has one line for each tune.
    #[cfg(unix)]
    #[test]
    fn names_with_line_breaks_are_left_out() {
        let folder = TempFolder::new();
        folder.write("a\nb", "PSID");
        folder.write("a\rb/tune", "PSID");
        let files = LocalFiles::new(folder.path().to_path_buf());
        assert_eq!(files.list("").unwrap(), []);
    }

    // Invariant: nothing above the top folder can be reached.
    #[test]
    fn paths_cannot_climb_out() {
        let folder = TempFolder::new();
        folder.write("secret.sid", "PSID");
        folder.write("top/tune.sid", "PSID");
        let files = LocalFiles::new(folder.path().join("top"));
        let absolute = folder.path().join("secret.sid");
        let absolute = absolute.to_str().unwrap();
        for path in ["../secret.sid", "x/../../secret.sid", absolute] {
            assert!(files.fetch(path).is_err(), "{path}");
        }
        for path in ["..", "/"] {
            assert!(files.list(path).is_err(), "{path}");
        }
        let climbing = folder.path().join("top/../secret.sid");
        assert_eq!(files.locate(climbing.to_str().unwrap()), None);
        assert_eq!(files.locate(absolute), None);
    }

    // Invariant: a collection without an index still works.
    #[test]
    fn has_no_index() {
        let folder = TempFolder::new();
        let mut files = LocalFiles::new(folder.path().to_path_buf());
        assert!(files.prepare(true).is_ok());
        assert_eq!(files.search("tune"), None);
        assert_eq!(files.label(&Entry::top("tune")), "tune");
        assert_eq!(files.song_length(&TuneInfo::default()), None);
    }

    #[cfg(unix)]
    #[test]
    fn follows_links() {
        let folder = TempFolder::new();
        folder.write("elsewhere/tune.sid", "PSID");
        folder.write("top/here", "");
        let link = folder.path().join("top/music");
        std::os::unix::fs::symlink(folder.path().join("elsewhere"), link).unwrap();
        let files = LocalFiles::new(folder.path().join("top"));
        assert_eq!(files.list("").unwrap()[0].path, "music");
        assert_eq!(files.fetch("music/tune.sid").unwrap().bytes, b"PSID");
    }
}
