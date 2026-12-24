use std::path::{Component, Path, PathBuf};

use crate::error::UpstrokeError;
use crate::topology::events::CommitSha;
use crate::workspace_manager::{ComposedCommonDir, Slot, VerifyFailure, WorkspaceManager};

use super::super::seams::TopologyHooks;

pub(in crate::engine::topology) fn scrub(
    manager: &WorkspaceManager,
    hooks: &mut dyn TopologyHooks,
    slot: &Slot,
) -> Result<(), UpstrokeError> {
    manager.remove_worktree(hooks.effects(), slot)?;
    manager.remove_intent(hooks.effects(), slot)
}

pub(in crate::engine::topology) fn refuse_kept_slot(
    manager: &WorkspaceManager,
    slot: &Slot,
    base: &CommitSha,
) -> Result<(), UpstrokeError> {
    let kept = kept(manager, &mut crate::workspace_manager::NoHooks, slot)?;
    if kept.is_empty() {
        return Ok(());
    }
    Err(kept_slot_refusal(
        slot,
        &format!("recovery's reclaim of a generation it has closed (recorded at base {base})"),
        &kept,
        "the attempt's unpinned output",
        "the next resume reclaims the slot",
    ))
}

pub(in crate::engine::topology) fn refuse_kept_promotion(
    manager: &WorkspaceManager,
    slot: &Slot,
    candidate: &CommitSha,
) -> Result<(), UpstrokeError> {
    let kept = kept(manager, &mut crate::workspace_manager::NoHooks, slot)?;
    if kept.is_empty() {
        return Ok(());
    }
    Err(kept_slot_refusal(
        slot,
        &format!("recovery's completion of the promotion of candidate {candidate}"),
        &kept,
        "the attempt's output, of which only the candidate commit is pinned",
        "the next resume finishes the promotion",
    ))
}

pub(in crate::engine::topology) fn kept(
    manager: &WorkspaceManager,
    hooks: &mut dyn crate::workspace_manager::EffectHooks,
    slot: &Slot,
) -> Result<Vec<(PathBuf, String)>, UpstrokeError> {
    manager.kept_instances(hooks, slot)
}

pub(in crate::engine::topology) fn kept_slot_refusal(
    slot: &Slot,
    what: &str,
    kept: &[(PathBuf, String)],
    holds: &str,
    then: &str,
) -> UpstrokeError {
    let instances = kept
        .iter()
        .map(|(path, found)| format!("{} ({found})", path.display()))
        .collect::<Vec<_>>()
        .join("; ");
    UpstrokeError::RegistryRefused {
        message: format!(
            "{what} refused: the task worktree {slot:?} is kept for the operator, at {instances}. \
             It holds something while the check of its worktree registration fails, as named \
             beside each path. What the directory holds is {holds}. Take what it \
             holds, then remove the directory; {then}. Git cannot register the checkout again \
             when its whole entry is gone (`git worktree repair` exits 1 there); when only \
             `gitdir` is gone, `git worktree repair` writes it again, after which the next resume \
             treats the slot as a whole one, and recovery's reclaim removes it with what it holds."
        ),
    }
}

pub(in crate::engine::topology) const fn may_follow_a_deletion(failure: &VerifyFailure) -> bool {
    matches!(
        failure,
        VerifyFailure::NotRegistered | VerifyFailure::Missing | VerifyFailure::TreeMismatch { .. }
    )
}

pub(in crate::engine::topology) fn read_in_whole_checkout<T>(
    manager: &WorkspaceManager,
    checkout: &Path,
    read: &str,
    result: Result<T, UpstrokeError>,
) -> Result<T, UpstrokeError> {
    match result {
        Ok(answer) => match registration_whole(
            checkout,
            manager.common_git_dir(),
            &manager.composed_common_dir(checkout),
        ) {
            Whole::Yes => Ok(answer),
            Whole::No(found) => Err(read_refused(checkout, read, &found)),
        },
        Err(UpstrokeError::Git { message }) => match registration_whole(
            checkout,
            manager.common_git_dir(),
            &manager.composed_common_dir(checkout),
        ) {
            Whole::Yes => Err(UpstrokeError::Git { message }),
            Whole::No(found) => Err(read_refused(checkout, &message, &found)),
        },
        Err(other) => Err(other),
    }
}

pub(in crate::engine::topology) fn read_refused(
    checkout: &Path,
    what: &str,
    found: &str,
) -> UpstrokeError {
    UpstrokeError::RegistryRefused {
        message: format!(
            "{what}, in the checkout {}, is not used: the check of its worktree registration \
             failed ({found}). Git can answer without failing from a registration that is not \
             whole (a missing index reads as an empty one), so nothing read there is judged; the \
             command ends resumably",
            checkout.display()
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::engine::topology) enum Whole {
    Yes,
    No(String),
}

pub(in crate::engine::topology) fn registration_whole(
    checkout: &Path,
    common_git_dir: &Path,
    composed: &ComposedCommonDir,
) -> Whole {
    match registration_found(checkout, common_git_dir, composed) {
        Ok(()) => Whole::Yes,
        Err(found) => Whole::No(found),
    }
}

pub(in crate::engine::topology) fn registration_whole_under(
    checkout: &Path,
    common_git_dir: &Path,
    composed: &[ComposedCommonDir],
) -> Whole {
    if composed.is_empty() {
        return registration_whole(checkout, common_git_dir, &ComposedCommonDir::Unknown);
    }
    for (at, report) in composed.iter().enumerate() {
        if composed.iter().take(at).any(|earlier| earlier == report) {
            continue;
        }
        if let Whole::No(found) = registration_whole(checkout, common_git_dir, report) {
            return Whole::No(found);
        }
    }
    Whole::Yes
}

fn registration_found(
    checkout: &Path,
    common_git_dir: &Path,
    composed: &ComposedCommonDir,
) -> Result<(), String> {
    let pointer = checkout.join(".git");
    let text = registration_file(&pointer, true)?;
    let Some(named) = text.strip_prefix(b"gitdir: ") else {
        return Err(format!("{} does not begin `gitdir: `", pointer.display()));
    };
    let entry = registration_path(checkout, named, &pointer)?;
    let store = common_git_dir.join("worktrees");
    let in_store = match entry.parent() {
        Some(parent) => registration_canonical(parent)? == registration_canonical(&store)?,
        None => false,
    };
    if !in_store {
        return Err(format!(
            "{} names {}, which is not an entry of this repository's registration store {}",
            pointer.display(),
            entry.display(),
            store.display()
        ));
    }
    for (name, non_empty) in [
        ("gitdir", true),
        ("commondir", true),
        ("HEAD", true),
        ("index", false),
    ] {
        registration_metadata(&entry.join(name), non_empty)?;
    }
    let commondir = entry.join("commondir");
    let named = registration_file(&commondir, false)?;
    let common = registration_path(&entry, &named, &commondir)?;
    match composed {
        ComposedCommonDir::Unknown | ComposedCommonDir::Absent => {
            if registration_canonical(&common)? != registration_canonical(common_git_dir)? {
                return Err(format!(
                    "{} names {}, which is not this repository's common git dir {}",
                    commondir.display(),
                    common.display(),
                    common_git_dir.display()
                ));
            }
        }
        ComposedCommonDir::Present(value) => {
            let Some(holder) = entry.parent() else {
                return Err(format!("{} has no parent directory", entry.display()));
            };
            let recorded_store = registration_canonical(&common)?.join("worktrees");
            if registration_canonical(&recorded_store)? != registration_canonical(holder)? {
                return Err(format!(
                    "{} names {}, whose registration store {} is not {}, the store that holds \
                     this entry",
                    commondir.display(),
                    common.display(),
                    recorded_store.display(),
                    holder.display()
                ));
            }
            let given = checkout.join(value);
            if registration_canonical(&given)? != registration_canonical(common_git_dir)? {
                return Err(format!(
                    "the guarded child's `GIT_COMMON_DIR` {} names {}, which is not this \
                     repository's common git dir {}",
                    Path::new(value).display(),
                    given.display(),
                    common_git_dir.display()
                ));
            }
        }
    }
    let gitdir = entry.join("gitdir");
    let named = registration_file(&gitdir, false)?;
    let named_checkout = registration_path(&entry, &named, &gitdir)?;
    if registration_canonical(&named_checkout)? != registration_canonical(&pointer)? {
        return Err(format!(
            "{} names {}, which is not this checkout's {}",
            gitdir.display(),
            named_checkout.display(),
            pointer.display()
        ));
    }
    Ok(())
}

fn registration_metadata(path: &Path, non_empty: bool) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
    let kind = metadata.file_type();
    if !kind.is_file() {
        return Err(format!(
            "{} is {}, not a regular file",
            path.display(),
            if kind.is_dir() {
                "a directory"
            } else if kind.is_symlink() {
                "a symbolic link"
            } else {
                "neither a regular file nor a directory"
            }
        ));
    }
    if non_empty && metadata.len() == 0 {
        return Err(format!("{} is empty", path.display()));
    }
    Ok(())
}

/// The bytes of the regular file at `path` without the line ends at its end,
/// which is all Git takes off a `.git` file or a `commondir`. Any other blank
/// is part of the path for Git, so it is part of the path here.
fn registration_file(path: &Path, checked: bool) -> Result<Vec<u8>, String> {
    if checked {
        registration_metadata(path, false)?;
    }
    let mut bytes = std::fs::read(path)
        .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
    while let Some(b'\n' | b'\r') = bytes.last() {
        bytes.pop();
    }
    Ok(bytes)
}

fn registration_path(base: &Path, named: &[u8], file: &Path) -> Result<PathBuf, String> {
    let path = registration_decode(named).map_err(|error| {
        format!(
            "{} names a path that is not UTF-8 from byte {}",
            file.display(),
            error.valid_up_to()
        )
    })?;
    if path.is_absolute() {
        return Ok(path);
    }
    // Windows only: a drive without a slash, or a slash without a drive, is
    // resolved from the folder a program runs in, and Git's is another one.
    if matches!(
        path.components().next(),
        Some(Component::Prefix(_) | Component::RootDir)
    ) {
        return Err(format!(
            "{} names {}, which is neither absolute nor relative",
            file.display(),
            path.display()
        ));
    }
    Ok(base.join(path))
}

#[cfg(unix)]
fn registration_decode(bytes: &[u8]) -> Result<PathBuf, std::str::Utf8Error> {
    use std::os::unix::ffi::OsStringExt as _;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes.to_vec())))
}

#[cfg(not(unix))]
fn registration_decode(bytes: &[u8]) -> Result<PathBuf, std::str::Utf8Error> {
    std::str::from_utf8(bytes)
        .map(|text| PathBuf::from(text.replace('/', std::path::MAIN_SEPARATOR_STR)))
}

fn registration_canonical(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path)
        .map_err(|error| format!("{} cannot be resolved: {error}", path.display()))
}
