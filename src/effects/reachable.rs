#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};

use super::is_rustc_whitespace;
use super::module_scan::{is_ident_byte, matching};
use super::production::{is_identifier_byte, production_code};

#[must_use]
pub fn externally_reachable_fns(source: &str) -> Vec<String> {
    let region = production_code(source);
    let bytes = region.as_bytes();
    let mut names = BTreeSet::new();
    let mut trait_impl_spans = Vec::new();
    let mut public_trait_spans = Vec::new();

    for (start, after) in keyword_sites(&region, "trait") {
        if !declares_visibility(region.get(..start).unwrap_or_default()) {
            continue;
        }
        let Some(brace) = find_header_brace(&region, after) else {
            continue;
        };
        if let Some(end) = matching(bytes, brace, b'{', b'}') {
            public_trait_spans.push((brace, end));
        }
    }

    for (_, after) in keyword_sites(&region, "impl") {
        let Some(brace) = find_header_brace(&region, after) else {
            continue;
        };
        let header = region.get(after..brace).unwrap_or_default();
        if keyword_sites(header, "for").next().is_none() {
            continue;
        }
        if let Some(end) = matching(bytes, brace, b'{', b'}') {
            trait_impl_spans.push((brace, end));
        }
    }

    for (index, name) in declared_fns(&region) {
        let visible = declares_visibility(region.get(..index).unwrap_or_default());
        let in_trait_impl = trait_impl_spans
            .iter()
            .any(|(open, close)| index > *open && index < *close);
        let is_default_body = public_trait_spans
            .iter()
            .any(|(open, close)| index > *open && index < *close)
            && find_header_brace(&region, index).is_some();
        if visible || in_trait_impl || is_default_body {
            names.insert(name.to_owned());
        }
    }
    names.into_iter().collect()
}

#[must_use]
pub fn reachable_fn_multiplicity(source: &str) -> BTreeMap<String, usize> {
    let region = production_code(source);
    let reachable: BTreeSet<String> = externally_reachable_fns(source).into_iter().collect();
    let mut bearers = BTreeMap::new();
    for (_, name) in declared_fns(&region) {
        if reachable.contains(name) {
            *bearers.entry(name.to_owned()).or_insert(0) += 1;
        }
    }
    bearers
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnerHeader {
    Module(String),
    Trait(String),
    TraitImpl(String),
    InherentImpl,
    Unread,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerScope {
    pub opened_at: usize,
    pub header: OwnerHeader,
}

#[must_use]
pub fn reachable_fn_owners(source: &str) -> BTreeMap<String, Vec<Vec<OwnerScope>>> {
    let region = production_code(source);
    let reachable: BTreeSet<String> = externally_reachable_fns(source).into_iter().collect();
    let mut bearers = declared_fns(&region).into_iter().peekable();
    let mut open: Vec<(u8, OwnerScope)> = Vec::new();
    let mut header_from = 0;
    let mut owners: BTreeMap<String, Vec<Vec<OwnerScope>>> = BTreeMap::new();
    for (at, byte) in region.bytes().enumerate() {
        while let Some((_, name)) = bearers.next_if(|(index, _)| *index <= at) {
            if reachable.contains(name) {
                owners
                    .entry(name.to_owned())
                    .or_default()
                    .push(open.iter().map(|(_, scope)| scope.clone()).collect());
            }
        }
        let in_braces = open.last().is_none_or(|(opener, _)| *opener == b'{');
        match byte {
            b'{' => {
                let header = owner_header(region.get(header_from..at).unwrap_or_default());
                open.push((
                    byte,
                    OwnerScope {
                        opened_at: at,
                        header,
                    },
                ));
                header_from = at + 1;
            }
            b'(' | b'[' => open.push((
                byte,
                OwnerScope {
                    opened_at: at,
                    header: OwnerHeader::Unread,
                },
            )),
            b'}' | b')' | b']' => {
                let opener = match byte {
                    b'}' => b'{',
                    b')' => b'(',
                    _ => b'[',
                };
                if open.last().is_some_and(|(opened, _)| *opened == opener) {
                    open.pop();
                }
                if byte == b'}' {
                    header_from = at + 1;
                }
            }
            b';' if in_braces => header_from = at + 1,
            _ => {}
        }
    }
    owners
}

fn owner_header(header: &str) -> OwnerHeader {
    let mut item = header.trim_start();
    while let Some(attribute) = item.strip_prefix('#') {
        let attribute = attribute.strip_prefix('!').unwrap_or(attribute);
        let close = attribute
            .starts_with('[')
            .then(|| matching(attribute.as_bytes(), 0, b'[', b']'))
            .flatten();
        let Some(close) = close else {
            return OwnerHeader::Unread;
        };
        item = attribute.get(close + 1..).unwrap_or_default().trim_start();
    }

    let mut depth = 0usize;
    let mut plain = String::with_capacity(item.len());
    let mut previous = ' ';
    for character in without_visibility(item).chars() {
        match character {
            '<' => {
                if depth == 0 {
                    plain.push(' ');
                }
                depth += 1;
            }
            '>' if depth > 0 && previous != '-' => depth -= 1,
            _ if depth == 0 => plain.push(character),
            _ => {}
        }
        previous = character;
    }

    let mut words = plain.split_whitespace().peekable();
    words.next_if_eq(&"unsafe");
    match words.next() {
        Some("mod") => match words.next() {
            Some(name) if is_identifier(name) => OwnerHeader::Module(name.to_owned()),
            _ => OwnerHeader::Unread,
        },
        Some("trait") => match words.next().map(|name| name.trim_end_matches(':')) {
            Some(name) if is_identifier(name) => OwnerHeader::Trait(name.to_owned()),
            _ => OwnerHeader::Unread,
        },
        Some("impl") => {
            let written: Vec<&str> = words.take_while(|word| *word != "where").collect();
            match written.iter().position(|word| *word == "for") {
                None => OwnerHeader::InherentImpl,
                Some(1) => written
                    .first()
                    .filter(|name| is_identifier(name))
                    .map_or(OwnerHeader::Unread, |name| {
                        OwnerHeader::TraitImpl((*name).to_owned())
                    }),
                _ => OwnerHeader::Unread,
            }
        }
        _ => OwnerHeader::Unread,
    }
}

fn without_visibility(item: &str) -> &str {
    let Some(after) = item.strip_prefix("pub") else {
        return item;
    };
    if let Some(restriction) = after.trim_start().strip_prefix('(') {
        return restriction.split_once(')').map_or(item, |(_, rest)| rest);
    }
    if after.starts_with(char::is_whitespace) {
        after
    } else {
        item
    }
}

fn is_identifier(word: &str) -> bool {
    word.bytes().all(is_ident_byte)
        && word
            .bytes()
            .next()
            .is_some_and(|first| !first.is_ascii_digit())
}

fn keyword_sites<'a>(text: &'a str, keyword: &'a str) -> impl Iterator<Item = (usize, usize)> + 'a {
    let bytes = text.as_bytes();
    text.match_indices(keyword)
        .map(|(start, word)| (start, start + word.len()))
        .filter(move |(start, end)| {
            let glued_before = start
                .checked_sub(1)
                .and_then(|before| bytes.get(before))
                .is_some_and(|byte| is_identifier_byte(*byte));
            let glued_after = text.get(*end..).is_some_and(|rest| {
                rest.starts_with(|next: char| next.is_alphanumeric() || next == '_')
            });
            !glued_before && !glued_after
        })
}

pub(super) fn declared_fns(region: &str) -> Vec<(usize, &str)> {
    keyword_sites(region, "fn")
        .filter_map(|(index, after)| {
            let written = region
                .get(after..)?
                .strip_prefix(is_rustc_whitespace)?
                .trim_start_matches(is_rustc_whitespace)
                .split(|c: char| is_rustc_whitespace(c) || matches!(c, '(' | '<'))
                .next()?;
            let name = written.strip_prefix("r#").unwrap_or(written);
            (!name.is_empty() && !name.starts_with('$')).then_some((index, name))
        })
        .collect()
}

fn declares_visibility(prefix: &str) -> bool {
    let mut rest = prefix.trim_end();
    for modifier in ["extern", "unsafe", "const", "async"] {
        for _ in 0..3 {
            rest = rest.strip_suffix(modifier).unwrap_or(rest).trim_end();
        }
    }
    if rest.ends_with("pub") {
        return true;
    }
    rest.strip_suffix(')')
        .and_then(|restriction| restriction.rsplit_once('('))
        .is_some_and(|(before, _)| before.trim_end().ends_with("pub"))
}

fn find_header_brace(region: &str, from: usize) -> Option<usize> {
    let bytes = region.as_bytes();
    let mut angle = 0i32;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    for (index, byte) in bytes.iter().enumerate().skip(from) {
        match byte {
            b'<' => angle += 1,
            b'>' => angle -= 1,
            b'(' => paren += 1,
            b')' => paren -= 1,
            b'[' => bracket += 1,
            b']' => bracket -= 1,
            b';' if angle <= 0 && paren <= 0 && bracket <= 0 => return None,
            b'{' if angle <= 0 && paren <= 0 && bracket <= 0 => return Some(index),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
pub(super) mod domain {
    use super::super::module_scan::domain::{is_keyword, whitespace};
    use super::is_identifier_byte;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct OutsideInvocation {
        pub(crate) line: usize,
        pub(crate) name: String,
    }

    #[must_use]
    pub(crate) fn macro_invocations_outside_function_bodies(
        source: &str,
    ) -> Vec<OutsideInvocation> {
        let code = super::production_code(source);
        let bytes = code.as_bytes();
        let bodies = function_bodies(bytes);
        macro_bangs(bytes)
            .into_iter()
            .filter(|(bang, _)| {
                !bodies
                    .iter()
                    .any(|(open, close)| open < bang && bang < close)
            })
            .map(|(bang, name)| OutsideInvocation {
                line: code
                    .get(..bang)
                    .map_or(0, |before| before.matches('\n').count())
                    + 1,
                name,
            })
            .collect()
    }

    fn identifier_end(bytes: &[u8], from: usize) -> usize {
        let mut end = from;
        while bytes.get(end).is_some_and(|byte| is_identifier_byte(*byte)) {
            end += 1;
        }
        end
    }

    fn raw_prefix_before(bytes: &[u8], start: usize) -> bool {
        start >= 2 && bytes.get(start - 2..start) == Some(b"r#".as_slice())
    }

    fn token_end(bytes: &[u8], from: usize) -> usize {
        if bytes.get(from..from + 2) == Some(b"r#".as_slice())
            && bytes
                .get(from + 2)
                .is_some_and(|byte| is_identifier_byte(*byte))
        {
            return identifier_end(bytes, from + 2);
        }
        identifier_end(bytes, from)
    }

    fn function_bodies(bytes: &[u8]) -> Vec<(usize, usize)> {
        let mut bodies = Vec::new();
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            if !is_identifier_byte(byte) {
                at += 1;
                continue;
            }
            let end = identifier_end(bytes, at);
            if bytes.get(at..end) == Some(b"fn".as_slice()) && !raw_prefix_before(bytes, at) {
                let name = whitespace(bytes, end);
                if bytes
                    .get(name)
                    .is_some_and(|byte| is_identifier_byte(*byte))
                {
                    if let Some(open) = body_brace(bytes, token_end(bytes, name)) {
                        if let Some(close) = super::matching(bytes, open, b'{', b'}') {
                            bodies.push((open, close));
                        }
                    }
                }
            }
            at = end;
        }
        bodies
    }

    fn body_brace(bytes: &[u8], from: usize) -> Option<usize> {
        let mut angle = 0_usize;
        let mut at = from;
        while let Some(&byte) = bytes.get(at) {
            match byte {
                b'(' => at = super::matching(bytes, at, b'(', b')')?,
                b'[' => at = super::matching(bytes, at, b'[', b']')?,
                b'{' if angle == 0 => return Some(at),
                b'{' => at = super::matching(bytes, at, b'{', b'}')?,
                b'<' => angle += 1,
                b'>' if at.checked_sub(1).and_then(|before| bytes.get(before)) == Some(&b'-') => {}
                b'>' => angle = angle.checked_sub(1)?,
                b';' | b')' | b']' | b'}' => return None,
                _ => {}
            }
            at += 1;
        }
        None
    }

    fn macro_bangs(bytes: &[u8]) -> Vec<(usize, String)> {
        let mut found = Vec::new();
        for (bang, byte) in bytes.iter().enumerate() {
            if *byte != b'!' {
                continue;
            }
            let mut name_end = bang;
            while name_end > 0 && bytes.get(name_end - 1).is_some_and(u8::is_ascii_whitespace) {
                name_end -= 1;
            }
            let mut name_start = name_end;
            while name_start > 0
                && bytes
                    .get(name_start - 1)
                    .is_some_and(|before| is_identifier_byte(*before))
            {
                name_start -= 1;
            }
            let Some(name) = bytes.get(name_start..name_end) else {
                continue;
            };
            if name.is_empty() || (is_keyword(name) && !raw_prefix_before(bytes, name_start)) {
                continue;
            }
            let after = whitespace(bytes, bang + 1);
            let opens = |at: usize| matches!(bytes.get(at), Some(b'(' | b'[' | b'{'));
            let invoked = opens(after)
                || (bytes
                    .get(after)
                    .is_some_and(|next| is_identifier_byte(*next))
                    && opens(whitespace(bytes, token_end(bytes, after))));
            if invoked {
                found.push((bang, String::from_utf8_lossy(name).into_owned()));
            }
        }
        found
    }
}
