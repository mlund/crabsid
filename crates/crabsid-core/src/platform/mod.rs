// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The computers whose music this build plays, and the only place that lists
//! them. Platforms are private, so that the rest cannot come to depend on one.

#[cfg(feature = "amiga")]
mod amiga;
#[cfg(feature = "c64")]
mod c64;

use crate::engine::Formats;

#[cfg(feature = "amiga")]
pub use amiga::judge as amiga_judge;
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
    /// Whether what the catalog finds in the user's own folders can play. It knows
    /// only SID tunes.
    pub plays_folders: bool,
}

impl Settings {
    /// Sets up every platform.
    pub(crate) fn install(self) -> Kit {
        let mut kit = Kit::default();
        #[cfg(feature = "c64")]
        self.c64.install(&mut kit);
        // After the C64, whose files always show what they are.
        #[cfg(feature = "amiga")]
        amiga::install(&mut kit);
        kit
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;
    use crate::engine::EngineError;
    use crate::engine::testing::{SAMPLE_RATE, module};

    // Invariant: a build works with any set of platforms, even none.
    #[test]
    fn unknown_files_are_refused_politely() {
        let kit = Settings::default().install();
        let result = kit.formats.open(&module(b"no music"), None, SAMPLE_RATE);
        assert!(matches!(result.err(), Some(EngineError::UnknownFormat)));
        assert!(!kit.formats.recognises("README.md", b"no music"));
    }
}
