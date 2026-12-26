// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Finding music across all collections, by folder or by search, and loading it.

use crate::collection::{self, Collection, Entry, Finder, Found, Gap, Hit, Kind, TuneId};
use crate::engine::{Module, TuneInfo};
use crate::playlist::extract_filename;
use crate::task::Task;
use std::io;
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
    /// For those of them that are searched as one.
    finder: Option<Arc<dyn Finder>>,
    /// In the same order.
    indexes: Vec<Index>,
    /// The way here from the top, which going up retraces. Never empty.
    trail: Vec<Listing>,
    /// The folder being opened, apart from the tune: looking around must not
    /// affect the music.
    folder: Option<Loading<Listing>>,
    tune: Option<Loading<Module>>,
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

/// A tune or folder on its way.
struct Loading<T> {
    what: Track,
    task: Task<T>,
}

/// Tells a place from any other.
#[derive(Clone, PartialEq, Eq)]
enum Id {
    Entry {
        collection: usize,
        path: String,
        /// What was found there, if the user searched everywhere.
        tune: Option<TuneId>,
    },
    Source(String),
}

/// A tune that can be loaded, wherever it is.
#[derive(Clone)]
pub struct Track {
    /// What the user knows it by.
    name: String,
    id: Id,
}

impl Track {
    /// What a playlist names, by path or URL.
    pub fn from_source(source: &str) -> Self {
        Self {
            name: extract_filename(source),
            id: Id::Source(source.to_string()),
        }
    }

    #[cfg(test)]
    pub fn name(&self) -> &str {
        &self.name
    }

    fn fetch(
        &self,
        collections: &[Box<dyn Collection>],
        finder: Option<&dyn Finder>,
    ) -> io::Result<Module> {
        match &self.id {
            Id::Entry {
                collection,
                path,
                tune,
            } => {
                let found = finder.zip(tune.as_ref());
                let exact = found.and_then(|(finder, tune)| finder.fetch(tune).ok());
                // Edited files, and those newer than their list, are no longer what was
                // found, but the best there is.
                exact.map_or_else(|| collections[*collection].fetch(path), Ok)
            }
            Id::Source(source) => collection::fetch(collections, source),
        }
    }
}

/// The same place, whatever it is called there.
impl PartialEq for Track {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: Send + 'static> Loading<T> {
    /// As [`Task::poll`].
    fn poll(self) -> Result<io::Result<T>, Self> {
        let Self { what, task } = self;
        task.poll().map_err(|task| Self { what, task })
    }
}

/// What there is to act on. Folders just appear.
pub enum News {
    /// What came of the tune being fetched.
    Tune(io::Result<Module>),
    /// The user has to be told. The music is not affected.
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
    Folder {
        collection: usize,
        path: String,
    },
    Results {
        query: String,
        found: usize,
        /// What was searched only in part, if anything.
        note: Option<String>,
    },
}

/// What is gathered from several collections.
#[derive(Default)]
struct Matches {
    rows: Vec<Row>,
    found: usize,
    /// Whether there was anything to search in.
    is_searched: bool,
    gaps: Vec<Gap>,
}

#[derive(Clone)]
struct Row {
    collection: usize,
    entry: Entry,
    /// Which tune it is, if a [`Finder`] found it.
    tune: Option<TuneId>,
}

/// What to draw.
pub struct View {
    /// Where the user is.
    pub title: String,
    /// Whether this is the list of all collections.
    pub is_top: bool,
    /// What each row says and is.
    pub rows: Vec<(String, Kind)>,
    /// The selected row, if there are any.
    pub selected: Option<usize>,
    /// What may be missing from search results. It may be so every time, so do not
    /// make a fuss about it.
    pub note: Option<String>,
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
                tune: None,
            })
            .collect();
        Self {
            indexes: collections.iter().map(|_| Index::default()).collect(),
            trail: vec![Listing::new(Place::Top, rows)],
            collections: collections.into(),
            finder: None,
            folder: None,
            tune: None,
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
        let news = self.indexes[i].poll();
        if self.indexes[i].loading.is_none() && self.indexes[i].refresh_next {
            self.load_index(i, true);
        }
        news
    }

    /// Selects `row`, or the last one if there are fewer.
    pub fn select(&mut self, row: usize) {
        let here = self.here_mut();
        here.selected = row.min(here.rows.len().saturating_sub(1));
    }

    /// Starts opening the selected folder. A tune is left to the caller, with the
    /// others here and its place among them.
    pub fn enter(&mut self) -> Option<(Vec<Track>, usize)> {
        let here = self.here();
        let row = here.rows.get(here.selected)?;
        match row.entry.kind {
            Kind::Folder => {
                self.open_folder(row.clone());
                None
            }
            Kind::Tune => Some((
                self.tracks(&here.rows),
                self.tracks(&here.rows[..here.selected]).len(),
            )),
        }
    }

    fn tracks(&self, rows: &[Row]) -> Vec<Track> {
        rows.iter()
            .filter(|row| row.entry.kind == Kind::Tune)
            .map(|row| self.track(row))
            .collect()
    }

    fn track(&self, row: &Row) -> Track {
        Track {
            name: self.label(row),
            id: row.id(),
        }
    }

    fn open_folder(&mut self, row: Row) {
        let what = self.track(&row);
        if self.folder.as_ref().is_some_and(|it| it.what == what) {
            return;
        }
        let collections = Arc::clone(&self.collections);
        let task = Task::start(move || open_folder(&collections, row));
        self.folder = Some(Loading { what, task });
    }

    /// Starts loading a tune, and forgets any other on its way. The same one is
    /// not loaded twice.
    pub fn fetch(&mut self, track: Track) {
        if self.tune.as_ref().is_some_and(|it| it.what == track) {
            return;
        }
        let collections = Arc::clone(&self.collections);
        let what = track.clone();
        let finder = self.finder.clone();
        let task = Task::start(move || track.fetch(&collections, finder.as_deref()));
        self.tune = Some(Loading { what, task });
    }

    /// Moves the selection along with the music, unless the user has moved it, or
    /// is somewhere else.
    pub fn follow(&mut self, from: &Track, to: &Track) {
        let here = self.here_mut();
        let row_of = |track: &Track| here.rows.iter().position(|row| row.has(track));
        if row_of(from) == Some(here.selected)
            && let Some(row) = row_of(to)
        {
            here.selected = row;
        }
    }

    /// Stops waiting for what [`loading`](Self::loading) names, and tells what
    /// that was.
    pub fn cancel(&mut self) -> Option<Kind> {
        let folder = self.folder.take().map(|_| Kind::Folder);
        folder.or_else(|| self.tune.take().map(|_| Kind::Tune))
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
        indexes || self.folder.is_some() || self.tune.is_some()
    }

    /// The name of what is on its way.
    pub fn loading(&self) -> Option<&str> {
        let folder = self.folder.as_ref().map(|folder| &folder.what);
        let tune = self.tune.as_ref().map(|tune| &tune.what);
        folder.or(tune).map(|what| what.name.as_str())
    }

    /// Shows what has arrived, and tells what to act on. Never waits.
    pub fn poll(&mut self) -> Option<News> {
        self.poll_tune()
            .or_else(|| self.poll_folder())
            .or_else(|| (0..self.indexes.len()).find_map(|i| self.poll_index(i)))
    }

    fn poll_tune(&mut self) -> Option<News> {
        match self.tune.take()?.poll() {
            Ok(tune) => Some(News::Tune(tune)),
            Err(tune) => {
                self.tune = Some(tune);
                None
            }
        }
    }

    fn poll_folder(&mut self) -> Option<News> {
        match self.folder.take()?.poll() {
            Err(folder) => self.folder = Some(folder),
            Ok(Ok(listing)) => self.trail.push(listing),
            Ok(Err(why)) => return Some(News::Problem(format!("Could not open: {why}"))),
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
    /// What was searched in part is only noted in the [`view`](Self::view).
    ///
    /// # Errors
    /// Why there is nothing to search here.
    pub fn search(&mut self, query: &str) -> Result<Option<String>, String> {
        let scope = self.search_scope();
        let mut matches = Matches::default();
        match scope {
            Some(collection) => self.search_one(&mut matches, collection, query),
            None => self.search_all(&mut matches, query),
        }
        // Of any other collection, only words about what is in this one are missing.
        let is_left_out =
            |gap: &Gap| gap.is_empty && scope.is_none_or(|scope| scope == gap.collection);
        let (left_out, partial): (Vec<_>, Vec<_>) = matches.gaps.into_iter().partition(is_left_out);
        if !matches.is_searched {
            let why = left_out.iter().find_map(|gap| self.why_missing(*gap));
            return Err(why.unwrap_or("nothing here can be searched").to_string());
        }
        let left_out = self.name_all(&left_out, ": ", "");
        let place = Place::Results {
            query: query.to_string(),
            found: matches.found,
            note: (self.name_all(&partial, " (", ")"))
                .map(|names| format!("Partly searched: {names}")),
        };
        self.folder = None;
        self.close_search();
        self.trail.push(Listing::new(place, matches.rows));
        Ok(left_out)
    }

    fn search_all(&self, matches: &mut Matches, query: &str) {
        let members = self.finder.as_ref().map_or(0, |finder| {
            matches.add_members(finder.members(), finder.search(query));
            finder.members()
        });
        for collection in members..self.collections.len() {
            self.search_one(matches, collection, query);
        }
    }

    fn search_one(&self, matches: &mut Matches, collection: usize, query: &str) {
        if let Some(found) = self.collections[collection].search(query) {
            matches.add(collection, found);
        } else if self.indexes[collection].why_missing().is_some() {
            // Any other has nothing to search in, and never will.
            matches.gaps.push(Gap {
                collection,
                is_empty: true,
            });
        }
    }

    /// As [`explain`](Self::explain), for all `gaps`, if there are any.
    fn name_all(&self, gaps: &[Gap], before: &str, after: &str) -> Option<String> {
        let names = gaps.iter().map(|gap| self.explain(*gap, before, after));
        let names: Vec<_> = names.collect();
        (!names.is_empty()).then(|| names.join(", "))
    }

    /// The name, and the reason between `before` and `after` if there is one.
    fn explain(&self, gap: Gap, before: &str, after: &str) -> String {
        let name = self.collections[gap.collection].name();
        self.why_missing(gap).map_or_else(
            || name.to_string(),
            |why| format!("{name}{before}{why}{after}"),
        )
    }

    fn why_missing(&self, gap: Gap) -> Option<&str> {
        self.indexes[gap.collection].why_missing()
    }

    /// Returns to the folder the search began in.
    pub fn close_search(&mut self) {
        if matches!(self.here().place, Place::Results { .. }) {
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
        let label = |row: &Row| (self.label(row), row.entry.kind);
        View {
            title: self.title(),
            is_top: matches!(here.place, Place::Top),
            rows: here.rows.iter().map(label).collect(),
            selected: (!here.rows.is_empty()).then_some(here.selected),
            note: match &here.place {
                Place::Results { note, .. } => note.clone(),
                _ => None,
            },
        }
    }

    fn label(&self, row: &Row) -> String {
        self.collections[row.collection].label(&row.entry)
    }

    fn title(&self) -> String {
        let here = self.here();
        match &here.place {
            Place::Top => "Collections".into(),
            Place::Folder { collection, path } => {
                let name = self.collections[*collection].name();
                if path.is_empty() {
                    name.into()
                } else {
                    format!("{name}: {path}")
                }
            }
            Place::Results { query, found, .. } if *found > here.rows.len() => {
                format!("Search: {query} (first {} of {found})", here.rows.len())
            }
            Place::Results { query, found, .. } => format!("Search: {query} ({found} found)"),
        }
    }

    /// The collection to search, or `None` for all. Results are not a place of their
    /// own: a new search covers what the last one did.
    fn search_scope(&self) -> Option<usize> {
        let mut trail = self.trail.iter().rev();
        trail.find_map(|listing| match listing.place {
            Place::Folder { collection, .. } => Some(collection),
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

impl Matches {
    fn add(&mut self, collection: usize, found: Found) {
        self.is_searched = true;
        self.found += found.hits.len();
        let rows = rows(collection, found.hits);
        self.rows.extend(rows.into_iter().take(MOST_RESULTS));
        self.gaps.extend(found.gaps);
    }

    /// Adds what is in the first `members` collections, each with its own share.
    fn add_members(&mut self, members: usize, found: Found<Hit>) {
        let left_out = found.gaps.iter().filter(|gap| gap.is_empty).count();
        self.is_searched |= left_out < members;
        self.found += found.hits.len();
        let mut counts = vec![0; members];
        for hit in found.hits {
            counts[hit.collection] += 1;
            if counts[hit.collection] <= MOST_RESULTS {
                self.rows.push(hit.into());
            }
        }
        self.gaps.extend(found.gaps);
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
}

impl Row {
    fn id(&self) -> Id {
        Id::Entry {
            collection: self.collection,
            path: self.entry.path.clone(),
            tune: self.tune.clone(),
        }
    }

    /// Whether `track` is here, however the user came upon it.
    fn has(&self, track: &Track) -> bool {
        matches!(&track.id, Id::Entry { collection, path, .. }
            if *collection == self.collection && *path == self.entry.path)
    }
}

impl From<Hit> for Row {
    fn from(hit: Hit) -> Self {
        Self {
            collection: hit.collection,
            entry: hit.entry,
            tune: Some(hit.tune),
        }
    }
}

fn open_folder(collections: &[Box<dyn Collection>], row: Row) -> io::Result<Listing> {
    let (collection, path) = (row.collection, row.entry.path);
    let rows = rows(collection, collections[collection].list(&path)?);
    Ok(Listing::new(Place::Folder { collection, path }, rows))
}

fn rows(collection: usize, entries: Vec<Entry>) -> Vec<Row> {
    let row = |entry| Row {
        collection,
        entry,
        tune: None,
    };
    entries.into_iter().map(row).collect()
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
        if let Some((tracks, current)) = browser.enter() {
            browser.fetch(tracks[current].clone());
        }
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
    use super::testing::{arrival, enter, start_selected};
    use super::*;
    use crate::collection::testing::{Gate, Shelf, wait_until};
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
    fn listing(browser: &mut Browser) -> (Vec<String>, usize) {
        let (tracks, current) = browser.enter().unwrap();
        let names = tracks.iter().map(|track| track.name().to_string());
        (names.collect(), current)
    }

    #[test]
    fn tune_comes_with_the_others_there_but_no_folders() {
        let mut browser = browser();
        open(&mut browser, "Games");
        open(&mut browser, "a");
        choose(&mut browser, "two");
        assert_eq!(listing(&mut browser), (vec!["one".into(), "two".into()], 1));
        assert!(browser.loading().is_none());
    }

    // Invariant: the selection stays where the user moved it.
    #[test]
    fn selection_follows_the_music_unless_moved() {
        let mut browser = browser();
        open(&mut browser, "Games");
        open(&mut browser, "a");
        choose(&mut browser, "one");
        let (tracks, _) = browser.enter().unwrap();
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
        browser.search("a/").unwrap();
        assert_screen!(
            browser,
            "Search: a/ (3 found)",
            ["one*", "two*", "deep*"],
            Some(0)
        );
        choose(&mut browser, "two*");
        let names = ["one*", "two*", "deep*"].map(String::from).to_vec();
        assert_eq!(listing(&mut browser), (names, 1));
        let tune = enter(&mut browser).unwrap().unwrap();
        assert_eq!(tune.source, "Games://a/two");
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
                tune: format!("md5:{:032x}", 0).parse().unwrap(),
            });
            Found {
                hits: hits.collect(),
                gaps: self.gaps.clone(),
            }
        }

        /// As if every file had changed, which leaves only the paths.
        fn fetch(&self, _: &TuneId) -> io::Result<Module> {
            Err(io::ErrorKind::NotFound.into())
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
        browser.search("one").unwrap();
        assert_eq!(searches.load(Ordering::SeqCst), 1);
        assert_screen!(browser, "Search: one (2 found)", ["one*", "one*"], Some(0));
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "B://one");
        move_down(&mut browser);
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "C://one");
        browser.up();
        open(&mut browser, "A");
        browser.search("one").unwrap();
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
        browser.search("").unwrap();
        let (found, _) = browser.enter().unwrap();
        browser.close_search();
        open(&mut browser, "A");
        browser.follow(&found[0], &found[1]);
        assert_eq!(browser.view().selected, Some(1));
    }

    // Invariant: many matches in one member never hide those in another.
    #[test]
    fn every_member_has_its_share_of_results() {
        let mut hits = vec![(0, "many"); MOST_RESULTS + 1];
        hits.push((1, "few"));
        let (mut browser, _) = browser_with(&hits, &[]);
        browser.search("one").unwrap();
        assert_eq!(browser.view().title, "Search: one (first 102 of 103)");
        assert_eq!(browser.view().rows[MOST_RESULTS].0, "few*");
    }

    macro_rules! gap_tests {
        ($($name:ident: $gaps:expr => $left_out:expr, $note:expr;)*) => {$(
            #[test]
            fn $name() {
                let (mut browser, _) = browser_with(&[(0, "one")], &$gaps);
                let left_out: Option<&str> = $left_out;
                let note: Option<&str> = $note;
                assert_eq!(browser.search("one"), Ok(left_out.map(Into::into)));
                // The results are there in any case.
                assert_eq!(browser.view().rows.len(), 2);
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
        let left_out = browser.search("one").unwrap().unwrap();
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
        assert_eq!(browser.search("one"), Err("still loading".into()));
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
        browser.search("one").unwrap();
        // Searching again from the results still covers everything.
        browser.search("one").unwrap();
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "A://one");
        move_down(&mut browser);
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "C://one");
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
