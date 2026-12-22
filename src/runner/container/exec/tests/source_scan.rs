#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
#[cfg(unix)]
use std::path::{Path, PathBuf};

#[cfg(unix)]
pub(super) const UNARMED_LAUNCHERS: &[&str] = &["launch", "create_container", "start_container"];

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Naming {
    Call,
    Value,
    Import,
    Alias,
    Reexport,
    Field,
    MacroArgument,
}

#[cfg(unix)]
fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(unix)]
pub(super) fn identifier_occurrences(code: &str, name: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    code.match_indices(name)
        .map(|(at, _)| at)
        .filter(|at| {
            let before = at.checked_sub(1).and_then(|index| bytes.get(index));
            let after = bytes.get(at + name.len());
            !before.is_some_and(|byte| is_identifier_byte(*byte))
                && !after.is_some_and(|byte| is_identifier_byte(*byte))
        })
        .collect()
}

#[cfg(unix)]
fn ends_with_word(text: &str, word: &str) -> bool {
    text.strip_suffix(word).is_some_and(|before| {
        !before
            .as_bytes()
            .last()
            .is_some_and(|byte| is_identifier_byte(*byte))
    })
}

#[cfg(unix)]
fn declaration_starts_at(code: &str, at: usize) -> bool {
    let head = code[..at].trim_end();
    head.is_empty()
        || head.ends_with([';', '{', '}', ']'])
        || ends_with_word(head, "pub")
        || head.ends_with(')')
}

#[cfg(unix)]
fn use_declaration_of(code: &str, at: usize) -> Option<usize> {
    identifier_occurrences(&code[..at], "use")
        .into_iter()
        .rev()
        .find(|start| !code[*start..at].contains(';') && declaration_starts_at(code, *start))
}

#[cfg(unix)]
fn is_public(code: &str, use_at: usize) -> bool {
    let head = code[..use_at].trim_end();
    if ends_with_word(head, "pub") {
        return true;
    }
    head.strip_suffix(')')
        .and_then(|inside| inside.rfind('(').map(|open| &inside[..open]))
        .is_some_and(|before| ends_with_word(before.trim_end(), "pub"))
}

#[cfg(unix)]
fn macro_arguments(code: &str) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut spans = Vec::new();
    for (bang, _) in code.match_indices('!') {
        let named = bang
            .checked_sub(1)
            .and_then(|index| bytes.get(index))
            .is_some_and(|byte| is_identifier_byte(*byte));
        let rest = &code[bang + 1..];
        let open = bang + 1 + (rest.len() - rest.trim_start().len());
        if !named || !matches!(bytes.get(open), Some(b'(' | b'[' | b'{')) {
            continue;
        }
        let mut depth = 0_usize;
        for (offset, byte) in bytes.iter().enumerate().skip(open) {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        spans.push((open, offset));
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    spans
}

#[cfg(unix)]
fn inside_a_macro_argument(spans: &[(usize, usize)], at: usize) -> bool {
    spans.iter().any(|(open, close)| *open < at && at < *close)
}

#[cfg(unix)]
pub(super) fn namings(code: &str, name: &str) -> Vec<(Naming, usize)> {
    let macros = macro_arguments(code);
    let mut found = Vec::new();
    for at in identifier_occurrences(code, name) {
        if inside_a_macro_argument(&macros, at) {
            found.push((Naming::MacroArgument, at));
            continue;
        }
        let before = code[..at].trim_end();
        let after = code[at + name.len()..].trim_start();
        if ends_with_word(before, "fn") || before.ends_with('.') {
            continue;
        }
        let kind = match use_declaration_of(code, at) {
            Some(use_at) if is_public(code, use_at) => Naming::Reexport,
            Some(_) if ends_with_word(after.split_whitespace().next().unwrap_or(""), "as") => {
                Naming::Alias
            }
            Some(_) => Naming::Import,
            None if after.starts_with('(') => Naming::Call,
            None if after.starts_with(':') && !after.starts_with("::") => Naming::Field,
            None => Naming::Value,
        };
        found.push((kind, at));
    }
    found
}

#[cfg(unix)]
pub(super) fn primitive_namings(code: &str, name: &str) -> Vec<(String, usize)> {
    let macros = macro_arguments(code);
    let mut found = Vec::new();
    for at in identifier_occurrences(code, name) {
        let before = code[..at].trim_end();
        let after = code[at + name.len()..].trim_start();
        let in_a_macro = inside_a_macro_argument(&macros, at);
        if !in_a_macro && ends_with_word(before, "fn") {
            continue;
        }
        if !in_a_macro && after.starts_with("::") && !after.starts_with("::<") {
            continue;
        }
        let called = after.starts_with('(');
        let pathed = before.ends_with("::");
        let colon = after.starts_with(':') && !after.starts_with("::");
        if !(in_a_macro || colon || called || pathed || use_declaration_of(code, at).is_some()) {
            continue;
        }
        let argument = after
            .strip_prefix('(')
            .and_then(|arguments| arguments.split(')').next())
            .map(str::trim);
        if !in_a_macro && called && matches!(argument, Some("true" | "false")) {
            continue;
        }
        let separator = if before.ends_with("::") {
            "::"
        } else if before.ends_with('.') {
            "."
        } else {
            ""
        };
        let path = &before[..before.len() - separator.len()];
        let receiver = if separator.is_empty() {
            ""
        } else {
            let start = path
                .rfind(|character: char| !(character.is_alphanumeric() || character == '_'))
                .map_or(0, |end| end + 1);
            &path[start..]
        };
        let next = after.chars().next().map(String::from).unwrap_or_default();
        let spelled = format!("{receiver}{separator}{name}{next}");
        found.push((
            if in_a_macro {
                format!("{spelled} in a macro argument")
            } else {
                spelled
            },
            at,
        ));
    }
    found
}

#[cfg(unix)]
fn stated_disallowed_methods(source: &str) -> Option<bool> {
    let blanked = crate::effects::blank_comments(source);
    let mut rest = blanked.trim_start();
    let mut allowed = false;
    let mut guarded = false;
    while let Some(after) = rest.strip_prefix("#![") {
        let mut depth = 1_usize;
        let mut end = None;
        for (offset, character) in after.char_indices() {
            match character {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            break;
        };
        let attribute: String = after[..end].split_whitespace().collect();
        rest = after[end + 1..].trim_start();
        if !attribute.contains("clippy::disallowed_methods") {
            continue;
        }
        let (applies, level) = match attribute.strip_prefix("cfg_attr(") {
            Some(conditional) if conditional.starts_with("test,") => continue,
            Some(conditional) => match conditional.strip_prefix("not(test),") {
                Some(level) => (true, level.to_owned()),
                None => (false, conditional.to_owned()),
            },
            None => (true, attribute.clone()),
        };
        if level.starts_with("allow(") {
            allowed = true;
        } else if applies {
            guarded = true;
        }
    }
    if allowed {
        Some(false)
    } else if guarded {
        Some(true)
    } else {
        None
    }
}

#[cfg(unix)]
fn parent_module(src: &Path, module: &Path) -> Option<PathBuf> {
    let relative = module.strip_prefix(src).ok()?;
    let mut segments: Vec<String> = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    if segments.last().is_some_and(|last| last == "mod.rs") {
        segments.pop();
    } else if let Some(last) = segments.last_mut() {
        *last = last.trim_end_matches(".rs").to_owned();
    }
    if segments == ["lib"] || segments == ["main"] {
        return None;
    }
    segments.pop();
    if segments.is_empty() {
        return Some(src.join("lib.rs"));
    }
    let parent = segments.join("/");
    let found = [
        src.join(format!("{parent}.rs")),
        src.join(&parent).join("mod.rs"),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file());
    assert!(
        found.is_some(),
        "the parent module of {} is neither {parent}.rs nor {parent}/mod.rs, so its lint level \
         cannot be read",
        module.display()
    );
    found
}

#[cfg(unix)]
pub(super) fn clippy_refuses_the_primitives_in(src: &Path, file: &Path) -> bool {
    let mut module = Some(file.to_path_buf());
    while let Some(current) = module {
        let source = std::fs::read_to_string(&current).expect("a module source");
        if let Some(guarded) = stated_disallowed_methods(&source) {
            return guarded;
        }
        module = parent_module(src, &current);
    }
    true
}

#[cfg(unix)]
pub(super) fn enclosing_fn(code: &str, at: usize) -> Option<String> {
    let bytes = code.as_bytes();
    identifier_occurrences(code, "fn")
        .into_iter()
        .filter(|start| *start < at)
        .rev()
        .find_map(|start| {
            let name = code[start + 2..].trim_start();
            let end = name
                .find(|character: char| !(character.is_alphanumeric() || character == '_'))
                .unwrap_or(name.len());
            if end == 0 {
                return None;
            }
            let open = start + code[start..].find('{')?;
            let mut depth = 0_usize;
            let mut close = None;
            for (offset, byte) in bytes.iter().enumerate().skip(open) {
                match byte {
                    b'{' => depth += 1,
                    b'}' => {
                        depth = depth.checked_sub(1)?;
                        if depth == 0 {
                            close = Some(offset);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            (open < at && close.is_some_and(|close| at < close)).then(|| name[..end].to_owned())
        })
}

#[cfg(unix)]
pub(super) fn the_naming_reader_names_an_alias_a_function_value_and_a_re_export_of_an_unarmed_launcher()
 {
    let snippet = "\
use super::launch as start_uncovered;
pub use super::create_container as create_uncovered;
pub(crate) use super::start_container;
use super::{mount_git_view, start_container, write_intent};
use super::*;
fn bypass(hooks: &mut dyn ContainerHooks) {
    let uncovered = super::start_container;
    uncovered(hooks);
    launch(hooks, runtime, view, plan);
    crate::runner::container::create_container(hooks);
}
fn launch(&self, plan: &InvocationPlan) {
    self.launch(hooks);
    let spec = &plan.launch.spec;
    let built = InvocationPlan { launch: spec.clone() };
}
";
    let mut read: Vec<(&str, Naming, usize)> = Vec::new();
    for name in UNARMED_LAUNCHERS {
        for (kind, at) in namings(snippet, name) {
            read.push((name, kind, snippet[..at].lines().count()));
        }
    }
    read.sort();
    let mut expected = vec![
        ("launch", Naming::Alias, 1),
        ("create_container", Naming::Reexport, 2),
        ("start_container", Naming::Reexport, 3),
        ("start_container", Naming::Import, 4),
        ("start_container", Naming::Value, 7),
        ("launch", Naming::Call, 9),
        ("create_container", Naming::Call, 10),
        ("launch", Naming::Field, 15),
    ];
    expected.sort();
    assert_eq!(
        read, expected,
        "the reader names every alias, re-export, import, function value, call and field \
         initializer of an unarmed launcher, and no definition, method call or field access"
    );
    assert_eq!(
        enclosing_fn(
            snippet,
            snippet.find("launch(hooks, runtime").expect("the call")
        ),
        Some("bypass".to_owned())
    );
}

#[cfg(unix)]
pub(super) fn the_naming_reader_names_a_launcher_inside_a_macro_argument_whatever_follows_it() {
    let snippet = "\
macro_rules! uncovered_delegate {
    ($function:ident: $($argument:expr),* $(,)?) => {
        super::$function($($argument),*)
    };
}
pub fn delta_uncovered(hooks: &mut dyn ContainerHooks, plan: &LaunchPlan) -> bool {
    uncovered_delegate!(launch: hooks, runtime, view, plan).is_ok()
}
fn braces(hooks: &mut dyn ContainerHooks) {
    uncovered_delegate! { start_container: hooks, site, runtime, intent };
    spliced![plan.launch, hooks];
    let unchanged = a != (b);
}
struct InvocationPlan {
    launch: LaunchPlan,
}
";
    let mut read: Vec<(&str, Naming, usize)> = Vec::new();
    for name in UNARMED_LAUNCHERS {
        for (kind, at) in namings(snippet, name) {
            read.push((name, kind, snippet[..at].lines().count()));
        }
    }
    read.sort();
    let mut expected = vec![
        ("launch", Naming::MacroArgument, 7),
        ("start_container", Naming::MacroArgument, 10),
        ("launch", Naming::MacroArgument, 11),
        ("launch", Naming::Field, 15),
    ];
    expected.sort();
    assert_eq!(
        read, expected,
        "a macro can splice any identifier of its argument anywhere, so the reader names every \
         occurrence of an unarmed launcher inside a macro's delimiters -- `name:`, `.name` and \
         all -- and a field declaration outside one; `!=` opens no macro"
    );
    assert_eq!(
        enclosing_fn(
            snippet,
            snippet.find("launch: hooks").expect("the macro argument")
        ),
        Some("delta_uncovered".to_owned())
    );

    let primitives = "\
fn plant(runtime: &dyn ContainerRuntime) {
    delegate!(start: runtime, \"probe\");
    let options = OpenOptions::new().create(true);
}
struct Span {
    start: usize,
}
";
    let mut spelled: Vec<String> = ["create", "start"]
        .into_iter()
        .flat_map(|name| primitive_namings(primitives, name))
        .map(|(spelled, _)| spelled)
        .collect();
    spelled.sort();
    assert_eq!(
        spelled,
        ["start:", "start: in a macro argument"],
        "the primitives' reader names a `create` or `start` inside a macro argument and a field \
         named after one, and still passes over `OpenOptions::create(true)`"
    );
}

#[cfg(unix)]
pub(super) fn block_end(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (offset, byte) in code.as_bytes().iter().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}
