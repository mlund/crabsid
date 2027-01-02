// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The one list, of whatever the side column is on.

use super::areas::{Areas, Columns, GAP, MARK, cut_left, cut_top};
use super::{clock, highlight, shortened};
use crate::tui::app::{App, COLUMNS, Focus};
use crate::tui::theme::ColorScheme;
use crabsid_core::{Column, Kind, Order, Row, Session, SourceState};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Rect},
    style::Style,
    text::{Line, Span, Text},
    widgets::{Cell, Row as TableRow, Table},
};
use std::ops::Range;
use std::time::Duration;

/// A tune without this may still have it.
const UNKNOWN: &str = "\u{2013}";

/// What to show, apart from the rows.
pub struct Content {
    /// Where the user is, unless another panel tells.
    title: Option<String>,
    /// What may be missing.
    note: Option<String>,
    order: Option<Order>,
    selected: Option<usize>,
    has_source: bool,
    /// Instead of rows, if there are none.
    hint: &'static str,
    /// Looks up those on screen.
    rows: fn(&Session, Range<usize>) -> Vec<Row>,
}

impl Content {
    /// That of whatever the side column is on.
    pub fn of(app: &App, sources: &[SourceState]) -> Self {
        match app.is_playlist() {
            true => Self::playlist(&app.session),
            false => Self::browser(&app.session, sources),
        }
    }

    fn playlist(session: &Session) -> Self {
        Self {
            title: None,
            note: None,
            order: session.playlist_order(),
            selected: session.selected_entry(),
            has_source: false,
            hint: "Nothing here yet: a adds the tune that plays",
            rows: Session::playlist_rows,
        }
    }

    fn browser(session: &Session, sources: &[SourceState]) -> Self {
        let view = session.view();
        let ticked = sources.iter().filter(|it| it.is_ticked).count();
        let title = view.query.is_none().then_some(view.title);
        Self {
            title: title.filter(|_| ticked > 0),
            note: view.note,
            order: view.order,
            selected: view.selected,
            // A folder is in only one.
            has_source: ticked > 1 && (view.is_top || view.query.is_some()),
            hint: match ticked {
                0 => "Tick a source to browse",
                _ => "",
            },
            rows: Session::rows,
        }
    }
}

/// Tells how many rows there is room for.
pub fn draw_list(frame: &mut Frame, area: Rect, app: &App, content: &Content) -> usize {
    let scheme = app.scheme();
    let mut area = area;
    if let Some(title) = &content.title {
        let place = Rect {
            x: area.x + (MARK + GAP).min(area.width),
            width: area.width.saturating_sub(MARK + GAP),
            ..cut_top(&mut area, 1)
        };
        let style = Style::default().fg(scheme.title).bold();
        super::draw_tail(frame, place, Line::styled(title.as_str(), style));
    }
    let heading = cut_top(&mut area, 1);
    let page = area.height.into();
    let rows = window(content.selected, page);
    let first = rows.start;
    let rows = (content.rows)(&app.session, rows);
    if rows.is_empty() {
        let hint = format!("  {}", content.hint);
        let quiet = Style::default().fg(scheme.text_secondary);
        frame.render_widget(Line::styled(hint, quiet), area);
        return page;
    }
    let columns = Columns::of(area.width, content.has_source);
    let table = Look {
        columns,
        selected: content.selected.map(|row| row - first),
        is_focused: app.focus == Focus::List,
        // They may have folders of the same name.
        names_source: content.has_source && columns.source == 0,
        scheme,
    };
    frame.render_widget(table.heading(content.order), heading);
    frame.render_widget(table.body(&rows), area);
    page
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
        let widths = COLUMNS.map(|column| self.columns.width(column));
        let widths = widths.into_iter().filter(|width| *width > 0);
        let widths = std::iter::once(MARK).chain(widths);
        Table::new(rows, widths.map(Constraint::Length)).column_spacing(GAP)
    }

    /// A row with a `cell` for each column that there is.
    fn row<'a>(&self, mark: &'static str, cell: impl Fn(Column) -> Text<'a>) -> TableRow<'a> {
        let columns = COLUMNS.into_iter().filter(|it| self.columns.width(*it) > 0);
        let cells = columns.map(|column| Cell::from(cell(column).alignment(alignment(column))));
        TableRow::new(std::iter::once(Cell::from(mark)).chain(cells))
    }

    fn heading(&self, order: Option<Order>) -> Table<'static> {
        let cell = |column| {
            let arrow = match order {
                Some(order) if order.by == column => arrow(order),
                _ => "",
            };
            Text::from(format!("{}{arrow}", heading(column)))
        };
        let style = Style::default().fg(self.scheme.text_secondary).bold();
        self.table([self.row("", cell).style(style)])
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
                (false, Kind::Folder | Kind::Archive) => Style::default().fg(self.scheme.accent),
                (false, Kind::Tune) => Style::default().fg(self.scheme.text_primary),
            };
            self.row(mark, |column| self.cell(row, column, is_selected))
                .style(style)
        }))
    }

    fn cell<'a>(&self, row: &'a Row, column: Column, is_selected: bool) -> Text<'a> {
        let quiet = match is_selected {
            true => Style::default(),
            false => Style::default().fg(self.scheme.text_secondary),
        };
        let unknown = match row.kind {
            Kind::Folder => "",
            Kind::Tune | Kind::Archive => UNKNOWN,
        };
        let text = |it: &'a Option<String>| it.as_deref().unwrap_or_default();
        match column {
            Column::Title => self.title(row, quiet).into(),
            Column::Album => text(&row.album).into(),
            Column::Author => row.author.as_deref().unwrap_or(unknown).into(),
            Column::Format => Text::styled(text(&row.format), quiet),
            Column::Length => {
                Text::styled(row.length.map_or_else(|| unknown.into(), length), quiet)
            }
            Column::Source => {
                let width = self.columns.source.into();
                Text::styled(shortened(text(&row.source), width), quiet)
            }
        }
    }

    /// With what best tells it from others.
    fn title<'a>(&self, row: &'a Row, quiet: Style) -> Line<'a> {
        let hidden_album = row.album.as_ref().filter(|_| self.columns.album == 0);
        let about = match self.names_source && row.kind == Kind::Folder {
            true => row.source.as_deref(),
            false => hidden_album.or(row.about.as_ref()).map(String::as_str),
        };
        let mut title = Line::raw(label(row));
        if let Some(about) = about {
            title.push_span(Span::styled(format!(" - {about}"), quiet));
        }
        title
    }
}

const fn alignment(column: Column) -> Alignment {
    match column {
        Column::Length => Alignment::Right,
        _ => Alignment::Left,
    }
}

/// With a space for the arrow, except where there is no more room.
const fn heading(column: Column) -> &'static str {
    match column {
        Column::Album => "Album ",
        Column::Title => "Title ",
        Column::Author => "Author ",
        Column::Format => "Format ",
        Column::Length => "Time",
        Column::Source => "Source ",
    }
}

const fn arrow(order: Order) -> &'static str {
    match order.is_reversed {
        true => "\u{25bc}",
        false => "\u{25b2}",
    }
}

/// In the five cells there are: with hours, where minutes would take more.
fn length(time: Duration) -> String {
    const MINUTE: u64 = 60;
    const MOST: u64 = 99;
    let minutes = time.as_secs() / MINUTE;
    if minutes <= MOST {
        return clock(time);
    }
    format!("{}h{:02}", minutes / MINUTE, minutes % MINUTE)
}

/// What a row is called.
fn label(row: &Row) -> String {
    match (row.kind, row.subsong) {
        (Kind::Folder | Kind::Archive, _) => format!("{}/", row.title),
        (Kind::Tune, Some(subsong)) => format!("{} @{subsong}", row.title),
        (Kind::Tune, None) => row.title.clone(),
    }
}

/// Tells what the list may lack, and an order without a column here. The line below the
/// list has room for it.
pub fn draw_remarks(frame: &mut Frame, areas: &Areas, content: &Content, scheme: &ColorScheme) {
    let columns = Columns::of(areas.list.width, content.has_source);
    let is_hidden = |order: &Order| columns.width(order.by) == 0;
    let order = content.order.filter(is_hidden).map(order_name);
    let remarks: Vec<_> = content.note.clone().into_iter().chain(order).collect();
    if remarks.is_empty() || areas.list.is_empty() {
        return;
    }
    let mut area = areas.above_footer;
    let before = areas.list.x - area.x;
    cut_left(&mut area, before);
    let quiet = Style::default().fg(scheme.text_secondary);
    let remarks = Span::styled(format!(" {} ", remarks.join(", ")), quiet);
    let line = Line::from(remarks);
    // It begins with what matters most.
    let line = match line.width() <= usize::from(area.width) {
        true => line.right_aligned(),
        false => line,
    };
    frame.render_widget(line, area);
}

/// What to call an order.
pub fn order_name(order: Order) -> String {
    let column = match order.by {
        Column::Album => "album",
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
        archive_has_a_slash: Row::new("Turrican", Kind::Archive) => "Turrican/";
        folder_has_a_slash: Row::new("Hubbard", Kind::Folder) => "Hubbard/";
        subsong_follows_the_title: Row { subsong: Some(2), ..tune("Delta") } => "Delta @2";
    }

    #[test]
    fn lengths_fit_their_column() {
        let seconds = [5, 99 * 60 + 59, 100 * 60 + 7, 10 * 3600];
        let lengths = seconds.map(|it| length(Duration::from_secs(it)));
        assert_eq!(lengths, ["0:05", "99:59", "1h40", "10h00"]);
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
