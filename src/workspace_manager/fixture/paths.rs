#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fs;
use std::path::{Path, PathBuf};

use super::super::{
    ComposedCommonDir, UpstrokeError, Whole, WorkspaceManager, WriterProof,
    refuse_git_dir_over_budget, registration_whole, strip_verbatim,
};
use crate::rundir::scratch_tree::ScratchTree;

/// A scratch tree for one fixture, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-wm-<tag>-<pid>-<ordinal>` from a
/// process-wide counter, pre-cleaned it with a discarded `remove_dir_all`
/// before it had any claim on the name, and returned a root nothing reclaimed
/// (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`). The
/// counter made two *concurrent* fixtures distinct, which is what its comment
/// claimed, and did nothing about a second process or a second run of this one
/// under a pid Windows recycled -- each of which starts its counter at zero
/// again. `acquire` refuses an occupied root rather than emptying it, keys on
/// a ULID no recycled pid can supply, and reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at the
/// end of that statement and deletes the fixture.
pub(crate) fn scratch(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

/// The administrative directory of the linked worktree at `worktree`, bound
/// the way the forced removal binds it: by its `gitdir`, never by the name
/// Git generated for it.
pub(crate) fn registration_of(manager: &WorkspaceManager, worktree: &Path) -> PathBuf {
    manager
        .revalidate_removal_proving(worktree, WriterProof::Unknown)
        .expect("the store binds the worktree")
        .admin
        .expect("the worktree is registered")
}

/// `path` as Git writes it into a registration's `gitdir` and a checkout's
/// `.git`: a plant on Windows must use Git for Windows' `/`, or Git lists it
/// with `.git` still on (the path's own bytes elsewhere).
pub(crate) fn as_git_writes_it(path: &Path) -> String {
    String::from_utf8(
        crate::runner::host::GitdirRule::native().spelling(path.as_os_str().as_encoded_bytes()),
    )
    .expect("a fixture's path is UTF-8")
}

/// [`WorkspaceManager::add_worktree`]'s Windows refusal of a worktree at
/// `checkout`, asked on any platform by a test outside this module, which
/// cannot name the private guard: `Ok` where Git for Windows' `$GIT_DIR`
/// budget admits the path a Windows run would hand Git, and the add's own
/// refusal where it does not. A test that builds a Windows path is judged by
/// the refusal itself, not by a length the test computes.
///
/// # Errors
///
/// [`crate::error::Refusal::GitDirOverBudget`] where the budget does not admit `checkout`,
/// or a Git error for a path that is not UTF-8.
pub(crate) fn refuse_git_dir_over_the_windows_budget(checkout: &Path) -> Result<(), UpstrokeError> {
    refuse_git_dir_over_budget(checkout, crate::runner::host::GitdirRule::Windows)
}

/// One state of a checkout's worktree registration that closure 1's two
/// readers are run over (the external-prune follow-up's T-C1-READERS): the
/// checkout, and what the check must find there — `Ok` for a whole
/// registration, or words the first failed condition's text holds.
pub(crate) struct RegistrationConstruction {
    pub(crate) label: &'static str,
    pub(crate) checkout: PathBuf,
    pub(crate) expected: Result<(), &'static str>,
}

/// What the manager's own reader, [`super::super::registration_whole`], finds of the
/// registration of the checkout at `checkout` for a guarded child started with
/// the `GIT_COMMON_DIR` `composed` reports: `Ok` when it is whole, or the first
/// condition that failed. The topology twin's test compares it with its own
/// reader on every construction.
pub(crate) fn manager_registration_found(
    checkout: &Path,
    common_git_dir: &Path,
    composed: &ComposedCommonDir,
) -> Result<(), String> {
    match registration_whole(checkout, common_git_dir, composed) {
        Whole::Yes => Ok(()),
        Whole::No(found) => Err(found),
    }
}

/// `to`, spelt relative to the directory `from`, both canonicalized first:
/// the form Git 2.48's `worktree.useRelativePaths` writes.
pub(super) fn relative_between(from: &Path, to: &Path) -> PathBuf {
    let from = fs::canonicalize(from).expect("a fixture path resolves");
    let to = fs::canonicalize(to).expect("a fixture path resolves");
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = to.components().collect();
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative = PathBuf::new();
    for _ in shared..from.len() {
        relative.push("..");
    }
    for component in to.iter().skip(shared) {
        relative.push(component.as_os_str());
    }
    relative
}

/// `fs::canonicalize`, spelt as the manager spells the paths it derives: on
/// Windows without the verbatim prefix (`strip_verbatim`), and elsewhere
/// exactly as `fs::canonicalize` returns it. A test that compares a path it
/// resolved with one the manager derived compares like spellings this way.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    strip_verbatim(
        fs::canonicalize(path)
            .unwrap_or_else(|error| panic!("canonicalizing {}: {error}", path.display())),
    )
}

/// A fan-out directory the object store already holds, to construct Git's
/// temporary object file in.
///
/// Git creates the fan-out directory when it is missing and writes the
/// temporary file inside it, so any two-hexadecimal-digit name would do; one
/// that already exists puts the file beside real objects, which is the shape
/// the trace in
/// [`temporary_object_files`](crate::workspace_manager::temporary_object_files)
/// records. Shared by the three places a test constructs the element —
/// `construct_element`, `plant_stage_residue` and the dispatch
/// materialization test — so that none of them plants at the object root,
/// where the arm the scan always had would see it and the fan-out arm this
/// element is evidence for would not be exercised
/// (`PR258-GRID-PLANTS-AT-THE-OBJECT-ROOT`).
pub(crate) fn fan_out_directory(objects: &Path) -> PathBuf {
    let mut names: Vec<PathBuf> = fs::read_dir(objects)
        .expect("the object directory")
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path.file_name().is_some_and(|name| {
                    let name = name.to_string_lossy();
                    name.len() == 2 && name.chars().all(|character| character.is_ascii_hexdigit())
                })
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .next()
        .expect("a store with objects in it has a fan-out directory")
}
