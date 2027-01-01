// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! UI rendering functions.

use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::{
        Bar, BarChart, BarGroup, Block, Borders, Clear, List, ListItem, ListState, Paragraph,
        canvas::{Canvas, Line as CanvasLine},
    },
};
use std::fmt::Write as _;
use std::ops::Range;

use crabsid_core::{Column, Kind, Order, Row, SourceState, Trace};

use super::app::{App, BrowserFocus, Popup};
use super::theme::{ColorScheme, SCHEMES, c64};

/// Above and below a panel.
const BORDERS: u16 = 2;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let full_area = frame.area();
    let scheme = app.scheme();

    frame.render_widget(
        Block::default().style(Style::default().bg(scheme.background)),
        full_area,
    );

    let [browser_area, player_area] =
        Layout::horizontal([Constraint::Length(32), Constraint::Min(60)]).areas(full_area);

    let sources = app.session.sources();
    let [playlist_area, sources_area, browser_area] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(sources_height(sources.len())),
        Constraint::Fill(1),
    ])
    .areas(browser_area);

    draw_playlist_browser(frame, playlist_area, app);
    draw_sources(frame, sources_area, app, &sources);
    draw_browser(frame, browser_area, app, &sources);

    let [header_area, main_area, footer_area] = Layout::vertical([
        Constraint::Length(6),
        Constraint::Min(10),
        Constraint::Length(1),
    ])
    .areas(player_area);

    let [vu_area, scope_area] =
        Layout::horizontal([Constraint::Length(40), Constraint::Min(30)]).areas(main_area);

    draw_header(frame, header_area, app);
    draw_vu_meters(frame, vu_area, app);
    draw_voice_scopes(frame, scope_area, app);
    draw_footer(frame, footer_area, app);
    draw_popup(frame, app);
}

fn draw_playlist_browser(frame: &mut Frame, area: Rect, app: &App) {
    let panel = ListPanel {
        title: "Playlist",
        note: None,
        order: app.session.playlist_order(),
        selected: app.session.selected_entry(),
        is_focused: app.browser_focus == BrowserFocus::Playlist,
    };
    let rows = app.session.playlist_rows(panel.window(area));
    panel.draw(frame, area, app.scheme(), &rows);
}

fn draw_browser(frame: &mut Frame, area: Rect, app: &App, sources: &[SourceState]) {
    let view = app.session.view();
    let panel = ListPanel {
        title: &app.browser_title(&view),
        note: view.note.as_deref(),
        order: view.order,
        selected: view.selected,
        is_focused: app.browser_focus == BrowserFocus::Collections,
    };
    let mut rows = app.session.rows(panel.window(area));
    if view.is_top && sources.iter().filter(|it| it.is_ticked).count() > 1 {
        // They may have folders of the same name.
        for row in &mut rows {
            row.about = row.source.take();
        }
    }
    panel.draw(frame, area, app.scheme(), &rows);
}

/// Enough for all of them, unless there are very many.
fn sources_height(count: usize) -> u16 {
    const MOST: usize = 6;
    u16::try_from(count.min(MOST)).unwrap_or(0) + BORDERS
}

fn draw_sources(frame: &mut Frame, area: Rect, app: &App, sources: &[SourceState]) {
    let panel = ListPanel {
        title: "Sources",
        note: None,
        order: None,
        selected: (!sources.is_empty()).then_some(app.source),
        is_focused: app.browser_focus == BrowserFocus::Sources,
    };
    let rows = panel.window(area).map_while(|row| sources.get(row));
    let rows: Vec<_> = rows.map(source_row).collect();
    panel.draw(frame, area, app.scheme(), &rows);
}

/// A tick box with how it is going.
fn source_row(source: &SourceState) -> Row {
    let tick = if source.is_ticked { 'x' } else { ' ' };
    let about = match source.is_loading {
        true => Some("loading".into()),
        false => source.note.clone(),
    };
    Row {
        about,
        ..Row::new(&format!("[{tick}] {}", source.name), Kind::Tune)
    }
}

/// What a row says on its single line: the title, and what best tells it from others.
fn label(row: &Row) -> String {
    let mut label = row.title.clone();
    if row.kind == Kind::Folder {
        label.push('/');
    }
    if let Some(subsong) = row.subsong {
        let _ = write!(label, " @{subsong}");
    }
    if let Some(more) = row.about.as_ref().or(row.author.as_ref()) {
        let _ = write!(label, " - {more}");
    }
    label
}

/// What the border says about the order of a list.
pub fn order_name(order: Order) -> String {
    let column = match order.by {
        Column::Title => "title",
        Column::Author => "author",
        Column::Format => "format",
        Column::Length => "length",
        Column::Source => "source",
    };
    let direction = if order.is_reversed { ", reversed" } else { "" };
    format!("by {column}{direction}")
}

/// The look shared by the lists to choose from.
struct ListPanel<'a> {
    title: &'a str,
    /// In the border below.
    note: Option<&'a str>,
    /// In the same border, on the right.
    order: Option<Order>,
    selected: Option<usize>,
    is_focused: bool,
}

impl ListPanel<'_> {
    /// The rows that fit in `area`. Keeps the selection in the middle, with context on
    /// both sides.
    fn window(&self, area: Rect) -> Range<usize> {
        let height = usize::from(area.height.saturating_sub(BORDERS));
        let first = self.selected.unwrap_or(0).saturating_sub(height / 2);
        first..first + height
    }

    /// Draws `rows`, those of the [`window`](Self::window).
    fn draw(&self, frame: &mut Frame, area: Rect, scheme: &ColorScheme, rows: &[Row]) {
        let (border_color, symbol) = if self.is_focused {
            (scheme.border_focus, "> ")
        } else {
            (scheme.border_dim, "  ")
        };
        let block = Block::default()
            .title(format!(" {} ", self.title))
            .title_style(Style::default().fg(scheme.title).bold())
            .borders(Borders::ALL)
            .border_style(Style::default().fg(border_color));
        let quiet = Style::default().fg(scheme.text_secondary);
        let block = match self.note {
            Some(note) => block.title_bottom(Line::styled(format!(" {note} "), quiet)),
            None => block,
        };
        let block = match self.order {
            Some(order) => block.title_bottom(
                Line::styled(format!(" {} ", order_name(order)), quiet).right_aligned(),
            ),
            None => block,
        };
        let highlight = Style::default()
            .bg(scheme.highlight_bg)
            .fg(scheme.highlight_fg)
            .add_modifier(Modifier::BOLD);
        let items = rows.iter().map(|row| {
            let color = match row.kind {
                Kind::Folder => scheme.accent,
                Kind::Tune => scheme.text_primary,
            };
            ListItem::new(label(row)).style(color)
        });
        let list = List::new(items)
            .block(block)
            .highlight_style(highlight)
            .highlight_symbol(symbol);

        let first = self.window(area).start;
        let selected = self.selected.map(|row| row - first);
        let mut state = ListState::default().with_selected(selected);
        frame.render_stateful_widget(list, area, &mut state);
    }
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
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
            Span::styled("  ", Style::default()),
            Span::styled(
                kind.join(" \u{b7} "),
                Style::default().fg(scheme.text_secondary),
            ),
            status,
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

fn draw_vu_meters(frame: &mut Frame, area: Rect, app: &App) {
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

fn draw_voice_scopes(frame: &mut Frame, area: Rect, app: &App) {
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

fn draw_footer(frame: &mut Frame, area: Rect, app: &App) {
    let scheme = app.scheme();
    let key = Style::default().fg(scheme.accent).bold();
    let dim = Style::default().fg(scheme.text_secondary);
    let sep = Style::default().fg(scheme.border_dim);

    if let Some(name) = app.session.loading() {
        let spans = vec![
            Span::styled(" Esc", key),
            Span::styled(" Cancel ", dim),
            Span::styled("\u{2502} ", sep),
            Span::styled(format!("Loading {name}..."), dim),
        ];
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }

    let spans = vec![
        Span::styled(" h", key),
        Span::styled(" Help ", dim),
        Span::styled("\u{2502} ", sep),
        Span::styled("1-9/+/-", key),
        Span::styled(" Song ", dim),
        Span::styled("\u{2502} ", sep),
        Span::styled("Tab", key),
        Span::styled(" Switch ", dim),
        Span::styled("\u{2502} ", sep),
        Span::styled("c", key),
        Span::styled(" Color ", dim),
        Span::styled("\u{2502} ", sep),
        Span::styled("a", key),
        Span::styled(" Add ", dim),
        Span::styled("\u{2502} ", sep),
        Span::styled("q", key),
        Span::styled(" Quit", dim),
    ];

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_color_scheme_popup(frame: &mut Frame, app: &App) {
    let scheme = app.scheme();
    let area = centered_rect(25, 50, frame.area());

    frame.render_widget(Clear, area);

    let items: Vec<ListItem> = SCHEMES
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let style = if i == app.color_scheme {
                Style::default()
                    .fg(scheme.highlight_fg)
                    .bg(scheme.highlight_bg)
            } else {
                Style::default().fg(scheme.text_primary)
            };
            ListItem::new(format!(" {} ", s.name)).style(style)
        })
        .collect();

    let list = List::new(items).block(
        Block::default()
            .title(" Color Scheme ")
            .title_style(Style::default().fg(scheme.title).bold())
            .borders(Borders::ALL)
            .border_style(Style::default().fg(scheme.border_focus))
            .style(Style::default().bg(scheme.background)),
    );

    frame.render_widget(list, area);
}

fn draw_popup(frame: &mut Frame, app: &App) {
    let scheme = app.scheme();

    let (title, content, small) = match &app.popup {
        Popup::None => return,
        Popup::ColorScheme => return draw_color_scheme_popup(frame, app),
        Popup::Help => (" Help ", help_text(scheme), true),
        Popup::Error(msg) => (" Error ", vec![Line::from(msg.as_str())], false),
        Popup::SaveConfirm => (
            " Save Playlist? ",
            vec![
                Line::from(""),
                Line::from("  Save changes before quitting?"),
                Line::from(""),
                Line::from(vec![
                    Span::raw("    "),
                    Span::styled("Y", Style::default().fg(scheme.accent).bold()),
                    Span::raw("/Enter = Save    "),
                    Span::styled("N", Style::default().fg(scheme.title).bold()),
                    Span::raw(" = Discard"),
                ]),
            ],
            true,
        ),
        Popup::Search(query) => {
            let line = Line::from(vec![
                Span::styled(" > ", Style::default().fg(scheme.accent)),
                Span::raw(query.as_str()),
                Span::styled("_", Style::default().fg(scheme.accent)),
            ]);
            (
                " Search ",
                vec![
                    Line::from("  Type search text, Enter to search, Esc to cancel"),
                    Line::from(""),
                    line,
                ],
                true,
            )
        }
    };

    let area = if small {
        centered_rect(45, 45, frame.area())
    } else {
        centered_rect(60, 70, frame.area())
    };

    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(title)
        .title_style(Style::default().fg(scheme.title).bold())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(scheme.border_focus));

    let para = Paragraph::new(content).block(block);
    frame.render_widget(para, area);
}

fn help_text(scheme: &ColorScheme) -> Vec<Line<'static>> {
    let key = Style::default().fg(scheme.accent);
    let hdr = Style::default().fg(scheme.title).bold();
    let dim = Style::default().fg(scheme.text_secondary);

    macro_rules! row {
        ($k1:expr, $d1:expr, $k2:expr, $d2:expr) => {
            Line::from(vec![
                Span::styled(format!(" {:<5}", $k1), key),
                Span::raw(format!("{:<11}", $d1)),
                Span::styled("│", dim),
                Span::styled(format!(" {:<5}", $k2), key),
                Span::raw($d2),
            ])
        };
    }

    vec![
        Line::from(vec![
            Span::styled(" Player          ", hdr),
            Span::styled("│", dim),
            Span::styled(" Browser", hdr),
        ]),
        row!("SPC", "Play/pause", "↑↓", "Navigate"),
        row!("1-9", "Subsong", "Enter", "Open/play"),
        row!("+/-", "Next/prev", "←/BS", "Parent dir"),
        row!("s", "Hardware", "/", "Search"),
        row!("c", "Colors", "Tab", "Switch panel"),
        row!("a", "Add to list", "BS", "Remove item"),
        row!("r", "Refresh", "o/O", "Sort/reverse"),
        row!("", "", "x", "Tick source"),
        row!("", "", "Esc", "Stop loading"),
        Line::from("─────────────────┴────────────────"),
        Line::from(vec![
            Span::styled(" h/?", key),
            Span::raw(" Help   "),
            Span::styled("q", key),
            Span::raw(" Quit"),
        ]),
    ]
}

/// Creates a centered rectangle for popups.
fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let [vertical] = Layout::vertical([Constraint::Percentage(percent_y)])
        .flex(Flex::Center)
        .areas(area);
    let [centered] = Layout::horizontal([Constraint::Percentage(percent_x)])
        .flex(Flex::Center)
        .areas(vertical);
    centered
}

#[cfg(test)]
mod tests {
    use super::super::TuiConfig;
    use super::*;
    use crabsid_core::Playlist;
    use crabsid_core::testing::{First, Shelf, session, wait_until};
    use ratatui::{Terminal, backend::TestBackend};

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

    fn tune(title: &str) -> Row {
        Row::new(title, Kind::Tune)
    }

    macro_rules! label_tests {
        ($($name:ident: $row:expr => $label:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(label(&$row), $label);
            }
        )*};
    }

    label_tests! {
        tune_has_its_title: tune("Delta") => "Delta";
        folder_has_a_slash: Row::new("Hubbard", Kind::Folder) => "Hubbard/";
        subsong_follows_the_title:
            Row { subsong: Some(2), author: Some("Rob".into()), ..tune("Delta") }
            => "Delta @2 - Rob";
        // In a folder, all may be by the same author.
        more_about_it_beats_the_author:
            Row { about: Some("Zoolook".into()), author: Some("Rob".into()), ..tune("Delta") }
            => "Delta - Zoolook";
    }

    macro_rules! window_tests {
        ($($name:ident: $selected:expr => $window:expr;)*) => {$(
            #[test]
            fn $name() {
                let panel = ListPanel {
                    title: "",
                    note: None,
                    order: None,
                    selected: $selected,
                    is_focused: true,
                };
                assert_eq!(panel.window(Rect::new(0, 0, 20, 12)), $window);
            }
        )*};
    }

    window_tests! {
        window_of_nothing: None => 0..10;
        window_starts_at_the_top: Some(3) => 0..10;
        window_keeps_the_selection_in_the_middle: Some(100_000) => 99_995..100_005;
    }

    // Invariant: a note takes no room from the list.
    #[test]
    fn note_and_order_are_in_the_border() {
        let area = Rect::new(0, 0, 20, 4);
        let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
        let panel = ListPanel {
            title: "Search",
            note: Some("In: A"),
            order: Some(Order {
                by: Column::Title,
                is_reversed: false,
            }),
            selected: None,
            is_focused: false,
        };
        let rows = ["one", "two"].map(tune);
        terminal
            .draw(|frame| panel.draw(frame, area, &SCHEMES[0], &rows))
            .unwrap();
        let screen = terminal.backend().to_string();
        let expected = [
            "┌ Search ──────────┐",
            "│one               │",
            "│two               │",
            "└ In: A ─ by title ┘",
        ];
        for line in expected {
            assert!(screen.contains(line), "{screen}");
        }
    }

    /// The screen of an app in a source, with both panels sorted by author.
    fn sorted_screen() -> String {
        const TUNES: [&str; 3] = ["0 one by Zed", "0 two by Ann", "0 three"];
        let mut playlist = Playlist::default();
        for tune in TUNES {
            playlist.add(&format!("Shelf://{tune}"), None);
        }
        let shelf = Shelf::with_index("Shelf", &TUNES);
        let mut app = App::new(TuiConfig {
            session: session(playlist, vec![shelf], First::Idle),
            color_scheme: 0,
        });
        let order = Some(Order {
            by: Column::Author,
            is_reversed: false,
        });
        app.session.sort(order);
        app.session.sort_playlist(order);
        wait_until(|| {
            app.update();
            let first = app.session.rows(0..1);
            first.iter().any(|row| row.title.contains("Ann"))
        });
        screen(&mut app)
    }

    fn screen(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn panels_show_their_rows_in_order() {
        let screen = sorted_screen();
        let panel = |line: &str| line.chars().skip(1).take(32).collect::<String>();
        let lines: Vec<_> = screen.lines().map(panel).collect();
        for top in [1, 13] {
            assert!(lines[top].contains("0 two by Ann* - Ann"), "{screen}");
            assert!(lines[top + 1].contains("0 one by Zed* - Zed"), "{screen}");
            assert!(lines[top + 2].contains("0 three*"), "{screen}");
        }
        let orders = lines.iter().filter(|it| it.ends_with(" by author ┘"));
        assert_eq!(orders.count(), 2, "{screen}");
        assert!(screen.contains("[x] Shelf"), "{screen}");
    }

    #[test]
    fn rows_name_their_source_only_among_several() {
        let shelves = ["One", "Two"].map(|name| Shelf::with_index(name, &["0 a by Ann"]));
        let mut app = App::new(TuiConfig {
            session: session(Playlist::default(), shelves.into(), First::Idle),
            color_scheme: 0,
        });
        for (is_ticked, more) in [(true, "One"), (false, "Ann")] {
            app.session.tick(1, is_ticked);
            wait_until(|| {
                app.update();
                let rows = app.session.rows(0..9);
                rows.len() == 1 + usize::from(is_ticked) && rows[0].title.contains('*')
            });
            let screen = screen(&mut app);
            assert!(
                screen.contains(&format!("0 a by Ann* - {more}")),
                "{screen}"
            );
        }
        assert!(screen(&mut app).contains("  [ ] Two"));
        app.browser_focus = BrowserFocus::Sources;
        app.browser_next();
        assert!(screen(&mut app).contains("> [ ] Two"));
    }

    macro_rules! source_row_tests {
        ($($name:ident: $is_ticked:expr, $is_loading:expr, $note:expr => $label:expr;)*) => {$(
            #[test]
            fn $name() {
                let note: Option<&str> = $note;
                let source = SourceState {
                    name: "HVSC".into(),
                    is_ticked: $is_ticked,
                    is_loading: $is_loading,
                    note: note.map(Into::into),
                };
                assert_eq!(label(&source_row(&source)), $label);
            }
        )*};
    }

    source_row_tests! {
        ticked_source: true, false, None => "[x] HVSC";
        source_on_its_way: true, true, Some("no answer") => "[x] HVSC - loading";
        source_with_a_problem: false, false, Some("no answer") => "[ ] HVSC - no answer";
    }

    #[test]
    fn many_sources_leave_room_for_the_rest() {
        assert_eq!([0, 3, 50].map(sources_height), [2, 5, 8]);
    }

    #[test]
    fn selection_is_marked_far_down_a_list() {
        let area = Rect::new(0, 0, 20, 5);
        let panel = ListPanel {
            title: "",
            note: None,
            order: None,
            selected: Some(1000),
            is_focused: true,
        };
        let rows = panel.window(area).map(|row| tune(&row.to_string()));
        let rows: Vec<_> = rows.collect();
        let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
        terminal
            .draw(|frame| panel.draw(frame, area, &SCHEMES[0], &rows))
            .unwrap();
        let screen = terminal.backend().to_string();
        assert!(screen.contains("> 1000"), "{screen}");
    }

    #[test]
    fn help_names_the_keys_for_sorting_and_sources() {
        let lines = help_text(&SCHEMES[0]);
        let has = |text: &str| lines.iter().any(|line| line.to_string().contains(text));
        assert!(has("o/O") && has("Sort/reverse"));
        assert!(has("Tick source"));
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
