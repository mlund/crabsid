// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What the voices do: meters or oscilloscopes.

use super::areas::{Areas, cut_bottom, cut_left, scopes_per_row};
use crate::tui::app::{App, Visual};
use crabsid_core::{Trace, VoiceGroup};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    symbols::{Marker, bar},
    text::Line,
    widgets::canvas::{Canvas, Line as CanvasLine},
};

/// For the number of a scope, and a space.
const NUMBER: u16 = 2;
/// Around each panel, for it not to touch the lines.
const MARGIN: u16 = 1;

pub fn draw_visual(frame: &mut Frame, areas: &Areas, app: &App) {
    let mut area = areas.visual;
    cut_left(&mut area, MARGIN);
    match areas.shown {
        Visual::Off => return,
        Visual::Vu => draw_meters(frame, area, app),
        Visual::Scopes => draw_scopes(frame, area, app),
    }
    let title = Style::default().fg(app.scheme().title);
    if let Some(name) = title_of(app.vu_meter.group) {
        frame.render_widget(Line::styled(name, title), areas.below_search);
    }
}

/// What to call the voices where a musician would count others: an Amiga tune may mix
/// several into one channel.
fn title_of(group: VoiceGroup) -> Option<&'static str> {
    (group.name == "Paula").then_some(" Paula channels ")
}

/// Where each meter is, by its first column and its width, with a wider gap between
/// groups of `size`.
fn meters(width: u16, voices: usize, size: usize) -> Vec<(u16, u16)> {
    const WIDEST: u16 = 6;
    /// Between the voices, and as much more between groups.
    const GAPS: [(u16, u16); 3] = [(1, 2), (1, 1), (0, 1)];
    let Ok(count) = u16::try_from(voices.max(1)) else {
        return vec![];
    };
    let size = u16::try_from(size).unwrap_or(0);
    let size = if size == 0 { count } else { size };
    let total = |(gap, more): (u16, u16)| (count - 1) * gap + (count - 1) / size * more;
    let fits = |gaps: &(u16, u16)| total(*gaps) + count <= width;
    let Some(gaps) = GAPS.into_iter().find(fits) else {
        return vec![];
    };
    let bar = ((width - total(gaps)) / count).min(WIDEST);
    let start = (width - total(gaps) - count * bar) / 2;
    let place = |i: u16| start + i * (bar + gaps.0) + i / size * gaps.1;
    (0..count).map(|i| (place(i), bar)).collect()
}

fn draw_meters(frame: &mut Frame, area: Rect, app: &App) {
    let scheme = app.scheme();
    let mut area = area;
    let labels = cut_bottom(&mut area, 1);
    let meter = &app.vu_meter;
    let places = meters(area.width, meter.voice_count(), meter.group.size);
    for (i, ((x, width), level)) in places.iter().zip(&meter.levels).enumerate() {
        let bar = Rect {
            x: area.x + x,
            width: *width,
            ..area
        };
        draw_bar(frame, bar, *level, scheme.voices[i % scheme.voices.len()]);
    }
    draw_labels(frame, labels, &places, app);
}

/// Names the groups if there are several, and otherwise numbers the voices.
fn draw_labels(frame: &mut Frame, area: Rect, places: &[(u16, u16)], app: &App) {
    let VoiceGroup { name, size } = app.vu_meter.group;
    let quiet = Style::default().fg(app.scheme().text_secondary);
    let has_groups = size > 0 && places.len() > size;
    let per_label = if has_groups { size } else { 1 };
    for (i, group) in places.chunks(per_label).enumerate() {
        let (Some((first, _)), Some((last, width))) = (group.first(), group.last()) else {
            continue;
        };
        let place = Rect {
            x: area.x + first,
            width: last + width - first,
            ..area
        };
        let label = match has_groups {
            true => format!("{name} {}", i + 1),
            false => (i + 1).to_string(),
        };
        // Half a number would be another.
        if label.len() <= usize::from(place.width) {
            frame.render_widget(Line::styled(label, quiet).centered(), place);
        }
    }
}

/// Fills `area` from below.
fn draw_bar(frame: &mut Frame, area: Rect, level: f32, color: Color) {
    const PARTS: [&str; 9] = [
        " ",
        bar::ONE_EIGHTH,
        bar::ONE_QUARTER,
        bar::THREE_EIGHTHS,
        bar::HALF,
        bar::FIVE_EIGHTHS,
        bar::THREE_QUARTERS,
        bar::SEVEN_EIGHTHS,
        bar::FULL,
    ];
    let full = PARTS.len() - 1;
    let all = f32::from(area.height) * 8.0;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let filled = (level.clamp(0.0, 1.0) * all) as usize;
    for (i, y) in area.rows().rev().enumerate() {
        let part = filled.saturating_sub(i * full).min(full);
        let line = PARTS[part].repeat(usize::from(y.width));
        frame.render_widget(Line::styled(line, Style::default().fg(color)), y);
    }
}

fn draw_scopes(frame: &mut Frame, area: Rect, app: &App) {
    let scheme = app.scheme();
    let samples = &app.voice_scopes.samples;
    let per_row = scopes_per_row(samples.len()).max(1);
    let rows = vec![Constraint::Fill(1); samples.len().div_ceil(per_row)];
    let columns = vec![Constraint::Fill(1); per_row];
    let rows = Layout::vertical(rows).split(area);
    for (i, samples) in samples.iter().enumerate() {
        let place = Layout::horizontal(&columns).split(rows[i / per_row])[i % per_row];
        let color = scheme.voices[i % scheme.voices.len()];
        let scope = Scope {
            number: i + 1,
            samples,
            y_bounds: y_bounds(app.voice_scopes.trace),
            color,
        };
        scope.draw(frame, place, scheme.background);
    }
}

/// The range a scope must show for its samples to fit.
const fn y_bounds(trace: Trace) -> [f64; 2] {
    match trace {
        Trace::Envelope => [0.0, 1.0],
        Trace::Waveform => [-1.0, 1.0],
    }
}

struct Scope<'a> {
    number: usize,
    samples: &'a [f32],
    y_bounds: [f64; 2],
    color: Color,
}

impl Scope<'_> {
    fn draw(&self, frame: &mut Frame, area: Rect, background: Color) {
        let mut area = area;
        let number = cut_left(&mut area, NUMBER);
        let style = Style::default().fg(self.color);
        frame.render_widget(Line::styled(self.number.to_string(), style), number);
        area.width = area.width.saturating_sub(MARGIN);
        if area.is_empty() {
            return;
        }
        let width = f64::from(area.width);
        #[allow(clippy::cast_precision_loss)]
        let step = width / self.samples.len() as f64;
        let canvas = Canvas::default()
            .marker(Marker::Braille)
            .background_color(background)
            .x_bounds([0.0, width])
            .y_bounds(self.y_bounds)
            .paint(|ctx| {
                let mut x1 = 0.0;
                for pair in self.samples.windows(2) {
                    let x2 = x1 + step;
                    ctx.draw(&CanvasLine {
                        x1,
                        y1: f64::from(pair[0]),
                        x2,
                        y2: f64::from(pair[1]),
                        color: self.color,
                    });
                    x1 = x2;
                }
            });
        frame.render_widget(canvas, area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// As drawn, with the number of each voice.
    fn drawing(width: u16, voices: usize, size: usize) -> String {
        let mut line = vec![b' '; width.into()];
        for (i, (x, width)) in meters(width, voices, size).into_iter().enumerate() {
            line[usize::from(x)..][..width.into()].fill(b'1' + u8::try_from(i).unwrap());
        }
        String::from_utf8(line).unwrap()
    }

    macro_rules! meter_tests {
        ($($name:ident: $width:expr, $voices:expr, $size:expr => $drawing:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(drawing($width, $voices, $size), $drawing);
            }
        )*};
    }

    meter_tests! {
        one_sid: 24, 3, 3 => "  111111 222222 333333  ";
        two_sids: 24, 6, 3 => "  11 22 33   44 55 66   ";
        three_sids: 30, 9, 3 => "11 22 33   44 55 66   77 88 99";
        tight_groups: 19, 9, 3 => "1 2 3  4 5 6  7 8 9";
        no_gaps_if_need_be: 12, 9, 3 => "123 456 789 ";
        unknown_groups: 9, 3, 0 => "11 22 33 ";
        no_room: 2, 3, 3 => "  ";
    }

    proptest! {
        // Invariant: meters stay in their panel, side by side.
        #[test]
        fn meters_fit(width in 0..300_u16, voices in 0..20_usize, size in 0..9_usize) {
            let places = meters(width, voices, size);
            let mut end = 0;
            for (x, bar) in places {
                prop_assert!(x >= end && bar > 0);
                end = x + bar;
            }
            prop_assert!(end <= width);
        }
    }

    // A wave goes both ways, and an envelope does not.
    #[test]
    fn scopes_have_the_range_of_their_samples() {
        let ranges = [Trace::Waveform, Trace::Envelope].map(y_bounds);
        assert_eq!(ranges, [[-1.0, 1.0], [0.0, 1.0]]);
    }

    // In the narrowest place for a visual.
    #[test]
    fn all_voices_have_a_meter() {
        for voices in 1..20 {
            assert_eq!(meters(28, voices, 3).len(), voices);
        }
    }
}
