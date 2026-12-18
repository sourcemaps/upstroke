#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::blank_comments_and_strings;
use super::module_scan::{
    attribute_open, is_ident_byte, matching, past_comments_and_whitespace, past_whitespace,
};

pub const GOVERNED_LINTS: &[&str] = &[
    "disallowed_methods",
    "disallowed_types",
    "disallowed_macros",
    "style",
    "all",
    "warnings",
];

pub const USED_GOVERNED_LINTS: &[&str] = &[
    "clippy::disallowed_methods",
    "clippy::disallowed_types",
    "clippy::disallowed_macros",
];

#[must_use]
pub fn normalize_lint(entry: &str) -> Option<&'static str> {
    let segments: Vec<&str> = entry
        .split("::")
        .map(|segment| {
            let segment = segment.trim();
            segment.strip_prefix("r#").unwrap_or(segment)
        })
        .collect();
    let named = match segments.as_slice() {
        ["clippy", name] => RENAMED_TO_A_GOVERNED_LINT
            .iter()
            .find(|(old, _)| old == name)
            .map_or(*name, |(_, new)| *new),
        [name] if PREFIXLESS_GROUP_ALIASES.contains(name) => {
            name.strip_prefix("clippy_").unwrap_or(*name)
        }
        [.., name] => *name,
        [] => return None,
    };
    GOVERNED_LINTS
        .iter()
        .copied()
        .find(|governed| *governed == named)
}

pub(super) const PREFIXLESS_GROUP_ALIASES: [&str; 2] = ["clippy_all", "clippy_style"];

pub(super) const RENAMED_TO_A_GOVERNED_LINT: [(&str, &str); 2] = [
    ("disallowed_method", "disallowed_methods"),
    ("disallowed_type", "disallowed_types"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GovernedAllow {
    pub line: usize,
    pub inner: bool,
    pub module_level: bool,
    pub lints: Vec<String>,
    pub written: Vec<String>,
    pub keywords: Vec<&'static str>,
    pub reasoned: bool,
}

#[must_use]
pub fn governed_allows(source: &str) -> Vec<GovernedAllow> {
    let blanked = blank_comments_and_strings(source);
    let bytes = blanked.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let Some((inner, open)) = attribute_open(source, bytes, i) else {
            i += 1;
            continue;
        };
        let Some(close) = matching(bytes, open, b'[', b']') else {
            i += 1;
            continue;
        };
        let within = bytes.get(..close).unwrap_or_default();
        let mut lints = Vec::new();
        let mut written = Vec::new();
        let mut keywords: Vec<&'static str> = Vec::new();
        let mut reasoned = false;
        for keyword in ["allow", "expect"] {
            let attribute = blanked.get(open + 1..close).unwrap_or_default();
            for (at, _) in attribute.match_indices(keyword) {
                let start = open + 1 + at;
                let is_word_start = start
                    .checked_sub(1)
                    .and_then(|before| bytes.get(before))
                    .is_none_or(|byte| !is_ident_byte(*byte));
                let paren = past_comments_and_whitespace(source, start + keyword.len(), false);
                if !is_word_start || within.get(paren) != Some(&b'(') {
                    continue;
                }
                let Some(end) = matching(within, paren, b'(', b')') else {
                    continue;
                };
                let before = lints.len();
                for entry in blanked.get(paren + 1..end).unwrap_or_default().split(',') {
                    let entry = entry.trim();
                    if entry.is_empty() {
                        continue;
                    }
                    if entry.starts_with("reason") {
                        reasoned = true;
                        continue;
                    }
                    written.push(entry.split_ascii_whitespace().collect());
                    if let Some(name) = normalize_lint(entry) {
                        lints.push(name.to_owned());
                    }
                }
                if lints.len() > before && !keywords.contains(&keyword) {
                    keywords.push(keyword);
                }
            }
        }
        if !lints.is_empty() {
            found.push(GovernedAllow {
                line: blanked
                    .get(..i)
                    .map_or(0, |before| before.matches('\n').count())
                    + 1,
                inner,
                module_level: is_module_level(source, bytes, i, close, inner),
                lints,
                written,
                keywords,
                reasoned,
            });
        }
        i = close + 1;
    }
    found
}

fn is_module_level(source: &str, bytes: &[u8], hash: usize, close: usize, inner: bool) -> bool {
    let attribute_end = |at: usize| {
        attribute_open(source, bytes, at).and_then(|(_, open)| matching(bytes, open, b'[', b']'))
    };
    if inner {
        let mut at = past_whitespace(bytes, 0);
        while at < hash {
            let Some(end) = attribute_end(at) else {
                return false;
            };
            at = past_whitespace(bytes, end + 1);
        }
        return at == hash;
    }
    let mut at = past_whitespace(bytes, close + 1);
    while let Some(end) = attribute_end(at) {
        at = past_whitespace(bytes, end + 1);
    }
    if word_at(bytes, at, b"pub") {
        at = past_whitespace(bytes, at + b"pub".len());
        if bytes.get(at) == Some(&b'(') {
            let Some(end) = matching(bytes, at, b'(', b')') else {
                return false;
            };
            at = past_whitespace(bytes, end + 1);
        }
    }
    word_at(bytes, at, b"mod")
}

fn word_at(bytes: &[u8], at: usize, word: &[u8]) -> bool {
    bytes.get(at..).is_some_and(|rest| rest.starts_with(word))
        && !bytes
            .get(at + word.len())
            .is_some_and(|byte| is_ident_byte(*byte))
}
