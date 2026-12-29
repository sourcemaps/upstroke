//! The Git environment every upstroke process runs under, R5 schema-4 start
//! refusals for ambient repository-wide variables and linked registries, and
//! the engine's fixed Git switches and environment bindings.
//!
//! Read-only environment and symlink validation, configuration, and
//! byte-parsing helpers; zero governed effects, filesystem mutations, or
//! subprocess spawns.

// **This child states its own lint level and inherits nothing.** A Rust lint
// level is scoped by the module tree rather than by the file, so an out-of-line
// child of `src/workspace_manager.rs` inherits that file's inner
// `#![allow(clippy::disallowed_methods, disallowed_types, disallowed_macros)]`
// unless it says otherwise -- `PR6-LANEF-004`. Nothing here reaches a governed
// primitive, so all three are forbidden and this module takes no
// `effects/allowlist.toml` row.
#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use crate::error::UpstrokeError;

use super::containment::strip_verbatim;
use super::refusal::{NotAbsolute, Refusal};

mod configured_hooks;
pub(crate) use self::configured_hooks::{configuration_names_filter, configured_hook_switches};

/// The environment pair that makes Git read the objects the repository holds.
///
/// `git replace A B` installs `refs/replace/A`, and from then on Git reads `B`
/// wherever `A` is named while `rev-parse` still prints `A`. An exact snapshot
/// is defined against the objects the repository holds and never against that
/// rewriting (`design/15_design_event_log_resume_run_layout.md`, "What an exact
/// snapshot is exact against"), so this pair is set on every child that runs
/// Git over one: the manager's own commands
/// ([`WorkspaceManager::command`](super::WorkspaceManager::command)),
/// the manager's read-only reads ([`read_only_git`](super::read_only_git), which
/// [`read_only_git_ok`](super::read_only_git_ok)
/// is the only other way to reach), and every role process either runner spawns
/// (`HostEnvironment::compose`, `ContainerEnvironment::compose`), which clear
/// the ambient environment and so would otherwise drop it.
///
/// **The v0.1 path sets it too**, though it has no exact snapshot:
/// `src/workspace.rs` is frozen (`effects/allowlist.toml`'s `[[legacy]]` row,
/// `invariants_preserved[1]`), amended once so that its one Git-child builder
/// sets this pair (`LEGACY-WORKSPACE-READS-REPLACEMENT-OBJECTS`), and its
/// conductor's runner reads the same recorded graph rather than judging a
/// tree its own producer never wrote -- `crate::runner::host::ObjectGraph`.
///
/// It is one constant rather than a literal at each site that sets it, so that
/// the key and the value cannot be separated and a new spawn site names the
/// fact rather than restating it.
pub const NO_REPLACEMENT_OBJECTS: (&str, &str) = ("GIT_NO_REPLACE_OBJECTS", "1");

/// The four variables that select one work tree's Git context -- its
/// administrative directory, its work tree and its index. A Git child the
/// engine runs in a work tree it made goes without them, and so does a role
/// started in one: they belong to the checkout the coordinator was started
/// in, where they keep the meaning they had there. Without them, Git takes
/// the work tree's administrative directory and index from the `.git` file
/// `git worktree add` wrote at its top. The other repository-wide names stay,
/// because the work tree was made under them; [`COMMON_DIR`] stays as
/// [`keeps_common_dir`] says.
pub(crate) const WORK_TREE_SELECTORS: [&str; 4] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    INDEX_SELECTOR,
];

/// The variable that names the repository's common directory.
pub(crate) const COMMON_DIR: &str = "GIT_COMMON_DIR";

/// The [`COMMON_DIR`] a Git child is started with, as the code that composes
/// the child's environment reports it: this manager's builder for its own
/// children ([`WorkspaceManager::composed_common_dir`](super::WorkspaceManager::composed_common_dir)), and a runner for the
/// process it starts for a request (`Runner::composed_common_dir`). Closure
/// 1's check reads it as the guarded child's Git context
/// ([`registration_whole`](super::registration_whole)).
///
/// It reports what the child is started with. It is not a claim about every
/// Git command a process runs later, whose own code can change its
/// environment or its directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposedCommonDir {
    /// No usable report: the composer reports nothing (a runner that keeps
    /// `Runner`'s default, the container runner and the test runners among
    /// them), or it could not compose the environment. It does not say that
    /// the child has no [`COMMON_DIR`]. The check keeps its original rule.
    Unknown,
    /// The child is started without [`COMMON_DIR`], so its Git takes the
    /// common directory from the registration's own `commondir`. The check
    /// keeps its original rule, which is that one.
    Absent,
    /// The child is started with [`COMMON_DIR`] set to this value, exactly as
    /// composed, relative or absolute.
    Present(OsString),
}

/// Whether an inherited [`COMMON_DIR`] of this value reaches a Git child the
/// engine runs in a work tree it made, or a role started in one, as it is.
///
/// An absolute path does: Git takes it as the common directory exactly as the
/// started checkout did, from any directory, before the `commondir` file
/// `git worktree add` wrote in the work tree's administrative directory. That
/// file holds `../..`, which Git resolves against the real path of the
/// administrative directory, so a `worktrees` directory that is a symbolic
/// link into another repository would make it that repository's. Any other
/// value names a path from the directory of the process that reads it, which
/// in a work tree the engine made is not the started checkout. Such a process
/// is given instead the absolute path the value names at the started
/// checkout -- the checkout's directory joined with the value, or the common
/// directory the host runner holds -- so that it addresses the started
/// checkout's common directory whatever its own record names. Absolute is the
/// platform's rule, [`Path::is_absolute`].
pub(crate) fn keeps_common_dir(value: &OsStr) -> bool {
    Path::new(value).is_absolute()
}

/// The one selector `git worktree add` hands on to the checkout it runs in the
/// work tree it is creating: it replaces `GIT_DIR` and `GIT_WORK_TREE` for that
/// child and nothing else. A `git worktree` command run from the started
/// checkout therefore goes without it.
pub(crate) const INDEX_SELECTOR: &str = "GIT_INDEX_FILE";

// ---------------------------------------------------------------------------
// R5: the two schema-4 start refusals
// ---------------------------------------------------------------------------

/// The six repository-wide names whose value is one path, each of which a
/// schema-4 run refuses unless it is absolute
/// ([`refuse_relative_repository_wide_names`]).
pub(crate) const REPOSITORY_WIDE_PATHS: [&str; 6] = [
    "GIT_OBJECT_DIRECTORY",
    "GIT_SHALLOW_FILE",
    "GIT_GRAFT_FILE",
    "GIT_CONFIG",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
];

/// The repository-wide name whose value is a list of paths, each entry of
/// which a schema-4 run refuses unless it is absolute
/// ([`refuse_relative_repository_wide_names`]).
pub(crate) const ALTERNATE_OBJECT_DIRECTORIES: &str = "GIT_ALTERNATE_OBJECT_DIRECTORIES";

/// Git's `PATH_SEP`, which separates [`ALTERNATE_OBJECT_DIRECTORIES`]'s
/// entries: `;` in Git for Windows (`compat/mingw.h:47` at
/// `v2.53.0.windows.1`), and `:` wherever the platform header defines none
/// (`git-compat-util.h:207-209`).
#[cfg(windows)]
pub(super) const ALTERNATES_SEPARATOR: u8 = b';';

/// See the Windows half: `:` everywhere else.
#[cfg(not(windows))]
pub(super) const ALTERNATES_SEPARATOR: u8 = b':';

/// R-C-RELSTORE's start refusal: [`Refusal::RelativeRepositoryWideName`] when
/// the coordinator's own inherited environment holds, for one of
/// [`REPOSITORY_WIDE_PATHS`], a value that is not an absolute path, or an
/// [`ALTERNATE_OBJECT_DIRECTORIES`] entry that is not one.
///
/// The owner adopted it on 2026-10-15 (`adopted.ENV.choices[3]`): "A schema-4
/// (topology) run, and its resume, refuses before it makes or reuses any slot
/// when the coordinator's inherited environment holds, for
/// `GIT_OBJECT_DIRECTORY`, `GIT_SHALLOW_FILE`, `GIT_GRAFT_FILE`, `GIT_CONFIG`,
/// `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM`, a value that is not an absolute
/// path by the platform's rule, or a `GIT_ALTERNATE_OBJECT_DIRECTORIES` entry
/// that is not, split and unquoted exactly as Git splits and unquotes that list;
/// a value the check cannot classify exactly is refused." Git resolves each of
/// them from the directory of the process that reads it, and a Git child the
/// engine runs in a work tree it made, or a role started in one, keeps them, so
/// a relative value that is right at the started checkout names something else
/// there, or nothing.
///
/// It reads exactly these seven names, starts no process and writes nothing.
/// [`COMMON_DIR`] is not among them: a relative one is given its meaning at the
/// started checkout instead ([`keeps_common_dir`]). Absolute is the rule
/// `keeps_common_dir` applies, [`Path::is_absolute`], so on Windows a
/// drive-relative `C:x` and a root-relative `\x` refuse while `C:\x` and a UNC
/// path do not. An empty value is not an absolute path, and refuses: Git takes
/// each of the six as set when it is set and empty (`getenv`, then
/// `getenv_safe`, `xstrdup_or_null` or `if (shallow_file)`, at v2.41.0 and
/// v2.55.0), though what it then does with the empty value differs -- an empty
/// `GIT_SHALLOW_FILE` means "no shallow file" (`shallow.c`'s
/// `is_repository_shallow`), and an empty `GIT_CONFIG_GLOBAL` or
/// `GIT_CONFIG_SYSTEM` names a file no `access` finds. An empty alternates list
/// has no entry, and Git links none (`if (!alt || !*alt) return;`).
///
/// `prelock::check` runs it as its first statement, and
/// [`WorkspaceManager::derive`](super::WorkspaceManager::derive) runs it again before its first Git child, so a
/// fresh schema-4 run refuses in its pre-lock checks, and every path that makes
/// or reuses a slot, a resume's included, refuses before it does.
///
/// # Errors
///
/// [`Refusal::RelativeRepositoryWideName`], naming the first of the seven
/// whose value refuses.
pub(crate) fn refuse_relative_repository_wide_names() -> Result<(), Refusal> {
    refuse_relative_repository_wide_values(
        REPOSITORY_WIDE_PATHS.map(|name| (name, std::env::var_os(name))),
        std::env::var_os(ALTERNATE_OBJECT_DIRECTORIES).as_deref(),
    )
}

/// [`refuse_relative_repository_wide_names`] over values given rather than
/// read: each of [`REPOSITORY_WIDE_PATHS`] with what it holds, and what
/// [`ALTERNATE_OBJECT_DIRECTORIES`] holds.
pub(super) fn refuse_relative_repository_wide_values(
    paths: [(&'static str, Option<OsString>); 6],
    alternates: Option<&OsStr>,
) -> Result<(), Refusal> {
    for (name, value) in paths {
        if let Some(why) = value.as_deref().and_then(not_an_absolute_path) {
            return Err(Refusal::RelativeRepositoryWideName { name, why });
        }
    }
    match alternates.and_then(not_absolute_alternates) {
        Some(why) => Err(Refusal::RelativeRepositoryWideName {
            name: ALTERNATE_OBJECT_DIRECTORIES,
            why,
        }),
        None => Ok(()),
    }
}

/// `value`, unless it is an absolute path by the platform's rule.
fn not_an_absolute_path(value: &OsStr) -> Option<NotAbsolute> {
    if Path::new(value).is_absolute() {
        None
    } else {
        Some(NotAbsolute::Value(value.to_owned()))
    }
}

/// The first entry of an alternates list that refuses it: one that is not an
/// absolute path, or one this check cannot classify exactly.
///
/// The list is split and unquoted by [`alternate_entries`], over the bytes the
/// platform holds the value as: on Unix the bytes Git reads, and on Windows
/// WTF-8, in which every byte that spells a separator, a quote, a backslash or
/// a comment's `#` is that ASCII character itself.
pub(super) fn not_absolute_alternates(list: &OsStr) -> Option<NotAbsolute> {
    alternate_entries(list.as_encoded_bytes(), ALTERNATES_SEPARATOR)
        .into_iter()
        .find_map(not_an_absolute_entry)
}

/// A decoded alternates entry, unless it is an absolute path.
///
/// Two entries cannot be classified exactly, and refuse. One holding a NUL
/// byte, which only an octal escape decodes to: Git reads the entry as a C
/// string, as far as that byte (`strbuf_realpath` over `pathbuf.buf`), so the
/// path it resolves is not the one written. And, on Windows, one that is not
/// Unicode once decoded: Git for Windows converts the path it holds to UTF-16
/// in a way this check does not reproduce.
fn not_an_absolute_entry(entry: Vec<u8>) -> Option<NotAbsolute> {
    if entry.contains(&0) {
        return Some(NotAbsolute::Unclassified(
            "its unquoting decodes a NUL byte, and Git reads the entry only as far as that byte",
        ));
    }
    match entry_path(entry) {
        Some(path) if Path::new(&path).is_absolute() => None,
        Some(path) => Some(NotAbsolute::Entry(path)),
        None => Some(NotAbsolute::Unclassified(
            "it is not Unicode once unquoted, and Git for Windows converts such a path in a way \
             this check does not reproduce",
        )),
    }
}

/// A decoded entry's bytes as the path they spell: on Unix, any bytes.
#[cfg(unix)]
fn entry_path(bytes: Vec<u8>) -> Option<OsString> {
    use std::os::unix::ffi::OsStringExt as _;

    Some(OsString::from_vec(bytes))
}

/// See the Unix half: elsewhere, only bytes that are UTF-8.
#[cfg(not(unix))]
fn entry_path(bytes: Vec<u8>) -> Option<OsString> {
    String::from_utf8(bytes).ok().map(OsString::from)
}

/// The entries of an alternates list that decode non-empty, decoded exactly as
/// Git decodes them: `parse_alt_odb_entry` and `link_alt_odb_entries`
/// (`object-file.c` at v2.41.0 and v2.43.0), and `parse_alternates` (`odb.c`
/// at v2.55.0 and at Git for Windows' v2.53.0.windows.1), whose loops are one
/// rule.
///
/// At an entry's first byte, `#` starts a comment that runs to the next
/// separator and contributes no path; `"` starts a C-style quoted path, which
/// [`unquote_c_style`] decodes, and a quoted path whose quoting is broken is
/// read as written instead; anything else is a path running to the next
/// separator, byte for byte. Git then steps past one more byte when one is
/// left -- the separator, or, after a closing quote, whatever byte follows it
/// -- and skips an entry that decoded empty. So `"/a":/b` is two absolute
/// entries, `"/a"/b` is `/a` and the relative `b`, and `"/a:/b` is the relative
/// `"/a` and then `/b`. An entry Git takes is resolved from the process's
/// directory when it is not absolute: the list carries no base of its own
/// (`relative_base` is `NULL` for it).
pub(super) fn alternate_entries(list: &[u8], separator: u8) -> Vec<Vec<u8>> {
    let mut entries = Vec::new();
    let mut rest = list;
    while let Some(&first) = rest.first() {
        let quoted = if first == b'"' {
            unquote_c_style(rest)
        } else {
            None
        };
        let (entry, end) = quoted.unwrap_or_else(|| {
            let end = rest
                .iter()
                .position(|&byte| byte == separator)
                .unwrap_or(rest.len());
            let entry = if first == b'#' {
                Vec::new()
            } else {
                rest.get(..end).unwrap_or_default().to_vec()
            };
            (entry, end)
        });
        rest = rest.get(end..).unwrap_or_default();
        rest = rest.get(1..).unwrap_or_default();
        if !entry.is_empty() {
            entries.push(entry);
        }
    }
    entries
}

/// Git's `unquote_c_style` (`quote.c`, byte-identical at v2.41.0, v2.43.0,
/// v2.55.0 and Git for Windows' v2.53.0.windows.1) over `quoted`, which starts
/// with its opening quote: the bytes it decodes and how many bytes it consumed
/// through the closing quote, or `None` where Git's returns an error.
///
/// A quoted path runs to its closing quote across any separator. Its escapes
/// are `\a`, `\b`, `\f`, `\n`, `\r`, `\t`, `\v`, `\\`, `\"`, and exactly three
/// octal digits of which the first is `0` to `3`; any other escape, and a quote
/// the value never closes, is an error.
fn unquote_c_style(quoted: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut decoded = Vec::new();
    let mut at = 1;
    loop {
        let byte = *quoted.get(at)?;
        at += 1;
        match byte {
            b'"' => return Some((decoded, at)),
            b'\\' => {
                let escape = *quoted.get(at)?;
                at += 1;
                decoded.push(match escape {
                    b'a' => 0x07,
                    b'b' => 0x08,
                    b'f' => 0x0c,
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'v' => 0x0b,
                    b'\\' | b'"' => escape,
                    b'0'..=b'3' => {
                        let middle = octal_digit(*quoted.get(at)?)?;
                        let low = octal_digit(*quoted.get(at + 1)?)?;
                        at += 2;
                        ((escape - b'0') << 6) | (middle << 3) | low
                    }
                    _ => return None,
                });
            }
            other => decoded.push(other),
        }
    }
}

/// The value of an octal digit, or `None` for any other byte.
fn octal_digit(byte: u8) -> Option<u8> {
    byte.checked_sub(b'0').filter(|digit| *digit < 8)
}

/// R-C-REGISTRY part 1's start refusal: [`Refusal::LinkedWorktreesRegistry`]
/// when `common_git_dir`, the run's canonical common directory, holds a
/// `worktrees` entry whose canonical path's parent is not `common_git_dir`, and
/// `inherits_common_dir` is false.
///
/// The owner adopted it on 2026-10-15 (`adopted.ENV.choices[4]`): "A schema-4
/// (topology) run, and its resume, refuses before it makes or reuses any slot
/// when the run's common directory holds a `worktrees` entry whose canonical
/// path's parent is not the canonical common directory, and the coordinator
/// inherits no `GIT_COMMON_DIR`. That is the condition under which the `../..`
/// record Git writes for a new work tree names another directory." Git resolves
/// that record against the real path of the work tree's administrative
/// directory, as [`keeps_common_dir`] records, so the record names the parent
/// of the canonical `worktrees`.
///
/// An inherited [`COMMON_DIR`] counts whatever its value, an empty one
/// included: Git takes a set variable as set (`get_common_dir`, `setup.c`) and
/// prefers it to the record for objects and configuration. That case is part
/// 2's, accepted by name rather than refused. An absent entry is not refused,
/// since Git makes it a directory, and neither is a link whose target is
/// still a direct child of the common directory. A link inside the common
/// directory whose target's parent is elsewhere is refused, and so is a chain
/// of links, which `canonicalize` follows to its end.
///
/// It starts no process and writes nothing; what precedes it in
/// [`WorkspaceManager::derive`](super::WorkspaceManager::derive) is the manager's one read-only
/// `git rev-parse --git-common-dir`, which finds `common_git_dir`.
///
/// # Errors
///
/// [`Refusal::LinkedWorktreesRegistry`], naming the entry and its target; and
/// [`UpstrokeError::Io`] when an entry is there and cannot be read or resolved,
/// a link whose target is gone among them, because a path the filesystem never
/// resolved shows nothing about which directory its record names.
pub(super) fn refuse_linked_registry(
    common_git_dir: &Path,
    inherits_common_dir: bool,
) -> Result<(), UpstrokeError> {
    if inherits_common_dir {
        return Ok(());
    }
    let entry = common_git_dir.join("worktrees");
    match fs::symlink_metadata(&entry) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: entry,
                source,
            });
        }
    }
    let target = match fs::canonicalize(&entry) {
        Ok(target) => strip_verbatim(target),
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: entry,
                source,
            });
        }
    };
    if target.parent() == Some(common_git_dir) {
        return Ok(());
    }
    Err(Refusal::LinkedWorktreesRegistry { entry, target }.into())
}

/// The root of every run's ref namespace: a run's refs live under
/// `refs/upstroke/runs/<run-id>/`, and the engine writes nothing else there.
///
/// Spelled once, here, because two readers depend on it being one spelling:
/// the engine's ref naming (`engine::topology::candidate` re-exports it) and
/// [`WorkspaceManager::reclaim_own_ref_lock`](super::WorkspaceManager::reclaim_own_ref_lock), which reclaims a Git lock file
/// only under the run's own namespace.
pub const RUN_REF_ROOT: &str = "refs/upstroke/runs";

/// The command-scope configuration every Git child the manager starts runs
/// under, in both of its builders ([`WorkspaceManager::command`](super::WorkspaceManager::command) and
/// [`read_only_git`](super::read_only_git)), one list so that the two cannot drift (the follow-up C
/// record, §2.2 and §5.2-§5.3; `DESIGN.md` §15, "Engine Git children"):
///
/// - `maintenance.auto=false` and `gc.auto=0`: no Git process an engine
///   command starts runs automatic maintenance, whose `gc` prunes worktrees and
///   can detach from the command (executed in a partial clone, 2.43 and 2.55);
/// - `gc.autoDetach=false` and `maintenance.autoDetach=false`: maintenance
///   reached despite both runs attached, inside the command;
/// - `rerere.enabled=false`: no engine cherry-pick reads or writes the
///   repository's shared `rr-cache` or the worktree's `MERGE_RR`, so a
///   resolution recorded at some other time, by the user or by a dead
///   incarnation's pick, is never replayed into a slot, and a pick records
///   nothing there for another to replay (`rerere.c`'s `setup_rerere` returns
///   before either is opened when rerere is disabled);
/// - `worktree.useRelativePaths=false`: an engine add never upgrades the
///   repository's format in the common config, which Git 2.48 and later do for
///   a first add under the user's `worktree.useRelativePaths=true`, and which
///   Gits older than 2.48 then refuse; older Gits ignore the key;
/// - `core.fsync=committed,reference`: tells Git to sync the objects and refs
///   an engine command writes before it returns, and so before any event the
///   engine appends after it. Git's own default syncs neither a ref nor,
///   outside Windows, a loose object (`ENGINE-GIT-WRITES-NOT-DURABLE`).
/// - `core.unsetEnvVars=PERL5LIB`: Git for Windows takes the variables this
///   setting lists out of its environment before it starts its first program.
///   A user's list can name `GIT_CONFIG_PARAMETERS`, which carries every switch
///   here, or a variable of [`ENGINE_GIT_ENVIRONMENT`]. The last value read
///   replaces the list, and `PERL5LIB` is Git for Windows' own default. An
///   empty value would take nothing out. Git on other systems ignores the key.
/// - `fetch.bundleURI=` (empty, which is off): a Git that does not know
///   `GIT_NO_LAZY_FETCH` still starts a `git fetch` for a missing object, and
///   that reads a user's value before it asks for a transport.
///
/// Command scope outranks every configuration file, and Git hands each value
/// to every Git child through `GIT_CONFIG_PARAMETERS`.
pub(super) const ENGINE_GIT_SWITCHES: [&str; 18] = [
    "-c",
    "maintenance.auto=false",
    "-c",
    "gc.auto=0",
    "-c",
    "gc.autoDetach=false",
    "-c",
    "maintenance.autoDetach=false",
    "-c",
    "rerere.enabled=false",
    "-c",
    "worktree.useRelativePaths=false",
    "-c",
    "core.fsync=committed,reference",
    "-c",
    "core.unsetEnvVars=PERL5LIB",
    "-c",
    "fetch.bundleURI=",
];

/// The `-c` switches that keep the hooks Git's configuration names from
/// running, one for each event a command of the engine can reach. Git 2.54 and
/// later take hooks from the configuration (`hook.<name>.command`,
/// `hook.<name>.event`), and `core.hooksPath` has no say over those.
///
/// From Git 2.55 on, `hook.<event>.enabled=false` switches every configured
/// hook of that event off, whatever its name. Git 2.54 takes the setting and
/// does nothing with it, so there a hook is off by its name alone
/// ([`configured_program_switches`](super::configured_program_switches)), and
/// one whose name the engine did not read still runs: a hook that is
/// configured between the read of the names and the command, and a hook that
/// only the configuration of a worktree names while `git worktree add` is
/// making that worktree. Before 2.54 Git runs no configured hook and reads
/// these keys like any other. Measured on Git 2.43.0, 2.54.0 and 2.55.0.
pub(super) const HOOK_EVENTS_SWITCHED_OFF: [&str; 10] = [
    "-c",
    "hook.post-checkout.enabled=false",
    "-c",
    "hook.post-index-change.enabled=false",
    "-c",
    "hook.reference-transaction.enabled=false",
    "-c",
    "hook.prepare-commit-msg.enabled=false",
    "-c",
    "hook.post-commit.enabled=false",
];

/// The variables by which Git for Windows starts a program that the
/// environment names: `GIT_ASK_YESNO`, which it asks when it cannot delete or
/// rename a file, and `GIT_STRACE_COMMANDS`, which puts `strace.exe` around
/// every program it starts. The first can be a script a task has changed. No
/// Git child of the engine is given them. Where Git would ask, it then takes
/// "no", because the engine gives it no terminal, and the command fails as it
/// does for anybody who never set the variable. Git on other systems reads
/// neither.
pub(crate) const PROGRAM_VARIABLES: [&str; 2] = ["GIT_ASK_YESNO", "GIT_STRACE_COMMANDS"];

/// The environment bindings every Git child the manager starts is given, in
/// both builders, after [`NO_REPLACEMENT_OBJECTS`] (the follow-up C record,
/// §2.2):
///
/// - `GIT_NO_LAZY_FETCH=1`: Git never fetches a missing object from a partial
///   clone's promisor remote, the path by which an engine command reached
///   automatic maintenance;
/// - `GIT_ALLOW_PROTOCOL=` (empty): every transport is refused before any
///   helper, `ssh` or `upload-pack` starts, on Gits that predate the variable
///   above too;
/// - `GIT_TERMINAL_PROMPT=0`: Git's credential prompts fail rather than read
///   the terminal;
/// - `GIT_TEST_FSYNC=1`: an inherited `GIT_TEST_FSYNC=0`, which Git's own tests
///   export, turns off every flush to the disk, those `core.fsync` asks for
///   included (under `core.fsyncMethod=batch` a writeout is left).
///
/// A command that needs an object a partial clone lacks therefore fails,
/// naming it, and is resumable once the operator has fetched it.
pub(super) const ENGINE_GIT_ENVIRONMENT: [(&str, &str); 4] = [
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_TEST_FSYNC", "1"),
];
