// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What is where on screen. Noted by what draws it, so that a click is always on what the
//! user sees.

use super::app::Focus;
use crabsid_core::{Column, Facet};
use ratatui::layout::{Position, Rect};
use std::ops::Range;

/// What a click can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A panel where there is nothing to click, but something to scroll.
    Panel(Focus),
    Row(Focus, usize),
    /// The box of a source.
    Tick(usize),
    /// A heading of the list.
    Sort(Column),
    /// The heading of a column of names.
    All(Facet),
}

impl Target {
    pub const fn panel(self) -> Focus {
        match self {
            Self::Panel(panel) | Self::Row(panel, _) => panel,
            Self::Tick(_) => Focus::Side,
            Self::Sort(_) => Focus::List,
            Self::All(facet) => Focus::Names(facet),
        }
    }
}

/// Which rows of a panel are on screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct View {
    pub first: usize,
    /// How many there is room for.
    pub page: usize,
    pub len: usize,
}

impl View {
    /// Starts at `first`, as far as there are rows.
    pub fn from(first: usize, page: usize, len: usize) -> Self {
        let first = first.min(len.saturating_sub(1));
        Self { first, page, len }
    }

    /// Keeps the selection in the middle, with context on both sides.
    pub fn around(selected: Option<usize>, page: usize, len: usize) -> Self {
        let first = selected.unwrap_or(0).saturating_sub(page / 2);
        Self { first, page, len }
    }

    /// Those to draw, of which there may be fewer.
    pub const fn rows(self) -> Range<usize> {
        self.first..self.first + self.page
    }

    /// Further on by so many `rows`, until the last one is there.
    pub fn scrolled(self, rows: isize) -> Self {
        let last = self.len.saturating_sub(self.page).max(self.first);
        let first = self.first.saturating_add_signed(rows).min(last);
        Self { first, ..self }
    }
}

/// What a frame has shown.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    /// How many rows the list has room for.
    pub list: usize,
    /// The same for the columns of names; none if the window is too small for them.
    pub names: usize,
    /// What was drawn later covers what is below.
    places: Vec<(Rect, Target)>,
    views: Vec<(Focus, View)>,
}

impl Screen {
    pub fn put(&mut self, area: Rect, target: Target) {
        self.places.push((area, target));
    }

    /// Notes the rows of a `panel` that fill `area`, a line each.
    pub fn put_rows(&mut self, area: Rect, panel: Focus, view: View) {
        self.put_view(panel, view);
        let rows = (view.first..view.len).zip(area.rows());
        self.places
            .extend(rows.map(|(row, line)| (line, Target::Row(panel, row))));
    }

    pub fn put_view(&mut self, panel: Focus, view: View) {
        self.views.push((panel, view));
    }

    pub fn at(&self, position: Position) -> Option<Target> {
        let mut places = self.places.iter().rev();
        let place = places.find(|(area, _)| area.contains(position))?;
        Some(place.1)
    }

    pub fn view(&self, panel: Focus) -> Option<View> {
        let mut views = self.views.iter();
        views.find(|(it, _)| *it == panel).map(|(_, view)| *view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! around_tests {
        ($($name:ident: $selected:expr => $rows:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(View::around($selected, 10, 200_000).rows(), $rows);
            }
        )*};
    }

    around_tests! {
        view_of_nothing: None => 0..10;
        view_starts_at_the_top: Some(3) => 0..10;
        view_keeps_the_selection_in_the_middle: Some(100_000) => 99_995..100_005;
    }

    macro_rules! scroll_tests {
        ($($name:ident: $first:expr, $len:expr, $rows:expr => $expected:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(View::from($first, 10, $len).scrolled($rows).first, $expected);
            }
        )*};
    }

    scroll_tests! {
        scrolling_moves_the_rows: 20, 100, 3 => 23;
        scrolling_goes_back: 20, 100, -3 => 17;
        scrolling_ends_at_the_top: 2, 100, -3 => 0;
        scrolling_ends_with_the_last_row: 89, 100, 3 => 90;
        short_lists_do_not_scroll: 0, 10, 3 => 0;
        empty_lists_do_not_scroll: 0, 0, 3 => 0;
        // The selection was in the middle of the page there.
        rows_past_the_end_do_not_jump_back: 95, 100, 3 => 95;
        views_of_less_start_with_what_there_is: 50, 20, 0 => 19;
    }
}
