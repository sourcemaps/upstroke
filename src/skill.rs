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
}
