// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Mouse input handling.

use super::app::{App, Popup};
use super::screen::Target;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;
use std::time::{Duration, Instant};

/// Rows for each step of the wheel.
const WHEEL: isize = 3;
/// A terminal does not tell what the system has for this.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// The last click, as another one may follow.
#[derive(Debug, Clone)]
pub struct Click {
    target: Target,
    name: Option<String>,
    at: Instant,
}

/// Whether what is on screen has to be drawn again before anything else is clicked.
pub fn handle_mouse(app: &mut App, event: MouseEvent, now: Instant) -> bool {
    // Some may still be on their way when the terminal gets its mouse back.
    if !app.mouse {
        return false;
    }
    let position = Position::new(event.column, event.row);
    let target = app.screen.at(position);
    let Some(target) = target.filter(|_| matches!(app.popup, Popup::None)) else {
        return false;
    };
    match event.kind {
        MouseEventKind::ScrollDown => app.scroll(target.panel(), WHEEL),
        MouseEventKind::ScrollUp => app.scroll(target.panel(), -WHEEL),
        MouseEventKind::Down(MouseButton::Left) => {
            click(app, target, now);
            return true;
        }
        _ => {}
    }
    false
}

fn click(app: &mut App, target: Target, now: Instant) {
    let name = match target {
        Target::Row(panel, row) => app.name_in(panel, row),
        _ => None,
    };
    let last = app.clicked.take();
    let last = last.filter(|it| it.target == target && it.name == name);
    let is_double = last.is_some_and(|it| now.duration_since(it.at) < DOUBLE_CLICK);
    match target {
        // Something else may have got there since.
        Target::Row(panel, row) if is_double && app.is_on(panel, row) => {
            app.load_selected();
            return;
        }
        Target::Row(panel, row) => app.select_in(panel, row),
        Target::Tick(source) => app.toggle_in(source),
        Target::Sort(column) => app.sort_by(column),
        Target::All(facet) => app.show_all(facet),
        Target::Panel(panel) => app.go_to(panel),
    }
    app.clicked = Some(Click {
        target,
        name,
        at: now,
    });
}
