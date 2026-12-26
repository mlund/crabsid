// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! A tune with all it needs, in a form to keep. Private, so that it can change: tunes of
//! another version count as none, and are downloaded again.

use crate::Checksum;
use crate::saved::{open, put_bytes, put_text, seal};

/// Change the number whenever the format changes.
const FORMAT: &[u8] = b"retro-catalog tune 1\n";

/// In one piece, so that files of different versions never mix.
#[derive(Debug, PartialEq, Eq)]
pub struct Kept {
    /// That of the archive when they came.
    pub edition: Checksum,
    /// Paths and contents, the tune itself first.
    pub files: Vec<(String, Vec<u8>)>,
}

impl Kept {
    pub fn encode(&self) -> Vec<u8> {
        let mut body = self.edition.bytes().to_vec();
        for (path, bytes) in &self.files {
            put_text(&mut body, path);
            put_bytes(&mut body, bytes);
        }
        seal(FORMAT, &body)
    }

    /// `None` if the bytes are damaged or of another version.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut body = open(FORMAT, bytes)?;
        let edition = body.checksum()?;
        let mut files = vec![];
        while !body.is_empty() {
            files.push((body.text()?, body.bytes()?));
        }
        Some(Self { edition, files })
    }
}
