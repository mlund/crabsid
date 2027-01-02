// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The search field.

use super::draw_tail;
use crate::tui::app::{App, Popup};
use crabsid_core::{SourceState, View};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
};

/// Shows what is typed, or else what was found if that is on screen, or else what there is to search.
pub fn draw_search(frame: &mut Frame, area: Rect, app: &App, sources: &[SourceState]) {
    let scheme = app.scheme();
    let accent = Style::default().fg(scheme.accent);
    let quiet = Style::default().fg(scheme.text_secondary);
    if let Popup::Search(query) = &app.popup {
        let typed = vec![
            Span::styled(" / ", accent),
            Span::styled(query.as_str(), Style::default().fg(scheme.text_primary)),
            Span::styled("_", accent),
        ];
        draw_tail(frame, area, Line::from(typed));
        return;
    }
    let Some(query) = app.query() else {
        let hint = format!(" / {}", scope(sources));
        frame.render_widget(Line::styled(hint, quiet), area);
        return;
    };
    let query = Line::from(vec![
        Span::styled(" / ", accent),
        Span::styled(query, Style::default().fg(scheme.text_primary)),
    ]);
    frame.render_widget(query, area);
    let found = Span::styled(format!("  {} found ", count(&app.session.view())), quiet);
    frame.render_widget(Line::from(found).right_aligned(), area);
}

/// How many tunes there are, and of how many if some are left out.
pub fn count(view: &View) -> String {
    match view.len == view.total {
        true => view.len.to_string(),
        false => format!("{} of {}", view.len, view.total),
    }
}

/// What a search would cover.
fn scope(sources: &[SourceState]) -> String {
    let ticked = sources.iter().filter(|it| it.is_ticked);
    let ticked: Vec<_> = ticked.map(|it| it.name.as_str()).collect();
    match ticked[..] {
        [] => "Tick a source to search".into(),
        [only] => format!("Search {only}"),
        _ if ticked.len() == sources.len() => "Search all sources".into(),
        _ => format!("Search {}", ticked.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! scope_tests {
        ($($name:ident: $ticks:expr => $scope:expr;)*) => {$(
            #[test]
            fn $name() {
                let sources = ["A", "B", "C"].into_iter().zip($ticks);
                let sources: Vec<_> = sources.map(|(name, is_ticked)| SourceState {
                    name: name.into(),
                    is_ticked,
                    is_loading: false,
                    note: None,
                }).collect();
                assert_eq!(scope(&sources), $scope);
            }
        )*};
    }

    #[test]
    fn only_source_is_named() {
        let source = SourceState {
            name: "A".into(),
            is_ticked: true,
            is_loading: false,
            note: None,
        };
        assert_eq!(scope(&[source]), "Search A");
    }

    scope_tests! {
        nothing_to_search: [false; 3] => "Tick a source to search";
        one_to_search: [false, true, false] => "Search B";
        some_to_search: [true, false, true] => "Search A, C";
        all_to_search: [true; 3] => "Search all sources";
    }
}
