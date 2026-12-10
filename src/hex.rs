//! Bytes as hex text and back: sealed text in the data files, and the key,
//! hash and signature of an update.

use std::fmt::Write;

/// Two lowercase digits for each byte.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// The bytes `text` spells; `None` unless it is pairs of hex digits and
/// nothing else. It goes byte by byte, so other text can't make it panic.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| char::from(b).to_digit(16);
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs.iter().map(|&[a, b]| Some((digit(a)? * 16 + digit(b)?) as u8)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_go_there_and_back() {
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(encode(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
        assert_eq!(decode(&encode(&all)), Some(all));
        assert_eq!(decode("A5fF"), Some(vec![0xa5, 0xff]));
        assert_eq!(decode(""), Some(vec![]));
    }

    #[test]
    fn anything_but_pairs_of_hex_digits_is_refused() {
        for bad in ["a", "abc", "zz", "+f", "-1", " a", "0x", "a\u{e9}b", "\u{e9}", "\u{1f600}"] {
            assert_eq!(decode(bad), None, "{bad:?}");
        }
    }
}
