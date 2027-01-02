// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! A whole player for C64 tunes in one file: finds one in HVSC, and plays from there.
//!
//! Give the way there, one name or beginning of a name at a time:
//!
//! ```sh
//! cargo run -p crabsid-core --example play --features cpal -- DEMOS A-F
//! ```
//!
//! Without a tune at the end, it lists what there is.

use crabsid_core::{
    Archive, AudioOutput, KeptBy, Kind, PlatformSettings, Row, Session, Settings, Start,
};
use retro_catalog::Source;
use std::error::Error;
use std::thread;
use std::time::Duration;

const HVSC: &str = "https://hvsc.brona.dk/HVSC/C64Music";

/// Loads and plays whatever is due, and says when to look again. Tells of
/// problems, and carries on.
fn wait(session: &mut Session) -> Option<Duration> {
    let again_in = session.update().again_in;
    if let Some(problem) = session.take_notice() {
        eprintln!("{problem}");
        session.dismiss_notice();
        if session.is_paused() {
            session.toggle_pause();
        }
        return Some(Duration::ZERO);
    }
    again_in
}

/// Waits until the list of tunes is there.
fn load(session: &mut Session) {
    while session.sources().iter().any(|source| source.is_loading) {
        let Some(again_in) = wait(session) else {
            return;
        };
        thread::sleep(again_in);
    }
}

/// Opens the row that begins with `name`, and waits until it is there.
fn open(session: &mut Session, name: &str) -> Result<(), Box<dyn Error>> {
    let rows = session.rows(0..usize::MAX);
    let row = rows.iter().position(|row| row.title.starts_with(name));
    session.select(row.ok_or_else(|| format!("there is no {name} here"))?);
    session.open_selected();
    while session.loading().is_some() {
        thread::sleep(wait(session).unwrap_or_default());
    }
    Ok(())
}

fn list(session: &Session) {
    println!("{}:", session.view().title);
    for Row { title, kind, .. } in session.rows(0..usize::MAX) {
        println!("  {title}{}", if kind == Kind::Folder { "/" } else { "" });
    }
}

/// Plays until nothing follows, and tells of each new tune.
fn play(session: &mut Session) {
    let mut playing = None;
    while let Some(again_in) = wait(session) {
        let tune = session.info();
        let now = Some((session.source().map(str::to_owned), tune.subsong));
        if now != playing {
            let (song, songs) = (tune.subsong, tune.subsongs);
            println!("{} by {} ({song}/{songs})", tune.title, tune.author);
            println!("  {}", session.origin().unwrap_or_default());
            playing = now;
        }
        thread::sleep(again_in);
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let audio = AudioOutput::probe()?;
    let mut settings = Settings::new(PlatformSettings::default(), audio.sample_rate);
    let hvsc = Archive::new("HVSC", HVSC, Source::hvsc);
    // Where CrabSID has it, too, so that nobody downloads it twice.
    settings.archives = vec![hvsc.kept_in("hvsc", KeptBy::RootAndAddress)];
    // Leaves the user's playlist alone: this one does not exist, nor is it saved.
    settings.playlist = "example.m3u".into();
    let mut session = Session::open(settings, Start::Idle)?;
    let _sound = audio.start(session.audio_source())?;

    load(&mut session);
    for name in std::env::args().skip(1) {
        open(&mut session, &name)?;
    }
    if session.source().is_some() {
        play(&mut session);
    } else {
        list(&session);
    }
    Ok(())
}
