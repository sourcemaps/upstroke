#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(unix)]
const INHERITED_COMMON_IMAGE: &str = "upstroke-tests/inherited-common:1";
#[cfg(unix)]
const INHERITED_COMMON_REFUSALS: &str = "UPSTROKE_INHERITED_COMMON_REFUSALS";

#[cfg(unix)]
fn run_directory_names(repo: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(rundir::runs_root(repo))
        .expect("the runs root")
        .map(|entry| {
            entry
                .expect("an entry of the runs root")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[cfg(unix)]
fn record_a_container_runner_mounting(repo: &Path, run_id: &str, mounts: &[(&Path, &str)]) {
    use crate::topology::events::{
        ImageIdentity, MountSourceIdentity, MountSourceKind, RecordedMount, RunnerContract,
        RunnerKind, RunnerPolicy, TopologyEvent, TopologyEventBody,
    };
    use std::os::unix::fs::MetadataExt as _;

    let runner = RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: INHERITED_COMMON_IMAGE.to_owned(),
            id: format!("sha256:{}", "a".repeat(64)),
            digest: None,
        }),
        credential_volumes: Some(std::collections::BTreeMap::new()),
        mounts: mounts
            .iter()
            .map(|(source, target)| {
                let canonical = fs::canonicalize(source).expect("the mounted directory resolves");
                let metadata = fs::metadata(&canonical).expect("the mounted directory");
                RecordedMount {
                    source: canonical.to_str().expect("a UTF-8 source").to_owned(),
                    target: (*target).to_owned(),
                    read_only: false,
                    source_identity: MountSourceIdentity::Unix {
                        kind: MountSourceKind::Directory,
                        device: metadata.dev(),
                        inode: metadata.ino(),
                    },
                }
            })
            .collect(),
    };
    let log = rundir::public_dir(repo, run_id).join("events.jsonl");
    let bytes = fs::read(&log).expect("the parked run's log");
    let end = bytes
        .iter()
        .position(|byte| *byte == b'\n')
        .expect("a committed first line");
    let (first, rest) = bytes.split_at(end);
    let first = std::str::from_utf8(first).expect("a UTF-8 first line");
    let event: TopologyEvent = serde_json::from_str(first).expect("the first line is an event");
    let TopologyEventBody::RunStarted { data } = event.body else {
        panic!("the first line is not `run_started`: {first}");
    };
    let recorded = serde_json::to_string(&data.runner).expect("the recorded runner serializes");
    assert_eq!(
        first.matches(&recorded).count(),
        1,
        "the first line spells its runner `{recorded}` exactly once: {first}"
    );
    let mut planted = first
        .replacen(
            &recorded,
            &serde_json::to_string(&runner).expect("the container runner serializes"),
            1,
        )
        .into_bytes();
    planted.extend_from_slice(rest);
    fs_write(&log, planted).expect("the container runner recorded");
}

#[cfg(unix)]
pub(super) fn run_a_mount_inside_an_inherited_common_directory_is_refused_by_run_and_resume_before_the_runtime_is_asked()
 {
    let (tree, repo) = temp_engine_repo("inherited-common-mount");
    git_in(&repo, &["config", "maintenance.auto", "false"]);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);

    let common = repo.with_file_name("common");
    copy_tree_for_a_layout(&repo.join(".git"), &common);
    let refs = common.join("refs");
    fs_write(
        repo.with_file_name("container.toml"),
        format!(
            "[runner]\nkind = \"container\"\nimage = \"{INHERITED_COMMON_IMAGE}\"\n\
             mounts = [{{ source = \"{}\", target = \"/data\", read_only = false }}]\n",
            refs.display()
        ),
    )
    .expect("a container configuration mounting the common directory's refs");
    record_a_container_runner_mounting(&repo, &parked.run_id, &[(refs.as_path(), "/data")]);

    let bin = tree.path().join("bin");
    fs_create_dir(&bin).expect("the stub runtime's directory");
    let asked = tree.path().join("runtime-asked");
    crate::runner::container::write_program_in_its_own_process(
        &bin.join(crate::runner::container::DOCKER_PROGRAM),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 93\n",
            asked.display()
        ),
    );
    let inherited = crate::util::test_ambient::env_var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&inherited)))
        .expect("a PATH with the stub runtime first");

    let log = rundir::public_dir(&repo, &parked.run_id).join("events.jsonl");
    let before = fs::read(&log).expect("the recorded log");
    let runs = run_directory_names(&repo);
    for (spelling, value) in [
        ("absolute", common.as_os_str()),
        ("relative", std::ffi::OsStr::new("../common")),
    ] {
        let refusals = tree.path().join(format!("refusals-{spelling}"));
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "engine::tests::amendments_and_mounts::inherited_common_dir_mount_child",
            &[
                ("GIT_COMMON_DIR", value),
                ("PATH", path.as_os_str()),
                (INHERITED_RUN_ROOT, repo.as_os_str()),
                (INHERITED_RUN_ID, std::ffi::OsStr::new(&parked.run_id)),
                (INHERITED_COMMON_REFUSALS, refusals.as_os_str()),
            ],
            Duration::from_secs(300),
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "under the {spelling} GIT_COMMON_DIR the run and the resume refused the mount: {ended}"
        );
        let said = fs::read_to_string(&refusals).unwrap_or_else(|error| {
            panic!("the {spelling} cell's child recorded no refusals ({error}): {ended}")
        });
        let canonical = fs::canonicalize(&common).expect("the relocated common directory");
        assert_eq!(
            said.matches(&format!("lies inside `{}`", canonical.display()))
                .count(),
            2,
            "the {spelling} GIT_COMMON_DIR: both refusals name the common directory:\n{said}"
        );
    }
    assert!(
        !asked.exists(),
        "the container runtime was asked: {}",
        fs::read_to_string(&asked).unwrap_or_default()
    );
    assert_eq!(
        fs::read(&log).expect("the recorded log"),
        before,
        "a refused command wrote the recorded log"
    );
    assert_eq!(
        run_directory_names(&repo),
        runs,
        "a refused run created a run directory"
    );
}

#[cfg(unix)]
pub(super) fn run_inherited_common_dir_mount_child() {
    let Some(repo) = crate::util::test_ambient::env_var_os(INHERITED_RUN_ROOT).map(PathBuf::from)
    else {
        return;
    };
    let run_id = crate::util::test_ambient::env_var_os(INHERITED_RUN_ID)
        .and_then(|id| id.into_string().ok())
        .expect("the recorded run's id");
    let common =
        fs::canonicalize(repo.with_file_name("common")).expect("the relocated common directory");
    let names_the_common_directory = |said: &str| {
        said.contains(&format!("lies inside `{}`", common.display()))
            && said.contains("authoritative Git")
    };
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));

    // The parent asserts on the machine's own runtime, so this must not meet the unarmed double.
    let _armed = crate::engine::topology::entry::container_runtime::arm(
        &crate::runner::container::observed::Journal::default(),
    );
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.with_file_name("container.toml"));
    let refused = run_with(&opts, &source).expect_err("a fresh run refuses the configured mount");
    let said = refused.to_string();
    assert!(
        said.contains("[runner] the mount") && names_the_common_directory(&said),
        "the fresh run: {said}"
    );

    let refused = resume_with(&resume_options(&repo, &run_id), &source)
        .expect_err("a resume refuses the recorded mount");
    let resumed = refused.to_string();
    assert!(
        resumed.contains(&format!("run `{run_id}` records the mount"))
            && names_the_common_directory(&resumed)
            && resumed.contains("nothing was published, locked or written"),
        "the resume: {resumed}"
    );
    let refusals = crate::util::test_ambient::env_var_os(INHERITED_COMMON_REFUSALS)
        .expect("the parent names the refusals' file");
    fs_write(refusals, format!("{said}\n{resumed}\n")).expect("the refusals recorded");
}

#[cfg(unix)]
const RECORDED_TARGET_REFUSAL: &str = "UPSTROKE_RECORDED_TARGET_REFUSAL";

#[cfg(unix)]
pub(super) fn run_a_recorded_mount_whose_target_a_fresh_run_refuses_is_refused_by_the_resume_before_the_runtime_is_asked()
 {
    use crate::runner::container::resolve::fixtures::REFUSED_RECORDED_TARGETS;

    let (tree, repo) = temp_engine_repo("recorded-target-resume");
    git_in(&repo, &["config", "maintenance.auto", "false"]);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);

    let shared = tree.path().join("shared");
    fs_create_dir(&shared).expect("a directory the record mounts");
    let bin = tree.path().join("bin");
    fs_create_dir(&bin).expect("the stub runtime's directory");
    let asked = tree.path().join("runtime-asked");
    crate::runner::container::write_program_in_its_own_process(
        &bin.join(crate::runner::container::DOCKER_PROGRAM),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 93\n",
            asked.display()
        ),
    );
    let inherited = crate::util::test_ambient::env_var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&inherited)))
        .expect("a PATH with the stub runtime first");

    let log = rundir::public_dir(&repo, &parked.run_id).join("events.jsonl");
    let runs = run_directory_names(&repo);
    for (index, (targets, needle)) in REFUSED_RECORDED_TARGETS.iter().enumerate() {
        let mounts: Vec<(&Path, &str)> = targets
            .iter()
            .map(|target| (shared.as_path(), *target))
            .collect();
        record_a_container_runner_mounting(&repo, &parked.run_id, &mounts);
        let before = fs::read(&log).expect("the log recording the container runner");
        let refusal = tree.path().join(format!("refusal-{index}"));
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "engine::tests::amendments_and_mounts::recorded_target_resume_child",
            &[
                ("PATH", path.as_os_str()),
                (INHERITED_RUN_ROOT, repo.as_os_str()),
                (INHERITED_RUN_ID, std::ffi::OsStr::new(&parked.run_id)),
                (RECORDED_TARGET_REFUSAL, refusal.as_os_str()),
            ],
            Duration::from_secs(300),
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "{targets:?}: an isolated child resumed the run under the stub runtime: {ended}"
        );
        let said = fs::read_to_string(&refusal).unwrap_or_else(|error| {
            panic!("{targets:?}: the child recorded no refusal ({error}): {ended}")
        });
        assert!(
            said.contains(&format!("run `{}` records the mount", parked.run_id))
                && said.contains(needle)
                && said.contains("A fresh run refuses that target")
                && said.contains("nothing was published, locked or written"),
            "{targets:?}: the resume refuses the recorded target by the rule a fresh run \
             applies: {said}"
        );
        assert_eq!(
            fs::read(&log).expect("the recorded log"),
            before,
            "{targets:?}: a refused resume wrote the recorded log"
        );
    }
    assert!(
        !asked.exists(),
        "the container runtime was asked: {}",
        fs::read_to_string(&asked).unwrap_or_default()
    );
    assert_eq!(
        run_directory_names(&repo),
        runs,
        "a refused resume created a run directory"
    );
}

#[cfg(unix)]
pub(super) fn run_recorded_target_resume_child() {
    let repo = PathBuf::from(
        crate::util::test_ambient::env_var_os(INHERITED_RUN_ROOT)
            .expect("the parent names the recorded repository"),
    );
    let run_id =
        crate::util::test_ambient::env_var(INHERITED_RUN_ID).expect("the recorded run's UTF-8 id");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    // The parent asserts on the machine's own runtime, so this must not meet the unarmed double.
    let _armed = crate::engine::topology::entry::container_runtime::arm(
        &crate::runner::container::observed::Journal::default(),
    );
    let refused = resume_with(&resume_options(&repo, &run_id), &source)
        .expect_err("a resume refuses the recorded target");
    let refusal = crate::util::test_ambient::env_var_os(RECORDED_TARGET_REFUSAL)
        .expect("the parent names the refusal's file");
    fs_write(refusal, refused.to_string()).expect("the refusal recorded");
}

pub(super) fn run_opposite_acceptance_criteria_stay_distinguishable_in_the_prompt() {
    let (_tree, repo) = temp_engine_repo("distinct-criteria");
    let accept = "A\u{1f}B";
    let reject = r"A\u{1f}B";
    let criteria = format!("- Accept {accept}\n- Reject {reject}\n");
    seed(
        &repo,
        &format!(
            "## Parser\n<!-- upstroke: id=t1 depends= -->\nParse it.\n\n### Acceptance\n{criteria}"
        ),
        None,
    );
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let parked = run_harness(
        &topology_options(&repo),
        &Harness {
            adapters: &source,
            answers: Some(&interaction::UnattendedAnswers),
            sleeper: None,
        },
    )
    .expect("run finishes");
    assert_eq!(parked.outcome(), RunOutcome::Parked);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question")
    };
    assert!(asked.question.context.contains(&criteria));
    let shown = crate::answer::show(&repo, asked.question.id.as_str()).expect("prompt");
    let target = |prefix| {
        shown
            .lines()
            .find_map(|l| l.strip_prefix(prefix))
            .expect("criterion")
    };
    assert_ne!(
        target("- Accept "),
        target("- Reject "),
        "opposite criteria name different inputs"
    );
}
