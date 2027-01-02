// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The sources and the playlist, to choose what the list shows.

use super::list::window;
use crate::tui::app::{App, Focus};
use crate::tui::theme::ColorScheme;
use crabsid_core::SourceState;
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

/// Cells for a name; more would push the mark out.
const NAME: usize = 11;
/// Lines before the sources, and between them and the playlist.
const HEADING: usize = 1;
const GAP: usize = 1;

pub fn draw_side(frame: &mut Frame, area: Rect, app: &App, sources: &[SourceState]) {
    let scheme = app.scheme();
    let is_focused = app.focus == Focus::Side;
    let cursor = app.source();
    let heading = Style::default().fg(scheme.title).bold();
    let mut lines = vec![Line::styled(" SOURCES", heading)];
    for (i, source) in sources.iter().enumerate() {
        let label = source_label(source);
        lines.push(row(label, cursor == Some(i), is_focused, scheme));
    }
    lines.push(Line::default());
    let count = app.session.playlist().len();
    let label = format!("Playlist ({count})");
    lines.push(row(label, cursor.is_none(), is_focused, scheme));

    let line = HEADING + cursor.unwrap_or(sources.len() + GAP);
    let height = usize::from(area.height);
    // Without a reason to move, the heading stays.
    let first = match lines.len() > height {
        true => window(Some(line), height).start.min(lines.len() - height),
        false => 0,
    };
    let lines: Vec<_> = lines.into_iter().skip(first).collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn row(label: String, is_selected: bool, is_focused: bool, scheme: &ColorScheme) -> Line<'static> {
    let mark = if is_selected && is_focused { ">" } else { " " };
    let style = match is_selected {
        true => super::highlight(scheme),
        false => Style::default().fg(scheme.text_primary),
    };
    Line::from(vec![Span::raw(mark), Span::raw(label)]).style(style)
}

/// A tick box with how it is going.
fn source_label(source: &SourceState) -> String {
    let tick = if source.is_ticked { 'x' } else { ' ' };
    let mark = match (source.is_loading, &source.note) {
        (true, _) => "\u{2026}",
        (false, Some(_)) => "!",
        (false, None) => "",
    };
    format!("[{tick}] {}{mark}", shortened(&source.name))
}

/// Names of folders may differ only in the number at the end, so that stays.
fn shortened(name: &str) -> String {
    const ELLIPSIS: char = '\u{2026}';
    const END: usize = 4;
    if Span::raw(name).width() <= NAME {
        return name.into();
    }
    let start = fitting(name.chars(), NAME - END - 1);
    let end = fitting(name.chars().rev(), END);
    let end = end.into_iter().rev();
    start.into_iter().chain([ELLIPSIS]).chain(end).collect()
}

/// The first of `text` that take no more than so many `cells`.
fn fitting(text: impl Iterator<Item = char>, cells: usize) -> Vec<char> {
    let mut left = cells;
    let fits = |ch: &char| {
        let width = Span::raw(ch.to_string()).width();
        let rest = left.checked_sub(width);
        left = rest.unwrap_or(0);
        rest.is_some()
    };
    text.take_while(fits).collect()
}

/// Explains the mark of a source.
pub fn news(source: &SourceState) -> Option<String> {
    let SourceState { name, note, .. } = source;
    match source.is_loading {
        true => Some(format!("{name}: loading")),
        false => note.as_ref().map(|note| format!("{name}: {note}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! source_tests {
        ($($name:ident: $source:expr, $is_ticked:expr, $is_loading:expr, $note:expr
            => $label:expr, $news:expr;)*) => {$(
            #[test]
            fn $name() {
                let note: Option<&str> = $note;
                let source = SourceState {
                    name: $source.into(),
                    is_ticked: $is_ticked,
                    is_loading: $is_loading,
                    note: note.map(Into::into),
                };
                let expected: Option<&str> = $news;
                assert_eq!(source_label(&source), $label);
                assert_eq!(news(&source).as_deref(), expected);
            }
        )*};
    }

    source_tests! {
        ticked_source: "HVSC", true, false, None => "[x] HVSC", None;
        source_on_its_way: "HVSC", true, true, Some("no answer")
            => "[x] HVSC\u{2026}", Some("HVSC: loading");
        source_with_a_problem: "HVSC", false, false, Some("no answer")
            => "[ ] HVSC!", Some("HVSC: no answer");
        long_name_keeps_its_end: "Commodore 64 Music 2", true, false, Some("gone")
            => "[x] Commod\u{2026}ic 2!", Some("Commodore 64 Music 2: gone");
        wide_name_leaves_room_for_the_mark:
            "\u{97f3}\u{697d}\u{97f3}\u{697d}\u{97f3}\u{697d}", true, false, Some("gone")
            => "[x] \u{97f3}\u{697d}\u{97f3}\u{2026}\u{97f3}\u{697d}!",
            Some("\u{97f3}\u{697d}\u{97f3}\u{697d}\u{97f3}\u{697d}: gone");
    }
}
