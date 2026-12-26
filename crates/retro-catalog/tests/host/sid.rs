// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Files made by hand, by the specification of the format.

const TITLE: usize = 0x16;
const AUTHOR: usize = 0x36;
const RELEASED: usize = 0x56;
const DATA_OFFSET: u8 = 0x7C;

/// A file that can be played, with nothing in its header.
pub fn sid(mark: u8) -> Vec<u8> {
    let mut file = vec![0; usize::from(DATA_OFFSET)];
    file[..4].copy_from_slice(b"PSID");
    file[5] = 2;
    file[7] = DATA_OFFSET;
    // The address to load at, then code.
    file.extend([0, 0x10, mark]);
    file
}

/// One whose header has these names, in Latin-1.
pub fn named(title: &[u8], author: &[u8], released: &[u8]) -> Vec<u8> {
    let mut file = sid(0);
    for (at, text) in [(TITLE, title), (AUTHOR, author), (RELEASED, released)] {
        file[at..at + text.len()].copy_from_slice(text);
    }
    file
}
