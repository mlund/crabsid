// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! CrabSid - A SID music player for Commodore 64 .sid files.

#![deny(missing_docs)]

mod audio;
mod browser;
mod collection;
mod config;
mod engine;
mod player;
mod playlist;
mod tui;

use audio::AudioOutput;
use browser::Browser;
use clap::Parser;
use config::Config;
use engine::{ChipModel, Module, SamplingMethod, Settings, SidSettings, TuneInfo};
use player::Player;
use playlist::Playlist;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "crabsid", version, about = "C64 SID music player in pure Rust")]
struct Args {
    /// SID file(s) to play or add to playlist
    #[arg(name = "FILE")]
    files: Vec<PathBuf>,

    /// Path to .m3u playlist file
    #[arg(short = 'l', long)]
    playlist: Option<PathBuf>,

    /// Song number to play (default: start song from file)
    #[arg(short, long)]
    song: Option<u16>,

    /// SID chip model: 6581 or 8580 (default: from file)
    #[arg(short, long)]
    chip: Option<u16>,

    /// Disable TUI and use simple text output
    #[arg(long)]
    no_tui: bool,

    /// HVSC mirror base URL
    #[arg(long, default_value = collection::DEFAULT_HVSC_URL)]
    hvsc_url: String,

    /// Maximum song playtime in seconds before advancing
    #[arg(long, default_value = "180")]
    playtime: u64,

    /// Audio resampling method: fast, interpolate, resample, resample-fast, two-pass
    #[arg(long, default_value = "two-pass", value_parser = parse_sampling_method)]
    sampling: SamplingMethod,

    /// Use EKV transistor model filter for more accurate 6581 emulation
    #[arg(long)]
    ekv: bool,
}

impl Args {
    fn engine_settings(&self, sample_rate: u32) -> Settings {
        let chip = self.chip.map(|n| match n {
            8580 => ChipModel::Mos8580,
            _ => ChipModel::Mos6581,
        });
        Settings {
            sample_rate,
            sid: SidSettings {
                chip,
                sampling: self.sampling,
                ekv_filter: self.ekv,
            },
        }
    }
}

/// Parse sampling method from CLI string.
fn parse_sampling_method(s: &str) -> Result<SamplingMethod, String> {
    match s.to_lowercase().as_str() {
        "fast" => Ok(SamplingMethod::Fast),
        "interpolate" => Ok(SamplingMethod::Interpolate),
        "resample" => Ok(SamplingMethod::Resample),
        "resample-fast" => Ok(SamplingMethod::ResampleFast),
        "two-pass" | "twopass" => Ok(SamplingMethod::ResampleTwoPass),
        _ => Err(format!(
            "unknown sampling method '{s}', expected: fast, interpolate, resample, resample-fast, two-pass"
        )),
    }
}

fn default_playlist_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("crabsid")
        .join("playlist.m3u")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();

    let playlist_path = args.playlist.clone().unwrap_or_else(default_playlist_path);
    let mut playlist = Playlist::load_or_create(&playlist_path)?;
    let mut playlist_modified = false;
    for file in &args.files {
        let absolute = file.canonicalize().unwrap_or_else(|_| file.clone());
        playlist_modified |= playlist.add(&absolute.to_string_lossy(), None);
    }

    let browser = Browser::new(collection::all(&args.hvsc_url));

    // The CLI wins over the playlist; with neither, the player stays idle and
    // the TUI starts in the browser so the user can pick a tune.
    let (first, stored_subsong) = if let Some(file) = args.files.first() {
        (Some(Module::read(file)?), None)
    } else if let Some(entry) = playlist.entries.first() {
        (Some(browser.fetch(&entry.source)?), entry.subsong)
    } else {
        (None, None)
    };

    // Probe the audio device first so engines render at the device rate.
    let audio = AudioOutput::probe()?;

    let settings = args.engine_settings(audio.sample_rate);
    let mut player = Player::new(Box::new(move |module, subsong| {
        engine::open(module, subsong, &settings)
    }));
    if let Some(module) = first {
        let started = match args.song {
            Some(_) => player.play(&module, args.song),
            None => player.play_from_playlist(&module, stored_subsong),
        };
        // A string, as `main` prints other errors in their debug form.
        started.map_err(|why| why.to_string())?;
    }

    // The callback runs on cpal's internal audio thread.
    let _stream = audio.start(player.audio_source())?;

    if args.no_tui {
        run_simple(player.info());
    } else {
        let mut user_config = Config::load();
        let focus_collections = args.files.is_empty() && playlist.is_empty();
        let tui_config = tui::TuiConfig {
            player,
            playlist,
            playlist_path,
            focus_collections,
            playlist_modified,
            browser,
            playtime_secs: args.playtime,
            color_scheme: user_config.color_scheme,
        };
        let final_color_scheme = tui::run_tui(tui_config)?;
        user_config.color_scheme = final_color_scheme;
        user_config.save();
    }

    Ok(())
}

fn run_simple(tune: &TuneInfo) -> ! {
    println!("Title:    {}", tune.title);
    println!("Author:   {}", tune.author);
    println!("Released: {}", tune.released);
    println!("Songs:    {}", tune.subsongs);
    println!("Playing song {} of {}", tune.subsong, tune.subsongs);
    println!("Press Ctrl+C to stop");

    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}
