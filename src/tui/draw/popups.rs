// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What lies over or below the rest: popups, help and the footer.

use crate::tui::app::{App, Popup};
use crate::tui::theme::{ColorScheme, SCHEMES};
use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph},
};

pub fn draw_footer(frame: &mut Frame, area: Rect, app: &App) {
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

pub fn draw_popup(frame: &mut Frame, app: &App) {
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
    use super::*;

    #[test]
    fn help_names_the_keys_for_sorting_and_sources() {
        let lines = help_text(&SCHEMES[0]);
        let has = |text: &str| lines.iter().any(|line| line.to_string().contains(text));
        assert!(has("o/O") && has("Sort/reverse"));
        assert!(has("Tick source"));
    }
}
