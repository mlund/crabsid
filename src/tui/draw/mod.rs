// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Everything on the screen.

mod list;
mod player;
mod popups;
mod side;
mod visual;

use super::app::App;
#[cfg(test)]
pub use list::order_name;
use list::{draw_browser, draw_playlist_browser};
use player::draw_header;
use popups::{draw_footer, draw_popup};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::Style,
    widgets::Block,
};
use side::{draw_sources, sources_height};
use visual::{draw_voice_scopes, draw_vu_meters};

/// Above and below a panel.
const BORDERS: u16 = 2;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let full_area = frame.area();
    let scheme = app.scheme();

    frame.render_widget(
        Block::default().style(Style::default().bg(scheme.background)),
        full_area,
    );

    let [browser_area, player_area] =
        Layout::horizontal([Constraint::Length(32), Constraint::Min(60)]).areas(full_area);

    let sources = app.session.sources();
    let [playlist_area, sources_area, browser_area] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(sources_height(sources.len())),
        Constraint::Fill(1),
    ])
    .areas(browser_area);

    draw_playlist_browser(frame, playlist_area, app);
    draw_sources(frame, sources_area, app, &sources);
    draw_browser(frame, browser_area, app, &sources);

    let [header_area, main_area, footer_area] = Layout::vertical([
        Constraint::Length(6),
        Constraint::Min(10),
        Constraint::Length(1),
    ])
    .areas(player_area);

    let [vu_area, scope_area] =
        Layout::horizontal([Constraint::Length(40), Constraint::Min(30)]).areas(main_area);

    draw_header(frame, header_area, app);
    draw_vu_meters(frame, vu_area, app);
    draw_voice_scopes(frame, scope_area, app);
    draw_footer(frame, footer_area, app);
    draw_popup(frame, app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::TuiConfig;
    use crate::tui::app::BrowserFocus;
    use crabsid_core::testing::{First, Shelf, session, wait_until};
    use crabsid_core::{Column, Order, Playlist};
    use ratatui::{Terminal, backend::TestBackend};

    /// The screen of an app in a source, with both panels sorted by author.
    fn sorted_screen() -> String {
        const TUNES: [&str; 3] = ["0 one by Zed", "0 two by Ann", "0 three"];
        let mut playlist = Playlist::default();
        for tune in TUNES {
            playlist.add(&format!("Shelf://{tune}"), None);
        }
        let shelf = Shelf::with_index("Shelf", &TUNES);
        let mut app = App::new(TuiConfig {
            session: session(playlist, vec![shelf], First::Idle),
            color_scheme: 0,
        });
        let order = Some(Order {
            by: Column::Author,
            is_reversed: false,
        });
        app.session.sort(order);
        app.session.sort_playlist(order);
        wait_until(|| {
            app.update();
            let first = app.session.rows(0..1);
            first.iter().any(|row| row.title.contains("Ann"))
        });
        screen(&mut app)
    }

    fn screen(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn panels_show_their_rows_in_order() {
        let screen = sorted_screen();
        let panel = |line: &str| line.chars().skip(1).take(32).collect::<String>();
        let lines: Vec<_> = screen.lines().map(panel).collect();
        for top in [1, 13] {
            assert!(lines[top].contains("0 two by Ann* - Ann"), "{screen}");
            assert!(lines[top + 1].contains("0 one by Zed* - Zed"), "{screen}");
            assert!(lines[top + 2].contains("0 three*"), "{screen}");
        }
        let orders = lines.iter().filter(|it| it.ends_with(" by author ┘"));
        assert_eq!(orders.count(), 2, "{screen}");
        assert!(screen.contains("[x] Shelf"), "{screen}");
    }

    #[test]
    fn rows_name_their_source_only_among_several() {
        let shelves = ["One", "Two"].map(|name| Shelf::with_index(name, &["0 a by Ann"]));
        let mut app = App::new(TuiConfig {
            session: session(Playlist::default(), shelves.into(), First::Idle),
            color_scheme: 0,
        });
        for (is_ticked, more) in [(true, "One"), (false, "Ann")] {
            app.session.tick(1, is_ticked);
            wait_until(|| {
                app.update();
                let rows = app.session.rows(0..9);
                rows.len() == 1 + usize::from(is_ticked) && rows[0].title.contains('*')
            });
            let screen = screen(&mut app);
            assert!(
                screen.contains(&format!("0 a by Ann* - {more}")),
                "{screen}"
            );
        }
        assert!(screen(&mut app).contains("  [ ] Two"));
        app.browser_focus = BrowserFocus::Sources;
        app.browser_next();
        assert!(screen(&mut app).contains("> [ ] Two"));
    }
}
