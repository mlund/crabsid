// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The computers whose music this build plays, and the only place that lists
//! them. Platforms are private, so that the rest cannot come to depend on one.

#[cfg(feature = "amiga")]
mod amiga;
#[cfg(feature = "c64")]
mod c64;

use crate::collection::Archive;
use crate::engine::Formats;
use std::path::Path;

#[cfg(feature = "c64")]
pub use c64::{Chip, Sampling, Settings as C64Settings};

/// The user's preferences for every platform in this build.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// For SID tunes.
    #[cfg(feature = "c64")]
    pub c64: C64Settings,
}

/// What the platforms add to the base.
#[derive(Default)]
pub struct Kit {
    pub formats: Formats,
    /// Collections for the catalog, which searches them as one.
    pub archives: Vec<Archive>,
    /// Whether what the catalog finds in the user's own folders can play. It knows
    /// only SID tunes.
    pub plays_folders: bool,
    /// Playlist lines for a new playlist.
    pub starter_tunes: Vec<String>,
}

impl Settings {
    /// Sets up every platform. Downloads are kept below `caches`, if given.
    #[allow(unused_variables, reason = "not every platform downloads")]
    pub(crate) fn install(self, caches: Option<&Path>) -> Kit {
        let mut kit = Kit::default();
        #[cfg(feature = "c64")]
        self.c64.install(caches, &mut kit);
        // After the C64, whose files always show what they are.
        #[cfg(feature = "amiga")]
        amiga::install(&mut kit);
        kit
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;
    #[cfg(feature = "amiga")]
    use crate::collection::open;
    use crate::engine::EngineError;
    use crate::engine::testing::{SAMPLE_RATE, module};

    #[cfg(feature = "amiga")]
    #[test]
    fn amiga_builds_have_its_archives() {
        let kit = Settings::default().install(None);
        let collections = open(kit.archives, None).0;
        let names: Vec<_> = collections.iter().map(|it| it.name()).collect();
        assert!(names.ends_with(&["Modland", "UnExoticA"]), "{names:?}");
    }

    // Invariant: a build works with any set of platforms, even none.
    #[test]
    fn unknown_files_are_refused_politely() {
        let kit = Settings::default().install(None);
        let result = kit.formats.open(&module(b"no music"), None, SAMPLE_RATE);
        assert!(matches!(result.err(), Some(EngineError::UnknownFormat)));
        assert!(!kit.formats.recognises("README.md", b"no music"));
    }
}
