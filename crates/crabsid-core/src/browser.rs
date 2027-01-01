// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Finding music across all collections, by folder or by search, and loading it.

use crate::arrangement::{Arrangement, Order, Row};
use crate::collection::{Collection, Entry, Finder, Kind};
use crate::engine::{Module, TuneInfo};
use crate::list::{Item, List, Place, Track};
use crate::playlist::PlaylistEntry;
use crate::search::{Results, Search, items};
use crate::task::Task;
use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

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
    /// For those of them that are searched as one.
    finder: Option<Arc<dyn Finder>>,
    /// In the same order.
    indexes: Vec<Index>,
    /// The way here from the top, which going up retraces. Never empty.
    trail: Vec<Listing>,
    /// The folder or results to show next, apart from the tune: looking around must
    /// not affect the music.
    opening: Option<Loading<Place, (Results, Sorting)>>,
    tune: Option<Loading<Track, Module>>,
    /// The order that the user wants things in.
    order: Option<Order>,
    /// Counts what may have changed what is known, such as an index that arrives.
    edition: usize,
    /// What is on screen, in its new order.
    sorted: Option<Resorting>,
}

/// A list on screen on its way to another order.
struct Resorting {
    list: List,
    sorting: Sorting,
    task: Task<List>,
}

/// An order, and how much was known then. Without one, things are as they come.
pub type Sorting = Option<(Order, usize)>;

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
    /// Whether it has been loaded.
    is_here: bool,
}

impl Index {
    fn poll(&mut self) -> Option<News> {
        match self.loading.take()?.poll() {
            Err(loading) => self.loading = Some(loading),
            Ok(Ok(())) => {
                self.problem = None;
                self.is_here = true;
            }
            Ok(Err(why)) => {
                let news = News::Problem(format!("Refresh failed: {why}"));
                self.problem = Some(why.to_string());
                return self.is_refresh.then_some(news);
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

/// Something on its way, which the user knows by `name`.
struct Loading<K, T> {
    what: K,
    name: String,
    task: Task<T>,
}

impl<K, T: Send + 'static> Loading<K, T> {
    /// As [`Task::poll`].
    fn poll(self) -> Result<(K, io::Result<T>), Self> {
        let Self { what, name, task } = self;
        match task.poll() {
            Ok(result) => Ok((what, result)),
            Err(task) => Err(Self { what, name, task }),
        }
    }
}

/// What there is to act on. Folders and results just appear.
pub enum News {
    /// What came of the tune being fetched.
    Tune(io::Result<Module>),
    /// The user has to be told. The music is not affected.
    Problem(String),
}

/// One screenful of choices.
struct Listing {
    list: List,
    /// The selected item, wherever it is on screen. Means nothing in an empty list.
    selected: usize,
    /// What was searched only in part, if anything.
    note: Option<String>,
    sorting: Sorting,
}

/// What to draw, but for the [`rows`](crate::Session::rows).
pub struct View {
    /// Where the user is.
    pub title: String,
    /// Whether this is the list of all collections.
    pub is_top: bool,
    /// How many rows there are, which may be very many.
    pub len: usize,
    /// The selected row, if there are any.
    pub selected: Option<usize>,
    /// The order asked for, if not that of the place itself.
    pub order: Option<Order>,
    /// What may be missing from search results. It may be so every time, so do not
    /// make a fuss about it.
    pub note: Option<String>,
}

impl Browser {
    /// Starts at the top level, without waiting for any index.
    pub fn new(collections: Vec<Box<dyn Collection>>) -> Self {
        let tops = collections.iter().enumerate();
        let tops = tops.map(|(collection, it)| Item {
            collection,
            entry: Entry::top(it.name()),
            tune: None,
        });
        Self {
            trail: vec![Listing::new(
                List::new(Place::Top, tops.collect()),
                None,
                None,
            )],
            indexes: collections.iter().map(|_| Index::default()).collect(),
            collections: collections.into(),
            finder: None,
            opening: None,
            tune: None,
            order: None,
            edition: 0,
            sorted: None,
        }
    }

    /// Searches the first collections as one from the top level.
    pub fn with_finder(self, finder: Box<dyn Finder>) -> Self {
        let finder = Some(finder.into());
        Self { finder, ..self }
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
        let was_loading = self.indexes[i].loading.is_some();
        let news = self.indexes[i].poll();
        if was_loading && self.indexes[i].loading.is_none() {
            // Even a failed one may have brought something.
            self.edition += 1;
        }
        if self.indexes[i].loading.is_none() && self.indexes[i].refresh_next {
            self.load_index(i, true);
        }
        news
    }

    /// Starts showing things in another order, here and wherever the user goes.
    pub fn sort(&mut self, order: Option<Order>) {
        self.order = order;
        self.keep_sorted();
    }

    /// What is on screen.
    pub fn list(&self) -> &List {
        &self.here().list
    }

    /// How to sort `order` by all that is known now.
    pub fn sorting_by(&self, order: Option<Order>) -> Sorting {
        order.map(|order| (order, self.edition))
    }

    /// How places should be sorted now.
    fn sorting(&self) -> Sorting {
        self.sorting_by(self.order)
    }

    /// Sorts what is on screen again if something has changed. One at a time, as the
    /// user may be quicker; the next [`poll`](Self::poll) catches up.
    fn keep_sorted(&mut self) {
        let here = self.here();
        // Collections are where the user put them.
        let is_top = matches!(here.list.place(), Place::Top);
        let sorting = self.sorting();
        if is_top || here.sorting == sorting || self.sorted.is_some() {
            return;
        }
        let list = here.list.clone();
        let collections = Arc::clone(&self.collections);
        let unsorted = list.clone();
        self.sorted = Some(Resorting {
            list,
            sorting,
            task: Task::start(move || Ok(arrange(&collections, &unsorted, sorting))),
        });
    }

    /// Selects `row`, or the last one if there are fewer.
    pub fn select(&mut self, row: usize) {
        self.here_mut().select(row);
    }

    /// Starts opening the selected folder. A tune is left to the caller, with the
    /// list and the row it is in.
    pub fn enter(&mut self) -> Option<(List, usize)> {
        let here = self.here();
        let row = here.selected_row()?;
        let item = here.list.item(row)?;
        if item.entry.kind == Kind::Tune {
            return Some((here.list.clone(), row));
        }
        self.open_folder(item.clone());
        None
    }

    fn open_folder(&mut self, item: Item) {
        let (collection, path) = (item.collection, item.entry.path);
        let place = Place::Folder {
            collection,
            path: path.clone(),
        };
        let collections = Arc::clone(&self.collections);
        self.open(place.clone(), item.entry.name, move || {
            let entries = collections[collection].list(&path)?;
            Ok(Results {
                list: List::new(place, items(collection, entries).collect()),
                note: None,
                left_out: None,
            })
        });
    }

    /// Starts opening a place, instead of any other. The same one is not opened twice.
    fn open(
        &mut self,
        what: Place,
        name: String,
        work: impl FnOnce() -> io::Result<Results> + Send + 'static,
    ) {
        if self.opening.as_ref().is_none_or(|it| it.what != what) {
            let sorting = self.sorting();
            let collections = Arc::clone(&self.collections);
            let task = Task::start(move || {
                let mut results = work()?;
                results.list = arrange(&collections, &results.list, sorting);
                Ok((results, sorting))
            });
            self.opening = Some(Loading { what, name, task });
        }
    }

    /// Starts loading a tune, and forgets any other on its way. The same one is
    /// not loaded twice.
    pub fn fetch(&mut self, track: Track) {
        if self.tune.as_ref().is_some_and(|it| it.what == track) {
            return;
        }
        let collections = Arc::clone(&self.collections);
        let what = track.clone();
        let name = self.title_of(&track);
        let finder = self.finder.clone();
        let task = Task::start(move || track.fetch(&collections, finder.as_deref()));
        self.tune = Some(Loading { what, name, task });
    }

    fn title_of(&self, track: &Track) -> String {
        let row = Row::new(track.name(), Kind::Tune);
        let known = track
            .place()
            .and_then(|(collection, path)| self.collections[collection].describe(path));
        match known {
            Some(details) => row.with(details).title,
            None => row.title,
        }
    }

    /// Moves the selection along with the music, unless the user has moved it, or
    /// is somewhere else.
    pub fn follow(&mut self, from: &Track, to: &Track) {
        let here = self.here_mut();
        if here.list.position(from) == Some(here.selected)
            && let Some(item) = here.list.position(to)
        {
            here.selected = item;
        }
    }

    /// Stops waiting for what [`loading`](Self::loading) names, and tells what
    /// that was.
    pub fn cancel(&mut self) -> Option<Kind> {
        let opening = self.opening.take().map(|_| Kind::Folder);
        opening.or_else(|| self.tune.take().map(|_| Kind::Tune))
    }

    /// Stops waiting for a tune, but not for a folder.
    pub fn forget_tune(&mut self) {
        self.tune = None;
    }

    #[cfg(test)]
    pub const fn has_tune(&self) -> bool {
        self.tune.is_some()
    }

    /// Whether anything is on its way, be it an index.
    pub fn is_busy(&self) -> bool {
        let indexes = self.indexes.iter().any(|index| index.loading.is_some());
        let is_loading = self.opening.is_some() || self.tune.is_some();
        indexes || is_loading || self.sorted.is_some()
    }

    /// The name of what is on its way.
    pub fn loading(&self) -> Option<&str> {
        let opening = self.opening.as_ref().map(|it| &it.name);
        let tune = self.tune.as_ref().map(|it| &it.name);
        opening.or(tune).map(String::as_str)
    }

    /// Shows what has arrived, and tells what to act on. Never waits.
    pub fn poll(&mut self) -> Option<News> {
        self.poll_tune()
            .or_else(|| self.poll_opening())
            .or_else(|| self.poll_sorted())
            .or_else(|| (0..self.indexes.len()).find_map(|i| self.poll_index(i)))
            .or_else(|| {
                self.keep_sorted();
                None
            })
    }

    /// Shows the new order, unless the user is elsewhere by now.
    fn poll_sorted(&mut self) -> Option<News> {
        let Resorting {
            list,
            sorting,
            task,
        } = self.sorted.take()?;
        let result = match task.poll() {
            Ok(result) => result,
            Err(task) => {
                self.sorted = Some(Resorting {
                    list,
                    sorting,
                    task,
                });
                return None;
            }
        };
        let here = self.here_mut();
        if !here.list.shares_items(&list) {
            return None;
        }
        // Even if it failed, or it would be tried for ever.
        here.sorting = sorting;
        match result {
            Ok(list) => here.list = list,
            Err(why) => return Some(News::Problem(format!("Could not sort: {why}"))),
        }
        None
    }

    fn poll_tune(&mut self) -> Option<News> {
        match self.tune.take()?.poll() {
            Ok((_, tune)) => Some(News::Tune(tune)),
            Err(tune) => {
                self.tune = Some(tune);
                None
            }
        }
    }

    fn poll_opening(&mut self) -> Option<News> {
        let (place, results) = match self.opening.take()?.poll() {
            Ok(arrived) => arrived,
            Err(opening) => {
                self.opening = Some(opening);
                return None;
            }
        };
        if let Place::Folder { collection, .. } = place
            && !self.indexes[collection].is_here
        {
            // It may have loaded the index to look in.
            self.edition += 1;
        }
        let is_search = matches!(place, Place::Results { .. });
        let problem = match results {
            Ok((results, sorting)) => self
                .show(results, sorting)
                .map(|it| format!("Not searched: {it}")),
            Err(why) if is_search => Some(format!("Search is not available: {why}")),
            Err(why) => Some(format!("Could not open: {why}")),
        };
        problem.map(News::Problem)
    }

    /// Tells what was left out.
    fn show(&mut self, results: Results, sorting: Sorting) -> Option<String> {
        let Results {
            list,
            note,
            left_out,
        } = results;
        // New results take the place of old ones.
        if matches!(list.place(), Place::Results { .. }) {
            self.close_search();
        }
        self.trail.push(Listing::new(list, note, sorting));
        left_out
    }

    /// Goes back the way the user came, which needs no loading.
    pub fn up(&mut self) {
        if self.trail.len() > 1 {
            // It must not open once the user is elsewhere.
            self.opening = None;
            self.trail.pop();
            self.keep_sorted();
        }
    }

    /// Starts looking for what matches `query`: in the current collection, or in all of
    /// them from the top level. What has to be left out is [news](News::Problem), and what
    /// is searched in part only noted in the [`view`](Self::view).
    pub fn search(&mut self, query: &str) {
        let scope = self.search_scope();
        let problems = self.indexes.iter();
        let problems = problems.map(|index| index.why_missing().map(Into::into));
        let search = Search {
            collections: Arc::clone(&self.collections),
            finder: self.finder.clone(),
            problems: problems.collect(),
            query: query.to_string(),
            scope,
        };
        let place = Place::Results {
            query: query.to_string(),
            scope,
        };
        self.open(place, format!("results for {query}"), || search.run());
    }

    /// Returns to the folder the search began in.
    pub fn close_search(&mut self) {
        if matches!(self.here().list.place(), Place::Results { .. }) {
            self.up();
        }
    }

    /// How long the current subsong lasts, if any collection knows the tune.
    pub fn song_length(&self, tune: &TuneInfo) -> Option<Duration> {
        self.collections
            .iter()
            .find_map(|collection| collection.song_length(tune))
    }

    pub fn view(&self) -> View {
        let here = self.here();
        View {
            title: self.title(),
            is_top: matches!(here.list.place(), Place::Top),
            len: here.list.len(),
            selected: here.selected_row(),
            order: self.order,
            note: here.note.clone(),
        }
    }

    /// Those of `rows` that there are, with what is known about them by now.
    pub fn rows(&self, rows: Range<usize>) -> Vec<Row> {
        let list = &self.here().list;
        let items = rows.map_while(|row| list.item(row));
        items
            .map(|item| describe(&self.collections, item))
            .collect()
    }

    /// What any collection knows about an entry of a playlist.
    pub fn describe(&self, entry: &PlaylistEntry) -> Row {
        let places = self.collections.iter();
        let places = places.filter_map(|it| Some((it, it.locate(&entry.source)?)));
        let places: Vec<_> = places.collect();
        let known = (places.iter()).find_map(|(it, path)| Some((it, it.describe(path)?)));
        let source = known.as_ref().map(|(it, _)| *it);
        let source = source.or_else(|| places.first().map(|(it, _)| it));
        let row = Row {
            subsong: entry.subsong,
            source: source.map(|it| it.name().into()),
            ..Row::new(&entry.display_name, Kind::Tune)
        };
        match known {
            Some((_, details)) => row.with(details),
            None => row,
        }
    }

    fn title(&self) -> String {
        let list = &self.here().list;
        match list.place() {
            Place::Top => "Collections".into(),
            Place::Folder { collection, path } => {
                let name = self.collections[*collection].name();
                if path.is_empty() {
                    name.into()
                } else {
                    format!("{name}: {path}")
                }
            }
            Place::Results { query, .. } => format!("Search: {query} ({} found)", list.len()),
        }
    }

    /// The collection to search, or `None` for all. Results are not a place of their
    /// own: a new search covers what the last one did.
    fn search_scope(&self) -> Option<usize> {
        let mut trail = self.trail.iter().rev();
        trail.find_map(|listing| match listing.list.place() {
            Place::Folder { collection, .. } => Some(*collection),
            Place::Top | Place::Results { .. } => None,
        })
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
    fn new(list: List, note: Option<String>, sorting: Sorting) -> Self {
        let mut listing = Self {
            list,
            selected: 0,
            note,
            sorting,
        };
        listing.select(0);
        listing
    }

    fn select(&mut self, row: usize) {
        let row = row.min(self.list.len().saturating_sub(1));
        self.selected = self.list.arrangement().item(row).unwrap_or(0);
    }

    fn selected_row(&self) -> Option<usize> {
        self.list.arrangement().row_of(self.selected)
    }
}

/// `list` in another order. May be slow, as it looks up every item.
fn arrange(collections: &[Box<dyn Collection>], list: &List, sorting: Sorting) -> List {
    let rows = list.items().map(|item| describe(collections, item));
    list.arranged(match sorting {
        Some((order, _)) => Arrangement::sorted(rows, order),
        None => Arrangement::plain(list.len()),
    })
}

/// What to show for `item`.
fn describe(collections: &[Box<dyn Collection>], item: &Item) -> Row {
    let collection = &collections[item.collection];
    let Entry { path, name, kind } = &item.entry;
    let row = Row {
        // At the top, it would only repeat the title.
        source: (!path.is_empty()).then(|| collection.name().into()),
        ..Row::new(name, *kind)
    };
    let details = match kind {
        Kind::Tune => collection.describe(path),
        Kind::Folder => None,
    };
    match details {
        Some(details) => row.with(details),
        None => row,
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use crate::collection::testing::wait_until;

    /// Opens what is selected, and waits for it.
    pub fn enter(browser: &mut Browser) -> Result<Option<Module>, String> {
        start_selected(browser);
        arrival(browser)
    }

    pub fn start_selected(browser: &mut Browser) {
        if let Some((list, row)) = browser.enter() {
            browser.fetch(list.track(row).unwrap());
        }
    }

    /// Searches, and waits for the results. Tells what the user has to know.
    pub fn search(browser: &mut Browser, query: &str) -> Option<String> {
        browser.search(query);
        arrival(browser).err()
    }

    /// The title and kind of each row.
    pub fn rows(browser: &Browser) -> Vec<(String, Kind)> {
        let rows = browser.rows(0..usize::MAX).into_iter();
        rows.map(|row| (row.title, row.kind)).collect()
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
            Some(News::Tune(tune)) => tune.map(Some).map_err(|why| why.to_string()),
            Some(News::Problem(why)) => Err(why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{arrival, enter, rows, search, start_selected};
    use super::*;
    use crate::collection::testing::{Gate, Shelf, wait_until};
    use crate::collection::{Found, Gap, Hit, TuneId};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn browser() -> Browser {
        Browser::new(vec![
            Shelf::with_index("Games", &["a/one", "a/two", "a/z/deep", "broken/x", "zeta"]),
            Shelf::plain("Mine", &["one", "own"]),
        ])
    }

    /// What is on screen: the title, the rows, and the selected row.
    fn screen(browser: &Browser) -> (String, Vec<String>, Option<usize>) {
        let view = browser.view();
        let titles = rows(browser).into_iter().map(|(title, _)| title);
        (view.title, titles.collect(), view.selected)
    }

    /// Selects and enters the row saying `label`.
    fn open(browser: &mut Browser, label: &str) -> Option<String> {
        choose(browser, label);
        enter(browser).unwrap().map(|module| module.source)
    }

    fn choose(browser: &mut Browser, label: &str) {
        let (_, rows, _) = screen(browser);
        let wanted = rows.iter().position(|row| row == label).unwrap();
        browser.select(wanted);
    }

    /// As arrow keys do.
    fn move_down(browser: &mut Browser) {
        browser.select(screen(browser).2.unwrap_or(0) + 1);
    }

    fn move_up(browser: &mut Browser) {
        browser.select(screen(browser).2.unwrap_or(0).saturating_sub(1));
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
        assert_screen!(browser, "Collections", ["Games", "Mine"], Some(0));
        assert!((rows(&browser).iter()).all(|(_, kind)| *kind == Kind::Folder));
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
            assert_screen!(browser, "Collections", ["Games", "Mine"], Some(1));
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
        poll_until(browser, |browser| !browser.is_busy());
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
        start_selected(browser);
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
        going_up_drops_a_folder: Browser::up => "Collections",
        searching_drops_a_folder: |browser: &mut Browser| drop(search(browser, "a")) => "Search: a (1 found)",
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
                start_selected(&mut browser);
            }
            gate.open();
            arrival(&mut browser).unwrap();
            assert_eq!(gate.guests(), 1);
        }
        let gate = Gate::default();
        let mut browser = browser_behind(&gate);
        browser.fetch(Track::from_source("Slow://stuck tune"));
        gate.wait_for_guests(1);
        browser.fetch(Track::from_source("Slow://stuck tune"));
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
        assert!(matches!(news, Some(News::Problem(why)) if why == "Refresh failed: broken"));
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
            let left_out = search(browser, "one");
            left_out.as_deref() == Some("Not searched: stuck: still loading")
        });
        assert_eq!(rows(&browser), [("one*".into(), Kind::Tune)]);
        gate.open();
        poll_until(&mut browser, |browser| search(browser, "one").is_none());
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
            search(&mut browser, "x").as_deref() == Some("Search is not available: broken")
        });
        assert!(matches!(&problems[..], [News::Problem(why)] if why == "Refresh failed: broken"));
    }

    // Invariant: the selection is always a row, or there are none.
    #[test]
    fn selection_stays_on_the_rows() {
        let mut browser = browser();
        move_up(&mut browser);
        assert_eq!(browser.view().selected, Some(0));
        for _ in 0..5 {
            move_down(&mut browser);
        }
        assert_eq!(browser.view().selected, Some(1));
        move_up(&mut browser);
        assert_eq!(browser.view().selected, Some(0));

        let mut empty = Browser::new(vec![]);
        move_down(&mut empty);
        move_up(&mut empty);
        assert!(enter(&mut empty).unwrap().is_none());
        assert_eq!(empty.view().selected, None);
    }

    /// What the browser hands over when the user enters a tune.
    fn listing(browser: &mut Browser) -> (Vec<String>, String) {
        let (list, row) = browser.enter().unwrap();
        let tunes = (0..list.len()).filter_map(|row| list.track(row));
        let names = tunes.map(|track| track.name().to_string()).collect();
        (names, list.track(row).unwrap().name().to_string())
    }

    #[test]
    fn tune_comes_with_the_others_there_but_no_folders() {
        let mut browser = browser();
        open(&mut browser, "Games");
        open(&mut browser, "a");
        choose(&mut browser, "two");
        assert_eq!(
            listing(&mut browser),
            (vec!["one".into(), "two".into()], "two".into())
        );
        assert!(browser.loading().is_none());
    }

    // Invariant: the selection stays where the user moved it.
    #[test]
    fn selection_follows_the_music_unless_moved() {
        let mut browser = browser();
        open(&mut browser, "Games");
        open(&mut browser, "a");
        choose(&mut browser, "one");
        let (list, _) = browser.enter().unwrap();
        let tracks = [1, 2].map(|row| list.track(row).unwrap());
        browser.follow(&tracks[0], &tracks[1]);
        assert_eq!(browser.view().selected, Some(2));
        browser.follow(&tracks[0], &tracks[1]);
        move_up(&mut browser);
        move_up(&mut browser);
        browser.follow(&tracks[1], &tracks[0]);
        assert_eq!(browser.view().selected, Some(0));
        browser.up();
        browser.follow(&tracks[0], &tracks[1]);
        assert_eq!(browser.view().selected, Some(0));
    }

    #[test]
    fn results_are_browsed_and_played_like_a_folder() {
        let mut browser = browser();
        prepare(&mut browser);
        open(&mut browser, "Games");
        assert_eq!(search(&mut browser, "a/"), None);
        assert_screen!(
            browser,
            "Search: a/ (3 found)",
            ["one*", "two*", "deep*"],
            Some(0)
        );
        choose(&mut browser, "two*");
        let names = ["one", "two", "deep"].map(String::from).to_vec();
        assert_eq!(listing(&mut browser), (names, "two".into()));
        let tune = enter(&mut browser).unwrap().unwrap();
        assert_eq!(tune.source, "Games://a/two");
        assert_eq!(search(&mut browser, "none"), None);
        assert_screen!(browser, "Search: none (0 found)", [], None);
        browser.close_search();
        assert_screen!(browser, "Games", ["a", "broken", "zeta*"], Some(0));
        browser.close_search();
        assert_eq!(browser.view().title, "Games");
    }

    // Invariant: no result is left out, however many there are.
    #[test]
    fn long_results_are_all_there() {
        const MANY: usize = 1000;
        let names = (0..MANY).map(|i| &*format!("tune {i}").leak());
        let names: Vec<&'static str> = names.collect();
        let mut browser = Browser::new(vec![
            Shelf::with_index("Many", &names),
            Shelf::with_index("Few", &["tune"]),
        ]);
        prepare(&mut browser);
        search(&mut browser, "tune");
        assert_eq!(browser.view().title, "Search: tune (1001 found)");
        assert_eq!(browser.view().len, MANY + 1);
        assert_eq!(rows(&browser)[MANY].0, "tune*");
    }

    /// Finds what it was made with, whatever the query, and counts the searches.
    struct FakeFinder {
        members: usize,
        hits: Vec<(usize, &'static str)>,
        gaps: Vec<Gap>,
        searches: Arc<AtomicUsize>,
    }

    impl Finder for FakeFinder {
        fn members(&self) -> usize {
            self.members
        }

        fn search(&self, _: &str) -> Found<Hit> {
            self.searches.fetch_add(1, Ordering::SeqCst);
            let hits = self.hits.iter().map(|(collection, path)| Hit {
                collection: *collection,
                entry: Entry::at(path, Kind::Tune),
                tune: format!("md5:{:032x}", 0).parse().ok(),
            });
            Found {
                hits: hits.collect(),
                gaps: self.gaps.clone(),
            }
        }

        fn fetch(&self, _: &TuneId, collection: usize, path: &str) -> io::Result<Module> {
            let source = format!("found://{collection}/{path}");
            Ok(Module::new(source, vec![]))
        }
    }

    const fn gap(collection: usize, is_empty: bool) -> Gap {
        Gap {
            collection,
            is_empty,
        }
    }

    /// Collections A and B, searched as one, and C.
    fn browser_with(hits: &[(usize, &'static str)], gaps: &[Gap]) -> (Browser, Arc<AtomicUsize>) {
        let searches = Arc::default();
        let shelves = ["A", "B", "C"].map(|name| Shelf::with_index(name, &["one"]));
        let finder = FakeFinder {
            members: 2,
            hits: hits.to_vec(),
            gaps: gaps.to_vec(),
            searches: Arc::clone(&searches),
        };
        let mut browser = Browser::new(shelves.into()).with_finder(Box::new(finder));
        prepare(&mut browser);
        searches.store(0, Ordering::SeqCst);
        (browser, searches)
    }

    // Invariant: searching from the top asks once for all that are searched as one.
    #[test]
    fn members_are_searched_once_and_together() {
        let (mut browser, searches) = browser_with(&[(1, "one")], &[]);
        assert_eq!(search(&mut browser, "one"), None);
        assert_eq!(searches.load(Ordering::SeqCst), 1);
        assert_screen!(browser, "Search: one (2 found)", ["one*", "one*"], Some(0));
        assert_eq!(
            enter(&mut browser).unwrap().unwrap().source,
            "found://1/one"
        );
        move_down(&mut browser);
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "C://one");
        browser.up();
        open(&mut browser, "A");
        assert_eq!(search(&mut browser, "one"), None);
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "A://one");
        assert_eq!(searches.load(Ordering::SeqCst), 1);
    }

    // Invariant: a tune is the same row whether it was found or browsed to.
    #[test]
    fn cursor_follows_found_tunes_in_their_folder() {
        let shelves = vec![Shelf::with_index("A", &["one", "two"])];
        let finder = FakeFinder {
            members: 1,
            hits: vec![(0, "one"), (0, "two")],
            gaps: vec![],
            searches: Arc::default(),
        };
        let mut browser = Browser::new(shelves).with_finder(Box::new(finder));
        assert_eq!(search(&mut browser, ""), None);
        let (found, _) = browser.enter().unwrap();
        let found = [0, 1].map(|row| found.track(row).unwrap());
        browser.close_search();
        open(&mut browser, "A");
        browser.follow(&found[0], &found[1]);
        assert_eq!(browser.view().selected, Some(1));
    }

    macro_rules! gap_tests {
        ($($name:ident: $gaps:expr => $left_out:expr, $note:expr;)*) => {$(
            #[test]
            fn $name() {
                let (mut browser, _) = browser_with(&[(0, "one")], &$gaps);
                let left_out: Option<&str> = $left_out;
                let note: Option<&str> = $note;
                let left_out = left_out.map(|name| format!("Not searched: {name}"));
                assert_eq!(search(&mut browser, "one"), left_out);
                // The results are there in any case.
                assert_eq!(browser.view().len, 2);
                assert_eq!(browser.view().note.as_deref(), note);
                browser.close_search();
                assert_eq!(browser.view().note, None);
            }
        )*};
    }

    gap_tests! {
        nothing_missing: [] => None, None;
        searched_in_part: [gap(0, false)] => None, Some("Partly searched: A");
        both_in_part:
            [gap(0, false), gap(1, false)] => None, Some("Partly searched: A, B");
        left_out: [gap(1, true)] => Some("B"), None;
        one_of_each:
            [gap(0, false), gap(1, true)] => Some("B"), Some("Partly searched: A");
    }

    // Invariant: a search names every collection that it left out.
    #[test]
    fn all_that_were_left_out_are_named() {
        let (mut browser, _) = browser_with(&[], &[gap(0, true), gap(1, true)]);
        let left_out = search(&mut browser, "one").unwrap();
        let note = browser.view().note.unwrap_or_default();
        for name in ["A", "B"] {
            let is_named = left_out.contains(name) || note.contains(name);
            assert!(
                is_named,
                "{name} is neither in {left_out:?} nor in {note:?}"
            );
        }
    }

    #[test]
    fn nothing_to_search_is_an_error_even_with_a_finder() {
        let gate = Gate::default();
        let finder = FakeFinder {
            members: 1,
            hits: vec![],
            gaps: vec![gap(0, true)],
            searches: Arc::default(),
        };
        let shelves = vec![Shelf::gated("stuck", &["one"], &gate)];
        let mut browser = Browser::new(shelves).with_finder(Box::new(finder));
        browser.prepare(false);
        let problem = search(&mut browser, "one");
        assert_eq!(
            problem.as_deref(),
            Some("Search is not available: still loading")
        );
        gate.open();
    }

    #[test]
    fn search_covers_the_current_collection_or_all() {
        let mut browser = Browser::new(vec![
            Shelf::with_index("A", &["one", "two"]),
            Shelf::plain("B", &["one"]),
            Shelf::with_index("C", &["one"]),
        ]);
        prepare(&mut browser);
        assert_eq!(search(&mut browser, "one"), None);
        // Searching again from the results still covers everything.
        assert_eq!(search(&mut browser, "one"), None);
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "A://one");
        move_down(&mut browser);
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "C://one");
        browser.up();
        open(&mut browser, "C");
        assert_eq!(search(&mut browser, "one"), None);
        assert_eq!(browser.view().title, "Search: one (1 found)");
    }

    // Invariant: a collection without an index still browses and plays.
    #[test]
    fn collection_without_an_index_cannot_be_searched() {
        let mut browser = browser();
        prepare(&mut browser);
        open(&mut browser, "Mine");
        assert_eq!(
            search(&mut browser, "one").as_deref(),
            Some("Search is not available: nothing here can be searched")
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
            search(browser, "one").as_deref() == Some("Not searched: broken: broken")
                && browser.view().len == 1
        });
        assert_eq!(browser.view().title, "Search: one (1 found)");
        browser.up();
        open(&mut browser, "broken");
        let problem = search(&mut browser, "one");
        assert_eq!(problem.as_deref(), Some("Search is not available: broken"));
    }

    #[test]
    fn playlist_sources_and_lengths_come_from_any_collection() {
        let mut browser = browser();
        browser.fetch(Track::from_source("Mine://own"));
        assert_eq!(arrival(&mut browser).unwrap().unwrap().bytes, b"own");
        browser.fetch(Track::from_source("Mine://none"));
        assert!(arrival(&mut browser).is_err());
        assert_eq!(browser.song_length(&TuneInfo::default()), None);
        prepare(&mut browser);
        assert_eq!(
            browser.song_length(&TuneInfo::default()),
            Some(Shelf::LENGTH)
        );
    }
}
