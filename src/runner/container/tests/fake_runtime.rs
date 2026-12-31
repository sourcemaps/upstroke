#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::intent::ContainerIntent;
use super::*;
use crate::rundir::scratch_tree::ScratchTree;
use crate::runner::AgentId;

/// A scratch tree for one test, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-container-<tag>-<pid>-<thread>` and pre-cleaned it with a
/// discarded `remove_dir_all` before it had any claim on the name, then
/// returned a root nothing reclaimed (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`,
/// `PR7-SCRATCH-FIXTURE-LEAK`). A thread id distinguishes two fixtures inside
/// one process and nothing else: a second process, or a second run of this one
/// under a pid Windows recycled, reaches the same name. `acquire` refuses an
/// occupied root rather than emptying it, keys on a ULID no recycled pid can
/// supply, and reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at the
/// end of that statement and deletes the fixture.
pub(super) fn scratch(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

pub(super) const REPO_KEY: &str = "0123456789abcdef";
pub(super) const RUN_A: &str = "01KZRN48A4ZK3AEDST3RJ8HMA4";
pub(super) const RUN_B: &str = "01KZS7R0V1ZD6MC290MG350QXF";
pub(super) const INCARNATION_1: &str = "01KZTAAAAAAAAAAAAAAAAAAAAA";
pub(super) const INCARNATION_2: &str = "01KZTBBBBBBBBBBBBBBBBBBBBB";

pub(super) const IMAGE_ID: &str =
    "sha256:1111111111111111111111111111111111111111111111111111111111111111";
pub(super) const OTHER_IMAGE_ID: &str =
    "sha256:2222222222222222222222222222222222222222222222222222222222222222";
pub(super) const IMAGE_REFERENCE: &str = "ghcr.io/example/upstroke-runner:v1";
pub(super) const MANIFEST_DIGEST: &str =
    "sha256:3333333333333333333333333333333333333333333333333333333333333333";
pub(super) const POLICY_DIGEST: &str =
    "sha256:4444444444444444444444444444444444444444444444444444444444444444";

pub(super) fn shell_probe() -> InvocationId {
    InvocationId::probe(ProbeTarget::Shell, 0).expect("the shell probe identity")
}

pub(super) fn agent_probe() -> InvocationId {
    InvocationId::probe(ProbeTarget::Agent(AgentId::new("claude-code")), 0)
        .expect("the agent probe identity")
}

pub(super) fn intent_for(
    run: &str,
    incarnation: &str,
    invocation: &InvocationId,
) -> ContainerIntent {
    ContainerIntent {
        run_id: run.to_owned(),
        run_dir: format!("/srv/public/{run}"),
        incarnation: incarnation.to_owned(),
        repo_key: REPO_KEY.to_owned(),
        invocation: invocation.render(),
        runner_policy_sha256: POLICY_DIGEST.to_owned(),
    }
}

pub(super) fn name_for(run: &str, incarnation: &str, invocation: &InvocationId) -> ContainerName {
    ContainerName::new(REPO_KEY, run, incarnation, invocation).expect("a container name")
}

fn labels_for(root: &Path, record: &ContainerIntent) -> BTreeMap<String, String> {
    record.labels(root)
}

pub(super) fn spec_for(
    name: &ContainerName,
    record: &ContainerIntent,
    root: &Path,
    image_id: &str,
) -> CreateSpec {
    CreateSpec {
        name: name.as_str().to_owned(),
        image_id: image_id.to_owned(),
        labels: labels_for(root, record),
        mounts: vec![Mount::Path {
            source: PathBuf::from("/srv/work/task"),
            target: "/work".to_owned(),
            read_only: false,
        }],
        env: vec![("HOME".to_owned(), "/home/upstroke".to_owned())],
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
        workdir: Some("/work".to_owned()),
        read_only_root: true,
        user: None,
        open_stdin: false,
    }
}

pub(super) struct Fixture {
    /// The guard over the root [`Fixture::new`] acquired, kept for the
    /// fixture's whole life so the tree is reclaimed when it drops -- on a
    /// panicking assertion as much as on a normal return. `None` when the
    /// caller supplied a root it guards itself ([`Fixture::at`]).
    _tree: Option<ScratchTree>,
    pub(super) root: PathBuf,
    pub(super) trace: ContainerTrace,
    pub(super) runtime: FakeRuntime,
    pub(super) view: DisposableDirView,
    pub(super) plan: LaunchPlan,
}

impl Fixture {
    pub(super) fn new(tag: &str, run: &str, incarnation: &str, invocation: &InvocationId) -> Self {
        let tree = scratch(tag);
        let mut fixture = Self::at(tree.path().to_path_buf(), run, incarnation, invocation);
        fixture._tree = Some(tree);
        fixture
    }

    /// [`Fixture::new`], built in `root`, a directory the caller owns.
    ///
    /// For the witnesses that hold a `rundir::scratch_tree` guard over their
    /// fixture, so that the guard reclaims the fixture's private root however
    /// the witness ends (#292's review round 6). [`Fixture::new`] now holds a
    /// guard of its own and reaches its root through this.
    fn at(root: PathBuf, run: &str, incarnation: &str, invocation: &InvocationId) -> Self {
        // The runtime, view and hooks share one trace so tests can check
        // the order of effects across all three.
        let trace = ContainerTrace::recording();
        let runtime = FakeRuntime::new(trace.clone());
        runtime.add_image(IMAGE_ID, Some(MANIFEST_DIGEST));
        runtime.add_image(OTHER_IMAGE_ID, None);
        runtime.tag(IMAGE_REFERENCE, IMAGE_ID);
        let record = intent_for(run, incarnation, invocation);
        let name = name_for(run, incarnation, invocation);
        let spec = spec_for(&name, &record, &root, IMAGE_ID);
        let view = GitViewRequest {
            path: root.join("views").join(name.as_str()),
            workspace: PathBuf::from("/srv/work/task"),
            head: Some("0".repeat(40)),
        };
        Self {
            // `at` is handed a root the caller guards; `new` puts its own
            // guard in immediately after this returns.
            _tree: None,
            // The plan owns a snapshot of the caller's invocation and the
            // root that the fixture also keeps for independent checks.
            plan: LaunchPlan {
                private_root: root.clone(),
                name,
                invocation: invocation.clone(),
                intent: record,
                spec,
                view,
            },
            view: DisposableDirView::new(trace.clone()),
            runtime,
            trace,
            root,
        }
    }

    pub(super) fn hooks(&self) -> RecordingHooks {
        RecordingHooks::new(self.trace.clone())
    }
}

pub(super) fn at(trace: &ContainerTrace, needle: &str) -> usize {
    trace.position(needle).unwrap_or_else(|| {
        panic!(
            "`{needle}` is not in the trace, which is {:#?}",
            trace.rendered()
        )
    })
}

#[test]
fn an_attached_client_is_settled_or_reported_unresolved_within_its_bound() {
    use super::super::settle_client;
    use std::cell::Cell;

    let grace = Duration::from_millis(100);
    let poll = Duration::from_millis(5);

    let asked = Cell::new(false);
    assert!(
        settle_client(|| true, || asked.set(true), grace, poll),
        "a client that ended with its container is settled"
    );
    assert!(!asked.get(), "and is never asked to stop");

    let delayed = crate::util::test_ambient::instant_now() + Duration::from_millis(40);
    let asked = Cell::new(false);
    assert!(
        settle_client(
            || crate::util::test_ambient::instant_now() >= delayed,
            || asked.set(true),
            grace,
            poll
        ),
        "a client whose feeding and exit end a little later, within the grace, is settled"
    );
    assert!(!asked.get(), "without being stopped");

    let asked = Cell::new(false);
    let began = crate::util::test_ambient::instant_now();
    assert!(
        settle_client(|| asked.get(), || asked.set(true), grace, poll),
        "a client that outlives its container ends when it is asked to stop, and is settled"
    );
    assert!(asked.get());
    assert!(began.elapsed() < grace * 2 + Duration::from_secs(1));

    let asked = Cell::new(false);
    let began = crate::util::test_ambient::instant_now();
    assert!(
        !settle_client(|| false, || asked.set(true), grace, poll),
        "a client that does not end even when asked is reported unresolved, not settled"
    );
    assert!(asked.get(), "it was asked to stop first");
    let took = began.elapsed();
    assert!(
        took >= grace * 2 && took < grace * 2 + Duration::from_secs(1),
        "within the declared bound of two graces: {took:?}"
    );
}

#[test]
fn the_delivery_verdict_tells_an_early_exit_from_a_broken_attach() {
    use super::super::{ClientEnd, delivery_verdict};

    assert!(
        delivery_verdict("c", &ClientEnd::Exited(Some(0)), Some(0)).is_ok(),
        "the attach ended with the container: the input was delivered"
    );
    assert!(
        delivery_verdict("c", &ClientEnd::Exited(Some(7)), Some(7)).is_ok(),
        "a program that stopped reading early and exited 7: its own result, as on the host"
    );
    for (end, exited, why) in [
        (ClientEnd::Exited(Some(1)), Some(0), "the attach broke"),
        (ClientEnd::Exited(None), Some(0), "the attach broke"),
        (ClientEnd::Stopped, Some(0), "was stopped"),
        (
            ClientEnd::Failed {
                fate: crate::error::ProcessFate::Gone,
                error: "writing its input: Input/output error".to_owned(),
            },
            Some(0),
            "failed (its process is gone): writing its input",
        ),
        (
            ClientEnd::Failed {
                fate: crate::error::ProcessFate::Unresolved,
                error: "waiting on agent process: interrupted".to_owned(),
            },
            Some(0),
            "failed (a process of it may still be running): waiting",
        ),
    ] {
        let verdict = delivery_verdict("c", &end, exited);
        assert!(
            verdict
                .as_ref()
                .is_err_and(|error| error.to_string().contains(why)),
            "{end:?} with the container exiting {exited:?} is an error naming `{why}`: \
             {verdict:?}"
        );
    }
}

#[test]
fn a_seeded_container_carries_owner_labels_and_an_incarnation() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    let root = PathBuf::from("/srv/private");
    let mine = intent_for(RUN_A, INCARNATION_1, &shell_probe());
    let earlier = intent_for(RUN_A, INCARNATION_2, &shell_probe());
    let foreign = intent_for(RUN_B, INCARNATION_1, &agent_probe());

    for (tag, record) in [
        ("mine", &mine),
        ("earlier", &earlier),
        ("foreign", &foreign),
    ] {
        runtime.seed_container(
            tag,
            record.labels(&root),
            IMAGE_ID,
            IMAGE_ID,
            Liveness::Running,
        );
    }

    let found = runtime
        .containers_with_label(LABEL_PRIVATE_ROOT, "/srv/private")
        .expect("reachable");
    assert_eq!(found.len(), 3, "all three share one private root");

    let runs: BTreeSet<&str> = found.iter().filter_map(|c| c.label(LABEL_RUN)).collect();
    let incarnations: BTreeSet<&str> = found
        .iter()
        .filter_map(|c| c.label(LABEL_INCARNATION))
        .collect();
    let invocations: BTreeSet<&str> = found
        .iter()
        .filter_map(|c| c.label(LABEL_INVOCATION))
        .collect();
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(incarnations.len(), 2, "{incarnations:?}");
    assert_eq!(invocations.len(), 2, "{invocations:?}");
    let pairs: BTreeSet<(&str, &str)> = found
        .iter()
        .filter_map(|c| Some((c.label(LABEL_RUN)?, c.label(LABEL_INCARNATION)?)))
        .collect();
    assert_eq!(pairs.len(), 3, "three distinct (run, incarnation) pairs");
}

#[test]
fn owner_liveness_answers_one_bit_and_carries_no_incarnation() {
    let liveness = FakeOwnerLiveness::new();
    let live = PathBuf::from("/srv/public/live");
    let dead = PathBuf::from("/srv/public/dead");
    liveness.set_live(&live);

    assert!(liveness.is_running(&live));
    assert!(!liveness.is_running(&dead));
    liveness.set_dead(&live);
    assert!(!liveness.is_running(&live));

    let probe = super::super::runtime::LockProbe;
    let liveness_root = scratch("liveness");
    assert!(
        !probe.is_running(liveness_root.path()),
        "a directory with no run.lock has no live owner"
    );
}

#[test]
fn every_container_sites_row_adjacency_fault_row_and_scope_is_the_packets() {
    const EXPECTED: &[(ContainerSite, ResourceRow, Adjacent, FaultRow, SiteScope)] = &[
        (
            ContainerSite::WriteIntent,
            ResourceRow::R26,
            Adjacent::After(DurableEvent::AttemptStarted),
            FaultRow::TContainer,
            SiteScope::Topology,
        ),
        (
            ContainerSite::Create,
            ResourceRow::R26,
            Adjacent::After(DurableEvent::AttemptStarted),
            FaultRow::TContainer,
            SiteScope::Topology,
        ),
        (
            ContainerSite::Start,
            ResourceRow::R26,
            Adjacent::After(DurableEvent::AttemptStarted),
            FaultRow::TContainer,
            SiteScope::Topology,
        ),
        (
            ContainerSite::MountGitView,
            ResourceRow::R19,
            Adjacent::After(DurableEvent::AttemptStarted),
            FaultRow::TContainer,
            SiteScope::Topology,
        ),
        (
            ContainerSite::Stop,
            ResourceRow::R26,
            Adjacent::Before(DurableEvent::AttemptFinished),
            FaultRow::TContainer,
            SiteScope::Topology,
        ),
        (
            ContainerSite::Remove,
            ResourceRow::R26,
            Adjacent::Before(DurableEvent::AttemptFinished),
            FaultRow::TContainer,
            SiteScope::Topology,
        ),
        (
            ContainerSite::UnmountGitView,
            ResourceRow::R19,
            Adjacent::Before(DurableEvent::AttemptFinished),
            FaultRow::TContainer,
            SiteScope::Topology,
        ),
        (
            ContainerSite::RemoveIntent,
            ResourceRow::R26,
            Adjacent::Before(DurableEvent::AttemptFinished),
            FaultRow::TContainer,
            SiteScope::Topology,
        ),
    ];
    assert_eq!(EXPECTED.len(), ContainerSite::ALL.len());
    assert_eq!(
        ContainerSite::ALL.len(),
        8,
        "the frozen inventory has eight"
    );
    for (site, row, adjacent, fault, scope) in EXPECTED {
        assert_eq!(site.row(), *row, "{}", site.name());
        assert_eq!(site.adjacent(), *adjacent, "{}", site.name());
        assert_eq!(site.fault_row(), *fault, "{}", site.name());
        assert_eq!(site.scope(), *scope, "{}", site.name());
    }
    let r19 = EXPECTED.iter().filter(|e| e.1 == ResourceRow::R19).count();
    assert_eq!(r19, 2);
    assert_eq!(EXPECTED.len() - r19, 6);

    for site in ContainerSite::ALL {
        assert_eq!(site.sub_effects(), &[], "{}", site.name());
        assert_eq!(site.residue_classes(), &[], "{}", site.name());
        assert_eq!(site.residue_elements(), &[], "{}", site.name());
        assert!(!site.is_read_only(), "{}", site.name());
    }
}

#[test]
fn a_fault_before_the_git_view_is_mounted_leaves_the_intent_and_the_next_census_reclaims_it() {
    a_fault_at_the_git_view_mount_is_reclaimed_by_the_next_census(
        crate::topology::effects::HookPhase::Before,
        "mount-fault-before",
    );
}

#[test]
fn a_fault_after_the_git_view_is_mounted_leaves_the_view_and_the_next_census_removes_it() {
    a_fault_at_the_git_view_mount_is_reclaimed_by_the_next_census(
        crate::topology::effects::HookPhase::After,
        "mount-fault-after",
    );
}

#[test]
fn the_five_labels_are_the_packets_five_and_each_carries_its_own_field() {
    assert_eq!(
        LABELS,
        [
            "upstroke.private_root",
            "upstroke.run",
            "upstroke.run_dir",
            "upstroke.incarnation",
            "upstroke.invocation",
        ]
    );
    let root = PathBuf::from("/srv/private");
    let record = intent_for(RUN_A, INCARNATION_1, &shell_probe());
    let labels = record.labels(&root);
    assert_eq!(labels.len(), 5);
    assert_eq!(labels[LABEL_PRIVATE_ROOT], "/srv/private");
    assert_eq!(labels[LABEL_RUN], RUN_A);
    assert_eq!(labels[LABEL_RUN_DIR], format!("/srv/public/{RUN_A}"));
    assert_eq!(labels[LABEL_INCARNATION], INCARNATION_1);
    assert_eq!(labels[LABEL_INVOCATION], "p.shell.o0");
    let distinct: BTreeSet<&String> = labels.values().collect();
    assert_eq!(distinct.len(), 5, "five labels, five distinct values");

    assert!(
        !record.run_dir.starts_with("/srv/private"),
        "the public run directory and the private root are different values, so \
         a label that took one for the other is visible"
    );
}

#[test]
fn the_container_name_is_the_packets_template_and_its_hash_is_pinned() {
    assert_eq!(invocation_hash(&shell_probe()), "1a8e276b273887c0");
    assert_eq!(
        invocation_hash(&InvocationId::probe(ProbeTarget::Shell, 1).expect("o1")),
        "2886ac8ba70021d5"
    );
    assert_eq!(invocation_hash(&agent_probe()), "50012b960951553a");

    let name = name_for(RUN_A, INCARNATION_1, &shell_probe());
    assert_eq!(
        name.as_str(),
        "upstroke-0123456789abcdef-01KZRN48A4ZK3AEDST3RJ8HMA4-\
         01KZTAAAAAAAAAAAAAAAAAAAAA-1a8e276b273887c0"
    );
    assert_eq!(
        name.intent_file_name(),
        format!("{}{INTENT_SUFFIX}", name.as_str())
    );
    assert_eq!(
        name.intent_path(Path::new("/srv/private")),
        Path::new("/srv/private")
            .join(CONTAINERS_DIR)
            .join(name.intent_file_name())
    );

    let parts = ContainerName::parse(name.as_str()).expect("parses");
    assert_eq!(parts.repo_key, REPO_KEY);
    assert_eq!(parts.run_id, RUN_A);
    assert_eq!(parts.incarnation, INCARNATION_1);
    assert_eq!(parts.invocation_hash, "1a8e276b273887c0");
}

#[test]
fn the_name_is_injective_over_every_component_varied_independently() {
    let repo_keys = ["0123456789abcdef", "fedcba9876543210"];
    let runs = [RUN_A, RUN_B];
    let incarnations = [INCARNATION_1, INCARNATION_2];
    let hashes = ["1a8e276b273887c0", "2886ac8ba70021d5"];

    let mut names = BTreeSet::new();
    let mut parsed = BTreeSet::new();
    let mut tuples = BTreeSet::new();
    for repo_key in repo_keys {
        for run in runs {
            for incarnation in incarnations {
                for hash in hashes {
                    let name = ContainerName::from_parts(repo_key, run, incarnation, hash)
                        .expect("a name");
                    let parts = ContainerName::parse(name.as_str()).expect("parses");
                    assert_eq!(parts.repo_key, repo_key);
                    assert_eq!(parts.run_id, run);
                    assert_eq!(parts.incarnation, incarnation);
                    assert_eq!(parts.invocation_hash, hash);
                    names.insert(name.as_str().to_owned());
                    parsed.insert((
                        parts.repo_key,
                        parts.run_id,
                        parts.incarnation,
                        parts.invocation_hash,
                    ));
                    tuples.insert((repo_key, run, incarnation, hash));
                }
            }
        }
    }
    assert_eq!(tuples.len(), 16);
    assert_eq!(names.len(), 16, "two tuples rendered to one name");
    assert_eq!(parsed.len(), 16, "two names parsed to one tuple");

    assert!(ContainerName::from_parts("a-b", "c", INCARNATION_1, "d").is_err());
    assert!(ContainerName::from_parts("a", "b-c", INCARNATION_1, "d").is_err());
}

#[test]
fn a_hostile_name_component_is_refused_and_the_refusal_says_why() {
    let hostile = [
        "with-separator",
        "with.dot",
        "with/slash",
        "with\\backslash",
        "with space",
        "with\u{0}nul",
        "",
    ];
    let mut refusals = BTreeSet::new();
    for bad in hostile {
        for position in 0..4 {
            let mut parts = [REPO_KEY, RUN_A, INCARNATION_1, "1a8e276b273887c0"];
            parts[position] = bad;
            let error = ContainerName::from_parts(parts[0], parts[1], parts[2], parts[3])
                .expect_err("a hostile component is refused");
            assert!(matches!(error, UpstrokeError::Refused { .. }));
            refusals.insert(error.to_string());
        }
    }
    assert!(
        refusals.len() >= hostile.len(),
        "the refusals collapse to {} distinct messages for {} hostile values",
        refusals.len(),
        hostile.len()
    );

    let at_limit = "a".repeat(intent::MAX_COMPONENT_LEN);
    let over = "a".repeat(intent::MAX_COMPONENT_LEN + 1);
    assert!(ContainerName::from_parts(&at_limit, RUN_A, INCARNATION_1, "d").is_ok());
    assert!(ContainerName::from_parts(&over, RUN_A, INCARNATION_1, "d").is_err());
}

#[test]
fn the_git_view_is_mounted_before_create_and_before_start() {
    let fixture = Fixture::new("view-before-create", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");

    let rendered = fixture.trace.rendered();
    let mounted = at(&fixture.trace, "site:MountGitView:after");
    let created = at(&fixture.trace, &format!("rt:create:{}", fixture.plan.name));
    let started = at(&fixture.trace, &format!("rt:start:{}", fixture.plan.name));
    assert!(
        mounted < created,
        "the view is a bind-mount source of the create and must exist when the \
         container is created: {rendered:#?}"
    );
    assert!(
        created < started,
        "and the create still precedes the start: {rendered:#?}"
    );
    assert!(
        mounted < started,
        "the contract's own clause, stated on its own: {rendered:#?}"
    );
    assert!(launched.view_path.is_dir(), "R19's directory exists");
    assert_eq!(launched.view_path, fixture.plan.view.path);

    let dir_synced = fixture
        .trace
        .position_starting("durable:dir-synced:")
        .unwrap_or_else(|| panic!("no directory barrier in {rendered:#?}"));
    assert!(
        dir_synced < mounted,
        "the intent is synced before anything else happens: {rendered:#?}"
    );
}

#[test]
fn release_stops_removes_unmounts_and_removes_the_intent_in_that_order() {
    let fixture = Fixture::new("release-order", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
    fixture.trace.clear();

    release(
        &mut hooks,
        &fixture.runtime,
        &fixture.view,
        &fixture.root,
        &launched,
    )
    .expect("released");

    assert_eq!(
        fixture
            .trace
            .sites()
            .into_iter()
            .filter(|(_, phase)| *phase == TracePhase::After)
            .map(|(site, _)| site)
            .collect::<Vec<_>>(),
        vec![
            ContainerSite::Stop,
            ContainerSite::Remove,
            ContainerSite::UnmountGitView,
            ContainerSite::RemoveIntent,
        ]
    );
    assert!(!launched.view_path.exists(), "the view is pruned");
    assert!(!launched.intent_path.exists(), "the intent is removed");
    assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
}

#[test]
fn reclaim_kills_observes_removes_the_view_and_then_the_intent() {
    let fixture = Fixture::new("reclaim-order", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
    assert_eq!(
        fixture
            .runtime
            .container(fixture.plan.name.as_str())
            .map(|c| c.state),
        Some(Liveness::Running),
        "the fixture really is reclaiming a RUNNING container"
    );
    fixture.trace.clear();

    reclaim(
        &mut hooks,
        &fixture.runtime,
        &fixture.view,
        &fixture.root,
        &launched.name,
        Some(&launched.view_path),
    )
    .expect("reclaimed");

    let rendered = fixture.trace.rendered();
    let killed = at(&fixture.trace, &format!("rt:stop:{}", launched.name));
    let observed = at(&fixture.trace, &format!("rt:observe:{}", launched.name));
    let removed = at(&fixture.trace, &format!("rt:remove:{}", launched.name));
    let view_gone = at(&fixture.trace, "site:UnmountGitView:after");
    let intent_gone = at(&fixture.trace, "site:RemoveIntent:after");
    assert!(
        killed < observed && observed < removed && removed < view_gone && view_gone < intent_gone,
        "reclaim's five steps are out of order: {rendered:#?}"
    );
    assert!(!launched.view_path.exists());
    assert!(!launched.intent_path.exists());
    assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
}

#[test]
fn a_cancel_whose_cleanup_fails_still_refuses_with_the_integrity_error() {
    use crate::topology::effects::HookPhase;

    let cells = [
        ContainerSite::Stop,
        ContainerSite::Remove,
        ContainerSite::UnmountGitView,
        ContainerSite::RemoveIntent,
    ];
    let mut messages = BTreeSet::new();
    for armed in cells {
        let fixture = Fixture::new(
            &format!("cancel-{}", armed.name()),
            RUN_A,
            INCARNATION_1,
            &shell_probe(),
        );
        fixture
            .runtime
            .substitute_reported_image_id(fixture.plan.name.as_str(), OTHER_IMAGE_ID);
        let mut hooks = fixture.hooks();
        hooks.fail_at(EffectSiteId::Container(armed), HookPhase::Before);

        let error = launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan)
            .expect_err("a substituted image id is refused whatever the cleanup does");
        let message = error.to_string();

        assert!(message.contains(OTHER_IMAGE_ID), "{armed:?}: {message}");
        assert!(message.contains(IMAGE_ID), "{armed:?}: {message}");
        assert!(message.contains("before start"), "{armed:?}: {message}");
        assert!(message.contains("INV-23"), "{armed:?}: {message}");
        assert!(
            message.contains("could not release everything"),
            "{armed:?}: {message}"
        );
        assert!(
            message.contains(armed.name()) || message.contains(step_phrase(armed)),
            "{armed:?}: the refusal does not say which step failed: {message}"
        );
        messages.insert(message.clone());

        assert!(
            fixture.trace.position_starting("rt:start:").is_none(),
            "{armed:?}: the container was started despite the mismatch"
        );

        let container_left = !fixture.runtime.container_names().is_empty();
        let view_left = fixture.plan.view.path.exists();
        let intent_left = fixture.plan.name.intent_path(&fixture.root).exists();
        let expected = match armed {
            ContainerSite::Stop => (false, false, false),
            ContainerSite::Remove => (true, false, false),
            ContainerSite::UnmountGitView => (false, true, true),
            ContainerSite::RemoveIntent => (false, false, true),
            _ => unreachable!("only the four cancel steps are armed"),
        };
        assert_eq!(
            (container_left, view_left, intent_left),
            expected,
            "{armed:?}: exactly the armed step's residue should remain, and every \
             other step should have run anyway"
        );
        if armed == ContainerSite::UnmountGitView {
            assert!(
                message.contains("deliberately retained"),
                "the refusal does not say the record was kept as the view's recovery anchor: \
                 {message}"
            );
            assert!(
                message.contains("R19"),
                "the refusal does not name the row it is protecting: {message}"
            );
        }
    }
    assert_eq!(
        messages.len(),
        4,
        "four armed steps, four distinct refusals — a message that did not name \
         the step would collapse these"
    );
}

#[test]
fn a_stop_answer_meaning_already_settled_is_tolerated_and_a_real_failure_is_not() {
    let failed = |detail: &str| {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::Stop,
            detail: detail.to_owned(),
        })
    };
    let refused = |detail: &str| -> Result<Settled, RuntimeError> {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::Stop,
            detail: detail.to_owned(),
        })
    };

    let tolerated = [
        (daemon_already_stopped(SETTLED_TARGET), Liveness::Exited),
        (daemon_absent_on_kill(SETTLED_TARGET), Liveness::Gone),
        (daemon_absent_on_stop(SETTLED_TARGET), Liveness::Gone),
    ];
    for (detail, agreeing) in &tolerated {
        let (detail, agreeing) = (detail.as_str(), *agreeing);
        assert_eq!(
            super::super::settle_stop(SETTLED_TARGET, failed(detail), observed(agreeing)),
            Ok(Settled::ProcessGone),
            "a reclaimer that arrives second must converge on `{detail}`, and each of these is the \
             daemon saying the process is not running"
        );
        assert_eq!(
            super::super::settle_stop(SETTLED_TARGET, failed(detail), observed(Liveness::Running)),
            refused(detail),
            "a runtime that still lists the container running contradicts `{detail}`, and a \
             proposal the runtime contradicts is the failure it was"
        );
    }
    assert_eq!(
        tolerated
            .iter()
            .map(|(detail, _)| detail)
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "three distinct daemon answers, not one repeated"
    );

    for detail in [
        "Error response from daemon: cannot kill container: upstroke-c: tried to kill \
         container, but did not receive an exit event",
        "Error response from daemon: cannot stop container: upstroke-c: permission denied",
    ] {
        let error = super::super::settle_stop(SETTLED_TARGET, failed(detail), never_observed)
            .expect_err("a real failure is a failure");
        assert!(!error.is_unreachable(), "{error}");
        assert_eq!(error.operation(), RuntimeOp::Stop);
    }

    let unreachable = super::super::settle_stop(
        SETTLED_TARGET,
        Err(RuntimeError::Unreachable {
            operation: RuntimeOp::Stop,
            detail: daemon_already_stopped(SETTLED_TARGET),
        }),
        never_observed,
    )
    .expect_err("unreachable is never `already settled`");
    assert!(unreachable.is_unreachable(), "{unreachable}");

    assert_eq!(
        super::super::settle_stop(
            SETTLED_TARGET,
            Ok("upstroke-c\n".to_owned()),
            never_observed
        ),
        Ok(Settled::ProcessGone),
        "`docker stop` and `docker kill` return after the daemon has seen the exit, so their \
         success is the daemon's own answer and needs no second observation"
    );
}

#[test]
fn a_diagnostic_that_is_not_the_daemon_answering_about_this_container_settles_nothing() {
    for (shape, detail) in SETTLES_NOTHING {
        assert!(
            !super::super::is_absent(SETTLED_TARGET, detail),
            "{shape}: read as an absent container, so the mounted view, the intent and the \
             snapshots go beside a container that is still there: {detail}"
        );
        assert_eq!(
            super::super::stop_answer(SETTLED_TARGET, detail),
            None,
            "{shape}"
        );
        assert_eq!(
            super::super::removal_answer(SETTLED_TARGET, detail),
            None,
            "{shape}"
        );
        for operation in [RuntimeOp::Stop, RuntimeOp::Remove] {
            let outcome = || {
                Err(RuntimeError::Failed {
                    operation,
                    detail: (*detail).to_owned(),
                })
            };
            let refused = || -> Result<Settled, RuntimeError> {
                Err(RuntimeError::Failed {
                    operation,
                    detail: (*detail).to_owned(),
                })
            };
            assert_eq!(
                super::super::settle_stop(SETTLED_TARGET, outcome(), never_observed),
                refused(),
                "{shape}: a stop settled on it"
            );
            assert_eq!(
                super::super::settle_remove(SETTLED_TARGET, outcome(), never_observed),
                refused(),
                "{shape}: a removal settled on it"
            );
        }
    }
    assert_eq!(
        SETTLES_NOTHING
            .iter()
            .map(|(_, detail)| detail)
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "three distinct shapes, not one repeated"
    );
    assert!(
        super::super::is_absent(SETTLED_TARGET, &daemon_absent_on_stop(SETTLED_TARGET)),
        "and the daemon's own answer about this container is still an absence, or the refusals \
         above hold for no reason"
    );
}

#[test]
fn a_listing_answers_for_exactly_the_container_it_was_asked_about() {
    let listing = "upstroke-c-longer\u{1f}running\nupstroke-c\u{1f}exited\n";
    assert_eq!(
        super::super::listed_state(listing, SETTLED_TARGET),
        Some("exited"),
        "`--filter name=` is a regular expression and matches every longer name that contains \
         this one, so the exact comparison is what decides"
    );
    assert_eq!(
        super::super::listed_state(listing, "upstroke-c-longer"),
        Some("running")
    );
    assert_eq!(
        super::super::listed_state("", SETTLED_TARGET),
        None,
        "a listing that succeeded and holds nothing is the daemon saying the container is gone"
    );
    assert_eq!(
        super::super::listed_state("upstroke-other\u{1f}running\n", SETTLED_TARGET),
        None
    );
    assert_eq!(
        super::super::listed_state("upstroke-c\n", SETTLED_TARGET),
        None,
        "a line with no separator carries no state, and no state is not a state"
    );

    assert_eq!(super::super::liveness_of(None), Liveness::Gone);
    for live in ["running", "restarting", "paused", "removing"] {
        assert_eq!(
            super::super::liveness_of(Some(live)),
            Liveness::Running,
            "{live}"
        );
    }
    for terminated in ["created", "exited", "dead"] {
        assert_eq!(
            super::super::liveness_of(Some(terminated)),
            Liveness::Exited,
            "{terminated}"
        );
    }

    for observed in [Liveness::Gone, Liveness::Exited] {
        assert!(
            super::super::establishes(Settled::ProcessGone, observed),
            "{observed:?}"
        );
    }
    assert!(
        !super::super::establishes(Settled::ProcessGone, Liveness::Running),
        "a container the runtime still lists running establishes no process gone"
    );
    for observed in [Liveness::Gone, Liveness::Exited, Liveness::Running] {
        assert!(
            super::super::establishes(Settled::RemovalInProgress, observed),
            "a removal another reclaimer holds claims nothing about the process, so there is \
             nothing for an observation to establish: {observed:?}"
        );
    }
}

struct ContainerFaultAt {
    inner: super::super::HarnessHooks,
    at: (EffectSiteId, crate::topology::effects::HookPhase),
}

impl super::super::ContainerHooks for ContainerFaultAt {
    fn phase(
        &mut self,
        site: EffectSiteId,
        phase: crate::topology::effects::HookPhase,
    ) -> crate::topology::effects::Injection {
        let answered = self.inner.phase(site, phase);
        if (site, phase) == self.at {
            crate::topology::effects::Injection::Error
        } else {
            answered
        }
    }

    fn trace(&self) -> ContainerTrace {
        self.inner.trace()
    }
}

fn a_fault_at_the_git_view_mount_is_reclaimed_by_the_next_census(
    phase: crate::topology::effects::HookPhase,
    tag: &str,
) {
    use std::sync::{Arc, Mutex, PoisonError};

    use super::super::census::{Census, CensusStart, run_startup_census};
    use crate::topology::effects::{EntryPhase, HookHarness, HookPhase, ResumeAction};

    // Bound before the fixture, so it is reclaimed after it: the guard owns the
    // fixture's private root until this witness returns or unwinds.
    let tree = crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), tag)
        .expect("a scratch tree for the fixture");
    let fixture = Fixture::at(
        tree.path().to_path_buf(),
        RUN_A,
        INCARNATION_1,
        &shell_probe(),
    );
    let site = EffectSiteId::Container(ContainerSite::MountGitView);
    let semantics = site.semantics(match phase {
        HookPhase::Before => EntryPhase::Before,
        HookPhase::After => EntryPhase::After,
        HookPhase::Point { .. } => panic!("the mount's coordinates are its two phases"),
    });
    let name = fixture.plan.name.clone();
    let intent_path = name.intent_path(&fixture.root);
    let view_path = fixture.plan.view.path.clone();

    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = ContainerFaultAt {
        inner: super::super::HarnessHooks::new(Arc::clone(&harness))
            .recording_trace(fixture.trace.clone()),
        at: (site, phase),
    };
    let error = launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan)
        .expect_err("the armed fault ends the launch");
    drop(hooks);
    assert!(
        error
            .to_string()
            .contains(&format!("was made to fail at `{site}` ({phase})")),
        "{tag}: the injected error is the one returned: {error}"
    );
    assert!(
        harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observed(site, phase),
        "{tag}: the armed coordinate was reached through the production adapter"
    );
    assert!(
        intent_path.is_file(),
        "{tag}: R26's intent, written and synced before the mount, stands"
    );
    assert_eq!(
        view_path.exists(),
        semantics.rows.contains(&ResourceRow::R19),
        "{tag}: the view is left exactly where the authority's rows say R19 holds it ({:?})",
        semantics.rows
    );
    assert_eq!(
        fixture.runtime.container_names(),
        Vec::<String>::new(),
        "{tag}: the launch ended before anything was created"
    );
    assert_eq!(
        semantics.action,
        match phase {
            HookPhase::Before => ResumeAction::ResumeUnperformed,
            _ => ResumeAction::AdoptPerformed,
        },
        "{tag}: the action the authority tables for `{site}` ({phase})"
    );

    let liveness = FakeOwnerLiveness::new();
    let start = CensusStart::FreshRun {
        incarnation: INCARNATION_2.to_owned(),
    };
    let mut census_hooks = super::super::HarnessHooks::new(Arc::clone(&harness))
        .recording_trace(fixture.trace.clone());
    for round in 0..2 {
        let complete = run_startup_census(
            &mut census_hooks,
            &Census {
                private_root: &fixture.root,
                start: &start,
                runtime: &fixture.runtime,
                liveness: &liveness,
                view: &fixture.view,
            },
        )
        .unwrap_or_else(|error| panic!("{tag}: census round {round} completes: {error}"));
        let reclaimed: Vec<&ContainerName> = complete
            .report()
            .reclaimed
            .iter()
            .map(|entry| &entry.name)
            .collect();
        assert_eq!(
            reclaimed,
            if round == 0 { vec![&name] } else { Vec::new() },
            "{tag}: round {round} reclaims the dead invocation once and then finds nothing"
        );
        assert!(
            !view_path.exists(),
            "{tag}: round {round}: the view is absent after the census"
        );
        assert!(
            !intent_path.exists(),
            "{tag}: round {round}: and so is the intent it was discovered through"
        );
        assert_eq!(
            fixture.runtime.container_names(),
            Vec::<String>::new(),
            "{tag}: round {round}: no container exists"
        );
    }
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    for (reclaim_site, phase) in [
        (ContainerSite::UnmountGitView, HookPhase::Before),
        (ContainerSite::UnmountGitView, HookPhase::After),
        (ContainerSite::RemoveIntent, HookPhase::Before),
        (ContainerSite::RemoveIntent, HookPhase::After),
    ] {
        assert_eq!(
            seen.count(EffectSiteId::Container(reclaim_site), phase),
            1,
            "{tag}: the census reclaimed through `Container.{}` ({phase}) once",
            reclaim_site.name()
        );
    }
}
