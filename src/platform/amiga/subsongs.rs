// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! How subsongs are counted: from one here, from anywhere by Amiga players.

use uade::SubsongRange;

/// The subsongs of one tune.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subsongs {
    /// The player's number for the first; `None` if it never said.
    first: Option<u32>,
    /// At least one.
    count: u16,
}

impl Subsongs {
    /// `range` must be from a tune started at its own default: when asked for a
    /// subsong it lacks, a player reports a range that includes it.
    pub fn new(range: Option<SubsongRange>) -> Self {
        let beyond_first = range.map_or(0, |range| signed(range.last) - signed(range.first));
        Self {
            first: range.map(|range| range.first),
            count: u16::try_from(beyond_first.max(0) + 1).unwrap_or(u16::MAX),
        }
    }

    pub const fn count(self) -> u16 {
        self.count
    }

    pub fn contains(self, subsong: u16) -> bool {
        (1..=self.count).contains(&subsong)
    }

    /// The player's number for `subsong`, or `None` to leave it to the player.
    pub fn number(self, subsong: u16) -> Option<u32> {
        let after_first = u32::from(subsong.saturating_sub(1));
        self.first.map(|first| first.saturating_add(after_first))
    }

    /// The subsong with the player's `number`, or the nearest there is.
    pub fn subsong(self, number: u32) -> u16 {
        let after_first = number.saturating_sub(self.first.unwrap_or(number));
        let subsong = u16::try_from(after_first.saturating_add(1)).unwrap_or(u16::MAX);
        subsong.min(self.count)
    }
}

/// Players count in signed numbers, and may say that the last is -1.
fn signed(number: u32) -> i64 {
    number.cast_signed().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Invariant: subsongs are always within 1..=count, and lead to the
    // player's own numbers and back.
    macro_rules! range_tests {
        ($($name:ident: ($first:expr, $last:expr) => $count:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let range = SubsongRange { first: $first, last: $last, current: $first };
                    let subsongs = Subsongs::new(Some(range));
                    assert_eq!(subsongs.count(), $count);
                    for subsong in [1, $count] {
                        assert!(subsongs.contains(subsong));
                        let number = subsongs.number(subsong).unwrap();
                        assert_eq!(number, $first + u32::from(subsong) - 1);
                        assert_eq!(subsongs.subsong(number), subsong);
                    }
                    assert!(!subsongs.contains(0));
                    assert_eq!(subsongs.contains($count), !subsongs.contains($count.wrapping_add(1)));
                    assert_eq!(subsongs.subsong(0), 1);
                    assert_eq!(subsongs.subsong(u32::MAX), $count);
                }
            )*
        };
    }

    range_tests! {
        from_zero: (0, 4) => 5_u16,
        from_one: (1, 3) => 3_u16,
        from_five: (5, 9) => 5_u16,
        just_one: (1, 1) => 1_u16,
        backwards: (3, 1) => 1_u16,
        beyond_u16: (0, 100_000) => u16::MAX,
        last_is_minus_one: (0, u32::MAX) => 1_u16,
    }

    #[test]
    fn silent_player_has_one_subsong_of_its_own_choice() {
        let subsongs = Subsongs::new(None);
        assert_eq!((subsongs.count(), subsongs.number(1)), (1, None));
        assert_eq!(subsongs.subsong(7), 1);
    }
}
