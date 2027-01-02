// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Terminal user interface for the player.

mod app;
mod draw;
mod input;
pub mod theme;
mod widgets;

use app::App;
pub use app::Visual;
use crossterm::{
    ExecutableCommand,
    event::{self, Event, KeyEventKind},
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use draw::draw;
use input::handle_key;
use ratatui::DefaultTerminal;
use std::io::{self, stdout};
use std::time::{Duration, Instant};

use crabsid_core::{Session, SourceState};

const TARGET_FPS: u64 = 30;

/// Configuration for the TUI.
pub struct TuiConfig {
    pub session: Session,
    pub color_scheme: usize,
    pub visual: Visual,
}

/// What to remember for the next time.
pub struct Choices {
    pub color_scheme: usize,
    pub visual: Visual,
    pub sources: Vec<SourceState>,
}

/// Main entry point for the TUI.
pub fn run_tui(config: TuiConfig) -> io::Result<Choices> {
    stdout().execute(EnterAlternateScreen)?;
    enable_raw_mode()?;

    let terminal = ratatui::init();
    crabsid_core::keep_crashes_quiet();
    let app = App::new(config);
    let result = run_app(terminal, app);

    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;

    result
}

fn run_app(mut terminal: DefaultTerminal, mut app: App) -> io::Result<Choices> {
    let frame_duration = Duration::from_millis(1000 / TARGET_FPS);

    loop {
        let frame_start = Instant::now();

        app.update();
        let mut page = 0;
        terminal.draw(|frame| page = draw(frame, &app))?;
        app.page = page;

        let elapsed = frame_start.elapsed();
        let timeout = frame_duration.saturating_sub(elapsed);

        if event::poll(timeout)?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
            && let Some(action) = handle_key(&mut app, key.code)
        {
            action?;
            return Ok(Choices {
                color_scheme: app.color_scheme,
                visual: app.visual,
                sources: app.session.sources(),
            });
        }
    }
}
