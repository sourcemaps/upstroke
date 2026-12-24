// Allowlist placement: the funnel section of `effects/allowlist.toml`, which

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::runner::invocation::{AttemptRole, InvocationId};
use crate::runner::policy::resolve_host;
use crate::runner::{HarnessHooks, ProbeTarget, SPAWN_SITE};
use crate::topology::effects::{HookHarness, Injection, InjectionMode, Platform, SubEffectPoint};
use crate::topology::events::{AttemptNumber, GenerationId};
use crate::topology::registry::TaskKey;
use crate::workspace_manager::NO_REPLACEMENT_OBJECTS;

#[cfg(test)]
mod ambient_job;
#[cfg(test)]
mod cancellation_and_concurrency;
#[cfg(test)]
mod containment_points;
#[cfg(test)]
mod credentials;
#[cfg(test)]
mod environment_composition;
#[cfg(test)]
mod probes_and_resolution;
#[cfg(test)]
mod recorded_graph_and_context;

#[cfg(unix)]
use cancellation_and_concurrency::wait_for_file;
use cancellation_and_concurrency::{
    RENDEZVOUS_OWN, RENDEZVOUS_PEER, RENDEZVOUS_WITHIN_MS, scratch_tree,
};
#[cfg(unix)]
use containment_points::group_leadership;
use containment_points::{
    A_DIRECTORY_WITH_A_SPACE, AGENT_PROBE_TIMEOUT, FailAt, KillAtPoint, NO_SUCH_TEST, OrderedHooks,
    RoleWitness, STARTUP_POINTS, WORKER_STDIN, agent_cli_command, containment_points,
    per_spawn_points, production_request, program_shapes, run_in_role, shell_command,
    this_test_binary,
};
use credentials::handed_config_dirs;
use environment_composition::{
    dump_command, dumped_environment, fixture_agent, gate_invocation, native, os,
    received_common_dir, review_invocation, shell_probe_invocation, synthetic_base, value,
    worker_invocation,
};
#[cfg(unix)]
use probes_and_resolution::ResolutionWitness;
#[cfg(windows)]
use probes_and_resolution::windows_program_search_dirs;
use probes_and_resolution::{
    REAL_PATHEXT, StubRunner, TRANSPARENT_STDERR, TRANSPARENT_STDOUT, assert_transparent,
    build_args_for, composed, environment_on_path, named_request, naming_grid, parity_fixtures,
    path_of, role_request_for, shim_file_name, stub_output, transparency_run,
};
#[cfg(windows)]
use recorded_graph_and_context::{context_dump_request, dumped_or_refused, dumped_value};
#[cfg(unix)]
use recorded_graph_and_context::{
    own_administrative_directory, printed_path, role_request, single_quoted_for_sh, slot_role,
    tree_bytes,
};

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "upstroke-pr4-{tag}-{}-{}",
        std::process::id(),
        crate::ulid::ulid()
    ));
    std::fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn managed_repository() -> (crate::rundir::scratch_tree::ScratchTree, ManagedRepository) {
    let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "v1-scope")
        .expect("a scratch tree");
    let name = if cfg!(windows) {
        "repo [x]"
    } else {
        "repo [x]*?"
    };
    let common = tree.path().join(name).join(".git");
    std::fs::create_dir_all(common.join("refs")).expect("a common directory the scope can look up");
    let common = std::fs::canonicalize(&common).expect("its canonical path");
    let include = tree.path().join("recorded-objects.gitconfig");
    let repository = ManagedRepository::new(&common, &include, GitdirRule::native())
        .expect("a repository the runner can scope");
    (tree, repository)
}

#[test]
fn a_v1_role_never_starts_without_the_include_that_confines_its_recorded_graph() {
    let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "v1-include-gone")
        .expect("a scratch tree");
    let include = tree.path().join("recorded-objects.gitconfig");
    let workspace = tree.path().join("ws");
    std::fs::create_dir(&workspace).expect("a workspace");
    std::fs::create_dir_all(tree.path().join("repo.git").join("refs")).expect("a common directory");
    let repository = ManagedRepository::new(
        &tree.path().join("repo.git"),
        &include,
        GitdirRule::native(),
    )
    .expect("a scope");
    let runner = HostRunner::for_legacy_workspace(repository);
    let request = || {
        crate::runner::gate_request(
            native().spec("exit 0"),
            workspace.clone(),
            crate::config::DEFAULT_GATE_TIMEOUT,
            gate_invocation(),
        )
    };
    for (state, bytes) in [
        ("missing", None),
        (
            "altered",
            Some(b"[core]\n\tuseReplaceRefs = true\n".as_slice()),
        ),
        ("empty", Some(b"".as_slice())),
    ] {
        if let Some(bytes) = bytes {
            std::fs::write(&include, bytes).expect("the include, altered");
        }
        let refused = runner
            .run_blocking(&request())
            .expect_err("a role without its include must not start");
        assert_eq!(
            refused.fate,
            crate::error::ProcessFate::NeverStarted,
            "{state}: {refused}"
        );
        let message = refused.source.to_string();
        assert!(
            message.contains("refusing to start a role process")
                && message.contains(&include.display().to_string()),
            "{state}: {message}"
        );
    }
    std::fs::write(&include, RECORDED_OBJECTS_INCLUDE).expect("the include, whole");
    runner
        .run_blocking(&request())
        .expect("with its include in place the role starts");
}

fn case_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=upstroke tests",
            "-c",
            "user.email=tests@upstroke.local",
            "-c",
            "maintenance.auto=false",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn replaced_repository(repo: &Path) -> String {
    case_git(repo, &["init", "-q"]);
    std::fs::write(repo.join("f.txt"), "recorded\n").expect("the recorded blob");
    case_git(repo, &["add", "f.txt"]);
    case_git(repo, &["commit", "-q", "-m", "recorded"]);
    let recorded = case_git(repo, &["rev-parse", "HEAD:f.txt"]);
    std::fs::write(repo.join("replacing.txt"), "replacing\n").expect("the replacing blob");
    let replacing = case_git(repo, &["hash-object", "-w", "replacing.txt"]);
    case_git(repo, &["replace", &recorded, &replacing]);
    assert_eq!(
        case_git(repo, &["cat-file", "-p", &recorded]),
        "replacing",
        "{}: outside any run the replacement is live, or nothing below is measured",
        repo.display()
    );
    recorded
}

/// What a gate in `workspace` prints for `git <how> <repository> cat-file -p <blob>`,
/// asserting under `named` that it succeeded.
fn gate_reads(
    runner: &HostRunner,
    named: &str,
    workspace: &Path,
    how: &str,
    repository: &Path,
    blob: &str,
) -> String {
    let Some(spelled) = repository.to_str() else {
        panic!(
            "{named}: {} is not valid Unicode, and a gate's command holds only text, so no gate \
             can name it",
            repository.display()
        );
    };
    let output = runner
        .run_blocking(&crate::runner::gate_request(
            CommandSpec::new("git")
                .arg(how)
                .arg(spelled)
                .arg("cat-file")
                .arg("-p")
                .arg(blob),
            workspace.to_path_buf(),
            crate::config::DEFAULT_GATE_TIMEOUT,
            gate_invocation(),
        ))
        .expect("the gate runs");
    assert_eq!(output.code, Some(0), "{named}: {output:?}");
    output.stdout.trim().to_owned()
}

fn read_case_siblings(dir: &Path, include: &Path) -> bool {
    let managed = dir.join("Repo");
    std::fs::create_dir_all(&managed).expect("the managed repository's directory");
    let managed_blob = replaced_repository(&managed);
    let siblings: Vec<(PathBuf, String, bool)> = ["repo", "rEPO"]
        .into_iter()
        .map(|name| {
            let sibling = dir.join(name);
            match std::fs::create_dir(&sibling) {
                Ok(()) => {
                    let blob = replaced_repository(&sibling);
                    (sibling, blob, true)
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    (sibling, managed_blob.clone(), false)
                }
                Err(error) => panic!("{}: {error}", sibling.display()),
            }
        })
        .collect();
    let separate = siblings.iter().all(|(_, _, separate)| *separate);
    assert!(
        separate || siblings.iter().all(|(_, _, separate)| !*separate),
        "{}: the directory found one spelling of `Repo` and not the other: {siblings:?}",
        dir.display()
    );
    let linked = dir.join("Repo-linked");
    crate::workspace_manager::fixture::git_os(
        &managed,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-q"),
            OsStr::new("--detach"),
            linked.as_os_str(),
        ],
    );
    let id = PathBuf::from(case_git(&linked, &["rev-parse", "--absolute-git-dir"]))
        .file_name()
        .map(|id| id.to_string_lossy().into_owned())
        .expect("the linked worktree's own Git directory");
    let common = std::fs::canonicalize(managed.join(".git")).expect("the common directory");
    let rules = GitdirRule::ALL
        .iter()
        .filter(|rule| cfg!(unix) || **rule == GitdirRule::Windows);
    for rule in rules {
        let scope = ManagedRepository::new(&common, include, *rule).expect("the managed scope");
        let runner = HostRunner::for_legacy_workspace(scope);
        let named = format!("{rule:?}");
        let read_as = |workspace: &Path, how: &str, repository: &Path, blob: &str| {
            gate_reads(&runner, &named, workspace, how, repository, blob)
        };
        let read = |workspace: &Path, repository: &Path, blob: &str| {
            read_as(workspace, "-C", repository, blob)
        };
        for (workspace, what) in [
            (&managed, "the managed repository"),
            (&linked, "its linked worktree"),
        ] {
            assert_eq!(
                read(workspace, workspace, &managed_blob),
                "recorded",
                "{rule:?}, {}: a gate in {what} reads the objects it records",
                dir.display()
            );
        }
        let expected = if separate { "replacing" } else { "recorded" };
        for (sibling, blob, _) in &siblings {
            for workspace in [&managed, sibling] {
                assert_eq!(
                    read(workspace, sibling, blob),
                    expected,
                    "{rule:?}, {}: a gate in {} reads {}, which is {}",
                    dir.display(),
                    workspace.display(),
                    sibling.display(),
                    if separate {
                        "a repository of its own and keeps its replacement"
                    } else {
                        "the managed repository spelled in another case"
                    }
                );
            }
        }
        if !separate {
            let name = dir
                .file_name()
                .map(|name| name.to_string_lossy().to_ascii_uppercase())
                .expect("the layout's own directory");
            let respelled = dir.with_file_name(name).join("REPO").join(".GIT");
            assert_eq!(
                read_as(&managed, "--git-dir", &respelled, &managed_blob),
                "recorded",
                "{rule:?}: a gate names the managed repository's Git directory as {}, which \
                 Git keeps as spelled wherever its realpath does not look the case up",
                respelled.display()
            );
            let stored = managed.join(".git");
            for (spelled, how) in [
                (stored.join("worktrees").join(&id), "as Git stores it"),
                (
                    stored.join("WORKTREES").join(&id),
                    "with `worktrees` in capitals",
                ),
                (
                    respelled.join("WORKTREES").join(id.to_ascii_uppercase()),
                    "in capitals",
                ),
            ] {
                assert_eq!(
                    read_as(&linked, "--git-dir", &spelled, &managed_blob),
                    "recorded",
                    "{rule:?}: a gate names its linked worktree's Git directory {how}, as {}, \
                     which Git keeps as spelled wherever its realpath does not look the case up",
                    spelled.display()
                );
            }
        }
    }
    separate
}

#[test]
#[ignore = "subprocess helper"]
fn v1_case_sibling_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("v1-case-sibling");
    let tree =
        crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "v1k").expect("a scratch tree");
    let include = tree.path().join("recorded-objects.gitconfig");
    std::fs::write(&include, RECORDED_OBJECTS_INCLUDE).expect("the include");
    let temporary = tree.path().join("t");
    let separate = read_case_siblings(&temporary, &include);
    if std::env::var_os("UPSTROKE_TEST_TEMP_FOLDS_CASE").is_some_and(|value| value == "1") {
        assert!(
            !separate,
            "UPSTROKE_TEST_TEMP_FOLDS_CASE=1 declares that {} folds case, but `repo` beside \
             `Repo` is a directory of its own",
            temporary.display()
        );
    }
    println!(
        "v1-case-sibling: {} {}",
        temporary.display(),
        if separate {
            "is case-sensitive, and `repo` kept its replacement under every rule"
        } else {
            "folds case, and `repo` read the managed repository's recorded graph"
        }
    );
    if cfg!(windows) {
        let sensitive = tree.path().join("s");
        std::fs::create_dir(&sensitive).expect("a directory to make case-sensitive");
        let enabled = Command::new("fsutil")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&sensitive)
            .arg("enable")
            .output()
            .expect("run fsutil");
        if enabled.status.success() {
            assert!(
                read_case_siblings(&sensitive, &include),
                "fsutil made {} case-sensitive, so `repo` beside `Repo` is a directory of its \
                 own",
                sensitive.display()
            );
            println!(
                "v1-case-sibling: {} is case-sensitive inside a folding directory, and `repo` \
                 kept its replacement",
                sensitive.display()
            );
        } else {
            println!(
                "v1-case-sibling: fsutil could not make {} case-sensitive ({}), so only the \
                 folding half ran here",
                sensitive.display(),
                String::from_utf8_lossy(&enabled.stdout).trim()
            );
        }
    }
}

#[test]
#[ignore = "subprocess helper"]
fn v1_accented_repository_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("v1-accented-repository");
    let tree =
        crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "v1a").expect("a scratch tree");
    let include = tree.path().join("recorded-objects.gitconfig");
    std::fs::write(&include, RECORDED_OBJECTS_INCLUDE).expect("the include");
    let dir = tree.path().join("t");
    // Adds a work tree of `repository` at `linked`, and names that tree's own Git directory.
    let linked_to = |repository: &Path, linked: &Path| {
        crate::workspace_manager::fixture::git_os(
            repository,
            &[
                OsStr::new("worktree"),
                OsStr::new("add"),
                OsStr::new("-q"),
                OsStr::new("--detach"),
                linked.as_os_str(),
            ],
        );
        PathBuf::from(case_git(linked, &["rev-parse", "--absolute-git-dir"]))
            .file_name()
            .map(|id| id.to_string_lossy().into_owned())
            .expect("the linked work tree's own Git directory")
    };
    let managed = dir.join("caf\u{e9}");
    std::fs::create_dir_all(&managed).expect("the managed repository's directory");
    let managed_blob = replaced_repository(&managed);
    let linked = dir.join("linked");
    let id = linked_to(&managed, &linked);
    // The folder that holds `café` is a repository too, with two neighbours beside `café`:
    // `lib`, and `cat`, which starts with the letters the pattern keeps of `café`.
    let parent_blob = replaced_repository(&dir);
    let neighbours: Vec<(PathBuf, String)> = ["lib", "cat"]
        .into_iter()
        .map(|name| {
            let neighbour = dir.join(name);
            std::fs::create_dir(&neighbour).expect("a neighbour's directory");
            let blob = replaced_repository(&neighbour);
            (neighbour, blob)
        })
        .collect();
    let common = std::fs::canonicalize(managed.join(".git")).expect("the common directory");
    let runner = HostRunner::for_legacy_workspace(
        ManagedRepository::new(&common, &include, GitdirRule::native()).expect("the scope"),
    );
    let named = format!("scoped to {}", managed.display());
    for (workspace, what) in [
        (&managed, "the managed repository"),
        (&linked, "its linked work tree"),
    ] {
        assert_eq!(
            gate_reads(&runner, &named, workspace, "-C", workspace, &managed_blob),
            "recorded",
            "{named}: a gate in {what} reads the objects it records"
        );
    }
    for (neighbour, blob) in &neighbours {
        assert_eq!(
            gate_reads(&runner, &named, &managed, "-C", neighbour, blob),
            "replacing",
            "{named}: a gate reads {}, a neighbour of `caf\u{e9}`, which keeps its replacements",
            neighbour.display()
        );
    }
    // `./.git` and `<folder>//.git` name the folder's own Git directory with a component
    // that is `.` or empty where `café` stands.
    let mut doubled = dir.clone().into_os_string();
    doubled.push(format!("{0}{0}.git", std::path::MAIN_SEPARATOR));
    for spelled in [Path::new(".").join(".git"), PathBuf::from(doubled)] {
        assert_eq!(
            gate_reads(&runner, &named, &dir, "--git-dir", &spelled, &parent_blob),
            "replacing",
            "{named}: a gate in {} names the Git directory of the folder that holds `caf\u{e9}` \
             as {}, and that repository keeps its replacements",
            dir.display(),
            spelled.display()
        );
    }
    let mut read = Vec::new();
    let mut same = 0_usize;
    // Where this disk keeps a spelling apart, a repository of its own there, with a linked work
    // tree, stands in for it. The decomposed spelling stands for one a filesystem would equate,
    // so it reads the recorded graph; this directory keeps case, so `CAFÉ` is a neighbour.
    for (at, (respelling, shown, apart)) in [
        ("CAF\u{c9}", "`CAF\u{c9}`", "replacing"),
        ("cafe\u{301}", "`cafe` followed by U+0301", "recorded"),
    ]
    .into_iter()
    .enumerate()
    {
        let respelled = dir.join(respelling);
        let (checkout, work_tree, blob, work_tree_id, reads, found) =
            match std::fs::create_dir(&respelled) {
                Ok(()) => {
                    let blob = replaced_repository(&respelled);
                    let work_tree = dir.join(format!("linked-{at}"));
                    let work_tree_id = linked_to(&respelled, &work_tree);
                    let found = "a directory of its own";
                    (
                        respelled.clone(),
                        work_tree,
                        blob,
                        work_tree_id,
                        apart,
                        found,
                    )
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    same += 1;
                    (
                        managed.clone(),
                        linked.clone(),
                        managed_blob.clone(),
                        id.clone(),
                        "recorded",
                        "the same directory as `caf\u{e9}`",
                    )
                }
                Err(error) => panic!("{}: {error}", respelled.display()),
            };
        let stored = respelled.join(".git");
        for (workspace, spelled, what) in [
            (&checkout, stored.clone(), "the Git directory"),
            (
                &work_tree,
                stored.join("worktrees").join(&work_tree_id),
                "the linked work tree's own Git directory",
            ),
        ] {
            assert_eq!(
                gate_reads(&runner, &named, workspace, "--git-dir", &spelled, &blob),
                reads,
                "{named}: a gate names {what} as {}, and {shown} is {found} on this disk",
                spelled.display()
            );
        }
        read.push(format!("{shown}, {found}, read `{reads}`"));
    }
    if std::env::var_os("UPSTROKE_TEST_TEMP_FOLDS_CASE").is_some_and(|value| value == "1") {
        assert!(
            same >= 1,
            "UPSTROKE_TEST_TEMP_FOLDS_CASE=1 declares that {} folds case, but neither `CAF\u{c9}` \
             nor `cafe` followed by U+0301 reaches `caf\u{e9}`",
            dir.display()
        );
    }
    println!(
        "v1-accented-repository: in {}, `caf\u{e9}` and its linked work tree read the recorded \
         graph, `lib`, `cat` and the repository of the folder that holds them kept their \
         replacements, and {}",
        dir.display(),
        read.join("; ")
    );
    for (at, name) in ["\u{43f}\u{440}\u{43e}\u{435}\u{43a}\u{442}", "..\u{df}"]
        .into_iter()
        .enumerate()
    {
        read_beside_a_name_without_an_ascii_letter(
            &tree.path().join(format!("n{at}")),
            name,
            &include,
        );
    }
}

/// Scopes a runner to a repository `name`, which has a linked work tree, and another to a separate
/// Git directory of that name, each in a folder of its own under `tree`. The pattern of a name
/// without an ASCII letter keeps none, so it must ask for what the name does hold, a byte outside
/// printable ASCII or the dots before it: neither `lib` beside the repository nor a checkout
/// `other/worktrees` beside the Git directory is reached.
fn read_beside_a_name_without_an_ascii_letter(tree: &Path, name: &str, include: &Path) {
    let made = |repository: &Path| {
        std::fs::create_dir_all(repository).expect("a repository's directory");
        replaced_repository(repository)
    };
    let scoped = |common: &Path| {
        let common = std::fs::canonicalize(common).expect("the managed Git directory");
        let scope = ManagedRepository::new(&common, include, GitdirRule::native());
        let named = format!("scoped to {}", common.display());
        (
            HostRunner::for_legacy_workspace(scope.expect("the scope")),
            named,
        )
    };
    let dir = tree.join("c");
    let (managed, lib) = (dir.join(name), dir.join("lib"));
    let (managed_blob, lib_blob) = (made(&managed), made(&lib));
    let linked = dir.join("linked");
    crate::workspace_manager::fixture::git_os(
        &managed,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-q"),
            OsStr::new("--detach"),
            linked.as_os_str(),
        ],
    );
    let (runner, named) = scoped(&managed.join(".git"));
    for (workspace, what) in [
        (&managed, "the managed repository"),
        (&linked, "its linked work tree"),
    ] {
        assert_eq!(
            gate_reads(&runner, &named, workspace, "-C", workspace, &managed_blob),
            "recorded",
            "{named}: a gate in {what} reads the objects it records"
        );
    }
    assert_eq!(
        gate_reads(&runner, &named, &managed, "-C", &lib, &lib_blob),
        "replacing",
        "{named}: a gate reads {}, beside the managed repository, which keeps its replacements",
        lib.display()
    );
    let dir = tree.join("s");
    let (checkout, other) = (dir.join("checkout"), dir.join("other").join("worktrees"));
    let separate = dir.join(name);
    std::fs::create_dir_all(&checkout).expect("the checkout's directory");
    crate::workspace_manager::fixture::git_os(
        &checkout,
        &[
            OsStr::new("init"),
            OsStr::new("-q"),
            OsStr::new("--separate-git-dir"),
            separate.as_os_str(),
        ],
    );
    let (checkout_blob, other_blob) = (made(&checkout), made(&other));
    let (runner, named) = scoped(&separate);
    assert_eq!(
        gate_reads(&runner, &named, &checkout, "-C", &checkout, &checkout_blob),
        "recorded",
        "{named}: a gate in {}, the checkout of the managed Git directory, reads the objects it \
         records",
        checkout.display()
    );
    assert_eq!(
        gate_reads(&runner, &named, &checkout, "-C", &other, &other_blob),
        "replacing",
        "{named}: a gate reads {}, an ordinary checkout whose path differs from a linked work \
         tree's Git directory only in `other`, which keeps its replacements",
        other.display()
    );
}

#[test]
#[ignore = "subprocess helper"]
fn environment_dump_helper() {
    if std::env::var_os("UPSTROKE_ENV_DUMP").is_none() {
        return;
    }
    let mut entries: Vec<String> = std::env::vars_os()
        .map(|(key, value)| format!("{}={}", key.to_string_lossy(), value.to_string_lossy()))
        .collect();
    entries.sort();
    println!("<<ENV");
    for entry in entries {
        println!("{entry}");
    }
    println!("ENV>>");
}

#[test]
fn a_probe_child_and_an_execution_child_of_one_adapter_carry_the_same_environment() {
    let agent = AgentId::new(claude::ADAPTER_ID);
    let mut base = synthetic_base();
    base.push((os("UPSTROKE_BASE_SENTINEL"), os("base-only-value")));
    let runner =
        HostRunner::new().with_environment(HostEnvironment::with_base(base, KeyCase::current()));
    let command = CommandSpec {
        program: std::env::current_exe()
            .expect("test executable")
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "environment_dump_helper".to_owned(),
            "--ignored".to_owned(),
            "--nocapture".to_owned(),
        ],
        env: vec![
            ("UPSTROKE_ENV_DUMP".to_owned(), "1".to_owned()),
            (
                "UPSTROKE_OVERLAY_SENTINEL".to_owned(),
                "overlay-only-value".to_owned(),
            ),
        ],
        stdin: Vec::new(),
        settings_file: None,
    };
    let probe = crate::agent::probe_request(
        claude::ADAPTER_ID,
        command.clone(),
        1,
        Duration::from_secs(120),
    )
    .expect("production builds the probe request");
    let workspace = scratch("probe-parity");
    let execution = crate::runner::worker_request(
        command,
        workspace.clone(),
        agent,
        Duration::from_secs(120),
        worker_invocation(),
    );

    let probe_environment = dumped_environment(&runner, &probe);
    let execution_environment = dumped_environment(&runner, &execution);
    let _ = std::fs::remove_dir_all(&workspace);

    for (label, environment) in [
        ("probe", &probe_environment),
        ("execution", &execution_environment),
    ] {
        assert!(
            environment.contains(&"UPSTROKE_BASE_SENTINEL=base-only-value".to_owned()),
            "the {label} child did not inherit the runner's base: {environment:?}"
        );
        assert!(
            environment.contains(&"UPSTROKE_OVERLAY_SENTINEL=overlay-only-value".to_owned()),
            "the {label} child did not receive the adapter's overlay: {environment:?}"
        );
        assert!(
            environment.len() >= 5,
            "the {label} child carried almost nothing, so equality below is \
             equality between two absences: {environment:?}"
        );
    }
    assert_eq!(
        probe_environment, execution_environment,
        "pre-flight certified an environment the attempt will not run in"
    );
}

#[test]
fn the_host_runner_reports_the_common_dir_its_child_is_started_with() {
    let workspace = scratch("composed-common-dir");
    let gate = |overlay: Vec<(&str, &str)>| {
        crate::runner::gate_request(
            dump_command(&overlay),
            workspace.clone(),
            Duration::from_secs(120),
            gate_invocation(),
        )
    };
    let over = |base: Vec<(OsString, OsString)>, case: KeyCase| {
        HostRunner::new().with_environment(HostEnvironment::with_base(base, case))
    };
    let (base_common, overlay_common, first_common, second_common) = if cfg!(windows) {
        (
            r"C:\base\common",
            r"C:\overlay\common",
            r"C:\first\common",
            r"C:\second\common",
        )
    } else {
        (
            "/base/common",
            "/overlay/common",
            "/first/common",
            "/second/common",
        )
    };
    for (label, base_value, overlay_value, expected) in [
        (
            "a value in the base",
            Some(base_common),
            None,
            Some(base_common),
        ),
        (
            "an overlay's value over the base's",
            Some(base_common),
            Some(overlay_common),
            Some(overlay_common),
        ),
        ("no value anywhere", None, None, None),
    ] {
        let mut base = synthetic_base();
        if let Some(value) = base_value {
            base.push((os(COMMON_DIR), os(value)));
        }
        let runner = over(base, KeyCase::current());
        let request = gate(
            overlay_value
                .map(|value| (COMMON_DIR, value))
                .into_iter()
                .collect(),
        );
        assert_eq!(
            runner.composed_common_dir(&request),
            expected.map_or(ComposedCommonDir::Absent, |value| {
                ComposedCommonDir::Present(os(value))
            }),
            "{label}: the report"
        );
        assert_eq!(
            received_common_dir(&runner, &request),
            expected
                .map(|value| format!("{COMMON_DIR}={value}"))
                .into_iter()
                .collect::<Vec<_>>(),
            "{label}: what the child received"
        );
    }

    let (_held, repository) = managed_repository();
    std::fs::write(repository.include(), RECORDED_OBJECTS_INCLUDE)
        .expect("the include, without which a role of the runner that holds it never starts");
    let held = repository.common_dir().as_os_str().to_os_string();
    let relative = || {
        let mut base = synthetic_base();
        base.push((os(COMMON_DIR), os("../../common")));
        base
    };
    let with_repository = HostRunner::new().with_environment(
        HostEnvironment::with_base(relative(), KeyCase::current())
            .reading(ObjectGraph::RecordedIn(repository.clone())),
    );
    let without_repository = over(relative(), KeyCase::current());
    let request = gate(Vec::new());
    assert_eq!(
        (
            with_repository.composed_common_dir(&request),
            without_repository.composed_common_dir(&request),
        ),
        (
            ComposedCommonDir::Present(held.clone()),
            ComposedCommonDir::Unknown,
        ),
        "a relative value: the reports with its repository held and with none held"
    );
    assert_eq!(
        received_common_dir(&with_repository, &request),
        vec![format!("{COMMON_DIR}={}", held.to_string_lossy())],
        "a relative value, its repository held: what the child received"
    );
    match without_repository.run_blocking(&request) {
        Err(refusal) => assert!(
            refusal.fate == ProcessFate::NeverStarted
                && refusal.source.to_string().contains(COMMON_DIR),
            "a relative value, no repository held: the same composition refuses the run: {refusal}"
        ),
        Ok(output) => panic!("a relative value, no repository held: the run started: {output:?}"),
    }

    let mut base = synthetic_base();
    base.push((os(COMMON_DIR), os(first_common)));
    base.push((os(COMMON_DIR), os(second_common)));
    let runner = over(base, KeyCase::current());
    let request = gate(Vec::new());
    assert_eq!(
        runner.composed_common_dir(&request),
        ComposedCommonDir::Present(os(second_common)),
        "a repeated name: the report reads the entry the child receives"
    );
    assert_eq!(
        received_common_dir(&runner, &request),
        vec![format!("{COMMON_DIR}={second_common}")],
        "a repeated name: the later entry is the child's"
    );

    let runner = over(synthetic_base(), KeyCase::current());
    let refused = gate(vec![("PATH", "/elsewhere")]);
    assert_eq!(
        runner.composed_common_dir(&refused),
        ComposedCommonDir::Unknown,
        "a composition that refuses reports nothing"
    );
    assert!(
        runner.run_blocking(&refused).is_err(),
        "and the same composition refuses that request's run"
    );

    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt as _;

        let mut base = synthetic_base();
        base.push((os("git_common_dir"), os("/lower/common")));
        let runner = over(base, KeyCase::Insensitive);
        let request = gate(Vec::new());
        assert_eq!(
            runner.composed_common_dir(&request),
            ComposedCommonDir::Absent,
            "a name the platform's rule does not match is not the variable the child's Git reads"
        );
        let dumped = dumped_environment(&runner, &request);
        assert!(
            dumped
                .iter()
                .any(|entry| entry == "git_common_dir=/lower/common")
                && !dumped
                    .iter()
                    .any(|entry| entry.starts_with(&format!("{COMMON_DIR}="))),
            "the child received the lowercase name and not the variable: {dumped:?}"
        );

        let value = OsString::from_vec(b"/not/utf-8/\xff/common".to_vec());
        let mut base = synthetic_base();
        base.push((os(COMMON_DIR), value.clone()));
        let runner = over(base, KeyCase::current());
        assert_eq!(
            runner.composed_common_dir(&request),
            ComposedCommonDir::Present(value),
            "the value as composed, byte for byte"
        );
    }
    let _ = std::fs::remove_dir_all(&workspace);
}

#[test]
fn every_credential_supplied_role_composes_one_environment_per_binding() {
    let workspace = scratch("binding-parity");
    let mut base = synthetic_base();
    base.push((os("UPSTROKE_BASE_SENTINEL"), os("base-only-value")));
    for (_, key) in CREDENTIAL_LOCATIONS {
        base.push((os(key), os(&format!("/host/{key}"))));
    }
    let runner =
        HostRunner::new().with_environment(HostEnvironment::with_base(base, KeyCase::current()));

    let command = CommandSpec {
        program: std::env::current_exe()
            .expect("test executable")
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "environment_dump_helper".to_owned(),
            "--ignored".to_owned(),
            "--nocapture".to_owned(),
        ],
        env: vec![
            ("UPSTROKE_ENV_DUMP".to_owned(), "1".to_owned()),
            (
                "UPSTROKE_OVERLAY_SENTINEL".to_owned(),
                "overlay-only-value".to_owned(),
            ),
        ],
        stdin: Vec::new(),
        settings_file: None,
    };

    let bound: Vec<ExecutionRole> = ExecutionRole::all()
        .into_iter()
        .filter(supplies_credentials)
        .collect();
    assert_eq!(
        bound.len(),
        3,
        "`supplies_credentials` names three roles: {bound:?}"
    );

    let mut cells = 0_usize;
    for (id, key) in CREDENTIAL_LOCATIONS {
        let agent = AgentId::new(*id);
        let mut per_role: Vec<(String, Vec<String>)> = Vec::new();
        for role in &bound {
            let request = match role {
                ExecutionRole::Probe(ProbeTarget::Agent(_)) => {
                    crate::agent::probe_request(id, command.clone(), 1, Duration::from_secs(120))
                        .expect("production builds the probe request")
                }
                ExecutionRole::Implement => crate::runner::worker_request(
                    command.clone(),
                    workspace.clone(),
                    agent.clone(),
                    Duration::from_secs(120),
                    worker_invocation(),
                ),
                ExecutionRole::Review => crate::runner::review_request(
                    command.clone(),
                    workspace.clone(),
                    agent.clone(),
                    Duration::from_secs(120),
                    review_invocation(),
                ),
                other => panic!("`supplies_credentials` grew a role with no builder: {other}"),
            };
            assert_eq!(
                request.agent.as_ref(),
                Some(&agent),
                "{role}: production binds this role to the agent"
            );
            let environment = dumped_environment(&runner, &request);
            assert!(
                environment.contains(&"UPSTROKE_BASE_SENTINEL=base-only-value".to_owned()),
                "{id}/{role}: the base did not reach the child: {environment:?}"
            );
            assert!(
                environment.contains(&"UPSTROKE_OVERLAY_SENTINEL=overlay-only-value".to_owned()),
                "{id}/{role}: the overlay did not reach the child: {environment:?}"
            );
            assert!(
                environment
                    .iter()
                    .any(|line| line.starts_with(&format!("{key}="))),
                "{id}/{role}: no `{key}` reached the child, so pre-flight certifies \
                 a different credential location than the spending process: {environment:?}"
            );
            per_role.push((role.to_string(), environment));
            cells += 1;
        }

        let (first_role, first) = &per_role[0];
        for (role, environment) in &per_role[1..] {
            assert_eq!(
                environment, first,
                "{id}: `{role}` composes a different environment than `{first_role}`, \
                 so pre-flight certifies an environment that will not spend"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&workspace);
    assert_eq!(
        cells, 9,
        "three bound roles x three bindings with a credential location"
    );
}

const BASE_WITNESS: &[(&str, &str)] = &[
    ("UPSTROKE_PR4_BASE_WITNESS", "café=;value"),
    ("UPSTROKE_PR4_DRIVE_CWD_SENTINEL", "=D:=D:\\base;café"),
];

#[test]
#[ignore = "subprocess helper"]
fn base_witness_helper() {
    if std::env::var_os(BASE_WITNESS[0].0).is_none() {
        return;
    }
    let base = HostEnvironment::from_process();

    let expected: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    assert_eq!(
        base.base().len(),
        expected.len(),
        "from_process dropped or invented an entry in the child"
    );
    assert_eq!(
        base.base(),
        expected.as_slice(),
        "entry for entry, in a child whose environment this test chose"
    );

    let composed = base
        .compose(&ExecutionRole::Gate, None, None, &[])
        .expect("compose");
    for (key, want) in BASE_WITNESS {
        assert_eq!(
            base.base()
                .iter()
                .find(|(name, _)| name == OsStr::new(key))
                .map(|(_, value)| value.clone()),
            Some(OsString::from(*want)),
            "`{key}` never reached the composed base"
        );
        assert_eq!(
            value(&composed, key, KeyCase::current()),
            Some(OsStr::new(*want)),
            "`{key}` was lost composing a gate"
        );
    }
}

#[test]
fn the_base_of_a_process_environment_is_the_process_environment() {
    let expected: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let base = HostEnvironment::from_process();
    assert_eq!(base.case(), KeyCase::current());
    assert!(
        !expected.is_empty(),
        "a process with no environment cannot witness this"
    );
    assert_eq!(
        base.base().len(),
        expected.len(),
        "from_process dropped or invented an entry"
    );
    assert_eq!(
        base.base(),
        expected.as_slice(),
        "entry for entry, in order"
    );

    let mut child = Command::new(std::env::current_exe().expect("test executable"));
    child.args([
        "runner::host::tests::base_witness_helper",
        "--ignored",
        "--exact",
    ]);
    for (key, value) in BASE_WITNESS {
        child.env(key, value);
    }
    let out = child.output().expect("spawn the base-witness helper");
    let report = String::from_utf8_lossy(&out.stdout);
    assert!(
        report.contains("1 passed"),
        "the helper did not run, so this witnesses nothing: {}",
        report.trim()
    );
    assert!(
        out.status.success(),
        "an inherited variable did not survive collection into the base: {}\n{report}",
        out.status
    );
}

#[test]
fn a_worker_request_with_a_profile_hands_its_agent_that_directory_as_claude_config_dir() {
    let workspace = scratch("profiled-worker");
    let profile = scratch("pool-profile");
    let runner = HostRunner::new().with_environment(HostEnvironment::with_base(
        synthetic_base(),
        KeyCase::current(),
    ));
    let request = crate::runner::worker_request(
        dump_command(&[]),
        workspace.clone(),
        fixture_agent(),
        Duration::from_secs(120),
        worker_invocation(),
    )
    .with_credential_profile(profile.clone());

    let environment = dumped_environment(&runner, &request);
    let _ = std::fs::remove_dir_all(&workspace);
    let _ = std::fs::remove_dir_all(&profile);

    assert_eq!(
        handed_config_dirs(&environment),
        vec![profile.to_string_lossy()],
        "the worker's agent was not handed its pool's profile, and only that, as its \
         credential location: {environment:?}"
    );
    assert!(
        !environment
            .iter()
            .any(|entry| entry.contains("/home/upstroke/.claude")),
        "the coordinator's own credential location reached a worker that carries a profile: \
         {environment:?}"
    );
}

#[test]
fn the_same_worker_request_with_no_profile_hands_its_agent_the_coordinators_claude_config_dir() {
    let workspace = scratch("unprofiled-worker");
    let runner = HostRunner::new().with_environment(HostEnvironment::with_base(
        synthetic_base(),
        KeyCase::current(),
    ));
    let request = crate::runner::worker_request(
        dump_command(&[]),
        workspace.clone(),
        fixture_agent(),
        Duration::from_secs(120),
        worker_invocation(),
    );
    assert_eq!(
        request.credential_profile, None,
        "production's worker builder carries no profile"
    );

    let environment = dumped_environment(&runner, &request);
    let _ = std::fs::remove_dir_all(&workspace);

    assert_eq!(
        handed_config_dirs(&environment),
        vec!["/home/upstroke/.claude"],
        "a worker with no profile was not handed the coordinator's own credential location: \
         {environment:?}"
    );
}

#[test]
fn a_gate_request_carrying_a_profile_hands_its_child_no_credential_location() {
    let workspace = scratch("profiled-gate");
    let profile = scratch("gate-pool-profile");
    let runner = HostRunner::new().with_environment(HostEnvironment::with_base(
        synthetic_base(),
        KeyCase::current(),
    ));
    let gate = crate::runner::gate_request(
        dump_command(&[]),
        workspace.clone(),
        Duration::from_secs(120),
        gate_invocation(),
    );
    let mut rows = 0_usize;
    for (shape, request) in [
        ("the gate production builds", gate.clone()),
        (
            "a gate that also names an agent",
            RunnerRequest {
                agent: Some(fixture_agent()),
                ..gate
            },
        ),
    ] {
        let request = request.with_credential_profile(profile.clone());
        let environment = dumped_environment(&runner, &request);
        assert!(
            environment.iter().any(|entry| entry == "LANG=C.UTF-8"),
            "{shape}: the gate child did not receive the base, so the absences below are \
             the absences of an empty environment: {environment:?}"
        );
        for (_, key) in CREDENTIAL_LOCATIONS {
            assert!(
                !environment
                    .iter()
                    .any(|entry| entry.starts_with(&format!("{key}="))),
                "{shape}: a gate child was handed `{key}`: {environment:?}"
            );
        }
        assert!(
            !environment
                .iter()
                .any(|entry| entry.contains(&*profile.to_string_lossy())),
            "{shape}: the pool's profile reached a gate child: {environment:?}"
        );
        rows += 1;
    }
    let _ = std::fs::remove_dir_all(&workspace);
    let _ = std::fs::remove_dir_all(&profile);
    assert_eq!(rows, 2, "both gate shapes");
}

#[test]
fn supervision_parity_tests() {
    let workspace = scratch("parity");
    let shell = native();
    let runner = HostRunner::new();
    let mut codes = BTreeSet::new();
    let mut stdouts = BTreeSet::new();
    let mut stderr_nonempty = 0_usize;
    let mut timed_out = BTreeSet::new();

    for fixture in parity_fixtures() {
        let mut direct = shell.command(fixture.script);
        direct.current_dir(&workspace);
        let direct_started = std::time::Instant::now();
        let expected = proc::test_support::run_with_timeout(direct, fixture.stdin, fixture.timeout)
            .unwrap_or_else(|error| panic!("{}: direct supervision: {error}", fixture.name));
        let direct_elapsed = direct_started.elapsed();

        let template = shell.command(fixture.script);
        let command = CommandSpec {
            program: template.get_program().to_string_lossy().into_owned(),
            args: template
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            env: Vec::new(),
            stdin: fixture.stdin.as_bytes().to_vec(),
            settings_file: None,
        };
        let request = RunnerRequest {
            command,
            workspace: workspace.clone(),
            role: ExecutionRole::Gate,
            timeout: fixture.timeout,
            agent: None,
            invocation: gate_invocation(),
            credential_profile: None,
        };
        let started = std::time::Instant::now();
        let actual = runner
            .run_blocking(&request)
            .unwrap_or_else(|error| panic!("{}: runner supervision: {error}", fixture.name));
        let elapsed = started.elapsed();

        assert_eq!(actual.code, expected.code, "{}: exit code", fixture.name);
        assert_eq!(actual.stdout, expected.stdout, "{}: stdout", fixture.name);
        assert_eq!(actual.stderr, expected.stderr, "{}: stderr", fixture.name);
        assert_eq!(
            actual.timed_out, expected.timed_out,
            "{}: timed_out",
            fixture.name
        );
        assert_eq!(
            actual.output_limited, expected.output_limited,
            "{}: output_limited",
            fixture.name
        );
        for (what, measured, bound) in [
            ("the runner", actual.duration, elapsed),
            ("direct supervision", expected.duration, direct_elapsed),
        ] {
            assert!(
                measured > Duration::ZERO,
                "{}: {what} reported a zero duration",
                fixture.name
            );
            assert!(
                measured <= bound,
                "{}: {what} reported {measured:?} for a call this test measured at {bound:?}",
                fixture.name
            );
            if let Some(floor) = fixture.floor {
                assert!(
                    measured >= floor,
                    "{}: {what} reported {measured:?}, less than the {floor:?} this child \
                     cannot have finished sooner than",
                    fixture.name
                );
            }
        }

        codes.insert(expected.code);
        stdouts.insert(expected.stdout.trim().to_owned());
        if !expected.stderr.trim().is_empty() {
            stderr_nonempty += 1;
        }
        timed_out.insert(expected.timed_out);
    }

    let _ = std::fs::remove_dir_all(&workspace);
    assert!(codes.len() >= 3, "distinct exit codes: {codes:?}");
    assert!(stdouts.len() >= 3, "distinct stdout values: {stdouts:?}");
    assert!(stderr_nonempty >= 1, "no fixture wrote to stderr");
    assert_eq!(timed_out.len(), 2, "both timeout outcomes are exercised");
    assert_eq!(
        parity_fixtures()
            .iter()
            .filter(|fixture| fixture.floor.is_some())
            .count(),
        2,
        "the fixtures that pin duration from below"
    );
}

fn transparency_shim(dir: &Path, name: &str) -> String {
    std::fs::create_dir_all(dir).expect("create the shim directory");
    let path = dir.join(name);
    let mut script = String::new();
    if cfg!(windows) {
        script.push_str("@echo off\r\n");
        for line in TRANSPARENT_STDOUT {
            script.push_str(&format!("echo {line}\r\n"));
        }
        for line in TRANSPARENT_STDERR {
            script.push_str(&format!("1>&2 echo {line}\r\n"));
        }
        script.push_str("exit /b 0\r\n");
    } else {
        script.push_str("#!/bin/sh\n");
        for line in TRANSPARENT_STDOUT {
            script.push_str(&format!("printf '%s\\n' '{line}'\n"));
        }
        for line in TRANSPARENT_STDERR {
            script.push_str(&format!("printf '%s\\n' '{line}' 1>&2\n"));
        }
        script.push_str("exit 0\n");
    }
    write_shim(&path, &script);
    path.to_str()
        .expect("a scratch path this crate can name")
        .to_owned()
}

#[test]
fn the_runner_returns_the_childs_whole_output_for_every_production_request_shape() {
    let root = scratch("transparency");
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let shim = transparency_shim(
        &root,
        if cfg!(windows) {
            "upstroke-transparency.cmd"
        } else {
            "upstroke-transparency"
        },
    );
    let runner = HostRunner::new();

    let mut cells = 0_usize;
    let mut roles = BTreeSet::new();
    let mut agents = BTreeSet::new();
    let mut argv_heads = BTreeSet::new();

    for adapter in crate::agent::ADAPTERS {
        let id = adapter.id();
        for (what, args) in [
            ("fresh", build_args_for(id, None)),
            ("resumed", build_args_for(id, Some("session-1"))),
        ] {
            let command = CommandSpec {
                program: shim.clone(),
                args: args.clone(),
                env: Vec::new(),
                stdin: b"the materialized prompt\n".to_vec(),
                settings_file: None,
            };
            for (role_name, request) in [
                (
                    "Implement",
                    crate::runner::worker_request(
                        command.clone(),
                        workspace.clone(),
                        crate::runner::AgentId::new(id),
                        crate::engine::DEFAULT_ATTEMPT_TIMEOUT,
                        worker_invocation(),
                    ),
                ),
                (
                    "Review",
                    crate::runner::review_request(
                        command.clone(),
                        workspace.clone(),
                        crate::runner::AgentId::new(id),
                        crate::config::DEFAULT_REVIEW_PASS_TIMEOUT,
                        review_invocation(),
                    ),
                ),
            ] {
                let cell = format!("{id}/{what}/{role_name}");
                let output = runner
                    .run_blocking(&request)
                    .unwrap_or_else(|error| panic!("{cell}: {error}"));
                assert_transparent(&cell, &output);
                roles.insert(role_name);
                agents.insert(id);
                argv_heads.insert(args.first().cloned().unwrap_or_default());
                cells += 1;
            }
        }
    }

    for adapter in crate::agent::ADAPTERS {
        let request = crate::agent::probe_request(
            adapter.id(),
            CommandSpec {
                program: shim.clone(),
                args: vec!["--version".to_owned()],
                env: Vec::new(),
                stdin: Vec::new(),
                settings_file: None,
            },
            0,
            AGENT_PROBE_TIMEOUT,
        )
        .expect("a probe identity for a shipped adapter");
        let cell = format!("{}/probe", adapter.id());
        let output = runner
            .run_blocking(&request)
            .unwrap_or_else(|error| panic!("{cell}: {error}"));
        assert_transparent(&cell, &output);
        roles.insert("Probe");
        argv_heads.insert("--version".to_owned());
        cells += 1;
    }

    let script = if cfg!(windows) {
        TRANSPARENT_STDOUT
            .iter()
            .map(|line| format!("echo {line}"))
            .chain(
                TRANSPARENT_STDERR
                    .iter()
                    .map(|line| format!("1>&2 echo {line}")),
            )
            .collect::<Vec<_>>()
            .join("& ")
    } else {
        TRANSPARENT_STDOUT
            .iter()
            .map(|line| format!("printf '%s\\n' '{line}'"))
            .chain(
                TRANSPARENT_STDERR
                    .iter()
                    .map(|line| format!("printf '%s\\n' '{line}' 1>&2")),
            )
            .collect::<Vec<_>>()
            .join("; ")
    };
    let request = crate::runner::gate_request(
        native().spec(&script),
        workspace.clone(),
        crate::config::DEFAULT_GATE_TIMEOUT,
        gate_invocation(),
    );
    let output = runner.run_blocking(&request).expect("the gate role");
    assert_transparent("gate/shell", &output);
    roles.insert("Gate");
    cells += 1;

    let _ = std::fs::remove_dir_all(&root);

    assert_eq!(
        cells, 21,
        "4 adapters x 2 shapes x 2 roles, 4 probes, 1 gate"
    );
    assert_eq!(roles.len(), 4, "four roles: {roles:?}");
    assert_eq!(agents.len(), 4, "all four shipped bindings: {agents:?}");
    assert!(
        argv_heads.contains("exec"),
        "Codex's own subcommand must be among the argument vectors sent: {argv_heads:?}"
    );
    assert!(
        argv_heads.len() >= 3,
        "the argument vector is an axis, not a constant: {argv_heads:?}"
    );
}

#[test]
fn the_runner_bounds_output_at_the_same_allowance_the_direct_funnel_does() {
    const EXPECTED_LIMIT: usize = 16 * 1024 * 1024;
    const HELPER_BUDGET: usize = 64 * 1024 * 1024;
    const {
        assert!(
            HELPER_BUDGET > EXPECTED_LIMIT,
            "the helper must be able to overrun the allowance under test"
        );
    }
    let budget = HELPER_BUDGET.to_string();
    let exe = std::env::current_exe().expect("test executable");
    let helper_args = ["excessive_output_helper", "--ignored", "--nocapture"];

    let mut direct = Command::new(&exe);
    direct
        .args(helper_args)
        .env("UPSTROKE_EXCESSIVE_OUTPUT_HELPER", &budget);
    let started = std::time::Instant::now();
    let direct = proc::test_support::run_with_timeout(direct, "", Duration::from_secs(120))
        .expect("direct supervision of a noisy child");
    let direct_elapsed = started.elapsed();

    let workspace = scratch("output-limit");
    let request = RunnerRequest {
        command: CommandSpec {
            program: exe.to_string_lossy().into_owned(),
            args: helper_args.iter().map(|arg| (*arg).to_owned()).collect(),
            env: vec![(
                "UPSTROKE_EXCESSIVE_OUTPUT_HELPER".to_owned(),
                budget.clone(),
            )],
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: workspace.clone(),
        role: ExecutionRole::Gate,
        timeout: Duration::from_secs(120),
        agent: None,
        invocation: gate_invocation(),
        credential_profile: None,
    };
    let started = std::time::Instant::now();
    let routed = HostRunner::new()
        .run_blocking(&request)
        .expect("runner supervision of a noisy child");
    let routed_elapsed = started.elapsed();
    let _ = std::fs::remove_dir_all(&workspace);

    for (name, output, elapsed) in [
        ("direct", &direct, direct_elapsed),
        ("routed", &routed, routed_elapsed),
    ] {
        assert!(
            output.output_limited,
            "{name}: the funnel did not bound this child's output: {output:?}"
        );
        assert!(!output.timed_out, "{name}: this is not a timeout");
        assert!(
            output.code.is_none(),
            "{name}: an output-limited tree is terminated, not exited"
        );
        assert!(
            output.stdout.len() <= EXPECTED_LIMIT,
            "{name}: captured {} bytes, more than the 16 MiB allowance",
            output.stdout.len()
        );
        assert!(
            output.stdout.len() >= EXPECTED_LIMIT / 2,
            "{name}: captured only {} bytes, so the allowance under test is not 16 MiB",
            output.stdout.len()
        );
        assert!(
            elapsed < Duration::from_secs(60),
            "{name}: the tree was not terminated promptly: {elapsed:?}"
        );
    }
}

#[test]
fn the_runner_executes_in_the_requested_workspace() {
    let workspace = scratch("cwd");
    let marker = workspace.join("marker.txt");
    let shell = native();
    let template = shell.command("echo here > marker.txt");
    let request = RunnerRequest {
        command: CommandSpec {
            program: template.get_program().to_string_lossy().into_owned(),
            args: template
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: workspace.clone(),
        role: ExecutionRole::Gate,
        timeout: Duration::from_secs(30),
        agent: None,
        invocation: gate_invocation(),
        credential_profile: None,
    };
    let output = HostRunner::new().run_blocking(&request).expect("run");
    assert_eq!(output.code, Some(0), "{output:?}");
    assert!(marker.exists(), "the child did not run in the workspace");
    let _ = std::fs::remove_dir_all(&workspace);
}

#[test]
fn the_overlay_reaches_the_child_and_a_reserved_key_never_gets_that_far() {
    let workspace = scratch("overlay");
    let shell = native();
    let script = if cfg!(windows) {
        "echo [%UPSTROKE_OVERLAY_PROBE%]"
    } else {
        "echo \"[$UPSTROKE_OVERLAY_PROBE]\""
    };
    let template = shell.command(script);
    let spec = CommandSpec {
        program: template.get_program().to_string_lossy().into_owned(),
        args: template
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
        env: vec![("UPSTROKE_OVERLAY_PROBE".to_owned(), "reached".to_owned())],
        stdin: Vec::new(),
        settings_file: None,
    };
    let request = RunnerRequest {
        command: spec.clone(),
        workspace: workspace.clone(),
        role: ExecutionRole::Gate,
        timeout: Duration::from_secs(30),
        agent: None,
        invocation: gate_invocation(),
        credential_profile: None,
    };
    let output = HostRunner::new().run_blocking(&request).expect("run");
    assert!(
        output.stdout.contains("[reached]"),
        "the overlay did not reach the child: {output:?}"
    );

    let hijack = RunnerRequest {
        command: CommandSpec {
            env: vec![("PATH".to_owned(), "/nowhere".to_owned())],
            ..spec
        },
        ..request
    };
    let error = HostRunner::new()
        .run_blocking(&hijack)
        .expect_err("a reserved key must be refused before any spawn");
    assert!(error.to_string().contains("PATH"), "{error}");
    let _ = std::fs::remove_dir_all(&workspace);
}

#[test]
fn a_gate_child_is_told_where_no_agents_credentials_live() {
    let workspace = scratch("credential-scope");
    let shell = native();
    let script = if cfg!(windows) {
        "echo [%CODEX_HOME%][%CLAUDE_CONFIG_DIR%][%COPILOT_HOME%]"
    } else {
        "echo \"[$CODEX_HOME][$CLAUDE_CONFIG_DIR][$COPILOT_HOME]\""
    };
    let template = shell.command(script);
    let spec = CommandSpec {
        program: template.get_program().to_string_lossy().into_owned(),
        args: template
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
        env: Vec::new(),
        stdin: Vec::new(),
        settings_file: None,
    };
    let runner = HostRunner::new().with_environment(HostEnvironment::with_base(
        synthetic_base()
            .into_iter()
            .filter(|(name, _)| !KeyCase::current().same_key(name, OsStr::new("PATH")))
            .chain(std::env::vars_os().filter(|(name, _)| {
                KeyCase::current().same_key(name, OsStr::new("PATH"))
                    || KeyCase::current().same_key(name, OsStr::new("SYSTEMROOT"))
                    || KeyCase::current().same_key(name, OsStr::new("COMSPEC"))
            }))
            .collect(),
        KeyCase::current(),
    ));
    let request = RunnerRequest {
        command: spec.clone(),
        workspace: workspace.clone(),
        role: ExecutionRole::Gate,
        timeout: Duration::from_secs(30),
        agent: Some(AgentId::new(codex::ADAPTER_ID)),
        invocation: gate_invocation(),
        credential_profile: None,
    };
    let gate = runner.run_blocking(&request).expect("gate runs");
    assert_eq!(gate.code, Some(0), "{gate:?}");
    for value in [
        "/home/upstroke/.codex",
        "/home/upstroke/.claude",
        "/home/upstroke/.copilot",
    ] {
        assert!(
            !gate.stdout.contains(value),
            "a gate child was told where credentials live: {:?}",
            gate.stdout
        );
    }

    let worker = runner
        .run_blocking(&RunnerRequest {
            role: ExecutionRole::Implement,
            ..request
        })
        .expect("worker runs");
    assert_eq!(worker.code, Some(0), "{worker:?}");
    assert!(
        worker.stdout.contains("/home/upstroke/.codex"),
        "the worker was not told where its own credentials live: {:?}",
        worker.stdout
    );
    for value in ["/home/upstroke/.claude", "/home/upstroke/.copilot"] {
        assert!(
            !worker.stdout.contains(value),
            "a codex worker was told where another agent's credentials live: {:?}",
            worker.stdout
        );
    }
    let _ = std::fs::remove_dir_all(&workspace);
}

const MISSING_SHELL: ShellKind = ShellKind::Pwsh;

const MISSING_SHELL_MARKER: &str = "UPSTROKE_MISSING_SHELL_PROBE";

const MISSING_SHELL_OK: &str = "<<MISSING-SHELL-REFUSED";

#[test]
#[ignore = "subprocess helper"]
fn shell_probe_missing_shell_helper() {
    if std::env::var_os(MISSING_SHELL_MARKER).is_none() {
        return;
    }

    let path = std::env::var_os("PATH").expect("the parent supplies a PATH");
    let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    assert_eq!(dirs.len(), 1, "PATH must be one directory: {dirs:?}");
    assert!(dirs[0].is_dir(), "{} is not a directory", dirs[0].display());
    assert_eq!(
        std::fs::read_dir(&dirs[0])
            .expect("read the empty PATH directory")
            .count(),
        0,
        "the one directory on PATH is not empty: {}",
        dirs[0].display()
    );

    #[cfg(windows)]
    for dir in windows_program_search_dirs() {
        let candidate = dir.join(format!("{}.exe", MISSING_SHELL.program()));
        assert!(
            !candidate.exists(),
            "the premise of this case: {} exists, so `{}` is not missing on this machine \
             however empty PATH is",
            candidate.display(),
            MISSING_SHELL.program()
        );
    }

    let workspace = scratch("missing-shell");
    assert!(
        workspace.is_dir(),
        "the premise: {} must exist",
        workspace.display()
    );

    let error = HostRunner::new()
        .shell_probe(MISSING_SHELL, &workspace, shell_probe_invocation())
        .expect_err("a recorded shell that is not installed is a returned pre-flight error");
    let message = error.to_string();
    assert!(message.contains("pre-flight"), "{message}");
    assert!(message.contains(MISSING_SHELL.program()), "{message}");
    assert!(
        message.contains("could not be run through the runner"),
        "the refusal must be the spawn failure, not an exit code — a `{}` that ran and \
         returned non-zero would mean this machine has one after all: {message}",
        MISSING_SHELL.program()
    );
    assert!(
        workspace.is_dir(),
        "the workspace stopped existing during the probe, so this case no longer \
         composes an existing workspace with an absent shell"
    );
    let _ = std::fs::remove_dir_all(&workspace);
    println!("{MISSING_SHELL_OK} {message}");
}

#[test]
fn host_shell_probe_succeeds_with_recorded_shell_and_fails_when_shell_missing() {
    let workspace = scratch("shell-probe");
    let runner = HostRunner::new();

    runner
        .shell_probe(native(), &workspace, shell_probe_invocation())
        .expect("the platform's native shell runs `exit 0`");

    let empty_path_dir = scratch("empty-path");
    assert_eq!(
        std::fs::read_dir(&empty_path_dir)
            .expect("read the empty PATH directory")
            .count(),
        0,
        "the directory this test puts on the child's PATH is not empty"
    );
    let helper = Command::new(std::env::current_exe().expect("test executable"))
        .args([
            "shell_probe_missing_shell_helper",
            "--ignored",
            "--nocapture",
        ])
        .env(MISSING_SHELL_MARKER, "1")
        .env("PATH", &empty_path_dir)
        .current_dir(&workspace)
        .output()
        .expect("run the missing-shell helper");
    let stdout = String::from_utf8_lossy(&helper.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&helper.stderr).into_owned();
    assert!(
        helper.status.success(),
        "the missing-shell helper failed:\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}"
    );
    assert!(
        stdout.contains(MISSING_SHELL_OK),
        "the helper never reached its refusal:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("1 passed"),
        "the filter matched no test, so nothing was proved:\n{stdout}"
    );
    let _ = std::fs::remove_dir_all(&empty_path_dir);

    let absent = workspace.join(format!("absent-{}", crate::ulid::ulid()));
    assert!(
        !absent.exists(),
        "the premise of (c): {} must not exist",
        absent.display()
    );
    let error = runner
        .shell_probe(native(), &absent, shell_probe_invocation())
        .expect_err("a probe the host cannot spawn is a returned pre-flight error");
    let message = error.to_string();
    assert!(message.contains("pre-flight"), "{message}");
    assert!(message.contains(native().program()), "{message}");

    let mut request = shell_probe_request(native(), workspace.clone(), shell_probe_invocation());
    request.command.program = absent.join("shell").to_string_lossy().into_owned();
    assert!(
        !Path::new(&request.command.program).exists(),
        "the premise of (d): {} must not exist",
        request.command.program
    );
    let error = runner
        .run_blocking(&request)
        .expect_err("a program that is not there cannot be spawned");
    let message = error.to_string();
    assert!(message.contains("spawn"), "{message}");
    assert!(message.contains(&request.command.program), "{message}");

    let refusing = StubRunner(Box::new(|| Ok(stub_output(Some(127), false))));
    let error = run_shell_probe(
        &refusing,
        ShellKind::Bash,
        workspace.clone(),
        shell_probe_invocation(),
    )
    .expect_err("a non-zero exit is a failing probe");
    assert!(error.to_string().contains("127"), "{error}");

    let hanging = StubRunner(Box::new(|| Ok(stub_output(None, true))));
    let error = run_shell_probe(
        &hanging,
        ShellKind::Bash,
        workspace.clone(),
        shell_probe_invocation(),
    )
    .expect_err("a timed-out probe is a failing probe");
    assert!(error.to_string().contains("bash"), "{error}");

    let exploding = StubRunner(Box::new(|| {
        Err(UpstrokeError::Agent {
            message: "failed to spawn `bash`".to_owned(),
        })
    }));
    let error = run_shell_probe(
        &exploding,
        ShellKind::Bash,
        workspace.clone(),
        shell_probe_invocation(),
    )
    .expect_err("a spawn failure is a failing probe");
    assert!(error.to_string().contains("pre-flight"), "{error}");

    let _ = std::fs::remove_dir_all(&workspace);
}

fn observed_points(runner_hooks: HarnessHooks) -> BTreeSet<SubEffectPoint> {
    let workspace = scratch("hooks");
    let harness = Arc::clone(runner_hooks.harness());
    let runner = HostRunner::new().with_hooks(Box::new(runner_hooks));
    let template = native().command("exit 0");
    let request = RunnerRequest {
        command: CommandSpec {
            program: template.get_program().to_string_lossy().into_owned(),
            args: template
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: workspace.clone(),
        role: ExecutionRole::Gate,
        timeout: Duration::from_secs(30),
        agent: None,
        invocation: gate_invocation(),
        credential_profile: None,
    };
    let output = runner
        .run_blocking(&request)
        .expect("run through the funnel");
    assert_eq!(output.code, Some(0), "{output:?}");
    let _ = std::fs::remove_dir_all(&workspace);
    let harness = harness.lock().expect("harness");
    SubEffectPoint::ALL
        .iter()
        .copied()
        .filter(|point| {
            point
                .modes()
                .iter()
                .any(|mode| harness.reached_point(SPAWN_SITE, *point, *mode))
        })
        .collect()
}

fn point_order() -> Vec<SubEffectPoint> {
    let workspace = scratch("hook-order");
    let order = Arc::new(Mutex::new(Vec::new()));
    let runner = HostRunner::new().with_hooks(Box::new(OrderedHooks(Arc::clone(&order))));
    let template = native().command("exit 0");
    let request = RunnerRequest {
        command: CommandSpec {
            program: template.get_program().to_string_lossy().into_owned(),
            args: template
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: workspace.clone(),
        role: ExecutionRole::Gate,
        timeout: Duration::from_secs(30),
        agent: None,
        invocation: gate_invocation(),
        credential_profile: None,
    };
    let output = runner
        .run_blocking(&request)
        .expect("run through the funnel");
    assert_eq!(output.code, Some(0), "{output:?}");
    let _ = std::fs::remove_dir_all(&workspace);
    order.lock().expect("order").clone()
}

fn forwarding_shim(dir: &Path, name: &str) -> String {
    std::fs::create_dir_all(dir).expect("create the shim directory");
    let path = dir.join(name);
    let exe = this_test_binary();
    let script = if cfg!(windows) {
        format!("@echo off\r\n\"{exe}\" %*\r\n")
    } else {
        format!("#!/bin/sh\nexec \"{exe}\" \"$@\"\n")
    };
    write_shim(&path, &script);
    path.to_str()
        .expect("a scratch path this crate can name")
        .to_owned()
}

#[test]
fn the_role_grid_sends_the_shapes_production_sends() {
    let workspace = scratch("role-shapes");
    let roles = ExecutionRole::all();
    let requests: Vec<RunnerRequest> = roles
        .iter()
        .map(|role| {
            production_request(role, &workspace).unwrap_or_else(|error| panic!("{role}: {error}"))
        })
        .collect();
    let _ = std::fs::remove_dir_all(&workspace);
    containment_points::assert_role_grid(&requests);
}

#[test]
fn every_production_invocation_identity_reaches_the_containment_points() {
    let workspace = scratch("identity-hooks");
    let cases = containment_points::additional_invocation_cases(&workspace);
    let points = per_spawn_points();
    for (what, request) in &cases {
        let witness = RoleWitness::new();
        let runner = HostRunner::new().with_hooks(Box::new(witness.handle()));
        let output = runner
            .run_blocking(request)
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        assert_eq!(output.code, Some(0), "{what}: {output:?}");
        let harness = witness.harness.lock().expect("harness");
        for point in &points {
            assert!(
                point
                    .modes()
                    .iter()
                    .any(|mode| harness.reached_point(SPAWN_SITE, *point, *mode)),
                "{what}: the funnel never reached {point}, so this identity's spawn \
                 produces no containment-hook evidence"
            );
        }
        assert_eq!(
            witness.children.lock().expect("children").len(),
            1,
            "{what}: one spawn, one child"
        );
    }
    let _ = std::fs::remove_dir_all(&workspace);
}

#[test]
fn every_shipped_agent_binding_reaches_the_containment_points() {
    let points = per_spawn_points();
    let roster = containment_points::shipped_agent_bindings();

    for id in &roster {
        let workspace = scratch("agent-binding");
        let witness = RoleWitness::new();
        let runner = HostRunner::new().with_hooks(Box::new(witness.handle()));
        let request = crate::runner::worker_request(
            agent_cli_command(WORKER_STDIN.as_bytes()),
            workspace.clone(),
            AgentId::new(*id),
            crate::engine::DEFAULT_ATTEMPT_TIMEOUT,
            worker_invocation(),
        );
        assert_eq!(request.agent.as_ref().map(AgentId::as_str), Some(*id));
        let output = runner.run_blocking(&request);
        let _ = std::fs::remove_dir_all(&workspace);
        let output = output.unwrap_or_else(|error| panic!("{id}: {error}"));
        assert_eq!(output.code, Some(0), "{id}: {output:?}");

        let harness = witness.harness.lock().expect("harness");
        for point in &points {
            assert!(
                point
                    .modes()
                    .iter()
                    .any(|mode| harness.reached_point(SPAWN_SITE, *point, *mode)),
                "{id}: the funnel never reached {point}, so a worker bound to this agent \
                 produces no containment-hook evidence"
            );
        }
        assert_eq!(
            witness.children.lock().expect("children").len(),
            1,
            "{id}: one spawn, one child"
        );
    }
}

#[test]
fn every_production_program_shape_reaches_the_containment_points() {
    let points = per_spawn_points();
    let root = scratch("program-shapes");
    let shapes = program_shapes(&root, WORKER_STDIN.as_bytes());
    containment_points::assert_program_shapes(&shapes);

    for shape in &shapes {
        let workspace = scratch("program-shape");
        let witness = RoleWitness::new();
        let runner = HostRunner::new().with_hooks(Box::new(witness.handle()));
        let request = crate::runner::worker_request(
            shape.command.clone(),
            workspace.clone(),
            fixture_agent(),
            crate::engine::DEFAULT_ATTEMPT_TIMEOUT,
            worker_invocation(),
        );
        let output = runner.run_blocking(&request);
        let _ = std::fs::remove_dir_all(&workspace);
        let output = output.unwrap_or_else(|error| panic!("{}: {error}", shape.what));
        assert_eq!(output.code, Some(0), "{}: {output:?}", shape.what);
        if shape.reports {
            assert!(
                output.stdout.contains("0 passed"),
                "{}: the launcher never reached this binary, so the child under \
                 observation is not the one this shape names: {}",
                shape.what,
                output.stdout
            );
        }

        let harness = witness.harness.lock().expect("harness");
        for point in &points {
            assert!(
                point
                    .modes()
                    .iter()
                    .any(|mode| harness.reached_point(SPAWN_SITE, *point, *mode)),
                "{}: the funnel never reached {point}, so a CLI installed in this \
                 shape produces no containment-hook evidence",
                shape.what
            );
        }
        assert_eq!(
            witness.children.lock().expect("children").len(),
            1,
            "{}: one spawn, one child",
            shape.what
        );
    }

    let mut injections = 0_usize;
    for shape in &shapes {
        for point in &points {
            let workspace = scratch("program-shape-fault");
            let runner = HostRunner::new().with_hooks(Box::new(FailAt(*point)));
            let request = crate::runner::worker_request(
                shape.command.clone(),
                workspace.clone(),
                fixture_agent(),
                crate::engine::DEFAULT_ATTEMPT_TIMEOUT,
                worker_invocation(),
            );
            let outcome = runner.run_blocking(&request);
            let _ = std::fs::remove_dir_all(&workspace);
            let error = outcome.err().unwrap_or_else(|| {
                panic!(
                    "{}: the fault armed at {point} was never introduced",
                    shape.what
                )
            });
            assert!(
                error.to_string().contains(&point.to_string()),
                "{}: the failure does not name the point it was armed at ({point}): {error}",
                shape.what
            );
            injections += 1;
        }
    }
    assert_eq!(
        injections,
        shapes.len() * points.len(),
        "every shape at every point, counted so the grid cannot shrink in silence"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_cli_roles_of_the_grid_run_a_shim_shaped_program_through_the_funnel() {
    let points = per_spawn_points();
    let root = scratch("shim-roles");
    let shim = forwarding_shim(
        &root,
        if cfg!(windows) {
            "upstroke-role-shim.cmd"
        } else {
            "upstroke-role-shim"
        },
    );
    let workspace = scratch("shim-role-workspace");
    let cases = containment_points::shim_role_cases(&shim, &workspace);

    for (what, request) in &cases {
        assert_eq!(request.command.program, shim, "{what}: not the shim");
        let witness = RoleWitness::new();
        let runner = HostRunner::new().with_hooks(Box::new(witness.handle()));
        std::fs::create_dir_all(&request.workspace).expect("the request's workspace");
        let output = runner
            .run_blocking(request)
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        assert_eq!(output.code, Some(0), "{what}: {output:?}");
        assert!(
            output.stdout.contains("0 passed"),
            "{what}: the shim never reached this binary: {}",
            output.stdout
        );
        let harness = witness.harness.lock().expect("harness");
        for point in &points {
            assert!(
                point
                    .modes()
                    .iter()
                    .any(|mode| harness.reached_point(SPAWN_SITE, *point, *mode)),
                "{what}: the funnel never reached {point} for a shim-shaped program"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&workspace);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_grids_agent_cli_child_runs_no_test_and_exits_zero() {
    let workspace = scratch("agent-cli-child");
    let output = HostRunner::new()
        .run_blocking(&RunnerRequest {
            command: agent_cli_command(WORKER_STDIN.as_bytes()),
            workspace: workspace.clone(),
            role: ExecutionRole::Gate,
            timeout: SHELL_PROBE_TIMEOUT,
            invocation: gate_invocation(),
            agent: None,
            credential_profile: None,
        })
        .expect("the grid's non-shell child runs");
    let _ = std::fs::remove_dir_all(&workspace);

    assert_eq!(output.code, Some(0), "{output:?}");
    assert!(
        output.stdout.contains("0 passed"),
        "`{NO_SUCH_TEST}` matched something and the grid is running tests inside its own \
         fixture: {}",
        output.stdout
    );
    assert!(
        !output.timed_out && !output.output_limited,
        "the grid's child did not settle: {output:?}"
    );
}

#[test]
fn every_role_reaches_the_containment_points_of_this_platform() {
    let roles = ExecutionRole::all();
    assert_eq!(
        roles.len(),
        5,
        "the grid covers every role this slice routes"
    );
    let points = per_spawn_points();
    let mut probe_paths: Vec<String> = Vec::new();
    for role in &roles {
        let witness = RoleWitness::new();
        let runner = HostRunner::new().with_hooks(Box::new(witness.handle()));
        let workspace = scratch("role-hooks");
        let outcome = run_in_role(&runner, role, &workspace);
        let _ = std::fs::remove_dir_all(&workspace);
        outcome.unwrap_or_else(|error| panic!("{role} did not run: {error}"));

        {
            let harness = witness.harness.lock().expect("harness");
            for point in &points {
                assert!(
                    point
                        .modes()
                        .iter()
                        .any(|mode| harness.reached_point(SPAWN_SITE, *point, *mode)),
                    "{role}: the funnel never reached {point}, so this role's spawn \
                     produces no containment-hook evidence"
                );
            }
        }
        assert_eq!(
            *witness.order.lock().expect("order"),
            points.to_vec(),
            "{role}: the funnel's containment order"
        );
        assert_eq!(
            witness.children.lock().expect("children").len(),
            1,
            "{role}: one spawn, one child"
        );
        #[cfg(unix)]
        {
            let (leads, seen) = group_leadership(&witness.led_own_group.lock().expect("groups"));
            assert_eq!(
                leads,
                vec![true],
                "{role}: the child did not lead its own process group, so the \
                 pre-exec containment step did not run for this role; observed: {seen}"
            );
            eprintln!("{role}: the child led its own process group; observed: {seen}");
        }
        if matches!(role, ExecutionRole::Probe(_)) {
            probe_paths.push(role.label());
        }
    }
    assert_eq!(
        probe_paths,
        vec!["probe(shell)".to_owned(), "probe(claude-code)".to_owned()],
        "both contract-named probe paths, each observed through its own \
         production entry point"
    );
}

const SPAWN_KILL_POINT: &str = "UPSTROKE_SPAWN_KILL_POINT";

#[test]
#[ignore = "subprocess helper"]
fn spawn_funnel_kill_helper() {
    let Ok(name) = std::env::var(SPAWN_KILL_POINT) else {
        return;
    };
    let point = containment_points()
        .into_iter()
        .find(|point| point.name() == name)
        .unwrap_or_else(|| panic!("the parent named a point this platform has not: {name}"));
    let workspace = scratch("kill-helper");
    if STARTUP_POINTS.contains(&point) {
        let _ = start_write_command(&mut KillAtPoint(point));
        std::process::exit(0);
    }
    start_write_command(&mut proc::NoHooks)
        .expect("the helper establishes containment before it spawns anything");
    let runner = HostRunner::new().with_hooks(Box::new(KillAtPoint(point)));
    let _ = runner.run_blocking(&crate::runner::gate_request(
        shell_command(),
        workspace.clone(),
        crate::config::DEFAULT_GATE_TIMEOUT,
        gate_invocation(),
    ));
    let _ = std::fs::remove_dir_all(&workspace);
    std::process::exit(0);
}

#[test]
fn a_kill_armed_at_any_containment_point_actually_kills() {
    let helper = format!(
        "{}::spawn_funnel_kill_helper",
        module_path!()
            .split_once("::")
            .expect("this module is not the crate root")
            .1
    );
    let points = containment_points();
    assert!(
        !points.is_empty(),
        "this platform declares no containment point, so nothing is measured"
    );
    let capture = scratch("kill-capture");
    for point in &points {
        assert!(
            point.modes().contains(&InjectionMode::Kill),
            "{point}: this grid is about the kill mode and this point does not declare it"
        );
        let out_path = capture.join(format!("{}.out", point.name()));
        let err_path = capture.join(format!("{}.err", point.name()));
        let status = Command::new(std::env::current_exe().expect("the test executable"))
            .args([helper.as_str(), "--ignored", "--exact"])
            .env(SPAWN_KILL_POINT, point.name())
            .stdout(std::fs::File::create(&out_path).expect("capture stdout"))
            .stderr(std::fs::File::create(&err_path).expect("capture stderr"))
            .status()
            .unwrap_or_else(|error| panic!("{point}: spawning the helper: {error}"));
        let stdout = std::fs::read_to_string(&out_path).unwrap_or_default();
        let stderr = std::fs::read_to_string(&err_path).unwrap_or_default();

        assert!(
            !status.success(),
            "{point}: the helper exited cleanly, so the kill never fired.\n{stdout}"
        );
        assert!(
            !stderr.contains("panicked at"),
            "{point}: the helper panicked rather than aborting, so destructors ran \
             and this is not what a coordinator kill leaves:\n{stderr}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(
                status.signal(),
                Some(libc::SIGABRT),
                "{point}: a kill is an abort, and this child died some other way \
                 (code {:?})",
                status.code()
            );
        }
        #[cfg(not(unix))]
        assert_ne!(
            status.code(),
            Some(101),
            "{point}: 101 is the harness's panic status, not an abort"
        );
    }
    let _ = std::fs::remove_dir_all(&capture);
    assert_eq!(
        points.len(),
        4,
        "the frozen inventory's containment points for this platform: {points:?}"
    );
    assert_eq!(
        points.contains(&SubEffectPoint::AmbientJobJoined),
        cfg!(windows),
        "the Windows startup point is in the kill grid's domain exactly on Windows"
    );
}

#[test]
fn a_fault_armed_at_any_containment_point_stops_any_role() {
    let roles = ExecutionRole::all();
    let points = per_spawn_points();
    assert_eq!(
        points.len(),
        if cfg!(windows) { 3 } else { 4 },
        "the per-spawn containment points of this platform"
    );
    let mut injections = 0_usize;
    for role in &roles {
        for point in &points {
            let runner = HostRunner::new().with_hooks(Box::new(FailAt(*point)));
            let workspace = scratch("role-fault");
            let outcome = run_in_role(&runner, role, &workspace);
            let _ = std::fs::remove_dir_all(&workspace);
            let error = outcome.err().unwrap_or_else(|| {
                panic!("{role}: the fault armed at {point} was never introduced")
            });
            assert!(
                error.to_string().contains(&point.to_string()),
                "{role}: the failure does not name the point it was armed at \
                 ({point}): {error}"
            );
            injections += 1;
        }
    }
    assert_eq!(
        injections,
        roles.len() * points.len(),
        "every role at every point, counted so the grid cannot shrink in silence"
    );
}

#[cfg(unix)]
#[test]
fn the_pre_exec_containment_step_runs_in_the_forked_child() {
    #[derive(Clone, Default)]
    struct Witness {
        led_own_group: Arc<Mutex<Vec<proc::GroupObservation>>>,
        order: Arc<Mutex<Vec<SubEffectPoint>>>,
    }
    impl proc::SpawnHooks for Witness {
        fn point(&mut self, point: SubEffectPoint) -> crate::topology::effects::Injection {
            self.order.lock().expect("order").push(point);
            crate::topology::effects::Injection::Proceed
        }
        fn child_created(&mut self, pid: u32) {
            self.led_own_group
                .lock()
                .expect("groups")
                .push(proc::observe_child_group(pid));
        }
    }

    let witness = Witness::default();
    let workspace = scratch("pre-exec");
    let runner = HostRunner::new().with_hooks(Box::new(witness.clone()));
    let template = native().command("exit 0");
    let request = RunnerRequest {
        command: CommandSpec {
            program: template.get_program().to_string_lossy().into_owned(),
            args: template
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: workspace.clone(),
        role: ExecutionRole::Gate,
        timeout: Duration::from_secs(30),
        agent: None,
        invocation: gate_invocation(),
        credential_profile: None,
    };
    let output = runner
        .run_blocking(&request)
        .expect("run through the funnel");
    assert_eq!(output.code, Some(0), "{output:?}");
    let _ = std::fs::remove_dir_all(&workspace);

    let (leads, seen) = group_leadership(&witness.led_own_group.lock().expect("groups"));
    assert_eq!(
        leads,
        vec![true],
        "the child did not lead its own process group, so the pre-exec \
         closure did not run in it; observed: {seen}"
    );
    assert_eq!(
        *witness.order.lock().expect("order"),
        vec![
            SubEffectPoint::ReaperStarted,
            SubEffectPoint::PreExecPgidAndRegister,
            SubEffectPoint::Exec,
            SubEffectPoint::Registered,
        ],
        "the packet's order: ReaperStarted, PreExecPgidAndRegister, Exec, Registered"
    );
}

#[cfg(windows)]
const JOIN_RECORD: &str = "UPSTROKE_PR4_JOIN_RECORD";

#[cfg(windows)]
#[derive(Debug)]
struct WitnessAmbientJoin {
    record: PathBuf,
    lines: Vec<String>,
}

#[cfg(windows)]
impl proc::SpawnHooks for WitnessAmbientJoin {
    fn point(&mut self, _point: SubEffectPoint) -> crate::topology::effects::Injection {
        crate::topology::effects::Injection::Proceed
    }

    fn point_mode(
        &mut self,
        point: SubEffectPoint,
        mode: InjectionMode,
    ) -> crate::topology::effects::Injection {
        if point == SubEffectPoint::AmbientJobJoined {
            self.lines.push(format!(
                "{mode:?} {}",
                i32::from(proc::ambient_job_established())
            ));
            std::fs::write(&self.record, self.lines.join("\n")).expect("record the observation");
        }
        crate::topology::effects::Injection::Proceed
    }
}

#[cfg(windows)]
#[test]
#[ignore = "subprocess helper"]
fn windows_ambient_join_ordering_helper() {
    let Some(record) = std::env::var_os(JOIN_RECORD) else {
        return;
    };
    let runner = HostRunner::new().with_hooks(Box::new(WitnessAmbientJoin {
        record: PathBuf::from(record),
        lines: Vec::new(),
    }));
    runner
        .start_write_command()
        .expect("the helper must establish its ambient job");
}

#[cfg(windows)]
#[test]
fn windows_the_ambient_join_is_observed_on_both_sides_of_the_join() {
    let dir = scratch("ambient-order");
    let record = dir.join("order");
    let mut helper = Command::new(std::env::current_exe().expect("test executable"))
        .args([
            "windows_ambient_join_ordering_helper",
            "--ignored",
            "--nocapture",
        ])
        .env(JOIN_RECORD, &record)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn the join-ordering helper");
    let status = helper.wait().expect("reap the join-ordering helper");
    assert!(
        status.success(),
        "the helper could not establish its ambient job"
    );
    let written = std::fs::read_to_string(&record).expect("the helper recorded what it observed");
    let observed: Vec<&str> = written.lines().collect();
    assert_eq!(
        observed,
        vec!["ErrorReturn 0", "Kill 1"],
        "the ambient join must be consulted before the join for its error contract and \
         after it for its kill claim; got {observed:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
const POISON_AMBIENT: &str = "UPSTROKE_POISON_AMBIENT";

#[cfg(windows)]
#[test]
#[ignore = "subprocess helper"]
fn poisoned_ambient_helper() {
    const MESSAGE: &str = "it could not be created (simulated by the helper)";
    if std::env::var_os(POISON_AMBIENT).is_none() {
        return;
    }
    assert!(
        proc::poison_ambient_for_tests(MESSAGE),
        "the ambient cell was already spent, so this helper measures nothing"
    );

    let error = proc::join_ambient_job(&mut proc::NoHooks)
        .expect_err("a memoised failure is a failure for every later caller");
    let rendered = error.to_string();
    assert!(rendered.contains(MESSAGE), "the diagnostic: {rendered}");
    assert!(
        rendered.contains("No process was spawned"),
        "and it says nothing ran: {rendered}"
    );

    let before = containment_establishments();
    let error = contain_write_command(&mut proc::NoHooks)
        .err()
        .map(|error| error.to_string())
        .unwrap_or_else(|| panic!("a Contained was minted with no ambient job"));
    assert!(error.contains(MESSAGE), "the mint's diagnostic: {error}");
    assert_eq!(
        containment_establishments(),
        before,
        "an establishment was counted although the join failed"
    );

    start_write_command(&mut proc::NoHooks).expect_err("the CLI write path refuses too");

    println!("POISONED-AMBIENT-REFUSED");
}

#[cfg(windows)]
#[test]
fn a_real_memoised_ambient_failure_refuses_the_write_command() {
    let helper = format!(
        "{}::poisoned_ambient_helper",
        module_path!()
            .split_once("::")
            .expect("this module is not the crate root")
            .1
    );
    let output = Command::new(std::env::current_exe().expect("the test executable"))
        .args([helper.as_str(), "--ignored", "--exact", "--nocapture"])
        .env(POISON_AMBIENT, "1")
        .output()
        .expect("spawn the poisoned-ambient helper");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the helper failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("POISONED-AMBIENT-REFUSED"),
        "the helper never reached its own conclusion, so it asserted nothing:\n{stdout}"
    );
}

#[cfg(windows)]
const STUB_RECORD: &str = "UPSTROKE_PR4_STUB_RECORD";

#[cfg(windows)]
#[derive(Debug)]
struct DieAtCreatedSuspended {
    record: PathBuf,
}

#[cfg(windows)]
impl proc::SpawnHooks for DieAtCreatedSuspended {
    fn point(&mut self, point: SubEffectPoint) -> crate::topology::effects::Injection {
        if point == SubEffectPoint::CreatedSuspended {
            crate::topology::effects::Injection::Kill
        } else {
            crate::topology::effects::Injection::Proceed
        }
    }

    fn child_created(&mut self, pid: u32) {
        let created = proc::process_creation_time(pid).unwrap_or_default();
        let member = proc::child_in_ambient_job(pid);
        std::fs::write(
            &self.record,
            format!("{pid} {created} {}", i32::from(member == Some(true))),
        )
        .expect("record the stub identity before dying");
    }
}

#[cfg(windows)]
#[test]
#[ignore = "subprocess helper"]
fn windows_ambient_coordinator_helper() {
    let Some(record) = std::env::var_os(STUB_RECORD) else {
        return;
    };
    let runner = HostRunner::new().with_hooks(Box::new(DieAtCreatedSuspended {
        record: PathBuf::from(record),
    }));
    runner
        .start_write_command()
        .expect("the helper must establish its ambient job");
    let template = ShellKind::Cmd.command("exit 0");
    let request = RunnerRequest {
        command: CommandSpec {
            program: template.get_program().to_string_lossy().into_owned(),
            args: template
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            env: Vec::new(),
            stdin: Vec::new(),
            settings_file: None,
        },
        workspace: std::env::temp_dir(),
        role: ExecutionRole::Gate,
        timeout: Duration::from_secs(60),
        agent: None,
        invocation: gate_invocation(),
        credential_profile: None,
    };
    let _ = runner.run_blocking(&request);
    unreachable!("the coordinator helper was supposed to die at CreatedSuspended");
}

#[cfg(windows)]
fn one_crash_cycle(tag: &str) -> (u32, u64, bool) {
    let dir = scratch(tag);
    let record = dir.join("stub");
    let mut coordinator = Command::new(std::env::current_exe().expect("test executable"))
        .args([
            "windows_ambient_coordinator_helper",
            "--ignored",
            "--nocapture",
        ])
        .env(STUB_RECORD, &record)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn the coordinator helper");
    let status = coordinator.wait().expect("reap the coordinator helper");
    assert!(
        !status.success(),
        "the coordinator helper exited normally instead of dying at CreatedSuspended"
    );
    let written =
        std::fs::read_to_string(&record).expect("the coordinator recorded its stub before dying");
    let mut parts = written.split_whitespace();
    let pid: u32 = parts.next().expect("pid").parse().expect("pid");
    let created: u64 = parts.next().expect("creation time").parse().expect("time");
    let member = parts.next().expect("membership") == "1";
    let _ = std::fs::remove_dir_all(&dir);
    (pid, created, member)
}

fn program_file(dir: &Path, file_name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).expect("create the directory");
    let path = dir.join(file_name);
    std::fs::write(&path, "").expect("write the candidate");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("make the candidate executable");
    }
    path
}

#[cfg(unix)]
fn unexecutable_file(dir: &Path, file_name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).expect("create the directory");
    let path = dir.join(file_name);
    std::fs::write(&path, "").expect("write the candidate");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
            .expect("clear the execute bit");
    }
    path
}

fn marker_shim(dir: &Path, file_name: &str, marker: &str) -> PathBuf {
    std::fs::create_dir_all(dir).expect("create the shim directory");
    let path = dir.join(file_name);
    let script = if cfg!(windows) {
        format!("@echo off\r\necho {marker}:%~1\r\n")
    } else {
        format!("#!/bin/sh\necho \"{marker}:$1\"\n")
    };
    write_shim(&path, &script);
    path
}

fn write_shim(path: &Path, script: &str) {
    if cfg!(windows) {
        std::fs::write(path, script).expect("write the batch shim");
    } else {
        let mut writer = Command::new("/bin/sh");
        writer
            .args(["-c", "printf '%s' \"$2\" > \"$1\"", "write-shim"])
            .arg(path)
            .arg(script);
        let written = proc::test_support::run_with_timeout(writer, "", Duration::from_secs(60))
            .expect("run the shell shim writer in its own process");
        assert_eq!(written.code, Some(0), "write the shell shim: {written:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
                .expect("make the shim executable");
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod inherited_writer {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    use super::*;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let removed = std::fs::remove_dir_all(&self.0);
            if !std::thread::panicking() {
                removed.expect("remove the inherited-writer fixture");
            }
        }
    }

    /// Owns one forked child's lifetime. `hold_inherited_descriptors` forks it
    /// from a separate thread so it inherits this process's descriptors as a
    /// fork in another harness thread would. The child closes its copy of the
    /// parent's socket endpoint, writes one readiness byte, then blocks reading
    /// its own endpoint; it exits 0 on EOF (released) and 1 otherwise, including
    /// when its 60-second read timeout expires (the parent endpoint also reads
    /// with a 60-second timeout so readiness is bounded).
    ///
    /// `Drop` is the release: it shuts down the write half of the parent's
    /// endpoint (read as EOF by the child on success and failure alike), then
    /// waits for that exact pid (never a group), retrying on `EINTR`. Outside a
    /// panic it requires the release, the reap, and a zero exit status so the
    /// holder must have completed its socket protocol.
    struct HeldFork {
        pid: libc::pid_t,
        release: UnixStream,
    }

    impl HeldFork {
        fn assert_alive(&self) {
            let mut status = 0;
            // SAFETY: pid is this guard's unreaped child and status is writable.
            // WNOHANG observes whether it exited without waiting for release.
            let waited = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
            assert_eq!(
                waited, 0,
                "the descriptor holder exited before the observation: {status}"
            );
        }
    }

    impl Drop for HeldFork {
        fn drop(&mut self) {
            let released = self.release.shutdown(std::net::Shutdown::Write);
            let mut status = 0;
            let waited = loop {
                // SAFETY: pid is our unreaped direct child; status is a live,
                // writable c_int. The socket's read timeout bounds the child.
                let result = unsafe { libc::waitpid(self.pid, &mut status, 0) };
                if result < 0
                    && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                {
                    continue;
                }
                break result;
            };
            if !std::thread::panicking() {
                released.expect("release the inherited-descriptor holder");
                assert_eq!(waited, self.pid, "reap the inherited-descriptor holder");
                assert_eq!(status, 0, "the holder completed its socket protocol");
            }
        }
    }

    fn hold_inherited_descriptors() -> HeldFork {
        let (release, child_socket) = UnixStream::pair().expect("the fork handshake");
        release
            .set_read_timeout(Some(Duration::from_secs(60)))
            .expect("bound fork readiness");
        child_socket
            .set_read_timeout(Some(Duration::from_secs(60)))
            .expect("bound the held fork");
        let parent_fd = release.as_raw_fd();
        let pid = std::thread::spawn(move || {
            let child_fd = child_socket.as_raw_fd();
            // SAFETY: only the parent returns into Rust after fork. The child
            // uses only close/write/read/_exit, all async-signal-safe, with live
            // inherited fds and one-byte stack buffers. It never allocates,
            // unwinds, drops Rust owners, or touches inherited locks. Closing
            // parent_fd removes its copy of the release endpoint; the separate
            // child endpoint stays live until _exit closes all inherited fds.
            unsafe {
                let pid = libc::fork();
                if pid == 0 {
                    libc::close(parent_fd);
                    let ready = [1_u8];
                    if libc::write(child_fd, ready.as_ptr().cast(), 1) != 1 {
                        libc::_exit(1);
                    }
                    let mut release = [0_u8];
                    let read = libc::read(child_fd, release.as_mut_ptr().cast(), 1);
                    libc::_exit(if read == 0 { 0 } else { 1 });
                }
                pid
            }
        })
        .join()
        .expect("join the thread that forked with inherited descriptors");
        assert!(pid > 0, "fork the inherited-descriptor holder");
        let mut held = HeldFork { pid, release };
        let mut ready = [0_u8];
        held.release
            .read_exact(&mut ready)
            .expect("the forked holder is ready");
        assert_eq!(ready, [1]);
        held
    }

    fn read_fifo(reader: &mut std::fs::File, bytes: &mut [u8]) {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut rest = bytes;
        while !rest.is_empty() {
            assert!(
                Instant::now() < deadline,
                "the shim writer did not supply its complete script"
            );
            let mut ready = libc::pollfd {
                fd: reader.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: ready is one initialized pollfd and remains live for this
            // call; its descriptor is borrowed from reader. The wait is bounded.
            let polled = unsafe { libc::poll(&mut ready, 1, 1000) };
            if polled < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            assert!(
                polled >= 0,
                "poll the FIFO: {}",
                std::io::Error::last_os_error()
            );
            if polled == 0 {
                continue;
            }
            match reader.read(rest) {
                Ok(0) => panic!("the shim writer closed before writing the complete script"),
                Ok(count) => rest = &mut rest[count..],
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(error) => panic!("read the shim FIFO: {error}"),
            }
        }
    }

    const MARKER_MARGIN: usize = 4096;

    fn marker_exceeding(capacity: usize) -> String {
        format!(
            "{} ' $name `printf literal`",
            "x".repeat(capacity + MARKER_MARGIN)
        )
    }

    pub(crate) fn shim_script(marker: &str) -> String {
        format!("#!/bin/sh\necho \"{marker}:$1\"\n")
    }

    #[test]
    fn the_shim_script_exceeds_every_installed_pipe_capacity() {
        for capacity in [4096_usize, 8 * 1024, 16 * 1024, 64 * 1024] {
            let script = shim_script(&marker_exceeding(capacity));
            assert!(
                script.len() > capacity,
                "a {capacity}-byte pipe holds the whole {}-byte script, so the shim writer never blocks",
                script.len()
            );
        }
    }

    #[test]
    fn marker_shims_do_not_leave_writers_in_another_threads_fork() {
        let mut helper = Command::new(std::env::current_exe().expect("the test executable"));
        helper.args([
            "runner::host::tests::inherited_writer::inherited_writer_helper",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ]);
        let output = proc::test_support::run_with_timeout(helper, "", Duration::from_secs(180))
            .expect("supervise the isolated inherited-writer witness");
        assert_eq!(output.code, Some(0), "{output:?}");
        assert!(
            output.stdout.contains("1 passed"),
            "the helper must run one test: {output:?}"
        );
    }

    #[test]
    #[ignore = "subprocess helper; holds forked descriptors away from other tests"]
    fn inherited_writer_helper() {
        let root = Scratch(scratch("inherited-writer"));
        let executable = root.0.join("regular");
        std::fs::write(&executable, "#!/bin/sh\nexit 0\n").expect("write the regular-file control");
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))
            .expect("make the regular-file control executable");
        let original = std::fs::OpenOptions::new()
            .write(true)
            .open(&executable)
            .expect("open the writer that another thread's fork will inherit");
        let held = hold_inherited_descriptors();
        drop(original);
        let error = Command::new(&executable)
            .output()
            .expect_err("the fork still owns a writer after the original closes");
        assert_eq!(error.raw_os_error(), Some(libc::ETXTBSY));
        drop(held);
        let output = proc::test_support::run_with_timeout(
            Command::new(&executable),
            "",
            Duration::from_secs(60),
        )
        .expect("the executable is available after the inherited writer exits");
        assert_eq!(output.code, Some(0), "{output:?}");

        let fifo_name = "shim fifo ' $name";
        writes_leave_no_writer_in_another_threads_fork(&root.0.join(fifo_name), |fifo, marker| {
            assert_eq!(marker_shim(&root.0, fifo_name, marker), fifo);
        });
    }

    #[test]
    fn the_reaper_relay_writer_leaves_no_writer_in_another_threads_fork() {
        let ended = proc::test_support::run_test_isolated(
            "runner::host::tests::inherited_writer::reaper_relay_writer_helper",
            &[],
            Duration::from_secs(180),
        );
        assert!(
            ended.status.is_some_and(|status| status.success()),
            "the isolated inherited-writer witness ended within its bound: {ended}"
        );
        assert!(
            ended.stdout.contains("1 passed"),
            "the helper must run one test: {ended}"
        );
    }

    #[test]
    #[ignore = "subprocess helper; holds forked descriptors away from other tests"]
    fn reaper_relay_writer_helper() {
        let root = Scratch(scratch("reaper-relay-writer"));
        writes_leave_no_writer_in_another_threads_fork(
            &root.0.join("relay fifo ' $name"),
            |fifo, marker| {
                crate::runner::container::write_program_in_its_own_process(
                    fifo,
                    &shim_script(marker),
                );
            },
        );
    }

    pub(crate) fn writes_leave_no_writer_in_another_threads_fork(
        fifo: &Path,
        write: impl FnOnce(&Path, &str) + Send,
    ) {
        let name =
            std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("a NUL-free FIFO path");
        // SAFETY: name is a live NUL-terminated path in our private scratch
        // directory, and 0600 grants access only to this test's user.
        assert_eq!(
            unsafe { libc::mkfifo(name.as_ptr(), 0o600) },
            0,
            "create the shim FIFO"
        );
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo)
            .expect("open the FIFO reader before the shim writer");
        // SAFETY: reader owns a live FIFO descriptor. F_SETPIPE_SZ takes an
        // integer size, and shrinking an empty pipe needs no extra privilege.
        let installed = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETPIPE_SZ, 4096) };
        assert!(
            installed > 0,
            "bound the shim pipe: {}",
            std::io::Error::last_os_error()
        );
        let capacity = usize::try_from(installed).expect("a positive installed pipe capacity");
        let marker = marker_exceeding(capacity);
        let expected = shim_script(&marker).into_bytes();
        let mut actual = vec![0; expected.len()];
        std::thread::scope(|scope| {
            let writer = scope.spawn(|| write(fifo, &marker));
            read_fifo(&mut reader, &mut actual[..1]);
            let held = hold_inherited_descriptors();
            read_fifo(&mut reader, &mut actual[1..]);
            writer.join().expect("join the shim writer");
            held.assert_alive();
            let eof = reader.read(&mut [0_u8]);
            held.assert_alive();
            drop(held);
            assert_eq!(
                actual, expected,
                "the actual marker helper wrote the complete script"
            );
            assert!(
                matches!(eof, Ok(0)),
                "the fork inherited a shim writer: {eof:?}"
            );
        });
    }
}

#[test]
fn path_directory_order_decides_between_installations_and_pathext_only_within_one() {
    let tree = scratch_tree("resolve-order");
    probes_and_resolution::assert_path_precedence(tree.path());
}

#[test]
fn a_windows_name_is_pathext_and_never_the_extensionless_file() {
    let root = scratch("resolve-pathext");
    let dir = root.join("bin");
    let bare = program_file(&dir, "x");
    let exe = program_file(&dir, "x.exe");
    let com = program_file(&dir, "x.com");
    let foo = program_file(&dir, "x.foo");
    let path = path_of(&[&dir]);

    let resolve = |pathext: Option<&str>, naming| {
        let mut pairs: Vec<(&str, &OsStr)> = vec![("PATH", &path)];
        let value;
        if let Some(text) = pathext {
            value = OsString::from(text);
            pairs.push(("PATHEXT", &value));
        }
        resolve_program("x", &composed(&pairs), KeyCase::Insensitive, naming)
    };

    for absent in [None, Some(""), Some(";;;"), Some("exe"), Some(".")] {
        assert_eq!(
            resolve(absent, ProgramNaming::Windows).expect("the default PATHEXT applies"),
            com,
            "PATHEXT={absent:?}: an unusable PATHEXT must fall back to the platform default, \
             not to \"no candidates\""
        );
    }
    assert_eq!(
        resolve(Some(".FOO"), ProgramNaming::Windows).expect("PATHEXT is honoured"),
        foo
    );
    assert_eq!(
        resolve(Some(".EXE"), ProgramNaming::Windows).expect("PATHEXT is honoured"),
        exe
    );
    assert!(
        bare.is_file(),
        "the premise: an extensionless file must be present, or this row proves nothing"
    );
    for pathext in [None, Some(REAL_PATHEXT), Some(".FOO")] {
        assert_ne!(
            resolve(pathext, ProgramNaming::Windows).expect("something resolves"),
            bare,
            "PATHEXT={pathext:?}: an extensionless file was treated as a Windows program"
        );
    }
    for pathext in [None, Some(REAL_PATHEXT), Some(".FOO")] {
        assert_eq!(
            resolve(pathext, ProgramNaming::Posix).expect("Unix resolves the name itself"),
            bare,
            "PATHEXT={pathext:?}: Unix consulted PATHEXT"
        );
    }
    let value = OsString::from(".FOO");
    let with_extension = resolve_program(
        "x.exe",
        &composed(&[("PATH", &path), ("PATHEXT", &value)]),
        KeyCase::Insensitive,
        ProgramNaming::Windows,
    )
    .expect("a name with an extension resolves");
    assert_eq!(with_extension, exe, "`x.exe` resolved to something else");
    let shadow = root.join("shadow");
    std::fs::create_dir_all(shadow.join("x.exe")).expect("a directory named like a program");
    let shadow_path = path_of(&[&shadow, &dir]);
    for naming in naming_grid() {
        let resolved = resolve_program(
            "x.exe",
            &composed(&[("PATH", &shadow_path)]),
            KeyCase::Insensitive,
            naming,
        )
        .unwrap_or_else(|error| panic!("{naming:?}: {error}"));
        assert_eq!(
            resolved, exe,
            "{naming:?}: a directory named `x.exe` was resolved as a program"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_candidate_without_the_execute_bit_is_skipped_the_way_execvp_skips_it() {
    let tree = scratch_tree("resolve-mode");
    probes_and_resolution::assert_execute_bit_required(tree.path());
}

#[test]
fn a_name_that_matches_nothing_is_refused_and_an_empty_path_entry_is_never_searched() {
    let root = scratch("resolve-refusal");
    let dir = root.join("bin");
    let found = program_file(&dir, &shim_file_name("x"));
    let empty_dir = root.join("empty");
    std::fs::create_dir_all(&empty_dir).expect("an empty directory");

    let naming = ProgramNaming::current();
    let refuse = |path: Option<&OsStr>| {
        let mut pairs: Vec<(&str, &OsStr)> = Vec::new();
        if let Some(value) = path {
            pairs.push(("PATH", value));
        }
        resolve_program(
            "upstroke-no-such-program",
            &composed(&pairs),
            KeyCase::current(),
            naming,
        )
        .expect_err("nothing of that name exists")
        .to_string()
    };

    let one_empty_entry = path_of(&[Path::new("")]);
    let with_dir = path_of(&[&empty_dir]);
    for (what, path, directories) in [
        ("PATH is absent entirely", None, "0 directories"),
        ("PATH is empty", Some(OsStr::new("")), "0 directories"),
        (
            "PATH is a single empty entry",
            Some(one_empty_entry.as_os_str()),
            "0 directories",
        ),
        (
            "PATH is one real but empty directory",
            Some(with_dir.as_os_str()),
            "1 directory",
        ),
    ] {
        let message = refuse(path);
        assert!(
            message.contains("upstroke-no-such-program"),
            "{what}: the refusal must name the program: {message}"
        );
        assert!(
            message.contains("host runner"),
            "{what}: the refusal must name the boundary: {message}"
        );
        assert!(
            message.contains(directories),
            "{what}: expected `{directories}` searched: {message}"
        );
    }

    let mixed = path_of(&[Path::new(""), &dir]);
    assert_eq!(
        resolve_program(
            "x",
            &composed(&[("PATH", &mixed)]),
            KeyCase::current(),
            naming
        )
        .expect("the real directory is still searched"),
        found
    );
    let message = resolve_program(
        "upstroke-no-such-program",
        &composed(&[("PATH", &mixed)]),
        KeyCase::current(),
        naming,
    )
    .expect_err("nothing of that name exists")
    .to_string();
    assert!(
        message.contains("1 directory searched"),
        "the empty entry was counted as a directory: {message}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(windows)]
#[test]
fn a_bare_name_that_only_pathext_resolves_runs_through_the_host_runner() {
    let root = scratch("pathext-spawn");
    let bin = root.join("bin");
    let workspace = root.join("ws");
    std::fs::create_dir_all(&workspace).expect("a workspace");

    let stem = format!("upstroke-d1-{}", crate::ulid::ulid());
    let cases = [
        (format!("{stem}-c"), "cmd", "CMDSHIM", "hello world"),
        (format!("{stem}-b"), "bat", "BATSHIM", "second argument"),
    ];
    for (name, extension, marker, _) in &cases {
        marker_shim(&bin, &format!("{name}.{extension}"), marker);
    }

    let environment = environment_on_path(&[&bin], Some(REAL_PATHEXT));
    let composed_env = environment
        .compose(&ExecutionRole::Gate, None, None, &[])
        .expect("compose the child environment");
    assert!(
        composed_env.iter().any(|(key, value)| key == "PATHEXT"
            && value.to_string_lossy().to_uppercase().contains(".CMD")),
        "the premise of this case: PATHEXT must list .CMD"
    );

    let runner = HostRunner::new().with_environment(environment);
    let mut markers = BTreeSet::new();
    let mut arguments = BTreeSet::new();
    for (name, extension, marker, argument) in &cases {
        let mut direct = Command::new(name);
        direct.env_clear();
        direct.envs(composed_env.clone());
        direct.current_dir(&workspace);
        direct.args([argument]);
        let error = match direct.output() {
            Ok(output) => panic!(
                ".{extension}: std spawned a bare name it cannot resolve, so this platform \
                 never had PR6D-001: {output:?}"
            ),
            Err(error) => error,
        };
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::NotFound,
            ".{extension}: the platform fact this test rests on has changed: {error}"
        );

        let output = runner
            .run_blocking(&named_request(name, argument, &workspace))
            .unwrap_or_else(|error| panic!(".{extension}: {error}"));
        assert_eq!(output.code, Some(0), ".{extension}: {output:?}");
        assert!(
            output.stdout.contains(&format!("{marker}:{argument}")),
            ".{extension}: the shim did not run with its argument: {:?}",
            output.stdout
        );
        markers.insert((*marker).to_owned());
        arguments.insert((*argument).to_owned());
    }
    assert_eq!(markers.len(), 2, "both shims must have run: {markers:?}");
    assert_eq!(
        arguments.len(),
        2,
        "each shim must have received its own argument: {arguments:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn two_runners_in_one_process_resolve_one_name_against_their_own_environments() {
    let tree = scratch_tree("resolve-two-runners");
    let workspace = tree.path().join("ws");
    std::fs::create_dir_all(&workspace).expect("a workspace");
    probes_and_resolution::assert_independent_runner_paths(tree.path(), &workspace);
}

#[test]
fn an_absolute_program_is_spawned_as_given_even_when_path_holds_that_name() {
    let tree = scratch_tree("resolve-absolute");
    let workspace = tree.path().join("ws");
    std::fs::create_dir_all(&workspace).expect("a workspace");
    probes_and_resolution::assert_absolute_program_precedence(tree.path(), &workspace);
}

#[test]
fn a_program_is_resolved_once_per_spawn_before_any_of_it_and_never_before_compose_refuses() {
    let tree = scratch_tree("resolve-once");
    let workspace = tree.path().join("ws");
    std::fs::create_dir_all(&workspace).expect("a workspace");
    probes_and_resolution::assert_resolution_order(tree.path(), &workspace);
}

#[test]
fn every_bare_program_this_crate_ships_goes_through_one_resolution_rule() {
    const NAMES: [&str; 9] = [
        "cmd",
        "sh",
        "bash",
        "powershell",
        "pwsh",
        "claude",
        "codex",
        "copilot",
        "agy",
    ];
    for shell in [
        ShellKind::Cmd,
        ShellKind::Sh,
        ShellKind::Bash,
        ShellKind::PowerShell,
        ShellKind::Pwsh,
    ] {
        match shell {
            ShellKind::Cmd
            | ShellKind::Sh
            | ShellKind::Bash
            | ShellKind::PowerShell
            | ShellKind::Pwsh => {}
        }
        assert!(
            NAMES.contains(&shell.spec("exit 0").program.as_str()),
            "a shell ships a program this grid does not carry: {shell:?}"
        );
    }
    for adapter in crate::agent::ADAPTERS {
        let id = adapter.id();
        let command = adapter
            .build(&transparency_run(id, None))
            .unwrap_or_else(|error| panic!("{id}: {error}"));
        assert!(
            NAMES.contains(&command.program.as_str()),
            "the {id} adapter ships a program this grid does not carry"
        );
    }

    let root = scratch("resolve-one-rule");
    let bin = root.join("bin");
    let path = path_of(&[&bin]);
    let naming = ProgramNaming::current();
    let mut resolved = BTreeSet::new();
    for name in NAMES {
        assert!(
            naming.is_bare_name(name),
            "`{name}` is what production ships and it is not a name"
        );
        let expected = program_file(&bin, &shim_file_name(name));
        let actual = resolve_program(
            name,
            &composed(&[("PATH", &path), ("PATHEXT", OsStr::new(REAL_PATHEXT))]),
            KeyCase::current(),
            naming,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(actual, expected, "{name}");
        resolved.insert(actual);
    }
    assert_eq!(
        resolved.len(),
        NAMES.len(),
        "nine names reached fewer than nine files: {resolved:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(windows)]
#[test]
fn a_resolved_cmd_keeps_the_raw_tail_rule() {
    let spec = ShellKind::Cmd.spec(r#"echo "quoted arg""#);
    assert_eq!(spec.program, "cmd", "the shell ships a bare name");

    let environment = HostEnvironment::from_process();
    let composed = environment
        .compose(&ExecutionRole::Gate, None, None, &[])
        .expect("compose this process's environment");
    let resolved = resolve_program(
        &spec.program,
        &composed,
        environment.case(),
        ProgramNaming::current(),
    )
    .expect("this runner resolves the recorded shell");
    assert_ne!(
        resolved,
        PathBuf::from("cmd"),
        "the resolved spelling must differ from the bare one, or this compares one thing \
         with itself"
    );
    assert!(resolved.is_absolute(), "{}", resolved.display());

    let mut stdouts = BTreeSet::new();
    for program in [PathBuf::from("cmd"), resolved.clone()] {
        let out = build_command_at(&spec, &program)
            .output()
            .unwrap_or_else(|error| panic!("{}: {error}", program.display()));
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        assert_eq!(
            stdout,
            r#""quoted arg""#,
            "{}: the /C tail was re-quoted",
            program.display()
        );
        stdouts.insert(stdout);
    }
    assert_eq!(
        stdouts.len(),
        1,
        "resolving the shell changed what the child saw: {stdouts:?}"
    );

    let workspace = scratch("raw-tail");
    let request = crate::runner::gate_request(
        spec.clone(),
        workspace.clone(),
        Duration::from_secs(60),
        gate_invocation(),
    );
    let out = HostRunner::new()
        .run_blocking(&request)
        .expect("a gate's shell runs through the runner");
    assert_eq!(
        out.stdout.trim(),
        r#""quoted arg""#,
        "the runner's own route re-quoted the tail"
    );

    let shim = build_command_at(&spec, Path::new(r"C:\npm\claude.cmd"));
    let args: Vec<String> = shim
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        vec!["/C".to_owned(), r#"echo "quoted arg""#.to_owned()],
        "the spec's arguments must reach a non-`cmd` program unchanged"
    );
    let _ = std::fs::remove_dir_all(&workspace);
}

#[test]
fn one_boundary_executes_one_file_for_a_name_across_a_probe_and_the_attempt() {
    let root = scratch("one-executable");
    let workspace = root.join("ws");
    std::fs::create_dir_all(&workspace).expect("a workspace");
    let name = format!("upstroke-d2-{}", crate::ulid::ulid());
    let file = shim_file_name(&name);

    let first_dir = root.join("first");
    let second_dir = root.join("second");
    let first = marker_shim(&first_dir, &file, "FIRST");
    marker_shim(&second_dir, &file, "SECOND");
    let environment = || environment_on_path(&[&first_dir, &second_dir], Some(REAL_PATHEXT));

    let runner = HostRunner::new().with_environment(environment());
    let probe = role_request_for(
        &ExecutionRole::Probe(ProbeTarget::Agent(fixture_agent())),
        &name,
        "arg",
        &workspace,
    )
    .expect("an agent probe carries a chosen program");
    let attempt = role_request_for(&ExecutionRole::Implement, &name, "arg", &workspace)
        .expect("a worker carries a chosen program");

    let searches = program_searches();
    let certified = runner.run_blocking(&probe).expect("the probe runs the CLI");
    assert_eq!(
        certified.stdout.trim(),
        "FIRST:arg",
        "pre-flight did not certify the first installation"
    );

    std::fs::remove_file(&first).expect("remove the certified installation");
    assert!(!first.exists());

    let fresh = HostRunner::new().with_environment(environment());
    let moved = fresh
        .run_blocking(
            &role_request_for(&ExecutionRole::Implement, &name, "arg", &workspace)
                .expect("a worker carries a chosen program"),
        )
        .expect("the second installation is reachable");
    assert_eq!(
        moved.stdout.trim(),
        "SECOND:arg",
        "the fixture cannot tell the two installations apart, so it proves nothing"
    );

    let outcome = runner.run_blocking(&attempt);
    let (how, said) = match &outcome {
        Ok(output) => (
            format!("it ran and exited {:?}", output.code),
            format!("{}{}", output.stdout, output.stderr),
        ),
        Err(error) => ("it failed".to_owned(), error.to_string()),
    };
    assert!(
        !said.contains("SECOND"),
        "the attempt ran the other installation: {how}: {said}"
    );
    assert_ne!(
        outcome.as_ref().ok().and_then(|output| output.code),
        Some(0),
        "the attempt reported success without its certified executable: {said}"
    );
    assert!(
        said.contains(&first.to_string_lossy().into_owned()),
        "what came back must name the file pre-flight certified: {how}: {said}"
    );
    assert_eq!(
        program_searches(),
        searches + 2,
        "the memoised runner searched more than once, or the fresh one did not search"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn one_name_is_searched_once_for_a_boundary_and_asked_for_once_per_spawn() {
    let tree = scratch_tree("searched-once");
    let workspace = tree.path().join("ws");
    std::fs::create_dir_all(&workspace).expect("a workspace");
    probes_and_resolution::assert_search_counts_across_roles(tree.path(), &workspace);
}

#[test]
fn a_resolution_question_is_the_program_and_the_environment_that_answers_it() {
    let tree = scratch_tree("memo-key");
    probes_and_resolution::assert_resolution_cache_key(tree.path());
}

#[test]
fn a_refused_name_is_refused_identically_without_asking_the_filesystem_again() {
    let tree = scratch_tree("memo-refusal");
    let workspace = tree.path().join("ws");
    let bin = tree.path().join("bin");
    std::fs::create_dir_all(&workspace).expect("a workspace");
    std::fs::create_dir_all(&bin).expect("an empty installation directory");
    probes_and_resolution::assert_cached_refusal(&bin, &workspace);
}

#[test]
fn production_reaches_a_spawn_through_one_host_runner_per_run() {
    const SITES: [(&str, usize); 7] = [
        ("src/engine/mod.rs", 0),
        ("src/engine/coordinator.rs", 1),
        ("src/engine/resume.rs", 1),
        ("src/engine/attempt.rs", 0),
        ("src/engine/preflight.rs", 0),
        ("src/engine/options.rs", 0),
        ("src/engine/topology/entry.rs", 1),
    ];
    let sources = [
        ("src/engine/mod.rs", include_str!("../../engine/mod.rs")),
        (
            "src/engine/coordinator.rs",
            include_str!("../../engine/coordinator.rs"),
        ),
        (
            "src/engine/resume.rs",
            include_str!("../../engine/resume.rs"),
        ),
        (
            "src/engine/attempt.rs",
            include_str!("../../engine/attempt.rs"),
        ),
        (
            "src/engine/preflight.rs",
            include_str!("../../engine/preflight.rs"),
        ),
        (
            "src/engine/options.rs",
            include_str!("../../engine/options.rs"),
        ),
        (
            "src/engine/topology/entry.rs",
            include_str!("../../engine/topology/entry.rs"),
        ),
    ];
    assert_eq!(
        sources.len(),
        SITES.len(),
        "the census and its expectation cover different files"
    );

    const CONSTRUCTORS: [&str; 2] = ["HostRunner::new(", "HostRunner::for_legacy_workspace("];

    const CONTROL: &str = r##"
// STRIP-CONTROL: HostRunner::new();
/* HostRunner::for_legacy_workspace(); /* HostRunner::new(); */ */
const TEXT: &str = "HostRunner::new();";
const RAW: &str = r#"HostRunner::for_legacy_workspace();"#;
const BYTES: &[u8] = b"HostRunner::new();";
const RAW_BYTES: &[u8] = br#"HostRunner::for_legacy_workspace();"#;
const QUOTE: char = '"';
#[cfg(test)]
pub(super) fn excluded_control() -> Result<((), ()), ()> {
    let runner = HostRunner::new();
    let legacy = HostRunner::for_legacy_workspace();
    Ok(((), ()))
}
fn production_control() {
    let runner = HostRunner::new();
    let legacy = HostRunner::for_legacy_workspace();
}
"##;
    let count_constructions = |source: &str| {
        let production = crate::effects::production_code(source);
        CONSTRUCTORS
            .iter()
            .map(|spelling| production.matches(spelling).count())
            .sum::<usize>()
    };
    assert_eq!(
        count_constructions(CONTROL),
        CONSTRUCTORS.len(),
        "the control must count every constructor's production construction and nothing else"
    );
    let mut counted: Vec<(&str, usize)> = Vec::new();
    for (name, source) in sources {
        let count = count_constructions(source);
        let with_control = format!("{source}\n{CONTROL}");
        assert_eq!(
            count_constructions(&with_control),
            count + CONSTRUCTORS.len(),
            "{name}: the census must ignore prose and test items and count an appended production construction"
        );
        counted.push((name, count));
    }
    assert_eq!(
        counted,
        SITES.to_vec(),
        "the engine constructs its host runner somewhere this repair did not account for. \
         The memo behind `program_searches` is per runner, so a runner per attempt is a \
         resolution per attempt and DESIGN.md:612 is open again"
    );

    // Dynamically walk every non-test child module under `src/engine/topology/entry/` so no
    // extracted submodule can introduce a second `HostRunner` construction unseen by the table.
    let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source_root = manifest_root.join("src");
    let mut all_src = Vec::new();
    let mut stack = vec![source_root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("src is readable") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                all_src.push(path);
            }
        }
    }
    let test_modules =
        crate::effects::census_domain::whole_file_test_modules(&source_root, &all_src, 13);
    let entry_dir = source_root.join("engine/topology/entry");
    let mut entry_children = Vec::new();
    for path in &all_src {
        if path.starts_with(&entry_dir) && !test_modules.contains(path) {
            entry_children.push(path.clone());
        }
    }
    entry_children.sort();
    assert!(
        entry_children.len() >= 3,
        "expected at least 3 production child modules under `src/engine/topology/entry/`, found {}",
        entry_children.len()
    );
    for child in entry_children {
        let name = child
            .strip_prefix(manifest_root)
            .unwrap_or(&child)
            .to_string_lossy()
            .replace('\\', "/");
        let source = std::fs::read_to_string(&child).expect("entry child source");
        let count = count_constructions(&source);
        let with_control = format!("{source}\n{CONTROL}");
        assert_eq!(
            count_constructions(&with_control),
            count + CONSTRUCTORS.len(),
            "{name}: the census must ignore prose and test items and count an appended production construction"
        );
        assert_eq!(
            count, 0,
            "{name}: extracted `engine/topology/entry/` submodules must not construct a `HostRunner`"
        );
    }

    let conductors = [
        (
            include_str!("../../engine/coordinator.rs"),
            "fn run_harness(",
        ),
        (include_str!("../../engine/resume.rs"), "fn resume_harness("),
    ];
    // Each conductor's body, to the first `}` that closes an item at column 0: since
    // PR12 the legacy construction follows the schema-4 dispatch in the same body,
    // and the schema-4 run's one construction is `engine/topology/entry.rs`'s, which
    // the table above counts. `include_str!` holds the bytes the checkout wrote, and
    // a checkout with `core.autocrlf` on ends every line with CRLF, so the lines are
    // made LF first and the cut finds the same closing `}` under either ending.
    for (conductor, facade) in conductors {
        let engine = crate::effects::production_code(conductor).replace("\r\n", "\n");
        let after = engine
            .split_once(facade)
            .and_then(|(_, rest)| rest.split_once("\n}\n"))
            .map(|(body, _)| body.to_owned())
            .unwrap_or_default();
        assert!(
            CONSTRUCTORS
                .iter()
                .any(|spelling| after.contains(spelling.trim_end_matches('('))),
            "`{facade}` is not one of the two construction sites this census counted"
        );
    }
}

#[test]
fn an_npm_style_installation_runs_by_bare_name_exactly_as_it_runs_by_path() {
    let tree = scratch_tree("npm-style-equivalence");
    let workspace = tree.path().join("ws");
    std::fs::create_dir_all(&workspace).expect("a workspace");
    probes_and_resolution::assert_npm_shim_equivalence(tree.path(), &workspace);
}

#[test]
fn every_path_entry_this_runner_searches_names_a_location_on_its_own() {
    let tree = scratch_tree("path-entry-rule");
    probes_and_resolution::assert_path_entry_search(tree.path());
}

#[cfg(unix)]
#[test]
fn an_empty_path_entry_never_reaches_the_workspaces_own_copy_of_a_bare_name() {
    let root = scratch("empty-path-entry");
    let workspace = root.join("ws");
    let installed_dir = root.join("installed");
    let empty_dir = root.join("empty");
    std::fs::create_dir_all(&empty_dir).expect("an installation directory with nothing in it");
    let name = format!("upstroke-d2-{}", crate::ulid::ulid());
    let file = shim_file_name(&name);
    marker_shim(&workspace, &file, "WORKSPACE");
    marker_shim(&installed_dir, &file, "INSTALLED");

    let installed = installed_dir.to_string_lossy().into_owned();
    let empty = empty_dir.to_string_lossy().into_owned();
    let rows: [(&str, String, &str, &str); 4] = [
        (
            "an empty entry before a real installation",
            format!(":{installed}"),
            "WORKSPACE",
            "INSTALLED",
        ),
        (
            "an empty entry after a real installation",
            format!("{installed}:"),
            "INSTALLED",
            "INSTALLED",
        ),
        (
            "nothing but empty entries",
            ":".to_owned(),
            "WORKSPACE",
            "<refused>",
        ),
        (
            "an empty entry and a directory holding nothing",
            format!(":{empty}"),
            "WORKSPACE",
            "<refused>",
        ),
    ];

    let mut raw_markers = BTreeSet::new();
    let mut divergent = 0_usize;
    for (what, path, raw_expected, runner_expected) in &rows {
        let environment = HostEnvironment::with_base(
            vec![(os("PATH"), os(path)), (os("HOME"), os("/home/upstroke"))],
            KeyCase::current(),
        );
        let composed_env = environment
            .compose(&ExecutionRole::Gate, None, None, &[])
            .expect("compose the child environment");

        let mut direct = Command::new(&name);
        direct.env_clear();
        direct.envs(composed_env.clone());
        direct.current_dir(&workspace);
        direct.arg("arg");
        let raw = direct
            .output()
            .unwrap_or_else(|error| panic!("{what}: a raw spawn: {error}"));
        let raw = String::from_utf8_lossy(&raw.stdout).trim().to_owned();
        assert_eq!(
            raw,
            format!("{raw_expected}:arg"),
            "{what}: the platform fact this row rests on has changed"
        );
        raw_markers.insert(raw.clone());

        let witness = ResolutionWitness::new();
        let runner = HostRunner::new()
            .with_environment(environment)
            .with_hooks(Box::new(witness.handle()));
        let outcome = runner.run_blocking(&named_request(&name, "arg", &workspace));
        if *runner_expected == "<refused>" {
            let error = outcome
                .as_ref()
                .err()
                .map(std::string::ToString::to_string)
                .unwrap_or_else(|| format!("{what}: it ran: {outcome:?}"));
            assert!(
                error.contains("host runner cannot execute"),
                "{what}: {error}"
            );
            assert!(
                witness.seen().is_empty(),
                "{what}: a refused name still reached a containment point: {:?}",
                witness.seen()
            );
        } else {
            let output = outcome.unwrap_or_else(|error| panic!("{what}: {error}"));
            assert_eq!(
                output.stdout.trim(),
                format!("{runner_expected}:arg"),
                "{what}: the runner did not reach the installed CLI"
            );
        }
        if raw != format!("{runner_expected}:arg") {
            divergent += 1;
        }
    }
    assert_eq!(
        raw_markers.len(),
        2,
        "the fixture cannot tell the workspace's copy from the installed one: {raw_markers:?}"
    );
    assert_eq!(
        divergent, 3,
        "on {divergent} rows a raw spawn and the runner disagreed; a fixture where they \
         always agree cannot see this finding at all"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_relative_path_entry_is_refused_even_when_it_names_a_real_directory() {
    let root = scratch("relative-path-entry");
    let bin = root.join("bin");
    let name = format!("upstroke-d2-{}", crate::ulid::ulid());
    let file = shim_file_name(&name);
    let absolute = marker_shim(&bin, &file, "RELATIVE");

    let here = std::env::current_dir().expect("the coordinator's working directory");
    let normal = |path: &Path| {
        path.components()
            .filter(|component| matches!(component, std::path::Component::Normal(_)))
            .count()
    };
    let ups = normal(&here);
    let mut workspace = root.clone();
    while normal(&workspace) <= ups {
        workspace = workspace.join("d");
    }
    std::fs::create_dir_all(&workspace).expect("a workspace");
    let down = bin
        .strip_prefix("/")
        .expect("a Unix scratch path is rooted")
        .to_string_lossy()
        .into_owned();
    let entry = format!("{}{down}", "../".repeat(ups));

    assert!(
        Path::new(&entry).is_relative(),
        "{entry} is not a relative entry, so this row is not about one"
    );
    assert!(
        Path::new(&entry).join(&file).is_file(),
        "{entry}/{file} does not resolve from the coordinator's working directory, so a \
         runner that searched it would find nothing and this row would prove nothing"
    );
    assert!(
        !workspace.join(&entry).join(&file).exists(),
        "the entry resolves to the same file from the workspace, so the two current \
         directories are not distinguishable here"
    );

    let witness = ResolutionWitness::new();
    let runner = HostRunner::new()
        .with_environment(HostEnvironment::with_base(
            vec![(os("PATH"), os(&entry))],
            KeyCase::current(),
        ))
        .with_hooks(Box::new(witness.handle()));
    let error = runner
        .run_blocking(&named_request(&name, "arg", &workspace))
        .expect_err("a relative PATH entry contributes no candidate")
        .to_string();
    assert!(
        error.contains("1 PATH entry skipped as not absolute"),
        "{error}"
    );
    assert!(
        witness.seen().is_empty(),
        "a refused name still reached a containment point: {:?}",
        witness.seen()
    );

    let reachable = HostRunner::new()
        .with_environment(environment_on_path(&[&bin], Some(REAL_PATHEXT)))
        .run_blocking(&named_request(&name, "arg", &workspace))
        .expect("the same installation, named absolutely");
    assert_eq!(reachable.stdout.trim(), "RELATIVE:arg");
    assert!(absolute.is_absolute());
    let _ = std::fs::remove_dir_all(&root);
}

/// The contiguous `//` comment block immediately above the first line whose
/// trimmed start is `item`, with the comment markers stripped and the whole
/// run normalised to one space-separated line, so a reflow moves nothing.
/// `None` when the file does not declare `item` at all — an absent item and an
/// absent comment are different answers, and conflating them is how a pin over
/// source text goes vacuous. `Some("")` is the item with no comment above it.
fn comment_block_above(source: &str, item: &str) -> Option<String> {
    let mut block: Vec<&str> = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with(item) {
            return Some(
                block
                    .join(" ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        if trimmed.starts_with("//") {
            block.push(trimmed.trim_start_matches('/'));
        } else {
            block.clear();
        }
    }
    None
}

/// The control for [`comment_block_above`]. That extractor is the only thing
/// standing between a deleted protocol and a green suite, so its "nothing is
/// there" answer is proved on fixtures rather than on the file it guards: a
/// scan that silently found nothing to read would pass every assertion below
/// it by returning an empty haystack, and a scan that could not tell an absent
/// item from an absent comment would report the wrong defect.
#[test]
fn the_comment_block_extractor_separates_an_absent_item_from_an_absent_comment() {
    const ITEM: &str = "pub struct Guarded {";

    assert_eq!(
        comment_block_above("// one\n//   two\npub struct Guarded {\n", ITEM).as_deref(),
        Some("one two"),
        "a contiguous block is read as one line with its markers stripped"
    );
    assert_eq!(
        comment_block_above("// one\n\npub struct Guarded {\n", ITEM).as_deref(),
        Some(""),
        "a blank line detaches a comment from the item below it"
    );
    assert_eq!(
        comment_block_above("// one\nstruct Other;\npub struct Guarded {\n", ITEM).as_deref(),
        Some(""),
        "an intervening item detaches a comment from the item below it"
    );
    assert_eq!(
        comment_block_above("// one\npub struct Other {\n", ITEM),
        None,
        "a source that never declares the item reports absence, not an empty comment"
    );
}

/// `PR164-PASS1-03`, alias `R164-ASTRA-01`. The inherited #144 notes migration
/// moved the `HostRunner` lock protocol out of the source at `929019ca`,
/// leaving the two `Mutex` fields with no adjacent account of what they
/// protect, in which order they are taken, how long each guard is held, or
/// what a failure leaves behind. §10 and §13 place a lock protocol *at* the
/// site; §6 requires a lock's protected invariant and, where
/// there is more than one, its acquisition order. PR #156 put the protocol
/// back at `21e32e65`. Nothing then held it there, so the next prose migration
/// could take it away again in the same silence: this pins the placement.
///
/// The claim is placement and coverage, not prose. It asserts that the comment
/// block immediately above `pub struct HostRunner {` exists, names both
/// protected fields, and states the order, the `hooks` critical section, the
/// release on an unwind and what poisoning leaves behind. Whether the protocol
/// is *true* of `program_for` and `Runner::run` is review's reading, and
/// `ASTRA165-002` carries the line-level version of that question. A deliberate
/// rewording updates the pin it moves, the way `src/export.rs` pins the
/// sentences it depends on.
#[test]
fn the_lock_protocol_stays_beside_the_host_runner_fields() {
    const SOURCE: &str = include_str!("../host.rs");
    const ITEM: &str = "pub struct HostRunner {";

    let Some(block) = comment_block_above(SOURCE, ITEM) else {
        panic!("src/runner/host.rs must declare `{ITEM}`");
    };

    for (proposition, pin) in [
        (
            "names the memoised resolution state the first lock protects",
            "`resolved`",
        ),
        (
            "names the mutable observer the second lock protects",
            "`hooks`",
        ),
        (
            "states the acquisition order: the two guards never overlap",
            "never nest",
        ),
        (
            "states how long the `hooks` critical section lasts",
            "supervised run",
        ),
        (
            "states that a guard is released on an unwind, not only on a return",
            "unwind",
        ),
        (
            "states what a poisoned lock leaves behind",
            "retain their inner state",
        ),
    ] {
        assert!(
            block.contains(pin),
            "the protocol beside `{ITEM}` must state that it {proposition}; \
             looked for {pin:?} in:\n{block}"
        );
    }

    assert!(
        !block.contains("sequential"),
        "the retired claim that the whole execution system is sequential must \
         not come back beside `{ITEM}`: `resolved` serialises the lookups of \
         one runner, which is a different proposition:\n{block}"
    );
}

#[cfg(unix)]
#[test]
fn cancelling_an_invocation_ends_every_process_of_its_tree() {
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;

    let tree = scratch_tree("cancel-tree");
    let dir = tree.path().to_path_buf();
    let fifo = dir.join("writers");
    let ready = dir.join("ready");
    let path = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("a path without NUL");
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    let made = unsafe { libc::mkfifo(path.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", std::io::Error::last_os_error());
    let mut writers = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .expect("open the fifo's reading end");
    let mut command =
        native().spec("exec 3>\"$UPSTROKE_FIFO\"; sleep 300 & : > \"$UPSTROKE_READY\"; wait");
    command.env.push((
        "UPSTROKE_FIFO".to_owned(),
        fifo.to_string_lossy().into_owned(),
    ));
    command.env.push((
        "UPSTROKE_READY".to_owned(),
        ready.to_string_lossy().into_owned(),
    ));
    let request = crate::runner::gate_request(
        command,
        dir.clone(),
        Duration::from_secs(600),
        gate_invocation(),
    );
    let runner = HostRunner::new();
    let cancellation = crate::runner::Cancellation::new();
    let mut byte = [0_u8; 1];
    let (outcome, held_before) = std::thread::scope(|scope| {
        let driver = scope
            .spawn(|| runner.run_blocking_with(&request, RunnerCall::new(cancellation.clone())));
        let started = wait_for_file(&ready, Duration::from_secs(60));
        let held_before = matches!(
            writers.read(&mut byte),
            Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock
        );
        cancellation.cancel();
        let outcome = driver.join().expect("the driving thread");
        assert!(started, "the child never announced itself");
        (outcome, held_before)
    });
    assert!(
        held_before,
        "the child and its background grandchild hold the fifo open before the cancel, so \
         the end of file after it is not vacuous"
    );
    let error = outcome.expect_err("a cancelled invocation reports an error");
    assert!(error.is_cancelled(), "{error}");
    assert_eq!(error.fate, ProcessFate::Gone, "{error}");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let every_writer_gone = loop {
        match writers.read(&mut byte) {
            Ok(0) => break true,
            Ok(_) => continue,
            Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if std::time::Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("reading the fifo: {error}"),
        }
    };
    assert!(
        every_writer_gone,
        "a process of the cancelled invocation's tree still held the fifo after the Runner \
         reported it cancelled"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn rendezvous_helper() {
    let (Some(own), Some(peer)) = (
        std::env::var_os(RENDEZVOUS_OWN),
        std::env::var_os(RENDEZVOUS_PEER),
    ) else {
        return;
    };
    let within = std::env::var(RENDEZVOUS_WITHIN_MS)
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map_or(Duration::from_secs(60), Duration::from_millis);
    std::fs::write(&own, std::process::id().to_string()).expect("publish this child's marker");
    let deadline = std::time::Instant::now() + within;
    while !Path::new(&peer).exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the peer invocation never started while this one ran"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("<<PID {} PID>>", std::process::id());
}

#[cfg(unix)]
#[test]
fn a_call_carrying_the_runs_cleanup_leases_is_reaped_by_a_reaper_that_holds_them() {
    let tree = scratch_tree("carried-leases");
    let dir = tree.path().to_path_buf();
    let public = dir.join("public");
    std::fs::create_dir_all(&public).expect("a run directory");
    let lock = crate::rundir::RunLock::acquire(&public).expect("the run lock");
    let leases = {
        let _scope = lock.enter_cleanup_scope();
        crate::rundir::active_cleanup_lease_paths()
    };
    assert_eq!(leases.len(), 1, "the run has one cleanup lease: {leases:?}");
    assert!(
        crate::rundir::active_cleanup_lease_paths().is_empty(),
        "this thread has left the run's scope, like a pipeline thread that never entered it"
    );

    let bound = Duration::from_secs(60);
    for carried in [false, true] {
        let ready = dir.join(format!("ready-{carried}"));
        let mut command = native().spec(": > \"$UPSTROKE_READY\"; sleep 300");
        command.env.push((
            "UPSTROKE_READY".to_owned(),
            ready.to_string_lossy().into_owned(),
        ));
        let request = crate::runner::gate_request(
            command,
            dir.clone(),
            Duration::from_secs(600),
            gate_invocation(),
        );
        let runner = HostRunner::new();
        let cancellation = crate::runner::Cancellation::new();
        let held_while_running = std::thread::scope(|scope| {
            let driver = scope.spawn(|| {
                let call = RunnerCall::new(cancellation.clone());
                let call = if carried {
                    call.holding_cleanup_leases(&leases)
                } else {
                    call
                };
                runner.run_blocking_with(&request, call)
            });
            let started = wait_for_file(&ready, bound);
            let held = crate::rundir::observe_cleanup_hold(&public, &mut crate::rundir::NoHooks);
            cancellation.cancel();
            let outcome = driver.join().expect("the driving thread");
            assert!(
                started,
                "carried {carried}: the child never announced itself"
            );
            let error = outcome.expect_err("the cancelled child reports cancelled");
            assert!(error.is_cancelled(), "carried {carried}: {error}");
            held
        });
        assert_eq!(
            held_while_running, carried,
            "carried {carried}: the reaper holds the run's cleanup lease exactly when the call \
             carries it"
        );
        let waiting = std::time::Instant::now();
        let mut held = crate::rundir::observe_cleanup_hold(&public, &mut crate::rundir::NoHooks);
        while held && waiting.elapsed() < bound {
            crate::workspace_manager::fixture::rest_within(
                Duration::from_millis(20),
                bound.saturating_sub(waiting.elapsed()),
            );
            held = crate::rundir::observe_cleanup_hold(&public, &mut crate::rundir::NoHooks);
        }
        assert!(
            !held,
            "carried {carried}: the hold ended with the reaper within {bound:?}"
        );
    }
    drop(lock);
}

fn work_tree_fixture() -> (
    crate::rundir::scratch_tree::ScratchTree,
    ManagedRepository,
    PathBuf,
) {
    let (tree, repository) = managed_repository();
    std::fs::write(repository.include(), RECORDED_OBJECTS_INCLUDE)
        .expect("the include, without which a v0.1 role never starts");
    let workspace = tree.path().join("work");
    std::fs::create_dir(&workspace).expect("the roles' working directory");
    (tree, repository, workspace)
}

#[test]
fn a_role_in_a_work_tree_the_engine_made_sheds_only_the_work_tree_context() {
    recorded_graph_and_context::assert_work_tree_context();
}

#[cfg(windows)]
#[test]
fn windows_a_role_in_a_work_tree_the_engine_made_sheds_the_work_tree_context_in_any_spelling() {
    let tree = scratch_tree("windows-spelling");
    let other = tree.path().join("other");
    std::fs::create_dir(&other).expect("another repository's directory");
    case_git(&other, &["init", "-q"]);
    let other_git = std::fs::canonicalize(other.join(".git")).expect("its Git directory");
    let outside = tree.path().join("outside");
    std::fs::create_dir(&outside).expect("a directory no repository holds");
    // Git for Windows refuses a verbatim (`\\?\`) Git directory as "not a git repository", so
    // Git is given the spelling the manager gives it; its answer is still compared canonical.
    let for_git = crate::workspace_manager::fixture::canonical(&other.join(".git"));
    let control = Command::new("git")
        .current_dir(&outside)
        .env("git_dir", &for_git)
        .env("Git_Index_File", for_git.join("other-index"))
        .args(["rev-parse", "--absolute-git-dir", "--git-path", "index"])
        .output()
        .expect("run git");
    let answers = String::from_utf8_lossy(&control.stdout).into_owned();
    let mut lines = answers.lines();
    let git_dir = lines.next().map(|line| std::fs::canonicalize(line).ok());
    let index = lines.next().map(str::to_owned);
    assert!(
        control.status.success()
            && git_dir == Some(Some(other_git.clone()))
            && index.is_some_and(|index| index.to_ascii_lowercase().ends_with("other-index")),
        "unmeasured: Git for Windows did not read `git_dir` and `Git_Index_File` as \
         `GIT_DIR` and `GIT_INDEX_FILE` ({:?}, {answers:?}, {:?}), so the rows below \
         would measure nothing",
        control.status,
        String::from_utf8_lossy(&control.stderr)
    );

    let (scope_tree, repository) = managed_repository();
    std::fs::write(repository.include(), RECORDED_OBJECTS_INCLUDE)
        .expect("the include, without which a v0.1 role never starts");
    let workspace = scope_tree.path().join("work");
    std::fs::create_dir(&workspace).expect("the roles' working directory");
    let run_common_dir = repository.common_dir().to_string_lossy().into_owned();
    for (common, replaced) in [
        (r"..\common", true),
        ("C:x", true),
        (r"\x", true),
        (r"C:\abs\common", false),
        (r"\\server\share\common", false),
    ] {
        for role in [
            ExecutionRole::Implement,
            ExecutionRole::Gate,
            ExecutionRole::Review,
        ] {
            let mut base = synthetic_base();
            base.push((os("git_dir"), other_git.clone().into_os_string()));
            base.push((
                os("Git_Index_File"),
                other_git.join("index").into_os_string(),
            ));
            base.push((os("git_common_dir"), os(common)));
            let runner = HostRunner::new().with_environment(
                HostEnvironment::with_base(base, KeyCase::current())
                    .reading(ObjectGraph::RecordedIn(repository.clone())),
            );
            let label = format!("{role}, git_common_dir {common:?}");
            let environment =
                dumped_or_refused(&runner, &context_dump_request(&role, &workspace, &[]))
                    .unwrap_or_else(|error| panic!("{label} was refused: {error}"));
            for name in ["git_dir", "Git_Index_File"] {
                assert!(
                    !environment.iter().any(|line| line
                        .to_ascii_lowercase()
                        .starts_with(&format!("{}=", name.to_ascii_lowercase()))),
                    "{label}: {name} reached the role: {environment:?}"
                );
            }
            let expected = if replaced {
                run_common_dir.clone()
            } else {
                common.to_owned()
            };
            assert_eq!(
                dumped_value(&environment, "git_common_dir"),
                Some(expected.as_str()),
                "{label}"
            );
        }
    }

    let checkout = Path::new(r"D:\checkout");
    for (value, joined, how) in [
        (
            r"\x",
            r"D:\x",
            "a root-relative value takes the checkout's drive",
        ),
        ("C:x", "C:x", "a drive-relative value stays as it is"),
    ] {
        assert_eq!(checkout.join(value), PathBuf::from(joined), "{how}");
    }
}

#[cfg(unix)]
const SLOT_ROLES_ROOT: &str = "UPSTROKE_SLOT_ROLES_ROOT";

#[cfg(unix)]
const SLOT_ROLES_CASE: &str = "UPSTROKE_SLOT_ROLES_CASE";

#[cfg(unix)]
const SLOT_ROLES_COMMON: &str = "UPSTROKE_SLOT_ROLES_COMMON";

#[cfg(unix)]
const SLOT_ROLES_SLOT: &str = "UPSTROKE_SLOT_ROLES_SLOT";

#[cfg(unix)]
const SLOT_ROLES_REPORT: [&str; 5] = ["control", "index", "dir", "dir-index", "relative-index"];

#[cfg(unix)]
const SLOT_ROLES_ROLE_MADE: &str = "made by the implement role\n";

#[cfg(unix)]
fn fixture_git(dir: &Path, args: &[&OsStr], env: &[(&str, &OsStr)]) -> String {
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
    ]);
    command.args(args);
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command.output().expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .trim_end_matches('\n')
        .to_owned()
}

#[cfg(unix)]
fn fixture_repository(path: &Path, files: &[(&str, &str)]) -> String {
    std::fs::create_dir_all(path).expect("a repository's directory");
    let git = |args: &[&str]| {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        fixture_git(path, &args, &[])
    };
    git(&["init", "-q", "-b", "main"]);
    for (name, content) in files {
        std::fs::write(path.join(name), content).expect("a fixture file");
    }
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "initial"]);
    git(&["rev-parse", "HEAD"])
}

#[cfg(unix)]
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a copy's directory");
    for entry in std::fs::read_dir(from).expect("read a directory to copy") {
        let entry = entry.expect("a directory entry");
        let source = entry.path();
        let target = to.join(entry.file_name());
        let kind = entry.file_type().expect("an entry's type");
        if kind.is_dir() {
            copy_tree(&source, &target);
        } else if kind.is_symlink() {
            let link = std::fs::read_link(&source).expect("a link's target");
            std::os::unix::fs::symlink(link, &target).expect("copy a link");
        } else {
            std::fs::copy(&source, &target).expect("copy a file");
        }
    }
}

#[cfg(unix)]
fn loose_object(store: &Path, content: &str, scratch: &Path) -> PathBuf {
    let file = scratch.join("hashed-content");
    std::fs::write(&file, content).expect("the content to hash");
    let oid = fixture_git(
        scratch,
        &[
            OsStr::new("hash-object"),
            OsStr::new("--no-filters"),
            file.as_os_str(),
        ],
        &[],
    );
    let (fan, rest) = oid.split_at(2);
    store.join("objects").join(fan).join(rest)
}

#[cfg(unix)]
#[test]
fn slot_roles_under_an_inherited_context_address_only_their_own_work_tree() {
    let mut failures: Vec<String> = Vec::new();
    for case in SLOT_ROLES_REPORT {
        let tree = scratch_tree("slot-roles-report");
        let root = tree.path();
        let managed = root.join("managed");
        fixture_repository(&managed, &[("README.md", "readme\n")]);
        for slot in ["worker-a", "worker-b", "gate", "review"] {
            let at = root.join("slots").join(slot);
            fixture_git(
                &managed,
                &[
                    OsStr::new("worktree"),
                    OsStr::new("add"),
                    OsStr::new("--detach"),
                    OsStr::new("--quiet"),
                    at.as_os_str(),
                ],
                &[],
            );
        }
        let other = root.join("other");
        fixture_repository(&other, &[("OTHER.md", "other\n")]);
        std::fs::write(other.join("staged-by-user.txt"), "staged\n").expect("the user's file");
        fixture_git(
            &other,
            &[OsStr::new("add"), OsStr::new("staged-by-user.txt")],
            &[],
        );
        std::fs::write(other.join("staged-by-user.txt"), "edited after staging\n")
            .expect("the user's edit");
        let alt = root.join("alt");
        std::fs::create_dir(&alt).expect("the alternate index's directory");
        std::fs::copy(other.join(".git").join("index"), alt.join("index"))
            .expect("the alternate index");
        let include = root
            .join("private")
            .join("git")
            .join("recorded-objects.gitconfig");
        std::fs::create_dir_all(include.parent().expect("the include's directory"))
            .expect("the include's directory");
        std::fs::write(&include, RECORDED_OBJECTS_INCLUDE).expect("the include");

        let other_git = other.join(".git");
        let alt_index = alt.join("index");
        let inherited: Vec<(&str, OsString)> = match case {
            "index" => vec![("GIT_INDEX_FILE", other_git.join("index").into_os_string())],
            "dir" => vec![("GIT_DIR", other_git.clone().into_os_string())],
            "dir-index" => vec![
                ("GIT_DIR", other_git.clone().into_os_string()),
                ("GIT_INDEX_FILE", alt_index.clone().into_os_string()),
            ],
            "relative-index" => vec![("GIT_INDEX_FILE", os(".git/index"))],
            _ => Vec::new(),
        };
        let watched = [
            other_git.join("index"),
            other_git.join("objects"),
            alt_index.clone(),
        ];
        let before: Vec<_> = watched.iter().map(|path| tree_bytes(path)).collect();

        let mut vars: Vec<(&str, &OsStr)> = inherited
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        vars.push((SLOT_ROLES_ROOT, root.as_os_str()));
        vars.push((SLOT_ROLES_CASE, OsStr::new(case)));
        let ended = proc::test_support::run_test_isolated(
            "runner::host::tests::slot_roles_helper",
            &vars,
            Duration::from_secs(180),
        );
        if !(ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("1 passed"))
        {
            failures.push(format!(
                "{case}: a slot role did not address its own work tree: {ended}"
            ));
            continue;
        }
        for (path, earlier) in watched.iter().zip(&before) {
            if &tree_bytes(path) != earlier {
                failures.push(format!(
                    "{case}: {} changed under the slot roles",
                    path.display()
                ));
            }
        }
        for lock in [other_git.join("index.lock"), alt.join("index.lock")] {
            if lock.exists() {
                failures.push(format!("{case}: {} was left", lock.display()));
            }
        }
        if !managed
            .join(".git")
            .join("worktrees")
            .join("gate")
            .join("index.lock")
            .exists()
        {
            failures.push(format!(
                "{case}: the killed gate's lock is not in its own snapshot's administrative directory"
            ));
        }
    }

    for case in [
        "relative common, sibling",
        "linked registry, absolute",
        "linked registry, relative",
    ] {
        let tree = scratch_tree("slot-roles-common");
        let root = tree.path();
        let (base, slot, inherited, sibling) = match case {
            "relative common, sibling" => {
                let base = root.join("managed");
                fixture_repository(
                    &base,
                    &[("README.md", "readme\n"), ("shared.txt", "base\n")],
                );
                copy_tree(&base.join(".git"), &root.join("common"));
                let sibling = root.join("slots").join("common");
                copy_tree(&root.join("common"), &sibling);
                (
                    base,
                    root.join("slots").join("worker"),
                    os("../common"),
                    Some(sibling),
                )
            }
            _ => {
                let (base, slot, value) = if case == "linked registry, absolute" {
                    let base = root.join("base");
                    let value = base.join(".git").into_os_string();
                    (base, root.join("slots").join("worker"), value)
                } else {
                    (
                        root.join("checkouts").join("user").join("base"),
                        root.join("slots").join("c5").join("worker"),
                        os("../../../checkouts/user/base/.git"),
                    )
                };
                fixture_repository(&base, &[("README.md", "base\n"), ("shared.txt", "seed\n")]);
                copy_tree(&base, &root.join("other"));
                std::fs::create_dir(root.join("other").join(".git").join("worktrees"))
                    .expect("the other repository's registry");
                std::os::unix::fs::symlink(
                    root.join("other").join(".git").join("worktrees"),
                    base.join(".git").join("worktrees"),
                )
                .expect("the run's registry, a link into the other repository");
                (base, slot, value, None)
            }
        };
        let head = fixture_git(&base, &[OsStr::new("rev-parse"), OsStr::new("HEAD")], &[]);
        std::fs::create_dir_all(slot.parent().expect("the slot's parent"))
            .expect("the slot's parent");
        fixture_git(
            &base,
            &[
                OsStr::new("worktree"),
                OsStr::new("add"),
                OsStr::new("--detach"),
                OsStr::new("--quiet"),
                slot.as_os_str(),
                OsStr::new(&head),
            ],
            &[(COMMON_DIR, inherited.as_os_str())],
        );
        let common = std::fs::canonicalize(fixture_git(
            &base,
            &[
                OsStr::new("rev-parse"),
                OsStr::new("--path-format=absolute"),
                OsStr::new("--git-common-dir"),
            ],
            &[(COMMON_DIR, inherited.as_os_str())],
        ))
        .expect("the run's common directory");
        let include = root
            .join("private")
            .join("git")
            .join("recorded-objects.gitconfig");
        std::fs::create_dir_all(include.parent().expect("the include's directory"))
            .expect("the include's directory");
        std::fs::write(&include, RECORDED_OBJECTS_INCLUDE).expect("the include");
        let other_git = root.join("other").join(".git");
        let watched: Vec<PathBuf> = match &sibling {
            Some(sibling) => vec![sibling.clone()],
            None => vec![
                other_git.join("objects"),
                other_git.join("refs"),
                other_git.join("packed-refs"),
            ],
        };
        let before: Vec<_> = watched.iter().map(|path| tree_bytes(path)).collect();
        let ended = proc::test_support::run_test_isolated(
            "runner::host::tests::slot_roles_helper",
            &[
                (COMMON_DIR, inherited.as_os_str()),
                (SLOT_ROLES_ROOT, root.as_os_str()),
                (SLOT_ROLES_CASE, OsStr::new(case)),
                (SLOT_ROLES_COMMON, common.as_os_str()),
                (SLOT_ROLES_SLOT, slot.as_os_str()),
            ],
            Duration::from_secs(180),
        );
        if !(ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("1 passed"))
        {
            failures.push(format!(
                "{case}: the implement role did not address the run's common directory: {ended}"
            ));
            continue;
        }
        if !loose_object(&common, SLOT_ROLES_ROLE_MADE, root).exists() {
            failures.push(format!(
                "{case}: the implement role's `git add` did not write into the run's object store"
            ));
        }
        for (path, earlier) in watched.iter().zip(&before) {
            if &tree_bytes(path) != earlier {
                failures.push(format!(
                    "{case}: {} changed under the slot role",
                    path.display()
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of the eight cases failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn slot_roles_helper() {
    let Some(root) = std::env::var_os(SLOT_ROLES_ROOT).map(PathBuf::from) else {
        return;
    };
    let case = std::env::var(SLOT_ROLES_CASE).expect("the case");
    let include = root
        .join("private")
        .join("git")
        .join("recorded-objects.gitconfig");
    if !SLOT_ROLES_REPORT.contains(&case.as_str()) {
        let common = PathBuf::from(std::env::var_os(SLOT_ROLES_COMMON).expect("the common dir"));
        let slot = PathBuf::from(std::env::var_os(SLOT_ROLES_SLOT).expect("the slot"));
        let repository = ManagedRepository::new(&common, &include, GitdirRule::native())
            .expect("the run's repository");
        let runner = HostRunner::new().with_environment(
            HostEnvironment::from_process().reading(ObjectGraph::RecordedIn(repository)),
        );
        let answer = slot_role(
            &runner,
            &ExecutionRole::Implement,
            &slot,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        );
        assert_eq!(
            printed_path(&slot, &answer),
            Some(common.clone()),
            "{case}: the implement role's common directory: {answer:?}"
        );
        std::fs::write(slot.join("role-made.txt"), SLOT_ROLES_ROLE_MADE).expect("a role's file");
        let added = slot_role(
            &runner,
            &ExecutionRole::Implement,
            &slot,
            &["add", "role-made.txt"],
        );
        assert_eq!(added.code, Some(0), "{case}: {added:?}");
        return;
    }

    let slots = root.join("slots");
    let common = std::fs::canonicalize(root.join("managed").join(".git"))
        .expect("the managed repository's common directory");
    let new = HostRunner::new();
    let legacy = HostRunner::for_legacy_workspace(
        ManagedRepository::new(&common, &include, GitdirRule::native())
            .expect("the managed repository's scope"),
    );
    let shell = ExecutionRole::Probe(ProbeTarget::Shell);
    let agent = ExecutionRole::Probe(ProbeTarget::Agent(fixture_agent()));
    let implement = ExecutionRole::Implement;
    let gate = ExecutionRole::Gate;
    let review = ExecutionRole::Review;
    let mut step = 0_u32;
    for (runner, role, slot, own) in [
        (&new, &shell, "gate", false),
        (&new, &agent, "review", false),
        (&new, &implement, "worker-a", true),
        (&new, &gate, "gate", true),
        (&new, &review, "review", true),
        (&legacy, &implement, "worker-a", false),
        (&legacy, &gate, "gate", true),
    ] {
        let at = slots.join(slot);
        let admin = own_administrative_directory(&at);
        for (query, expected) in [
            (
                ["rev-parse", "--absolute-git-dir"].as_slice(),
                admin.clone(),
            ),
            (
                ["rev-parse", "--git-path", "index"].as_slice(),
                admin.join("index"),
            ),
        ] {
            step += 1;
            let answer = slot_role(runner, role, &at, query);
            if own {
                assert_eq!(
                    printed_path(&at, &answer),
                    Some(expected),
                    "{case}, step {step:02}: {role} in {slot}: {query:?}: {answer:?}"
                );
            }
        }
    }
    let worker_a = slots.join("worker-a");
    let worker_b = slots.join("worker-b");
    let gate_slot = slots.join("gate");
    let review_slot = slots.join("review");
    std::fs::write(worker_a.join("role-file-a.txt"), "worker a\n").expect("worker a's file");
    std::fs::write(worker_b.join("role-file-b.txt"), "worker b\n").expect("worker b's file");
    let top = slot_role(
        &new,
        &implement,
        &worker_a,
        &["rev-parse", "--show-toplevel"],
    );
    assert_eq!(
        printed_path(&worker_a, &top),
        std::fs::canonicalize(&worker_a).ok(),
        "{case}, step 15: {top:?}"
    );
    slot_role(&new, &implement, &worker_a, &["status"]);
    let added = slot_role(&new, &implement, &worker_a, &["add", "role-file-a.txt"]);
    assert_eq!(added.code, Some(0), "{case}, step 17: {added:?}");
    slot_role(&new, &implement, &worker_a, &["status"]);
    let added = slot_role(&new, &implement, &worker_b, &["add", "role-file-b.txt"]);
    assert_eq!(added.code, Some(0), "{case}, step 19: {added:?}");
    slot_role(&new, &gate, &gate_slot, &["ls-files", "--stage"]);
    slot_role(&new, &review, &review_slot, &["log", "--oneline", "-1"]);
    slot_role(&new, &review, &review_slot, &["status", "--porcelain=v1"]);
    let added = slot_role(&new, &implement, &worker_b, &["add", "-A"]);
    assert_eq!(added.code, Some(0), "{case}, step 23: {added:?}");
    slot_role(&new, &gate, &gate_slot, &["ls-files", "--stage"]);
    let killed = new
        .run_blocking(&role_request(
            &gate,
            &gate_slot,
            native().spec("git --version; sleep 60 | git update-index --add --stdin"),
            Duration::from_secs(5),
        ))
        .unwrap_or_else(|error| panic!("{case}, step 25: {error}"));
    assert!(killed.timed_out, "{case}, step 25: {killed:?}");
}

#[cfg(unix)]
const HOOK_SLOT_ROOT: &str = "UPSTROKE_HOOK_SLOT_ROOT";

#[cfg(unix)]
const HOOK_SLOT_HEAD: &str = "UPSTROKE_HOOK_SLOT_HEAD";

#[cfg(unix)]
#[cfg_attr(
    target_os = "macos",
    ignore = "quarantined on macOS: G7-CI-MACOS-HOOK-COMMIT-FLAKE"
)]
#[test]
fn a_hook_started_runs_slot_worker_leaves_the_users_commit_as_the_user_made_it() {
    use std::os::unix::fs::PermissionsExt;

    let mut failures: Vec<String> = Vec::new();
    for linked in [false, true] {
        let tree = scratch_tree("hook-slot-worker");
        let root = tree.path();
        let main = root.join("M");
        fixture_repository(&main, &[("README.md", "M\n"), ("tracked.txt", "one\n")]);
        let checkout = if linked {
            let checkout = root.join("L");
            fixture_git(
                &main,
                &[
                    OsStr::new("worktree"),
                    OsStr::new("add"),
                    OsStr::new("-q"),
                    OsStr::new("-b"),
                    OsStr::new("user"),
                    checkout.as_os_str(),
                ],
                &[],
            );
            checkout
        } else {
            main.clone()
        };
        let head = fixture_git(
            &checkout,
            &[OsStr::new("rev-parse"), OsStr::new("HEAD")],
            &[],
        );
        std::fs::write(checkout.join("tracked.txt"), "two\n").expect("the user's change");
        if linked {
            fixture_git(
                &checkout,
                &[OsStr::new("add"), OsStr::new("tracked.txt")],
                &[],
            );
        }
        std::fs::create_dir(root.join("private")).expect("the coordinator's private root");
        let hooks = root.join("hooks");
        std::fs::create_dir(&hooks).expect("the hooks directory");
        let hook = hooks.join("pre-commit");
        let mut script = format!("#!/bin/sh\n{HOOK_SLOT_ROOT}=").into_bytes();
        script.extend(single_quoted_for_sh(root.as_os_str()));
        script.extend(format!(" {HOOK_SLOT_HEAD}={head} exec ").into_bytes());
        script.extend(single_quoted_for_sh(
            std::env::current_exe()
                .expect("the test executable")
                .as_os_str(),
        ));
        script.extend(
            b" runner::host::tests::hook_started_slot_worker_helper --exact --ignored \
              --nocapture --test-threads=1\n",
        );
        std::fs::write(&hook, script).expect("the hook");
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755))
            .expect("make the hook executable");
        let mut commit = Command::new("git");
        commit.arg("-C").arg(&checkout).args([
            "-c",
            "user.name=upstroke tests",
            "-c",
            "user.email=tests@upstroke.local",
            "-c",
            "maintenance.auto=false",
        ]);
        commit.arg("-c").arg({
            let mut setting = OsString::from("core.hooksPath=");
            setting.push(&hooks);
            setting
        });
        commit.args(if linked {
            ["commit", "-q", "-m", "user"].as_slice()
        } else {
            ["commit", "-q", "-a", "-m", "user"].as_slice()
        });
        let trace = root.join(if linked {
            "trace2-linked.event"
        } else {
            "trace2-main.event"
        });
        if trace.is_absolute() {
            commit.env("GIT_TRACE2_EVENT", &trace);
        }
        let label = if linked {
            "a plain commit in a linked checkout"
        } else {
            "`git commit -a` in the main checkout"
        };
        let output = proc::test_support::run_with_timeout(commit, "", Duration::from_secs(180))
            .unwrap_or_else(|error| panic!("{label}: the commit ran: {error}"));
        report_hook_commit_trace(label, &trace);
        if output.code != Some(0) {
            failures.push(format!("{label}: the commit failed: {output:?}"));
            continue;
        }
        let paths = fixture_git(
            &checkout,
            &[
                OsStr::new("ls-tree"),
                OsStr::new("-r"),
                OsStr::new("--name-only"),
                OsStr::new("HEAD"),
            ],
            &[],
        );
        if paths != "README.md\ntracked.txt" {
            failures.push(format!(
                "{label}: the user's commit holds {paths:?}, not exactly the user's paths"
            ));
        }
        let content = fixture_git(
            &checkout,
            &[OsStr::new("show"), OsStr::new("HEAD:tracked.txt")],
            &[],
        );
        if content != "two" {
            failures.push(format!(
                "{label}: the user's commit holds {content:?}, not the user's change"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} launcher(s) changed the user's commit:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[cfg(unix)]
const HOOK_COMMIT_TRACE_HEAD: u64 = 64 * 1024;

#[cfg(unix)]
const HOOK_COMMIT_TRACE_TAIL: u64 = 192 * 1024;

#[cfg(unix)]
fn report_hook_commit_trace(label: &str, trace: &Path) {
    use std::io::{Read, Seek, SeekFrom};

    let shown = trace.display();
    if !trace.is_absolute() {
        eprintln!("{label}: no Git Trace2: {shown} is not an absolute path");
        return;
    }
    let mut file = match std::fs::File::open(trace) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("{label}: Git Trace2 {shown}: missing");
            return;
        }
        Err(error) => {
            eprintln!("{label}: Git Trace2 {shown}: unreadable: {error}");
            return;
        }
    };
    let size = match file.metadata() {
        Ok(metadata) => metadata.len(),
        Err(error) => {
            eprintln!("{label}: Git Trace2 {shown}: size unreadable: {error}");
            return;
        }
    };
    let omitted = size.saturating_sub(HOOK_COMMIT_TRACE_HEAD + HOOK_COMMIT_TRACE_TAIL);
    let bound = if omitted == 0 {
        HOOK_COMMIT_TRACE_HEAD + HOOK_COMMIT_TRACE_TAIL
    } else {
        HOOK_COMMIT_TRACE_HEAD
    };
    let mut first = Vec::new();
    let mut last = Vec::new();
    let mut read = (&mut file).take(bound).read_to_end(&mut first);
    if omitted > 0 && read.is_ok() {
        read = file
            .seek(SeekFrom::Start(HOOK_COMMIT_TRACE_HEAD + omitted))
            .and_then(|_| {
                (&mut file)
                    .take(HOOK_COMMIT_TRACE_TAIL)
                    .read_to_end(&mut last)
            });
    }
    eprintln!(
        "{label}: Git Trace2 {shown}: {size} bytes, {omitted} omitted between its first \
         {HOOK_COMMIT_TRACE_HEAD} and last {HOOK_COMMIT_TRACE_TAIL}; each `  | ` line is one \
         piece up to a newline byte, escaped by escape_ascii"
    );
    for piece in first.split_inclusive(|byte| *byte == b'\n') {
        eprintln!("  | {}", piece.escape_ascii());
    }
    if omitted > 0 {
        eprintln!("{label}: Git Trace2 {shown}: {omitted} bytes omitted here");
        for piece in last.split_inclusive(|byte| *byte == b'\n') {
            eprintln!("  | {}", piece.escape_ascii());
        }
    }
    let shown_bytes = first.len() + last.len();
    match read {
        Ok(_) => eprintln!("{label}: Git Trace2 {shown}: end, {shown_bytes} bytes shown"),
        Err(error) => eprintln!(
            "{label}: Git Trace2 {shown}: read stopped after {shown_bytes} bytes: {error}"
        ),
    }
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn hook_started_slot_worker_helper() {
    let Some(root) = std::env::var_os(HOOK_SLOT_ROOT).map(PathBuf::from) else {
        return;
    };
    let head = std::env::var(HOOK_SLOT_HEAD).expect("the commit the slot is made at");
    let base = std::env::current_dir().expect("the hook's directory, the started checkout");
    let manager = crate::workspace_manager::WorkspaceManager::derive(
        &base,
        &root.join("private"),
        crate::workspace_manager::fixture::RUN_ID,
        "inc-hook",
    )
    .expect("the coordinator derives its manager at the started checkout");
    let mut hooks = crate::workspace_manager::NoHooks;
    manager
        .create_execution_root(&mut hooks)
        .expect("the execution root");
    let slot = crate::workspace_manager::Slot::Task {
        key: "hook".to_owned(),
        generation: 1,
    };
    manager
        .write_intent(&mut hooks, &slot)
        .expect("the slot's intent");
    let worktree = manager
        .add_worktree(&mut hooks, &slot, &head)
        .expect("the slot");
    std::fs::write(worktree.join("worker-new.txt"), "a file the worker made\n")
        .expect("the worker's file");
    let added = slot_role(
        &HostRunner::new(),
        &ExecutionRole::Implement,
        &worktree,
        &["add", "worker-new.txt"],
    );
    assert_eq!(added.code, Some(0), "{added:?}");
}

/// The shell text of a measured gate, with `COMMAND` replaced. The shell traps the signals and so
/// outlives a hang-up of its group; the commands it starts do not inherit the traps.
#[cfg(unix)]
const RECORDED_GATE: &str = r#"caught=
for signal in HUP INT TERM QUIT USR1 USR2 ALRM; do
  trap "caught=\"\$caught $signal\"" "$signal"
done
group=$(ps -o pgid= -p $$ | tr -d ' ')
members() {
  ps -A -o pgid= -o pid= -o ppid= -o stat= -o comm= |
    awk -v g="$group" -v at="$1" '$1 == g { print "member", at, $2, $3, $4, $5 }'
}
members before
COMMAND
status=$?
sleep 0.2
members after
echo "ended $status"
echo "caught$caught"
exit "$status"
"#;

#[cfg(unix)]
const GATE_KINDS: [&str; 4] = ["hung up", "another signal", "failed otherwise", "unharmed"];

#[cfg(unix)]
#[derive(Debug)]
struct MeasuredGate {
    kind: &'static str,
    line: String,
    text: String,
}

/// Runs `command` as a gate in the new folder `workspace`, under the recorder. An error is a gate
/// that failed otherwise and never a panic, so both arms always have the same number of gates.
#[cfg(unix)]
fn measured_gate(runner: &HostRunner, workspace: &Path, command: &str) -> MeasuredGate {
    let spec = ShellKind::Sh.spec(&RECORDED_GATE.replace("COMMAND", command));
    let (folder, limit) = (workspace.to_path_buf(), Duration::from_secs(30));
    let request = crate::runner::gate_request(spec, folder, limit, gate_invocation());
    let made = std::fs::create_dir(workspace).map_err(|error| error.to_string());
    let ran = made.and_then(|()| {
        let ran = runner.run_blocking(&request);
        ran.map_err(|error| error.to_string())
    });
    let (code, stdout, stderr, spent) = match ran {
        Ok(ran) => (ran.code, ran.stdout, ran.stderr, ran.duration),
        Err(error) => (None, String::new(), error, Duration::ZERO),
    };
    let rows = stdout.lines().map(|line| line.split_whitespace());
    let rows: Vec<Vec<&str>> = rows.map(Iterator::collect).collect();
    let last = |first: &str| rows.iter().rfind(|row| row.first() == Some(&first));
    let status = last("ended").and_then(|row| row.get(1)?.parse::<i32>().ok());
    let caught = last("caught").and_then(|row| row.get(1..));
    let caught = caught.unwrap_or_default().join(" ");
    let listed = |at: &str| -> Vec<[&str; 3]> {
        let rows = rows.iter().filter(|row| row.starts_with(&["member", at]));
        let members = rows.map(|row| Some([*row.get(2)?, *row.get(3)?, *row.get(4)?]));
        members.flatten().collect()
    };
    // The shell leads the group and is the parent of the `ps` that lists it, so the helper is the
    // member that is no other's child and no other's parent. `after` looks for the same process.
    let (before, after) = (listed("before"), listed("after"));
    let helper = before.iter().find(|[pid, parent, _]| {
        let mut members = before.iter();
        members.all(|[other, its_parent, _]| other != parent && its_parent != pid)
    });
    let later = helper.and_then(|[pid, ..]| after.iter().find(|[other, ..]| other == pid));
    let [from, to] = [helper, later].map(|found| found.map_or("gone", |[.., state]| *state));
    let [hung_up, another_signal, failed, unharmed] = GATE_KINDS;
    // A gate that timed out has no exit code.
    let kind = match status {
        _ if status == Some(129) || caught.contains("HUP") => hung_up,
        _ if status > Some(129) || !caught.is_empty() => another_signal,
        Some(0) if code == status => unharmed,
        _ => failed,
    };
    let shown = |code: Option<i32>| code.map_or("none".to_owned(), |code| code.to_string());
    let (status, code, spent) = (shown(status), shown(code), spent.as_millis());
    let caught = if caught.is_empty() { "none" } else { &caught };
    let shell = format!("ended {status} caught {caught}");
    MeasuredGate {
        kind,
        line: format!("{shell} helper {from} to {to} gate {code} {spent} ms"),
        text: format!("{stdout}{stderr}"),
    }
}

/// The runner of one arm, whose home folder holds an author and, in `setting`, the setting.
#[cfg(unix)]
fn measured_arm(root: &Path, name: &str) -> HostRunner {
    let home = root.join(format!("home-{name}"));
    std::fs::create_dir(&home).expect("the arm's home folder");
    let mut base = HostEnvironment::from_process().base().to_vec();
    base.retain(|(key, _)| {
        let of_git = key.as_encoded_bytes().starts_with(b"GIT_");
        !of_git && key != "HOME" && key != "XDG_CONFIG_HOME"
    });
    base.push((os("HOME"), home.into_os_string()));
    let mut settings = vec!["user.name probe", "user.email probe@upstroke.local"];
    if name == "setting" {
        settings.push("maintenance.autoDetach false");
    }
    for setting in settings {
        let mut git = Command::new("git");
        git.args(["config", "--global"]).args(setting.split(' '));
        git.env_clear().envs(base.clone());
        let set = proc::test_support::run_with_timeout(git, "", Duration::from_secs(30));
        let set = set.unwrap_or_else(|error| panic!("{name}: {setting}: {error}"));
        assert_eq!(set.code, Some(0), "{name}: {setting}: {set:?}");
    }
    HostRunner::new().with_environment(HostEnvironment::with_base(base, KeyCase::current()))
}

/// Counts how often a gate that runs `git commit` is hung up, with and without
/// `git config --global maintenance.autoDetach false`. On macOS this test always fails, and its
/// message is the report. That is on purpose, because hosted CI prints the output of a failing test
/// only. On every other system it fails with the same report unless all pairs were completed and
/// every gate was unharmed. When it passes it prints the report, for a run with `--nocapture`.
#[cfg(unix)]
#[test]
fn a_gate_that_commits_is_measured_with_and_without_detached_maintenance() {
    let began = std::time::Instant::now();
    let root = scratch("detached-maintenance");
    let arms = ["control", "setting"].map(|name| (name, measured_arm(&root, name)));
    let run = |(name, runner): &(&str, HostRunner), gate: &str, command: &str| {
        measured_gate(runner, &root.join(format!("{name}-{gate}")), command)
    };
    let [control, setting] = &arms;
    let [hung_up, _, failed, unharmed] = GATE_KINDS;
    let macos = cfg!(target_os = "macos");

    let told = run(control, "told", "sh -c 'exit 129'");
    assert!(told.kind == hung_up, "THE RECORDER IS BLIND: {told:?}");
    let hang_up = "sh -c 'kill -s HUP 0; echo hang-ups are ignored here'";
    let sent = run(control, "sent", hang_up);
    let ignored = "hang-ups are ignored here";
    let is_ignored = sent.text.lines().any(|line| line == ignored);
    let is_seen = sent.kind == hung_up && sent.line.contains("HUP");
    let sighted = if is_ignored { !macos } else { is_seen };
    assert!(sighted, "THE RECORDER IS BLIND: {sent:?}");

    let title = "MEASUREMENT, not a fault of this commit: a gate with git commit, with and without \
                 maintenance.autoDetach=false";
    let mut report = vec![title.to_owned()];
    let opening_commit = r#"git --version; command -v git; uname -sr
echo "setting: $(git config --show-origin --get-all maintenance.autoDetach)"
git init -q fixture && GIT_TRACE2_EVENT="$PWD/trace" git -C fixture commit -q --allow-empty -m opening"#;
    for arm in &arms {
        let (name, text) = (arm.0, run(arm, "opening", opening_commit).text);
        let found = text.lines().find_map(|line| line.strip_prefix("setting:"));
        let holds = found.map(str::trim).is_some_and(|found| match name {
            "setting" => found.contains("home-setting") && found.ends_with("false"),
            _ => found.is_empty(),
        });
        assert!(holds, "THE ARMS ARE NOT WHAT THEY SAY: {name}\n{text}");
        report.push(format!("{name}: the uncounted gate printed"));
        let printed = text.lines().filter(|line| !line.starts_with("member "));
        report.extend(printed.map(str::to_owned));
        let trace = root.join(format!("{name}-opening")).join("trace");
        let trace = std::fs::read(trace).unwrap_or_default();
        let trace = String::from_utf8_lossy(&trace);
        let asked = |line: &&str| line.contains("child_start") && line.contains("maintenance");
        let mut asked: Vec<&str> = trace.lines().filter(asked).collect();
        if asked.is_empty() {
            asked.push("no maintenance line");
        }
        report.push(asked.join("\n"));
    }

    let counted_commit = "git init -q fixture && echo recorded > fixture/recorded &&
  git -C fixture add recorded && git -C fixture commit -q -m recorded";
    let wanted = if macos { 100 } else { 3 };
    let mut pairs = Vec::new();
    while pairs.len() < wanted && began.elapsed() < Duration::from_secs(480) {
        let number = format!("{:03}", pairs.len() + 1);
        // In every second pair the arms change places, and their gates change back.
        let mut order = [control, setting];
        order.rotate_left(pairs.len() % 2);
        let mut pair = order.map(|arm| run(arm, &number, counted_commit));
        pair.rotate_left(pairs.len() % 2);
        pairs.push(pair);
    }
    let seen = "the recorder saw the hang-up of the first check";
    report.push(if is_ignored { ignored } else { seen }.to_owned());
    let (done, spent) = (pairs.len(), began.elapsed().as_secs());
    report.push(format!("completed {done} of {wanted} pairs in {spent} s"));
    for (at, (name, _)) in arms.iter().enumerate() {
        let gates = pairs.iter().filter_map(|pair| pair.get(at));
        let count = |kind| gates.clone().filter(|gate| gate.kind == kind).count();
        let counts = GATE_KINDS.map(|kind| format!("{kind} {}", count(kind)));
        report.push(format!("{name}: {}", counts.join(", ")));
    }
    for (at, [left, right]) in pairs.iter().enumerate() {
        let (at, one, other) = (at + 1, &left.line, &right.line);
        report.push(format!("pair {at:03}: control {one}; setting {other}"));
        for (name, gate) in [("control", left), ("setting", right)] {
            if gate.kind == failed {
                report.push(format!("the whole output of {name}:\n{}", gate.text));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    let report = report.join("\n");
    let unhurt = pairs.iter().flatten().all(|gate| gate.kind == unharmed);
    assert!(!macos && done == wanted && unhurt, "{report}");
    println!("{report}");
}
