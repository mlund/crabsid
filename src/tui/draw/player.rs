// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What plays, and the logo until something does.

use super::areas::{Areas, cut_left};
use super::{ELLIPSIS, clock, draw_tail, fitting};
use crate::tui::app::App;
use crate::tui::theme::{ColorScheme, c64};
use crabsid_core::TuneInfo;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

/// Lines of the facts, from the top.
const ORIGIN: u16 = 1;
const SONG: u16 = 2;
const TIME: u16 = 3;
/// Before all but the title, which has a mark there.
const MARGIN: &str = "   ";
/// How wide and high the logo is.
const LOGO: (u16, u16) = (32, 4);
const SEPARATOR: &str = " \u{b7} ";

pub fn draw_player(frame: &mut Frame, areas: &Areas, app: &App) {
    if app.session.source().is_none() {
        let area = Rect {
            height: areas.name.height + areas.facts.height,
            ..areas.name
        };
        // Half a logo is worse than none.
        if area.width >= LOGO.0 && area.height >= LOGO.1 {
            frame.render_widget(Paragraph::new(logo_lines()), area);
        }
        return;
    }
    // The file may not say what the collection does.
    let tune = TuneInfo {
        author: app.session.author().unwrap_or_default(),
        ..app.session.info().clone()
    };
    let name = vec![
        title_line(app),
        author_line(&tune, app.scheme(), areas.name.width),
    ];
    frame.render_widget(Paragraph::new(name), areas.name);
    draw_facts(frame, areas.facts, app, &tune, areas.name.width);
}

fn title_line(app: &App) -> Line<'_> {
    let scheme = app.scheme();
    let mark = match app.session.is_paused() {
        true => " \u{2016} ",
        false => " \u{25b6} ",
    };
    let title = Style::default().fg(scheme.text_primary).bold();
    Line::from(vec![
        Span::styled(mark, Style::default().fg(scheme.accent)),
        Span::styled(app.session.info().title.as_str(), title),
    ])
}

fn author_line<'a>(tune: &'a TuneInfo, scheme: &ColorScheme, width: u16) -> Line<'a> {
    let release = match place_of_release(tune, width) {
        Release::Beside(release) => release,
        Release::Below => String::new(),
    };
    Line::from(vec![
        Span::raw(MARGIN),
        Span::styled(tune.author.as_str(), Style::default().fg(scheme.accent)),
        Span::styled(release, Style::default().fg(scheme.text_secondary)),
    ])
}

/// Where to tell of the release.
#[derive(Debug, PartialEq, Eq)]
enum Release {
    /// This, after the author.
    Beside(String),
    /// In the line for subsongs, which a tune with only one does not need.
    Below,
}

fn place_of_release(tune: &TuneInfo, width: u16) -> Release {
    let author = Span::raw(&tune.author).width();
    let separator = match tune.author.is_empty() || tune.released.is_empty() {
        true => "",
        false => SEPARATOR,
    };
    let release = format!("{separator}{}", tune.released);
    let room = usize::from(width).saturating_sub(MARGIN.len() + author);
    if Span::raw(&release).width() <= room {
        return Release::Beside(release);
    }
    if tune.subsongs <= 1 {
        return Release::Below;
    }
    let start = fitting(release.chars(), room.saturating_sub(1));
    Release::Beside(start.into_iter().chain([ELLIPSIS]).collect())
}

fn draw_facts(frame: &mut Frame, area: Rect, app: &App, tune: &TuneInfo, name_width: u16) {
    let Some(last) = area.height.checked_sub(1) else {
        return;
    };
    let scheme = app.scheme();
    let quiet = Style::default().fg(scheme.text_secondary);
    // The time matters most, where there is no room for all.
    let time = TIME.min(last);
    let line = |row: u16| Rect {
        y: area.y + row,
        height: 1,
        ..area
    };
    if time > 0 {
        let kind = format!("{MARGIN}{}", kind(tune, app.vu_meter.voice_count()));
        frame.render_widget(Line::styled(kind, quiet), line(0));
    }
    if time > ORIGIN {
        let origin = app.session.origin().unwrap_or_default();
        let mut place = line(ORIGIN);
        cut_left(&mut place, MARGIN.len() as u16);
        draw_tail(frame, place, Line::styled(origin, quiet));
    }
    if time > SONG {
        let song = match place_of_release(tune, name_width) {
            _ if tune.subsongs > 1 => song_line(tune, scheme),
            Release::Below => Line::styled(format!("{MARGIN}{}", tune.released), quiet),
            Release::Beside(_) => Line::default(),
        };
        frame.render_widget(song, line(SONG));
    }
    frame.render_widget(time_line(app, area.width), line(time));
}

/// Such as "SID · MOS 6581 · 3 voices".
fn kind(tune: &TuneInfo, voices: usize) -> String {
    let voices = match voices {
        1 => "1 voice".into(),
        _ => format!("{voices} voices"),
    };
    let parts = [tune.format.as_str(), tune.hardware.as_str(), &voices];
    let parts: Vec<_> = parts.into_iter().filter(|it| !it.is_empty()).collect();
    parts.join(SEPARATOR)
}

/// The subsong between the keys for the others, dim where there is none.
fn song_line(tune: &TuneInfo, scheme: &ColorScheme) -> Line<'static> {
    let key = |leads_on: bool| {
        Style::default().fg(match leads_on {
            true => scheme.accent,
            false => scheme.border_dim,
        })
    };
    let quiet = Style::default().fg(scheme.text_secondary);
    Line::from(vec![
        Span::styled(format!("{MARGIN}Song  "), quiet),
        Span::styled("[-] \u{25c0}", key(tune.subsong > 1)),
        Span::styled(
            format!("  {} / {}  ", tune.subsong, tune.subsongs),
            Style::default().fg(scheme.text_primary),
        ),
        Span::styled("\u{25b6} [+]", key(tune.subsong < tune.subsongs)),
    ])
}

fn time_line(app: &App, width: u16) -> Line<'static> {
    let scheme = app.scheme();
    let (elapsed, length) = (app.session.elapsed(), app.session.length());
    let elapsed = elapsed.min(length);
    let before = format!("{MARGIN}{} ", clock(elapsed));
    let after = match app.session.is_paused() {
        true => format!(" {} paused ", clock(length)),
        false => format!(" {} ", clock(length)),
    };
    let room = usize::from(width).saturating_sub(before.len() + after.len());
    let done = part(elapsed.as_secs_f64(), length.as_secs_f64(), room);
    let quiet = Style::default().fg(scheme.text_secondary);
    Line::from(vec![
        Span::styled(before, quiet),
        Span::styled("\u{2501}".repeat(done), Style::default().fg(scheme.accent)),
        Span::styled(
            "\u{2500}".repeat(room - done),
            Style::default().fg(scheme.border_dim),
        ),
        Span::styled(after, quiet.add_modifier(Modifier::DIM)),
    ])
}

/// As many of `room` as `elapsed` is of `length`.
fn part(elapsed: f64, length: f64, room: usize) -> usize {
    if length <= 0.0 {
        return 0;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let done = (elapsed / length * room as f64) as usize;
    done.min(room)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::theme::SCHEMES;

    macro_rules! part_tests {
        ($($name:ident: $elapsed:expr, $length:expr => $done:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(part($elapsed, $length, 10), $done);
            }
        )*};
    }

    part_tests! {
        bar_starts_empty: 0.0, 60.0 => 0;
        bar_is_half_full: 30.0, 60.0 => 5;
        bar_ends_full: 60.0, 60.0 => 10;
        bar_has_an_end: 90.0, 60.0 => 10;
        nothing_has_no_parts: 0.0, 0.0 => 0;
    }

    // Invariant: the release shows, in full wherever there is a place for it.
    #[test]
    fn release_goes_where_it_fits() {
        let mut tune = TuneInfo {
            author: "Ann".into(),
            released: "1985 Elite".into(),
            subsongs: 1,
            ..TuneInfo::default()
        };
        let beside = |text: &str| Release::Beside(text.into());
        assert_eq!(place_of_release(&tune, 19), beside(" \u{b7} 1985 Elite"));
        assert_eq!(place_of_release(&tune, 18), Release::Below);
        tune.subsongs = 2;
        assert_eq!(
            place_of_release(&tune, 18),
            beside(" \u{b7} 1985 Eli\u{2026}")
        );
        let line = author_line(&tune, &SCHEMES[0], 19);
        assert_eq!(line.to_string(), "   Ann \u{b7} 1985 Elite");
        tune.author.clear();
        assert_eq!(place_of_release(&tune, 18), beside("1985 Elite"));
        tune.released.clear();
        assert_eq!(place_of_release(&tune, 0), beside(""));
    }

    #[test]
    fn kind_leaves_out_what_is_not_known() {
        let mut tune = TuneInfo {
            format: "SID".into(),
            hardware: "MOS 6581".into(),
            ..TuneInfo::default()
        };
        assert_eq!(kind(&tune, 3), "SID \u{b7} MOS 6581 \u{b7} 3 voices");
        tune.hardware.clear();
        assert_eq!(kind(&tune, 1), "SID \u{b7} 1 voice");
    }
}
