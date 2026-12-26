// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The user's own files.

use super::{Collection, Entry, below, read_file, read_folder};
use crate::engine::{Formats, LARGEST_FILE, Module};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A folder on disk, and everything below it.
pub struct LocalFiles {
    top: PathBuf,
    formats: Arc<Formats>,
}

impl LocalFiles {
    /// What users know it by.
    pub const NAME: &str = "Local files";

    /// What is below `top`, showing files that one of `formats` recognises.
    pub const fn new(top: PathBuf, formats: Arc<Formats>) -> Self {
        Self { top, formats }
    }
}

fn is_music(formats: &Formats, path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    head(path, formats.head_bytes()).is_ok_and(|head| formats.recognises(&name, &head))
}

impl Collection for LocalFiles {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn list(&self, folder: &str) -> io::Result<Vec<Entry>> {
        let formats = Arc::clone(&self.formats);
        read_folder(&self.top, folder, move |path| is_music(&formats, path))
    }

    fn fetch(&self, path: &str) -> io::Result<Module> {
        read_file(&below(&self.top, path)?)
    }

    fn locate(&self, source: &str) -> Option<String> {
        let path = Path::new(source).strip_prefix(&self.top).ok()?;
        let parts: Option<Vec<_>> = path.iter().map(|part| part.to_str()).collect();
        let path = parts?.join("/");
        below(&self.top, &path).is_ok().then_some(path)
    }
}

fn head(path: &Path, bytes: usize) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    let file = File::open(path)?;
    if file.metadata()?.len() > LARGEST_FILE {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    file.take(bytes as u64).read_to_end(&mut head)?;
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::Kind;
    use crate::collection::testing::{TempFolder, collection_contract_tests};
    use crate::engine::TuneInfo;
    use crate::engine::testing::FakeFormat;

    const TUNE: &str = "TUNE";

    fn files_in(top: impl Into<PathBuf>) -> LocalFiles {
        let mut formats = Formats::default();
        formats.add(FakeFormat(TUNE));
        LocalFiles::new(top.into(), Arc::new(formats))
    }

    collection_contract_tests! {
        on_disk: TUNE.as_bytes(), |folder: &TempFolder| files_in(folder.path()),
    }

    #[test]
    fn shows_what_the_formats_recognise() {
        let folder = TempFolder::new();
        folder.write("no extension", "TUNE and more");
        folder.write("fake.sid", "not music");
        folder.write("empty.sid", "");
        folder.write("TUNE.by name", "?");
        let files = files_in(folder.path());
        let names: Vec<_> = files
            .list("")
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["no extension", "TUNE.by name"]);
    }

    #[test]
    fn huge_files_are_not_music() {
        let folder = TempFolder::new();
        for (name, length) in [("TUNE.a", LARGEST_FILE), ("TUNE.b", LARGEST_FILE + 1)] {
            let file = File::create(folder.path().join(name)).unwrap();
            file.set_len(length).unwrap();
        }
        let listed = files_in(folder.path()).list("").unwrap();
        assert_eq!(listed, [Entry::new("", "TUNE.a", Kind::Tune)]);
    }

    // A playlist has one line for each tune.
    #[cfg(unix)]
    #[test]
    fn names_with_line_breaks_are_left_out() {
        let folder = TempFolder::new();
        folder.write("a\nb", TUNE);
        folder.write("a\rb/tune", TUNE);
        let files = files_in(folder.path());
        assert_eq!(files.list("").unwrap(), []);
    }

    // Invariant: nothing above the top folder can be reached.
    #[test]
    fn paths_cannot_climb_out() {
        let folder = TempFolder::new();
        folder.write("secret.sid", TUNE);
        folder.write("top/tune.sid", TUNE);
        let files = files_in(folder.path().join("top"));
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
        let files = files_in(folder.path());
        assert!(files.prepare(true).is_ok());
        assert_eq!(files.search("tune"), None);
        assert_eq!(files.label(&Entry::top("tune")), "tune");
        assert_eq!(files.song_length(&TuneInfo::default()), None);
    }

    #[cfg(unix)]
    #[test]
    fn follows_links() {
        let folder = TempFolder::new();
        folder.write("elsewhere/tune.sid", TUNE);
        folder.write("top/here", "");
        let link = folder.path().join("top/music");
        std::os::unix::fs::symlink(folder.path().join("elsewhere"), link).unwrap();
        let files = files_in(folder.path().join("top"));
        assert_eq!(files.list("").unwrap()[0].path, "music");
        assert_eq!(
            files.fetch("music/tune.sid").unwrap().bytes,
            TUNE.as_bytes()
        );
    }
}
