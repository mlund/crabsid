// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The columns of names above the list, to narrow it by.

use super::areas::{GAP, MARK, cut_left, cut_top};
use super::list::window;
use super::shortened;
use crate::tui::app::{App, Focus};
use crabsid_core::{Facet, Name};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

pub fn draw_names(frame: &mut Frame, area: Rect, app: &App) {
    for facet in Facet::ALL {
        draw_column(frame, column(area, facet), app, facet);
    }
}

/// The part of the `area` for the names of `facet`.
pub fn column(area: Rect, facet: Facet) -> Rect {
    let size = |it: usize| u16::try_from(it).unwrap_or(1);
    let width = area.width / size(Facet::ALL.len());
    let mut rest = area;
    cut_left(&mut rest, width * size(facet as usize));
    cut_left(&mut rest, width)
}

/// The names of one `facet`, or only its heading until they are here.
fn draw_column(frame: &mut Frame, area: Rect, app: &App, facet: Facet) {
    let scheme = app.scheme();
    let mut area = area;
    let heading = cut_top(&mut area, 1);
    let view = app.session.facet(facet);
    let text = match view {
        Some(view) => {
            // Neither all nor none is a name.
            let first = app.session.names(facet, 0..2);
            let others = first.iter().filter(|it| !matches!(it, Name::Known(_)));
            format!("  {} ({})", title(facet), view.len - others.count())
        }
        None => format!("  {}", title(facet)),
    };
    let style = Style::default().fg(scheme.text_secondary).bold();
    frame.render_widget(Line::styled(text, style), heading);

    let Some(view) = view else { return };
    let rows = window(Some(view.selected), area.height.into());
    let first = rows.start;
    let is_focused = app.focus == Focus::Names(facet);
    let names = app.session.names(facet, rows).into_iter().enumerate();
    let width = usize::from(area.width.saturating_sub(MARK + GAP + GAP));
    let lines = names.map(|(i, name)| {
        let is_picked = first + i == view.selected;
        let mark = if is_picked && is_focused { "> " } else { "  " };
        let style = match is_picked {
            true => super::highlight(scheme),
            false => Style::default().fg(scheme.text_primary),
        };
        let label = shortened(&label(name), width);
        Line::from(vec![Span::raw(mark), Span::raw(label)]).style(style)
    });
    let lines: Vec<_> = lines.collect();
    frame.render_widget(Paragraph::new(lines), area);
}

const fn title(facet: Facet) -> &'static str {
    match facet {
        Facet::Format => "Format",
        Facet::Author => "Author",
        Facet::Album => "Album",
    }
}

fn label(name: Name) -> String {
    match name {
        Name::All => "All".into(),
        Name::Unknown => "(none)".into(),
        Name::Known(name) => name,
    }
}
