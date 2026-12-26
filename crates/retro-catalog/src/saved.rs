// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What everything that is saved has in common: a format of its own, and a checksum, as
//! disks go bad.

use crate::Checksum;
use crate::names::CHECKSUM_BYTES;

/// The `format`, the checksum of the `body`, and the `body`.
pub fn seal(format: &[u8], body: &[u8]) -> Vec<u8> {
    [format, Checksum::of(body).bytes(), body].concat()
}

/// The body, unless it is damaged or of another `format`.
pub fn open<'a>(format: &[u8], bytes: &'a [u8]) -> Option<Reader<'a>> {
    let rest = bytes.strip_prefix(format)?;
    let (checksum, body) = rest.split_first_chunk::<CHECKSUM_BYTES>()?;
    (Checksum::of(body).bytes() == checksum).then_some(Reader(body))
}

pub fn put_option<T>(out: &mut Vec<u8>, value: Option<T>, put: impl FnOnce(&mut Vec<u8>, T)) {
    out.push(value.is_some().into());
    if let Some(value) = value {
        put(out, value);
    }
}

pub fn put_text(out: &mut Vec<u8>, text: &str) {
    put_bytes(out, text.as_bytes());
}

/// With their number in front, in 64 bits, as that always fits.
pub fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u64).to_le_bytes());
    out.extend(bytes);
}

/// Whatever is left to read. `None` where that is not as written.
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    /// All that is left.
    pub const fn rest(&self) -> &'a [u8] {
        self.0
    }

    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn option<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<Option<T>> {
        match self.flag()? {
            false => Some(None),
            true => read(self).map(Some),
        }
    }

    pub fn flag(&mut self) -> Option<bool> {
        self.array().map(|[byte]| byte != 0)
    }

    pub fn checksum(&mut self) -> Option<Checksum> {
        self.array().map(Checksum::from_bytes)
    }

    pub fn text(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?).ok()
    }

    pub fn bytes(&mut self) -> Option<Vec<u8>> {
        let length = self.number()?.try_into().ok()?;
        let (bytes, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(bytes.to_vec())
    }

    pub fn number(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (array, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*array)
    }
}
