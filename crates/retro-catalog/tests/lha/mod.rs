// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! LHA archives made here, so that nobody else has rights to them.

#![allow(dead_code, reason = "each user needs other parts of it")]

/// CRC-16/ARC, reflected.
const POLYNOMIAL: u16 = 0xA001;
const STORED: &[u8] = b"-lh0-";
const COMPRESSED: &[u8] = b"-lh5-";
const TIME: [u8; 4] = [0; 4];
const ATTRIBUTES_AND_LEVEL: [u8; 2] = [0x20, 0];
const END: u8 = 0;

/// An archive of `files`, not compressed, the way an Amiga writes it.
pub fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let entries = files
        .iter()
        .flat_map(|(name, data)| entry(STORED, name.as_bytes(), data, data));
    entries.chain([END]).collect()
}

/// An archive of one file, whose `name` may have accents.
pub fn latin1_archive(name: &[u8], data: &[u8]) -> Vec<u8> {
    [entry(STORED, name, data, data), vec![END]].concat()
}

/// One archive with the files of all `archives`.
pub fn joined(archives: &[&[u8]]) -> Vec<u8> {
    let entries = archives.iter().map(|it| it.strip_suffix(&[END]).unwrap());
    entries.flatten().copied().chain([END]).collect()
}

/// An archive of one compressed file, and what is in that.
pub fn compressed(name: &str) -> (Vec<u8>, Vec<u8>) {
    const LETTER: u8 = b'a';
    const LENGTH: u8 = 50;
    // Letters take no bits at all if there is only one: with no lengths of codes, each
    // table is a zero and that code. As (value, bits).
    let fields: [(u64, u32); 7] = [
        (LENGTH.into(), 16),
        (0, 5),
        (0, 5),
        (0, 9),
        (LETTER.into(), 9),
        (0, 4),
        (0, 4),
    ];
    let packed = fields
        .iter()
        .fold(0, |all, (value, bits)| (all << bits) | value);
    let unused = u64::BITS - fields.iter().map(|(_, bits)| bits).sum::<u32>();
    let packed = (packed << unused).to_be_bytes();
    let data = vec![LETTER; LENGTH.into()];
    let archive = [
        entry(COMPRESSED, name.as_bytes(), &packed, &data),
        vec![END],
    ];
    (archive.concat(), data)
}

/// An archive of one file, with a header of level 2.
pub fn newer_archive(folder: &[u8], name: &[u8], data: &[u8]) -> Vec<u8> {
    let size = u32::try_from(data.len()).unwrap().to_le_bytes();
    // Each part starts with its length, which includes these two bytes and
    // the one for its type.
    let length = |part: &[u8]| u16::try_from(part.len() + 3).unwrap().to_le_bytes();
    let header = [
        STORED,
        &size,
        &size,
        &TIME,
        &[0x20, 2],
        &crc16(data).to_le_bytes(),
        b"A",
        &length(name),
        &[1],
        name,
        &length(folder),
        &[2],
        folder,
        &[0, 0],
    ]
    .concat();
    let length = u16::try_from(header.len() + 2).unwrap().to_le_bytes();
    [&length, &header[..], data, &[END]].concat()
}

fn entry(method: &[u8], name: &[u8], packed: &[u8], data: &[u8]) -> Vec<u8> {
    let size = |data: &[u8]| u32::try_from(data.len()).unwrap().to_le_bytes();
    let header = [
        method,
        &size(packed),
        &size(data),
        &TIME,
        &ATTRIBUTES_AND_LEVEL,
        &[u8::try_from(name.len()).unwrap()],
        name,
        &crc16(data).to_le_bytes(),
    ]
    .concat();
    let checksum = header
        .iter()
        .fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    let length = u8::try_from(header.len()).unwrap();
    [&[length, checksum], &header[..], packed].concat()
}

fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0, |crc, byte| {
        (0..u8::BITS).fold(crc ^ u16::from(*byte), |crc, _| {
            (crc >> 1) ^ if crc & 1 == 1 { POLYNOMIAL } else { 0 }
        })
    })
}
