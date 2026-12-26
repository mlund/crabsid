// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What tunes and files go by.

use crate::SourceId;
use md5::{Digest, Md5};
use std::error::Error;
use std::fmt;
use std::str::FromStr;

pub const CHECKSUM_BYTES: usize = 16;

/// Tells files apart by their content. Not safe against forgery: it is MD5, as
/// that is what archives publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Checksum([u8; CHECKSUM_BYTES]);

/// Leads to a tune, as an opaque name that is also good as text.
///
/// Where the content of a tune is known, it alone makes the ID, so that identical
/// files are one tune wherever they are, also after a restart or on another machine.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TuneId(pub(crate) Target);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Content(Checksum),
    /// Whatever is at a path in a source. The path may come from anywhere, so it
    /// has to be checked before use.
    Place(SourceId, String),
}

const CONTENT: &str = "md5";
const PLACE: &str = "at";

impl TuneId {
    /// That of a file with this `checksum`. Tunes of several files will need one
    /// made from all of them, so nothing else makes IDs from content.
    pub(crate) const fn of(checksum: Checksum) -> Self {
        Self(Target::Content(checksum))
    }

    pub(crate) fn at(source: &SourceId, path: &str) -> Self {
        Self(Target::Place(source.clone(), path.to_string()))
    }
}

impl fmt::Display for TuneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Target::Content(checksum) => write!(f, "{CONTENT}:{checksum}"),
            // With the length of the root, as nothing else tells where it ends.
            Target::Place(source, path) => {
                let root = source.root();
                write!(f, "{PLACE}:{}:{root}/{path}", root.len())
            }
        }
    }
}

impl FromStr for TuneId {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, ParseError> {
        let id = match text.split_once(':') {
            Some((CONTENT, checksum)) => Self::of(checksum.parse()?),
            Some((PLACE, place)) => parse_place(place).ok_or(ParseError)?,
            _ => return Err(ParseError),
        };
        // Or else one ID could have several texts.
        if id.to_string() == text {
            Ok(id)
        } else {
            Err(ParseError)
        }
    }
}

fn parse_place(text: &str) -> Option<TuneId> {
    let (length, address) = text.split_once(':')?;
    let (root, path) = address.split_at_checked(length.parse().ok()?)?;
    Some(TuneId::at(&SourceId::new(root), path.strip_prefix('/')?))
}

/// Text that is no name of the kind asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseError;

impl Checksum {
    /// That of a file with these `bytes`.
    pub fn of(bytes: &[u8]) -> Self {
        Self(Md5::digest(bytes).into())
    }

    pub(crate) const fn from_bytes(bytes: [u8; CHECKSUM_BYTES]) -> Self {
        Self(bytes)
    }

    pub(crate) const fn bytes(&self) -> &[u8; CHECKSUM_BYTES] {
        &self.0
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
