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
mod tests {
    use super::*;
    use std::env;
    use std::time::Duration;

    use crate::agent::proc::test_support::readiness;

    /// A scratch tree for one test, guarded by the token that authorises its
    /// deletion.
    ///
    /// The helper here built `temp_dir()/upstroke-ws-<tag>-<pid>` and
    /// pre-cleaned it with a discarded `remove_dir_all` before it had any
    /// claim on the name, then returned a root nothing reclaimed
    /// (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`).
    /// `acquire` refuses an occupied root rather than emptying it, keys on a
    /// ULID no recycled pid can supply, and reclaims on drop.
    ///
    /// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at
    /// the end of that statement and deletes the fixture.
    fn scratch(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
        let parent = env::temp_dir();
        match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        }
    }

    /// A git repository in a scratch tree this test owns. The guard comes back
    /// with the path because it owns the root the path is under: dropping it
    /// here would reclaim the repository before the caller's first assertion.
    fn temp_repo(tag: &str) -> (crate::rundir::scratch_tree::ScratchTree, PathBuf) {
        let tree = scratch(tag);
        // A CHILD of the tree, not the tree itself: a linked worktree is a
        // sibling of its repository (`exclusions_work_in_a_linked_worktree`),
        // and a repository that was the root would put that sibling outside
        // every guard.
        let dir = tree.path().join("repo");
        fs::create_dir(&dir).expect("the repository, a child of the guarded tree");
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.email", "test@upstroke.local"]);
        run(&["config", "user.name", "upstroke tests"]);
        fs::write(dir.join("README.md"), "seed\n").expect("seed file");
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "seed"]);
        (tree, dir)
    }

    fn run_git(repo: &Path, args: &[&str]) -> Vec<u8> {
        let output = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn make_executable(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(path).expect("hook metadata").permissions();
            permissions.set_mode(permissions.mode() | 0o111);
            fs::set_permissions(path, permissions).expect("make hook executable");
        }
        #[cfg(not(unix))]
        let _ = path;
    }

    #[test]
    fn open_requires_a_git_worktree() {
        let (_tree, repo) = temp_repo("open");
        assert!(Workspace::open(&repo).is_ok());

        let plain_tree = scratch("ws-plain");
        assert!(Workspace::open(plain_tree.path()).is_err());
    }

    #[test]
    fn sparse_checkout_is_refused_before_worker_spend() {
        let (_tree, repo) = temp_repo("sparse-preflight");
        run_git(&repo, &["update-index", "--skip-worktree", "README.md"]);
        run_git(&repo, &["update-index", "--assume-unchanged", "README.md"]);
        let workspace = Workspace::open(&repo).expect("open");

        let error = workspace
            .ensure_execution_prerequisites()
            .expect_err("an incomplete index must fail closed")
            .to_string();
        assert!(error.contains("sparse checkout is active"), "{error}");
        run_git(&repo, &["update-index", "--no-skip-worktree", "README.md"]);
        run_git(
            &repo,
            &["update-index", "--no-assume-unchanged", "README.md"],
        );
        workspace
            .ensure_execution_prerequisites()
            .expect("a complete checkout is accepted");
    }

    #[test]
    fn git_without_check_attr_source_is_refused_before_worker_spend() {
        let error = require_check_attr_source(Err(UpstrokeError::Git {
            message: "error: unknown option `source=HEAD`".to_owned(),
        }))
        .expect_err("missing exact-tree attribute support must fail closed")
        .to_string();
        assert!(error.contains("Git 2.41 or newer"), "{error}");
        assert!(error.contains("check-attr --source"), "{error}");
    }

    #[test]
    fn a_git_older_than_the_floor_is_refused_by_name() {
        for (reported, accepted) in [
            ("git version 2.40.0", false),
            ("git version 2.40.4\n", false),
            ("git version 2.39.5 (Apple Git-154)", false),
            ("git version 1.99.9", false),
            ("git version 2.41.0", true),
            ("git version 2.41.0.windows.1\r\n", true),
            ("git version 2.43.0", true),
            ("git version 2.45.GIT", true),
            ("git version 3.0.0", true),
            ("git version 2", false),
            ("git version two", false),
            ("", false),
        ] {
            let verdict = require_git_floor(reported);
            assert_eq!(verdict.is_ok(), accepted, "{reported:?}: {verdict:?}");
            if let Err(refused) = verdict {
                let refused = refused.to_string();
                assert!(
                    refused.contains("Git 2.41 or newer is required")
                        && refused.contains(reported.trim()),
                    "{refused}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn execution_prerequisites_ask_git_its_version_and_refuse_2_40() {
        let status = Command::new(env::current_exe().expect("this test binary"))
            .args([
                "--exact",
                "workspace::tests::git_2_40_prerequisites_helper",
                "--ignored",
                "--nocapture",
            ])
            .env("UPSTROKE_GIT_FLOOR_WITNESS", "1")
            .status()
            .expect("spawn the helper");
        assert!(
            status.success(),
            "the helper runs the execution prerequisites with a `git` on PATH that reports \
             2.40.0, and ended {status:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "subprocess helper"]
    fn git_2_40_prerequisites_helper() {
        use std::os::unix::fs::PermissionsExt;

        if env::var_os("UPSTROKE_GIT_FLOOR_WITNESS").is_none() {
            return;
        }
        let (_tree, repo) = temp_repo("git-floor");
        let real = String::from_utf8(
            Command::new("sh")
                .args(["-c", "command -v git"])
                .output()
                .expect("find git")
                .stdout,
        )
        .expect("a UTF-8 path")
        .trim()
        .to_owned();
        let bin = repo.with_file_name("bin");
        fs::create_dir(&bin).expect("the stub's directory");
        let asked = repo.with_file_name("asked");
        let stub = bin.join("git");
        fs::write(
            &stub,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n\
                 case \" $* \" in *' version '*) echo 'git version 2.40.0'; exit 0;; esac\n\
                 exec '{real}' \"$@\"\n",
                asked.display()
            ),
        )
        .expect("the stub");
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).expect("an executable stub");
        let path = format!("{}:{}", bin.display(), env::var("PATH").expect("a PATH"));
        let out = Command::new(env::current_exe().expect("this test binary"))
            .args([
                "--exact",
                "workspace::tests::git_2_40_prerequisites_child",
                "--ignored",
                "--nocapture",
            ])
            .env("PATH", path)
            .env("UPSTROKE_GIT_FLOOR_REPO", &repo)
            .output()
            .expect("spawn the child");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        let asked = fs::read_to_string(&asked).expect("what the stub was asked");
        assert!(
            asked.lines().any(|line| line.ends_with(" version")),
            "the prerequisites asked the `git` on PATH for its version: {asked}"
        );
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "subprocess helper"]
    fn git_2_40_prerequisites_child() {
        let Some(repo) = env::var_os("UPSTROKE_GIT_FLOOR_REPO") else {
            return;
        };
        let refused = Workspace::open(Path::new(&repo))
            .expect("open")
            .ensure_execution_prerequisites()
            .expect_err("Git 2.40 is below the floor")
            .to_string();
        assert!(
            refused.contains("Git 2.41 or newer is required")
                && refused.contains("git version 2.40.0")
                && refused.contains("merge-tree"),
            "{refused}"
        );
    }

    #[test]
    fn the_recorded_objects_scope_names_the_repositorys_own_common_directory() {
        let (tree, repo) = temp_repo("recorded-scope");
        let private = tree.path().join("home");
        let ws = Workspace::open(&repo).expect("open");
        let scope = ws
            .recorded_objects_scope(Some(&private))
            .expect("the scope the v0.1 runner reads");
        assert_eq!(
            scope.common_dir(),
            strip_verbatim(
                fs::canonicalize(repo.join(".git")).expect("the canonical common directory"),
            ),
        );
        let include = private.join("git").join("recorded-objects.gitconfig");
        assert_eq!(scope.include(), include);
        assert_eq!(
            fs::read(&include).expect("the include"),
            RECORDED_OBJECTS_INCLUDE
        );
        scope.verify_include().expect("the include verifies");

        fs::write(&include, "[core]\n\tuseReplaceRefs = true\n").expect("an altered include");
        ws.recorded_objects_scope(Some(&private))
            .expect("a second scope");
        assert_eq!(
            fs::read(&include).expect("the include, written again"),
            RECORDED_OBJECTS_INCLUDE,
            "an altered include is replaced, never adopted"
        );
        let linked = tree.path().join("linked");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                &linked.to_string_lossy(),
            ],
        );
        assert_eq!(
            Workspace::open(&linked)
                .expect("open the linked worktree")
                .recorded_objects_scope(Some(&private))
                .expect("its scope")
                .parameters(),
            scope.parameters(),
            "a linked worktree names the same repository"
        );
        let staged: Vec<_> = fs::read_dir(private.join("git"))
            .expect("the include's directory")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(staged.len(), 1, "no staged copy is left behind: {staged:?}");
    }

    /// Root's D2 (b) from the include's side, over a real repository: the scope
    /// spells the common directory exactly as `WorkspaceManager::common_git_dir`
    /// does, which `engine::topology::entry::one_spelling` requires of every
    /// schema-4 run and resume before any role. On Windows the scope kept the
    /// verbatim prefix the manager strips, and that check refused them all (CI
    /// run 41520547341). Only a Windows host produces the prefix, so elsewhere
    /// this holds without discriminating.
    #[test]
    fn the_recorded_objects_scope_spells_the_common_directory_as_the_workspace_manager_does() {
        let fixture = crate::workspace_manager::fixture::Fixture::new("scope-spelling");
        let scope = Workspace::open(&fixture.base)
            .expect("open the managed base")
            .recorded_objects_scope(Some(&fixture.private))
            .expect("the include's repository");
        assert_eq!(
            scope.common_dir(),
            fixture.manager.common_git_dir(),
            "the include and the workspace manager spell one common directory two ways"
        );
    }

    #[test]
    fn clean_detection_and_rollback() {
        let (_tree, repo) = temp_repo("clean");
        let ws = Workspace::open(&repo).expect("open");
        assert!(ws.is_clean().expect("clean check"));

        fs::write(repo.join("README.md"), "changed\n").expect("edit");
        fs::write(repo.join("stray.txt"), "untracked\n").expect("stray");
        assert!(!ws.is_clean().expect("dirty check"));

        ws.discard_uncommitted().expect("discard");
        assert!(ws.is_clean().expect("clean again"));
        assert!(!repo.join("stray.txt").exists(), "untracked cleaned");
        let readme = fs::read_to_string(repo.join("README.md")).expect("read");
        assert_eq!(readme.replace("\r\n", "\n"), "seed\n");
    }

    #[test]
    fn branch_diff_commit_cycle() {
        let (_tree, repo) = temp_repo("cycle");
        let ws = Workspace::open(&repo).expect("open");
        ws.create_branch("upstroke/run-TEST").expect("branch");
        assert_eq!(
            ws.current_branch().expect("branch name"),
            "upstroke/run-TEST"
        );

        fs::write(repo.join("new.rs"), "fn main() {}\n").expect("new file");
        let diff = ws.capture_diff().expect("diff");
        assert!(diff.contains("new.rs"), "diff sees new files: {diff}");
        assert!(diff.contains("fn main"), "diff carries content");

        let sha = ws.commit("[upstroke] t1: demo").expect("commit");
        assert!(!sha.is_empty());
        assert!(ws.is_clean().expect("clean after commit"));
        assert!(ws.capture_diff().expect("empty diff").trim().is_empty());

        let full = ws.head_sha_full().expect("full sha");
        assert_eq!(
            ws.commit_subject(&full).expect("subject"),
            "[upstroke] t1: demo"
        );
        let parent = ws.parent_sha(&full).expect("parent").expect("has a parent");
        assert_ne!(parent, full);
        assert_eq!(
            ws.parent_sha(&parent).expect("root lookup"),
            None,
            "the seed commit is the root, and that is an answer rather than an error"
        );
    }

    #[test]
    fn captured_candidate_keeps_one_parent_tree_and_diff() {
        let (_tree, repo) = temp_repo("captured-candidate");
        let ws = Workspace::open(&repo).expect("open");
        let original_parent = ws.head_sha_full().expect("parent before capture");
        fs::write(repo.join("README.md"), "first candidate\n").expect("first edit");

        let candidate = ws.capture_candidate().expect("capture candidate");
        assert_eq!(candidate.branch_ref, "refs/heads/main");
        assert_eq!(candidate.parent_oid, original_parent);
        assert!(
            candidate.diff.contains("first candidate"),
            "{}",
            candidate.diff
        );
        assert_eq!(
            ws.git(&["cat-file", "-t", &candidate.tree_oid])
                .expect("tree type")
                .trim(),
            "tree"
        );

        fs::write(repo.join("README.md"), "second candidate\n").expect("second edit");
        ws.capture_diff().expect("stage second candidate");
        let snapshot = ws
            .gate_snapshot_for_candidate(&candidate.parent_oid, &candidate.tree_oid)
            .expect("materialize frozen tree");
        assert_eq!(
            fs::read_to_string(snapshot.workspace().root().join("README.md"))
                .expect("frozen README")
                .replace("\r\n", "\n"),
            "first candidate\n"
        );
        let snapshot_commit = snapshot
            .workspace()
            .head_sha_full()
            .expect("snapshot commit");
        assert_eq!(
            snapshot
                .workspace()
                .parent_sha(&snapshot_commit)
                .expect("snapshot parent"),
            Some(candidate.parent_oid.clone()),
            "the ephemeral commit must retain the captured parent, not mutable HEAD"
        );

        let error = match ws.gate_snapshot_for_tree(&candidate.parent_oid) {
            Ok(_) => panic!("a commit object is not a supplied tree OID"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("not a tree"), "{error}");
    }

    #[test]
    fn prepared_commit_uses_frozen_objects_identity_and_hook_free_ref_transactions() {
        let (_tree, repo) = temp_repo("prepared");
        let ws = Workspace::open(&repo).expect("open");
        let hook_marker = repo.join("hook-ran");
        ws.git(&["config", "core.hooksPath", ".githooks"])
            .expect("candidate-controlled hooks path");
        fs::create_dir_all(repo.join(".githooks")).expect("hooks directory");
        let hook = repo.join(".githooks").join("reference-transaction");
        fs::write(
            &hook,
            format!(
                "#!/bin/sh\nprintf ran > '{}'\nexit 1\n",
                hook_marker.display()
            ),
        )
        .expect("hook");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("executable hook");
        }

        fs::write(repo.join("README.md"), "reviewed candidate\n").expect("candidate");
        let candidate = ws.capture_candidate().expect("freeze candidate");
        fs::write(repo.join("README.md"), "later unreviewed index\n").expect("later edit");
        ws.capture_diff().expect("move index past candidate");

        let pin_ref = "refs/upstroke/prepared/01RUN/0-1";
        let prepared = ws
            .prepare_commit_from_candidate(
                &candidate.branch_ref,
                &candidate.parent_oid,
                &candidate.tree_oid,
                "[upstroke] t1: task",
                pin_ref,
            )
            .expect("commit-tree and pin creation ignore candidate hooks");
        assert_eq!(ws.head_sha_full().expect("head"), candidate.parent_oid);
        assert_eq!(
            ws.prepared_pin_target(pin_ref).expect("pin").as_deref(),
            Some(prepared.commit_sha.as_str()),
            "the object is reachable before settlement"
        );
        let object = ws
            .git(&["cat-file", "commit", &prepared.commit_sha])
            .expect("prepared object");
        assert!(
            object.contains("author upstroke <upstroke@upstroke.local> "),
            "{object}"
        );
        assert!(
            object.contains("committer upstroke <upstroke@upstroke.local> "),
            "{object}"
        );
        assert_eq!(
            ws.git(&["show", &format!("{}:README.md", prepared.commit_sha)])
                .expect("frozen blob"),
            "reviewed candidate\n",
            "preparation never rereads the later index"
        );
        assert!(!hook_marker.exists(), "pin creation never ran the ref hook");

        ws.advance_prepared_commit(&candidate.branch_ref, &prepared)
            .expect("branch CAS");
        assert_eq!(
            ws.head_sha_full().expect("advanced head"),
            prepared.commit_sha
        );
        assert_eq!(ws.prepared_pin_target(pin_ref).expect("deleted pin"), None);
        assert!(
            !hook_marker.exists(),
            "neither HEAD publication nor pin deletion ran the ref hook"
        );
    }

    #[test]
    fn prepared_pins_reject_symbolic_refs_without_touching_the_victim() {
        let (_tree, repo) = temp_repo("prepared-symbolic-pin");
        let ws = Workspace::open(&repo).expect("open");
        let victim_before = ws.head_sha_full().expect("victim target");
        run_git(&repo, &["branch", "victim", &victim_before]);

        fs::write(repo.join("README.md"), "reviewed candidate\n").expect("candidate");
        let candidate = ws.capture_candidate().expect("capture");
        let pin_ref = "refs/upstroke/prepared/01RUN/0-1";
        run_git(&repo, &["symbolic-ref", pin_ref, "refs/heads/victim"]);

        let prepare_error = ws
            .prepare_commit_from_candidate(
                &candidate.branch_ref,
                &candidate.parent_oid,
                &candidate.tree_oid,
                "[upstroke] t1: task",
                pin_ref,
            )
            .expect_err("a private prepared pin must be direct");
        assert!(
            prepare_error.to_string().contains("is symbolic"),
            "{prepare_error}"
        );

        let cleanup_error = ws
            .remove_orphan_prepared_pin(pin_ref)
            .expect_err("cleanup must not dereference the private symref");
        assert!(
            cleanup_error.to_string().contains("is symbolic"),
            "{cleanup_error}"
        );
        assert_eq!(
            String::from_utf8(run_git(&repo, &["rev-parse", "refs/heads/victim"]))
                .expect("utf8")
                .trim(),
            victim_before,
            "the victim branch survives both create and cleanup paths"
        );
        assert_eq!(
            ws.symbolic_ref_target(pin_ref)
                .expect("inspect symref")
                .as_deref(),
            Some("refs/heads/victim"),
            "refusal preserves the hostile pin for explicit operator repair"
        );
    }

    #[test]
    fn prepared_publication_refuses_same_oid_symbolic_head_change_after_capture() {
        let (_tree, repo) = temp_repo("prepared-branch-binding");
        let ws = Workspace::open(&repo).expect("open");
        fs::write(repo.join("README.md"), "reviewed candidate\n").expect("candidate");
        let candidate = ws.capture_candidate().expect("capture on main");
        assert_eq!(candidate.branch_ref, "refs/heads/main");

        ws.create_branch("other").expect("same-OID branch switch");
        assert_eq!(
            ws.head_sha_full().expect("same parent"),
            candidate.parent_oid
        );
        let before_prepare = ws
            .prepare_commit_from_candidate(
                &candidate.branch_ref,
                &candidate.parent_oid,
                &candidate.tree_oid,
                "[upstroke] t1: task",
                "refs/upstroke/prepared/01RUN/0-1",
            )
            .expect_err("same object on another branch is still the wrong owner");
        assert!(
            before_prepare.to_string().contains("HEAD moved"),
            "{before_prepare}"
        );

        ws.switch_branch("main").expect("return to captured branch");
        let prepared = ws
            .prepare_commit_from_candidate(
                &candidate.branch_ref,
                &candidate.parent_oid,
                &candidate.tree_oid,
                "[upstroke] t1: task",
                "refs/upstroke/prepared/01RUN/0-1",
            )
            .expect("prepare on captured branch");
        ws.switch_branch("other").expect("switch after preparation");
        let publish_error = ws
            .advance_prepared_commit(&candidate.branch_ref, &prepared)
            .expect_err("publication must not follow mutable HEAD");
        assert!(
            publish_error
                .to_string()
                .contains("not recorded run branch"),
            "{publish_error}"
        );
        assert_eq!(
            String::from_utf8(run_git(&repo, &["rev-parse", "refs/heads/main"]))
                .expect("utf8")
                .trim(),
            candidate.parent_oid,
            "the recorded branch is unchanged"
        );
        assert_eq!(
            String::from_utf8(run_git(&repo, &["rev-parse", "refs/heads/other"]))
                .expect("utf8")
                .trim(),
            candidate.parent_oid,
            "the current unrelated branch is unchanged"
        );
        assert_eq!(
            ws.prepared_pin_target(&prepared.pin_ref)
                .expect("pin retained")
                .as_deref(),
            Some(prepared.commit_sha.as_str()),
            "resume still has the exact prepared object"
        );
    }

    #[test]
    fn run_exclusions_hide_upstroke_dir() {
        let (_tree, repo) = temp_repo("exclude");
        let ws = Workspace::open(&repo).expect("open");
        ws.ensure_run_exclusions().expect("exclude");
        ws.ensure_run_exclusions().expect("idempotent");
        fs::create_dir_all(repo.join(".upstroke").join("runs")).expect("run dir");
        fs::write(repo.join(".upstroke").join("runs").join("x.json"), "{}").expect("artifact");
        assert!(ws.is_clean().expect("upstroke dir invisible"));
        assert!(
            ws.capture_diff().expect("diff").trim().is_empty(),
            "run artifacts never enter a commit"
        );
    }

    #[test]
    fn exclusions_work_in_a_linked_worktree() {
        let (_tree, repo) = temp_repo("worktree-main");
        // A SIBLING of the repository and therefore inside the guarded tree,
        // which reclaims it: `temp_dir()/upstroke-ws-worktree-linked-<pid>`
        // was outside every guard and was pre-cleaned on the way in
        // (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`).
        let linked = repo.with_file_name("worktree-linked");
        let out = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["worktree", "add", "-q", "-b", "wt"])
            .arg(&linked)
            .output()
            .expect("git worktree add");
        assert!(
            out.status.success(),
            "worktree add: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let ws = Workspace::open(&linked).expect("open linked worktree");
        let main_ws = Workspace::open(&repo).expect("open main worktree");
        assert_ne!(
            fs::canonicalize(ws.worktree_git_dir().expect("linked private git dir"))
                .expect("canonical linked git dir"),
            fs::canonicalize(main_ws.worktree_git_dir().expect("main private git dir"))
                .expect("canonical main git dir"),
            "each physical worktree needs an independent lease directory"
        );
        ws.ensure_run_exclusions().expect("exclude");
        fs::create_dir_all(linked.join(".upstroke").join("runs")).expect("run dir");
        fs::write(linked.join(".upstroke").join("runs").join("t.json"), "{}").expect("artifact");
        assert!(
            ws.is_clean().expect("status"),
            "linked worktrees read excludes from the common dir, so info/exclude would not work"
        );
    }

    #[test]
    fn open_normalizes_to_the_worktree_toplevel() {
        let (_tree, repo) = temp_repo("toplevel");
        let nested = repo.join("crates").join("inner");
        fs::create_dir_all(&nested).expect("nested dirs");
        let ws = Workspace::open(&nested).expect("open from a subdirectory");
        let expected = fs::canonicalize(&repo).expect("canonical repo");
        let actual = fs::canonicalize(ws.root()).expect("canonical root");
        assert_eq!(
            actual, expected,
            "root normalized to the worktree top level"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn worktree_git_dir_preserves_non_utf8_repo_path() {
        use std::os::unix::ffi::OsStringExt;

        // The non-UTF-8 name is what this test is about, so it is built
        // INSIDE an acquired tree rather than beside one: `acquire` names its
        // own root and that name is UTF-8. The guard reclaims the tree, and
        // the repository under it, however this test ends.
        let tree = scratch("ws-non-utf8-git-dir");
        let mut name = b"repo-".to_vec();
        name.push(0xff);
        let repo = tree.path().join(OsString::from_vec(name));
        fs::create_dir(&repo).expect("create non-UTF-8 repo");
        run_git(&repo, &["init", "-q", "-b", "main"]);
        run_git(&repo, &["config", "user.email", "test@upstroke.local"]);
        run_git(&repo, &["config", "user.name", "upstroke tests"]);
        fs::write(repo.join("README.md"), "seed\n").expect("seed file");
        run_git(&repo, &["add", "-A"]);
        run_git(&repo, &["commit", "-q", "-m", "seed"]);

        let workspace = Workspace::open(&repo).expect("open non-UTF-8 worktree");
        assert_eq!(
            fs::canonicalize(workspace.root()).expect("canonical workspace root"),
            fs::canonicalize(&repo).expect("canonical expected root")
        );
        assert_eq!(
            fs::canonicalize(
                workspace
                    .worktree_git_dir()
                    .expect("resolve non-UTF-8 git dir")
            )
            .expect("canonical resolved git dir"),
            fs::canonicalize(repo.join(".git")).expect("canonical expected git dir")
        );
    }

    #[test]
    fn capture_diff_is_immune_to_user_diff_config() {
        let (_tree, repo) = temp_repo("extdiff");
        let set = |k: &str, v: &str| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["config", "--local", k, v])
                .output()
                .expect("git config");
            assert!(out.status.success());
        };
        set("diff.external", "definitely-not-a-real-differ");
        set("color.ui", "always");
        set("color.diff", "always");

        let ws = Workspace::open(&repo).expect("open");
        fs::write(repo.join("new.rs"), "#[test]\nfn works() {}\n").expect("file");
        let diff = ws.capture_diff().expect("diff");
        assert!(diff.contains("+++ "), "plain unified diff: {diff}");
        assert!(!diff.contains('\u{1b}'), "no ANSI escapes: {diff}");
    }

    #[test]
    fn opaque_git_diffs_are_rejected_before_review() {
        let (_tree, repo) = temp_repo("opaque-diff");
        let ws = Workspace::open(&repo).expect("open");

        fs::write(repo.join(".gitattributes"), "hidden.rs -diff\n").expect("attributes");
        fs::write(repo.join("hidden.rs"), "fn hidden_change() {}\n").expect("hidden source");
        fs::write(repo.join("asset.bin"), b"\0opaque bytes\xff").expect("binary asset");

        let diff = ws.capture_diff().expect("binary-complete diff");
        assert!(
            diff.lines().any(|line| line == "GIT binary patch"),
            "opaque paths must be represented explicitly: {diff}"
        );
        let refusal = crate::review::complete_diff_error(&diff)
            .expect("an opaque patch cannot receive a semantic review");
        assert!(refusal.to_string().contains("opaque binary"), "{refusal}");
    }

    #[test]
    fn non_utf8_text_diff_is_refused_before_review() {
        let (_tree, repo) = temp_repo("non-utf8-diff");
        let ws = Workspace::open(&repo).expect("open");
        fs::write(repo.join("invalid.rs"), b"fn changed() { // \xff\n}\n").expect("invalid text");

        let error = ws
            .capture_diff()
            .expect_err("lossy conversion would change the evidence the reviewer sees");
        assert!(error.to_string().contains("not valid UTF-8"), "{error}");
    }

    #[test]
    fn ignored_worker_input_is_absent_from_gate_snapshot() {
        let (_tree, repo) = temp_repo("ignored-gate-input");
        let ws = Workspace::open(&repo).expect("open");
        fs::write(repo.join(".gitignore"), "worker-toggle\n").expect("ignore rule");
        ws.capture_diff().expect("stage ignore rule");
        ws.commit("seed ignore rule").expect("commit ignore rule");

        fs::write(repo.join("README.md"), "changed\n").expect("tracked edit");
        fs::write(repo.join("worker-toggle"), "make the gate pass\n").expect("ignored input");
        ws.capture_diff().expect("stage candidate");
        assert!(
            ws.review_input_problem()
                .expect("inspect evidence")
                .is_none(),
            "ignored state is isolated by materialization rather than misreported as staged"
        );

        let snapshot = ws.gate_snapshot().expect("exact staged snapshot");
        assert_eq!(
            fs::read_to_string(snapshot.workspace().root().join("README.md"))
                .expect("snapshot tracked file")
                .replace("\r\n", "\n"),
            "changed\n"
        );
        assert!(
            !snapshot.workspace().root().join("worker-toggle").exists(),
            "worker-created ignored input must not reach gates"
        );
        assert!(snapshot.workspace().is_clean().expect("clean snapshot"));
    }

    #[test]
    fn filtered_paths_are_refused_before_gates_and_review() {
        let (_tree, repo) = temp_repo("filtered-evidence");
        let ws = Workspace::open(&repo).expect("open");
        fs::write(
            repo.join(".gitattributes"),
            "filtered.txt filter=upstroke-test\n",
        )
        .expect("filter attribute");
        fs::write(repo.join("filtered.txt"), "semantic bytes\n").expect("filtered file");
        let error = ws
            .capture_diff()
            .expect_err("filters must be refused before staging")
            .to_string();
        assert!(error.contains("before git add"), "{error}");
        assert!(error.contains("filtered.txt"), "{error}");

        run_git(&repo, &["add", "-A"]);
        let filtered_tree = ws.staged_tree_oid().expect("filtered tree");
        fs::write(repo.join(".gitattributes"), "").expect("clear live attributes");
        run_git(&repo, &["add", ".gitattributes"]);

        let problem = ws
            .review_input_problem_for_tree(&filtered_tree)
            .expect("inspect attributes")
            .expect("filtered evidence must fail closed");
        assert!(problem.contains("filtered.txt"), "{problem}");
        assert!(problem.contains("upstroke-test"), "{problem}");
        assert!(problem.contains("different bytes"), "{problem}");
    }

    #[test]
    fn filter_on_unchanged_tracked_path_is_refused_before_materialization() {
        let (_tree, repo) = temp_repo("filter-on-unchanged-path");
        let ws = Workspace::open(&repo).expect("open");
        fs::write(repo.join("unchanged.txt"), "tracked baseline\n").expect("tracked file");
        ws.capture_diff().expect("stage baseline file");
        ws.commit("seed unchanged file")
            .expect("commit baseline file");

        fs::write(
            repo.join(".gitattributes"),
            "unchanged.txt filter=upstroke-test\n",
        )
        .expect("candidate attributes");
        let error = ws
            .capture_candidate()
            .expect_err("unchanged filtered targets must fail before add")
            .to_string();
        assert!(error.contains("unchanged.txt"), "{error}");
        run_git(&repo, &["add", "-A"]);
        let tree_oid = ws.staged_tree_oid().expect("externally captured tree");
        fs::remove_file(repo.join(".gitattributes")).expect("move index past candidate");
        run_git(&repo, &["add", "-A"]);

        let problem = ws
            .review_input_problem_for_tree(&tree_oid)
            .expect("inspect every path in the captured tree")
            .expect("filter on unchanged path must fail closed");
        assert!(problem.contains("unchanged.txt"), "{problem}");
        assert!(problem.contains("upstroke-test"), "{problem}");
    }

    #[test]
    fn capture_candidate_refuses_filter_before_candidate_helper_executes() {
        let (_tree, repo) = temp_repo("pre-add-filter-helper");
        fs::create_dir_all(repo.join(".githooks")).expect("helper directory");
        fs::write(
            repo.join(".githooks").join("filter-helper"),
            "#!/bin/sh\ncat\n",
        )
        .expect("baseline helper");
        fs::write(repo.join("payload.txt"), "baseline\n").expect("payload");
        run_git(&repo, &["add", "-A"]);
        run_git(&repo, &["commit", "-q", "-m", "seed filter helper"]);
        run_git(
            &repo,
            &[
                "config",
                "filter.upstroke-test.clean",
                "sh .githooks/filter-helper",
            ],
        );
        run_git(&repo, &["config", "filter.upstroke-test.smudge", "cat"]);

        fs::write(
            repo.join(".githooks").join("filter-helper"),
            "#!/bin/sh\nprintf 'ran\\n' > filter-ran\ncat\n",
        )
        .expect("candidate helper");
        fs::write(
            repo.join(".gitattributes"),
            "payload.txt filter=upstroke-test\n",
        )
        .expect("candidate attributes");
        fs::write(repo.join("payload.txt"), "candidate\n").expect("candidate payload");
        let ws = Workspace::open(&repo).expect("open");

        let error = ws
            .capture_candidate()
            .expect_err("filter must be refused before git add")
            .to_string();
        assert!(error.contains("before git add"), "{error}");
        assert!(error.contains("payload.txt"), "{error}");
        assert!(
            !repo.join("filter-ran").exists(),
            "attribute inspection must not execute the candidate-edited filter helper"
        );

        run_git(&repo, &["add", "-A"]);
        assert!(repo.join("filter-ran").exists(), "raw git add ran filter");
    }

    #[test]
    fn status_and_switch_refuse_filter_before_candidate_helper_executes() {
        let (_tree, repo) = temp_repo("status-filter-helper");
        fs::create_dir_all(repo.join(".githooks")).expect("helper directory");
        fs::write(
            repo.join(".githooks").join("status-filter"),
            "#!/bin/sh\ncat\n",
        )
        .expect("baseline helper");
        fs::write(repo.join("payload.txt"), "baseline\n").expect("payload");
        run_git(&repo, &["add", "-A"]);
        run_git(&repo, &["commit", "-q", "-m", "seed status helper"]);
        run_git(&repo, &["branch", "alternate"]);
        run_git(&repo, &["config", "core.trustctime", "false"]);
        run_git(&repo, &["config", "core.checkStat", "minimal"]);
        run_git(
            &repo,
            &[
                "config",
                "filter.upstroke-status.clean",
                "sh .githooks/status-filter",
            ],
        );
        run_git(&repo, &["config", "filter.upstroke-status.smudge", "cat"]);

        fs::write(
            repo.join(".githooks").join("status-filter"),
            "#!/bin/sh\nprintf 'ran\\n' > status-filter-ran\ncat\n",
        )
        .expect("candidate helper");
        fs::write(
            repo.join(".gitattributes"),
            "payload.txt filter=upstroke-status\n",
        )
        .expect("candidate attributes");
        let payload = repo.join("payload.txt");
        let indexed_mtime = fs::metadata(&payload)
            .and_then(|metadata| metadata.modified())
            .expect("indexed payload mtime");
        fs::write(&payload, "changed!\n").expect("same-size candidate payload");
        fs::OpenOptions::new()
            .write(true)
            .open(&payload)
            .and_then(|file| file.set_times(fs::FileTimes::new().set_modified(indexed_mtime)))
            .expect("restore indexed mtime");
        fs::OpenOptions::new()
            .write(true)
            .open(repo.join(".git").join("index"))
            .and_then(|file| file.set_times(fs::FileTimes::new().set_modified(indexed_mtime)))
            .expect("force a deterministic racily-clean index comparison");
        let ws = Workspace::open(&repo).expect("open");

        let clean_error = ws
            .is_clean()
            .expect_err("status preflight must refuse the filter")
            .to_string();
        assert!(clean_error.contains("before git status"), "{clean_error}");
        let summary_error = ws
            .uncommitted_summary()
            .expect_err("resume summary must refuse the filter")
            .to_string();
        assert!(
            summary_error.contains("before git status"),
            "{summary_error}"
        );
        let head_tree = ws.git(&["rev-parse", "HEAD^{tree}"]).expect("head tree");
        let review_problem = ws
            .review_input_problem_for_tree(head_tree.trim())
            .expect("review preflight")
            .expect("review status must refuse the filter");
        assert!(
            review_problem.contains("before git status"),
            "{review_problem}"
        );
        let switch_error = ws
            .switch_branch("alternate")
            .expect_err("branch switch must refuse the live filter")
            .to_string();
        assert!(switch_error.contains("before git switch"), "{switch_error}");
        let commit_error = ws
            .commit("must not inspect filtered worktree")
            .expect_err("commit must refuse the live filter")
            .to_string();
        assert!(commit_error.contains("before git commit"), "{commit_error}");
        assert!(
            !repo.join("status-filter-ran").exists(),
            "preflight inspection must not execute the candidate-edited filter helper"
        );

        run_git(&repo, &["status", "--porcelain"]);
        assert!(
            repo.join("status-filter-ran").exists(),
            "raw git status ran the candidate-edited clean filter"
        );
    }

    #[test]
    fn capture_candidate_disables_candidate_fsmonitor() {
        let (_tree, repo) = temp_repo("capture-fsmonitor");
        fs::create_dir_all(repo.join(".githooks")).expect("hooks directory");
        fs::write(
            repo.join(".githooks").join("fsmonitor"),
            "#!/bin/sh\nprintf 'baseline-token\\0'\n",
        )
        .expect("baseline fsmonitor");
        make_executable(&repo.join(".githooks").join("fsmonitor"));
        run_git(&repo, &["add", "-A"]);
        run_git(
            &repo,
            &["update-index", "--chmod=+x", ".githooks/fsmonitor"],
        );
        run_git(&repo, &["commit", "-q", "-m", "seed fsmonitor"]);
        run_git(&repo, &["config", "core.fsmonitor", ".githooks/fsmonitor"]);
        run_git(&repo, &["config", "core.fsmonitorHookVersion", "2"]);
        run_git(&repo, &["status", "--porcelain"]);

        fs::write(
            repo.join(".githooks").join("fsmonitor"),
            "#!/bin/sh\nprintf 'ran\\n' > fsmonitor-ran\nprintf 'candidate-token\\0'\n",
        )
        .expect("candidate fsmonitor");
        fs::write(repo.join("README.md"), "candidate\n").expect("candidate edit");
        let ws = Workspace::open(&repo).expect("open without fsmonitor execution");
        ws.capture_candidate()
            .expect("capture with fsmonitor explicitly disabled");
        assert!(!repo.join("fsmonitor-ran").exists());
        assert!(!ws.is_clean().expect("status with fsmonitor disabled"));
        assert!(!repo.join("fsmonitor-ran").exists());

        fs::write(repo.join("README.md"), "control\n").expect("control edit");
        run_git(&repo, &["add", "-A"]);
        assert!(
            repo.join("fsmonitor-ran").exists(),
            "raw git add ran the candidate-edited fsmonitor"
        );
    }

    #[test]
    fn capture_candidate_disables_post_index_change_hook() {
        let (_tree, repo) = temp_repo("capture-post-index-change");
        fs::create_dir_all(repo.join(".githooks")).expect("hooks directory");
        fs::write(
            repo.join(".githooks").join("post-index-change"),
            "#!/bin/sh\nexit 0\n",
        )
        .expect("baseline hook");
        make_executable(&repo.join(".githooks").join("post-index-change"));
        run_git(&repo, &["add", "-A"]);
        run_git(
            &repo,
            &["update-index", "--chmod=+x", ".githooks/post-index-change"],
        );
        run_git(&repo, &["commit", "-q", "-m", "seed index hook"]);
        run_git(&repo, &["config", "core.hooksPath", ".githooks"]);

        fs::write(
            repo.join(".githooks").join("post-index-change"),
            "#!/bin/sh\nprintf 'ran\\n' > post-index-ran\n",
        )
        .expect("candidate hook");
        fs::write(repo.join("README.md"), "candidate\n").expect("candidate edit");
        let ws = Workspace::open(&repo).expect("open");
        ws.capture_candidate()
            .expect("capture with private empty hooks path");
        assert!(!repo.join("post-index-ran").exists());

        fs::write(repo.join("README.md"), "control\n").expect("control edit");
        run_git(&repo, &["add", "-A"]);
        assert!(
            repo.join("post-index-ran").exists(),
            "raw git add ran post-index-change"
        );
    }

    #[test]
    fn branch_creation_and_switch_do_not_execute_post_checkout_hook() {
        let (_tree, repo) = temp_repo("branch-post-checkout");
        fs::create_dir_all(repo.join(".githooks")).expect("hooks directory");
        fs::write(
            repo.join(".githooks").join("post-checkout"),
            "#!/bin/sh\nprintf 'ran\\n' > post-checkout-ran\n",
        )
        .expect("checkout hook");
        make_executable(&repo.join(".githooks").join("post-checkout"));
        run_git(&repo, &["add", "-A"]);
        run_git(
            &repo,
            &["update-index", "--chmod=+x", ".githooks/post-checkout"],
        );
        run_git(&repo, &["commit", "-q", "-m", "seed checkout hook"]);
        run_git(&repo, &["config", "core.hooksPath", ".githooks"]);
        let ws = Workspace::open(&repo).expect("open");

        ws.create_branch("safe-create")
            .expect("hook-suppressed branch creation");
        assert!(!repo.join("post-checkout-ran").exists());
        ws.switch_branch("main")
            .expect("hook-suppressed branch switch");
        assert!(!repo.join("post-checkout-ran").exists());

        run_git(&repo, &["switch", "-q", "safe-create"]);
        assert!(
            repo.join("post-checkout-ran").exists(),
            "raw git switch ran post-checkout"
        );
    }

    #[test]
    fn branch_switch_refuses_filter_before_target_helper_executes() {
        let (_tree, repo) = temp_repo("branch-filter-helper");
        fs::create_dir_all(repo.join(".githooks")).expect("helper directory");
        fs::write(
            repo.join(".githooks").join("smudge-helper"),
            "#!/bin/sh\nprintf 'ran\\n' > smudge-ran\ncat\n",
        )
        .expect("smudge helper");
        run_git(&repo, &["add", "-A"]);
        run_git(&repo, &["commit", "-q", "-m", "seed smudge helper"]);
        run_git(&repo, &["switch", "-q", "-c", "filtered"]);
        fs::write(
            repo.join(".gitattributes"),
            "payload.txt filter=upstroke-switch\n",
        )
        .expect("attributes");
        fs::write(repo.join("payload.txt"), "filtered branch\n").expect("payload");
        run_git(&repo, &["add", "-A"]);
        run_git(&repo, &["commit", "-q", "-m", "seed filtered branch"]);
        run_git(&repo, &["switch", "-q", "main"]);
        run_git(&repo, &["config", "filter.upstroke-switch.clean", "cat"]);
        run_git(
            &repo,
            &[
                "config",
                "filter.upstroke-switch.smudge",
                "sh .githooks/smudge-helper",
            ],
        );
        let ws = Workspace::open(&repo).expect("open");

        let error = ws
            .switch_branch("filtered")
            .expect_err("target filters must fail before checkout")
            .to_string();
        assert!(error.contains("refusing checkout"), "{error}");
        assert!(error.contains("payload.txt"), "{error}");
        assert!(!repo.join("smudge-ran").exists());
        assert_eq!(ws.current_branch().expect("still on main"), "main");

        run_git(&repo, &["switch", "-q", "filtered"]);
        assert!(
            repo.join("smudge-ran").exists(),
            "raw git switch ran the target's configured smudge helper"
        );
    }

    #[test]
    fn commit_and_discard_do_not_execute_candidate_hooks() {
        let (_tree, repo) = temp_repo("commit-reset-hooks");
        fs::create_dir_all(repo.join(".githooks")).expect("hooks directory");
        fs::write(
            repo.join(".githooks").join("pre-commit"),
            "#!/bin/sh\nprintf 'ran\\n' > pre-commit-ran\n",
        )
        .expect("commit hook");
        fs::write(
            repo.join(".githooks").join("post-index-change"),
            "#!/bin/sh\nprintf 'ran\\n' > reset-index-ran\n",
        )
        .expect("index hook");
        make_executable(&repo.join(".githooks").join("pre-commit"));
        make_executable(&repo.join(".githooks").join("post-index-change"));
        run_git(&repo, &["add", "-A"]);
        run_git(
            &repo,
            &["update-index", "--chmod=+x", ".githooks/pre-commit"],
        );
        run_git(
            &repo,
            &["update-index", "--chmod=+x", ".githooks/post-index-change"],
        );
        run_git(&repo, &["commit", "-q", "-m", "seed hooks"]);
        run_git(&repo, &["config", "core.hooksPath", ".githooks"]);
        let ws = Workspace::open(&repo).expect("open");

        fs::write(repo.join("README.md"), "candidate commit\n").expect("edit");
        ws.capture_candidate().expect("capture");
        assert!(!repo.join("reset-index-ran").exists());
        ws.commit("candidate without hooks")
            .expect("hook-suppressed commit");
        assert!(!repo.join("pre-commit-ran").exists());

        fs::write(repo.join("README.md"), "candidate reset\n").expect("reset edit");
        ws.capture_candidate().expect("capture reset candidate");
        ws.discard_uncommitted()
            .expect("hook-suppressed reset and clean");
        assert!(!repo.join("reset-index-ran").exists());

        fs::write(repo.join("README.md"), "control\n").expect("control edit");
        run_git(&repo, &["add", "-A"]);
        run_git(&repo, &["commit", "-q", "-m", "control commit"]);
        assert!(repo.join("pre-commit-ran").exists(), "raw commit ran hook");
    }

    #[test]
    fn discard_refuses_target_filter_before_candidate_helper_executes() {
        let (_tree, repo) = temp_repo("reset-filter-helper");
        fs::write(
            repo.join(".gitattributes"),
            "README.md filter=upstroke-reset\n",
        )
        .expect("target attributes");
        fs::write(repo.join("zz-reset-helper"), "#!/bin/sh\ncat\n").expect("baseline helper");
        run_git(&repo, &["add", "-A"]);
        run_git(&repo, &["commit", "-q", "-m", "seed reset filter"]);
        run_git(&repo, &["config", "filter.upstroke-reset.clean", "cat"]);
        run_git(
            &repo,
            &[
                "config",
                "filter.upstroke-reset.smudge",
                "sh zz-reset-helper",
            ],
        );

        fs::write(
            repo.join("zz-reset-helper"),
            "#!/bin/sh\nprintf 'ran\\n' > reset-filter-ran\ncat\n",
        )
        .expect("candidate helper");
        fs::write(repo.join("README.md"), "candidate\n").expect("candidate payload");
        let ws = Workspace::open(&repo).expect("open");

        let error = ws
            .discard_uncommitted()
            .expect_err("reset target filters must fail before checkout")
            .to_string();
        assert!(error.contains("refusing checkout"), "{error}");
        assert!(error.contains("README.md"), "{error}");
        assert!(
            !repo.join("reset-filter-ran").exists(),
            "tree inspection must not execute the candidate-edited smudge helper"
        );

        run_git(&repo, &["reset", "-q", "--hard", "HEAD"]);
        assert!(
            repo.join("reset-filter-ran").exists(),
            "raw git reset ran the candidate-edited smudge helper"
        );
    }

    #[test]
    fn gate_snapshot_does_not_execute_post_checkout_hook() {
        let (_tree, repo) = temp_repo("snapshot-checkout-hook");
        run_git(&repo, &["config", "core.autocrlf", "false"]);
        run_git(&repo, &["config", "core.hooksPath", ".githooks"]);
        fs::create_dir_all(repo.join(".githooks")).expect("hooks directory");
        fs::write(
            repo.join(".githooks").join("post-checkout"),
            "#!/bin/sh\nprintf 'ran\\n' > hook-ran\n",
        )
        .expect("candidate checkout hook");
        let ws = Workspace::open(&repo).expect("open");
        ws.capture_diff().expect("stage candidate hook");
        run_git(
            &repo,
            &["update-index", "--chmod=+x", ".githooks/post-checkout"],
        );

        let snapshot = ws.gate_snapshot().expect("hook-suppressed snapshot");
        assert!(
            snapshot
                .workspace()
                .root()
                .join(".githooks")
                .join("post-checkout")
                .exists(),
            "the candidate hook itself remains part of the reviewed tree"
        );
        assert!(
            !snapshot.workspace().root().join("hook-ran").exists(),
            "materialization must never execute candidate-controlled checkout hooks"
        );
        assert!(
            fs::read_dir(&snapshot.hooks_path)
                .expect("private hooks directory")
                .next()
                .is_none(),
            "the override must point at a private empty directory"
        );
    }

    #[test]
    fn failed_gate_snapshot_add_cleans_registered_worktree() {
        let (_tree, repo) = temp_repo("failed-snapshot-add-cleanup");
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let tree = ws.staged_tree_oid().expect("tree");
        let registrations_before = ws
            .git(&["worktree", "list", "--porcelain"])
            .expect("registrations before");
        let temp_root = env::temp_dir();
        let mut attempted_path = None;
        let mut attempted_hooks_path = None;

        let result = ws.gate_snapshot_for_candidate_in_with(
            &parent,
            &tree,
            &temp_root,
            |path, hooks_path, commit| {
                attempted_path = Some(path.to_path_buf());
                attempted_hooks_path = Some(hooks_path.to_path_buf());
                ws.add_gate_worktree(path, hooks_path, commit)?;
                Err(UpstrokeError::Git {
                    message: "synthetic late worktree-add failure".to_owned(),
                })
            },
        );
        let error = match result {
            Ok(_) => panic!("synthetic worktree-add failure must propagate"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("synthetic late"), "{error}");

        let attempted_path = attempted_path.expect("attempted snapshot path");
        let attempted_hooks_path = attempted_hooks_path.expect("attempted hooks path");
        assert!(!attempted_path.exists(), "snapshot directory cleaned");
        assert!(!attempted_hooks_path.exists(), "hooks directory cleaned");
        assert_eq!(
            ws.git(&["worktree", "list", "--porcelain"])
                .expect("registrations after"),
            registrations_before,
            "a failed add must not leave a registered worktree"
        );
    }

    #[test]
    fn unexpected_materialization_residue_is_rejected_and_cleaned() {
        let (_tree, repo) = temp_repo("snapshot-residue-cleanup");
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let tree = ws.staged_tree_oid().expect("tree");
        let registrations_before = ws
            .git(&["worktree", "list", "--porcelain"])
            .expect("registrations before");
        let temp_root = env::temp_dir();
        let mut attempted_path = None;

        let result = ws.gate_snapshot_for_candidate_in_with(
            &parent,
            &tree,
            &temp_root,
            |path, hooks_path, commit| {
                attempted_path = Some(path.to_path_buf());
                ws.add_gate_worktree(path, hooks_path, commit)?;
                fs::write(path.join("unexpected-residue"), "not in candidate\n").map_err(
                    |error| UpstrokeError::Git {
                        message: format!("creating synthetic residue: {error}"),
                    },
                )?;
                Ok(())
            },
        );
        let error = match result {
            Ok(_) => panic!("unexpected materialization residue must fail closed"),
            Err(error) => error.to_string(),
        };
        assert!(
            error.contains("unexpected tracked or untracked state"),
            "{error}"
        );
        assert!(
            !attempted_path.expect("attempted path").exists(),
            "rejected snapshot directory cleaned"
        );
        assert_eq!(
            ws.git(&["worktree", "list", "--porcelain"])
                .expect("registrations after"),
            registrations_before,
            "rejected materialization must not stay registered"
        );
    }

    #[test]
    #[ignore = "subprocess helper"]
    fn gate_snapshot_owner_helper() {
        if env::var_os("UPSTROKE_SNAPSHOT_OWNER").is_none() {
            return;
        }
        let repo = PathBuf::from(env::var_os("UPSTROKE_REPO").expect("repo path"));
        let store = PathBuf::from(env::var_os("UPSTROKE_SNAPSHOT_STORE").expect("store path"));
        let ready = PathBuf::from(env::var_os("UPSTROKE_READY").expect("ready path"));
        let workspace = Workspace::open(&repo).expect("open helper workspace");
        let parent = workspace.head_sha_full().expect("snapshot parent");
        let tree = workspace.staged_tree_oid().expect("snapshot tree");
        let snapshot = workspace
            .gate_snapshot_for_candidate_in_store(&parent, &tree, &store)
            .expect("create durable snapshot");
        let root = snapshot.workspace().root().to_path_buf();
        let name = root
            .file_name()
            .expect("a snapshot root is a directory in the store")
            .to_str()
            .expect("the store names snapshots with an ASCII identifier");
        readiness::publish(&ready, &[name]).expect("publish the snapshot identity");
        std::thread::sleep(std::time::Duration::from_secs(30));
        drop(snapshot);
    }

    #[test]
    fn hard_killed_snapshot_owner_is_reclaimed_before_resume() {
        let (_tree, repo) = temp_repo("snapshot-hard-kill");
        let store = env::temp_dir().join(format!(
            "upstroke-snapshot-store-{}-{}",
            std::process::id(),
            crate::ulid::ulid()
        ));
        let ready = store.with_extension("ready");
        let workspace = Workspace::open(&repo).expect("open");
        let registrations_before = workspace
            .git(&["worktree", "list", "--porcelain"])
            .expect("registrations before");
        let mut owner = readiness::Producer::adopt(
            Command::new(env::current_exe().expect("test executable"))
                .args(["gate_snapshot_owner_helper", "--ignored", "--nocapture"])
                .env("UPSTROKE_SNAPSHOT_OWNER", "1")
                .env("UPSTROKE_REPO", &repo)
                .env("UPSTROKE_SNAPSHOT_STORE", &store)
                .env("UPSTROKE_READY", &ready)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn disposable snapshot owner"),
        );
        let published = readiness::await_signal(&ready, owner.child(), Duration::from_secs(15))
            .or_fail("the snapshot owner never published readiness");
        let [name] = published.as_slice() else {
            panic!("the readiness record is one field, not {published:?}")
        };
        let snapshot_path = store.join("worktrees").join(name);
        assert!(snapshot_path.exists(), "snapshot was not materialized");
        assert_ne!(
            workspace
                .git(&["worktree", "list", "--porcelain"])
                .expect("registrations while live"),
            registrations_before,
            "helper did not register a linked worktree"
        );

        owner.child().kill().expect("hard-kill snapshot owner");
        owner.child().wait().expect("reap snapshot owner");
        assert!(
            snapshot_path.exists(),
            "hard kill unexpectedly ran the snapshot destructor"
        );
        assert_eq!(
            workspace
                .reclaim_gate_workspaces(&store)
                .expect("resume reclaims durable intents"),
            1
        );
        assert!(!snapshot_path.exists(), "snapshot directory was reclaimed");
        assert_eq!(
            workspace
                .git(&["worktree", "list", "--porcelain"])
                .expect("registrations after reclaim"),
            registrations_before,
            "resume left a registered snapshot worktree"
        );
        assert_eq!(
            workspace
                .reclaim_gate_workspaces(&store)
                .expect("reclamation is idempotent"),
            0
        );
        let _ = fs::remove_file(ready);
        let _ = fs::remove_dir_all(store);
    }

    #[cfg(unix)]
    #[test]
    fn gate_snapshot_target_is_atomically_private() {
        use std::os::unix::fs::PermissionsExt;

        let (_tree, repo) = temp_repo("private-snapshot-target");
        let system_temp = env::temp_dir();
        let system_temp_mode = fs::metadata(&system_temp)
            .expect("system temp metadata")
            .permissions()
            .mode()
            & 0o7777;
        let refusal = match PendingGateWorkspace::create_in_store(&repo, &system_temp) {
            Ok(_) => panic!("the system temp root must not be used as an exact store"),
            Err(error) => error.to_string(),
        };
        assert!(
            refusal.contains("not a durable snapshot store"),
            "{refusal}"
        );
        assert_eq!(
            fs::metadata(&system_temp)
                .expect("system temp metadata after refusal")
                .permissions()
                .mode()
                & 0o7777,
            system_temp_mode,
            "snapshot setup must never chmod the system temp root"
        );

        let temp_root = env::temp_dir().join(format!(
            "upstroke-shared-temp-root-{}-{}",
            std::process::id(),
            crate::ulid::ulid()
        ));
        fs::create_dir(&temp_root).expect("create shared-like temp root");
        fs::set_permissions(&temp_root, fs::Permissions::from_mode(0o1777))
            .expect("make temp root shared-like");

        let pending = PendingGateWorkspace::create(&repo, &temp_root)
            .expect("atomically create private snapshot directories");
        let path = pending.path.clone();
        let hooks_path = pending.hooks_path.clone();
        let intent_path = pending.intent_path.clone();
        let store = pending
            .ephemeral_store
            .clone()
            .expect("temp-root snapshots own a child store");
        assert_eq!(store.parent(), Some(temp_root.as_path()));
        assert_eq!(
            fs::metadata(&temp_root)
                .expect("shared root metadata")
                .permissions()
                .mode()
                & 0o7777,
            0o1777,
            "snapshot setup must not chmod a pre-existing shared root"
        );
        assert_eq!(
            fs::metadata(&store)
                .expect("private store metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&path)
                .expect("snapshot metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&hooks_path)
                .expect("hooks metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert!(fs::read_dir(&path).expect("empty target").next().is_none());
        assert!(
            fs::read_dir(&hooks_path)
                .expect("empty hooks path")
                .next()
                .is_none()
        );
        assert_eq!(
            fs::metadata(&intent_path)
                .expect("intent metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "the durable intent is private before worktree registration"
        );
        drop(pending);
        assert!(!path.exists());
        assert!(!hooks_path.exists());
        assert!(!intent_path.exists());
        assert!(!store.exists(), "ephemeral child store was cleaned");
        assert_eq!(
            fs::metadata(&temp_root)
                .expect("shared root survives cleanup")
                .permissions()
                .mode()
                & 0o7777,
            0o1777,
            "snapshot cleanup must not chmod or remove the shared root"
        );
        fs::remove_dir(&temp_root).expect("remove test-owned shared root");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gate_snapshot_accepts_non_utf8_tmpdir_on_linux() {
        use std::os::unix::ffi::OsStringExt;

        let (_tree, repo) = temp_repo("non-utf8-snapshot-root");
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let tree = ws.staged_tree_oid().expect("tree");
        // Built inside an acquired tree for the reason
        // `worktree_git_dir_preserves_non_utf8_repo_path` gives: `acquire`
        // names its own root, and that name is UTF-8.
        let snapshot_tree = scratch("non-utf8-tmp");
        let mut name = b"tmp-".to_vec();
        name.push(0xff);
        let temp_root = snapshot_tree.path().join(OsString::from_vec(name));
        fs::create_dir(&temp_root).expect("non-UTF-8 temp root");

        let snapshot = ws
            .gate_snapshot_for_candidate_in(&parent, &tree, &temp_root)
            .expect("Path/OsStr must reach git without UTF-8 conversion");
        assert!(snapshot.workspace().root().starts_with(&temp_root));
        assert!(snapshot.workspace().is_clean().expect("clean snapshot"));
        drop(snapshot);
        fs::remove_dir(&temp_root).expect("clean non-UTF-8 temp root");
    }

    #[test]
    fn dirty_submodule_worktree_is_refused_before_gates() {
        let (_tree, child) = temp_repo("dirty-submodule-child");
        let (_tree, repo) = temp_repo("dirty-submodule-parent");
        let add = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "protocol.file.allow=always", "submodule", "add", "-q"])
            .arg(&child)
            .arg("nested")
            .output()
            .expect("add submodule");
        assert!(
            add.status.success(),
            "submodule add: {}",
            String::from_utf8_lossy(&add.stderr)
        );
        let ws = Workspace::open(&repo).expect("open parent");
        ws.capture_diff().expect("stage gitlink");
        ws.commit("seed submodule").expect("commit gitlink");
        fs::write(
            repo.join("nested").join("README.md"),
            "dirty nested bytes\n",
        )
        .expect("dirty submodule");
        ws.capture_diff().expect("stage parent");

        let problem = ws
            .review_input_problem()
            .expect("inspect nested state")
            .expect("dirty submodule must fail closed");
        assert!(problem.contains("nested"), "{problem}");
        assert!(
            problem.contains("absent from the reviewed commit"),
            "{problem}"
        );
    }

    #[test]
    fn clean_unchanged_submodule_is_refused_before_gate_snapshot() {
        let (_tree, child) = temp_repo("clean-submodule-child");
        let (_tree, repo) = temp_repo("clean-submodule-parent");
        let output = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "protocol.file.allow=always", "submodule", "add", "-q"])
            .arg(&child)
            .arg("nested")
            .output()
            .expect("add submodule");
        assert!(
            output.status.success(),
            "submodule add: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let ws = Workspace::open(&repo).expect("open parent");
        ws.capture_diff().expect("stage submodule");
        ws.commit("seed clean submodule").expect("commit submodule");
        assert!(ws.is_clean().expect("clean parent and submodule"));

        let problem = ws
            .review_input_problem()
            .expect("inspect complete index")
            .expect("even a clean unchanged gitlink must fail closed");
        assert!(problem.contains("nested"), "{problem}");
        assert!(problem.contains("mode 160000"), "{problem}");

        let tree = ws.staged_tree_oid().expect("indexed tree");
        let error = match ws.gate_snapshot_for_tree(&tree) {
            Ok(_) => panic!("a gitlink tree must not be materialized incompletely"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("nested"), "{error}");
        assert!(error.contains("mode 160000"), "{error}");
    }

    fn committed(repo: &Path, content: &str, message: &str) -> (String, String) {
        fs::write(repo.join("f.txt"), content).expect("the committed content");
        run_git(repo, &["add", "-A"]);
        run_git(repo, &["commit", "-q", "-m", message]);
        let read = |revision: &str| {
            String::from_utf8(run_git(repo, &["rev-parse", revision]))
                .expect("an object id is ASCII")
                .trim()
                .to_owned()
        };
        (read("HEAD"), read("HEAD^{tree}"))
    }

    #[test]
    fn a_replaced_parent_leaves_the_captured_candidate_unchanged() {
        let status = crate::workspace_manager::fixture::run_replacement_witness_child(
            "workspace::tests::replaced_parent_capture_helper",
        );
        assert!(
            status.success(),
            "the child captures one candidate with and without a replacement of its \
             parent installed, with every ambient control over `refs/replace/*` taken \
             away from it, and ended {status:?}"
        );
    }

    #[test]
    #[ignore = "subprocess helper"]
    fn replaced_parent_capture_helper() {
        use crate::workspace_manager::fixture::{
            REPLACEMENT_WITNESS, assert_replacement_controls_pinned, pin_replacement_refs_in,
        };

        if env::var_os(REPLACEMENT_WITNESS).is_none() {
            return;
        }
        assert_replacement_controls_pinned("legacy-capture");

        let (_tree, repo) = temp_repo("replaced-parent");
        pin_replacement_refs_in(&repo);
        let (parent, _) = committed(&repo, "one\n", "the recorded parent");
        let (replacing, _) = committed(&repo, "two\n", "the replacing commit");
        run_git(&repo, &["reset", "-q", "--hard", &parent]);
        fs::write(repo.join("f.txt"), "agent-edit\n").expect("the agent's edit");

        let ws = Workspace::open(&repo).expect("open");
        let without = ws
            .capture_candidate()
            .expect("capture with no replacement installed");
        assert_eq!(without.parent_oid, parent);
        assert!(
            without.diff.contains("\n-one\n") && without.diff.contains("\n+agent-edit\n"),
            "{}",
            without.diff
        );

        run_git(&repo, &["replace", &parent, &replacing]);
        assert_eq!(
            run_git(&repo, &["show", &format!("{parent}:f.txt")]),
            b"two\n",
            "a Git child that honours `refs/replace/*` reads the replacing commit \
             wherever the parent is named; without that this test measures nothing"
        );

        let with = ws
            .capture_candidate()
            .expect("capture with the parent replaced");
        assert_eq!(
            with, without,
            "the review payload must describe the parent the prepared commit records, \
             not the commit `refs/replace/` points it at"
        );
    }

    #[test]
    fn a_replaced_candidate_tree_materialises_as_recorded() {
        let status = crate::workspace_manager::fixture::run_replacement_witness_child(
            "workspace::tests::replaced_tree_snapshot_helper",
        );
        assert!(
            status.success(),
            "the child materialises a gate snapshot of a tree that carries a \
             replacement, with every ambient control over `refs/replace/*` taken \
             away from it, and ended {status:?}"
        );
    }

    #[test]
    #[ignore = "subprocess helper"]
    fn replaced_tree_snapshot_helper() {
        use crate::workspace_manager::fixture::{
            REPLACEMENT_WITNESS, assert_replacement_controls_pinned, pin_replacement_refs_in,
        };

        if env::var_os(REPLACEMENT_WITNESS).is_none() {
            return;
        }
        assert_replacement_controls_pinned("legacy-snapshot");

        let (_tree, repo) = temp_repo("replaced-tree");
        pin_replacement_refs_in(&repo);
        let (parent, recorded_tree) = committed(&repo, "recorded\n", "the recorded tree");
        let (_, replacing_tree) = committed(&repo, "replacing\n", "the replacing tree");
        run_git(&repo, &["reset", "-q", "--hard", &parent]);
        run_git(&repo, &["replace", &recorded_tree, &replacing_tree]);
        assert_eq!(
            run_git(&repo, &["show", &format!("{recorded_tree}:f.txt")]),
            b"replacing\n",
            "a Git child that honours `refs/replace/*` reads the replacing tree \
             wherever the recorded one is named; without that this test measures nothing"
        );

        let ws = Workspace::open(&repo).expect("open");
        let snapshot = ws
            .gate_snapshot_for_candidate(&parent, &recorded_tree)
            .expect("materialise the recorded tree");
        assert_eq!(
            fs::read_to_string(snapshot.workspace().root().join("f.txt"))
                .expect("the materialised file")
                .replace("\r\n", "\n"),
            "recorded\n",
            "a gate snapshot must hold the tree its ephemeral commit records"
        );
    }

    #[test]
    fn a_rollback_over_a_replaced_tree_restores_the_recorded_bytes() {
        let status = crate::workspace_manager::fixture::run_replacement_witness_child(
            "workspace::tests::replaced_tree_rollback_helper",
        );
        assert!(
            status.success(),
            "the child rolls an edit back over a HEAD whose tree carries a replacement, \
             with every ambient control over `refs/replace/*` taken away from it, and \
             ended {status:?}"
        );
    }

    #[test]
    #[ignore = "subprocess helper"]
    fn replaced_tree_rollback_helper() {
        use crate::workspace_manager::fixture::{
            REPLACEMENT_WITNESS, assert_replacement_controls_pinned, pin_replacement_refs_in,
        };

        if env::var_os(REPLACEMENT_WITNESS).is_none() {
            return;
        }
        assert_replacement_controls_pinned("legacy-rollback");

        let (_tree, repo) = temp_repo("replaced-rollback");
        pin_replacement_refs_in(&repo);
        let (parent, recorded_tree) = committed(&repo, "recorded\n", "the recorded tree");
        let (_, replacing_tree) = committed(&repo, "replacing\n", "the replacing tree");
        run_git(&repo, &["reset", "-q", "--hard", &parent]);
        run_git(&repo, &["replace", &recorded_tree, &replacing_tree]);
        assert_eq!(
            run_git(&repo, &["show", "HEAD:f.txt"]),
            b"replacing\n",
            "a Git child that honours `refs/replace/*` reads the replacing tree at HEAD; \
             without that this test measures nothing"
        );
        fs::write(repo.join("f.txt"), "agent-edit\n").expect("the agent's edit");

        Workspace::open(&repo)
            .expect("open")
            .discard_uncommitted()
            .expect("the rollback");
        assert_eq!(
            fs::read_to_string(repo.join("f.txt"))
                .expect("the rolled-back file")
                .replace("\r\n", "\n"),
            "recorded\n",
            "a rollback restores the bytes HEAD records, not the replacement's"
        );
    }

    fn test_module_span(code: &str) -> Result<(usize, usize), String> {
        let identifier = |byte: Option<&u8>| {
            byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        };
        let bytes = code.as_bytes();
        let modules: Vec<usize> = code
            .match_indices("mod tests")
            .map(|(at, _)| at)
            .filter(|at| {
                !identifier(bytes.get(at.wrapping_sub(1)))
                    && !identifier(bytes.get(at + "mod tests".len()))
            })
            .collect();
        let [module] = modules.as_slice() else {
            return Err(format!(
                "one test module, the only span this census does not read: {modules:?}"
            ));
        };
        let attribute = code
            .get(..*module)
            .map(str::trim_end)
            .filter(|before| before.ends_with("#[cfg(test)]"))
            .map(|before| before.len() - "#[cfg(test)]".len())
            .ok_or(
                "the test module is not configured out of production by the attribute above it",
            )?;
        let after = module + "mod tests".len();
        let rest = code.get(after..).unwrap_or_default();
        let next = after + (rest.len() - rest.trim_start().len());
        match bytes.get(next) {
            Some(b';') => Ok((attribute, next)),
            Some(b'{') => {
                let mut depth = 0_usize;
                for (at, byte) in bytes.iter().enumerate().skip(next) {
                    match byte {
                        b'{' => depth += 1,
                        b'}' => {
                            depth -= 1;
                            if depth == 0 {
                                return Ok((attribute, at));
                            }
                        }
                        _ => {}
                    }
                }
                Err("the test module's body never closes".to_owned())
            }
            other => Err(format!(
                "`mod tests` is followed by {:?}, which is neither an inline body nor the end \
                 of a declaration whose body lives in another file",
                other.map(|byte| char::from(*byte))
            )),
        }
    }

    #[test]
    fn the_census_reads_past_a_test_module_declared_out_of_line() {
        let span = |source: &str| {
            let code = crate::effects::blank_comments_and_strings(source);
            test_module_span(&code).map(|(start, end)| {
                let mut kept = code.clone();
                kept.replace_range(start..=end, "");
                kept
            })
        };
        let inline =
            span("fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() { { } }\n}\nfn c() {}\n")
                .expect("an inline test module");
        assert!(
            inline.contains("fn a()")
                && inline.contains("fn c()")
                && !inline.contains("fn b()")
                && !inline.contains("mod tests"),
            "an inline test module is taken out through the brace that closes it: {inline:?}"
        );
        let out_of_line = span(
            "#[path = \"t.rs\"]\n#[cfg(test)]\nmod tests;\nfn helper() -> Command {\n    \
             Command::new(\"git\")\n}\n",
        )
        .expect("a test module declared out of line");
        assert!(
            out_of_line.contains("fn helper()")
                && out_of_line.contains("Command::new(")
                && !out_of_line.contains("mod tests"),
            "a test module declared out of line is taken out through its `;` alone, and the \
             helper after it stays where the census reads it: {out_of_line:?}"
        );
        for malformed in [
            "#[cfg(test)]\nmod tests\nfn helper() {}\n",
            "#[cfg(test)]\nmod tests {\n    fn b() {}\n",
            "mod tests {}\n",
            "#[cfg(test)]\nmod tests {}\n#[cfg(test)]\nmod tests;\n",
        ] {
            assert!(
                span(malformed).is_err(),
                "a shape the census cannot place is refused, never read: {malformed:?}"
            );
        }
    }

    #[test]
    fn every_git_child_of_this_module_is_built_where_replacements_are_refused() {
        let source = include_str!("workspace.rs");
        let mut code = crate::effects::blank_comments_and_strings(source);
        assert_eq!(
            code.len(),
            source.len(),
            "the blanking must keep every byte where it was, or the span taken out \
             below is not the test module's"
        );
        let (attribute, end) =
            test_module_span(&code).expect("the one test module this census does not read");
        code.replace_range(attribute..=end, &" ".repeat(end + 1 - attribute));

        for present in [
            "fn git_output(",
            "fn run_git_with_private_hooks(",
            "fn git_output_with_input(",
            "fn commit_tree_with_upstroke_identity(",
            "fn add_gate_worktree(",
            "fn verify_gate_worktree(",
            "fn prepared_pin_target(",
            "fn cleanup_gate_workspace(",
            "fn worktree_is_registered(",
            "impl Drop for GateWorkspace",
        ] {
            assert!(
                code.contains(present),
                "the blanked production region does not contain `{present}`, so the \
                 census below measures nothing: {} bytes",
                code.len()
            );
        }

        let start = code
            .find("fn git_command(")
            .expect("the builder every Git child of this module comes from");
        let open = start
            + code
                .get(start..)
                .and_then(|rest| rest.find('{'))
                .expect("the builder's body");
        let mut depth = 0_usize;
        let mut close = None;
        for (at, byte) in code.bytes().enumerate().skip(open) {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close.expect("the builder's body closes");
        let builder: String = code
            .get(start..=close)
            .expect("the builder's span")
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();

        assert_eq!(
            code.matches("Command::new(").count(),
            1,
            "LEGACY-WORKSPACE-READS-REPLACEMENT-OBJECTS: a Git child this module builds \
             anywhere but `git_command` reads whatever `refs/replace/*` describes"
        );
        assert_eq!(builder.matches("Command::new(").count(), 1);
        assert!(
            builder.contains(".env(NO_REPLACEMENT_OBJECTS.0,NO_REPLACEMENT_OBJECTS.1)"),
            "the builder must set the pair on every child it builds: {builder}"
        );
        assert!(
            builder.contains(".args(REPLACE_REFS_REFUSED)"),
            "and refuse replacements at command scope too, which on git 2.40 and 2.41 is \
             what outranks a `core.useReplaceRefs = true` in any configuration: {builder}"
        );
        assert_eq!(
            REPLACE_REFS_REFUSED,
            ["-c", "core.useReplaceRefs=false"],
            "the census blanks string literals, so the setting is read here"
        );

        let import = code.find("use std::process::").expect("the process import");
        let import_end = import
            + code
                .get(import..)
                .and_then(|rest| rest.find(';'))
                .expect("the import ends");
        let identifier = |byte: Option<&u8>| {
            byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        };
        let named: Vec<usize> = code
            .match_indices("Command")
            .map(|(at, _)| at)
            .filter(|at| {
                !identifier(code.as_bytes().get(at.wrapping_sub(1)))
                    && !identifier(code.as_bytes().get(at + "Command".len()))
            })
            .collect();
        let renamed: Vec<usize> = named
            .iter()
            .copied()
            .filter(|at| {
                code.get(at + "Command".len()..)
                    .map(str::trim_start)
                    .and_then(|rest| rest.strip_prefix("as"))
                    .is_some_and(|rest| !identifier(rest.as_bytes().first()))
            })
            .collect();
        assert!(
            renamed.is_empty(),
            "`Command` is imported under another name at byte offsets {renamed:?}, and a \
             Git child built through that name is one the count above cannot see"
        );
        let elsewhere: Vec<usize> = named
            .iter()
            .copied()
            .filter(|at| !(import..import_end).contains(at) && !(start..=close).contains(at))
            .collect();
        assert!(
            elsewhere.is_empty(),
            "`Command` is named outside the process import and `git_command` at byte \
             offsets {elsewhere:?}"
        );

        let bytes = code.as_bytes();
        let mut callers: Vec<&str> = Vec::new();
        for (at, name) in code.match_indices("git_command") {
            if identifier(bytes.get(at.wrapping_sub(1)))
                || identifier(bytes.get(at + name.len()))
                || (start..=close).contains(&at)
            {
                continue;
            }
            assert!(
                code.get(at + name.len()..)
                    .map(str::trim_start)
                    .is_some_and(|rest| rest.starts_with('(')),
                "`git_command` is named at byte offset {at} without being called, and a \
                 Git child built through that value is one the list below cannot place"
            );
            let keyword = code
                .get(..at)
                .and_then(|before| {
                    before
                        .rmatch_indices("fn")
                        .map(|(keyword, _)| keyword)
                        .find(|keyword| {
                            !identifier(bytes.get(keyword.wrapping_sub(1)))
                                && bytes
                                    .get(keyword + "fn".len())
                                    .is_some_and(u8::is_ascii_whitespace)
                        })
                })
                .expect("every call of the builder sits inside a function");
            let signature = code
                .get(keyword + "fn".len()..)
                .map(str::trim_start)
                .expect("the enclosing function's name");
            let signature = signature.strip_prefix("r#").unwrap_or(signature);
            let end = signature
                .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
                .unwrap_or(signature.len());
            callers.push(signature.get(..end).expect("an identifier"));
        }
        assert_eq!(
            callers,
            [
                "git_output",
                "run_git_with_private_hooks",
                "git_output_with_input",
                "commit_tree_with_upstroke_identity",
                "current_branch_ref",
                "parent_sha",
                "branch_exists",
                "add_gate_worktree",
                "verify_gate_worktree",
                "prepared_commit_matches",
                "symbolic_ref_target",
                "prepared_pin_target",
                "cleanup_gate_workspace",
                "worktree_is_registered",
            ],
            "every Git child of this module is a call of `git_command`, so a new one moves \
             no `Command::new(` count anywhere: it moves this list, in source order, and \
             whoever adds it names its function here"
        );

        assert_eq!(
            code.matches("env_clear(").count(),
            0,
            "`env_clear(` can take the pair back off a child `git_command` built"
        );
        let removals_elsewhere: Vec<usize> = code
            .match_indices("env_remove(")
            .map(|(at, _)| at)
            .filter(|at| !(start..=close).contains(at))
            .collect();
        assert!(
            removals_elsewhere.is_empty(),
            "`env_remove(` outside `git_command` at byte offsets {removals_elsewhere:?} can take \
             the pair back off a child it built"
        );
        assert_eq!(
            builder.matches("env_remove(").count(),
            2,
            "`git_command` removes the work tree's names and nothing else: {builder}"
        );
        assert!(
            builder.contains("command.env_remove(INDEX_SELECTOR);")
                && builder.contains("fornameinWORK_TREE_SELECTORS{command.env_remove(name);}"),
            "the two removals are the index selector, for a `git worktree` command, and each of \
             the four work-tree selectors, for a child in a work tree the engine made: {builder}"
        );
        assert_eq!(
            WORK_TREE_SELECTORS.as_slice(),
            [
                "GIT_DIR",
                "GIT_WORK_TREE",
                "GIT_IMPLICIT_WORK_TREE",
                "GIT_INDEX_FILE"
            ],
            "the census blanks string literals, so the names removed are read here"
        );
        assert_eq!(INDEX_SELECTOR, "GIT_INDEX_FILE");
        assert!(
            WORK_TREE_SELECTORS
                .iter()
                .chain([&INDEX_SELECTOR, &COMMON_DIR])
                .all(|name| *name != NO_REPLACEMENT_OBJECTS.0),
            "a name `git_command` removes or replaces must never be the replacement variable"
        );
        let pair = builder
            .find(".env(NO_REPLACEMENT_OBJECTS.0,NO_REPLACEMENT_OBJECTS.1)")
            .expect("the pair, asserted above");
        for scoped in ["env_remove(", ".env(COMMON_DIR,"] {
            assert!(
                builder.rfind(scoped).is_some_and(|at| at < pair),
                "the replacement variable is set after the work tree's names, `{scoped}` \
                 included: {builder}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Served {
        Torn,
        Whole,
    }

    #[cfg(target_os = "linux")]
    struct SnapshotRepo {
        _tree: crate::rundir::scratch_tree::ScratchTree,
        repo: PathBuf,
        ws: Workspace,
        parent: String,
        tree_oid: String,
        store: PathBuf,
    }

    #[cfg(target_os = "linux")]
    impl SnapshotRepo {
        fn new(tag: &str) -> Self {
            let (tree, repo) = temp_repo(tag);
            let ws = Workspace::open(&repo).expect("open");
            let parent = ws.head_sha_full().expect("parent");
            let tree_oid = ws.staged_tree_oid().expect("tree");
            let store = tree.path().join("store");
            Self {
                _tree: tree,
                repo,
                ws,
                parent,
                tree_oid,
                store,
            }
        }

        fn snapshot(&self) -> Result<GateWorkspace, UpstrokeError> {
            self.ws
                .gate_snapshot_for_candidate_in_store(&self.parent, &self.tree_oid, &self.store)
        }

        fn registered(&self, path: &Path) -> bool {
            run_git(&self.repo, &["worktree", "list", "--porcelain", "-z"])
                .split(|byte| *byte == 0)
                .filter_map(|field| field.strip_prefix(b"worktree "))
                .any(|field| git_path_field_matches(field, path))
        }

        fn commondir_as_git_names_it(id: &std::ffi::OsStr) -> PathBuf {
            Path::new(".git")
                .join("worktrees")
                .join(id)
                .join("commondir")
        }

        fn plant_another_registration(&self, id: &str) -> PathBuf {
            let entry = self.repo.join(".git").join("worktrees").join(id);
            fs::create_dir_all(&entry).expect("another checkout's registration");
            let checkout = self.repo.with_file_name(id).join(".git");
            fs::write(
                entry.join("gitdir"),
                [checkout.as_os_str().as_encoded_bytes(), b"\n"].concat(),
            )
            .expect("its gitdir");
            fs::write(
                entry.join("HEAD"),
                run_git(&self.repo, &["rev-parse", "HEAD"]),
            )
            .expect("its HEAD");
            entry
        }
    }

    #[cfg(target_os = "linux")]
    fn make_fifo(path: &Path) -> std::io::Result<()> {
        let made = Command::new("mkfifo").arg(path).status()?;
        if made.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!(
                "mkfifo {}: {made:?}",
                path.display()
            )))
        }
    }

    #[cfg(target_os = "linux")]
    fn serving_commondir<T>(
        entry: &Path,
        script: &[Served],
        on_serve: &(dyn Fn(usize) + Sync),
        act: impl FnOnce() -> T,
    ) -> (T, Vec<Served>) {
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::atomic::{AtomicBool, Ordering};

        let commondir = entry.join("commondir");
        let whole = entry.join("commondir.whole");
        let next = entry.join("commondir.next");
        fs::write(&whole, "../..\n").expect("the whole commondir, made ready");
        make_fifo(&commondir).expect("the first FIFO");
        let stopped = AtomicBool::new(false);
        let serve = || -> std::io::Result<Vec<Served>> {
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
    fn release_commondir_readers(commondir: &Path, whole: &Path) {
        use std::os::unix::fs::OpenOptionsExt;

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

    #[cfg(target_os = "linux")]
    const WEDGED_TEAR_FIXTURE: Duration = Duration::from_secs(30);

    #[cfg(target_os = "linux")]
    const PRODUCTION_REGISTRY_DEADLINE: Duration = Duration::from_secs(10);

    #[cfg(target_os = "linux")]
    fn refusal_attempts(message: &str) -> usize {
        let (before, _) = message
            .split_once(" attempt(s)")
            .expect("a registry refusal names its attempts");
        before
            .rsplit(' ')
            .next()
            .and_then(|count| count.parse().ok())
            .expect("the attempt count before ` attempt(s)`")
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_snapshot_add_is_attempted_again_past_another_registrations_empty_commondir() {
        let fixture = SnapshotRepo::new("w924-add-past-a-tear");
        let entry = fixture.plant_another_registration("w924-other");
        let (added, served) =
            serving_commondir(&entry, &[Served::Torn], &|_| {}, || fixture.snapshot());
        assert_eq!(
            served,
            [Served::Torn],
            "the add's first attempt read the other registration's commondir empty"
        );
        let snapshot =
            added.unwrap_or_else(|error| panic!("the add met the tear and stopped: {error}"));
        let path = snapshot.path.clone();
        assert!(fixture.registered(&path), "the snapshot is registered");
        drop(snapshot);
        assert!(!fixture.registered(&path), "and its cleanup removed it");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_snapshots_removal_and_its_list_are_attempted_again_past_another_registrations_empty_commondir()
     {
        let fixture = SnapshotRepo::new("w924-cleanup-past-a-tear");
        let _deadline = crate::workspace_manager::RegistryDeadline::hold(
            &common_git_dir_of(&fixture.repo),
            PRODUCTION_REGISTRY_DEADLINE,
        );
        let snapshot = fixture.snapshot().expect("a snapshot");
        let (path, hooks, intent) = (
            snapshot.path.clone(),
            snapshot.hooks_path.clone(),
            snapshot.intent_path.clone(),
        );
        let entry = fixture.plant_another_registration("w924-other");
        let ((), served) = serving_commondir(
            &entry,
            &[Served::Torn, Served::Whole, Served::Whole, Served::Torn],
            &|_| {},
            || drop(snapshot),
        );
        assert_eq!(
            served,
            [Served::Torn, Served::Whole, Served::Whole, Served::Torn],
            "the first attempt's removal read the other registration's commondir empty and its \
             list read it whole; the next attempt's removal read it whole, and its list, after \
             that removal had passed, read it empty"
        );
        assert!(
            !fixture.registered(&path),
            "the removal was attempted again past the tear"
        );
        assert!(
            !path.exists() && !hooks.exists() && !intent.exists(),
            "and so was the list, so the cleanup ran to its end"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_empty_commondir_of_the_snapshots_own_registration_is_attempted_again_until_the_deadline_and_refused()
     {
        let fixture = SnapshotRepo::new("w924-own-tear");
        let snapshot = fixture.snapshot().expect("a snapshot");
        let own = fixture
            .repo
            .join(".git")
            .join("worktrees")
            .join(snapshot.path.file_name().expect("a snapshot's name"));
        let commondir = own.join("commondir");
        let whole = fs::read(&commondir).expect("its own commondir");
        fs::write(&commondir, "").expect("its own commondir, emptied");
        let common = common_git_dir_of(&fixture.repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let started = std::time::Instant::now();
        let cleaned = cleanup_gate_workspace(
            &snapshot.source_root,
            &snapshot.path,
            &snapshot.hooks_path,
            &snapshot.intent_path,
        );
        let elapsed = started.elapsed();
        fs::write(&commondir, whole).expect("its own commondir, restored");
        let message = registry_refusal(cleaned, "a cleanup over its own empty commondir");
        let named = format!(
            "the last failed with: git error: verifying gate-worktree reclamation failed: fatal: \
             failed to read {}: Success",
            SnapshotRepo::commondir_as_git_names_it(
                snapshot.path.file_name().expect("a snapshot's name")
            )
            .display()
        );
        assert!(
            message.ends_with(&named),
            "the refusal names its own registration's empty read as the last failure: {message}"
        );
        assert!(
            message.contains("kept this access from completing until its deadline (500ms)"),
            "its own registration is attempted again like any other, until the access's \
             nominal deadline: {message}"
        );
        let attempts = refusal_attempts(&message);
        assert!(attempts >= 2, "it was attempted again: {message}");
        assert_eq!(
            crate::workspace_manager::contended_attempts(&common) - before,
            attempts,
            "every failed attempt was answered `Attempt`: {message}"
        );
        assert!(
            elapsed >= Duration::from_millis(500),
            "it was waited on until the nominal deadline: {elapsed:?}"
        );
        let path = snapshot.path.clone();
        drop(snapshot);
        assert!(!fixture.registered(&path), "restored, it is reclaimed");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn another_registrations_commondir_git_cannot_read_is_attempted_again_until_the_deadline_and_refused()
     {
        let fixture = SnapshotRepo::new("w924-unreadable");
        let entry = fixture.plant_another_registration("w924-other");
        fs::create_dir(entry.join("commondir")).expect("a commondir Git cannot read");
        let common = common_git_dir_of(&fixture.repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let started = std::time::Instant::now();
        let added = fixture.snapshot().map(drop);
        let elapsed = started.elapsed();
        let message = registry_refusal(added, "an add over an unreadable commondir");
        let named = format!(
            "the last failed with: git error: git worktree add failed: fatal: failed to read {}: \
             Is a directory",
            SnapshotRepo::commondir_as_git_names_it(std::ffi::OsStr::new("w924-other")).display()
        );
        assert!(
            message.ends_with(&named),
            "the refusal names the add's own Git error as the last failure: {message}"
        );
        assert!(
            message.contains("kept this access from completing until its deadline (500ms)"),
            "a failure that is not an empty read is attempted again too, until the access's \
             nominal deadline: {message}"
        );
        let attempts = refusal_attempts(&message);
        assert!(attempts >= 2, "it was attempted again: {message}");
        assert!(
            crate::workspace_manager::contended_attempts(&common) - before >= attempts,
            "every failed attempt of the add was answered `Attempt`: {message}"
        );
        assert!(
            elapsed >= Duration::from_millis(500),
            "it was waited on until the nominal deadline: {elapsed:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn another_registrations_empty_commondir_that_outlasts_the_deadline_refuses_naming_the_adds_error()
     {
        let fixture = SnapshotRepo::new("w924-outlasting-tear");
        let entry = fixture.plant_another_registration("w924-other");
        let commondir = entry.join("commondir");
        fs::write(&commondir, "").expect("an empty commondir nobody writes");
        let commit = fixture
            .ws
            .git(&[
                "commit-tree",
                &fixture.tree_oid,
                "-p",
                &fixture.parent,
                "-m",
                "w924",
            ])
            .expect("a commit to add");
        let destination = fixture.store.join("w924-destination");
        let hooks = fixture.store.join("w924-hooks");
        fs::create_dir_all(&destination).expect("an empty destination");
        fs::create_dir_all(&hooks).expect("an empty hooks directory");
        let common = common_git_dir_of(&fixture.repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let (sender, receiver) = std::sync::mpsc::channel();
        let ended = std::thread::scope(|scope| {
            scope.spawn(|| {
                let started = std::time::Instant::now();
                let added = fixture
                    .ws
                    .add_gate_worktree(&destination, &hooks, commit.trim());
                let _ = sender.send((added, started.elapsed()));
            });
            let ended = receiver.recv_timeout(WEDGED_TEAR_FIXTURE);
            if ended.is_err() {
                fs::write(&commondir, "../..\n").expect("the tear ended, so the add can stop");
            }
            ended
        });
        let (added, elapsed) = ended.unwrap_or_else(|_| {
            panic!("the add was still attempting {WEDGED_TEAR_FIXTURE:?} after it began")
        });
        let message = registry_refusal(added, "an add over a tear nobody ends");
        let named = format!(
            "the last failed with: git error: git worktree add failed: fatal: failed to read {}: \
             Success",
            SnapshotRepo::commondir_as_git_names_it(std::ffi::OsStr::new("w924-other")).display()
        );
        assert!(
            message.ends_with(&named),
            "the refusal names the add's own Git error as the last failure: {message}"
        );
        assert!(
            message.contains("kept this access from completing until its deadline (500ms)"),
            "the refusal is the access's, past its nominal deadline: {message}"
        );
        let attempts = refusal_attempts(&message);
        assert!(attempts >= 2, "it was attempted again: {message}");
        assert_eq!(
            crate::workspace_manager::contended_attempts(&common) - before,
            attempts,
            "every failed attempt was answered `Attempt`, the last included: {message}"
        );
        assert!(
            elapsed >= Duration::from_millis(500),
            "it was attempted again until its nominal deadline: {elapsed:?}"
        );
        assert!(
            fs::read_dir(&destination).is_ok_and(|mut entries| entries.next().is_none()),
            "and the destination is an empty directory, never taken"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_destination_no_longer_empty_refuses_at_once_naming_the_adds_first_error() {
        let fixture = SnapshotRepo::new("w924-touched-destination");
        let entry = fixture.plant_another_registration("w924-other");
        let worktrees = fixture.store.join("worktrees");
        let touch = |_: usize| {
            for destination in fs::read_dir(&worktrees).expect("the store's worktrees") {
                let destination = destination.expect("a destination").path();
                fs::write(destination.join("w924-planted"), "not the add's\n")
                    .expect("a file in the add's destination");
            }
        };
        let common = common_git_dir_of(&fixture.repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let (added, served) = serving_commondir(&entry, &[Served::Torn], &touch, || {
            fixture.snapshot().map(drop)
        });
        assert_eq!(served, [Served::Torn], "the add read the tear once");
        let message = registry_refusal(added, "an add whose destination was touched");
        let named = format!(
            "the last attempt failed with: git error: git worktree add failed: fatal: failed to \
             read {}: Success",
            SnapshotRepo::commondir_as_git_names_it(std::ffi::OsStr::new("w924-other")).display()
        );
        assert!(
            message.ends_with(&named),
            "the add's first failure, named as it was: {message}"
        );
        assert!(
            message.contains("stopped after 1 attempt(s)") && message.contains("is not empty"),
            "a destination Git may have taken refuses at once, at the add's veto: {message}"
        );
        assert_eq!(
            crate::workspace_manager::contended_attempts(&common),
            before,
            "with no further attempt: {message}"
        );
    }

    #[cfg(target_os = "linux")]
    fn serving_commondir_under_containment(
        fixture: &SnapshotRepo,
        entry: &Path,
        script: &[Served],
        on_serve: &(dyn Fn(usize) + Sync),
    ) -> (
        std::thread::Result<Vec<Served>>,
        Option<Result<(), String>>,
        bool,
    ) {
        let (ended, wait) = std::sync::mpsc::channel();
        let mut added = None;
        std::thread::scope(|scope| {
            let containment = scope.spawn(move || {
                let wedged = wait.recv_timeout(WEDGED_TEAR_FIXTURE)
                    == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
                if wedged {
                    use std::os::unix::fs::OpenOptionsExt;

                    let commondir = entry.join("commondir");
                    let reader = OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&commondir);
                    let writer = OpenOptions::new()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&commondir);
                    let _ = fs::rename(entry.join("commondir.whole"), &commondir);
                    drop((writer, reader));
                }
                wedged
            });
            let served = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                serving_commondir(entry, script, on_serve, || {
                    added = Some(
                        fixture
                            .snapshot()
                            .map(drop)
                            .map_err(|error| error.to_string()),
                    );
                })
                .1
            }));
            let _ = ended.send(());
            let contained = containment
                .join()
                .unwrap_or_else(|panicked| std::panic::resume_unwind(panicked));
            (served, added, contained)
        })
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_commondir_server_that_panics_releases_its_reader_and_its_panic_reaches_the_caller() {
        let fixture = SnapshotRepo::new("w924-server-panics");
        let entry = fixture.plant_another_registration("w924-other");
        let (served, added, contained) =
            serving_commondir_under_containment(&fixture, &entry, &[Served::Torn], &|_| {
                panic!("w924: the commondir's server failed")
            });
        assert!(
            !contained,
            "the server's unwinding left the add's next Git waiting on its FIFO, until the \
             witness's containment released it"
        );
        let panicked = match served {
            Ok(served) => panic!("a server that panicked returned {served:?}"),
            Err(panicked) => panicked,
        };
        assert_eq!(
            panicked.downcast_ref::<&str>(),
            Some(&"w924: the commondir's server failed"),
            "the server's own panic reached the caller"
        );
        assert_eq!(
            added,
            Some(Ok(())),
            "the add read the tear, and then the whole commondir the release put in place"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_commondir_server_that_fails_releases_its_reader_and_its_error_reaches_the_caller() {
        let fixture = SnapshotRepo::new("w924-server-fails");
        let entry = fixture.plant_another_registration("w924-other");
        let (served, added, contained) = serving_commondir_under_containment(
            &fixture,
            &entry,
            &[Served::Torn, Served::Whole],
            &|_| {
                fs::write(entry.join("commondir.next"), "")
                    .expect("a file where the next FIFO would go");
            },
        );
        assert!(
            !contained,
            "the server's failure left the add's next Git waiting on its FIFO, until the \
             witness's containment released it"
        );
        let panicked = match served {
            Ok(served) => panic!("a server that failed returned {served:?}"),
            Err(panicked) => panicked,
        };
        let message = panicked
            .downcast_ref::<String>()
            .map(String::as_str)
            .unwrap_or_default();
        assert!(
            message.starts_with("the commondir's server: ") && message.contains("mkfifo"),
            "the server's own error reached the caller: {message:?}"
        );
        assert_eq!(
            added,
            Some(Ok(())),
            "the add read the tear, and then the whole commondir the release put in place"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_commondir_server_that_serves_its_script_ends_without_the_containment() {
        let fixture = SnapshotRepo::new("w924-server-serves");
        let entry = fixture.plant_another_registration("w924-other");
        let (served, added, contained) =
            serving_commondir_under_containment(&fixture, &entry, &[Served::Torn], &|_| {});
        assert!(
            !contained,
            "a server that serves its script needs no release"
        );
        assert_eq!(served.ok(), Some(vec![Served::Torn]), "it served the tear");
        assert_eq!(added, Some(Ok(())), "and the add went on past it");
    }

    fn common_git_dir_of(repo: &Path) -> PathBuf {
        let common = String::from_utf8(run_git(
            repo,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        ))
        .expect("a common git dir this test names is UTF-8");
        fs::canonicalize(common.trim()).expect("the canonical common git dir")
    }

    fn as_git_writes_it(path: &Path) -> Vec<u8> {
        GitdirRule::native().spelling(path.as_os_str().as_encoded_bytes())
    }

    fn plant_a_torn_registration(repo: &Path, name: &str) -> PathBuf {
        let admin = common_git_dir_of(repo).join("worktrees").join(name);
        fs::create_dir_all(&admin).expect("the foreign registration's directory");
        let checkout = repo.with_file_name(format!("{name}-checkout")).join(".git");
        let mut gitdir = as_git_writes_it(&checkout);
        gitdir.push(b'\n');
        fs::write(admin.join("gitdir"), gitdir).expect("its gitdir");
        fs::write(admin.join("commondir"), b"").expect("its commondir, opened and not yet written");
        admin
    }

    fn finish_the_registration(admin: &Path, head: &str) {
        fs::write(admin.join("HEAD"), format!("{head}\n")).expect("the writer writes HEAD");
        fs::write(admin.join("commondir"), "../..\n").expect("and then commondir");
    }

    struct OnceContended<T> {
        done: std::sync::Arc<std::sync::atomic::AtomicBool>,
        writer: std::thread::JoinHandle<Option<(usize, T)>>,
    }

    impl<T: Send + 'static> OnceContended<T> {
        fn spawn(common: PathBuf, finish: impl FnOnce() -> T + Send + 'static) -> Self {
            let before = crate::workspace_manager::contended_attempts(&common);
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let stop = std::sync::Arc::clone(&done);
            let writer = std::thread::spawn(move || {
                let watchdog = std::time::Instant::now() + Duration::from_secs(60);
                while std::time::Instant::now() < watchdog
                    && !stop.load(std::sync::atomic::Ordering::SeqCst)
                {
                    let now = crate::workspace_manager::contended_attempts(&common);
                    if now > before {
                        return Some((now - before, finish()));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                None
            });
            Self { done, writer }
        }

        fn join(self) -> Option<(usize, T)> {
            self.done.store(true, std::sync::atomic::Ordering::SeqCst);
            self.writer.join().expect("the writer thread")
        }
    }

    fn snapshot_store(tree: &crate::rundir::scratch_tree::ScratchTree) -> PathBuf {
        let store = tree.path().join("gate-store");
        fs::create_dir(&store).expect("a private snapshot store");
        store
    }

    fn entries_of(directory: &Path) -> Vec<PathBuf> {
        match fs::read_dir(directory) {
            Ok(entries) => entries
                .map(|entry| entry.expect("a store entry").path())
                .collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("listing {}: {error}", directory.display()),
        }
    }

    fn registry_refusal<T>(result: Result<T, UpstrokeError>, what: &str) -> String {
        match result {
            Err(UpstrokeError::RegistryRefused { message }) => message,
            Err(other) => panic!("{what}: a registry refusal, never {other:?}"),
            Ok(_) => panic!("{what}: a registry refusal, not success"),
        }
    }

    #[test]
    fn a_snapshot_add_beside_a_tear_its_writer_finishes_is_attempted_past() {
        let (tree, repo) = temp_repo("legacy-add-tear");
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let candidate = ws.staged_tree_oid().expect("tree");
        let store = snapshot_store(&tree);
        let admin = plant_a_torn_registration(&repo, "foreign-add");
        let destinations = store.join("worktrees");
        let writer = OnceContended::spawn(common_git_dir_of(&repo), {
            let (admin, head) = (admin.clone(), parent.clone());
            move || {
                let seen: Vec<(String, bool)> = entries_of(&destinations)
                    .into_iter()
                    .map(|path| {
                        let empty =
                            fs::read_dir(&path).is_ok_and(|mut entries| entries.next().is_none());
                        (path.to_string_lossy().into_owned(), empty)
                    })
                    .collect();
                finish_the_registration(&admin, &head);
                seen
            }
        });
        let result = ws.gate_snapshot_for_candidate_in_store(&parent, &candidate, &store);
        let finished = writer.join();
        let snapshot = result.expect("the add is attempted past a tear its writer finished");
        assert!(
            snapshot.workspace().root().join("README.md").is_file(),
            "the snapshot holds the candidate"
        );
        let (contended, seen) = finished.expect("the add failed on the tear at least once");
        assert!(contended >= 1, "{contended}");
        assert_eq!(seen.len(), 1, "one snapshot destination: {seen:?}");
        assert!(
            seen.iter().all(|(_, empty)| *empty),
            "after the failed attempt the destination is still the empty directory the \
             snapshot made: {seen:?}"
        );
    }

    #[test]
    fn a_snapshot_add_beside_a_tear_that_stays_refuses_as_the_registrys_and_leaves_its_intent() {
        let (tree, repo) = temp_repo("legacy-add-static");
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let candidate = ws.staged_tree_oid().expect("tree");
        let store = snapshot_store(&tree);
        let admin = plant_a_torn_registration(&repo, "foreign-static");
        let common = common_git_dir_of(&repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let message = registry_refusal(
            ws.gate_snapshot_for_candidate_in_store(&parent, &candidate, &store),
            "an add beside a tear that stays",
        );
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the add was attempted again"
        );
        assert!(
            message.contains(&common.join("worktrees").display().to_string())
                && message.contains("deadline"),
            "the refusal names the store and its deadline: {message}"
        );
        assert_eq!(
            entries_of(&store.join("intents")).len(),
            1,
            "the snapshot's intent stays for the reclaim"
        );
        fs::remove_dir_all(&admin).expect("the operator removes the torn registration");
        assert_eq!(
            ws.reclaim_gate_workspaces(&store)
                .expect("the reclaim takes the refused snapshot once the store is whole"),
            1
        );
        assert!(entries_of(&store.join("intents")).is_empty());
    }

    fn run_git_with_input(repo: &Path, args: &[&str], input: &[u8]) -> String {
        let mut child = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run git");
        child
            .stdin
            .take()
            .expect("git's stdin")
            .write_all(input)
            .expect("write git's input");
        let output = child.wait_with_output().expect("wait for git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("git's output is UTF-8")
            .trim()
            .to_owned()
    }

    fn a_tree_no_checkout_can_make(repo: &Path, shape: &str) -> String {
        let blob = run_git_with_input(repo, &["hash-object", "-w", "--stdin"], b"x\n");
        if shape == "name-too-long" {
            return run_git_with_input(
                repo,
                &["mktree"],
                format!("100644 blob {blob}\t{}\n", "n".repeat(300)).as_bytes(),
            );
        }
        let file = run_git_with_input(
            repo,
            &["mktree"],
            format!("100644 blob {blob}\tfile.txt\n").as_bytes(),
        );
        let entry = run_git_with_input(
            repo,
            &["mktree"],
            format!("040000 tree {file}\tfake-entry\n").as_bytes(),
        );
        let store = run_git_with_input(
            repo,
            &["mktree"],
            format!("040000 tree {entry}\tworktrees\n").as_bytes(),
        );
        run_git_with_input(
            repo,
            &["mktree"],
            format!("040000 tree {store}\t.git\n100644 blob {blob}\tREADME.md\n").as_bytes(),
        )
    }

    #[test]
    fn a_snapshot_whose_checkout_cannot_be_made_refuses_after_one_attempt_and_leaves_nothing() {
        for shape in ["git-path", "name-too-long"] {
            if shape == "name-too-long" && !cfg!(unix) {
                continue;
            }
            let (tree, repo) = temp_repo("legacy-add-cannot");
            let ws = Workspace::open(&repo).expect("open");
            let parent = ws.head_sha_full().expect("parent");
            let candidate = a_tree_no_checkout_can_make(&repo, shape);
            let store = snapshot_store(&tree);
            let common = common_git_dir_of(&repo);
            let before = crate::workspace_manager::contended_attempts(&common);
            let message = registry_refusal(
                ws.gate_snapshot_for_candidate_in_store(&parent, &candidate, &store),
                shape,
            );
            assert_eq!(
                crate::workspace_manager::contended_attempts(&common),
                before,
                "{shape}: one attempt, never attempted again"
            );
            assert!(
                message.contains("1 attempt(s)") && message.contains("is gone"),
                "{shape}: refused at once, because Git's junk removal took the destination: \
                 {message}"
            );
            assert!(
                entries_of(&store.join("worktrees")).is_empty(),
                "{shape}: nothing is left at the destination"
            );
            assert!(
                !String::from_utf8_lossy(&run_git(&repo, &["worktree", "list", "--porcelain"]))
                    .contains("upstroke-gates-"),
                "{shape}: and nothing stays registered"
            );
        }
    }

    #[test]
    fn a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration() {
        let (tree, repo) = temp_repo("legacy-remove-tear");
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let candidate = ws.staged_tree_oid().expect("tree");
        let store = snapshot_store(&tree);
        let snapshot = ws
            .gate_snapshot_for_candidate_in_store(&parent, &candidate, &store)
            .expect("a gate snapshot");
        let root = snapshot.workspace().root().to_path_buf();
        let (path, intent) = (snapshot.path.clone(), snapshot.intent_path.clone());
        let admin = plant_a_torn_registration(&repo, "foreign-remove");
        let common = common_git_dir_of(&repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let writer = OnceContended::spawn(common_git_dir_of(&repo), {
            let (admin, head) = (admin.clone(), parent.clone());
            move || finish_the_registration(&admin, &head)
        });
        drop(snapshot);
        let finished = writer.join();
        let report = format!(
            "the cleanup held {}; intent exists: {}; attempts failed: {}; counted by the \
             writer: {:?}",
            path.display(),
            intent.exists(),
            crate::workspace_manager::contended_attempts(&common) - before,
            finished.map(|(count, ())| count)
        );
        assert!(
            finished.is_some(),
            "the removal failed on the tear at least once: {report}"
        );
        assert!(!root.exists(), "the snapshot's directory is gone: {report}");
        let listed = String::from_utf8_lossy(&run_git(&repo, &["worktree", "list", "--porcelain"]))
            .into_owned();
        let found = listed
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .any(|field| git_path_field_matches(field.as_bytes(), &path));
        assert!(
            !listed.contains("upstroke-gates-"),
            "the snapshot's registration is gone: {report}; the cleanup's comparison finds \
             it listed: {found}: {listed}"
        );
        assert!(
            entries_of(&store.join("intents")).is_empty(),
            "and so is its intent"
        );
    }

    #[test]
    fn a_failed_removal_in_a_store_git_spells_otherwise_is_not_counted_as_reclaimed() {
        let (tree, repo) = temp_repo("legacy-remove-spelling");
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let candidate = ws.staged_tree_oid().expect("tree");
        let directory = snapshot_store(&tree);
        #[cfg(unix)]
        let store = {
            let link = tree.path().join("gate-store-link");
            std::os::unix::fs::symlink(&directory, &link).expect("a link to the store");
            link
        };
        #[cfg(windows)]
        let store = directory.join("..").join("gate-store");
        assert_ne!(
            strip_verbatim(fs::canonicalize(&store).expect("the store resolves")),
            store,
            "the store resolves to another spelling than the one the cleanup holds"
        );

        let never_added = PendingGateWorkspace::create_in_store(&repo, &store)
            .expect("a snapshot destination never registered");
        assert_eq!(
            ws.reclaim_gate_workspaces(&store)
                .expect("a destination never registered is reclaimed"),
            1
        );
        assert!(
            entries_of(&store.join("intents")).is_empty(),
            "the reclaim takes the intent of a destination never registered"
        );
        drop(never_added);

        let snapshot = ws
            .gate_snapshot_for_candidate_in_store(&parent, &candidate, &store)
            .expect("a gate snapshot");
        let name = snapshot.path.file_name().expect("the snapshot's name");
        let named = |field: &[u8]| {
            field
                .rsplit(|byte| std::path::is_separator(char::from(*byte)))
                .next()
                .is_some_and(|last| last == name.as_encoded_bytes())
        };
        let worktree = |verb: &str| {
            let output = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["worktree", verb])
                .arg(snapshot.path.as_os_str())
                .output()
                .expect("run git");
            assert!(
                output.status.success(),
                "git worktree {verb}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        worktree("lock");
        let message = registry_refusal(
            ws.reclaim_gate_workspaces(&store),
            "a reclaim while Git keeps the registration",
        );
        assert!(
            message.contains("could not reclaim registered gate worktree"),
            "the list finds the registration the removal left: {message}"
        );
        assert!(
            snapshot.path.exists(),
            "the snapshot's directory stays: {message}"
        );
        assert!(
            snapshot.intent_path.exists(),
            "and so does its intent: {message}"
        );
        let listing = run_git(&repo, &["worktree", "list", "--porcelain", "-z"]);
        let fields = listing
            .split(|byte| *byte == 0)
            .filter_map(|field| field.strip_prefix(b"worktree "))
            .filter(|field| named(field))
            .collect::<Vec<_>>();
        let listed = String::from_utf8_lossy(&listing);
        assert_eq!(fields.len(), 1, "Git lists the snapshot once: {listed}");
        assert!(
            fields
                .iter()
                .all(|field| !git_path_field_spells(field, &snapshot.path)),
            "under another spelling than the one the cleanup holds: {listed}"
        );

        worktree("unlock");
        assert_eq!(
            ws.reclaim_gate_workspaces(&store)
                .expect("the reclaim takes the snapshot once Git lets it go"),
            1
        );
        let listing = run_git(&repo, &["worktree", "list", "--porcelain", "-z"]);
        assert!(
            !listing
                .split(|byte| *byte == 0)
                .filter_map(|field| field.strip_prefix(b"worktree "))
                .any(named),
            "the snapshot's registration is gone: {}",
            String::from_utf8_lossy(&listing)
        );
        assert!(!snapshot.path.exists(), "the snapshot's directory is gone");
        assert!(
            entries_of(&store.join("intents")).is_empty(),
            "and so is its intent"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_removal_behind_a_link_git_cannot_search_is_not_counted_as_reclaimed() {
        use std::os::unix::fs::PermissionsExt as _;

        struct RestoreSearch<'a>(&'a Path);

        impl Drop for RestoreSearch<'_> {
            fn drop(&mut self) {
                match fs::set_permissions(self.0, fs::Permissions::from_mode(0o700)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => panic!("restore search on {}: {error}", self.0.display()),
                }
            }
        }

        let (tree, repo) = temp_repo("legacy-remove-unsearchable");
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let candidate = ws.staged_tree_oid().expect("tree");
        let store = snapshot_store(&tree);
        let hidden = tree.path().join("hidden");
        let target = hidden.join("worktrees");
        fs::create_dir_all(&target).expect("the link's target");
        std::os::unix::fs::symlink(&target, store.join("worktrees"))
            .expect("the store's worktrees, a link into hidden");
        let snapshot = ws
            .gate_snapshot_for_candidate_in_store(&parent, &candidate, &store)
            .expect("a gate snapshot");
        let name = snapshot.path.file_name().expect("the snapshot's name");
        let listed = || {
            run_git(&repo, &["worktree", "list", "--porcelain", "-z"])
                .split(|byte| *byte == 0)
                .filter_map(|field| field.strip_prefix(b"worktree "))
                .any(|field| {
                    field
                        .rsplit(|byte| std::path::is_separator(char::from(*byte)))
                        .next()
                        .is_some_and(|last| last == name.as_encoded_bytes())
                })
        };

        {
            let _restore = RestoreSearch(&hidden);
            fs::set_permissions(&hidden, fs::Permissions::from_mode(0o600))
                .expect("search on hidden removed");
            assert!(
                fs::symlink_metadata(&snapshot.path).is_err(),
                "prerequisite not met: the mode bit did not bind (running as root or with \
                 CAP_DAC_OVERRIDE); this test needs an unprivileged user"
            );
            registry_refusal(
                ws.reclaim_gate_workspaces(&store),
                "a reclaim while Git cannot search the link's target",
            );
        }
        assert!(snapshot.intent_path.exists(), "the snapshot's intent stays");
        assert!(snapshot.path.exists(), "and so does its directory");
        assert!(listed(), "and Git still lists the snapshot");

        assert_eq!(
            ws.reclaim_gate_workspaces(&store)
                .expect("the reclaim takes the snapshot once Git can search again"),
            1
        );
        assert!(!listed(), "the snapshot's registration is gone");
        assert!(!snapshot.path.exists(), "the snapshot's directory is gone");
        assert!(
            entries_of(&store.join("intents")).is_empty(),
            "and so is its intent"
        );
    }

    #[test]
    fn the_cleanups_comparison_finds_a_snapshot_by_its_name() {
        let held = Path::new("held/upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3");
        for (field, registers, what) in [
            (
                "real/upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3",
                true,
                "the name under another directory",
            ),
            (
                "held/upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3-2",
                false,
                "a longer last component",
            ),
            (
                "held/x-upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3",
                false,
                "the name as the suffix of a longer one",
            ),
            (
                "upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3/repo",
                false,
                "the name as a directory on the way",
            ),
            (
                "upstroke-gates-temp/repo",
                false,
                "`upstroke-gates-` in a parent only",
            ),
        ] {
            assert_eq!(
                git_path_field_matches(field.as_bytes(), held),
                registers,
                "{what}: {field}"
            );
        }

        let whole = Path::new("held/..");
        assert!(
            git_path_field_matches(b"held/..", whole),
            "a path with no last component is compared whole"
        );
        assert!(
            !git_path_field_matches(b"elsewhere/..", whole),
            "and not by the field's last component"
        );
    }

    #[test]
    fn a_branch_switch_beside_a_tear_its_writer_finishes_switches() {
        let (_tree, repo) = temp_repo("legacy-switch-tear");
        let head = String::from_utf8(run_git(&repo, &["rev-parse", "HEAD"]))
            .expect("an object id is ASCII")
            .trim()
            .to_owned();
        let other = String::from_utf8(run_git(
            &repo,
            &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "other"],
        ))
        .expect("an object id is ASCII")
        .trim()
        .to_owned();
        run_git(&repo, &["branch", "other", &other]);
        let ws = Workspace::open(&repo).expect("open");
        let admin = plant_a_torn_registration(&repo, "foreign-switch");
        let common = common_git_dir_of(&repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let refused = registry_refusal(
            ws.switch_branch("other"),
            "a switch beside a tear that stays",
        );
        assert!(
            crate::workspace_manager::contended_attempts(&common) > before,
            "the switch failed on the tear and was attempted again: {refused}"
        );
        let branch = String::from_utf8_lossy(&run_git(&repo, &["symbolic-ref", "HEAD"]))
            .trim()
            .to_owned();
        let status =
            String::from_utf8_lossy(&run_git(&repo, &["status", "--porcelain"])).into_owned();
        assert_eq!(
            (branch.as_str(), status.as_str()),
            ("refs/heads/main", ""),
            "a failed attempt changed neither HEAD nor the checkout"
        );
        let writer = OnceContended::spawn(common, move || finish_the_registration(&admin, &head));
        let switched = ws.switch_branch("other");
        let finished = writer.join();
        switched.expect("the switch is attempted past a tear its writer finished");
        let (_, ()) = finished.expect("the switch failed on the tear at least once");
        assert_eq!(ws.current_branch().expect("the branch"), "other");
    }

    #[test]
    fn every_git_child_of_this_module_runs_with_automatic_maintenance_off() {
        let (_tree, repo) = temp_repo("legacy-maintenance");
        for (key, configured) in [
            ("maintenance.auto", "true"),
            ("gc.auto", "6700"),
            ("gc.autoDetach", "true"),
            ("maintenance.autoDetach", "true"),
        ] {
            run_git(&repo, &["config", key, configured]);
        }
        let ws = Workspace::open(&repo).expect("open");
        let seen: Vec<(&str, String)> = [
            "maintenance.auto",
            "gc.auto",
            "gc.autoDetach",
            "maintenance.autoDetach",
        ]
        .into_iter()
        .map(|key| {
            (
                key,
                ws.git(&["config", "--get", key])
                    .expect("the setting reads")
                    .trim()
                    .to_owned(),
            )
        })
        .collect();
        assert_eq!(
            seen,
            [
                ("maintenance.auto", "false".to_owned()),
                ("gc.auto", "0".to_owned()),
                ("gc.autoDetach", "false".to_owned()),
                ("maintenance.autoDetach", "false".to_owned()),
            ],
            "a command-line setting outranks the repository's"
        );
    }

    #[test]
    fn the_snapshot_add_veto_attempts_again_only_over_an_empty_destination_it_can_remove() {
        let (tree, _repo) = temp_repo("legacy-add-veto");
        let destination = |tag: &str| tree.path().join(format!("dest-{tag}"));

        let empty = destination("empty");
        fs::create_dir(&empty).expect("an empty destination");
        assert_eq!(legacy_add_veto(&empty), Again::Attempt);
        assert!(
            fs::read_dir(&empty).is_ok_and(|mut entries| entries.next().is_none()),
            "the destination is an empty directory again"
        );

        let gone = destination("gone");
        assert!(
            matches!(legacy_add_veto(&gone), Again::Undecidable { why } if why.contains("is gone")),
            "a destination Git's junk removal took"
        );
        assert!(!gone.exists(), "and nothing is made there");

        let stray = destination("stray");
        fs::create_dir(&stray).expect("a destination");
        fs::write(stray.join("stray.txt"), "stray\n").expect("a file in it");
        assert!(matches!(
            legacy_add_veto(&stray),
            Again::Undecidable { why } if why.contains("is not empty")
        ));
        assert!(
            stray.join("stray.txt").is_file(),
            "and nothing in it is touched"
        );

        let file = destination("file");
        fs::write(&file, "a file where the destination was\n").expect("a file");
        assert!(matches!(
            legacy_add_veto(&file),
            Again::Undecidable { why } if why.contains("is not a directory")
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let target = destination("target");
            fs::create_dir(&target).expect("an empty directory");
            let link = destination("link");
            std::os::unix::fs::symlink(&target, &link).expect("a link to it");
            assert!(matches!(
                legacy_add_veto(&link),
                Again::Undecidable { why } if why.contains("is not a directory")
            ));
            assert!(target.is_dir(), "the link's target is untouched");

            let parent = destination("read-only-parent");
            fs::create_dir(&parent).expect("a parent");
            let pinned = parent.join("dest");
            fs::create_dir(&pinned).expect("an empty destination");
            fs::set_permissions(&parent, fs::Permissions::from_mode(0o555))
                .expect("a parent nothing can write");
            let probe = fs::create_dir(parent.join("probe"));
            let answer = legacy_add_veto(&pinned);
            let still_there = pinned.is_dir();
            fs::set_permissions(&parent, fs::Permissions::from_mode(0o755))
                .expect("writable again");
            assert!(
                probe.is_err(),
                "prerequisite not met: the mode bit did not bind (root, or CAP_DAC_OVERRIDE)"
            );
            assert!(
                matches!(&answer, Again::Undecidable { why } if why.contains("cannot remove")),
                "an empty destination this access cannot remove: {answer:?}"
            );
            assert!(still_there, "and it stays where it is");
        }
    }

    #[test]
    fn a_kept_pin_is_written_whatever_head_is_and_a_publication_pin_is_not() {
        for shape in [
            "moved",
            "detached",
            "other-branch",
            "branch-deleted",
            "branch-symbolic",
        ] {
            let (_tree, repo) = temp_repo(&format!("k1-{shape}"));
            run_git(&repo, &["switch", "-q", "-c", "upstroke/run-k1"]);
            fs::write(repo.join("agent-output.txt"), "paid output\n").expect("an output");
            let workspace = Workspace::open(&repo).expect("the workspace");
            let candidate = workspace.capture_candidate().expect("a capture");
            let parent = candidate.parent_oid.clone();
            let branch_ref = candidate.branch_ref.clone();
            match shape {
                "moved" => {
                    let moved = String::from_utf8(run_git(
                        &repo,
                        &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "moved"],
                    ))
                    .expect("an object id");
                    run_git(&repo, &["update-ref", &branch_ref, moved.trim()]);
                }
                "detached" => {
                    run_git(&repo, &["checkout", "-q", "--detach"]);
                }
                "other-branch" => {
                    run_git(&repo, &["switch", "-q", "-c", "other"]);
                }
                "branch-deleted" => {
                    run_git(&repo, &["update-ref", "-d", &branch_ref]);
                }
                _ => {
                    run_git(&repo, &["branch", "-q", "victim", &parent]);
                    run_git(&repo, &["symbolic-ref", &branch_ref, "refs/heads/victim"]);
                }
            }
            let kept = workspace
                .prepare_commit_from_candidate(
                    &branch_ref,
                    &parent,
                    &candidate.tree_oid,
                    "[upstroke] kept: t1 attempt 1",
                    "refs/upstroke/prepared/k1/0-1-kept",
                )
                .unwrap_or_else(|error| panic!("{shape}: the kept pin is written: {error:?}"));
            assert_eq!(kept.parent_sha, parent, "{shape}: on the captured parent");
            assert_eq!(
                kept.tree_sha, candidate.tree_oid,
                "{shape}: with the captured tree"
            );
            let published = workspace.prepare_commit_from_candidate(
                &branch_ref,
                &parent,
                &candidate.tree_oid,
                "[upstroke] t1: Implement the widget",
                "refs/upstroke/prepared/k1/0-1",
            );
            assert!(published.is_err(), "{shape}: a publication pin is refused");
        }
    }

    fn kept_copy_files(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let mut bundles = Vec::new();
        let mut partials = Vec::new();
        for entry in fs::read_dir(dir).expect("read kept copies dir") {
            let path = entry.expect("dir entry").path();
            match path.extension().and_then(|ext| ext.to_str()) {
                Some("bundle") => bundles.push(path),
                Some("partial") => partials.push(path),
                _ => {}
            }
        }
        bundles.sort();
        partials.sort();
        (bundles, partials)
    }

    #[test]
    fn write_copy_refuses_file_barrier_failure_before_rename_and_keeps_checkout() {
        let (_tree, repo) = temp_repo("copy-barrier-file-half");
        run_git(&repo, &["switch", "-q", "-c", "upstroke/run-cb1"]);
        let workspace = Workspace::open(&repo).expect("the workspace");
        workspace.ensure_run_exclusions().expect("exclusions");
        let copies_dir = repo.join(".upstroke").join("runs").join("cb1");
        fs::create_dir_all(&copies_dir).expect("copies dir");
        let output = repo.join("agent-output.txt");
        fs::write(&output, "paid output\n").expect("uncommitted output");

        let head = workspace.head_sha_full().expect("head");
        let pin = KeptPin {
            branch_ref: "refs/heads/upstroke/run-cb1",
            message: "[upstroke] kept: t1 attempt 1",
            pin_ref: "refs/upstroke/prepared/cb1/0-1-kept",
        };
        let copies = KeptCopies {
            directory: &copies_dir,
            stem: "kept-0-1",
        };

        let fault = crate::util::fail_file_barriers_within(&copies_dir);
        let error = workspace
            .discard_into_kept_pin(&pin, &head, &copies)
            .err()
            .expect("file barrier failure must refuse the kept copy and discard");
        drop(fault);

        match error {
            UpstrokeError::Io { path, source } => {
                assert_eq!(path.parent(), Some(copies_dir.as_path()));
                assert_eq!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("partial"),
                    "the file barrier must run on the .partial path before rename: {}",
                    path.display()
                );
                assert!(
                    source.to_string().contains("injected barrier fault"),
                    "unexpected io error: {source}"
                );
            }
            other => panic!("expected UpstrokeError::Io on .partial barrier, got {other:?}"),
        }

        let (bundles, partials) = kept_copy_files(&copies_dir);
        assert!(
            bundles.is_empty(),
            "rename must not publish a .bundle when the file barrier fails: {bundles:?}"
        );
        assert!(
            partials.is_empty(),
            "copy_pin must clean up .partial after a file barrier failure: {partials:?}"
        );
        assert_eq!(
            fs::read_to_string(&output).expect("uncommitted output kept"),
            "paid output\n",
            "checkout must stay untouched when the file barrier fails"
        );
        assert!(
            workspace
                .prepared_pin_target(pin.pin_ref)
                .expect("read pin")
                .is_some(),
            "the kept pin ref must exist before copy_pin runs"
        );

        let discard = workspace
            .discard_into_kept_pin(&pin, &head, &copies)
            .expect("retry without barrier fault succeeds");
        let copy = discard.copy.expect("published copy path");
        assert!(copy.is_file(), "published bundle must exist on disk");
        let (bundles, partials) = kept_copy_files(&copies_dir);
        assert_eq!(bundles, vec![copy]);
        assert!(partials.is_empty());
        assert!(
            !output.exists(),
            "checkout must be discarded once both barrier halves succeed"
        );
    }

    #[test]
    fn write_copy_refuses_exact_partial_file_barrier_failure_before_rename() {
        let (_tree, repo) = temp_repo("copy-barrier-exact-partial");
        run_git(&repo, &["switch", "-q", "-c", "upstroke/run-cb0"]);
        let workspace = Workspace::open(&repo).expect("the workspace");
        workspace.ensure_run_exclusions().expect("exclusions");
        let copies_dir = repo.join(".upstroke").join("runs").join("cb0");
        fs::create_dir_all(&copies_dir).expect("copies dir");
        fs::write(repo.join("agent-output.txt"), "paid output\n").expect("uncommitted output");
        let candidate = workspace.capture_candidate().expect("capture");
        let pin_ref = "refs/upstroke/prepared/cb0/0-1-kept";
        let kept = workspace
            .prepare_commit_from_candidate(
                &candidate.branch_ref,
                &candidate.parent_oid,
                &candidate.tree_oid,
                "[upstroke] kept: t1 attempt 1",
                pin_ref,
            )
            .expect("kept pin");

        let partial = copies_dir.join("kept-0-1-exact.partial");
        let copy = copies_dir.join("kept-0-1-exact.bundle");
        let fault = crate::util::fail_barriers_at(&partial);
        let error = workspace
            .write_copy(
                &partial,
                &copy,
                pin_ref,
                &candidate.parent_oid,
                &kept.commit_sha,
            )
            .expect_err("exact partial barrier fault must refuse write_copy");
        drop(fault);

        match error {
            UpstrokeError::Io { path, source } => {
                assert_eq!(
                    path, partial,
                    "file barrier must target the exact partial path"
                );
                assert!(
                    source.to_string().contains("injected barrier fault"),
                    "unexpected io error: {source}"
                );
            }
            other => panic!("expected UpstrokeError::Io on exact partial path, got {other:?}"),
        }
        assert!(
            partial.is_file(),
            "write_copy must leave .partial in place when the file barrier fails before rename"
        );
        assert!(
            !copy.exists(),
            "write_copy must not publish .bundle when the file barrier fails"
        );
    }

    #[cfg(unix)]
    #[test]
    fn write_copy_refuses_exact_directory_barrier_failure_after_rename() {
        let (_tree, repo) = temp_repo("copy-barrier-exact-dir");
        run_git(&repo, &["switch", "-q", "-c", "upstroke/run-cb0d"]);
        let workspace = Workspace::open(&repo).expect("the workspace");
        workspace.ensure_run_exclusions().expect("exclusions");
        let copies_dir = repo.join(".upstroke").join("runs").join("cb0d");
        fs::create_dir_all(&copies_dir).expect("copies dir");
        fs::write(repo.join("agent-output.txt"), "paid output\n").expect("uncommitted output");
        let candidate = workspace.capture_candidate().expect("capture");
        let pin_ref = "refs/upstroke/prepared/cb0d/0-1-kept";
        let kept = workspace
            .prepare_commit_from_candidate(
                &candidate.branch_ref,
                &candidate.parent_oid,
                &candidate.tree_oid,
                "[upstroke] kept: t1 attempt 1",
                pin_ref,
            )
            .expect("kept pin");

        let partial = copies_dir.join("kept-0-1-exact.partial");
        let copy = copies_dir.join("kept-0-1-exact.bundle");
        let fault = crate::util::fail_barriers_at(&copies_dir);
        let error = workspace
            .write_copy(
                &partial,
                &copy,
                pin_ref,
                &candidate.parent_oid,
                &kept.commit_sha,
            )
            .expect_err("directory barrier fault must refuse write_copy");
        drop(fault);

        match error {
            UpstrokeError::Io { path, source } => {
                assert_eq!(
                    path, copies_dir,
                    "directory barrier must report the copies directory"
                );
                assert!(
                    source.to_string().contains("injected barrier fault"),
                    "unexpected io error: {source}"
                );
            }
            other => panic!("expected UpstrokeError::Io on copies directory, got {other:?}"),
        }
        assert!(
            copy.is_file(),
            "write_copy must rename .partial into .bundle before the directory barrier"
        );
        assert!(
            !partial.exists(),
            "write_copy must have renamed .partial away before the directory barrier"
        );
    }

    #[cfg(unix)]
    #[test]
    fn write_copy_refuses_directory_barrier_failure_after_rename_and_keeps_checkout() {
        let (_tree, repo) = temp_repo("copy-barrier-dir-half");
        run_git(&repo, &["switch", "-q", "-c", "upstroke/run-cb2"]);
        let workspace = Workspace::open(&repo).expect("the workspace");
        workspace.ensure_run_exclusions().expect("exclusions");
        let copies_dir = repo.join(".upstroke").join("runs").join("cb2");
        fs::create_dir_all(&copies_dir).expect("copies dir");
        let output = repo.join("agent-output.txt");
        fs::write(&output, "paid output\n").expect("uncommitted output");

        let head = workspace.head_sha_full().expect("head");
        let pin = KeptPin {
            branch_ref: "refs/heads/upstroke/run-cb2",
            message: "[upstroke] kept: t1 attempt 1",
            pin_ref: "refs/upstroke/prepared/cb2/0-1-kept",
        };
        let copies = KeptCopies {
            directory: &copies_dir,
            stem: "kept-0-1",
        };

        let fault = crate::util::fail_barriers_at(&copies_dir);
        let error = workspace
            .discard_into_kept_pin(&pin, &head, &copies)
            .err()
            .expect("directory barrier failure must refuse the kept copy and discard");
        drop(fault);

        match error {
            UpstrokeError::Io { path, source } => {
                assert_eq!(
                    path, copies_dir,
                    "the directory barrier must report the copies directory"
                );
                assert!(
                    source.to_string().contains("injected barrier fault"),
                    "unexpected io error: {source}"
                );
            }
            other => panic!("expected UpstrokeError::Io on directory barrier, got {other:?}"),
        }

        let (bundles, partials) = kept_copy_files(&copies_dir);
        assert!(
            partials.is_empty(),
            "no .partial file may remain after discard_into_kept_pin returns (direct write_copy test verifies pre-cleanup rename): {partials:?}"
        );
        assert_eq!(
            bundles.len(),
            1,
            "the directory barrier must run after rename publishes the .bundle: {bundles:?}"
        );
        let pin_sha = workspace
            .prepared_pin_target(pin.pin_ref)
            .expect("read pin")
            .expect("kept pin ref");
        let listed = String::from_utf8(run_git(
            &repo,
            &[
                "bundle",
                "list-heads",
                bundles[0].to_str().expect("utf8 bundle path"),
            ],
        ))
        .expect("utf8 list-heads");
        assert_eq!(
            listed.trim(),
            format!("{pin_sha} {}", pin.pin_ref),
            "the renamed bundle must carry the kept pin commit"
        );
        assert_eq!(
            fs::read_to_string(&output).expect("uncommitted output kept"),
            "paid output\n",
            "checkout must stay untouched when the directory barrier fails"
        );

        let discard = workspace
            .discard_into_kept_pin(&pin, &head, &copies)
            .expect("retry without barrier fault succeeds");
        let copy = discard.copy.expect("published copy path");
        assert!(copy.is_file(), "retry must publish a durable bundle");
        assert!(
            !output.exists(),
            "checkout must be discarded once both barrier halves succeed"
        );
    }

    #[test]
    fn the_private_index_notes_tie_an_orphan_shared_index_to_the_checkouts_expiry() {
        const SOURCE: &str = include_str!("workspace.rs");

        let before = SOURCE
            .split_once("const PRIVATE_INDEX_CONTROLS: [&str; 4] = [")
            .expect("workspace.rs carries `PRIVATE_INDEX_CONTROLS`")
            .0;
        let section = before
            .lines()
            .rev()
            .take_while(|line| line.trim_start().starts_with("///"))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|line| line.trim_start().trim_start_matches("///"))
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");

        for (proposition, pin) in [
            (
                "Git removes an orphan only at a later split write that creates a shared index file",
                "Git removes an orphan only at a later split write of the checkout's own index that \
                 creates a shared index file",
            ),
            (
                "and only once the orphan is older than the configured expiry",
                "and only once the orphan is older than the checkout's configured \
                 `splitIndex.sharedIndexExpire`",
            ),
            (
                "with the default expiry an orphan stays until it is older than two weeks",
                "With the default, `2.weeks.ago`, an orphan stays until it is older than two weeks \
                 and such a write follows",
            ),
            (
                "with `never` automatic expiry never reclaims an orphan",
                "with `never`, automatic expiry never reclaims it",
            ),
            (
                "repeated captures can accumulate orphans",
                "repeated captures can accumulate them",
            ),
            (
                "the variable stays O3's class, with FUD-D4-ENV's",
                "the variable is O3's class, with FUD-D4-ENV's",
            ),
        ] {
            assert!(
                section.contains(pin),
                "the inline docs must state that {proposition}; looked for {pin:?} in:\n{section}"
            );
        }

        assert!(
            !section.contains(
                "leaving orphan shared index files that Git's next split write of the checkout's \
                 own index removes"
            ),
            "the retired claim that Git's next split write of the checkout's own index removes \
             the orphans must not come back:\n{section}"
        );
    }

    #[cfg(unix)]
    const SELECTION_ROOT: &str = "UPSTROKE_LEGACY_SELECTION_ROOT";
    #[cfg(unix)]
    const SELECTION_TOP: &str = "UPSTROKE_LEGACY_SELECTION_TOP";
    #[cfg(unix)]
    const SELECTION_FILE: &str = "UPSTROKE_LEGACY_SELECTION_FILE";
    #[cfg(unix)]
    const SELECTION_MODE: &str = "UPSTROKE_LEGACY_SELECTION_MODE";
    #[cfg(unix)]
    const SELECTION_TREE: &str = "UPSTROKE_LEGACY_SELECTION_TREE";
    #[cfg(unix)]
    const SELECTION_IDENTITY: [(&str, &str); 4] = [
        ("GIT_AUTHOR_NAME", "upstroke tests"),
        ("GIT_AUTHOR_EMAIL", "tests@upstroke.local"),
        ("GIT_COMMITTER_NAME", "upstroke tests"),
        ("GIT_COMMITTER_EMAIL", "tests@upstroke.local"),
    ];
    #[cfg(unix)]
    const SELECTION_SHAPES: [&str; 20] = [
        "D1",
        "V1",
        "V2",
        "V3",
        "V4",
        "V6",
        "E1 contrived",
        "E3",
        "E4 linked",
        "E4 separate",
        "E4 submodule",
        "E5",
        "DOT",
        "H2",
        "IDX",
        "SEL",
        "SPELL",
        "F4",
        "E2 GIT_OBJECT_DIRECTORY",
        "GIT_OBJECT_DIRECTORY pool",
    ];

    #[cfg(unix)]
    struct InheritedSelection {
        root: PathBuf,
        names: Vec<(&'static str, OsString)>,
        worker_file: &'static str,
        untouched: Vec<PathBuf>,
    }

    #[cfg(unix)]
    fn selection_git<S: AsRef<std::ffi::OsStr>>(
        dir: &Path,
        args: &[S],
        names: &[(&str, OsString)],
    ) -> Vec<u8> {
        let mut command = Command::new("git");
        command.arg("-C").arg(dir).args([
            "-c",
            "user.name=upstroke tests",
            "-c",
            "user.email=tests@upstroke.local",
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
            "-c",
            "protocol.file.allow=always",
        ]);
        command.args(args);
        for (name, value) in names {
            command.env(name, value);
        }
        let output = command.output().expect("run git");
        assert!(
            output.status.success(),
            "git {:?} in {}: {}",
            args.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            dir.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    #[cfg(unix)]
    fn selection_line(output: Vec<u8>) -> String {
        String::from_utf8(output)
            .expect("Git printed UTF-8")
            .trim_end_matches('\n')
            .to_owned()
    }

    #[cfg(unix)]
    fn selection_path(mut output: Vec<u8>) -> PathBuf {
        use std::os::unix::ffi::OsStringExt;
        if output.ends_with(b"\n") {
            output.pop();
        }
        PathBuf::from(OsString::from_vec(output))
    }

    #[cfg(unix)]
    fn selection_repository(path: &Path, files: &[(&str, &str)]) {
        fs::create_dir_all(path).expect("a repository's directory");
        selection_git(path, &["init", "-q", "-b", "main"], &[]);
        for (name, content) in files {
            let file = path.join(name);
            fs::create_dir_all(file.parent().expect("a file's directory"))
                .expect("a file's directory");
            fs::write(file, content).expect("a fixture file");
        }
        selection_git(path, &["add", "-A"], &[]);
        selection_git(path, &["commit", "-q", "-m", "initial"], &[]);
    }

    #[cfg(unix)]
    fn selection_copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).expect("a copy's directory");
        for entry in fs::read_dir(from).expect("read a directory to copy") {
            let entry = entry.expect("a directory entry");
            let target = to.join(entry.file_name());
            let kind = entry.file_type().expect("an entry's type");
            if kind.is_dir() {
                selection_copy_tree(&entry.path(), &target);
            } else if kind.is_symlink() {
                let link = fs::read_link(entry.path()).expect("a link's target");
                std::os::unix::fs::symlink(link, &target).expect("copy a link");
            } else {
                fs::copy(entry.path(), &target).expect("copy a file");
            }
        }
    }

    #[cfg(unix)]
    fn selection_tree_bytes(at: &Path, into: &mut Vec<(PathBuf, Vec<u8>)>) {
        let Ok(metadata) = fs::symlink_metadata(at) else {
            return;
        };
        if metadata.is_dir() {
            into.push((at.to_path_buf(), Vec::new()));
            let mut entries: Vec<PathBuf> = fs::read_dir(at)
                .expect("read a watched directory")
                .map(|entry| entry.expect("a directory entry").path())
                .collect();
            entries.sort();
            for entry in entries {
                selection_tree_bytes(&entry, into);
            }
        } else {
            into.push((at.to_path_buf(), fs::read(at).expect("read a watched file")));
        }
    }

    #[cfg(unix)]
    fn selection_enclosing(root: &Path) -> (PathBuf, PathBuf) {
        let enclosing = root.join("A");
        selection_repository(
            &enclosing,
            &[("README.md", "A\n"), ("work/shared.txt", "base\n")],
        );
        let work = enclosing.join("work");
        fs::write(work.join("shared.txt"), "user-staged\n").expect("the user's version");
        selection_git(&enclosing, &["add", "work/shared.txt"], &[]);
        fs::write(work.join("shared.txt"), "base\n").expect("the file as committed");
        (enclosing, work)
    }

    #[cfg(unix)]
    fn selection_b(root: &Path, work: &Path) -> (PathBuf, Vec<(&'static str, OsString)>) {
        let selected = root.join("B.git");
        let names = vec![
            ("GIT_DIR", selected.clone().into_os_string()),
            ("GIT_WORK_TREE", work.as_os_str().to_owned()),
        ];
        selection_git(work, &["init", "-q", "-b", "main"], &names);
        selection_git(work, &["add", "shared.txt"], &names);
        selection_git(work, &["commit", "-q", "-m", "B: initial"], &names);
        (selected, names)
    }

    #[cfg(unix)]
    fn selection_shape(shape: &str, root: &Path) -> InheritedSelection {
        let enclosing_untouched =
            |enclosing: &Path| vec![enclosing.join(".git/index"), enclosing.join(".git/HEAD")];
        match shape {
            "D1" | "V1" | "V3" | "V4" | "V6" | "E3" => {
                let (enclosing, work) = selection_enclosing(root);
                let (selected, mut names) = selection_b(root, &work);
                let mut untouched = enclosing_untouched(&enclosing);
                match shape {
                    "V1" => names = vec![("GIT_DIR", selected.into_os_string())],
                    "V3" => fs::create_dir(work.join(".git")).expect("an empty .git directory"),
                    "V4" => {
                        selection_git(&work, &["init", "-q", "-b", "main"], &[]);
                        selection_git(&work, &["add", "shared.txt"], &[]);
                        selection_git(&work, &["commit", "-q", "-m", "C: initial"], &[]);
                        untouched.extend(enclosing_untouched(&work));
                    }
                    "V6" => {
                        let mut gitfile = b"gitdir: ".to_vec();
                        gitfile.extend(selected.as_os_str().as_encoded_bytes());
                        gitfile.push(b'\n');
                        fs::write(work.join(".git"), gitfile).expect("a gitfile naming B");
                    }
                    "E3" => {
                        fs::create_dir_all(work.join(".git/objects")).expect("objects");
                        fs::create_dir_all(work.join(".git/refs")).expect("refs");
                        fs::write(work.join(".git/HEAD"), "not a ref\n").expect("an invalid HEAD");
                    }
                    _ => {}
                }
                InheritedSelection {
                    root: work,
                    names,
                    worker_file: "shared.txt",
                    untouched,
                }
            }
            "V2" => {
                let work = root.join("plain").join("work");
                fs::create_dir_all(&work).expect("a directory no repository holds");
                fs::write(work.join("shared.txt"), "base\n").expect("the file");
                let (_, names) = selection_b(root, &work);
                InheritedSelection {
                    root: work,
                    names,
                    worker_file: "shared.txt",
                    untouched: Vec::new(),
                }
            }
            "E1 contrived" => {
                let enclosing = root.join("A");
                selection_repository(&enclosing, &[("f", "base\n")]);
                let sub = enclosing.join("sub");
                fs::create_dir(&sub).expect("the started directory");
                fs::write(sub.join("f"), "base\n").expect("a file below it");
                fs::write(enclosing.join(".git/info/exclude"), "/sub/\n").expect("the exclude");
                InheritedSelection {
                    root: sub,
                    names: vec![("GIT_DIR", enclosing.join(".git").into_os_string())],
                    worker_file: "g",
                    untouched: Vec::new(),
                }
            }
            "E4 linked" => {
                let main = root.join("M");
                selection_repository(&main, &[("README.md", "M\n")]);
                let linked = root.join("L");
                selection_git(
                    &main,
                    &[
                        std::ffi::OsStr::new("worktree"),
                        std::ffi::OsStr::new("add"),
                        std::ffi::OsStr::new("-q"),
                        std::ffi::OsStr::new("-b"),
                        std::ffi::OsStr::new("l"),
                        linked.as_os_str(),
                    ],
                    &[],
                );
                InheritedSelection {
                    names: vec![("GIT_DIR", linked.join(".git").into_os_string())],
                    root: linked,
                    worker_file: "README.md",
                    untouched: enclosing_untouched(&main),
                }
            }
            "E4 separate" => {
                let separate = root.join("S");
                fs::create_dir(&separate).expect("the work tree");
                let store = root.join("store");
                selection_git(
                    &separate,
                    &[
                        std::ffi::OsStr::new("init"),
                        std::ffi::OsStr::new("-q"),
                        std::ffi::OsStr::new("-b"),
                        std::ffi::OsStr::new("main"),
                        std::ffi::OsStr::new("--separate-git-dir"),
                        store.as_os_str(),
                    ],
                    &[],
                );
                fs::write(separate.join("README.md"), "S\n").expect("a file");
                selection_git(&separate, &["add", "README.md"], &[]);
                selection_git(&separate, &["commit", "-q", "-m", "S"], &[]);
                InheritedSelection {
                    names: vec![("GIT_DIR", separate.join(".git").into_os_string())],
                    root: separate,
                    worker_file: "README.md",
                    untouched: Vec::new(),
                }
            }
            "E4 submodule" => {
                let source = root.join("source");
                selection_repository(&source, &[("README.md", "source\n")]);
                let superproject = root.join("super");
                selection_repository(&superproject, &[("README.md", "super\n")]);
                selection_git(
                    &superproject,
                    &[
                        std::ffi::OsStr::new("submodule"),
                        std::ffi::OsStr::new("add"),
                        std::ffi::OsStr::new("-q"),
                        source.as_os_str(),
                        std::ffi::OsStr::new("sub"),
                    ],
                    &[],
                );
                selection_git(&superproject, &["commit", "-q", "-m", "submodule"], &[]);
                let sub = superproject.join("sub");
                InheritedSelection {
                    names: vec![("GIT_DIR", sub.join(".git").into_os_string())],
                    root: sub,
                    worker_file: "README.md",
                    untouched: enclosing_untouched(&superproject),
                }
            }
            "E5" => {
                let repository = root.join("repo");
                selection_repository(&repository, &[("README.md", "readme\n")]);
                selection_git(
                    &repository,
                    &["config", "core.preferSymlinkRefs", "true"],
                    &[],
                );
                selection_git(
                    &repository,
                    &[
                        "switch",
                        "-q",
                        "--no-recurse-submodules",
                        "--create=upstroke/run-e5",
                        "--",
                    ],
                    &[],
                );
                selection_git(&repository, &["pack-refs", "--all"], &[]);
                InheritedSelection {
                    names: vec![("GIT_DIR", repository.join(".git").into_os_string())],
                    root: repository,
                    worker_file: "README.md",
                    untouched: Vec::new(),
                }
            }
            "DOT" => {
                let configuration = root.join("cfg.git");
                selection_git(
                    root,
                    &[
                        std::ffi::OsStr::new("init"),
                        std::ffi::OsStr::new("-q"),
                        std::ffi::OsStr::new("--bare"),
                        std::ffi::OsStr::new("-b"),
                        std::ffi::OsStr::new("main"),
                        configuration.as_os_str(),
                    ],
                    &[],
                );
                let home = root.join("userhome");
                fs::create_dir(&home).expect("a home directory");
                fs::write(home.join(".profile"), "profile\n").expect("a dotfile");
                let names = vec![
                    ("GIT_DIR", configuration.into_os_string()),
                    ("GIT_WORK_TREE", home.as_os_str().to_owned()),
                ];
                selection_git(&home, &["add", ".profile"], &names);
                selection_git(&home, &["commit", "-q", "-m", "dotfiles"], &names);
                InheritedSelection {
                    root: home,
                    names,
                    worker_file: ".profile",
                    untouched: Vec::new(),
                }
            }
            "H2" => {
                let main = root.join("M");
                selection_repository(&main, &[("README.md", "M\n"), ("tracked.txt", "one\n")]);
                let linked = root.join("L");
                selection_git(
                    &main,
                    &[
                        std::ffi::OsStr::new("worktree"),
                        std::ffi::OsStr::new("add"),
                        std::ffi::OsStr::new("-q"),
                        std::ffi::OsStr::new("-b"),
                        std::ffi::OsStr::new("user"),
                        linked.as_os_str(),
                    ],
                    &[],
                );
                let admin = main.join(".git/worktrees/L");
                InheritedSelection {
                    root: linked,
                    names: vec![
                        ("GIT_DIR", admin.clone().into_os_string()),
                        ("GIT_INDEX_FILE", admin.join("index").into_os_string()),
                        ("GIT_PREFIX", OsString::new()),
                    ],
                    worker_file: "tracked.txt",
                    untouched: enclosing_untouched(&main),
                }
            }
            "IDX" => {
                let managed = root.join("managed");
                selection_repository(
                    &managed,
                    &[("README.md", "idx\n"), ("shared.txt", "base\n")],
                );
                fs::copy(managed.join(".git/index"), managed.join(".git/index.alt"))
                    .expect("an alternate index");
                InheritedSelection {
                    names: vec![(
                        "GIT_INDEX_FILE",
                        managed.join(".git/index.alt").into_os_string(),
                    )],
                    untouched: vec![managed.join(".git/index")],
                    root: managed,
                    worker_file: "shared.txt",
                }
            }
            "SEL" => {
                let managed = root.join("managed");
                selection_repository(&managed, &[("README.md", "readme\n")]);
                InheritedSelection {
                    names: vec![("GIT_WORK_TREE", managed.as_os_str().to_owned())],
                    root: managed,
                    worker_file: "README.md",
                    untouched: Vec::new(),
                }
            }
            "SPELL" => {
                let real = root.join("real");
                selection_repository(&real.join("repo"), &[("README.md", "readme\n")]);
                let link = root.join("link");
                std::os::unix::fs::symlink(&real, &link).expect("a second spelling");
                let repository = link.join("repo");
                InheritedSelection {
                    names: vec![("GIT_DIR", repository.join(".git").into_os_string())],
                    root: repository,
                    worker_file: "README.md",
                    untouched: Vec::new(),
                }
            }
            "F4" | "E2 GIT_OBJECT_DIRECTORY" => {
                let (enclosing, work) = selection_enclosing(root);
                selection_git(&work, &["init", "-q", "-b", "main"], &[]);
                selection_git(&work, &["add", "shared.txt"], &[]);
                selection_git(&work, &["commit", "-q", "-m", "B: initial"], &[]);
                let store = root.join("store");
                fs::create_dir(&store).expect("the store");
                let names = if shape == "F4" {
                    for item in ["objects", "refs", "config"] {
                        fs::rename(work.join(".git").join(item), store.join(item))
                            .expect("move part of the repository into the store");
                    }
                    fs::copy(work.join(".git/HEAD"), store.join("HEAD")).expect("HEAD");
                    selection_copy_tree(&store.join("refs"), &work.join(".git/refs"));
                    vec![("GIT_COMMON_DIR", store.into_os_string())]
                } else {
                    fs::rename(work.join(".git/objects"), store.join("objects"))
                        .expect("move the object store");
                    vec![(
                        "GIT_OBJECT_DIRECTORY",
                        store.join("objects").into_os_string(),
                    )]
                };
                InheritedSelection {
                    root: work,
                    names,
                    worker_file: "shared.txt",
                    untouched: enclosing_untouched(&enclosing),
                }
            }
            "GIT_OBJECT_DIRECTORY pool" => {
                let managed = root.join("managed");
                selection_repository(&managed, &[("README.md", "readme\n")]);
                let pool = root.join("pool");
                selection_repository(&pool, &[("pool-only.txt", "only in the pool\n")]);
                InheritedSelection {
                    names: vec![
                        (
                            "GIT_OBJECT_DIRECTORY",
                            pool.join(".git/objects").into_os_string(),
                        ),
                        (
                            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                            managed.join(".git/objects").into_os_string(),
                        ),
                    ],
                    root: managed,
                    worker_file: "README.md",
                    untouched: enclosing_untouched(&pool),
                }
            }
            other => panic!("no construction for {other}"),
        }
    }

    #[cfg(unix)]
    fn own_admin_of(work_tree: &Path) -> PathBuf {
        use std::os::unix::ffi::OsStrExt;
        let gitfile = fs::read(work_tree.join(".git")).expect("a linked work tree's .git file");
        let target = gitfile
            .strip_prefix(b"gitdir: ")
            .expect("a gitfile")
            .strip_suffix(b"\n")
            .expect("one line");
        fs::canonicalize(work_tree.join(std::ffi::OsStr::from_bytes(target)))
            .expect("its administrative directory")
    }

    #[cfg(unix)]
    fn assert_the_snapshot_is_its_own(snapshot: &GateWorkspace, label: &str) {
        let at = snapshot.workspace().root();
        let admin = own_admin_of(at);
        assert!(
            admin.join("index").is_file(),
            "{label}: the snapshot has an index of its own"
        );
        for (query, expected) in [
            (
                ["rev-parse", "--absolute-git-dir"].as_slice(),
                admin.clone(),
            ),
            (
                ["rev-parse", "--path-format=absolute", "--git-path", "index"].as_slice(),
                admin.join("index"),
            ),
            (
                ["rev-parse", "--show-toplevel"].as_slice(),
                fs::canonicalize(at).expect("the snapshot"),
            ),
        ] {
            let printed = snapshot
                .workspace()
                .git_path(query)
                .unwrap_or_else(|error| panic!("{label}: {query:?}: {error}"));
            assert_eq!(
                fs::canonicalize(&printed).ok(),
                Some(expected),
                "{label}: the snapshot's Git answers {query:?} with {}",
                printed.display()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_legacy_workspace_keeps_the_inherited_selection_at_its_checkout_and_its_snapshots_address_themselves()
     {
        let mut failures: Vec<String> = Vec::new();
        for shape in SELECTION_SHAPES {
            let tree = scratch("legacy-selection");
            let built = selection_shape(shape, tree.path());
            let top = selection_path(selection_git(
                &built.root,
                &["rev-parse", "--show-toplevel"],
                &built.names,
            ));
            let before: Vec<Vec<u8>> = built
                .untouched
                .iter()
                .map(|path| fs::read(path).expect("a watched file"))
                .collect();
            let mut vars: Vec<(&str, &std::ffi::OsStr)> = built
                .names
                .iter()
                .map(|(name, value)| (*name, value.as_os_str()))
                .collect();
            vars.extend(
                SELECTION_IDENTITY
                    .iter()
                    .map(|(name, value)| (*name, std::ffi::OsStr::new(value))),
            );
            vars.push((SELECTION_ROOT, built.root.as_os_str()));
            vars.push((SELECTION_TOP, top.as_os_str()));
            vars.push((SELECTION_FILE, std::ffi::OsStr::new(built.worker_file)));
            let ended = crate::agent::proc::test_support::run_test_isolated(
                "workspace::tests::legacy_selection_helper",
                &vars,
                Duration::from_secs(120),
            );
            if !(ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"))
            {
                failures.push(format!("{shape}: {ended}"));
                continue;
            }
            for (path, earlier) in built.untouched.iter().zip(&before) {
                if fs::read(path).expect("a watched file") != *earlier {
                    failures.push(format!("{shape}: {} changed", path.display()));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} of the {} shapes failed:\n{}",
            failures.len(),
            SELECTION_SHAPES.len(),
            failures.join("\n")
        );
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "subprocess helper"]
    fn legacy_selection_helper() {
        let Some(root) = env::var_os(SELECTION_ROOT).map(PathBuf::from) else {
            return;
        };
        let top = PathBuf::from(env::var_os(SELECTION_TOP).expect("today's top level"));
        let worker_file = env::var(SELECTION_FILE).expect("the worker's file");
        let ws = Workspace::open(&root).expect("open the started checkout");
        assert_eq!(
            ws.root(),
            top.as_path(),
            "Workspace::open returns the top level Git reports under the inherited names"
        );
        fs::write(ws.root().join(&worker_file), "worker edit\n").expect("the worker's edit");
        fs::write(ws.root().join("worker-new.txt"), "a file the worker made\n")
            .expect("the worker's new file");
        let candidate = ws.capture_candidate().expect("capture");
        {
            let snapshot = ws
                .gate_snapshot_for_candidate(&candidate.parent_oid, &candidate.tree_oid)
                .expect("the gate snapshot verifies clean");
            assert_the_snapshot_is_its_own(&snapshot, "the gate snapshot");
        }
        ws.commit("the task")
            .expect("commit into the selected repository");
        let committed = ws
            .git(&["ls-tree", "-r", "--name-only", "HEAD"])
            .expect("the selected repository's HEAD");
        assert!(
            committed.lines().any(|line| line == "worker-new.txt"),
            "the capture committed into the selected repository: {committed}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_snapshot_add_never_writes_an_inherited_index() {
        let mut failures: Vec<String> = Vec::new();
        for other_work_tree in [false, true] {
            let tree = scratch("snapshot-index");
            let root = tree.path();
            let managed = root.join("managed");
            selection_repository(
                &managed,
                &[("README.md", "readme\n"), ("tracked.txt", "one\n")],
            );
            let index = if other_work_tree {
                let linked = root.join("other-work-tree");
                selection_git(
                    &managed,
                    &[
                        std::ffi::OsStr::new("worktree"),
                        std::ffi::OsStr::new("add"),
                        std::ffi::OsStr::new("-q"),
                        std::ffi::OsStr::new("-b"),
                        std::ffi::OsStr::new("other"),
                        linked.as_os_str(),
                    ],
                    &[],
                );
                fs::write(linked.join("tracked.txt"), "staged in another work tree\n")
                    .expect("another work tree's change");
                selection_git(&linked, &["add", "tracked.txt"], &[]);
                managed.join(".git/worktrees/other-work-tree/index")
            } else {
                fs::write(managed.join("tracked.txt"), "staged by the user\n")
                    .expect("the user's change");
                selection_git(&managed, &["add", "tracked.txt"], &[]);
                managed.join(".git/index")
            };
            let before = fs::read(&index).expect("the named index");
            let ended = crate::agent::proc::test_support::run_test_isolated(
                "workspace::tests::snapshot_index_helper",
                &[
                    ("GIT_INDEX_FILE", index.as_os_str()),
                    (SELECTION_ROOT, managed.as_os_str()),
                ],
                Duration::from_secs(120),
            );
            let label = if other_work_tree {
                "another work tree's index"
            } else {
                "the checkout's own index"
            };
            if !(ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"))
            {
                failures.push(format!("{label}: {ended}"));
            }
            if fs::read(&index).expect("the named index") != before {
                failures.push(format!(
                    "{label}: the snapshot add wrote the inherited index {}",
                    index.display()
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "{} failure(s):\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "subprocess helper"]
    fn snapshot_index_helper() {
        let Some(root) = env::var_os(SELECTION_ROOT).map(PathBuf::from) else {
            return;
        };
        let ws = Workspace::open(&root).expect("open the started checkout");
        let parent = ws.head_sha_full().expect("HEAD");
        let tree = ws
            .git(&["rev-parse", "HEAD^{tree}"])
            .expect("HEAD's tree")
            .trim()
            .to_owned();
        let snapshot = ws
            .gate_snapshot_for_candidate(&parent, &tree)
            .expect("the gate snapshot");
        assert!(
            own_admin_of(snapshot.workspace().root())
                .join("index")
                .is_file(),
            "the snapshot has an index of its own"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_private_index_binding_survives_the_scope_at_the_checkout_and_in_a_snapshot() {
        let mut failures: Vec<String> = Vec::new();
        for mode in ["checkout", "snapshot"] {
            let tree = scratch("private-index-scope");
            let root = tree.path();
            let managed = root.join("managed");
            selection_repository(
                &managed,
                &[("README.md", "readme\n"), ("tracked.txt", "one\n")],
            );
            fs::write(managed.join("tracked.txt"), "staged by the user\n")
                .expect("the user's change");
            selection_git(&managed, &["add", "tracked.txt"], &[]);
            let index = managed.join(".git/index");
            let before = fs::read(&index).expect("the checkout's index");
            let ended = crate::agent::proc::test_support::run_test_isolated(
                "workspace::tests::private_index_scope_helper",
                &[
                    ("GIT_INDEX_FILE", index.as_os_str()),
                    (SELECTION_ROOT, managed.as_os_str()),
                    (SELECTION_MODE, std::ffi::OsStr::new(mode)),
                ],
                Duration::from_secs(120),
            );
            if !(ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"))
            {
                failures.push(format!("{mode}: {ended}"));
            }
            if fs::read(&index).expect("the checkout's index") != before {
                failures.push(format!(
                    "{mode}: a private-index view wrote the inherited index {}",
                    index.display()
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "{} failure(s):\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "subprocess helper"]
    fn private_index_scope_helper() {
        let Some(root) = env::var_os(SELECTION_ROOT).map(PathBuf::from) else {
            return;
        };
        let ws = Workspace::open(&root).expect("open the started checkout");
        let head = ws.head_sha_full().expect("HEAD");
        let tree = ws
            .git(&["rev-parse", "HEAD^{tree}"])
            .expect("HEAD's tree")
            .trim()
            .to_owned();
        let snapshot;
        let subject = if env::var_os(SELECTION_MODE).is_some_and(|mode| mode == "snapshot") {
            snapshot = ws
                .gate_snapshot_for_candidate(&head, &tree)
                .expect("the gate snapshot");
            snapshot.workspace()
        } else {
            &ws
        };
        let own = subject
            .worktree_git_dir()
            .expect("the subject's administrative directory")
            .join("index");
        let own_before = fs::read(&own).ok();
        let private = subject
            .private_index_file("-scope")
            .expect("a private index name");
        let view = subject.with_private_index(private.clone());
        let read = view.git_output_with_private_hooks(&controlled(&["read-tree", &head]));
        let written = read.and_then(|_| view.private_tree());
        let created = private.is_file();
        view.remove_private_index();
        assert_eq!(
            written.expect("the private index's tree"),
            tree,
            "the private index holds HEAD's tree"
        );
        assert!(
            created,
            "the view's Git wrote the private index it was given"
        );
        assert!(!private.exists(), "the view removes its private index");
        assert_eq!(
            fs::read(&own).ok(),
            own_before,
            "the subject's own index is unchanged"
        );
    }

    #[cfg(unix)]
    #[test]
    fn paths_with_newlines_and_undecodable_bytes_are_untouched_by_the_scope() {
        use std::os::unix::ffi::OsStringExt;

        let rows: [(&str, &[u8], &str, bool); 8] = [
            ("F2 CR", b"\r", "GIT_DIR", true),
            ("F2 LF", b"\n", "GIT_DIR", true),
            ("F5 non-UTF-8, GIT_PREFIX", b"repo-\xff", "GIT_PREFIX", true),
            ("F5 non-UTF-8, GIT_DIR", b"repo-\xff", "GIT_DIR", true),
            (
                "F5 U+FFFD, GIT_PREFIX",
                "repo-\u{fffd}".as_bytes(),
                "GIT_PREFIX",
                true,
            ),
            (
                "F5 U+FFFD, GIT_DIR",
                "repo-\u{fffd}".as_bytes(),
                "GIT_DIR",
                true,
            ),
            ("F5 newline, GIT_PREFIX", b"repo\nname", "GIT_PREFIX", false),
            ("F5 newline, GIT_DIR", b"repo\nname", "GIT_DIR", false),
        ];
        let mut failures: Vec<String> = Vec::new();
        let mut refused: Vec<&str> = Vec::new();
        for (label, leaf, selector, snapshot) in rows {
            let tree = scratch("undecodable-scope");
            let undecodable = std::str::from_utf8(leaf).is_err();
            let leaf = PathBuf::from(OsString::from_vec(leaf.to_vec()));
            // A filesystem that keeps names as Unicode refuses a name that is not UTF-8 (APFS
            // answers EILSEQ), so no path holding one exists there. The refusal is measured and
            // reported, and the row is not counted as passed.
            if undecodable {
                match fs::create_dir(tree.path().join(&leaf)) {
                    Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => {
                        refused.push(label);
                        continue;
                    }
                    created => created.expect("a directory named with a byte no UTF-8 spells"),
                }
            }
            let (started, repository) = if label.starts_with("F2") {
                let enclosing = tree.path().join("A");
                selection_repository(&enclosing, &[("f", "base\n")]);
                let sub = enclosing.join(&leaf);
                fs::create_dir(&sub).expect("the started directory");
                fs::write(sub.join("f"), "base\n").expect("a file below it");
                let mut exclude = b"/".to_vec();
                exclude.extend(leaf.as_os_str().as_encoded_bytes());
                exclude.extend(b"/\n");
                fs::write(enclosing.join(".git/info/exclude"), exclude).expect("the exclude");
                (sub, enclosing)
            } else {
                let repository = tree.path().join(&leaf);
                selection_repository(&repository, &[("README.md", "readme\n")]);
                (repository.clone(), repository)
            };
            let name = if selector == "GIT_DIR" {
                repository.join(".git").into_os_string()
            } else {
                OsString::from("sub/")
            };
            let names = vec![(selector, name)];
            let top = selection_path(selection_git(
                &started,
                &["rev-parse", "--show-toplevel"],
                &names,
            ));
            let mut vars: Vec<(&str, &std::ffi::OsStr)> = names
                .iter()
                .map(|(name, value)| (*name, value.as_os_str()))
                .collect();
            vars.extend(
                SELECTION_IDENTITY
                    .iter()
                    .map(|(name, value)| (*name, std::ffi::OsStr::new(value))),
            );
            vars.push((SELECTION_ROOT, started.as_os_str()));
            vars.push((SELECTION_TOP, top.as_os_str()));
            vars.push((
                SELECTION_MODE,
                std::ffi::OsStr::new(if snapshot { "snapshot" } else { "refusal" }),
            ));
            let ended = crate::agent::proc::test_support::run_test_isolated(
                "workspace::tests::undecodable_scope_helper",
                &vars,
                Duration::from_secs(120),
            );
            if !(ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"))
            {
                failures.push(format!("{label}: {ended}"));
            }
        }
        assert!(
            failures.is_empty(),
            "{} of the {} rows failed, and the filesystem refused {refused:?}:\n{}",
            failures.len(),
            rows.len(),
            failures.join("\n")
        );
        assert!(
            refused.is_empty() || refused.len() == 2,
            "the filesystem refuses the name in both of its rows or in neither: {refused:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "subprocess helper"]
    fn undecodable_scope_helper() {
        let Some(root) = env::var_os(SELECTION_ROOT).map(PathBuf::from) else {
            return;
        };
        let top = PathBuf::from(env::var_os(SELECTION_TOP).expect("today's top level"));
        let ws = Workspace::open(&root).expect("open the started checkout");
        assert_eq!(ws.root(), top.as_path(), "Workspace::open");
        if env::var_os(SELECTION_MODE).is_some_and(|mode| mode == "refusal") {
            let private =
                env::temp_dir().join(format!("upstroke-newline-scope-{}", crate::ulid::ulid()));
            let refused = ws
                .recorded_objects_scope(Some(&private))
                .expect_err("the constructor refuses a common directory Git cannot read in a key");
            let _ = fs::remove_dir_all(&private);
            assert!(
                refused.to_string().contains(
                    "its path contains a newline, which Git cannot read in a configuration key"
                ),
                "{refused}"
            );
            return;
        }
        fs::write(ws.root().join("worker-new.txt"), "a file the worker made\n")
            .expect("the worker's new file");
        let candidate = ws.capture_candidate().expect("capture");
        let snapshot = ws
            .gate_snapshot_for_candidate(&candidate.parent_oid, &candidate.tree_oid)
            .expect("the gate snapshot verifies clean");
        assert_the_snapshot_is_its_own(&snapshot, "the gate snapshot");
    }

    #[cfg(unix)]
    #[test]
    fn a_work_tree_the_engine_made_reads_the_runs_common_dir_under_a_relative_common_dir() {
        let tree = scratch("relative-common-slot");
        let root = tree.path();
        let managed = root.join("managed");
        selection_repository(&managed, &[("README.md", "readme\n")]);
        let common = root.join("common");
        selection_copy_tree(&managed.join(".git"), &common);
        let sibling = root.join("slots").join("common");
        selection_copy_tree(&common, &sibling);
        let slot = root.join("slots").join("one");
        let head = selection_line(selection_git(&managed, &["rev-parse", "HEAD"], &[]));
        selection_git(
            &managed,
            &[
                std::ffi::OsStr::new("worktree"),
                std::ffi::OsStr::new("add"),
                std::ffi::OsStr::new("--detach"),
                std::ffi::OsStr::new("--quiet"),
                slot.as_os_str(),
                std::ffi::OsStr::new(&head),
            ],
            &[("GIT_COMMON_DIR", OsString::from("../common"))],
        );
        fs::write(slot.join("slot-new.txt"), "staged in the slot\n").expect("a new file");
        let absolute = [("GIT_COMMON_DIR", common.clone().into_os_string())];
        selection_git(&slot, &["add", "slot-new.txt"], &absolute);
        let staged = selection_line(selection_git(&slot, &["write-tree"], &absolute));
        let mut before = Vec::new();
        selection_tree_bytes(&sibling, &mut before);
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "workspace::tests::relative_common_work_tree_helper",
            &[
                ("GIT_COMMON_DIR", std::ffi::OsStr::new("../common")),
                (SELECTION_ROOT, root.as_os_str()),
                (SELECTION_TREE, std::ffi::OsStr::new(&staged)),
            ],
            Duration::from_secs(120),
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "{ended}"
        );
        let mut after = Vec::new();
        selection_tree_bytes(&sibling, &mut after);
        assert!(
            after == before,
            "the common directory beside the slot is byte-identical"
        );
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "subprocess helper"]
    fn relative_common_work_tree_helper() {
        let Some(root) = env::var_os(SELECTION_ROOT).map(PathBuf::from) else {
            return;
        };
        let tree = env::var(SELECTION_TREE).expect("the staged tree");
        let problem =
            Workspace::open_work_tree(&root.join("slots").join("one"), &root.join("managed"))
                .and_then(|slot| slot.review_input_problem_for_tree(&tree));
        assert!(
            matches!(problem, Ok(None)),
            "the slot's review input, read against the run's common directory: {problem:?}"
        );
    }
}
