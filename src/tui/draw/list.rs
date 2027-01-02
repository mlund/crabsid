// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Lists of tunes, and their panels.

use super::BORDERS;
use crate::tui::app::{App, BrowserFocus};
use crate::tui::theme::ColorScheme;
use crabsid_core::{Column, Kind, Order, Row, SourceState};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::{Block, Borders, List, ListItem, ListState},
};
use std::fmt::Write as _;
use std::ops::Range;

pub fn draw_playlist_browser(frame: &mut Frame, area: Rect, app: &App) {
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

pub fn draw_browser(frame: &mut Frame, area: Rect, app: &App, sources: &[SourceState]) {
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

/// What a row says on its single line: the title, and what best tells it from others.
pub fn label(row: &Row) -> String {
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
pub struct ListPanel<'a> {
    pub title: &'a str,
    /// In the border below.
    pub note: Option<&'a str>,
    /// In the same border, on the right.
    pub order: Option<Order>,
    pub selected: Option<usize>,
    pub is_focused: bool,
}

impl ListPanel<'_> {
    /// The rows that fit in `area`. Keeps the selection in the middle, with context on
    /// both sides.
    pub fn window(&self, area: Rect) -> Range<usize> {
        let height = usize::from(area.height.saturating_sub(BORDERS));
        let first = self.selected.unwrap_or(0).saturating_sub(height / 2);
        first..first + height
    }

    /// Draws `rows`, those of the [`window`](Self::window).
    pub fn draw(&self, frame: &mut Frame, area: Rect, scheme: &ColorScheme, rows: &[Row]) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::theme::SCHEMES;
    use ratatui::{Terminal, backend::TestBackend};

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
}
