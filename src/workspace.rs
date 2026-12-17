// LEGACY-EFFECT: this module is in the frozen legacy section of
// `effects/allowlist.toml`, which carries its justification.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::error::UpstrokeError;
use crate::events::PreparedCommit;
use crate::runner::host::{GitdirRule, ManagedRepository, RECORDED_OBJECTS_INCLUDE};
use crate::workspace_manager::{
    Again, COMMON_DIR, INDEX_SELECTOR, NO_REPLACEMENT_OBJECTS, RegistryHold, WORK_TREE_SELECTORS,
    keeps_common_dir, strip_verbatim, tolerant_registry_access,
};

pub struct Workspace {
    root: PathBuf,
    private_index: Option<PathBuf>,
    checkout: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedCandidate {
    pub branch_ref: String,
    pub parent_oid: String,
    pub tree_oid: String,
    pub diff: String,
}

pub(crate) const REVIEW_DIFF_FLAGS: &[&str] = &[
    "-c",
    "color.ui=false",
    "diff",
    "--binary",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
];

pub(crate) const KEPT_PIN_SUFFIX: &str = "-kept";

const CAPTURE_CONTROLS: [&str; 2] = ["-c", "core.sparseCheckout=false"];

/// Private-index split controls (`-c core.splitIndex=false -c
/// splitIndex.sharedIndexExpire=never`): avoid unlinking the checkout's own
/// shared index. If `GIT_TEST_SPLIT_INDEX` still splits it, Git removes an
/// orphan only at a later split write of the checkout's own index that creates
/// a shared index file, and only once the orphan is older than the checkout's
/// configured `splitIndex.sharedIndexExpire`. With the default, `2.weeks.ago`,
/// an orphan stays until it is older than two weeks and such a write follows;
/// with `never`, automatic expiry never reclaims it; and repeated captures can
/// accumulate them; the variable is O3's class, with FUD-D4-ENV's.
const PRIVATE_INDEX_CONTROLS: [&str; 4] = [
    "-c",
    "core.splitIndex=false",
    "-c",
    "splitIndex.sharedIndexExpire=never",
];

const REPLACE_REFS_REFUSED: [&str; 2] = ["-c", "core.useReplaceRefs=false"];

const AUTO_MAINTENANCE_REFUSED: [&str; 8] = [
    "-c",
    "maintenance.auto=false",
    "-c",
    "gc.auto=0",
    "-c",
    "gc.autoDetach=false",
    "-c",
    "maintenance.autoDetach=false",
];

#[derive(Debug, Clone, Copy)]
enum GitScope<'a> {
    Checkout,
    Registry,
    WorkTree { checkout: &'a Path },
}

fn git_command(directory: &Path, scope: GitScope<'_>) -> Command {
    let mut command = Command::new("git");
    match scope {
        GitScope::Checkout => {}
        GitScope::Registry => {
            command.env_remove(INDEX_SELECTOR);
        }
        GitScope::WorkTree { checkout } => {
            for name in WORK_TREE_SELECTORS {
                command.env_remove(name);
            }
            if let Some(value) =
                std::env::var_os(COMMON_DIR).filter(|value| !keeps_common_dir(value))
            {
                command.env(COMMON_DIR, checkout.join(value));
            }
        }
    }
    command
        .arg("-C")
        .arg(directory)
        .args(REPLACE_REFS_REFUSED)
        .args(AUTO_MAINTENANCE_REFUSED)
        .env(NO_REPLACEMENT_OBJECTS.0, NO_REPLACEMENT_OBJECTS.1);
    command
}

impl Workspace {
    pub fn open(root: &Path) -> Result<Self, UpstrokeError> {
        Self::open_in(root, None)
    }

    pub fn open_work_tree(root: &Path, checkout: &Path) -> Result<Self, UpstrokeError> {
        Self::open_in(root, Some(checkout.to_path_buf()))
    }

    fn open_in(root: &Path, checkout: Option<PathBuf>) -> Result<Self, UpstrokeError> {
        let probe = Self {
            root: root.to_path_buf(),
            private_index: None,
            checkout,
        };
        let inside = probe.git(&["rev-parse", "--is-inside-work-tree"])?;
        if inside.trim() != "true" {
            return Err(UpstrokeError::Git {
                message: format!("{} is not a git worktree", root.display()),
            });
        }
        let toplevel = probe.git_path(&["rev-parse", "--show-toplevel"])?;
        Ok(Self {
            root: if toplevel.as_os_str().is_empty() {
                probe.root
            } else {
                toplevel
            },
            private_index: None,
            checkout: probe.checkout,
        })
    }

    fn scope(&self) -> GitScope<'_> {
        match &self.checkout {
            None => GitScope::Checkout,
            Some(checkout) => GitScope::WorkTree { checkout },
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn worktree_git_dir(&self) -> Result<PathBuf, UpstrokeError> {
        let git_dir = self.git_path(&["rev-parse", "--absolute-git-dir"])?;
        if !git_dir.is_absolute() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "git rev-parse --absolute-git-dir returned a relative path: {}",
                    git_dir.display()
                ),
            });
        }
        Ok(git_dir)
    }

    pub fn recorded_objects_scope(
        &self,
        private_root: Option<&Path>,
    ) -> Result<ManagedRepository, UpstrokeError> {
        let private_root =
            private_root.map_or_else(crate::rundir::default_private_root, Path::to_path_buf);
        let common = self.git_path(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        // Spelled as `WorkspaceManager::common_git_dir` spells it: canonical,
        // and without Windows' verbatim prefix. Every slot's `.git` file is
        // written from the manager's spelling and the include's conditions
        // from this one, so `entry::one_spelling` requires the two to be
        // equal. The conditions themselves are unchanged by the strip:
        // `GitdirRule::Windows` drops the prefix from its spelling either way.
        let common = fs::canonicalize(&common)
            .map(strip_verbatim)
            .map_err(|source| UpstrokeError::Io {
                path: common.clone(),
                source,
            })?;
        let directory =
            std::path::absolute(private_root.join("git")).map_err(|source| UpstrokeError::Io {
                path: private_root.to_path_buf(),
                source,
            })?;
        let include = write_recorded_objects_include(&directory)?;
        ManagedRepository::new(&common, &include, GitdirRule::native())
    }

    fn git_path(&self, args: &[&str]) -> Result<PathBuf, UpstrokeError> {
        let mut output = self.git_output(args)?;
        #[cfg(windows)]
        {
            if output.ends_with(b"\r\n") {
                output.truncate(output.len() - 2);
            } else if output.ends_with(b"\n") {
                output.pop();
            }
            let path = String::from_utf8(output).map_err(|error| UpstrokeError::Git {
                message: format!(
                    "git {} returned a path that is not valid UTF-8: {error}",
                    args.join(" ")
                ),
            })?;
            Ok(PathBuf::from(path))
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            if output.ends_with(b"\n") {
                output.pop();
            }
            Ok(PathBuf::from(OsString::from_vec(output)))
        }
        #[cfg(not(any(unix, windows)))]
        {
            if output.ends_with(b"\n") {
                output.pop();
            }
            let path = String::from_utf8(output).map_err(|error| UpstrokeError::Git {
                message: format!(
                    "git {} returned a path that is not valid UTF-8: {error}",
                    args.join(" ")
                ),
            })?;
            Ok(PathBuf::from(path))
        }
    }

    fn git(&self, args: &[&str]) -> Result<String, UpstrokeError> {
        let output = self.git_output(args)?;
        String::from_utf8(output).map_err(|error| UpstrokeError::Git {
            message: format!(
                "git {} returned output that is not valid UTF-8: {error}",
                args.join(" ")
            ),
        })
    }

    fn git_output(&self, args: &[&str]) -> Result<Vec<u8>, UpstrokeError> {
        let output = git_command(&self.root, self.scope())
            .args(args)
            .output()
            .map_err(|e| UpstrokeError::Git {
                message: format!("failed to run git: {e}"),
            })?;
        if !output.status.success() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "git {} failed: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        Ok(output.stdout)
    }

    pub(crate) fn run_git_with_private_hooks(
        &self,
        args: &[&str],
    ) -> Result<Output, UpstrokeError> {
        let hooks = PrivateHooksDir::create()?;
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(&hooks.path);
        let mut command = git_command(&self.root, self.scope());
        command
            .arg("-c")
            .arg(hooks_config)
            .args(["-c", "core.fsmonitor=false"]);
        if let Some(index) = &self.private_index {
            command
                .args(PRIVATE_INDEX_CONTROLS)
                .env("GIT_INDEX_FILE", index);
        }
        command.args(args).output().map_err(|e| UpstrokeError::Git {
            message: format!("failed to run git: {e}"),
        })
    }

    fn git_output_with_private_hooks(&self, args: &[&str]) -> Result<Vec<u8>, UpstrokeError> {
        let output = self.run_git_with_private_hooks(args)?;
        if !output.status.success() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "git {} failed: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        Ok(output.stdout)
    }

    fn git_with_private_hooks(&self, args: &[&str]) -> Result<String, UpstrokeError> {
        let output = self.git_output_with_private_hooks(args)?;
        String::from_utf8(output).map_err(|error| UpstrokeError::Git {
            message: format!(
                "git {} returned output that is not valid UTF-8: {error}",
                args.join(" ")
            ),
        })
    }

    fn git_output_with_input(
        &self,
        args: &[&str],
        input: Vec<u8>,
    ) -> Result<Vec<u8>, UpstrokeError> {
        let hooks = PrivateHooksDir::create()?;
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(&hooks.path);
        let mut command = git_command(&self.root, self.scope());
        command
            .arg("-c")
            .arg(hooks_config)
            .args(["-c", "core.fsmonitor=false"]);
        if let Some(index) = &self.private_index {
            command
                .args(PRIVATE_INDEX_CONTROLS)
                .env("GIT_INDEX_FILE", index);
        }
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| UpstrokeError::Git {
            message: format!("failed to run git: {e}"),
        })?;
        let mut stdin = child.stdin.take().ok_or_else(|| UpstrokeError::Git {
            message: format!("git {} did not open stdin", args.join(" ")),
        })?;
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let output = child.wait_with_output().map_err(|e| UpstrokeError::Git {
            message: format!("waiting for git {}: {e}", args.join(" ")),
        })?;
        let write_result = writer.join().map_err(|_| UpstrokeError::Git {
            message: format!("writing paths to git {} panicked", args.join(" ")),
        })?;
        if !output.status.success() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "git {} failed: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        write_result.map_err(|e| UpstrokeError::Git {
            message: format!("writing paths to git {}: {e}", args.join(" ")),
        })?;
        Ok(output.stdout)
    }

    fn prepared_update_ref(&self, args: &[&str]) -> Result<(), UpstrokeError> {
        let output = self.run_git_with_private_hooks(args)?;
        if !output.status.success() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "git {} failed: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        Ok(())
    }

    fn commit_tree_with_upstroke_identity(
        &self,
        tree_oid: &str,
        parent_oid: &str,
        message: &str,
    ) -> Result<String, UpstrokeError> {
        let args = ["commit-tree", tree_oid, "-p", parent_oid, "-m", message];
        let output = git_command(&self.root, self.scope())
            .args(args)
            .env("GIT_AUTHOR_NAME", "upstroke")
            .env("GIT_AUTHOR_EMAIL", "upstroke@upstroke.local")
            .env("GIT_COMMITTER_NAME", "upstroke")
            .env("GIT_COMMITTER_EMAIL", "upstroke@upstroke.local")
            .output()
            .map_err(|e| UpstrokeError::Git {
                message: format!("failed to run git: {e}"),
            })?;
        if !output.status.success() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "git {} failed: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        String::from_utf8(output.stdout).map_err(|error| UpstrokeError::Git {
            message: format!(
                "git {} returned output that is not valid UTF-8: {error}",
                args.join(" ")
            ),
        })
    }

    pub fn is_clean(&self) -> Result<bool, UpstrokeError> {
        self.refuse_worktree_filters_before("git status")?;
        Ok(self
            .git_with_private_hooks(&["status", "--porcelain"])?
            .trim()
            .is_empty())
    }

    pub fn ensure_execution_prerequisites(&self) -> Result<(), UpstrokeError> {
        require_git_floor(&self.git(&["version"])?)?;
        require_check_attr_source(self.git_output_with_input(
            &["check-attr", "--source=HEAD", "--stdin", "-z", "filter"],
            Vec::new(),
        ))?;
        self.refuse_sparse_checkout()
    }

    fn refuse_sparse_checkout(&self) -> Result<(), UpstrokeError> {
        let configured =
            self.run_git_with_private_hooks(&["config", "--bool", "--get", "core.sparseCheckout"])?;
        let sparse_configured = if configured.status.success() {
            match configured.stdout.as_slice() {
                b"true\n" | b"true\r\n" => true,
                b"false\n" | b"false\r\n" => false,
                other => {
                    return Err(UpstrokeError::Git {
                        message: format!(
                            "git config returned an invalid core.sparseCheckout value `{}`",
                            String::from_utf8_lossy(other).trim()
                        ),
                    });
                }
            }
        } else if configured.status.code() == Some(1) {
            false
        } else {
            return Err(UpstrokeError::Git {
                message: format!(
                    "checking core.sparseCheckout failed: {}",
                    String::from_utf8_lossy(&configured.stderr).trim()
                ),
            });
        };
        let index = self.git_output_with_private_hooks(&["ls-files", "-t", "-z"])?;
        let has_skipped_entry = index
            .split(|byte| *byte == 0)
            .any(|entry| entry.starts_with(b"S "));
        if sparse_configured || has_skipped_entry {
            return Err(UpstrokeError::Refused {
                message: "sparse checkout is active (or the index has skip-worktree entries); upstroke requires a complete worktree so workers, gates, and reviewers see every candidate path. Run `git sparse-checkout disable` and clear any manual skip-worktree bits before starting or resuming."
                    .to_owned(),
            });
        }
        Ok(())
    }

    pub fn current_branch(&self) -> Result<String, UpstrokeError> {
        Ok(self
            .git(&["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .to_owned())
    }

    pub fn current_branch_ref(&self) -> Result<String, UpstrokeError> {
        let output = git_command(&self.root, self.scope())
            .args(["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])
            .output()
            .map_err(|e| UpstrokeError::Git {
                message: format!("failed to run git: {e}"),
            })?;
        if !output.status.success() {
            return Err(UpstrokeError::Git {
                message: "HEAD is detached; upstroke requires the recorded run branch to own every candidate"
                    .to_owned(),
            });
        }
        let branch_ref = String::from_utf8(output.stdout).map_err(|error| UpstrokeError::Git {
            message: format!("git symbolic-ref returned output that is not valid UTF-8: {error}"),
        })?;
        let branch_ref = branch_ref.trim().to_owned();
        self.validate_branch_ref(&branch_ref)?;
        if self.symbolic_ref_target(&branch_ref)?.is_some() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "recorded branch ref `{branch_ref}` is itself symbolic; refusing ambiguous publication"
                ),
            });
        }
        Ok(branch_ref)
    }

    pub fn head_sha(&self) -> Result<String, UpstrokeError> {
        Ok(self
            .git(&["rev-parse", "--short", "HEAD"])?
            .trim()
            .to_owned())
    }

    pub fn head_sha_full(&self) -> Result<String, UpstrokeError> {
        Ok(self.git(&["rev-parse", "HEAD"])?.trim().to_owned())
    }

    pub fn parent_sha(&self, sha: &str) -> Result<Option<String>, UpstrokeError> {
        let output = git_command(&self.root, self.scope())
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("{sha}^"))
            .output()
            .map_err(|e| UpstrokeError::Git {
                message: format!("failed to run git: {e}"),
            })?;
        if !output.status.success() {
            return Ok(None);
        }
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ))
    }

    pub fn commit_subject(&self, sha: &str) -> Result<String, UpstrokeError> {
        Ok(self
            .git(&["log", "-1", "--format=%s", sha, "--"])?
            .trim()
            .to_owned())
    }

    pub fn create_branch(&self, name: &str) -> Result<(), UpstrokeError> {
        self.refuse_worktree_filters_before("git switch")?;
        let tree_oid = self.git(&["rev-parse", "HEAD^{tree}"])?;
        self.refuse_unsafe_checkout_tree(tree_oid.trim())?;
        let create = format!("--create={name}");
        self.git_with_private_hooks(&["switch", "-q", "--no-recurse-submodules", &create, "--"])
            .map(|_| ())
    }

    pub fn switch_branch(&self, name: &str) -> Result<(), UpstrokeError> {
        self.refuse_worktree_filters_before("git switch")?;
        let revision = format!("refs/heads/{name}^{{tree}}");
        let tree_oid = self.git(&["rev-parse", "--verify", &revision])?;
        self.refuse_unsafe_checkout_tree(tree_oid.trim())?;
        tolerant_registry_access(
            &canonical_common_dir(&self.root)?,
            RegistryHold::Unheld,
            &mut legacy_registry_pause,
            &mut || Again::Attempt,
            &mut || {
                self.git_with_private_hooks(&[
                    "switch",
                    "-q",
                    "--no-recurse-submodules",
                    "--",
                    name,
                ])
                .map(|_| ())
            },
        )
    }

    pub fn branch_exists(&self, name: &str) -> Result<bool, UpstrokeError> {
        let output = git_command(&self.root, self.scope())
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("refs/heads/{name}"))
            .output()
            .map_err(|e| UpstrokeError::Git {
                message: format!("failed to run git: {e}"),
            })?;
        Ok(output.status.success())
    }

    pub fn uncommitted_summary(&self) -> Result<Vec<String>, UpstrokeError> {
        self.refuse_worktree_filters_before("git status")?;
        Ok(self
            .git_with_private_hooks(&["status", "--porcelain"])?
            .lines()
            .map(|line| line.trim_end().to_owned())
            .filter(|line| !line.is_empty())
            .collect())
    }

    pub fn ensure_run_exclusions(&self) -> Result<(), UpstrokeError> {
        let dir = self.root.join(".upstroke");
        fs::create_dir_all(&dir).map_err(|e| UpstrokeError::Git {
            message: format!("creating {}: {e}", dir.display()),
        })?;
        let ignore_path = dir.join(".gitignore");
        if fs::read_to_string(&ignore_path).is_ok_and(|c| c.contains('*')) {
            return Ok(());
        }
        fs::write(&ignore_path, "*\n").map_err(|e| UpstrokeError::Git {
            message: format!("writing {}: {e}", ignore_path.display()),
        })
    }

    pub fn capture_candidate(&self) -> Result<CapturedCandidate, UpstrokeError> {
        let branch_ref = self.current_branch_ref()?;
        let parent_oid = self.head_sha_full()?;
        if let Some(problem) = self.worktree_filter_problem("git add")? {
            return Err(UpstrokeError::Git { message: problem });
        }
        self.git_with_private_hooks(&["add", "-A"])?;
        let tree_oid = self.staged_tree_oid()?;
        let mut argv: Vec<&str> = REVIEW_DIFF_FLAGS.to_vec();
        argv.extend([parent_oid.as_str(), tree_oid.as_str(), "--"]);
        let diff = self.git(&argv)?;
        let observed_branch_ref = self.current_branch_ref()?;
        let observed_parent = self.head_sha_full()?;
        if observed_branch_ref != branch_ref || observed_parent != parent_oid {
            return Err(UpstrokeError::Git {
                message: format!(
                    "HEAD moved from {branch_ref} at {parent_oid} to {observed_branch_ref} at {observed_parent} while capturing the candidate"
                ),
            });
        }
        Ok(CapturedCandidate {
            branch_ref,
            parent_oid,
            tree_oid,
            diff,
        })
    }

    pub fn capture_diff(&self) -> Result<String, UpstrokeError> {
        Ok(self.capture_candidate()?.diff)
    }

    fn worktree_filter_problem(&self, operation: &str) -> Result<Option<String>, UpstrokeError> {
        let paths = self.git_output_with_private_hooks(&[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])?;
        self.filter_problem_for_paths(paths, None, operation)
    }

    fn refuse_worktree_filters_before(&self, operation: &str) -> Result<(), UpstrokeError> {
        if let Some(problem) = self.worktree_filter_problem(operation)? {
            return Err(UpstrokeError::Git { message: problem });
        }
        Ok(())
    }

    pub fn review_input_problem(&self) -> Result<Option<String>, UpstrokeError> {
        let tree_oid = self.staged_tree_oid()?;
        self.review_input_problem_for_tree(&tree_oid)
    }

    pub fn review_input_problem_for_tree(
        &self,
        tree_oid: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        self.validate_tree_oid(tree_oid)?;
        if let Some(problem) = self.worktree_filter_problem("git status")? {
            return Ok(Some(problem));
        }
        let status = self.git_output_with_private_hooks(&[
            "status",
            "--porcelain=v1",
            "--untracked-files=no",
            "--ignore-submodules=none",
        ])?;
        for line in status
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
        {
            if line.len() < 3 || line[1] != b' ' {
                return Ok(Some(format!(
                    "the staged task still has unstaged or dirty nested-worktree state (`{}`); gates could observe bytes absent from the reviewed commit",
                    String::from_utf8_lossy(line)
                )));
            }
        }

        self.tree_input_problem(tree_oid)
    }

    fn tree_input_problem(&self, tree_oid: &str) -> Result<Option<String>, UpstrokeError> {
        let entries = self.git_output(&["ls-tree", "-r", "-z", "--full-tree", tree_oid])?;
        let mut paths = Vec::new();
        for entry in entries
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
        {
            let tab = entry
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| UpstrokeError::Git {
                    message: "git ls-tree returned a malformed tree entry".to_owned(),
                })?;
            let metadata = &entry[..tab];
            let path = &entry[tab + 1..];
            let mode = metadata
                .split(|byte| *byte == b' ')
                .next()
                .unwrap_or_default();
            if mode == b"160000" {
                return Ok(Some(format!(
                    "candidate-tree path `{}` is a submodule (mode 160000); exact gate snapshots do not materialize submodules",
                    String::from_utf8_lossy(path)
                )));
            }
            paths.extend_from_slice(path);
            paths.push(0);
        }

        self.filter_problem_for_paths(paths, Some(tree_oid), "")
    }

    fn filter_problem_for_paths(
        &self,
        paths: Vec<u8>,
        tree_oid: Option<&str>,
        operation: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        let attrs = if paths.is_empty() {
            Vec::new()
        } else if let Some(tree_oid) = tree_oid {
            let source = format!("--source={tree_oid}");
            self.git_output_with_input(&["check-attr", &source, "--stdin", "-z", "filter"], paths)?
        } else {
            self.git_output_with_input(&["check-attr", "--stdin", "-z", "filter"], paths)?
        };
        let mut fields: Vec<&[u8]> = attrs.split(|byte| *byte == 0).collect();
        if fields.last().is_some_and(|field| field.is_empty()) {
            fields.pop();
        }
        if fields.len() % 3 != 0 {
            return Err(UpstrokeError::Git {
                message: "git check-attr returned malformed NUL-delimited output".to_owned(),
            });
        }
        for record in fields.chunks_exact(3) {
            let path = record[0];
            let attribute = record[1];
            let value = record[2];
            if attribute != b"filter" {
                return Err(UpstrokeError::Git {
                    message: "git check-attr returned an unexpected attribute".to_owned(),
                });
            }
            if !matches!(value, b"unspecified" | b"unset") {
                let path = String::from_utf8_lossy(path);
                let value = String::from_utf8_lossy(value);
                return Ok(Some(if tree_oid.is_some() {
                    format!(
                        "candidate-tree path `{path}` uses clean/smudge filter `{value}`; the captured diff and gate worktree can contain different bytes"
                    )
                } else {
                    format!(
                        "working-tree path `{path}` uses clean/smudge filter `{value}`; refusing before {operation} can execute configured filter code"
                    )
                }));
            }
        }
        Ok(None)
    }

    fn refuse_unsafe_checkout_tree(&self, tree_oid: &str) -> Result<(), UpstrokeError> {
        self.validate_tree_oid(tree_oid)?;
        if let Some(problem) = self.tree_input_problem(tree_oid)? {
            return Err(UpstrokeError::Git {
                message: format!("refusing checkout before configured code can run: {problem}"),
            });
        }
        Ok(())
    }

    pub fn staged_tree_oid(&self) -> Result<String, UpstrokeError> {
        let tree = self.git_with_private_hooks(&["write-tree"])?;
        let tree = tree.trim().to_owned();
        self.validate_tree_oid(&tree)?;
        Ok(tree)
    }

    pub fn gate_snapshot(&self) -> Result<GateWorkspace, UpstrokeError> {
        let parent_oid = self.head_sha_full()?;
        let tree = self.staged_tree_oid()?;
        let observed_parent = self.head_sha_full()?;
        if observed_parent != parent_oid {
            return Err(UpstrokeError::Git {
                message: format!(
                    "HEAD moved from {parent_oid} to {observed_parent} while preparing the gate snapshot"
                ),
            });
        }
        self.gate_snapshot_for_candidate(&parent_oid, &tree)
    }

    pub fn gate_snapshot_for_tree(&self, tree_oid: &str) -> Result<GateWorkspace, UpstrokeError> {
        let parent_oid = self.head_sha_full()?;
        self.gate_snapshot_for_candidate(&parent_oid, tree_oid)
    }

    pub fn gate_snapshot_for_candidate(
        &self,
        parent_oid: &str,
        tree_oid: &str,
    ) -> Result<GateWorkspace, UpstrokeError> {
        self.gate_snapshot_for_candidate_in(parent_oid, tree_oid, &std::env::temp_dir())
    }

    pub fn gate_snapshot_for_candidate_in_store(
        &self,
        parent_oid: &str,
        tree_oid: &str,
        store: &Path,
    ) -> Result<GateWorkspace, UpstrokeError> {
        self.gate_snapshot_for_candidate_in_with_mode(
            parent_oid,
            tree_oid,
            store,
            SnapshotStoreMode::ExactDurable,
            |path, hooks_path, commit| self.add_gate_worktree(path, hooks_path, commit),
        )
    }

    pub fn reclaim_gate_workspaces(&self, store: &Path) -> Result<usize, UpstrokeError> {
        let intents = store.join("intents");
        let entries = match fs::read_dir(&intents) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: intents,
                    source,
                });
            }
        };
        let mut reclaimed = 0;
        for entry in entries {
            let entry = entry.map_err(|source| UpstrokeError::Io {
                path: intents.clone(),
                source,
            })?;
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| UpstrokeError::Git {
                message: format!(
                    "snapshot intent {} has a non-UTF-8 name",
                    entry.path().display()
                ),
            })?;
            let Some(snapshot) = name.strip_suffix(".intent") else {
                return Err(UpstrokeError::Git {
                    message: format!(
                        "unexpected file {} in the snapshot intent directory",
                        entry.path().display()
                    ),
                });
            };
            if !valid_snapshot_name(snapshot) {
                return Err(UpstrokeError::Git {
                    message: format!("invalid snapshot intent name `{name}`"),
                });
            }
            cleanup_gate_workspace(
                &self.root,
                &store.join("worktrees").join(snapshot),
                &store.join("hooks").join(snapshot),
                &entry.path(),
            )?;
            reclaimed += 1;
        }
        Ok(reclaimed)
    }

    fn gate_snapshot_for_candidate_in(
        &self,
        parent_oid: &str,
        tree_oid: &str,
        temp_root: &Path,
    ) -> Result<GateWorkspace, UpstrokeError> {
        self.gate_snapshot_for_candidate_in_with(
            parent_oid,
            tree_oid,
            temp_root,
            |path, hooks_path, commit| self.add_gate_worktree(path, hooks_path, commit),
        )
    }

    fn gate_snapshot_for_candidate_in_with<F>(
        &self,
        parent_oid: &str,
        tree_oid: &str,
        temp_root: &Path,
        add_worktree: F,
    ) -> Result<GateWorkspace, UpstrokeError>
    where
        F: FnOnce(&Path, &Path, &str) -> Result<(), UpstrokeError>,
    {
        self.gate_snapshot_for_candidate_in_with_mode(
            parent_oid,
            tree_oid,
            temp_root,
            SnapshotStoreMode::EphemeralUnderRoot,
            add_worktree,
        )
    }

    fn gate_snapshot_for_candidate_in_with_mode<F>(
        &self,
        parent_oid: &str,
        tree_oid: &str,
        store_or_root: &Path,
        store_mode: SnapshotStoreMode,
        add_worktree: F,
    ) -> Result<GateWorkspace, UpstrokeError>
    where
        F: FnOnce(&Path, &Path, &str) -> Result<(), UpstrokeError>,
    {
        self.validate_commit_oid(parent_oid)?;
        self.validate_tree_oid(tree_oid)?;
        if let Some(problem) = self.tree_input_problem(tree_oid)? {
            return Err(UpstrokeError::Git { message: problem });
        }
        let commit = self.git(&[
            "-c",
            "user.name=upstroke",
            "-c",
            "user.email=upstroke@upstroke.local",
            "commit-tree",
            tree_oid,
            "-p",
            parent_oid,
            "-m",
            "[upstroke] ephemeral gate snapshot",
        ])?;
        let pending = match store_mode {
            SnapshotStoreMode::EphemeralUnderRoot => {
                PendingGateWorkspace::create(&self.root, store_or_root)?
            }
            SnapshotStoreMode::ExactDurable => {
                PendingGateWorkspace::create_in_store(&self.root, store_or_root)?
            }
        };
        add_worktree(&pending.path, &pending.hooks_path, commit.trim())?;
        self.verify_gate_worktree(&pending.path, &pending.hooks_path)?;

        let workspace = Workspace {
            root: pending.path.clone(),
            private_index: None,
            checkout: Some(self.root.clone()),
        };
        Ok(pending.finish(workspace))
    }

    fn validate_tree_oid(&self, tree_oid: &str) -> Result<(), UpstrokeError> {
        self.validate_object_oid(tree_oid, "tree")
    }

    fn validate_commit_oid(&self, commit_oid: &str) -> Result<(), UpstrokeError> {
        self.validate_object_oid(commit_oid, "commit")
    }

    fn validate_object_oid(&self, oid: &str, expected_kind: &str) -> Result<(), UpstrokeError> {
        if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(UpstrokeError::Git {
                message: format!("`{oid}` is not a full Git object ID"),
            });
        }
        let kind = self.git(&["cat-file", "-t", oid])?;
        if kind.trim() != expected_kind {
            return Err(UpstrokeError::Git {
                message: format!(
                    "Git object {oid} is a {}, not a {expected_kind}",
                    kind.trim()
                ),
            });
        }
        Ok(())
    }

    fn add_gate_worktree(
        &self,
        path: &Path,
        hooks_path: &Path,
        commit: &str,
    ) -> Result<(), UpstrokeError> {
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(hooks_path);
        tolerant_registry_access(
            &canonical_common_dir(&self.root)?,
            RegistryHold::Shared,
            &mut legacy_registry_pause,
            &mut || legacy_add_veto(path),
            &mut || {
                let output = git_command(&self.root, GitScope::Registry)
                    .arg("-c")
                    .arg(&hooks_config)
                    .args([
                        "-c",
                        "core.fsmonitor=false",
                        "worktree",
                        "add",
                        "-q",
                        "--detach",
                        "--force",
                    ])
                    .arg(path)
                    .arg(commit)
                    .output()
                    .map_err(|e| UpstrokeError::Git {
                        message: format!("failed to run git worktree add: {e}"),
                    })?;
                if !output.status.success() {
                    return Err(UpstrokeError::Git {
                        message: format!(
                            "git worktree add failed: {}",
                            String::from_utf8_lossy(&output.stderr).trim()
                        ),
                    });
                }
                Ok(())
            },
        )
    }

    fn verify_gate_worktree(&self, path: &Path, hooks_path: &Path) -> Result<(), UpstrokeError> {
        let mut hooks_config = OsString::from("core.hooksPath=");
        hooks_config.push(hooks_path);
        let output = git_command(
            path,
            GitScope::WorkTree {
                checkout: &self.root,
            },
        )
        .arg("-c")
        .arg(hooks_config)
        .args([
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ])
        .output()
        .map_err(|e| UpstrokeError::Git {
            message: format!("failed to verify gate worktree: {e}"),
        })?;
        if !output.status.success() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "verifying gate worktree failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        if !output.stdout.is_empty() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "gate worktree materialized with unexpected tracked or untracked state: {}",
                    String::from_utf8_lossy(&output.stdout)
                ),
            });
        }
        Ok(())
    }

    pub fn prepare_commit_from_candidate(
        &self,
        branch_ref: &str,
        parent_oid: &str,
        tree_oid: &str,
        message: &str,
        pin_ref: &str,
    ) -> Result<PreparedCommit, UpstrokeError> {
        self.validate_branch_ref(branch_ref)?;
        self.validate_commit_oid(parent_oid)?;
        self.validate_tree_oid(tree_oid)?;
        if !pin_ref.ends_with(KEPT_PIN_SUFFIX) {
            let observed_branch_ref = self.current_branch_ref()?;
            let observed_parent = self.head_sha_full()?;
            if observed_branch_ref != branch_ref || observed_parent != parent_oid {
                return Err(UpstrokeError::Git {
                    message: format!(
                        "HEAD moved from captured branch {branch_ref} at {parent_oid} to {observed_branch_ref} at {observed_parent}; refusing to prepare it"
                    ),
                });
            }
        }
        if message.trim().is_empty() || message.contains('\r') || message.contains('\n') {
            return Err(UpstrokeError::Git {
                message: "refusing to prepare a commit with an empty or multi-line subject"
                    .to_owned(),
            });
        }
        self.validate_prepared_ref(pin_ref)?;
        if let Some(target) = self.symbolic_ref_target(pin_ref)? {
            return Err(UpstrokeError::Git {
                message: format!(
                    "prepared ref `{pin_ref}` is symbolic to `{target}`; refusing to follow it"
                ),
            });
        }
        let commit_sha = self
            .commit_tree_with_upstroke_identity(tree_oid, parent_oid, message)?
            .trim()
            .to_owned();
        let prepared = PreparedCommit {
            branch_ref: branch_ref.to_owned(),
            parent_sha: parent_oid.to_owned(),
            tree_sha: tree_oid.to_owned(),
            commit_sha,
            message: message.to_owned(),
            pin_ref: pin_ref.to_owned(),
        };
        if !self.prepared_commit_matches(&prepared)? {
            return Err(UpstrokeError::Git {
                message: "git created a commit object that does not match the prepared identity"
                    .to_owned(),
            });
        }
        let zero = "0".repeat(parent_oid.len());
        self.prepared_update_ref(&[
            "update-ref",
            "--no-deref",
            "-m",
            "upstroke: pin prepared task",
            pin_ref,
            &prepared.commit_sha,
            &zero,
        ])?;
        if self.prepared_pin_target(pin_ref)?.as_deref() != Some(prepared.commit_sha.as_str()) {
            return Err(UpstrokeError::Git {
                message: format!(
                    "prepared ref `{pin_ref}` did not become the exact direct pin for {}",
                    prepared.commit_sha
                ),
            });
        }
        Ok(prepared)
    }

    pub fn commit(&self, message: &str) -> Result<String, UpstrokeError> {
        self.refuse_worktree_filters_before("git commit")?;
        self.git_with_private_hooks(&["commit", "-q", "-m", message])?;
        self.head_sha()
    }

    pub fn prepared_commit_matches(
        &self,
        prepared: &PreparedCommit,
    ) -> Result<bool, UpstrokeError> {
        if !valid_object_id(&prepared.parent_sha)
            || !valid_object_id(&prepared.tree_sha)
            || !valid_object_id(&prepared.commit_sha)
            || self.validate_branch_ref(&prepared.branch_ref).is_err()
        {
            return Ok(false);
        }
        if self.validate_prepared_ref(&prepared.pin_ref).is_err() {
            return Ok(false);
        }
        let output = git_command(&self.root, self.scope())
            .args(["cat-file", "commit", &prepared.commit_sha])
            .output()
            .map_err(|e| UpstrokeError::Git {
                message: format!("failed to run git: {e}"),
            })?;
        if !output.status.success() {
            return Ok(false);
        }
        let object = String::from_utf8(output.stdout).map_err(|error| UpstrokeError::Git {
            message: format!("prepared commit object is not valid UTF-8: {error}"),
        })?;
        let Some((headers, body)) = object.split_once("\n\n") else {
            return Ok(false);
        };
        let tree = headers.lines().find_map(|line| line.strip_prefix("tree "));
        let parents: Vec<&str> = headers
            .lines()
            .filter_map(|line| line.strip_prefix("parent "))
            .collect();
        let author = headers
            .lines()
            .find_map(|line| line.strip_prefix("author "));
        let committer = headers
            .lines()
            .find_map(|line| line.strip_prefix("committer "));
        Ok(tree == Some(prepared.tree_sha.as_str())
            && parents == [prepared.parent_sha.as_str()]
            && author.is_some_and(|value| value.starts_with("upstroke <upstroke@upstroke.local> "))
            && committer
                .is_some_and(|value| value.starts_with("upstroke <upstroke@upstroke.local> "))
            && body.trim_end_matches('\n') == prepared.message)
    }

    fn validate_prepared_ref(&self, pin_ref: &str) -> Result<(), UpstrokeError> {
        if !pin_ref.starts_with("refs/upstroke/prepared/") {
            return Err(UpstrokeError::Git {
                message: format!(
                    "prepared ref `{pin_ref}` is outside upstroke's private namespace"
                ),
            });
        }
        self.git(&["check-ref-format", pin_ref]).map(|_| ())
    }

    fn validate_branch_ref(&self, branch_ref: &str) -> Result<(), UpstrokeError> {
        if !branch_ref.starts_with("refs/heads/") {
            return Err(UpstrokeError::Git {
                message: format!(
                    "refusing prepared publication outside a local branch: `{branch_ref}`"
                ),
            });
        }
        self.git(&["check-ref-format", branch_ref]).map(|_| ())
    }

    fn symbolic_ref_target(&self, refname: &str) -> Result<Option<String>, UpstrokeError> {
        let output = git_command(&self.root, self.scope())
            .args(["symbolic-ref", "--quiet", "--no-recurse", refname])
            .output()
            .map_err(|e| UpstrokeError::Git {
                message: format!("failed to run git: {e}"),
            })?;
        if output.status.success() {
            return String::from_utf8(output.stdout)
                .map(|target| Some(target.trim().to_owned()))
                .map_err(|error| UpstrokeError::Git {
                    message: format!(
                        "git symbolic-ref returned output that is not valid UTF-8: {error}"
                    ),
                });
        }
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        Err(UpstrokeError::Git {
            message: format!(
                "git symbolic-ref --quiet {refname} failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        })
    }

    pub fn prepared_pin_target(&self, pin_ref: &str) -> Result<Option<String>, UpstrokeError> {
        self.validate_prepared_ref(pin_ref)?;
        if let Some(target) = self.symbolic_ref_target(pin_ref)? {
            return Err(UpstrokeError::Git {
                message: format!(
                    "prepared ref `{pin_ref}` is symbolic to `{target}`; refusing to follow it"
                ),
            });
        }
        let output = git_command(&self.root, self.scope())
            .args(["rev-parse", "--verify", "--quiet", pin_ref])
            .output()
            .map_err(|e| UpstrokeError::Git {
                message: format!("failed to run git: {e}"),
            })?;
        if !output.status.success() {
            return Ok(None);
        }
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ))
    }

    pub fn remove_prepared_pin(&self, prepared: &PreparedCommit) -> Result<(), UpstrokeError> {
        match self.prepared_pin_target(&prepared.pin_ref)? {
            None => Ok(()),
            Some(target) if target == prepared.commit_sha => self.prepared_update_ref(&[
                "update-ref",
                "--no-deref",
                "-d",
                &prepared.pin_ref,
                &prepared.commit_sha,
            ]),
            Some(target) => Err(UpstrokeError::Git {
                message: format!(
                    "prepared ref `{}` points at {target}, not the recorded commit {}; refusing to delete another object",
                    prepared.pin_ref, prepared.commit_sha
                ),
            }),
        }
    }

    pub fn remove_orphan_prepared_pin(&self, pin_ref: &str) -> Result<(), UpstrokeError> {
        if let Some(target) = self.prepared_pin_target(pin_ref)? {
            self.prepared_update_ref(&["update-ref", "--no-deref", "-d", pin_ref, &target])?;
        }
        Ok(())
    }

    pub fn advance_prepared_commit(
        &self,
        branch_ref: &str,
        prepared: &PreparedCommit,
    ) -> Result<(), UpstrokeError> {
        self.validate_branch_ref(branch_ref)?;
        if prepared.branch_ref != branch_ref {
            return Err(UpstrokeError::Git {
                message: format!(
                    "prepared commit belongs to `{}`, not requested publication ref `{branch_ref}`",
                    prepared.branch_ref
                ),
            });
        }
        let observed_branch_ref = self.current_branch_ref()?;
        if observed_branch_ref != branch_ref {
            return Err(UpstrokeError::Git {
                message: format!(
                    "HEAD is on `{observed_branch_ref}`, not recorded run branch `{branch_ref}`; refusing publication"
                ),
            });
        }
        if !self.prepared_commit_matches(prepared)? {
            return Err(UpstrokeError::Git {
                message: "refusing to advance HEAD to a commit that does not match its durable prepared identity".to_owned(),
            });
        }
        if self.prepared_pin_target(&prepared.pin_ref)?.as_deref()
            != Some(prepared.commit_sha.as_str())
        {
            return Err(UpstrokeError::Git {
                message: format!(
                    "prepared ref `{}` does not pin {}; refusing to advance HEAD",
                    prepared.pin_ref, prepared.commit_sha
                ),
            });
        }
        self.prepared_update_ref(&[
            "update-ref",
            "--no-deref",
            "-m",
            "upstroke: publish reviewed task",
            branch_ref,
            &prepared.commit_sha,
            &prepared.parent_sha,
        ])?;
        let published_branch_ref = self.current_branch_ref()?;
        let published_head = self.head_sha_full()?;
        if published_branch_ref != branch_ref || published_head != prepared.commit_sha {
            return Err(UpstrokeError::Git {
                message: format!(
                    "recorded run branch {branch_ref} advanced to {}, but worktree HEAD is now {published_branch_ref} at {published_head}; preserving the prepared pin for resume",
                    prepared.commit_sha
                ),
            });
        }
        self.remove_prepared_pin(prepared)
    }

    pub fn discard_uncommitted(&self) -> Result<(), UpstrokeError> {
        let tree_oid = self.git(&["rev-parse", "HEAD^{tree}"])?;
        self.refuse_unsafe_checkout_tree(tree_oid.trim())?;
        self.git_with_private_hooks(&["reset", "-q", "--hard", "HEAD"])?;
        self.git_with_private_hooks(&["clean", "-qfd"]).map(|_| ())
    }

    pub(crate) fn pin_checkout(
        &self,
        pin: &KeptPin<'_>,
    ) -> Result<Option<PreparedCommit>, UpstrokeError> {
        let head = self.head_sha_full()?;
        let head_tree = self.commit_tree_oid(&head)?;
        let capture = self.capture_checkout(&head, &head_tree, true)?;
        let pinned = if capture.tree == head_tree {
            Ok(None)
        } else {
            self.prepare_commit_from_candidate(
                pin.branch_ref,
                &head,
                &capture.tree,
                pin.message,
                pin.pin_ref,
            )
            .map(Some)
        };
        capture.remove();
        pinned
    }

    pub(crate) fn discard_into_kept_pin(
        &self,
        pin: &KeptPin<'_>,
        head: &str,
        copies: &KeptCopies<'_>,
    ) -> Result<KeptDiscard, UpstrokeError> {
        let head_tree = self.commit_tree_oid(head)?;
        let capture = self.capture_checkout(head, &head_tree, true)?;
        let held = self.discard_held(&capture, pin, head, &head_tree, copies);
        capture.remove();
        let mut discard = held?;
        discard.left_in_place = self.uncommitted_summary()?;
        Ok(discard)
    }

    fn discard_held(
        &self,
        capture: &CheckoutCapture,
        pin: &KeptPin<'_>,
        head: &str,
        head_tree: &str,
        copies: &KeptCopies<'_>,
    ) -> Result<KeptDiscard, UpstrokeError> {
        let mut discard = KeptDiscard {
            kept: None,
            copy: None,
            restored_from: None,
            left_in_place: Vec::new(),
        };
        if capture.tree == head_tree {
            self.git_with_private_hooks(&["read-tree", "--reset", head])?;
            return Ok(discard);
        }
        let changes = capture.view.changed_paths(head_tree, &capture.tree)?;
        let mut found = self.attempt_copies(copies, pin.pin_ref)?.into_iter();
        let first = found.next();
        let different = first
            .as_ref()
            .and_then(|(_, commit)| found.find(|(_, named)| named != commit));
        if let (Some((copy, commit)), Some((other, named))) = (&first, different) {
            return Err(UpstrokeError::Git {
                message: format!(
                    "the copies {} and {} of `{}` name different commits, {commit} and {named}",
                    copy.display(),
                    other.display(),
                    pin.pin_ref
                ),
            });
        }
        let (commit, mut left) = match (self.prepared_pin_target(pin.pin_ref)?, first) {
            (None, None) => (
                self.prepare_commit_from_candidate(
                    pin.branch_ref,
                    head,
                    &capture.tree,
                    pin.message,
                    pin.pin_ref,
                )?
                .commit_sha,
                Vec::new(),
            ),
            (None, Some((copy, commit))) => {
                self.restore_pin(&copy, &commit, pin)?;
                discard.restored_from = Some(copy);
                let unheld = self.held_by_pin(&changes, capture, pin, &commit)?;
                (commit, unheld)
            }
            (Some(target), Some((copy, commit))) => {
                if target != commit {
                    return Err(UpstrokeError::Git {
                        message: format!(
                            "`{}` names {target}, but its copy {} names {commit}",
                            pin.pin_ref,
                            copy.display()
                        ),
                    });
                }
                let unheld = self.held_by_pin(&changes, capture, pin, &commit)?;
                (commit, unheld)
            }
            (Some(target), None) => {
                let unheld = self.held_by_pin(&changes, capture, pin, &target)?;
                (target, unheld)
            }
        };
        left.extend(
            changes
                .iter()
                .filter(|change| change.submodule)
                .map(|change| change.path.clone()),
        );
        let copy = self.copy_pin(copies, pin.pin_ref, head, &commit)?;
        let reverted = if left.is_empty() {
            capture.tree.clone()
        } else {
            self.leave_out(capture, &changes, &left)?
        };
        self.refuse_unsafe_checkout_tree(head_tree)?;
        let refused = self
            .revert(capture, head, head_tree, &reverted)
            .map_err(|error| stopped_part_way(pin.pin_ref, &error.to_string()))?;
        self.git_with_private_hooks(&["read-tree", "--reset", head])?;
        self.check_reverted(pin.pin_ref, head, head_tree, &reverted, refused)?;
        discard.kept = Some(commit);
        discard.copy = Some(copy);
        Ok(discard)
    }

    fn held_by_pin(
        &self,
        changes: &[TreeChange],
        capture: &CheckoutCapture,
        pin: &KeptPin<'_>,
        commit: &str,
    ) -> Result<Vec<Vec<u8>>, UpstrokeError> {
        let pin_tree = self.commit_tree_oid(commit)?;
        let upstrokes = match self.parent_sha(commit)? {
            Some(parent_sha) => self.prepared_commit_matches(&PreparedCommit {
                branch_ref: pin.branch_ref.to_owned(),
                parent_sha,
                tree_sha: pin_tree.clone(),
                commit_sha: commit.to_owned(),
                message: pin.message.to_owned(),
                pin_ref: pin.pin_ref.to_owned(),
            })?,
            None => false,
        };
        if !upstrokes {
            return Err(UpstrokeError::Git {
                message: format!(
                    "`{}` is not upstroke's kept commit of this attempt",
                    pin.pin_ref
                ),
            });
        }
        let differs: BTreeMap<Vec<u8>, u8> = capture
            .view
            .changed_paths(&capture.tree, &pin_tree)?
            .into_iter()
            .map(|change| (change.path, change.status))
            .collect();
        let mut conflicts = Vec::new();
        let mut in_the_way = Vec::new();
        let mut unheld = Vec::new();
        for change in changes.iter().filter(|change| !change.submodule) {
            match (change.status, differs.get(&change.path).copied()) {
                (b'D', _) | (_, None) => {}
                (b'A', Some(b'D')) if capture.footprint_holds(&change.path) => {
                    in_the_way.push(change.path.clone());
                }
                (b'A', Some(b'D')) => unheld.push(change.path.clone()),
                _ => conflicts.push(change.path.clone()),
            }
        }
        if !conflicts.is_empty() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "the checkout holds {} path(s) that `{}` holds otherwise: {}",
                    conflicts.len(),
                    pin.pin_ref,
                    rendered_paths(&conflicts)
                ),
            });
        }
        if !in_the_way.is_empty() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "the discard would have to remove {} to put back what HEAD holds there, and \
                     `{}` does not hold them; move them out of the way",
                    rendered_paths(&in_the_way),
                    pin.pin_ref
                ),
            });
        }
        Ok(unheld)
    }

    fn leave_out(
        &self,
        capture: &CheckoutCapture,
        changes: &[TreeChange],
        paths: &[Vec<u8>],
    ) -> Result<String, UpstrokeError> {
        let mut input = Vec::new();
        for change in changes.iter().filter(|change| paths.contains(&change.path)) {
            input.extend_from_slice(&change.old_mode);
            input.push(b' ');
            input.extend_from_slice(&change.old_oid);
            input.push(b'\t');
            input.extend_from_slice(&change.path);
            input.push(0);
        }
        capture
            .view
            .git_output_with_input(&controlled(&["update-index", "-z", "--index-info"]), input)?;
        capture.view.private_tree()
    }

    fn attempt_copies(
        &self,
        copies: &KeptCopies<'_>,
        pin_ref: &str,
    ) -> Result<Vec<(PathBuf, String)>, UpstrokeError> {
        let entries = match fs::read_dir(copies.directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => {
                return Err(UpstrokeError::Io {
                    path: copies.directory.to_path_buf(),
                    source,
                });
            }
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| UpstrokeError::Io {
                path: copies.directory.to_path_buf(),
                source,
            })?;
            if let Some(name) = entry
                .file_name()
                .to_str()
                .filter(|name| is_attempt_copy(name, copies.stem))
            {
                names.push(name.to_owned());
            }
        }
        names.sort();
        let mut found = Vec::new();
        for name in names {
            let copy = copies.directory.join(name);
            let relative = self.relative_to_root(&copy)?;
            let Ok(heads) = self.git(&["bundle", "list-heads", &relative]) else {
                continue;
            };
            let mut lines = heads.lines();
            let only = match (lines.next(), lines.next()) {
                (Some(line), None) => line.split_once(' '),
                _ => None,
            };
            if let Some((oid, _)) =
                only.filter(|(oid, named)| *named == pin_ref && valid_object_id(oid))
            {
                found.push((copy, oid.to_owned()));
            }
        }
        Ok(found)
    }

    fn restore_pin(
        &self,
        copy: &Path,
        commit: &str,
        pin: &KeptPin<'_>,
    ) -> Result<(), UpstrokeError> {
        let relative = self.relative_to_root(copy)?;
        self.git_output_with_private_hooks(&["bundle", "unbundle", &relative])?;
        let tree = self.commit_tree_oid(commit)?;
        let upstrokes = match self.parent_sha(commit)? {
            Some(parent_sha) => self.prepared_commit_matches(&PreparedCommit {
                branch_ref: pin.branch_ref.to_owned(),
                parent_sha,
                tree_sha: tree,
                commit_sha: commit.to_owned(),
                message: pin.message.to_owned(),
                pin_ref: pin.pin_ref.to_owned(),
            })?,
            None => false,
        };
        if !upstrokes {
            return Err(UpstrokeError::Git {
                message: format!(
                    "the copy {} names {commit}, which is not upstroke's kept commit of this attempt",
                    copy.display()
                ),
            });
        }
        let zero = "0".repeat(commit.len());
        self.prepared_update_ref(&[
            "update-ref",
            "--no-deref",
            "-m",
            "upstroke: restore kept pin from its copy",
            pin.pin_ref,
            commit,
            &zero,
        ])?;
        if self.prepared_pin_target(pin.pin_ref)?.as_deref() != Some(commit) {
            return Err(UpstrokeError::Git {
                message: format!("`{}` did not become {commit} again", pin.pin_ref),
            });
        }
        Ok(())
    }

    fn copy_pin(
        &self,
        copies: &KeptCopies<'_>,
        pin_ref: &str,
        head: &str,
        commit: &str,
    ) -> Result<PathBuf, UpstrokeError> {
        let name = format!("{}-{}", copies.stem, crate::ulid::ulid());
        let partial = copies.directory.join(format!("{name}.partial"));
        let copy = copies.directory.join(format!("{name}.bundle"));
        let written = self.write_copy(&partial, &copy, pin_ref, head, commit);
        if written.is_err() {
            let _ = fs::remove_file(&partial);
        }
        written.map(|()| copy)
    }

    fn write_copy(
        &self,
        partial: &Path,
        copy: &Path,
        pin_ref: &str,
        head: &str,
        commit: &str,
    ) -> Result<(), UpstrokeError> {
        let relative = self.relative_to_root(partial)?;
        let base = format!("^{head}");
        self.git_output_with_private_hooks(&["bundle", "create", &relative, pin_ref, &base])?;
        let heads = self.git(&["bundle", "list-heads", &relative])?;
        if heads.trim() != format!("{commit} {pin_ref}") {
            return Err(UpstrokeError::Git {
                message: format!(
                    "the copy of `{pin_ref}` at {} names `{}`, not {commit}",
                    partial.display(),
                    heads.trim()
                ),
            });
        }
        sync_file_at(partial)?;
        fs::rename(partial, copy).map_err(|source| UpstrokeError::Io {
            path: copy.to_path_buf(),
            source,
        })?;
        #[cfg(unix)]
        {
            let parent = copy.parent().ok_or_else(|| UpstrokeError::Git {
                message: format!("the kept pin's copy {} has no parent", copy.display()),
            })?;
            crate::util::fsync_dir(parent).map_err(|source| UpstrokeError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        Ok(())
    }

    fn relative_to_root(&self, path: &Path) -> Result<String, UpstrokeError> {
        let outside = || UpstrokeError::Git {
            message: format!(
                "the kept pin's copy {} is not under a UTF-8 path inside the checkout",
                path.display()
            ),
        };
        let (Some(directory), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(outside());
        };
        let canonical = |at: &Path| {
            fs::canonicalize(at).map_err(|source| UpstrokeError::Io {
                path: at.to_path_buf(),
                source,
            })
        };
        let root = canonical(&self.root)?;
        let directory = canonical(directory)?;
        let inside = directory.strip_prefix(&root).map_err(|_| outside())?;
        let mut relative = String::new();
        for component in inside.components() {
            relative.push_str(component.as_os_str().to_str().ok_or_else(outside)?);
            relative.push('/');
        }
        relative.push_str(name.to_str().ok_or_else(outside)?);
        Ok(relative)
    }

    fn revert(
        &self,
        capture: &CheckoutCapture,
        head: &str,
        head_tree: &str,
        reverted: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        let restored: Vec<TreeChange> = capture
            .view
            .changed_paths(head_tree, reverted)?
            .into_iter()
            .filter(|change| change.status == b'D')
            .collect();
        let target = self.tree_without(head, &restored)?;
        capture.view.git_with_private_hooks(&controlled(&[
            "read-tree",
            "-m",
            "-u",
            reverted,
            &target,
        ]))?;
        if restored.is_empty() {
            return Ok(None);
        }
        let mut entries = Vec::new();
        let mut paths = Vec::new();
        for change in &restored {
            entries.extend_from_slice(&change.old_mode);
            entries.push(b' ');
            entries.extend_from_slice(&change.old_oid);
            entries.push(b'\t');
            entries.extend_from_slice(&change.path);
            entries.push(0);
            paths.extend_from_slice(&change.path);
            paths.push(0);
        }
        capture.view.git_output_with_input(
            &controlled(&["update-index", "-z", "--index-info"]),
            entries,
        )?;
        Ok(capture
            .view
            .git_output_with_input(&controlled(&["checkout-index", "-z", "--stdin"]), paths)
            .err()
            .map(|error| error.to_string()))
    }

    fn tree_without(&self, head: &str, without: &[TreeChange]) -> Result<String, UpstrokeError> {
        let view = self.with_private_index(self.private_index_file("-tree")?);
        let built = view.tree_of(head, without);
        view.remove_private_index();
        built
    }

    fn tree_of(&self, head: &str, without: &[TreeChange]) -> Result<String, UpstrokeError> {
        self.git_output_with_private_hooks(&controlled(&["read-tree", head]))?;
        if !without.is_empty() {
            let mut paths = Vec::new();
            for change in without {
                paths.extend_from_slice(&change.path);
                paths.push(0);
            }
            self.git_output_with_input(
                &controlled(&["update-index", "--force-remove", "-z", "--stdin"]),
                paths,
            )?;
        }
        self.private_tree()
    }

    fn check_reverted(
        &self,
        pin_ref: &str,
        head: &str,
        head_tree: &str,
        reverted: &str,
        refused: Option<String>,
    ) -> Result<(), UpstrokeError> {
        let after = self.capture_checkout(head, head_tree, false)?;
        let still = after.view.changed_paths(head_tree, &after.tree);
        let changed = after.view.changed_paths(head_tree, reverted);
        after.remove();
        let still: BTreeSet<Vec<u8>> = still?.into_iter().map(|change| change.path).collect();
        let unreverted: Vec<Vec<u8>> = changed?
            .into_iter()
            .filter(|change| !change.submodule && still.contains(&change.path))
            .map(|change| change.path)
            .collect();
        if !unreverted.is_empty() || refused.is_some() {
            return Err(stopped_part_way(
                pin_ref,
                &format!(
                    "{} not reverted{}",
                    rendered_paths(&unreverted),
                    refused
                        .map(|refusal| format!("; {refusal}"))
                        .unwrap_or_default()
                ),
            ));
        }
        let now = self.head_sha_full()?;
        if now != head {
            return Err(UpstrokeError::Git {
                message: format!(
                    "the run branch moved from {head} to {now} during the discard; what the discard removed is kept at `{pin_ref}` and its copy"
                ),
            });
        }
        Ok(())
    }

    fn capture_checkout(
        &self,
        base: &str,
        base_tree: &str,
        footprint: bool,
    ) -> Result<CheckoutCapture, UpstrokeError> {
        self.refuse_worktree_filters_before("git add")?;
        let mut capture = CheckoutCapture {
            view: self.with_private_index(self.private_index_file("")?),
            tree: String::new(),
            footprint: Vec::new(),
        };
        match self.fill_capture(&mut capture, base, base_tree, footprint) {
            Ok(()) => Ok(capture),
            Err(error) => {
                capture.remove();
                Err(error)
            }
        }
    }

    fn fill_capture(
        &self,
        capture: &mut CheckoutCapture,
        base: &str,
        base_tree: &str,
        footprint: bool,
    ) -> Result<(), UpstrokeError> {
        capture
            .view
            .git_output_with_private_hooks(&controlled(&["read-tree", base]))?;
        let added = capture.view.run_git_with_private_hooks(&controlled(&[
            "add",
            "-A",
            "--ignore-errors",
        ]))?;
        if !matches!(added.status.code(), Some(0 | 1)) {
            return Err(UpstrokeError::Git {
                message: format!(
                    "git add -A --ignore-errors failed: {}",
                    String::from_utf8_lossy(&added.stderr).trim()
                ),
            });
        }
        capture.tree = capture.view.private_tree()?;
        if !footprint {
            return Ok(());
        }
        let missing: Vec<Vec<u8>> = capture
            .view
            .changed_paths(base_tree, &capture.tree)?
            .into_iter()
            .filter(|change| change.status == b'D')
            .map(|change| change.path)
            .collect();
        capture.footprint = self.in_the_way(&missing);
        if capture.footprint.is_empty() {
            return Ok(());
        }
        let mut input = Vec::new();
        for path in &capture.footprint {
            input.extend_from_slice(path);
            input.push(0);
        }
        capture.view.git_output_with_input(
            &controlled(&[
                "--literal-pathspecs",
                "add",
                "-A",
                "-f",
                "--ignore-errors",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ]),
            input,
        )?;
        capture.tree = capture.view.private_tree()?;
        Ok(())
    }

    fn in_the_way(&self, missing: &[Vec<u8>]) -> Vec<Vec<u8>> {
        let mut found: Vec<Vec<u8>> = Vec::new();
        for path in missing {
            let ends = path
                .iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'/')
                .map(|(at, _)| at)
                .chain(std::iter::once(path.len()));
            for end in ends {
                let Some(lead) = path.get(..end) else {
                    break;
                };
                let Some(on_disk) = self.checkout_path(lead) else {
                    break;
                };
                let Ok(metadata) = fs::symlink_metadata(&on_disk) else {
                    break;
                };
                if end == path.len() || !metadata.is_dir() {
                    if !found.iter().any(|known| known.as_slice() == lead) {
                        found.push(lead.to_vec());
                    }
                    break;
                }
            }
        }
        found
    }

    fn checkout_path(&self, path: &[u8]) -> Option<PathBuf> {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Some(self.root.join(std::ffi::OsStr::from_bytes(path)))
        }
        #[cfg(not(unix))]
        {
            std::str::from_utf8(path)
                .ok()
                .map(|path| self.root.join(path))
        }
    }

    fn private_index_file(&self, role: &str) -> Result<PathBuf, UpstrokeError> {
        Ok(self.worktree_git_dir()?.join(format!(
            "upstroke-kept-{}-{}{role}.index",
            std::process::id(),
            crate::ulid::ulid()
        )))
    }

    fn with_private_index(&self, index: PathBuf) -> Self {
        Self {
            root: self.root.clone(),
            private_index: Some(index),
            checkout: self.checkout.clone(),
        }
    }

    fn remove_private_index(&self) {
        if let Some(index) = &self.private_index {
            let _ = fs::remove_file(index);
        }
    }

    fn private_tree(&self) -> Result<String, UpstrokeError> {
        let tree = self
            .git_with_private_hooks(&controlled(&["write-tree"]))?
            .trim()
            .to_owned();
        self.validate_tree_oid(&tree)?;
        Ok(tree)
    }

    fn commit_tree_oid(&self, commit: &str) -> Result<String, UpstrokeError> {
        let revision = format!("{commit}^{{tree}}");
        let tree = self
            .git(&["rev-parse", "--verify", &revision])?
            .trim()
            .to_owned();
        self.validate_tree_oid(&tree)?;
        Ok(tree)
    }

    fn changed_paths(&self, from: &str, to: &str) -> Result<Vec<TreeChange>, UpstrokeError> {
        let output = self.git_output_with_private_hooks(&controlled(&[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--raw",
            "--ignore-submodules=none",
            from,
            to,
        ]))?;
        let mut fields = output
            .split(|byte| *byte == 0)
            .filter(|field| !field.is_empty());
        let mut changed = Vec::new();
        while let Some(record) = fields.next() {
            let mut parts = record
                .strip_prefix(b":")
                .unwrap_or(record)
                .split(|byte| *byte == b' ');
            let (Some(old_mode), Some(new_mode), Some(old_oid), Some(status), Some(path)) = (
                parts.next(),
                parts.next(),
                parts.next(),
                record.last().copied(),
                fields.next(),
            ) else {
                return Err(UpstrokeError::Git {
                    message: "git diff-tree returned a malformed raw record".to_owned(),
                });
            };
            changed.push(TreeChange {
                path: path.to_vec(),
                status,
                submodule: old_mode == b"160000" || new_mode == b"160000",
                old_mode: old_mode.to_vec(),
                old_oid: old_oid.to_vec(),
            });
        }
        Ok(changed)
    }
}

pub(crate) struct KeptPin<'a> {
    pub(crate) branch_ref: &'a str,
    pub(crate) message: &'a str,
    pub(crate) pin_ref: &'a str,
}

pub(crate) struct KeptCopies<'a> {
    pub(crate) directory: &'a Path,
    pub(crate) stem: &'a str,
}

pub(crate) struct KeptDiscard {
    pub(crate) kept: Option<String>,
    pub(crate) copy: Option<PathBuf>,
    pub(crate) restored_from: Option<PathBuf>,
    pub(crate) left_in_place: Vec<String>,
}

struct CheckoutCapture {
    view: Workspace,
    tree: String,
    footprint: Vec<Vec<u8>>,
}

struct TreeChange {
    path: Vec<u8>,
    status: u8,
    submodule: bool,
    old_mode: Vec<u8>,
    old_oid: Vec<u8>,
}

impl CheckoutCapture {
    fn footprint_holds(&self, path: &[u8]) -> bool {
        self.footprint.iter().any(|way| {
            path.strip_prefix(way.as_slice())
                .is_some_and(|rest| rest.is_empty() || rest.first() == Some(&b'/'))
        })
    }

    fn remove(&self) {
        self.view.remove_private_index();
    }
}

fn controlled<'a>(command: &[&'a str]) -> Vec<&'a str> {
    let mut args: Vec<&'a str> = CAPTURE_CONTROLS.to_vec();
    args.extend_from_slice(command);
    args
}

fn is_attempt_copy(name: &str, stem: &str) -> bool {
    name.strip_prefix(stem)
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|rest| rest.strip_suffix(".bundle"))
        .is_some_and(|ulid| {
            ulid.len() == 26
                && ulid
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
        })
}

fn stopped_part_way(pin_ref: &str, detail: &str) -> UpstrokeError {
    UpstrokeError::Git {
        message: format!(
            "the discard of what `{pin_ref}` and its copy hold stopped part-way: {detail}"
        ),
    }
}

fn rendered_paths(paths: &[Vec<u8>]) -> String {
    paths
        .iter()
        .map(|path| format!("`{}`", String::from_utf8_lossy(path)))
        .collect::<Vec<_>>()
        .join(", ")
}

const GIT_FLOOR: (u32, u32) = (2, 41);

fn require_git_floor(reported: &str) -> Result<(), UpstrokeError> {
    let reported = reported.trim();
    let found = reported.strip_prefix("git version ").and_then(|version| {
        let mut numbers = version.split(|character: char| !character.is_ascii_digit());
        let major = numbers.next()?.parse::<u32>().ok()?;
        let minor = numbers.next()?.parse::<u32>().ok()?;
        Some((major, minor))
    });
    match found {
        Some(found) if found >= GIT_FLOOR => Ok(()),
        _ => Err(UpstrokeError::Refused {
            message: format!(
                "Git {}.{} or newer is required, and `git version` reports `{reported}`: \
                 upstroke keeps the Git commands its gates, reviewers and implementers run \
                 in this repository on the objects it records through configuration, and \
                 Git 2.40's `git merge-tree` reads what `git replace` substitutes for them \
                 whatever the configuration says",
                GIT_FLOOR.0, GIT_FLOOR.1
            ),
        }),
    }
}

fn require_check_attr_source(probe: Result<Vec<u8>, UpstrokeError>) -> Result<(), UpstrokeError> {
    probe.map(|_| ()).map_err(|error| UpstrokeError::Refused {
        message: format!(
            "Git 2.41 or newer is required: upstroke must bind filter-attribute checks to the exact captured tree with `git check-attr --source` before gates or review ({error})"
        ),
    })
}

struct PrivateHooksDir {
    path: PathBuf,
}

impl PrivateHooksDir {
    fn create() -> Result<Self, UpstrokeError> {
        let path = std::env::temp_dir().join(format!(
            "upstroke-empty-hooks-{}-{}",
            std::process::id(),
            crate::ulid::ulid()
        ));
        create_private_dir(&path).map_err(|error| UpstrokeError::Git {
            message: format!(
                "creating private empty hooks directory {}: {error}",
                path.display()
            ),
        })?;
        Ok(Self { path })
    }
}

impl Drop for PrivateHooksDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.path);
    }
}

#[derive(Clone, Copy)]
enum SnapshotStoreMode {
    EphemeralUnderRoot,
    ExactDurable,
}

struct PendingGateWorkspace {
    source_root: PathBuf,
    path: PathBuf,
    hooks_path: PathBuf,
    intent_path: PathBuf,
    ephemeral_store: Option<PathBuf>,
    armed: bool,
}

impl PendingGateWorkspace {
    fn create(source_root: &Path, temp_root: &Path) -> Result<Self, UpstrokeError> {
        let store = temp_root.join(format!(
            "upstroke-gate-worktrees-{}-{}",
            std::process::id(),
            crate::ulid::ulid()
        ));
        create_private_dir(&store).map_err(|error| UpstrokeError::Git {
            message: format!(
                "creating private gate snapshot store {}: {error}",
                store.display()
            ),
        })?;
        match Self::create_in_store_inner(source_root, &store, Some(store.clone())) {
            Ok(pending) => Ok(pending),
            Err(error) => {
                let _ = fs::remove_dir_all(&store);
                Err(error)
            }
        }
    }

    fn create_in_store(source_root: &Path, store: &Path) -> Result<Self, UpstrokeError> {
        if store == std::env::temp_dir() {
            return Err(UpstrokeError::Git {
                message: format!(
                    "the shared system temp root {} is not a durable snapshot store; supply an owner-private child directory",
                    store.display()
                ),
            });
        }
        Self::create_in_store_inner(source_root, store, None)
    }

    fn create_in_store_inner(
        source_root: &Path,
        store: &Path,
        ephemeral_store: Option<PathBuf>,
    ) -> Result<Self, UpstrokeError> {
        let name = format!(
            "upstroke-gates-{}-{}",
            std::process::id(),
            crate::ulid::ulid()
        );
        let intents = store.join("intents");
        let worktrees = store.join("worktrees");
        let hooks = store.join("hooks");
        for directory in [
            store,
            intents.as_path(),
            worktrees.as_path(),
            hooks.as_path(),
        ] {
            create_private_dir_all(directory).map_err(|error| UpstrokeError::Git {
                message: format!(
                    "creating private gate snapshot store {}: {error}",
                    directory.display()
                ),
            })?;
        }
        let intent_path = intents.join(format!("{name}.intent"));
        create_snapshot_intent(&intent_path)?;
        let path = worktrees.join(&name);
        let hooks_path = hooks.join(&name);
        if let Err(error) = create_private_dir(&path) {
            let _ = fs::remove_file(&intent_path);
            return Err(UpstrokeError::Git {
                message: format!(
                    "creating private gate snapshot directory {}: {error}",
                    path.display()
                ),
            });
        }
        if let Err(error) = create_private_dir(&hooks_path) {
            let _ = fs::remove_dir(&path);
            let _ = fs::remove_file(&intent_path);
            return Err(UpstrokeError::Git {
                message: format!(
                    "creating private empty hooks directory {}: {error}",
                    hooks_path.display()
                ),
            });
        }
        Ok(Self {
            source_root: source_root.to_path_buf(),
            path,
            hooks_path,
            intent_path,
            ephemeral_store,
            armed: true,
        })
    }

    fn finish(mut self, workspace: Workspace) -> GateWorkspace {
        self.armed = false;
        GateWorkspace {
            source_root: self.source_root.clone(),
            path: self.path.clone(),
            hooks_path: self.hooks_path.clone(),
            intent_path: self.intent_path.clone(),
            ephemeral_store: self.ephemeral_store.clone(),
            workspace,
        }
    }
}

impl Drop for PendingGateWorkspace {
    fn drop(&mut self) {
        if self.armed {
            let cleaned = cleanup_gate_workspace(
                &self.source_root,
                &self.path,
                &self.hooks_path,
                &self.intent_path,
            );
            if cleaned.is_ok() {
                remove_ephemeral_store(self.ephemeral_store.as_deref());
            }
        }
    }
}

fn create_snapshot_intent(path: &Path) -> Result<(), UpstrokeError> {
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(|source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    file.sync_all().map_err(|source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    sync_parent(path)
}

/// Open `path` for writing and `fsync` it in one expression without naming a handle.
///
/// Kept as a single expression so `write_copy` passes the exact path into
/// `crate::util::fsync_file_at` and drops the temporary handle before renaming.
/// Residual boundary (as with `src/rundir.rs`'s `sync_file_recorded` and
/// `src/workspace_manager/intents.rs`'s `write_synced`): a mutation inside this helper's
/// own expression or inside `crate::util::fsync_file_at` sits outside the
/// path-keyed fault-injection seam and is not detectable without power loss.
fn sync_file_at(path: &Path) -> Result<(), UpstrokeError> {
    let io = |source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    };
    crate::util::fsync_file_at(
        &OpenOptions::new().write(true).open(path).map_err(io)?,
        path,
    )
    .map_err(io)
}

fn sync_parent(path: &Path) -> Result<(), UpstrokeError> {
    #[cfg(unix)]
    {
        let parent = path.parent().ok_or_else(|| UpstrokeError::Git {
            message: format!("snapshot intent {} has no parent", path.display()),
        })?;
        let directory = fs::File::open(parent).map_err(|source| UpstrokeError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
        directory.sync_all().map_err(|source| UpstrokeError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn valid_snapshot_name(name: &str) -> bool {
    name.starts_with("upstroke-gates-")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder.create(path)
    }
    #[cfg(not(unix))]
    {
        fs::DirBuilder::new().create(path)
    }
}

fn create_private_dir_all(path: &Path) -> std::io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

const RECORDED_OBJECTS_INCLUDE_NAME: &str = "recorded-objects.gitconfig";

fn write_recorded_objects_include(directory: &Path) -> Result<PathBuf, UpstrokeError> {
    let include = directory.join(RECORDED_OBJECTS_INCLUDE_NAME);
    let holds_it =
        |path: &Path| fs::read(path).is_ok_and(|bytes| bytes == RECORDED_OBJECTS_INCLUDE);
    if holds_it(&include) {
        return Ok(include);
    }
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| UpstrokeError::Io { path, source }
    };
    create_private_dir_all(directory).map_err(io(directory))?;
    let staged = directory.join(format!(
        "{RECORDED_OBJECTS_INCLUDE_NAME}.{}-{}.tmp",
        std::process::id(),
        crate::ulid::ulid()
    ));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)
        .and_then(|mut file| file.write_all(RECORDED_OBJECTS_INCLUDE))
        .map_err(io(&staged))?;
    match fs::rename(&staged, &include) {
        Ok(()) => Ok(include),
        Err(source) => {
            let _ = fs::remove_file(&staged);
            if holds_it(&include) {
                Ok(include)
            } else {
                Err(io(&include)(source))
            }
        }
    }
}

fn remove_ephemeral_store(store: Option<&Path>) {
    if let Some(store) = store {
        let _ = fs::remove_dir(store);
    }
}

fn cleanup_gate_workspace(
    source_root: &Path,
    path: &Path,
    hooks_path: &Path,
    intent_path: &Path,
) -> Result<(), UpstrokeError> {
    let mut hooks_config = OsString::from("core.hooksPath=");
    hooks_config.push(hooks_path);
    tolerant_registry_access(
        &canonical_common_dir(source_root)?,
        RegistryHold::Unheld,
        &mut legacy_registry_pause,
        &mut || Again::Attempt,
        &mut || {
            let removal = git_command(source_root, GitScope::Registry)
                .arg("-c")
                .arg(&hooks_config)
                .args([
                    "-c",
                    "core.fsmonitor=false",
                    "worktree",
                    "remove",
                    "--force",
                ])
                .arg(path)
                .output()
                .map_err(|error| UpstrokeError::Git {
                    message: format!("failed to remove gate worktree {}: {error}", path.display()),
                })?;
            if worktree_is_registered(source_root, path, &hooks_config)? {
                return Err(UpstrokeError::Git {
                    message: format!(
                        "could not reclaim registered gate worktree {}: {}",
                        path.display(),
                        String::from_utf8_lossy(&removal.stderr).trim()
                    ),
                });
            }
            Ok(())
        },
    )?;
    let _ = fs::remove_dir_all(path);
    let _ = fs::remove_dir_all(hooks_path);
    match fs::remove_file(intent_path) {
        Ok(()) => sync_parent(intent_path)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(UpstrokeError::Io {
                path: intent_path.to_path_buf(),
                source,
            });
        }
    }
    for directory in [intent_path.parent(), hooks_path.parent(), path.parent()]
        .into_iter()
        .flatten()
    {
        let _ = fs::remove_dir(directory);
    }
    Ok(())
}

fn canonical_common_dir(root: &Path) -> Result<PathBuf, UpstrokeError> {
    let probe = Workspace {
        root: root.to_path_buf(),
        private_index: None,
        checkout: None,
    };
    let common = probe.git_path(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    fs::canonicalize(&common).map_err(|source| UpstrokeError::Io {
        path: common.clone(),
        source,
    })
}

fn legacy_registry_pause(pause: std::time::Duration) -> Result<(), UpstrokeError> {
    std::thread::sleep(pause);
    Ok(())
}

fn legacy_add_veto(path: &Path) -> Again {
    let undecidable = |what: String| Again::Undecidable {
        why: format!("the snapshot destination {} {what}", path.display()),
    };
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return undecidable(
                "is gone after the failed add: Git took it over, or may have, and nothing \
                 outside Git tells the add's own failure from a registration deleted under it"
                    .to_owned(),
            );
        }
        Err(error) => return undecidable(format!("could not be read: {error}")),
    };
    if !metadata.file_type().is_dir() {
        return undecidable("is not a directory".to_owned());
    }
    match fs::read_dir(path).map(|mut entries| entries.next()) {
        Ok(None) => {}
        Ok(Some(Ok(_))) => return undecidable("is not empty".to_owned()),
        Ok(Some(Err(error))) | Err(error) => {
            return undecidable(format!("could not be listed: {error}"));
        }
    }
    if let Err(error) = fs::remove_dir(path) {
        return undecidable(format!(
            "is an empty directory this access cannot remove ({error})"
        ));
    }
    remake_destination(path)
}

fn remake_destination(path: &Path) -> Again {
    match create_private_dir(path) {
        Ok(()) => Again::Attempt,
        Err(error) => Again::Undecidable {
            why: format!(
                "the snapshot destination {} was removed empty and could not be made again: \
                 {error}",
                path.display()
            ),
        },
    }
}

fn worktree_is_registered(
    source_root: &Path,
    path: &Path,
    hooks_config: &std::ffi::OsStr,
) -> Result<bool, UpstrokeError> {
    let output = git_command(source_root, GitScope::Registry)
        .arg("-c")
        .arg(hooks_config)
        .args([
            "-c",
            "core.fsmonitor=false",
            "worktree",
            "list",
            "--porcelain",
            "-z",
        ])
        .output()
        .map_err(|error| UpstrokeError::Git {
            message: format!("failed to verify gate-worktree reclamation: {error}"),
        })?;
    if !output.status.success() {
        return Err(UpstrokeError::Git {
            message: format!(
                "verifying gate-worktree reclamation failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        });
    }
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|field| field.strip_prefix(b"worktree "))
        .any(|field| git_path_field_matches(field, path)))
}

fn git_path_field_matches(field: &[u8], path: &Path) -> bool {
    match path.file_name() {
        Some(name) => field
            .rsplit(|byte| std::path::is_separator(char::from(*byte)))
            .next()
            .is_some_and(|last| last == name.as_encoded_bytes()),
        None => git_path_field_spells(field, path),
    }
}

#[cfg(unix)]
fn git_path_field_spells(field: &[u8], path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    field == path.as_os_str().as_bytes()
}

#[cfg(windows)]
fn git_path_field_spells(field: &[u8], path: &Path) -> bool {
    let rendered = String::from_utf8_lossy(field).replace('/', "\\");
    Path::new(&rendered) == path
}

#[cfg(not(any(unix, windows)))]
fn git_path_field_spells(field: &[u8], path: &Path) -> bool {
    String::from_utf8_lossy(field) == path.to_string_lossy()
}

fn valid_object_id(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub struct GateWorkspace {
    source_root: PathBuf,
    path: PathBuf,
    hooks_path: PathBuf,
    intent_path: PathBuf,
    ephemeral_store: Option<PathBuf>,
    workspace: Workspace,
}

impl GateWorkspace {
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }
}

impl Drop for GateWorkspace {
    fn drop(&mut self) {
        let cleaned = cleanup_gate_workspace(
            &self.source_root,
            &self.path,
            &self.hooks_path,
            &self.intent_path,
        );
        if cleaned.is_ok() {
            remove_ephemeral_store(self.ephemeral_store.as_deref());
        }
    }
}

#[cfg(test)]
mod tests;

// Private legacy test-fixture filesystem helpers for `src/workspace/tests.rs`.
//
// `src/workspace/tests.rs` declares `#![forbid(clippy::disallowed_methods,
// clippy::disallowed_types, clippy::disallowed_macros)]` so no file in `src/`
// silently inherits `src/workspace.rs`'s frozen `[[legacy]]` allowlist
// (`PR6-LANEF-004`). Placing these narrow `#[cfg(test)]` helpers after
// `#[cfg(test)] mod tests;` keeps `effects::production_region` and all 2,713
// production lines of `src/workspace.rs` unchanged while confining test-only
// filesystem mutations to this allowlisted parent file (never constructing a
// `std::process::Command` here, preserving the `git_command` census).
#[cfg(test)]
mod test_fixture {
    use std::fs::{self, OpenOptions};
    use std::io;
    use std::path::Path;
    use std::time::SystemTime;

    pub(super) fn write_file(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
        fs::write(path, contents)
    }

    pub(super) fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
        fs::create_dir(path)
    }

    pub(super) fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    pub(super) fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
        fs::remove_file(path)
    }

    #[cfg(unix)]
    pub(super) fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
        fs::remove_dir(path)
    }

    pub(super) fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
        fs::remove_dir_all(path)
    }

    #[cfg(unix)]
    pub(super) fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
        fs::rename(from, to)
    }

    #[cfg(unix)]
    pub(super) fn copy_file(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
        fs::copy(from, to)
    }

    #[cfg(unix)]
    pub(super) fn set_mode(path: impl AsRef<Path>, mode: u32) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
    }

    #[cfg(unix)]
    pub(super) fn symlink(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
        std::os::unix::fs::symlink(original, link)
    }

    pub(super) fn set_modified_time(
        path: impl AsRef<Path>,
        modified: SystemTime,
    ) -> io::Result<()> {
        OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|file| file.set_times(fs::FileTimes::new().set_modified(modified)))
    }

    pub(super) fn recorded_objects_scope(
        ws: &super::Workspace,
        private_root: Option<&Path>,
    ) -> Result<super::ManagedRepository, super::UpstrokeError> {
        ws.recorded_objects_scope(private_root)
    }

    pub(super) fn parent_sha(
        ws: &super::Workspace,
        sha: &str,
    ) -> Result<Option<String>, super::UpstrokeError> {
        ws.parent_sha(sha)
    }

    pub(super) fn ensure_run_exclusions(ws: &super::Workspace) -> Result<(), super::UpstrokeError> {
        ws.ensure_run_exclusions()
    }

    pub(super) fn prepared_pin_target(
        ws: &super::Workspace,
        pin_ref: &str,
    ) -> Result<Option<String>, super::UpstrokeError> {
        ws.prepared_pin_target(pin_ref)
    }

    pub(super) fn discard_into_kept_pin(
        ws: &super::Workspace,
        pin: &super::KeptPin<'_>,
        head: &str,
        copies: &super::KeptCopies<'_>,
    ) -> Result<super::KeptDiscard, super::UpstrokeError> {
        ws.discard_into_kept_pin(pin, head, copies)
    }

    #[cfg(target_os = "linux")]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Served {
        Torn,
        Whole,
    }

    #[cfg(target_os = "linux")]
    fn make_fifo(path: &Path) -> io::Result<()> {
        let scratch = crate::workspace_manager::fixture::scratch("ws-mkfifo");
        let err = scratch.path().join("stderr");
        let (child, _lines) = crate::workspace_manager::fixture::LinkedChild::spawn_program(
            std::ffi::OsStr::new("mkfifo"),
            &[path.as_os_str()],
            &err,
        );
        let status = child
            .wait_within(std::time::Duration::from_secs(10))
            .ok_or_else(|| io::Error::other(format!("mkfifo {}: timed out", path.display())))?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "mkfifo {}: {status:?}",
                path.display()
            )))
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn serving_commondir<T>(
        entry: &Path,
        script: &[Served],
        on_serve: &(dyn Fn(usize) + Sync),
        act: impl FnOnce() -> T,
    ) -> (T, Vec<Served>) {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        use std::sync::atomic::{AtomicBool, Ordering};

        let commondir = entry.join("commondir");
        let whole = entry.join("commondir.whole");
        let next = entry.join("commondir.next");
        fs::write(&whole, "../..\n").expect("the whole commondir, made ready");
        make_fifo(&commondir).expect("the first FIFO");
        let stopped = AtomicBool::new(false);
        let serve = || -> io::Result<Vec<Served>> {
            let mut served = Vec::new();
            for (at, reading) in script.iter().enumerate() {
                let mut writer = OpenOptions::new().write(true).open(&commondir)?;
                if stopped.load(Ordering::SeqCst) {
                    fs::rename(&whole, &commondir)?;
                    return Ok(served);
                }
                on_serve(at);
                if at + 1 == script.len() {
                    fs::rename(&whole, &commondir)?;
                } else {
                    make_fifo(&next)?;
                    fs::rename(&next, &commondir)?;
                }
                if *reading == Served::Whole {
                    writer.write_all(b"../..\n")?;
                }
                drop(writer);
                served.push(*reading);
            }
            Ok(served)
        };
        let (acted, served) = std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let served = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&serve));
                if !matches!(served, Ok(Ok(_))) {
                    release_commondir_readers(&commondir, &whole);
                }
                served.unwrap_or_else(|panicked| std::panic::resume_unwind(panicked))
            });
            let acted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(act));
            stopped.store(true, Ordering::SeqCst);
            let release = (!server.is_finished()).then(|| {
                OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&commondir)
            });
            let served = server.join();
            drop(release);
            (acted, served)
        });
        let acted = acted.unwrap_or_else(|panicked| std::panic::resume_unwind(panicked));
        let served = served
            .unwrap_or_else(|panicked| std::panic::resume_unwind(panicked))
            .expect("the commondir's server");
        (acted, served)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn release_commondir_readers(commondir: &Path, whole: &Path) {
        use std::os::unix::fs::OpenOptionsExt as _;

        let reader = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(commondir);
        let writer = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(commondir);
        let _ = fs::rename(whole, commondir);
        drop((writer, reader));
    }
}
