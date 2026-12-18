#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::blanking::{char_literal_end, literal_end};
use super::is_rustc_whitespace;
use super::module_scan::{block_comment_end, is_doc_comment};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Predicate {
    Test,
    Other(String),
    All(Vec<Predicate>),
    Any(Vec<Predicate>),
    Not(Box<Predicate>),
}

pub(crate) fn entails_test(predicate: &Predicate) -> bool {
    matches!(decide_without_test(predicate), Some(false))
}

pub(crate) fn decide_without_test(predicate: &Predicate) -> Option<bool> {
    match predicate {
        Predicate::Test => Some(false),
        Predicate::Other(_) => None,
        Predicate::Not(inner) => decide_without_test(inner).map(|value| !value),
        Predicate::All(parts) => {
            let mut every_part_is_true = true;
            for part in parts {
                match decide_without_test(part) {
                    Some(false) => return Some(false),
                    Some(true) => {}
                    None => every_part_is_true = false,
                }
            }
            every_part_is_true.then_some(true)
        }
        Predicate::Any(parts) => {
            let mut every_part_is_false = true;
            for part in parts {
                match decide_without_test(part) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => every_part_is_false = false,
                }
            }
            every_part_is_false.then_some(false)
        }
    }
}

pub(crate) fn parse_predicate(written: &str) -> Result<Predicate, String> {
    let text = written.trim();
    if text.is_empty() {
        return Err("the predicate is empty".to_owned());
    }
    let name_end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(text.len());
    let (name, rest) = text.split_at_checked(name_end).unwrap_or((text, ""));
    let rest = rest.trim_start();
    if !rest.starts_with('(') {
        if name.is_empty() {
            return Err(format!("`{text}` does not begin with a name"));
        }
        if rest.is_empty() {
            return Ok(if name == "test" {
                Predicate::Test
            } else {
                Predicate::Other(name.to_owned())
            });
        }
        let Some(value) = rest.strip_prefix('=') else {
            return Err(format!("`{text}` is neither an atom nor a combinator"));
        };
        if value.trim().is_empty() {
            return Err(format!("`{name}` is compared with nothing"));
        }
        return Ok(Predicate::Other(text.to_owned()));
    }
    let inner = split_arguments(rest)?;
    let parts = inner
        .into_iter()
        .map(parse_predicate)
        .collect::<Result<Vec<_>, _>>()?;
    match name {
        "all" => Ok(Predicate::All(parts)),
        "any" => Ok(Predicate::Any(parts)),
        "not" => match <[Predicate; 1]>::try_from(parts) {
            Ok([only]) => Ok(Predicate::Not(Box::new(only))),
            Err(parts) => Err(format!("`not` takes one predicate, not {}", parts.len())),
        },
        other => Err(format!("`{other}(…)` is not a predicate combinator")),
    }
}

fn split_arguments(text: &str) -> Result<Vec<&str>, String> {
    let unbalanced = || format!("`{text}` has an unbalanced parenthesis");
    let mut depth = 0_usize;
    let mut close = None;
    let mut quoted = false;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'"' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => {
                depth = depth.checked_sub(1).ok_or_else(unbalanced)?;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close.ok_or_else(unbalanced)?;
    if !text.get(close + 1..).unwrap_or_default().trim().is_empty() {
        return Err(format!("`{text}` has text after its closing parenthesis"));
    }
    let body = text.get(1..close).unwrap_or_default();
    if body.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    let mut quoted = false;
    let mut from = 0;
    for (at, byte) in body.bytes().enumerate() {
        match byte {
            b'"' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => depth = depth.saturating_sub(1),
            b',' if !quoted && depth == 0 => {
                parts.push(body.get(from..at).unwrap_or_default());
                from = at + 1;
            }
            _ => {}
        }
    }
    let last = body.get(from..).unwrap_or_default();
    if !last.trim().is_empty() {
        parts.push(last);
    }
    Ok(parts)
}

#[must_use]
pub(crate) fn with_literal_identity(raw: &str, blanked: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let shape = blanked.as_bytes();
    if bytes.len() != shape.len() {
        return None;
    }
    let erased = |from: usize, to: usize| {
        shape
            .get(from..to)
            .is_some_and(|run| run.iter().all(|byte| matches!(byte, b' ' | b'\n')))
    };
    let mut out = String::with_capacity(raw.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let comment_end = match (byte, bytes.get(at + 1)) {
            (b'/', Some(b'/')) => Some(
                bytes
                    .get(at..)
                    .and_then(|rest| rest.iter().position(|next| *next == b'\n'))
                    .map_or(bytes.len(), |length| at + length),
            ),
            (b'/', Some(b'*')) => Some(block_comment_end(bytes, at)),
            _ => None,
        };
        if let Some(end) = comment_end {
            if !erased(at, end) || is_doc_comment(bytes, at) {
                return None;
            }
            out.push(' ');
            at = end;
            continue;
        }
        let literal_end = match byte {
            b'r' | b'b' | b'"' => literal_end(bytes, at),
            b'\'' => char_literal_end(bytes, at),
            _ => None,
        };
        if let Some(end) = literal_end {
            if !erased(at, end) {
                return None;
            }
            out.push_str(&literal_token(raw.get(at..end)?));
            at = end;
            continue;
        }
        let character = raw.get(at..)?.chars().next()?;
        let width = character.len_utf8();
        let written = shape.get(at..at + width)?;
        if Some(written) == bytes.get(at..at + width) {
            out.push(character);
        } else if is_rustc_whitespace(character) && written.iter().all(|b| *b == b' ') {
            out.push(' ');
        } else {
            return None;
        }
        at += width;
    }
    Some(out)
}

fn literal_token(literal: &str) -> String {
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|byte| format!("{byte:02x}")).collect() };
    match string_literal_value(literal) {
        Some(value) if value.bytes().all(is_kept_value_byte) => format!("\"{value}\""),
        Some(value) => format!("\"%{}\"", hex(value.as_bytes())),
        None => format!("\"?{}\"", hex(literal.as_bytes())),
    }
}

fn is_kept_value_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
}

const MOST_RAW_STRING_HASHES: usize = 255;

fn string_literal_value(literal: &str) -> Option<String> {
    let text = literal.replace("\r\n", "\n");
    if text.contains('\r') {
        return None;
    }
    if let Some(delimited) = text.strip_prefix('r') {
        let content = delimited.trim_start_matches('#');
        let hashes = delimited.len() - content.len();
        let closing = format!("\"{}", "#".repeat(hashes));
        return (hashes <= MOST_RAW_STRING_HASHES)
            .then_some(content)?
            .strip_prefix('"')?
            .strip_suffix(closing.as_str())
            .map(str::to_owned);
    }
    let content = text.strip_prefix('"')?.strip_suffix('"')?;
    let mut value = String::with_capacity(content.len());
    let mut characters = content.chars();
    while let Some(character) = characters.next() {
        match character {
            '"' => return None,
            '\\' => unescape(&mut characters, &mut value)?,
            other => value.push(other),
        }
    }
    Some(value)
}

fn unescape(characters: &mut std::str::Chars<'_>, value: &mut String) -> Option<()> {
    let escaped = match characters.next()? {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        '\\' => '\\',
        '0' => '\0',
        '\'' => '\'',
        '"' => '"',
        'x' => {
            let high = characters.next()?.to_digit(16)?;
            let low = characters.next()?.to_digit(16)?;
            char::from_u32(high * 16 + low).filter(char::is_ascii)?
        }
        'u' => {
            if characters.next()? != '{' {
                return None;
            }
            let mut code = 0_u32;
            let mut digits = 0_usize;
            loop {
                match characters.next()? {
                    '}' if digits > 0 => break,
                    '_' if digits > 0 => {}
                    digit => {
                        code = code * 16 + digit.to_digit(16)?;
                        digits += 1;
                        if digits > 6 {
                            return None;
                        }
                    }
                }
            }
            char::from_u32(code)?
        }
        '\n' => {
            let rest = characters.as_str();
            let skipped = rest.len() - rest.trim_start_matches([' ', '\t', '\n', '\r']).len();
            *characters = rest.get(skipped..)?.chars();
            return Some(());
        }
        _ => return None,
    };
    value.push(escaped);
    Some(())
}

#[cfg(test)]
pub(super) mod domain {
    use super::{Predicate, is_kept_value_byte};

    impl Predicate {
        pub(in crate::effects) fn all(parts: Vec<Predicate>) -> Self {
            if parts.len() == 1 {
                parts.into_iter().next().unwrap_or(Self::All(Vec::new()))
            } else {
                Self::All(parts)
            }
        }

        pub(crate) fn render(&self) -> String {
            fn join(parts: &[Predicate]) -> String {
                parts
                    .iter()
                    .map(Predicate::render)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
            match self {
                Self::Test => "test".to_owned(),
                Self::Other(written) => written.clone(),
                Self::All(parts) if parts.is_empty() => "true".to_owned(),
                Self::All(parts) => format!("all({})", join(parts)),
                Self::Any(parts) => format!("any({})", join(parts)),
                Self::Not(inner) => format!("not({})", inner.render()),
            }
        }
    }

    #[must_use]
    pub(crate) fn literal_token_value(token: &str) -> Option<String> {
        let inner = token.strip_prefix('"')?.strip_suffix('"')?;
        let Some(hex) = inner.strip_prefix('%') else {
            return inner
                .bytes()
                .all(is_kept_value_byte)
                .then(|| inner.to_owned());
        };
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
            .collect::<Option<Vec<u8>>>()?;
        String::from_utf8(bytes).ok()
    }
}
