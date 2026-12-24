// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Terminal user interface for the player.

mod app;
mod draw;
mod input;
pub mod theme;
mod widgets;

use app::App;
use crossterm::{
    ExecutableCommand,
    event::{self, Event, KeyEventKind},
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use draw::draw;
use input::handle_key;
use ratatui::DefaultTerminal;
use std::io::{self, stdout};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::browser::Browser;
use crate::player::Player;
use crate::playlist::Playlist;
use crate::task;

const TARGET_FPS: u64 = 30;

/// What plays when the TUI opens.
pub enum Start {
    /// Whatever the player has already.
    AsIs,
    /// The first playlist entry, at this subsong instead of its own.
    Playlist(Option<u16>),
}

/// Configuration for the TUI.
pub struct TuiConfig {
    pub player: Player,
    pub playlist: Playlist,
    pub playlist_path: PathBuf,
    pub focus_collections: bool,
    /// What to play first.
    pub start: Start,
    pub playlist_modified: bool,
    pub browser: Browser,
    pub playtime_secs: u64,
    pub color_scheme: usize,
}

/// Main entry point for the TUI. Returns the final color scheme index.
pub fn run_tui(config: TuiConfig) -> io::Result<usize> {
    stdout().execute(EnterAlternateScreen)?;
    enable_raw_mode()?;

    let terminal = ratatui::init();
    task::keep_crashes_quiet();
    let app = App::new(config);
    let result = run_app(terminal, app);

    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;

    result
}

fn run_app(mut terminal: DefaultTerminal, mut app: App) -> io::Result<usize> {
    let frame_duration = Duration::from_millis(1000 / TARGET_FPS);

    loop {
        let frame_start = Instant::now();

        app.update();
        terminal.draw(|frame| draw(frame, &mut app))?;

        let elapsed = frame_start.elapsed();
        let timeout = frame_duration.saturating_sub(elapsed);

        if event::poll(timeout)?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
            && let Some(action) = handle_key(&mut app, key.code)
        {
            action?;
            return Ok(app.color_scheme);
        }
    }
}
