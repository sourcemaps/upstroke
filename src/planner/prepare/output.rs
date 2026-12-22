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
/// name, the raw text after the last separator, where a colon does not separate.
pub(super) fn typed_name(typed: &Path) -> Result<&OsStr, Refusal> {
    let raw = native_units(typed.as_os_str());
    if holds_state(&raw, cfg!(windows)) {
        return Err(Refusal::ProtectedLocation);
    }
    let last = raw.rsplit(|&unit| separator(unit, cfg!(windows))).next();
    let (Some(name), Some(file_name)) = (last, typed.file_name()) else {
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
    let units = native_units(parent.as_os_str());
    if holds_state(&units, cfg!(windows)) {
        return Err(Refusal::ProtectedLocation);
    }
    let parts = split_parts(&units, cfg!(windows));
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
fn inside(parts: &[&[u16]], state: &Path) -> bool {
    let units = native_units(state.as_os_str());
    let state = split_parts(&units, cfg!(windows));
    state.len() <= parts.len() && state.iter().zip(parts).all(|(a, b)| same(a, b))
}

/// Whether Windows would refuse this name or store it under another: a control character or one
/// of `< > : " | ? *`, a last dot or space, or a device name.
fn windows_refuses(name: &[u16]) -> bool {
    let reserved = |unit: &u16| *unit < 0x20 || "<>:\"|?*".encode_utf16().any(|c| c == *unit);
    if name.iter().any(reserved) || matches!(name.last(), Some(&(DOT | SPACE))) {
        return true;
    }
    let mut stem = name
        .split(|&unit| unit == DOT || unit == COLON)
        .next()
        .unwrap_or(name);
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

fn separator(unit: u16, windows: bool) -> bool {
    unit == SLASH || (windows && unit == BACKSLASH)
}

/// The runs between separators, without the empty ones. With `windows` a colon separates too: a
/// drive or a stream name can stand before or after a part with no separator between.
fn split_parts(raw: &[u16], windows: bool) -> Vec<&[u16]> {
    let split = |&unit: &u16| separator(unit, windows) || (windows && unit == COLON);
    raw.split(split).filter(|part| !part.is_empty()).collect()
}

/// Whether any part that `split_parts` answers is `.upstroke`, in any ASCII case.
fn holds_state(raw: &[u16], windows: bool) -> bool {
    let parts = split_parts(raw, windows);
    parts.iter().any(|part| ascii_eq(part, STATE))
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
    use crate::workspace_manager::fixture::{
        create_dir, link_directory, remove_dir, scratch, write_file,
    };

    /// Steps 1, 3 and 4 as `prepare` runs them, with the test's own state directories.
    fn checked(typed: &Path, states: &[PathBuf]) -> Result<Target, Refusal> {
        let name = typed_name(typed)?;
        target(typed, name, states)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// The path resolved, as the check resolves a parent. The temporary directory can itself be a
    /// link, so every expected parent is built on the scratch tree resolved.
    fn resolved(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).expect("the path resolves")
    }

    /// Asserts that `typed` is accepted, that the parent reported is `parent` and the output
    /// that parent joined to the name, and that nothing is at the output after the check.
    fn accepted(typed: &Path, states: &[PathBuf], parent: &Path) {
        let target = match checked(typed, states) {
            Ok(target) => target,
            Err(refusal) => panic!("{typed:?} is refused: {refusal:?}"),
        };
        let name = typed.file_name().expect("the output has a name");
        assert_eq!(target.parent, parent, "{typed:?}");
        assert_eq!(target.output, parent.join(name), "{typed:?}");
        let after = std::fs::symlink_metadata(&target.output).err();
        let kind = after.map(|error| error.kind());
        assert_eq!(kind, Some(ErrorKind::NotFound), "{typed:?}");
    }

    fn refused(typed: &Path, states: &[PathBuf], refusal: Refusal) {
        let answer = checked(typed, states).err();
        assert_eq!(answer, Some(refusal), "{typed:?}");
    }

    /// A real root at `root` whose `runs` is a link to `store/history`, an ordinary directory: an
    /// output in a run's directory there is refused, and one in a directory beside it is accepted.
    fn runs_behind_a_link(tree: &Path, root: &Path, states: &[PathBuf]) {
        let store = tree.join("store");
        create_dir(&store.join("history").join("01RUN"));
        create_dir(&store.join("notes"));
        create_dir(root);
        link_directory(&store.join("history"), &root.join("runs"));
        let typed = store.join("history").join("01RUN").join("plan.md");
        refused(&typed, states, Refusal::ProtectedLocation);
        let notes = resolved(tree).join("store").join("notes");
        accepted(&store.join("notes").join("plan.md"), states, &notes);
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

    #[test]
    fn windows_prefixes_cannot_hide_a_state_directory() {
        let hidden = [
            r"C:.upstroke\..\draft.md",
            r"c:.UpStroke\plan.md",
            r"\\?\UNC\server\.upstroke\docs",
            r"\\.upstroke\share\docs",
            r"\\?\C:\work\.upstroke",
        ];
        for raw in hidden {
            assert!(holds_state(&wide(raw), true), "{raw}");
        }
        let plain = [
            r"C:draft.md",
            r"\\?\UNC\server\share\docs",
            r"C:.upstroke.md",
        ];
        for raw in plain {
            assert!(!holds_state(&wide(raw), true), "{raw}");
        }
        // Off Windows a backslash and a colon are units of a name.
        let [drive, _, unc, ..] = hidden;
        for raw in [drive, unc] {
            assert!(!holds_state(&wide(raw), false), "{raw}");
        }
        let raw = wide(r"C:\work\\docs");
        let parts = [wide("C"), wide("work"), wide("docs")];
        assert_eq!(split_parts(&raw, true), parts);
        assert_eq!(split_parts(&raw, false), [raw.as_slice()]);
    }

    #[test]
    fn a_new_name_in_an_existing_directory_is_accepted() {
        let tree = scratch("output-new-name");
        let (root, real) = (tree.path(), resolved(tree.path()));
        let (plain, link) = (root.join("plain"), root.join("link"));
        create_dir(&plain);
        link_directory(&plain, &link);
        let (home, project) = (root.join("home").join(STATE), root.join(STATE));
        create_dir(&home.join("runs"));
        create_dir(&project.join("runs"));
        let existing = state_directories(&home, &project);
        let absent = state_directories(&root.join("none"), &root.join("nowhere"));
        for states in [&existing, &absent] {
            for typed in [plain.join("plan.md"), link.join("plan.md")] {
                accepted(&typed, states, &real.join("plain"));
            }
        }

        // The tests run in the checkout's root, which can lie inside a `.upstroke` directory, as
        // the engine's own checkouts do: there the bare name is refused for its place.
        let bare = Path::new("no-such-output-of-the-output-check.md");
        let here = resolved(Path::new("."));
        if here.iter().any(|part| part.eq_ignore_ascii_case(STATE)) {
            refused(bare, &absent, Refusal::ProtectedLocation);
        } else {
            accepted(bare, &absent, &here);
        }
    }

    #[test]
    fn a_relocated_home_state_directory_is_still_refused() {
        let tree = scratch("output-relocated-home");
        let (root, real) = (tree.path(), resolved(tree.path()));
        let moved = root.join("elsewhere").join("kept");
        let below = moved.join("below");
        create_dir(&below);
        create_dir(&root.join("elsewhere").join("beside"));
        create_dir(&root.join("home"));
        let home = root.join("home").join(STATE);
        link_directory(&moved, &home);
        let states = state_directories(&home, &root.join("repo").join(STATE));
        for typed in [moved.join("plan.md"), below.join("plan.md")] {
            refused(&typed, &states, Refusal::ProtectedLocation);
        }
        let typed = root.join("elsewhere").join("beside").join("plan.md");
        let parent = real.join("elsewhere").join("beside");
        accepted(&typed, &states, &parent);
    }

    #[test]
    fn a_link_into_a_state_directory_is_refused() {
        let tree = scratch("output-link-into-state");
        let (root, real) = (tree.path(), resolved(tree.path()));
        let project = root.join("repo").join(STATE);
        create_dir(&project.join("drafts"));
        create_dir(&root.join("repo").join("docs"));
        link_directory(&project, &root.join("notes"));
        link_directory(&project.join("drafts"), &root.join("papers"));
        link_directory(&root.join("repo").join("docs"), &root.join("letters"));
        let states = state_directories(&root.join("home").join(STATE), &project);
        for link in ["notes", "papers"] {
            let typed = root.join(link).join("plan.md");
            refused(&typed, &states, Refusal::ProtectedLocation);
        }
        let docs = real.join("repo").join("docs");
        accepted(&root.join("letters").join("plan.md"), &states, &docs);
    }

    /// The state directories of other projects are on no state list, so only the check of the
    /// resolved parent's parts refuses a link into one.
    #[test]
    fn a_link_into_another_projects_state_directory_is_refused() {
        let tree = scratch("output-link-into-other-state");
        let (root, real) = (tree.path(), resolved(tree.path()));
        let project = root.join("repo").join(STATE);
        let states = state_directories(&root.join("home").join(STATE), &project);
        for state in &states {
            create_dir(state);
        }
        // Each project in a directory of its own, as some file systems ignore case.
        for (dir, state) in [("first", ".upstroke"), ("second", ".UpStroke")] {
            let other = root.join(dir);
            create_dir(&other.join(state).join("drafts"));
            create_dir(&other.join("docs"));
            link_directory(&other.join(state), &other.join("notes"));
            link_directory(&other.join(state).join("drafts"), &other.join("papers"));
            link_directory(&other.join("docs"), &other.join("letters"));
            for link in ["notes", "papers"] {
                let typed = other.join(link).join("plan.md");
                refused(&typed, &states, Refusal::ProtectedLocation);
            }
            let docs = real.join(dir).join("docs");
            accepted(&other.join("letters").join("plan.md"), &states, &docs);
        }
    }

    #[test]
    fn a_relocated_project_state_directory_is_refused() {
        let tree = scratch("output-relocated-project");
        let (root, real) = (tree.path(), resolved(tree.path()));
        let repo = root.join("repo");
        create_dir(&repo.join("kept"));
        create_dir(&repo.join("other"));
        link_directory(&repo.join("kept"), &repo.join(STATE));
        let states = state_directories(&root.join("home").join(STATE), &repo.join(STATE));
        let typed = repo.join("kept").join("plan.md");
        refused(&typed, &states, Refusal::ProtectedLocation);
        let other = real.join("repo").join("other");
        accepted(&repo.join("other").join("plan.md"), &states, &other);
    }

    #[test]
    fn a_home_runs_directory_behind_a_link_is_refused() {
        let tree = scratch("output-home-runs");
        let home = tree.path().join("home").join(STATE);
        let states = state_directories(&home, &tree.path().join("repo").join(STATE));
        runs_behind_a_link(tree.path(), &home, &states);
    }

    #[test]
    fn a_project_runs_directory_behind_a_link_is_refused() {
        let tree = scratch("output-project-runs");
        let project = tree.path().join("repo").join(STATE);
        let states = state_directories(&tree.path().join("home").join(STATE), &project);
        runs_behind_a_link(tree.path(), &project, &states);
    }

    #[test]
    fn the_state_directory_of_a_machine_without_a_home_is_refused() {
        let tree = scratch("output-homeless");
        let temporary = tree.path().join("tmp");
        let root = temporary.join("upstroke");
        create_dir(&root);
        let states = state_directories(&root, &tree.path().join("repo").join(STATE));
        let typed = root.join("plan.md");
        refused(&typed, &states, Refusal::ProtectedLocation);
        let parent = resolved(tree.path()).join("tmp");
        accepted(&temporary.join("plan.md"), &states, &parent);
    }

    #[test]
    fn an_existing_name_and_a_dangling_link_are_refused() {
        let tree = scratch("output-existing");
        let (root, real) = (tree.path(), resolved(tree.path()));
        let out = root.join("out");
        write_file(&out.join("file.md"), b"kept\n");
        create_dir(&out.join("directory.md"));
        create_dir(&root.join("gone"));
        link_directory(&root.join("gone"), &out.join("dangling.md"));
        remove_dir(&root.join("gone"));
        let states = state_directories(&root.join("home"), &root.join("repo"));
        for name in ["file.md", "directory.md", "dangling.md"] {
            refused(&out.join(name), &states, Refusal::OutputExists);
        }
        accepted(&out.join("plan.md"), &states, &real.join("out"));
    }

    #[test]
    fn a_missing_parent_and_a_file_as_parent_are_refused() {
        let tree = scratch("output-parent");
        let (root, real) = (tree.path(), resolved(tree.path()));
        write_file(&root.join("file.md"), b"kept\n");
        let states = state_directories(&root.join("home"), &root.join("repo"));
        for parent in ["missing", "file.md"] {
            let typed = root.join(parent).join("plan.md");
            refused(&typed, &states, Refusal::OutputParent);
        }
        accepted(&root.join("plan.md"), &states, &real);
    }

    #[test]
    fn a_state_directory_that_cannot_be_resolved_refuses_every_output() {
        let tree = scratch("output-unresolved");
        let (root, real) = (tree.path(), resolved(tree.path()));
        let typed = root.join("work").join("plan.md");
        create_dir(&root.join("work"));
        create_dir(&root.join("home"));
        create_dir(&root.join("kept"));
        let home = root.join("home").join(STATE);
        let project = root.join("repo").join(STATE);
        let linked_root = state_directories(&home, &project);
        let linked_runs = state_directories(&root.join("kept"), &project);
        for states in [&linked_root, &linked_runs] {
            accepted(&typed, states, &real.join("work"));
        }

        let gone = root.join("gone");
        for link in [home, root.join("kept").join("runs")] {
            create_dir(&gone);
            link_directory(&gone, &link);
            remove_dir(&gone);
        }
        let kind = ErrorKind::NotFound;
        for states in [&linked_root, &linked_runs] {
            refused(&typed, states, Refusal::StateDirectory(kind));
        }
    }

    #[test]
    fn state_directories_are_compared_without_ascii_case() {
        let tree = scratch("output-state-case");
        let (root, real) = (tree.path(), resolved(tree.path()));
        let state = root.join("Upstroke");
        let other = root.join("uPSTROKE");
        let below = other.join("below");
        create_dir(&state);
        create_dir(&below);
        create_dir(&root.join("Upstrokes"));
        let states = state_directories(&state, &root.join("repo").join(STATE));
        for typed in [other.join("plan.md"), below.join("plan.md")] {
            refused(&typed, &states, Refusal::ProtectedLocation);
        }
        let typed = root.join("Upstrokes").join("plan.md");
        accepted(&typed, &states, &real.join("Upstrokes"));
    }

    #[cfg(unix)]
    #[test]
    fn a_parent_that_cannot_be_searched_is_refused() {
        use crate::workspace_manager::fixture::{ModeRestored, set_mode};

        let tree = scratch("output-unsearchable");
        let locked = tree.path().join("locked");
        create_dir(&locked);
        let states = state_directories(&tree.path().join("home"), &tree.path().join("repo"));
        let typed = locked.join("plan.md");
        {
            let _restored = ModeRestored::of(&locked);
            set_mode(&locked, 0o000);
            if std::fs::read_dir(&locked).is_ok() {
                // This process lists a directory of mode 000: it ignores permission bits, as
                // root does, and so cannot build this case.
                return;
            }
            let unreadable = Refusal::OutputUnreadable(ErrorKind::PermissionDenied);
            refused(&typed, &states, unreadable);
        }
        accepted(&typed, &states, &resolved(tree.path()).join("locked"));
    }

    /// Windows' own spellings and junctions, which only a Windows build can check: verbatim and
    /// UNC paths, names Windows would change, drive-like names, and `..` after a junction.
    #[cfg(windows)]
    mod on_windows {
        use super::*;

        /// The test's own state directories, below its scratch tree; none of them exists.
        fn absent_states(root: &Path) -> [PathBuf; 4] {
            let home = root.join("home").join(STATE);
            state_directories(&home, &root.join("repo").join(STATE))
        }

        /// `name` after `dir` and a backslash, joined as text: `Path::join` answers a name that
        /// holds a drive, such as `C:report.md`, alone, which would lose the directory.
        fn below(dir: &Path, name: &str) -> PathBuf {
            let mut typed = dir.as_os_str().to_os_string();
            typed.push("\\");
            typed.push(name);
            PathBuf::from(typed)
        }

        #[test]
        fn pr495_windows_out_normalization_keeps_an_existing_target_visible() {
            let tree = scratch("output-windows-visible");
            let (root, real) = (tree.path(), resolved(tree.path()));
            write_file(&root.join("kept.md"), b"kept\n");
            let states = absent_states(root);
            for base in [root, real.as_path()] {
                refused(&base.join("kept.md"), &states, Refusal::OutputExists);
                // Names Windows would open as kept.md: a last dot or space, or its data stream.
                for name in ["kept.md.", "kept.md ", "kept.md. ", "kept.md::$DATA"] {
                    refused(&base.join(name), &states, Refusal::OutputName);
                }
                accepted(&base.join("absent.md"), &states, &real);
                for port in ["COM", "LPT"] {
                    for digit in 1..=9 {
                        for name in [format!("{port}{digit}"), format!("{port}{digit}.md")] {
                            refused(&base.join(name), &states, Refusal::OutputName);
                        }
                    }
                    for name in [format!("{port}0"), format!("{port}0.md")] {
                        accepted(&base.join(name), &states, &real);
                    }
                }
            }

            // Step 1 alone, which looks nothing up: a lookup of these would ask the network.
            for state in [".upstroke", ".UPSTROKE"] {
                let spellings = [
                    format!(r"\\{state}\share\plan.md"),
                    format!(r"\\server\{state}\plan.md"),
                    format!(r"\\?\UNC\{state}\share\plan.md"),
                    format!(r"\\?\UNC\server\{state}\plan.md"),
                ];
                for typed in spellings {
                    let refusal = typed_name(Path::new(&typed)).err();
                    assert_eq!(refusal, Some(Refusal::ProtectedLocation), "{typed}");
                }
            }
        }

        #[test]
        fn pr495_windows_out_loses_parent_is_refused_before_any_lookup() {
            let tree = scratch("output-windows-drive-name");
            let (root, real) = (tree.path(), resolved(tree.path()));
            create_dir(&root.join("present"));
            let states = absent_states(root);
            for base in [root, real.as_path()] {
                // Refused for the name before the parent is looked up, whether it exists or not.
                for parent in ["present", "missing"] {
                    for name in ["C:report.md", "c:report.md", "Z:report.md"] {
                        let typed = below(&base.join(parent), name);
                        refused(&typed, &states, Refusal::OutputName);
                    }
                }
                let typed = below(&base.join("present"), "report.md");
                accepted(&typed, &states, &real.join("present"));
            }
        }

        #[test]
        fn windows_dot_dot_after_a_junction_reports_the_directory_windows_uses() {
            let tree = scratch("output-windows-dot-dot");
            let root = tree.path();
            let inner = root.join("far").join("inner");
            create_dir(&inner);
            link_directory(&inner, &root.join("junction"));
            let states = absent_states(root);
            let spelled = root.join("junction").join("..");
            let typed = spelled.join("plan.md");
            // `join` keeps the `..` of an ordinary path, so the check meets it as typed.
            assert!(typed.iter().any(|part| part == ".."), "{typed:?}");
            // `accepted` also asserts that the output is that directory joined to the name.
            accepted(&typed, &states, &resolved(&spelled));
        }

        #[test]
        fn a_windows_junction_into_a_state_directory_is_refused() {
            let tree = scratch("output-windows-junction");
            let (root, real) = (tree.path(), resolved(tree.path()));
            // A per-user root named without a dot, as on a machine without a home, so that only
            // the comparison with the state directories refuses a junction into it.
            let home = root.join("machine").join("upstroke");
            let states = state_directories(&home, &root.join("repo").join(STATE));
            let docs = root.join("repo").join("docs");
            create_dir(&docs);
            let junctions = ["home", "home-runs", "project", "project-runs"];
            for (state, junction) in states.iter().zip(junctions) {
                create_dir(state);
                link_directory(state, &root.join(junction));
                let typed = root.join(junction).join("plan.md");
                refused(&typed, &states, Refusal::ProtectedLocation);
            }
            link_directory(&docs, &root.join("ordinary"));
            let typed = root.join("ordinary").join("plan.md");
            accepted(&typed, &states, &real.join("repo").join("docs"));
        }

        #[test]
        fn a_drive_relative_state_directory_is_refused_as_typed() {
            // Step 1 alone, which looks nothing up.
            for typed in [r"C:.upstroke\..\draft.md", r"C:.UPSTROKE\plan.md"] {
                let refusal = typed_name(Path::new(typed)).err();
                assert_eq!(refusal, Some(Refusal::ProtectedLocation), "{typed}");
            }
            let answer = typed_name(Path::new(r"C:docs\plan.md")).ok();
            assert_eq!(answer, Some(OsStr::new("plan.md")));
        }
    }
}
