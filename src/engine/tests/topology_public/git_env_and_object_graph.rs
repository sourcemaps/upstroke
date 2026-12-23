#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use super::*;

/// A gate that builds a repository of its own in a temporary directory, installs
/// a blob replacement there, and passes only if Git honours it. Under a
/// process-wide replacement setting (`ObjectGraph::Recorded`, the old schema-4
/// host composition) it fails; under the managed repository's conditional
/// include (`ObjectGraph::RecordedIn`) it passes.
#[cfg(unix)]
const UNRELATED_REPOSITORY_GATE: &str = "\n[[gates]]\nname = \"unrelated-replacement\"\n\
     cmd = 'd=$(mktemp -d) && git -C \"$d\" init -q && printf \"one\\n\" > \"$d/f\" && \
     git -C \"$d\" add f && git -C \"$d\" -c user.name=gate -c user.email=gate@upstroke.local \
     commit -qm one && a=$(git -C \"$d\" rev-parse HEAD:f) && \
     b=$(printf \"replaced\\n\" | git -C \"$d\" hash-object -w --stdin) && \
     git -C \"$d\" replace \"$a\" \"$b\" && test \"$(git -C \"$d\" show HEAD:f)\" = replaced; \
     s=$?; rm -rf \"$d\"; exit $s'\n";

/// P12-W6 (with P12-W19's composition half): both public paths run their roles
/// on the managed repository's recorded graph and leave every other repository's
/// replacements alone. The managed repository pins `core.useReplaceRefs = true`
/// and replaces the committed probe blob; one gate reads the snapshot's bytes,
/// one reads through the object graph, and one builds an unrelated repository
/// whose replacement must hold, which a process-wide setting would defeat.
#[cfg(unix)]
pub(super) fn run_a_schema_4_run_and_resume_read_the_recorded_graph_and_leave_other_repositories_theirs()
 {
    let status = crate::workspace_manager::fixture::run_replacement_witness_child(
        "engine::tests::topology_public::topology_object_graph_helper",
    );
    assert!(
        status.success(),
        "the child drives a schema-4 `engine::run_with` and `engine::resume_with` over a \
         repository whose committed probe blob carries a replacement, and ended {status:?}"
    );
}

#[cfg(unix)]
pub(super) fn run_topology_object_graph_helper() {
    if std::env::var_os(crate::workspace_manager::fixture::REPLACEMENT_WITNESS).is_none() {
        return;
    }
    crate::workspace_manager::fixture::assert_replacement_controls_pinned("topology-object-graph");
    let config = format!(
        "[interaction]\nmode = \"never\"\n\n{V1_OBJECT_GRAPH_GATES}{UNRELATED_REPOSITORY_GATE}"
    );

    let (_tree, repo) = replaced_probe_repo("topographrun", WORKER_ONLY_PLAN, &config);
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let report = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the fresh run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");
    assert!(committed(&report, "t1"), "{report:?}");

    let (_tree, repo) = replaced_probe_repo("topographresume", WORKER_ONLY_PLAN, &config);
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let parked = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the first run");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:?}");
    until_released(&repo, &parked.run_id);
    let question = parked
        .questions
        .first()
        .expect("a question was raised")
        .question
        .id
        .to_string();
    submit_answer(
        &repo,
        &question,
        crate::answer::Reply::Text("the first".to_owned()),
    )
    .expect("the answer");
    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    resume.config_path = Some(repo.join("upstroke.toml"));
    let resumed = resume_with(&resume, &BorrowedTopologyStub(&stub)).expect("the resume");
    assert_eq!(resumed.outcome(), RunOutcome::Complete, "{resumed:?}");
    assert!(committed(&resumed, "t1"), "{resumed:?}");
}

/// P12-W7: a schema-4 run in a checkout whose environment carries a relative
/// `GIT_COMMON_DIR`, through a linked registry, completes, and its gate sees the
/// run's common directory as the absolute path it names.
#[cfg(unix)]
pub(super) fn run_a_schema_4_run_under_a_relative_common_dir_completes_and_its_roles_see_the_absolute_one()
 {
    let tree = temp_engine_scratch("topology-relative-common");
    let root = tree.path();
    let repo = root.join("source/a/b/c/d/repo");
    fs_create_dir_all(&repo).expect("the repository, six levels below the scratch root");
    git_in(&repo, &["init", "-q", "-b", "main"]);
    git_in(&repo, &["config", "user.email", "test@upstroke.local"]);
    git_in(&repo, &["config", "user.name", "upstroke tests"]);
    git_in(&repo, &["config", "maintenance.auto", "false"]);
    fs_write(repo.join("README.md"), "seed\n").expect("seed");
    git_in(&repo, &["add", "-A"]);
    git_in(&repo, &["commit", "-q", "-m", "seed"]);
    let common = root.join("common");
    let expected = fs::canonicalize(root)
        .expect("the scratch root canonicalizes")
        .join("common");
    seed(
        &repo,
        WORKER_ONLY_PLAN,
        Some(&format!(
            "[[gates]]\nname = \"common-dir\"\n\
             cmd = 'case \"$GIT_COMMON_DIR\" in /*) ;; *) exit 1 ;; esac; \
             test \"$(cd \"$GIT_COMMON_DIR\" && pwd -P)\" = \"{}\"'\n",
            expected.display()
        )),
    );
    copy_tree_for_a_layout(&repo.join(".git"), &common);
    let other = root.join("other");
    link_the_registry_into(&common.join("worktrees"), &repo, &other);
    let private = root.join("private");
    fs_create_dir(&private).expect("the private root, one level below the scratch root");
    let before = other_repository_bytes(&other);
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_public::relative_common_dir_topology_helper",
        &[
            (
                "GIT_COMMON_DIR",
                std::ffi::OsStr::new("../../../../../../common"),
            ),
            (INHERITED_RUN_ROOT, repo.as_os_str()),
            (INHERITED_RUN_PRIVATE, private.as_os_str()),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the schema-4 run under a relative GIT_COMMON_DIR completed: {ended}"
    );
    assert!(
        other_repository_bytes(&other) == before,
        "the other repository's objects and refs are byte-identical"
    );
}

#[cfg(unix)]
pub(super) fn run_relative_common_dir_topology_helper() {
    let Some(repo) = std::env::var_os(INHERITED_RUN_ROOT).map(PathBuf::from) else {
        return;
    };
    let private = PathBuf::from(std::env::var_os(INHERITED_RUN_PRIVATE).expect("the private root"));
    let mut opts = options(&repo);
    opts.legacy_writer = false;
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.private_root = Some(private);
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let report = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:?}");
    assert!(committed(&report, "t1"), "{report:?}");
    assert_eq!(
        first_line_of_the_log(&repo, &report.run_id)["data"]["schema"],
        4,
        "a schema-4 run"
    );
}

/// P12-W8: a relative `GIT_OBJECT_DIRECTORY` refuses a schema-4 run and the
/// resume of a schema-4 run before any lock. The parent holds the worktree lock
/// across the child, so a command that reached the lock would refuse as the
/// lock's, not as the relative name's.
#[cfg(unix)]
pub(super) fn run_a_relative_object_directory_refuses_a_schema_4_run_and_its_resume_before_any_lock()
 {
    let (_tree, repo) = temp_engine_repo("topology-relative-objects");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    until_released(&repo, &parked.run_id);
    let held = WorktreeLock::acquire(&repo).expect("the held-lock control");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_public::relative_object_directory_topology_helper",
        &[
            (
                "GIT_OBJECT_DIRECTORY",
                std::ffi::OsStr::new("relative/objects"),
            ),
            (INHERITED_RUN_ROOT, repo.as_os_str()),
            (INHERITED_RUN_ID, std::ffi::OsStr::new(&parked.run_id)),
        ],
        Duration::from_secs(300),
    );
    drop(held);
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "both public paths refused the relative GIT_OBJECT_DIRECTORY before the lock: {ended}"
    );
    drop(WorktreeLock::acquire(&repo).expect("no-leak check: no worktree lock is left held"));
}

#[cfg(unix)]
pub(super) fn run_relative_object_directory_topology_helper() {
    let Some(repo) = std::env::var_os(INHERITED_RUN_ROOT).map(PathBuf::from) else {
        return;
    };
    let run_id = std::env::var_os(INHERITED_RUN_ID)
        .and_then(|id| id.into_string().ok())
        .expect("the parked run's id");
    let names = |repo: &Path| {
        let mut names: Vec<String> = fs::read_dir(rundir::runs_root(repo))
            .expect("the runs root")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let runs = names(&repo);
    let log = rundir::public_dir(&repo, &run_id).join("events.jsonl");
    let before = fs::read(&log).expect("the parked run's log");
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);

    let refused = run_with(&topology_options(&repo), &BorrowedTopologyStub(&stub))
        .expect_err("a relative GIT_OBJECT_DIRECTORY refuses a fresh schema-4 run");
    let said = refused.to_string();
    assert!(
        said.contains("GIT_OBJECT_DIRECTORY") && !said.contains("already driving worktree"),
        "{said}"
    );
    assert_eq!(
        names(&repo),
        runs,
        "the refused run created a run directory"
    );

    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    let refused = resume_with(&resume, &BorrowedTopologyStub(&stub))
        .expect_err("a relative GIT_OBJECT_DIRECTORY refuses the schema-4 resume");
    let said = refused.to_string();
    assert!(
        said.contains("GIT_OBJECT_DIRECTORY") && !said.contains("already driving worktree"),
        "{said}"
    );
    assert_eq!(
        fs::read(&log).expect("the log"),
        before,
        "the refused resume wrote"
    );
}

/// One implementation task, two attempts at one tier.
#[cfg(unix)]
const LINKING_PLAN: &str = "## Implement the widget\n\
                            <!-- upstroke: id=t1 kind=implement depends= -->\nMake it.\n";

#[cfg(unix)]
const TWO_ATTEMPTS: &str = "[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n";

/// Shell that sets `$beside` to the folder the scratch repository lies in, from any checkout of it.
/// A command that starts with it needs no path of the test, and such a path can have a quote in it.
/// It has no single quote itself, so it can stand in a gate's `cmd`.
#[cfg(unix)]
const BESIDE: &str = "beside=$(git rev-parse --path-format=absolute --git-common-dir) && \
                      beside=${beside%/*/*}";

/// `text` as one word of a shell line, also when it has a single quote in it.
#[cfg(unix)]
fn shell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The attempt records the log holds, in order: a failed attempt's stands in its
/// `attempt_finished`, and that of one that passed in its `candidate_prepared`.
#[cfg(unix)]
fn attempt_records(events: &[serde_json::Value]) -> Vec<serde_json::Value> {
    events
        .iter()
        .filter_map(|event| match event["event"].as_str() {
            Some("attempt_finished") => Some(event["data"]["record"].clone()),
            Some("candidate_prepared") => Some(event["data"]["attempt"].clone()),
            _ => None,
        })
        .collect()
}

/// The worker's change holds a link to the operator's installed packages, and the gate installs:
/// it empties the folder it finds under that name. The attempt fails before that gate starts, its
/// checkout goes, and the next attempt passes without the link.
#[cfg(unix)]
pub(super) fn run_a_link_to_the_operators_packages_fails_the_attempt_before_a_gate_empties_them() {
    let (tree, repo) = temp_engine_repo("topology-link-packages");
    let linked = tree.path().join("the-worker-linked");
    let followed = tree.path().join("a-gate-met-the-link");
    let worktrees = tree.path().join("worktrees.txt");
    fs_write(repo.join(".gitignore"), "node_modules/\n").expect("the ignore file");
    seed(
        &repo,
        LINKING_PLAN,
        Some(&format!(
            "{TWO_ATTEMPTS}\n[[gates]]\nname = \"install\"\n\
             cmd = '{BESIDE} && \
             if [ -h node_modules ]; then : > \"$beside/a-gate-met-the-link\"; fi && \
             mkdir -p node_modules && rm -rf node_modules/* && \
             git worktree list > \"$beside/worktrees.txt\"'\n"
        )),
    );
    let packages = repo.join("node_modules");
    let installed = packages.join("pkg").join("index.js");
    fs_create_dir_all(packages.join("pkg")).expect("the operator's package");
    fs_write(&installed, "module.exports = 1;\n").expect("the operator's file");

    let stub = TopologyStub::new(
        &format!(
            "{BESIDE} && if [ -e \"$beside/the-worker-linked\" ]; then rm -f node_modules; else \
             ln -s \"$beside/repo/node_modules\" node_modules && \
             test -f node_modules/pkg/index.js && : > \"$beside/the-worker-linked\"; fi && \
             {TOPOLOGY_STUB_EDIT}"
        ),
        0,
    );
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the run ends");
    assert!(
        linked.exists(),
        "the premise: the first worker reached the operator's file through its link: {report:#?}"
    );
    assert_eq!(
        fs::read_to_string(&installed).ok().as_deref(),
        Some("module.exports = 1;\n"),
        "the operator's installed file has its bytes: {report:#?}"
    );
    assert!(!followed.exists(), "a gate ran with the link in place");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(task(&report, "t1").attempts.len(), 2, "{report:#?}");
    let listed = fs::read_to_string(&worktrees).expect("the second attempt's gate listed them");
    assert_eq!(
        listed.matches("-gates").count(),
        1,
        "the first attempt's checkout was removed when it failed: {listed}"
    );

    let records = attempt_records(&log_events(&repo, &report.run_id));
    let [first, second] = records.as_slice() else {
        panic!("two attempts: {records:#?}");
    };
    assert_eq!(first["failure"]["kind"], "gate_failed", "{first:#}");
    assert!(
        first["failure"]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("leads out of its checkout: \"node_modules\"")),
        "the failure names the link: {first:#}"
    );
    let reviews = |record: &serde_json::Value| record["reviews"].as_array().map(Vec::len);
    assert_eq!(reviews(first), Some(0), "nothing reviewed it: {first:#}");
    assert!(second["failure"].is_null(), "{second:#}");
    assert!(
        reviews(second).is_some_and(|passes| passes > 0),
        "the premise: this run reviews what its gates pass: {second:#}"
    );
}

/// A link that stays inside the checkout is the change's own business, and a link out of it that
/// the operator committed earlier is the operator's, also when the change makes a file whose name
/// ends with that link's.
#[cfg(unix)]
pub(super) fn run_a_link_inside_the_checkout_and_an_earlier_link_out_of_it_let_the_run_complete() {
    let (tree, repo) = temp_engine_repo("topology-link-inside");
    let outside = tree.path().join("outside");
    fs_create_dir(&outside).expect("a folder beside the checkout");
    fs_symlink(&outside, repo.join("earlier")).expect("the operator's link");
    seed(
        &repo,
        LINKING_PLAN,
        Some(&format!(
            "{TWO_ATTEMPTS}review = {{ enabled = false }}\n\n[[gates]]\nname = \"links\"\n\
             cmd = 'test -h earlier && test -h latest && test -f latest'\n"
        )),
    );
    let stub = TopologyStub::new(
        &format!("{TOPOLOGY_STUB_EDIT} && ln -s agent-output.txt latest && : > not-earlier"),
        0,
    );
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the run ends");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    let records = attempt_records(&log_events(&repo, &report.run_id));
    assert_eq!(records.len(), 1, "the first attempt passed: {records:#?}");
    assert!(records[0]["failure"].is_null(), "{records:#?}");
}

/// The run's registry is a link into another repository, where an unknown common directory
/// refuses the whole run. An attempt whose gates did not start reports none, and still only that
/// attempt fails.
#[cfg(unix)]
pub(super) fn run_a_link_out_fails_only_the_attempt_when_the_registry_is_a_link() {
    let (tree, repo) = temp_engine_repo("topology-link-registry");
    let outside = tree.path().join("outside");
    fs_create_dir(&outside).expect("a folder beside the checkout");
    fs_symlink(&outside, repo.join("earlier")).expect("the operator's link");
    seed(
        &repo,
        LINKING_PLAN,
        Some(&format!(
            "{TWO_ATTEMPTS}review = {{ enabled = false }}\n\n[[gates]]\nname = \"links\"\n\
             cmd = 'test -h earlier && test ! -h latest'\n"
        )),
    );
    let common = fs::canonicalize(repo.join(".git")).expect("the common directory");
    link_the_registry_into(&common.join("worktrees"), &repo, &tree.path().join("other"));
    let private = tree.path().join("private");
    fs_create_dir(&private).expect("the private root");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_public::linked_registry_topology_helper",
        &[
            ("GIT_COMMON_DIR", common.as_os_str()),
            (INHERITED_RUN_ROOT, repo.as_os_str()),
            (INHERITED_RUN_PRIVATE, private.as_os_str()),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the run over a linked registry lost one attempt and completed: {ended}"
    );
}

#[cfg(unix)]
pub(super) fn run_linked_registry_topology_helper() {
    let Some(repo) = std::env::var_os(INHERITED_RUN_ROOT).map(PathBuf::from) else {
        return;
    };
    let private = PathBuf::from(std::env::var_os(INHERITED_RUN_PRIVATE).expect("the private root"));
    let beside = repo.parent().expect("the scratch root").to_path_buf();
    let mut opts = options(&repo);
    opts.legacy_writer = false;
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.private_root = Some(private);
    let stub = TopologyStub::new(
        &format!(
            "if [ -e {mark} ]; then rm -f latest; else \
             ln -s {outside} latest && : > {mark}; fi && {TOPOLOGY_STUB_EDIT}",
            mark = shell_word(&beside.join("the-worker-linked").display().to_string()),
            outside = shell_word(&beside.join("outside").display().to_string())
        ),
        0,
    );
    let report = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the run ends");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(task(&report, "t1").attempts.len(), 2, "{report:#?}");
    let records = attempt_records(&log_events(&repo, &report.run_id));
    assert!(
        records[0]["failure"]["reason"]
            .as_str()
            .is_some_and(|reason| reason.ends_with(": \"latest\"")),
        "the first attempt failed for its own link and not for the earlier one: {records:#?}"
    );
    assert_eq!(
        first_line_of_the_log(&repo, &report.run_id)["data"]["schema"],
        4,
        "a schema-4 run"
    );
}

/// How many names `e` the link `d` of the two changes goes down, and how many folders the operator's
/// link goes up after it: more than any scratch checkout lies below the root. When each `e` is a
/// link, they are fewer links than Linux follows, `d` and the operator's link included.
#[cfg(unix)]
const FOLDERS_DOWN: usize = 32;

/// Slot `k0`'s worker makes `d`, a link that goes [`FOLDERS_DOWN`] folders `e` down, and slot
/// `k1`'s makes `e`, a link to the folder it is in. The operator's `packages` goes to `d`, as many
/// folders up, and on along a path from the root. With `d` alone that ends inside the checkout, and
/// with `e` alone there is no `d`. With both, `d` is the top, and `packages` leads out. Each worker
/// waits until the other has started, so both begin at one base. Any later worker repairs: it
/// removes `e`.
#[cfg(unix)]
fn together_leading_out(markers: &Path) -> String {
    format!(
        "m={markers}; \
         both() {{ : > \"$m/$1\"; i=0; while [ ! -e \"$m/$2\" ] && [ \"$i\" -lt 1000 ]; do \
         sleep 0.05; i=$((i+1)); done; [ -e \"$m/$2\" ]; }}; \
         case \"$(basename \"$PWD\")\" in \
         k0-g0*) both one two && ln -s {down} d && f=widget ;; \
         k1-g0*) both two one && ln -s . e && f=gadget ;; \
         *) rm -f e && f=repaired ;; \
         esac && mkdir -p \"$f\" && echo edited by the topology stub>> \"$f/out.txt\"",
        markers = shell_word(&markers.display().to_string()),
        down = ["e"; FOLDERS_DOWN].join("/")
    )
}

/// Two links the operator committed lead nowhere, because the folder their way starts with is not
/// there. A change that makes the folder and touches neither link leads both out, and the attempt
/// fails before a gate follows them. The next attempt passes without the folder.
#[cfg(unix)]
pub(super) fn run_a_new_folder_that_leads_older_links_out_fails_the_attempt_before_a_gate_follows_them()
 {
    let (tree, repo) = temp_engine_repo("topology-link-new-folder");
    let outside = tree.path().join("outside");
    fs_create_dir(&outside).expect("a folder beside the checkout");
    let theirs = outside.join("theirs.txt");
    fs_write(&theirs, "not in any change\n").expect("the file beside the checkout");
    let outside = fs::canonicalize(&outside).expect("the folder's own path");
    // The first step up leaves `made`, and the others go from the top of a checkout to the root.
    let target = Path::new("made").join("../".repeat(FOLDERS_DOWN + 1)).join(
        outside
            .strip_prefix("/")
            .expect("a canonical path starts at the root"),
    );
    fs_symlink(target, repo.join("current")).expect("the operator's link through `made`");
    fs_symlink("current", repo.join("packages")).expect("the operator's link to that link");
    for link in ["current", "packages"] {
        assert!(
            !repo.join(link).exists(),
            "the premise: `{link}` leads nowhere while there is no `made`"
        );
    }
    seed(
        &repo,
        LINKING_PLAN,
        Some(&format!(
            "{TWO_ATTEMPTS}review = {{ enabled = false }}\n\n[[gates]]\nname = \"install\"\n\
             cmd = 'rm -rf packages/*'\n"
        )),
    );

    let reached = tree.path().join("the-worker-reached-it");
    let stub = TopologyStub::new(
        &format!(
            "{BESIDE} && if [ -e \"$beside/the-worker-reached-it\" ]; then rm -rf made; else \
             mkdir made && echo new > made/new.txt && test -f packages/theirs.txt && \
             : > \"$beside/the-worker-reached-it\"; fi && {TOPOLOGY_STUB_EDIT}"
        ),
        0,
    );
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(&opts, &BorrowedTopologyStub(&stub)).expect("the run ends");
    assert!(
        reached.exists(),
        "the premise: the first worker reached the file through `packages`: {report:#?}"
    );
    assert_eq!(
        fs::read_to_string(&theirs).ok().as_deref(),
        Some("not in any change\n"),
        "the file beside the checkout has its bytes: {report:#?}"
    );
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert_eq!(task(&report, "t1").attempts.len(), 2, "{report:#?}");

    let records = attempt_records(&log_events(&repo, &report.run_id));
    let [first, second] = records.as_slice() else {
        panic!("two attempts: {records:#?}");
    };
    assert!(
        first["failure"]["reason"].as_str().is_some_and(|reason| {
            reason.ends_with("a link leads out of its checkout: \"current\" (and 1 more)")
        }),
        "the failure names the first link and counts the other: {first:#}"
    );
    assert!(second["failure"].is_null(), "{second:#}");
}

/// A link the operator committed leads nowhere. Two changes that do not touch it each pass alone,
/// and together they lead it out. The second one's merge is rejected before a gate follows the
/// link, and its repair, which takes one of the two new links away, completes the run.
#[cfg(unix)]
pub(super) fn run_two_changes_that_together_lead_a_link_out_are_not_merged_and_no_gate_follows_it()
{
    let (tree, repo) = temp_engine_repo("topology-link-together");
    let outside = tree.path().join("outside");
    fs_create_dir(&outside).expect("a folder beside the checkout");
    let theirs = outside.join("theirs.txt");
    fs_write(&theirs, "not in any change\n").expect("the file beside the checkout");
    let outside = fs::canonicalize(&outside).expect("the folder's own path");
    let target = Path::new("d").join("../".repeat(FOLDERS_DOWN)).join(
        outside
            .strip_prefix("/")
            .expect("a canonical path starts at the root"),
    );
    fs_symlink(target, repo.join("packages")).expect("the operator's link through `d`");
    assert!(
        !repo.join("packages").exists(),
        "the premise: `packages` leads nowhere while there is no `d`"
    );
    seed(
        &repo,
        TWO_INDEPENDENT_TASKS,
        Some(
            "[engine]\nmax_parallel = 2\nmax_merge_repairs = 1\n\n\
             [routing]\nreview = { enabled = false }\n\n\
             [[gates]]\nname = \"install\"\ncmd = 'rm -rf packages/*'\n",
        ),
    );
    let markers = tree.path().join("markers");
    fs_create_dir(&markers).expect("the marker directory");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        &together_leading_out(&markers),
        0,
    )));
    let mut opts = topology_options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    let report = run_with(&opts, &source).expect("the run ends");
    assert_eq!(
        fs::read_to_string(&theirs).ok().as_deref(),
        Some("not in any change\n"),
        "the file beside the checkout has its bytes: {report:#?}"
    );

    let events = log_events(&repo, &report.run_id);
    let records = attempt_records(&events);
    assert!(
        records.len() == 3 && records.iter().all(|record| record["failure"].is_null()),
        "both changes and the repair passed alone: {records:#?}"
    );
    let rejected: Vec<_> = events
        .iter()
        .filter(|event| event["event"] == "merge_rejected")
        .collect();
    let [rejected] = rejected.as_slice() else {
        panic!("one merge was rejected: {rejected:#?}");
    };
    assert!(
        rejected["data"]["disposition"]
            .to_string()
            .contains(r#"\"packages\""#),
        "the rejection names the link: {rejected:#}"
    );
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    let merged = git_in(
        &repo,
        &[
            "ls-tree",
            "--name-only",
            &format!("refs/heads/{}", report.branch),
        ],
    );
    let merged: Vec<&str> = merged.lines().collect();
    assert!(
        merged.contains(&"d") && merged.contains(&"packages") && !merged.contains(&"e"),
        "the repair removed `e` alone, and kept `d` and the operator's link: {merged:?}"
    );
}
