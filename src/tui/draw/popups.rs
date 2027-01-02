// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Popups, and the footer.

use super::side::news;
use crate::tui::app::{App, Focus, Popup};
use crate::tui::theme::{ColorScheme, SCHEMES};
use crabsid_core::SourceState;
use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph},
};

/// The keys, or what is more urgent.
pub fn draw_footer(frame: &mut Frame, area: Rect, app: &App, sources: &[SourceState]) {
    const KEYS: [(&str, &str); 8] = [
        ("h", "Help"),
        ("Tab", "Switch"),
        ("b", "Columns"),
        ("/", "Search"),
        ("o", "Sort"),
        ("v", "Visual"),
        ("a", "Add"),
        ("q", "Quit"),
    ];
    const SIDE_KEYS: [(&str, &str); 6] = [
        ("h", "Help"),
        ("Tab", "Switch"),
        ("x", "Tick"),
        ("Enter", "Show only this"),
        ("/", "Search"),
        ("q", "Quit"),
    ];
    const NAME_KEYS: [(&str, &str); 5] = [
        ("a-z", "Find a name"),
        ("\u{2190}\u{2192}", "Column"),
        ("Enter", "List"),
        ("Tab", "Switch"),
        ("/", "Search"),
    ];
    let scheme = app.scheme();
    let key = Style::default().fg(scheme.accent).bold();
    let quiet = Style::default().fg(scheme.text_secondary);
    let source = app.source().filter(|_| app.focus == Focus::Side);
    let news = source.and_then(|it| news(sources.get(it)?));
    if let Some(name) = app.session.loading() {
        let news = news.map(|it| format!("  {it}")).unwrap_or_default();
        let spans = vec![
            Span::styled(" Esc", key),
            Span::styled(format!(" Cancel  Loading {name}...{news}"), quiet),
        ];
        frame.render_widget(Line::from(spans), area);
        return;
    }
    if let Some(news) = news {
        frame.render_widget(Line::styled(format!(" {news}"), quiet), area);
        return;
    }
    let keys: &[_] = match app.focus {
        Focus::Side => &SIDE_KEYS,
        Focus::Names(_) => &NAME_KEYS,
        Focus::List => &KEYS,
    };
    let spans = keys.iter().flat_map(|(name, what)| {
        let name = Span::styled(format!(" {name}"), key);
        [name, Span::styled(format!(" {what} "), quiet)]
    });
    frame.render_widget(Line::from_iter(spans), area);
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

pub fn draw_popup(frame: &mut Frame, app: &App) {
    let scheme = app.scheme();

    let (title, content, small) = match &app.popup {
        // The search has a field of its own.
        Popup::None | Popup::Search(_) => return,
        Popup::ColorScheme => return draw_color_scheme_popup(frame, app),
        Popup::Help => (" Help ", help_text(scheme), true),
        Popup::Error(msg) => (" Error ", vec![Line::from(msg.as_str())], false),
        Popup::SaveConfirm => (
            " Save Playlist? ",
            question("Save changes before quitting?", ["Save", "Discard"], scheme),
            true,
        ),
        Popup::Quit => (
            " Quit? ",
            question("Quit CrabSID?", ["Quit", "Stay"], scheme),
            true,
        ),
    };

    let area = if small {
        fitting_rect(&content, frame.area())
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

/// With what yes and no mean.
fn question(
    text: &'static str,
    [yes, no]: [&'static str; 2],
    scheme: &ColorScheme,
) -> Vec<Line<'static>> {
    vec![
        Line::default(),
        Line::from(format!("  {text}")),
        Line::default(),
        Line::from(vec![
            Span::raw("    "),
            Span::styled("Y", Style::default().fg(scheme.accent).bold()),
            Span::raw(format!("/Enter = {yes}    ")),
            Span::styled("N", Style::default().fg(scheme.title).bold()),
            Span::raw(format!(" = {no}")),
        ]),
    ]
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
                Span::styled(format!(" {:<6}", $k2), key),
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
        row!("v", "Visual", "Tab/⇧", "Other panel"),
        row!("c", "Colors", "BS", "Remove item"),
        row!("a", "Add to list", "o/O", "Sort/reverse"),
        row!("r", "Refresh", "x", "Tick source"),
        row!("b", "Columns", "Pg↑↓", "Move a page"),
        row!("", "", "←→", "Next column"),
        row!("", "", "a-z", "Find a name"),
        row!("", "", "Esc", "Stop loading"),
        Line::from("─────────────────┴─────────────────"),
        Line::from(vec![
            Span::styled(" h/?", key),
            Span::raw(" Help   "),
            Span::styled("q", key),
            Span::raw(" Quit"),
        ]),
        Line::default(),
        Line::styled(" Amiga tunes show the four channels", dim),
        Line::styled(" of its Paula chip. TFMX tunes with", dim),
        Line::styled(" seven voices mix four into one.", dim),
    ]
}

/// As large as `content` with borders, if there is room.
fn fitting_rect(content: &[Line], area: Rect) -> Rect {
    const BORDERS: usize = 2;
    let width = content.iter().map(Line::width).max().unwrap_or(0) + BORDERS;
    let size = |cells: usize| u16::try_from(cells).unwrap_or(u16::MAX);
    let height = Constraint::Length(size(content.len() + BORDERS));
    area.centered(Constraint::Length(size(width)), height)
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
    use super::*;

    #[test]
    fn help_names_the_keys_for_sorting_and_sources() {
        let lines = help_text(&SCHEMES[0]);
        let has = |text: &str| lines.iter().any(|line| line.to_string().contains(text));
        assert!(has("o/O") && has("Sort/reverse"));
        assert!(has("Tick source") && has("Visual"));
        // So that nobody misses three voices.
        assert!(has("Paula") && has("seven voices"));
    }
}
