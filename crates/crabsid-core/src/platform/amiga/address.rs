// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Paths in the addresses of tunes.

/// Escapes only what an address or a line in a playlist cannot hold, as people
/// read them.
pub fn encode(path: &str) -> String {
    let inner = path.trim_end().len();
    let escape = |(at, letter): (usize, char)| {
        let special = matches!(letter, '%' | '?' | '#' | '\\' | '@') || letter.is_control();
        if special || at >= inner {
            let mut bytes = [0; 4];
            let bytes = letter.encode_utf8(&mut bytes).bytes();
            bytes.map(|byte| format!("%{byte:02X}")).collect()
        } else {
            letter.to_string()
        }
    };
    path.char_indices().map(escape).collect()
}

/// Undoes [`encode`] and [`encode_for_request`].
pub fn decode(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (byte, rest) = hex_byte(part)?;
        bytes.push(byte);
        bytes.extend(rest.as_bytes());
    }
    String::from_utf8(bytes).ok()
}

/// The byte that `text` starts with as two digits, and the rest.
fn hex_byte(text: &str) -> Option<(u8, &str)> {
    let (digits, rest) = text.split_at_checked(2)?;
    Some((u8::from_str_radix(digits, 16).ok()?, rest))
}

/// Escapes all that a web server may not take as it is.
pub fn encode_for_request(path: &str) -> String {
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte);
    let escape = |byte| match is_plain(byte) {
        true => char::from(byte).to_string(),
        false => format!("%{byte:02X}"),
    };
    path.bytes().map(escape).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn requests_have_only_plain_letters() {
        let path = "A-b_c.d~1/gr@@ve $ 99% #1?/T\u{e9}+";
        let expected = "A-b_c.d~1/gr%40%40ve%20%24%2099%25%20%231%3F/T%C3%A9%2B";
        assert_eq!(encode_for_request(path), expected);
    }

    proptest! {
        // Invariant: an address leads back to its path, whatever that is.
        #[test]
        fn decoding_undoes_encoding(path: String) {
            prop_assert_eq!(decode(&encode(&path)), Some(path.clone()));
            prop_assert_eq!(decode(&encode_for_request(&path)), Some(path));
        }
    }
}
