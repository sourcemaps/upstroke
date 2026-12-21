#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::LazyLock;

use super::ci_model::CI_TARGETS;
use crate::effects::blank_comments_and_strings;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CfgPred {
    All(Vec<CfgPred>),
    Any(Vec<CfgPred>),
    Not(Box<CfgPred>),
    Flag(String),
    Pair(String, String),
}

impl CfgPred {
    pub(super) fn render(&self) -> String {
        match self {
            CfgPred::All(list) => format!("all({})", Self::render_list(list)),
            CfgPred::Any(list) => format!("any({})", Self::render_list(list)),
            CfgPred::Not(inner) => format!("not({})", inner.render()),
            CfgPred::Flag(name) => name.clone(),
            CfgPred::Pair(key, value) => format!("{key} = \"{value}\""),
        }
    }

    fn render_list(list: &[CfgPred]) -> String {
        list.iter()
            .map(CfgPred::render)
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn push_conjunct(pred: CfgPred, flat: &mut Vec<CfgPred>) {
        match pred {
            CfgPred::All(inner) => {
                for item in inner {
                    Self::push_conjunct(item, flat);
                }
            }
            other => {
                if !flat.contains(&other) {
                    flat.push(other);
                }
            }
        }
    }

    fn conjunction(parts: Vec<CfgPred>) -> CfgPred {
        let mut flat = Vec::new();
        for part in parts {
            Self::push_conjunct(part, &mut flat);
        }
        match flat.len() {
            1 => flat.remove(0),
            _ => CfgPred::All(flat),
        }
    }

    pub(super) fn entails_test(&self) -> bool {
        fn eval_without_test(pred: &CfgPred) -> Option<bool> {
            match pred {
                CfgPred::Flag(name) if name == "test" => Some(false),
                CfgPred::Flag(_) | CfgPred::Pair(_, _) => None,
                CfgPred::Not(inner) => eval_without_test(inner).map(|value| !value),
                CfgPred::All(list) => {
                    let mut all_true = true;
                    for item in list {
                        match eval_without_test(item) {
                            Some(false) => return Some(false),
                            Some(true) => {}
                            None => all_true = false,
                        }
                    }
                    all_true.then_some(true)
                }
                CfgPred::Any(list) => {
                    let mut all_false = true;
                    for item in list {
                        match eval_without_test(item) {
                            Some(true) => return Some(true),
                            Some(false) => {}
                            None => all_false = false,
                        }
                    }
                    all_false.then_some(false)
                }
            }
        }
        eval_without_test(self) == Some(false)
    }
}

const MODELLED_FLAGS: [&str; 3] = ["test", "unix", "windows"];

const MODELLED_KEYS: [&str; 7] = [
    "target_arch",
    "target_endian",
    "target_env",
    "target_family",
    "target_os",
    "target_pointer_width",
    "target_vendor",
];

struct Valuation {
    runner: &'static str,
    invocation: String,
    flags: BTreeSet<&'static str>,
    keys: &'static [(&'static str, &'static str)],
}

fn ci_valuations() -> Vec<Valuation> {
    let mut out = Vec::new();
    for target in &CI_TARGETS {
        for extra in target.per_invocation_flags {
            let mut flags: BTreeSet<&'static str> = target.flags.iter().copied().collect();
            flags.extend(extra.iter().copied());
            let invocation = if extra.is_empty() {
                "the library and binary targets".to_owned()
            } else {
                format!("the {} target(s)", extra.join(" + "))
            };
            out.push(Valuation {
                runner: target.runner,
                invocation,
                flags,
                keys: target.keys,
            });
        }
    }
    out
}

fn holds(pred: &CfgPred, valuation: &Valuation) -> Result<bool, String> {
    match pred {
        CfgPred::All(list) => {
            for inner in list {
                if !holds(inner, valuation)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        CfgPred::Any(list) => {
            for inner in list {
                if holds(inner, valuation)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        CfgPred::Not(inner) => Ok(!holds(inner, valuation)?),
        CfgPred::Flag(name) => {
            if !MODELLED_FLAGS.contains(&name.as_str()) {
                return Err(format!(
                    "`{name}` is a bare cfg flag this census does not model. Decide what \
                     each CI invocation sets it to and add it to `MODELLED_FLAGS`; guessing \
                     is how the predecessor reported bodies as covered that nothing compiles."
                ));
            }
            Ok(valuation.flags.contains(name.as_str()))
        }
        CfgPred::Pair(key, value) => {
            if !MODELLED_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "`{key} = \"{value}\"` names a cfg key this census does not model. Add it \
                     to `MODELLED_KEYS` and give every target tuple a value for it."
                ));
            }
            Ok(valuation
                .keys
                .iter()
                .any(|(name, set)| name == key && set == value))
        }
    }
}

pub(super) fn compiled_by(pred: &CfgPred) -> Result<BTreeSet<&'static str>, String> {
    let mut out = BTreeSet::new();
    for valuation in ci_valuations() {
        let decided = holds(pred, &valuation).map_err(|error| {
            format!(
                "{error} (deciding `{}` for {} on `{}`)",
                pred.render(),
                valuation.invocation,
                valuation.runner
            )
        })?;
        if decided {
            out.insert(valuation.runner);
        }
    }
    Ok(out)
}

struct CfgReader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> CfgReader<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn skip_space(&mut self) {
        loop {
            while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
                self.at += 1;
            }
            let rest = &self.text[self.at..];
            if rest.starts_with("//") {
                self.at += rest.find('\n').unwrap_or(rest.len());
            } else if rest.starts_with("/*") {
                let bytes = rest.as_bytes();
                let mut depth = 0_usize;
                let mut cursor = 0;
                while cursor < bytes.len() {
                    if bytes[cursor..].starts_with(b"/*") {
                        depth += 1;
                        cursor += 2;
                    } else if bytes[cursor..].starts_with(b"*/") {
                        depth -= 1;
                        cursor += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        cursor += 1;
                    }
                }
                self.at += cursor;
            } else {
                return;
            }
        }
    }

    fn ident(&mut self) -> &'a str {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            self.at += 1;
        }
        &self.text[start..self.at]
    }

    fn value(&mut self) -> Result<String, String> {
        if self.peek() == Some(b'r') {
            return self.raw_value();
        }
        if self.peek() != Some(b'"') {
            return Err(format!("expected a string value at byte {}", self.at));
        }
        self.at += 1;
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Err("unterminated value".to_owned()),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.at += 1;
                    self.escape(&mut out)?;
                }
                Some(_) => {
                    let ch = self.text[self.at..]
                        .chars()
                        .next()
                        .expect("a character at a character boundary");
                    self.at += ch.len_utf8();
                    out.push(ch);
                }
            }
        }
    }

    fn escape(&mut self, out: &mut String) -> Result<(), String> {
        let Some(byte) = self.peek() else {
            return Err("a value ends in a backslash".to_owned());
        };
        self.at += 1;
        let simple = match byte {
            b'n' => Some('\n'),
            b'r' => Some('\r'),
            b't' => Some('\t'),
            b'0' => Some('\0'),
            b'\\' => Some('\\'),
            b'\'' => Some('\''),
            b'"' => Some('"'),
            _ => None,
        };
        if let Some(ch) = simple {
            out.push(ch);
            return Ok(());
        }
        match byte {
            b'x' => {
                let digits = self.take_hex(2)?;
                let code = u32::from_str_radix(&digits, 16)
                    .map_err(|error| format!("`\\x{digits}`: {error}"))?;
                char::from_u32(code)
                    .filter(char::is_ascii)
                    .map(|ch| out.push(ch))
                    .ok_or_else(|| format!("`\\x{digits}` is not an ASCII escape"))
            }
            b'u' => {
                if self.peek() != Some(b'{') {
                    return Err("`\\u` is not followed by `{`".to_owned());
                }
                self.at += 1;
                let start = self.at;
                while self.peek().is_some_and(|byte| byte.is_ascii_hexdigit()) {
                    self.at += 1;
                }
                let digits = self.text[start..self.at].to_owned();
                if self.peek() != Some(b'}') {
                    return Err(format!("`\\u{{{digits}` is not closed"));
                }
                self.at += 1;
                let code = u32::from_str_radix(&digits, 16)
                    .map_err(|error| format!("`\\u{{{digits}}}`: {error}"))?;
                char::from_u32(code)
                    .map(|ch| out.push(ch))
                    .ok_or_else(|| format!("`\\u{{{digits}}}` is not a character"))
            }
            b'\n' => {
                while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
                    self.at += 1;
                }
                Ok(())
            }
            other => Err(format!("`\\{}` is not an escape", char::from(other))),
        }
    }

    fn take_hex(&mut self, count: usize) -> Result<String, String> {
        let start = self.at;
        for _ in 0..count {
            if !self.peek().is_some_and(|byte| byte.is_ascii_hexdigit()) {
                return Err(format!("expected {count} hex digits at byte {start}"));
            }
            self.at += 1;
        }
        Ok(self.text[start..self.at].to_owned())
    }

    fn raw_value(&mut self) -> Result<String, String> {
        self.at += 1;
        let hashes_at = self.at;
        while self.peek() == Some(b'#') {
            self.at += 1;
        }
        let hashes = self.at - hashes_at;
        if self.peek() != Some(b'"') {
            return Err(format!("`r` at byte {hashes_at} opens no raw string"));
        }
        self.at += 1;
        let close: String = std::iter::once('"')
            .chain(std::iter::repeat_n('#', hashes))
            .collect();
        let rest = &self.text[self.at..];
        let Some(end) = rest.find(&close) else {
            return Err("unterminated raw value".to_owned());
        };
        let out = rest[..end].to_owned();
        self.at += end + close.len();
        Ok(out)
    }

    fn predicate(&mut self) -> Result<CfgPred, String> {
        self.skip_space();
        let name = self.ident().to_owned();
        if name.is_empty() {
            return Err(format!("expected a cfg identifier at byte {}", self.at));
        }
        self.skip_space();
        match self.peek() {
            Some(b'(') => {
                self.at += 1;
                let inner = self.list()?;
                match name.as_str() {
                    "all" => Ok(CfgPred::All(inner)),
                    "any" => Ok(CfgPred::Any(inner)),
                    "not" if inner.len() == 1 => Ok(CfgPred::Not(Box::new(
                        inner.into_iter().next().expect("one predicate"),
                    ))),
                    "not" => Err(format!("`not` takes one predicate, given {}", inner.len())),
                    other => Err(format!("unknown cfg operator `{other}`")),
                }
            }
            Some(b'=') => {
                self.at += 1;
                self.skip_space();
                Ok(CfgPred::Pair(name, self.value()?))
            }
            _ => Ok(CfgPred::Flag(name)),
        }
    }

    fn list(&mut self) -> Result<Vec<CfgPred>, String> {
        let mut out = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                Some(b')') => {
                    self.at += 1;
                    return Ok(out);
                }
                None => return Err("unterminated predicate list".to_owned()),
                Some(_) => {}
            }
            out.push(self.predicate()?);
            self.skip_space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b')') => {
                    self.at += 1;
                    return Ok(out);
                }
                found => {
                    return Err(format!(
                        "expected `,` or `)` at byte {}, found {found:?}",
                        self.at
                    ));
                }
            }
        }
    }
}

pub(super) fn parse_cfg(inside: &str, attribute_form: bool) -> Result<CfgPred, String> {
    let mut reader = CfgReader::new(inside);
    let pred = reader.predicate()?;
    reader.skip_space();
    match reader.peek() {
        None => Ok(pred),
        Some(b',') if attribute_form => Ok(pred),
        Some(_) => Err(format!(
            "`cfg` takes one predicate; trailing input at byte {}",
            reader.at
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum CfgForm {
    Gate,
    Attribute,
    Macro,
}

pub(super) struct CfgSite {
    pub(super) path: String,
    pub(super) line: usize,
    pub(super) form: CfgForm,
    pub(super) written: String,
    pub(super) rendered: String,
    pub(super) pred: CfgPred,
}

fn balanced(bytes: &[u8], at: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0_usize;
    let mut cursor = at;
    while cursor < bytes.len() {
        if bytes[cursor] == open {
            depth += 1;
        } else if bytes[cursor] == close {
            depth -= 1;
            if depth == 0 {
                return Some(cursor);
            }
        }
        cursor += 1;
    }
    None
}

pub(super) fn module_dir(path: &str) -> String {
    let (parent, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.strip_suffix(".rs").unwrap_or(file);
    if stem == "mod" || crate::effects::tests::crate_roots().is_root_relative(path) {
        parent.to_owned()
    } else if parent.is_empty() {
        stem.to_owned()
    } else {
        format!("{parent}/{stem}")
    }
}

struct ModuleDeclaration {
    inline_path: Vec<String>,
    name: String,
    guard: Option<CfgPred>,
}

pub(super) fn cfg_regions(sources: &[(String, String)]) -> (Vec<CfgSite>, Vec<String>) {
    let mut unreadable = Vec::new();
    let known: BTreeSet<&str> = sources.iter().map(|(path, _)| path.as_str()).collect();

    let mut declared: Vec<(String, String, Option<CfgPred>)> = Vec::new();
    let mut seen_children: BTreeSet<String> = BTreeSet::new();
    for (path, source) in sources {
        let mut declarations = Vec::new();
        scan_file(
            path,
            source,
            None,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut declarations,
        );
        for decl in declarations {
            let mut dir = module_dir(path);
            for segment in &decl.inline_path {
                if dir.is_empty() {
                    dir = segment.clone();
                } else {
                    dir = format!("{dir}/{segment}");
                }
            }
            let candidates = if dir.is_empty() {
                [format!("{}.rs", decl.name), format!("{}/mod.rs", decl.name)]
            } else {
                [
                    format!("{dir}/{}.rs", decl.name),
                    format!("{dir}/{}/mod.rs", decl.name),
                ]
            };
            let present: Vec<&String> = candidates
                .iter()
                .filter(|candidate| known.contains(candidate.as_str()))
                .collect();
            match present.as_slice() {
                [child] => {
                    if !seen_children.insert((*child).clone()) {
                        unreadable.push(format!(
                            "{path} declares `mod {};` resolving to `{child}`, which is already \
                             declared by another module",
                            decl.name
                        ));
                    } else {
                        declared.push((path.clone(), (*child).clone(), decl.guard));
                    }
                }
                [] => match decl.guard {
                    Some(pred) => unreadable.push(format!(
                        "{path} declares `#[cfg({})] mod {};` and neither {candidates:?} is \
                         in the scanned domain, so the guard on that file is unaccounted for",
                        pred.render(),
                        decl.name
                    )),
                    None => unreadable.push(format!(
                        "{path} declares `mod {};` and neither {candidates:?} is \
                         in the scanned domain, so any inherited guard on that file is \
                         unaccounted for",
                        decl.name
                    )),
                },
                _ => unreadable.push(format!(
                    "{path} declares `mod {};` and {} candidate files exist",
                    decl.name,
                    present.len()
                )),
            }
        }
    }

    let edges: Vec<(PathBuf, PathBuf)> = declared
        .iter()
        .map(|(parent, child, _)| (PathBuf::from(parent), PathBuf::from(child)))
        .collect();
    let mut guards: BTreeMap<String, CfgPred> = BTreeMap::new();
    if let Some(cycle) = crate::effects::census_domain::declaration_cycle(&edges) {
        unreadable.push(format!(
            "the module declarations are cyclic, so no file's guard can be trusted: {cycle:?}"
        ));
    } else {
        let mut settled = false;
        let max_rounds = declared.len().max(8) + 2;
        for _ in 0..max_rounds {
            let mut next: BTreeMap<String, CfgPred> = BTreeMap::new();
            for (parent, child, pred) in &declared {
                let mut parts: Vec<CfgPred> = Vec::new();
                if let Some(inherited) = guards.get(parent) {
                    parts.push(inherited.clone());
                }
                if let Some(pred) = pred {
                    parts.push(pred.clone());
                }
                if !parts.is_empty() {
                    next.insert(child.clone(), CfgPred::conjunction(parts));
                }
            }
            if next == guards {
                settled = true;
                break;
            }
            guards = next;
        }
        if !settled {
            unreadable.push(
                "the module guards did not settle; `mod` declarations may be cyclic and no \
                 file's guard can be trusted"
                    .to_owned(),
            );
        }
    }

    let mut sites = Vec::new();
    for (path, source) in sources {
        scan_file(
            path,
            source,
            guards.get(path),
            &mut sites,
            &mut unreadable,
            &mut Vec::new(),
        );
    }
    (sites, unreadable)
}

fn scan_file(
    path: &str,
    source: &str,
    file_guard: Option<&CfgPred>,
    sites: &mut Vec<CfgSite>,
    unreadable: &mut Vec<String>,
    declarations: &mut Vec<ModuleDeclaration>,
) {
    let blanked = blank_comments_and_strings(source);
    assert_eq!(
        blanked.len(),
        source.len(),
        "{path}: the blanker moved positions, so every span below is wrong"
    );
    let bytes = blanked.as_bytes();
    let line_of = |at: usize| source[..at].matches('\n').count() + 1;

    if let Some(guard) = file_guard {
        sites.push(CfgSite {
            path: path.to_owned(),
            line: 1,
            form: CfgForm::Gate,
            written: String::new(),
            rendered: guard.render(),
            pred: guard.clone(),
        });
    }

    let mut depth = 0_usize;
    let mut paren_depth = 0_usize;
    let mut item_scopes: Vec<(usize, CfgPred)> = Vec::new();
    let mut inner_scopes: Vec<(usize, CfgPred)> = Vec::new();
    let mut inline_modules: Vec<(usize, String)> = Vec::new();
    let mut pending: Vec<(usize, CfgPred)> = Vec::new();

    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        if byte == b'#' {
            let mut open = i + 1;
            let inner = bytes.get(open) == Some(&b'!');
            if inner {
                open += 1;
            }
            if bytes.get(open) != Some(&b'[') {
                i += 1;
                continue;
            }
            let Some(close) = balanced(bytes, open, b'[', b']') else {
                unreadable.push(format!(
                    "{path}:{}: an attribute is never closed",
                    line_of(i)
                ));
                i += 1;
                continue;
            };
            let span = &source[open + 1..close];
            let mut reader = CfgReader::new(span);
            reader.skip_space();
            let name = reader.ident().to_owned();
            let rest = &span[reader.at..];
            let inside = rest
                .trim_start()
                .strip_prefix('(')
                .and_then(|body| body.strip_suffix(')'));
            match (name.as_str(), inside) {
                ("cfg", Some(inside)) => match parse_cfg(inside, false) {
                    Ok(pred) => {
                        if inner {
                            inner_scopes.push((depth, pred.clone()));
                            let mut parts: Vec<CfgPred> = Vec::new();
                            if let Some(guard) = file_guard {
                                parts.push(guard.clone());
                            }
                            parts.extend(inner_scopes.iter().map(|(_, p)| p.clone()));
                            parts.extend(item_scopes.iter().map(|(_, p)| p.clone()));
                            let effective = CfgPred::conjunction(parts);
                            sites.push(CfgSite {
                                path: path.to_owned(),
                                line: line_of(i),
                                form: CfgForm::Gate,
                                written: pred.render(),
                                rendered: effective.render(),
                                pred: effective,
                            });
                        } else {
                            pending.push((i, pred));
                        }
                    }
                    Err(error) => {
                        unreadable.push(unreadable_cfg(path, line_of(i), "cfg", inside, &error))
                    }
                },
                ("cfg_attr", Some(inside)) => match parse_cfg(inside, true) {
                    Ok(pred) => sites.push(CfgSite {
                        path: path.to_owned(),
                        line: line_of(i),
                        form: CfgForm::Attribute,
                        written: pred.render(),
                        rendered: pred.render(),
                        pred,
                    }),
                    Err(error) => {
                        unreadable.push(unreadable_cfg(
                            path,
                            line_of(i),
                            "cfg_attr",
                            inside,
                            &error,
                        ));
                    }
                },
                _ => {}
            }
            i = close + 1;
            continue;
        }

        let module_decl = if paren_depth == 0 {
            module_at(&blanked, i)
        } else {
            None
        };

        if !pending.is_empty() {
            let mut local_parts: Vec<CfgPred> = Vec::new();
            local_parts.extend(inner_scopes.iter().map(|(_, pred)| pred.clone()));
            local_parts.extend(item_scopes.iter().map(|(_, pred)| pred.clone()));
            local_parts.extend(pending.iter().map(|(_, pred)| pred.clone()));

            let mut parts: Vec<CfgPred> = Vec::new();
            if let Some(guard) = file_guard {
                parts.push(guard.clone());
            }
            parts.extend(local_parts.iter().cloned());

            let own = CfgPred::conjunction(pending.iter().map(|(_, p)| p.clone()).collect());
            let effective = CfgPred::conjunction(parts);
            let at = pending[0].0;
            sites.push(CfgSite {
                path: path.to_owned(),
                line: line_of(at),
                form: CfgForm::Gate,
                written: own.render(),
                rendered: effective.render(),
                pred: effective.clone(),
            });
            pending.clear();

            if let Some(decl) = module_decl {
                match decl.body {
                    None => {
                        declarations.push(ModuleDeclaration {
                            inline_path: inline_modules
                                .iter()
                                .map(|(_, name)| name.clone())
                                .collect(),
                            name: decl.name,
                            guard: Some(CfgPred::conjunction(local_parts)),
                        });
                    }
                    Some(_) => {
                        item_scopes.push((depth, effective));
                        inline_modules.push((depth, decl.name));
                        depth += 1;
                    }
                }
                i = decl.after;
                continue;
            }
            if starts_with_mod_keyword(&blanked, i) {
                unreadable.push(format!(
                    "{path}:{}: `#[cfg({})]` guards a `mod` declaration whose target this census \
                     cannot resolve, so the guard on that module is unaccounted for",
                    line_of(at),
                    effective.render()
                ));
            } else if item_has_block(bytes, i) {
                item_scopes.push((depth, effective));
            }
        } else if let Some(decl) = module_decl {
            match decl.body {
                None => {
                    let mut local_parts: Vec<CfgPred> = Vec::new();
                    local_parts.extend(inner_scopes.iter().map(|(_, pred)| pred.clone()));
                    local_parts.extend(item_scopes.iter().map(|(_, pred)| pred.clone()));
                    let guard =
                        (!local_parts.is_empty()).then(|| CfgPred::conjunction(local_parts));
                    declarations.push(ModuleDeclaration {
                        inline_path: inline_modules
                            .iter()
                            .map(|(_, name)| name.clone())
                            .collect(),
                        name: decl.name,
                        guard,
                    });
                }
                Some(_) => {
                    inline_modules.push((depth, decl.name));
                    depth += 1;
                }
            }
            i = decl.after;
            continue;
        }

        if byte == b'(' || byte == b'[' {
            paren_depth += 1;
            i += 1;
            continue;
        }
        if byte == b')' || byte == b']' {
            paren_depth = paren_depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if byte == b'{' {
            depth += 1;
            i += 1;
            continue;
        }
        if byte == b'}' {
            depth = depth.saturating_sub(1);
            item_scopes.retain(|(open, _)| depth > *open);
            inner_scopes.retain(|(at, _)| depth >= *at);
            inline_modules.retain(|(open, _)| depth > *open);
            i += 1;
            continue;
        }
        if let Some(word) = word_at(&blanked, i) {
            if !word.raw && word.text == "cfg" {
                let mut cursor = skip_ws(bytes, word.end);
                if bytes.get(cursor) == Some(&b'!') {
                    cursor = skip_ws(bytes, cursor + 1);
                    if bytes.get(cursor) == Some(&b'(') {
                        if let Some(close) = balanced(bytes, cursor, b'(', b')') {
                            let inside = &source[cursor + 1..close];
                            match parse_cfg(inside, false) {
                                Ok(pred) => sites.push(CfgSite {
                                    path: path.to_owned(),
                                    line: line_of(i),
                                    form: CfgForm::Macro,
                                    written: pred.render(),
                                    rendered: pred.render(),
                                    pred,
                                }),
                                Err(error) => unreadable.push(unreadable_cfg(
                                    path,
                                    line_of(i),
                                    "cfg!",
                                    inside,
                                    &error,
                                )),
                            }
                            i = close + 1;
                            continue;
                        }
                    }
                }
            }
            i = word.end;
            continue;
        }
        i += 1;
    }
}

fn unreadable_cfg(path: &str, line: usize, form: &str, inside: &str, error: &str) -> String {
    format!(
        "{path}:{line}: `{form}({})` did not parse: {error}. A predicate this census cannot \
         read is a body whose platform coverage it cannot decide, so extend the grammar \
         rather than skipping it.",
        inside.split_whitespace().collect::<Vec<_>>().join(" ")
    )
}

struct ModuleDecl {
    name: String,
    body: Option<usize>,
    after: usize,
}

struct Word<'a> {
    end: usize,
    raw: bool,
    text: &'a str,
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn skip_ws(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

fn word_at(text: &str, at: usize) -> Option<Word<'_>> {
    let bytes = text.as_bytes();
    if bytes.get(at) == Some(&b'r')
        && bytes.get(at + 1) == Some(&b'#')
        && bytes.get(at + 2).copied().is_some_and(is_ident_start)
    {
        let start = at + 2;
        let mut end = start;
        while bytes.get(end).copied().is_some_and(is_ident_continue) {
            end += 1;
        }
        return Some(Word {
            end,
            raw: true,
            text: &text[start..end],
        });
    }
    if !bytes.get(at).copied().is_some_and(is_ident_start) {
        return None;
    }
    let mut end = at;
    while bytes.get(end).copied().is_some_and(is_ident_continue) {
        end += 1;
    }
    Some(Word {
        end,
        raw: false,
        text: &text[at..end],
    })
}

fn module_at(text: &str, at: usize) -> Option<ModuleDecl> {
    let bytes = text.as_bytes();
    let mut token = word_at(text, at)?;
    if !token.raw && token.text == "pub" {
        let after_pub = skip_ws(bytes, token.end);
        let cursor = if bytes.get(after_pub) == Some(&b'(') {
            balanced(bytes, after_pub, b'(', b')')? + 1
        } else {
            after_pub
        };
        token = word_at(text, skip_ws(bytes, cursor))?;
    }
    if token.raw || token.text != "mod" {
        return None;
    }
    let after_mod = skip_ws(bytes, token.end);
    if after_mod == token.end {
        return None;
    }
    let name_word = word_at(text, after_mod)?;
    let terminator = skip_ws(bytes, name_word.end);
    match bytes.get(terminator) {
        Some(b';') => Some(ModuleDecl {
            name: name_word.text.to_owned(),
            body: None,
            after: terminator + 1,
        }),
        Some(b'{') => Some(ModuleDecl {
            name: name_word.text.to_owned(),
            body: Some(terminator),
            after: terminator + 1,
        }),
        _ => None,
    }
}

fn starts_with_mod_keyword(text: &str, at: usize) -> bool {
    let bytes = text.as_bytes();
    let mut cursor = at;
    loop {
        cursor = skip_ws(bytes, cursor);
        if bytes.get(cursor) == Some(&b'$') {
            if let Some(meta) = word_at(text, cursor + 1) {
                cursor = meta.end;
                continue;
            }
            return false;
        }
        let Some(token) = word_at(text, cursor) else {
            return false;
        };
        if !token.raw && token.text == "pub" {
            let after_pub = skip_ws(bytes, token.end);
            cursor = if bytes.get(after_pub) == Some(&b'(') {
                match balanced(bytes, after_pub, b'(', b')') {
                    Some(close) => close + 1,
                    None => return false,
                }
            } else {
                after_pub
            };
            continue;
        }
        return !token.raw && token.text == "mod";
    }
}

fn item_has_block(bytes: &[u8], at: usize) -> bool {
    let mut cursor = at;
    let mut brackets = 0_usize;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'(' | b'[' => brackets += 1,
            b')' | b']' => brackets = brackets.saturating_sub(1),
            b';' | b',' | b'}' if brackets == 0 => return false,
            b'{' if brackets == 0 => return true,
            _ => {}
        }
        cursor += 1;
    }
    false
}

pub(super) const NO_CI_RUNNER_COMPILES: [(&str, &str); 2] = [
    (
        "all(unix, not(any(target_os = \"linux\", target_os = \"macos\")))",
        "the else-arm of `agent::proc`'s `last_errno()`, which reads `errno` through \
         `__errno_location` on Linux, `__error` on macOS, and falls back to \
         `std::io::Error::last_os_error()` on any other Unix. **Found by conjoining the \
         guards, and invisible without it**: the attribute on the arm is \
         `not(any(target_os = \"linux\", target_os = \"macos\"))`, which is true on Windows, \
         so an oracle reading the attribute alone reports the Windows leg as compiling it. \
         The `#[cfg(unix)]` module around it is what makes the conjunction unreachable -- a \
         Unix that is neither Linux nor macOS, which is a target this project does not ship \
         and no runner provides.",
    ),
    (
        "not(any(unix, windows))",
        "the else-arm of a `unix` / `windows` / otherwise split. `DESIGN.md` §3 makes the \
         crate first-class on Windows, macOS and Linux and claims no fourth family, so the \
         arm exists to keep the crate compiling on a target the project does not ship and \
         nothing CI runs can reach it. Clippy never examines these bodies -- which is the \
         fact this row records rather than repairs.",
    ),
];

pub(super) const CFG_CENSUS_CONTROL: &str = r##"//! A control fixture. It is not compiled; it is scanned.

// Prose that spells #[cfg(target_os = "haiku")] and must not become a site.
const NAMED_IN_A_STRING: &str = "#[cfg(target_os = \"plan9\")]";

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn no_runner_compiles_this() {}

#[cfg(not(target_os = "freebsd"))]
fn every_runner_compiles_this() {}

#[cfg(unix)]
#[cfg(target_os = "macos")]
fn stacked_attributes_conjoin() {}

#[cfg(windows)]
mod only_on_windows {
    #[cfg(test)]
    fn nested_under_the_module_guard() {}
}

#[cfg(target_os = r"linux")]
fn a_raw_string_value() {}

#[cfg(target_os = "ma\x63os")]
fn an_escaped_value() {}

#[cfg_attr(target_os = "haiku", allow(dead_code))]
fn the_attribute_is_conditional_not_the_item() {}

fn the_macro_is_an_expression() -> bool {
    cfg!(target_os = "plan9")
}

fn cfg(bits: u32) -> u32 {
    bits
}

fn a_binding_is_not_a_predicate() {
    let target_os = "android";
    let _ = target_os;
    let _ = cfg(1);
}
"##;

pub(super) const CONTROL_GATES: [&str; 7] = [
    "not(any(target_os = \"linux\", target_os = \"macos\", target_os = \"windows\"))",
    "not(target_os = \"freebsd\")",
    "all(unix, target_os = \"macos\")",
    "windows",
    "all(windows, test)",
    "target_os = \"linux\"",
    "target_os = \"macos\"",
];

pub(super) const CFG_ESCAPES: [(&str, &[&str], &str); 12] = [
    (
        "not(any(target_os = \"linux\", target_os = \"macos\", target_os = \"windows\"))",
        &[],
        "the standing row's second escape, verbatim: a name-collector reports all three \
         platforms covered while no runner compiles the body",
    ),
    (
        "not(target_os = \"freebsd\")",
        &["macos-latest", "ubuntu-latest", "windows-latest"],
        "the same escape inverted, which the row also names: a name-collector demands a \
         FreeBSD runner for a body every runner already compiles",
    ),
    (
        "not(any(unix, windows))",
        &[],
        "the shape this tree actually carries, and the one a `target_os` collector cannot \
         see at all because it names no `target_os`",
    ),
    (
        "target_os = \"macos\"",
        &["macos-latest"],
        "`PR5-MACOS-CLIPPY-NEVER-RUN`: the macOS leg is the only one that compiles it",
    ),
    (
        "windows",
        &["windows-latest"],
        "`PR5D-MSVC-CLIPPY-NEVER-RUN`: a bare flag with no key, which is why a `target_os \
         = ` scan needed a second special case for it and this one does not",
    ),
    (
        "unix",
        &["macos-latest", "ubuntu-latest"],
        "two runners, so it adds no platform requirement of its own",
    ),
    (
        "all(windows, test)",
        &["windows-latest"],
        "`test` is set by the test-harness invocation and not by the library one, so this \
         is decided rather than unknown -- the answer the three-valued version could not \
         give",
    ),
    (
        "all(test, not(test))",
        &[],
        "the reason the invocations are enumerated instead of merged. A single valuation \
         carrying every flag any invocation sets would make this reachable",
    ),
    (
        "all(unix, not(target_os = \"macos\"))",
        &["ubuntu-latest"],
        "nesting under a negation, which is where a collector loses the sign",
    ),
    (
        "any(unix, windows)",
        &["macos-latest", "ubuntu-latest", "windows-latest"],
        "every runner, so it demands nothing",
    ),
    (
        "all(unix, windows)",
        &[],
        "no target is both, so an effective predicate that conjoins a module guard with an \
         item guard can be uncompilable even though each half is compiled somewhere",
    ),
    (
        "not(test)",
        &["macos-latest", "ubuntu-latest", "windows-latest"],
        "the library invocation does not set `test`, so the negation is true there",
    ),
];

pub(super) const CFG_GATE_FLOOR: usize = 350;

pub(crate) static WHOLE_FILE_TEST_MODULES: LazyLock<Vec<PathBuf>> = LazyLock::new(|| {
    let written = [
        "agent/adapter/built_program_tests.rs",
        "agent/adapter/probe_identity_tests.rs",
        "agent/adapter/tests.rs",
        "agent/adapter/tests/rate_limits.rs",
        "agent/antigravity/tests.rs",
        "agent/proc/test_support/readiness.rs",
        "agent/proc/tests.rs",
        "agent/proc/tests/container_reaper.rs",
        "agent/proc/tests/darwin_group_decision.rs",
        "agent/proc/tests/readiness_protocol.rs",
        "agent/proc/tests/supervision.rs",
        "agent/proc/tests/termination_seccomp.rs",
        "agent/proc/tests/termination_unit.rs",
        "amend/tests.rs",
        "amend/tests/dry_run.rs",
        "amend/tests/file_problems.rs",
        "amend/tests/offer.rs",
        "capacity/evidence/tests.rs",
        "capacity/handler/tests.rs",
        "capacity/handler/tests/close_sessions.rs",
        "capacity/handler/tests/closes_and_bounds.rs",
        "capacity/handler/tests/grants_and_protocol.rs",
        "capacity/handler/tests/holds.rs",
        "capacity/handler/tests/multi_candidate.rs",
        "capacity/handler/tests/replay_and_apply.rs",
        "capacity/handler/tests/sessions.rs",
        "capacity/machine/tests.rs",
        "capacity/protocol/tests.rs",
        "capacity/protocol/tests/close.rs",
        "capacity/protocol/tests/fixtures.rs",
        "capacity/protocol/tests/framing.rs",
        "capacity/protocol/tests/requests.rs",
        "capacity/protocol/tests/roundtrip.rs",
        "capacity/protocol/tests/values_and_answers.rs",
        "capacity/tests.rs",
        "capacity/tests/estimation.rs",
        "capacity/tests/fixtures.rs",
        "capacity/tests/gathering.rs",
        "capacity/tests/machine_scope.rs",
        "capacity/tests/report_settings.rs",
        "capacity/tests/signals.rs",
        "capacity/tests/usage_keys.rs",
        "config/read/tests.rs",
        "config/tests/engine_and_runner.rs",
        "config/tests/layers.rs",
        "config/tests/pools_and_gates.rs",
        "config/tests/routing.rs",
        "effects/tests.rs",
        "effects/tests/source_oracles/above_the_cut.rs",
        "effects/tests/source_oracles/configured_items.rs",
        "effects/tests/source_oracles/module_domains.rs",
        "effects/tests/source_oracles/reachability.rs",
        "effects/tests/source_oracles/row_mappings.rs",
        "engine/report/tests.rs",
        "engine/tests.rs",
        "engine/tests/acceptance.rs",
        "engine/tests/acceptance/container_fixture.rs",
        "engine/tests/acceptance/container_inspect.rs",
        "engine/tests/acceptance/container_record.rs",
        "engine/tests/acceptance/container_run.rs",
        "engine/tests/acceptance/container_witness.rs",
        "engine/tests/acceptance/host.rs",
        "engine/tests/amendments_and_mounts.rs",
        "engine/tests/amendments_and_mounts/amendment_lifecycle.rs",
        "engine/tests/amendments_and_mounts/amendment_validation.rs",
        "engine/tests/amendments_and_mounts/held_offers.rs",
        "engine/tests/amendments_and_mounts/mounts_and_prompts.rs",
        "engine/tests/amendments_and_mounts/offer_recomposition.rs",
        "engine/tests/facade_and_probes.rs",
        "engine/tests/facade_and_probes/facade_and_containment.rs",
        "engine/tests/facade_and_probes/gate_worktree_probe.rs",
        "engine/tests/facade_and_probes/replacement_witnesses.rs",
        "engine/tests/facade_and_probes/role_probe.rs",
        "engine/tests/facade_and_probes/runner_routing.rs",
        "engine/tests/facade_and_probes/witness_fixtures_and_shapes.rs",
        "engine/tests/kept_pin_capture.rs",
        "engine/tests/kept_pin_capture/capture_hooks.rs",
        "engine/tests/kept_pin_capture/capture_refusals.rs",
        "engine/tests/kept_pin_capture/pin_helpers.rs",
        "engine/tests/kept_pin_capture/restore_and_naming.rs",
        "engine/tests/kept_pin_capture/shapes_and_children.rs",
        "engine/tests/kept_pin_capture/shim_evidence.rs",
        "engine/tests/kept_pin_capture/shim_evidence_tests.rs",
        "engine/tests/kept_pin_recovery.rs",
        "engine/tests/kept_pin_recovery/branch_and_head.rs",
        "engine/tests/kept_pin_recovery/bundle_copies.rs",
        "engine/tests/kept_pin_recovery/capture_and_settlement.rs",
        "engine/tests/kept_pin_recovery/checkout_and_discard.rs",
        "engine/tests/kept_pin_recovery/config_and_index.rs",
        "engine/tests/kept_pin_recovery/filters.rs",
        "engine/tests/kept_pin_recovery/inherited_git.rs",
        "engine/tests/kept_pin_recovery/store_faults_and_crashes.rs",
        "engine/tests/legacy_budgets.rs",
        "engine/tests/legacy_budgets/ceilings_and_resume.rs",
        "engine/tests/legacy_budgets/cleanup_and_recovery.rs",
        "engine/tests/legacy_budgets/deferral_signals.rs",
        "engine/tests/legacy_budgets/pool_attribution_and_signals.rs",
        "engine/tests/legacy_budgets/rate_limit_reset_parsing.rs",
        "engine/tests/legacy_budgets/spend_approvals_and_reports.rs",
        "engine/tests/legacy_execution.rs",
        "engine/tests/legacy_execution/execution_and_gates.rs",
        "engine/tests/legacy_execution/preflight_and_leases.rs",
        "engine/tests/legacy_execution/prompts_and_retries.rs",
        "engine/tests/legacy_execution/resume_policies.rs",
        "engine/tests/legacy_execution/review_policy_and_verdicts.rs",
        "engine/tests/legacy_execution/review_routing.rs",
        "engine/tests/legacy_execution/schema_upgrades.rs",
        "engine/tests/legacy_interaction.rs",
        "engine/tests/legacy_interaction/deferrals_and_parking.rs",
        "engine/tests/legacy_interaction/design_defects_and_declines.rs",
        "engine/tests/legacy_interaction/feedback_and_records.rs",
        "engine/tests/legacy_interaction/question_markers_and_classification.rs",
        "engine/tests/legacy_interaction/replacement_witnesses.rs",
        "engine/tests/legacy_interaction/replay_and_crash_recovery.rs",
        "engine/tests/legacy_resume.rs",
        "engine/tests/legacy_resume/prepared_commits.rs",
        "engine/tests/legacy_resume/questions_and_answers.rs",
        "engine/tests/legacy_resume/recorded_gates.rs",
        "engine/tests/legacy_resume/resume_refusals.rs",
        "engine/tests/legacy_resume/run_directories.rs",
        "engine/tests/legacy_resume/status_and_follow.rs",
        "engine/tests/topology_profiles.rs",
        "engine/tests/topology_profiles/credential_profiles.rs",
        "engine/tests/topology_profiles/integration_and_export.rs",
        "engine/tests/topology_profiles/private_roots.rs",
        "engine/tests/topology_profiles/resume_and_approvals.rs",
        "engine/tests/topology_profiles/reviewer_probes.rs",
        "engine/tests/topology_profiles/roster_upgrades.rs",
        "engine/tests/topology_public.rs",
        "engine/tests/topology_public/entry_and_records.rs",
        "engine/tests/topology_public/git_env_and_object_graph.rs",
        "engine/tests/topology_public/parallel_slots_and_announcements.rs",
        "engine/tests/topology_public/recorded_shell.rs",
        "engine/tests/topology_public/resume_refusals_and_proofs.rs",
        "engine/tests/topology_public/signal_recovery.rs",
        "engine/tests/topology_status.rs",
        "engine/tests/topology_status/checkout_and_lease.rs",
        "engine/tests/topology_status/common_dir_resume.rs",
        "engine/tests/topology_status/projections_and_budgets.rs",
        "engine/tests/topology_status/question_prefixes.rs",
        "engine/tests/topology_status/resume_ceilings.rs",
        "engine/tests/topology_status/retained_husks.rs",
        "engine/tests/topology_status/status_and_questions.rs",
        "engine/tests/topology_status/unread_log_resume.rs",
        "engine/topology/attempt/tests.rs",
        "engine/topology/attempt/tests/conflict_resolution.rs",
        "engine/topology/attempt/tests/conflicts.rs",
        "engine/topology/attempt/tests/harness.rs",
        "engine/topology/attempt/tests/kills.rs",
        "engine/topology/attempt/tests/lifecycle.rs",
        "engine/topology/attempt/tests/manifests.rs",
        "engine/topology/attempt/tests/residue_sampling.rs",
        "engine/topology/attempt/tests/subprocesses_and_seams.rs",
        "engine/topology/candidate/tests.rs",
        "engine/topology/candidate/tests/kill_convergence.rs",
        "engine/topology/candidate/tests/promotion_and_residue.rs",
        "engine/topology/candidate/tests/ref_validation.rs",
        "engine/topology/coordinator/tests.rs",
        "engine/topology/coordinator/tests/boundaries.rs",
        "engine/topology/coordinator/tests/budget_halt.rs",
        "engine/topology/coordinator/tests/budget_halt/budget_stop_and_drain.rs",
        "engine/topology/coordinator/tests/budget_halt/concurrency_invariants.rs",
        "engine/topology/coordinator/tests/budget_halt/halt_and_lineage_cancellation.rs",
        "engine/topology/coordinator/tests/budget_halt/pipeline_faults.rs",
        "engine/topology/coordinator/tests/budget_halt/run_finished_outcomes.rs",
        "engine/topology/coordinator/tests/budget_halt/seeded_projections.rs",
        "engine/topology/coordinator/tests/closures.rs",
        "engine/topology/coordinator/tests/closures/append_and_kill_recovery.rs",
        "engine/topology/coordinator/tests/closures/coordinator_waits_and_timers.rs",
        "engine/topology/coordinator/tests/closures/registry_pause_witnesses.rs",
        "engine/topology/coordinator/tests/closures/run_end_completion.rs",
        "engine/topology/coordinator/tests/closures/shutdown_waits.rs",
        "engine/topology/coordinator/tests/closures/verification_snapshots.rs",
        "engine/topology/coordinator/tests/closures/width_one_and_continued.rs",
        "engine/topology/coordinator/tests/containers.rs",
        "engine/topology/coordinator/tests/hosted.rs",
        "engine/topology/coordinator/tests/interleaving.rs",
        "engine/topology/coordinator/tests/interleaving/aliasing_and_duplicates.rs",
        "engine/topology/coordinator/tests/interleaving/deadlock_freedom.rs",
        "engine/topology/coordinator/tests/interleaving/provisional_and_projections.rs",
        "engine/topology/coordinator/tests/interleaving/runtime_pools_and_containers.rs",
        "engine/topology/coordinator/tests/interleaving/termination_and_finalization.rs",
        "engine/topology/coordinator/tests/interleaving/tracing.rs",
        "engine/topology/coordinator/tests/reaper.rs",
        "engine/topology/coordinator/tests/recovery.rs",
        "engine/topology/coordinator/tests/recovery/arrival_and_intake.rs",
        "engine/topology/coordinator/tests/recovery/cancellation_settlement.rs",
        "engine/topology/coordinator/tests/recovery/kill_and_terminal_resume.rs",
        "engine/topology/coordinator/tests/recovery/reconciliation_grants.rs",
        "engine/topology/coordinator/tests/recovery/shutdown_and_stop_resume.rs",
        "engine/topology/coordinator/tests/registry_tears.rs",
        "engine/topology/coordinator/tests/reviews.rs",
        "engine/topology/coordinator/tests/reviews/halts_declines_and_arrivals.rs",
        "engine/topology/coordinator/tests/reviews/registry_refusals.rs",
        "engine/topology/coordinator/tests/reviews/retry_wait_shutdowns.rs",
        "engine/topology/coordinator/tests/reviews/width_one_and_resume.rs",
        "engine/topology/coordinator/tests/reviews/width_three_faults_and_kills.rs",
        "engine/topology/coordinator/tests/scheduling.rs",
        "engine/topology/coordinator/tests/scheduling/completions.rs",
        "engine/topology/coordinator/tests/scheduling/dispatch_and_halt.rs",
        "engine/topology/coordinator/tests/scheduling/shutdown.rs",
        "engine/topology/coordinator/tests/scheduling/torn_dispatch_and_probers.rs",
        "engine/topology/coordinator/tests/scheduling/torn_repair_and_stale_integration.rs",
        "engine/topology/coordinator/tests/scheduling/torn_settlement_and_scrub.rs",
        "engine/topology/coordinator/tests/staging.rs",
        "engine/topology/coordinator/tests/staging/attempt_slots.rs",
        "engine/topology/coordinator/tests/staging/classification_and_review_input.rs",
        "engine/topology/coordinator/tests/staging/gate_and_review_verdicts.rs",
        "engine/topology/coordinator/tests/staging/gate_launches.rs",
        "engine/topology/coordinator/tests/staging/retained_and_open.rs",
        "engine/topology/coordinator/tests/staging_harness.rs",
        "engine/topology/coordinator/tests/subprocesses.rs",
        "engine/topology/coordinator/tests/verification_harness.rs",
        "engine/topology/coverage/tests.rs",
        "engine/topology/coverage/tests/adapter_exclusions.rs",
        "engine/topology/coverage/tests/export_and_records.rs",
        "engine/topology/coverage/tests/funnel_witnesses.rs",
        "engine/topology/coverage/tests/process_witnesses.rs",
        "engine/topology/coverage/tests/registry_and_claims.rs",
        "engine/topology/coverage/tests/residue_sampling.rs",
        "engine/topology/create/tests.rs",
        "engine/topology/create/tests/append.rs",
        "engine/topology/create/tests/containers.rs",
        "engine/topology/create/tests/errors.rs",
        "engine/topology/create/tests/fixture.rs",
        "engine/topology/create/tests/hooks.rs",
        "engine/topology/create/tests/kill_harness.rs",
        "engine/topology/create/tests/probe_doubles.rs",
        "engine/topology/create/tests/probes.rs",
        "engine/topology/create/tests/reaper.rs",
        "engine/topology/create/tests/retention.rs",
        "engine/topology/create/tests/roots.rs",
        "engine/topology/dispatch/tests.rs",
        "engine/topology/dispatch/tests/open_generations.rs",
        "engine/topology/dispatch/tests/repair_materialization.rs",
        "engine/topology/dispatch/tests/worktree_and_closure.rs",
        "engine/topology/emit/tests.rs",
        "engine/topology/emit/tests/durability.rs",
        "engine/topology/emit/tests/kills.rs",
        "engine/topology/emit/tests/protocol.rs",
        "engine/topology/emit/tests/scratch_guard.rs",
        "engine/topology/entry/tests.rs",
        "engine/topology/identity/tests.rs",
        "engine/topology/integrate/tests.rs",
        "engine/topology/integrate/tests/publish_guards.rs",
        "engine/topology/integrate/tests/verification_and_head.rs",
        "engine/topology/ledger/tests.rs",
        "engine/topology/ledger/tests/equations.rs",
        "engine/topology/ledger/tests/late_instances.rs",
        "engine/topology/permits/tests.rs",
        "engine/topology/preflight/tests.rs",
        "engine/topology/preflight/tests/limits.rs",
        "engine/topology/preflight/tests/probes.rs",
        "engine/topology/preflight/tests/profiles.rs",
        "engine/topology/preflight/tests/sign_in.rs",
        "engine/topology/prelock/tests.rs",
        "engine/topology/recover/tests.rs",
        "engine/topology/recover/tests/builders.rs",
        "engine/topology/recover/tests/candidate_and_staging.rs",
        "engine/topology/recover/tests/candidate_and_staging/candidate_kills.rs",
        "engine/topology/recover/tests/candidate_and_staging/checkout_barriers.rs",
        "engine/topology/recover/tests/candidate_and_staging/helpers.rs",
        "engine/topology/recover/tests/candidate_and_staging/root_and_lineages.rs",
        "engine/topology/recover/tests/candidate_and_staging/staging_recovery.rs",
        "engine/topology/recover/tests/crash_and_answers.rs",
        "engine/topology/recover/tests/drive_and_verification.rs",
        "engine/topology/recover/tests/fault_matrix.rs",
        "engine/topology/recover/tests/finalization.rs",
        "engine/topology/recover/tests/finalization/ledger_balance.rs",
        "engine/topology/recover/tests/finalization/live_runs_and_projections.rs",
        "engine/topology/recover/tests/finalization/recorded_mounts.rs",
        "engine/topology/recover/tests/finalization/reports_and_answers.rs",
        "engine/topology/recover/tests/finalization/slot_preservation.rs",
        "engine/topology/recover/tests/finalization/torn_registrations.rs",
        "engine/topology/recover/tests/finalization_and_closure.rs",
        "engine/topology/recover/tests/finalization_and_closure/closure_tests.rs",
        "engine/topology/recover/tests/finalization_and_closure/finalization_faults.rs",
        "engine/topology/recover/tests/finalization_and_closure/finalization_kills.rs",
        "engine/topology/recover/tests/finalization_and_closure/hooks.rs",
        "engine/topology/recover/tests/finalization_and_closure/live_runs_and_objects.rs",
        "engine/topology/recover/tests/finalization_and_closure/planting.rs",
        "engine/topology/recover/tests/fixture.rs",
        "engine/topology/recover/tests/handoff.rs",
        "engine/topology/recover/tests/handoff/barrier_and_order.rs",
        "engine/topology/recover/tests/handoff/driver_execution.rs",
        "engine/topology/recover/tests/handoff/escalation_and_briefs.rs",
        "engine/topology/recover/tests/handoff/profiles_and_plans.rs",
        "engine/topology/recover/tests/handoff/settlement_and_refusals.rs",
        "engine/topology/recover/tests/harness.rs",
        "engine/topology/recover/tests/kills_and_closure.rs",
        "engine/topology/recover/tests/kills_and_closure/closure_outcomes.rs",
        "engine/topology/recover/tests/kills_and_closure/closure_scrub_and_faults.rs",
        "engine/topology/recover/tests/kills_and_closure/deferred_closure.rs",
        "engine/topology/recover/tests/kills_and_closure/lease_holds.rs",
        "engine/topology/recover/tests/kills_and_closure/mount_and_staging_kills.rs",
        "engine/topology/recover/tests/plants.rs",
        "engine/topology/recover/tests/process_and_lease_faults.rs",
        "engine/topology/recover/tests/publication.rs",
        "engine/topology/recover/tests/repairs.rs",
        "engine/topology/recover/tests/report_barriers.rs",
        "engine/topology/recover/tests/resume_core.rs",
        "engine/topology/recover/tests/resume_core/census_and_finalization.rs",
        "engine/topology/recover/tests/resume_core/generations_and_reclaim.rs",
        "engine/topology/recover/tests/resume_core/integration_refs.rs",
        "engine/topology/recover/tests/resume_core/records_and_barrier.rs",
        "engine/topology/recover/tests/resume_core/runner_and_preflight.rs",
        "engine/topology/recover/tests/verification.rs",
        "engine/topology/recover/tests/verification/outages_and_entitlements.rs",
        "engine/topology/recover/tests/verification/proposal_verification.rs",
        "engine/topology/recover/tests/verification/repair_admission_and_answers.rs",
        "engine/topology/recover/tests/verification/residue_and_ref_locks.rs",
        "engine/topology/recover/tests/verification/resume_bounds_and_census.rs",
        "engine/topology/recover/tests/verification/review_spend_and_parking.rs",
        "engine/topology/repair/tests.rs",
        "engine/topology/run/tests.rs",
        "engine/topology/run/tests/driver.rs",
        "engine/topology/run/tests/failover.rs",
        "engine/topology/run/tests/resets.rs",
        "engine/topology/scaffold.rs",
        "engine/topology/scaffold/container.rs",
        "engine/topology/scaffold/recording.rs",
        "engine/topology/scaffold/run.rs",
        "engine/topology/scaffold/wide.rs",
        "engine/topology/select/tests.rs",
        "engine/topology/select/tests/budgets.rs",
        "engine/topology/select/tests/guards.rs",
        "engine/topology/select/tests/ordering.rs",
        "engine/topology/select/tests/verification.rs",
        "engine/topology/settle/tests.rs",
        "engine/topology/settle/tests/defer_and_backoff.rs",
        "engine/topology/settle/tests/outcomes.rs",
        "engine/topology/settle/tests/retained_generations.rs",
        "engine/topology/startup/tests.rs",
        "engine/topology/startup/tests/execution_roots.rs",
        "engine/topology/startup/tests/faults_and_order.rs",
        "engine/topology/startup/tests/reclaim_and_retain.rs",
        "events/log/premove.rs",
        "events/log/tests.rs",
        "events/log/tests/append_and_poison.rs",
        "events/log/tests/barrier.rs",
        "events/log/tests/censuses.rs",
        "events/log/tests/fixtures.rs",
        "events/log/tests/sites_and_legacy.rs",
        "events/tests.rs",
        "events/tests/attribution.rs",
        "events/tests/replay_and_state.rs",
        "events/tests/schema.rs",
        "events/tests/wire_and_snapshots.rs",
        "main_tests.rs",
        "main_tests/dispatch_and_containment.rs",
        "main_tests/formatting_and_output.rs",
        "main_tests/help_and_parsing.rs",
        "main_tests/source_guards.rs",
        "review/tests.rs",
        "review/tests/ask_loop.rs",
        "review/tests/cross_adapter.rs",
        "review/tests/efforts.rs",
        "review/tests/planning.rs",
        "review/tests/verdicts_and_prompts.rs",
        "rundir/scratch_tree.rs",
        "rundir/tests.rs",
        "rundir/tests/classification.rs",
        "rundir/tests/locks_and_scratch.rs",
        "rundir/tests/ownership_and_husks.rs",
        "rundir/tests/parked_fork_faults.rs",
        "rundir/tests/publication_and_records.rs",
        "rundir/tests/scenario_harness.rs",
        "runner/container/census/tests.rs",
        "runner/container/census/tests/evidence_and_reachability.rs",
        "runner/container/census/tests/helpers.rs",
        "runner/container/census/tests/ownership_and_barrier.rs",
        "runner/container/census/tests/path_labels.rs",
        "runner/container/census/tests/token_census.rs",
        "runner/container/exec/tests.rs",
        "runner/container/exec/tests/confinement_and_env.rs",
        "runner/container/exec/tests/covered_launch_and_reaper_censuses.rs",
        "runner/container/exec/tests/helpers.rs",
        "runner/container/exec/tests/proc_children.rs",
        "runner/container/exec/tests/proc_stat.rs",
        "runner/container/exec/tests/pure_builders.rs",
        "runner/container/exec/tests/resource_and_gate_censuses.rs",
        "runner/container/exec/tests/source_scan.rs",
        "runner/container/exec/tests/subprocess_guards.rs",
        "runner/container/fake.rs",
        "runner/container/resolve/tests.rs",
        "runner/container/resolve/tests/censuses.rs",
        "runner/container/resolve/tests/helpers.rs",
        "runner/container/resolve/tests/rebuild.rs",
        "runner/container/resolve/tests/resolution.rs",
        "runner/container/tests.rs",
        "runner/container/tests/capabilities.rs",
        "runner/container/tests/capability_codec.rs",
        "runner/container/tests/capability_protocol.rs",
        "runner/container/tests/censuses.rs",
        "runner/container/tests/client.rs",
        "runner/container/tests/fake_runtime.rs",
        "runner/container/tests/funnel_and_intents.rs",
        "runner/container/tests/racing_and_helpers.rs",
        "runner/container/tests/reclaim.rs",
        "runner/contract/tests.rs",
        "runner/contract/tests/censuses.rs",
        "runner/contract/tests/spec.rs",
        "runner/host/tests.rs",
        "runner/host/tests/ambient_job.rs",
        "runner/host/tests/cancellation_and_concurrency.rs",
        "runner/host/tests/containment_points.rs",
        "runner/host/tests/credentials.rs",
        "runner/host/tests/environment_composition.rs",
        "runner/host/tests/probes_and_resolution.rs",
        "runner/host/tests/recorded_graph_and_context.rs",
        "topology/census/tests.rs",
        "topology/census/tests/amendments.rs",
        "topology/census/tests/events.rs",
        "topology/census/tests/exploration.rs",
        "topology/census/tests/family.rs",
        "topology/census/tests/fixtures.rs",
        "topology/census/tests/invariants.rs",
        "topology/census/tests/mutations.rs",
        "topology/census/tests/offers.rs",
        "topology/effects/tests.rs",
        "topology/effects/tests/bijection.rs",
        "topology/effects/tests/inventory.rs",
        "topology/effects/tests/registry.rs",
        "topology/effects/tests/registry/authority.rs",
        "topology/effects/tests/registry/format.rs",
        "topology/effects/tests/registry/oracles.rs",
        "topology/effects/tests/registry/semantics.rs",
        "topology/effects/tests/self_test.rs",
        "topology/events/tests.rs",
        "topology/events/tests/compatibility.rs",
        "topology/events/tests/round_trip.rs",
        "topology/events/tests/validation.rs",
        "topology/events/tests/validation/event_schema.rs",
        "topology/events/tests/validation/mount_encoding.rs",
        "topology/events/tests/validation/publication.rs",
        "topology/events/tests/validation/questions_and_parking.rs",
        "topology/events/tests/validation/run_outcomes.rs",
        "topology/events/tests/validation/runners.rs",
        "topology/fold/tests.rs",
        "topology/fold/tests/amend.rs",
        "topology/fold/tests/attempts.rs",
        "topology/fold/tests/attempts/attempt_starts.rs",
        "topology/fold/tests/attempts/binding_overrides.rs",
        "topology/fold/tests/attempts/candidate_records.rs",
        "topology/fold/tests/attempts/preparation_and_promotion.rs",
        "topology/fold/tests/attempts/settlements_and_closes.rs",
        "topology/fold/tests/decisions.rs",
        "topology/fold/tests/decisions/answers.rs",
        "topology/fold/tests/decisions/eligibility.rs",
        "topology/fold/tests/decisions/merge_rejections.rs",
        "topology/fold/tests/decisions/question_parking.rs",
        "topology/fold/tests/decisions/repair_admission.rs",
        "topology/fold/tests/decisions/run_stops.rs",
        "topology/fold/tests/integration.rs",
        "topology/fold/tests/lineages.rs",
        "topology/fold/tests/lineages/age_ordering.rs",
        "topology/fold/tests/lineages/failures_and_release.rs",
        "topology/fold/tests/lineages/member_answers.rs",
        "topology/fold/tests/lineages/pipeline_and_outcomes.rs",
        "topology/fold/tests/lineages/regions_and_leases.rs",
        "topology/fold/tests/outcome.rs",
        "topology/fold/tests/predicates.rs",
        "topology/fold/tests/questions.rs",
        "topology/fold/tests/replay.rs",
        "topology/fold/tests/replay/hostile_replay.rs",
        "topology/fold/tests/replay/log_round_trip.rs",
        "topology/fold/tests/replay/outcomes.rs",
        "topology/fold/tests/replay/repair_registration.rs",
        "topology/fold/tests/replay/transitions.rs",
        "topology/fold/tests/selection.rs",
        "topology/fold/tests/startup.rs",
        "topology/registry/tests.rs",
        "topology/registry/tests/construction.rs",
        "topology/registry/tests/digest.rs",
        "topology/registry/tests/projections.rs",
        "topology/registry/tests/refusals.rs",
        "topology/registry/tests/reviews.rs",
        "tracker/windows/antigravity/tests.rs",
        "tracker/windows/antigravity/tests/envelopes.rs",
        "tracker/windows/antigravity/tests/fractions_and_resets.rs",
        "tracker/windows/antigravity/tests/gemini_group.rs",
        "tracker/windows/antigravity/tests/third_party_errors.rs",
        "tracker/windows/antigravity/tests/third_party_parsing.rs",
        "tracker/windows/tests.rs",
        "tracker/windows/tests/antigravity_fates_and_windows.rs",
        "tracker/windows/tests/antigravity_requests.rs",
        "tracker/windows/tests/claude_accounts.rs",
        "tracker/windows/tests/claude_requests_and_fates.rs",
        "tracker/windows/tests/codex_requests.rs",
        "tracker/windows/tests/document.rs",
        "tracker/windows/tests/harness.rs",
        "workspace/tests.rs",
        "workspace/tests/commits_and_durability.rs",
        "workspace/tests/filters_and_snapshots.rs",
        "workspace/tests/registry_tears.rs",
        "workspace/tests/replacements_and_census.rs",
        "workspace/tests/selection_scope.rs",
        "workspace_manager/fixture.rs",
        "workspace_manager/fixture/observations.rs",
        "workspace_manager/fixture/parked_protocol.rs",
        "workspace_manager/fixture/paths.rs",
        "workspace_manager/fixture/replacement.rs",
        "workspace_manager/fixture/sampling.rs",
        "workspace_manager/tests.rs",
        "workspace_manager/tests/containment_and_replay.rs",
        "workspace_manager/tests/discovery_and_substitution.rs",
        "workspace_manager/tests/hooks_and_worktree_helpers.rs",
        "workspace_manager/tests/incarnations_and_scrub_helpers.rs",
        "workspace_manager/tests/pinned_store_and_context.rs",
        "workspace_manager/tests/refs_and_intents.rs",
        "workspace_manager/tests/refs_and_intents/intent_durability.rs",
        "workspace_manager/tests/refs_and_intents/ref_updates.rs",
        "workspace_manager/tests/refs_and_intents/root_and_slot_guards.rs",
        "workspace_manager/tests/refs_and_intents/wait_hooks.rs",
        "workspace_manager/tests/refs_and_intents/worktree_repair.rs",
        "workspace_manager/tests/registry_access_and_deadlines.rs",
        "workspace_manager/tests/registry_cycles.rs",
        "workspace_manager/tests/replacement_and_probes.rs",
        "workspace_manager/tests/residue_and_locks.rs",
        "workspace_manager/tests/sampling_commands_and_budgets.rs",
        "workspace_manager/tests/sampling_rungs_and_reports.rs",
        "workspace_manager/tests/snapshots_and_diffs.rs",
        "workspace_manager/tests/staging_and_scrub.rs",
        "workspace_manager/tests/staging_and_scrub/git_environment.rs",
        "workspace_manager/tests/staging_and_scrub/incarnation_recovery.rs",
        "workspace_manager/tests/staging_and_scrub/registry_guards.rs",
        "workspace_manager/tests/staging_and_scrub/repository_paths.rs",
        "workspace_manager/tests/staging_and_scrub/slot_scrub.rs",
        "workspace_manager/tests/staging_and_scrub/staging_and_materialization.rs",
    ];
    let out_of_order = written.windows(2).find(|pair| pair[0] >= pair[1]);
    assert!(
        out_of_order.is_none(),
        "`WHOLE_FILE_TEST_MODULES` is not sorted as written, at {out_of_order:?}. Every \
         comparison against this list sorts what it reads, so an entry appended at the end -- or \
         written twice -- passes all of them, and the argument that slices in different \
         directories insert far apart stops being true without anything failing"
    );
    written.into_iter().map(PathBuf::from).collect()
});
