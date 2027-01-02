// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Narrowing a list by the format, author and album of its tunes.

use crate::arrangement::Row;
use crate::collection::Kind;
use std::collections::HashMap;
use std::ops::Range;

/// What a list can be narrowed by. Each narrows those after it, too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facet {
    /// [`Row::format`]
    Format,
    /// [`Row::author`]
    Author,
    /// [`Row::album`]
    Album,
}

impl Facet {
    /// From the first to the last.
    pub const ALL: [Self; 3] = [Self::Format, Self::Author, Self::Album];

    fn of(self, row: &Row) -> Option<&str> {
        let name = match self {
            Self::Format => &row.format,
            Self::Author => &row.author,
            Self::Album => &row.album,
        };
        name.as_deref()
    }

    /// What names of the same thing share. Sources differ in the case of games, but there
    /// are authors whom only that tells apart.
    fn key(self, name: &str) -> String {
        match self {
            Self::Album => name.to_lowercase(),
            Self::Format | Self::Author => name.to_string(),
        }
    }
}

/// What there is to pick in a [`Facet`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Name {
    /// Any, be it known or not.
    #[default]
    All,
    /// Tunes of which it is not known.
    Unknown,
    /// Those with this one.
    Known(String),
}

/// How many names a [`Facet`] has now, and which is picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FacetView {
    /// With [`Name::All`], which comes first.
    pub len: usize,
    /// The row that is picked.
    pub selected: usize,
}

/// Something for each facet, in their order.
type Each<T> = [T; Facet::ALL.len()];

/// What the user picked, be it there or not.
pub type Picks = Each<Name>;

/// Stands for a name in a [`Table`]: its place among them from 1.
type Code = u32;
const UNKNOWN: Code = 0;

/// The names for each item of a list, as numbers: picking must not look up every tune.
#[derive(Debug)]
pub struct Table {
    /// None for folders, of which nothing is known.
    items: Vec<Option<Each<Code>>>,
    /// Sorted for people.
    names: Each<Vec<String>>,
}

/// What there is to pick, and what is picked of it.
#[derive(Debug, Default)]
pub struct Narrowing {
    names: Each<Vec<Code>>,
    picked: Each<Option<Code>>,
}

/// Collects the items of a [`Table`].
#[derive(Default)]
pub struct Builder {
    items: Vec<Option<Each<Code>>>,
    codes: Each<HashMap<String, Code>>,
    names: Each<Vec<String>>,
}

impl Builder {
    pub fn add(&mut self, row: &Row) {
        let is_tune = row.kind == Kind::Tune;
        let codes = is_tune.then(|| Facet::ALL.map(|facet| self.code(facet, row)));
        self.items.push(codes);
    }

    fn code(&mut self, facet: Facet, row: &Row) -> Code {
        let Some(name) = facet.of(row) else {
            return UNKNOWN;
        };
        let names = &mut self.names[facet as usize];
        let next = code_at(names.len());
        let code = *self.codes[facet as usize]
            .entry(facet.key(name))
            .or_insert(next);
        if code == next {
            names.push(name.to_string());
        } else if let Some(other) = names.get_mut(index_of(code))
            && name < other.as_str()
        {
            // The same spelling whatever comes first.
            *other = name.to_string();
        }
        code
    }

    pub fn finish(self) -> Table {
        let sorted = self.names.map(sorted);
        let renumber = |codes: Each<Code>| {
            Facet::ALL.map(|facet| match codes[facet as usize] {
                UNKNOWN => UNKNOWN,
                code => sorted[facet as usize].1[index_of(code)],
            })
        };
        let items = self.items.into_iter().map(|item| item.map(renumber));
        Table {
            items: items.collect(),
            names: sorted.map(|(names, _)| names),
        }
    }
}

/// `names` in order, and the new code for each old place.
fn sorted(names: Vec<String>) -> (Vec<String>, Vec<Code>) {
    let mut names: Vec<_> = names.into_iter().enumerate().collect();
    names.sort_by_cached_key(|(_, name)| (name.to_lowercase(), name.clone()));
    let mut codes = vec![UNKNOWN; names.len()];
    for (new, (old, _)) in names.iter().enumerate() {
        codes[*old] = code_at(new);
    }
    (names.into_iter().map(|(_, name)| name).collect(), codes)
}

fn code_at(index: usize) -> Code {
    Code::try_from(index + 1).unwrap_or(Code::MAX)
}

const fn index_of(code: Code) -> usize {
    code as usize - 1
}

impl Table {
    /// Applies `picks` from the first facet on. One without any tune counts as all.
    pub fn narrow(&self, picks: &Picks) -> Narrowing {
        let mut narrowing = Narrowing::default();
        for facet in Facet::ALL {
            let names = self.names_left(facet, &narrowing.picked);
            let picked = self.code(facet, &picks[facet as usize]);
            narrowing.picked[facet as usize] =
                picked.filter(|code| names.binary_search(code).is_ok());
            narrowing.names[facet as usize] = names;
        }
        narrowing
    }

    /// The names of `facet` that any tune with what is `picked` has.
    fn names_left(&self, facet: Facet, picked: &Each<Option<Code>>) -> Vec<Code> {
        let mut is_there = vec![false; self.names[facet as usize].len() + 1];
        let tunes = self.items.iter().flatten();
        for codes in tunes.filter(|codes| matches(codes, picked)) {
            is_there[codes[facet as usize] as usize] = true;
        }
        let codes = (UNKNOWN..).zip(is_there);
        codes
            .filter_map(|(code, is_there)| is_there.then_some(code))
            .collect()
    }

    fn code(&self, facet: Facet, name: &Name) -> Option<Code> {
        match name {
            Name::All => None,
            Name::Unknown => Some(UNKNOWN),
            Name::Known(name) => {
                let key = facet.key(name);
                let mut names = self.names[facet as usize].iter();
                names.position(|it| facet.key(it) == key).map(code_at)
            }
        }
    }

    fn name(&self, facet: Facet, code: Code) -> Name {
        match code {
            UNKNOWN => Name::Unknown,
            _ => Name::Known(self.names[facet as usize][index_of(code)].clone()),
        }
    }

    /// Those of `rows` that there are.
    pub fn names(&self, left: &Narrowing, facet: Facet, rows: Range<usize>) -> Vec<Name> {
        rows.map_while(|row| self.name_at(left, facet, row))
            .collect()
    }

    pub fn name_at(&self, left: &Narrowing, facet: Facet, row: usize) -> Option<Name> {
        let Some(row) = row.checked_sub(1) else {
            return Some(Name::All);
        };
        let code = *left.names[facet as usize].get(row)?;
        Some(self.name(facet, code))
    }

    /// The first name that starts with `text`, in any case.
    pub fn starting_with(&self, left: &Narrowing, facet: Facet, text: &str) -> Option<Name> {
        let text = text.to_lowercase();
        let codes = left.names[facet as usize].iter().copied();
        let mut names = codes.map(|code| self.name(facet, code));
        names.find(|name| match name {
            Name::Known(name) => name.to_lowercase().starts_with(&text),
            Name::All | Name::Unknown => false,
        })
    }
}

impl Narrowing {
    pub fn is_all(&self) -> bool {
        self.picked.iter().all(Option::is_none)
    }

    /// Whether `item` of the table is left.
    pub fn has(&self, table: &Table, item: usize) -> bool {
        let codes = table.items.get(item).and_then(Option::as_ref);
        self.is_all() || codes.is_some_and(|codes| matches(codes, &self.picked))
    }

    pub fn view(&self, facet: Facet) -> FacetView {
        let names = &self.names[facet as usize];
        let picked = self.picked[facet as usize];
        let row = picked.and_then(|code| names.binary_search(&code).ok());
        FacetView {
            len: names.len() + 1,
            selected: row.map_or(0, |row| row + 1),
        }
    }
}

fn matches(codes: &Each<Code>, picked: &Each<Option<Code>>) -> bool {
    let mut both = codes.iter().zip(picked);
    both.all(|(code, picked)| picked.is_none_or(|it| it == *code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Format, author and album; an empty one is not known.
    type Tune = [&'static str; 3];

    /// More names than there are here.
    const ENOUGH: usize = 1000;
    const ANY: &str = "*";
    const NONE: &str = "";

    fn table(tunes: &[Tune]) -> Table {
        let mut builder = Builder::default();
        for names in tunes {
            let [format, author, album] = names.map(|it| (it != NONE).then(|| it.to_string()));
            builder.add(&Row {
                format,
                author,
                album,
                ..Row::new("tune", Kind::Tune)
            });
        }
        builder.finish()
    }

    fn picks(names: Tune) -> Picks {
        names.map(|name| match name {
            ANY => Name::All,
            NONE => Name::Unknown,
            _ => Name::Known(name.into()),
        })
    }

    fn told(name: Name) -> String {
        match name {
            Name::All => ANY.into(),
            Name::Unknown => NONE.into(),
            Name::Known(name) => name,
        }
    }

    // Invariant: the order of the tunes does not decide how a name is spelled.
    #[test]
    fn one_spelling_in_any_order() {
        let (small, large) = (["mod", "Ann", "body blows"], ["mod", "Ann", "Body Blows"]);
        for tunes in [[small, large], [large, small]] {
            let (names, ..) = narrowed(&tunes, [ANY; 3]);
            assert_eq!(names[Facet::Album as usize], [ANY, "Body Blows"]);
        }
    }

    /// The names of each facet, those picked, and the tunes left.
    fn narrowed(tunes: &[Tune], wanted: Tune) -> (Vec<Vec<String>>, Vec<String>, Vec<usize>) {
        let table = table(tunes);
        let left = table.narrow(&picks(wanted));
        let names = |facet| table.names(&left, facet, 0..ENOUGH);
        let all = Facet::ALL.map(|it| names(it).into_iter().map(told).collect::<Vec<_>>());
        let picked = Facet::ALL.map(|it| all[it as usize][left.view(it).selected].clone());
        for facet in Facet::ALL {
            assert_eq!(left.view(facet).len, all[facet as usize].len());
        }
        let items = (0..tunes.len()).filter(|item| left.has(&table, *item));
        (all.into(), picked.into(), items.collect())
    }

    const TUNES: [Tune; 5] = [
        ["SID", "Galway", ""],
        ["MOD", "Burke", "Qwak"],
        ["MOD", "Burke", ""],
        ["MOD", "Follin", "qwak"],
        ["SID", "Follin", ""],
    ];

    macro_rules! narrowing_tests {
        ($($name:ident: $wanted:expr => $authors:expr, $albums:expr, $picked:expr, $left:expr;)*) => {$(
            #[test]
            fn $name() {
                let (names, picked, left) = narrowed(&TUNES, $wanted);
                assert_eq!(names[0], ["*", "MOD", "SID"]);
                assert_eq!((&names[1][..], &names[2][..]), (&$authors.map(String::from)[..], &$albums.map(String::from)[..]));
                assert_eq!(picked, $picked);
                assert_eq!(left, $left);
            }
        )*};
    }

    narrowing_tests! {
        all_is_everything: ["*", "*", "*"] =>
            ["*", "Burke", "Follin", "Galway"], ["*", "", "Qwak"], ["*", "*", "*"], [0, 1, 2, 3, 4];
        format_narrows_what_is_after_it: ["SID", "*", "*"] =>
            ["*", "Follin", "Galway"], ["*", ""], ["SID", "*", "*"], [0, 4];
        later_ones_leave_earlier_ones: ["*", "Follin", "*"] =>
            ["*", "Burke", "Follin", "Galway"], ["*", "", "Qwak"], ["*", "Follin", "*"], [3, 4];
        unknown_can_be_picked: ["MOD", "*", ""] =>
            ["*", "Burke", "Follin"], ["*", "", "Qwak"], ["MOD", "*", ""], [2];
        albums_ignore_case: ["*", "*", "QWAK"] =>
            ["*", "Burke", "Follin", "Galway"], ["*", "", "Qwak"], ["*", "*", "Qwak"], [1, 3];
        what_is_not_there_is_all: ["SID", "Burke", "Qwak"] =>
            ["*", "Follin", "Galway"], ["*", ""], ["SID", "*", "*"], [0, 4];
    }

    // Invariant: nobody disappears in somebody with a like name.
    #[test]
    fn case_tells_authors_apart() {
        let (names, _, left) = narrowed(&[["", "DD", ""], ["", "Dd", ""]], ["*", "Dd", "*"]);
        assert_eq!(names[1], ["*", "DD", "Dd"]);
        assert_eq!(left, [1]);
    }

    #[test]
    fn folders_are_only_in_everything() {
        let mut builder = Builder::default();
        builder.add(&Row::new("folder", Kind::Folder));
        builder.add(&Row::new("tune", Kind::Tune));
        let table = builder.finish();
        let has = |wanted| {
            let left = table.narrow(&picks(wanted));
            [0, 1].map(|item| left.has(&table, item))
        };
        assert_eq!(has([ANY; 3]), [true, true]);
        assert_eq!(has([NONE, ANY, ANY]), [false, true]);
    }

    macro_rules! start_tests {
        ($($name:ident: $text:expr => $found:expr;)*) => {$(
            #[test]
            fn $name() {
                let table = table(&TUNES);
                let left = table.narrow(&picks(["MOD", ANY, ANY]));
                let found = table.starting_with(&left, Facet::Author, $text).map(told);
                assert_eq!(found.as_deref(), $found);
            }
        )*};
    }

    start_tests! {
        start_in_any_case: "fO" => Some("Follin");
        start_is_no_middle: "ollin" => None;
        start_only_of_what_is_left: "gal" => None;
    }

    fn name() -> impl Strategy<Value = &'static str> {
        prop::sample::select(vec![NONE, "a", "B", "b", "C c"])
    }

    fn pick() -> impl Strategy<Value = &'static str> {
        prop_oneof![Just(ANY), name(), Just("gone")]
    }

    /// What is expected, told in the plainest way.
    fn is_same(facet: usize, a: &str, b: &str) -> bool {
        a == b || (facet == 2 && a.to_lowercase() == b.to_lowercase())
    }

    proptest! {
        // Invariant: exactly the tunes with what is picked are left, and each facet has
        // exactly the names of tunes with what is picked before it.
        #[test]
        fn names_and_tunes_are_those_of_a_plain_filter(
            tunes in prop::collection::vec([name(), name(), name()], 0..12),
            wanted in [pick(), pick(), pick()],
        ) {
            let (names, picked, left) = narrowed(&tunes, wanted);
            let mut expected: Vec<usize> = (0..tunes.len()).collect();
            for facet in 0..3 {
                let is_there = |name: &str| {
                    expected.iter().any(|item| is_same(facet, tunes[*item][facet], name))
                };
                prop_assert!(names[facet][1..].iter().all(|name| is_there(name)));
                let is_listed = |item: &usize| {
                    let name = tunes[*item][facet];
                    names[facet][1..].iter().filter(|it| is_same(facet, it, name)).count() == 1
                };
                prop_assert!(expected.iter().all(is_listed));
                let is_all = wanted[facet] == ANY || !is_there(wanted[facet]);
                prop_assert_eq!(picked[facet] == ANY, is_all);
                if !is_all {
                    expected.retain(|item| is_same(facet, tunes[*item][facet], wanted[facet]));
                }
            }
            prop_assert_eq!(left, expected);
        }
    }
}
