// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Finding music across all collections: folders, search and what plays next.

use crate::collection::{self, Collection, Entry, Kind};
use crate::engine::{Module, TuneInfo};
use std::io;
use std::ops::Range;
use std::time::Duration;

/// More matches than anyone scrolls through, for each collection: one with many
/// must not hide the others.
const MOST_RESULTS: usize = 100;

/// Where the user is among the collections.
///
/// The top level has one folder per collection. Search results are a listing
/// like any other, so moving, opening and playing on work the same in both.
pub struct Browser {
    collections: Vec<Box<dyn Collection>>,
    /// Why a collection's index is missing, in the same order.
    problems: Vec<Option<String>>,
    /// The way here from the top, which going up retraces. Never empty.
    trail: Vec<Listing>,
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
            problems: collections.iter().map(|_| None).collect(),
            trail: vec![Listing::new(Place::Top, rows)],
            collections,
        }
    }

    /// Loads every index, or renews them all with `refresh`. May be slow.
    ///
    /// # Errors
    /// The first problem. Browsing still works, and so do the other indexes.
    pub fn prepare(&mut self, refresh: bool) -> io::Result<()> {
        let mut first = Ok(());
        for (collection, problem) in self.collections.iter_mut().zip(&mut self.problems) {
            let result = collection.prepare(refresh);
            *problem = result.as_ref().err().map(ToString::to_string);
            first = first.and(result);
        }
        first
    }

    pub fn select_next(&mut self) {
        let here = self.here_mut();
        here.selected = (here.selected + 1).min(here.rows.len().saturating_sub(1));
    }

    pub fn select_prev(&mut self) {
        let here = self.here_mut();
        here.selected = here.selected.saturating_sub(1);
    }

    /// Opens the selected folder, or loads the selected tune. May be slow.
    ///
    /// # Errors
    /// If it cannot be read; the user then stays where they are.
    pub fn enter(&mut self) -> io::Result<Option<Module>> {
        let here = self.here();
        let Some(Row { collection, entry }) = here.rows.get(here.selected) else {
            return Ok(None);
        };
        let collection = *collection;
        match entry.kind {
            Kind::Tune => self.collections[collection].fetch(&entry.path).map(Some),
            Kind::Folder => {
                let path = entry.path.clone();
                let entries = self.collections[collection].list(&path)?;
                let place = Place::Folder { collection, path };
                self.trail
                    .push(Listing::new(place, rows(collection, entries)));
                Ok(None)
            }
        }
    }

    /// Goes back the way the user came, which needs no loading.
    pub fn up(&mut self) {
        if self.trail.len() > 1 {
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
            } else if let Some(why) = &self.problems[i] {
                problem = problem.or(Some((i, why.clone())));
            }
        }
        if !searched {
            let why = problem.map(|(_, why)| why);
            return Err(why.unwrap_or_else(|| "nothing here can be searched".into()));
        }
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

    /// Selects and loads the tune after the selected one, starting over at the
    /// end. `None` if there is no other. May be slow.
    ///
    /// # Errors
    /// If it cannot be read. It stays selected, so that the next call moves on.
    pub fn next_tune(&mut self) -> io::Result<Option<Module>> {
        let here = self.here_mut();
        let count = here.rows.len();
        let next = (1..count)
            .map(|offset| (here.selected + offset) % count)
            .find(|&i| here.rows[i].entry.kind == Kind::Tune);
        let Some(next) = next else {
            return Ok(None);
        };
        here.selected = next;
        self.enter()
    }

    /// Loads a tune from a playlist. May be slow.
    ///
    /// # Errors
    /// If it cannot be read.
    pub fn fetch(&self, source: &str) -> io::Result<Module> {
        collection::fetch(&self.collections, source)
    }

    /// How long the current subsong lasts, if any collection knows the tune.
    pub fn song_length(&self, tune: &TuneInfo) -> Option<Duration> {
        self.collections
            .iter()
            .find_map(|collection| collection.song_length(tune))
    }

    pub fn view(&self) -> View {
        let here = self.here();
        let label = |row: &Row| {
            let label = self.collections[row.collection].label(&row.entry);
            (label, row.entry.kind)
        };
        View {
            title: self.title(),
            rows: here.rows.iter().map(label).collect(),
            selected: (!here.rows.is_empty()).then_some(here.selected),
        }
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
}

fn rows(collection: usize, entries: Vec<Entry>) -> Vec<Row> {
    let row = |entry| Row { collection, entry };
    entries.into_iter().map(row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::Shelf;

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
        browser.enter().unwrap().map(|module| module.source)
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

    // Invariant: a failed listing keeps the folder, its rows and the selection.
    #[test]
    fn failed_listing_changes_nothing() {
        let mut browser = browser();
        open(&mut browser, "Games");
        choose(&mut browser, "broken");
        assert!(browser.enter().is_err());
        assert_screen!(browser, "Games", ["a", "broken", "zeta"], Some(1));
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
        assert!(empty.enter().unwrap().is_none());
        assert!(empty.next_tune().unwrap().is_none());
        assert_eq!(empty.view().selected, None);
    }

    fn sources(browser: &mut Browser, count: usize) -> Vec<String> {
        let next = |_| browser.next_tune().unwrap().unwrap().source;
        (0..count).map(next).collect()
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
        assert!(browser.next_tune().unwrap().is_none());
        open(&mut browser, "Games");
        choose(&mut browser, "zeta");
        assert!(browser.next_tune().unwrap().is_none());
        assert_eq!(browser.view().selected, Some(2));
    }

    #[test]
    fn unreadable_tune_is_passed_the_next_time() {
        let mut browser = Browser::new(vec![Shelf::plain("Mine", &["a", "broken", "c"])]);
        open(&mut browser, "Mine");
        assert!(browser.next_tune().is_err());
        assert_eq!(sources(&mut browser, 1), ["Mine://c"]);
    }

    #[test]
    fn results_are_browsed_and_played_like_a_folder() {
        let mut browser = browser();
        browser.prepare(false).unwrap();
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
        browser.prepare(false).unwrap();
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
        browser.prepare(false).unwrap();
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
        browser.prepare(false).unwrap();
        browser.search("one").unwrap();
        // Searching again from the results still covers everything.
        browser.search("one").unwrap();
        assert_eq!(browser.enter().unwrap().unwrap().source, "A://one");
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
        browser.prepare(false).unwrap();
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
        assert!(browser.prepare(false).is_err());
        let left_out = browser.search("one").unwrap();
        assert_eq!(left_out.as_deref(), Some("broken: broken"));
        assert_eq!(browser.view().title, "Search: one (1 found)");
        browser.up();
        open(&mut browser, "broken");
        assert_eq!(browser.search("one"), Err("broken".into()));
    }

    #[test]
    fn playlist_sources_and_lengths_come_from_any_collection() {
        let mut browser = browser();
        assert_eq!(browser.fetch("Mine://own").unwrap().bytes, b"own");
        assert!(browser.fetch("Mine://none").is_err());
        assert_eq!(browser.song_length(&TuneInfo::default()), None);
        browser.prepare(false).unwrap();
        assert_eq!(
            browser.song_length(&TuneInfo::default()),
            Some(Shelf::LENGTH)
        );
    }
}
