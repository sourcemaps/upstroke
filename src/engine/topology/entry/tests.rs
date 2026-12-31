use std::collections::BTreeMap;

use super::case_policy::{
    CaseObservation, IgnoreCase, case_policy_holds, observe_case_at, resolve_case_fold,
};
use super::checks::effective_common_dir;
use super::drive::error_with_warnings;
use super::*;
use crate::rundir::scratch_tree::{ScratchTree, acquire};
use crate::runner::container::FakeRuntime;
use crate::runner::container::runtime::RuntimeOp;
use crate::topology::events::{ImageIdentity, RunnerContract};
use crate::workspace_manager::fixture::write_file;

const IMAGE_ID: &str = "sha256:1111222233334444555566667777888899990000aaaabbbbccccddddeeeeffff";

fn scratch(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

fn container_policy(image: Option<&str>) -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: image.map(|id| ImageIdentity {
            reference: "ghcr.io/example/upstroke-runner:entry".to_owned(),
            id: id.to_owned(),
            digest: None,
        }),
        credential_volumes: Some(BTreeMap::new()),
        mounts: Vec::new(),
    }
}

#[test]
fn the_container_runner_reads_its_base_environment_from_the_recorded_image_id() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, None);
    runtime.set_image_environment(IMAGE_ID, &[("PATH", "/usr/local/bin:/usr/bin:/bin")]);
    assert_eq!(
        recorded_image_environment(&runtime, &container_policy(Some(IMAGE_ID)))
            .expect("the recorded image declares a usable environment"),
        vec![("PATH".to_owned(), "/usr/local/bin:/usr/bin:/bin".to_owned())]
    );
    assert_eq!(
        runtime.calls(),
        vec![RuntimeOp::InspectImageById],
        "one read-only inspection of the recorded id, and nothing else"
    );
}

#[test]
fn an_image_environment_that_cannot_run_a_bare_program_refuses_before_any_lock() {
    let runtime = FakeRuntime::new(ContainerTrace::off());
    runtime.add_image(IMAGE_ID, None);
    let error = recorded_image_environment(&runtime, &container_policy(Some(IMAGE_ID)))
        .expect_err("an image with no environment has no `PATH`");
    assert!(error.to_string().contains("PATH"), "{error}");

    runtime.set_image_environment(IMAGE_ID, &[("PATH", "bin:/usr/bin")]);
    let error = recorded_image_environment(&runtime, &container_policy(Some(IMAGE_ID)))
        .expect_err("a `PATH` that resolves against the working directory refuses");
    assert!(error.to_string().contains("PATH"), "{error}");
}

#[test]
fn an_absent_recorded_image_or_a_failing_runtime_refuses_and_nothing_else_is_asked() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    let error = recorded_image_environment(&runtime, &container_policy(Some(IMAGE_ID)))
        .expect_err("the runtime holds no image with the recorded id");
    assert!(
        error
            .to_string()
            .contains("no longer holds the recorded image id"),
        "{error}"
    );

    let failing = FakeRuntime::new(ContainerTrace::off());
    failing.add_image(IMAGE_ID, None);
    failing.set_failing(RuntimeOp::InspectImageById);
    let error = recorded_image_environment(&failing, &container_policy(Some(IMAGE_ID)))
        .expect_err("a failing inspection refuses");
    assert!(error.to_string().contains("refused"), "{error}");

    let unreachable = FakeRuntime::new(ContainerTrace::off());
    unreachable.set_unreachable(RuntimeOp::InspectImageById);
    let error = recorded_image_environment(&unreachable, &container_policy(Some(IMAGE_ID)))
        .expect_err("an unreachable runtime refuses");
    assert!(error.to_string().contains("cannot be reached"), "{error}");

    let error = recorded_image_environment(&runtime, &container_policy(None))
        .expect_err("a policy without an image identity has no environment to read");
    assert!(error.to_string().contains("image identity"), "{error}");
    assert!(
        runtime
            .calls()
            .iter()
            .all(|op| *op == RuntimeOp::InspectImageById),
        "only the recorded id was inspected: {:?}",
        runtime.calls()
    );
}

fn resumed_with(engine: &str, recorded_width: u32) -> SlotLimits {
    let tree = scratch("entry-resumed-slots");
    let dir = tree.path();
    let config_path = dir.join("upstroke.toml");
    write_file(&config_path, engine.as_bytes());
    let pools = dir.join("pools.toml");
    write_file(&pools, b"# no pools\n");
    let mut warnings = Vec::new();
    let config = config::load_limits(
        Some(&config_path),
        dir,
        Some(&pools),
        EngineLimits::TopologyResume,
        &mut warnings,
    )
    .expect("a schema-4 resume reads the file");
    resumed_slot_limits(&config, recorded_width).expect("non-zero limits")
}

#[test]
fn a_resume_acts_on_the_slot_limits_written_today_and_defaults_the_rest_to_the_recorded_width() {
    let both = resumed_with("[engine]\nmax_per_agent = 1\nmax_per_pool = 1\n", 4);
    assert_eq!(
        (both.per_agent(), both.per_pool()),
        (1, 1),
        "a written limit governs the resume"
    );

    let agent_only = resumed_with("[engine]\nmax_per_agent = 1\n", 4);
    assert_eq!(
        (agent_only.per_agent(), agent_only.per_pool()),
        (1, 4),
        "the absent pool limit is the recorded width, not today's default of 1"
    );

    let pool_only = resumed_with("[engine]\nmax_per_pool = 2\n", 4);
    assert_eq!((pool_only.per_agent(), pool_only.per_pool()), (4, 2));

    let today_narrower = resumed_with("[engine]\nmax_parallel = 1\n", 4);
    assert_eq!(
        (today_narrower.per_agent(), today_narrower.per_pool()),
        (4, 4),
        "today's `max_parallel` is not the run's width, so it is not the slots' default"
    );

    let none = resumed_with("", 3);
    assert_eq!((none.per_agent(), none.per_pool()), (3, 3));
}

/// PR12-CI-03 (INV-23): the shell a resume's pre-flight probes is the one `run_started(4)`
/// recorded, whichever way today's `[engine] shell` moved; a differing one warns, naming both,
/// and an unchanged one says nothing. No shell needs to exist for this, so it holds on every
/// platform; the public guards in `engine::tests` probe real shells on Unix.
#[test]
fn a_resume_takes_the_recorded_shell_whichever_way_todays_config_moved() {
    for (recorded, today) in [
        (ShellKind::Sh, ShellKind::Cmd),
        (ShellKind::Cmd, ShellKind::Sh),
        (ShellKind::Pwsh, ShellKind::Bash),
    ] {
        let mut warnings = Vec::new();
        assert_eq!(
            recorded_shell("01RECORDEDSHELL", recorded, today, &mut warnings),
            recorded,
            "today's `{}` replaced the recorded `{}`",
            today.program(),
            recorded.program()
        );
        let named = format!(
            "[engine] `shell = {}` differs from the `shell = {}` run `01RECORDEDSHELL` recorded",
            today.program(),
            recorded.program()
        );
        let probes = format!("pre-flight probes `{}`", recorded.program());
        assert!(
            matches!(
                warnings.as_slice(),
                [only] if only.starts_with(&named) && only.ends_with(&probes)
            ),
            "one warning naming both shells and the one probed: {warnings:?}"
        );
    }
    let mut warnings = Vec::new();
    assert_eq!(
        recorded_shell(
            "01RECORDEDSHELL",
            ShellKind::Bash,
            ShellKind::Bash,
            &mut warnings
        ),
        ShellKind::Bash
    );
    assert!(
        warnings.is_empty(),
        "an unchanged shell is no drift: {warnings:?}"
    );
}

/// A command's error carries the entry's warnings first and the run's after them, whichever of
/// the two lists is empty; with no warning at all it is the error itself, not a bundle around it.
#[test]
fn a_commands_error_carries_the_entrys_warnings_and_then_the_runs() {
    let ended = || UpstrokeError::Agent {
        message: "the drive ended".to_owned(),
    };
    let both: [&str; 2] = ["entry one", "entry two"];
    let runs: [&str; 2] = ["run one", "run two"];
    let table: [(&[&str], &[&str], &[&str]); 3] = [
        (
            &both,
            &runs,
            &["entry one", "entry two", "run one", "run two"],
        ),
        (&both, &[], &both),
        (&[], &runs, &runs),
    ];
    let owned = |list: &[&str]| -> Vec<String> { list.iter().map(|&one| one.to_owned()).collect() };
    for (entry, run, expected) in table {
        let error = error_with_warnings(ended(), owned(entry), &owned(run));
        let UpstrokeError::WithWarnings(bundle) = error else {
            panic!("entry {entry:?} and run {run:?} accompany the error: {error:?}");
        };
        assert!(
            matches!(
                bundle.error.as_ref(),
                UpstrokeError::Agent { message } if message == "the drive ended"
            ),
            "the error keeps its own kind and text: {:?}",
            bundle.error
        );
        assert_eq!(bundle.warnings, expected, "entry {entry:?}, run {run:?}");
    }

    let bare = error_with_warnings(ended(), Vec::new(), &[]);
    assert!(
        matches!(&bare, UpstrokeError::Agent { message } if message == "the drive ended"),
        "with no warning the error comes back as it was: {bare:?}"
    );
}

/// Root's Q3, and the resume side of D7 (plan addendum, the re-observation at
/// a0): a recorded `case_fold = false` over a namespace that now folds refuses,
/// and nothing else does. A recorded `true` over a case-sensitive root continues
/// on the record and warns, and an observation that cannot answer warns, naming
/// its reason. The record is the answer in every case: nothing here re-resolves
/// it.
#[test]
fn a_recorded_case_sensitive_policy_the_namespace_contradicts_refuses_and_nothing_else_does() {
    let mut warnings = Vec::new();
    let refused = case_policy_holds(
        "01RUN",
        "/r/workspaces/k/01RUN",
        false,
        &CaseObservation::Folds,
        &mut warnings,
    )
    .expect_err("a recorded `case_fold = false` over a namespace that now folds refuses");
    let said = refused.to_string();
    assert!(
        said.contains("case_fold = false") && said.contains("01RUN"),
        "{said}"
    );
    assert!(
        warnings.is_empty(),
        "a refusal is not a warning: {warnings:?}"
    );

    let unknown = CaseObservation::Unknown("TASKS could not be looked up: denied".to_owned());
    let table: [(bool, &CaseObservation, &[&str]); 5] = [
        (false, &CaseObservation::Sensitive, &[]),
        (true, &CaseObservation::Folds, &[]),
        (
            true,
            &CaseObservation::Sensitive,
            &[
                "recorded `case_fold = true`",
                "case-sensitive now",
                "keeps its record",
            ],
        ),
        (
            false,
            &unknown,
            &[
                "could not",
                "TASKS could not be looked up: denied",
                "`case_fold = false`",
            ],
        ),
        (
            true,
            &unknown,
            &[
                "could not",
                "TASKS could not be looked up: denied",
                "`case_fold = true`",
            ],
        ),
    ];
    for (recorded_fold, observed, named) in table {
        let mut warnings = Vec::new();
        case_policy_holds("01RUN", "/r", recorded_fold, observed, &mut warnings).unwrap_or_else(
            |error| panic!("recorded {recorded_fold}, observed {observed:?} refused: {error}"),
        );
        if named.is_empty() {
            assert!(
                warnings.is_empty(),
                "recorded {recorded_fold} agrees with {observed:?}: {warnings:?}"
            );
            continue;
        }
        let [warning] = warnings.as_slice() else {
            panic!("recorded {recorded_fold}, observed {observed:?} warns once: {warnings:?}");
        };
        for part in named {
            assert!(warning.contains(part), "{part}: {warning}");
        }
        assert!(warning.contains("01RUN"), "{warning}");
    }
}

#[test]
fn the_case_observation_answers_only_what_one_directory_shows() {
    let tree = scratch("entry-case-observation");
    let dir = tree.path();
    let absent = observe_case_at(dir, "tasks");
    assert!(
        matches!(&absent, CaseObservation::Unknown(reason) if reason.contains("tasks")),
        "an entry that is not there says nothing, and says why: {absent:?}"
    );
    let unlettered = observe_case_at(dir, "0123");
    assert!(
        matches!(&unlettered, CaseObservation::Unknown(reason) if reason.contains("`0123`")),
        "a name without an ASCII letter has no other case to look up: {unlettered:?}"
    );
    write_file(&dir.join("tasks"), b"an entry\n");
    let observed = observe_case_at(dir, "tasks").folds();
    let upper = dir.join("TASKS");
    let expected = match std::fs::symlink_metadata(&upper) {
        Ok(_) => Some(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    };
    assert_eq!(
        observed, expected,
        "the observation agrees with a lookup of the other case in the same directory"
    );
}

/// P12-W9 (D7). The whole table from observations to `case_fold`, with injected
/// observations and `core.ignorecase` records: `case_fold = folds OR unknown OR
/// core.ignorecase == true`. An unknown observation folds and warns, naming the
/// directory and the reason; a known-sensitive namespace with `core.ignorecase`
/// false or unset never folds; `core.ignorecase = true` joins the union; a record
/// that could not be read folds and warns only where it decides the answer.
#[test]
fn every_case_observation_and_ignorecase_record_resolves_to_the_planned_case_fold() {
    let root = Path::new("/r/workspaces/k/01RUN");
    let unknown = CaseObservation::Unknown("TASKS could not be looked up: denied".to_owned());
    let unreadable = IgnoreCase::Unreadable("/r/.git/config: denied".to_owned());
    let table: [(&CaseObservation, &IgnoreCase, bool, &[&str]); 12] = [
        (&CaseObservation::Folds, &IgnoreCase::Set(false), true, &[]),
        (&CaseObservation::Folds, &IgnoreCase::Absent, true, &[]),
        (&CaseObservation::Folds, &IgnoreCase::Set(true), true, &[]),
        (&CaseObservation::Folds, &unreadable, true, &[]),
        (
            &CaseObservation::Sensitive,
            &IgnoreCase::Set(false),
            false,
            &[],
        ),
        (&CaseObservation::Sensitive, &IgnoreCase::Absent, false, &[]),
        (
            &CaseObservation::Sensitive,
            &IgnoreCase::Set(true),
            true,
            &[],
        ),
        (
            &CaseObservation::Sensitive,
            &unreadable,
            true,
            &[
                "`core.ignorecase` could not be read",
                "/r/.git/config: denied",
            ],
        ),
        (
            &unknown,
            &IgnoreCase::Set(false),
            true,
            &[
                "/r/workspaces/k/01RUN",
                "TASKS could not be looked up: denied",
            ],
        ),
        (
            &unknown,
            &IgnoreCase::Absent,
            true,
            &[
                "/r/workspaces/k/01RUN",
                "TASKS could not be looked up: denied",
            ],
        ),
        (
            &unknown,
            &IgnoreCase::Set(true),
            true,
            &[
                "/r/workspaces/k/01RUN",
                "TASKS could not be looked up: denied",
            ],
        ),
        (
            &unknown,
            &unreadable,
            true,
            &[
                "/r/workspaces/k/01RUN",
                "TASKS could not be looked up: denied",
            ],
        ),
    ];
    for (observed, ignorecase, expected, named) in table {
        let mut warnings = Vec::new();
        let resolved = resolve_case_fold(root, observed, ignorecase, &mut warnings);
        assert_eq!(
            resolved, expected,
            "{observed:?} with {ignorecase:?} resolves to `case_fold = {expected}`"
        );
        if named.is_empty() {
            assert!(
                warnings.is_empty(),
                "{observed:?} with {ignorecase:?} is a known answer, and says nothing: \
                 {warnings:?}"
            );
            continue;
        }
        let [warning] = warnings.as_slice() else {
            panic!("{observed:?} with {ignorecase:?} warns exactly once: {warnings:?}");
        };
        for part in named {
            assert!(warning.contains(part), "{part}: {warning}");
        }
        assert!(warning.contains("`case_fold = true`"), "{warning}");
    }
}

/// J10 (regression review 2, finding 1): the common directory the read-only halves withhold
/// from configured mounts is the one Git takes. With no record the Git directory is its own;
/// a `commondir` record names it, relative to the Git directory or absolute, without its line
/// ending; an inherited `GIT_COMMON_DIR` wins over the record and names its path at the
/// checkout. A record that cannot be read is an error, never an absence.
#[test]
fn the_common_directory_is_the_inherited_one_at_the_checkout_else_the_git_directorys_record() {
    use std::ffi::OsStr;

    let tree = scratch("effective-common-dir");
    let root = tree.path();
    let checkout = root.join("checkout");
    let git_dir = checkout.join(".git");
    crate::workspace_manager::fixture::create_dir(&git_dir);
    let elsewhere = root.join("common");
    let record = git_dir.join("commondir");
    let common = |inherited: Option<&OsStr>| {
        effective_common_dir(&checkout, &git_dir, inherited)
            .unwrap_or_else(|error| panic!("{inherited:?}: {error}"))
    };

    assert_eq!(
        common(None),
        git_dir,
        "with no record, the Git directory is its own common directory"
    );
    write_file(&record, b"../..\n");
    assert_eq!(
        common(None),
        git_dir.join("../.."),
        "a relative record names a path from the Git directory"
    );
    write_file(&record, format!("{}\r\n", elsewhere.display()).as_bytes());
    assert_eq!(
        common(None),
        elsewhere,
        "an absolute record is taken as written, without its line ending"
    );
    for inherited in [elsewhere.as_os_str(), OsStr::new("../common")] {
        assert_eq!(
            common(Some(inherited)),
            checkout.join(inherited),
            "an inherited value wins over the record, and names its path at the checkout"
        );
    }

    crate::workspace_manager::fixture::remove_file(&record);
    crate::workspace_manager::fixture::create_dir(&record);
    match effective_common_dir(&checkout, &git_dir, None) {
        Err(UpstrokeError::Io { path, .. }) => assert_eq!(path, record),
        other => panic!("a record that cannot be read is an error, not an absence: {other:?}"),
    }
}

/// PR819-INPUT-IDENTITY-ERROR-IGNORED: Injects lookup failures and checks the Unix input-error
/// policy.
#[cfg(unix)]
#[test]
fn a_run_refuses_an_input_it_cannot_tell_from_the_checkouts_lease() {
    let lease = Path::new("/checkout/.git/upstroke-worktree.lock");
    let inputs = [
        PathBuf::from("/checkout/plan.md"),
        PathBuf::from("/checkout/go.mod"),
    ];
    let answered = |errno: i32| {
        super::checks::refuse_the_lease_among(&inputs, lease, |path| {
            if path.ends_with("go.mod") {
                Err(std::io::Error::from_raw_os_error(errno))
            } else {
                Ok(path.to_path_buf())
            }
        })
    };
    for errno in [libc::ENOENT, libc::EACCES, libc::EPERM, libc::EILSEQ] {
        answered(errno).unwrap_or_else(|error| panic!("{errno} stops a run: {error}"));
    }
    for errno in [libc::EIO, libc::ENOMEM, libc::EINTR] {
        let refused = answered(errno)
            .expect_err("an input nobody could identify")
            .to_string();
        let says = format!(
            "could not compare `/checkout/go.mod` with the worktree lease at `{}` ({})",
            lease.display(),
            std::io::Error::from_raw_os_error(errno)
        );
        assert!(refused.ends_with(&says), "{errno}: {refused}");
    }
}

/// G7-M2-REGRESSION-001-TLS-GUARD-SEND: `container_runtime::Armed` clears the seam of the
/// thread it drops on, so it must never leave the thread that armed it. This is checked at
/// compile time, not by a test that runs: for a `Send` type both impls below apply, the `_`
/// cannot be inferred, and the test build fails with "type annotations needed"; for a type that
/// is not `Send` only the first applies.
const _: () = {
    trait AmbiguousIfSend<A> {
        fn some_item() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}
    let _ = <container_runtime::Armed as AmbiguousIfSend<_>>::some_item;
};

/// G7-M2-REGRESSION-001-TLS-GUARD-SEND: `container_runtime::Armed` stays `Sync`, so a scoped
/// thread can still borrow the guard while the arming thread keeps it and drops it. This is
/// checked at compile time: if `Armed` is not `Sync`, the bound below fails and so does the test
/// build.
const _: () = {
    const fn assert_sync<T: ?Sized + Sync>() {}
    assert_sync::<container_runtime::Armed>();
};

/// A run's folder in the private root's `runs` may be a link to storage elsewhere, and what it
/// leads to is that run's private half: a mount that is it, lies inside it or contains it is
/// refused, and one beside it is not. That holds while nothing is where the link leads, because a
/// mount around that place could create it.
#[test]
fn a_mount_of_a_run_folder_kept_elsewhere_through_a_link_is_refused() {
    use crate::runner::container::resolve::{canonical_spelling, refuse_excluded};
    use crate::workspace_manager::fixture::{create_dir, git, link_directory, remove_dir};

    let tree = scratch("entry-linked-run-folder");
    // On Windows the canonical spelling leaves out the verbatim prefix, which the command behind
    // `link_directory` does not take.
    let root = canonical_spelling(tree.path());
    let repo = root.join("repo");
    let private_root = root.join("private");
    let runs = private_root.join("runs");
    let elsewhere = root.join("elsewhere");
    let kept = elsewhere.join("kept");
    let inside = kept.join("inside");
    let beside = elsewhere.join("beside");
    let around = root.join("around");
    let removed = around.join("removed");
    for directory in [&repo, &private_root, &inside, &beside, &removed] {
        create_dir(directory);
    }
    git(&repo, &["init", "-q", "-b", "main"]);
    let selection = config::RunnerSelection {
        kind: RunnerKind::Container,
        image: Some("ghcr.io/example/upstroke-runner:entry".to_owned()),
        credential_volumes: BTreeMap::new(),
        mounts: vec![config::RunnerMount {
            source: kept.clone(),
            target: "/data".to_owned(),
            read_only: true,
        }],
        from_config: true,
    };

    let mut wrong = Vec::new();
    let mut ask = |stage: &str, refusals: [Option<(&str, &Path)>; 5]| {
        let context = mount_context(&selection, &repo, &private_root)
            .unwrap_or_else(|error| panic!("{stage}: the mount context binds: {error}"));
        for (source, refusal) in [&kept, &inside, &elsewhere, &beside, &around]
            .into_iter()
            .zip(refusals)
        {
            let expected = refusal.map(|(relation, place)| {
                format!(
                    "its source {relation} `{}`, a run's private half, which a link in the \
                     private root's `runs` names",
                    canonical_spelling(place).display()
                )
            });
            let got = refuse_excluded(source, context.excluded());
            let right = match (&got, &expected) {
                (Ok(()), None) => true,
                (Err(reason), Some(expected)) => reason.contains(expected),
                _ => false,
            };
            if !right {
                wrong.push(format!(
                    "{stage}: `{}` was to get {expected:?} and got {got:?}",
                    source.display()
                ));
            }
        }
    };

    ask("no `runs`", [None; 5]);
    create_dir(&runs.join("01ORDINARYRUN"));
    ask("an ordinary run folder", [None; 5]);
    link_directory(&kept, &runs.join("01LINKEDRUN"));
    let is = Some(("is", kept.as_path()));
    let lies_inside = Some(("lies inside", kept.as_path()));
    let contains = Some(("contains", kept.as_path()));
    ask(
        "a linked run folder",
        [is, lies_inside, contains, None, None],
    );
    link_directory(&removed, &runs.join("01REMOVEDRUN"));
    remove_dir(&removed);
    let contains_removed = Some(("contains", removed.as_path()));
    ask(
        "a linked run folder that was removed",
        [is, lies_inside, contains, None, contains_removed],
    );
    // A link that leads to a second one: who can write the folder of the second can replace it.
    let way = root.join("way");
    let step = way.join("step");
    create_dir(&way);
    link_directory(&kept, &step);
    wrong.extend(misjudged(
        "a second link that no run folder leads to",
        &repo,
        &private_root,
        &[(&way, None)],
    ));
    link_directory(&step, &runs.join("01TWICELINKEDRUN"));
    wrong.extend(misjudged(
        "a run folder that leads to a second link",
        &repo,
        &private_root,
        &[(&way, Some((&step, LINKED_RUN_WORDS)))],
    ));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Asks the mount context of `checkout` about each source and returns what is wrong with the
/// answers. A source is to be refused because it contains the given place, in the given words, or
/// accepted where it comes with none.
fn misjudged(
    case: &str,
    checkout: &Path,
    private_root: &Path,
    sources: &[(&Path, Option<(&Path, &str)>)],
) -> Vec<String> {
    use crate::runner::container::resolve::refuse_excluded;

    let selection = config::RunnerSelection {
        kind: RunnerKind::Container,
        image: Some("ghcr.io/example/upstroke-runner:entry".to_owned()),
        credential_volumes: BTreeMap::new(),
        mounts: sources
            .iter()
            .enumerate()
            .map(|(index, (source, _))| config::RunnerMount {
                source: source.to_path_buf(),
                target: format!("/data-{index}"),
                read_only: false,
            })
            .collect(),
        from_config: true,
    };
    let context = match mount_context(&selection, checkout, private_root) {
        Ok(context) => context,
        Err(error) => return vec![format!("{case}: the mount context does not bind: {error}")],
    };
    let mut wrong = Vec::new();
    for (source, refusal) in sources {
        let expected = refusal
            .map(|(place, words)| format!("its source contains `{}`, {words}", place.display()));
        let got = refuse_excluded(source, context.excluded());
        let right = match (&got, &expected) {
            (Ok(()), None) => true,
            (Err(reason), Some(expected)) => reason.contains(expected),
            _ => false,
        };
        if !right {
            wrong.push(format!(
                "{case}: `{}` was to get {expected:?} and got {got:?}",
                source.display()
            ));
        }
    }
    wrong
}

const GIT_WORDS: &str = "authoritative Git, which never crosses the boundary";
const LINKED_RUN_WORDS: &str =
    "a run's private half, which a link in the private root's `runs` names";

/// Makes the repository `main` with one commit in `root`, and has Git add the linked worktree
/// `checkout` beside it. Returns both.
fn linked_worktree(root: &Path) -> (PathBuf, PathBuf) {
    use crate::workspace_manager::fixture::{create_dir, git};

    let main = root.join("main");
    create_dir(&main);
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["config", "user.email", "tests@upstroke.local"]);
    git(&main, &["config", "user.name", "upstroke tests"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "seed"]);
    git(&main, &["worktree", "add", "-q", "--detach", "../checkout"]);
    (main, root.join("checkout"))
}

/// Git's answer for its directory has every link resolved. Who can write a folder that holds a
/// link on the way there can replace the link, so a mount of that folder is refused. The link is
/// there before the path goes through it, and by itself it refuses nothing.
#[test]
fn a_mount_that_holds_a_link_on_the_way_to_gits_folder_is_refused() {
    use crate::runner::container::resolve::canonical_spelling;
    use crate::workspace_manager::fixture::{
        as_git_writes_it, create_dir, link_directory, remove_file,
    };

    let case_root = |tree: &ScratchTree| {
        let root = canonical_spelling(tree.path());
        for name in ["way", "beside", "private"] {
            create_dir(&root.join(name));
        }
        root
    };
    let mut wrong = Vec::new();
    let mut ask = |case: &str, root: &Path, checkout: &Path, place: Option<&Path>| {
        let stage = if place.is_some() { "with" } else { "without" };
        wrong.extend(misjudged(
            &format!("{case}, {stage} the link in the path"),
            checkout,
            &root.join("private"),
            &[
                (&root.join("way"), place.map(|place| (place, GIT_WORDS))),
                (&root.join("beside"), None),
            ],
        ));
    };

    for (case, below, relative) in [
        ("a. a .git file", None, false),
        ("b. a .git file above the folder", Some("below"), false),
        ("c. a .git file with a relative text", None, true),
    ] {
        let tree = scratch("entry-way-git-file");
        let root = case_root(&tree);
        let (main, checkout) = linked_worktree(&root);
        let asked = below.map_or_else(|| checkout.clone(), |name| checkout.join(name));
        create_dir(&asked);
        let step = root.join("way").join("step");
        link_directory(&main, &step);
        ask(case, &root, &asked, None);

        let spelled = if relative {
            Path::new("..").join("way").join("step")
        } else {
            step.clone()
        };
        let admin = spelled.join(".git").join("worktrees").join("checkout");
        let pointer = checkout.join(".git");
        // Removed first, because Git for Windows hides the file, and a hidden file may refuse to be
        // created anew.
        remove_file(&pointer);
        write_file(
            &pointer,
            format!("gitdir: {}\n", as_git_writes_it(&admin)).as_bytes(),
        );
        ask(case, &root, &asked, Some(&step));
    }

    #[cfg(unix)]
    {
        use crate::workspace_manager::fixture::git;

        let kept_elsewhere = |root: &Path| {
            let checkout = root.join("checkout");
            create_dir(&checkout);
            git(
                &checkout,
                &["init", "-q", "-b", "main", "--separate-git-dir", "../kept"],
            );
            checkout
        };

        let case = "d. .git is a link to a link";
        let tree = scratch("entry-way-git-link");
        let root = case_root(&tree);
        let checkout = kept_elsewhere(&root);
        let step = root.join("way").join("step");
        link_directory(&root.join("kept"), &step);
        ask(case, &root, &checkout, None);
        remove_file(&checkout.join(".git"));
        link_directory(&step, &checkout.join(".git"));
        ask(case, &root, &checkout, Some(&step));

        let case = "e. .git is a link to a file";
        let tree = scratch("entry-way-git-file-link");
        let root = case_root(&tree);
        let checkout = kept_elsewhere(&root);
        let file = root.join("way").join("down").join("file");
        write_file(&file, b"gitdir: ../kept\n");
        ask(case, &root, &checkout, None);
        remove_file(&checkout.join(".git"));
        link_directory(&file, &checkout.join(".git"));
        ask(case, &root, &checkout, Some(&file));

        let case = "f. commondir";
        let tree = scratch("entry-way-commondir");
        let root = case_root(&tree);
        let (main, checkout) = linked_worktree(&root);
        let step = root.join("way").join("step");
        link_directory(&main, &step);
        ask(case, &root, &checkout, None);
        let record = main.join(".git/worktrees/checkout/commondir");
        write_file(
            &record,
            format!("{}\n", as_git_writes_it(&step.join(".git"))).as_bytes(),
        );
        ask(case, &root, &checkout, Some(&step));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The pointer and the path it gives come back as they are spelled, and only when that path leads
/// to Git's answer. Anything else is refused: a wrong spelling would leave its links unlisted.
#[test]
fn gits_folder_is_found_as_the_checkout_spells_it_or_the_check_refuses() {
    use super::checks::spelled_git_paths;
    use crate::runner::container::resolve::canonical_spelling;
    use crate::workspace_manager::fixture::create_dir;
    use std::ffi::OsStr;

    let mut wrong = Vec::new();
    // The expected paths, or what a refusal has to name.
    let mut ask = |case: &str,
                   start: &Path,
                   answer: &Path,
                   inherited: Option<&OsStr>,
                   expected: Result<[&Path; 2], &[&Path]>| {
        let got = spelled_git_paths(start, answer, inherited);
        let right = match (&got, &expected) {
            // As text, because equal paths may be spelled differently.
            (Ok(got), Ok(expected)) => {
                got.each_ref().map(|path| path.as_os_str()) == expected.map(Path::as_os_str)
            }
            (Err(error), Err(named)) => {
                let said = error.to_string();
                named
                    .iter()
                    .all(|path| said.contains(&path.display().to_string()))
            }
            _ => false,
        };
        if !right {
            wrong.push(format!("{case}: was to get {expected:?} and got {got:?}"));
        }
    };

    let tree = scratch("entry-spelled-relative");
    let root = canonical_spelling(tree.path());
    let (start, kept) = (root.join("start"), root.join("kept"));
    create_dir(&start);
    create_dir(&kept);
    let spelled = start.join("../kept");
    ask(
        "a relative GIT_DIR",
        &start,
        &kept,
        Some(OsStr::new("../kept")),
        Ok([&spelled, &spelled]),
    );

    let tree = scratch("entry-spelled-file");
    let root = canonical_spelling(tree.path());
    let start = root.join("start");
    let folder = root.join("place").join("down");
    let kept = root.join("place").join("kept");
    create_dir(&start);
    create_dir(&kept);
    let file = folder.join("pointer");
    write_file(&file, b"gitdir: ../kept\r\n");
    ask(
        "a GIT_DIR that names a file",
        &start,
        &kept,
        Some(file.as_os_str()),
        Ok([&file, &folder.join("../kept")]),
    );

    let tree = scratch("entry-spelled-above");
    let root = canonical_spelling(tree.path());
    let start = root.join("start");
    let above = root.join(".git");
    create_dir(&start.join(".git"));
    create_dir(&above);
    ask(
        "an empty .git folder in the start folder",
        &start,
        &above,
        None,
        Ok([&above, &above]),
    );

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt as _;

        let tree = scratch("entry-spelled-bytes");
        let root = canonical_spelling(tree.path());
        let start = root.join("start");
        let kept = root.join(OsStr::from_bytes(b"kept-\xff"));
        create_dir(&kept);
        let pointer = start.join(".git");
        write_file(&pointer, b"gitdir: ../kept-\xff\n");
        ask(
            "a text that is not valid Unicode",
            &start,
            &kept,
            None,
            Ok([&pointer, &start.join(OsStr::from_bytes(b"../kept-\xff"))]),
        );
    }

    let tree = scratch("entry-spelled-no-pointer");
    let root = canonical_spelling(tree.path());
    let (start, kept) = (root.join("start"), root.join("kept"));
    create_dir(&kept);
    let pointer = start.join(".git");
    write_file(&pointer, b"../kept\n");
    ask(
        "a .git file without \"gitdir: \"",
        &start,
        &kept,
        None,
        Err(&[&pointer]),
    );

    let tree = scratch("entry-spelled-nothing");
    let root = canonical_spelling(tree.path());
    let (start, kept) = (root.join("start"), root.join("kept"));
    create_dir(&start.join(".git"));
    create_dir(&kept);
    ask(
        "a .git that leads elsewhere",
        &start,
        &kept,
        None,
        Err(&[&start, &kept]),
    );
    ask(
        "a GIT_DIR that leads elsewhere, beside a .git that is Git's answer",
        &start,
        &start.join(".git"),
        Some(kept.as_os_str()),
        Err(&[&start, &start.join(".git")]),
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Names the scratch root to the child of the test below.
#[cfg(unix)]
const TODAYS_LINKS_ROOT: &str = "UPSTROKE_TODAYS_LINKS_ROOT";

/// A resumed run holds its private root resolved, and Git answers with every link resolved, while
/// the program still reaches both by today's `HOME` and `GIT_DIR`. A mount that holds a link on
/// either way is refused. The variables are a child's alone, because they are the whole process's.
#[cfg(unix)]
#[test]
fn the_links_on_the_way_to_todays_private_root_and_git_dir_are_withheld() {
    use crate::runner::container::resolve::canonical_spelling;
    use crate::workspace_manager::fixture::{create_dir, git, link_directory};

    let tree = scratch("entry-todays-links");
    let root = canonical_spelling(tree.path());
    let [
        home,
        home_way,
        git_way,
        repo,
        private_root,
        beside,
        today,
        today_runs_kept,
    ] = [
        "home",
        "home-way",
        "git-way",
        "repo",
        "private",
        "beside",
        "today",
        "today-runs-kept",
    ]
    .map(|name| root.join(name));
    for directory in [
        &home,
        &home_way,
        &git_way,
        &repo,
        &private_root,
        &beside,
        &today,
        &today_runs_kept,
    ] {
        create_dir(directory);
    }
    git(&repo, &["init", "-q", "-b", "main"]);
    link_directory(&today, &home_way.join("step"));
    // Behind `.upstroke` and not on the way to `home`, where the credential locations below a
    // linked home would be withheld with it.
    link_directory(&home_way.join("step"), &home.join(".upstroke"));
    link_directory(&repo, &git_way.join("step"));
    // The recorded private root has no `runs`, so only today's leads to this one.
    let kept = today_runs_kept.join("kept");
    create_dir(&kept);
    create_dir(&today.join("runs"));
    link_directory(&kept, &today.join("runs").join("01LINKEDRUN"));

    let wrong = misjudged(
        "without the variables",
        &repo,
        &private_root,
        &[
            (&home_way, None),
            (&git_way, None),
            (&today_runs_kept, None),
            (&beside, None),
        ],
    );
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::topology::entry::tests::todays_links_child",
        &[
            ("HOME", home.as_os_str()),
            ("GIT_DIR", git_way.join("step").join(".git").as_os_str()),
            (TODAYS_LINKS_ROOT, root.as_os_str()),
        ],
        std::time::Duration::from_secs(180),
    );
    assert!(
        wrong.is_empty()
            && ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("1 passed"),
        "{}\nthe child with the variables: {ended}",
        wrong.join("\n")
    );
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn todays_links_child() {
    let Some(root) = std::env::var_os(TODAYS_LINKS_ROOT).map(PathBuf::from) else {
        return;
    };
    let [home_way, git_way] = ["home-way", "git-way"].map(|name| root.join(name));
    let today_runs_kept = root.join("today-runs-kept");
    let private_words = "the private root, which holds every run's private artifacts";
    let wrong = misjudged(
        "with the variables",
        &root.join("repo"),
        &root.join("private"),
        &[
            (&home_way, Some((&home_way.join("step"), private_words))),
            (&git_way, Some((&git_way.join("step"), GIT_WORDS))),
            (
                &today_runs_kept,
                Some((&today_runs_kept.join("kept"), LINKED_RUN_WORDS)),
            ),
            (&root.join("beside"), None),
        ],
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A run's folder in the checkout's `.upstroke/runs` may be a link to storage elsewhere, and the
/// program reads that run's event log through it: a mount that reaches the log is refused.
#[test]
fn a_mount_of_an_event_log_kept_elsewhere_through_a_link_in_the_checkout_is_refused() {
    use crate::runner::container::resolve::{canonical_spelling, refuse_excluded};
    use crate::workspace_manager::fixture::{create_dir, git, link_directory};

    let tree = scratch("entry-linked-public-run-folder");
    let root = canonical_spelling(tree.path());
    let repo = root.join("repo");
    let private_root = root.join("private");
    let elsewhere = root.join("elsewhere");
    let kept = elsewhere.join("kept");
    let inside = kept.join("inside");
    let beside = elsewhere.join("beside");
    for directory in [&repo, &private_root, &inside, &beside] {
        create_dir(directory);
    }
    git(&repo, &["init", "-q", "-b", "main"]);
    let runs = crate::rundir::runs_root(&repo);
    create_dir(&runs);
    let selection = config::RunnerSelection {
        kind: RunnerKind::Container,
        image: Some("ghcr.io/example/upstroke-runner:entry".to_owned()),
        credential_volumes: BTreeMap::new(),
        mounts: vec![config::RunnerMount {
            source: kept.clone(),
            target: "/data".to_owned(),
            read_only: false,
        }],
        from_config: true,
    };
    let answers = || {
        let context =
            mount_context(&selection, &repo, &private_root).expect("the mount context binds");
        [&kept, &inside, &elsewhere, &beside]
            .map(|source| refuse_excluded(source, context.excluded()).err())
    };

    assert_eq!(answers(), [None, None, None, None], "without the link");
    link_directory(&kept, &runs.join("01LINKEDRUN"));
    let [is, lies_inside, contains, neighbour] = answers();
    for (relation, got) in [
        ("is", is),
        ("lies inside", lies_inside),
        ("contains", contains),
    ] {
        let expected = format!(
            "its source {relation} `{}`, a run's event log, which a link in the checkout's \
             `.upstroke/runs` names",
            kept.display()
        );
        assert!(
            got.as_ref()
                .is_some_and(|reason| reason.contains(&expected)),
            "expected {expected:?}, got {got:?}"
        );
    }
    assert_eq!(neighbour, None, "a folder beside it stays free");

    // A link that leads to a second one: who can write the folder of the second can replace it.
    let way = root.join("way");
    let step = way.join("step");
    create_dir(&way);
    link_directory(&kept, &step);
    let mut wrong = misjudged(
        "a second link that no run folder leads to",
        &repo,
        &private_root,
        &[(&way, None)],
    );
    link_directory(&step, &runs.join("01TWICELINKEDRUN"));
    wrong.extend(misjudged(
        "a run folder that leads to a second link",
        &repo,
        &private_root,
        &[(
            &way,
            Some((
                &step,
                "a run's event log, which a link in the checkout's `.upstroke/runs` names",
            )),
        )],
    ));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A container can be created long after the run started, so each one gets the start's whole check
/// again: a change on the host that makes a mount reach a withheld path refuses the next container,
/// whether it came before the runner was made or between two containers of one runner.
#[test]
fn every_container_repeats_the_mount_check_of_the_start() {
    use crate::runner::container::resolve::{canonical_spelling, resolve_container};
    use crate::runner::invocation::{AttemptRole, InvocationId};
    use crate::topology::events::{AttemptNumber, GenerationId};
    use crate::topology::registry::TaskKey;
    use crate::workspace_manager::fixture::{
        as_git_writes_it, create_dir, link_directory, remove_file,
    };

    const RUN_ID: &str = "01KZRN48A4ZK3AEDST3RJ8HMA4";
    const REFERENCE: &str = "ghcr.io/example/upstroke-runner:entry";

    /// What happens on the host after the start. The paths come from the world's root.
    struct Change {
        name: &'static str,
        make: fn(&Path),
        /// The words of the refusal of a mount of `way`.
        refusal: fn(&Path) -> String,
        /// Whether a mount of `beside` is planned all the same.
        spares_beside: bool,
    }
    let changes = [
        Change {
            name: "a run folder in the private root's `runs` becomes a link",
            make: |root| {
                let runs = root.join("private").join("runs");
                create_dir(&runs);
                link_directory(&root.join("way").join("kept"), &runs.join("01LINKEDRUN"));
            },
            refusal: |root| {
                format!(
                    "its source contains `{}`, {LINKED_RUN_WORDS}",
                    root.join("way").join("kept").display()
                )
            },
            spares_beside: true,
        },
        Change {
            name: "a run folder in the checkout's `.upstroke/runs` becomes a link",
            make: |root| {
                let runs = rundir::runs_root(&root.join("checkout"));
                create_dir(&runs);
                link_directory(&root.join("way").join("kept"), &runs.join("01LINKEDRUN"));
            },
            refusal: |root| {
                format!(
                    "its source contains `{}`, a run's event log, which a link in the checkout's \
                     `.upstroke/runs` names",
                    root.join("way").join("kept").display()
                )
            },
            spares_beside: true,
        },
        Change {
            name: "the `.git` file passes through a link",
            make: |root| {
                let pointer = root.join("checkout").join(".git");
                let admin = root
                    .join("way")
                    .join("step")
                    .join(".git")
                    .join("worktrees")
                    .join("checkout");
                // Removed first, because Git for Windows hides the file, and a hidden file may
                // refuse to be created anew.
                remove_file(&pointer);
                write_file(
                    &pointer,
                    format!("gitdir: {}\n", as_git_writes_it(&admin)).as_bytes(),
                );
            },
            refusal: |root| {
                format!(
                    "its source contains `{}`, {GIT_WORDS}",
                    root.join("way").join("step").display()
                )
            },
            spares_beside: true,
        },
        // The program makes this folder itself later, and then the way leads into `way`.
        #[cfg(unix)]
        Change {
            name: "the private root's `upstroke.toml` goes back out of a folder that isn't there",
            make: |root| {
                link_directory(
                    Path::new("containers/../../way/end"),
                    &root.join("private").join("upstroke.toml"),
                );
            },
            refusal: |root| {
                format!(
                    "[runner] mounts are configured, and `{}` is not there, and the way goes back \
                     from it through `..`",
                    root.join("private").join("containers").display()
                )
            },
            spares_beside: false,
        },
    ];

    let runtime = FakeRuntime::new(ContainerTrace::off());
    runtime.add_image(IMAGE_ID, None);
    runtime.tag(REFERENCE, IMAGE_ID);

    let mut wrong = Vec::new();
    for change in &changes {
        for between_two_containers in [false, true] {
            let case = format!(
                "{}, {}",
                change.name,
                if between_two_containers {
                    "between two containers of one runner"
                } else {
                    "before the runner is made"
                }
            );
            let tree = scratch("entry-mount-each-container");
            let root = canonical_spelling(tree.path());
            let (way, beside, private_root) =
                (root.join("way"), root.join("beside"), root.join("private"));
            for directory in [&way.join("kept"), &beside, &private_root] {
                create_dir(directory);
            }
            let (main, checkout) = linked_worktree(&root);
            link_directory(&main, &way.join("step"));

            let at_the_start = |source: &Path| {
                let selection = config::RunnerSelection {
                    kind: RunnerKind::Container,
                    image: Some(REFERENCE.to_owned()),
                    credential_volumes: BTreeMap::new(),
                    mounts: vec![config::RunnerMount {
                        source: source.to_path_buf(),
                        target: "/data".to_owned(),
                        read_only: false,
                    }],
                    from_config: true,
                };
                let context = mount_context(&selection, &checkout, &private_root)
                    .unwrap_or_else(|error| panic!("{case}: no mount context: {error}"));
                resolve_container(&runtime, &selection, &context).unwrap_or_else(|refusal| {
                    panic!(
                        "{case}: the start accepts a mount of `{}`: {refusal}",
                        source.display()
                    )
                })
            };
            let policies = [&way, &beside].map(|source| at_the_start(source));

            let runner = |policy: &RunnerPolicy| {
                let git_dir = Workspace::open(&checkout)?.worktree_git_dir()?;
                container_runner(
                    policy,
                    RunIdentity {
                        private_root: private_root.clone(),
                        run_id: RUN_ID.to_owned(),
                        run_dir: rundir::public_dir(&checkout, RUN_ID),
                        incarnation: "01KZTAAAAAAAAAAAAAAAAAAAAA".to_owned(),
                        repo_key: RepoKey::for_worktree_git_dir(&git_dir)?.as_str().to_owned(),
                    },
                    &checkout,
                    &private_root,
                    RepositoryGit {
                        git_dir: &git_dir,
                        common_dir: &main.join(".git"),
                    },
                    vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())],
                )
            };
            let gate = crate::runner::gate_request(
                ShellKind::Sh.spec("exit 0"),
                private_root.join("gate"),
                std::time::Duration::from_secs(10),
                InvocationId::attempt(
                    TaskKey(0),
                    GenerationId(0),
                    AttemptNumber(1),
                    AttemptRole::Gate(0),
                    0,
                ),
            );

            let answers = if between_two_containers {
                let runners = policies.each_ref().map(|policy| {
                    let runner = runner(policy)
                        .unwrap_or_else(|error| panic!("{case}: no container runner: {error}"));
                    if let Err(error) = runner.plan(&gate) {
                        panic!("{case}: the container before the change is planned: {error}");
                    }
                    runner
                });
                (change.make)(&root);
                runners.map(|runner| runner.plan(&gate).err())
            } else {
                (change.make)(&root);
                policies
                    .each_ref()
                    .map(|policy| runner(policy).and_then(|runner| runner.plan(&gate)).err())
            };
            let refusal = (change.refusal)(&root);
            let expected = [Some(&refusal), (!change.spares_beside).then_some(&refusal)];
            for ((name, answer), expected) in
                ["way", "beside"].into_iter().zip(answers).zip(expected)
            {
                let answer = answer.map(|error| error.to_string());
                let right = match (&answer, expected) {
                    (None, None) => true,
                    (Some(said), Some(expected)) => said.contains(expected),
                    _ => false,
                };
                if !right {
                    wrong.push(format!(
                        "{case}: a mount of `{name}` was to get {expected:?} and got {answer:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
