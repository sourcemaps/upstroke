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
//! **Write semantics.** Publication is atomic by rename, not durable: canonical LF bytes
//! are staged via `File::create_new` under a fresh ULID filename in the target directory,
//! written, closed, leaf re-checked, and renamed into place. No fsync barrier is called.
//! On any error after staging creation, cleanup removes only that staged file.
//!
//! **Removal semantics.** Uninstall removes `SKILL.md` and attempts `fs::remove_dir` on
//! its immediate `upstroke` directory only, never recursing and never touching parent
//! directories above `upstroke`.

// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause.
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use std::fs;
use std::io::{self, Write as _};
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
/// Returns [`UpstrokeError::Refused`] when the anchor is invalid or a race refusal
/// triggers during publication, [`UpstrokeError::Io`] / [`UpstrokeError::Filesystem`]
/// on filesystem failures, or [`UpstrokeError::WithCleanup`] if staged-file cleanup also
/// fails after a write or rename error.
pub fn install(options: &InstallOptions) -> Result<SkillReport, UpstrokeError> {
    let canonical_anchor = resolve_anchor(options.scope, &options.locations)?;
    let targets = resolve_targets(&canonical_anchor, options.scope, options.agent);
    let canonical_bytes = canonical_skill_bytes();

    let mut planned = Vec::with_capacity(targets.len());
    let mut any_refused = false;
    for target in targets {
        let plan = match inspect_target(&canonical_anchor, target.components, &canonical_bytes)? {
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
            InstallPlan::Install => {
                write_skill_file(
                    &canonical_anchor,
                    target.components,
                    &canonical_bytes,
                    LeafState::Absent,
                    options.force,
                )?;
                TargetOutcome::Installed
            }
            InstallPlan::Overwrite => {
                write_skill_file(
                    &canonical_anchor,
                    target.components,
                    &canonical_bytes,
                    LeafState::DiffersFromBundled,
                    options.force,
                )?;
                TargetOutcome::Overwritten
            }
            InstallPlan::Unchanged => TargetOutcome::Unchanged,
            InstallPlan::Refused(reason) => TargetOutcome::Refused { reason },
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
/// directories are removed. Only `SKILL.md` and its immediate empty `upstroke` directory
/// are ever removed.
///
/// # Errors
///
/// Returns [`UpstrokeError::Refused`] when the anchor is invalid or a race refusal
/// triggers during removal, or [`UpstrokeError::Io`] / [`UpstrokeError::Filesystem`]
/// on filesystem failures.
pub fn uninstall(options: &UninstallOptions) -> Result<SkillReport, UpstrokeError> {
    let canonical_anchor = resolve_anchor(options.scope, &options.locations)?;
    let targets = resolve_targets(&canonical_anchor, options.scope, options.agent);
    let canonical_bytes = canonical_skill_bytes();

    let mut planned = Vec::with_capacity(targets.len());
    let mut any_refused = false;
    for target in targets {
        let plan = match inspect_target(&canonical_anchor, target.components, &canonical_bytes)? {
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
                remove_skill_file(&canonical_anchor, &target, &canonical_bytes, options.force)?
            }
            UninstallPlan::NotInstalled => TargetOutcome::NotInstalled,
            UninstallPlan::Refused(reason) => TargetOutcome::Refused { reason },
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

        if report.operation == OperationKind::Uninstall && !shared_others.is_empty() {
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
        path: path.to_path_buf(),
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
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: raw_anchor.to_path_buf(),
                source,
            });
        }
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
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: canonical_anchor,
                source,
            });
        }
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
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: cursor,
                    source,
                });
            }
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
            let raw = fs::read(&cursor).map_err(|source| UpstrokeError::Io {
                path: cursor,
                source,
            })?;
            return Ok(TargetState::Safe(
                if normalize_crlf_bytes(&raw) == canonical_bytes {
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
                        let meta =
                            fs::symlink_metadata(&cursor).map_err(|source| UpstrokeError::Io {
                                path: cursor.clone(),
                                source,
                            })?;
                        verify_real_dir(&cursor, &meta)?;
                    }
                    Err(source) => {
                        return Err(fs_error("create skill directory", &cursor, source));
                    }
                }
            }
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: cursor,
                    source,
                });
            }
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
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: dir.to_path_buf(),
                source,
            });
        }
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

fn verify_publish_target(
    canonical_anchor: &Path,
    parent_components: &[&str],
    dest: &Path,
    bytes: &[u8],
    expected_existing: LeafState,
    force: bool,
) -> Result<(), UpstrokeError> {
    let mut cursor = canonical_anchor.to_path_buf();
    for component in parent_components {
        cursor.push(component);
        let meta = match fs::symlink_metadata(&cursor) {
            Ok(meta) => meta,
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "refusing path {}: parent directory disappeared before publication",
                        sanitized_path(&cursor)
                    ),
                });
            }
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: cursor,
                    source,
                });
            }
        };
        verify_real_dir(&cursor, &meta)?;
    }
    verify_dir_inside_anchor(canonical_anchor, &cursor)?;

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
                    LeafState::Absent => {
                        return Err(UpstrokeError::Refused {
                            message: format!(
                                "refusing to overwrite {}: file appeared after preflight; \
                                 re-run with --force to overwrite",
                                sanitized_path(dest)
                            ),
                        });
                    }
                    LeafState::MatchesBundled => {
                        let raw = fs::read(dest).map_err(|source| UpstrokeError::Io {
                            path: dest.to_path_buf(),
                            source,
                        })?;
                        if normalize_crlf_bytes(&raw) != bytes {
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
        Err(source) => Err(UpstrokeError::Io {
            path: dest.to_path_buf(),
            source,
        }),
    }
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

/// Stages canonical bytes beside the target skill file, invokes `before_rename` with
/// the staged file path, re-checks parent containment and leaf safety, and atomically
/// renames the staged file into place.
fn write_skill_file_with(
    canonical_anchor: &Path,
    components: &[&str],
    bytes: &[u8],
    expected_existing: LeafState,
    force: bool,
    before_rename: impl FnOnce(&Path) -> Result<(), UpstrokeError>,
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

    let mut file = fs::File::create_new(&staged)
        .map_err(|source| fs_error("stage skill file", &staged, source))?;

    let publish_result = (|| -> Result<(), UpstrokeError> {
        let write_result = file
            .write_all(bytes)
            .map_err(|source| fs_error("stage skill file", &staged, source));
        drop(file);
        write_result?;
        before_rename(&staged)?;
        verify_publish_target(
            canonical_anchor,
            parent_components,
            &dest,
            bytes,
            expected_existing,
            force,
        )?;
        fs::rename(&staged, &dest).map_err(|source| fs_error("publish skill file", &dest, source))
    })();

    if let Err(primary) = publish_result {
        let cleanup = match fs::remove_file(&staged) {
            Ok(()) => Ok(()),
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(fs_error("remove staged skill file", &staged, source)),
        };
        return Err(primary.with_cleanup(cleanup));
    }

    Ok(())
}

fn remove_skill_file(
    canonical_anchor: &Path,
    target: &ResolvedTarget,
    canonical_bytes: &[u8],
    force: bool,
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

    let skill_dir = join_components(canonical_anchor, parent_components);
    verify_dir_inside_anchor(canonical_anchor, &skill_dir)?;

    match fs::remove_file(&target.path) {
        Ok(()) => {}
        Err(source) if source.kind() == io::ErrorKind::NotFound => {
            return Ok(TargetOutcome::NotInstalled);
        }
        Err(source) => {
            return Err(fs_error("remove skill file", &target.path, source));
        }
    }

    let dir_removed = match fs::symlink_metadata(&skill_dir) {
        Ok(meta) => {
            verify_real_dir(&skill_dir, &meta)?;
            match fs::remove_dir(&skill_dir) {
                Ok(()) => true,
                Err(source)
                    if matches!(
                        source.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
                    ) =>
                {
                    false
                }
                Err(source) => {
                    return Err(fs_error("remove empty skill directory", &skill_dir, source));
                }
            }
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => false,
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: skill_dir,
                source,
            });
        }
    };

    Ok(TargetOutcome::Removed { dir_removed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rundir::scratch_tree::ScratchTree;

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
            locations,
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
            uninstall_rendered.contains("shared with antigravity")
                && uninstall_rendered.contains("also affects shared agent(s): antigravity"),
            "single-agent codex uninstall must warn about antigravity: {uninstall_rendered}"
        );
        assert!(!agents_path.exists());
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
                matches!(install_err, UpstrokeError::Refused { .. }),
                "{label} install: expected Refused, got {install_err:?}"
            );

            let uninstall_err = uninstall(&UninstallOptions {
                agent: AgentSelection::All,
                scope,
                dry_run: false,
                force: true,
                locations,
            })
            .expect_err("uninstall must refuse invalid anchor");
            assert!(
                matches!(uninstall_err, UpstrokeError::Refused { .. }),
                "{label} uninstall: expected Refused, got {uninstall_err:?}"
            );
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
        let rename_err = write_skill_file_with(
            &canonical_anchor,
            &CLAUDE_COMPONENTS,
            &canonical,
            LeafState::DiffersFromBundled,
            true,
            |staged| {
                seen_staged = Some(staged.to_path_buf());
                assert!(staged.is_file());
                fs::remove_file(staged).expect("remove staged file to force rename error");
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
        assert!(!seen_staged.expect("staged path captured").exists());
        assert!(staged_files_in(&claude_dir).is_empty());
        assert_eq!(
            fs::read(&claude_dest).expect("read existing skill after rename error"),
            b"existing-skill-v1"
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
