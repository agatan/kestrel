//! Port of core/metadata.jvm/src/org/jetbrains/kotlin/metadata/jvm/deserialization/BitEncoding.java
//! and utfEncoding.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! `@Metadata.d1` stores protobuf bytes as Java strings. Strings are processed as UTF-16 code
//! units, exactly like the Java implementation (`(byte) s.charAt(i)`).

use crate::error::{Error, Result};

const UTF8_MODE_MARKER: u16 = 0;
const _8TO7_MODE_MARKER: u16 = 0xFFFF;

/// Converts `d1` strings back to bytes (`BitEncoding.decodeBytes`).
pub fn decode_bytes<S: AsRef<str>>(data: &[S]) -> Result<Vec<u8>> {
    let mut units: Vec<Vec<u16>> = data
        .iter()
        .map(|s| s.as_ref().encode_utf16().collect())
        .collect();
    if let Some(first) = units.first_mut() {
        if let Some(&marker) = first.first() {
            if marker == UTF8_MODE_MARKER {
                first.remove(0);
                return Ok(strings_to_bytes(&units));
            }
            if marker == _8TO7_MODE_MARKER {
                first.remove(0);
            }
        }
    }
    let mut bytes = strings_to_bytes(&units);
    // Adding 0x7f modulo max byte value is equivalent to subtracting 1 the same modulo, which is
    // inverse to what happens in encodeBytes.
    add_modulo_byte(&mut bytes, 0x7f);
    decode_7to8(&bytes)
}

/// `stringsToBytes` / `combineStringArrayIntoBytes`: each UTF-16 unit truncated to a byte.
fn strings_to_bytes(strings: &[Vec<u16>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(strings.iter().map(Vec::len).sum());
    for s in strings {
        out.extend(s.iter().map(|&c| c as u8));
    }
    out
}

fn add_modulo_byte(data: &mut [u8], increment: u8) {
    for b in data {
        *b = b.wrapping_add(increment) & 0x7f;
    }
}

/// Decodes the result of `encode8to7`: least significant 7 bits of all input bytes form one bit
/// string, which is split into bytes; leftover padding bits are dropped.
fn decode_7to8(data: &[u8]) -> Result<Vec<u8>> {
    let result_length = 7 * data.len() / 8;
    let mut result = Vec::with_capacity(result_length);
    let mut byte_index = 0usize;
    let mut bit = 0u32;
    let at = |i: usize| -> Result<u32> {
        data.get(i)
            .map(|&b| b as u32)
            .ok_or_else(|| Error::MalformedMetadata("8-to-7 encoded data truncated".into()))
    };
    for _ in 0..result_length {
        let first_part = at(byte_index)? >> bit;
        byte_index += 1;
        let second_part = (at(byte_index)? & ((1 << (bit + 1)) - 1)) << (7 - bit);
        result.push((first_part + second_part) as u8);
        if bit == 6 {
            byte_index += 1;
            bit = 0;
        } else {
            bit += 1;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test-only port of `encode8to7` + `addModuloByte(1)` + marker, to round-trip legacy data.
    fn encode_8to7(data: &[u8]) -> String {
        let result_length = (data.len() * 8).div_ceil(7);
        let mut result = vec![0u8; result_length];
        let (mut byte_index, mut bit) = (0usize, 0u32);
        for slot in result.iter_mut().take(result_length.saturating_sub(1)) {
            if bit == 0 {
                *slot = data[byte_index] & 0x7f;
                bit = 7;
                continue;
            }
            let first = (data[byte_index] as u32) >> bit;
            let new_bit = (bit + 7) & 7;
            byte_index += 1;
            let second = ((data[byte_index] as u32) & ((1 << new_bit) - 1)) << (8 - bit);
            *slot = (first + second) as u8;
            bit = new_bit;
        }
        if result_length > 0 {
            result[result_length - 1] = data[byte_index] >> bit;
        }
        add_modulo_byte(&mut result, 1);
        let mut s = String::from('\u{FFFF}');
        s.extend(result.iter().map(|&b| b as char));
        s
    }

    #[test]
    fn utf8_mode() {
        // Marker \0, then bytes 0x01, 0xC8 (as char U+00C8), 0x00.
        let s = "\u{0}\u{1}\u{C8}\u{0}";
        assert_eq!(decode_bytes(&[s]).unwrap(), [0x01, 0xC8, 0x00]);
        assert_eq!(
            decode_bytes(&[s, "\u{7F}"]).unwrap(),
            [0x01, 0xC8, 0x00, 0x7F]
        );
    }

    #[test]
    fn legacy_8to7_round_trip() {
        for len in 0..40usize {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let encoded = encode_8to7(&data);
            assert_eq!(
                decode_bytes(&[encoded.as_str()]).unwrap(),
                data,
                "len {len}"
            );
        }
    }

    #[test]
    fn empty() {
        assert!(decode_bytes::<&str>(&[]).unwrap().is_empty());
        assert!(decode_bytes(&[""]).unwrap().is_empty());
    }
}

/// Encodes protobuf bytes using Kotlin's current UTF-8 mode (`BitEncoding.encodeBytes`).
/// Each byte becomes a character in U+0000..U+00FF; chunks fit a JVM modified-UTF8 constant.
pub fn encode_bytes(data: &[u8]) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::from("\0");
    let mut length = 2usize; // Modified UTF-8 encodes the marker as C0 80.
    for &byte in data {
        let width = if byte == 0 || byte >= 128 { 2 } else { 1 };
        current.push(char::from(byte));
        length += width;
        if length >= 65534 {
            result.push(current);
            current = String::new();
            length = 0;
        }
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}
