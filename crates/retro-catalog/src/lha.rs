// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Files in LHA archives, the usual ones on an Amiga.

use delharc::{LhaDecodeReader, LhaHeader};
use std::io::{self, Cursor, Read};

/// Types of headers that hold parts of a path.
const FILE_NAME: u8 = 1;
const FOLDER: u8 = 2;
/// Between folders in headers of their own.
const FOLDER_END: u8 = 0xFF;

/// Path and contents.
pub type File = (String, Vec<u8>);

/// All files in `archive`, in the order they are in there, if they have no more bytes
/// than `most` together: a damaged archive may claim to hold anything. Volumes, such as
/// `DH0:`, are folders like any other.
///
/// # Errors
/// If any of it is damaged, too long, or packed in a way nobody knows.
pub fn unlha(archive: &[u8], most: u64) -> io::Result<Vec<File>> {
    let mut reader = LhaDecodeReader::new(Cursor::new(archive)).map_err(damaged)?;
    let (mut files, mut room) = (vec![], most);
    loop {
        if !reader.header().is_directory() {
            // Read from the header, as the library spells an accented letter and a
            // literal `%fb` the same.
            let path = path(reader.header());
            let length = reader.header().original_size;
            room = room
                .checked_sub(length)
                .ok_or_else(|| damaged("too long"))?;
            files.push((path, contents(&mut reader)?));
        }
        if !reader.seek_next_file().map_err(damaged)? {
            return Ok(files);
        }
    }
}

/// Grows with what is there, whatever length the header claims.
fn contents(reader: &mut LhaDecodeReader<Cursor<&[u8]>>) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    reader.read_to_end(&mut bytes).map_err(damaged)?;
    reader.crc_check().map_err(damaged)?;
    Ok(bytes)
}

/// As text, since the library's errors hold on to the archive.
fn damaged(why: impl ToString) -> io::Error {
    let why = format!("damaged LHA archive: {}", why.to_string());
    io::Error::new(io::ErrorKind::InvalidData, why)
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

#[cfg(test)]
#[path = "../tests/lha/mod.rs"]
mod testing;

#[cfg(test)]
mod tests {
    use super::testing::{archive, compressed, joined, latin1_archive, newer_archive};
    use super::*;
    use proptest::prelude::*;

    const PLENTY: u64 = 1 << 20;

    fn paths(archive: &[u8]) -> Vec<String> {
        let files = unlha(archive, PLENTY).unwrap();
        files.into_iter().map(|(path, _)| path).collect()
    }

    macro_rules! path_tests {
        ($($name:ident: $archive:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(paths(&$archive), $expected);
                }
            )*
        };
    }

    path_tests! {
        volumes_are_folders: archive(&[("DH0:a", b"")]) => ["DH0/a"],
        backslashes_end_folders: archive(&[("A\\b", b"")]) => ["A/b"],
        // Invariant: paths with `..` lead nowhere.
        nothing_leads_up: archive(&[("../A/./../b", b"")]) => ["A/b"],
        no_nameless_folders: archive(&[("/A//b", b"")]) => ["A/b"],
        accents_are_latin1: latin1_archive(b"fl\xFBte", b"") => ["fl\u{fb}te"],
        percent_signs_are_no_accents: archive(&[("fl%fbte", b"")]) => ["fl%fbte"],
        comments_are_no_names: latin1_archive(b"a\0by me", b"") => ["a"],
        newer_headers_have_folders_apart: newer_archive(b"A\xFFB\xFF", b"\xFB", b"") => ["A/B/\u{fb}"],
        folders_are_no_files: archive(&[("A/", b""), ("A/b", b"")]) => ["A/b"],
        in_the_order_they_came: joined(&[&archive(&[("b", b"")]), &archive(&[("a", b"")])]) => ["b", "a"],
    }

    #[test]
    fn files_come_out_as_they_went_in() {
        let files: [(&str, &[u8]); 3] = [("a", b"first"), ("B/c", b""), ("d", &[7; 9000])];
        let expected = files.map(|(path, bytes)| (path.to_string(), bytes.to_vec()));
        assert_eq!(unlha(&archive(&files), PLENTY).unwrap(), expected);
    }

    // Invariant: no archive takes endless memory.
    #[test]
    fn long_archives_are_refused() {
        let two = archive(&[("a", b"123"), ("b", b"45")]);
        assert!(unlha(&two, 5).is_ok());
        assert!(unlha(&two, 4).is_err());
    }

    #[test]
    fn packed_files_are_unpacked() {
        let (bytes, expected) = compressed("a");
        assert_eq!(
            unlha(&bytes, PLENTY).unwrap(),
            [("a".to_string(), expected)]
        );
    }

    #[test]
    fn damaged_packed_files_are_refused() {
        let (mut bytes, _) = compressed("a");
        // The end, and the last bytes of the file; the one before has the letter.
        const AFTER_LETTER: usize = 4;
        let letter = bytes.len() - 1 - AFTER_LETTER;
        bytes[letter] ^= 1;
        assert!(unlha(&bytes, PLENTY).is_err());
    }

    #[test]
    fn unknown_methods_are_refused() {
        let (mut bytes, _) = compressed("a");
        // `-lh5-` becomes `-lh9-`, and the sum of the header stays right.
        bytes[5] = b'9';
        bytes[1] += 4;
        assert!(unlha(&bytes, PLENTY).is_err());
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [&b""[..], b"<html>Busy</html>"] {
            assert!(unlha(bad, PLENTY).is_err());
        }
    }

    proptest! {
        // Invariant: no archive crashes us, or gives more than there may be.
        #[test]
        fn damage_is_survived(at: prop::sample::Index, byte: u8, end: prop::sample::Index) {
            let sound = joined(&[&compressed("a").0, &archive(&[("fp.a", b"some text")])]);
            let mut bytes = sound.clone();
            bytes[at.index(sound.len())] = byte;
            for bad in [&bytes[..], &sound[..end.index(sound.len())]] {
                let files = unlha(bad, 100).unwrap_or_default();
                prop_assert!(files.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() <= 100);
            }
        }

        #[test]
        fn noise_is_survived(bytes: Vec<u8>) {
            let _ = unlha(&bytes, PLENTY);
        }
    }
}
