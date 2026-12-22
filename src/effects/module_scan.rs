#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::is_rustc_whitespace;

pub(super) fn attribute_open(source: &str, blanked: &[u8], hash: usize) -> Option<(bool, usize)> {
    if blanked.get(hash) != Some(&b'#') {
        return None;
    }
    let bytes = source.as_bytes();
    let after_hash = past_comments_and_whitespace(source, hash + 1, false);
    let inner = bytes.get(after_hash) == Some(&b'!');
    let open = if inner {
        past_comments_and_whitespace(source, after_hash + 1, false)
    } else {
        after_hash
    };
    (bytes.get(open) == Some(&b'[')).then_some((inner, open))
}

pub(super) fn past_whitespace(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

pub(super) fn past_comments_and_whitespace(
    source: &str,
    from: usize,
    doc_comments_too: bool,
) -> usize {
    let bytes = source.as_bytes();
    let mut at = from;
    while let Some(rest) = source.get(at..) {
        let skipped = doc_comments_too || !is_doc_comment(bytes, at);
        if let Some(character) = rest
            .chars()
            .next()
            .filter(|character| is_rustc_whitespace(*character))
        {
            at += character.len_utf8();
        } else if rest.starts_with("/*") && skipped {
            at = block_comment_end(bytes, at);
        } else if rest.starts_with("//") && skipped {
            at += rest.find('\n').unwrap_or(rest.len());
        } else {
            break;
        }
    }
    at
}

pub(crate) fn is_doc_comment(bytes: &[u8], at: usize) -> bool {
    if bytes.get(at) != Some(&b'/') {
        return false;
    }
    match (bytes.get(at + 1), bytes.get(at + 2), bytes.get(at + 3)) {
        (Some(b'/' | b'*'), Some(b'!'), _) => true,
        (Some(b'/'), Some(b'/'), next) => next != Some(&b'/'),
        (Some(b'*'), Some(b'*'), next) => !matches!(next, Some(b'*' | b'/')),
        _ => false,
    }
}

pub(crate) fn block_comment_end(bytes: &[u8], from: usize) -> usize {
    let mut depth = 1_usize;
    let mut at = from + 2;
    while depth > 0 {
        match (bytes.get(at), bytes.get(at + 1)) {
            (None, _) => break,
            (Some(b'/'), Some(b'*')) => {
                depth += 1;
                at += 2;
            }
            (Some(b'*'), Some(b'/')) => {
                depth -= 1;
                at += 2;
            }
            _ => at += 1,
        }
    }
    at.min(bytes.len())
}

pub(super) fn matching(bytes: &[u8], open: usize, opener: u8, closer: u8) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in bytes.iter().enumerate().skip(open) {
        if *byte == opener {
            depth += 1;
        } else if *byte == closer {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

pub(super) fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
pub(super) mod domain {
    use super::super::lint_levels::{applied_attributes, attribute_arguments, attribute_name};
    use super::super::predicate::{
        Predicate, entails_test, parse_predicate, with_literal_identity,
    };

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct ScannedDeclaration {
        pub(crate) name: String,
        pub(crate) inline_path: Vec<String>,
        pub(crate) guard: String,
        pub(crate) test_only: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct ScannedInlineModule {
        pub(crate) name: String,
        pub(crate) inline_path: Vec<String>,
        pub(crate) guard: String,
        pub(crate) test_only: bool,
        pub(crate) line: usize,
        pub(crate) outer_attributes: String,
        pub(crate) body: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub(crate) struct ScannedModules {
        pub(crate) declared: Vec<ScannedDeclaration>,
        pub(crate) inline: Vec<ScannedInlineModule>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum ScanRefusal {
        UnclosedAttribute {
            line: usize,
        },
        UnbalancedBraces {
            line: usize,
        },
        MalformedDeclaration {
            line: usize,
        },
        UnreadablePredicate {
            line: usize,
            written: String,
            why: String,
        },
        UnsupportedPathAttribute {
            line: usize,
            name: String,
        },
        UnsupportedInnerCfg {
            line: usize,
        },
        DuplicateDeclaration {
            line: usize,
            name: String,
        },
        ModuleShapedMacroBody {
            line: usize,
            macro_name: String,
        },
    }

    impl std::fmt::Display for ScanRefusal {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::UnclosedAttribute { line } => {
                    write!(f, "line {line}: an attribute is never closed")
                }
                Self::UnbalancedBraces { line } => {
                    write!(
                        f,
                        "line {line}: a `}}` closes a block that was never opened"
                    )
                }
                Self::MalformedDeclaration { line } => write!(
                    f,
                    "line {line}: a `mod` declaration has no name, or no `;` or `{{` after it"
                ),
                Self::UnreadablePredicate { line, written, why } => write!(
                    f,
                    "line {line}: `cfg({written})` cannot be decided against `test`: {why}"
                ),
                Self::UnsupportedPathAttribute { line, name } => write!(
                    f,
                    "line {line}: `mod {name}` carries a `path` attribute, which this \
                     derivation refuses rather than resolves"
                ),
                Self::UnsupportedInnerCfg { line } => write!(
                    f,
                    "line {line}: an inner `#![cfg(…)]` gates the module it is written in, \
                     which this derivation does not model"
                ),
                Self::DuplicateDeclaration { line, name } => {
                    write!(
                        f,
                        "line {line}: `mod {name};` is declared twice in one module"
                    )
                }
                Self::ModuleShapedMacroBody { line, macro_name } => write!(
                    f,
                    "line {line}: the body of `{macro_name}!` holds a module-shaped token \
                     sequence. A macro body is token trees, not items, and whether the \
                     expansion declares a module is not readable from here"
                ),
            }
        }
    }

    pub(crate) fn scan_module_declarations(
        source: &str,
    ) -> Result<Vec<ScannedDeclaration>, ScanRefusal> {
        scan_modules(source).map(|scanned| scanned.declared)
    }

    pub(crate) fn scan_modules(source: &str) -> Result<ScannedModules, ScanRefusal> {
        struct Scope {
            open_depth: usize,
            name: String,
            preds: Vec<Predicate>,
            declared: std::collections::BTreeSet<String>,
        }

        let blanked = super::super::blank_comments_and_strings(source);
        debug_assert_eq!(blanked.len(), source.len());
        let bytes = blanked.as_bytes();
        let line_of = |at: usize| {
            blanked
                .get(..at)
                .map_or(0, |before| before.matches('\n').count())
                + 1
        };

        let mut found = Vec::new();
        let mut inline = Vec::new();
        let mut scopes: Vec<Scope> = Vec::new();
        let mut top_level: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut pending: Vec<Predicate> = Vec::new();
        let mut pending_path = false;
        let mut attributes_from: Option<usize> = None;
        let mut depth = 0_usize;
        let mut i = 0;

        while let Some(&byte) = bytes.get(i) {
            if byte.is_ascii_whitespace() {
                i += 1;
                continue;
            }

            if byte == b'#' {
                let Some((inner, open)) = super::attribute_open(source, bytes, i) else {
                    i += 1;
                    continue;
                };
                let Some(close) = super::matching(bytes, open, b'[', b']') else {
                    return Err(ScanRefusal::UnclosedAttribute { line: line_of(i) });
                };
                let raw = source.get(open + 1..close).unwrap_or_default();
                let shape = blanked.get(open + 1..close).unwrap_or_default();
                let name = attribute_name(shape.trim_start());
                match name {
                    "cfg" | "cfg_attr" => {
                        if name == "cfg_attr" && raw.contains("path") {
                            pending_path = true;
                        }
                        let text = with_literal_identity(raw, shape).ok_or_else(|| {
                            ScanRefusal::UnreadablePredicate {
                                line: line_of(i),
                                written: raw.trim().to_owned(),
                                why: "its comments and literals do not read as the blanked text \
                                      does"
                                    .to_owned(),
                            }
                        })?;
                        for applied in applied_attributes(text.trim()) {
                            if attribute_name(applied.text) != "cfg" {
                                continue;
                            }
                            let written =
                                attribute_arguments(applied.text).unwrap_or_default().trim();
                            let gate = parse_predicate(written).map_err(|why| {
                                ScanRefusal::UnreadablePredicate {
                                    line: line_of(i),
                                    written: written.to_owned(),
                                    why,
                                }
                            })?;
                            let under = applied
                                .under
                                .into_iter()
                                .collect::<Result<Vec<Predicate>, String>>()
                                .map_err(|why| ScanRefusal::UnreadablePredicate {
                                    line: line_of(i),
                                    written: written.to_owned(),
                                    why,
                                })?;
                            if inner {
                                return Err(ScanRefusal::UnsupportedInnerCfg { line: line_of(i) });
                            }
                            pending.push(if under.is_empty() {
                                gate
                            } else {
                                Predicate::Any(vec![
                                    Predicate::Not(Box::new(Predicate::all(under))),
                                    gate,
                                ])
                            });
                        }
                    }
                    "path" => pending_path = true,
                    _ => {}
                }
                if !inner {
                    attributes_from.get_or_insert(i);
                }
                i = close + 1;
                continue;
            }

            if let Some(invocation) = macro_at(bytes, i) {
                let MacroInvocation { name, open, close } = invocation;
                if let Some(shaped) = module_shaped_between(bytes, open + 1, close) {
                    return Err(ScanRefusal::ModuleShapedMacroBody {
                        line: line_of(shaped),
                        macro_name: name,
                    });
                }
                pending.clear();
                pending_path = false;
                attributes_from = None;
                i = close + 1;
                continue;
            }

            if let Some(shape) = module_at(bytes, i) {
                let ModuleShape {
                    name_at,
                    name,
                    body,
                } = shape;
                if name.is_empty() {
                    return Err(ScanRefusal::MalformedDeclaration { line: line_of(i) });
                }
                if pending_path {
                    return Err(ScanRefusal::UnsupportedPathAttribute {
                        line: line_of(i),
                        name,
                    });
                }
                let mut preds: Vec<Predicate> = scopes
                    .iter()
                    .flat_map(|scope| scope.preds.iter().cloned())
                    .collect();
                preds.extend(pending.iter().cloned());
                match body {
                    Some(brace) => {
                        let effective = Predicate::all(preds);
                        let close =
                            super::matching(bytes, brace, b'{', b'}').unwrap_or(bytes.len());
                        inline.push(ScannedInlineModule {
                            name: name.clone(),
                            inline_path: scopes.iter().map(|scope| scope.name.clone()).collect(),
                            guard: effective.render(),
                            test_only: entails_test(&effective),
                            line: line_of(name_at),
                            outer_attributes: attributes_from
                                .and_then(|from| source.get(from..i))
                                .unwrap_or_default()
                                .to_owned(),
                            body: source.get(brace + 1..close).unwrap_or_default().to_owned(),
                        });
                        scopes.push(Scope {
                            open_depth: depth,
                            name,
                            preds: std::mem::take(&mut pending),
                            declared: std::collections::BTreeSet::new(),
                        });
                        depth += 1;
                        i = brace + 1;
                    }
                    None => {
                        let declared = match scopes.last_mut() {
                            Some(scope) => &mut scope.declared,
                            None => &mut top_level,
                        };
                        if !declared.insert(name.clone()) {
                            return Err(ScanRefusal::DuplicateDeclaration {
                                line: line_of(name_at),
                                name,
                            });
                        }
                        let effective = Predicate::all(preds);
                        found.push(ScannedDeclaration {
                            name,
                            inline_path: scopes.iter().map(|scope| scope.name.clone()).collect(),
                            guard: effective.render(),
                            test_only: entails_test(&effective),
                        });
                        pending.clear();
                        i = bytes
                            .get(name_at..)
                            .and_then(|rest| rest.iter().position(|byte| *byte == b';'))
                            .map_or(bytes.len(), |at| name_at + at + 1);
                    }
                }
                pending_path = false;
                attributes_from = None;
                continue;
            }

            pending.clear();
            pending_path = false;
            attributes_from = None;
            if byte == b'{' {
                depth += 1;
                i += 1;
                continue;
            }
            if byte == b'}' {
                if depth == 0 {
                    return Err(ScanRefusal::UnbalancedBraces { line: line_of(i) });
                }
                depth -= 1;
                scopes.retain(|scope| scope.open_depth < depth);
                i += 1;
                continue;
            }
            if super::is_ident_byte(byte) {
                i = word(bytes, i).end;
                continue;
            }
            i += 1;
        }
        Ok(ScannedModules {
            declared: found,
            inline,
        })
    }

    struct MacroInvocation {
        name: String,
        open: usize,
        close: usize,
    }

    fn macro_at(bytes: &[u8], at: usize) -> Option<MacroInvocation> {
        let name = word(bytes, at);
        let after_name = name.end;
        if name.text.is_empty() {
            return None;
        }
        if !name.raw && is_keyword(name.text) {
            return None;
        }
        let bang = whitespace(bytes, after_name);
        if bytes.get(bang) != Some(&b'!') {
            return None;
        }
        let mut cursor = whitespace(bytes, bang + 1);
        if !name.raw && name.text == b"macro_rules" {
            let defined = word(bytes, cursor);
            if !defined.text.is_empty() {
                cursor = whitespace(bytes, defined.end);
            }
        }
        let (opener, closer) = match bytes.get(cursor) {
            Some(b'(') => (b'(', b')'),
            Some(b'[') => (b'[', b']'),
            Some(b'{') => (b'{', b'}'),
            _ => return None,
        };
        let close = super::matching(bytes, cursor, opener, closer)?;
        Some(MacroInvocation {
            name: String::from_utf8_lossy(name.text).into_owned(),
            open: cursor,
            close,
        })
    }

    fn module_shaped_between(bytes: &[u8], from: usize, to: usize) -> Option<usize> {
        let mut at = from;
        while at < to {
            if !super::is_ident_byte(bytes[at]) {
                at += 1;
                continue;
            }
            let keyword = word(bytes, at);
            if !keyword.raw && keyword.text == b"mod" {
                let name_at = whitespace(bytes, keyword.end);
                if name_at > keyword.end {
                    let declared = word(bytes, name_at);
                    if !declared.text.is_empty()
                        && matches!(
                            bytes.get(whitespace(bytes, declared.end)),
                            Some(b';' | b'{')
                        )
                    {
                        return Some(at);
                    }
                }
            }
            at = keyword.end;
        }
        None
    }

    fn identifier(bytes: &[u8], from: usize) -> (usize, &[u8]) {
        let mut end = from;
        while end < bytes.len() && super::is_ident_byte(bytes[end]) {
            end += 1;
        }
        (end, &bytes[from..end])
    }

    struct Word<'a> {
        end: usize,
        raw: bool,
        text: &'a [u8],
    }

    fn word(bytes: &[u8], from: usize) -> Word<'_> {
        if bytes.get(from) == Some(&b'r')
            && bytes.get(from + 1) == Some(&b'#')
            && bytes
                .get(from + 2)
                .is_some_and(|byte| super::is_ident_byte(*byte))
        {
            let (end, text) = identifier(bytes, from + 2);
            return Word {
                end,
                raw: true,
                text,
            };
        }
        let (end, text) = identifier(bytes, from);
        Word {
            end,
            raw: false,
            text,
        }
    }

    const KEYWORDS: &[&[u8]] = &[
        b"as",
        b"break",
        b"const",
        b"continue",
        b"crate",
        b"dyn",
        b"else",
        b"enum",
        b"extern",
        b"false",
        b"fn",
        b"for",
        b"if",
        b"impl",
        b"in",
        b"let",
        b"loop",
        b"match",
        b"mod",
        b"move",
        b"mut",
        b"pub",
        b"ref",
        b"return",
        b"self",
        b"Self",
        b"static",
        b"struct",
        b"super",
        b"trait",
        b"true",
        b"type",
        b"unsafe",
        b"use",
        b"where",
        b"while",
        b"async",
        b"await",
        b"dyn",
        b"abstract",
        b"become",
        b"box",
        b"do",
        b"final",
        b"macro",
        b"override",
        b"priv",
        b"typeof",
        b"unsized",
        b"virtual",
        b"yield",
        b"try",
        b"gen",
    ];

    pub(in crate::effects) fn is_keyword(text: &[u8]) -> bool {
        KEYWORDS.contains(&text)
    }

    pub(in crate::effects) fn whitespace(bytes: &[u8], from: usize) -> usize {
        let mut at = from;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        at
    }

    struct ModuleShape {
        name_at: usize,
        name: String,
        body: Option<usize>,
    }

    fn module_at(bytes: &[u8], at: usize) -> Option<ModuleShape> {
        let mut token = word(bytes, at);
        if !token.raw && token.text == b"pub" {
            let after = whitespace(bytes, token.end);
            let cursor = if bytes.get(after) == Some(&b'(') {
                super::matching(bytes, after, b'(', b')')? + 1
            } else {
                after
            };
            token = word(bytes, whitespace(bytes, cursor));
        }
        if token.raw || token.text != b"mod" {
            return None;
        }
        let after_keyword = whitespace(bytes, token.end);
        if after_keyword == token.end {
            return None;
        }
        let declared = word(bytes, after_keyword);
        let name_end = declared.end;
        let name = String::from_utf8_lossy(declared.text).into_owned();
        let terminator = whitespace(bytes, name_end);
        match bytes.get(terminator) {
            Some(b'{') => Some(ModuleShape {
                name_at: after_keyword,
                name,
                body: Some(terminator),
            }),
            Some(b';') => Some(ModuleShape {
                name_at: after_keyword,
                name,
                body: None,
            }),
            _ => Some(ModuleShape {
                name_at: after_keyword,
                name: String::new(),
                body: None,
            }),
        }
    }
}
