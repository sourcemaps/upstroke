use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::topology::events::RunStarted4;
use crate::workspace_manager::WorkspaceManager;

pub(super) fn hold_recorded_case_policy(
    started: &RunStarted4,
    warnings: &mut Vec<String>,
) -> Result<(), UpstrokeError> {
    let execution_root = PathBuf::from(&started.execution_root);
    let observed = if execution_root.is_dir() {
        observe_case_at(&execution_root, "tasks")
    } else {
        match execution_root
            .parent()
            .and_then(Path::parent)
            .and_then(|workspaces| workspaces.parent().map(|root| (root, workspaces)))
        {
            Some((root, workspaces)) => match workspaces.file_name().and_then(|name| name.to_str())
            {
                Some(name) => observe_case_at(root, name),
                None => CaseObservation::Unknown(format!(
                    "{} names no directory whose case can be looked up",
                    workspaces.display()
                )),
            },
            None => CaseObservation::Unknown(format!(
                "{} has no private root above it to observe",
                execution_root.display()
            )),
        }
    };
    case_policy_holds(
        &started.run_id,
        &started.execution_root,
        started.path_policy.case_fold,
        &observed,
        warnings,
    )
}

pub(super) fn case_policy_holds(
    run_id: &str,
    execution_root: &str,
    recorded_fold: bool,
    observed: &CaseObservation,
    warnings: &mut Vec<String>,
) -> Result<(), UpstrokeError> {
    match (recorded_fold, observed) {
        (false, CaseObservation::Folds) => Err(UpstrokeError::Refused {
            message: format!(
                "run `{run_id}` recorded a case-sensitive path policy (`case_fold = false`), and \
                 the filesystem its execution root {execution_root} is on now folds case: two \
                 task paths that differ only in case would be leased as disjoint while naming one \
                 file. The record is never rewritten, so nothing was locked or recovered; resume \
                 where the execution root is case-sensitive, or start a new run here"
            ),
        }),
        (true, CaseObservation::Sensitive) => {
            warnings.push(format!(
                "run `{run_id}` recorded `case_fold = true`, and its execution root \
                 {execution_root} is case-sensitive now. The run keeps its record: task paths \
                 that differ only in case stay leased as one path, which costs only parallelism"
            ));
            Ok(())
        }
        (_, CaseObservation::Unknown(reason)) => {
            warnings.push(format!(
                "whether run `{run_id}`'s execution root {execution_root} folds case could not \
                 be observed ({reason}). The run keeps its record, `case_fold = {recorded_fold}`"
            ));
            Ok(())
        }
        (false, CaseObservation::Sensitive) | (true, CaseObservation::Folds) => Ok(()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CaseObservation {
    Folds,
    Sensitive,
    Unknown(String),
}

impl CaseObservation {
    pub(super) const fn folds(&self) -> Option<bool> {
        match self {
            Self::Folds => Some(true),
            Self::Sensitive => Some(false),
            Self::Unknown(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum IgnoreCase {
    Set(bool),
    Absent,
    Unreadable(String),
}

pub(super) fn resolve_case_fold(
    directory: &Path,
    observed: &CaseObservation,
    ignorecase: &IgnoreCase,
    warnings: &mut Vec<String>,
) -> bool {
    let fold = |why: String| {
        format!(
            "{why}, so this run records `case_fold = true`: task paths that differ only in case \
             are leased as one path, which costs only parallelism"
        )
    };
    match (observed, ignorecase) {
        (CaseObservation::Unknown(reason), _) => {
            warnings.push(fold(format!(
                "whether the execution root {} folds case could not be observed ({reason})",
                directory.display()
            )));
            true
        }
        (CaseObservation::Folds, _) | (CaseObservation::Sensitive, IgnoreCase::Set(true)) => true,
        (CaseObservation::Sensitive, IgnoreCase::Set(false) | IgnoreCase::Absent) => false,
        (CaseObservation::Sensitive, IgnoreCase::Unreadable(reason)) => {
            warnings.push(fold(format!(
                "the managed repository's `core.ignorecase` could not be read ({reason})"
            )));
            true
        }
    }
}

pub(super) fn recorded_ignorecase(manager: &WorkspaceManager) -> IgnoreCase {
    match manager.core_ignorecase() {
        Ok(Some(set)) => IgnoreCase::Set(set),
        Ok(None) => IgnoreCase::Absent,
        Err(error) => IgnoreCase::Unreadable(error.to_string()),
    }
}

pub(super) fn observe_case_at(directory: &Path, name: &str) -> CaseObservation {
    let other_name = name.to_ascii_uppercase();
    if other_name == name {
        return CaseObservation::Unknown(format!(
            "`{name}` has no lowercase ASCII letter to look up in the other case"
        ));
    }
    let spelled = directory.join(name);
    let other = directory.join(&other_name);
    let found = match std::fs::symlink_metadata(&spelled) {
        Ok(found) => found,
        Err(error) => {
            return CaseObservation::Unknown(format!(
                "{} could not be read: {error}",
                spelled.display()
            ));
        }
    };
    match std::fs::symlink_metadata(&other) {
        Ok(other_found) => same_entry(&spelled, &found, &other, &other_found),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => CaseObservation::Sensitive,
        Err(error) => CaseObservation::Unknown(format!(
            "{} could not be looked up: {error}",
            other.display()
        )),
    }
}

#[cfg(unix)]
fn same_entry(
    _spelled: &Path,
    found: &std::fs::Metadata,
    _other: &Path,
    other_found: &std::fs::Metadata,
) -> CaseObservation {
    use std::os::unix::fs::MetadataExt as _;
    if found.dev() == other_found.dev() && found.ino() == other_found.ino() {
        CaseObservation::Folds
    } else {
        CaseObservation::Sensitive
    }
}

#[cfg(not(unix))]
fn same_entry(
    spelled: &Path,
    _found: &std::fs::Metadata,
    other: &Path,
    _other_found: &std::fs::Metadata,
) -> CaseObservation {
    match (std::fs::canonicalize(spelled), std::fs::canonicalize(other)) {
        (Ok(spelled), Ok(other)) if spelled == other => CaseObservation::Folds,
        (Ok(_), Ok(_)) => CaseObservation::Sensitive,
        (Err(error), _) | (_, Err(error)) => CaseObservation::Unknown(format!(
            "{} and {} could not both be resolved: {error}",
            spelled.display(),
            other.display()
        )),
    }
}
