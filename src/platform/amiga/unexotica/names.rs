// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Names of files in LHA archives.
//!
//! Read from the headers, as unpacking spells an accented letter and a literal
//! `%fb` the same.

use delharc::{LhaDecodeReader, LhaHeader};
use std::io::{self, Cursor};

/// Types of headers that hold parts of a path.
const FILE_NAME: u8 = 1;
const FOLDER: u8 = 2;
/// Between folders in headers of their own.
const FOLDER_END: u8 = 0xFF;

/// Paths of all files in `archive`, in the order they are unpacked. Volumes,
/// such as `DH0:`, are folders like any other.
pub fn names(archive: &[u8]) -> io::Result<Vec<String>> {
    let mut reader = LhaDecodeReader::new(Cursor::new(archive)).map_err(|why| damaged(&why))?;
    let mut names = vec![];
    loop {
        if !reader.header().is_directory() {
            names.push(path(reader.header()));
        }
        if !reader.seek_next_file().map_err(|why| damaged(&why))? {
            return Ok(names);
        }
    }
}

/// The library's errors hold on to the archive.
fn damaged(why: &impl ToString) -> io::Error {
    io::Error::other(why.to_string())
}

fn path(header: &LhaHeader) -> String {
    let extra = |wanted| {
        let mut found = header.iter_extra().filter_map(move |extra| {
            let (kind, data) = extra.split_first()?;
            (*kind == wanted && !data.is_empty()).then_some(data)
        });
        found.next()
    };
    let folder = extra(FOLDER).unwrap_or_default();
    let name = extra(FILE_NAME).unwrap_or(&header.filename);
    // A comment may follow the name.
    let name = name.split(|byte| *byte == 0).next().unwrap_or_default();
    let parts = [folder, name]
        .into_iter()
        .flat_map(|path| path.split(ends_folder));
    let parts = parts.filter(|part| !matches!(*part, b"" | b"." | b".."));
    parts.map(latin1).collect::<Vec<_>>().join("/")
}

const fn ends_folder(byte: &u8) -> bool {
    matches!(*byte, b'/' | b'\\' | b':' | FOLDER_END)
}

/// Amigas write names in Latin-1, whose bytes are the first of Unicode.
fn latin1(name: &[u8]) -> String {
    name.iter().copied().map(char::from).collect()
}
