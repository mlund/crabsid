// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Keyboard input handling.

use crossterm::event::KeyCode;
use std::io;

use super::app::{App, Focus, Popup};

pub enum KeyHandled {
    Consumed(Option<io::Result<()>>),
    PassThrough,
}

/// Processes key input, returning Some to exit the app.
pub fn handle_key(app: &mut App, key: KeyCode) -> Option<io::Result<()>> {
    app.let_go();
    app.clicked = None;
    match handle_popups(app, key) {
        KeyHandled::Consumed(res) => return res,
        KeyHandled::PassThrough => {}
    }

    if let (Focus::Names(_), KeyCode::Char(letter)) = (app.focus, key)
        && letter.is_alphanumeric()
    {
        app.type_name(letter);
        return None;
    }

    match key {
        KeyCode::Char('q') => app.request_quit(),
        KeyCode::Esc => app.cancel(),
        KeyCode::Char(' ') => app.session.toggle_pause(),
        KeyCode::Char('s') => app.session.cycle_hardware(),
        KeyCode::Char('c') => app.open_color_picker(),
        KeyCode::Char('v') => app.next_visual(),
        KeyCode::Char('b') => app.toggle_columns(),
        KeyCode::Char('m') => app.toggle_mouse(),
        KeyCode::Char('h' | '?') => app.show_help(),
        KeyCode::Char('r') => app.refresh_collections(),
        KeyCode::Tab => app.switch_focus(),
        KeyCode::BackTab => app.switch_focus_back(),
        KeyCode::Char('/') => app.start_search(),
        KeyCode::Char('x') => app.toggle_source(),
        KeyCode::Char('o') => app.sort_by_next_column(),
        KeyCode::Char('O') => app.reverse_order(),

        KeyCode::Char(c @ '1'..='9') => app.goto_song((c as u16) - ('0' as u16)),
        KeyCode::Char('+' | 'n') => app.next_song(),
        KeyCode::Char('-' | 'p') => app.prev_song(),

        KeyCode::Up | KeyCode::Char('k') => app.browser_prev(),
        KeyCode::Down | KeyCode::Char('j') => app.browser_next(),
        KeyCode::Char('*') => app.clear_filters(),
        KeyCode::Home => app.clear_column(),
        KeyCode::PageUp => app.page_up(),
        KeyCode::PageDown => app.page_down(),
        KeyCode::Left if app.focus == Focus::List => app.browser_back(),
        KeyCode::Left => app.move_sideways(-1),
        KeyCode::Right => app.move_sideways(1),
        KeyCode::Enter => app.load_selected(),
        KeyCode::Char('a') => app.add_current_to_playlist(),
        KeyCode::Backspace => handle_backspace(app),

        _ => {}
    }
    None
}

fn handle_popups(app: &mut App, key: KeyCode) -> KeyHandled {
    match app.popup {
        Popup::Search(_) => KeyHandled::Consumed(handle_search_popup(app, key)),
        Popup::SaveConfirm => KeyHandled::Consumed(handle_save_confirm(app, key)),
        Popup::Quit => KeyHandled::Consumed(handle_quit(app, key)),
        Popup::Help | Popup::Error(_) => {
            app.close_popup();
            KeyHandled::Consumed(None)
        }
        Popup::ColorScheme => KeyHandled::Consumed(handle_color_scheme_popup(app, key)),
        Popup::None => KeyHandled::PassThrough,
    }
}

fn handle_search_popup(app: &mut App, key: KeyCode) -> Option<io::Result<()>> {
    match (key, &mut app.popup) {
        (KeyCode::Esc, _) => app.close_popup(),
        (KeyCode::Enter, _) => app.finish_search(),
        (KeyCode::Backspace, Popup::Search(query)) => {
            query.pop();
        }
        (KeyCode::Char(ch), Popup::Search(query)) => query.push(ch),
        _ => {}
    }
    None
}

fn handle_color_scheme_popup(app: &mut App, key: KeyCode) -> Option<io::Result<()>> {
    match key {
        KeyCode::Esc | KeyCode::Enter | KeyCode::Char('c') => app.popup = Popup::None,
        KeyCode::Up | KeyCode::Char('k') => app.prev_color_scheme(),
        KeyCode::Down | KeyCode::Char('j') => app.next_color_scheme(),
        _ => {}
    }
    None
}

fn handle_save_confirm(app: &mut App, key: KeyCode) -> Option<io::Result<()>> {
    match key {
        KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
            app.save_playlist();
            Some(Ok(()))
        }
        KeyCode::Char('n' | 'N') => Some(Ok(())),
        _ => {
            app.close_popup();
            None
        }
    }
}

fn handle_quit(app: &mut App, key: KeyCode) -> Option<io::Result<()>> {
    app.close_popup();
    matches!(key, KeyCode::Char('y' | 'Y') | KeyCode::Enter).then_some(Ok(()))
}

fn handle_backspace(app: &mut App) {
    if app.is_playlist() {
        app.remove_from_playlist();
    } else {
        app.browser_back();
    }
}
