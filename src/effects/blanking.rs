#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::RUSTC_WHITESPACE;
use super::module_scan::is_ident_byte;

pub(super) struct Token {
    pub(super) literal: Option<usize>,
    pub(super) end: usize,
}

// Whether a letter opens a literal depends on the token it is in, and the byte
// before it cannot tell: `#r"\"` holds a raw string and `r#r"\""` does not. So
// every reader goes from `end` to `end` and never looks inside a token.
pub(super) fn token_at(bytes: &[u8], from: usize) -> Token {
    let quote = bytes.get(from) == Some(&b'\'');
    let literal = if quote {
        char_literal_end(bytes, from)
    } else {
        literal_end(bytes, from)
    };
    let end = if let Some(end) = literal {
        name_end(bytes, end)
    } else if quote {
        word_end(bytes, from + 1)
    } else if starts_raw_c_string(bytes, from) {
        from + 1
    } else {
        word_end(bytes, from).max(character_end(bytes, from))
    };
    Token { literal, end }
}

fn starts_raw_c_string(bytes: &[u8], from: usize) -> bool {
    bytes.get(from) == Some(&b'c')
        && bytes.get(from + 1) == Some(&b'r')
        && literal_end(bytes, from + 1).is_some()
}

fn word_end(bytes: &[u8], from: usize) -> usize {
    let name = from + 2;
    if bytes.get(from..name).is_some_and(|prefix| prefix == b"r#") {
        let end = name_end(bytes, name);
        if end > name {
            return end;
        }
    }
    name_end(bytes, from)
}

fn name_end(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while bytes.get(at).is_some_and(|byte| {
        is_ident_byte(*byte) || (!byte.is_ascii() && !starts_with_whitespace(bytes, at))
    }) {
        at += 1;
    }
    at
}

fn starts_with_whitespace(bytes: &[u8], from: usize) -> bool {
    let rest = bytes.get(from..).unwrap_or_default();
    RUSTC_WHITESPACE
        .iter()
        .any(|space| rest.starts_with(space.encode_utf8(&mut [0; 4]).as_bytes()))
}

fn character_end(bytes: &[u8], from: usize) -> usize {
    let mut at = from + 1;
    while bytes.get(at).is_some_and(|byte| byte & 0xC0 == 0x80) {
        at += 1;
    }
    at
}

fn char_literal_end(bytes: &[u8], from: usize) -> Option<usize> {
    if bytes.get(from) != Some(&b'\'') {
        return None;
    }
    let mut at = from + 1;
    if bytes.get(at) == Some(&b'\\') {
        at += 2;
        loop {
            match *bytes.get(at)? {
                b'\'' => return Some(at + 1),
                b'\n' => return None,
                b'\\' => at += 2,
                _ => at += 1,
            }
        }
    }
    let width = match *bytes.get(at)? {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return None,
    };
    at += width;
    (bytes.get(at) == Some(&b'\'')).then_some(at + 1)
}

fn literal_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut j = from;
    if bytes.get(j) == Some(&b'b') {
        j += 1;
    }
    let raw = bytes.get(j) == Some(&b'r');
    if raw {
        j += 1;
    }
    let hash_start = j;
    while bytes.get(j) == Some(&b'#') {
        j += 1;
    }
    let hashes = j - hash_start;
    if bytes.get(j) != Some(&b'"') || (!raw && hashes > 0) {
        return None;
    }
    j += 1;
    if raw {
        let close: Vec<u8> = std::iter::once(b'"')
            .chain(std::iter::repeat_n(b'#', hashes))
            .collect();
        while j < bytes.len() && !bytes[j..].starts_with(&close) {
            j += 1;
        }
        return Some((j + close.len()).min(bytes.len()));
    }
    while j < bytes.len() && bytes[j] != b'"' {
        j += if bytes[j] == b'\\' { 2 } else { 1 };
    }
    Some((j + 1).min(bytes.len()))
}

pub(super) fn code_bytes_only(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = vec![b' '; bytes.len()];
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            out[index] = b'\n';
        }
    }
    let keep = |out: &mut Vec<u8>, from: usize, to: usize| {
        out[from..to].copy_from_slice(&bytes[from..to]);
    };

    let mut i = 0;
    let mut code_start = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                keep(&mut out, code_start, i);
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                code_start = i;
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                keep(&mut out, code_start, i);
                let mut depth = 1;
                i += 2;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                code_start = i;
            }
            _ => {
                let token = token_at(bytes, i);
                if let Some(end) = token.literal {
                    keep(&mut out, code_start, i);
                    code_start = end;
                }
                i = token.end;
            }
        }
    }
    keep(&mut out, code_start, bytes.len());
    String::from_utf8_lossy(&out).into_owned()
}
