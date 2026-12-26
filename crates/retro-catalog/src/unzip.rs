// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Just enough of the ZIP format for an archive of one file. Whole libraries for it
//! bring along what a browser does not have.

use miniz_oxide::inflate::decompress_to_vec_with_limit;
use std::io;

const MAGIC: &[u8] = b"PK\x03\x04";
const METHOD: usize = 8;
const NAME_LENGTH: usize = 26;
const EXTRA_LENGTH: usize = 28;
const HEADER: usize = 30;
const DEFLATED: u16 = 8;

/// The first file in `zip`, if it has this `name`, and no more bytes than `most`: a
/// damaged archive may claim to hold anything.
///
/// # Errors
/// If that is not what `zip` is.
pub fn unzip(zip: &[u8], name: &str, most: usize) -> io::Result<Vec<u8>> {
    let packed = packed(zip, name).ok_or_else(|| wrong("not an archive of", name))?;
    decompress_to_vec_with_limit(packed, most).map_err(|_| wrong("damaged or too long:", name))
}

/// The packed bytes, and whatever comes after them; they tell themselves where they end.
fn packed<'a>(zip: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let word = |at: usize| Some(u16::from_le_bytes(*zip.get(at..)?.first_chunk()?));
    let name_length = usize::from(word(NAME_LENGTH)?);
    let extra_length = usize::from(word(EXTRA_LENGTH)?);
    let is_wanted = zip.starts_with(MAGIC)
        && word(METHOD)? == DEFLATED
        && zip.get(HEADER..HEADER + name_length)? == name.as_bytes();
    is_wanted.then_some(zip.get(HEADER + name_length + extra_length..)?)
}

fn wrong(why: &str, name: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{why} {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn zipped(name: &str, bytes: &[u8]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(vec![]));
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn file_comes_out_as_it_went_in() {
        let bytes: Vec<_> = (0..100_000_u32)
            .flat_map(|it| it.wrapping_mul(it).to_le_bytes())
            .collect();
        assert_eq!(
            unzip(&zipped("a", &bytes), "a", bytes.len()).unwrap(),
            bytes
        );
    }

    // Invariant: no download takes more memory than there may be.
    #[test]
    fn long_files_are_refused() {
        let zip = zipped("a", b"12345");
        assert_eq!(unzip(&zip, "a", 5).unwrap(), b"12345");
        assert!(unzip(&zip, "a", 4).is_err());
    }

    #[test]
    fn anything_else_is_refused() {
        let zip = zipped("a", b"12345");
        assert!(unzip(&zip, "b", 5).is_err());
        assert!(unzip(b"<html>Busy</html>", "a", 5).is_err());
        for end in 0..HEADER + 6 {
            assert!(unzip(&zip[..end], "a", 5).is_err(), "{end}");
        }
    }
}
