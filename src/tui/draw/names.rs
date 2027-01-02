// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The columns of names above the list, to narrow it by.

use super::areas::{Areas, GAP, MARK, cut_top};
use super::list::window;
use super::search::count;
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
use std::iter;

pub fn draw_names(frame: &mut Frame, areas: &Areas, app: &App) {
    if areas.names.is_empty() {
        return;
    }
    for (facet, area) in Facet::ALL.into_iter().zip(areas.names()) {
        draw_column(frame, area, app, facet);
    }
}

/// Tells in the line below the list what leaves out the rest.
pub fn draw_filters(frame: &mut Frame, areas: &Areas, app: &App) {
    let filters = app.filters();
    if filters.is_empty() {
        return;
    }
    let names = filters.into_iter();
    let names = names.map(|(facet, name)| format!("{}: {}", title(facet), label(name)));
    let parts = iter::once(count(&app.session.view())).chain(names);
    let text = parts.collect::<Vec<_>>().join(" \u{b7} ");
    let line = areas.above_footer.intersection(Rect {
        x: areas.list.x + GAP,
        ..areas.above_footer
    });
    let text = shortened(
        &text,
        usize::from(line.width.saturating_sub(GAP + GAP + GAP)),
    );
    let style = Style::default().fg(app.scheme().accent);
    let text = Line::styled(format!(" {text} "), style);
    let width = u16::try_from(text.width()).unwrap_or(line.width);
    frame.render_widget(
        text,
        Rect {
            width: width.min(line.width),
            ..line
        },
    );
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
