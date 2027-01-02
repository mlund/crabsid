// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Everything on the screen.

mod areas;
mod list;
mod names;
mod player;
mod popups;
mod search;
mod side;
mod visual;

use super::app::{App, Focus};
use super::screen::Screen;
use super::theme::ColorScheme;
use areas::Areas;
#[cfg(test)]
pub use list::order_name;
use list::{Content, draw_list, draw_remarks};
use names::{draw_filters, draw_names};
use player::draw_player;
use popups::{draw_footer, draw_popup};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Modifier, Style},
    symbols::merge::MergeStrategy,
    text::{Line, Span},
    widgets::Block,
};
use search::draw_search;
use side::draw_side;
use std::time::Duration;
use visual::draw_visual;

/// Shows `app`, as far as it fits, and lets it know what is where.
pub fn show(frame: &mut Frame, app: &mut App) {
    // What does not fit leaves nothing out, so the list has to know before it is drawn.
    app.make_room(room_for_names(&areas_of(frame.area(), app)));
    app.screen = draw(frame, app);
}

fn areas_of(window: Rect, app: &App) -> Areas {
    let voices = app.vu_meter.voice_count();
    let is_side = app.focus == Focus::Side;
    Areas::of(window, app.visual, voices, is_side, app.columns)
}

/// Even where they are not shown, or the playlist would undo what is picked.
fn room_for_names(areas: &Areas) -> usize {
    usize::from(areas.names.height).saturating_sub(1)
}

/// Tells what is where.
fn draw(frame: &mut Frame, app: &App) -> Screen {
    let scheme = app.scheme();
    let background = Style::default().bg(scheme.background);
    frame.render_widget(Block::default().style(background), frame.area());

    let areas = areas_of(frame.area(), app);
    let names = room_for_names(&areas);
    let areas = match app.shows_names() {
        true => areas,
        false => areas.without_names(),
    };
    let sources = app.session.sources();
    draw_lines(frame, &areas, Style::default().fg(scheme.border_dim));
    draw_focus(frame, &areas, app);
    draw_player(frame, &areas, app);
    draw_search(frame, areas.search, app, &sources);
    draw_visual(frame, &areas, app);
    let mut screen = Screen::default();
    screen.names = names;
    draw_side(frame, areas.side, app, &sources, &mut screen);
    let content = Content::of(app, &sources);
    draw_names(frame, &areas, app, &mut screen);
    draw_filters(frame, &areas, app);
    draw_list(frame, areas.list, app, &content, &mut screen);
    draw_remarks(frame, &areas, &content, scheme);
    draw_footer(frame, areas.footer, app, &sources);
    draw_popup(frame, app);
    screen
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
    for rule in areas.rules() {
        for Position { x, y } in rule.positions() {
            join(Some(x), Some(y), "\u{2500}");
        }
    }
    for post in areas.posts().into_iter().filter(|post| !post.is_empty()) {
        for Position { x, y } in post.positions() {
            join(Some(x), Some(y), "\u{2502}");
        }
        join(Some(post.x), post.y.checked_sub(1), "\u{2577}");
        join(Some(post.x), Some(post.bottom()), "\u{2575}");
    }
    let rules = [areas.below_search, areas.below_names].into_iter();
    for rule in rules.filter(|it| !it.is_empty()) {
        join(rule.x.checked_sub(1), Some(rule.y), "\u{2576}");
    }
}

/// Thickens the lines around the panel in use. There are none at the sides of the window.
fn draw_focus(frame: &mut Frame, areas: &Areas, app: &App) {
    let panel = match app.focus {
        Focus::Side => areas.side,
        Focus::Names(facet) => areas.names()[facet as usize],
        Focus::List => areas.list,
    };
    if panel.is_empty() {
        return;
    }
    let (left, right) = (panel.x.checked_sub(1), Some(panel.right()));
    let (top, bottom) = (panel.y.checked_sub(1), Some(panel.bottom()));
    let style = Style::default().fg(app.scheme().border_focus);
    let lines = [&areas.rules()[..], &areas.posts()[..]].concat();
    let buffer = frame.buffer_mut();
    let mut join = |x: Option<u16>, y: Option<u16>, symbol: &str| {
        let position = x.zip(y).map(|(x, y)| Position { x, y });
        let position = position.filter(|it| lines.iter().any(|line| line.contains(*it)));
        let cell = position.and_then(|it| buffer.cell_mut(it));
        let is_line = cell.is_some();
        if let Some(cell) = cell {
            cell.merge_symbol(symbol, MergeStrategy::Exact)
                .set_style(style);
        }
        is_line
    };
    for x in panel.left()..panel.right() {
        join(Some(x), top, "\u{2501}");
        join(Some(x), bottom, "\u{2501}");
    }
    for (x, corners) in [
        (left, ["\u{250f}", "\u{2517}"]),
        (right, ["\u{2513}", "\u{251b}"]),
    ] {
        let posts = panel.top()..panel.bottom();
        if posts.fold(false, |_, y| join(x, Some(y), "\u{2503}")) {
            join(x, top, corners[0]);
            join(x, bottom, corners[1]);
        }
    }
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
        cell.set_char(ELLIPSIS);
    }
}

const ELLIPSIS: char = '\u{2026}';

/// `name` in no more than so many `cells`. Names of folders may differ only in the number
/// at the end, so that stays.
fn shortened(name: &str, cells: usize) -> String {
    const END: usize = 4;
    if Span::raw(name).width() <= cells {
        return name.into();
    }
    let start = fitting(name.chars(), cells.saturating_sub(END + 1));
    let end = fitting(name.chars().rev(), END);
    let end = end.into_iter().rev();
    start.into_iter().chain([ELLIPSIS]).chain(end).collect()
}

/// The first of `text` that take no more than so many `cells`.
fn fitting(text: impl Iterator<Item = char>, cells: usize) -> Vec<char> {
    let mut left = cells;
    let fits = |ch: &char| {
        let width = Span::raw(ch.to_string()).width();
        let rest = left.checked_sub(width);
        left = rest.unwrap_or(0);
        rest.is_some()
    };
    text.take_while(fits).collect()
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
mod mouse_tests;
#[cfg(test)]
mod tests;
