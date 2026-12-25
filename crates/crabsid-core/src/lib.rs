// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Music from old computers: finding it, playing it, and what plays next. All of
//! CrabSID but its looks, for any frontend.
//!
//! Start with [`Session::open`].

#![deny(missing_docs)]
#![cfg_attr(
    not(any(feature = "c64", feature = "amiga")),
    allow(
        dead_code,
        unused_imports,
        unused_macros,
        unused_mut,
        reason = "without a platform there is nothing to play"
    )
)]

#[cfg(feature = "cpal")]
mod audio;
mod browser;
mod collection;
mod engine;
mod platform;
mod player;
mod playlist;
mod sequencer;
mod session;
mod task;

#[cfg(feature = "cpal")]
pub use audio::{AudioOutput, AudioStream};
pub use browser::View;
pub use collection::Kind;
pub use engine::{EngineError, Frame, Trace, TuneInfo, Voice, Voices};
pub use platform::Settings as PlatformSettings;
#[cfg(feature = "c64")]
pub use platform::{C64Settings, Chip, Sampling};
pub use playlist::{Playlist, PlaylistEntry};
pub use session::{OpenError, Session, Settings, Start, Update};
pub use task::keep_crashes_quiet;

/// Sessions without files, networks or sound cards, for the tests of frontends.
/// May change at any time.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    pub use crate::collection::Collection;
    pub use crate::collection::testing::{Gate, Shelf, TempFolder, wait_until};
    /// What plays first.
    pub use crate::sequencer::Start as First;
    pub use crate::session::testing::*;
}
