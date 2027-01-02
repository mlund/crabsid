// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Finding music across all collections, by folder or by search, and loading it.

use crate::arrangement::{Arrangement, Order, Row};
use crate::collection::{Collection, Details, Entry, Finder, Kind};
use crate::engine::{Module, TuneInfo};
use crate::facets::{Builder, Facet, FacetView, Name, Narrowing, Picks, Table};
use crate::list::{Item, List, Place, Track};
use crate::playlist::PlaylistEntry;
use crate::search::{Results, Search, items};
use crate::sources::{SourceState, Sources};
use crate::task::{Task, take_done};
use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

/// Where the user is among the collections.
///
/// The top level has every tune of the ticked sources, or what is at the top of those that
/// are not searched as one. Search results are a listing
/// like any other, so moving, opening and playing on work the same in both.
///
/// Whatever may be slow is only started here; [`poll`](Self::poll) then tells
/// what came of it.
pub struct Browser {
    sources: Sources,
    /// For those of them that are searched as one.
    finder: Option<Arc<dyn Finder>>,
    /// The way here from the top, which going up retraces. Never empty.
    trail: Vec<Listing>,
    /// The folder or results to show next, apart from the tune: looking around must
    /// not affect the music.
    opening: Option<Loading<Place, Opened>>,
    /// Whether the user asked for the last search, rather than a tick.
    is_asked: bool,
    tune: Option<Loading<Track, Module>>,
    /// The order that the user wants things in.
    order: Option<Order>,
    /// What the user picked, which is in force only while the facets are shown.
    picks: Picks,
    has_facets: bool,
    /// What is on screen, in its new order.
    sorted: Option<Resorting>,
    gathering: Option<Gathering>,
    /// What the top level was last gathered from.
    gathered: Option<Basis>,
}

/// What decides what is at the top: the ticked sources, and the edition of what is known.
type Basis = (Vec<usize>, usize);

/// Every tune for the top level, on its way.
struct Gathering {
    basis: Basis,
    sorting: Sorting,
    /// Until it is done.
    task: Option<Task<Arranged>>,
}

/// A list on screen on its way to another order.
struct Resorting {
    list: List,
    manner: Manner,
    /// Until it is done.
    task: Option<Task<Arranged>>,
}

/// An order, and how much was known then. Without one, things are as they come.
pub type Sorting = Option<(Order, usize)>;

/// How to show a list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Manner {
    sorting: Sorting,
    /// Whether to tell the names to pick, and how much was known then.
    facets: Option<usize>,
}

impl Manner {
    /// Whether what was made for `self` will do for `wanted`. Names may be there unused, so
    /// that they can be shown again at once.
    fn is_enough(self, wanted: Self) -> bool {
        let has_names = wanted.facets.is_none() || self.facets == wanted.facets;
        self.sorting == wanted.sorting && has_names
    }
}

/// Every item of a place in its order, and the names to pick, if they were asked for.
struct Arranged {
    list: List,
    table: Option<Table>,
    manner: Manner,
}

impl Arranged {
    /// As it comes.
    fn plain(list: List) -> Self {
        Self {
            list,
            table: None,
            manner: Manner::default(),
        }
    }
}

/// As [`Results`].
struct Opened {
    what: Arranged,
    note: Option<String>,
    left_out: Option<String>,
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
    all: Arranged,
    /// What is left of it by what is picked.
    list: List,
    narrowing: Narrowing,
    /// The selected item, wherever it is on screen. Until the user selects one at the top,
    /// or while it is left out, it is the first row, whatever arrives there.
    selected: Option<usize>,
    /// What was searched only in part, if anything.
    note: Option<String>,
}

/// What to draw, but for the [`rows`](crate::Session::rows).
pub struct View {
    /// Where the user is.
    pub title: String,
    /// What was searched for, if these are results.
    pub query: Option<String>,
    /// Whether this is the top of all ticked sources.
    pub is_top: bool,
    /// How many rows there are, which may be very many.
    pub len: usize,
    /// How many there would be with nothing picked.
    pub total: usize,
    /// The selected row, if there are any.
    pub selected: Option<usize>,
    /// The order asked for, if not that of the place itself.
    pub order: Option<Order>,
    /// What may be missing from search results. It may be so every time, so do not
    /// make a fuss about it.
    pub note: Option<String>,
}

impl Browser {
    /// Starts at the top level, where nothing is before [`prepare`](Self::prepare).
    pub fn new(collections: Vec<Box<dyn Collection>>, unticked: &[String]) -> Self {
        let sources = Sources::new(collections, unticked);
        let top = Listing::top(Arranged::plain(sources.top()));
        Self {
            trail: vec![top],
            sources,
            finder: None,
            opening: None,
            is_asked: false,
            tune: None,
            order: None,
            picks: Picks::default(),
            has_facets: false,
            sorted: None,
            gathering: None,
            gathered: None,
        }
    }

    /// Searches the first collections as one.
    pub fn with_finder(self, finder: Box<dyn Finder>) -> Self {
        let finder = Some(finder.into());
        Self { finder, ..self }
    }

    /// As [`Sources::prepare`].
    pub fn prepare(&mut self, refresh: bool) {
        self.sources.prepare(refresh);
    }

    pub fn sources(&self) -> Vec<SourceState> {
        self.sources.states()
    }

    /// Browses and searches `source`, or leaves it out. The user stays in any folder that
    /// is still there, and results are searched again.
    pub fn tick(&mut self, source: usize, is_ticked: bool) {
        self.sources.tick(source, is_ticked);
        self.show_top();
        self.leave_unticked();
        match self.opening.as_ref().map(|it| &it.what) {
            Some(Place::Folder { collection, .. }) if !self.sources.is_ticked(*collection) => {
                self.opening = None;
            }
            Some(Place::Results { query, .. }) => {
                let query = query.clone();
                self.start_search(&query);
            }
            _ => {}
        }
        self.keep_results();
    }

    /// Ticks no other, and goes to its top.
    pub fn tick_only(&mut self, source: usize) {
        self.sources.tick_only(source);
        self.opening = None;
        self.trail.truncate(1);
        self.trail[0] = Listing::top(Arranged::plain(List::new(Place::Top, vec![])));
        self.show_top();
    }

    /// Takes in what is at the top now. Sorting it, or gathering every tune, may be slow,
    /// so that comes later.
    fn show_top(&mut self) {
        self.gathered = None;
        if self.ticked_members().is_empty() {
            self.show_listed();
        }
        self.keep_gathered();
    }

    /// Shows the top without any tune from the finder.
    fn show_listed(&mut self) {
        let top = Arranged::plain(self.sources.top());
        if self.lacks_names(&top) {
            self.gather(move || top.list);
            return;
        }
        self.replace_top(top);
        self.keep_sorted();
    }

    fn replace_top(&mut self, top: Arranged) {
        let picks = self.in_force();
        self.trail[0].replace(top, &picks);
    }

    /// The ticked sources that are searched as one.
    fn ticked_members(&self) -> Vec<usize> {
        let count = self.finder.as_ref().map_or(0, |it| it.members());
        let mut ticked = self.sources.ticked();
        ticked.retain(|source| *source < count);
        ticked
    }

    /// Whether the top lacks something that is known by now.
    fn is_outdated(&self) -> bool {
        let (ticked, edition) = (self.sources.ticked(), self.sources.edition());
        edition > 0 && !self.ticked_members().is_empty() && self.gathered != Some((ticked, edition))
    }

    /// Gathers the top again if something has changed. One at a time, as for sorting.
    fn keep_gathered(&mut self) {
        let Some(finder) = self.finder.clone() else {
            return;
        };
        if self.gathering.is_some() || !self.is_outdated() {
            return;
        }
        let (members, listed) = (self.ticked_members(), self.sources.top());
        self.gather(move || everything(finder.as_ref(), &members, &listed));
    }

    /// Starts to arrange what is at the top, instead of anything else for it.
    fn gather(&mut self, all: impl FnOnce() -> List + Send + 'static) {
        let basis = (self.sources.ticked(), self.sources.edition());
        self.gathered = Some(basis.clone());
        let collections = Arc::clone(self.sources.collections());
        let (sorting, manner) = (self.sorting(), self.manner());
        let task = Task::start(move || Ok(arrange(&collections, &all(), manner)));
        self.gathering = Some(Gathering {
            basis,
            sorting,
            task: Some(task),
        });
    }

    /// Shows every tune at the top, unless others are ticked by now.
    fn poll_gathered(&mut self) -> Option<News> {
        let result = take_done(&mut self.gathering.as_mut()?.task)?;
        let Gathering { basis, sorting, .. } = self.gathering.take()?;
        if basis.0 != self.sources.ticked() {
            return None;
        }
        // Or the rows would jump back to an order that the user has left.
        let order = |sorting: Sorting| sorting.map(|(order, _)| order);
        if order(sorting) != order(self.sorting()) {
            self.show_top();
            return None;
        }
        match result {
            // The next one will have the names.
            Ok(top) if self.lacks_names(&top) => self.show_top(),
            Ok(top) => self.replace_top(top),
            Err(why) => return Some(News::Problem(format!("Could not list: {why}"))),
        }
        None
    }

    /// Goes back to where the user came from if the folder on screen is no longer wanted.
    fn leave_unticked(&mut self) {
        while let Place::Folder { collection, .. } = self.here().list.place()
            && !self.sources.is_ticked(*collection)
        {
            self.trail.pop();
        }
    }

    /// Searches again if the results on screen are from other sources than those ticked.
    fn keep_results(&mut self) {
        if self.opening.is_none()
            && let Some(query) = self.outdated_query()
        {
            self.is_asked = false;
            self.start_search(&query);
        }
    }

    /// What was searched for, if not in what is ticked now.
    fn outdated_query(&self) -> Option<String> {
        match self.here().list.place() {
            Place::Results { query, sources } if *sources != self.sources.ticked() => {
                Some(query.clone())
            }
            _ => None,
        }
    }

    /// Starts showing things in another order, here and wherever the user goes.
    pub fn sort(&mut self, order: Option<Order>) {
        self.order = order;
        self.keep_sorted();
    }

    /// Whether the user can pick by facets. If not, everything is there.
    pub fn show_facets(&mut self, is_on: bool) {
        if self.has_facets != is_on {
            self.has_facets = is_on;
            self.narrow();
            self.keep_sorted();
        }
    }

    /// Leaves only the tunes that have what is picked.
    fn narrow(&mut self) {
        let picks = self.in_force();
        for listing in &mut self.trail {
            listing.narrow(&picks);
        }
    }

    /// Whether nobody knows yet what is to be left out of `all`.
    fn lacks_names(&self, all: &Arranged) -> bool {
        self.has_facets && all.manner.facets.is_none()
    }

    /// Nothing may be left out while the user cannot see why.
    fn in_force(&self) -> Picks {
        match self.has_facets {
            true => self.picks.clone(),
            false => Picks::default(),
        }
    }

    /// `None` where there are no names to pick, or not yet.
    pub fn facet(&self, facet: Facet) -> Option<FacetView> {
        let here = self.here();
        let has_names = self.has_facets && here.all.table.is_some();
        has_names.then(|| here.narrowing.view(facet))
    }

    /// Those of `rows` that there are.
    pub fn names(&self, facet: Facet, rows: Range<usize>) -> Vec<Name> {
        let here = self.here();
        let table = here.all.table.as_ref().filter(|_| self.has_facets);
        table.map_or_else(Vec::new, |it| it.names(&here.narrowing, facet, rows))
    }

    /// Picks the name in `row`, or the last one if there are fewer.
    pub fn pick(&mut self, facet: Facet, row: usize) {
        let Some(view) = self.facet(facet) else {
            return;
        };
        let row = row.min(view.len - 1);
        if row != view.selected {
            let name = self.names(facet, row..row + 1).pop();
            self.pick_name(facet, name.unwrap_or_default());
        }
    }

    /// Picks all of every facet, also where a pick is not in force for now.
    pub fn pick_all(&mut self) {
        self.picks = Picks::default();
        self.narrow();
    }

    /// Picks the first name that starts with `text`, in any case, if there is any.
    pub fn jump(&mut self, facet: Facet, text: &str) -> bool {
        let here = self.here();
        let table = here.all.table.as_ref().filter(|_| self.has_facets);
        let name = table.and_then(|it| it.starting_with(&here.narrowing, facet, text));
        let Some(name) = name else {
            return false;
        };
        self.pick_name(facet, name);
        true
    }

    fn pick_name(&mut self, facet: Facet, name: Name) {
        self.picks[facet as usize] = name;
        self.narrow();
    }

    /// What is on screen, for the music to follow. `None` while it may have more than it
    /// should.
    pub fn list(&self) -> Option<&List> {
        let here = self.here();
        (!self.lacks_names(&here.all)).then_some(&here.list)
    }

    /// How to sort `order` by all that is known now.
    pub fn sorting_by(&self, order: Option<Order>) -> Sorting {
        order.map(|order| (order, self.sources.edition()))
    }

    /// How places should be sorted now.
    fn sorting(&self) -> Sorting {
        self.sorting_by(self.order)
    }

    /// How places should be shown now.
    fn manner(&self) -> Manner {
        Manner {
            sorting: self.sorting(),
            facets: self.has_facets.then(|| self.sources.edition()),
        }
    }

    /// Sorts what is on screen again if something has changed. One at a time, as the
    /// user may be quicker; the next [`poll`](Self::poll) catches up.
    fn keep_sorted(&mut self) {
        let all = &self.here().all;
        let manner = self.manner();
        if all.manner.is_enough(manner) || self.sorted.is_some() {
            return;
        }
        let list = all.list.clone();
        let collections = Arc::clone(self.sources.collections());
        let unsorted = list.clone();
        self.sorted = Some(Resorting {
            list,
            manner,
            task: Some(Task::start(move || {
                Ok(arrange(&collections, &unsorted, manner))
            })),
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
        let (list, item) = (here.list.clone(), here.list.item(row)?.clone());
        // Its results stay on screen until the new ones arrive.
        if !self.sources.is_ticked(item.collection) {
            return None;
        }
        // It stays there, whatever arrives above.
        self.select(row);
        if item.entry.kind == Kind::Tune {
            return Some((list, row));
        }
        self.open_folder(item);
        None
    }

    fn open_folder(&mut self, item: Item) {
        let (collection, path) = (item.collection, item.entry.path);
        let place = Place::Folder {
            collection,
            path: path.clone(),
        };
        let collections = Arc::clone(self.sources.collections());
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
            let manner = self.manner();
            let collections = Arc::clone(self.sources.collections());
            let task = Task::start(move || {
                let results = work()?;
                Ok(Opened {
                    what: arrange(&collections, &results.list, manner),
                    note: results.note,
                    left_out: results.left_out,
                })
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
        let collections = Arc::clone(self.sources.collections());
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
            .and_then(|(collection, path)| self.sources.collections()[collection].describe(path));
        row.with(known).title
    }

    /// Moves the selection along with the music, unless the user has moved it, or
    /// is somewhere else.
    pub fn follow(&mut self, from: &Track, to: &Track) {
        let here = self.here_mut();
        if let Some(item) = here.list.position(from)
            && here.selected.or_else(|| here.selected_item()) == Some(item)
            && let Some(item) = here.list.position(to)
            && here.list.arrangement().row_of(item).is_some()
        {
            here.selected = Some(item);
        }
    }

    /// Stops waiting for what [`loading`](Self::loading) names, and tells what
    /// that was.
    pub fn cancel(&mut self) -> Option<Kind> {
        let Some(opening) = self.opening.take() else {
            return self.tune.take().map(|_| Kind::Tune);
        };
        // Results of what was ticked before would only be searched again.
        if matches!(opening.what, Place::Results { .. }) && self.outdated_query().is_some() {
            self.close_search();
        }
        Some(Kind::Folder)
    }

    /// Stops waiting for a tune, but not for a folder.
    pub fn forget_tune(&mut self) {
        self.tune = None;
    }

    /// As if the user had opened an empty folder here.
    #[cfg(test)]
    pub fn show_folder(&mut self, place: Place) {
        let list = Arranged::plain(List::new(place, vec![]));
        self.trail.push(Listing::new(list, None, &Picks::default()));
    }

    #[cfg(test)]
    pub const fn has_tune(&self) -> bool {
        self.tune.is_some()
    }

    /// Whether anything is on its way, be it an index.
    pub fn is_busy(&self) -> bool {
        let is_loading = self.opening.is_some() || self.tune.is_some();
        let is_changing = self.sorted.is_some() || self.gathering.is_some();
        self.sources.is_busy() || is_loading || is_changing || self.is_outdated()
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
            .or_else(|| self.poll_sources())
            .or_else(|| self.poll_gathered())
            .or_else(|| {
                self.keep_gathered();
                self.keep_results();
                self.keep_sorted();
                None
            })
    }

    fn poll_sources(&mut self) -> Option<News> {
        let (is_new, news) = self.sources.poll();
        if is_new {
            self.show_top();
        }
        news
    }

    /// Shows the new order, unless the user is elsewhere by now.
    fn poll_sorted(&mut self) -> Option<News> {
        let result = take_done(&mut self.sorted.as_mut()?.task)?;
        let Resorting { list, manner, .. } = self.sorted.take()?;
        if result.as_ref().is_ok_and(|all| self.lacks_names(all)) {
            return None;
        }
        let picks = self.in_force();
        let here = self.here_mut();
        if !here.list.shares_items(&list) {
            return None;
        }
        // Even if it failed, or it would be tried for ever.
        here.all.manner = manner;
        match result {
            Ok(all) => {
                here.all = all;
                here.narrow(&picks);
            }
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
        let name = self.opening.as_ref()?.name.clone();
        let (place, results) = match self.opening.take()?.poll() {
            Ok(arrived) => arrived,
            Err(opening) => {
                self.opening = Some(opening);
                return None;
            }
        };
        let (place, results) = match results {
            Ok(opened) if self.lacks_names(&opened.what) => {
                self.opening = Some(self.with_names(place, name, opened));
                return None;
            }
            results => (place, results),
        };
        if let Place::Folder { collection, .. } = place {
            self.sources.opened(collection);
        }
        let problem = match (results, place) {
            (Ok(opened), _) => self.show(opened).map(|it| format!("Not searched: {it}")),
            (Err(why), place @ Place::Results { .. }) => self.show_none(place, &why),
            (Err(why), _) => Some(format!("Could not open: {why}")),
        };
        problem.map(News::Problem)
    }

    /// What was `opened` while nobody wanted its names, with them.
    fn with_names(&self, what: Place, name: String, opened: Opened) -> Loading<Place, Opened> {
        let manner = self.manner();
        let collections = Arc::clone(self.sources.collections());
        let task = Task::start(move || {
            Ok(Opened {
                what: arrange(&collections, &opened.what.list, manner),
                ..opened
            })
        });
        Loading { what, name, task }
    }

    /// Tells what was left out.
    fn show(&mut self, opened: Opened) -> Option<String> {
        let Opened {
            what,
            note,
            left_out,
        } = opened;
        // New results take the place of old ones.
        if self.is_repeat(what.list.place()) {
            // It is no news then.
            let left_out = left_out.map(|it| format!("Not searched: {it}"));
            self.renew(what, left_out.or(note));
            return None;
        }
        if matches!(what.list.place(), Place::Results { .. }) {
            self.close_search();
        }
        let picks = self.in_force();
        self.trail.push(Listing::new(what, note, &picks));
        left_out
    }

    /// Shows other results in the same place.
    fn renew(&mut self, what: Arranged, note: Option<String>) {
        let picks = self.in_force();
        let here = self.here_mut();
        here.note = note;
        here.replace(what, &picks);
    }

    /// Whether `place` has the results on screen, searched again because of a tick. Going
    /// anywhere else would have stopped that.
    fn is_repeat(&self, place: &Place) -> bool {
        !self.is_asked && matches!(place, Place::Results { .. })
    }

    /// Tells why there is nothing to search in. What was found in other sources goes.
    fn show_none(&mut self, place: Place, why: &io::Error) -> Option<String> {
        if self.is_repeat(&place) {
            let note = format!("Not searched: {why}");
            self.renew(Arranged::plain(List::new(place, vec![])), Some(note));
            return None;
        }
        Some(format!("Search is not available: {why}"))
    }

    /// Goes back the way the user came, which needs no loading.
    pub fn up(&mut self) {
        if self.trail.len() > 1 {
            // It must not open once the user is elsewhere.
            self.opening = None;
            self.trail.pop();
            self.leave_unticked();
            self.keep_results();
            self.keep_sorted();
        }
    }

    /// Starts looking for what matches `query` in all ticked sources. What has to be left
    /// out is [news](News::Problem), and what is searched in part only noted in the
    /// [`view`](Self::view).
    pub fn search(&mut self, query: &str) {
        self.is_asked = true;
        self.start_search(query);
    }

    fn start_search(&mut self, query: &str) {
        let search = Search {
            collections: Arc::clone(self.sources.collections()),
            finder: self.finder.clone(),
            problems: self.sources.problems(),
            query: query.to_string(),
            sources: self.sources.ticked(),
        };
        self.open(search.place(), format!("results for {query}"), || {
            search.run()
        });
    }

    /// Returns to the folder the search began in.
    pub fn close_search(&mut self) {
        if matches!(self.here().list.place(), Place::Results { .. }) {
            self.up();
        }
    }

    /// How long the current subsong lasts, if any collection knows the tune.
    pub fn song_length(&self, tune: &TuneInfo) -> Option<Duration> {
        self.sources
            .collections()
            .iter()
            .find_map(|collection| collection.song_length(tune))
    }

    pub fn view(&self) -> View {
        let here = self.here();
        View {
            title: self.title(),
            query: match here.list.place() {
                Place::Results { query, .. } => Some(query.clone()),
                Place::Top | Place::Folder { .. } => None,
            },
            is_top: matches!(here.list.place(), Place::Top),
            len: here.list.len(),
            total: here.all.list.len(),
            selected: here.selected_row(),
            order: self.order,
            note: here.note.clone(),
        }
    }

    /// Those of `rows` that there are, with what is known about them by now. `playing` is
    /// the current tune, and the file or URL it came from.
    pub fn rows(&self, rows: Range<usize>, playing: Option<(&Track, &str)>) -> Vec<Row> {
        let list = &self.here().list;
        let places = playing.map_or_else(Vec::new, |(track, _)| self.places(track));
        // Results show one of several copies, perhaps not the one that plays.
        let finder = self.finder.as_ref();
        let tune = playing.and_then(|(_, source)| finder?.identify(source));
        let is_copy = |item: &Item| {
            let is_found = playing.is_some_and(|(track, _)| item.is_copy(track));
            is_found || (tune.is_some() && item.tune == tune)
        };
        let is_there = |item: &Item| {
            let is_it = |(collection, path): &(usize, String)| {
                (*collection, path) == (item.collection, &item.entry.path)
            };
            places.iter().any(is_it) || is_copy(item)
        };
        let items = rows.map_while(|row| list.item(row));
        items
            .map(|item| Row {
                is_playing: is_there(item),
                ..describe(self.sources.collections(), item)
            })
            .collect()
    }

    /// The collections that have `source`, and where.
    fn locate(&self, source: &str) -> Vec<(usize, String)> {
        let collections = self.sources.collections().iter().enumerate();
        let places = collections.filter_map(|(i, it)| Some((i, it.locate(source)?)));
        places.collect()
    }

    /// Where `track` is, as far as the collections know.
    fn places(&self, track: &Track) -> Vec<(usize, String)> {
        let place = track.place().map(|(it, path)| vec![(it, path.to_string())]);
        place.unwrap_or_else(|| self.locate(track.source().unwrap_or_default()))
    }

    /// The first of `places` whose collection knows the tune, and what it knows.
    fn best_known<'a>(
        &self,
        places: &'a [(usize, String)],
    ) -> Option<(&'a (usize, String), Details)> {
        let collections = self.sources.collections();
        let known = |place: &'a (usize, String)| {
            let (collection, path) = place;
            Some((place, collections[*collection].describe(path)?))
        };
        places.iter().find_map(known)
    }

    pub fn author(&self, track: &Track) -> Option<String> {
        let places = self.places(track);
        self.best_known(&places)?.1.author
    }

    /// The folder that `track` is in, from its collection down.
    pub fn origin(&self, track: &Track) -> Option<String> {
        let places = self.places(track);
        let known = self.best_known(&places).map(|(place, _)| place);
        let Some((collection, path)) = known.or_else(|| places.first()) else {
            return folder_of(track.source()?).map(Into::into);
        };
        let (folder, _) = path.rsplit_once('/').unwrap_or_default();
        Some(crumbs(
            self.sources.collections()[*collection].as_ref(),
            folder,
        ))
    }

    /// What any collection knows about an entry of a playlist.
    pub fn describe(&self, entry: &PlaylistEntry) -> Row {
        let places = self.locate(&entry.source);
        let known = self.best_known(&places);
        let source = known.as_ref().map(|(place, _)| *place);
        let source = source.or_else(|| places.first());
        let row = Row {
            subsong: entry.subsong,
            source: source.map(|(it, _)| self.sources.collections()[*it].name().into()),
            ..Row::new(&entry.display_name, Kind::Tune)
        };
        row.with(known.map(|(_, details)| details))
    }

    fn title(&self) -> String {
        let list = &self.here().list;
        match list.place() {
            Place::Top => match self.sources.ticked()[..] {
                [only] => self.sources.collections()[only].name().into(),
                _ => "Collections".into(),
            },
            Place::Folder { collection, path } => {
                crumbs(self.sources.collections()[*collection].as_ref(), path)
            }
            Place::Results { query, .. } => format!("Search: {query} ({} found)", list.len()),
        }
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
    fn new(all: Arranged, note: Option<String>, picks: &Picks) -> Self {
        let mut listing = Self {
            note,
            ..Self::top(all)
        };
        listing.narrow(picks);
        listing.select(0);
        listing
    }

    /// With nothing selected by the user yet, and nothing left out.
    fn top(all: Arranged) -> Self {
        Self {
            list: all.list.clone(),
            all,
            narrowing: Narrowing::default(),
            selected: None,
            note: None,
        }
    }

    /// Leaves only what has the `picks`, as far as there is any.
    fn narrow(&mut self, picks: &Picks) {
        let list = &self.all.list;
        let Some(table) = &self.all.table else {
            self.list = list.clone();
            return;
        };
        self.narrowing = table.narrow(picks);
        self.list = match self.narrowing.is_all() {
            true => list.clone(),
            false => {
                let has = |item| self.narrowing.has(table, item);
                list.arranged(list.arrangement().only(has))
            }
        };
    }

    fn select(&mut self, row: usize) {
        self.selected = Some(self.list.arrangement().nearest(row));
    }

    fn selected_item(&self) -> Option<usize> {
        let arrangement = self.list.arrangement();
        let selected = self.selected;
        let selected = selected.filter(|item| arrangement.row_of(*item).is_some());
        selected.or_else(|| arrangement.item(0))
    }

    fn selected_row(&self) -> Option<usize> {
        self.list.arrangement().row_of(self.selected_item()?)
    }

    /// Shows something else of the same place. The selection stays on its item, or else
    /// where it was.
    fn replace(&mut self, all: Arranged, picks: &Picks) {
        let row = self.selected_row();
        let selected = self.selected.and_then(|item| self.list.items().nth(item));
        let moved = selected.and_then(|it| all.list.find(it));
        self.all = all;
        self.narrow(picks);
        if self.selected.is_some() {
            let nearest = row.map(|row| self.list.arrangement().nearest(row));
            self.selected = moved.or(nearest);
        }
    }
}

/// `list` in another manner. May be slow, as it looks up every item.
fn arrange(collections: &[Box<dyn Collection>], list: &List, manner: Manner) -> Arranged {
    // Folders are of sources without an index, which know nothing of what is in them.
    let is_folder = matches!(list.place(), Place::Folder { .. });
    let mut builder = (manner.facets.is_some() && !is_folder).then(Builder::default);
    let has_names = builder.is_some();
    let rows = list.items().map(|item| {
        let row = describe(collections, item);
        if let Some(builder) = &mut builder {
            builder.add(&row);
        }
        row
    });
    let order = manner.sorting.map(|(order, _)| order);
    let arrangement = match order {
        None if has_names => {
            rows.for_each(drop);
            Arrangement::plain(list.items().len())
        }
        _ => Arrangement::sorted(rows, order),
    };
    Arranged {
        list: list.arranged(arrangement),
        table: builder.map(Builder::finish),
        manner,
    }
}

/// Every tune of these `members`, each once, and what is `listed` of other sources and of
/// those without an index so far. May be slow.
fn everything(finder: &dyn Finder, members: &[usize], listed: &List) -> List {
    const ANYTHING: &str = "";
    let found = finder.search(ANYTHING, members);
    let is_known = |source: usize| {
        let mut gaps = found.gaps.iter();
        members.contains(&source) && !gaps.any(|it| it.is_empty && it.collection == source)
    };
    let others = listed.items().filter(|item| !is_known(item.collection));
    let others: Vec<_> = others.cloned().collect();
    let mut items: Vec<_> = found.hits.into_iter().map(Item::from).collect();
    items.extend(others);
    items.sort_by_key(|item| item.collection);
    List::new(Place::Top, items)
}

/// The way to the folder at `path` of a collection.
fn crumbs(collection: &dyn Collection, path: &str) -> String {
    let steps = [collection.name().into()].into_iter();
    let steps: Vec<_> = steps.chain(collection.way_to(path)).collect();
    steps.join(" \u{203a} ")
}

/// The folder of a file on any system, or of a URL.
fn folder_of(source: &str) -> Option<&str> {
    const SCHEME_END: &str = "://";
    let Some(scheme) = source.find(SCHEME_END) else {
        let end = source.rfind(['/', '\\'])?;
        // The top has no other name.
        return Some(&source[..end.max(1)]);
    };
    let host = scheme + SCHEME_END.len();
    let address = &source[host..];
    let address = &address[..address.find(['?', '#']).unwrap_or(address.len())];
    // Without a path, all of it is the host.
    let end = address.rfind('/').map_or(address.len(), |end| end.max(1));
    Some(&source[..host + end])
}

/// What to show for `item`.
fn describe(collections: &[Box<dyn Collection>], item: &Item) -> Row {
    let collection = &collections[item.collection];
    let Entry { path, name, kind } = &item.entry;
    let row = Row {
        source: Some(collection.name().into()),
        ..Row::new(name, *kind)
    };
    let details = match kind {
        Kind::Tune => collection.describe(path),
        Kind::Folder => None,
    };
    row.with(details)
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

    /// Goes to the top of only this source, and waits for what is there.
    pub fn go_to(browser: &mut Browser, source: usize) {
        browser.tick_only(source);
        wait_until(|| {
            browser.poll();
            let is_shown = browser.gathering.is_none() && !browser.is_outdated();
            is_shown && !browser.sources()[source].is_loading
        });
    }

    /// Takes in everything that is on its way.
    pub fn settle(browser: &mut Browser) {
        wait_until(|| {
            browser.poll();
            !browser.is_busy()
        });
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
        let rows = browser.rows(0..usize::MAX, None).into_iter();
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
    use super::testing::{arrival, enter, go_to, rows, search, settle, start_selected};
    use super::*;
    use crate::arrangement::Column;
    use crate::collection::testing::{Gate, Shelf, wait_until};
    use crate::collection::{Found, Gap, Hit, TuneId};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn browser() -> Browser {
        Browser::new(
            vec![
                Shelf::with_index("Games", &["a/one", "a/two", "a/z/deep", "broken/x", "zeta"]),
                Shelf::plain("Mine", &["one", "own"]),
            ],
            &[],
        )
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
    fn nothing_is_there_before_it_is_prepared() {
        let mut browser = browser();
        assert_screen!(browser, "Collections", [], None);
        prepare(&mut browser);
        let all = ["a", "broken", "zeta*", "one", "own"];
        assert_screen!(browser, "Collections", all, Some(0));
    }

    #[test]
    fn folders_open_and_tunes_load() {
        let mut browser = browser();
        go_to(&mut browser, 0);
        assert_screen!(browser, "Games", ["a", "broken", "zeta"], Some(0));
        assert_eq!(open(&mut browser, "a"), None);
        assert_screen!(browser, "Games › a", ["z", "one", "two"], Some(0));
        assert_eq!(open(&mut browser, "two").as_deref(), Some("Games://a/two"));
    }

    #[test]
    fn up_returns_to_the_folder_just_left() {
        let mut browser = browser();
        prepare(&mut browser);
        open(&mut browser, "a");
        open(&mut browser, "z");
        browser.up();
        assert_screen!(browser, "Games › a", ["z", "one*", "two*"], Some(0));
        browser.up();
        choose(&mut browser, "own");
        for _ in 0..3 {
            browser.up();
            assert_eq!(browser.view().title, "Collections");
            assert_eq!(browser.view().selected, Some(4));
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
        settle(browser);
    }

    // Invariant: a failed listing keeps the folder, its rows and the selection.
    #[test]
    fn failed_listing_changes_nothing() {
        let mut browser = browser();
        go_to(&mut browser, 0);
        choose(&mut browser, "broken");
        let why = enter(&mut browser).err();
        assert_eq!(why.as_deref(), Some("Could not open: broken"));
        assert_screen!(browser, "Games", ["a", "broken", "zeta"], Some(1));
    }

    // Invariant: whatever is started ends, and spoils nothing for the next.
    #[test]
    fn crash_is_reported_like_any_problem() {
        let mut browser = Browser::new(vec![Shelf::plain("Mine", &["crash", "one"])], &[]);
        go_to(&mut browser, 0);
        assert!(enter(&mut browser).is_err());
        assert_screen!(browser, "Mine", ["crash", "one"], Some(0));
        assert_eq!(open(&mut browser, "one").as_deref(), Some("Mine://one"));
    }

    /// A browser in a collection where everything "stuck" waits for `gate`.
    fn browser_behind(gate: &Gate) -> Browser {
        let paths = [
            "stuck folder/x",
            "b/y",
            "b/stuck inside/x",
            "a",
            "stuck tune",
        ];
        let mut browser = Browser::new(vec![Shelf::gated("Slow", &paths, gate)], &[]);
        go_to(&mut browser, 0);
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
        assert_eq!(browser.view().title, "Slow › b");
        gate.open();
        assert_eq!(open(&mut browser, "y").as_deref(), Some("Slow://b/y"));
        assert_eq!(browser.view().title, "Slow › b");
    }

    macro_rules! leaving_tests {
        ($($name:ident: $leave:expr => $title:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let gate = Gate::default();
                    let mut browser = browser_behind(&gate);
                    prepare(&mut browser);
                    open(&mut browser, "b");
                    start(&mut browser, "stuck inside");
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
        going_up_drops_a_folder: Browser::up => "Slow",
        searching_drops_a_folder: |browser: &mut Browser| drop(search(browser, "y")) => "Search: y (1 found)",
    }

    #[test]
    fn closing_no_search_keeps_a_folder() {
        let gate = Gate::default();
        let top = vec![Shelf::gated("Slow", &["stuck folder/x"], &gate)];
        let mut browser = Browser::new(top, &[]);
        go_to(&mut browser, 0);
        start(&mut browser, "stuck folder");
        browser.close_search();
        gate.open();
        arrival(&mut browser).unwrap();
        assert_eq!(browser.view().title, "Slow › stuck folder");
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
        assert_eq!(browser.view().title, "Slow › stuck folder");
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
        let mut browser = Browser::new(vec![Shelf::gated("stuck and broken", &[], &gate)], &[]);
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
        let mut browser = Browser::new(
            vec![
                Shelf::gated("stuck", &["one"], &gate),
                Shelf::with_index("Fine", &["one"]),
            ],
            &[],
        );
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
        let mut browser = Browser::new(vec![Shelf::gated("stuck and broken", &[], &gate)], &[]);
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
        go_to(&mut browser, 1);
        move_up(&mut browser);
        assert_eq!(browser.view().selected, Some(0));
        for _ in 0..5 {
            move_down(&mut browser);
        }
        assert_eq!(browser.view().selected, Some(1));
        move_up(&mut browser);
        assert_eq!(browser.view().selected, Some(0));

        let mut empty = Browser::new(vec![], &[]);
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
        go_to(&mut browser, 0);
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
        go_to(&mut browser, 0);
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
        go_to(&mut browser, 0);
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
        let mut browser = Browser::new(
            vec![
                Shelf::with_index("Many", &names),
                Shelf::with_index("Few", &["tune"]),
            ],
            &[],
        );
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

        fn search(&self, _: &str, members: &[usize]) -> Found<Hit> {
            self.searches.fetch_add(1, Ordering::SeqCst);
            let hits = self.hits.iter().filter(|hit| members.contains(&hit.0));
            let hits = hits.map(|(collection, path)| Hit {
                collection: *collection,
                entry: Entry::at(path, Kind::Tune),
                tune: format!("md5:{:032x}", 0).parse().ok(),
            });
            Found {
                hits: hits.collect(),
                gaps: self.gaps.clone(),
            }
        }

        fn identify(&self, _: &str) -> Option<TuneId> {
            None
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
        let mut browser = Browser::new(shelves.into(), &[]).with_finder(Box::new(finder));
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
        go_to(&mut browser, 2);
        // None of them is ticked.
        assert_eq!(search(&mut browser, "one"), None);
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "C://one");
        assert_eq!(searches.load(Ordering::SeqCst), 1);
    }

    // Invariant: all that are searched as one are flat, and others are not.
    #[test]
    fn every_tune_of_the_members_is_at_the_top() {
        let shelves = vec![
            Shelf::with_index("A", &["x/one", "x/y/two"]),
            Shelf::plain("B", &["z/three", "four"]),
        ];
        let finder = FakeFinder {
            members: 1,
            hits: vec![(0, "x/one"), (0, "x/y/two")],
            gaps: vec![],
            searches: Arc::default(),
        };
        let mut browser = Browser::new(shelves, &[]).with_finder(Box::new(finder));
        prepare(&mut browser);
        let all = ["one*", "two*", "z", "four"];
        assert_screen!(browser, "Collections", all, Some(0));
        go_to(&mut browser, 1);
        assert_screen!(browser, "B", all[2..], Some(0));
        go_to(&mut browser, 0);
        assert_screen!(browser, "A", all[..2], Some(0));
    }

    // Invariant: rows never go back to an order that the user has left.
    #[test]
    fn lists_arrive_in_the_latest_order() {
        let shelves = vec![
            Shelf::with_index("A", &["b", "a"]),
            Shelf::with_index("B", &["d", "c"]),
        ];
        let finder = FakeFinder {
            members: 2,
            hits: vec![(0, "b"), (0, "a"), (1, "d"), (1, "c")],
            gaps: vec![],
            searches: Arc::default(),
        };
        let mut browser = Browser::new(shelves, &[]).with_finder(Box::new(finder));
        prepare(&mut browser);
        go_to(&mut browser, 0);
        browser.tick(1, true);
        browser.sort(Some(Order {
            by: Column::Title,
            is_reversed: false,
        }));
        poll_until(&mut browser, |browser| {
            let rows = rows(browser);
            let is_new = rows.len() == 4;
            assert!(!is_new || rows.is_sorted(), "{rows:?}");
            is_new
        });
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
        let mut browser = Browser::new(shelves, &[]).with_finder(Box::new(finder));
        assert_eq!(search(&mut browser, ""), None);
        let (found, _) = browser.enter().unwrap();
        let found = [0, 1].map(|row| found.track(row).unwrap());
        browser.close_search();
        go_to(&mut browser, 0);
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

    macro_rules! top_tests {
        ($($name:ident: $gaps:expr => $expected:expr;)*) => {$(
            // Invariant: what an index does not have yet is listed from the source itself,
            // and nothing is there twice.
            #[test]
            fn $name() {
                let (mut browser, _) = browser_with(&[(0, "found")], &$gaps);
                prepare(&mut browser);
                let labels: Vec<_> = rows(&browser).into_iter().map(|(label, _)| label).collect();
                assert_eq!(labels, $expected);
            }
        )*};
    }

    // C is never searched, so its tune is always there.
    top_tests! {
        top_has_what_was_found: [] => ["found*", "one*"];
        top_of_indexes_in_part: [gap(0, false), gap(1, false)] => ["found*", "one*"];
        top_without_an_index: [gap(1, true)] => ["found*", "one*", "one*"];
    }

    // Invariant: what was gathered without names never shows in place of what is picked.
    #[test]
    fn gathering_while_hidden_keeps_the_picks() {
        let hits = [(0, "a by X"), (1, "b by Y")];
        let (mut browser, _) = browser_with(&hits, &[]);
        browser.show_facets(true);
        prepare(&mut browser);
        settle(&mut browser);
        assert!(browser.jump(Facet::Author, "Y"));
        browser.show_facets(false);
        browser.tick(0, true);
        browser.show_facets(true);
        for _ in 0..50 {
            browser.poll();
            assert_eq!(browser.view().len, 1);
            std::thread::sleep(Duration::from_millis(1));
        }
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
        let mut browser = Browser::new(shelves, &[]).with_finder(Box::new(finder));
        browser.prepare(false);
        let problem = search(&mut browser, "one");
        assert_eq!(
            problem.as_deref(),
            Some("Search is not available: still loading")
        );
        gate.open();
    }

    #[test]
    fn search_covers_what_is_ticked() {
        let mut browser = Browser::new(
            vec![
                Shelf::with_index("A", &["one", "two"]),
                Shelf::plain("B", &["one"]),
                Shelf::with_index("C", &["one"]),
            ],
            &[],
        );
        prepare(&mut browser);
        assert_eq!(search(&mut browser, "one"), None);
        // Searching again from the results still covers everything.
        assert_eq!(search(&mut browser, "one"), None);
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "A://one");
        move_down(&mut browser);
        assert_eq!(enter(&mut browser).unwrap().unwrap().source, "C://one");
        browser.up();
        go_to(&mut browser, 2);
        assert_eq!(search(&mut browser, "one"), None);
        assert_eq!(browser.view().title, "Search: one (1 found)");
    }

    // Invariant: a collection without an index still browses and plays.
    #[test]
    fn collection_without_an_index_cannot_be_searched() {
        let mut browser = browser();
        prepare(&mut browser);
        go_to(&mut browser, 1);
        assert_eq!(
            search(&mut browser, "one").as_deref(),
            Some("Search is not available: nothing here can be searched")
        );
        assert_screen!(browser, "Mine", ["one", "own"], Some(0));
        assert_eq!(open(&mut browser, "own").as_deref(), Some("Mine://own"));
    }

    #[test]
    fn missing_index_is_explained_and_harms_nothing_else() {
        let mut browser = Browser::new(
            vec![
                Shelf::with_index("broken", &["one"]),
                Shelf::with_index("Fine", &["one"]),
            ],
            &[],
        );
        browser.prepare(false);
        poll_until(&mut browser, |browser| {
            search(browser, "one").as_deref() == Some("Not searched: broken: broken")
                && browser.view().len == 1
        });
        assert_eq!(browser.view().title, "Search: one (1 found)");
        browser.up();
        go_to(&mut browser, 0);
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
