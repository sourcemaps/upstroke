#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::super::ci_model::{self, CI_TARGETS};
use super::super::scanned_sources;
use super::{ancestor_module_files, is_whole_file_test_module, module_directory};
use crate::effects::lint_levels::{
    Applied, applied_attributes, attribute_arguments, attribute_name, top_level_arguments,
};
use crate::effects::{
    Predicate, USED_GOVERNED_LINTS, blank_comments_and_strings, governed_allows, normalize_lint,
    parse_predicate, with_literal_identity,
};

struct ReadAttribute {
    start: usize,
    end: usize,
    inner: bool,
    stack: usize,
    name: String,
    text: Option<String>,
}

fn attributes_in_stacks(source: &str, blanked: &str) -> Vec<ReadAttribute> {
    let bytes = blanked.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    let mut stack = 0;
    let mut previous: Option<(usize, bool)> = None;
    while let Some(byte) = bytes.get(at) {
        if *byte != b'#' {
            at += 1;
            continue;
        }
        let bang = skip_whitespace(bytes, at + 1);
        let inner = bytes.get(bang) == Some(&b'!');
        let open = if inner {
            skip_whitespace(bytes, bang + 1)
        } else {
            bang
        };
        if bytes.get(open) != Some(&b'[') {
            at += 1;
            continue;
        }
        let Some(close) = crate::effects::matching(bytes, open, b'[', b']') else {
            break;
        };
        let contiguous = previous.is_some_and(|(end, was_inner)| {
            was_inner == inner
                && blanked
                    .get(end..at)
                    .is_some_and(|gap| gap.bytes().all(|byte| byte.is_ascii_whitespace()))
        });
        if !contiguous {
            stack += 1;
        }
        let shape = blanked.get(open + 1..close).unwrap_or_default();
        found.push(ReadAttribute {
            start: at,
            end: close + 1,
            inner,
            stack,
            name: attribute_name(shape.trim()).to_owned(),
            text: source
                .get(open + 1..close)
                .and_then(|raw| with_literal_identity(raw, shape)),
        });
        previous = Some((close + 1, inner));
        at = close + 1;
    }
    found
}

fn skip_whitespace(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

struct Gate {
    from: usize,
    to: usize,
    predicate: Option<Predicate>,
}

fn under_every_predicate(under: Vec<Result<Predicate, String>>) -> Option<Vec<Predicate>> {
    under.into_iter().collect::<Result<Vec<_>, _>>().ok()
}

fn generated_gates(attribute: &ReadAttribute) -> Vec<Option<Predicate>> {
    if !matches!(attribute.name.as_str(), "cfg" | "cfg_attr") {
        return Vec::new();
    }
    let Some(text) = &attribute.text else {
        return vec![None];
    };
    applied_attributes(text.trim())
        .into_iter()
        .filter(|applied| attribute_name(applied.text) == "cfg")
        .map(|Applied { text, under }| {
            let gate = parse_predicate(attribute_arguments(text).unwrap_or_default()).ok()?;
            let under = under_every_predicate(under)?;
            Some(if under.is_empty() {
                gate
            } else {
                Predicate::Any(vec![Predicate::Not(Box::new(Predicate::All(under))), gate])
            })
        })
        .collect()
}

fn brace_blocks(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut open = Vec::new();
    let mut blocks = Vec::new();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'{' => open.push(at),
            b'}' => blocks.extend(open.pop().map(|from| (from, at))),
            _ => {}
        }
    }
    blocks
}

fn gates_in_the_file(blanked: &str, attributes: &[ReadAttribute]) -> Vec<Gate> {
    let bytes = blanked.as_bytes();
    let blocks = brace_blocks(bytes);
    let mut gates = Vec::new();
    for attribute in attributes {
        let predicates = generated_gates(attribute);
        if predicates.is_empty() {
            continue;
        }
        let (from, to) = if attribute.inner {
            blocks
                .iter()
                .filter(|(open, close)| *open < attribute.start && attribute.start < *close)
                .min_by_key(|(open, close)| close - open)
                .map_or((0, bytes.len()), |(open, close)| (*open, close + 1))
        } else {
            let stack = attributes
                .iter()
                .filter(|other| !other.inner && other.stack == attribute.stack);
            let first = stack
                .clone()
                .map(|other| other.start)
                .min()
                .unwrap_or(attribute.start);
            let last = stack.map(|other| other.end).max().unwrap_or(attribute.end);
            let item = skip_whitespace(bytes, last);
            (
                first,
                crate::effects::configured_item_end(bytes, item).max(last),
            )
        };
        gates.extend(predicates.into_iter().map(|predicate| Gate {
            from,
            to,
            predicate,
        }));
    }
    gates
}

fn governed_lints_allowed_by(applied: &str) -> Vec<&'static str> {
    if !matches!(attribute_name(applied), "allow" | "expect") {
        return Vec::new();
    }
    attribute_arguments(applied).map_or_else(Vec::new, |list| {
        top_level_arguments(list)
            .into_iter()
            .filter_map(normalize_lint)
            .collect()
    })
}

fn allowance_applies_in_a_production_build(
    at: usize,
    under: Vec<Result<Predicate, String>>,
    gates: &[Gate],
) -> bool {
    let Some(mut conjuncts) = under_every_predicate(under) else {
        return false;
    };
    for gate in gates
        .iter()
        .filter(|gate| (gate.from..gate.to).contains(&at))
    {
        let Some(predicate) = &gate.predicate else {
            return false;
        };
        conjuncts.push(predicate.clone());
    }
    some_production_build_satisfies(&Predicate::All(conjuncts))
}

fn some_production_build_satisfies(predicate: &Predicate) -> bool {
    CI_TARGETS
        .iter()
        .any(|target| holds_in_the_production_build(predicate, target) == Some(true))
}

fn holds_in_the_production_build(
    predicate: &Predicate,
    target: &ci_model::CiTarget,
) -> Option<bool> {
    match predicate {
        Predicate::Test => Some(false),
        Predicate::Other(written) => atom_in_the_production_build(written, target),
        Predicate::Not(inner) => holds_in_the_production_build(inner, target).map(|value| !value),
        Predicate::All(parts) => {
            let mut decided = Some(true);
            for part in parts {
                match holds_in_the_production_build(part, target) {
                    Some(false) => return Some(false),
                    Some(true) => {}
                    None => decided = None,
                }
            }
            decided
        }
        Predicate::Any(parts) => {
            let mut decided = Some(false);
            for part in parts {
                match holds_in_the_production_build(part, target) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => decided = None,
                }
            }
            decided
        }
    }
}

fn atom_in_the_production_build(written: &str, target: &ci_model::CiTarget) -> Option<bool> {
    let Some((key, value)) = written.split_once('=') else {
        let flag = written.trim();
        return CI_TARGETS
            .iter()
            .any(|each| each.flags.contains(&flag))
            .then(|| target.flags.contains(&flag));
    };
    let key = key.trim();
    let value = crate::effects::census_domain::literal_token_value(value.trim())?;
    CI_TARGETS
        .iter()
        .all(|each| each.keys.iter().any(|(name, _)| *name == key))
        .then(|| {
            target
                .keys
                .iter()
                .any(|(name, set)| *name == key && *set == value)
        })
}

fn governed_allows_in_the_production_build(source: &str) -> BTreeSet<&'static str> {
    let blanked = blank_comments_and_strings(source);
    let attributes = attributes_in_stacks(source, &blanked);
    let gates = gates_in_the_file(&blanked, &attributes);
    let mut allowed = BTreeSet::new();
    for attribute in &attributes {
        let Some(text) = &attribute.text else {
            continue;
        };
        let recorded: BTreeSet<String> = governed_allows(
            source
                .get(attribute.start..attribute.end)
                .unwrap_or_default(),
        )
        .into_iter()
        .flat_map(|allow| allow.lints)
        .collect();
        for Applied { text, under } in applied_attributes(text.trim()) {
            let lints: Vec<&'static str> = governed_lints_allowed_by(text)
                .into_iter()
                .filter(|lint| recorded.contains(*lint))
                .collect();
            if !lints.is_empty()
                && allowance_applies_in_a_production_build(attribute.start, under, &gates)
            {
                allowed.extend(lints);
            }
        }
    }
    allowed
}

pub(in crate::effects::tests) fn denies_the_production_build_could_forbid(
    sources: &[(String, String)],
    is_test_module: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let by_path: BTreeMap<String, String> = sources.iter().cloned().collect();
    let test_code = |path: &str| {
        is_test_module(path)
            || ancestor_module_files(path, &by_path)
                .iter()
                .any(|ancestor| is_test_module(ancestor))
    };
    let allowed: Vec<(&Path, BTreeSet<&'static str>)> = sources
        .iter()
        .filter(|(path, _)| !test_code(path))
        .map(|(path, source)| {
            (
                Path::new(path),
                governed_allows_in_the_production_build(source),
            )
        })
        .filter(|(_, lints)| !lints.is_empty())
        .collect();
    let mut named = Vec::new();
    for (path, source) in sources {
        if test_code(path) {
            continue;
        }
        let file = Path::new(path);
        let below = module_directory(file);
        for lint in USED_GOVERNED_LINTS {
            if crate::effects::lint_levels::file_level_lint_state(source, lint) != Some("deny") {
                continue;
            }
            let Some(bare) = normalize_lint(lint) else {
                continue;
            };
            let excused = allowed.iter().any(|(other, lints)| {
                (*other == file || other.starts_with(&below)) && lints.contains(bare)
            });
            if !excused {
                named.push(format!(
                    "{path}: `{lint}` is `deny` at file level, and every allowance of it in the \
                     file or in a module file below it sits in test code, so \
                     `#![cfg_attr(not(test), forbid({lint}))]` compiles in the production build \
                     and would make an inner `allow` there E0453 instead of a level an attribute \
                     can reopen"
                ));
            }
        }
    }
    named
}

pub(in crate::effects::tests) fn no_deny_of_a_governed_lint_is_excused_by_test_code_alone() {
    let sources = scanned_sources();
    let denying = sources
        .iter()
        .filter(|(_, source)| {
            USED_GOVERNED_LINTS.iter().any(|lint| {
                crate::effects::lint_levels::file_level_lint_state(source, lint) == Some("deny")
            })
        })
        .count();
    assert!(
        denying > 0,
        "no scanned file denies a governed lint at file level, so this census is measuring \
         nothing"
    );
    let named = denies_the_production_build_could_forbid(&sources, &is_whole_file_test_module);
    assert!(
        named.is_empty(),
        "{} file-level `deny` fence(s) of a governed lint could be `forbid` in the production \
         build: in each, the production region compiles under a `deny` that an inner `allow` the \
         placement scan does not read -- macro-written, or spelled apart -- lowers, the shape \
         #318's first review executed a write through in src/agent/bin.rs and #318 then executed \
         in src/runner/container/census.rs, exec.rs and resolve.rs and under src/engine/mod.rs \
         before fencing all five. Write `#![cfg_attr(not(test), forbid(..))]` for the lint -- the \
         test-only allowance below still compiles, because the lib test target carries no forbid \
         -- or `forbid` where nothing below allows it at all. The pairs:\n{named:#?}",
        named.len()
    );
}
