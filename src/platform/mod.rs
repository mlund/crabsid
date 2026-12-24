// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The computers whose music this build plays, and the only place that lists
//! them. Platforms are private, so that the rest cannot come to depend on one.

#[cfg(feature = "amiga")]
mod amiga;
#[cfg(feature = "c64")]
mod c64;

use crate::collection::Collection;
use crate::engine::Formats;
use std::path::Path;

/// Every platform's command-line options.
// clap would name a group after the struct, and platforms use the same name.
#[derive(Debug, clap::Args)]
#[group(skip)]
pub struct Options {
    #[cfg(feature = "c64")]
    #[command(flatten)]
    c64: c64::Options,
}

/// What the platforms add to the base.
#[derive(Default)]
pub struct Kit {
    pub formats: Formats,
    pub collections: Vec<Box<dyn Collection>>,
    /// Playlist lines for a new playlist.
    pub starter_tunes: Vec<String>,
}

impl Options {
    /// Sets up every platform. Downloads are kept below `caches`, if given.
    #[allow(unused_variables, reason = "not every platform downloads")]
    pub fn install(self, caches: Option<&Path>) -> Kit {
        let mut kit = Kit::default();
        #[cfg(feature = "c64")]
        self.c64.install(caches, &mut kit);
        // After the C64, whose files always show what they are.
        #[cfg(feature = "amiga")]
        amiga::install(caches, &mut kit);
        kit
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct CommandLine {
        #[command(flatten)]
        options: Options,
    }

    /// The options as the user would give them.
    pub fn parse(args: &[&str]) -> Result<Options, clap::Error> {
        let args = [&["crabsid"], args].concat();
        Ok(CommandLine::try_parse_from(args)?.options)
    }
}

#[cfg(test)]
mod tests {
    use super::testing::parse;
    use crate::engine::EngineError;
    use crate::engine::testing::{SAMPLE_RATE, module};

    #[cfg(feature = "amiga")]
    #[test]
    fn amiga_builds_have_unexotica() {
        let kit = parse(&[]).expect("parses").install(None);
        let mut names = kit.collections.iter().map(|collection| collection.name());
        assert!(names.any(|name| name == "UnExoticA"));
    }

    // Invariant: a build works with any set of platforms, even none.
    #[test]
    fn unknown_files_are_refused_politely() {
        let kit = parse(&[]).expect("parses").install(None);
        let result = kit.formats.open(&module(b"no music"), None, SAMPLE_RATE);
        assert!(matches!(result.err(), Some(EngineError::UnknownFormat)));
        assert!(!kit.formats.recognises("README.md", b"no music"));
    }
}
