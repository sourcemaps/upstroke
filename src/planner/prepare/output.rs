#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::{Refusal, STATE};

const CONFIG: &str = "upstroke.toml";
const SLASH: u16 = b'/' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const DOT: u16 = b'.' as u16;
const SPACE: u16 = b' ' as u16;
const COLON: u16 = b':' as u16;

/// The output that passed the check: the resolved parent, and that parent joined to the name.
#[derive(Debug)]
pub(super) struct Target {
    pub(super) output: PathBuf,
    pub(super) parent: PathBuf,
}

/// Step 1: the path as typed, checked before any file system or environment access. Answers the
/// name, the raw text after the last separator.
pub(super) fn typed_name(typed: &Path) -> Result<&OsStr, Refusal> {
    let raw = native_units(typed.as_os_str());
    let parts: Vec<&[u16]> = raw.split(|&unit| separator(unit)).collect();
    if parts.iter().any(|part| ascii_eq(part, STATE)) {
        return Err(Refusal::ProtectedLocation);
    }
    let (Some(&name), Some(file_name)) = (parts.last(), typed.file_name()) else {
        return Err(Refusal::OutputName);
    };
    let special = ascii_eq(name, ".") || ascii_eq(name, "..") || ascii_eq(name, CONFIG);
    let windows = cfg!(windows) && windows_refuses(name);
    if name.is_empty() || special || native_units(file_name) != name || windows {
        return Err(Refusal::OutputName);
    }
    Ok(file_name)
}

/// Steps 3 and 4: the parent, resolved once, outside every state directory, and nothing at the
/// resolved parent joined to the name.
pub(super) fn target(typed: &Path, name: &OsStr, states: &[PathBuf]) -> Result<Target, Refusal> {
    let typed_parent = match typed.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let Ok(parent) = std::fs::canonicalize(typed_parent) else {
        return Err(Refusal::OutputParent);
    };
    if !parent.is_dir() {
        return Err(Refusal::OutputParent);
    }
    let parts: Vec<Vec<u16>> = parent.iter().map(native_units).collect();
    if parts.iter().any(|part| ascii_eq(part, STATE)) {
        return Err(Refusal::ProtectedLocation);
    }
    for state in states {
        if resolve(state)?.is_some_and(|found| inside(&parts, &found)) {
            return Err(Refusal::ProtectedLocation);
        }
    }
    let output = parent.join(name);
    match std::fs::symlink_metadata(&output) {
        Ok(_) => Err(Refusal::OutputExists),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Target { output, parent }),
        Err(error) => Err(Refusal::OutputUnreadable(error.kind())),
    }
}

/// A state directory resolved once, or `None` when it does not exist.
fn resolve(state: &Path) -> Result<Option<PathBuf>, Refusal> {
    if let Err(error) = std::fs::symlink_metadata(state) {
        return match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Ok(None),
            kind => Err(Refusal::StateDirectory(kind)),
        };
    }
    match std::fs::canonicalize(state) {
        Ok(resolved) => Ok(Some(resolved)),
        Err(error) => Err(Refusal::StateDirectory(error.kind())),
    }
}

/// Whether the parent's first parts are the state directory's parts, ignoring ASCII case.
fn inside(parts: &[Vec<u16>], state: &Path) -> bool {
    let state: Vec<Vec<u16>> = state.iter().map(native_units).collect();
    state.len() <= parts.len() && state.iter().zip(parts).all(|(a, b)| same(a, b))
}

/// Whether Windows would refuse this name or store it under another: a control character or one
/// of `< > : " | ? *`, a last dot or space, or a device name.
fn windows_refuses(name: &[u16]) -> bool {
    let reserved = |unit: &u16| *unit < 0x20 || "<>:\"|?*".encode_utf16().any(|c| c == *unit);
    if name.iter().any(reserved) || matches!(name.last(), Some(&(DOT | SPACE))) {
        return true;
    }
    let end = name.iter().position(|&unit| unit == DOT || unit == COLON);
    let mut stem = &name[..end.unwrap_or(name.len())];
    while let Some((&SPACE, rest)) = stem.split_last() {
        stem = rest;
    }
    device(stem)
}

/// Whether the stem names a device: CON, PRN, AUX, NUL, CONIN$ or CONOUT$, or COM or LPT followed
/// by one of 1 to 9 or by a superscript one, two or three.
fn device(stem: &[u16]) -> bool {
    let named = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    if named.iter().any(|known| ascii_eq(stem, known)) {
        return true;
    }
    let Some((&digit, port)) = stem.split_last() else {
        return false;
    };
    // The digits 1 to 9, then the superscripts two, three and one.
    let numbered = matches!(digit, 0x31..=0x39 | 0xB2 | 0xB3 | 0xB9);
    numbered && (ascii_eq(port, "COM") || ascii_eq(port, "LPT"))
}

fn separator(unit: u16) -> bool {
    unit == SLASH || (cfg!(windows) && unit == BACKSLASH)
}

/// Whether the units spell the ASCII text, ignoring ASCII case.
fn ascii_eq(units: &[u16], text: &str) -> bool {
    same(units, &native_units(OsStr::new(text)))
}

/// Whether two runs of native units are equal, ignoring ASCII case.
fn same(a: &[u16], b: &[u16]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| lower(x) == lower(y))
}

fn lower(unit: u16) -> u16 {
    match u8::try_from(unit) {
        Ok(byte) => u16::from(byte.to_ascii_lowercase()),
        Err(_) => unit,
    }
}

/// The native units of a name: its bytes on Unix.
#[cfg(unix)]
fn native_units(text: &OsStr) -> Vec<u16> {
    use std::os::unix::ffi::OsStrExt;
    text.as_bytes().iter().copied().map(u16::from).collect()
}

/// The native units of a name: its UTF-16 units on Windows.
#[cfg(windows)]
fn native_units(text: &OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.encode_wide().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::prepare::state_directories;

    /// Steps 1, 3 and 4 as `prepare` runs them, with the test's own state directories.
    fn checked(typed: &Path, states: &[PathBuf]) -> Result<Target, Refusal> {
        let name = typed_name(typed)?;
        target(typed, name, states)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn a_typed_name_is_checked_before_any_lookup() {
        let dir = Path::new("no-such-directory-of-the-output-check");
        let states = state_directories(&dir.join("home"), &dir.join(STATE));
        let refused = [
            (PathBuf::new(), Refusal::OutputName),
            (dir.join("plan/"), Refusal::OutputName),
            (dir.join("."), Refusal::OutputName),
            (dir.join(".."), Refusal::OutputName),
            (dir.join("upstroke.toml"), Refusal::OutputName),
            (dir.join("UpStroke.TOML"), Refusal::OutputName),
            (dir.join(".upstroke/plan.md"), Refusal::ProtectedLocation),
            (dir.join(".UpStroke/plan.md"), Refusal::ProtectedLocation),
            (dir.join(".upstroke"), Refusal::ProtectedLocation),
            (dir.join(".UPSTROKE"), Refusal::ProtectedLocation),
        ];
        for (typed, refusal) in refused {
            assert_eq!(checked(&typed, &states).err(), Some(refusal), "{typed:?}");
        }
        for name in ["plan.md", "a/PLAN", "upstroke.toml.md", ".upstroke.md"] {
            let typed = dir.join(name);
            assert_eq!(typed_name(&typed).ok(), typed.file_name(), "{typed:?}");
            let refusal = checked(&typed, &states).err();
            assert_eq!(refusal, Some(Refusal::OutputParent), "{typed:?}");
        }
    }

    #[test]
    fn the_windows_name_rule_refuses_what_windows_would_change() {
        let refused: [&[&str]; 8] = [
            &["a\u{0}b", "a\u{1f}b", "\u{1}"],
            &["a<b", "a>b", "a\"b", "a|b", "a?b", "a*b"],
            &["a:b", "C:report.md", "nul:stream"],
            &["plan.", "plan ", "plan.md.", "plan.md "],
            &["CON", "prn.md", "Aux", "nul.tar", "CONIN$", "conout$.md"],
            &["CON .md", "nul  .txt", "Prn  .x.y"],
            &["COM1", "LPT9", "com5.md", "Lpt1.txt"],
            &["COM\u{b9}", "lpt\u{b2}.md", "LPT\u{b3}"],
        ];
        for name in refused.concat() {
            assert!(windows_refuses(&wide(name)), "{name:?} is accepted");
        }
        let accepted: [&[&str]; 2] = [
            &["COM0", "LPT0", "com0.md", "lpt0.txt", "COM10", "LPT"],
            &["plan.md", "CONSOLE", "a b.md", " plan", "nul-x", ".plan"],
        ];
        for name in accepted.concat() {
            assert!(!windows_refuses(&wide(name)), "{name:?} is refused");
        }
    }
}
