// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! CrabSid - A player for music from old computers.

#![deny(missing_docs)]

mod archives;
mod cli;
mod config;
mod tui;

use clap::Parser;
use cli::Args;
use config::Config;
use crabsid_core::{AudioOutput, OpenError, Session};
use std::thread;
use std::time::Duration;

/// How long to wait at a time when nothing plays, without a TUI.
const POLL_INTERVAL: Duration = Duration::from_millis(200);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = Args::parse();
    let mut user_config = Config::load();
    let is_new = user_config.recall(&mut args.music);
    let (start, no_tui) = (args.start(), args.no_tui);
    // Probe the audio device first so engines render at the device rate.
    let audio = AudioOutput::probe()?;
    let mut settings = args.settings(audio.sample_rate);
    settings.unticked.clone_from(&user_config.unticked);
    #[cfg(feature = "c64")]
    if let Some(caches) = &settings.caches {
        archives::remove_outdated_cache(caches);
    }
    let mut session = Session::open(settings, start).map_err(plain)?;
    if is_new {
        // Not only at the end, which closing the terminal would skip.
        user_config.save();
    }

    // The callback runs on cpal's internal audio thread.
    let _stream = audio.start(session.audio_source())?;

    if no_tui {
        run_simple(&mut session)?;
    } else {
        let choices = tui::run_tui(tui::TuiConfig {
            session,
            color_scheme: user_config.color_scheme,
            visual: user_config.visual,
            columns: user_config.columns,
            mouse: user_config.mouse,
        })?;
        // Another CrabSID may have remembered other folders meanwhile.
        user_config = Config::load();
        user_config.color_scheme = choices.color_scheme;
        user_config.visual = choices.visual;
        user_config.columns = choices.columns;
        user_config.mouse = choices.mouse;
        user_config.remember_ticks(&choices.sources);
        user_config.save();
    }

    Ok(())
}

/// The bare reason, as `main` prints errors in their debug form.
fn plain(why: OpenError) -> Box<dyn std::error::Error> {
    match why {
        OpenError::Playlist(why) | OpenError::Load(why) => why.into(),
        OpenError::Tune(why) => why.to_string().into(),
    }
}

/// Waits for the tune to end, which many never do.
fn run_simple(session: &mut Session) -> Result<(), String> {
    if session.is_finished() {
        return Err("Nothing to play".into());
    }
    let tune = session.info();
    println!("Title:    {}", tune.title);
    println!("Author:   {}", tune.author);
    println!("Released: {}", tune.released);
    println!("Songs:    {}", tune.subsongs);
    println!("Playing song {} of {}", tune.subsong, tune.subsongs);
    println!("Press Ctrl+C to stop");

    loop {
        let again_in = session.update().again_in;
        let problem = session.take_notice();
        // Also after the end, for the sound card to play what it was given.
        thread::sleep(again_in.unwrap_or(POLL_INTERVAL));
        if let Some(why) = problem {
            return Err(why);
        }
        if session.is_finished() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crabsid_core::Playlist;
    use crabsid_core::testing::{CRASHES, ENDS, First, only, play_buffer, session};

    /// Plays one buffer of a tune.
    fn play_out(kind: u8) -> Result<(), String> {
        let mut session = only(kind);
        play_buffer(&session);
        run_simple(&mut session)
    }

    #[test]
    fn says_that_there_is_nothing_to_play() {
        let mut nothing = session(Playlist::default(), vec![], First::Idle);
        assert_eq!(run_simple(&mut nothing), Err("Nothing to play".into()));
    }

    #[test]
    fn stops_with_the_tune() {
        assert_eq!(play_out(ENDS), Ok(()));
    }

    #[test]
    fn says_why_playback_failed() {
        assert_eq!(play_out(CRASHES), Err("Playback error: crashed".into()));
    }
}
