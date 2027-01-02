// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What plays, and the logo.

use crate::tui::app::App;
use crate::tui::theme::c64;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};

pub fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let scheme = app.scheme();

    let block = Block::default()
        .title(" Player ")
        .title_style(Style::default().fg(scheme.title).bold())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(scheme.border_dim));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [info_area, logo_area] =
        Layout::horizontal([Constraint::Min(40), Constraint::Length(32)]).areas(inner);

    frame.render_widget(Paragraph::new(tune_info_lines(app)), info_area);
    frame.render_widget(Paragraph::new(logo_lines()), logo_area);
}

fn tune_info_lines(app: &App) -> Vec<Line<'static>> {
    let scheme = app.scheme();
    let tune = app.session.info();
    let label = Style::default().fg(scheme.text_secondary);

    let remaining = app.session.time_left();
    let mins = remaining.as_secs() / 60;
    let secs = remaining.as_secs() % 60;
    let time_str = format!(" [{mins}:{secs:02}]");

    let status = if app.session.is_paused() {
        Span::styled("  [PAUSED]", Style::default().fg(scheme.title).bold())
    } else {
        Span::styled(
            format!("  [PLAYING]{time_str}"),
            Style::default().fg(scheme.accent),
        )
    };

    let kind = [tune.format.as_str(), tune.hardware.as_str()];
    let kind: Vec<_> = kind.into_iter().filter(|it| !it.is_empty()).collect();
    let origin = app.session.origin().unwrap_or_default();

    vec![
        Line::from(vec![
            Span::styled("Title:    ", label),
            Span::styled(
                tune.title.clone(),
                Style::default().fg(scheme.text_primary).bold(),
            ),
        ]),
        Line::from(vec![
            Span::styled("Author:   ", label),
            Span::styled(tune.author.clone(), Style::default().fg(scheme.accent)),
        ]),
        Line::from(vec![
            Span::styled("Released: ", label),
            Span::styled(tune.released.clone(), label),
            Span::styled("  ", label),
            Span::styled(origin, label),
        ]),
        Line::from(vec![
            Span::styled("Song:     ", label),
            Span::styled(
                format!("{} / {}", tune.subsong, tune.subsongs),
                Style::default().fg(scheme.accent),
            ),
            status,
            Span::styled(format!("  {}", kind.join(" \u{b7} ")), label),
        ]),
    ]
}

/// Returns the CrabSid logo with fixed C64 rainbow colors.
fn logo_lines() -> Vec<Line<'static>> {
    use std::sync::OnceLock;
    static CACHE: OnceLock<Vec<Line<'static>>> = OnceLock::new();
    CACHE.get_or_init(build_logo_lines).clone()
}

fn build_logo_lines() -> Vec<Line<'static>> {
    let crab = Style::default().fg(c64::ORANGE);
    let c = Style::default().fg(c64::LIGHT_RED);
    let r = Style::default().fg(c64::ORANGE);
    let a = Style::default().fg(c64::YELLOW);
    let b = Style::default().fg(c64::GREEN);
    let s = Style::default().fg(c64::CYAN);
    let i = Style::default().fg(c64::LIGHT_BLUE);
    let d = Style::default().fg(c64::PURPLE);

    vec![
        Line::from(vec![
            Span::styled(" (\\/)  ", crab),
            Span::styled("╔═╗ ", c),
            Span::styled("╦═╗ ", r),
            Span::styled("╔═╗ ", a),
            Span::styled("╔╗  ", b),
            Span::styled("╔═╗ ", s),
            Span::styled("╦ ", i),
            Span::styled("╔╦╗", d),
        ]),
        Line::from(vec![
            Span::styled("( °°)  ", crab),
            Span::styled("║   ", c),
            Span::styled("╠╦╝ ", r),
            Span::styled("╠═╣ ", a),
            Span::styled("╠╩╗ ", b),
            Span::styled("╚═╗ ", s),
            Span::styled("║ ", i),
            Span::styled(" ║║", d),
        ]),
        Line::from(vec![
            Span::styled(" /||\\  ", crab),
            Span::styled("╚═╝ ", c),
            Span::styled("╩╚═ ", r),
            Span::styled("╩ ╩ ", a),
            Span::styled("╚═╝ ", b),
            Span::styled("╚═╝ ", s),
            Span::styled("╩ ", i),
            Span::styled("═╩╝", d),
        ]),
        Line::from(vec![
            Span::raw("                      "),
            Span::styled("B", d),
            Span::styled("y", i),
            Span::raw(" "),
            Span::styled("W", s),
            Span::styled("o", b),
            Span::styled("m", a),
            Span::styled("b", r),
            Span::styled("a", c),
            Span::styled("t", d),
        ]),
    ]
}
