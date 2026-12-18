#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

const TORN_REGISTRATION: &str = "foreign-torn";

pub(in super::super) fn after_capture_failed(error: impl std::fmt::Display) -> UpstrokeError {
    UpstrokeError::Git {
        message: format!("the test's after-capture step: {error}"),
    }
}

pub(in super::super) fn git_after_capture(
    root: &Path,
    args: &[&str],
) -> Result<String, UpstrokeError> {
    let output = TestCommand::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(after_capture_failed)?;
    if !output.status.success() {
        return Err(after_capture_failed(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn torn_registration_of(repo: &Path) -> PathBuf {
    repo.join(".git").join("worktrees").join(TORN_REGISTRATION)
}

pub(super) fn plant_a_torn_registration_in(repo: &Path) -> std::io::Result<PathBuf> {
    let admin = torn_registration_of(repo);
    fs_create_dir_all(&admin)?;
    let checkout = repo.with_file_name("torn-checkout").join(".git");
    let mut gitdir =
        crate::runner::host::GitdirRule::native().spelling(checkout.as_os_str().as_encoded_bytes());
    gitdir.push(b'\n');
    fs_write(admin.join("gitdir"), gitdir)?;
    fs_write(admin.join("commondir"), b"")?;
    Ok(admin)
}

pub(in super::super) fn repair_the_torn_registration(repo: &Path) {
    fs_remove_dir_all(torn_registration_of(repo)).expect("the operator removes the residue");
}

fn captured_marker(repo: &Path) -> PathBuf {
    repo.with_file_name("captured.txt")
}

pub(super) fn record_the_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    fs_write(
        captured_marker(workspace.root()),
        format!(
            "{} {} {}",
            candidate.branch_ref, candidate.parent_oid, candidate.tree_oid
        ),
    )
    .map_err(after_capture_failed)
}

pub(in super::super) fn captured(repo: &Path) -> (String, String, String) {
    let text = fs::read_to_string(captured_marker(repo)).expect("the capture was recorded");
    let mut parts = text.split_whitespace().map(str::to_owned);
    let mut next = || parts.next().expect("three captured identities");
    (next(), next(), next())
}

pub(in super::super) fn tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    plant_a_torn_registration_in(workspace.root())
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn unstage_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    git_after_capture(
        workspace.root(),
        &["reset", "-q", "HEAD", "--", "agent-output.txt"],
    )?;
    plant_a_torn_registration_in(workspace.root())
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(in super::super) fn move_head_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let moved = git_after_capture(
        root,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            "HEAD",
            "-m",
            "moved after capture",
        ],
    )?;
    git_after_capture(root, &["update-ref", &candidate.branch_ref, &moved])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(in super::super) fn block_the_kept_pin_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let run_id =
        rundir::latest_run(root).ok_or_else(|| after_capture_failed("no run has started"))?;
    let below = format!(
        "{}{}/blocker",
        super::coordinator::prepared_pin_ref(&run_id, 0, 1),
        crate::workspace::KEPT_PIN_SUFFIX
    );
    git_after_capture(root, &["update-ref", &below, &candidate.parent_oid])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn block_the_snapshot_store_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let run_id = rundir::latest_run(workspace.root())
        .ok_or_else(|| after_capture_failed("no run has started"))?;
    let store = paths_of(workspace.root(), &run_id).gate_worktrees();
    fs_create_dir_all(&store).map_err(after_capture_failed)?;
    let intents = store.join("intents");
    if intents.is_dir() {
        fs_remove_dir_all(&intents).map_err(after_capture_failed)?;
    }
    fs_write(&intents, "not a directory\n").map_err(after_capture_failed)
}

pub(super) fn fail_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    Err(after_capture_failed(
        "an attempt error that is not the registry's",
    ))
}

pub(super) fn replace_the_new_blob_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let listing = git_after_capture(
        root,
        &[
            "-c",
            "core.useReplaceRefs=false",
            "ls-tree",
            &candidate.tree_oid,
            "new.txt",
        ],
    )?;
    let original = listing
        .split_whitespace()
        .nth(2)
        .ok_or_else(|| after_capture_failed("no new.txt in the captured tree"))?
        .to_owned();
    let other = root.with_file_name("replacement.txt");
    fs_write(&other, "replacement content\n").map_err(after_capture_failed)?;
    let replacement = git_after_capture(root, &["hash-object", "-w", &other.to_string_lossy()])?;
    git_after_capture(root, &["replace", &original, &replacement])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(super) fn replace_the_captured_tree_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let parent_tree = git_after_capture(
        root,
        &[
            "-c",
            "core.useReplaceRefs=false",
            "rev-parse",
            &format!("{}^{{tree}}", candidate.parent_oid),
        ],
    )?;
    git_after_capture(root, &["replace", &candidate.tree_oid, &parent_tree])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

fn the_parent_of(root: &Path, commit: &str) -> Result<String, UpstrokeError> {
    git_after_capture(root, &["rev-parse", &format!("{commit}^")])
}

pub(in super::super) fn move_back_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let recorded = the_parent_of(root, &candidate.parent_oid)?;
    git_after_capture(root, &["update-ref", &candidate.branch_ref, &recorded])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(in super::super) fn reset_hard_back_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let recorded = the_parent_of(root, &candidate.parent_oid)?;
    git_after_capture(root, &["reset", "-q", "--hard", &recorded])?;
    plant_a_torn_registration_in(root)
        .map(|_| ())
        .map_err(after_capture_failed)
}

pub(in super::super) fn detach_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    git_after_capture(workspace.root(), &["checkout", "-q", "--detach"])?;
    tear_after_capture(workspace, candidate)
}

pub(in super::super) fn switch_away_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    git_after_capture(workspace.root(), &["switch", "-q", "-c", "other"])?;
    tear_after_capture(workspace, candidate)
}

pub(in super::super) fn delete_the_branch_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    git_after_capture(
        workspace.root(),
        &["update-ref", "-d", &candidate.branch_ref],
    )?;
    tear_after_capture(workspace, candidate)
}

pub(in super::super) fn make_the_branch_symbolic_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    git_after_capture(root, &["branch", "-q", "victim", &candidate.parent_oid])?;
    git_after_capture(
        root,
        &["symbolic-ref", &candidate.branch_ref, "refs/heads/victim"],
    )?;
    tear_after_capture(workspace, candidate)
}

#[cfg(unix)]
pub(in super::super) fn mode_of(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs_set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(unix)]
pub(in super::super) fn make_the_store_read_only_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let git = workspace.root().join(".git");
    mode_of(&git.join("refs"), 0o555).map_err(after_capture_failed)?;
    mode_of(&git, 0o555).map_err(after_capture_failed)
}

#[cfg(unix)]
pub(in super::super) fn make_the_refs_read_only_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    tear_after_capture(workspace, candidate)?;
    mode_of(&workspace.root().join(".git").join("refs"), 0o555).map_err(after_capture_failed)
}

pub(in super::super) fn block_above_the_kept_pin_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let run_id =
        rundir::latest_run(root).ok_or_else(|| after_capture_failed("no run has started"))?;
    let above = format!("refs/upstroke/prepared/{run_id}");
    git_after_capture(root, &["update-ref", &above, &candidate.parent_oid])?;
    tear_after_capture(workspace, candidate)
}

fn kept_name_after_capture(workspace: &Workspace) -> Result<String, UpstrokeError> {
    let run_id = rundir::latest_run(workspace.root())
        .ok_or_else(|| after_capture_failed("no run has started"))?;
    Ok(format!(
        "{}{}",
        super::coordinator::prepared_pin_ref(&run_id, 0, 1),
        crate::workspace::KEPT_PIN_SUFFIX
    ))
}

pub(in super::super) fn make_the_kept_name_symbolic_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let kept = kept_name_after_capture(workspace)?;
    git_after_capture(
        workspace.root(),
        &["symbolic-ref", &kept, &candidate.branch_ref],
    )?;
    tear_after_capture(workspace, candidate)
}

pub(in super::super) fn plant_a_foreign_ref_at_the_kept_name_and_tear_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let kept = kept_name_after_capture(workspace)?;
    git_after_capture(
        workspace.root(),
        &["update-ref", &kept, &candidate.parent_oid],
    )?;
    tear_after_capture(workspace, candidate)
}

pub(super) fn exit_after_capture(
    _workspace: &Workspace,
    _candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    std::process::exit(CRASH_EXIT_CODE)
}

pub(in super::super) fn advance_the_branch_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    let moved = git_after_capture(
        root,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            "HEAD",
            "-m",
            "moved after capture",
        ],
    )?;
    git_after_capture(root, &["update-ref", &candidate.branch_ref, &moved]).map(|_| ())
}

pub(in super::super) fn shared_indexes_of(repo: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(repo.join(".git"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
                .filter(|name| name.starts_with("sharedindex."))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

pub(in super::super) fn shared_indexes_marker(repo: &Path) -> PathBuf {
    repo.with_file_name("shared-indexes-at-the-arm.txt")
}

pub(in super::super) fn record_shared_indexes_and_fail_after_capture(
    workspace: &Workspace,
    candidate: &crate::workspace::CapturedCandidate,
) -> Result<(), UpstrokeError> {
    record_the_capture(workspace, candidate)?;
    let root = workspace.root();
    fs_write(
        shared_indexes_marker(root),
        shared_indexes_of(root).join("\n"),
    )
    .map_err(after_capture_failed)?;
    Err(after_capture_failed(
        "an attempt error that is not the registry's",
    ))
}
