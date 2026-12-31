// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The command line, and what it means for a session.

use crate::archives;
use clap::Parser;
#[cfg(feature = "c64")]
use crabsid_core::{C64Settings, Chip, Sampling};
use crabsid_core::{PlatformSettings, Settings, Start};
#[cfg(feature = "c64")]
use std::io;
#[cfg(feature = "c64")]
use std::path::Component;
use std::path::PathBuf;
use std::time::Duration;

#[cfg(feature = "c64")]
const MODEL_8580: u16 = 8580;

/// The command line.
#[derive(Parser)]
#[command(
    name = "crabsid",
    version,
    about = "Player for music from old computers, in pure Rust"
)]
pub struct Args {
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
    pub no_tui: bool,

    /// Folder with SID tunes to search along with HVSC; repeat for more. Remembered
    /// for the next time, in place of any earlier ones
    #[cfg_attr(feature = "c64", arg(long, value_name = "FOLDER", value_parser = full_path))]
    // Without a player for them, there is no such option.
    #[cfg_attr(not(feature = "c64"), arg(skip))]
    pub music: Vec<PathBuf>,

    /// Maximum song playtime in seconds before advancing
    #[arg(long, default_value = "180")]
    playtime: u64,

    #[cfg(feature = "c64")]
    #[command(flatten)]
    c64: C64Args,
}

/// How to play SID tunes, and where to find them.
// clap would name a group after the struct.
#[cfg(feature = "c64")]
#[derive(clap::Args)]
#[group(skip)]
#[command(next_help_heading = "C64 options")]
struct C64Args {
    /// SID chip model: 6581 or 8580 (default: from file)
    #[arg(short, long)]
    chip: Option<u16>,

    /// HVSC mirror base URL
    #[arg(long, default_value = archives::HVSC)]
    hvsc_url: String,

    /// Audio resampling method: fast, interpolate, resample, resample-fast, two-pass
    #[arg(long, default_value = "two-pass")]
    sampling: Sampling,

    /// Use EKV transistor model filter for more accurate 6581 emulation
    #[arg(long)]
    ekv: bool,
}

/// The same place wherever the program starts next, even if nothing is there now, as
/// drives come and go.
#[cfg(feature = "c64")]
fn full_path(folder: &str) -> io::Result<PathBuf> {
    let path = std::path::absolute(folder)?;
    let climbs = path.components().any(|part| part == Component::ParentDir);
    if climbs {
        return path.canonicalize();
    }
    // Without a `/` at the end.
    Ok(path.components().collect())
}

impl Args {
    /// Files the user asked for, or nobody to tell, make a problem an error. The
    /// TUI starts a playlist itself, without waiting for downloads.
    pub const fn start(&self) -> Start {
        let song = self.song;
        match (self.no_tui, self.files.is_empty()) {
            (true, _) => Start::Only { song },
            (false, true) => Start::Playlist { song },
            (false, false) => Start::First { song },
        }
    }

    /// The settings, for an audio output with this sample rate.
    pub fn settings(self, sample_rate: u32) -> Settings {
        let archives = archives::all(
            #[cfg(feature = "c64")]
            &self.c64.hvsc_url,
        );
        let platforms = PlatformSettings {
            #[cfg(feature = "c64")]
            c64: self.c64.settings(),
        };
        let mut settings = Settings::new(platforms, sample_rate);
        settings.archives = archives;
        settings.starter_tunes = archives::starter_tunes();
        settings.files = self.files;
        settings.music = self.music;
        settings.default_length = Duration::from_secs(self.playtime);
        if let Some(playlist) = self.playlist {
            settings.playlist = playlist;
        }
        settings
    }
}

#[cfg(feature = "c64")]
impl C64Args {
    fn settings(self) -> C64Settings {
        C64Settings {
            chip: self.chip.map(|model| match model {
                MODEL_8580 => Chip::Mos8580,
                _ => Chip::Mos6581,
            }),
            sampling: self.sampling,
            ekv: self.ekv,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn parse(args: &[&str]) -> Result<Args, clap::Error> {
        Args::try_parse_from([&["crabsid"], args].concat())
    }

    macro_rules! start_tests {
        ($($name:ident: $args:expr => $start:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(parse(&$args).unwrap().start(), $start);
            }
        )*};
    }

    start_tests! {
        playlist_starts_by_itself: [] => Start::Playlist { song: None };
        song_goes_to_the_playlist: ["-s", "3"] => Start::Playlist { song: Some(3) };
        file_comes_first: ["a", "b", "--song", "3"] => Start::First { song: Some(3) };
        text_output_plays_one_file: ["--no-tui", "a"] => Start::Only { song: None };
        text_output_plays_one_entry: ["--no-tui", "-s", "3"] => Start::Only { song: Some(3) };
    }

    #[test]
    fn session_gets_what_was_asked_for() {
        let defaults = parse(&[]).unwrap().settings(RATE);
        assert_eq!(defaults.default_length, Duration::from_secs(180));
        assert!(defaults.playlist.ends_with("crabsid/playlist.m3u"));
        assert!(defaults.files.is_empty());
        assert_eq!(defaults.sample_rate, RATE);

        let args = ["-l", "my.m3u", "--playtime", "7", "a", "b"];
        let chosen = parse(&args).unwrap().settings(RATE);
        assert_eq!(chosen.default_length, Duration::from_secs(7));
        assert_eq!(chosen.playlist, PathBuf::from("my.m3u"));
        assert_eq!(chosen.files, [PathBuf::from("a"), PathBuf::from("b")]);
    }

    #[cfg(not(feature = "c64"))]
    #[test]
    fn folders_of_sids_are_no_option_without_a_player_for_them() {
        assert!(parse(&["--music", "src"]).is_err());
    }

    // Invariant: a folder is the same one wherever the program starts.
    #[cfg(feature = "c64")]
    #[test]
    fn folders_get_their_full_paths() {
        let here = std::env::current_dir().unwrap();
        let args = [
            "--music",
            "src/",
            "--music",
            "./none",
            "--music",
            "src/../src",
        ];
        let settings = parse(&args).unwrap().settings(RATE);
        let climbing = here.canonicalize().unwrap().join("src");
        assert_eq!(settings.music[..2], [here.join("src"), here.join("none")]);
        // Windows has no need to look at the disk for this.
        let last = settings.music[2].canonicalize().unwrap();
        assert_eq!(last, climbing);
        assert!(!settings.music[2].iter().any(|part| part == ".."));
        assert!(parse(&["--music", ""]).is_err());
    }

    // Invariant: every option means what it did before there were platforms.
    #[cfg(feature = "c64")]
    macro_rules! c64_option_tests {
        ($($name:ident: $args:expr => $changes:expr;)*) => {$(
            #[test]
            fn $name() {
                let mut expected = C64Settings::default();
                let change: fn(&mut C64Settings) = $changes;
                change(&mut expected);
                let settings = parse(&$args).unwrap().settings(RATE);
                assert_eq!(settings.platforms.c64, expected);
            }
        )*};
    }

    #[cfg(feature = "c64")]
    c64_option_tests! {
        defaults: [] => |_| {};
        chip_8580: ["--chip", "8580"] => |it| it.chip = Some(Chip::Mos8580);
        chip_6581: ["-c", "6581"] => |it| it.chip = Some(Chip::Mos6581);
        any_other_chip: ["-c", "1"] => |it| it.chip = Some(Chip::Mos6581);
        ekv: ["--ekv"] => |it| it.ekv = true;
        fast: ["--sampling", "fast"] => |it| it.sampling = Sampling::Fast;
        interpolate: ["--sampling", "Interpolate"] => |it| it.sampling = Sampling::Interpolate;
        resample: ["--sampling", "resample"] => |it| it.sampling = Sampling::Resample;
        resample_fast: ["--sampling", "resample-fast"] => |it| it.sampling = Sampling::ResampleFast;
        two_pass: ["--sampling", "two-pass"] => |it| it.sampling = Sampling::TwoPass;
        two_pass_in_one_word: ["--sampling", "twopass"] => |it| it.sampling = Sampling::TwoPass;
    }

    #[cfg(feature = "c64")]
    #[test]
    fn unknown_sampling_is_refused() {
        let why = parse(&["--sampling", "best"]).err().expect("is refused");
        let expected = "unknown sampling method 'best', expected: fast, interpolate, \
                        resample, resample-fast, two-pass";
        assert!(why.to_string().contains(expected), "{why}");
    }
}
