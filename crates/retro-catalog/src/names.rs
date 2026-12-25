// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What tunes and files go by.

use crate::hvsc;
use md5::{Digest, Md5};
use std::error::Error;
use std::fmt;
use std::str::FromStr;

const CHECKSUM_BYTES: usize = 16;

/// Tells files apart by their content. Not safe against forgery: it is MD5, as
/// that is what archives publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Checksum([u8; CHECKSUM_BYTES]);

/// Leads to the same tune for as long as its archive has it. As text, for a playlist
/// or a link, it is also the path in [`browse`](crate::Catalog::browse).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TuneId(String);

impl TuneId {
    /// That of what is at `path` in HVSC, if it can be a tune.
    pub(crate) fn in_hvsc(path: &str) -> Option<Self> {
        hvsc::is_tune(path).then(|| Self(format!("{}/{path}", hvsc::SOURCE)))
    }

    /// Where it is in HVSC.
    pub(crate) fn hvsc_path(&self) -> &str {
        &self.0[hvsc::SOURCE.len() + 1..]
    }
}

impl fmt::Display for TuneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for TuneId {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, ParseError> {
        match text.split_once('/') {
            Some((hvsc::SOURCE, path)) => Self::in_hvsc(path).ok_or(ParseError),
            _ => Err(ParseError),
        }
    }
}

/// Text that is no name of the kind asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseError;

impl Checksum {
    /// That of a file with these `bytes`.
    pub fn of(bytes: &[u8]) -> Self {
        Self(Md5::digest(bytes).into())
    }
}

/// As 32 hexadecimal digits, in lower case.
impl fmt::Display for Checksum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// From 32 hexadecimal digits, in either case.
impl FromStr for Checksum {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, ParseError> {
        let mut sum = [0; CHECKSUM_BYTES];
        // Also keeps out the sign that numbers may start with.
        if text.len() != 2 * sum.len() || !text.bytes().all(|it| it.is_ascii_hexdigit()) {
            return Err(ParseError);
        }
        for (at, byte) in sum.iter_mut().enumerate() {
            let digits = &text[2 * at..2 * at + 2];
            *byte = u8::from_str_radix(digits, 16).map_err(|_| ParseError)?;
        }
        Ok(Self(sum))
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a valid name")
    }
}

impl Error for ParseError {}
