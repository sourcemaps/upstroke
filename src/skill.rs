//! Opt-in agent skill installation funnel (`DESIGN.md` §18).
//!
//! Installs, inspects, and uninstalls the binary's embedded `skills/upstroke/SKILL.md`
//! at canonical user-scoped or project-scoped skill directories for Claude Code,
//! Codex, and Antigravity.
//!
//! **Containment and safety.** Callers supply explicit [`SkillLocations`] (this module
//! performs zero ambient `std::env` reads). Every target path is built from fixed
//! relative components below a canonicalized directory anchor, inspected component by
//! component with `fs::symlink_metadata` to refuse symlinks, junctions, Windows reparse
//! points, and unexpected file types (never overridden by `--force`), and verified to
//! remain inside the canonicalized anchor before any write or removal.
//!
//! **Write semantics.** Install stages canonical LF bytes in an exclusively created
//! sibling file. Publication rechecks the parent chain, destination, and staged file
//! type, length, and contents. A new install without `--force` publishes atomically
//! with `hard_link`. An `AlreadyExists` error refuses publication. On any other
//! `hard_link` error, including on filesystems without hard-link support such as
//! vfat/exFAT, install rechecks the destination parent directory chain before using
//! `File::create_new` to create the destination exclusively and write and sync its
//! contents. Other installs publish by atomic rename. Cleanup verifies the staged
//! pathname before unlinking. Unix holds the staged file open to pin (dev, ino) so
//! a concurrent replacement of the staged path before cleanup is detected.
//! Non-Unix cleanup requires verified length and contents even after a write failure.
//!
//! **Removal semantics.** Without `--force`, uninstall renames `SKILL.md` to a unique
//! sibling and rechecks the staged file before unlinking the bundled content. If it
//! finds a concurrent edit, it refuses the uninstall and attempts to restore the edit
//! without replacing the destination. On any `hard_link` error other than
//! `AlreadyExists`, including on vfat/exFAT, it falls back to exclusive creation
//! followed by copying and syncing the bytes. On Unix it cleans up the edited backup
//! only after verifying both paths against the pinned staged handle. Non-Unix retains
//! edited backups. A refusal cites a preserved copy only after verifying the backup
//! pathname against that handle. Forced removal unlinks `SKILL.md` directly. After
//! removing `SKILL.md` and rechecking the parent directory chain, uninstall attempts
//! best-effort removal of the immediate empty `upstroke` directory. Any `remove_dir`
//! error leaves `dir_removed = false`.

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause.
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::fs;
use std::io::{self, Read as _, Seek as _, Write as _};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use crate::error::UpstrokeError;
use crate::util::terminal::{TerminalLines, one_line};

#[cfg(any(windows, test))]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

const ALL_AGENTS: [SkillAgent; 3] = [
    SkillAgent::Claude,
    SkillAgent::Codex,
    SkillAgent::Antigravity,
];

const CLAUDE_COMPONENTS: [&str; 4] = [".claude", "skills", "upstroke", "SKILL.md"];
const AGENTS_COMPONENTS: [&str; 4] = [".agents", "skills", "upstroke", "SKILL.md"];
const ANTIGRAVITY_USER_COMPONENTS: [&str; 5] =
    [".gemini", "config", "skills", "upstroke", "SKILL.md"];

/// An AI coding agent whose skill directory layout `upstroke` manages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkillAgent {
    Claude,
    Codex,
    Antigravity,
}

/// Which agent(s) an install, status, or uninstall request targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AgentSelection {
    Claude,
    Codex,
    Antigravity,
    All,
}

/// Whether skill files live under the user's home directory or a project checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkillScope {
    User,
    Project,
}

/// Explicit base directories supplied by the caller (no ambient environment reads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillLocations {
    pub home_dir: Option<PathBuf>,
    pub project_dir: PathBuf,
}

/// Options for [`install`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOptions {
    pub agent: AgentSelection,
    pub scope: SkillScope,
    pub dry_run: bool,
    pub force: bool,
    pub locations: SkillLocations,
}

/// Options for [`status`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusOptions {
    pub agent: AgentSelection,
    pub scope: SkillScope,
    pub locations: SkillLocations,
}

/// Options for [`uninstall`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallOptions {
    pub agent: AgentSelection,
    pub scope: SkillScope,
    pub dry_run: bool,
    pub force: bool,
    pub locations: SkillLocations,
}

/// Which skill operation produced a [`SkillReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OperationKind {
    Install,
    Status,
    Uninstall,
}

/// Outcome for one deduplicated target path in a [`SkillReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetOutcome {
    Installed,
    Overwritten,
    Unchanged,
    WouldInstall,
    WouldOverwrite,
    Removed { dir_removed: bool },
    NotInstalled,
    WouldRemove,
    UpToDate,
    Modified,
    Refused { reason: String },
}

/// Report entry for one deduplicated canonical skill file path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetReport {
    pub path: PathBuf,
    pub requested_agents: Vec<SkillAgent>,
    pub all_agents_for_path: Vec<SkillAgent>,
    pub outcome: TargetOutcome,
}

/// Complete report returned by [`install`], [`status`], and [`uninstall`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillReport {
    pub operation: OperationKind,
    pub scope: SkillScope,
    pub dry_run: bool,
    pub targets: Vec<TargetReport>,
}

/// Error returned by [`install`] and [`uninstall`], preserving any targets
/// already completed before a mid-mutation failure occurred.
#[derive(Debug)]
pub struct SkillCommandError {
    pub partial_report: Option<SkillReport>,
    pub error: UpstrokeError,
}

fn without_partial_report(error: UpstrokeError) -> SkillCommandError {
    SkillCommandError {
        partial_report: None,
        error,
    }
}

/// Returns the raw embedded `skills/upstroke/SKILL.md` bundled with this binary.
#[must_use]
pub const fn embedded_skill_markdown() -> &'static str {
    include_str!("../skills/upstroke/SKILL.md")
}

/// Returns the canonical LF-normalized bytes of the bundled `SKILL.md`.
///
/// Only `\r\n` sequences are normalized to `\n`; lone `\r` bytes are preserved so
/// stray carriage returns register as differing.
#[must_use]
pub fn canonical_skill_bytes() -> Vec<u8> {
    normalize_crlf_bytes(embedded_skill_markdown().as_bytes())
}

/// Returns the canonical lowercase CLI name for `agent`.
#[must_use]
pub const fn agent_name(agent: SkillAgent) -> &'static str {
    match agent {
        SkillAgent::Claude => "claude",
        SkillAgent::Codex => "codex",
        SkillAgent::Antigravity => "antigravity",
    }
}

/// Returns `true` if any target in `report` has [`TargetOutcome::Refused`].
#[must_use]
pub fn report_refused(report: &SkillReport) -> bool {
    report
        .targets
        .iter()
        .any(|target| matches!(target.outcome, TargetOutcome::Refused { .. }))
}

/// Inspects skill installation status without writing or removing any files.
///
/// # Errors
///
/// Returns [`UpstrokeError::Refused`] when the selected scope anchor is missing, empty,
/// or not a directory, or [`UpstrokeError::Io`] on unexpected filesystem read failures.
pub fn status(options: &StatusOptions) -> Result<SkillReport, UpstrokeError> {
    let canonical_anchor = resolve_anchor(options.scope, &options.locations)?;
    let targets = resolve_targets(&canonical_anchor, options.scope, options.agent);
    let canonical_bytes = canonical_skill_bytes();

    let mut reports = Vec::with_capacity(targets.len());
    for target in targets {
        let outcome = match inspect_target(&canonical_anchor, target.components, &canonical_bytes)?
        {
            TargetState::Safe(LeafState::Absent) => TargetOutcome::NotInstalled,
            TargetState::Safe(LeafState::MatchesBundled) => TargetOutcome::UpToDate,
            TargetState::Safe(LeafState::DiffersFromBundled) => TargetOutcome::Modified,
            TargetState::Unsafe(reason) => TargetOutcome::Refused { reason },
        };
        reports.push(TargetReport {
            path: target.path,
            requested_agents: target.requested_agents,
            all_agents_for_path: target.all_agents_for_path,
            outcome,
        });
    }

    Ok(SkillReport {
        operation: OperationKind::Status,
        scope: options.scope,
        dry_run: false,
        targets: reports,
    })
}

/// Installs the bundled `SKILL.md` for the selected agent(s) and scope.
///
/// Runs an all-or-nothing preflight across every deduplicated target before making any
/// filesystem mutation. If `options.dry_run` is set or any target is refused, zero files
/// or directories are created or modified.
///
/// # Errors
///
/// [`SkillCommandError`] carries the underlying refusal or filesystem error and
/// the report for any targets completed before the error.
pub fn install(options: &InstallOptions) -> Result<SkillReport, SkillCommandError> {
    let canonical_anchor =
        resolve_anchor(options.scope, &options.locations).map_err(without_partial_report)?;
    let targets = resolve_targets(&canonical_anchor, options.scope, options.agent);
    let canonical_bytes = canonical_skill_bytes();

    let mut planned = Vec::with_capacity(targets.len());
    let mut any_refused = false;
    for target in targets {
        let plan = match inspect_target(&canonical_anchor, target.components, &canonical_bytes)
            .map_err(without_partial_report)?
        {
            TargetState::Safe(LeafState::Absent) => InstallPlan::Install,
            TargetState::Safe(LeafState::MatchesBundled) => InstallPlan::Unchanged,
            TargetState::Safe(LeafState::DiffersFromBundled) if options.force => {
                InstallPlan::Overwrite
            }
            TargetState::Safe(LeafState::DiffersFromBundled) => {
                any_refused = true;
                InstallPlan::Refused(install_differs_reason(&target.path))
            }
            TargetState::Unsafe(reason) => {
                any_refused = true;
                InstallPlan::Refused(reason)
            }
        };
        planned.push((target, plan));
    }

    if options.dry_run || any_refused {
        let reports = planned
            .into_iter()
            .map(|(target, plan)| TargetReport {
                path: target.path,
                requested_agents: target.requested_agents,
                all_agents_for_path: target.all_agents_for_path,
                outcome: match plan {
                    InstallPlan::Install => TargetOutcome::WouldInstall,
                    InstallPlan::Overwrite => TargetOutcome::WouldOverwrite,
                    InstallPlan::Unchanged => TargetOutcome::Unchanged,
                    InstallPlan::Refused(reason) => TargetOutcome::Refused { reason },
                },
            })
            .collect();
        return Ok(SkillReport {
            operation: OperationKind::Install,
            scope: options.scope,
            dry_run: options.dry_run,
            targets: reports,
        });
    }

    let mut reports = Vec::with_capacity(planned.len());
    for (target, plan) in planned {
        let outcome = match plan {
            InstallPlan::Install => write_skill_file(
                &canonical_anchor,
                target.components,
                &canonical_bytes,
                LeafState::Absent,
                options.force,
            )
            .map(|()| TargetOutcome::Installed),
            InstallPlan::Overwrite => write_skill_file(
                &canonical_anchor,
                target.components,
                &canonical_bytes,
                LeafState::DiffersFromBundled,
                options.force,
            )
            .map(|()| TargetOutcome::Overwritten),
            InstallPlan::Unchanged => Ok(TargetOutcome::Unchanged),
            InstallPlan::Refused(reason) => Ok(TargetOutcome::Refused { reason }),
        };
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                let partial_report = (!reports.is_empty()).then_some(SkillReport {
                    operation: OperationKind::Install,
                    scope: options.scope,
                    dry_run: false,
                    targets: reports,
                });
                return Err(SkillCommandError {
                    partial_report,
                    error,
                });
            }
        };
        reports.push(TargetReport {
            path: target.path,
            requested_agents: target.requested_agents,
            all_agents_for_path: target.all_agents_for_path,
            outcome,
        });
    }

    Ok(SkillReport {
        operation: OperationKind::Install,
        scope: options.scope,
        dry_run: false,
        targets: reports,
    })
}

/// Removes installed `SKILL.md` file(s) for the selected agent(s) and scope.
///
/// Runs an all-or-nothing preflight across every deduplicated target before making any
/// deletion. If `options.dry_run` is set or any target is refused, zero files or
/// directories are removed. Removal is confined to the skill file and its immediate
/// `upstroke` directory.
///
/// # Errors
///
/// [`SkillCommandError`] carries the underlying refusal or filesystem error and
/// the report for any targets completed before the error.
pub fn uninstall(options: &UninstallOptions) -> Result<SkillReport, SkillCommandError> {
    let canonical_anchor =
        resolve_anchor(options.scope, &options.locations).map_err(without_partial_report)?;
    let targets = resolve_targets(&canonical_anchor, options.scope, options.agent);
    let canonical_bytes = canonical_skill_bytes();

    let mut planned = Vec::with_capacity(targets.len());
    let mut any_refused = false;
    for target in targets {
        let plan = match inspect_target(&canonical_anchor, target.components, &canonical_bytes)
            .map_err(without_partial_report)?
        {
            TargetState::Safe(LeafState::Absent) => UninstallPlan::NotInstalled,
            TargetState::Safe(LeafState::MatchesBundled) => UninstallPlan::Remove,
            TargetState::Safe(LeafState::DiffersFromBundled) if options.force => {
                UninstallPlan::Remove
            }
            TargetState::Safe(LeafState::DiffersFromBundled) => {
                any_refused = true;
                UninstallPlan::Refused(uninstall_differs_reason(&target.path))
            }
            TargetState::Unsafe(reason) => {
                any_refused = true;
                UninstallPlan::Refused(reason)
            }
        };
        planned.push((target, plan));
    }

    if options.dry_run || any_refused {
        let reports = planned
            .into_iter()
            .map(|(target, plan)| TargetReport {
                path: target.path,
                requested_agents: target.requested_agents,
                all_agents_for_path: target.all_agents_for_path,
                outcome: match plan {
                    UninstallPlan::Remove => TargetOutcome::WouldRemove,
                    UninstallPlan::NotInstalled => TargetOutcome::NotInstalled,
                    UninstallPlan::Refused(reason) => TargetOutcome::Refused { reason },
                },
            })
            .collect();
        return Ok(SkillReport {
            operation: OperationKind::Uninstall,
            scope: options.scope,
            dry_run: options.dry_run,
            targets: reports,
        });
    }

    let mut reports = Vec::with_capacity(planned.len());
    for (target, plan) in planned {
        let outcome = match plan {
            UninstallPlan::Remove => {
                remove_skill_file(&canonical_anchor, &target, &canonical_bytes, options.force)
            }
            UninstallPlan::NotInstalled => Ok(TargetOutcome::NotInstalled),
            UninstallPlan::Refused(reason) => Ok(TargetOutcome::Refused { reason }),
        };
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                let partial_report = (!reports.is_empty()).then_some(SkillReport {
                    operation: OperationKind::Uninstall,
                    scope: options.scope,
                    dry_run: false,
                    targets: reports,
                });
                return Err(SkillCommandError {
                    partial_report,
                    error,
                });
            }
        };
        reports.push(TargetReport {
            path: target.path,
            requested_agents: target.requested_agents,
            all_agents_for_path: target.all_agents_for_path,
            outcome,
        });
    }

    Ok(SkillReport {
        operation: OperationKind::Uninstall,
        scope: options.scope,
        dry_run: false,
        targets: reports,
    })
}

/// Renders a sanitized terminal report for `report`.
#[must_use]
pub fn render_report(report: &SkillReport) -> String {
    let mut lines = TerminalLines::default();
    let mut wrote_any = false;

    for target in &report.targets {
        let requested = join_agents(&target.requested_agents);
        let shared_others: Vec<SkillAgent> = target
            .all_agents_for_path
            .iter()
            .copied()
            .filter(|agent| !target.requested_agents.contains(agent))
            .collect();
        let shared_suffix = if shared_others.is_empty() {
            String::new()
        } else {
            format!(" (shared with {})", join_agents(&shared_others))
        };
        let outcome_text = match &target.outcome {
            TargetOutcome::Installed => {
                wrote_any = true;
                "installed".to_owned()
            }
            TargetOutcome::Overwritten => {
                wrote_any = true;
                "overwritten".to_owned()
            }
            TargetOutcome::Unchanged => "unchanged".to_owned(),
            TargetOutcome::WouldInstall => "would install".to_owned(),
            TargetOutcome::WouldOverwrite => "would overwrite".to_owned(),
            TargetOutcome::Removed { dir_removed: true } => {
                "removed (directory removed)".to_owned()
            }
            TargetOutcome::Removed { dir_removed: false } => "removed".to_owned(),
            TargetOutcome::NotInstalled => "not installed".to_owned(),
            TargetOutcome::WouldRemove => "would remove".to_owned(),
            TargetOutcome::UpToDate => "up to date".to_owned(),
            TargetOutcome::Modified => "modified".to_owned(),
            TargetOutcome::Refused { reason } => format!("refused — {reason}"),
        };
        lines.push(format_args!(
            "{requested}{shared_suffix}: {} — {outcome_text}",
            target.path.display()
        ));

        if report.operation == OperationKind::Uninstall
            && !shared_others.is_empty()
            && matches!(
                target.outcome,
                TargetOutcome::Removed { .. } | TargetOutcome::WouldRemove
            )
        {
            lines.push(format_args!(
                "note: removing {} also affects shared agent(s): {}.",
                target.path.display(),
                join_agents(&shared_others)
            ));
        }
    }

    if report.operation == OperationKind::Install
        && !report.dry_run
        && report.scope == SkillScope::Project
        && wrote_any
    {
        lines.push(format_args!(
            "note: commit or .gitignore the project-scoped skill file(s) before running \
             `upstroke run`, since `upstroke run` refuses untracked files."
        ));
    }

    if matches!(
        report.operation,
        OperationKind::Install | OperationKind::Uninstall
    ) && !report.dry_run
        && report_refused(report)
    {
        lines.push(format_args!("no files were changed."));
    }

    lines.into_string()
}

struct ResolvedTarget {
    path: PathBuf,
    components: &'static [&'static str],
    requested_agents: Vec<SkillAgent>,
    all_agents_for_path: Vec<SkillAgent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeafState {
    Absent,
    MatchesBundled,
    DiffersFromBundled,
}

enum TargetState {
    Safe(LeafState),
    Unsafe(String),
}

enum InstallPlan {
    Install,
    Overwrite,
    Unchanged,
    Refused(String),
}

enum UninstallPlan {
    Remove,
    NotInstalled,
    Refused(String),
}

fn normalize_crlf_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut iter = bytes.iter().copied().peekable();
    while let Some(byte) = iter.next() {
        if byte == b'\r' && iter.peek() == Some(&b'\n') {
            continue;
        }
        out.push(byte);
    }
    out
}

fn max_matching_raw_len(canonical_bytes: &[u8]) -> usize {
    let newline_count = canonical_bytes
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count();
    canonical_bytes.len().saturating_add(newline_count)
}

fn file_matches_canonical(
    path: &Path,
    meta: &fs::Metadata,
    canonical_bytes: &[u8],
) -> Result<bool, UpstrokeError> {
    let max_len = max_matching_raw_len(canonical_bytes);
    let max_len_u64 = u64::try_from(max_len).unwrap_or(u64::MAX);
    if meta.len() > max_len_u64 {
        return Ok(false);
    }

    let file = fs::File::open(path).map_err(|source| io_error(path, source))?;
    #[cfg(unix)]
    {
        let opened_meta = file.metadata().map_err(|source| io_error(path, source))?;
        if (opened_meta.dev(), opened_meta.ino()) != (meta.dev(), meta.ino()) {
            return Ok(false);
        }
    }

    read_canonical_comparison(file, meta.len(), max_len, canonical_bytes)
        .map_err(|source| io_error(path, source))
}

fn read_canonical_comparison(
    file: impl io::Read,
    raw_len: u64,
    max_len: usize,
    canonical_bytes: &[u8],
) -> io::Result<bool> {
    let initial_capacity = usize::try_from(raw_len).map_or(max_len, |len| len.min(max_len));
    let max_len_u64 = u64::try_from(max_len).unwrap_or(u64::MAX);
    let mut raw = Vec::with_capacity(initial_capacity);
    file.take(max_len_u64.saturating_add(1))
        .read_to_end(&mut raw)?;
    if raw.len() > max_len {
        return Ok(false);
    }
    Ok(normalize_crlf_bytes(&raw) == canonical_bytes)
}

#[cfg(any(windows, test))]
const fn has_reparse_attribute(attrs: u32) -> bool {
    attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(windows)]
fn is_reparse_point(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    has_reparse_attribute(meta.file_attributes())
}

#[cfg(not(windows))]
fn is_reparse_point(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

const fn relative_components(agent: SkillAgent, scope: SkillScope) -> &'static [&'static str] {
    match (agent, scope) {
        (SkillAgent::Claude, SkillScope::User | SkillScope::Project) => &CLAUDE_COMPONENTS,
        (SkillAgent::Codex, SkillScope::User | SkillScope::Project)
        | (SkillAgent::Antigravity, SkillScope::Project) => &AGENTS_COMPONENTS,
        (SkillAgent::Antigravity, SkillScope::User) => &ANTIGRAVITY_USER_COMPONENTS,
    }
}

const fn selection_includes(selection: AgentSelection, agent: SkillAgent) -> bool {
    match selection {
        AgentSelection::All => true,
        AgentSelection::Claude => matches!(agent, SkillAgent::Claude),
        AgentSelection::Codex => matches!(agent, SkillAgent::Codex),
        AgentSelection::Antigravity => matches!(agent, SkillAgent::Antigravity),
    }
}

fn join_components(anchor: &Path, components: &[&str]) -> PathBuf {
    let mut path = anchor.to_path_buf();
    for component in components {
        path.push(component);
    }
    path
}

fn sanitized_path(path: &Path) -> String {
    one_line(path.display().to_string())
}

fn sanitized_path_buf(path: &Path) -> PathBuf {
    PathBuf::from(sanitized_path(path))
}

fn join_agents(agents: &[SkillAgent]) -> String {
    agents
        .iter()
        .map(|agent| agent_name(*agent))
        .collect::<Vec<_>>()
        .join(", ")
}

fn fs_error(operation: &'static str, path: &Path, source: io::Error) -> UpstrokeError {
    UpstrokeError::Filesystem {
        operation,
        path: sanitized_path_buf(path),
        source,
    }
}

fn io_error(path: &Path, source: io::Error) -> UpstrokeError {
    UpstrokeError::Io {
        path: sanitized_path_buf(path),
        source,
    }
}

fn install_differs_reason(path: &Path) -> String {
    format!(
        "existing file at {} differs from this binary's bundled SKILL.md (for example local \
         edits or another upstroke version); re-run with --force to overwrite",
        sanitized_path(path)
    )
}

fn uninstall_differs_reason(path: &Path) -> String {
    format!(
        "file at {} differs from this binary's bundled SKILL.md (modified means differing from \
         this binary's bundled file, including local edits or older versions); re-run with \
         --force to remove",
        sanitized_path(path)
    )
}

fn resolve_anchor(scope: SkillScope, locations: &SkillLocations) -> Result<PathBuf, UpstrokeError> {
    let (label, raw_anchor) = match scope {
        SkillScope::User => match locations.home_dir.as_deref() {
            Some(dir) if !dir.as_os_str().is_empty() => ("user home directory", dir),
            _ => {
                return Err(UpstrokeError::Refused {
                    message: "cannot resolve user home directory for user-scoped skill paths"
                        .to_owned(),
                });
            }
        },
        SkillScope::Project => {
            if locations.project_dir.as_os_str().is_empty() {
                return Err(UpstrokeError::Refused {
                    message: "project directory path is empty for project-scoped skill paths"
                        .to_owned(),
                });
            }
            ("project directory", locations.project_dir.as_path())
        }
    };

    let canonical_anchor = match fs::canonicalize(raw_anchor) {
        Ok(canonical) => canonical,
        Err(source)
            if matches!(
                source.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "{label} {} does not exist or is not a directory",
                    sanitized_path(raw_anchor)
                ),
            });
        }
        Err(source) => return Err(io_error(raw_anchor, source)),
    };

    let meta = match fs::metadata(&canonical_anchor) {
        Ok(meta) => meta,
        Err(source)
            if matches!(
                source.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "{label} {} does not exist or is not a directory",
                    sanitized_path(&canonical_anchor)
                ),
            });
        }
        Err(source) => return Err(io_error(&canonical_anchor, source)),
    };

    if !meta.is_dir() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "{label} {} is not a directory",
                sanitized_path(&canonical_anchor)
            ),
        });
    }

    Ok(canonical_anchor)
}

fn resolve_targets(
    canonical_anchor: &Path,
    scope: SkillScope,
    selection: AgentSelection,
) -> Vec<ResolvedTarget> {
    let mut deduplicated: Vec<ResolvedTarget> = Vec::new();
    for agent in ALL_AGENTS {
        let components = relative_components(agent, scope);
        let path = join_components(canonical_anchor, components);
        let requested = selection_includes(selection, agent);
        if let Some(existing) = deduplicated.iter_mut().find(|entry| entry.path == path) {
            existing.all_agents_for_path.push(agent);
            if requested {
                existing.requested_agents.push(agent);
            }
        } else {
            let mut requested_agents = Vec::new();
            if requested {
                requested_agents.push(agent);
            }
            deduplicated.push(ResolvedTarget {
                path,
                components,
                requested_agents,
                all_agents_for_path: vec![agent],
            });
        }
    }
    deduplicated.retain(|entry| !entry.requested_agents.is_empty());
    deduplicated
}

fn inspect_target(
    canonical_anchor: &Path,
    components: &[&str],
    canonical_bytes: &[u8],
) -> Result<TargetState, UpstrokeError> {
    let mut cursor = canonical_anchor.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        cursor.push(component);
        let is_leaf = index + 1 == components.len();
        let meta = match fs::symlink_metadata(&cursor) {
            Ok(meta) => meta,
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(TargetState::Safe(LeafState::Absent));
            }
            Err(source) => return Err(io_error(&cursor, source)),
        };

        if is_reparse_point(&meta) {
            return Ok(TargetState::Unsafe(format!(
                "refusing to follow symlink or reparse point at {}",
                sanitized_path(&cursor)
            )));
        }

        if is_leaf {
            if !meta.is_file() {
                return Ok(TargetState::Unsafe(format!(
                    "refusing path {}: expected a regular file",
                    sanitized_path(&cursor)
                )));
            }
            return Ok(TargetState::Safe(
                if file_matches_canonical(&cursor, &meta, canonical_bytes)? {
                    LeafState::MatchesBundled
                } else {
                    LeafState::DiffersFromBundled
                },
            ));
        }

        if !meta.is_dir() {
            return Ok(TargetState::Unsafe(format!(
                "refusing path {}: expected a directory",
                sanitized_path(&cursor)
            )));
        }
    }

    Ok(TargetState::Safe(LeafState::Absent))
}

fn ensure_parent_dirs(
    canonical_anchor: &Path,
    parent_components: &[&str],
) -> Result<PathBuf, UpstrokeError> {
    let mut cursor = canonical_anchor.to_path_buf();
    for component in parent_components {
        cursor.push(component);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => verify_real_dir(&cursor, &meta)?,
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                match fs::create_dir(&cursor) {
                    Ok(()) => {}
                    Err(create_err) if create_err.kind() == io::ErrorKind::AlreadyExists => {
                        let meta = fs::symlink_metadata(&cursor)
                            .map_err(|source| io_error(&cursor, source))?;
                        verify_real_dir(&cursor, &meta)?;
                    }
                    Err(source) => {
                        return Err(fs_error("create skill directory", &cursor, source));
                    }
                }
            }
            Err(source) => return Err(io_error(&cursor, source)),
        }
    }
    verify_dir_inside_anchor(canonical_anchor, &cursor)?;
    Ok(cursor)
}

fn verify_real_dir(path: &Path, meta: &fs::Metadata) -> Result<(), UpstrokeError> {
    if is_reparse_point(meta) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing to follow symlink or reparse point at {}",
                sanitized_path(path)
            ),
        });
    }
    if !meta.is_dir() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing path {}: expected a directory",
                sanitized_path(path)
            ),
        });
    }
    Ok(())
}

fn verify_dir_inside_anchor(canonical_anchor: &Path, dir: &Path) -> Result<(), UpstrokeError> {
    let canonical_dir = match fs::canonicalize(dir) {
        Ok(canonical) => canonical,
        Err(source)
            if matches!(
                source.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "refusing path {}: parent directory is missing or not a directory",
                    sanitized_path(dir)
                ),
            });
        }
        Err(source) => return Err(io_error(dir, source)),
    };
    if !canonical_dir.starts_with(canonical_anchor) {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing path {}: resolved directory escapes anchor {}",
                sanitized_path(dir),
                sanitized_path(canonical_anchor)
            ),
        });
    }
    Ok(())
}

fn verify_existing_parent_dir_chain(
    canonical_anchor: &Path,
    parent_components: &[&str],
) -> Result<Option<PathBuf>, UpstrokeError> {
    let mut cursor = canonical_anchor.to_path_buf();
    for component in parent_components {
        cursor.push(component);
        let meta = match fs::symlink_metadata(&cursor) {
            Ok(meta) => meta,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(io_error(&cursor, source)),
        };
        verify_real_dir(&cursor, &meta)?;
    }
    verify_dir_inside_anchor(canonical_anchor, &cursor)?;
    Ok(Some(cursor))
}

fn verify_publish_parent(
    canonical_anchor: &Path,
    parent_components: &[&str],
    dest: &Path,
) -> Result<(), UpstrokeError> {
    if verify_existing_parent_dir_chain(canonical_anchor, parent_components)?.is_none() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing path {}: parent directory disappeared before publication",
                sanitized_path(dest)
            ),
        });
    }
    Ok(())
}

fn verify_publish_target(
    canonical_anchor: &Path,
    parent_components: &[&str],
    dest: &Path,
    bytes: &[u8],
    expected_existing: LeafState,
    force: bool,
) -> Result<(), UpstrokeError> {
    verify_publish_parent(canonical_anchor, parent_components, dest)?;
    match fs::symlink_metadata(dest) {
        Ok(meta) => {
            if is_reparse_point(&meta) {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "refusing to follow symlink or reparse point at {}",
                        sanitized_path(dest)
                    ),
                });
            }
            if !meta.is_file() {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "refusing path {}: expected a regular file",
                        sanitized_path(dest)
                    ),
                });
            }
            if !force {
                match expected_existing {
                    LeafState::Absent => return Err(file_appeared_after_preflight(dest)),
                    LeafState::MatchesBundled => {
                        if !file_matches_canonical(dest, &meta, bytes)? {
                            return Err(UpstrokeError::Refused {
                                message: format!(
                                    "refusing to overwrite {}: file changed after preflight; \
                                     re-run with --force to overwrite",
                                    sanitized_path(dest)
                                ),
                            });
                        }
                    }
                    LeafState::DiffersFromBundled => {
                        return Err(UpstrokeError::Refused {
                            message: install_differs_reason(dest),
                        });
                    }
                }
            }
            Ok(())
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(io_error(dest, source)),
    }
}

fn file_appeared_after_preflight(dest: &Path) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!(
            "refusing to overwrite {}: file appeared after preflight; \
             re-run with --force to overwrite",
            sanitized_path(dest)
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StagedIdentity {
    len: Option<u64>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

fn staged_identity_from_metadata(meta: &fs::Metadata, len: Option<u64>) -> StagedIdentity {
    #[cfg(not(unix))]
    let _ = meta;
    StagedIdentity {
        len,
        #[cfg(unix)]
        dev: meta.dev(),
        #[cfg(unix)]
        ino: meta.ino(),
    }
}

fn verify_staged_file(
    canonical_anchor: &Path,
    parent_components: &[&str],
    staged: &Path,
    expected: StagedIdentity,
    canonical_bytes: &[u8],
) -> Result<(), UpstrokeError> {
    if verify_existing_parent_dir_chain(canonical_anchor, parent_components)?.is_none() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing path {}: parent directory disappeared before publication",
                sanitized_path(staged)
            ),
        });
    }

    let meta = match fs::symlink_metadata(staged) {
        Ok(meta) => meta,
        Err(source) if source.kind() == io::ErrorKind::NotFound => {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "refusing to publish {}: staged file disappeared before publication",
                    sanitized_path(staged)
                ),
            });
        }
        Err(source) => return Err(io_error(staged, source)),
    };
    if is_reparse_point(&meta) || !meta.is_file() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing to publish {}: expected a regular staged file",
                sanitized_path(staged)
            ),
        });
    }
    if staged_identity_from_metadata(&meta, Some(meta.len())) != expected
        || !file_matches_canonical(staged, &meta, canonical_bytes)?
    {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing to publish {}: staged file changed before publication",
                sanitized_path(staged)
            ),
        });
    }
    Ok(())
}

fn staged_matches_for_cleanup(
    staged: &Path,
    expected: StagedIdentity,
    canonical_bytes: Option<&[u8]>,
) -> Result<bool, UpstrokeError> {
    staged_matches_for_cleanup_with_policy(staged, expected, canonical_bytes, cfg!(not(unix)))
}

fn staged_matches_for_cleanup_with_policy(
    staged: &Path,
    expected: StagedIdentity,
    canonical_bytes: Option<&[u8]>,
    require_verified_bytes_without_inode: bool,
) -> Result<bool, UpstrokeError> {
    if require_verified_bytes_without_inode && (expected.len.is_none() || canonical_bytes.is_none())
    {
        return Ok(false);
    }

    let meta = match fs::symlink_metadata(staged) {
        Ok(meta) => meta,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(source) => return Err(io_error(staged, source)),
    };
    if is_reparse_point(&meta) || !meta.is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    if (meta.dev(), meta.ino()) != (expected.dev, expected.ino) {
        return Ok(false);
    }
    if expected.len.is_some_and(|len| meta.len() != len) {
        return Ok(false);
    }

    match canonical_bytes {
        Some(bytes) => file_matches_canonical(staged, &meta, bytes),
        None => Ok(true),
    }
}

fn remove_verified_staged_file(
    canonical_anchor: &Path,
    parent_components: &[&str],
    staged: &Path,
    identity: Option<StagedIdentity>,
    bytes: &[u8],
) -> Result<(), UpstrokeError> {
    if verify_existing_parent_dir_chain(canonical_anchor, parent_components)?.is_none() {
        return Ok(());
    }
    let Some(identity) = identity else {
        return Ok(());
    };
    if !staged_matches_for_cleanup(staged, identity, identity.len.map(|_| bytes))? {
        return Ok(());
    }
    match fs::remove_file(staged) {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(fs_error("remove staged skill file", staged, source)),
    }
}

fn publish_via_create_new(dest: &Path, bytes: &[u8]) -> Result<(), UpstrokeError> {
    let mut file = match fs::File::create_new(dest) {
        Ok(file) => file,
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
            return Err(file_appeared_after_preflight(dest));
        }
        Err(source) => return Err(fs_error("publish skill file", dest, source)),
    };
    file.write_all(bytes)
        .map_err(|source| fs_error("publish skill file", dest, source))?;
    file.sync_all()
        .map_err(|source| fs_error("publish skill file", dest, source))
}

fn write_skill_file(
    canonical_anchor: &Path,
    components: &[&str],
    bytes: &[u8],
    expected_existing: LeafState,
    force: bool,
) -> Result<(), UpstrokeError> {
    write_skill_file_with(
        canonical_anchor,
        components,
        bytes,
        expected_existing,
        force,
        |_| Ok(()),
    )
}

/// Stages canonical bytes beside the target and invokes `before_rename` before
/// verifying the destination and staged file for publication.
fn write_skill_file_with(
    canonical_anchor: &Path,
    components: &[&str],
    bytes: &[u8],
    expected_existing: LeafState,
    force: bool,
    before_rename: impl FnOnce(&Path) -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
    write_skill_file_with_hooks(
        canonical_anchor,
        components,
        bytes,
        expected_existing,
        force,
        before_rename,
        |_, _| Ok(()),
    )
}

fn write_skill_file_with_hooks(
    canonical_anchor: &Path,
    components: &[&str],
    bytes: &[u8],
    expected_existing: LeafState,
    force: bool,
    before_verify: impl FnOnce(&Path) -> Result<(), UpstrokeError>,
    before_publish: impl FnOnce(&Path, &Path) -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
    write_skill_file_with_link_hook(
        canonical_anchor,
        components,
        bytes,
        expected_existing,
        force,
        (before_verify, before_publish),
        |staged, dest| fs::hard_link(staged, dest),
    )
}

fn write_skill_file_with_link_hook(
    canonical_anchor: &Path,
    components: &[&str],
    bytes: &[u8],
    expected_existing: LeafState,
    force: bool,
    (before_verify, before_publish): (
        impl FnOnce(&Path) -> Result<(), UpstrokeError>,
        impl FnOnce(&Path, &Path) -> Result<(), UpstrokeError>,
    ),
    link: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), UpstrokeError> {
    let Some((leaf_name, parent_components)) = components.split_last() else {
        return Err(UpstrokeError::Refused {
            message: "skill target path has no filename component".to_owned(),
        });
    };

    let parent_dir = ensure_parent_dirs(canonical_anchor, parent_components)?;
    let dest = parent_dir.join(leaf_name);
    let staged = parent_dir.join(format!(
        ".upstroke-skill-staged-{}.tmp",
        crate::ulid::ulid()
    ));

    let mut staged_file = fs::File::create_new(&staged)
        .map_err(|source| fs_error("stage skill file", &staged, source))?;
    let mut staged_identity = None;
    let write_result = (|| {
        let initial_meta = staged_file
            .metadata()
            .map_err(|source| io_error(&staged, source))?;
        staged_identity = Some(staged_identity_from_metadata(&initial_meta, None));

        staged_file
            .write_all(bytes)
            .map_err(|source| fs_error("stage skill file", &staged, source))?;
        staged_file
            .flush()
            .map_err(|source| fs_error("stage skill file", &staged, source))?;
        let written_meta = staged_file
            .metadata()
            .map_err(|source| io_error(&staged, source))?;
        if u64::try_from(bytes.len()) != Ok(written_meta.len()) {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "refusing to publish {}: staged file length differs from the intended length",
                    sanitized_path(&staged)
                ),
            });
        }
        let identity = staged_identity_from_metadata(&written_meta, Some(written_meta.len()));
        staged_identity = Some(identity);
        Ok(identity)
    })();

    // Close before path operations on Windows. The Unix handle pins the inode
    // through publication and cleanup, including when staging failed.
    #[cfg(not(unix))]
    drop(staged_file);

    let mut staged_handled = false;
    let publish_result = (|| -> Result<(), UpstrokeError> {
        let identity = write_result?;
        before_verify(&staged)?;
        verify_publish_target(
            canonical_anchor,
            parent_components,
            &dest,
            bytes,
            expected_existing,
            force,
        )?;
        verify_staged_file(
            canonical_anchor,
            parent_components,
            &staged,
            identity,
            bytes,
        )?;
        before_publish(&staged, &dest)?;

        let cleanup = if expected_existing == LeafState::Absent && !force {
            match link(&staged, &dest) {
                Ok(()) => {}
                Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(file_appeared_after_preflight(&dest));
                }
                Err(_) => {
                    if let Err(error) =
                        verify_publish_parent(canonical_anchor, parent_components, &dest)
                    {
                        // Leave staging in place when its parent chain fails verification.
                        staged_handled = true;
                        return Err(error);
                    }
                    publish_via_create_new(&dest, bytes)?;
                }
            }
            remove_verified_staged_file(
                canonical_anchor,
                parent_components,
                &staged,
                Some(identity),
                bytes,
            )
        } else {
            fs::rename(&staged, &dest)
                .map_err(|source| fs_error("publish skill file", &dest, source))?;
            Ok(())
        };
        // Successful publication either consumed the staged path or already
        // attempted its verified cleanup.
        staged_handled = true;
        cleanup
    })();

    let result = publish_result.map_err(|primary| {
        if staged_handled {
            primary
        } else {
            primary.with_cleanup(remove_verified_staged_file(
                canonical_anchor,
                parent_components,
                &staged,
                staged_identity,
                bytes,
            ))
        }
    });
    #[cfg(unix)]
    drop(staged_file);
    result
}

fn remove_skill_file(
    canonical_anchor: &Path,
    target: &ResolvedTarget,
    canonical_bytes: &[u8],
    force: bool,
) -> Result<TargetOutcome, UpstrokeError> {
    remove_skill_file_with(canonical_anchor, target, canonical_bytes, force, |_| Ok(()))
}

fn remove_skill_file_with(
    canonical_anchor: &Path,
    target: &ResolvedTarget,
    canonical_bytes: &[u8],
    force: bool,
    after_remove_file: impl FnOnce(&Path) -> Result<(), UpstrokeError>,
) -> Result<TargetOutcome, UpstrokeError> {
    remove_skill_file_with_hooks(
        canonical_anchor,
        target,
        canonical_bytes,
        force,
        |_| Ok(()),
        after_remove_file,
    )
}

fn remove_skill_file_with_hooks(
    canonical_anchor: &Path,
    target: &ResolvedTarget,
    canonical_bytes: &[u8],
    force: bool,
    before_remove_file: impl FnOnce(&Path) -> Result<(), UpstrokeError>,
    after_remove_file: impl FnOnce(&Path) -> Result<(), UpstrokeError>,
) -> Result<TargetOutcome, UpstrokeError> {
    let Some((_, parent_components)) = target.components.split_last() else {
        return Err(UpstrokeError::Refused {
            message: "skill target path has no filename component".to_owned(),
        });
    };

    match inspect_target(canonical_anchor, target.components, canonical_bytes)? {
        TargetState::Safe(LeafState::Absent) => return Ok(TargetOutcome::NotInstalled),
        TargetState::Unsafe(reason) => return Err(UpstrokeError::Refused { message: reason }),
        TargetState::Safe(LeafState::DiffersFromBundled) if !force => {
            return Err(UpstrokeError::Refused {
                message: uninstall_differs_reason(&target.path),
            });
        }
        TargetState::Safe(LeafState::MatchesBundled | LeafState::DiffersFromBundled) => {}
    }

    let Some(skill_dir) = verify_existing_parent_dir_chain(canonical_anchor, parent_components)?
    else {
        return Ok(TargetOutcome::NotInstalled);
    };
    before_remove_file(&target.path)?;

    if force {
        if verify_existing_parent_dir_chain(canonical_anchor, parent_components)?.is_none() {
            return Ok(TargetOutcome::NotInstalled);
        }
        match fs::remove_file(&target.path) {
            Ok(()) => {}
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(TargetOutcome::NotInstalled);
            }
            Err(source) => return Err(fs_error("remove skill file", &target.path, source)),
        }
    } else {
        let Some(skill_dir) =
            verify_existing_parent_dir_chain(canonical_anchor, parent_components)?
        else {
            return Ok(TargetOutcome::NotInstalled);
        };
        let staged_uninstall = unused_uninstall_stage(&skill_dir)?;
        if verify_existing_parent_dir_chain(canonical_anchor, parent_components)?.is_none() {
            return Ok(TargetOutcome::NotInstalled);
        }
        match fs::rename(&target.path, &staged_uninstall) {
            Ok(()) => {}
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(TargetOutcome::NotInstalled);
            }
            Err(source) => {
                return Err(fs_error(
                    "stage skill file for removal",
                    &target.path,
                    source,
                ));
            }
        }
        remove_staged_uninstall(
            canonical_anchor,
            parent_components,
            &staged_uninstall,
            &target.path,
            canonical_bytes,
        )?;
    }

    after_remove_file(&skill_dir)?;

    let dir_removed = match verify_existing_parent_dir_chain(canonical_anchor, parent_components)? {
        Some(verified_dir) => fs::remove_dir(&verified_dir).is_ok(),
        None => false,
    };

    Ok(TargetOutcome::Removed { dir_removed })
}

fn unused_uninstall_stage(skill_dir: &Path) -> Result<PathBuf, UpstrokeError> {
    for _ in 0..16 {
        let candidate = skill_dir.join(format!(
            ".upstroke-skill-uninstall-{}.tmp",
            crate::ulid::ulid()
        ));
        match fs::symlink_metadata(&candidate) {
            Ok(_) => {}
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(candidate),
            Err(source) => return Err(io_error(&candidate, source)),
        }
    }
    Err(fs_error(
        "choose staged uninstall path",
        skill_dir,
        io::ErrorKind::AlreadyExists.into(),
    ))
}

fn verify_uninstall_parent(
    canonical_anchor: &Path,
    parent_components: &[&str],
    staged: &Path,
) -> Result<(), UpstrokeError> {
    if verify_existing_parent_dir_chain(canonical_anchor, parent_components)?.is_none() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing path {}: parent directory disappeared during staged uninstall",
                sanitized_path(staged)
            ),
        });
    }
    Ok(())
}

fn remove_staged_uninstall(
    canonical_anchor: &Path,
    parent_components: &[&str],
    staged: &Path,
    dest: &Path,
    canonical_bytes: &[u8],
) -> Result<(), UpstrokeError> {
    verify_uninstall_parent(canonical_anchor, parent_components, staged)?;
    let meta = match fs::symlink_metadata(staged) {
        Ok(meta) => meta,
        Err(source) if source.kind() == io::ErrorKind::NotFound => {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "refusing path {}: staged uninstall file disappeared before verification",
                    sanitized_path(staged)
                ),
            });
        }
        Err(source) => return Err(io_error(staged, source)),
    };
    if is_reparse_point(&meta) || !meta.is_file() {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing path {}: expected a regular staged uninstall file",
                sanitized_path(staged)
            ),
        });
    }

    let mut staged_handle = fs::File::open(staged).map_err(|source| io_error(staged, source))?;
    let handle_meta = staged_handle
        .metadata()
        .map_err(|source| io_error(staged, source))?;
    let handle_matches = !is_reparse_point(&handle_meta) && handle_meta.is_file();
    #[cfg(unix)]
    let handle_matches =
        handle_matches && (handle_meta.dev(), handle_meta.ino()) == (meta.dev(), meta.ino());
    if !handle_matches {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing path {}: staged uninstall file changed before opening",
                sanitized_path(staged)
            ),
        });
    }

    let staged_id = staged_identity_from_metadata(&handle_meta, Some(handle_meta.len()));
    let matching = read_canonical_comparison(
        &mut staged_handle,
        handle_meta.len(),
        max_matching_raw_len(canonical_bytes),
        canonical_bytes,
    )
    .map_err(|source| io_error(staged, source))?;
    if !matching {
        return restore_staged_uninstall(
            canonical_anchor,
            parent_components,
            staged,
            dest,
            staged_id,
            &mut staged_handle,
        );
    }

    verify_uninstall_parent(canonical_anchor, parent_components, staged)?;
    if !staged_matches_for_cleanup(staged, staged_id, Some(canonical_bytes))?
        || !staged_uninstall_path_matches(staged, staged_id)
    {
        return Err(UpstrokeError::Refused {
            message: format!(
                "refusing path {}: staged uninstall file changed before removal",
                sanitized_path(staged)
            ),
        });
    }
    verify_uninstall_parent(canonical_anchor, parent_components, staged)?;
    // On Unix the handle keeps the verified inode from recycling through unlink.
    #[cfg(not(unix))]
    drop(staged_handle);
    unlink_staged_uninstall(staged)
}

fn unlink_staged_uninstall(staged: &Path) -> Result<(), UpstrokeError> {
    match fs::remove_file(staged) {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(fs_error(
            "remove staged uninstall skill file",
            staged,
            source,
        )),
    }
}

struct UninstallRestore<'a> {
    canonical_anchor: &'a Path,
    parent_components: &'a [&'a str],
    staged: &'a Path,
    dest: &'a Path,
    id: StagedIdentity,
}

fn files_have_identical_bytes(left: &mut fs::File, right: &mut fs::File) -> io::Result<bool> {
    left.rewind()?;
    right.rewind()?;
    const CHUNK_SIZE: usize = 8192;
    let mut left_bytes = [0; CHUNK_SIZE];
    let mut right_bytes = [0; CHUNK_SIZE];
    let read_chunk = |file: &mut fs::File, mut buffer: &mut [u8]| -> io::Result<usize> {
        let capacity = buffer.len();
        io::copy(&mut file.take(capacity as u64), &mut buffer)?;
        Ok(capacity - buffer.len())
    };
    loop {
        let left_len = read_chunk(left, &mut left_bytes)?;
        let right_len = read_chunk(right, &mut right_bytes)?;
        if left_len != right_len || left_bytes.get(..left_len) != right_bytes.get(..right_len) {
            return Ok(false);
        }
        if left_len < CHUNK_SIZE {
            return Ok(true);
        }
    }
}

fn uninstall_restore_parent_is_verified(restore: &UninstallRestore<'_>) -> bool {
    matches!(
        verify_existing_parent_dir_chain(restore.canonical_anchor, restore.parent_components),
        Ok(Some(_))
    )
}

fn staged_uninstall_metadata_matches(meta: &fs::Metadata, id: StagedIdentity) -> bool {
    !is_reparse_point(meta)
        && meta.is_file()
        && staged_identity_from_metadata(meta, Some(meta.len())) == id
}

fn staged_uninstall_path_matches(path: &Path, id: StagedIdentity) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| staged_uninstall_metadata_matches(&meta, id))
}

fn open_verified_staged_backup(
    restore: &UninstallRestore<'_>,
    staged_handle: &mut fs::File,
    compare_bytes: impl FnOnce(&mut fs::File, &mut fs::File) -> io::Result<bool>,
) -> Option<fs::File> {
    if !uninstall_restore_parent_is_verified(restore)
        || !staged_uninstall_path_matches(restore.staged, restore.id)
    {
        return None;
    }
    // An unreadable or unverifiable backup gets the same fail-closed diagnostic
    // as a missing one. Reopen the current path for each verification.
    let mut backup = fs::File::open(restore.staged).ok()?;
    if !staged_uninstall_metadata_matches(&backup.metadata().ok()?, restore.id)
        || !matches!(compare_bytes(&mut backup, staged_handle), Ok(true))
    {
        return None;
    }
    // A long comparison can overlap a parent swap even when the leaf still
    // resolves to the same inode. Check the full chain again before using it.
    (staged_uninstall_path_matches(restore.staged, restore.id)
        && uninstall_restore_parent_is_verified(restore))
    .then_some(backup)
}

fn verify_retained_backup_matches_staged_handle(
    restore: &UninstallRestore<'_>,
    staged_handle: &mut fs::File,
) -> bool {
    open_verified_staged_backup(restore, staged_handle, files_have_identical_bytes).is_some()
}

fn unverified_backup_message(restore: &UninstallRestore<'_>) -> String {
    format!(
        "{}; staged backup at {} is missing or could not be verified",
        uninstall_differs_reason(restore.dest),
        sanitized_path(restore.staged)
    )
}

fn backup_refusal_message(
    restore: &UninstallRestore<'_>,
    staged_handle: &mut fs::File,
    newer_exists: bool,
) -> String {
    if !verify_retained_backup_matches_staged_handle(restore, staged_handle) {
        return unverified_backup_message(restore);
    }
    let reason = uninstall_differs_reason(restore.dest);
    let backup = sanitized_path(restore.staged);
    if newer_exists {
        format!(
            "{reason}; newer file exists at {}, edited copy preserved at {backup}",
            sanitized_path(restore.dest)
        )
    } else {
        format!("{reason}; edited copy preserved at {backup}")
    }
}

fn restore_staged_uninstall(
    canonical_anchor: &Path,
    parent_components: &[&str],
    staged: &Path,
    dest: &Path,
    staged_id: StagedIdentity,
    staged_handle: &mut fs::File,
) -> Result<(), UpstrokeError> {
    restore_staged_uninstall_with(
        canonical_anchor,
        parent_components,
        staged,
        dest,
        staged_id,
        staged_handle,
        |_, _| Ok(()),
    )
}

fn restore_staged_uninstall_with(
    canonical_anchor: &Path,
    parent_components: &[&str],
    staged: &Path,
    dest: &Path,
    staged_id: StagedIdentity,
    staged_handle: &mut fs::File,
    before_final_check: impl FnOnce(&Path, &Path) -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
    let restore = UninstallRestore {
        canonical_anchor,
        parent_components,
        staged,
        dest,
        id: staged_id,
    };
    restore_staged_uninstall_using(
        &restore,
        staged_handle,
        |staged, dest| fs::hard_link(staged, dest),
        before_final_check,
    )
}

fn restore_staged_uninstall_using(
    restore: &UninstallRestore<'_>,
    staged_handle: &mut fs::File,
    link: impl FnOnce(&Path, &Path) -> io::Result<()>,
    before_final_check: impl FnOnce(&Path, &Path) -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
    if !verify_retained_backup_matches_staged_handle(restore, staged_handle) {
        return Err(UpstrokeError::Refused {
            message: unverified_backup_message(restore),
        });
    }
    match link(restore.staged, restore.dest) {
        Ok(()) => finish_uninstall_restore(restore, staged_handle, before_final_check),
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
            Err(uninstall_restore_error(restore, staged_handle, source))
        }
        Err(_) => {
            restore_staged_uninstall_via_create_new_with(restore, staged_handle, before_final_check)
        }
    }
}

fn uninstall_restore_error(
    restore: &UninstallRestore<'_>,
    staged_handle: &mut fs::File,
    source: io::Error,
) -> UpstrokeError {
    let newer_exists = source.kind() == io::ErrorKind::AlreadyExists;
    let refusal = UpstrokeError::Refused {
        message: backup_refusal_message(restore, staged_handle, newer_exists),
    };
    if newer_exists {
        refusal
    } else {
        refusal.with_cleanup(Err(fs_error(
            "restore modified skill file",
            restore.dest,
            source,
        )))
    }
}

fn restore_staged_uninstall_via_create_new_with(
    restore: &UninstallRestore<'_>,
    staged_handle: &mut fs::File,
    before_final_check: impl FnOnce(&Path, &Path) -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
    // Reopen after the failed hard-link attempt. Copy from the handle that
    // passed this comparison against the pinned edit.
    let Some(mut src) =
        open_verified_staged_backup(restore, staged_handle, files_have_identical_bytes)
    else {
        return Err(UpstrokeError::Refused {
            message: unverified_backup_message(restore),
        });
    };
    if src.rewind().is_err()
        || !staged_uninstall_path_matches(restore.staged, restore.id)
        || !uninstall_restore_parent_is_verified(restore)
    {
        return Err(UpstrokeError::Refused {
            message: unverified_backup_message(restore),
        });
    }

    let mut dst = match fs::File::create_new(restore.dest) {
        Ok(dst) => dst,
        Err(source) => return Err(uninstall_restore_error(restore, staged_handle, source)),
    };
    let copied = io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all());
    drop(dst);
    drop(src);
    if let Err(source) = copied {
        let refusal = UpstrokeError::Refused {
            message: backup_refusal_message(restore, staged_handle, false),
        };
        return Err(refusal.with_cleanup(Err(fs_error(
            "restore modified skill file",
            restore.dest,
            source,
        ))));
    }
    finish_uninstall_restore(restore, staged_handle, before_final_check)
}

#[cfg(unix)]
fn restored_destination_is_verified(
    restore: &UninstallRestore<'_>,
    staged_handle: &mut fs::File,
) -> bool {
    let Ok(meta) = fs::symlink_metadata(restore.dest) else {
        return false;
    };
    if is_reparse_point(&meta) || !meta.is_file() {
        return false;
    }
    let dest_id = staged_identity_from_metadata(&meta, Some(meta.len()));
    let Ok(mut dest_file) = fs::File::open(restore.dest) else {
        return false;
    };
    dest_file
        .metadata()
        .is_ok_and(|opened| staged_uninstall_metadata_matches(&opened, dest_id))
        && matches!(
            files_have_identical_bytes(&mut dest_file, staged_handle),
            Ok(true)
        )
        && staged_uninstall_path_matches(restore.staged, restore.id)
        && staged_uninstall_path_matches(restore.dest, dest_id)
        && uninstall_restore_parent_is_verified(restore)
}

fn finish_uninstall_restore(
    restore: &UninstallRestore<'_>,
    staged_handle: &mut fs::File,
    before_final_check: impl FnOnce(&Path, &Path) -> Result<(), UpstrokeError>,
) -> Result<(), UpstrokeError> {
    before_final_check(restore.dest, restore.staged)?;
    // Verify the backup first so the destination byte check is the last long
    // read before unlink. The original Unix handle pins the staged inode.
    #[cfg(unix)]
    if verify_retained_backup_matches_staged_handle(restore, staged_handle)
        && restored_destination_is_verified(restore, staged_handle)
    {
        return match unlink_staged_uninstall(restore.staged) {
            Ok(()) => Err(UpstrokeError::Refused {
                message: uninstall_differs_reason(restore.dest),
            }),
            Err(cleanup) => Err(UpstrokeError::Refused {
                message: backup_refusal_message(restore, staged_handle, false),
            }
            .with_cleanup(Err(cleanup))),
        };
    }
    Err(UpstrokeError::Refused {
        message: backup_refusal_message(restore, staged_handle, false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rundir::scratch_tree::ScratchTree;

    #[cfg(unix)]
    struct RestoreDirectoryPermissions<'a>(&'a Path);

    #[cfg(unix)]
    impl Drop for RestoreDirectoryPermissions<'_> {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt as _;

            fs::set_permissions(self.0, fs::Permissions::from_mode(0o755))
                .expect("restore scratch directory permissions");
        }
    }

    fn scratch(tag: &str) -> ScratchTree {
        let parent = std::env::temp_dir();
        match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        }
    }

    #[test]
    fn embedded_skill_has_valid_frontmatter_and_canonical_lf() {
        let raw = embedded_skill_markdown();
        assert!(!raw.is_empty(), "embedded SKILL.md must not be empty");
        assert!(
            raw.starts_with("---\n"),
            "embedded SKILL.md must begin with YAML frontmatter delimiter"
        );
        let after_open = raw
            .strip_prefix("---\n")
            .expect("frontmatter opening checked above");
        let (frontmatter, body) = after_open
            .split_once("\n---\n")
            .expect("embedded SKILL.md must close YAML frontmatter");
        assert!(
            frontmatter.lines().any(|line| line == "name: upstroke"),
            "frontmatter must declare `name: upstroke`: {frontmatter}"
        );
        assert!(
            frontmatter
                .lines()
                .any(|line| line.starts_with("description:") && line.len() > "description:".len()),
            "frontmatter must declare a non-empty `description:`: {frontmatter}"
        );
        assert!(
            frontmatter
                .lines()
                .any(|line| line == "license: Apache-2.0"),
            "frontmatter must declare `license: Apache-2.0`: {frontmatter}"
        );
        assert!(!body.trim().is_empty(), "skill body must not be empty");

        let canonical = canonical_skill_bytes();
        assert!(
            !canonical.windows(2).any(|pair| pair == b"\r\n"),
            "canonical bytes must not contain CRLF"
        );
        assert!(
            !canonical.contains(&b'\r'),
            "embedded SKILL.md must not contain stray CR bytes"
        );
        assert_eq!(
            normalize_crlf_bytes(b"line1\r\nline2\rline3\r\r\nend\r"),
            b"line1\nline2\rline3\r\nend\r",
            "CRLF normalizes to LF while lone CR bytes remain untouched"
        );
    }

    #[test]
    fn target_paths_match_r317_for_all_agents_and_scopes() {
        let home_tree = scratch("skill-paths-home");
        let project_tree = scratch("skill-paths-project");
        let canonical_home = fs::canonicalize(home_tree.path()).expect("canonical home");
        let canonical_project = fs::canonicalize(project_tree.path()).expect("canonical project");
        let locations = SkillLocations {
            home_dir: Some(home_tree.path().to_path_buf()),
            project_dir: project_tree.path().to_path_buf(),
        };

        assert_eq!(agent_name(SkillAgent::Claude), "claude");
        assert_eq!(agent_name(SkillAgent::Codex), "codex");
        assert_eq!(agent_name(SkillAgent::Antigravity), "antigravity");

        let user_all = status(&StatusOptions {
            agent: AgentSelection::All,
            scope: SkillScope::User,
            locations: locations.clone(),
        })
        .expect("user all status");
        assert_eq!(user_all.targets.len(), 3);
        assert_eq!(
            user_all.targets[0].path,
            canonical_home
                .join(".claude")
                .join("skills")
                .join("upstroke")
                .join("SKILL.md")
        );
        assert_eq!(
            user_all.targets[0].requested_agents,
            vec![SkillAgent::Claude]
        );
        assert_eq!(
            user_all.targets[0].all_agents_for_path,
            vec![SkillAgent::Claude]
        );
        assert_eq!(
            user_all.targets[1].path,
            canonical_home
                .join(".agents")
                .join("skills")
                .join("upstroke")
                .join("SKILL.md")
        );
        assert_eq!(
            user_all.targets[1].requested_agents,
            vec![SkillAgent::Codex]
        );
        assert_eq!(
            user_all.targets[1].all_agents_for_path,
            vec![SkillAgent::Codex]
        );
        assert_eq!(
            user_all.targets[2].path,
            canonical_home
                .join(".gemini")
                .join("config")
                .join("skills")
                .join("upstroke")
                .join("SKILL.md")
        );
        assert_eq!(
            user_all.targets[2].requested_agents,
            vec![SkillAgent::Antigravity]
        );
        assert_eq!(
            user_all.targets[2].all_agents_for_path,
            vec![SkillAgent::Antigravity]
        );

        let project_all = status(&StatusOptions {
            agent: AgentSelection::All,
            scope: SkillScope::Project,
            locations: locations.clone(),
        })
        .expect("project all status");
        assert_eq!(project_all.targets.len(), 2);
        assert_eq!(
            project_all.targets[0].path,
            canonical_project
                .join(".claude")
                .join("skills")
                .join("upstroke")
                .join("SKILL.md")
        );
        assert_eq!(
            project_all.targets[0].requested_agents,
            vec![SkillAgent::Claude]
        );
        assert_eq!(
            project_all.targets[0].all_agents_for_path,
            vec![SkillAgent::Claude]
        );
        assert_eq!(
            project_all.targets[1].path,
            canonical_project
                .join(".agents")
                .join("skills")
                .join("upstroke")
                .join("SKILL.md")
        );
        assert_eq!(
            project_all.targets[1].requested_agents,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );
        assert_eq!(
            project_all.targets[1].all_agents_for_path,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );

        let project_codex = status(&StatusOptions {
            agent: AgentSelection::Codex,
            scope: SkillScope::Project,
            locations: locations.clone(),
        })
        .expect("project codex status");
        assert_eq!(project_codex.targets.len(), 1);
        assert_eq!(
            project_codex.targets[0].requested_agents,
            vec![SkillAgent::Codex]
        );
        assert_eq!(
            project_codex.targets[0].all_agents_for_path,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );

        let project_antigravity = status(&StatusOptions {
            agent: AgentSelection::Antigravity,
            scope: SkillScope::Project,
            locations,
        })
        .expect("project antigravity status");
        assert_eq!(project_antigravity.targets.len(), 1);
        assert_eq!(
            project_antigravity.targets[0].path,
            project_codex.targets[0].path
        );
        assert_eq!(
            project_antigravity.targets[0].requested_agents,
            vec![SkillAgent::Antigravity]
        );
        assert_eq!(
            project_antigravity.targets[0].all_agents_for_path,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );
    }

    #[test]
    fn windows_reparse_attribute_bitmask_matches_0x400() {
        assert_eq!(FILE_ATTRIBUTE_REPARSE_POINT, 0x0000_0400);
        assert!(!has_reparse_attribute(0));
        assert!(has_reparse_attribute(0x0000_0400));
        assert!(has_reparse_attribute(0x0000_0010 | 0x0000_0400));
        assert!(!has_reparse_attribute(0xFFFF_FBFF));
    }

    fn to_crlf(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 16);
        for &byte in bytes {
            if byte == b'\n' {
                out.push(b'\r');
            }
            out.push(byte);
        }
        out
    }

    fn staged_files_in(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .expect("list skill directory")
            .map(|entry| {
                entry
                    .expect("read skill directory entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.starts_with(".upstroke-skill-staged-"))
            .collect()
    }

    #[test]
    fn crlf_normalization_treats_autocrlf_copy_as_up_to_date_and_always_writes_lf() {
        let home = scratch("skill-crlf-home");
        let project = scratch("skill-crlf-project");
        let locations = SkillLocations {
            home_dir: Some(home.path().to_path_buf()),
            project_dir: project.path().to_path_buf(),
        };
        let canonical = canonical_skill_bytes();

        let installed = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("fresh install");
        assert!(!report_refused(&installed));
        assert_eq!(installed.targets.len(), 1);
        assert_eq!(installed.targets[0].outcome, TargetOutcome::Installed);
        let skill_path = installed.targets[0].path.clone();

        let on_disk = fs::read(&skill_path).expect("read installed skill");
        assert!(
            !on_disk.contains(&b'\r'),
            "fresh install must write zero CR bytes"
        );
        assert_eq!(on_disk, canonical);

        let crlf_bytes = to_crlf(&canonical);
        assert!(
            crlf_bytes.windows(2).any(|pair| pair == b"\r\n"),
            "test fixture must contain CRLF sequences"
        );
        fs::write(&skill_path, &crlf_bytes).expect("rewrite skill with CRLF endings");

        let checked = status(&StatusOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            locations: locations.clone(),
        })
        .expect("status on CRLF copy");
        assert_eq!(checked.targets.len(), 1);
        assert_eq!(checked.targets[0].outcome, TargetOutcome::UpToDate);

        let repeat = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("install on CRLF copy");
        assert!(!report_refused(&repeat));
        assert_eq!(repeat.targets[0].outcome, TargetOutcome::Unchanged);

        let removed = uninstall(&UninstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("uninstall on CRLF copy");
        assert!(!report_refused(&removed));
        assert_eq!(
            removed.targets[0].outcome,
            TargetOutcome::Removed { dir_removed: true }
        );
        assert!(!skill_path.exists());

        let reinstalled = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("reinstall skill");
        assert_eq!(reinstalled.targets[0].outcome, TargetOutcome::Installed);

        let mut bare_cr = canonical.clone();
        let first_lf = bare_cr
            .iter()
            .position(|&byte| byte == b'\n')
            .expect("canonical skill has LF");
        bare_cr[first_lf] = b'\r';
        let invalid_utf8: Vec<u8> = vec![0xFF, 0xFE, 0x00, 0x80, b'\n'];
        for (label, bytes) in [("bare CR", bare_cr), ("invalid UTF-8", invalid_utf8)] {
            fs::write(&skill_path, &bytes).expect("write non-matching bytes");

            let checked = status(&StatusOptions {
                agent: AgentSelection::Claude,
                scope: SkillScope::User,
                locations: locations.clone(),
            })
            .expect("status on differing bytes");
            assert_eq!(
                checked.targets[0].outcome,
                TargetOutcome::Modified,
                "{label} must report Modified"
            );

            let refused_install = install(&InstallOptions {
                agent: AgentSelection::Claude,
                scope: SkillScope::User,
                dry_run: false,
                force: false,
                locations: locations.clone(),
            })
            .expect("install without force returns refusal report");
            assert!(
                report_refused(&refused_install),
                "{label}: install without --force must refuse"
            );
            assert!(
                matches!(
                    &refused_install.targets[0].outcome,
                    TargetOutcome::Refused { reason } if reason.contains("--force")
                ),
                "{label}: {:?}",
                refused_install.targets[0].outcome
            );
            assert_eq!(
                fs::read(&skill_path).expect("read untouched file after refused install"),
                bytes,
                "{label}: refused install must not modify file"
            );

            let refused_uninstall = uninstall(&UninstallOptions {
                agent: AgentSelection::Claude,
                scope: SkillScope::User,
                dry_run: false,
                force: false,
                locations: locations.clone(),
            })
            .expect("uninstall without force returns refusal report");
            assert!(
                report_refused(&refused_uninstall),
                "{label}: uninstall without --force must refuse"
            );
            assert!(
                matches!(
                    &refused_uninstall.targets[0].outcome,
                    TargetOutcome::Refused { reason } if reason.contains("--force")
                ),
                "{label}: {:?}",
                refused_uninstall.targets[0].outcome
            );
            assert_eq!(
                fs::read(&skill_path).expect("read untouched file after refused uninstall"),
                bytes,
                "{label}: refused uninstall must not delete file"
            );
        }

        let forced = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: true,
            locations,
        })
        .expect("forced overwrite");
        assert!(!report_refused(&forced));
        assert_eq!(forced.targets[0].outcome, TargetOutcome::Overwritten);
        let rewritten = fs::read(&skill_path).expect("read forced skill");
        assert!(!rewritten.contains(&b'\r'));
        assert_eq!(rewritten, canonical);
    }

    #[test]
    fn project_scope_deduplicates_shared_agents_path_and_reports_sharing_for_single_agent_ops() {
        let project = scratch("skill-shared-project");
        let canonical_project = fs::canonicalize(project.path()).expect("canonical project");
        let locations = SkillLocations {
            home_dir: None,
            project_dir: project.path().to_path_buf(),
        };

        let claude_path = canonical_project
            .join(".claude")
            .join("skills")
            .join("upstroke")
            .join("SKILL.md");
        let agents_path = canonical_project
            .join(".agents")
            .join("skills")
            .join("upstroke")
            .join("SKILL.md");

        let all_installed = install(&InstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("project all install");
        assert!(!report_refused(&all_installed));
        assert_eq!(all_installed.targets.len(), 2);
        assert_eq!(all_installed.targets[0].path, claude_path);
        assert_eq!(
            all_installed.targets[0].requested_agents,
            vec![SkillAgent::Claude]
        );
        assert_eq!(
            all_installed.targets[0].all_agents_for_path,
            vec![SkillAgent::Claude]
        );
        assert_eq!(all_installed.targets[0].outcome, TargetOutcome::Installed);
        assert_eq!(all_installed.targets[1].path, agents_path);
        assert_eq!(
            all_installed.targets[1].requested_agents,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );
        assert_eq!(
            all_installed.targets[1].all_agents_for_path,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );
        assert_eq!(all_installed.targets[1].outcome, TargetOutcome::Installed);

        let cleaned = uninstall(&UninstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("project all uninstall");
        assert!(!report_refused(&cleaned));
        assert!(!agents_path.exists());

        let codex_installed = install(&InstallOptions {
            agent: AgentSelection::Codex,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("single-agent codex project install");
        assert_eq!(codex_installed.targets.len(), 1);
        assert_eq!(codex_installed.targets[0].path, agents_path);
        assert_eq!(
            codex_installed.targets[0].requested_agents,
            vec![SkillAgent::Codex]
        );
        assert_eq!(
            codex_installed.targets[0].all_agents_for_path,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );
        assert_eq!(codex_installed.targets[0].outcome, TargetOutcome::Installed);
        let install_rendered = render_report(&codex_installed);
        assert!(
            install_rendered.contains("shared with antigravity"),
            "single-agent codex install must note antigravity sharing: {install_rendered}"
        );

        let codex_status = status(&StatusOptions {
            agent: AgentSelection::Codex,
            scope: SkillScope::Project,
            locations: locations.clone(),
        })
        .expect("single-agent codex project status");
        assert_eq!(codex_status.targets.len(), 1);
        assert_eq!(
            codex_status.targets[0].all_agents_for_path,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );
        assert_eq!(codex_status.targets[0].outcome, TargetOutcome::UpToDate);
        let status_rendered = render_report(&codex_status);
        assert!(
            status_rendered.contains("shared with antigravity"),
            "single-agent codex status must note antigravity sharing: {status_rendered}"
        );

        let codex_uninstall_dry = uninstall(&UninstallOptions {
            agent: AgentSelection::Codex,
            scope: SkillScope::Project,
            dry_run: true,
            force: false,
            locations: locations.clone(),
        })
        .expect("single-agent codex project uninstall dry-run");
        assert_eq!(codex_uninstall_dry.targets.len(), 1);
        assert_eq!(
            codex_uninstall_dry.targets[0].all_agents_for_path,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );
        assert_eq!(
            codex_uninstall_dry.targets[0].outcome,
            TargetOutcome::WouldRemove
        );
        let dry_rendered = render_report(&codex_uninstall_dry);
        assert!(
            dry_rendered.contains("shared with antigravity")
                && dry_rendered.contains("also affects shared agent(s): antigravity"),
            "single-agent codex uninstall --dry-run must warn about antigravity: {dry_rendered}"
        );
        assert!(
            agents_path.is_file(),
            "uninstall --dry-run must not remove file"
        );

        let codex_uninstalled = uninstall(&UninstallOptions {
            agent: AgentSelection::Codex,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("single-agent codex project uninstall");
        assert_eq!(codex_uninstalled.targets.len(), 1);
        assert_eq!(
            codex_uninstalled.targets[0].all_agents_for_path,
            vec![SkillAgent::Codex, SkillAgent::Antigravity]
        );
        assert_eq!(
            codex_uninstalled.targets[0].outcome,
            TargetOutcome::Removed { dir_removed: true }
        );
        let uninstall_rendered = render_report(&codex_uninstalled);
        assert!(
            uninstall_rendered.contains("(shared with antigravity)")
                && uninstall_rendered.contains("also affects shared agent(s): antigravity"),
            "single-agent codex uninstall must warn about antigravity: {uninstall_rendered}"
        );
        assert!(!agents_path.exists());

        let codex_uninstall_absent = uninstall(&UninstallOptions {
            agent: AgentSelection::Codex,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("single-agent codex project uninstall when absent");
        assert!(!report_refused(&codex_uninstall_absent));
        assert_eq!(
            codex_uninstall_absent
                .targets
                .first()
                .expect("single target")
                .outcome,
            TargetOutcome::NotInstalled
        );
        let absent_rendered = render_report(&codex_uninstall_absent);
        assert!(
            absent_rendered.contains("(shared with antigravity)"),
            "NotInstalled report must still retain sharing suffix: {absent_rendered}"
        );
        assert!(
            !absent_rendered.contains("also affects shared agent(s)"),
            "NotInstalled uninstall must not emit shared-agent removal note: {absent_rendered}"
        );

        let agents_upstroke = agents_path
            .parent()
            .expect("agents SKILL.md has upstroke parent");
        fs::create_dir_all(agents_upstroke).expect("recreate agents upstroke dir");
        fs::write(&agents_path, b"modified shared skill").expect("write modified shared skill");
        let codex_uninstall_refused = uninstall(&UninstallOptions {
            agent: AgentSelection::Codex,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("single-agent codex project uninstall refused without force");
        assert!(report_refused(&codex_uninstall_refused));
        assert!(matches!(
            codex_uninstall_refused
                .targets
                .first()
                .expect("single target")
                .outcome,
            TargetOutcome::Refused { .. }
        ));
        let refused_rendered = render_report(&codex_uninstall_refused);
        assert!(
            refused_rendered.contains("(shared with antigravity)")
                && refused_rendered.contains("no files were changed."),
            "Refused report must keep sharing suffix and no-change note: {refused_rendered}"
        );
        assert!(
            !refused_rendered.contains("also affects shared agent(s)"),
            "Refused uninstall must not emit shared-agent removal note: {refused_rendered}"
        );

        let reinstalled = install(&InstallOptions {
            agent: AgentSelection::Codex,
            scope: SkillScope::Project,
            dry_run: false,
            force: true,
            locations: locations.clone(),
        })
        .expect("reinstall codex with force");
        assert_eq!(
            reinstalled.targets.first().expect("single target").outcome,
            TargetOutcome::Overwritten
        );
        let sibling_file = agents_upstroke.join("extra.txt");
        fs::write(&sibling_file, b"keep sibling").expect("write sibling file");
        let codex_uninstall_partial = uninstall(&UninstallOptions {
            agent: AgentSelection::Codex,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations,
        })
        .expect("single-agent codex project uninstall with sibling");
        assert!(!report_refused(&codex_uninstall_partial));
        assert_eq!(
            codex_uninstall_partial
                .targets
                .first()
                .expect("single target")
                .outcome,
            TargetOutcome::Removed { dir_removed: false }
        );
        let partial_rendered = render_report(&codex_uninstall_partial);
        assert!(
            partial_rendered.contains("(shared with antigravity)")
                && partial_rendered.contains("also affects shared agent(s): antigravity"),
            "Removed {{ dir_removed: false }} uninstall must warn about antigravity: \
             {partial_rendered}"
        );
        assert!(!agents_path.exists());
        assert!(sibling_file.is_file());
    }

    #[test]
    fn missing_or_non_directory_anchor_refuses_fail_closed() {
        let root = scratch("skill-bad-anchor");
        let missing = root.path().join("does-not-exist");
        let regular_file = root.path().join("not-a-directory");
        fs::write(&regular_file, b"anchor file").expect("write regular file anchor");

        let cases = [
            (
                "user home_dir None",
                SkillScope::User,
                SkillLocations {
                    home_dir: None,
                    project_dir: root.path().to_path_buf(),
                },
            ),
            (
                "user home_dir empty PathBuf",
                SkillScope::User,
                SkillLocations {
                    home_dir: Some(PathBuf::new()),
                    project_dir: root.path().to_path_buf(),
                },
            ),
            (
                "user nonexistent anchor",
                SkillScope::User,
                SkillLocations {
                    home_dir: Some(missing.clone()),
                    project_dir: root.path().to_path_buf(),
                },
            ),
            (
                "user regular-file anchor",
                SkillScope::User,
                SkillLocations {
                    home_dir: Some(regular_file.clone()),
                    project_dir: root.path().to_path_buf(),
                },
            ),
            (
                "project empty PathBuf",
                SkillScope::Project,
                SkillLocations {
                    home_dir: Some(root.path().to_path_buf()),
                    project_dir: PathBuf::new(),
                },
            ),
            (
                "project nonexistent anchor",
                SkillScope::Project,
                SkillLocations {
                    home_dir: Some(root.path().to_path_buf()),
                    project_dir: missing.clone(),
                },
            ),
            (
                "project regular-file anchor",
                SkillScope::Project,
                SkillLocations {
                    home_dir: Some(root.path().to_path_buf()),
                    project_dir: regular_file.clone(),
                },
            ),
        ];

        for (label, scope, locations) in cases {
            let status_err = status(&StatusOptions {
                agent: AgentSelection::All,
                scope,
                locations: locations.clone(),
            })
            .expect_err("status must refuse invalid anchor");
            assert!(
                matches!(status_err, UpstrokeError::Refused { .. }),
                "{label} status: expected Refused, got {status_err:?}"
            );

            let install_err = install(&InstallOptions {
                agent: AgentSelection::All,
                scope,
                dry_run: false,
                force: true,
                locations: locations.clone(),
            })
            .expect_err("install must refuse invalid anchor");
            assert!(
                matches!(install_err.error, UpstrokeError::Refused { .. }),
                "{label} install: expected Refused, got {install_err:?}"
            );
            assert!(install_err.partial_report.is_none());

            let uninstall_err = uninstall(&UninstallOptions {
                agent: AgentSelection::All,
                scope,
                dry_run: false,
                force: true,
                locations,
            })
            .expect_err("uninstall must refuse invalid anchor");
            assert!(
                matches!(uninstall_err.error, UpstrokeError::Refused { .. }),
                "{label} uninstall: expected Refused, got {uninstall_err:?}"
            );
            assert!(uninstall_err.partial_report.is_none());
        }

        assert!(!missing.exists(), "nonexistent anchor must not be created");
        assert_eq!(
            fs::read(&regular_file).expect("read regular file anchor"),
            b"anchor file",
            "regular-file anchor must stay untouched"
        );
    }

    #[test]
    fn project_scope_uses_explicit_project_dir_without_git_and_prints_exact_paths() {
        let project = scratch("skill-nongit-project");
        assert!(
            !project.path().join(".git").exists(),
            "temp project directory must not require .git"
        );
        let canonical_project = fs::canonicalize(project.path()).expect("canonical project");
        let claude_path = canonical_project
            .join(".claude")
            .join("skills")
            .join("upstroke")
            .join("SKILL.md");
        let agents_path = canonical_project
            .join(".agents")
            .join("skills")
            .join("upstroke")
            .join("SKILL.md");
        let claude_text = claude_path.display().to_string();
        let agents_text = agents_path.display().to_string();

        let locations = SkillLocations {
            home_dir: None,
            project_dir: project.path().to_path_buf(),
        };

        let installed = install(&InstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("project install in plain non-git dir");
        assert!(!report_refused(&installed));
        assert!(claude_path.is_file());
        assert!(agents_path.is_file());
        let install_rendered = render_report(&installed);
        assert!(
            install_rendered.contains(&claude_text) && install_rendered.contains(&agents_text),
            "install report must print exact resolved paths: {install_rendered}"
        );

        let checked = status(&StatusOptions {
            agent: AgentSelection::All,
            scope: SkillScope::Project,
            locations: locations.clone(),
        })
        .expect("project status in plain non-git dir");
        let status_rendered = render_report(&checked);
        assert!(
            status_rendered.contains(&claude_text) && status_rendered.contains(&agents_text),
            "status report must print exact resolved paths: {status_rendered}"
        );

        let removed = uninstall(&UninstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations,
        })
        .expect("project uninstall in plain non-git dir");
        assert!(!report_refused(&removed));
        assert!(!claude_path.exists());
        assert!(!agents_path.exists());
        let uninstall_rendered = render_report(&removed);
        assert!(
            uninstall_rendered.contains(&claude_text) && uninstall_rendered.contains(&agents_text),
            "uninstall report must print exact resolved paths: {uninstall_rendered}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn error_paths_with_newlines_and_control_chars_format_single_line() {
        use std::os::unix::fs::PermissionsExt as _;

        fn assert_single_line(error: &UpstrokeError) {
            let rendered = error.to_string();
            assert_eq!(rendered.lines().count(), 1, "{rendered:?}");
            assert!(!rendered.chars().any(char::is_control), "{rendered:?}");
        }

        let root = scratch("skill-error-paths");
        for name in ["two\nlines", "controls\r\t\x1b"] {
            let project = root.path().join(name);
            fs::create_dir(&project).expect("create project with control characters in its path");
            let project = fs::canonicalize(project).expect("canonical project");
            let locations = SkillLocations {
                home_dir: None,
                project_dir: project.clone(),
            };
            {
                let expected_path = project.join(".claude");
                let _restore = RestoreDirectoryPermissions(&project);
                fs::set_permissions(&project, fs::Permissions::from_mode(0o555))
                    .expect("make project read-only");
                let probe = project.join("creation-probe");
                let error = match fs::create_dir(&probe) {
                    Ok(()) => {
                        fs::remove_dir(&probe).expect("remove successful permission probe");
                        // Privileged runs can still check formatting directly.
                        fs_error(
                            "create skill directory",
                            &expected_path,
                            io::ErrorKind::PermissionDenied.into(),
                        )
                    }
                    Err(source) => {
                        assert_eq!(source.kind(), io::ErrorKind::PermissionDenied);
                        let error = install(&InstallOptions {
                            agent: AgentSelection::Claude,
                            scope: SkillScope::Project,
                            dry_run: false,
                            force: false,
                            locations: locations.clone(),
                        })
                        .expect_err("install must fail to create a child of the read-only project");
                        assert!(error.partial_report.is_none());
                        error.error
                    }
                };
                assert!(matches!(
                    &error,
                    UpstrokeError::Filesystem {
                        operation: "create skill directory",
                        path,
                        source,
                    } if path == &sanitized_path_buf(&expected_path)
                        && source.kind() == io::ErrorKind::PermissionDenied
                ));
                assert_single_line(&error);
            }

            let skill_path = join_components(&project, &CLAUDE_COMPONENTS);
            let skill_dir = skill_path.parent().expect("skill directory");
            fs::create_dir_all(skill_dir).expect("create skill directory");
            fs::write(&skill_path, b"existing skill").expect("seed existing child for stat probe");
            let _restore = RestoreDirectoryPermissions(skill_dir);
            fs::set_permissions(skill_dir, fs::Permissions::from_mode(0o000))
                .expect("deny search of the skill directory");
            let error = match fs::symlink_metadata(&skill_path) {
                Ok(_) => io_error(&skill_path, io::ErrorKind::PermissionDenied.into()),
                Err(source) => {
                    assert_eq!(source.kind(), io::ErrorKind::PermissionDenied);
                    status(&StatusOptions {
                        agent: AgentSelection::Claude,
                        scope: SkillScope::Project,
                        locations,
                    })
                    .expect_err("status must fail to stat a child of the inaccessible directory")
                }
            };
            assert!(matches!(
                &error,
                UpstrokeError::Io { path, source } if path == &sanitized_path_buf(&skill_path)
                    && source.kind() == io::ErrorKind::PermissionDenied
            ));
            assert_single_line(&error);
        }
    }

    #[test]
    fn install_status_uninstall_lifecycle_and_spec1_force_semantics() {
        let home = scratch("skill-lifecycle-home");
        let project = scratch("skill-lifecycle-project");
        let locations = SkillLocations {
            home_dir: Some(home.path().to_path_buf()),
            project_dir: project.path().to_path_buf(),
        };
        let canonical = canonical_skill_bytes();

        let initial = status(&StatusOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            locations: locations.clone(),
        })
        .expect("initial status");
        assert!(!report_refused(&initial));
        assert_eq!(initial.targets[0].outcome, TargetOutcome::NotInstalled);

        let installed = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("fresh install");
        assert!(!report_refused(&installed));
        assert_eq!(installed.targets[0].outcome, TargetOutcome::Installed);
        let skill_path = installed.targets[0].path.clone();
        let upstroke_dir = skill_path
            .parent()
            .expect("SKILL.md has upstroke parent")
            .to_path_buf();
        let skills_dir = upstroke_dir
            .parent()
            .expect("upstroke dir has skills parent")
            .to_path_buf();
        assert_eq!(fs::read(&skill_path).expect("read installed"), canonical);

        let repeat_install = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("repeat install");
        assert!(!report_refused(&repeat_install));
        assert_eq!(repeat_install.targets[0].outcome, TargetOutcome::Unchanged);

        let up_to_date = status(&StatusOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            locations: locations.clone(),
        })
        .expect("up-to-date status");
        assert_eq!(up_to_date.targets[0].outcome, TargetOutcome::UpToDate);

        let older_version = b"---\nname: upstroke\ndescription: older version\n---\nold body\n";
        fs::write(&skill_path, older_version).expect("write older-version skill");

        let modified = status(&StatusOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            locations: locations.clone(),
        })
        .expect("modified status");
        assert_eq!(modified.targets[0].outcome, TargetOutcome::Modified);

        let refused_install = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("install without force on differing file");
        assert!(report_refused(&refused_install));
        assert!(matches!(
            &refused_install.targets[0].outcome,
            TargetOutcome::Refused { reason } if reason.contains("--force")
        ));
        assert_eq!(
            fs::read(&skill_path).expect("read file after refused install"),
            older_version
        );

        let refused_uninstall = uninstall(&UninstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("uninstall without force on differing file");
        assert!(report_refused(&refused_uninstall));
        assert!(matches!(
            &refused_uninstall.targets[0].outcome,
            TargetOutcome::Refused { reason } if reason.contains("--force")
        ));
        assert_eq!(
            fs::read(&skill_path).expect("read file after refused uninstall"),
            older_version
        );

        let overwritten = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: true,
            locations: locations.clone(),
        })
        .expect("install --force");
        assert!(!report_refused(&overwritten));
        assert_eq!(overwritten.targets[0].outcome, TargetOutcome::Overwritten);
        let written = fs::read(&skill_path).expect("read overwritten skill");
        assert!(!written.contains(&b'\r'));
        assert_eq!(written, canonical);

        fs::write(&skill_path, older_version).expect("write modified skill before forced remove");
        let forced_remove = uninstall(&UninstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: true,
            locations: locations.clone(),
        })
        .expect("uninstall --force");
        assert!(!report_refused(&forced_remove));
        assert_eq!(
            forced_remove.targets[0].outcome,
            TargetOutcome::Removed { dir_removed: true }
        );
        assert!(!skill_path.exists());
        assert!(!upstroke_dir.exists());
        assert!(
            skills_dir.is_dir(),
            "parent skills/ directory must remain intact"
        );

        let repeat_uninstall = uninstall(&UninstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("repeat uninstall");
        assert!(!report_refused(&repeat_uninstall));
        assert_eq!(
            repeat_uninstall.targets[0].outcome,
            TargetOutcome::NotInstalled
        );

        let reinstalled = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("reinstall before sibling check");
        assert_eq!(reinstalled.targets[0].outcome, TargetOutcome::Installed);
        let extra = upstroke_dir.join("extra.txt");
        fs::write(&extra, b"keep sibling file").expect("write sibling file");

        let partial_remove = uninstall(&UninstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations,
        })
        .expect("uninstall with sibling file");
        assert!(!report_refused(&partial_remove));
        assert_eq!(
            partial_remove.targets[0].outcome,
            TargetOutcome::Removed { dir_removed: false }
        );
        assert!(!skill_path.exists());
        assert_eq!(
            fs::read(&extra).expect("read kept sibling file"),
            b"keep sibling file"
        );
        assert!(upstroke_dir.is_dir());
        assert!(skills_dir.is_dir());
    }

    #[test]
    fn all_or_nothing_preflight_writes_and_deletes_nothing_when_any_target_refuses() {
        let home = scratch("skill-preflight-home");
        let project = scratch("skill-preflight-project");
        let locations = SkillLocations {
            home_dir: Some(home.path().to_path_buf()),
            project_dir: project.path().to_path_buf(),
        };

        let codex_dir = home.path().join(".agents").join("skills").join("upstroke");
        fs::create_dir_all(&codex_dir).expect("create codex skill dir");
        let codex_skill = codex_dir.join("SKILL.md");
        fs::write(&codex_skill, b"modified codex skill").expect("write modified codex skill");

        let refused_install = install(&InstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("all-or-nothing install preflight");
        assert!(report_refused(&refused_install));
        assert_eq!(refused_install.targets.len(), 3);
        assert_eq!(
            refused_install.targets[0].requested_agents,
            vec![SkillAgent::Claude]
        );
        assert_eq!(
            refused_install.targets[0].outcome,
            TargetOutcome::WouldInstall
        );
        assert_eq!(
            refused_install.targets[1].requested_agents,
            vec![SkillAgent::Codex]
        );
        assert!(matches!(
            &refused_install.targets[1].outcome,
            TargetOutcome::Refused { reason } if reason.contains("--force")
        ));
        assert_eq!(
            refused_install.targets[2].requested_agents,
            vec![SkillAgent::Antigravity]
        );
        assert_eq!(
            refused_install.targets[2].outcome,
            TargetOutcome::WouldInstall
        );
        assert!(
            !home.path().join(".claude").exists(),
            ".claude directory must not be created when preflight refuses"
        );
        assert!(
            !home.path().join(".gemini").exists(),
            ".gemini directory must not be created when preflight refuses"
        );
        assert_eq!(
            fs::read(&codex_skill).expect("read codex after refused install"),
            b"modified codex skill"
        );
        let install_rendered = render_report(&refused_install);
        assert!(
            install_rendered.contains("no files were changed."),
            "preflight refusal report must state no files were changed: {install_rendered}"
        );

        let claude_installed = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("install matching claude skill");
        assert_eq!(
            claude_installed.targets[0].outcome,
            TargetOutcome::Installed
        );
        let claude_skill = claude_installed.targets[0].path.clone();

        let refused_uninstall = uninstall(&UninstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations,
        })
        .expect("all-or-nothing uninstall preflight");
        assert!(report_refused(&refused_uninstall));
        assert_eq!(refused_uninstall.targets.len(), 3);
        assert_eq!(
            refused_uninstall.targets[0].outcome,
            TargetOutcome::WouldRemove
        );
        assert!(matches!(
            &refused_uninstall.targets[1].outcome,
            TargetOutcome::Refused { reason } if reason.contains("--force")
        ));
        assert_eq!(
            refused_uninstall.targets[2].outcome,
            TargetOutcome::NotInstalled
        );
        assert!(
            claude_skill.is_file(),
            "matching claude SKILL.md must stay on disk when uninstall preflight refuses"
        );
        assert_eq!(
            fs::read(&claude_skill).expect("read claude after refused uninstall"),
            canonical_skill_bytes()
        );
        assert_eq!(
            fs::read(&codex_skill).expect("read codex after refused uninstall"),
            b"modified codex skill"
        );
        let uninstall_rendered = render_report(&refused_uninstall);
        assert!(
            uninstall_rendered.contains("no files were changed."),
            "uninstall preflight refusal must state no files were changed: {uninstall_rendered}"
        );
    }

    #[test]
    fn dry_run_validates_everything_writes_nothing_and_reflects_refusals_in_exit_state() {
        let home = scratch("skill-dryrun-home");
        let project = scratch("skill-dryrun-project");
        let locations = SkillLocations {
            home_dir: Some(home.path().to_path_buf()),
            project_dir: project.path().to_path_buf(),
        };

        let clean_install = install(&InstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::User,
            dry_run: true,
            force: false,
            locations: locations.clone(),
        })
        .expect("clean install dry-run");
        assert!(clean_install.dry_run);
        assert!(!report_refused(&clean_install));
        assert!(
            clean_install
                .targets
                .iter()
                .all(|target| target.outcome == TargetOutcome::WouldInstall)
        );
        assert!(
            fs::read_dir(home.path())
                .expect("read empty home dir")
                .next()
                .is_none(),
            "clean install --dry-run must create zero entries"
        );

        let codex_dir = home.path().join(".agents").join("skills").join("upstroke");
        fs::create_dir_all(&codex_dir).expect("create codex dir");
        let codex_skill = codex_dir.join("SKILL.md");
        fs::write(&codex_skill, b"custom codex").expect("write modified codex");

        let refused_install = install(&InstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::User,
            dry_run: true,
            force: false,
            locations: locations.clone(),
        })
        .expect("refused install dry-run");
        assert!(refused_install.dry_run);
        assert!(report_refused(&refused_install));
        assert_eq!(
            refused_install.targets[0].outcome,
            TargetOutcome::WouldInstall
        );
        assert!(matches!(
            refused_install.targets[1].outcome,
            TargetOutcome::Refused { .. }
        ));
        assert_eq!(
            refused_install.targets[2].outcome,
            TargetOutcome::WouldInstall
        );
        assert!(!home.path().join(".claude").exists());
        assert!(!home.path().join(".gemini").exists());
        assert_eq!(
            fs::read(&codex_skill).expect("read codex after dry-run"),
            b"custom codex"
        );

        let forced_install_dry = install(&InstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::User,
            dry_run: true,
            force: true,
            locations: locations.clone(),
        })
        .expect("forced install dry-run");
        assert!(forced_install_dry.dry_run);
        assert!(!report_refused(&forced_install_dry));
        assert_eq!(
            forced_install_dry.targets[1].outcome,
            TargetOutcome::WouldOverwrite
        );
        assert!(!home.path().join(".claude").exists());
        assert!(!home.path().join(".gemini").exists());
        assert_eq!(
            fs::read(&codex_skill).expect("read codex after forced dry-run"),
            b"custom codex"
        );

        let claude_installed = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("install claude for uninstall dry-run check");
        let claude_skill = claude_installed.targets[0].path.clone();

        let clean_uninstall_dry = uninstall(&UninstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: true,
            force: false,
            locations: locations.clone(),
        })
        .expect("clean uninstall dry-run");
        assert!(clean_uninstall_dry.dry_run);
        assert!(!report_refused(&clean_uninstall_dry));
        assert_eq!(
            clean_uninstall_dry.targets[0].outcome,
            TargetOutcome::WouldRemove
        );
        assert!(claude_skill.is_file());

        let refused_uninstall_dry = uninstall(&UninstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::User,
            dry_run: true,
            force: false,
            locations: locations.clone(),
        })
        .expect("refused uninstall dry-run");
        assert!(refused_uninstall_dry.dry_run);
        assert!(report_refused(&refused_uninstall_dry));
        assert_eq!(
            refused_uninstall_dry.targets[0].outcome,
            TargetOutcome::WouldRemove
        );
        assert!(matches!(
            refused_uninstall_dry.targets[1].outcome,
            TargetOutcome::Refused { .. }
        ));
        assert_eq!(
            refused_uninstall_dry.targets[2].outcome,
            TargetOutcome::NotInstalled
        );
        assert!(claude_skill.is_file());
        assert!(codex_skill.is_file());

        let forced_uninstall_dry = uninstall(&UninstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::User,
            dry_run: true,
            force: true,
            locations,
        })
        .expect("forced uninstall dry-run");
        assert!(forced_uninstall_dry.dry_run);
        assert!(!report_refused(&forced_uninstall_dry));
        assert_eq!(
            forced_uninstall_dry.targets[0].outcome,
            TargetOutcome::WouldRemove
        );
        assert_eq!(
            forced_uninstall_dry.targets[1].outcome,
            TargetOutcome::WouldRemove
        );
        assert!(claude_skill.is_file());
        assert!(codex_skill.is_file());
    }

    #[test]
    fn project_scope_install_emits_clean_tree_note_only_when_files_are_written() {
        const NOTE_NEEDLE: &str = "commit or .gitignore";

        let home = scratch("skill-note-home");
        let project = scratch("skill-note-project");
        let locations = SkillLocations {
            home_dir: Some(home.path().to_path_buf()),
            project_dir: project.path().to_path_buf(),
        };

        let dry_project = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: true,
            force: false,
            locations: locations.clone(),
        })
        .expect("dry-run project install");
        assert!(
            !render_report(&dry_project).contains(NOTE_NEEDLE),
            "dry-run project install must not emit clean-tree note"
        );

        let installed_project = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("real project install");
        assert_eq!(
            installed_project.targets[0].outcome,
            TargetOutcome::Installed
        );
        let installed_rendered = render_report(&installed_project);
        assert!(
            installed_rendered.contains(NOTE_NEEDLE) && installed_rendered.contains("upstroke run"),
            "real project install must emit clean-tree note: {installed_rendered}"
        );
        let project_skill = installed_project.targets[0].path.clone();

        let unchanged_project = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("unchanged project install");
        assert_eq!(
            unchanged_project.targets[0].outcome,
            TargetOutcome::Unchanged
        );
        assert!(
            !render_report(&unchanged_project).contains(NOTE_NEEDLE),
            "all-Unchanged project install must not emit clean-tree note"
        );

        fs::write(&project_skill, b"modified project skill").expect("modify project skill");
        let refused_project = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("refused project install");
        assert!(report_refused(&refused_project));
        assert!(
            !render_report(&refused_project).contains(NOTE_NEEDLE),
            "preflight-refused project install must not emit clean-tree note"
        );

        let dry_overwrite_project = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: true,
            force: true,
            locations: locations.clone(),
        })
        .expect("dry-run forced project install");
        assert!(
            !render_report(&dry_overwrite_project).contains(NOTE_NEEDLE),
            "dry-run forced project install must not emit clean-tree note"
        );

        let overwritten_project = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: false,
            force: true,
            locations: locations.clone(),
        })
        .expect("forced project overwrite");
        assert_eq!(
            overwritten_project.targets[0].outcome,
            TargetOutcome::Overwritten
        );
        let overwritten_rendered = render_report(&overwritten_project);
        assert!(
            overwritten_rendered.contains(NOTE_NEEDLE),
            "real project overwrite must emit clean-tree note: {overwritten_rendered}"
        );

        let user_installed = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("user install");
        assert_eq!(user_installed.targets[0].outcome, TargetOutcome::Installed);
        assert!(
            !render_report(&user_installed).contains(NOTE_NEEDLE),
            "user-scope install must not emit clean-tree note"
        );

        fs::write(&user_installed.targets[0].path, b"modified user skill")
            .expect("modify user skill");
        let user_overwritten = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::User,
            dry_run: false,
            force: true,
            locations,
        })
        .expect("user overwrite");
        assert_eq!(
            user_overwritten.targets[0].outcome,
            TargetOutcome::Overwritten
        );
        assert!(
            !render_report(&user_overwritten).contains(NOTE_NEEDLE),
            "user-scope overwrite must not emit clean-tree note"
        );
    }

    #[test]
    fn non_directory_intermediate_and_directory_leaf_refused_even_with_force() {
        let project = scratch("skill-bad-types");
        let locations = SkillLocations {
            home_dir: None,
            project_dir: project.path().to_path_buf(),
        };

        let claude_root = project.path().join(".claude");
        fs::create_dir_all(&claude_root).expect("create .claude");
        let bad_intermediate = claude_root.join("skills");
        fs::write(&bad_intermediate, b"not-a-directory").expect("write regular file intermediate");

        let bad_leaf = project
            .path()
            .join(".agents")
            .join("skills")
            .join("upstroke")
            .join("SKILL.md");
        fs::create_dir_all(&bad_leaf).expect("create directory leaf");
        let leaf_marker = bad_leaf.join("keep.txt");
        fs::write(&leaf_marker, b"keep-dir-leaf").expect("write leaf directory marker");

        for selection in [
            AgentSelection::All,
            AgentSelection::Claude,
            AgentSelection::Codex,
        ] {
            let checked = status(&StatusOptions {
                agent: selection,
                scope: SkillScope::Project,
                locations: locations.clone(),
            })
            .expect("status on invalid entry types");
            assert!(report_refused(&checked));
            assert!(
                checked
                    .targets
                    .iter()
                    .all(|target| matches!(target.outcome, TargetOutcome::Refused { .. }))
            );

            let dry_install = install(&InstallOptions {
                agent: selection,
                scope: SkillScope::Project,
                dry_run: true,
                force: true,
                locations: locations.clone(),
            })
            .expect("install --dry-run --force on invalid entry types");
            assert!(report_refused(&dry_install));
            assert!(
                dry_install
                    .targets
                    .iter()
                    .all(|target| matches!(target.outcome, TargetOutcome::Refused { .. }))
            );

            let forced_install = install(&InstallOptions {
                agent: selection,
                scope: SkillScope::Project,
                dry_run: false,
                force: true,
                locations: locations.clone(),
            })
            .expect("install --force on invalid entry types");
            assert!(report_refused(&forced_install));
            assert!(
                forced_install
                    .targets
                    .iter()
                    .all(|target| matches!(target.outcome, TargetOutcome::Refused { .. }))
            );

            let forced_uninstall = uninstall(&UninstallOptions {
                agent: selection,
                scope: SkillScope::Project,
                dry_run: false,
                force: true,
                locations: locations.clone(),
            })
            .expect("uninstall --force on invalid entry types");
            assert!(report_refused(&forced_uninstall));
            assert!(
                forced_uninstall
                    .targets
                    .iter()
                    .all(|target| matches!(target.outcome, TargetOutcome::Refused { .. }))
            );
        }

        assert!(bad_intermediate.is_file());
        assert_eq!(
            fs::read(&bad_intermediate).expect("read regular-file intermediate"),
            b"not-a-directory"
        );
        assert!(bad_leaf.is_dir());
        assert_eq!(
            fs::read(&leaf_marker).expect("read marker inside leaf directory"),
            b"keep-dir-leaf"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlink_intermediate_and_leaf_refused_even_with_force() {
        let outside = scratch("skill-symlink-outside");
        let project = scratch("skill-symlink-project");
        let locations = SkillLocations {
            home_dir: None,
            project_dir: project.path().to_path_buf(),
        };

        let outside_dir = outside.path().join("outside-skills");
        fs::create_dir(&outside_dir).expect("create outside dir");
        let outside_file = outside.path().join("outside-target.md");
        fs::write(&outside_file, b"outside-sentinel").expect("write outside sentinel");

        let claude_root = project.path().join(".claude");
        fs::create_dir(&claude_root).expect("create .claude");
        let intermediate_link = claude_root.join("skills");
        std::os::unix::fs::symlink(&outside_dir, &intermediate_link)
            .expect("create intermediate symlink");

        let agents_upstroke = project
            .path()
            .join(".agents")
            .join("skills")
            .join("upstroke");
        fs::create_dir_all(&agents_upstroke).expect("create agents upstroke dir");
        let leaf_link = agents_upstroke.join("SKILL.md");
        std::os::unix::fs::symlink(&outside_file, &leaf_link).expect("create leaf symlink");

        for selection in [
            AgentSelection::All,
            AgentSelection::Claude,
            AgentSelection::Codex,
        ] {
            let checked = status(&StatusOptions {
                agent: selection,
                scope: SkillScope::Project,
                locations: locations.clone(),
            })
            .expect("status on symlinks");
            assert!(report_refused(&checked));
            assert!(checked.targets.iter().all(|target| matches!(
                &target.outcome,
                TargetOutcome::Refused { reason } if reason.contains("symlink")
            )));

            let forced_install = install(&InstallOptions {
                agent: selection,
                scope: SkillScope::Project,
                dry_run: false,
                force: true,
                locations: locations.clone(),
            })
            .expect("install --force on symlinks");
            assert!(report_refused(&forced_install));
            assert!(forced_install.targets.iter().all(|target| matches!(
                &target.outcome,
                TargetOutcome::Refused { reason } if reason.contains("symlink")
            )));

            let forced_uninstall = uninstall(&UninstallOptions {
                agent: selection,
                scope: SkillScope::Project,
                dry_run: false,
                force: true,
                locations: locations.clone(),
            })
            .expect("uninstall --force on symlinks");
            assert!(report_refused(&forced_uninstall));
            assert!(forced_uninstall.targets.iter().all(|target| matches!(
                &target.outcome,
                TargetOutcome::Refused { reason } if reason.contains("symlink")
            )));
        }

        assert!(
            fs::symlink_metadata(&intermediate_link)
                .expect("intermediate symlink metadata")
                .file_type()
                .is_symlink()
        );
        assert!(
            fs::symlink_metadata(&leaf_link)
                .expect("leaf symlink metadata")
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read(&outside_file).expect("read outside sentinel"),
            b"outside-sentinel"
        );
        assert!(
            fs::read_dir(&outside_dir)
                .expect("read outside dir")
                .next()
                .is_none(),
            "outside symlink target directory must stay empty"
        );
    }

    #[test]
    fn staging_cleans_up_only_temp_file_on_leaf_race_or_rename_error_and_leaves_existing_skill_intact()
     {
        let root = scratch("skill-stage-race");
        let canonical_anchor = fs::canonicalize(root.path()).expect("canonical anchor");
        let canonical = canonical_skill_bytes();

        let claude_dir = canonical_anchor
            .join(".claude")
            .join("skills")
            .join("upstroke");
        let claude_dest = claude_dir.join("SKILL.md");

        let mut seen_staged = None;
        let appeared_err = write_skill_file_with(
            &canonical_anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::Absent,
            false,
            |staged| {
                seen_staged = Some(staged.to_path_buf());
                assert!(staged.is_file(), "staged file must exist before rename");
                fs::write(&claude_dest, b"raced-in-file").expect("plant racing file");
                Ok(())
            },
        )
        .expect_err("file appearing after preflight must be refused when !force");
        assert!(
            matches!(
                &appeared_err,
                UpstrokeError::Refused { message }
                    if message.contains("file appeared after preflight")
                        && message.contains("--force")
            ),
            "unexpected race error: {appeared_err:?}"
        );
        assert!(!seen_staged.expect("staged path captured").exists());
        assert!(staged_files_in(&claude_dir).is_empty());
        assert_eq!(
            fs::read(&claude_dest).expect("read raced-in file"),
            b"raced-in-file"
        );

        fs::write(&claude_dest, &canonical).expect("seed matching skill before change race");
        let mut seen_staged = None;
        let changed_err = write_skill_file_with(
            &canonical_anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::MatchesBundled,
            false,
            |staged| {
                seen_staged = Some(staged.to_path_buf());
                assert!(staged.is_file());
                fs::write(&claude_dest, b"changed-during-race").expect("mutate leaf during race");
                Ok(())
            },
        )
        .expect_err("file changing after preflight must be refused when !force");
        assert!(
            matches!(
                &changed_err,
                UpstrokeError::Refused { message }
                    if message.contains("file changed after preflight")
                        && message.contains("--force")
            ),
            "unexpected change-race error: {changed_err:?}"
        );
        assert!(!seen_staged.expect("staged path captured").exists());
        assert!(staged_files_in(&claude_dir).is_empty());
        assert_eq!(
            fs::read(&claude_dest).expect("read changed file"),
            b"changed-during-race"
        );

        let agents_dir = canonical_anchor
            .join(".agents")
            .join("skills")
            .join("upstroke");
        let agents_dest = agents_dir.join("SKILL.md");
        let mut seen_staged = None;
        let dir_swap_err = write_skill_file_with(
            &canonical_anchor,
            &AGENTS_COMPONENTS,
            &canonical,
            LeafState::Absent,
            true,
            |staged| {
                seen_staged = Some(staged.to_path_buf());
                assert!(staged.is_file());
                fs::create_dir(&agents_dest).expect("swap directory at leaf");
                Ok(())
            },
        )
        .expect_err("directory swapped at leaf must fail cleanly");
        assert!(
            matches!(
                &dir_swap_err,
                UpstrokeError::Refused { message } if message.contains("expected a regular file")
            ),
            "unexpected dir-swap error: {dir_swap_err:?}"
        );
        assert!(!seen_staged.expect("staged path captured").exists());
        assert!(staged_files_in(&agents_dir).is_empty());
        assert!(agents_dest.is_dir());

        fs::write(&claude_dest, b"existing-skill-v1").expect("seed existing skill");
        let mut seen_staged = None;
        let missing_stage_err = write_skill_file_with(
            &canonical_anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::DiffersFromBundled,
            true,
            |staged| {
                seen_staged = Some(staged.to_path_buf());
                assert!(staged.is_file());
                fs::remove_file(staged).expect("remove staged file before verification");
                Ok(())
            },
        )
        .expect_err("a missing stage must be refused before publication");
        assert!(
            matches!(
                &missing_stage_err,
                UpstrokeError::Refused { message } if message.contains("staged file disappeared")
            ),
            "unexpected missing-stage error: {missing_stage_err:?}"
        );
        assert!(!seen_staged.expect("staged path captured").exists());
        assert!(staged_files_in(&claude_dir).is_empty());
        assert_eq!(
            fs::read(&claude_dest).expect("read existing skill after missing-stage refusal"),
            b"existing-skill-v1"
        );

        let rename_err = write_skill_file_with_hooks(
            &canonical_anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::DiffersFromBundled,
            true,
            |_| Ok(()),
            |staged, dest| {
                assert_eq!(dest, claude_dest);
                fs::remove_file(staged).expect("remove verified stage to force a rename error");
                Ok(())
            },
        )
        .expect_err("rename error must propagate");
        assert!(
            matches!(
                &rename_err,
                UpstrokeError::Filesystem {
                    operation: "publish skill file",
                    ..
                }
            ),
            "unexpected rename error: {rename_err:?}"
        );
        assert!(staged_files_in(&claude_dir).is_empty());
        assert_eq!(
            fs::read(&claude_dest).expect("read existing skill after rename error"),
            b"existing-skill-v1"
        );
    }

    #[test]
    fn install_absent_without_force_refuses_concurrent_create_via_atomic_no_replace() {
        let root = scratch("skill-concurrent-create");
        let canonical_anchor = fs::canonicalize(root.path()).expect("canonical anchor");
        let canonical = canonical_skill_bytes();
        let dest = join_components(&canonical_anchor, &CLAUDE_COMPONENTS);
        let concurrent_bytes = b"concurrent-created-skill";
        let link_error = write_skill_file_with_hooks(
            &canonical_anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::Absent,
            false,
            |_| Ok(()),
            |_, publish_dest| {
                assert_eq!(publish_dest, dest);
                fs::write(publish_dest, concurrent_bytes).expect("create competing skill");
                Ok(())
            },
        )
        .expect_err(
            "exclusive publication must refuse a competing skill created after verification",
        );
        assert_eq!(
            fs::read(&dest).expect("read competing skill"),
            concurrent_bytes
        );
        assert!(staged_files_in(dest.parent().expect("skill directory")).is_empty());

        let fallback_dest = canonical_anchor.join("fallback-skill.md");
        publish_via_create_new(&fallback_dest, &canonical).expect("publish via exclusive creation");
        assert_eq!(
            fs::read(&fallback_dest).expect("read fallback skill"),
            canonical
        );
        let fallback_error = publish_via_create_new(&fallback_dest, b"replacement bytes")
            .expect_err("exclusive creation must refuse an existing destination");
        assert_eq!(
            fs::read(&fallback_dest).expect("read preserved fallback skill"),
            canonical
        );

        for error in [link_error, fallback_error] {
            assert!(
                matches!(
                    &error,
                    UpstrokeError::Refused { message }
                        if message.contains("file appeared after preflight")
                            && message.contains("--force")
                ),
                "unexpected exclusive publication error: {error:?}"
            );
        }
    }

    #[test]
    fn install_permission_denied_link_publishes_via_exclusive_create() {
        let root = scratch("skill-install-link-permission-denied");
        let anchor = fs::canonicalize(root.path()).expect("canonical project");
        let canonical = canonical_skill_bytes();
        let dest = join_components(&anchor, &CLAUDE_COMPONENTS);

        write_skill_file_with_link_hook(
            &anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::Absent,
            false,
            (|_| Ok(()), |_, _| Ok(())),
            |_, publish_dest| {
                assert_eq!(publish_dest, dest);
                assert!(!publish_dest.exists());
                Err(io::ErrorKind::PermissionDenied.into())
            },
        )
        .expect("install via exclusive create after the hard link fails");

        assert_eq!(fs::read(&dest).expect("read installed skill"), canonical);
        assert!(staged_files_in(dest.parent().expect("skill directory")).is_empty());
    }

    #[test]
    fn install_link_errors_preserve_a_concurrent_destination() {
        let competing_bytes = b"concurrent-created-skill";
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::AlreadyExists,
        ] {
            let root = scratch("skill-install-link-collision");
            let anchor = fs::canonicalize(root.path()).expect("canonical project");
            let dest = join_components(&anchor, &CLAUDE_COMPONENTS);

            let error = write_skill_file_with_link_hook(
                &anchor,
                &CLAUDE_COMPONENTS,
                &canonical_skill_bytes(),
                LeafState::Absent,
                false,
                (|_| Ok(()), |_, _| Ok(())),
                |_, publish_dest| {
                    fs::write(publish_dest, competing_bytes).expect("create competing skill");
                    Err(kind.into())
                },
            )
            .expect_err("publication must refuse a competing destination");

            assert!(
                matches!(&error, UpstrokeError::Refused { message }
                    if message.contains("file appeared after preflight")),
                "unexpected error after {kind:?}: {error:?}"
            );
            assert_eq!(
                fs::read(&dest).expect("read competing skill"),
                competing_bytes
            );
            assert!(staged_files_in(dest.parent().expect("skill directory")).is_empty());
        }
    }

    #[test]
    fn install_already_exists_link_error_skips_exclusive_create() {
        let root = scratch("skill-install-link-transient-collision");
        let anchor = fs::canonicalize(root.path()).expect("canonical project");
        let dest = join_components(&anchor, &CLAUDE_COMPONENTS);

        let error = write_skill_file_with_link_hook(
            &anchor,
            &CLAUDE_COMPONENTS,
            &canonical_skill_bytes(),
            LeafState::Absent,
            false,
            (|_| Ok(()), |_, _| Ok(())),
            // Simulate a competing file that disappeared after the failed link.
            |_, _| Err(io::ErrorKind::AlreadyExists.into()),
        )
        .expect_err("a hard-link collision must refuse even if the destination disappears");

        assert!(
            matches!(&error, UpstrokeError::Refused { message }
                if message.contains("file appeared after preflight")),
            "unexpected collision error: {error:?}"
        );
        assert!(!dest.exists(), "publication must skip exclusive create");
        assert!(staged_files_in(dest.parent().expect("skill directory")).is_empty());
    }

    #[test]
    fn install_link_fallback_refuses_missing_parent() {
        let root = scratch("skill-install-link-missing-parent");
        let anchor = fs::canonicalize(root.path()).expect("canonical project");
        let dest = join_components(&anchor, &CLAUDE_COMPONENTS);
        let skill_dir = dest.parent().expect("skill directory");
        let moved = skill_dir.with_file_name("upstroke-moved-aside");

        let error = write_skill_file_with_link_hook(
            &anchor,
            &CLAUDE_COMPONENTS,
            &canonical_skill_bytes(),
            LeafState::Absent,
            false,
            (|_| Ok(()), |_, _| Ok(())),
            |_, _| {
                fs::rename(skill_dir, &moved).expect("move skill directory aside");
                Err(io::ErrorKind::NotFound.into())
            },
        )
        .expect_err("fallback must refuse a disappeared parent directory");

        assert!(
            matches!(&error, UpstrokeError::Refused { message }
                if message.contains("parent directory disappeared before publication")),
            "unexpected missing-parent error: {error:?}"
        );
        assert!(!dest.exists());
        assert!(!moved.join("SKILL.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn install_link_fallback_refuses_symlinked_parent() {
        let root = scratch("skill-install-link-symlinked-parent");
        let anchor = fs::canonicalize(root.path()).expect("canonical project");
        let dest = join_components(&anchor, &CLAUDE_COMPONENTS);
        let skill_dir = dest.parent().expect("skill directory");
        let moved = skill_dir.with_file_name("upstroke-moved-aside");
        let alternate = skill_dir.with_file_name("alternate");

        let error = write_skill_file_with_link_hook(
            &anchor,
            &CLAUDE_COMPONENTS,
            &canonical_skill_bytes(),
            LeafState::Absent,
            false,
            (|_| Ok(()), |_, _| Ok(())),
            |_, _| {
                fs::create_dir(&alternate).expect("create alternate skill directory");
                fs::rename(skill_dir, &moved).expect("move skill directory aside");
                std::os::unix::fs::symlink(&alternate, skill_dir)
                    .expect("replace skill directory with a symlink");
                Err(io::ErrorKind::NotFound.into())
            },
        )
        .expect_err("fallback must refuse a symlinked parent directory");

        assert!(
            matches!(&error, UpstrokeError::Refused { message }
                if message.contains("symlink or reparse point")),
            "unexpected symlinked-parent error: {error:?}"
        );
        assert!(!alternate.join("SKILL.md").exists());
    }

    #[test]
    fn staged_source_replacement_at_publish_or_cleanup_is_refused_and_never_unlinked() {
        fn check_substitution(
            canonical: &[u8],
            add_dest_conflict: bool,
            replace: impl FnOnce(&Path),
            assert_preserved: impl FnOnce(&Path),
        ) {
            let root = scratch("skill-stage-substitution");
            let canonical_anchor = fs::canonicalize(root.path()).expect("canonical anchor");
            let dest = join_components(&canonical_anchor, &CLAUDE_COMPONENTS);
            let mut seen_staged = None;
            let error = write_skill_file_with(
                &canonical_anchor,
                &CLAUDE_COMPONENTS,
                canonical,
                LeafState::Absent,
                false,
                |staged| {
                    if add_dest_conflict {
                        fs::write(&dest, b"competing skill").expect("plant a destination conflict");
                    }
                    fs::remove_file(staged).expect("unlink original staged file");
                    replace(staged);
                    seen_staged = Some(staged.to_path_buf());
                    Ok(())
                },
            )
            .expect_err("a replaced staged file must never be published");

            let expected_reason = if add_dest_conflict {
                assert_eq!(
                    fs::read(&dest).expect("read competing skill"),
                    b"competing skill"
                );
                "file appeared after preflight"
            } else {
                assert!(
                    !dest.exists(),
                    "a substituted stage must not create SKILL.md"
                );
                "staged file"
            };
            assert!(
                matches!(&error, UpstrokeError::Refused { message } if message.contains(expected_reason)),
                "unexpected substitution error: {error:?}"
            );
            assert_preserved(&seen_staged.expect("staged path captured"));
        }

        let canonical = canonical_skill_bytes();
        check_substitution(
            &canonical,
            false,
            |staged| {
                fs::create_dir(staged).expect("substitute a directory for the stage");
                fs::write(staged.join("replaced_stage"), b"directory marker")
                    .expect("write marker in the substituted directory");
            },
            |staged| {
                assert_eq!(
                    fs::read(staged.join("replaced_stage"))
                        .expect("read marker in preserved directory"),
                    b"directory marker"
                );
            },
        );

        let different_bytes = vec![b'x'; canonical.len()];
        for add_dest_conflict in [false, true] {
            check_substitution(
                &canonical,
                add_dest_conflict,
                |staged| fs::write(staged, &different_bytes).expect("substitute a different file"),
                |staged| {
                    assert_eq!(
                        fs::read(staged).expect("read preserved different file"),
                        different_bytes
                    );
                },
            );

            #[cfg(unix)]
            {
                check_substitution(
                    &canonical,
                    add_dest_conflict,
                    |staged| fs::write(staged, &canonical).expect("substitute an identical file"),
                    |staged| {
                        assert_eq!(
                            fs::read(staged).expect("read preserved identical file"),
                            canonical
                        );
                    },
                );

                let outside = scratch("skill-stage-outside");
                let sentinel = outside.path().join("sentinel.md");
                fs::write(&sentinel, b"outside sentinel").expect("seed outside sentinel");
                check_substitution(
                    &canonical,
                    add_dest_conflict,
                    |staged| {
                        std::os::unix::fs::symlink(&sentinel, staged)
                            .expect("substitute a symlink to the outside sentinel");
                    },
                    |staged| {
                        assert_eq!(
                            fs::read_link(staged).expect("read preserved symlink"),
                            sentinel
                        );
                        assert_eq!(
                            fs::read(&sentinel).expect("read outside sentinel"),
                            b"outside sentinel"
                        );
                    },
                );
            }
        }
    }

    #[test]
    fn cleanup_without_inode_preserves_unverified_early_failure_stage() {
        let root = scratch("skill-early-failure-stage");
        let staged = root.path().join("staged.tmp");
        let bytes = b"staged skill\n".as_slice();
        fs::write(&staged, bytes).expect("seed a regular staged file");
        let meta = fs::symlink_metadata(&staged).expect("staged metadata");
        let initial = staged_identity_from_metadata(&meta, None);
        let verified = staged_identity_from_metadata(&meta, Some(meta.len()));
        let wrong_len = staged_identity_from_metadata(&meta, Some(meta.len() + 1));

        for (identity, contents) in [
            (initial, None),
            (initial, Some(bytes)),
            (verified, None),
            (verified, Some(b"edited skill\n".as_slice())),
            (wrong_len, Some(bytes)),
        ] {
            assert!(
                !staged_matches_for_cleanup_with_policy(&staged, identity, contents, true)
                    .expect("check whether the staged file may be removed"),
                "cleanup without inode identity requires matching length and contents"
            );
        }
        assert!(
            staged_matches_for_cleanup_with_policy(&staged, verified, Some(bytes), true)
                .expect("matching length and contents permit cleanup")
        );
        assert_eq!(fs::read(&staged).expect("read preserved stage"), bytes);
    }

    #[cfg(unix)]
    #[test]
    fn file_matches_canonical_rejects_mismatched_unix_inode() {
        let root = scratch("skill-mismatched-inode");
        let first = root.path().join("first.md");
        let second = root.path().join("second.md");
        let bytes = b"canonical skill\n";
        fs::write(&first, bytes).expect("write original skill");
        fs::write(&second, bytes).expect("write identical skill at a different inode");
        let meta = fs::symlink_metadata(&first).expect("read original metadata");
        assert!(
            !file_matches_canonical(&second, &meta, bytes).expect("compare mismatched inode"),
            "identical bytes from a different inode must not match"
        );
    }

    #[test]
    fn bounded_skill_comparison_rejects_oversized_files_and_accepts_exact_crlf_bound() {
        let project = scratch("skill-bounded-read");
        let canonical_anchor = fs::canonicalize(project.path()).expect("canonical project");
        let locations = SkillLocations {
            home_dir: None,
            project_dir: project.path().to_path_buf(),
        };
        let canonical = canonical_skill_bytes();
        let max_len = max_matching_raw_len(&canonical);
        let crlf = to_crlf(&canonical);
        assert_eq!(
            crlf.len(),
            max_len,
            "CRLF-expanded canonical bytes must match max_matching_raw_len"
        );

        let installed = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("initial install");
        let skill_path = installed
            .targets
            .first()
            .expect("claude target")
            .path
            .clone();
        let skill_dir = skill_path
            .parent()
            .expect("SKILL.md has upstroke parent")
            .to_path_buf();

        fs::write(&skill_path, &crlf).expect("write exact-bound CRLF copy");
        let crlf_status = status(&StatusOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            locations: locations.clone(),
        })
        .expect("status on exact-bound CRLF copy");
        assert_eq!(
            crlf_status.targets.first().expect("claude target").outcome,
            TargetOutcome::UpToDate
        );
        let crlf_install = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("install on exact-bound CRLF copy");
        assert!(!report_refused(&crlf_install));
        assert_eq!(
            crlf_install.targets.first().expect("claude target").outcome,
            TargetOutcome::Unchanged
        );

        fs::write(&skill_path, b"").expect("truncate skill to capture stale metadata");
        let stale_empty_meta = fs::symlink_metadata(&skill_path).expect("0-byte skill metadata");
        assert_eq!(stale_empty_meta.len(), 0);
        fs::write(&skill_path, &crlf).expect("write exact-bound CRLF at the same inode");
        assert!(
            file_matches_canonical(&skill_path, &stale_empty_meta, &canonical)
                .expect("exact CRLF bound with stale 0-byte metadata"),
            "Read::take(max_len + 1) must still accept exact max_len CRLF copy"
        );

        let mut plus_one = crlf;
        plus_one.push(b'x');
        assert_eq!(plus_one.len(), max_len + 1);
        let multi_mb = vec![b'a'; 2 * 1024 * 1024];

        for (label, payload) in [
            ("exact bound + 1", plus_one.as_slice()),
            ("multi-MB", multi_mb.as_slice()),
        ] {
            fs::write(&skill_path, payload).expect("write oversized regular file");
            let expected_len = u64::try_from(payload.len()).expect("payload length fits u64");

            let checked = status(&StatusOptions {
                agent: AgentSelection::Claude,
                scope: SkillScope::Project,
                locations: locations.clone(),
            })
            .expect("status on oversized file");
            assert_eq!(
                checked.targets.first().expect("claude target").outcome,
                TargetOutcome::Modified,
                "{label}: oversized file must classify as Modified"
            );

            let refused_install = install(&InstallOptions {
                agent: AgentSelection::Claude,
                scope: SkillScope::Project,
                dry_run: false,
                force: false,
                locations: locations.clone(),
            })
            .expect("install without force on oversized file");
            assert!(
                report_refused(&refused_install),
                "{label}: install without --force must refuse"
            );
            assert!(
                matches!(
                    &refused_install.targets.first().expect("claude target").outcome,
                    TargetOutcome::Refused { reason } if reason.contains("--force")
                ),
                "{label}: {:?}",
                refused_install.targets.first()
            );
            assert_eq!(
                fs::symlink_metadata(&skill_path)
                    .expect("metadata after refused install")
                    .len(),
                expected_len
            );

            let refused_uninstall = uninstall(&UninstallOptions {
                agent: AgentSelection::Claude,
                scope: SkillScope::Project,
                dry_run: false,
                force: false,
                locations: locations.clone(),
            })
            .expect("uninstall without force on oversized file");
            assert!(
                report_refused(&refused_uninstall),
                "{label}: uninstall without --force must refuse"
            );
            assert!(
                matches!(
                    &refused_uninstall.targets.first().expect("claude target").outcome,
                    TargetOutcome::Refused { reason } if reason.contains("--force")
                ),
                "{label}: {:?}",
                refused_uninstall.targets.first()
            );
            assert_eq!(
                fs::symlink_metadata(&skill_path)
                    .expect("metadata after refused uninstall")
                    .len(),
                expected_len
            );

            assert!(
                !file_matches_canonical(&skill_path, &stale_empty_meta, &canonical)
                    .expect("bounded read with stale 0-byte metadata"),
                "{label}: stale 0-byte metadata must hit Read::take(max_len + 1) cap and return false"
            );
        }

        fs::write(&skill_path, &canonical).expect("seed canonical skill before oversized race");
        let mut seen_staged = None;
        let race_err = write_skill_file_with(
            &canonical_anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::MatchesBundled,
            false,
            |staged| {
                seen_staged = Some(staged.to_path_buf());
                assert!(staged.is_file(), "staged file must exist before rename");
                fs::write(&skill_path, &plus_one).expect("write oversized file in before_rename");
                Ok(())
            },
        )
        .expect_err("oversized file written after preflight must be refused when !force");
        assert!(
            matches!(
                &race_err,
                UpstrokeError::Refused { message }
                    if message.contains("file changed after preflight")
                        && message.contains("--force")
            ),
            "unexpected oversized race error: {race_err:?}"
        );
        assert!(!seen_staged.expect("staged path captured").exists());
        assert!(staged_files_in(&skill_dir).is_empty());
        assert_eq!(
            fs::symlink_metadata(&skill_path)
                .expect("dest metadata after race")
                .len(),
            u64::try_from(plus_one.len()).expect("plus_one length fits u64")
        );
    }

    const UNINSTALL_TEST_PARENTS: &[&str] = &[".claude", "skills", "upstroke"];
    const UNINSTALL_EDIT: &[u8] = b"local edit";
    const UNINSTALL_REPLACEMENT: &[u8] = b"other text";

    fn seed_staged_uninstall(anchor: &Path) -> (PathBuf, PathBuf, StagedIdentity, fs::File) {
        let dir = join_components(anchor, UNINSTALL_TEST_PARENTS);
        fs::create_dir_all(&dir).expect("create uninstall restore directory");
        let staged = dir.join(".upstroke-skill-uninstall-test.tmp");
        fs::write(&staged, UNINSTALL_EDIT).expect("write edited staged backup");
        let handle = fs::File::open(&staged).expect("pin staged backup");
        let meta = handle.metadata().expect("stat staged backup handle");
        let id = staged_identity_from_metadata(&meta, Some(meta.len()));
        (staged, dir.join("SKILL.md"), id, handle)
    }

    fn uninstall_refusal_message(error: UpstrokeError) -> String {
        let UpstrokeError::Refused { message } = error else {
            panic!("expected a refusal, got {error:?}");
        };
        message
    }

    fn assert_unverified_uninstall_backup(error: UpstrokeError, staged: &Path) {
        let message = uninstall_refusal_message(error);
        assert!(
            message.contains(&format!(
                "staged backup at {} is missing or could not be verified",
                sanitized_path(staged)
            )),
            "{message}"
        );
        assert!(!message.contains("edited copy preserved at"), "{message}");
    }

    fn change_uninstall_backup(staged: &Path, replace: bool) {
        if replace {
            assert_eq!(UNINSTALL_EDIT.len(), UNINSTALL_REPLACEMENT.len());
            fs::rename(staged, staged.with_extension("prior")).expect("move pinned backup aside");
            fs::write(staged, UNINSTALL_REPLACEMENT).expect("write same-length replacement backup");
        } else {
            fs::remove_file(staged).expect("remove staged backup");
        }
    }

    #[test]
    fn uninstall_without_force_refuses_and_restores_concurrent_local_edit() {
        let root = scratch("skill-uninstall-concurrent-edit");
        let anchor = fs::canonicalize(root.path()).expect("canonical project");
        install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: SkillLocations {
                home_dir: None,
                project_dir: anchor.clone(),
            },
        })
        .expect("install matching skill");
        let targets = resolve_targets(&anchor, SkillScope::Project, AgentSelection::Claude);
        let target = targets.first().expect("Claude target");
        let edited = b"concurrent-local-edit";
        let error = remove_skill_file_with_hooks(
            &anchor,
            target,
            &canonical_skill_bytes(),
            false,
            |skill_path| {
                fs::write(skill_path, edited).expect("edit skill after the removal check");
                Ok(())
            },
            |_| panic!("a refused uninstall must stop before directory cleanup"),
        )
        .expect_err("uninstall must refuse after restoring the local edit");
        let message = uninstall_refusal_message(error);
        assert!(message.contains("--force"), "{message}");
        assert_eq!(fs::read(&target.path).expect("read restored edit"), edited);

        let dir = target.path.parent().expect("skill directory");
        let backups: Vec<_> = fs::read_dir(dir)
            .expect("list skill directory")
            .map(|entry| entry.expect("read directory entry"))
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".upstroke-skill-uninstall-")
            })
            .collect();
        #[cfg(unix)]
        assert!(backups.is_empty(), "Unix cleans up the verified backup");
        #[cfg(not(unix))]
        {
            assert_eq!(backups.len(), 1);
            let backup = backups.first().expect("retained backup").path();
            assert_eq!(fs::read(&backup).expect("read retained backup"), edited);
            assert!(message.contains(&format!(
                "edited copy preserved at {}",
                sanitized_path(&backup)
            )));
        }

        let collision = scratch("skill-uninstall-hard-link-collision");
        let anchor = fs::canonicalize(collision.path()).expect("canonical collision project");
        let (staged, dest, id, mut handle) = seed_staged_uninstall(&anchor);
        fs::write(&dest, UNINSTALL_REPLACEMENT).expect("create newer SKILL.md");
        let error = restore_staged_uninstall(
            &anchor,
            UNINSTALL_TEST_PARENTS,
            &staged,
            &dest,
            id,
            &mut handle,
        )
        .expect_err("restore must leave the newer file untouched");
        let message = uninstall_refusal_message(error);
        assert!(message.contains(&format!("newer file exists at {}", sanitized_path(&dest))));
        assert!(message.contains(&format!(
            "edited copy preserved at {}",
            sanitized_path(&staged)
        )));
        assert_eq!(
            fs::read(&dest).expect("read newer file"),
            UNINSTALL_REPLACEMENT
        );
        assert_eq!(
            fs::read(&staged).expect("read retained edit"),
            UNINSTALL_EDIT
        );
    }

    #[test]
    fn restore_staged_uninstall_create_new_fallback_refuses_an_invalid_backup() {
        for replace in [false, true] {
            let root = scratch("skill-uninstall-create-new-invalid-source");
            let anchor = fs::canonicalize(root.path()).expect("canonical project");
            let (staged, dest, id, mut handle) = seed_staged_uninstall(&anchor);
            let restore = UninstallRestore {
                canonical_anchor: &anchor,
                parent_components: UNINSTALL_TEST_PARENTS,
                staged: &staged,
                dest: &dest,
                id,
            };
            let error = restore_staged_uninstall_using(
                &restore,
                &mut handle,
                |staged, _| {
                    // This interleaves after the first verified reopen and before
                    // the failed hard-link operation hands off to exclusive create.
                    change_uninstall_backup(staged, replace);
                    Err(io::ErrorKind::Unsupported.into())
                },
                |_, _| panic!("an invalid restore source must never create SKILL.md"),
            )
            .expect_err("restore must refuse an invalid source before exclusive create");
            assert_unverified_uninstall_backup(error, &staged);
            assert!(!dest.exists(), "SKILL.md must stay absent");
            if replace {
                assert_eq!(
                    fs::read(&staged).expect("read replacement backup"),
                    UNINSTALL_REPLACEMENT
                );
            }
        }
    }

    #[test]
    fn restore_staged_uninstall_permission_denied_link_falls_back_to_exclusive_create() {
        let root = scratch("skill-uninstall-create-new-success");
        let anchor = fs::canonicalize(root.path()).expect("canonical project");
        let (staged, dest, id, mut handle) = seed_staged_uninstall(&anchor);
        let restore = UninstallRestore {
            canonical_anchor: &anchor,
            parent_components: UNINSTALL_TEST_PARENTS,
            staged: &staged,
            dest: &dest,
            id,
        };
        let error = restore_staged_uninstall_using(
            &restore,
            &mut handle,
            |_, _| Err(io::ErrorKind::PermissionDenied.into()),
            |_, _| Ok(()),
        )
        .expect_err("uninstall must refuse even after a successful copy");
        assert!(uninstall_refusal_message(error).contains("--force"));
        assert_eq!(fs::read(&dest).expect("read restored file"), UNINSTALL_EDIT);
        #[cfg(unix)]
        assert!(!staged.exists(), "verified copy allows backup cleanup");
        #[cfg(not(unix))]
        assert_eq!(
            fs::read(&staged).expect("read retained backup"),
            UNINSTALL_EDIT
        );
        drop(handle);

        let (staged, dest, id, mut handle) = seed_staged_uninstall(&anchor);
        let restore = UninstallRestore {
            canonical_anchor: &anchor,
            parent_components: UNINSTALL_TEST_PARENTS,
            staged: &staged,
            dest: &dest,
            id,
        };
        fs::write(&dest, UNINSTALL_REPLACEMENT).expect("write newer SKILL.md");
        let error = restore_staged_uninstall_using(
            &restore,
            &mut handle,
            |_, _| Err(io::ErrorKind::PermissionDenied.into()),
            |_, _| panic!("a collision must never overwrite SKILL.md"),
        )
        .expect_err("exclusive creation must refuse a destination collision");
        let message = uninstall_refusal_message(error);
        assert!(message.contains(&format!("newer file exists at {}", sanitized_path(&dest))));
        assert!(message.contains(&format!(
            "edited copy preserved at {}",
            sanitized_path(&staged)
        )));
        assert_eq!(
            fs::read(&dest).expect("read newer file"),
            UNINSTALL_REPLACEMENT
        );
        assert_eq!(
            fs::read(&staged).expect("read backed-up edit"),
            UNINSTALL_EDIT
        );

        #[cfg(unix)]
        {
            fs::remove_file(&dest).expect("clear the prior destination");
            assert_eq!(UNINSTALL_EDIT.len(), UNINSTALL_REPLACEMENT.len());
            let error =
                restore_staged_uninstall_via_create_new_with(&restore, &mut handle, |dest, _| {
                    let before =
                        fs::symlink_metadata(dest).expect("stat freshly copied destination");
                    fs::write(dest, UNINSTALL_REPLACEMENT).expect("overwrite destination in place");
                    let after = fs::symlink_metadata(dest).expect("stat overwritten destination");
                    assert_eq!(
                        (before.dev(), before.ino(), before.len()),
                        (after.dev(), after.ino(), after.len())
                    );
                    Ok(())
                })
                .expect_err(
                    "uninstall must refuse and keep the original edit after a same-length write",
                );
            let message = uninstall_refusal_message(error);
            assert!(message.contains(&format!(
                "edited copy preserved at {}",
                sanitized_path(&staged)
            )));
            assert_eq!(
                fs::read(&dest).expect("read overwritten copy"),
                UNINSTALL_REPLACEMENT
            );
            assert_eq!(
                fs::read(&staged).expect("read kept original edit"),
                UNINSTALL_EDIT
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn restore_staged_uninstall_hard_link_retains_backup_on_same_length_destination_swap() {
        let root = scratch("skill-uninstall-hard-link-destination-swap");
        let anchor = fs::canonicalize(root.path()).expect("canonical project");
        let (staged, dest, id, mut handle) = seed_staged_uninstall(&anchor);
        let error = restore_staged_uninstall_with(
            &anchor,
            UNINSTALL_TEST_PARENTS,
            &staged,
            &dest,
            id,
            &mut handle,
            |dest, _| {
                assert_eq!(fs::read(dest).expect("read linked edit"), UNINSTALL_EDIT);
                fs::remove_file(dest).expect("unlink restored destination");
                assert_eq!(UNINSTALL_EDIT.len(), UNINSTALL_REPLACEMENT.len());
                fs::write(dest, UNINSTALL_REPLACEMENT).expect("swap in same-length destination");
                Ok(())
            },
        )
        .expect_err("a destination swap must retain the staged backup");
        let message = uninstall_refusal_message(error);
        assert!(message.contains(&format!(
            "edited copy preserved at {}",
            sanitized_path(&staged)
        )));
        assert_eq!(
            fs::read(&dest).expect("read swapped destination"),
            UNINSTALL_REPLACEMENT
        );
        assert_eq!(
            fs::read(&staged).expect("read retained backup"),
            UNINSTALL_EDIT
        );
    }

    #[test]
    fn restore_staged_uninstall_missing_or_replaced_backup_emits_distinct_diagnostic() {
        for replace in [false, true] {
            let root = scratch("skill-uninstall-unverified-backup");
            let anchor = fs::canonicalize(root.path()).expect("canonical project");
            let (staged, dest, id, mut handle) = seed_staged_uninstall(&anchor);
            let error = restore_staged_uninstall_with(
                &anchor,
                UNINSTALL_TEST_PARENTS,
                &staged,
                &dest,
                id,
                &mut handle,
                |_, staged| {
                    change_uninstall_backup(staged, replace);
                    Ok(())
                },
            )
            .expect_err("restore must refuse without claiming the edited backup was kept");
            assert_unverified_uninstall_backup(error, &staged);
            assert_eq!(fs::read(&dest).expect("read restored edit"), UNINSTALL_EDIT);
            if replace {
                assert_eq!(
                    fs::read(&staged).expect("read replacement backup"),
                    UNINSTALL_REPLACEMENT
                );
            } else {
                assert!(!staged.exists());
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn staged_uninstall_backup_rechecks_the_parent_chain_after_comparing_bytes() {
        let root = scratch("skill-uninstall-backup-parent-change");
        let anchor = fs::canonicalize(root.path()).expect("canonical project");
        let (staged, dest, id, mut handle) = seed_staged_uninstall(&anchor);
        let restore = UninstallRestore {
            canonical_anchor: &anchor,
            parent_components: UNINSTALL_TEST_PARENTS,
            staged: &staged,
            dest: &dest,
            id,
        };
        let skills = anchor.join(".claude").join("skills");
        let relocated = anchor.join("relocated-skills");
        let verified = open_verified_staged_backup(&restore, &mut handle, |backup, pinned| {
            let identical = files_have_identical_bytes(backup, pinned)?;
            fs::rename(&skills, &relocated).expect("relocate the staged file's parent");
            std::os::unix::fs::symlink(&relocated, &skills)
                .expect("symlink to the relocated parent");
            assert!(
                staged_uninstall_path_matches(&staged, id),
                "leaf still resolves to the same inode"
            );
            Ok(identical)
        });
        assert!(
            verified.is_none(),
            "a symlinked ancestor invalidates the comparison"
        );
        let error = restore_staged_uninstall_via_create_new_with(&restore, &mut handle, |_, _| {
            panic!("invalid parents must stop exclusive creation")
        })
        .expect_err("restore must fail closed with a symlinked ancestor");
        assert_unverified_uninstall_backup(error, &staged);
        assert!(!dest.exists());
        assert_eq!(
            fs::read(&staged).expect("read backup through symlink"),
            UNINSTALL_EDIT
        );
    }

    #[cfg(unix)]
    #[test]
    fn install_and_uninstall_mid_mutation_failures_preserve_partial_report() {
        use std::os::unix::fs::PermissionsExt as _;

        let root = scratch("skill-partial-report");
        let project = fs::canonicalize(root.path()).expect("canonical project");
        let install_options = InstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: SkillLocations {
                home_dir: None,
                project_dir: project.clone(),
            },
        };
        let claude_path = join_components(&project, &CLAUDE_COMPONENTS);
        let agents = project.join(".agents");
        fs::create_dir(&agents).expect("create the second target's agent directory");
        {
            let _restore = RestoreDirectoryPermissions(&agents);
            fs::set_permissions(&agents, fs::Permissions::from_mode(0o555))
                .expect("deny .agents writes");
            let probe = agents.join("creation-probe");
            match fs::create_dir(&probe) {
                Ok(()) => {
                    fs::remove_dir(&probe).expect("remove successful permission probe");
                    return;
                }
                Err(source) => assert_eq!(source.kind(), io::ErrorKind::PermissionDenied),
            }
            let SkillCommandError {
                partial_report,
                error,
            } = install(&install_options).expect_err("install fails on the second target");
            assert!(matches!(error, UpstrokeError::Filesystem { source, .. }
                if source.kind() == io::ErrorKind::PermissionDenied));
            let partial = partial_report.expect("report the installed Claude target");
            assert_eq!(partial.operation, OperationKind::Install);
            assert_eq!(partial.scope, SkillScope::Project);
            assert!(!partial.dry_run);
            assert_eq!(partial.targets.len(), 1);
            let claude = partial.targets.first().expect("completed Claude target");
            assert_eq!(claude.path, claude_path);
            assert_eq!(claude.requested_agents, [SkillAgent::Claude]);
            assert_eq!(claude.outcome, TargetOutcome::Installed);
            let rendered = render_report(&partial);
            assert!(rendered.contains(&format!(
                "claude: {} — installed",
                sanitized_path(&claude_path)
            )));
            assert!(rendered.contains("commit or .gitignore"));
            assert!(claude_path.is_file());
        }

        install(&install_options).expect("install both targets for uninstall");
        let agents_path = join_components(&project, &AGENTS_COMPONENTS);
        let agents_skill_dir = agents_path
            .parent()
            .expect("second target's skill directory");
        {
            let _restore = RestoreDirectoryPermissions(agents_skill_dir);
            fs::set_permissions(agents_skill_dir, fs::Permissions::from_mode(0o555))
                .expect("deny .agents skill directory writes");
            let SkillCommandError {
                partial_report,
                error,
            } = uninstall(&UninstallOptions {
                agent: AgentSelection::All,
                scope: SkillScope::Project,
                dry_run: false,
                force: false,
                locations: install_options.locations,
            })
            .expect_err("uninstall fails on the second target");
            assert!(matches!(error, UpstrokeError::Filesystem { source, .. }
                if source.kind() == io::ErrorKind::PermissionDenied));
            let partial = partial_report.expect("report the removed Claude target");
            assert_eq!(partial.operation, OperationKind::Uninstall);
            assert_eq!(partial.scope, SkillScope::Project);
            assert!(!partial.dry_run);
            assert_eq!(partial.targets.len(), 1);
            let claude = partial.targets.first().expect("completed Claude target");
            assert_eq!(claude.path, claude_path);
            assert_eq!(claude.requested_agents, [SkillAgent::Claude]);
            assert_eq!(claude.outcome, TargetOutcome::Removed { dir_removed: true });
            assert!(render_report(&partial).contains(&format!(
                "claude: {} — removed (directory removed)",
                sanitized_path(&claude_path),
            )));
            assert!(!claude_path.exists());
            assert!(agents_path.is_file());
        }

        let first = scratch("skill-partial-report-first-target");
        let claude_dir = first.path().join(".claude");
        fs::create_dir(&claude_dir).expect("create the first target's agent directory");
        let _restore = RestoreDirectoryPermissions(&claude_dir);
        fs::set_permissions(&claude_dir, fs::Permissions::from_mode(0o555))
            .expect("deny .claude writes");
        let error = install(&InstallOptions {
            locations: SkillLocations {
                home_dir: None,
                project_dir: first.path().to_path_buf(),
            },
            ..install_options
        })
        .expect_err("install fails before any targets complete");
        assert!(
            matches!(error.error, UpstrokeError::Filesystem { source, .. }
            if source.kind() == io::ErrorKind::PermissionDenied)
        );
        assert!(error.partial_report.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn uninstall_reports_removed_files_and_continues_when_directory_removal_fails() {
        use std::os::unix::fs::PermissionsExt as _;

        let root = scratch("skill-uninstall-directory-permission-denied");
        let project = fs::canonicalize(root.path()).expect("canonical project");
        let claude_path = join_components(&project, &CLAUDE_COMPONENTS);
        let agents_path = join_components(&project, &AGENTS_COMPONENTS);
        let claude_dir = claude_path.parent().expect("Claude skill directory");
        let agents_dir = agents_path.parent().expect("shared skill directory");
        let claude_skills = claude_dir.parent().expect("Claude skills directory");
        let locations = SkillLocations {
            home_dir: None,
            project_dir: project,
        };
        install(&InstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: locations.clone(),
        })
        .expect("install both project targets");

        let _restore = RestoreDirectoryPermissions(claude_skills);
        fs::set_permissions(claude_dir, fs::Permissions::from_mode(0o755))
            .expect("allow writes inside Claude's upstroke directory");
        fs::set_permissions(claude_skills, fs::Permissions::from_mode(0o555))
            .expect("deny writes in Claude's skills directory");
        let probe = claude_skills.join("perm-probe");
        match fs::create_dir(&probe) {
            Ok(()) => {
                fs::remove_dir(&probe).expect("remove successful permission probe");
                return;
            }
            Err(source) => assert_eq!(source.kind(), io::ErrorKind::PermissionDenied),
        }

        let report = uninstall(&UninstallOptions {
            agent: AgentSelection::All,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations,
        })
        .expect("uninstall completes both targets despite a directory removal error");

        assert_eq!(report.targets.len(), 2);
        let claude = report.targets.first().expect("Claude target");
        let agents = report.targets.get(1).expect("shared target");
        assert_eq!(claude.path, claude_path);
        assert_eq!(
            claude.outcome,
            TargetOutcome::Removed { dir_removed: false }
        );
        assert!(!claude_path.exists());
        assert!(claude_dir.is_dir());
        assert!(
            fs::read_dir(claude_dir)
                .expect("list retained Claude skill directory")
                .next()
                .is_none()
        );
        assert_eq!(agents.path, agents_path);
        assert_eq!(agents.outcome, TargetOutcome::Removed { dir_removed: true });
        assert!(!agents_path.exists());
        assert!(!agents_dir.exists());

        let rendered = render_report(&report);
        let claude_line = format!("claude: {} — removed", sanitized_path(&claude_path));
        let agents_line = format!(
            "codex, antigravity: {} — removed (directory removed)",
            sanitized_path(&agents_path)
        );
        assert!(
            rendered.lines().any(|line| line == claude_line),
            "{rendered}"
        );
        assert!(
            rendered.lines().any(|line| line == agents_line),
            "{rendered}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn remove_skill_file_rechecks_parent_chain_and_anchor_before_remove_dir() {
        let root = scratch("skill-uninstall-race-root");
        let outside = scratch("skill-uninstall-race-outside");
        let canonical_anchor = fs::canonicalize(root.path()).expect("canonical anchor");
        let canonical = canonical_skill_bytes();

        let installed = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: SkillLocations {
                home_dir: None,
                project_dir: root.path().to_path_buf(),
            },
        })
        .expect("install matching claude skill");
        assert_eq!(
            installed.targets.first().expect("claude target").outcome,
            TargetOutcome::Installed
        );

        let targets = resolve_targets(
            &canonical_anchor,
            SkillScope::Project,
            AgentSelection::Claude,
        );
        let target = targets.first().expect("resolved claude target");

        let outside_skills = outside.path().join("outside-skills");
        let outside_upstroke = outside_skills.join("upstroke");
        fs::create_dir_all(&outside_upstroke).expect("create outside empty upstroke dir");

        let claude_skills = canonical_anchor.join(".claude").join("skills");
        let moved_aside = canonical_anchor.join("skills-moved-aside");
        let err =
            remove_skill_file_with(&canonical_anchor, target, &canonical, false, |skill_dir| {
                assert_eq!(skill_dir, claude_skills.join("upstroke"));
                fs::rename(&claude_skills, &moved_aside).expect("move .claude/skills aside");
                std::os::unix::fs::symlink(&outside_skills, &claude_skills)
                    .expect("replace .claude/skills with symlink to outside dir");
                Ok(())
            })
            .expect_err("raced parent symlink before remove_dir must be refused");
        assert!(
            matches!(
                &err,
                UpstrokeError::Refused { message }
                    if message.contains("symlink") && message.contains("reparse point")
            ),
            "expected symlink/reparse point refusal, got: {err:?}"
        );
        assert!(
            outside_upstroke.is_dir(),
            "outside upstroke/ directory must remain untouched when parent chain is raced"
        );
        assert!(
            !moved_aside.join("upstroke").join("SKILL.md").exists(),
            "SKILL.md was removed before the post-removal parent recheck"
        );

        let gone_root = scratch("skill-uninstall-race-gone");
        let gone_anchor = fs::canonicalize(gone_root.path()).expect("canonical gone anchor");
        let gone_installed = install(&InstallOptions {
            agent: AgentSelection::Claude,
            scope: SkillScope::Project,
            dry_run: false,
            force: false,
            locations: SkillLocations {
                home_dir: None,
                project_dir: gone_root.path().to_path_buf(),
            },
        })
        .expect("install matching skill for post-removal NotFound test");
        assert_eq!(
            gone_installed
                .targets
                .first()
                .expect("claude target")
                .outcome,
            TargetOutcome::Installed
        );
        let gone_targets =
            resolve_targets(&gone_anchor, SkillScope::Project, AgentSelection::Claude);
        let gone_target = gone_targets.first().expect("resolved gone target");
        let outcome =
            remove_skill_file_with(&gone_anchor, gone_target, &canonical, false, |skill_dir| {
                fs::remove_dir(skill_dir).expect("remove empty skill_dir before recheck");
                Ok(())
            })
            .expect("disappeared skill_dir after SKILL.md removal must succeed cleanly");
        assert_eq!(outcome, TargetOutcome::Removed { dir_removed: false });
        assert!(
            !gone_anchor
                .join(".claude")
                .join("skills")
                .join("upstroke")
                .exists()
        );
    }

    #[cfg(unix)]
    #[test]
    fn staging_cleanup_refuses_to_unlink_through_raced_parent_symlink() {
        let root = scratch("skill-cleanup-race-root");
        let outside = scratch("skill-cleanup-race-outside");
        let canonical_anchor = fs::canonicalize(root.path()).expect("canonical anchor");
        let canonical = canonical_skill_bytes();

        let claude_skills = canonical_anchor.join(".claude").join("skills");
        let moved_aside = canonical_anchor.join("skills-moved-aside");
        let outside_skills = outside.path().join("skills");
        let outside_upstroke = outside_skills.join("upstroke");
        let mut outside_sentinel = None;

        let err = write_skill_file_with(
            &canonical_anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::Absent,
            false,
            |staged| {
                let staged_name = staged
                    .file_name()
                    .expect("staged path has filename")
                    .to_os_string();
                fs::create_dir_all(&outside_upstroke).expect("create outside skills/upstroke");
                let sentinel = outside_upstroke.join(&staged_name);
                fs::write(&sentinel, b"outside-staged-sentinel").expect("write outside sentinel");
                outside_sentinel = Some(sentinel);

                fs::rename(&claude_skills, &moved_aside).expect("move .claude/skills aside");
                std::os::unix::fs::symlink(&outside_skills, &claude_skills)
                    .expect("replace .claude/skills with symlink to outside/skills");
                Ok(())
            },
        )
        .expect_err("raced parent symlink during staging must fail with cleanup refusal");
        assert!(
            matches!(
                &err,
                UpstrokeError::WithCleanup(bundle)
                    if matches!(
                        bundle.primary.as_ref(),
                        UpstrokeError::Refused { message }
                            if message.contains("symlink") && message.contains("reparse point")
                    ) && bundle.additional.iter().any(|cleanup_err| matches!(
                        cleanup_err,
                        UpstrokeError::Refused { message }
                            if message.contains("symlink") && message.contains("reparse point")
                    ))
            ),
            "expected WithCleanup carrying symlink/reparse refusals, got: {err:?}"
        );
        let rendered = err.to_string();
        assert!(
            rendered.contains("symlink")
                && rendered.contains("reparse point")
                && rendered.contains("additional cleanup failure"),
            "rendered error must report symlink/reparse refusal in cleanup: {rendered}"
        );

        let sentinel = outside_sentinel.expect("outside sentinel path recorded");
        assert!(
            sentinel.is_file(),
            "outside sentinel with identical staged filename must not be unlinked"
        );
        assert_eq!(
            fs::read(&sentinel).expect("read outside sentinel"),
            b"outside-staged-sentinel"
        );
        assert!(
            !outside_upstroke.join("SKILL.md").exists(),
            "publication must not write SKILL.md into outside symlink target"
        );

        let gone_root = scratch("skill-cleanup-race-gone");
        let gone_anchor = fs::canonicalize(gone_root.path()).expect("canonical gone anchor");
        let gone_err = write_skill_file_with(
            &gone_anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::Absent,
            false,
            |staged| {
                let parent = staged.parent().expect("staged has parent dir");
                fs::remove_file(staged).expect("remove staged file");
                fs::remove_dir(parent).expect("remove empty parent dir");
                Ok(())
            },
        )
        .expect_err("disappeared parent directory before publication must be refused");
        assert!(
            matches!(
                &gone_err,
                UpstrokeError::Refused { message }
                    if message.contains("parent directory disappeared before publication")
            ),
            "disappeared parent cleanup must return Ok(()) without wrapping WithCleanup, got: \
             {gone_err:?}"
        );
    }

    #[test]
    fn rendered_report_sanitizes_control_characters_in_paths_and_reasons() {
        let report = SkillReport {
            operation: OperationKind::Status,
            scope: SkillScope::Project,
            dry_run: false,
            targets: vec![
                TargetReport {
                    path: PathBuf::from(
                        "proj/\nline\r\x1b[31mred\x1b[0m/.claude/skills/upstroke/SKILL.md",
                    ),
                    requested_agents: vec![SkillAgent::Claude],
                    all_agents_for_path: vec![SkillAgent::Claude],
                    outcome: TargetOutcome::Refused {
                        reason: "bad\nline\r\x1b[31mboom\x1b[0m\x07".to_owned(),
                    },
                },
                TargetReport {
                    path: PathBuf::from("proj/.agents/skills/upstroke/SKILL.md"),
                    requested_agents: vec![SkillAgent::Codex],
                    all_agents_for_path: vec![SkillAgent::Codex, SkillAgent::Antigravity],
                    outcome: TargetOutcome::UpToDate,
                },
            ],
        };

        let rendered = render_report(&report);
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(
            lines.len(),
            2,
            "control characters must not split a report entry across lines: {rendered:?}"
        );
        for line in &lines {
            assert!(
                !line.chars().any(char::is_control),
                "rendered line contains raw control character: {line:?}"
            );
            assert!(
                !line.contains('\x1b') && !line.contains('\r'),
                "rendered line contains raw ESC or CR: {line:?}"
            );
        }
        assert!(
            lines[0].contains("\\u{1b}[31m") && lines[0].contains("\\u{7}"),
            "control escapes should be rendered visibly: {:?}",
            lines[0]
        );

        let shared_uninstall = SkillReport {
            operation: OperationKind::Uninstall,
            scope: SkillScope::Project,
            dry_run: true,
            targets: vec![TargetReport {
                path: PathBuf::from("proj/\n\r\x1b[31m/.agents/skills/upstroke/SKILL.md"),
                requested_agents: vec![SkillAgent::Codex],
                all_agents_for_path: vec![SkillAgent::Codex, SkillAgent::Antigravity],
                outcome: TargetOutcome::WouldRemove,
            }],
        };
        let uninstall_rendered = render_report(&shared_uninstall);
        let uninstall_lines: Vec<&str> = uninstall_rendered.lines().collect();
        assert_eq!(
            uninstall_lines.len(),
            2,
            "shared uninstall entry plus note must stay two lines: {uninstall_rendered:?}"
        );
        for line in &uninstall_lines {
            assert!(
                !line.chars().any(char::is_control),
                "shared uninstall line contains raw control character: {line:?}"
            );
        }
    }

    /// Production source files under `src/`, by repository-relative path.
    fn crate_sources() -> Vec<(String, String)> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
            let mut entries: Vec<PathBuf> = fs::read_dir(dir)
                .unwrap_or_else(|error| panic!("{} lists: {error}", dir.display()))
                .map(|entry| entry.expect("a directory entry").path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    walk(&path, root, out);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let relative = path
                        .strip_prefix(root)
                        .expect("a file under the root")
                        .to_string_lossy()
                        .replace('\\', "/");
                    let source = fs::read_to_string(&path)
                        .unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
                    out.push((relative, source));
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut out = Vec::new();
        walk(&root.join("src"), root, &mut out);
        out
    }

    /// Files outside `src/skill.rs` whose code, with comments and literals blanked,
    /// names the `skill` module identifier.
    fn reaches_the_skill_installer(sources: &[(String, String)]) -> Vec<&str> {
        sources
            .iter()
            .filter(|(path, _)| path != "src/skill.rs")
            .filter(|(_, source)| {
                let code = crate::effects::blank_comments_and_strings(source);
                code.match_indices("skill").any(|(at, _)| {
                    let before = code.get(..at).and_then(|prefix| prefix.chars().next_back());
                    let after = code
                        .get(at + "skill".len()..)
                        .and_then(|suffix| suffix.chars().next());
                    let bounded =
                        |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
                    bounded(before) && bounded(after)
                })
            })
            .map(|(path, _)| path.as_str())
            .collect()
    }

    #[test]
    fn only_the_cli_reaches_the_skill_installer() {
        let sources = crate_sources();
        assert!(
            sources.len() > 150,
            "only {} source files were read; the census is measuring nothing",
            sources.len()
        );
        for required in [
            "src/engine/coordinator.rs",
            "src/engine/topology/run.rs",
            "src/connect.rs",
            "src/capacity.rs",
        ] {
            assert!(
                sources.iter().any(|(path, _)| path == required),
                "`{required}` is not in the census's domain"
            );
        }
        assert_eq!(
            reaches_the_skill_installer(&sources),
            vec!["src/lib.rs", "src/main.rs"],
            "agent skill installation is strictly opt-in (DESIGN.md §18): the library root \
             declares the module, the CLI calls it only under `upstroke skill`, and nothing \
             else in the crate may name it"
        );
    }

    #[test]
    fn the_skill_census_sees_a_call_from_the_engine_and_ignores_prose() {
        let planted = vec![
            (
                "src/engine/planted.rs".to_owned(),
                "fn f() { let _ = crate::skill::install; }".to_owned(),
            ),
            (
                "src/engine/aliased.rs".to_owned(),
                "use crate::{skill as s};".to_owned(),
            ),
            (
                "src/engine/prose.rs".to_owned(),
                "// the skill installer is opt-in\nconst S: &str = \"skill\";\nfn skills() {}\n"
                    .to_owned(),
            ),
            (
                "src/skill.rs".to_owned(),
                "use crate::skill::install;".to_owned(),
            ),
        ];
        assert_eq!(
            reaches_the_skill_installer(&planted),
            vec!["src/engine/planted.rs", "src/engine/aliased.rs"]
        );
    }
}
