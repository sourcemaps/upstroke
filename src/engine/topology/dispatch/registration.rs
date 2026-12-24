use std::path::{Component, Path, PathBuf, Prefix};

use crate::error::UpstrokeError;
use crate::topology::events::CommitSha;
use crate::workspace_manager::{
    ComposedCommonDir, Slot, VerifyFailure, WorkspaceManager, strip_verbatim,
};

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
    // An entry has a name. A path that ends in `..` has none, and the folder
    // before the `..` says nothing of where it leads: with `link` a link to
    // the store, `link/..` is no entry of it.
    let in_store = match (entry.parent(), entry.file_name()) {
        (Some(parent), Some(_)) => {
            registration_canonical(parent)? == registration_canonical(&store)?
        }
        _ => false,
    };
    if !in_store {
        return Err(format!(
            "{} names {}, which is not an entry of this repository's registration store {}",
            pointer.display(),
            entry.display(),
            store.display()
        ));
    }
    // On Windows the way to the store must also be spelled as the store is, so
    // that no link stands on it: Git for Windows can follow one by other rules
    // than the system, whose answer is read here. Git spells it so.
    if cfg!(windows) {
        let spelled = entry
            .parent()
            .and_then(|parent| std::path::absolute(parent).ok());
        let real = strip_verbatim(registration_canonical(&store)?);
        if spelled.as_ref() != Some(&store) && spelled != Some(real) {
            return Err(format!(
                "{} names {}, which Git for Windows can read as another path",
                pointer.display(),
                entry.display()
            ));
        }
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
    // Git resolves the links on the way to the entry before it goes back from
    // it. Linux and macOS do so too; Windows takes the `..` away by text.
    let real_entry = strip_verbatim(registration_canonical(&entry)?);
    let common = registration_path(&real_entry, &named, &commondir)?;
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
    let named_checkout = registration_path(&real_entry, &named, &gitdir)?;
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
    // Git for Windows and the standard library read some Windows paths as two
    // different ones, so only three forms go on: a drive letter with its slash,
    // a share, and a relative path without a `:`. For Git any first character
    // before a `:` is a drive, for the standard library only a letter. A drive
    // without its slash, or a slash without a drive, starts from the folder a
    // program runs in. Behind `\\?\` only Git still rewrites a name. Git
    // writes none of these.
    let read_otherwise = match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            !path.is_absolute() || !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::UNC(..))
        }
        Some(Component::RootDir) => !path.is_absolute(),
        _ => cfg!(windows) && named.contains(&b':'),
    };
    // Git writes every `..` at the start. One after a name can stand behind a
    // link: Windows takes both away by text, and Git for Windows follows the
    // link first when the path is long.
    let climbs_back = cfg!(windows)
        && path
            .components()
            .skip_while(|part| !matches!(part, Component::Normal(_)))
            .any(|part| matches!(part, Component::ParentDir));
    if read_otherwise || climbs_back {
        return Err(format!(
            "{} names {}, which Git for Windows can read as another path",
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
