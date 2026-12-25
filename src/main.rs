// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! CrabSid - A player for music from old computers.

#![deny(missing_docs)]

mod audio;
mod browser;
mod collection;
mod config;
mod engine;
mod platform;
mod player;
mod playlist;
mod sequencer;
mod session;
mod task;
mod tui;

use audio::AudioOutput;
use clap::Parser;
use config::Config;
use session::{OpenError, Session, Settings, Start};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

/// How long to wait at a time when nothing plays, without a TUI.
const POLL_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Parser)]
#[command(
    name = "crabsid",
    version,
    about = "Player for music from old computers, in pure Rust"
)]
struct Args {
    /// Music file(s) to play or add to playlist
    #[arg(name = "FILE")]
    files: Vec<PathBuf>,

    /// Path to .m3u playlist file
    #[arg(short = 'l', long)]
    playlist: Option<PathBuf>,

    /// Song number to play first (default: the one saved in the playlist, or else
    /// the tune's own). It is an error if the tune has no such song
    #[arg(short, long)]
    song: Option<u16>,

    /// Disable TUI and use simple text output
    #[arg(long)]
    no_tui: bool,

    /// Maximum song playtime in seconds before advancing
    #[arg(long, default_value = "180")]
    playtime: u64,

    #[command(flatten)]
    platforms: platform::Options,
}

impl Args {
    /// Files the user asked for, or nobody to tell, make a problem an error. The
    /// TUI starts a playlist itself, without waiting for downloads.
    const fn start(&self) -> Start {
        let song = self.song;
        match (self.no_tui, self.files.is_empty()) {
            (true, _) => Start::Only { song },
            (false, true) => Start::Playlist { song },
            (false, false) => Start::First { song },
        }
    }

    fn settings(self, sample_rate: u32) -> Settings {
        let mut settings = Settings::new(self.platforms, sample_rate);
        settings.files = self.files;
        settings.default_length = Duration::from_secs(self.playtime);
        if let Some(playlist) = self.playlist {
            settings.playlist = playlist;
        }
        settings
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let (start, no_tui) = (args.start(), args.no_tui);
    // Probe the audio device first so engines render at the device rate.
    let audio = AudioOutput::probe()?;
    let settings = args.settings(audio.sample_rate);
    let mut session = Session::open(settings, start).map_err(plain)?;

    // The callback runs on cpal's internal audio thread.
    let _stream = audio.start(session.audio_source())?;

    if no_tui {
        run_simple(&mut session)?;
    } else {
        let mut user_config = Config::load();
        user_config.color_scheme = tui::run_tui(tui::TuiConfig {
            session,
            color_scheme: user_config.color_scheme,
        })?;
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
    use engine::testing::{FakeEngine, module};
    use engine::{EngineError, Progress, SILENCE};
    use player::Player;
    use session::testing::session_of;

    /// Plays one buffer of a tune for which the engine gives `outcome`.
    fn play_out(outcome: fn() -> Result<Progress, EngineError>) -> Result<(), String> {
        let mut player = Player::new(Box::new(move |_, _| {
            Ok(Box::new(FakeEngine("tune", outcome)))
        }));
        player.play(&module(b""), None).unwrap();
        let mut session = session_of(player);
        session.audio_source()(&mut [SILENCE]);
        run_simple(&mut session)
    }

    #[test]
    fn says_that_there_is_nothing_to_play() {
        let player = Player::new(Box::new(|_, _| Err(EngineError::UnknownFormat)));
        let outcome = run_simple(&mut session_of(player));
        assert_eq!(outcome, Err("Nothing to play".into()));
    }

    #[test]
    fn stops_with_the_tune() {
        assert_eq!(play_out(|| Ok(Progress::Ended)), Ok(()));
    }

    #[test]
    fn says_why_playback_failed() {
        let outcome = play_out(|| Err(EngineError::Failed("crashed".into())));
        assert_eq!(outcome, Err("Playback error: crashed".into()));
    }
}
