#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::blank_comments_and_strings;
use super::module_scan::{attribute_open, matching, past_whitespace};
use super::predicate::{Predicate, entails_test, parse_predicate, with_literal_identity};

#[must_use]
pub fn production_region(source: &str) -> String {
    let blanked = blank_comments_and_strings(source);
    match blanked.find("#[cfg(test)]") {
        Some(cut) => source[..cut].to_owned(),
        None => source.to_owned(),
    }
}

#[must_use]
pub fn production_code(source: &str) -> String {
    let blanked = blank_comments_and_strings(source);
    let bytes = blanked.as_bytes();
    let mut out = bytes.to_vec();
    let mut from = 0;
    while let Some((hash, close)) = next_test_only_attribute(source, &blanked, from) {
        let end = configured_item_end(bytes, past_outer_attributes(source, bytes, close + 1));
        for byte in out
            .get_mut(first_of_the_stack(bytes, hash)..end)
            .unwrap_or_default()
        {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        from = end;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn next_test_only_attribute(
    source: &str,
    blanked: &str,
    from: usize,
) -> Option<(usize, usize)> {
    let bytes = blanked.as_bytes();
    let mut at = from;
    loop {
        let hash = at + bytes.get(at..)?.iter().position(|byte| *byte == b'#')?;
        at = hash + 1;
        let Some((false, open)) = attribute_open(source, bytes, hash) else {
            continue;
        };
        let Some(close) = matching(bytes, open, b'[', b']') else {
            continue;
        };
        if configures_test_only(source, blanked, open) {
            return Some((hash, close));
        }
    }
}

fn configures_test_only(source: &str, blanked: &str, open: usize) -> bool {
    gate_predicate(source, blanked, open).is_some_and(|predicate| entails_test(&predicate))
}

pub(super) fn gate_predicate(source: &str, blanked: &str, open: usize) -> Option<Predicate> {
    let bytes = blanked.as_bytes();
    let name = past_whitespace(bytes, open + 1);
    let name_end = identifier_from(bytes, name).end;
    let paren = past_whitespace(bytes, name_end);
    if bytes.get(name..name_end) != Some(b"cfg".as_slice()) || bytes.get(paren) != Some(&b'(') {
        return None;
    }
    let paren_close = matching(bytes, paren, b'(', b')')?;
    source
        .get(paren + 1..paren_close)
        .zip(blanked.get(paren + 1..paren_close))
        .and_then(|(raw, shape)| with_literal_identity(raw, shape))
        .and_then(|written| parse_predicate(&written).ok())
}

pub(super) fn past_outer_attributes(source: &str, bytes: &[u8], from: usize) -> usize {
    let mut at = past_whitespace(bytes, from);
    while let Some((false, open)) = attribute_open(source, bytes, at) {
        let Some(close) = matching(bytes, open, b'[', b']') else {
            break;
        };
        at = past_whitespace(bytes, close + 1);
    }
    at
}

fn first_of_the_stack(bytes: &[u8], at: usize) -> usize {
    let mut first = at;
    while let Some(earlier) = outer_attribute_before(bytes, first) {
        first = earlier;
    }
    first
}

fn outer_attribute_before(bytes: &[u8], at: usize) -> Option<usize> {
    let close = last_significant_before(bytes, at)?;
    if bytes.get(close) != Some(&b']') {
        return None;
    }
    let hash = last_significant_before(bytes, opening(bytes, close, b'[', b']')?)?;
    (bytes.get(hash) == Some(&b'#')).then_some(hash)
}

fn last_significant_before(bytes: &[u8], at: usize) -> Option<usize> {
    bytes
        .get(..at)?
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
}

fn opening(bytes: &[u8], close: usize, opener: u8, closer: u8) -> Option<usize> {
    let mut depth = 0_usize;
    for at in (0..=close).rev() {
        let byte = *bytes.get(at)?;
        if byte == closer {
            depth += 1;
        } else if byte == opener {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

fn closing(bytes: &[u8], open: usize) -> Option<usize> {
    let opener = *bytes.get(open)?;
    let closer = match opener {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        _ => return None,
    };
    matching(bytes, open, opener, closer)
}

pub(super) fn configured_item_end(bytes: &[u8], start: usize) -> usize {
    match configured_position(bytes, start) {
        Position::GenericParameter => generic_parameter_end(bytes, start),
        Position::ClosureParameter => element_end(bytes, start, true),
        Position::Other => item_end(bytes, start)
            .or_else(|| statement_end(bytes, start))
            .unwrap_or_else(|| element_end(bytes, start, false)),
    }
}

enum Position {
    GenericParameter,
    ClosureParameter,
    Other,
}

fn configured_position(bytes: &[u8], start: usize) -> Position {
    let Some(before) = last_significant_before(bytes, first_of_the_stack(bytes, start)) else {
        return Position::Other;
    };
    match bytes.get(before) {
        Some(b'<') => Position::GenericParameter,
        Some(b'|') => Position::ClosureParameter,
        Some(b',') => enclosing_list(bytes, before),
        _ => Position::Other,
    }
}

fn enclosing_list(bytes: &[u8], comma: usize) -> Position {
    let mut angles = 0_usize;
    let mut at = comma;
    while let Some(before) = at.checked_sub(1) {
        at = before;
        let Some(&byte) = bytes.get(at) else {
            break;
        };
        match byte {
            b')' | b']' | b'}' => {
                let opener = match byte {
                    b')' => b'(',
                    b']' => b'[',
                    _ => b'{',
                };
                let Some(open) = opening(bytes, at, opener, byte) else {
                    break;
                };
                at = open;
            }
            b'(' | b'[' | b'{' => break,
            b'>' if follows_a_hyphen(bytes, at) => {}
            b'>' if follows(bytes, at, b'=') => break,
            b'>' => angles += 1,
            b'<' if angles > 0 => angles -= 1,
            b'<' if opens_generic_parameters(bytes, at) => return Position::GenericParameter,
            b'|' if angles == 0 => return Position::ClosureParameter,
            _ => {}
        }
    }
    Position::Other
}

fn follows(bytes: &[u8], at: usize, byte: u8) -> bool {
    at.checked_sub(1).and_then(|before| bytes.get(before)) == Some(&byte)
}

fn follows_a_hyphen(bytes: &[u8], at: usize) -> bool {
    follows(bytes, at, b'-')
}

fn opens_generic_parameters(bytes: &[u8], less_than: usize) -> bool {
    let Some(name) = identifier_before(bytes, less_than) else {
        return false;
    };
    if name.is(b"impl") || name.is(b"for") {
        return true;
    }
    identifier_before(bytes, name.start).is_some_and(|keyword| {
        [
            b"fn".as_slice(),
            b"struct",
            b"enum",
            b"union",
            b"trait",
            b"type",
        ]
        .iter()
        .any(|introducer| keyword.is(introducer))
    })
}

fn generic_parameter_end(bytes: &[u8], start: usize) -> usize {
    let mut angles = 0_usize;
    let mut at = start;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'(' | b'[' | b'{' => match closing(bytes, at) {
                Some(close) => at = close,
                None => return start,
            },
            b'<' => angles += 1,
            b'>' if follows_a_hyphen(bytes, at) => {}
            b'>' => match angles.checked_sub(1) {
                Some(outer) => angles = outer,
                None => return at,
            },
            b',' if angles == 0 => return at + 1,
            b')' | b']' | b'}' | b';' => return start,
            _ => {}
        }
        at += 1;
    }
    start
}

fn item_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start;
    let visibility = identifier_from(bytes, at);
    if visibility.is(b"pub") {
        at = past_whitespace(bytes, visibility.end);
        if bytes.get(at) == Some(&b'(') {
            at = matching(bytes, at, b'(', b')')? + 1;
        }
    }
    loop {
        let word = identifier_from(bytes, past_whitespace(bytes, at));
        let next = past_whitespace(bytes, word.end);
        let then = identifier_from(bytes, next);
        match word.text {
            b"fn" | b"struct" | b"enum" | b"union" | b"trait" => {
                return (!then.text.is_empty()).then(|| header_end(bytes, start, then.end));
            }
            b"impl" => return Some(header_end(bytes, start, word.end)),
            b"static" | b"type" => return Some(semicolon_end(bytes, start, word.end)),
            b"const" if bytes.get(next) == Some(&b'{') => return None,
            b"const"
                if ![b"fn".as_slice(), b"unsafe", b"extern"]
                    .iter()
                    .any(|qualifier| then.is(qualifier)) =>
            {
                return Some(semicolon_end(bytes, start, word.end));
            }
            b"const" | b"unsafe" | b"async" | b"extern" => at = word.end,
            _ => return None,
        }
    }
}

fn header_end(bytes: &[u8], start: usize, from: usize) -> usize {
    let mut angles = 0_usize;
    let mut at = from;
    while let Some(&byte) = bytes.get(at) {
        if angles == 0 && starts_named_function_item(bytes, at) {
            return start;
        }
        match byte {
            b'{' if angles == 0 => return closing(bytes, at).map_or(start, |close| close + 1),
            b'(' | b'[' | b'{' => match closing(bytes, at) {
                Some(close) => at = close,
                None => return start,
            },
            b'<' => angles += 1,
            b'>' if follows_a_hyphen(bytes, at) => {}
            b'>' => match angles.checked_sub(1) {
                Some(outer) => angles = outer,
                None => return start,
            },
            b';' if angles == 0 => return at + 1,
            b')' | b']' | b'}' | b';' => return start,
            _ => {}
        }
        at += 1;
    }
    start
}

fn semicolon_end(bytes: &[u8], start: usize, from: usize) -> usize {
    let mut at = from;
    while let Some(&byte) = bytes.get(at) {
        if starts_named_function_item(bytes, at) {
            return start;
        }
        match byte {
            b'(' | b'[' | b'{' => match closing(bytes, at) {
                Some(close) => at = close,
                None => return start,
            },
            b')' | b']' | b'}' => return start,
            b';' => return at + 1,
            _ => {}
        }
        at += 1;
    }
    start
}

fn statement_end(bytes: &[u8], start: usize) -> Option<usize> {
    let word = identifier_from(bytes, start);
    if word.is(b"let") {
        Some(semicolon_end(bytes, start, word.end))
    } else if word.is(b"if") {
        if_end(bytes, word.end)
    } else {
        None
    }
}

fn if_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut at = from;
    loop {
        let close = closing(bytes, first_block_brace(bytes, at)?)?;
        let otherwise = identifier_from(bytes, past_whitespace(bytes, close + 1));
        if !otherwise.is(b"else") {
            return Some(close + 1);
        }
        let next = past_whitespace(bytes, otherwise.end);
        let chained = identifier_from(bytes, next);
        if chained.is(b"if") {
            at = chained.end;
            continue;
        }
        return Some(closing(bytes, next)? + 1);
    }
}

fn first_block_brace(bytes: &[u8], from: usize) -> Option<usize> {
    let mut at = from;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'{' => return Some(at),
            b'(' | b'[' => at = closing(bytes, at)?,
            b';' | b')' | b']' | b'}' => return None,
            _ => {}
        }
        at += 1;
    }
    None
}

fn element_end(bytes: &[u8], start: usize, closure_parameter: bool) -> usize {
    let mut at = start;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'{' => {
                return matching(bytes, at, b'{', b'}')
                    .map_or(start, |close| past_a_semicolon(bytes, close + 1));
            }
            b'(' | b'[' => match closing(bytes, at) {
                Some(close) => at = close,
                None => return start,
            },
            b')' | b']' | b'}' => return at,
            b',' | b';' => return at + 1,
            b'|' if closure_parameter => return at,
            _ => {}
        }
        at += 1;
    }
    start
}

fn past_a_semicolon(bytes: &[u8], from: usize) -> usize {
    let after = past_whitespace(bytes, from);
    if bytes.get(after) == Some(&b';') {
        after + 1
    } else {
        from
    }
}

fn starts_named_function_item(bytes: &[u8], at: usize) -> bool {
    if at
        .checked_sub(1)
        .and_then(|before| bytes.get(before))
        .is_some_and(|byte| is_identifier_byte(*byte) || *byte == b'#')
    {
        return false;
    }
    let Some(rest) = bytes.get(at..).and_then(|rest| rest.strip_prefix(b"fn")) else {
        return false;
    };
    rest.first().is_some_and(u8::is_ascii_whitespace)
        && rest
            .iter()
            .find(|byte| !byte.is_ascii_whitespace())
            .is_some_and(|byte| is_identifier_byte(*byte))
}

struct Identifier<'a> {
    start: usize,
    end: usize,
    text: &'a [u8],
    raw: bool,
}

impl Identifier<'_> {
    fn is(&self, keyword: &[u8]) -> bool {
        !self.raw && self.text == keyword
    }
}

fn identifier_from(bytes: &[u8], at: usize) -> Identifier<'_> {
    let length = bytes.get(at..).map_or(0, |rest| {
        rest.iter()
            .take_while(|byte| is_identifier_byte(**byte))
            .count()
    });
    Identifier {
        start: at,
        end: at + length,
        text: bytes.get(at..at + length).unwrap_or_default(),
        raw: false,
    }
}

fn identifier_before(bytes: &[u8], at: usize) -> Option<Identifier<'_>> {
    let end = last_significant_before(bytes, at)? + 1;
    let from = bytes
        .get(..end)?
        .iter()
        .rposition(|byte| !is_identifier_byte(*byte))
        .map_or(0, |before| before + 1);
    let text = bytes.get(from..end)?;
    if text.is_empty() {
        return None;
    }
    let raw = from >= 2 && bytes.get(from - 2..from) == Some(b"r#".as_slice());
    Some(Identifier {
        start: if raw { from - 2 } else { from },
        end,
        text,
        raw,
    })
}

pub(super) fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
}
