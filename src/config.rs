// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! User configuration persistence.

use crate::tui::Visual;
use crabsid_core::SourceState;
use serde::{Deserialize, Deserializer, Serialize};
use std::fs;
use std::path::PathBuf;

/// Default color scheme index (Gruvbox Dark Hard).
const fn default_color_scheme() -> usize {
    12
}

const fn default_columns() -> bool {
    true
}

const fn default_mouse() -> bool {
    true
}

/// User configuration stored in config file.
#[derive(Debug, Serialize, Deserialize)]
pub struct Config {
    /// Selected color scheme index
    #[serde(default = "default_color_scheme")]
    pub color_scheme: usize,
    /// What to see of the voices
    #[serde(default, deserialize_with = "visual")]
    pub visual: Visual,
    /// Whether to show the columns of names above the list
    #[serde(default = "default_columns", rename = "name_columns")]
    pub columns: bool,
    /// Whether clicks are for CrabSID, and not the terminal
    #[serde(default = "default_mouse")]
    pub mouse: bool,
    /// Folders to search for tunes, as last given on the command line
    #[serde(default)]
    pub music: Vec<PathBuf>,
    /// The names of sources to leave out, so that any new one is there
    #[serde(default)]
    pub unticked: Vec<String>,
}

/// Any other than ours is the default, rather than a reason to forget the whole file.
fn visual<'a, D: Deserializer<'a>>(from: D) -> Result<Visual, D::Error> {
    let value = toml::Value::deserialize(from)?;
    Ok(Visual::deserialize(value).unwrap_or_default())
}

impl Default for Config {
    fn default() -> Self {
        Self {
            color_scheme: default_color_scheme(),
            visual: Visual::default(),
            columns: default_columns(),
            mouse: default_mouse(),
            music: vec![],
            unticked: vec![],
        }
    }
}

impl Config {
    /// Loads config from file, returning defaults if not found or invalid.
    pub fn load() -> Self {
        config_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Fills in the folders of the last time, or remembers any new ones, which it says.
    pub fn recall(&mut self, music: &mut Vec<PathBuf>) -> bool {
        if music.is_empty() {
            music.clone_from(&self.music);
            return false;
        }
        self.music.clone_from(music);
        true
    }

    /// Remembers which `sources` are not ticked. Those that are not there this time, as
    /// other folders were named, stay as they were.
    pub fn remember_ticks(&mut self, sources: &[SourceState]) {
        let is_here = |name: &String| sources.iter().any(|it| it.name == *name);
        self.unticked.retain(|name| !is_here(name));
        let unticked = sources.iter().filter(|it| !it.is_ticked);
        self.unticked.extend(unticked.map(|it| it.name.clone()));
    }

    /// Saves config to file (best-effort, errors ignored).
    pub fn save(&self) {
        let Some(path) = config_path() else { return };
        let Some(parent) = path.parent() else { return };
        let _ = fs::create_dir_all(parent);
        if let Ok(content) = toml::to_string_pretty(self) {
            let _ = fs::write(&path, content);
        }
    }
}

/// Returns the config file path (~/.config/crabsid/config.toml).
fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("crabsid").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_files_still_load() {
        let config: Config = toml::from_str("color_scheme = 3").unwrap();
        assert_eq!((config.color_scheme, config.music), (3, vec![]));
        assert!(config.unticked.is_empty() && config.columns && config.mouse);
        assert_eq!(config.visual, Visual::Scopes);
    }

    // Invariant: what a newer version may have saved costs nothing else.
    #[test]
    fn unknown_visual_leaves_the_rest() {
        for unknown in ["\"lasers\"", "7", "[]"] {
            let text = format!("color_scheme = 3\nvisual = {unknown}\nmusic = [\"/a\"]");
            let config: Config = toml::from_str(&text).unwrap();
            assert_eq!((config.color_scheme, config.visual), (3, Visual::Scopes));
            assert_eq!(config.music, [PathBuf::from("/a")]);
        }
    }

    #[test]
    fn ticks_of_absent_sources_stay() {
        let source = |name: &str, is_ticked| SourceState {
            name: name.into(),
            is_ticked,
            is_loading: false,
            note: None,
        };
        let mut config = Config {
            unticked: vec!["Away".into(), "HVSC".into()],
            ..Config::default()
        };
        config.remember_ticks(&[source("HVSC", true), source("Modland", false)]);
        assert_eq!(config.unticked, ["Away", "Modland"]);
    }

    #[test]
    fn new_folders_replace_the_last_ones() {
        let mut config = Config::default();
        for (given, expected, is_new) in [
            (vec![], vec![], false),
            (vec!["/a".into(), "/b".into()], vec!["/a", "/b"], true),
            (vec![], vec!["/a", "/b"], false),
            (vec!["/c".into()], vec!["/c"], true),
        ] {
            let mut music: Vec<PathBuf> = given;
            assert_eq!(config.recall(&mut music), is_new);
            assert_eq!(
                music,
                expected.iter().map(PathBuf::from).collect::<Vec<_>>()
            );
            assert_eq!(config.music, music);
        }
    }

    #[test]
    fn folders_and_ticks_are_remembered() {
        let config = Config {
            color_scheme: 3,
            visual: Visual::Vu,
            columns: false,
            mouse: false,
            music: vec!["/a/My \"best\" Music".into(), r"C:\Music".into()],
            unticked: vec!["Modland".into()],
        };
        let text = toml::to_string_pretty(&config).unwrap();
        let again: Config = toml::from_str(&text).unwrap();
        assert_eq!(again.color_scheme, config.color_scheme);
        assert_eq!(
            (again.visual, again.columns, again.mouse),
            (config.visual, config.columns, config.mouse)
        );
        assert_eq!(again.music, config.music);
        assert_eq!(again.unticked, config.unticked);
    }
}
