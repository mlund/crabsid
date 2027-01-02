// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What the voices do: meters and oscilloscopes.

use crate::tui::app::App;
use crate::tui::theme::ColorScheme;
use crabsid_core::Trace;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    symbols::Marker,
    widgets::{
        Bar, BarChart, BarGroup, Block, Borders,
        canvas::{Canvas, Line as CanvasLine},
    },
};

/// Width and gap that fit `voice_count` meters in the ~38 columns there are.
const fn bar_layout(voice_count: usize) -> (u16, u16) {
    match voice_count {
        0..=3 => (8, 3),   // 3*8 + 2*3 = 30
        4..=6 => (4, 2),   // 6*4 + 5*2 = 34
        7..=9 => (3, 1),   // 9*3 + 8*1 = 35
        10..=13 => (2, 1), // 13*2 + 12*1 = 38
        _ => (1, 1),       // 19*1 + 18*1 = 37
    }
}

pub fn draw_vu_meters(frame: &mut Frame, area: Rect, app: &App) {
    let scheme = app.scheme();
    let voice_count = app.vu_meter.voice_count();

    let block = Block::default()
        .title(" Voice Levels ")
        .title_style(Style::default().fg(scheme.title))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(scheme.border_dim));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let bars: Vec<Bar> = (0..voice_count)
        .map(|i| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let level = (app.vu_meter.levels[i] * 100.0) as u64;
            let color_idx = i % scheme.voices.len();
            Bar::default()
                .value(level)
                .text_value(String::new())
                .style(Style::default().fg(scheme.voices[color_idx]))
        })
        .collect();

    let (bar_width, bar_gap) = bar_layout(voice_count);

    let chart = BarChart::default()
        .data(BarGroup::default().bars(&bars))
        .bar_width(bar_width)
        .bar_gap(bar_gap)
        .max(100)
        .direction(ratatui::layout::Direction::Vertical);

    // Calculate exact width needed: bars + gaps between them
    #[allow(clippy::cast_possible_truncation)]
    let chart_width =
        (voice_count as u16) * bar_width + (voice_count.saturating_sub(1) as u16) * bar_gap;

    // Center by offsetting x, but give chart enough width to render properly
    let left_pad = inner.width.saturating_sub(chart_width) / 2;
    let centered = Rect {
        x: inner.x + left_pad,
        y: inner.y,
        width: inner.width - left_pad, // Don't constrain right side
        height: inner.height,
    };
    frame.render_widget(chart, centered);
}

pub fn draw_voice_scopes(frame: &mut Frame, area: Rect, app: &App) {
    let scheme = app.scheme();
    let voice_count = app.voice_scopes.voice_count();

    if voice_count <= 3 {
        draw_voice_scopes_vertical(frame, area, app, scheme);
    } else {
        draw_voice_scopes_grid(frame, area, app, scheme, voice_count);
    }
}

/// Up to three voices: one scope above the other
fn draw_voice_scopes_vertical(frame: &mut Frame, area: Rect, app: &App, scheme: &ColorScheme) {
    let voice_count = app.voice_scopes.voice_count();
    let row_constraints: Vec<Constraint> = (0..voice_count)
        .map(|_| Constraint::Ratio(1, voice_count as u32))
        .collect();
    let row_areas = Layout::vertical(row_constraints).split(area);

    for (i, samples) in app.voice_scopes.samples.iter().enumerate() {
        let label = format!("Voice {}", i + 1);
        let color_idx = i % scheme.voices.len();
        draw_single_scope(
            frame,
            row_areas[i],
            samples,
            y_bounds(app.voice_scopes.trace),
            &label,
            scheme.voices[color_idx],
            scheme,
        );
    }
}

/// Scopes per row in the grid: threes where they fill every row, as with
/// chips of three voices, and otherwise two rows until the scopes would get too narrow.
fn scopes_per_row(voice_count: usize) -> usize {
    const NARROWEST: usize = 4;
    if voice_count.is_multiple_of(3) {
        3
    } else {
        voice_count.div_ceil(2).min(NARROWEST)
    }
}

/// Grid layout for more voices than fit in one column.
fn draw_voice_scopes_grid(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    scheme: &ColorScheme,
    voice_count: usize,
) {
    let per_row = scopes_per_row(voice_count);
    let row_count = voice_count.div_ceil(per_row);
    let row_constraints: Vec<Constraint> = (0..row_count)
        .map(|_| Constraint::Ratio(1, row_count as u32))
        .collect();
    let row_areas = Layout::vertical(row_constraints).split(area);

    for (i, samples) in app.voice_scopes.samples.iter().enumerate() {
        let row = i / per_row;
        let col = i % per_row;
        let voices_in_row = (voice_count - row * per_row).min(per_row);

        let col_constraints: Vec<Constraint> = (0..voices_in_row)
            .map(|_| Constraint::Ratio(1, voices_in_row as u32))
            .collect();
        let col_areas = Layout::horizontal(col_constraints).split(row_areas[row]);

        if col < col_areas.len() {
            let label = format!("Voice {}", i + 1);
            let color_idx = i % scheme.voices.len();
            draw_single_scope(
                frame,
                col_areas[col],
                samples,
                y_bounds(app.voice_scopes.trace),
                &label,
                scheme.voices[color_idx],
                scheme,
            );
        }
    }
}

/// The range a scope must show for its samples to fit.
const fn y_bounds(trace: Trace) -> [f64; 2] {
    match trace {
        Trace::Envelope => [0.0, 1.0],
        Trace::Waveform => [-1.0, 1.0],
    }
}

fn draw_single_scope(
    frame: &mut Frame,
    area: Rect,
    samples: &[f32],
    y_bounds: [f64; 2],
    title: &str,
    color: Color,
    scheme: &ColorScheme,
) {
    let block = Block::default()
        .title(format!(" {title} "))
        .title_style(Style::default().fg(color))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(scheme.border_dim));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let width = f64::from(inner.width);
    #[allow(clippy::cast_precision_loss)]
    let x_scale = width / samples.len() as f64;

    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .background_color(scheme.background)
        .x_bounds([0.0, width])
        .y_bounds(y_bounds)
        .paint(|ctx| {
            for i in 0..samples.len().saturating_sub(1) {
                #[allow(clippy::cast_precision_loss)]
                let x1 = i as f64 * x_scale;
                #[allow(clippy::cast_precision_loss)]
                let x2 = (i + 1) as f64 * x_scale;
                let y1 = f64::from(samples[i]);
                let y2 = f64::from(samples[i + 1]);

                ctx.draw(&CanvasLine {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                });
            }
        });

    frame.render_widget(canvas, inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! scope_grid_tests {
        ($($name:ident: $voices:expr => $per_row:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(scopes_per_row($voices), $per_row);
                }
            )*
        };
    }

    scope_grid_tests! {
        two_chips_get_a_row_each: 6 => 3,
        three_chips_get_a_row_each: 9 => 3,
        four_voices_make_a_square: 4 => 2,
        five_voices_make_two_rows: 5 => 3,
        seven_voices_make_two_rows: 7 => 4,
        eight_voices_make_two_rows: 8 => 4,
    }

    #[test]
    fn meters_fit_their_panel() {
        const PANEL: usize = 38;
        for voices in 1..=19 {
            let (width, gap) = bar_layout(voices);
            let total = voices * usize::from(width) + (voices - 1) * usize::from(gap);
            assert!(total <= PANEL, "{voices} voices need {total} columns");
        }
    }
}
