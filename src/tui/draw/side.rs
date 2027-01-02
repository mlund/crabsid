// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The sources to choose from.

use super::BORDERS;
use super::list::ListPanel;
use crate::tui::app::{App, BrowserFocus};
use crabsid_core::{Kind, Row, SourceState};
use ratatui::{Frame, layout::Rect};

/// Enough for all of them, unless there are very many.
pub fn sources_height(count: usize) -> u16 {
    const MOST: usize = 6;
    u16::try_from(count.min(MOST)).unwrap_or(0) + BORDERS
}

pub fn draw_sources(frame: &mut Frame, area: Rect, app: &App, sources: &[SourceState]) {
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

#[cfg(test)]
mod tests {
    use super::super::list::label;
    use super::*;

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
}
