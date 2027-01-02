// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The one list, of whatever the side column is on.

use super::areas::{Columns, GAP, MARK, cut_top};
use super::{clock, highlight};
use crate::tui::app::{App, Focus};
use crate::tui::theme::ColorScheme;
use crabsid_core::{Column, Kind, Order, Row, SourceState};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Rect},
    style::Style,
    text::{Line, Span, Text},
    widgets::{Cell, Row as TableRow, Table},
};
use std::ops::Range;

/// A tune without this may still have it.
const UNKNOWN: &str = "\u{2013}";

pub fn draw_list(frame: &mut Frame, area: Rect, app: &App, sources: &[SourceState]) {
    let content = match app.is_playlist() {
        true => playlist(app),
        false => browser(app, sources),
    };
    content.draw(frame, area, app);
}

/// What to show, apart from the rows.
struct Content {
    /// Where the user is, unless another panel tells.
    title: Option<String>,
    order: Option<Order>,
    selected: Option<usize>,
    has_source: bool,
    /// Instead of rows, if there are none.
    hint: &'static str,
    is_playlist: bool,
}

fn playlist(app: &App) -> Content {
    Content {
        title: None,
        order: app.session.playlist_order(),
        selected: app.session.selected_entry(),
        has_source: false,
        hint: "Nothing here yet: a adds the tune that plays",
        is_playlist: true,
    }
}

fn browser(app: &App, sources: &[SourceState]) -> Content {
    let view = app.session.view();
    let ticked = sources.iter().filter(|it| it.is_ticked).count();
    // A folder is in only one.
    let has_many = ticked > 1 && (view.is_top || view.query.is_some());
    let title = view.query.is_none().then_some(view.title);
    Content {
        title: title.filter(|_| ticked > 0),
        order: view.order,
        selected: view.selected,
        has_source: has_many,
        hint: if ticked == 0 {
            "Tick a source to browse"
        } else {
            ""
        },
        is_playlist: false,
    }
}

impl Content {
    fn draw(&self, frame: &mut Frame, area: Rect, app: &App) {
        let scheme = app.scheme();
        let mut area = area;
        if let Some(title) = &self.title {
            let place = Rect {
                x: area.x + (MARK + GAP).min(area.width),
                width: area.width.saturating_sub(MARK + GAP),
                ..cut_top(&mut area, 1)
            };
            let style = Style::default().fg(scheme.title).bold();
            super::draw_tail(frame, place, Line::styled(title.as_str(), style));
        }
        let heading = cut_top(&mut area, 1);
        let rows = window(self.selected, area.height.into());
        let first = rows.start;
        let rows = match self.is_playlist {
            true => app.session.playlist_rows(rows),
            false => app.session.rows(rows),
        };
        if rows.is_empty() {
            let hint = format!("  {}", self.hint);
            let quiet = Style::default().fg(scheme.text_secondary);
            frame.render_widget(Line::styled(hint, quiet), area);
            return;
        }
        let columns = Columns::of(area.width, self.has_source);
        let table = Look {
            columns,
            selected: self.selected.map(|row| row - first),
            is_focused: app.focus == Focus::List,
            // They may have folders of the same name.
            names_source: self.has_source && columns.source == 0,
            scheme,
        };
        frame.render_widget(table.heading(self.order), heading);
        frame.render_widget(table.body(&rows), area);
    }
}

/// The rows that fit in `height`. Keeps the selection in the middle, with context on both
/// sides.
pub fn window(selected: Option<usize>, height: usize) -> Range<usize> {
    let first = selected.unwrap_or(0).saturating_sub(height / 2);
    first..first + height
}

/// How a table looks, apart from what is in it.
struct Look<'a> {
    columns: Columns,
    /// Of the rows on screen.
    selected: Option<usize>,
    is_focused: bool,
    names_source: bool,
    scheme: &'a ColorScheme,
}

impl Look<'_> {
    /// Cells for the columns that there are, after one for the mark.
    fn table<'a>(&self, rows: impl IntoIterator<Item = TableRow<'a>>) -> Table<'a> {
        let widths = self.widths().into_iter().filter(|width| *width > 0);
        let widths = std::iter::once(MARK).chain(widths);
        Table::new(rows, widths.map(Constraint::Length)).column_spacing(GAP)
    }

    const fn widths(&self) -> [u16; 5] {
        let Columns {
            title,
            author,
            format,
            time,
            source,
        } = self.columns;
        [title, author, format, time, source]
    }

    /// A row of `cells`, without those that have no column.
    fn row<'a>(&self, mark: &'static str, cells: [Text<'a>; 5]) -> TableRow<'a> {
        let cells = cells.into_iter().zip(self.widths());
        let cells = cells.filter(|(_, width)| *width > 0);
        let cells = cells.map(|(cell, _)| Cell::from(cell));
        TableRow::new(std::iter::once(Cell::from(mark)).chain(cells))
    }

    fn heading(&self, order: Option<Order>) -> Table<'static> {
        const COLUMNS: [(&str, Column); 5] = [
            ("Title", Column::Title),
            ("Author", Column::Author),
            ("Format", Column::Format),
            ("Time", Column::Length),
            ("Source", Column::Source),
        ];
        let cells = COLUMNS.map(|(name, column)| {
            let arrow = match order {
                Some(order) if order.by == column => arrow(order),
                _ => "",
            };
            let space = match column {
                // There is no more room.
                Column::Length => "",
                _ if arrow.is_empty() => "",
                _ => " ",
            };
            Text::from(format!("{name}{space}{arrow}")).alignment(alignment(column))
        });
        let style = Style::default().fg(self.scheme.text_secondary).bold();
        self.table([self.row("", cells).style(style)])
    }

    fn body<'a>(&self, rows: &'a [Row]) -> Table<'a> {
        let rows = rows.iter().enumerate();
        self.table(rows.map(|(i, row)| {
            let is_selected = self.selected == Some(i);
            let mark = match (row.is_playing, is_selected && self.is_focused) {
                (true, _) => "\u{25b6}",
                (false, true) => ">",
                (false, false) => "",
            };
            let style = match (is_selected, row.kind) {
                (true, _) => highlight(self.scheme),
                (false, Kind::Folder) => Style::default().fg(self.scheme.accent),
                (false, Kind::Tune) => Style::default().fg(self.scheme.text_primary),
            };
            self.row(mark, self.cells(row, is_selected)).style(style)
        }))
    }

    fn cells<'a>(&self, row: &'a Row, is_selected: bool) -> [Text<'a>; 5] {
        let quiet = match is_selected {
            true => Style::default(),
            false => Style::default().fg(self.scheme.text_secondary),
        };
        let about = match self.names_source {
            true => row.source.as_deref(),
            false => row.about.as_deref(),
        };
        let mut title = Line::raw(label(row));
        if let Some(about) = about {
            title.push_span(Span::styled(format!(" - {about}"), quiet));
        }
        let unknown = match row.kind {
            Kind::Folder => "",
            Kind::Tune => UNKNOWN,
        };
        let time = row.length.map_or_else(|| unknown.into(), clock);
        let text = |it: &'a Option<String>| it.as_deref().unwrap_or_default();
        [
            title.into(),
            row.author.as_deref().unwrap_or(unknown).into(),
            Text::styled(text(&row.format), quiet),
            Text::styled(time, quiet).alignment(alignment(Column::Length)),
            Text::styled(text(&row.source), quiet),
        ]
    }
}

const fn alignment(column: Column) -> Alignment {
    match column {
        Column::Length => Alignment::Right,
        _ => Alignment::Left,
    }
}

const fn arrow(order: Order) -> &'static str {
    match order.is_reversed {
        true => "\u{25bc}",
        false => "\u{25b2}",
    }
}

/// What a row is called.
fn label(row: &Row) -> String {
    match (row.kind, row.subsong) {
        (Kind::Folder, _) => format!("{}/", row.title),
        (Kind::Tune, Some(subsong)) => format!("{} @{subsong}", row.title),
        (Kind::Tune, None) => row.title.clone(),
    }
}

/// What else to say about the list: what it may lack, and an order without a column here.
pub fn remarks(app: &App, width: u16, sources: &[SourceState]) -> Vec<String> {
    let (content, note) = match app.is_playlist() {
        true => (playlist(app), None),
        false => (browser(app, sources), app.session.view().note),
    };
    let columns = Columns::of(width, content.has_source);
    let is_hidden = |order: &Order| match order.by {
        Column::Title => columns.title == 0,
        Column::Author => columns.author == 0,
        Column::Format => columns.format == 0,
        Column::Length => columns.time == 0,
        Column::Source => columns.source == 0,
    };
    let order = content.order.filter(is_hidden).map(order_name);
    note.into_iter().chain(order).collect()
}

/// What to call an order.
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

#[cfg(test)]
mod tests {
    use super::*;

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
        subsong_follows_the_title: Row { subsong: Some(2), ..tune("Delta") } => "Delta @2";
    }

    macro_rules! window_tests {
        ($($name:ident: $selected:expr => $window:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(window($selected, 10), $window);
            }
        )*};
    }

    window_tests! {
        window_of_nothing: None => 0..10;
        window_starts_at_the_top: Some(3) => 0..10;
        window_keeps_the_selection_in_the_middle: Some(100_000) => 99_995..100_005;
    }
}
