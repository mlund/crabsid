// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Music from old computers: finding it, playing it, and what plays next. All of
//! CrabSID but its looks, for any frontend.
//!
//! [`Session`] is all there is to it. A frontend sends it commands, such as
//! [`play_entry`](Session::play_entry), calls [`update`](Session::update) when it is
//! told to, and draws what it finds.
//!
//! ```no_run
//! use crabsid_core::{PlatformSettings, Session, Settings, Start};
//!
//! # fn draw(_: &Session, _: Option<&str>) {}
//! # const SAMPLE_RATE: u32 = 48_000;
//! let settings = Settings::new(PlatformSettings::default(), SAMPLE_RATE);
//! let mut session = Session::open(settings, Start::Playlist { song: None })?;
//!
//! // For your sound output to call, on whatever thread it likes.
//! let mut fill = session.audio_source();
//! std::thread::spawn(move || fill(&mut [[0.0; 2]; 512]));
//!
//! loop {
//!     let again_in = session.update().again_in;
//!     // Also when no update is due: the last one may have left a problem.
//!     let problem = session.take_notice();
//!     draw(&session, problem.as_deref());
//!     if problem.is_some() {
//!         // Once the user has read it. This is a command, so update again.
//!         session.dismiss_notice();
//!         continue;
//!     }
//!     match again_in {
//!         Some(again_in) => std::thread::sleep(again_in),
//!         // A real frontend waits for the user, who may resume the music.
//!         None => break,
//!     }
//! }
//! # Ok::<(), crabsid_core::OpenError>(())
//! ```
//!
//! It knows no archives on its own: give it those to browse as an [`Archive`] each, in
//! [`Settings::archives`].
//!
//! # Features
//!
//! - `c64` and `amiga`, both on by default: the music to play.
//! - `ftp`, on by default: archives and playlists with `ftp://` addresses.
//! - `cpal`: `AudioOutput`, for those without a sound output of their own.
//! - `testing`: sessions with fake tunes, for the tests of frontends.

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

mod arrangement;
#[cfg(feature = "cpal")]
mod audio;
mod browser;
mod collection;
mod engine;
mod facets;
mod list;
mod platform;
mod player;
mod playlist;
mod search;
mod sequencer;
mod session;
mod sources;
mod task;

pub use arrangement::{Column, Order, Row};
#[cfg(feature = "cpal")]
pub use audio::{AudioOutput, AudioStream};
pub use browser::View;
pub use collection::{Archive, KeptBy, Kind};
pub use engine::{EngineError, Frame, Trace, TuneInfo, Voice, VoiceGroup, Voices};
pub use facets::{Facet, FacetView, Name};
pub use platform::Settings as PlatformSettings;
#[cfg(feature = "amiga")]
pub use platform::amiga_judge;
#[cfg(feature = "c64")]
pub use platform::{C64Settings, Chip, Sampling};
pub use playlist::{Playlist, PlaylistEntry};
pub use session::{OpenError, Session, Settings, Start, Update};
pub use sources::SourceState;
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
