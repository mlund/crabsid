// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What a scan of a folder has found, in a form to save. Private, so that it can
//! change: records of another version count as none, and the next scan makes new ones.

use crate::Checksum;
use crate::saved::{Reader, open, put_option, put_text, seal};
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

/// Whether the scan was complete, and one record
/// after the other.
pub fn encode(records: &[Record], is_complete: bool) -> Vec<u8> {
    let mut body = vec![is_complete.into()];
    for record in records {
        put_record(&mut body, record);
    }
    seal(FORMAT, &body)
}

/// The records in `bytes` and whether the scan was complete, unless they are damaged or
/// of another version.
pub fn decode(bytes: &[u8]) -> Option<(Vec<Record>, bool)> {
    let mut body = open(FORMAT, bytes)?;
    let is_complete = body.flag()?;
    let mut records = vec![];
    while !body.is_empty() {
        records.push(record(&mut body)?);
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

fn record(body: &mut Reader) -> Option<Record> {
    Some(Record {
        path: body.text()?,
        size: body.number()?,
        stamp: body.text()?,
        tune: body.option(content)?,
    })
}

fn content(body: &mut Reader) -> Option<Content> {
    Some(Content {
        checksum: body.checksum()?,
        header: Header {
            title: body.option(Reader::text)?,
            author: body.option(Reader::text)?,
            released: body.option(Reader::text)?,
        },
    })
}
