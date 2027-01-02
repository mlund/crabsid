// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Where everything goes, for any size of window.

use crate::tui::app::Visual;
use crabsid_core::Column;
use ratatui::layout::Rect;

/// For the title, the author and four lines about the tune.
const PLAYER: u16 = 6;
/// Of them, those beside the search field and its rule.
const NAME: u16 = 2;
const RULE: u16 = 1;
const FOOTER: u16 = 1;
/// Rules below the player and above the footer.
const RULES: u16 = 2;
/// What the list keeps before the player gives way: a heading and two rows.
const SHORTEST_LIST: u16 = 3;
/// What the list keeps when the player would like to grow for its scopes.
const COMFORTABLE_LIST: u16 = 8;
/// Of the window, for a player with a visual, and if it also has columns of names.
const PLAYER_SHARE: u16 = 3;
const PLAYER_SHARE_WITH_NAMES: u16 = 4;
/// Of the window, for the columns of names and the rule below them.
const NAMES_SHARE: u16 = 4;
/// A heading, four names and the rule.
const SHORTEST_NAMES: u16 = 6;
/// What the list keeps beside them: a heading and four rows.
const LIST_WITH_NAMES: u16 = 5;
const NARROWEST_NAMES: u16 = 50;
/// Fits `>[x] Local files!`.
const SIDE: u16 = 17;
/// Below this, the sources and the list take turns.
const NARROWEST_WITH_SIDE: u16 = 50;
const NARROWEST_WITH_VISUAL: u16 = 76;
/// A scope of fewer lines says nothing.
const SCOPE: u16 = 2;
/// More do not fit in any place worth having.
const MOST_SCOPES: usize = 9;

/// The places on screen. Those that have no room are empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Areas {
    /// Title and author.
    pub name: Rect,
    /// The rest about the tune, below its [`name`](Self::name).
    pub facts: Rect,
    pub search: Rect,
    pub visual: Rect,
    /// What to draw there, as not all of them fit everywhere.
    pub shown: Visual,
    pub side: Rect,
    /// The columns of names.
    pub names: Rect,
    pub list: Rect,
    pub footer: Rect,
    /// Lines between them, a cell high.
    pub below_player: Rect,
    pub above_footer: Rect,
    pub below_search: Rect,
    pub below_names: Rect,
    /// And a cell wide.
    pub beside_search: Rect,
    pub beside_side: Rect,
}

impl Areas {
    /// Places for a tune with this many `voices`. `is_side` tells whether the user is in
    /// the side column, for windows with room for only that or the list, and `has_names`
    /// whether they want the columns of names.
    pub fn of(window: Rect, wanted: Visual, voices: usize, is_side: bool, has_names: bool) -> Self {
        let mut rest = window;
        let footer = cut_bottom(&mut rest, FOOTER);
        let above_footer = cut_bottom(&mut rest, RULE);
        let (height, shown) = player(window, wanted, voices, has_names);
        let top = cut_top(&mut rest, height);
        let below_player = cut_top(&mut rest, RULE);
        let (side, beside_side, mut list) = lower(rest, is_side);
        let (names, below_names) = match has_names {
            true => cut_names(&mut list, window.height),
            false => Default::default(),
        };
        Self {
            shown,
            side,
            names,
            below_names,
            beside_side,
            list,
            footer,
            below_player,
            above_footer,
            ..Self::upper(top, shown != Visual::Off)
        }
    }

    /// The player, and what is on its right.
    fn upper(top: Rect, has_visual: bool) -> Self {
        let mut visual = top;
        // Two fifths leave room for a composer with a long name.
        let mut facts = cut_left(&mut visual, top.width - top.width / 5 * 2);
        let mut beside_search = cut_left(&mut visual, RULE);
        let search = cut_top(&mut visual, 1);
        let below_search = cut_top(&mut visual, RULE);
        let name = cut_top(&mut facts, NAME);
        if !has_visual {
            facts = top;
            cut_top(&mut facts, NAME);
            beside_search = cut_top(&mut beside_search, search.height);
            visual = Rect::default();
        }
        Self {
            name,
            facts,
            search,
            visual,
            below_search,
            beside_search,
            ..Self::default()
        }
    }

    /// Gives the list the room of the names, where there are none.
    pub fn without_names(self) -> Self {
        let Self { names, list, .. } = self;
        if names.is_empty() {
            return self;
        }
        Self {
            names: Rect::default(),
            below_names: Rect::default(),
            list: names.union(list),
            ..self
        }
    }

    pub const fn rules(&self) -> [Rect; 4] {
        [
            self.below_player,
            self.above_footer,
            self.below_search,
            self.below_names,
        ]
    }

    pub fn posts(&self) -> [Rect; 4] {
        let [first, second, _] = self.names().map(|column| Rect {
            x: column.right(),
            width: RULE.min(column.width),
            ..column
        });
        [self.beside_search, self.beside_side, first, second]
    }

    /// A column for each facet, with room for a post after all but the last.
    pub fn names(&self) -> [Rect; 3] {
        let mut rest = self.names;
        let width = rest.width.saturating_sub(2 * RULE) / 3;
        let mut column = || {
            let column = cut_left(&mut rest, width);
            cut_left(&mut rest, RULE);
            column
        };
        let (first, second) = (column(), column());
        [first, second, rest]
    }
}

/// How high the player is, and what fits there.
fn player(window: Rect, wanted: Visual, voices: usize, has_names: bool) -> (u16, Visual) {
    let (share, names) = match has_names {
        true => (PLAYER_SHARE_WITH_NAMES, names_height(window.height)),
        false => (PLAYER_SHARE, 0),
    };
    let others = RULES + FOOTER;
    let room = |list: u16| window.height.saturating_sub(others + list);
    let height = PLAYER.min(room(SHORTEST_LIST).max(1)).min(window.height);
    let is_small = height < PLAYER || window.width < NARROWEST_WITH_VISUAL;
    if is_small || wanted == Visual::Off {
        return (height, Visual::Off);
    }
    let height = height.max(window.height / share);
    if wanted == Visual::Vu {
        return (height, Visual::Vu);
    }
    let rows = u16::try_from(voices.div_ceil(scopes_per_row(voices))).unwrap_or(u16::MAX);
    let needed = rows.saturating_mul(SCOPE).saturating_add(NAME);
    let has_room = needed <= height || needed <= room(COMFORTABLE_LIST + names);
    if voices > MOST_SCOPES || !has_room {
        return (height, Visual::Vu);
    }
    (height.max(needed), Visual::Scopes)
}

/// Scopes beside each other: threes where they fill every row, as with chips of three
/// voices, and otherwise two rows.
pub fn scopes_per_row(voices: usize) -> usize {
    if voices.is_multiple_of(3) {
        3
    } else {
        voices.div_ceil(2)
    }
}

/// With the rule below.
fn names_height(window: u16) -> u16 {
    SHORTEST_NAMES.max(window / NAMES_SHARE)
}

/// Takes the columns of names and their rule from the `list`, if it is large enough.
fn cut_names(list: &mut Rect, window: u16) -> (Rect, Rect) {
    let height = names_height(window);
    if list.height < height + LIST_WITH_NAMES || list.width < NARROWEST_NAMES {
        return Default::default();
    }
    let names = cut_top(list, height - RULE);
    (names, cut_top(list, RULE))
}

/// The side column, the post and the list.
fn lower(rest: Rect, is_side: bool) -> (Rect, Rect, Rect) {
    let none = Rect::default();
    let mut list = rest;
    match (rest.width < NARROWEST_WITH_SIDE, is_side) {
        (true, true) => (rest, none, none),
        (true, false) => (none, none, rest),
        (false, _) => {
            let side = cut_left(&mut list, SIDE);
            let post = cut_left(&mut list, RULE);
            (side, post, list)
        }
    }
}

/// Takes the upper `height` lines of `area`, or what there is.
pub fn cut_top(area: &mut Rect, height: u16) -> Rect {
    let height = height.min(area.height);
    let cut = Rect { height, ..*area };
    area.y += height;
    area.height -= height;
    cut
}

pub fn cut_bottom(area: &mut Rect, height: u16) -> Rect {
    let mut cut = *area;
    *area = cut_top(&mut cut, area.height.saturating_sub(height));
    cut
}

pub fn cut_left(area: &mut Rect, width: u16) -> Rect {
    let width = width.min(area.width);
    let cut = Rect { width, ..*area };
    area.x += width;
    area.width -= width;
    cut
}

/// Between columns.
pub const GAP: u16 = 1;
/// For the mark of the tune that plays.
pub const MARK: u16 = 1;
const TIME: u16 = 5;

/// How wide the columns of a list are; those without room have no width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Columns {
    pub album: u16,
    pub title: u16,
    pub author: u16,
    pub format: u16,
    pub time: u16,
    pub source: u16,
}

impl Columns {
    /// For a list this wide. The title takes what the others leave. In narrow ones the
    /// source goes first, then the format, the album, the author, and the time.
    pub fn of(width: u16, has_source: bool) -> Self {
        const SHORTEST_TITLE: u16 = 20;
        let all = Self {
            title: 0,
            album: (width / 6).clamp(12, 30),
            author: (width / 6).clamp(12, 30),
            format: (width / 7).clamp(10, 20),
            time: TIME,
            source: if has_source {
                (width / 9).clamp(9, 17)
            } else {
                0
            },
        };
        let without_source = Self { source: 0, ..all };
        let without_format = Self {
            format: 0,
            ..without_source
        };
        let without_album = Self {
            album: 0,
            ..without_format
        };
        let only_time = Self {
            author: 0,
            ..without_album
        };
        let choices = [
            all,
            without_source,
            without_format,
            without_album,
            only_time,
        ];
        let fits = |it: &Self| width >= it.others() + SHORTEST_TITLE;
        let chosen = choices.into_iter().find(fits).unwrap_or_default();
        Self {
            title: width.saturating_sub(chosen.others()),
            ..chosen
        }
    }

    pub const fn width(&self, column: Column) -> u16 {
        match column {
            Column::Album => self.album,
            Column::Title => self.title,
            Column::Author => self.author,
            Column::Format => self.format,
            Column::Length => self.time,
            Column::Source => self.source,
        }
    }

    /// All but the title, with the gaps.
    fn others(&self) -> u16 {
        let columns = [self.album, self.author, self.format, self.time, self.source];
        let columns = columns.into_iter().filter(|width| *width > 0);
        MARK + GAP + columns.map(|width| width + GAP).sum::<u16>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const VISUALS: [Visual; 3] = [Visual::Vu, Visual::Scopes, Visual::Off];

    fn all(areas: &Areas) -> Vec<Rect> {
        let Areas {
            name,
            facts,
            search,
            visual,
            side,
            list,
            footer,
            ..
        } = *areas;
        let panels = [name, facts, search, visual, side, list, footer];
        let panels = panels.into_iter().chain(areas.names());
        let all = panels.chain(areas.rules()).chain(areas.posts());
        all.filter(|area| !area.is_empty()).collect()
    }

    fn of(width: u16, height: u16, visual: Visual, voices: usize) -> Areas {
        Areas::of(Rect::new(0, 0, width, height), visual, voices, false, false)
    }

    proptest! {
        // Invariant: areas never overlap or leave the window.
        #[test]
        fn areas_share_the_window(
            (x, y, width, height) in (0..9_u16, 0..9_u16, 0..200_u16, 0..90_u16),
            visual in prop::sample::select(&VISUALS),
            voices in 0..20_usize,
            (is_side, has_names, is_folder) in any::<(bool, bool, bool)>(),
        ) {
            let window = Rect::new(x, y, width, height);
            let areas = Areas::of(window, visual, voices, is_side, has_names);
            prop_assert!(areas.names.is_empty() || (has_names && areas.list.height >= LIST_WITH_NAMES));
            let areas = all(&if is_folder { areas.without_names() } else { areas });
            for (i, area) in areas.iter().enumerate() {
                prop_assert_eq!(area.intersection(window), *area);
                for other in &areas[i + 1..] {
                    prop_assert!(area.intersection(*other).is_empty(), "{} {}", area, other);
                }
            }
        }

        // Invariant: a list without columns has the same room, whatever shows elsewhere.
        #[test]
        fn lists_get_the_room_of_the_names(
            (width, height) in (0..200_u16, 0..90_u16),
            is_side in any::<bool>(),
        ) {
            let window = Rect::new(0, 0, width, height);
            let [with, without] =
                [true, false].map(|it| Areas::of(window, Visual::Off, 3, is_side, it));
            prop_assert_eq!(with.without_names().list, without.list);
        }

        // Invariant: what is drawn is what was asked for, VU meters, or nothing.
        #[test]
        fn visual_has_room(
            (width, height) in (0..200_u16, 0..90_u16),
            visual in prop::sample::select(&VISUALS),
            voices in 0..20_usize,
        ) {
            let areas = of(width, height, visual, voices);
            prop_assert!([visual, Visual::Vu, Visual::Off].contains(&areas.shown));
            prop_assert!(visual != Visual::Off || areas.shown == Visual::Off);
            prop_assert_eq!(areas.visual.is_empty(), areas.shown == Visual::Off);
            if areas.shown == Visual::Scopes && voices > 0 {
                let rows = voices.div_ceil(scopes_per_row(voices));
                prop_assert!(usize::from(areas.visual.height) >= 2 * rows);
            }
        }

        // Invariant: columns fill the list exactly, from the least important to none.
        #[test]
        fn columns_fill_the_list(width in 0..300_u16, has_source: bool) {
            let it = Columns::of(width, has_source);
            prop_assert_eq!(it.title + it.others(), width.max(it.others()));
            prop_assert!(it.source == 0 || (it.format > 0 && has_source));
            prop_assert!(it.format == 0 || it.author > 0);
            prop_assert!(it.author == 0 || it.time > 0);
        }
    }

    macro_rules! size_tests {
        ($($name:ident: $width:expr, $height:expr, $visual:ident, $voices:expr
            => player $player:expr, $shown:ident, list $list:expr;)*) => {$(
            #[test]
            fn $name() {
                let areas = of($width, $height, Visual::$visual, $voices);
                let player = areas.name.height + areas.facts.height;
                let list = (areas.list.width, areas.list.height);
                assert_eq!((player, areas.shown, list), ($player, Visual::$shown, $list));
            }
        )*};
    }

    size_tests! {
        usual_window: 80, 24, Vu, 3 => player 8, Vu, list (62, 13);
        usual_window_without_a_visual: 80, 24, Off, 3 => player 6, Off, list (62, 15);
        scopes_of_a_sid: 80, 24, Scopes, 3 => player 8, Scopes, list (62, 13);
        scopes_of_an_amiga: 80, 20, Scopes, 4 => player 6, Scopes, list (62, 11);
        scopes_of_two_sids: 80, 20, Scopes, 6 => player 6, Scopes, list (62, 11);
        nine_scopes_take_two_lines_more: 80, 20, Scopes, 9 => player 8, Scopes, list (62, 9);
        just_enough_for_nine_scopes: 80, 19, Scopes, 9 => player 8, Scopes, list (62, 8);
        too_low_for_nine_scopes: 80, 18, Scopes, 9 => player 6, Vu, list (62, 9);
        too_many_for_scopes: 120, 60, Scopes, 10 => player 20, Vu, list (102, 37);
        tall_window: 120, 50, Scopes, 3 => player 16, Scopes, list (102, 31);
        tall_window_without_a_visual: 120, 50, Off, 3 => player 6, Off, list (102, 41);
        just_wide_enough_for_a_visual: 76, 24, Vu, 3 => player 8, Vu, list (58, 13);
        too_narrow_for_a_visual: 75, 24, Vu, 3 => player 6, Off, list (57, 15);
        just_wide_enough_for_the_side: 50, 24, Vu, 3 => player 6, Off, list (32, 15);
        too_narrow_for_the_side: 49, 24, Vu, 3 => player 6, Off, list (49, 15);
        low_window: 80, 10, Vu, 3 => player 4, Off, list (62, 3);
        nearly_nothing: 1, 1, Vu, 3 => player 0, Off, list (1, 0);
    }

    #[test]
    fn narrow_window_shows_what_is_in_use() {
        let of = |is_side| Areas::of(Rect::new(0, 0, 49, 24), Visual::Off, 3, is_side, false);
        let widths = |areas: Areas| (areas.side.width, areas.list.width);
        assert_eq!([widths(of(true)), widths(of(false))], [(49, 0), (0, 49)]);
    }

    macro_rules! names_tests {
        ($($name:ident: $width:expr, $height:expr, $voices:expr
            => player $player:expr, $shown:ident, names $names:expr, list $list:expr;)*) => {$(
            #[test]
            fn $name() {
                let window = Rect::new(0, 0, $width, $height);
                let areas = Areas::of(window, Visual::Scopes, $voices, false, true);
                let player = areas.name.height + areas.facts.height;
                let found = (player, areas.shown, areas.names.height, areas.list.height);
                assert_eq!(found, ($player, Visual::$shown, $names, $list));
            }
        )*};
    }

    names_tests! {
        names_in_a_usual_window: 80, 24, 3 => player 6, Scopes, names 5, list 9;
        names_rather_than_nine_scopes: 80, 24, 9 => player 6, Vu, names 5, list 9;
        names_in_a_tall_window: 120, 50, 3 => player 12, Scopes, names 11, list 23;
        just_high_enough_for_names: 80, 20, 3 => player 6, Scopes, names 5, list 5;
        too_low_for_names: 80, 19, 3 => player 6, Scopes, names 0, list 10;
        just_wide_enough_for_names: 68, 24, 3 => player 6, Off, names 5, list 9;
        too_narrow_for_names: 67, 24, 3 => player 6, Off, names 0, list 15;
    }

    macro_rules! column_tests {
        ($($name:ident: $width:expr, $has_source:expr => $columns:expr;)*) => {$(
            #[test]
            fn $name() {
                let Columns { album, author, title, format, time, source } =
                    Columns::of($width, $has_source);
                assert_eq!([album, author, title, format, time, source], $columns);
            }
        )*};
    }

    column_tests! {
        list_of_a_usual_window: 62, true => [12, 12, 28, 0, 5, 0];
        list_with_all: 80, true => [13, 13, 22, 11, 5, 9];
        source_goes_first: 70, true => [12, 12, 25, 10, 5, 0];
        then_the_format: 60, true => [12, 12, 26, 0, 5, 0];
        then_the_album: 45, true => [0, 12, 24, 0, 5, 0];
        then_the_author: 35, true => [0, 0, 27, 0, 5, 0];
        then_the_time: 20, true => [0, 0, 18, 0, 0, 0];
        wide_list: 102, true => [17, 17, 31, 14, 5, 11];
    }

    macro_rules! scope_grid_tests {
        ($($name:ident: $voices:expr => $per_row:expr,)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(scopes_per_row($voices), $per_row);
            }
        )*};
    }

    scope_grid_tests! {
        two_chips_get_a_row_each: 6 => 3,
        three_chips_get_a_row_each: 9 => 3,
        four_voices_make_a_square: 4 => 2,
        five_voices_make_two_rows: 5 => 3,
        seven_voices_make_two_rows: 7 => 4,
        eight_voices_make_two_rows: 8 => 4,
    }
}
