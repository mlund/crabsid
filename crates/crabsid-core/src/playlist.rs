// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

use crate::collection;
use std::fs;
use std::io;
use std::path::Path;

/// A single entry in a playlist, naming where a tune is.
#[derive(Debug, Clone)]
pub struct PlaylistEntry {
    /// Original source (file path or URL)
    pub source: String,
    /// Display name (filename without path)
    pub display_name: String,
    /// Optional subsong override (1-indexed)
    pub subsong: Option<u16>,
}

impl PlaylistEntry {
    /// Creates a new entry, extracting display name and optional subsong.
    fn new(source: &str) -> Option<Self> {
        let trimmed = source.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }

        let (path_part, subsong) = parse_subsong(trimmed);
        let display_name = extract_filename(path_part);

        Some(Self {
            source: path_part.to_string(),
            display_name,
            subsong,
        })
    }
}

/// Parses optional @N subsong suffix from a path.
fn parse_subsong(s: &str) -> (&str, Option<u16>) {
    if let Some(at_pos) = s.rfind('@') {
        let suffix = &s[at_pos + 1..];
        if let Ok(num) = suffix.parse::<u16>() {
            return (&s[..at_pos], Some(num));
        }
    }
    (s, None)
}

/// Extracts filename from path or URL. Handles both unix and windows separators.
pub fn extract_filename(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// A playlist loaded from an m3u file.
#[derive(Debug, Clone, Default)]
pub struct Playlist {
    /// In the order they play.
    pub entries: Vec<PlaylistEntry>,
}

impl Playlist {
    /// Loads a playlist from an m3u file, or makes one of `starter_tunes`, written
    /// as in such a file, if there is none.
    pub fn load_or_create<P: AsRef<Path>>(path: P, starter_tunes: &[String]) -> io::Result<Self> {
        match Self::load(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self {
                entries: starter_tunes
                    .iter()
                    .filter_map(|tune| PlaylistEntry::new(tune))
                    .collect(),
            }),
            loaded => loaded,
        }
    }

    /// Loads a playlist from an m3u file.
    pub fn load<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        let content = fs::read_to_string(&path)?;
        let base_dir = path.as_ref().parent();

        let entries: Vec<PlaylistEntry> = content
            .lines()
            .filter_map(|line| {
                let mut entry = PlaylistEntry::new(line)?;
                // Resolve relative paths against playlist directory
                if !collection::is_url(&entry.source)
                    && !Path::new(&entry.source).is_absolute()
                    && let Some(base) = base_dir
                {
                    entry.source = base.join(&entry.source).to_string_lossy().to_string();
                }
                Some(entry)
            })
            .collect();

        Ok(Self { entries })
    }

    /// Saves the playlist to an m3u file.
    pub fn save<P: AsRef<Path>>(&self, path: P) -> io::Result<()> {
        let content: String = self
            .entries
            .iter()
            .map(|e| {
                if let Some(sub) = e.subsong {
                    format!("{}@{}\n", e.source, sub)
                } else {
                    format!("{}\n", e.source)
                }
            })
            .collect();
        fs::write(path, content)
    }

    /// Returns true if playlist contains an entry with the given source and subsong.
    pub fn contains(&self, source: &str, subsong: Option<u16>) -> bool {
        self.entries
            .iter()
            .any(|e| e.source == source && e.subsong == subsong)
    }

    /// Adds an entry to the playlist if not already present. Returns true if added.
    pub fn add(&mut self, source: &str, subsong: Option<u16>) -> bool {
        if source.is_empty() || self.contains(source, subsong) {
            return false;
        }
        // Not parsed as a playlist line: a file name may itself end in "@3".
        self.entries.push(PlaylistEntry {
            source: source.to_string(),
            display_name: extract_filename(source),
            subsong,
        });
        true
    }

    /// Removes an entry at the given index.
    pub fn remove(&mut self, index: usize) {
        if index < self.entries.len() {
            self.entries.remove(index);
        }
    }

    /// Returns true if the playlist has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::TempFolder;

    macro_rules! subsong_tests {
        ($($name:ident: $input:expr => ($path:expr, $subsong:expr),)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(parse_subsong($input), ($path, $subsong));
                }
            )*
        };
    }

    subsong_tests! {
        no_subsong: "file.sid" => ("file.sid", None),
        with_subsong: "file.sid@3" => ("file.sid", Some(3)),
        url_with_subsong: "https://example.com/tune.sid@2" => ("https://example.com/tune.sid", Some(2)),
        invalid_subsong: "file.sid@abc" => ("file.sid@abc", None),
    }

    #[test]
    fn only_relative_paths_are_resolved() {
        let folder = TempFolder::new();
        let absolute = folder.path().join("abs.sid").display().to_string();
        let urls = ["https://example.com/a.sid", "file:///music/b.sid"];
        let lines = [urls[0], urls[1], &absolute, "sub/c.sid@2"].join("\n");
        folder.write("list.m3u", lines);
        let playlist = Playlist::load(folder.path().join("list.m3u")).unwrap();
        let sources: Vec<_> = playlist.entries.iter().map(|e| e.source.as_str()).collect();
        let resolved = folder.path().join("sub/c.sid").display().to_string();
        assert_eq!(sources, [urls[0], urls[1], &absolute, &resolved]);
        assert_eq!(playlist.entries[3].subsong, Some(2));
    }

    #[test]
    fn starter_tunes_only_fill_a_new_playlist() {
        let folder = TempFolder::new();
        let path = folder.path().join("list.m3u");
        let starters = ["https://example.com/a@2".to_string()];
        let new = Playlist::load_or_create(&path, &starters).unwrap();
        let entry = &new.entries[0];
        assert_eq!(
            (new.len(), entry.source.as_str(), entry.subsong),
            (1, "https://example.com/a", Some(2))
        );
        // An emptied playlist stays empty.
        folder.write("list.m3u", "");
        let old = Playlist::load_or_create(&path, &starters).unwrap();
        assert!(old.is_empty());
    }

    // Otherwise saving would replace it with the starter tunes.
    #[test]
    fn unreadable_playlist_is_not_a_new_one() {
        let folder = TempFolder::new();
        folder.write("list.m3u", b"\xFF not UTF-8");
        let path = folder.path().join("list.m3u");
        assert!(Playlist::load_or_create(&path, &[]).is_err());
    }

    #[test]
    fn file_name_ending_like_a_subsong_survives() {
        let folder = TempFolder::new();
        let path = folder.path().join("list.m3u");
        let song = folder.path().join("song@3");
        let song = song.to_str().unwrap();
        let mut playlist = Playlist::default();
        assert!(playlist.add(song, Some(1)));
        assert!(!playlist.add(song, Some(1)));
        playlist.save(&path).unwrap();
        for playlist in [playlist, Playlist::load(&path).unwrap()] {
            let entry = &playlist.entries[0];
            assert_eq!((entry.source.as_str(), entry.subsong), (song, Some(1)));
        }
    }

    macro_rules! filename_tests {
        ($($name:ident: $input:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(extract_filename($input), $expected);
                }
            )*
        };
    }

    filename_tests! {
        simple_file: "tune.sid" => "tune.sid",
        unix_path: "/path/to/tune.sid" => "tune.sid",
        windows_path: "C:\\Music\\tune.sid" => "tune.sid",
        url_path: "https://example.com/music/tune.sid" => "tune.sid",
    }
}
