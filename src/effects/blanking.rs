#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ops::Range;

use super::RUSTC_WHITESPACE;
use super::module_scan::{block_comment_end, is_ident_byte, past_comments_and_whitespace};

// The compiler skips this line before it reads any token, so a quote or a `/*`
// in it opens nothing. With `[` as the next token after `#!` it is an attribute,
// and an attribute is code.
pub(super) fn shebang_line(source: &str) -> Range<usize> {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let start = source.len() - text.len();
    let next = || past_comments_and_whitespace(text, "#!".len(), false);
    if !text.starts_with("#!") || text.as_bytes().get(next()) == Some(&b'[') {
        return start..start;
    }
    start..start + text.find('\n').unwrap_or(text.len())
}

pub(super) fn comment_end(bytes: &[u8], from: usize) -> Option<usize> {
    let rest = bytes.get(from..)?;
    if rest.starts_with(b"//") {
        let length = rest.iter().position(|byte| *byte == b'\n');
        return Some(from + length.unwrap_or(rest.len()));
    }
    rest.starts_with(b"/*")
        .then(|| block_comment_end(bytes, from))
}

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
    while raw && bytes.get(j) == Some(&b'#') {
        j += 1;
    }
    let hashes = j - hash_start;
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    j += 1;
    if raw {
        let close: Vec<u8> = std::iter::once(b'"')
            .chain(std::iter::repeat_n(b'#', hashes))
            .collect();
        let mut runs = bytes.get(j..)?.windows(close.len());
        let length = runs.position(|run| run == close);
        return Some(length.map_or(bytes.len(), |length| j + length + close.len()));
    }
    while let Some(byte) = bytes.get(j).filter(|byte| **byte != b'"') {
        j += if *byte == b'\\' { 2 } else { 1 };
    }
    Some((j + 1).min(bytes.len()))
}

pub(super) fn code_bytes_only(source: &str) -> String {
    let bytes = source.as_bytes();
    let part = |range: Range<usize>| bytes.get(range).unwrap_or_default().iter();
    let blank = |byte: &u8| if *byte == b'\n' { b'\n' } else { b' ' };
    let shebang = shebang_line(source);
    let mut at = shebang.end;
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    out.extend(part(0..shebang.start));
    out.extend(part(shebang).map(blank));
    while at < bytes.len() {
        let (code_start, end) = if let Some(end) = comment_end(bytes, at) {
            (end, end)
        } else {
            let token = token_at(bytes, at);
            (token.literal.unwrap_or(at), token.end)
        };
        out.extend(part(at..code_start).map(blank));
        out.extend(part(code_start..end));
        at = end;
    }
    String::from_utf8_lossy(&out).into_owned()
}
