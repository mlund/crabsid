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
mod task;
mod tui;

use audio::AudioOutput;
use browser::Browser;
use clap::Parser;
use collection::{Collection, LocalFiles};
use config::Config;
use engine::{Formats, Module};
use player::{Event, Player};
use playlist::Playlist;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tui::Start;

/// How often to ask whether the tune has ended, without a TUI.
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

    /// Song number to play (default: start song from file)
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

fn default_playlist_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("crabsid")
        .join("playlist.m3u")
}

fn cache_folder() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("crabsid"))
}

/// The user's own files, wherever there is a home folder.
fn local_files(formats: &Arc<Formats>) -> Option<Box<dyn Collection>> {
    let files = LocalFiles::new(dirs::home_dir()?, Arc::clone(formats));
    Some(Box::new(files))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let kit = args.platforms.install(cache_folder().as_deref());

    let playlist_path = args.playlist.clone().unwrap_or_else(default_playlist_path);
    let mut playlist = Playlist::load_or_create(&playlist_path, &kit.starter_tunes)?;
    let mut playlist_modified = false;
    for file in &args.files {
        let absolute = file.canonicalize().unwrap_or_else(|_| file.clone());
        playlist_modified |= playlist.add(&absolute.to_string_lossy(), None);
    }

    let formats = Arc::new(kit.formats);
    let mut collections = kit.collections;
    collections.extend(local_files(&formats));
    // Probe the audio device first so engines render at the device rate.
    let audio = AudioOutput::probe()?;

    let sample_rate = audio.sample_rate;
    let mut player = Player::new(Box::new(move |module, subsong| {
        formats.open(module, subsong, sample_rate)
    }));
    // Files the user asked for, or nobody to tell, make a problem an error. The
    // TUI starts a playlist itself, without waiting for downloads.
    let start = if args.files.is_empty() && !args.no_tui {
        Start::Playlist(args.song)
    } else {
        start_first(&mut player, &args.files, args.song, &playlist, &collections)?;
        Start::AsIs
    };

    // The callback runs on cpal's internal audio thread.
    let _stream = audio.start(player.audio_source())?;

    if args.no_tui {
        run_simple(&mut player)?;
    } else {
        let mut user_config = Config::load();
        let focus_collections = args.files.is_empty() && playlist.is_empty();
        let tui_config = tui::TuiConfig {
            player,
            playlist,
            playlist_path,
            focus_collections,
            start,
            playlist_modified,
            browser: Browser::new(collections),
            playtime_secs: args.playtime,
            color_scheme: user_config.color_scheme,
        };
        let final_color_scheme = tui::run_tui(tui_config)?;
        user_config.color_scheme = final_color_scheme;
        user_config.save();
    }

    Ok(())
}

/// Starts the first file on the command line, or else the first in the playlist.
/// With neither, the player stays idle so that the user can pick a tune.
fn start_first(
    player: &mut Player,
    files: &[PathBuf],
    song: Option<u16>,
    playlist: &Playlist,
    collections: &[Box<dyn Collection>],
) -> Result<(), Box<dyn std::error::Error>> {
    let (module, stored_subsong) = if let Some(file) = files.first() {
        (Module::read(file)?, None)
    } else if let Some(entry) = playlist.entries.first() {
        (
            collection::fetch(collections, &entry.source)?,
            entry.subsong,
        )
    } else {
        return Ok(());
    };
    let started = match song {
        Some(_) => player.play(&module, song),
        None => player.play_from_playlist(&module, stored_subsong),
    };
    // A string, as `main` prints other errors in their debug form.
    started.map_err(|why| why.to_string().into())
}

/// Waits for the tune to end, which many never do.
fn run_simple(player: &mut Player) -> Result<(), String> {
    let tune = player.info();
    println!("Title:    {}", tune.title);
    println!("Author:   {}", tune.author);
    println!("Released: {}", tune.released);
    println!("Songs:    {}", tune.subsongs);
    println!("Playing song {} of {}", tune.subsong, tune.subsongs);
    println!("Press Ctrl+C to stop");

    loop {
        let event = player.poll().event;
        // Also after the end, for the sound card to play what it was given.
        thread::sleep(POLL_INTERVAL);
        match event {
            Some(Event::Ended) => return Ok(()),
            Some(Event::Failed(why)) => return Err(format!("Playback error: {why}")),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::testing::{FakeEngine, module};
    use engine::{EngineError, Progress, SILENCE};

    /// Plays one buffer of a tune for which the engine gives `outcome`.
    fn play_out(outcome: fn() -> Result<Progress, EngineError>) -> Result<(), String> {
        let mut player = Player::new(Box::new(move |_, _| {
            Ok(Box::new(FakeEngine("tune", outcome)))
        }));
        player.play(&module(b""), None).unwrap();
        player.audio_source()(&mut [SILENCE]);
        run_simple(&mut player)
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
