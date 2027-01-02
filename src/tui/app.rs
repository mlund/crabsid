// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Application state and logic.

use crabsid_core::{Column, Facet, Name, Order, Session};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

use super::TuiConfig;
use super::mouse::Click;
use super::screen::{Screen, View};
use super::theme::{ColorScheme, SCHEMES};
use super::widgets::{VoiceScopes, VuMeter};

/// Where the keys go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The sources and the playlist.
    Side,
    /// One of the columns of names above the list.
    Names(Facet),
    /// What is in the one selected there.
    List,
}

/// Where a panel was scrolled to.
struct Held {
    panel: Focus,
    /// What the list has, as another list starts at its own selection.
    title: String,
    at: Place,
}

/// What stays where it is while the rows around it change.
#[derive(Clone, Copy)]
enum Place {
    /// The first row, as the user looks at something else than the selection.
    First(usize),
    /// The selection, so many rows further down. It moves as lists load and music plays.
    Selected(usize),
}

/// The start of a name, as typed so far.
struct Typed {
    text: String,
    at: Instant,
}

/// After this, typing starts another name.
const PAUSE: Duration = Duration::from_secs(1);

/// What to see of the voices.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visual {
    #[default]
    Scopes,
    Vu,
    Off,
}

impl Visual {
    const fn next(self) -> Self {
        match self {
            Self::Scopes => Self::Vu,
            Self::Vu => Self::Off,
            Self::Off => Self::Scopes,
        }
    }
}

/// Popup dialog state.
#[derive(Debug, Clone)]
pub enum Popup {
    None,
    Help,
    Error(String),
    SaveConfirm,
    /// Asks whether to quit.
    Quit,
    /// Asks what to search for; holds what has been typed.
    Search(String),
    ColorScheme,
}

/// The columns from left to right, which is also the order to sort by them.
pub const COLUMNS: [Column; 6] = [
    Column::Album,
    Column::Author,
    Column::Title,
    Column::Format,
    Column::Length,
    Column::Source,
];

/// Voices drawn before the first tune says how many it has.
const IDLE_VOICES: usize = 3;

/// TUI application state: what the user sees and where the user is. The session
/// does the rest.
pub struct App {
    pub session: Session,
    pub vu_meter: VuMeter,
    pub voice_scopes: VoiceScopes,
    pub visual: Visual,
    /// Whether the user wants the columns of names.
    pub columns: bool,
    /// Whether clicks are for us, and not the terminal.
    pub mouse: bool,
    pub screen: Screen,
    /// The others have their selection in the middle.
    held: Vec<Held>,
    pub clicked: Option<Click>,
    pub focus: Focus,
    /// The column of names that was last in use.
    facet: Facet,
    typed: Option<Typed>,
    /// Whether to tell if there is no room for the columns.
    is_asked_for_columns: bool,
    /// The selected source, or the playlist, which comes after them. The list shows what
    /// it is on.
    side: usize,
    pub popup: Popup,
    pub color_scheme: usize,
}

impl App {
    pub fn new(config: TuiConfig) -> Self {
        let session = config.session;
        let side = match session.playlist().is_empty() {
            true => 0,
            false => session.sources().len(),
        };
        let mut app = Self {
            vu_meter: VuMeter::with_voice_count(IDLE_VOICES),
            voice_scopes: VoiceScopes::with_voice_count(IDLE_VOICES),
            session,
            visual: config.visual,
            columns: config.columns,
            mouse: config.mouse,
            screen: Screen::default(),
            held: vec![],
            clicked: None,
            focus: Focus::List,
            facet: Facet::Format,
            typed: None,
            is_asked_for_columns: false,
            side,
            popup: Popup::None,
            color_scheme: config.color_scheme.min(SCHEMES.len().saturating_sub(1)),
        };
        // The playlist would hide them.
        if app.columns {
            app.leave_playlist();
        }
        app
    }

    pub fn scheme(&self) -> &ColorScheme {
        &SCHEMES[self.color_scheme]
    }

    pub fn update(&mut self) {
        let update = self.session.update();
        self.vu_meter.update(&update.voices);
        self.voice_scopes.update(&update.voices);
        self.leave_hidden_names();
        self.show_notice();
    }

    /// Keys must not go to columns that are not on screen.
    fn leave_hidden_names(&mut self) {
        if matches!(self.focus, Focus::Names(_)) && !self.shows_names() {
            self.focus = Focus::List;
        }
    }

    /// Takes in how many names fit on screen. What the user cannot see leaves nothing out.
    pub fn make_room(&mut self, names: usize) {
        let has_room = names > 0;
        self.screen.names = names;
        self.session.show_facets(has_room);
        // The next key may come before the next update.
        self.leave_hidden_names();
        let is_asked = std::mem::take(&mut self.is_asked_for_columns);
        if is_asked && self.columns && !has_room {
            self.popup = Popup::Error("The window is too small for the columns.".into());
        }
    }

    /// Whether there are columns of names where the user is. The playlist and folders have
    /// none.
    pub fn shows_names(&self) -> bool {
        let view = self.session.view();
        let has_any = view.is_top || view.query.is_some();
        self.columns && self.screen.names > 0 && has_any && !self.is_playlist()
    }

    /// Shows or hides the columns. The playlist has none, so from there it always leads to
    /// them.
    pub fn toggle_columns(&mut self) {
        self.columns = self.is_playlist() || !self.columns;
        self.is_asked_for_columns = true;
        self.leave_playlist();
    }

    /// Shows the sources in the list, if it has the playlist.
    fn leave_playlist(&mut self) {
        if self.is_playlist() {
            let sources = self.session.sources();
            let ticked = sources.iter().position(|source| source.is_ticked);
            self.side = ticked.unwrap_or(0);
        }
    }

    /// The column of names beside this one, if there is any.
    pub fn move_sideways(&mut self, steps: isize) {
        let Focus::Names(facet) = self.focus else {
            return;
        };
        let next = (facet as usize).checked_add_signed(steps);
        if let Some(facet) = next.and_then(|it| Facet::ALL.get(it)) {
            self.focus_names(*facet);
        }
    }

    fn focus_names(&mut self, facet: Facet) {
        self.facet = facet;
        self.focus = Focus::Names(facet);
        self.typed = None;
    }

    /// Goes to the first name that starts with what was typed without a pause.
    pub fn type_name(&mut self, letter: char) {
        let Focus::Names(facet) = self.focus else {
            return;
        };
        let typed = self.typed.take().filter(|it| it.at.elapsed() < PAUSE);
        let mut text = typed.map_or_else(String::new, |it| it.text);
        text.push(letter);
        self.session.jump(facet, &text);
        self.typed = Some(Typed {
            text,
            at: Instant::now(),
        });
    }

    /// Shows the next problem, which never takes the place of an open popup.
    fn show_notice(&mut self) {
        if matches!(self.popup, Popup::None)
            && let Some(message) = self.session.take_notice()
        {
            self.popup = Popup::Error(message);
        }
    }

    pub fn next_song(&mut self) {
        self.goto_song(self.session.info().subsong.saturating_add(1));
    }

    pub fn prev_song(&mut self) {
        self.goto_song(self.session.info().subsong.saturating_sub(1));
    }

    /// Restarts at `song`; does nothing if the tune has no such subsong.
    pub fn goto_song(&mut self, song: u16) {
        self.session.play_song(song);
        self.show_notice();
    }

    pub fn next_visual(&mut self) {
        self.visual = self.visual.next();
    }

    /// From the side to the names, if there are any, and the list.
    pub fn switch_focus(&mut self) {
        match self.focus {
            Focus::Side if self.shows_names() => self.focus_names(self.facet),
            Focus::Side | Focus::Names(_) => self.focus = Focus::List,
            Focus::List => self.focus = Focus::Side,
        }
    }

    /// As [`switch_focus`](Self::switch_focus), the other way around.
    pub fn switch_focus_back(&mut self) {
        match self.focus {
            Focus::List if self.shows_names() => self.focus_names(self.facet),
            Focus::List | Focus::Names(_) => self.focus = Focus::Side,
            Focus::Side => self.focus = Focus::List,
        }
    }

    /// Which of the sources the side cursor is on, unless that is the playlist.
    pub fn source(&self) -> Option<usize> {
        (self.side < self.session.sources().len()).then_some(self.side)
    }

    /// Whether the list shows the playlist, and not the sources.
    pub fn is_playlist(&self) -> bool {
        self.source().is_none()
    }

    /// The selected row of what is in use.
    fn row(&self) -> usize {
        let row = match self.focus {
            Focus::Side => Some(self.side),
            Focus::Names(facet) => self.session.facet(facet).map(|it| it.selected),
            Focus::List if self.is_playlist() => self.session.selected_entry(),
            Focus::List => self.session.view().selected,
        };
        row.unwrap_or(0)
    }

    fn select(&mut self, row: usize) {
        match self.focus {
            Focus::Side => self.side = row.min(self.session.sources().len()),
            Focus::Names(facet) => self.session.pick(facet, row),
            Focus::List if self.is_playlist() => self.session.select_entry(row),
            Focus::List => self.session.select(row),
        }
    }

    /// The rows of `panel` to draw, where it was scrolled to, or around its selection.
    pub fn view(&self, panel: Focus, selected: Option<usize>, page: usize, len: usize) -> View {
        match (self.held(panel), selected) {
            (Some(Place::First(first)), _) => View::from(first, page, len),
            (Some(Place::Selected(below)), Some(row)) => {
                let below = below.min(page.saturating_sub(1));
                View::from(row.saturating_sub(below), page, len)
            }
            _ => View::around(selected, page, len),
        }
    }

    fn held(&self, panel: Focus) -> Option<Place> {
        let held = self.held.iter().find(|it| it.panel == panel)?;
        // The sources are the same beside any list.
        let is_same = panel == Focus::Side || held.title == self.session.view().title;
        is_same.then_some(held.at)
    }

    fn hold(&mut self, panel: Focus, at: Place) {
        let title = self.session.view().title;
        self.held.retain(|it| it.panel != panel);
        self.held.push(Held { panel, title, at });
    }

    /// Goes back to the selections, where the keys are.
    pub fn let_go(&mut self) {
        self.held.clear();
    }

    /// Moves the rows of `panel`, but not its selection.
    pub fn scroll(&mut self, panel: Focus, rows: isize) {
        if let Some(view) = self.screen.view(panel) {
            let first = match self.held(panel) {
                Some(Place::First(first)) => first,
                _ => view.first,
            };
            let view = View::from(first, view.page, view.len).scrolled(rows);
            self.hold(panel, Place::First(view.first));
        }
    }

    /// Selects a row that is on screen, which stays where it is.
    pub fn select_in(&mut self, panel: Focus, row: usize) {
        // Any other selection changes what is in the panels after it.
        if panel != Focus::List {
            self.let_go();
        }
        if let Some(view) = self.screen.view(panel) {
            let at = match panel {
                // Sources stay where they are, and have a heading among their rows.
                Focus::Side => Place::First(view.first),
                _ => Place::Selected(row.saturating_sub(view.first)),
            };
            self.hold(panel, at);
        }
        self.go_to(panel);
        self.select(row);
    }

    pub fn go_to(&mut self, panel: Focus) {
        match panel {
            Focus::Names(facet) => self.focus_names(facet),
            Focus::Side | Focus::List => self.focus = panel,
        }
    }

    /// What is in a row, as lists may change between two clicks.
    pub fn name_in(&self, panel: Focus, row: usize) -> Option<String> {
        let rows = row..row + 1;
        match panel {
            Focus::Side => None,
            Focus::Names(facet) => match self.session.names(facet, rows).pop() {
                Some(Name::Known(name)) => Some(name),
                _ => None,
            },
            Focus::List if self.is_playlist() => None,
            Focus::List => self.session.rows(rows).pop().map(|it| it.title),
        }
    }

    /// Ticks a source or not, with its box still under the pointer.
    pub fn toggle_in(&mut self, source: usize) {
        self.toggle(source);
        if let Some(view) = self.screen.view(Focus::Side) {
            self.hold(Focus::Side, Place::First(view.first));
        }
    }

    pub fn is_on(&self, panel: Focus, row: usize) -> bool {
        self.focus == panel && self.row() == row
    }

    /// Back to all in the column of `facet`.
    pub fn show_all(&mut self, facet: Facet) {
        self.let_go();
        self.focus_names(facet);
        self.clear_column();
    }

    pub fn browser_next(&mut self) {
        self.select(self.row() + 1);
    }

    pub fn browser_prev(&mut self) {
        self.select(self.row().saturating_sub(1));
    }

    pub fn page_down(&mut self) {
        self.select(self.row() + self.page());
    }

    pub fn page_up(&mut self) {
        self.select(self.row().saturating_sub(self.page()));
    }

    fn page(&self) -> usize {
        let rows = match self.focus {
            Focus::Names(_) => self.screen.names,
            Focus::Side | Focus::List => self.screen.list,
        };
        rows.max(1)
    }

    /// After the last column comes the order that things have by themselves.
    pub fn sort_by_next_column(&mut self) {
        let next = match self.order() {
            None => COLUMNS.first(),
            Some(order) => {
                let mut rest = COLUMNS.iter().skip_while(|it| **it != order.by);
                rest.nth(1)
            }
        };
        let is_reversed = false;
        self.sort(next.map(|&by| Order { by, is_reversed }));
    }

    /// Sorts by `column`, then the other way around, and then not at all.
    pub fn sort_by(&mut self, column: Column) {
        let order = |is_reversed| Order {
            by: column,
            is_reversed,
        };
        let next = match self.order().filter(|it| it.by == column) {
            None => Some(order(false)),
            Some(Order {
                is_reversed: false, ..
            }) => Some(order(true)),
            Some(_) => None,
        };
        self.let_go();
        self.sort(next);
    }

    pub fn reverse_order(&mut self) {
        let reversed = |order: Order| Order {
            is_reversed: !order.is_reversed,
            ..order
        };
        self.sort(self.order().map(reversed));
    }

    /// That of the list, wherever the user is.
    fn order(&self) -> Option<Order> {
        match self.is_playlist() {
            true => self.session.playlist_order(),
            false => self.session.view().order,
        }
    }

    fn sort(&mut self, order: Option<Order>) {
        match self.is_playlist() {
            true => self.session.sort_playlist(order),
            false => self.session.sort(order),
        }
    }

    pub fn browser_back(&mut self) {
        if self.focus == Focus::List && !self.is_playlist() {
            self.session.go_back();
        }
    }

    /// Stops the loading, if there is any, or else closes the search on screen.
    pub fn cancel(&mut self) {
        if !self.session.cancel() && !self.is_playlist() {
            self.session.close_search();
        }
    }

    pub fn load_selected(&mut self) {
        match (self.focus, self.source()) {
            (Focus::List, None) => self.session.play_entry(self.row()),
            (Focus::List, Some(_)) => self.session.open_selected(),
            (Focus::Names(_), _) => self.focus = Focus::List,
            (Focus::Side, source) => {
                if let Some(source) = source {
                    self.session.tick_only(source);
                }
                self.focus = Focus::List;
            }
        }
    }

    /// Browses and searches the selected source, or leaves it out.
    pub fn toggle_source(&mut self) {
        if self.focus == Focus::Side {
            self.toggle(self.side);
        }
    }

    /// Ticks a source, or not any more, wherever the user is.
    pub fn toggle(&mut self, source: usize) {
        if let Some(state) = self.session.sources().get(source) {
            self.let_go();
            self.session.tick(source, !state.is_ticked);
        }
    }

    pub const fn toggle_mouse(&mut self) {
        self.mouse = !self.mouse;
    }

    pub fn add_current_to_playlist(&mut self) {
        self.session.add_current();
    }

    pub fn remove_from_playlist(&mut self) {
        if self.focus == Focus::List && self.is_playlist() {
            self.session.remove_entry(self.row());
        }
    }

    pub fn save_playlist(&mut self) {
        if let Err(e) = self.session.save_playlist() {
            eprintln!("Failed to save playlist: {e}");
        }
    }

    /// Renews the collections' indexes, such as titles and song lengths.
    pub fn refresh_collections(&mut self) {
        self.session.refresh();
    }

    /// Starts with the search on screen, to change it.
    pub fn start_search(&mut self) {
        self.popup = Popup::Search(self.query().unwrap_or_default());
    }

    /// What was searched for, if the results are on screen. Out of sight, they would seem
    /// to be about the playlist.
    pub fn query(&self) -> Option<String> {
        self.session.view().query.filter(|_| !self.is_playlist())
    }

    /// What is picked and in force, where the user can see it.
    pub fn filters(&self) -> Vec<(Facet, Name)> {
        if !self.shows_names() {
            return vec![];
        }
        let picked = |facet| {
            let row = self.session.facet(facet)?.selected;
            let name = self.session.names(facet, row..row + 1).pop()?;
            (name != Name::All).then_some((facet, name))
        };
        Facet::ALL.into_iter().filter_map(picked).collect()
    }

    pub fn clear_filters(&mut self) {
        if self.shows_names() {
            self.session.pick_all();
        }
    }

    /// Back to all in the column in use.
    pub fn clear_column(&mut self) {
        if let Focus::Names(facet) = self.focus {
            self.session.pick(facet, 0);
        }
    }

    /// Searches for what was typed, and goes to what comes of it.
    pub fn finish_search(&mut self) {
        let Popup::Search(query) = std::mem::replace(&mut self.popup, Popup::None) else {
            return;
        };
        if query.is_empty() {
            if self.query().is_some() {
                self.session.close_search();
            }
            return;
        }
        self.session.search(&query);
        self.leave_playlist();
        self.focus = Focus::List;
    }

    // Color scheme methods
    pub fn open_color_picker(&mut self) {
        self.popup = Popup::ColorScheme;
    }

    pub fn next_color_scheme(&mut self) {
        self.color_scheme = (self.color_scheme + 1) % SCHEMES.len();
    }

    pub fn prev_color_scheme(&mut self) {
        self.color_scheme = self
            .color_scheme
            .checked_sub(1)
            .unwrap_or(SCHEMES.len() - 1);
    }

    // Popup methods
    pub fn show_help(&mut self) {
        self.popup = Popup::Help;
    }

    pub fn close_popup(&mut self) {
        if matches!(self.popup, Popup::Error(_)) {
            self.session.dismiss_notice();
        }
        self.popup = Popup::None;
    }

    /// Asks first, as one letter too many must not end the music.
    pub fn request_quit(&mut self) {
        self.popup = match self.session.is_modified() {
            true => Popup::SaveConfirm,
            false => Popup::Quit,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::super::draw::order_name;
    use super::super::input::handle_key;
    use super::*;
    use crabsid_core::testing::{
        CRASHES, Collection, ENDS, ENDS_TWICE, FALLBACK, First, Gate, STEADY, Shelf, WILL_NOT_OPEN,
        session, wait_until,
    };
    use crabsid_core::{Playlist, SourceState};
    use crossterm::event::KeyCode;
    use std::time::Duration;

    /// An app playing the first of `kinds`, with one playlist entry for each.
    /// `name` keeps tests running at the same time out of each other's files.
    fn app_playing(name: &str, kinds: &[u8]) -> App {
        let mut app = App::new(config(playlist_of(name, kinds), vec![]));
        app.load_selected();
        settle(&mut app);
        app
    }

    /// An app that starts with its playlist.
    fn app_starting(name: &str, kinds: &[u8], subsong: Option<u16>) -> App {
        let playlist = playlist_of(name, kinds);
        let mut app = App::new(starting(playlist, vec![], First::Playlist(subsong)));
        app.update();
        settle(&mut app);
        app
    }

    fn playlist_of(name: &str, kinds: &[u8]) -> Playlist {
        let dir = std::env::temp_dir().join(format!("crabsid-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut playlist = Playlist::default();
        for (i, kind) in kinds.iter().enumerate() {
            let path = dir.join(i.to_string());
            std::fs::write(&path, [*kind]).unwrap();
            playlist.add(path.to_str().unwrap(), None);
        }
        playlist
    }

    fn config(playlist: Playlist, shelves: Vec<Box<dyn Collection>>) -> TuiConfig {
        starting(playlist, shelves, First::Idle)
    }

    fn starting(playlist: Playlist, shelves: Vec<Box<dyn Collection>>, start: First) -> TuiConfig {
        TuiConfig {
            session: session(playlist, shelves, start),
            color_scheme: 0,
            visual: Visual::Vu,
            columns: false,
            mouse: true,
        }
    }

    /// An app in a collection with `tunes`, named after what they make the engine
    /// do. The other collection cannot be searched.
    fn app_browsing(tunes: &[&'static str]) -> App {
        let shelves = vec![
            Shelf::with_index("Shelf", tunes),
            Shelf::plain("Plain", &["0"]),
        ];
        let mut app = app_with_index(shelves);
        app.session.tick_only(0);
        app
    }

    /// An app whose collections are ready, with one of them having an index.
    fn app_with_index(shelves: Vec<Box<dyn Collection>>) -> App {
        let mut app = App::new(config(Playlist::default(), shelves));
        let is_loading = |it: &SourceState| it.is_loading;
        update_until(&mut app, |app| {
            !app.session.sources().iter().any(is_loading)
        });
        assert_eq!(app.song_length(), Shelf::LENGTH);
        app
    }

    macro_rules! quit_tests {
        ($($name:ident: $keys:expr => $quits:expr;)*) => {$(
            // Invariant: nothing ends the app without an answer.
            #[test]
            fn $name() {
                let mut app = app_browsing(&["0 a"]);
                let quits = $keys.map(|key| handle_key(&mut app, key).is_some());
                assert_eq!(quits, $quits);
                assert!(matches!(app.popup, Popup::None));
            }
        )*};
    }

    quit_tests! {
        quits_after_yes: [KeyCode::Char('q'), KeyCode::Char('y')] => [false, true];
        quits_after_enter: [KeyCode::Char('q'), KeyCode::Enter] => [false, true];
        stays_after_no: [KeyCode::Char('q'), KeyCode::Char('n')] => [false, false];
        stays_after_escape: [KeyCode::Char('q'), KeyCode::Esc] => [false, false];
        stays_after_another_q: [KeyCode::Char('q'), KeyCode::Char('q')] => [false, false];
    }

    #[test]
    fn unsaved_playlist_asks_only_one_question() {
        let mut app = app_playing("quit", &[3]);
        app.add_current_to_playlist();
        app.session.remove_entry(0);
        assert!(app.session.is_modified());
        assert!(handle_key(&mut app, KeyCode::Char('q')).is_none());
        assert!(matches!(app.popup, Popup::SaveConfirm));
        assert!(handle_key(&mut app, KeyCode::Char('n')).is_some());
    }

    #[test]
    fn search_says_what_it_left_out() {
        let shelves = vec![
            Shelf::with_index("broken", &["one"]),
            Shelf::with_index("Fine", &["one"]),
        ];
        let mut app = app_with_index(shelves);
        wait_until(|| {
            app.close_popup();
            search(&mut app, "o");
            matches!(&app.popup, Popup::Error(why) if why == "Not searched: broken: broken")
        });
        assert_eq!(app.session.view().title, "Search: o (1 found)");
    }

    impl App {
        fn has_error(&self) -> bool {
            matches!(self.popup, Popup::Error(_))
        }

        fn song_length(&self) -> Duration {
            self.session.length()
        }
    }

    /// Presses keys as someone who waits for each to have its effect.
    fn press(app: &mut App, keys: &[KeyCode]) {
        for key in keys {
            press_at_once(app, &[*key]);
            settle(app);
        }
    }

    /// From the list of the only source to that of the playlist, and back.
    const TO_PLAYLIST: [KeyCode; 3] = [KeyCode::Tab, KeyCode::Down, KeyCode::Enter];
    const TO_SOURCE: [KeyCode; 3] = [KeyCode::Tab, KeyCode::Up, KeyCode::Tab];

    fn press_at_once(app: &mut App, keys: &[KeyCode]) {
        for key in keys {
            assert!(handle_key(app, *key).is_none());
        }
    }

    fn update_until(app: &mut App, done: impl Fn(&App) -> bool) {
        wait_until(|| {
            app.update();
            done(app)
        });
    }

    /// Updates until nothing is left to arrive, or an error holds it up.
    fn settle(app: &mut App) {
        update_until(app, |app| {
            app.session.loading().is_none() || app.has_error()
        });
    }

    /// One callback from the sound card.
    fn play_buffer(app: &App) {
        crabsid_core::testing::play_buffer(&app.session);
    }

    fn dismiss_error(app: &mut App) {
        assert!(matches!(app.popup, Popup::Error(_)), "no error shown");
        app.close_popup();
        dismiss_pause(app);
    }

    fn dismiss_pause(app: &mut App) {
        app.session.toggle_pause();
        settle(app);
    }

    macro_rules! assert_playing {
        ($app:expr, $kind:expr) => {
            assert_eq!($app.session.info().title, $kind.to_string())
        };
    }

    #[test]
    fn end_of_tune_starts_the_next() {
        let mut app = app_playing("end", &[ENDS, STEADY]);
        settle(&mut app);
        assert_playing!(app, ENDS);
        play_buffer(&app);
        settle(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn every_subsong_plays_before_the_next_tune() {
        let mut app = app_playing("subsongs", &[ENDS_TWICE, STEADY]);
        app.session.skip_ahead(Duration::from_secs(100));
        play_buffer(&app);
        settle(&mut app);
        // One end must move one step, however often the display updates.
        settle(&mut app);
        assert_playing!(app, ENDS_TWICE);
        assert_eq!(app.session.info().subsong, 2);
        assert!(app.session.elapsed() < Duration::from_secs(100));
        play_buffer(&app);
        settle(&mut app);
        assert_playing!(app, STEADY);
    }

    // An end reported while an error is open must not be forgotten.
    #[test]
    fn end_behind_an_error_still_starts_the_next() {
        let mut app = app_playing("behind", &[ENDS, WILL_NOT_OPEN, STEADY]);
        app.browser_next();
        play_buffer(&app);
        app.load_selected();
        settle(&mut app);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn bad_entry_after_an_end_can_be_skipped() {
        let mut app = app_playing("skip", &[ENDS, WILL_NOT_OPEN, STEADY]);
        play_buffer(&app);
        settle(&mut app);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn bad_last_entry_is_tried_only_once() {
        let mut app = app_playing("last", &[ENDS, WILL_NOT_OPEN]);
        play_buffer(&app);
        settle(&mut app);
        dismiss_error(&mut app);
        assert!(matches!(app.popup, Popup::None), "tried again");
    }

    #[test]
    fn playlist_starts_by_itself_at_the_wanted_subsong() {
        let app = app_starting("starts", &[ENDS_TWICE, STEADY], Some(2));
        assert_playing!(app, ENDS_TWICE);
        assert_eq!(app.session.info().subsong, 2);
        assert_eq!(app.session.selected_entry().unwrap(), 0);
    }

    #[test]
    fn missing_subsong_asked_for_is_told_and_skipped() {
        let mut app = app_starting("strict", &[ENDS_TWICE, STEADY], Some(3));
        settle(&mut app);
        assert!(matches!(&app.popup, Popup::Error(why) if why.contains("no subsong 3")));
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    // As after files on the command line.
    #[test]
    fn playlist_goes_on_from_the_file_that_plays() {
        let kinds = [CRASHES, CRASHES, ENDS, STEADY];
        let playlist = playlist_of("file", &kinds);
        let mut app = App::new(starting(playlist, vec![], First::Playing(2)));
        assert_eq!(app.session.selected_entry(), Some(2));
        press(&mut app, &[KeyCode::Tab]);
        app.session.skip_ahead(FALLBACK);
        settle(&mut app);
        assert_playing!(app, STEADY);
        assert_eq!(app.session.selected_entry(), Some(3));
    }

    #[test]
    fn empty_playlist_starts_nothing() {
        let app = app_starting("empty", &[], None);
        assert_playing!(app, "");
    }

    // Such as a SID tune, in a build without the C64.
    #[test]
    fn bad_first_entry_at_startup_can_be_skipped() {
        let mut app = app_starting("startup", &[WILL_NOT_OPEN, STEADY], None);
        settle(&mut app);
        assert_eq!(app.session.selected_entry().unwrap(), 0);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
        assert_eq!(app.session.selected_entry().unwrap(), 1);
    }

    #[test]
    fn only_entry_failing_at_startup_leaves_the_player_idle() {
        let mut app = app_starting("startup-only", &[WILL_NOT_OPEN], None);
        dismiss_error(&mut app);
        assert!(matches!(app.popup, Popup::None));
        assert_playing!(app, "");
    }

    #[test]
    fn pause_holds_even_if_the_tune_just_ended() {
        let mut app = app_playing("pause", &[ENDS, STEADY]);
        play_buffer(&app);
        app.session.toggle_pause();
        settle(&mut app);
        assert!(app.session.is_paused());
        app.session.toggle_pause();
        settle(&mut app);
        assert_playing!(app, STEADY);
    }

    #[test]
    fn crash_shows_an_error_and_pauses() {
        let mut app = app_playing("crash", &[CRASHES, STEADY]);
        play_buffer(&app);
        settle(&mut app);
        assert!(matches!(&app.popup, Popup::Error(why) if why.contains("crashed")));
        assert!(app.session.is_paused());
        assert_playing!(app, CRASHES);
    }

    #[test]
    fn tunes_in_a_folder_play_one_after_another() {
        let mut app = app_browsing(&["1 ends", "0 steady"]);
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        assert_playing!(app, ENDS);
        play_buffer(&app);
        settle(&mut app);
        assert_playing!(app, STEADY);
        assert_eq!(app.session.source(), Some("Shelf://0 steady"));
    }

    // Invariant: no key and no frame waits for an index.
    #[test]
    fn everything_works_while_an_index_loads() {
        let gate = Gate::default();
        let shelf = Shelf::gated("stuck", &["0 a"], &gate);
        let mut app = App::new(config(Playlist::default(), vec![shelf]));
        press(&mut app, &[KeyCode::Char('r')]);
        update_until(&mut app, |app| !titles(app).is_empty());
        press(&mut app, &[KeyCode::Enter]);
        assert_playing!(app, STEADY);
        assert_eq!(app.song_length(), FALLBACK);
        gate.open();
        update_until(&mut app, |app| app.song_length() == Shelf::LENGTH);
        assert_eq!(titles(&app), ["0 a*"]);
    }

    // Lengths come from the collections, also for the tune playing at the start.
    #[test]
    fn known_song_length_moves_on() {
        let mut app = app_browsing(&["0 first", "2 second"]);
        assert_eq!(app.song_length(), Shelf::LENGTH);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(app.song_length(), Shelf::LENGTH);
        app.session.skip_ahead(Shelf::LENGTH);
        settle(&mut app);
        assert_playing!(app, CRASHES);
        assert!(app.session.elapsed() < Shelf::LENGTH);
    }

    #[test]
    fn bad_tune_in_a_folder_can_be_skipped() {
        let mut app = app_browsing(&["1 a", "3 b", "broken", "0 c"]);
        choose(&mut app, "1 a*");
        play_buffer(&app);
        settle(&mut app);
        dismiss_error(&mut app);
        dismiss_error(&mut app);
        assert_playing!(app, STEADY);
    }

    // Invariant: no key and no frame waits for a collection.
    #[test]
    fn everything_works_while_a_tune_loads() {
        let gate = Gate::default();
        let shelf = Shelf::gated("Shelf", &["0 steady", "1 stuck"], &gate);
        let mut app = app_with_index(vec![shelf]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        for key in "sh?c+-1r".chars().map(KeyCode::Char) {
            press_at_once(&mut app, &[key, KeyCode::Esc]);
            press_at_once(&mut app, &[KeyCode::Up, KeyCode::Down, KeyCode::Enter]);
            app.update();
        }
        assert!(app.session.source().is_none(), "did not wait");
        gate.open();
        settle(&mut app);
        assert_playing!(app, ENDS);
    }

    #[test]
    fn escape_cancels_before_it_closes_a_search() {
        let gate = Gate::default();
        let shelf = Shelf::gated("Shelf", &["0 steady", "1 stuck"], &gate);
        let mut app = app_with_index(vec![shelf]);
        search(&mut app, "stuck");
        press_at_once(&mut app, &[KeyCode::Enter, KeyCode::Esc]);
        assert!(app.session.loading().is_none());
        assert_eq!(app.session.view().title, "Search: stuck (1 found)");
        press(&mut app, &[KeyCode::Esc]);
        assert_eq!(app.session.view().title, "Shelf");
    }

    /// An app playing the first of `tunes` in a folder, where everything
    /// "stuck" waits for `gate`.
    fn app_behind(gate: &Gate, tunes: &[&'static str]) -> App {
        let shelf = Shelf::gated("Shelf", tunes, gate);
        let mut app = app_with_index(vec![shelf]);
        choose(&mut app, &format!("{}*", tunes[0]));
        app
    }

    /// Many frames, long enough for anything that is on its way to arrive.
    fn update_for_long(app: &mut App) {
        for _ in 0..50 {
            app.update();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    // Invariant: the end of a tune moves on once, however long that takes.
    #[test]
    fn slow_next_tune_is_not_passed_over() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 stuck", "2 z"]);
        play_buffer(&app);
        update_for_long(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://1 a"));
        gate.open();
        settle(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://2 stuck"));
    }

    #[test]
    fn slow_playlist_entry_plays_its_subsong() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "4 stuck"]);
        app.session.add("Shelf://4 stuck", Some(2));
        press_at_once(&mut app, &TO_PLAYLIST);
        press_at_once(&mut app, &[KeyCode::Enter]);
        assert_eq!(app.session.loading(), Some("4 stuck"));
        gate.open();
        settle(&mut app);
        assert_playing!(app, ENDS_TWICE);
        assert_eq!(app.session.info().subsong, 2);
    }

    #[test]
    fn next_tune_starts_behind_a_popup() {
        let mut app = app_browsing(&["1 a", "0 b"]);
        choose(&mut app, "1 a*");
        press(&mut app, &[KeyCode::Char('h')]);
        play_buffer(&app);
        settle(&mut app);
        assert_playing!(app, STEADY);
        assert!(matches!(app.popup, Popup::Help));
    }

    #[test]
    fn pause_holds_when_a_tune_arrives() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "1 stuck"]);
        press_at_once(
            &mut app,
            &[KeyCode::Down, KeyCode::Enter, KeyCode::Char(' ')],
        );
        gate.open();
        settle(&mut app);
        assert_playing!(app, ENDS);
        assert!(app.session.is_paused());
        // But choosing a tune is asking for music.
        press(&mut app, &[KeyCode::Enter]);
        assert!(!app.session.is_paused());
    }

    fn add_to_playlist(app: &mut App, names: &[&str]) {
        for name in names {
            let source = format!("Shelf://{name}");
            app.session.add(&source, None);
        }
    }

    // Invariant: a message never takes the place of an open popup.
    macro_rules! typing_survives_tests {
        ($($name:ident: $first:expr, $keys:expr;)*) => {$(
            #[test]
            fn $name() {
                let gate = Gate::default();
                let mut app = app_behind(&gate, &[$first, "3 stuck"]);
                press_at_once(&mut app, $keys);
                press_at_once(&mut app, &[KeyCode::Char('/'), KeyCode::Char('x')]);
                play_buffer(&app);
                gate.open();
                settle(&mut app);
                assert!(matches!(&app.popup, Popup::Search(query) if query == "x"));
                press_at_once(&mut app, &[KeyCode::Esc]);
                app.update();
                assert!(app.has_error() && app.session.is_paused());
            }
        )*};
    }

    typing_survives_tests! {
        typing_survives_a_tune_that_does_not_open: "0 a", &[KeyCode::Down, KeyCode::Enter];
        typing_survives_a_crash: "2 a", &[];
    }

    /// Ends the current tune, and gives the next one time to start.
    fn play_on(app: &mut App) {
        app.session.skip_ahead(Shelf::LENGTH);
        settle(app);
    }

    // Invariant: looking around never changes what plays next.
    macro_rules! queue_order_tests {
        ($($name:ident: $keys:expr => $next:expr;)*) => {$(
            #[test]
            fn $name() {
                let tunes = ["0 a", "0 b", "0 c", "0 d", "other/0 x", "other/0 y"];
                let mut app = app_behind(&Gate::default(), &tunes);
                add_to_playlist(&mut app, &tunes[..4]);
                for keys in $keys {
                    press(&mut app, keys);
                }
                play_on(&mut app);
                let next = format!("Shelf://{}", $next);
                assert_eq!(app.session.source(), Some(&*next));
            }
        )*};
    }

    queue_order_tests! {
        playlist_goes_on_wherever_the_cursor_is:
            [&TO_PLAYLIST[..], &[KeyCode::Enter, KeyCode::Down, KeyCode::Down]] => "0 b";
        folder_goes_on_wherever_the_cursor_is: [&[KeyCode::Down, KeyCode::Down]] => "0 b";
        folder_goes_on_after_its_source_was_left_out:
            [&[KeyCode::Tab, KeyCode::Char('x')]] => "0 b";
        playlist_continues_after_leaving_it:
            [&TO_PLAYLIST[..], &[KeyCode::Down, KeyCode::Enter], &TO_SOURCE] => "0 c";
        folder_continues_after_leaving_it:
            [&[KeyCode::Down, KeyCode::Enter][..], &TO_PLAYLIST] => "0 c";
        folder_continues_after_the_playlist_played:
            [&TO_PLAYLIST[..], &[KeyCode::Enter], &TO_SOURCE,
             &[KeyCode::Down, KeyCode::Enter], &TO_PLAYLIST] => "0 c";
        folder_goes_on_behind_another_visual: [&[KeyCode::Char('v')]] => "0 b";
        folder_goes_on_while_the_user_types:
            [&[KeyCode::Char('/'), KeyCode::Char('0')]] => "0 b";
    }

    #[test]
    fn looking_elsewhere_starts_nothing_after_an_only_tune() {
        let mut app = app_browsing(&["one/0 a", "two/0 b", "two/0 c"]);
        choose(&mut app, "one");
        choose(&mut app, "0 a*");
        press(&mut app, &[KeyCode::Left]);
        choose(&mut app, "two");
        for _ in 0..3 {
            play_on(&mut app);
        }
        assert_eq!(app.session.source(), Some("Shelf://one/0 a"));
    }

    // "0 b" plays. Removing any entry, that one too, keeps the order of the rest.
    macro_rules! removal_tests {
        ($($name:ident: $removed:expr => $left:expr, cursor $cursor:expr, then $next:expr;)*) => {$(
            #[test]
            fn $name() {
                let tunes = ["0 a", "0 b", "0 c", "0 d"];
                let mut app = app_behind(&Gate::default(), &tunes);
                add_to_playlist(&mut app, &tunes);
                press(&mut app, &TO_PLAYLIST);
                press(&mut app, &[KeyCode::Down, KeyCode::Enter, KeyCode::Up]);
                press(&mut app, &[KeyCode::Down; $removed]);
                press(&mut app, &[KeyCode::Backspace]);
                let entries = &app.session.playlist().entries;
                let left: Vec<_> = entries.iter().map(|entry| &entry.source[8..]).collect();
                assert_eq!(left, $left);
                assert_eq!(app.session.selected_entry().unwrap(), $cursor);
                play_on(&mut app);
                let next = format!("Shelf://{}", $next);
                assert_eq!(app.session.source(), Some(&*next));
            }
        )*};
    }

    removal_tests! {
        removing_an_earlier_entry: 0 => ["0 b", "0 c", "0 d"], cursor 0, then "0 c";
        removing_the_playing_entry: 1 => ["0 a", "0 c", "0 d"], cursor 1, then "0 c";
        removing_the_next_entry: 2 => ["0 a", "0 b", "0 d"], cursor 2, then "0 d";
        removing_the_last_entry: 3 => ["0 a", "0 b", "0 c"], cursor 2, then "0 c";
    }

    #[test]
    fn only_entry_can_be_removed() {
        let mut app = app_behind(&Gate::default(), &["0 a"]);
        add_to_playlist(&mut app, &["0 a"]);
        press(&mut app, &TO_PLAYLIST);
        press(&mut app, &[KeyCode::Enter, KeyCode::Backspace]);
        assert!(app.session.playlist().is_empty());
        play_on(&mut app);
        assert_eq!(app.session.loading(), None);
    }

    // The user gave it up, so its turn is over too.
    #[test]
    fn cancelled_choice_of_the_next_entry_is_passed_over() {
        let gate = Gate::default();
        let tunes = ["0 a", "0 stuck", "0 c"];
        let mut app = app_behind(&gate, &tunes);
        add_to_playlist(&mut app, &tunes);
        press(&mut app, &TO_PLAYLIST);
        press(&mut app, &[KeyCode::Enter]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter, KeyCode::Esc]);
        play_on(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://0 c"));
    }

    #[test]
    fn scrolling_during_a_download_keeps_the_order() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck", "0 c", "0 d"]);
        add_to_playlist(&mut app, &["0 a", "0 stuck", "0 c", "0 d"]);
        press(&mut app, &TO_PLAYLIST);
        press(&mut app, &[KeyCode::Enter]);
        app.session.skip_ahead(Shelf::LENGTH);
        app.update();
        press_at_once(&mut app, &[KeyCode::Down]);
        gate.open();
        settle(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://0 stuck"));
        play_on(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://0 c"));
    }

    // Invariant: after a cancel, the queue goes on as before.
    #[test]
    fn cancelled_choice_does_not_move_the_queue() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 b", "0 c", "0 stuck"]);
        add_to_playlist(&mut app, &["0 a", "0 b", "0 c", "0 stuck"]);
        press(&mut app, &TO_PLAYLIST);
        press(&mut app, &[KeyCode::Enter]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Down]);
        press_at_once(&mut app, &[KeyCode::Enter, KeyCode::Esc]);
        play_on(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://0 b"));
    }

    #[test]
    fn cursor_follows_the_music_unless_moved() {
        let mut app = app_behind(&Gate::default(), &["0 a", "0 b", "0 c", "0 d"]);
        add_to_playlist(&mut app, &["0 a", "0 b", "0 c", "0 d"]);
        for keys in [&[][..], &TO_PLAYLIST] {
            press(&mut app, keys);
            press(&mut app, &[KeyCode::Enter]);
            play_on(&mut app);
            assert_eq!(app.row(), 1);
            press(&mut app, &[KeyCode::Down, KeyCode::Down]);
            play_on(&mut app);
            assert_eq!(app.row(), 3);
            assert_eq!(app.session.source(), Some("Shelf://0 c"));
        }
    }

    #[test]
    fn failed_choice_does_not_stop_the_queue() {
        let mut app = app_behind(&Gate::default(), &["0 a", "0 b"]);
        add_to_playlist(&mut app, &["0 a", "0 b", "broken"]);
        press(&mut app, &TO_PLAYLIST);
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        dismiss_error(&mut app);
        press(&mut app, &[KeyCode::Up, KeyCode::Up]);
        app.session.skip_ahead(Shelf::LENGTH);
        settle(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://0 b"));
    }

    #[test]
    fn broken_last_entry_is_reported_once() {
        let mut app = app_behind(&Gate::default(), &["0 a"]);
        add_to_playlist(&mut app, &["0 a", "broken"]);
        press(&mut app, &TO_PLAYLIST);
        press(&mut app, &[KeyCode::Enter]);
        app.session.skip_ahead(Shelf::LENGTH);
        settle(&mut app);
        dismiss_error(&mut app);
        app.session.skip_ahead(Shelf::LENGTH);
        settle(&mut app);
        assert!(!app.has_error());
    }

    #[test]
    fn scrolling_while_an_entry_fails_does_not_stop_the_queue() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "0 z"]);
        add_to_playlist(&mut app, &["1 a", "2 stuck broken", "0 z"]);
        press(&mut app, &TO_PLAYLIST);
        press(&mut app, &[KeyCode::Enter]);
        play_buffer(&app);
        app.update();
        press_at_once(&mut app, &[KeyCode::Down]);
        gate.open();
        settle(&mut app);
        dismiss_error(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://0 z"));
    }

    #[test]
    fn pause_for_an_error_ends_with_the_chosen_tune() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["2 a", "4 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        play_buffer(&app);
        app.update();
        assert!(app.has_error());
        press_at_once(&mut app, &[KeyCode::Esc]);
        gate.open();
        settle(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://4 stuck"));
        assert!(!app.session.is_paused());
    }

    #[test]
    fn pause_that_ended_does_not_come_back_with_the_tune() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        let keys = [
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Char(' '),
            KeyCode::Char(' '),
        ];
        press_at_once(&mut app, &keys);
        gate.open();
        settle(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://0 stuck"));
        assert!(!app.session.is_paused());
    }

    // Invariant: after a cancel, the music goes on as before.
    #[test]
    fn cancelling_a_choice_leaves_the_clock_alone() {
        const PLAYED: Duration = Duration::from_millis(500);
        assert!(PLAYED < Shelf::LENGTH);
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        app.session.skip_ahead(PLAYED);
        press_at_once(&mut app, &[KeyCode::Esc]);
        assert!(app.session.elapsed() >= PLAYED);
    }

    // The error is about a folder, but the user should have time to read it.
    #[test]
    fn open_error_holds_the_queue() {
        let mut app = app_behind(&Gate::default(), &["1 a", "broken/x", "2 z"]);
        press(&mut app, &[KeyCode::Up; 3]);
        choose(&mut app, "broken");
        assert!(app.has_error());
        play_buffer(&app);
        update_for_long(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://1 a"));
        assert_eq!(app.session.loading(), None);
    }

    #[test]
    fn failed_refresh_is_reported() {
        let shelves = vec![Shelf::with_index("broken", &["0 a"])];
        let mut app = App::new(config(Playlist::default(), shelves));
        press_at_once(&mut app, &[KeyCode::Char('r')]);
        update_until(&mut app, App::has_error);
        assert!(matches!(&app.popup, Popup::Error(why) if why == "Refresh failed: broken"));
    }

    #[test]
    fn picking_a_subsong_ends_the_pause() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        let keys = [
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Char(' '),
            KeyCode::Char('1'),
        ];
        press_at_once(&mut app, &keys);
        gate.open();
        settle(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://0 stuck"));
        assert!(!app.session.is_paused());
    }

    #[test]
    fn looking_around_does_not_change_where_a_tune_is_from() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "folder/0 b"]);
        app.session.add("Shelf://2 stuck broken", None);
        press_at_once(&mut app, &TO_PLAYLIST);
        press_at_once(&mut app, &[KeyCode::Enter]);
        press_at_once(&mut app, &TO_SOURCE);
        press_at_once(&mut app, &[KeyCode::Up, KeyCode::Enter]);
        play_buffer(&app);
        gate.open();
        settle(&mut app);
        dismiss_error(&mut app);
        // It was the last entry, so nothing follows.
        assert_eq!(app.session.source(), Some("Shelf://1 a"));
    }

    // The failed tune was not from the playlist, which is at its end.
    #[test]
    fn failure_counts_for_the_list_it_came_from() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 stuck broken", "2 z"]);
        app.session.add("Shelf://0 last", None);
        play_buffer(&app);
        app.update();
        press_at_once(&mut app, &TO_PLAYLIST);
        gate.open();
        settle(&mut app);
        press_at_once(&mut app, &[KeyCode::Esc]);
        press_at_once(&mut app, &TO_SOURCE);
        dismiss_pause(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://2 z"));
    }

    // Invariant: what arrives never takes the place of an open popup.
    #[test]
    fn news_waits_until_a_popup_is_closed() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck broken"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        press_at_once(&mut app, &[KeyCode::Char('/'), KeyCode::Char('x')]);
        gate.open();
        update_for_long(&mut app);
        assert!(matches!(&app.popup, Popup::Search(query) if query == "x"));
        press_at_once(&mut app, &[KeyCode::Esc]);
        settle(&mut app);
        assert!(matches!(&app.popup, Popup::Error(why) if why.contains("broken")));
    }

    #[test]
    fn cancelling_the_next_tune_leaves_the_player_idle() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 stuck", "2 z"]);
        play_buffer(&app);
        app.update();
        press_at_once(&mut app, &[KeyCode::Esc]);
        // Not even once the time is up.
        app.session.skip_ahead(Shelf::LENGTH);
        gate.open();
        update_for_long(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://1 a"));
        assert_eq!(app.session.loading(), None);
    }

    // Such as a tune without an end, stopped by the clock.
    #[test]
    fn cancelling_after_the_time_is_up_starts_the_clock_again() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["0 a", "0 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        app.session.skip_ahead(Shelf::LENGTH);
        app.update();
        press_at_once(&mut app, &[KeyCode::Esc]);
        app.update();
        assert_eq!(app.session.loading(), None);
        assert_eq!(app.session.source(), Some("Shelf://0 a"));
        assert!(app.session.elapsed() < Shelf::LENGTH);
    }

    #[test]
    fn end_of_a_tune_waits_for_the_one_the_user_chose() {
        let gate = Gate::default();
        let mut app = app_behind(&gate, &["1 a", "2 b", "2 stuck"]);
        press_at_once(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        play_buffer(&app);
        update_for_long(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://1 a"));
        gate.open();
        settle(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://2 stuck"));
    }

    /// What there is to browse.
    fn titles(app: &App) -> Vec<String> {
        let rows = app.session.rows(0..usize::MAX).into_iter();
        rows.map(|row| row.title).collect()
    }

    fn choose(app: &mut App, label: &str) {
        let wanted = titles(app).iter().position(|title| title == label).unwrap();
        press(app, &vec![KeyCode::Down; wanted]);
        press(app, &[KeyCode::Enter]);
    }

    #[test]
    fn keys_tick_and_visit_sources() {
        let shelves = ["One", "Two"].map(|name| Shelf::with_index(name, &["0 a"]));
        let mut app = app_with_index(shelves.into());
        let ticked = |app: &App| {
            let sources = app.session.sources().into_iter();
            sources.map(|it| it.is_ticked).collect::<Vec<_>>()
        };
        // Only beside them.
        press(&mut app, &[KeyCode::Char('x')]);
        assert_eq!(ticked(&app), [true, true]);
        press(&mut app, &[KeyCode::Tab, KeyCode::Char('x')]);
        assert_eq!(ticked(&app), [false, true]);
        press(&mut app, &[KeyCode::Char('x'), KeyCode::Up]);
        assert_eq!(ticked(&app), [true, true]);
        // There are only two, and the playlist, which has no tick.
        press(&mut app, &[KeyCode::Down; 4]);
        press(&mut app, &[KeyCode::Char('x'), KeyCode::Up, KeyCode::Enter]);
        assert_eq!(ticked(&app), [false, true]);
        assert_eq!(app.session.view().title, "Two");
        assert_eq!(app.focus, Focus::List);
    }

    #[test]
    fn app_without_sources_has_none_to_tick() {
        let mut app = App::new(config(Playlist::default(), vec![]));
        app.focus = Focus::Side;
        press(
            &mut app,
            &[KeyCode::Down, KeyCode::Char('x'), KeyCode::Enter],
        );
        assert!(app.session.sources().is_empty());
    }

    #[test]
    fn unreadable_folder_is_reported() {
        let mut app = app_browsing(&["broken/0"]);
        press(&mut app, &[KeyCode::Enter]);
        assert!(matches!(&app.popup, Popup::Error(why) if why.contains("broken")));
        assert!(!app.session.is_paused());
        assert_eq!(app.session.view().title, "Shelf");
    }

    /// Goes through the orders of a panel, by what they put first.
    macro_rules! sort_key_tests {
        ($($name:ident: $keys:expr => $by:expr, $first:expr;)*) => {$(
            #[test]
            fn $name() {
                const TUNES: [&str; 2] = ["0 b by A.y", "0 a by B.x"];
                for is_playlist in [true, false] {
                    let mut app = app_browsing(&TUNES);
                    for tune in TUNES {
                        app.session.add(&format!("Shelf://{tune}"), None);
                    }
                    if is_playlist {
                        press(&mut app, &[KeyCode::Tab, KeyCode::Down, KeyCode::Down]);
                    }
                    for key in $keys.chars() {
                        press(&mut app, &[KeyCode::Char(key)]);
                    }
                    assert_eq!(app.order().map(order_name), $by.map(Into::into));
                    let first: Option<&str> = $first;
                    update_until(&mut app, |app| {
                        let rows = match is_playlist {
                            true => app.session.playlist_rows(0..1),
                            false => app.session.rows(0..1),
                        };
                        first.is_none_or(|first| rows[0].title.starts_with(first))
                    });
                }
            }
        )*};
    }

    sort_key_tests! {
        nothing_to_reverse: "O" => None::<&str>, None;
        first_by_album: "o" => Some("by album"), None;
        then_by_author: "oo" => Some("by author"), Some("0 b");
        reversed: "ooO" => Some("by author, reversed"), Some("0 a");
        reversed_twice: "ooOO" => Some("by author"), Some("0 b");
        then_by_title: "ooo" => Some("by title"), Some("0 a");
        then_by_format: "oooo" => Some("by format"), Some("0 a");
        then_by_length: "ooooo" => Some("by length"), None;
        then_by_source: "oooooo" => Some("by source"), None;
        at_last_as_it_was: "ooooooo" => None::<&str>, None;
    }

    fn search(app: &mut App, query: &str) {
        press(app, &[KeyCode::Char('/')]);
        for ch in query.chars() {
            press(app, &[KeyCode::Char(ch)]);
        }
        press(app, &[KeyCode::Enter]);
    }

    #[test]
    fn search_finds_plays_and_closes() {
        let mut app = app_browsing(&["0 x", "1 qr", "1 qs"]);
        // Typed letters must not act as shortcuts, such as quitting.
        search(&mut app, "qq");
        assert_eq!(app.session.view().title, "Search: qq (0 found)");
        press(
            &mut app,
            &[KeyCode::Char('/'), KeyCode::Char('x'), KeyCode::Backspace],
        );
        press(
            &mut app,
            &[KeyCode::Backspace, KeyCode::Enter, KeyCode::Enter],
        );
        assert_eq!(app.session.view().title, "Search: q (2 found)");
        play_buffer(&app);
        settle(&mut app);
        assert_eq!(app.session.source(), Some("Shelf://1 qs"));
        press(&mut app, &[KeyCode::Esc]);
        assert_eq!(app.session.view().title, "Shelf");
    }

    #[test]
    fn abandoned_or_empty_search_changes_nothing() {
        let mut app = app_browsing(&["0 x"]);
        search(&mut app, "");
        assert_eq!(app.session.view().title, "Shelf");
        press(
            &mut app,
            &[KeyCode::Char('/'), KeyCode::Char('x'), KeyCode::Esc],
        );
        assert!(matches!(app.popup, Popup::None));
        assert_eq!(app.session.view().title, "Shelf");
    }

    #[test]
    fn impossible_search_says_so_and_the_music_plays_on() {
        let mut app = app_browsing(&["0 x"]);
        press(&mut app, &[KeyCode::Enter, KeyCode::Tab, KeyCode::Down]);
        press(&mut app, &[KeyCode::Enter]);
        search(&mut app, "0");
        assert!(matches!(app.popup, Popup::Error(_)));
        assert!(!app.session.is_paused());
    }

    #[test]
    fn found_tune_can_be_added_to_the_playlist_and_played_from_there() {
        let mut app = app_browsing(&["0 x", "1 y"]);
        press(
            &mut app,
            &[
                KeyCode::Enter,
                KeyCode::Char('a'),
                KeyCode::Down,
                KeyCode::Enter,
            ],
        );
        assert_playing!(app, ENDS);
        press(&mut app, &[KeyCode::Tab, KeyCode::Down]);
        press(&mut app, &[KeyCode::Down, KeyCode::Enter, KeyCode::Enter]);
        assert_playing!(app, STEADY);
    }

    // Invariant: what the list shows is what the side cursor is on.
    #[test]
    fn list_shows_what_the_side_cursor_is_on() {
        let mut app = app_behind(&Gate::default(), &["0 a"]);
        assert!(!app.is_playlist());
        press(&mut app, &[KeyCode::Tab, KeyCode::Down]);
        assert!(app.is_playlist() && app.focus == Focus::Side);
        press(&mut app, &[KeyCode::Up]);
        assert!(!app.is_playlist());
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        assert!(app.is_playlist() && app.focus == Focus::List);
    }

    #[test]
    fn app_starts_where_there_is_music() {
        for (entries, is_playlist) in [(&[][..], false), (&["0 a"], true)] {
            let mut playlist = Playlist::default();
            for entry in entries {
                playlist.add(&format!("Shelf://{entry}"), None);
            }
            let app = App::new(config(playlist, vec![Shelf::plain("Shelf", &["0 a"])]));
            assert_eq!((app.is_playlist(), app.focus), (is_playlist, Focus::List));
        }
    }

    #[test]
    fn backspace_removes_only_in_the_playlist_itself() {
        let mut app = app_behind(&Gate::default(), &["0 a"]);
        add_to_playlist(&mut app, &["0 a", "0 b"]);
        press(
            &mut app,
            &[KeyCode::Backspace, KeyCode::Tab, KeyCode::Backspace],
        );
        press(
            &mut app,
            &[KeyCode::Down, KeyCode::Backspace, KeyCode::Left],
        );
        assert_eq!(app.session.playlist().len(), 2);
        press(&mut app, &[KeyCode::Enter, KeyCode::Left]);
        assert_eq!(app.session.playlist().len(), 2);
        press(&mut app, &[KeyCode::Backspace; 2]);
        assert!(app.session.playlist().is_empty());
    }

    #[test]
    fn keys_of_the_list_leave_its_folder_from_there_only() {
        let mut app = app_browsing(&["a/0 x"]);
        press(&mut app, &[KeyCode::Enter, KeyCode::Tab]);
        press(&mut app, &[KeyCode::Left, KeyCode::Backspace]);
        assert_eq!(titles(&app), ["0 x*"]);
        press(&mut app, &[KeyCode::Tab, KeyCode::Left]);
        assert_eq!(titles(&app), ["a"]);
    }

    #[test]
    fn search_from_the_playlist_goes_to_the_results() {
        let mut app = app_browsing(&["0 x", "1 y"]);
        app.session.tick_only(1);
        app.session.tick(1, false);
        app.session.tick(0, true);
        press(&mut app, &[KeyCode::Tab, KeyCode::Down, KeyCode::Down]);
        // Not before there is something to look for.
        press(
            &mut app,
            &[KeyCode::Char('/'), KeyCode::Char('x'), KeyCode::Esc],
        );
        search(&mut app, "");
        assert!(app.is_playlist() && app.focus == Focus::Side);
        search(&mut app, "y");
        assert_eq!((app.source(), app.focus), (Some(0), Focus::List));
        assert_eq!(titles(&app), ["1 y*"]);
    }

    #[test]
    fn key_goes_through_the_visuals() {
        let mut app = app_browsing(&[]);
        let visuals = [Visual::Off, Visual::Scopes, Visual::Vu];
        for visual in visuals {
            press(&mut app, &[KeyCode::Char('v')]);
            assert_eq!(app.visual, visual);
        }
    }
}
