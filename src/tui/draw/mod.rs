// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Everything on the screen.

mod areas;
mod list;
mod player;
mod popups;
mod search;
mod side;
mod visual;

use super::app::{App, Focus};
use super::theme::ColorScheme;
use areas::{Areas, cut_left};
#[cfg(test)]
pub use list::order_name;
use list::{draw_list, remarks};
use player::draw_player;
use popups::{draw_footer, draw_popup};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Modifier, Style},
    symbols::merge::MergeStrategy,
    text::Line,
    widgets::Block,
};
use search::draw_search;
use side::draw_side;
use std::time::Duration;
use visual::draw_visual;

pub fn draw(frame: &mut Frame, app: &App) {
    let scheme = app.scheme();
    let background = Style::default().bg(scheme.background);
    frame.render_widget(Block::default().style(background), frame.area());

    let voices = app.vu_meter.voice_count();
    let is_side = app.focus == Focus::Side;
    let areas = Areas::of(frame.area(), app.visual, voices, is_side);
    let sources = app.session.sources();
    draw_lines(frame, &areas, Style::default().fg(scheme.border_dim));
    draw_player(frame, &areas, app);
    draw_search(frame, areas.search, app, &sources);
    draw_visual(frame, &areas, app);
    draw_side(frame, areas.side, app, &sources);
    draw_list(frame, areas.list, app, &sources);
    draw_remarks(
        frame,
        &areas,
        &remarks(app, areas.list.width, &sources),
        scheme,
    );
    draw_footer(frame, areas.footer, app, &sources);
    draw_popup(frame, app);
}

/// Lines between the panels, joined where they meet.
fn draw_lines(frame: &mut Frame, areas: &Areas, style: Style) {
    let buffer = frame.buffer_mut();
    let mut join = |x: Option<u16>, y: Option<u16>, symbol: &str| {
        let position = x.zip(y).map(|(x, y)| Position { x, y });
        if let Some(cell) = position.and_then(|it| buffer.cell_mut(it)) {
            cell.merge_symbol(symbol, MergeStrategy::Exact)
                .set_style(style);
        }
    };
    for rule in areas.rules {
        for Position { x, y } in rule.positions() {
            join(Some(x), Some(y), "\u{2500}");
        }
    }
    for post in areas.posts.into_iter().filter(|post| !post.is_empty()) {
        for Position { x, y } in post.positions() {
            join(Some(x), Some(y), "\u{2502}");
        }
        join(Some(post.x), post.y.checked_sub(1), "\u{2577}");
        join(Some(post.x), Some(post.bottom()), "\u{2575}");
    }
    let [_, _, search] = areas.rules;
    if !search.is_empty() {
        join(search.x.checked_sub(1), Some(search.y), "\u{2576}");
    }
}

/// What there is to say about the list, in the line below it, which takes no room.
fn draw_remarks(frame: &mut Frame, areas: &Areas, remarks: &[String], scheme: &ColorScheme) {
    let [_, mut below, _] = areas.rules;
    if remarks.is_empty() || areas.list.is_empty() {
        return;
    }
    let before = areas.list.x - below.x;
    cut_left(&mut below, before);
    let quiet = Style::default().fg(scheme.text_secondary);
    let line = Line::styled(format!(" {} ", remarks.join(", ")), quiet);
    let width = u16::try_from(line.width()).unwrap_or(u16::MAX);
    let before = below.width.saturating_sub(width);
    cut_left(&mut below, before);
    frame.render_widget(line, below);
}

/// Draws `line`, or only its end if there is no room, as that tells the most.
fn draw_tail(frame: &mut Frame, area: Rect, line: Line) {
    if line.width() <= usize::from(area.width) {
        frame.render_widget(line, area);
        return;
    }
    frame.render_widget(line.right_aligned(), area);
    let Some(cell) = frame.buffer_mut().cell_mut(area.as_position()) else {
        return;
    };
    if !area.is_empty() {
        cell.set_symbol("\u{2026}");
    }
}

fn highlight(scheme: &ColorScheme) -> Style {
    Style::default()
        .bg(scheme.highlight_bg)
        .fg(scheme.highlight_fg)
        .add_modifier(Modifier::BOLD)
}

/// Minutes and seconds.
fn clock(time: Duration) -> String {
    const MINUTE: u64 = 60;
    let seconds = time.as_secs();
    format!("{}:{:02}", seconds / MINUTE, seconds % MINUTE)
}

#[cfg(test)]
mod tests;
