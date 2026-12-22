#![cfg_attr(
    not(test),
    forbid(
        clippy::disallowed_methods,
        clippy::disallowed_types,
        clippy::disallowed_macros
    )
)]

mod allows;
mod blanking;
mod inventory;
mod module_scan;
mod predicate;
mod production;
mod reachable;

pub use allows::{
    GOVERNED_LINTS, GovernedAllow, USED_GOVERNED_LINTS, governed_allows, normalize_lint,
};
use blanking::{char_literal_end, code_bytes_only, literal_end};
pub use inventory::{
    ALLOWLIST_TOML, CLASSIFIED_MODULES, CLIPPY_TOML, EFFECT_SITES_JSON, FUNNEL_MODULES_JSON,
    REGENERATE, RESIDUE_CLASSES_JSON, RESIDUE_HISTOGRAM_JSON, RESIDUE_SYNTHETIC_JSON,
    SEQUENTIAL_RESIDUE_HISTOGRAM_JSON, TOPOLOGY_MODULES, WRAPPERS_TOML, legacy_growth,
    topology_modules_among,
};
use module_scan::is_ident_byte;
#[allow(unused_imports, reason = "pub(crate) re-export used by effects::tests")]
pub(crate) use module_scan::{block_comment_end, is_doc_comment};
#[allow(unused_imports, reason = "pub(crate) re-export used by effects::tests")]
pub(crate) use predicate::{
    Predicate, decide_without_test, entails_test, parse_predicate, with_literal_identity,
};
pub use production::{production_code, production_region};
pub use reachable::{
    OwnerHeader, OwnerScope, externally_reachable_fns, reachable_fn_multiplicity,
    reachable_fn_owners,
};

pub const RUSTC_WHITESPACE: [char; 11] = [
    '\u{0009}', '\u{000A}', '\u{000B}', '\u{000C}', '\u{000D}', '\u{0020}', '\u{0085}', '\u{200E}',
    '\u{200F}', '\u{2028}', '\u{2029}',
];

#[must_use]
pub fn is_rustc_whitespace(character: char) -> bool {
    RUSTC_WHITESPACE.contains(&character)
}

/// `source` with every comment removed and every string literal kept verbatim.
/// Comment newlines survive so line numbers do, while non-newline comment bytes
/// are deleted rather than padded (length preservation is
/// [`blank_comments_and_strings`]'s contract, not this one's).
///
/// ```text
/// in: /*why*/let x = "docker";
/// out: let x = "docker";
/// ```
#[must_use]
pub fn blank_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let mut depth = 1usize;
                i += 2;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        if bytes[i] == b'\n' {
                            out.push(b'\n');
                        }
                        i += 1;
                    }
                }
            }
            b'r' | b'b' if i == 0 || !is_ident_byte(bytes[i - 1]) => match literal_end(bytes, i) {
                Some(end) => {
                    out.extend_from_slice(&bytes[i..end]);
                    i = end;
                }
                None => {
                    out.push(bytes[i]);
                    i += 1;
                }
            },
            b'"' => {
                let end = literal_end(bytes, i).unwrap_or(bytes.len());
                out.extend_from_slice(&bytes[i..end]);
                i = end;
            }
            b'\'' => match char_literal_end(bytes, i) {
                Some(end) => {
                    out.extend_from_slice(&bytes[i..end]);
                    i = end;
                }
                None => {
                    out.push(bytes[i]);
                    i += 1;
                }
            },
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `source` with every comment and string literal replaced by spaces of the same
/// length (newlines preserved) and non-ASCII rustc whitespace written as spaces
/// of its own byte length. Blanking rather than deleting keeps every byte offset
/// and line number exact.
///
/// ```text
/// in: /*why*/let x = "docker";
/// out:        let x =         ;
/// ```
#[must_use]
pub fn blank_comments_and_strings(source: &str) -> String {
    let code = code_bytes_only(source);
    let unread =
        |character: char| is_rustc_whitespace(character) && !character.is_ascii_whitespace();
    if !code.contains(unread) {
        return code;
    }
    let mut spaced = String::with_capacity(code.len());
    for character in code.chars() {
        if unread(character) {
            spaced.extend(std::iter::repeat_n(' ', character.len_utf8()));
        } else {
            spaced.push(character);
        }
    }
    spaced
}

pub const FROZEN_LEGACY_ALLOWLIST: &[&str] = &[
    "src/engine/coordinator.rs",
    "src/engine/resume.rs",
    "src/engine/attempt.rs",
    "src/engine/preflight.rs",
    "src/workspace.rs",
    "src/gates.rs",
    "src/review.rs",
    "src/agent/claude.rs",
    "src/agent/codex.rs",
    "src/agent/copilot.rs",
    "src/agent/bin.rs",
    "src/capacity.rs",
    "src/export.rs",
    "src/main.rs",
    "src/answer.rs",
    "src/config.rs",
    "src/connect.rs",
    "src/route.rs",
    "src/status.rs",
    "src/validate.rs",
    "src/events/mod.rs",
    "src/events/log/premove.rs",
    "src/engine/tests.rs",
    "examples/probe.rs",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DenialFixture {
    pub shape: &'static str,
    pub source: &'static str,
    pub lint: &'static str,
    pub resolves_to: &'static str,
}

pub const DENIAL_FIXTURES: &[DenialFixture] = &[
    DenialFixture {
        shape: "renamed-import",
        source: "use std::fs::write as scribble;\n\
                 pub fn go(p: &str) { let _ = scribble(p, \"x\"); }\n",
        lint: "clippy::disallowed_methods",
        resolves_to: "std::fs::write",
    },
    DenialFixture {
        shape: "re-export",
        source: "pub mod hatch { pub use std::fs::write; }\n\
                 pub fn go(p: &str) { let _ = hatch::write(p, \"x\"); }\n",
        lint: "clippy::disallowed_methods",
        resolves_to: "std::fs::write",
    },
    DenialFixture {
        shape: "function-value",
        source: "pub fn go(p: &str) {\n\
                 \x20   let f = std::fs::write::<&str, &str>;\n\
                 \x20   let _ = f(p, \"x\");\n\
                 }\n",
        lint: "clippy::disallowed_methods",
        resolves_to: "std::fs::write",
    },
    DenialFixture {
        shape: "legacy-wrapper call",
        source: "pub fn go(p: &std::path::Path) {\n\
                 \x20   let _ = upstroke::util::write_text(p, \"x\");\n\
                 }\n",
        lint: "clippy::disallowed_methods",
        resolves_to: "upstroke::util::write_text",
    },
    DenialFixture {
        shape: "method call",
        source: "pub fn go(p: &std::path::Path) -> std::io::Result<()> {\n\
                 \x20   let f = std::fs::File::open(p)?;\n\
                 \x20   f.sync_all()\n\
                 }\n",
        lint: "clippy::disallowed_methods",
        resolves_to: "std::fs::File::sync_all",
    },
    DenialFixture {
        shape: "macro-expanded code",
        source: "pub fn go() { println!(\"escaped\"); }\n",
        lint: "clippy::disallowed_macros",
        resolves_to: "std::println",
    },
    DenialFixture {
        shape: "type",
        source: "pub fn go() { let _ = std::process::Command::new(\"git\"); }\n",
        lint: "clippy::disallowed_types",
        resolves_to: "std::process::Command",
    },
];

pub const DENIAL_CONTROL: &str = "pub fn go(p: &std::path::Path) -> bool {\n\
                                  \x20   let _ = upstroke::util::tail(\"x\", 1);\n\
                                  \x20   p.exists()\n\
                                  }\n";

#[cfg(test)]
pub(crate) mod census_domain {
    pub(crate) use super::inventory::domain::{
        Call, CandidateRefusal, CrateRoots, InventoryRefusal, TestModuleDeclaration,
        candidates_for, contained_in, declaration_cycle, declared_whole_file_test_modules,
        module_directory, production_calls, sole_present, whole_file_test_modules,
    };
    #[expect(unused_imports, reason = "pub(crate) return-type re-export")]
    pub(crate) use super::module_scan::domain::ScannedModules;
    pub(crate) use super::module_scan::domain::{
        ScanRefusal, ScannedDeclaration, ScannedInlineModule, scan_module_declarations,
        scan_modules,
    };
    pub(crate) use super::predicate::domain::literal_token_value;
    #[expect(unused_imports, reason = "pub(crate) return-type re-export")]
    pub(crate) use super::reachable::domain::OutsideInvocation;
    pub(crate) use super::reachable::domain::macro_invocations_outside_function_bodies;
}

#[cfg(test)]
pub(crate) mod lint_levels {
    use std::collections::BTreeSet;

    use super::{
        PREFIXLESS_GROUP_ALIASES, Predicate, RENAMED_TO_A_GOVERNED_LINT, block_comment_end,
        decide_without_test, is_doc_comment, parse_predicate, past_comments_and_whitespace,
        with_literal_identity,
    };

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Resolution {
        pub(crate) level: Option<&'static str>,
        pub(crate) refused_downgrade: bool,
        pub(crate) undecided: bool,
    }

    pub(crate) type World = (Option<&'static str>, bool);

    #[must_use]
    pub(crate) fn file_level_lint_resolution(source: &str, lint: &str) -> Resolution {
        let worlds = file_level_lint_worlds(source, lint);
        let mut agreed = worlds.iter();
        match (agreed.next(), agreed.next()) {
            (Some(&(level, refused_downgrade)), None) => Resolution {
                level,
                refused_downgrade,
                undecided: false,
            },
            _ => Resolution {
                level: None,
                refused_downgrade: false,
                undecided: true,
            },
        }
    }

    struct Statement {
        effect: Effect,
        conditions: Vec<String>,
    }

    #[derive(Clone, Copy)]
    enum Effect {
        Level {
            level: &'static str,
            by_a_group: bool,
            recorded: bool,
        },
        Warnings,
    }

    #[derive(Debug)]
    struct Unreadable;

    enum Named {
        TheLint,
        AGroupOfIt,
        Warnings,
        Other,
        Unknown,
    }

    const GROUPS_NAMING_THE_GOVERNED_LINTS: [&str; 2] = ["all", "style"];

    const LINT_TOOLS_NAMING_NO_GOVERNED_LINT: [&str; 2] = ["rustdoc", "rustc"];

    const MOST_UNDECIDED_PREDICATES: usize = 12;

    #[must_use]
    pub(crate) fn file_level_lint_worlds(source: &str, lint: &str) -> BTreeSet<World> {
        let mut worlds = BTreeSet::new();
        let Some(statements) = lint_statements_in_the_prologue(source, lint) else {
            return worlds;
        };
        let variables: Vec<&str> = statements
            .iter()
            .flat_map(|statement| statement.conditions.iter().map(String::as_str))
            .collect::<BTreeSet<&str>>()
            .into_iter()
            .collect();
        if variables.len() > MOST_UNDECIDED_PREDICATES {
            return worlds;
        }
        for assignment in 0_u64..(1_u64 << variables.len()) {
            let holds = |condition: &String| {
                variables
                    .iter()
                    .position(|variable| *variable == condition.as_str())
                    .is_some_and(|index| assignment & (1_u64 << index) != 0)
            };
            let applied = statements
                .iter()
                .filter(|statement| statement.conditions.iter().all(holds));
            let Some(world) = replay(applied) else {
                return BTreeSet::new();
            };
            worlds.insert(world);
        }
        worlds
    }

    fn replay<'a>(statements: impl Iterator<Item = &'a Statement>) -> Option<World> {
        let mut level = None;
        let mut forbidden_by_a_group = false;
        let mut unrecorded = false;
        let mut refused_downgrade = false;
        let mut warnings_stated = false;
        for statement in statements {
            let Effect::Level {
                level: stated,
                by_a_group,
                recorded,
            } = statement.effect
            else {
                warnings_stated = true;
                continue;
            };
            if level == Some("forbid") {
                match stated {
                    "deny" => {}
                    "forbid" => forbidden_by_a_group = by_a_group,
                    _ if forbidden_by_a_group => {
                        level = Some(stated);
                        forbidden_by_a_group = false;
                        unrecorded = stated != "warn" && !recorded;
                    }
                    _ => refused_downgrade = true,
                }
            } else {
                level = Some(stated);
                forbidden_by_a_group = stated == "forbid" && by_a_group;
                unrecorded = matches!(stated, "allow" | "expect") && !recorded;
            }
        }
        if unrecorded || (warnings_stated && matches!(level, None | Some("warn"))) {
            return None;
        }
        let level = if forbidden_by_a_group && level == Some("forbid") {
            Some("deny")
        } else {
            level
        };
        Some((level, refused_downgrade))
    }

    fn lint_statements_in_the_prologue(source: &str, lint: &str) -> Option<Vec<Statement>> {
        let blanked = super::blank_comments_and_strings(source);
        let bytes = source.as_bytes();
        let mut statements = Vec::new();
        let mut at = prologue_start(source);
        loop {
            at = past_inner_doc_comments(source, at);
            if bytes.get(at) != Some(&b'#') {
                break;
            }
            let bang = past_comments_and_whitespace(source, at + 1, false);
            if bytes.get(bang) != Some(&b'!') {
                break;
            }
            let open = past_comments_and_whitespace(source, bang + 1, false);
            if bytes.get(open) != Some(&b'[') {
                return None;
            }
            let close = super::matching(blanked.as_bytes(), open, b'[', b']')?;
            let attribute =
                with_literal_identity(source.get(open + 1..close)?, blanked.get(open + 1..close)?)?;
            let recorded = recorded_by_the_placement_census(source.get(at..=close)?, lint);
            for applied in applied_attributes(attribute.trim()) {
                let stated = stated_effects(applied.text, lint, recorded);
                if stated.as_ref().is_ok_and(Vec::is_empty) {
                    continue;
                }
                let mut conditions = Vec::new();
                let mut in_the_production_build = true;
                for predicate in &applied.under {
                    let Ok(predicate) = predicate else {
                        return None;
                    };
                    match decide_without_test(predicate) {
                        Some(true) => {}
                        Some(false) => in_the_production_build = false,
                        None => conditions.push(predicate.render()),
                    }
                }
                if !in_the_production_build {
                    continue;
                }
                for effect in stated.ok()? {
                    statements.push(Statement {
                        effect,
                        conditions: conditions.clone(),
                    });
                }
            }
            at = close + 1;
        }
        (!an_inner_attribute_follows(source, at)).then_some(statements)
    }

    fn prologue_start(source: &str) -> usize {
        let start = if source.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        if !source
            .get(start..)
            .is_some_and(|rest| rest.starts_with("#!"))
        {
            return start;
        }
        let next = past_comments_and_whitespace(source, start + 2, false);
        if source.as_bytes().get(next) == Some(&b'[') {
            return start;
        }
        source
            .get(start..)
            .and_then(|rest| rest.find('\n'))
            .map_or(source.len(), |line| start + line)
    }

    fn past_inner_doc_comments(source: &str, from: usize) -> usize {
        let bytes = source.as_bytes();
        let mut at = past_comments_and_whitespace(source, from, false);
        while is_doc_comment(bytes, at) && bytes.get(at + 2) == Some(&b'!') {
            at = if bytes.get(at + 1) == Some(&b'*') {
                block_comment_end(bytes, at)
            } else {
                source
                    .get(at..)
                    .and_then(|rest| rest.find('\n'))
                    .map_or(source.len(), |line| at + line)
            };
            at = past_comments_and_whitespace(source, at, false);
        }
        at
    }

    fn an_inner_attribute_follows(source: &str, from: usize) -> bool {
        let bytes = source.as_bytes();
        let hash = past_comments_and_whitespace(source, from, true);
        let bang = past_comments_and_whitespace(source, hash + 1, true);
        let open = past_comments_and_whitespace(source, bang + 1, true);
        bytes.get(hash) == Some(&b'#')
            && bytes.get(bang) == Some(&b'!')
            && bytes.get(open) == Some(&b'[')
    }

    fn recorded_by_the_placement_census(attribute: &str, lint: &str) -> bool {
        let governed = lint.rsplit("::").next().unwrap_or(lint);
        super::governed_allows(attribute)
            .iter()
            .flat_map(|allow| allow.lints.iter())
            .any(|named| {
                named == governed || GROUPS_NAMING_THE_GOVERNED_LINTS.contains(&named.as_str())
            })
    }

    fn stated_effects(
        attribute: &str,
        lint: &str,
        recorded: bool,
    ) -> Result<Vec<Effect>, Unreadable> {
        const LEVELS: [&str; 5] = ["allow", "expect", "warn", "deny", "forbid"];
        let (name_end, name) = attribute_name_token(attribute);
        if attribute
            .get(name_end..)
            .is_some_and(|rest| rest.trim_start().starts_with("::"))
        {
            return Err(Unreadable);
        }
        let Some(level) = LEVELS.into_iter().find(|level| *level == name) else {
            return Ok(Vec::new());
        };
        let list = attribute_arguments(attribute).ok_or(Unreadable)?;
        let mut effects = Vec::new();
        let mut reasoned = false;
        for entry in top_level_arguments(list) {
            let entry = entry.trim();
            if entry.is_empty() {
                continue;
            }
            if reasoned {
                return Err(Unreadable);
            }
            if is_a_reason(entry) {
                reasoned = true;
                continue;
            }
            let path = lint_path(entry).ok_or(Unreadable)?;
            match what_a_lint_path_names(&path, lint) {
                Named::TheLint => effects.push(Effect::Level {
                    level,
                    by_a_group: false,
                    recorded,
                }),
                Named::AGroupOfIt => effects.push(Effect::Level {
                    level,
                    by_a_group: true,
                    recorded,
                }),
                Named::Warnings => effects.push(Effect::Warnings),
                Named::Other => {}
                Named::Unknown => return Err(Unreadable),
            }
        }
        Ok(effects)
    }

    fn is_a_reason(entry: &str) -> bool {
        entry
            .strip_prefix("r#")
            .unwrap_or(entry)
            .strip_prefix("reason")
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix('='))
            .is_some_and(|value| super::census_domain::literal_token_value(value.trim()).is_some())
    }

    fn lint_path(entry: &str) -> Option<Vec<&str>> {
        let mut segments = Vec::new();
        let mut rest = entry;
        loop {
            let (length, name) = attribute_name_token(rest);
            if name.is_empty() {
                return None;
            }
            segments.push(name);
            rest = rest.get(length..)?.trim_start();
            if rest.is_empty() {
                return Some(segments);
            }
            rest = rest.strip_prefix("::")?.trim_start();
        }
    }

    fn what_a_lint_path_names(path: &[&str], lint: &str) -> Named {
        let governed = lint.rsplit("::").next().unwrap_or(lint);
        let renamed = |old: &str| RENAMED_TO_A_GOVERNED_LINT.contains(&(old, governed));
        match path {
            ["clippy", name] if *name == governed || renamed(name) => Named::TheLint,
            ["clippy", name] if GROUPS_NAMING_THE_GOVERNED_LINTS.contains(name) => {
                Named::AGroupOfIt
            }
            ["clippy", _] => Named::Other,
            [tool, _] if LINT_TOOLS_NAMING_NO_GOVERNED_LINT.contains(tool) => Named::Other,
            ["warnings"] => Named::Warnings,
            [name] if *name == governed => Named::TheLint,
            [name]
                if GROUPS_NAMING_THE_GOVERNED_LINTS.contains(name)
                    || PREFIXLESS_GROUP_ALIASES.contains(name) =>
            {
                Named::AGroupOfIt
            }
            [_] => Named::Other,
            _ => Named::Unknown,
        }
    }

    pub(crate) struct Applied<'a> {
        pub(crate) text: &'a str,
        pub(crate) under: Vec<Result<Predicate, String>>,
    }

    #[must_use]
    pub(crate) fn applied_attributes(attribute: &str) -> Vec<Applied<'_>> {
        let mut into = Vec::new();
        applied_under(attribute, &mut Vec::new(), &mut into);
        into
    }

    fn applied_under<'a>(
        attribute: &'a str,
        under: &mut Vec<Result<Predicate, String>>,
        into: &mut Vec<Applied<'a>>,
    ) {
        if attribute_name(attribute) != "cfg_attr" {
            into.push(Applied {
                text: attribute,
                under: under.clone(),
            });
            return;
        }
        let Some(body) = attribute_arguments(attribute) else {
            return;
        };
        let mut arguments = top_level_arguments(body).into_iter();
        under.push(parse_predicate(arguments.next().unwrap_or_default().trim()));
        for argument in arguments {
            applied_under(argument.trim(), under, into);
        }
        under.pop();
    }

    #[must_use]
    pub(crate) fn attribute_name(attribute: &str) -> &str {
        attribute_name_token(attribute).1
    }

    fn attribute_name_token(attribute: &str) -> (usize, &str) {
        let is_identifier = |character: char| character.is_alphanumeric() || character == '_';
        let from = if attribute
            .strip_prefix("r#")
            .is_some_and(|rest| rest.starts_with(is_identifier))
        {
            2
        } else {
            0
        };
        let rest = attribute.get(from..).unwrap_or_default();
        let length = rest
            .find(|character: char| !is_identifier(character))
            .unwrap_or(rest.len());
        (from + length, rest.get(..length).unwrap_or_default())
    }

    #[must_use]
    pub(crate) fn attribute_arguments(attribute: &str) -> Option<&str> {
        attribute
            .get(attribute_name_token(attribute).0..)
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix('('))
            .and_then(|body| body.strip_suffix(')'))
    }

    #[must_use]
    pub(crate) fn top_level_arguments(body: &str) -> Vec<&str> {
        let mut parts = Vec::new();
        let mut depth = 0_usize;
        let mut quoted = false;
        let mut from = 0;
        for (at, byte) in body.bytes().enumerate() {
            match byte {
                b'"' => quoted = !quoted,
                b'(' | b'[' | b'{' if !quoted => depth += 1,
                b')' | b']' | b'}' if !quoted => depth = depth.saturating_sub(1),
                b',' if !quoted && depth == 0 => {
                    parts.push(body.get(from..at).unwrap_or_default());
                    from = at + 1;
                }
                _ => {}
            }
        }
        parts.push(body.get(from..).unwrap_or_default());
        parts
    }

    #[must_use]
    pub(crate) fn leading_inner_attributes(source: &str) -> &str {
        let blanked = super::blank_comments_and_strings(source);
        let bytes = blanked.as_bytes();
        let mut end = 0;
        while let Some(close) =
            super::attribute_open(source, bytes, super::past_whitespace(bytes, end))
                .filter(|(inner, _)| *inner)
                .and_then(|(_, open)| super::matching(bytes, open, b'[', b']'))
        {
            end = close + 1;
        }
        source.get(..end).unwrap_or_default()
    }

    #[must_use]
    pub(crate) fn file_level_lint_state(source: &str, lint: &str) -> Option<&'static str> {
        file_level_lint_resolution(source, lint).level
    }
}

#[cfg(test)]
use allows::{PREFIXLESS_GROUP_ALIASES, RENAMED_TO_A_GOVERNED_LINT};
#[cfg(test)]
use module_scan::{attribute_open, matching, past_comments_and_whitespace, past_whitespace};
#[cfg(test)]
use production::{
    configured_item_end, gate_predicate, next_test_only_attribute, past_outer_attributes,
};
#[cfg(test)]
use reachable::declared_fns;

#[cfg(test)]
pub(crate) mod tests;
