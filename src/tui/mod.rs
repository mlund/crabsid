// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Terminal user interface for the player.

mod app;
mod draw;
mod input;
mod mouse;
mod screen;
pub mod theme;
mod widgets;

use app::App;
pub use app::Visual;
use crossterm::{
    ExecutableCommand,
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind},
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use draw::show;
use input::handle_key;
use mouse::handle_mouse;
use ratatui::DefaultTerminal;
use std::io::{self, stdout};
use std::panic;
use std::time::{Duration, Instant};

use crabsid_core::{Session, SourceState};

const TARGET_FPS: u64 = 30;

/// Configuration for the TUI.
pub struct TuiConfig {
    pub session: Session,
    pub color_scheme: usize,
    pub visual: Visual,
    /// Whether to show the columns of names.
    pub columns: bool,
    /// Whether clicks are for us, and not the terminal.
    pub mouse: bool,
}

/// What to remember for the next time.
pub struct Choices {
    pub color_scheme: usize,
    pub visual: Visual,
    pub columns: bool,
    pub mouse: bool,
    pub sources: Vec<SourceState>,
}

/// Main entry point for the TUI.
pub fn run_tui(config: TuiConfig) -> io::Result<Choices> {
    stdout().execute(EnterAlternateScreen)?;
    enable_raw_mode()?;

    let terminal = ratatui::init();
    release_mouse_in_crashes();
    crabsid_core::keep_crashes_quiet();
    let app = App::new(config);
    let result = run_app(terminal, app);

    // Whether we have it or not, as nobody can tell after a problem. Windows refuses if we
    // never had it, which must not keep the rest from being restored.
    let _ = stdout().execute(DisableMouseCapture);
    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;

    result
}

/// Or each move of the mouse would leave something in the shell.
fn release_mouse_in_crashes() {
    let report = panic::take_hook();
    panic::set_hook(Box::new(move |why| {
        let _ = stdout().execute(DisableMouseCapture);
        report(why);
    }));
}

fn run_app(mut terminal: DefaultTerminal, mut app: App) -> io::Result<Choices> {
    let frame_duration = Duration::from_millis(1000 / TARGET_FPS);
    let mut has_mouse = false;

    loop {
        let frame_end = Instant::now() + frame_duration;

        if app.mouse != has_mouse {
            has_mouse = app.mouse;
            capture_mouse(has_mouse)?;
        }
        app.update();
        terminal.draw(|frame| show(frame, &mut app))?;

        let next = || {
            let left = frame_end.saturating_duration_since(Instant::now());
            event::poll(left)?.then(event::read).transpose()
        };
        if let Some(action) = handle_events(&mut app, next)? {
            action?;
            return Ok(Choices {
                color_scheme: app.color_scheme,
                visual: app.visual,
                columns: app.columns,
                mouse: app.mouse,
                sources: app.session.sources(),
            });
        }
    }
}

fn capture_mouse(is_on: bool) -> io::Result<()> {
    match is_on {
        true => stdout().execute(EnableMouseCapture)?,
        false => stdout().execute(DisableMouseCapture)?,
    };
    Ok(())
}

/// Takes the `next` events until one needs another frame, or there are no more for now. A
/// mouse sends many, which would pile up at one for each frame. Returns Some to exit the
/// app.
fn handle_events(
    app: &mut App,
    mut next: impl FnMut() -> io::Result<Option<Event>>,
) -> io::Result<Option<io::Result<()>>> {
    while let Some(event) = next()? {
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                return Ok(handle_key(app, key.code));
            }
            Event::Mouse(event) if handle_mouse(app, event, Instant::now()) => break,
            Event::Resize(..) => break,
            _ => {}
        }
    }
    Ok(None)
}
