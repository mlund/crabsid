// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! LHA archives made here, so that nobody else has rights to them.

/// CRC-16/ARC, reflected.
const POLYNOMIAL: u16 = 0xA001;
const STORED: &[u8] = b"-lh0-";
const TIME: [u8; 4] = [0; 4];
const ATTRIBUTES_AND_LEVEL: [u8; 2] = [0x20, 0];
const END: u8 = 0;

/// An archive of `files`, not compressed, the way an Amiga writes it.
pub fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let entries = files
        .iter()
        .flat_map(|(name, data)| entry(name.as_bytes(), data));
    entries.chain([END]).collect()
}

/// An archive of one file, whose `name` may have accents.
pub fn latin1_archive(name: &[u8], data: &[u8]) -> Vec<u8> {
    [entry(name, data), vec![END]].concat()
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

fn entry(name: &[u8], data: &[u8]) -> Vec<u8> {
    let size = u32::try_from(data.len()).unwrap().to_le_bytes();
    let header = [
        STORED,
        &size,
        &size,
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
    [&[length, checksum], &header[..], data].concat()
}

fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0, |crc, byte| {
        (0..u8::BITS).fold(crc ^ u16::from(*byte), |crc, _| {
            (crc >> 1) ^ if crc & 1 == 1 { POLYNOMIAL } else { 0 }
        })
    })
}
