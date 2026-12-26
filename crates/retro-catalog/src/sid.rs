// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What the files themselves tell.

pub const FORMAT: &str = "SID";
const EXTENSION: &str = ".sid";

const MAGIC: [&[u8]; 2] = [b"PSID", b"RSID"];
const DATA_OFFSET: usize = 0x06;
const LOAD_ADDRESS: usize = 0x08;
/// The size of the first version's header; later ones are longer.
const HEADER: usize = 0x76;
const TITLE: usize = 0x16;
const AUTHOR: usize = 0x36;
const RELEASED: usize = 0x56;
/// Of each of these texts, at most.
const TEXT_LENGTH: usize = 32;
/// In place of a name that nobody knows.
const UNKNOWN: &str = "<?>";

/// As much as fits in the memory of a C64, after the longest header and an address.
pub const MAX_SIZE: u64 = 0x7C + 2 + 0x1_0000;

/// What the header says, where it does.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Header {
    pub title: Option<String>,
    pub author: Option<String>,
    /// When, and by whom.
    pub released: Option<String>,
}

impl Header {
    /// That of a `file` that [is one](is_sid).
    pub fn of(file: &[u8]) -> Self {
        let [title, author, released] = [TITLE, AUTHOR, RELEASED].map(|at| text(file, at));
        Self {
            title,
            author,
            released,
        }
    }
}

fn text(file: &[u8], at: usize) -> Option<String> {
    let field = file.get(at..at + TEXT_LENGTH)?;
    let field = field.split(|byte| *byte == 0).next()?;
    let text = decode_latin1(field).trim().to_string();
    (!text.is_empty() && text != UNKNOWN).then_some(text)
}

/// Whether `path` can be that of a tune, and stays below its root on any system. Paths
/// may come from anywhere, so every source has to ask.
pub fn is_path(path: &str) -> bool {
    let is_plain = |part: &str| !matches!(part, "" | "." | "..");
    // Playlists have an address in each line, and Windows takes `\` for a `/`.
    let is_special = |it: char| it.is_control() || it == '\\';
    path.to_ascii_lowercase().ends_with(EXTENSION)
        && path.split('/').all(is_plain)
        && !path.contains(is_special)
}

/// Whether a player could make something of `file`, unlike of one cut short.
pub fn is_sid(file: &[u8]) -> bool {
    let has_magic = MAGIC.iter().any(|magic| file.starts_with(magic));
    let word = |at: usize| Some(u16::from_be_bytes(*file.get(at..)?.first_chunk()?));
    let (Some(data_at), Some(load_at)) = (word(DATA_OFFSET), word(LOAD_ADDRESS)) else {
        return false;
    };
    let data_at = usize::from(data_at);
    // Without an address in the header, one precedes the code.
    let code_at = data_at + if load_at == 0 { size_of::<u16>() } else { 0 };
    has_magic && data_at >= HEADER && code_at < file.len()
}

/// Latin-1 has the first letters of Unicode, in the same places.
pub fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().copied().map(char::from).collect()
}
