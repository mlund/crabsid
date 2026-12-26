// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What a scan of a folder has found, in a form to save. Private, so that it can
//! change: records of another version count as none, and the next scan makes new ones.

use crate::Checksum;
use crate::names::CHECKSUM_BYTES;
use crate::sid::Header;

/// Change the number whenever the format changes, or what a scan takes for music.
const FORMAT: &[u8] = b"retro-catalog files 1\n";

/// About one file.
#[derive(Clone, PartialEq, Eq)]
pub struct Record {
    pub path: String,
    /// As in the listing, to tell whether the file has changed.
    pub size: u64,
    pub stamp: String,
    /// `None` if it is no music, which is also good to know before reading it again.
    pub tune: Option<Content>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Content {
    pub checksum: Checksum,
    pub header: Header,
}

/// The format, the checksum of the rest, whether the scan was complete, and one record
/// after the other.
pub fn encode(records: &[Record], is_complete: bool) -> Vec<u8> {
    let mut body = vec![is_complete.into()];
    for record in records {
        put_record(&mut body, record);
    }
    let checksum = Checksum::of(&body);
    [FORMAT, checksum.bytes(), &body].concat()
}

/// The records in `bytes` and whether the scan was complete, unless they are damaged or
/// of another version.
pub fn decode(bytes: &[u8]) -> Option<(Vec<Record>, bool)> {
    let rest = bytes.strip_prefix(FORMAT)?;
    let (checksum, body) = rest.split_first_chunk::<CHECKSUM_BYTES>()?;
    if Checksum::of(body).bytes() != checksum {
        return None;
    }
    let mut body = Reader(body);
    let is_complete = body.flag()?;
    let mut records = vec![];
    while !body.0.is_empty() {
        records.push(body.record()?);
    }
    Some((records, is_complete))
}

fn put_record(out: &mut Vec<u8>, record: &Record) {
    put_text(out, &record.path);
    out.extend(record.size.to_le_bytes());
    put_text(out, &record.stamp);
    put_option(out, record.tune.as_ref(), |out, tune| {
        out.extend(tune.checksum.bytes());
        let header = &tune.header;
        for text in [&header.title, &header.author, &header.released] {
            put_option(out, text.as_ref(), |out, text| put_text(out, text));
        }
    });
}

fn put_option<T>(out: &mut Vec<u8>, value: Option<T>, put: impl FnOnce(&mut Vec<u8>, T)) {
    out.push(value.is_some().into());
    if let Some(value) = value {
        put(out, value);
    }
}

/// With its length in front. 64 bits, as that of any text fits.
fn put_text(out: &mut Vec<u8>, text: &str) {
    out.extend((text.len() as u64).to_le_bytes());
    out.extend(text.as_bytes());
}

/// Whatever is left to read. `None` where that is not as written.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn record(&mut self) -> Option<Record> {
        Some(Record {
            path: self.text()?,
            size: self.number()?,
            stamp: self.text()?,
            tune: self.option(Self::content)?,
        })
    }

    fn content(&mut self) -> Option<Content> {
        Some(Content {
            checksum: Checksum::from_bytes(self.array()?),
            header: Header {
                title: self.option(Self::text)?,
                author: self.option(Self::text)?,
                released: self.option(Self::text)?,
            },
        })
    }

    fn option<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<Option<T>> {
        match self.flag()? {
            false => Some(None),
            true => read(self).map(Some),
        }
    }

    fn flag(&mut self) -> Option<bool> {
        self.array().map(|[byte]| byte != 0)
    }

    fn text(&mut self) -> Option<String> {
        let length = self.number()?.try_into().ok()?;
        let (text, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        String::from_utf8(text.to_vec()).ok()
    }

    fn number(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (array, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*array)
    }
}
