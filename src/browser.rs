// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Finding music across all collections: folders, search and what plays next.

use crate::collection::{self, Collection, Entry, Kind};
use crate::engine::{Module, TuneInfo};
use crate::playlist::extract_filename;
use crate::task::Task;
use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

/// More matches than anyone scrolls through, for each collection: one with many
/// must not hide the others.
const MOST_RESULTS: usize = 100;

/// Where the user is among the collections.
///
/// The top level has one folder per collection. Search results are a listing
/// like any other, so moving, opening and playing on work the same in both.
///
/// Whatever may be slow is only started here; [`poll`](Self::poll) then tells
/// what came of it.
pub struct Browser {
    /// Shared with what is loading.
    collections: Arc<[Box<dyn Collection>]>,
    /// In the same order.
    indexes: Vec<Index>,
    /// The way here from the top, which going up retraces. Never empty.
    trail: Vec<Listing>,
    /// The folder being opened, apart from the tune: looking around must not
    /// affect what plays next.
    folder: Option<Loading<Listing>>,
    tune: Option<(Loading<Module>, Origin)>,
    /// What plays on, wherever the user looks. None until a tune is chosen.
    queue: Option<Queue>,
    /// The queue of the tune the user chose, until that arrives. If it never
    /// does, the old one goes on.
    chosen: Option<Queue>,
}

/// What is known about a collection's index.
#[derive(Default)]
struct Index {
    loading: Option<Task<()>>,
    /// Whether the user asked for it, and wants to know if it fails.
    is_refresh: bool,
    /// Whether the user asked for it while an old one was still loading.
    refresh_next: bool,
    /// Why there is none.
    problem: Option<String>,
}

impl Index {
    fn poll(&mut self) -> Option<News> {
        match self.loading.take()?.poll() {
            Err(loading) => self.loading = Some(loading),
            Ok(Ok(())) => self.problem = None,
            Ok(Err(why)) => {
                let news = Trouble::Problem(format!("Refresh failed: {why}"));
                self.problem = Some(why.to_string());
                return self.is_refresh.then_some(News::Trouble(news));
            }
        }
        None
    }

    fn why_missing(&self) -> Option<&str> {
        match self.loading {
            Some(_) => Some("still loading"),
            None => self.problem.as_deref(),
        }
    }
}

/// Something on its way.
struct Loading<T> {
    /// What the user knows it by.
    name: String,
    /// Tells it from anything else that could be opened.
    id: Id,
    task: Task<T>,
}

#[derive(Clone, PartialEq, Eq)]
enum Id {
    Entry { collection: usize, path: String },
    Source(String),
}

/// What made a tune load.
#[derive(Clone, Copy, Debug)]
pub enum Origin {
    /// The user chose it in a collection.
    Chosen,
    /// It came after another in a collection.
    Next,
    Playlist(Turn),
}

/// How a playlist entry was when its turn came. The list may change while it loads.
#[derive(Clone, Copy, Debug, Default)]
pub struct Turn {
    pub subsong: Option<u16>,
    pub is_last: bool,
}

impl<T: Send + 'static> Loading<T> {
    /// As [`Task::poll`].
    fn poll(self) -> Result<io::Result<T>, Self> {
        let Self { name, id, task } = self;
        task.poll().map_err(|task| Self { name, id, task })
    }
}

/// What there is to act on. Folders just appear.
pub enum News {
    /// Ready to play.
    Tune(Module, Origin),
    Trouble(Trouble),
}

/// What the user has to be told.
#[derive(Debug)]
pub enum Trouble {
    /// The tune whose turn it is cannot be loaded.
    Skipped(io::Error, Origin),
    /// Something else went wrong; the music is not affected.
    Problem(String),
}

/// One screenful of choices.
struct Listing {
    place: Place,
    rows: Vec<Row>,
    /// Below `rows.len()`, unless there are no rows.
    selected: usize,
}

enum Place {
    Top,
    Folder { collection: usize, path: String },
    Results { query: String, found: usize },
}

/// The rows of a folder or search that play one after another.
struct Queue {
    rows: Vec<Row>,
    /// The latest one that played, or was about to.
    current: usize,
}

#[derive(Clone)]
struct Row {
    collection: usize,
    entry: Entry,
}

/// What to draw.
pub struct View {
    pub title: String,
    /// What each row says and is.
    pub rows: Vec<(String, Kind)>,
    pub selected: Option<usize>,
}

impl Browser {
    /// Starts at the top level, without waiting for any index.
    pub fn new(collections: Vec<Box<dyn Collection>>) -> Self {
        let rows = collections
            .iter()
            .enumerate()
            .map(|(collection, it)| Row {
                collection,
                entry: Entry::top(it.name()),
            })
            .collect();
        Self {
            indexes: collections.iter().map(|_| Index::default()).collect(),
            trail: vec![Listing::new(Place::Top, rows)],
            collections: collections.into(),
            folder: None,
            tune: None,
            queue: None,
            chosen: None,
        }
    }

    /// Starts loading every index, or renewing it with `refresh`. Until that is
    /// done, the old ones are used.
    pub fn prepare(&mut self, refresh: bool) {
        for i in 0..self.indexes.len() {
            if self.indexes[i].loading.is_none() {
                self.load_index(i, refresh);
            } else if !self.indexes[i].is_refresh {
                self.indexes[i].refresh_next |= refresh;
            }
        }
    }

    fn load_index(&mut self, i: usize, refresh: bool) {
        let collections = Arc::clone(&self.collections);
        let index = &mut self.indexes[i];
        index.is_refresh = refresh;
        index.refresh_next = false;
        index.loading = Some(Task::start(move || collections[i].prepare(refresh)));
    }

    fn poll_index(&mut self, i: usize) -> Option<News> {
        let news = self.indexes[i].poll();
        if self.indexes[i].loading.is_none() && self.indexes[i].refresh_next {
            self.load_index(i, true);
        }
        news
    }

    pub fn select_next(&mut self) {
        let here = self.here_mut();
        here.selected = (here.selected + 1).min(here.rows.len().saturating_sub(1));
    }

    pub fn select_prev(&mut self) {
        let here = self.here_mut();
        here.selected = here.selected.saturating_sub(1);
    }

    /// Starts opening the selected folder, or loading the selected tune, and tells
    /// which.
    pub fn enter(&mut self) -> Option<Kind> {
        let here = self.here();
        let row = here.rows.get(here.selected)?.clone();
        let kind = row.entry.kind;
        match kind {
            Kind::Folder => self.open_folder(row),
            Kind::Tune => {
                self.chosen = Some(here.queue());
                self.open_tune(row, Origin::Chosen);
            }
        }
        Some(kind)
    }

    fn open_folder(&mut self, row: Row) {
        let id = row.id();
        if self.folder.as_ref().is_some_and(|folder| folder.id == id) {
            return;
        }
        let collections = Arc::clone(&self.collections);
        self.folder = Some(Loading {
            name: self.label(&row),
            id,
            task: Task::start(move || open_folder(&collections, row)),
        });
    }

    fn open_tune(&mut self, row: Row, origin: Origin) {
        let name = self.label(&row);
        self.start_tune(name, row.id(), origin, move |collections| {
            collections[row.collection].fetch(&row.entry.path)
        });
    }

    /// Forgets any other tune on its way. The same one is not loaded twice.
    fn start_tune(
        &mut self,
        name: String,
        id: Id,
        origin: Origin,
        fetch: impl FnOnce(&[Box<dyn Collection>]) -> io::Result<Module> + Send + 'static,
    ) {
        if let Some((tune, old_origin)) = &mut self.tune
            && tune.id == id
        {
            *old_origin = origin;
            return;
        }
        let collections = Arc::clone(&self.collections);
        let task = Task::start(move || fetch(&collections));
        self.tune = Some((Loading { name, id, task }, origin));
    }

    /// Stops waiting for what [`loading`](Self::loading) names, and tells what
    /// that was.
    pub fn cancel(&mut self) -> Option<Kind> {
        let folder = self.folder.take().map(|_| Kind::Folder);
        folder.or_else(|| self.tune.take().map(|_| Kind::Tune))
    }

    /// The name of what is on its way.
    pub fn loading(&self) -> Option<&str> {
        let folder = self.folder.as_ref().map(|folder| &folder.name);
        let tune = self.tune.as_ref().map(|(tune, _)| &tune.name);
        folder.or(tune).map(String::as_str)
    }

    /// Whether there will be a tune to play, unless it fails.
    pub const fn is_tune_coming(&self) -> bool {
        self.tune.is_some()
    }

    /// Shows what has arrived, and tells what to act on. Never waits.
    pub fn poll(&mut self) -> Option<News> {
        self.poll_tune()
            .or_else(|| self.poll_folder())
            .or_else(|| (0..self.indexes.len()).find_map(|i| self.poll_index(i)))
    }

    fn poll_tune(&mut self) -> Option<News> {
        let (tune, origin) = self.tune.take()?;
        match (tune.poll(), origin) {
            (Err(tune), _) => {
                self.tune = Some((tune, origin));
                None
            }
            (Ok(Ok(module)), _) => {
                if matches!(origin, Origin::Chosen) {
                    self.queue = self.chosen.take();
                }
                Some(News::Tune(module, origin))
            }
            (Ok(Err(why)), Origin::Chosen) => Some(could_not_open(&why)),
            (Ok(Err(why)), _) => Some(News::Trouble(Trouble::Skipped(why, origin))),
        }
    }

    fn poll_folder(&mut self) -> Option<News> {
        match self.folder.take()?.poll() {
            Err(folder) => self.folder = Some(folder),
            Ok(Ok(listing)) => self.trail.push(listing),
            Ok(Err(why)) => return Some(could_not_open(&why)),
        }
        None
    }

    /// Goes back the way the user came, which needs no loading.
    pub fn up(&mut self) {
        if self.trail.len() > 1 {
            // It must not open once the user is elsewhere.
            self.folder = None;
            self.trail.pop();
        }
    }

    /// Shows what matches `query`: in the current collection, or in all of them
    /// from the top level. Says which had to be left out, if one has a problem.
    ///
    /// # Errors
    /// Why there is nothing to search here.
    pub fn search(&mut self, query: &str) -> Result<Option<String>, String> {
        let (mut rows, mut found, mut searched) = (vec![], 0, false);
        let mut problem = None;
        for i in self.search_scope() {
            if let Some(entries) = self.collections[i].search(query) {
                searched = true;
                found += entries.len();
                rows.extend(self::rows(i, entries).into_iter().take(MOST_RESULTS));
            } else if let Some(why) = self.indexes[i].why_missing() {
                problem = problem.or(Some((i, why.to_string())));
            }
        }
        if !searched {
            let why = problem.map(|(_, why)| why);
            return Err(why.unwrap_or_else(|| "nothing here can be searched".into()));
        }
        self.folder = None;
        self.close_search();
        let query = query.to_string();
        let place = Place::Results { query, found };
        self.trail.push(Listing::new(place, rows));
        Ok(problem.map(|(i, why)| format!("{}: {why}", self.collections[i].name())))
    }

    /// Returns to the folder the search began in.
    pub fn close_search(&mut self) {
        if matches!(self.here().place, Place::Results { .. }) {
            self.up();
        }
    }

    /// Starts loading the tune after the latest one, starting over at the end. If
    /// that fails, the next call moves on.
    pub fn next_tune(&mut self) {
        let mut new = None;
        let queue = match &mut self.queue {
            Some(queue) => queue,
            None => new.insert(self.here().queue()),
        };
        let latest = queue.rows.get(queue.current).map(Row::id);
        let (Some(latest), Some(row)) = (latest, queue.advance()) else {
            return;
        };
        // Only now, as a place without tunes is no queue.
        self.queue = new.or(self.queue.take());
        self.here_mut().follow(&latest, &row.id());
        self.open_tune(row, Origin::Next);
    }

    /// Starts loading a tune from a playlist.
    pub fn load(&mut self, source: &str, turn: Turn) {
        let name = extract_filename(source);
        let source = source.to_string();
        let id = Id::Source(source.clone());
        self.start_tune(name, id, Origin::Playlist(turn), move |collections| {
            collection::fetch(collections, &source)
        });
    }

    /// How long the current subsong lasts, if any collection knows the tune.
    pub fn song_length(&self, tune: &TuneInfo) -> Option<Duration> {
        self.collections
            .iter()
            .find_map(|collection| collection.song_length(tune))
    }

    pub fn view(&self) -> View {
        let here = self.here();
        let label = |row: &Row| (self.label(row), row.entry.kind);
        View {
            title: self.title(),
            rows: here.rows.iter().map(label).collect(),
            selected: (!here.rows.is_empty()).then_some(here.selected),
        }
    }

    fn label(&self, row: &Row) -> String {
        self.collections[row.collection].label(&row.entry)
    }

    fn title(&self) -> String {
        let here = self.here();
        match &here.place {
            Place::Top => "Collections (/ to search)".into(),
            Place::Folder { collection, path } => {
                let name = self.collections[*collection].name();
                if path.is_empty() {
                    name.into()
                } else {
                    format!("{name}: {path}")
                }
            }
            Place::Results { query, found } if *found > here.rows.len() => {
                format!("Search: {query} (first {} of {found})", here.rows.len())
            }
            Place::Results { query, found } => format!("Search: {query} ({found} found)"),
        }
    }

    /// The collections to search. Results are not a place of their own: a new
    /// search covers what the last one did.
    fn search_scope(&self) -> Range<usize> {
        let folder = self
            .trail
            .iter()
            .rev()
            .find_map(|listing| match listing.place {
                Place::Results { .. } => None,
                Place::Top => Some(0..self.collections.len()),
                Place::Folder { collection, .. } => Some(collection..collection + 1),
            });
        folder.unwrap_or_default()
    }

    fn here(&self) -> &Listing {
        &self.trail[self.trail.len() - 1]
    }

    fn here_mut(&mut self) -> &mut Listing {
        let last = self.trail.len() - 1;
        &mut self.trail[last]
    }
}

impl Listing {
    const fn new(place: Place, rows: Vec<Row>) -> Self {
        Self {
            place,
            rows,
            selected: 0,
        }
    }

    /// Everything here, with the selected row as the latest to play.
    fn queue(&self) -> Queue {
        Queue {
            rows: self.rows.clone(),
            current: self.selected,
        }
    }

    /// Moves the selection along with the music, unless the user has moved it, or
    /// is somewhere else.
    fn follow(&mut self, from: &Id, to: &Id) {
        let is_on = self.rows.get(self.selected).map(Row::id).as_ref() == Some(from);
        if is_on && let Some(i) = self.rows.iter().position(|row| row.id() == *to) {
            self.selected = i;
        }
    }
}

impl Queue {
    /// Moves on to the next tune, starting over at the end.
    fn advance(&mut self) -> Option<Row> {
        let count = self.rows.len();
        self.current = (1..count)
            .map(|offset| (self.current + offset) % count)
            .find(|&i| self.rows[i].entry.kind == Kind::Tune)?;
        Some(self.rows[self.current].clone())
    }
}

impl Row {
    fn id(&self) -> Id {
        Id::Entry {
            collection: self.collection,
            path: self.entry.path.clone(),
        }
    }
}

fn open_folder(collections: &[Box<dyn Collection>], row: Row) -> io::Result<Listing> {
    let (collection, path) = (row.collection, row.entry.path);
    let rows = rows(collection, collections[collection].list(&path)?);
    Ok(Listing::new(Place::Folder { collection, path }, rows))
}

fn could_not_open(why: &io::Error) -> News {
    News::Trouble(Trouble::Problem(format!("Could not open: {why}")))
}

fn rows(collection: usize, entries: Vec<Entry>) -> Vec<Row> {
    let row = |entry| Row { collection, entry };
    entries.into_iter().map(row).collect()
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use crate::collection::testing::wait_until;

    /// Opens what is selected, and waits for it.
    pub fn enter(browser: &mut Browser) -> Result<Option<Module>, String> {
        browser.enter();
        arrival(browser)
    }

    /// What comes of whatever was started: a tune, or `None` if it just shows.
    pub fn arrival(browser: &mut Browser) -> Result<Option<Module>, String> {
        let mut news = None;
        wait_until(|| {
            news = browser.poll();
            news.is_some() || browser.loading().is_none()
        });
        match news {
            None => Ok(None),
            Some(News::Tune(module, _)) => Ok(Some(module)),
            Some(News::Trouble(Trouble::Skipped(why, _))) => Err(why.to_string()),
            Some(News::Trouble(Trouble::Problem(why))) => Err(why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{arrival, enter};
    use super::*;
    use crate::collection::testing::{Gate, Shelf, wait_until};

    fn browser() -> Browser {
        Browser::new(vec![
            Shelf::with_index("Games", &["a/one", "a/two", "a/z/deep", "broken/x", "zeta"]),
            Shelf::plain("Mine", &["one", "own"]),
        ])
    }

    /// What is on screen: the title, the rows, and the selected row.
    fn screen(browser: &Browser) -> (String, Vec<String>, Option<usize>) {
        let view = browser.view();
        let rows = view.rows.into_iter().map(|(label, _)| label).collect();
        (view.title, rows, view.selected)
    }

    /// Selects and enters the row saying `label`.
    fn open(browser: &mut Browser, label: &str) -> Option<String> {
        choose(browser, label);
        enter(browser).unwrap().map(|module| module.source)
    }

    fn choose(browser: &mut Browser, label: &str) {
        let (_, rows, _) = screen(browser);
        let wanted = rows.iter().position(|row| row == label).unwrap();
        while screen(browser).2 > Some(wanted) {
            browser.select_prev();
        }
        while screen(browser).2 < Some(wanted) {
            browser.select_next();
        }
    }

    macro_rules! assert_screen {
        ($browser:expr, $title:expr, $rows:expr, $selected:expr) => {
            let rows: &[&str] = &$rows;
            let rows = rows.iter().map(ToString::to_string).collect();
            assert_eq!(screen(&$browser), ($title.to_string(), rows, $selected));
        };
    }

    #[test]
    fn collections_are_the_top_folders() {
        let browser = browser();
        assert_screen!(
            browser,
            "Collections (/ to search)",
            ["Games", "Mine"],
            Some(0)
        );
        assert!(
            browser
                .view()
                .rows
                .iter()
                .all(|(_, kind)| *kind == Kind::Folder)
        );
    }

    #[test]
    fn folders_open_and_tunes_load() {
        let mut browser = browser();
        assert_eq!(open(&mut browser, "Games"), None);
        assert_screen!(browser, "Games", ["a", "broken", "zeta"], Some(0));
        assert_eq!(open(&mut browser, "a"), None);
        assert_screen!(browser, "Games: a", ["z", "one", "two"], Some(0));
        assert_eq!(open(&mut browser, "two").as_deref(), Some("Games://a/two"));
    }

    #[test]
    fn up_returns_to_the_folder_just_left() {
        let mut browser = browser();
        open(&mut browser, "Games");
        open(&mut browser, "a");
        browser.up();
        assert_screen!(browser, "Games", ["a", "broken", "zeta"], Some(0));
        browser.up();
        open(&mut browser, "Mine");
        for _ in 0..3 {
            browser.up();
            assert_screen!(
                browser,
                "Collections (/ to search)",
                ["Games", "Mine"],
                Some(1)
            );
        }
    }

    /// Polls until `done`, whatever arrives.
    fn poll_until(browser: &mut Browser, mut done: impl FnMut(&mut Browser) -> bool) {
        wait_until(|| {
            browser.poll();
            done(browser)
        });
    }

    /// Prepares collections that do not fail, and waits for them.
    fn prepare(browser: &mut Browser) {
        browser.prepare(false);
        poll_until(browser, |browser| {
            let result = format!("{:?}", browser.search(""));
            browser.close_search();
            !result.contains("still loading")
        });
    }

    // Invariant: a failed listing keeps the folder, its rows and the selection.
    #[test]
    fn failed_listing_changes_nothing() {
        let mut browser = browser();
        open(&mut browser, "Games");
        choose(&mut browser, "broken");
        assert!(enter(&mut browser).is_err());
        assert_screen!(browser, "Games", ["a", "broken", "zeta"], Some(1));
    }

    // Invariant: whatever is started ends, and spoils nothing for the next.
    #[test]
    fn crash_is_reported_like_any_problem() {
        let mut browser = Browser::new(vec![Shelf::plain("Mine", &["crash", "one"])]);
        open(&mut browser, "Mine");
        assert!(enter(&mut browser).is_err());
        assert_screen!(browser, "Mine", ["crash", "one"], Some(0));
        assert_eq!(open(&mut browser, "one").as_deref(), Some("Mine://one"));
    }

    /// A browser in a collection where everything "stuck" waits for `gate`.
    fn browser_behind(gate: &Gate) -> Browser {
        let paths = ["stuck folder/x", "b/y", "a", "stuck tune"];
        let mut browser = Browser::new(vec![Shelf::gated("Slow", &paths, gate)]);
        open(&mut browser, "Slow");
        browser
    }

    /// Starts opening the row saying `label`.
    fn start(browser: &mut Browser, label: &str) {
        choose(browser, label);
        browser.enter();
    }

    // Invariant: after a cancel, everything is as it was.
    #[test]
    fn cancelled_things_never_arrive() {
        for label in ["stuck folder", "stuck tune"] {
            let gate = Gate::default();
            let mut browser = browser_behind(&gate);
            start(&mut browser, label);
            assert!(browser.loading().is_some());
            let before = screen(&browser);
            browser.cancel();
            gate.open();
            assert!(browser.loading().is_none());
            assert_eq!(open(&mut browser, "a").as_deref(), Some("Slow://a"));
            assert_eq!(
                (screen(&browser).0, screen(&browser).1),
                (before.0, before.1)
            );
        }
    }

    // Invariant: only the newest tune arrives, and only the newest folder.
    #[test]
    fn newest_choice_wins() {
        let gate = Gate::default();
        let mut browser = browser_behind(&gate);
        start(&mut browser, "stuck tune");
        assert_eq!(open(&mut browser, "a").as_deref(), Some("Slow://a"));
        start(&mut browser, "stuck folder");
        open(&mut browser, "b");
        assert_eq!(browser.view().title, "Slow: b");
        gate.open();
        assert_eq!(open(&mut browser, "y").as_deref(), Some("Slow://b/y"));
        assert_eq!(browser.view().title, "Slow: b");
    }

    macro_rules! leaving_tests {
        ($($name:ident: $leave:expr => $title:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let gate = Gate::default();
                    let mut browser = browser_behind(&gate);
                    prepare(&mut browser);
                    start(&mut browser, "stuck folder");
                    $leave(&mut browser);
                    gate.open();
                    assert!(arrival(&mut browser).unwrap().is_none());
                    assert_eq!(browser.view().title, $title);
                }
            )*
        };
    }

    // Invariant: a folder opens only where the user asked for it.
    leaving_tests! {
        going_up_drops_a_folder: Browser::up => "Collections (/ to search)",
        searching_drops_a_folder: |browser: &mut Browser| browser.search("a").unwrap() => "Search: a (1 found)",
    }

    #[test]
    fn closing_no_search_keeps_a_folder() {
        let gate = Gate::default();
        let top = vec![Shelf::gated("Slow", &["stuck folder/x"], &gate)];
        let mut browser = Browser::new(top);
        open(&mut browser, "Slow");
        start(&mut browser, "stuck folder");
        browser.close_search();
        gate.open();
        arrival(&mut browser).unwrap();
        assert_eq!(browser.view().title, "Slow: stuck folder");
    }

    #[test]
    fn tune_arrives_wherever_the_user_went() {
        let gate = Gate::default();
        let mut browser = browser_behind(&gate);
        start(&mut browser, "stuck tune");
        browser.up();
        gate.open();
        let tune = arrival(&mut browser).unwrap().unwrap();
        assert_eq!(tune.source, "Slow://stuck tune");
    }

    // Invariant: looking around never affects what plays next.
    #[test]
    fn folders_and_tunes_do_not_replace_each_other() {
        let gate = Gate::default();
        let mut browser = browser_behind(&gate);
        start(&mut browser, "stuck tune");
        start(&mut browser, "stuck folder");
        gate.open();
        assert_eq!(
            arrival(&mut browser).unwrap().unwrap().source,
            "Slow://stuck tune"
        );
        arrival(&mut browser).unwrap();
        assert_eq!(browser.view().title, "Slow: stuck folder");
    }

    #[test]
    fn cancel_stops_what_is_named_first() {
        let gate = Gate::default();
        let mut browser = browser_behind(&gate);
        start(&mut browser, "stuck tune");
        start(&mut browser, "stuck folder");
        for name in ["stuck folder", "stuck tune"] {
            assert_eq!(browser.loading(), Some(name));
            browser.cancel();
        }
        assert_eq!(browser.loading(), None);
    }

    // Holding Enter down must not start a download for every key press.
    #[test]
    fn opening_the_same_again_changes_nothing() {
        for label in ["stuck folder", "stuck tune"] {
            let gate = Gate::default();
            let mut browser = browser_behind(&gate);
            start(&mut browser, label);
            gate.wait_for_guests(1);
            for _ in 0..5 {
                browser.enter();
            }
            gate.open();
            arrival(&mut browser).unwrap();
            assert_eq!(gate.guests(), 1);
        }
        let gate = Gate::default();
        let mut browser = browser_behind(&gate);
        browser.load("Slow://stuck tune", Turn::default());
        gate.wait_for_guests(1);
        browser.load("Slow://stuck tune", Turn::default());
        gate.open();
        arrival(&mut browser).unwrap();
        assert_eq!(gate.guests(), 1);
    }

    #[test]
    fn refresh_follows_an_index_that_was_still_loading() {
        let gate = Gate::default();
        let mut browser = Browser::new(vec![Shelf::gated("stuck and broken", &[], &gate)]);
        browser.prepare(false);
        browser.prepare(true);
        gate.open();
        let mut news = None;
        wait_until(|| {
            news = browser.poll();
            news.is_some()
        });
        assert!(
            matches!(news, Some(News::Trouble(Trouble::Problem(why))) if why == "Refresh failed: broken")
        );
    }

    #[test]
    fn slow_index_is_explained_until_it_is_here() {
        let gate = Gate::default();
        let mut browser = Browser::new(vec![
            Shelf::gated("stuck", &["one"], &gate),
            Shelf::with_index("Fine", &["one"]),
        ]);
        browser.prepare(false);
        poll_until(&mut browser, |browser| {
            let left_out = browser.search("one");
            left_out == Ok(Some("stuck: still loading".into()))
        });
        assert_eq!(browser.view().rows, [("one*".into(), Kind::Tune)]);
        gate.open();
        poll_until(&mut browser, |browser| browser.search("one") == Ok(None));
        assert_eq!(browser.view().title, "Search: one (2 found)");
    }

    #[test]
    fn only_a_failed_refresh_is_news_and_only_once() {
        let gate = Gate::default();
        let mut browser = Browser::new(vec![Shelf::gated("stuck and broken", &[], &gate)]);
        browser.prepare(true);
        // The first is still at it.
        browser.prepare(true);
        gate.open();
        let mut problems = vec![];
        wait_until(|| {
            problems.extend(browser.poll());
            !problems.is_empty()
        });
        browser.prepare(false);
        wait_until(|| {
            problems.extend(browser.poll());
            browser.search("x") == Err("broken".into())
        });
        assert!(
            matches!(&problems[..], [News::Trouble(Trouble::Problem(why))] if why == "Refresh failed: broken")
        );
    }

    // Invariant: the selection is always a row, or there are none.
    #[test]
    fn selection_stays_on_the_rows() {
        let mut browser = browser();
        browser.select_prev();
        assert_eq!(browser.view().selected, Some(0));
        for _ in 0..5 {
            browser.select_next();
        }
        assert_eq!(browser.view().selected, Some(1));
        browser.select_prev();
        assert_eq!(browser.view().selected, Some(0));

        let mut empty = Browser::new(vec![]);
        empty.select_next();
        empty.select_prev();
        assert!(enter(&mut empty).unwrap().is_none());
        assert!(next_tune(&mut empty).unwrap().is_none());
        assert_eq!(empty.view().selected, None);
    }

    fn next_tune(browser: &mut Browser) -> Result<Option<Module>, String> {
        browser.next_tune();
        arrival(browser)
    }

    fn sources(browser: &mut Browser, count: usize) -> Vec<String> {
        let next = |_| next_tune(browser).unwrap().unwrap().source;
        (0..count).map(next).collect()
    }

    #[test]
    fn place_without_tunes_does_not_become_the_queue() {
        let mut browser = browser();
        assert!(next_tune(&mut browser).unwrap().is_none());
        enter(&mut browser).unwrap();
        assert!(next_tune(&mut browser).unwrap().is_some());
    }

    #[test]
    fn next_tune_skips_folders_and_starts_over() {
        let mut browser = browser();
        open(&mut browser, "Games");
        open(&mut browser, "a");
        choose(&mut browser, "one");
        assert_eq!(
            sources(&mut browser, 3),
            ["Games://a/two", "Games://a/one", "Games://a/two"]
        );
        assert_screen!(browser, "Games: a", ["z", "one", "two"], Some(2));
    }

    #[test]
    fn no_next_tune_without_another() {
        let mut browser = browser();
        assert!(next_tune(&mut browser).unwrap().is_none());
        open(&mut browser, "Games");
        choose(&mut browser, "zeta");
        assert!(next_tune(&mut browser).unwrap().is_none());
        assert_eq!(browser.view().selected, Some(2));
    }

    #[test]
    fn unreadable_tune_is_passed_the_next_time() {
        let mut browser = Browser::new(vec![Shelf::plain("Mine", &["a", "broken", "c"])]);
        open(&mut browser, "Mine");
        assert!(next_tune(&mut browser).is_err());
        assert_eq!(sources(&mut browser, 1), ["Mine://c"]);
    }

    #[test]
    fn results_are_browsed_and_played_like_a_folder() {
        let mut browser = browser();
        prepare(&mut browser);
        open(&mut browser, "Games");
        browser.search("a/").unwrap();
        assert_screen!(
            browser,
            "Search: a/ (3 found)",
            ["one*", "two*", "deep*"],
            Some(0)
        );
        assert_eq!(
            sources(&mut browser, 2),
            ["Games://a/two", "Games://a/z/deep"]
        );
        browser.search("none").unwrap();
        assert_screen!(browser, "Search: none (0 found)", [], None);
        browser.close_search();
        assert_screen!(browser, "Games", ["a", "broken", "zeta*"], Some(0));
        browser.close_search();
        assert_eq!(browser.view().title, "Games");
    }

    #[test]
    fn long_results_are_cut_and_say_so() {
        let names = (0..MOST_RESULTS + 1).map(|i| &*format!("tune {i}").leak());
        let names: Vec<&'static str> = names.collect();
        let mut browser = Browser::new(vec![Shelf::with_index("Many", &names)]);
        prepare(&mut browser);
        browser.search("tune").unwrap();
        let view = browser.view();
        assert_eq!(view.title, "Search: tune (first 100 of 101)");
        assert_eq!(view.rows.len(), 100);
        browser.search("tune 100").unwrap();
        assert_eq!(browser.view().title, "Search: tune 100 (1 found)");
    }

    // Invariant: many matches in one collection never hide those in another.
    #[test]
    fn every_collection_has_its_share_of_results() {
        let names = (0..MOST_RESULTS + 1).map(|i| &*format!("tune {i}").leak());
        let names: Vec<&'static str> = names.collect();
        let mut browser = Browser::new(vec![
            Shelf::with_index("Many", &names),
            Shelf::with_index("Few", &["tune"]),
        ]);
        prepare(&mut browser);
        browser.search("tune").unwrap();
        let view = browser.view();
        assert_eq!(view.title, "Search: tune (first 101 of 102)");
        assert_eq!(view.rows.last().unwrap().0, "tune*");
    }

    #[test]
    fn search_covers_the_current_collection_or_all() {
        let mut browser = Browser::new(vec![
            Shelf::with_index("A", &["one", "two"]),
            Shelf::plain("B", &["one"]),
            Shelf::with_index("C", &["one"]),
        ]);
        prepare(&mut browser);
        browser.search("one").unwrap();
        // Searching again from the results still covers everything.
        browser.search("one").unwrap();
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "A://one");
        assert_eq!(sources(&mut browser, 1), ["C://one"]);
        browser.up();
        open(&mut browser, "C");
        browser.search("one").unwrap();
        assert_eq!(browser.view().title, "Search: one (1 found)");
    }

    // Invariant: a collection without an index still browses and plays.
    #[test]
    fn collection_without_an_index_cannot_be_searched() {
        let mut browser = browser();
        prepare(&mut browser);
        open(&mut browser, "Mine");
        assert_eq!(
            browser.search("one"),
            Err("nothing here can be searched".into())
        );
        assert_screen!(browser, "Mine", ["one", "own"], Some(0));
        assert_eq!(open(&mut browser, "own").as_deref(), Some("Mine://own"));
    }

    #[test]
    fn missing_index_is_explained_and_harms_nothing_else() {
        let mut browser = Browser::new(vec![
            Shelf::with_index("broken", &["one"]),
            Shelf::with_index("Fine", &["one"]),
        ]);
        browser.prepare(false);
        poll_until(&mut browser, |browser| {
            browser.search("one") == Ok(Some("broken: broken".into()))
                && browser.view().rows.len() == 1
        });
        assert_eq!(browser.view().title, "Search: one (1 found)");
        browser.up();
        open(&mut browser, "broken");
        assert_eq!(browser.search("one"), Err("broken".into()));
    }

    #[test]
    fn playlist_sources_and_lengths_come_from_any_collection() {
        let mut browser = browser();
        browser.load("Mine://own", Turn::default());
        assert_eq!(arrival(&mut browser).unwrap().unwrap().bytes, b"own");
        browser.load("Mine://none", Turn::default());
        assert!(arrival(&mut browser).is_err());
        assert_eq!(browser.song_length(&TuneInfo::default()), None);
        prepare(&mut browser);
        assert_eq!(
            browser.song_length(&TuneInfo::default()),
            Some(Shelf::LENGTH)
        );
    }
}
