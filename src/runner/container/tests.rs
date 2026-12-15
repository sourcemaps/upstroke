// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

use super::runtime::Settled;
use crate::runner::container::runtime::QuestionBound;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::fake::absent_reason;
use super::intent::{
    self, CONTAINERS_DIR, ContainerIntent, ContainerName, INTENT_SUFFIX, LABEL_INCARNATION,
    LABEL_INVOCATION, LABEL_PRIVATE_ROOT, LABEL_RUN, LABEL_RUN_DIR, LABELS, containers_dir,
    invocation_hash, private_root_label,
};
use super::runtime::{
    ContainerExecution, ContainerRuntime, ContainerTrace, ContainerUser, CreateSpec,
    ImageInspection, Liveness, Mount, OwnerLiveness, RuntimeError, RuntimeOp, StopMode, TracePhase,
};
use super::{
    CoveredCreate, CoveredStart, DOCKER_GATED_TESTS, DisposableDirView, DockerCli,
    FakeOwnerLiveness, FakeRuntime, FoundIntent, GitView, GitViewRequest, LaunchPlan, Launched,
    NoHooks, OrphanWindow, PS_FIELD_SEPARATOR, PS_FORMAT, PS_LABELS, RacingPause, RecordingHooks,
    TERMINATION_OBSERVATIONS, classify_docker_failure, create_container, docker_gate,
    is_unreachable_diagnostic, launch, list_intents, mount_git_view, observe_terminated,
    parse_ps_output, read_intent, reclaim, release, remove_container, remove_intent,
    start_container, stop_container, unmount_git_view, write_intent,
};
use crate::error::UpstrokeError;
use crate::rundir::scratch_tree::ScratchTree;
use crate::runner::{AgentId, CommandSpec, InvocationId, ProbeTarget, host};
use crate::topology::effects::{
    Adjacent, ContainerSite, DurableEvent, EffectSiteId, FaultRow, ResourceRow, SiteScope,
};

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

type RacingObserver = Box<dyn FnMut(usize, RacingPause)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RacingPerformed {
    Yielded,
    Slept(std::time::Duration),
}

thread_local! {
    static RACING_SCHEDULE: std::cell::RefCell<Vec<(usize, RacingPause, std::time::Instant)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static RACING_PERFORMED: std::cell::RefCell<Vec<(usize, RacingPerformed)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static RACING_OBSERVER: std::cell::RefCell<Option<RacingObserver>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn note_racing_performed(performed: RacingPerformed) {
    let after = RACING_SCHEDULE.with(|schedule| {
        schedule
            .try_borrow()
            .ok()
            .and_then(|schedule| schedule.last().map(|(failed, _, _)| *failed))
            .unwrap_or(0)
    });
    RACING_PERFORMED.with(|performed_log| {
        if let Ok(mut performed_log) = performed_log.try_borrow_mut() {
            performed_log.push((after, performed));
        }
    });
}

pub(super) fn note_racing_attempt(failed: usize, pause: RacingPause) {
    RACING_SCHEDULE.with(|schedule| {
        if let Ok(mut schedule) = schedule.try_borrow_mut() {
            schedule.push((failed, pause, std::time::Instant::now()));
        }
    });
    RACING_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(observer) = slot.as_mut() {
                observer(failed, pause);
            }
        }
    });
}

#[cfg(windows)]
struct RacingObservation {
    _not_send: std::marker::PhantomData<*const ()>,
}

#[cfg(windows)]
impl RacingObservation {
    fn schedule(&self) -> Vec<(usize, RacingPause)> {
        RACING_SCHEDULE.with(|schedule| {
            schedule
                .borrow()
                .iter()
                .map(|(failed, pause, _)| (*failed, *pause))
                .collect()
        })
    }

    fn assert_every_pause_was_performed_as_decided(&self, tag: &str) {
        use super::RACING_SLEEP;

        let decided = self.schedule();
        let expected: Vec<(usize, RacingPerformed)> = decided
            .iter()
            .filter_map(|(failed, pause)| match pause {
                RacingPause::Yield => Some((*failed, RacingPerformed::Yielded)),
                RacingPause::Sleep => Some((*failed, RacingPerformed::Slept(RACING_SLEEP))),
                RacingPause::Done => None,
            })
            .collect();
        RACING_PERFORMED.with(|performed| {
            assert_eq!(
                *performed.borrow(),
                expected,
                "[{tag}] what the performer asked of the thread after each failure must be what \
                 the schedule decided: a yield, a sleep of RACING_SLEEP, or nothing after the last"
            );
        });
    }

    fn assert_every_sleep_was_slept(&self, tag: &str) {
        use super::RACING_SLEEP;

        RACING_SCHEDULE.with(|schedule| {
            let entries = schedule.borrow();
            for pair in entries.windows(2) {
                let [(failed, pause, at), (_, _, next)] = pair else {
                    continue;
                };
                if *pause == RacingPause::Sleep {
                    let gap = next.duration_since(*at);
                    assert!(
                        gap >= RACING_SLEEP,
                        "[{tag}] failure {failed} was to be followed by a {RACING_SLEEP:?} \
                         sleep and the next attempt came {gap:?} later"
                    );
                }
            }
        });
    }
}

#[cfg(windows)]
impl Drop for RacingObservation {
    fn drop(&mut self) {
        RACING_OBSERVER.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

#[cfg(windows)]
fn observe_racing_attempts(observer: RacingObserver) -> RacingObservation {
    RACING_SCHEDULE.with(|schedule| schedule.borrow_mut().clear());
    RACING_PERFORMED.with(|performed| performed.borrow_mut().clear());
    RACING_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(observer);
        }
    });
    RacingObservation {
        _not_send: std::marker::PhantomData,
    }
}

fn expected_racing_schedule(failures: usize) -> Vec<(usize, RacingPause)> {
    use super::{RACING_ACCESS_ATTEMPTS, RACING_YIELD_ATTEMPTS};

    let yields = (1..=RACING_YIELD_ATTEMPTS).map(|failed| (failed, RacingPause::Yield));
    let sleeps = (RACING_YIELD_ATTEMPTS + 1..RACING_ACCESS_ATTEMPTS)
        .map(|failed| (failed, RacingPause::Sleep));
    let done = std::iter::once((RACING_ACCESS_ATTEMPTS, RacingPause::Done));
    yields.chain(sleeps).chain(done).take(failures).collect()
}

#[test]
fn the_racing_pause_is_sixteen_yields_then_forty_seven_sleeps_and_nothing_after_the_last() {
    use super::{RACING_ACCESS_ATTEMPTS, RACING_YIELD_ATTEMPTS, racing_pause_after};

    let schedule: Vec<_> = (1..=RACING_ACCESS_ATTEMPTS)
        .map(|failed| (failed, racing_pause_after(failed)))
        .collect();
    assert_eq!(schedule, expected_racing_schedule(RACING_ACCESS_ATTEMPTS));
    let count = |wanted: RacingPause| {
        schedule
            .iter()
            .filter(|(_, pause)| *pause == wanted)
            .count()
    };
    assert_eq!(
        (
            count(RacingPause::Yield),
            count(RacingPause::Sleep),
            count(RacingPause::Done)
        ),
        (16, 47, 1)
    );
    assert_eq!(RACING_YIELD_ATTEMPTS, 16);
    assert_eq!(RACING_ACCESS_ATTEMPTS, 64);
    assert_eq!(
        schedule.last(),
        Some(&(RACING_ACCESS_ATTEMPTS, RacingPause::Done)),
        "no attempt follows the last failure, so nothing may sleep after it"
    );
    assert_eq!(
        racing_pause_after(RACING_ACCESS_ATTEMPTS + 1),
        RacingPause::Done
    );
}

const REPO_KEY: &str = "0123456789abcdef";
const RUN_A: &str = "01KZRN48A4ZK3AEDST3RJ8HMA4";
const RUN_B: &str = "01KZS7R0V1ZD6MC290MG350QXF";
const INCARNATION_1: &str = "01KZTAAAAAAAAAAAAAAAAAAAAA";
const INCARNATION_2: &str = "01KZTBBBBBBBBBBBBBBBBBBBBB";

const IMAGE_ID: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
const OTHER_IMAGE_ID: &str =
    "sha256:2222222222222222222222222222222222222222222222222222222222222222";
const IMAGE_REFERENCE: &str = "ghcr.io/example/upstroke-runner:v1";
const MANIFEST_DIGEST: &str =
    "sha256:3333333333333333333333333333333333333333333333333333333333333333";
const POLICY_DIGEST: &str =
    "sha256:4444444444444444444444444444444444444444444444444444444444444444";

fn shell_probe() -> InvocationId {
    InvocationId::probe(ProbeTarget::Shell, 0).expect("the shell probe identity")
}

fn agent_probe() -> InvocationId {
    InvocationId::probe(ProbeTarget::Agent(AgentId::new("claude-code")), 0)
        .expect("the agent probe identity")
}

fn intent_for(run: &str, incarnation: &str, invocation: &InvocationId) -> ContainerIntent {
    ContainerIntent {
        run_id: run.to_owned(),
        run_dir: format!("/srv/public/{run}"),
        incarnation: incarnation.to_owned(),
        repo_key: REPO_KEY.to_owned(),
        invocation: invocation.render(),
        runner_policy_sha256: POLICY_DIGEST.to_owned(),
    }
}

fn name_for(run: &str, incarnation: &str, invocation: &InvocationId) -> ContainerName {
    ContainerName::new(REPO_KEY, run, incarnation, invocation).expect("a container name")
}

fn labels_for(root: &Path, record: &ContainerIntent) -> BTreeMap<String, String> {
    record.labels(root)
}

fn spec_for(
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

struct Fixture {
    /// The guard over the root [`Fixture::new`] acquired, kept for the
    /// fixture's whole life so the tree is reclaimed when it drops -- on a
    /// panicking assertion as much as on a normal return. `None` when the
    /// caller supplied a root it guards itself ([`Fixture::at`]).
    _tree: Option<ScratchTree>,
    root: PathBuf,
    trace: ContainerTrace,
    runtime: FakeRuntime,
    view: DisposableDirView,
    plan: LaunchPlan,
}

impl Fixture {
    fn new(tag: &str, run: &str, incarnation: &str, invocation: &InvocationId) -> Self {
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

    fn hooks(&self) -> RecordingHooks {
        RecordingHooks::new(self.trace.clone())
    }
}

fn skipped(reason: &str) {
    assert_eq!(
        reason,
        absent_reason(),
        "a Docker-gated test skipped for a reason the gate does not know about"
    );
}

fn no_image(reason: &str) {
    assert!(reason.contains("never pull"), "{reason}");
    assert!(
        std::env::var_os(super::fake::REQUIRE_DOCKER).is_none(),
        "{} is set and a gated test found no usable image: {reason}",
        super::fake::REQUIRE_DOCKER
    );
}

fn at(trace: &ContainerTrace, needle: &str) -> usize {
    trace.position(needle).unwrap_or_else(|| {
        panic!(
            "`{needle}` is not in the trace, which is {:#?}",
            trace.rendered()
        )
    })
}

#[test]
fn a_pre_clean_refuses_every_name_a_concurrent_run_could_also_ask_for() {
    const RUN: &str = "01KZTPRECLEAN0000000000000";
    const INCARNATION: &str = "01KZTPRECLEANINC0000000000";
    const STRANGERS: &str = "cccccccccccccccc";

    let invocation = shell_probe();
    let mine = ContainerName::new(super::fake::slot_repo_key(), RUN, INCARNATION, &invocation)
        .expect("a container name");
    let theirs =
        ContainerName::new(STRANGERS, RUN, INCARNATION, &invocation).expect("a container name");

    assert_ne!(
        mine, theirs,
        "this slot's key is `{STRANGERS}`, so the two halves of this test are the same name and \
         it asserts nothing"
    );
    assert!(
        super::fake::unscoped_names(&[&mine]).is_empty(),
        "a name carrying this slot's own repo key was refused, so the pre-clean can no longer \
         reclaim the residue of a killed run in this slot — the only thing it is for"
    );
    assert_eq!(
        super::fake::unscoped_names(&[&mine, &theirs]),
        vec![theirs.as_str().to_owned()],
        "the refusal must name exactly the name it refused: a report that says only `some name` \
         sends the reader to the wrong caller"
    );
}

#[test]
fn a_pre_clean_of_a_strangers_name_refuses_before_it_reclaims_anything() {
    const RUN: &str = "01KZTPRECLEAN0000000000000";
    const INCARNATION: &str = "01KZTPRECLEANINC0000000000";
    const STRANGERS: &str = "cccccccccccccccc";

    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace.clone());
    let view = DisposableDirView::new(ContainerTrace::off());
    let tree = scratch("preclean-refusal");
    let root = tree.path();
    let theirs =
        ContainerName::new(STRANGERS, RUN, INCARNATION, &shell_probe()).expect("a container name");

    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::fake::preclean_names(&runtime, &view, root, &[&theirs]);
    }))
    .expect_err("the pre-clean accepted a name built from another slot's repo key");
    std::panic::set_hook(hook);

    let message = refused
        .downcast_ref::<String>()
        .map_or_else(String::new, Clone::clone);
    assert!(
        message.contains("is not this build slot's") && message.contains(theirs.as_str()),
        "the refusal must say what it refused and why: {message}"
    );
    assert!(
        trace.rendered().is_empty(),
        "the pre-clean reached the runtime before refusing, so a stranger's live container was \
         already killed by the time the rule fired: {:#?}",
        trace.rendered()
    );
}

#[test]
fn the_image_table_is_keyed_by_id_and_references_resolve_through_it() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, Some(MANIFEST_DIGEST));
    runtime.add_image(OTHER_IMAGE_ID, None);
    runtime.tag(IMAGE_REFERENCE, IMAGE_ID);

    let by_id = runtime
        .image_by_id(IMAGE_ID)
        .expect("reachable")
        .expect("present");
    assert_eq!(by_id.id, IMAGE_ID);
    assert_eq!(by_id.digest.as_deref(), Some(MANIFEST_DIGEST));

    let by_reference = runtime
        .image_by_reference(IMAGE_REFERENCE)
        .expect("reachable")
        .expect("present");
    assert_eq!(
        by_reference.id, IMAGE_ID,
        "the reference resolves to the id"
    );
    assert_eq!(by_reference.references, vec![IMAGE_REFERENCE.to_owned()]);

    let without = runtime
        .image_by_id(OTHER_IMAGE_ID)
        .expect("reachable")
        .expect("present");
    assert_eq!(without.digest, None);

    assert_eq!(runtime.image_by_reference("ghcr.io/nobody:v9"), Ok(None));
    assert_eq!(runtime.image_by_id("sha256:absent"), Ok(None));
}

#[test]
fn a_reference_can_be_moved_to_another_id_and_the_old_id_stays() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, Some(MANIFEST_DIGEST));
    runtime.add_image(OTHER_IMAGE_ID, None);
    runtime.tag(IMAGE_REFERENCE, IMAGE_ID);

    runtime.move_tag(IMAGE_REFERENCE, OTHER_IMAGE_ID);

    assert_eq!(
        runtime
            .image_by_reference(IMAGE_REFERENCE)
            .expect("reachable")
            .expect("present")
            .id,
        OTHER_IMAGE_ID,
        "the reference now names another image"
    );
    assert!(
        runtime.image_by_id(IMAGE_ID).expect("reachable").is_some(),
        "the recorded id is still resolvable, which is what lets the rebuild \
         create from it while the reference has moved"
    );
    let answers: BTreeSet<String> = [
        runtime
            .image_by_reference(IMAGE_REFERENCE)
            .expect("reachable")
            .expect("present")
            .id,
        runtime
            .image_by_id(IMAGE_ID)
            .expect("reachable")
            .expect("present")
            .id,
    ]
    .into_iter()
    .collect();
    assert_eq!(answers.len(), 2);
}

#[test]
fn an_unresolved_attached_client_stays_unresolved_through_every_settlement() {
    use super::{AttachedClient, ClientEnd, ClientRecord, ClientSettlement, refused};
    use crate::agent::ProcessOutput;
    use crate::agent::proc::ProcessFailure;
    use crate::error::ProcessFate;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    fn ended(
        stop: Arc<AtomicBool>,
        result: Result<ProcessOutput, ProcessFailure>,
    ) -> AttachedClient {
        let handle = std::thread::spawn(move || result);
        while !handle.is_finished() {
            std::thread::sleep(Duration::from_millis(1));
        }
        AttachedClient {
            stop,
            supervisor: Some(handle),
        }
    }
    let output = |code| ProcessOutput {
        code,
        stdout: String::new(),
        stderr: String::new(),
        duration: Duration::ZERO,
        timed_out: false,
        output_limited: false,
    };
    let docker = DockerCli::default();

    docker.own_client(
        "unresolved",
        ended(
            Arc::new(AtomicBool::new(false)),
            Err(ProcessFailure {
                fate: ProcessFate::Unresolved,
                error: UpstrokeError::Agent {
                    message: "the client's process group could not be established gone".to_owned(),
                },
            }),
        ),
    );
    assert!(
        matches!(
            docker.settle_client_of("unresolved"),
            ClientSettlement::Unresolved(fact) if fact.contains("may still be running")
        ),
        "a supervision that ended Unresolved is unresolved at collection, not an end"
    );
    for removal in 0..2 {
        let removed = docker.settle_removed_client("unresolved");
        assert!(
            matches!(
                removed,
                Err(RuntimeError::Unresolved {
                    operation: RuntimeOp::Remove,
                    ..
                })
            ),
            "removal {removal}: the unresolved fact survives, never an Ok: {removed:?}"
        );
    }
    assert!(
        matches!(
            docker.client_record("unresolved"),
            Some(ClientRecord::Unresolved(_))
        ),
        "what is kept is the fact, not a finished thread's handle"
    );
    assert!(
        matches!(
            refused(RuntimeError::Unresolved {
                operation: RuntimeOp::Remove,
                detail: "unresolved".to_owned(),
            }),
            UpstrokeError::Runner {
                fate: ProcessFate::Unresolved,
                ..
            }
        ),
        "the funnel's mapping keeps the fate the release reads"
    );

    docker.own_client(
        "exited",
        ended(Arc::new(AtomicBool::new(false)), Ok(output(Some(0)))),
    );
    assert!(
        docker.settle_removed_client("exited").is_ok(),
        "the control: a client that exited is settled"
    );
    assert!(docker.client_record("exited").is_none());

    docker.own_client(
        "stopped",
        ended(Arc::new(AtomicBool::new(true)), Ok(output(None))),
    );
    assert!(
        matches!(
            docker.settle_client_of("stopped"),
            ClientSettlement::Ended(ClientEnd::Stopped)
        ),
        "the control: a verified requested stop is cleanup"
    );

    docker.own_client(
        "gone",
        ended(
            Arc::new(AtomicBool::new(false)),
            Err(ProcessFailure {
                fate: ProcessFate::Gone,
                error: UpstrokeError::Agent {
                    message: "supervising agent input: broken".to_owned(),
                },
            }),
        ),
    );
    assert!(
        matches!(
            docker.settle_client_of("gone"),
            ClientSettlement::Ended(ClientEnd::Failed {
                fate: ProcessFate::Gone,
                ..
            })
        ),
        "a supervision failure whose process is established gone is an end, judged by the \
         verdict where a result is reported"
    );
}

#[test]
fn a_removal_that_leaves_a_process_unresolved_releases_nothing_as_gone() {
    use super::{ContainerToRelease, release_classified};

    for unresolved in [true, false] {
        let fixture = Fixture::new(
            &format!("release-unresolved-{unresolved}"),
            RUN_A,
            INCARNATION_1,
            &shell_probe(),
        );
        let mut hooks = fixture.hooks();
        let launched =
            launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
        if unresolved {
            fixture
                .runtime
                .leave_a_process_unresolved_at_removal(launched.name.as_str());
        }
        let released = release_classified(
            &mut hooks,
            &fixture.runtime,
            &fixture.view,
            &fixture.root,
            &launched,
            ContainerToRelease::ObservedExited,
        );
        if !unresolved {
            assert!(
                released.is_ok(),
                "the control: a removal that establishes everything gone releases"
            );
            continue;
        }
        let failure = released.expect_err("an unresolved process is not a release");
        assert!(
            !failure.container_gone,
            "even with the container observed exited, an unresolved process means the \
             invocation's processes are not established gone"
        );
        let message = failure.error.to_string();
        assert!(
            message.contains("could not establish every process"),
            "{message}"
        );
        assert!(
            launched.view_path.exists() && launched.intent_path.exists(),
            "the view and the intent are kept for the next census"
        );
    }
}

#[test]
fn a_removal_keeps_an_unresolved_client_over_an_ordinary_removal_failure() {
    use super::combined_removal;

    let removal_failed = || {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::Remove,
            detail: "the daemon refused the removal".to_owned(),
        })
    };
    let client_unresolved = || {
        Err(RuntimeError::Unresolved {
            operation: RuntimeOp::Remove,
            detail: "the attached client may still be running".to_owned(),
        })
    };

    let both = combined_removal(removal_failed(), client_unresolved());
    assert!(
        matches!(
            &both,
            Err(RuntimeError::Unresolved { detail, .. })
                if detail.contains("may still be running")
                    && detail.contains("the daemon refused the removal")
        ),
        "the stronger unresolved fact survives, and both diagnostics stay: {both:?}"
    );
    assert!(
        matches!(
            combined_removal(Ok(Settled::ProcessGone), client_unresolved()),
            Err(RuntimeError::Unresolved { .. })
        ),
        "a removal that succeeded does not settle an unresolved client"
    );
    assert_eq!(
        combined_removal(removal_failed(), Ok(())),
        removal_failed(),
        "the control: a settled client keeps the ordinary removal error"
    );
    assert_eq!(
        combined_removal(Ok(Settled::ProcessGone), Ok(())),
        Ok(Settled::ProcessGone)
    );
}

#[test]
fn an_ordinary_removal_failure_never_masks_an_unresolved_client() {
    use super::{ContainerToRelease, release_classified};

    for (case, released_from, unresolved) in [
        ("observed exited", ContainerToRelease::ObservedExited, true),
        ("after a stop", ContainerToRelease::MayBeRunning, true),
        ("control", ContainerToRelease::ObservedExited, false),
    ] {
        let fixture = Fixture::new(
            &format!("removal-masks-{}", case.replace(' ', "-")),
            RUN_A,
            INCARNATION_1,
            &shell_probe(),
        );
        let mut hooks = fixture.hooks();
        let launched =
            launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
        fixture.runtime.set_failing(RuntimeOp::Remove);
        if unresolved {
            fixture
                .runtime
                .leave_a_process_unresolved_at_removal(launched.name.as_str());
        }
        let failure = release_classified(
            &mut hooks,
            &fixture.runtime,
            &fixture.view,
            &fixture.root,
            &launched,
            released_from,
        )
        .expect_err("a removal that failed is not a release");
        let message = failure.error.to_string();
        if unresolved {
            assert!(
                !failure.container_gone,
                "{case}: the unresolved client is not masked by the removal's own failure"
            );
            assert!(
                message.contains("could not establish every process")
                    && message.contains("the container's own removal failed"),
                "{case}: both diagnostics: {message}"
            );
            assert!(
                launched.view_path.exists() && launched.intent_path.exists(),
                "{case}: the view and the intent stay for the next census"
            );
        } else {
            assert!(
                failure.container_gone,
                "{case}: with the exit observed and no client unresolved, the release keeps \
                 its established fate"
            );
            assert!(
                message.contains("the container could not be removed")
                    && !message.contains("could not establish every process"),
                "{case}: the ordinary removal error: {message}"
            );
        }
    }
}

#[test]
fn the_docker_create_arguments_carry_a_user_and_an_open_stdin_only_when_the_spec_does() {
    let mut spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec!["cat".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    assert_eq!(
        super::docker_create_arguments(&spec).expect("nothing to refuse"),
        [
            "create",
            "--name",
            "upstroke-a-b-c-d",
            "--read-only",
            IMAGE_ID,
            "cat"
        ],
        "a spec with no user and no input asks for neither"
    );
    spec.user = Some(ContainerUser {
        uid: 1000,
        gid: 1001,
    });
    spec.open_stdin = true;
    assert_eq!(
        super::docker_create_arguments(&spec).expect("nothing to refuse"),
        [
            "create",
            "--name",
            "upstroke-a-b-c-d",
            "--read-only",
            "--user",
            "1000:1001",
            "--interactive",
            IMAGE_ID,
            "cat"
        ],
        "the numeric user and the open stdin are options of the create, before the image"
    );
}

#[test]
fn a_mount_argument_carries_each_value_exactly_or_refuses_it() {
    let bind = |source: &str, target: &str| Mount::Path {
        source: PathBuf::from(source),
        target: target.to_owned(),
        read_only: true,
    };
    for (source, expected) in [
        (
            "/srv/Shared Cache/Ünicode",
            "type=bind,source=/srv/Shared Cache/Ünicode,target=/data,readonly",
        ),
        (
            "/srv/a=b",
            "type=bind,source=/srv/a=b,target=/data,readonly",
        ),
        (
            "/srv/semi;colon:x",
            "type=bind,source=/srv/semi;colon:x,target=/data,readonly",
        ),
    ] {
        assert_eq!(
            super::mount_argument(&bind(source, "/data")),
            Ok(expected.to_owned()),
            "`{source}` was not carried as written"
        );
    }
    #[cfg(not(windows))]
    assert_eq!(
        super::mount_argument(&bind("/srv/back\\slash", "/data")),
        Ok("type=bind,source=/srv/back\\slash,target=/data,readonly".to_owned()),
        "a backslash is a byte of a Unix name and is carried as written, not turned into `/`"
    );
    assert_eq!(
        super::mount_argument(&Mount::Volume {
            name: "upstroke-creds-codex".to_owned(),
            target: "/upstroke/credentials/codex".to_owned(),
            read_only: false,
        }),
        Ok("type=volume,source=upstroke-creds-codex,target=/upstroke/credentials/codex".to_owned())
    );
    assert_eq!(
        super::mount_argument(&Mount::Tmpfs {
            target: "/tmp".to_owned()
        }),
        Ok("type=tmpfs,target=/tmp".to_owned())
    );

    let refusals: [(&str, &str); 7] = [
        ("/srv/a,readonly=false", "contains `,`"),
        ("/srv/q\"uote", "contains `\"`"),
        ("/srv/new\nline", "control character"),
        ("/srv/tab\tbed", "control character"),
        ("/srv/trailing ", "whitespace"),
        (" /srv/leading", "whitespace"),
        ("", "is empty"),
    ];
    for (value, needle) in refusals {
        for mount in [
            bind(value, "/data"),
            bind("/srv/plain", value),
            Mount::Volume {
                name: value.to_owned(),
                target: "/data".to_owned(),
                read_only: false,
            },
            Mount::Tmpfs {
                target: value.to_owned(),
            },
        ] {
            let refused = super::mount_argument(&mount)
                .expect_err("a value the option cannot carry is refused, never altered");
            assert!(refused.contains(needle), "{mount:?}: {refused}");
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        let refused = super::mount_argument(&Mount::Path {
            source: PathBuf::from(std::ffi::OsStr::from_bytes(b"/srv/bad\xff")),
            target: "/data".to_owned(),
            read_only: false,
        })
        .expect_err("a source that is not UTF-8 is refused, never converted lossily");
        assert!(refused.contains("not valid UTF-8"), "{refused}");
    }

    let spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: vec![bind("/srv/a,b", "/data")],
        env: Vec::new(),
        command: vec!["cat".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    assert!(
        super::docker_create_arguments(&spec).is_err(),
        "a create whose mount cannot be carried exactly is refused before `docker` runs"
    );
}

#[test]
fn an_attached_start_held_at_created_ends_at_its_deadline_or_its_cancellation() {
    use super::{NotStarted, await_started};
    use crate::runner::Cancellation;
    use std::cell::Cell;

    let poll = Duration::from_millis(5);
    let created = || Ok(Some("created".to_owned()));
    let alive = || false;

    let declared = Duration::from_millis(200);
    let began = Instant::now();
    let waited = await_started(began + declared, &Cancellation::new(), poll, created, alive);
    let took = began.elapsed();
    assert!(
        matches!(waited, Err(NotStarted::DeadlinePassed)),
        "held at created, the wait ends at the invocation's deadline: {waited:?}"
    );
    assert!(
        took >= declared && took < declared + Duration::from_secs(2),
        "within the declared bound: {took:?}"
    );

    let cancellation = Cancellation::new();
    let polls = Cell::new(0_u32);
    let cancelling = || {
        polls.set(polls.get() + 1);
        if polls.get() == 3 {
            cancellation.cancel();
        }
        Ok(Some("created".to_owned()))
    };
    let began = Instant::now();
    let waited = await_started(
        began + Duration::from_secs(600),
        &cancellation,
        poll,
        cancelling,
        alive,
    );
    assert!(
        matches!(waited, Err(NotStarted::Cancelled)),
        "a cancellation ends the wait on the poll that sees it: {waited:?}"
    );
    assert_eq!(polls.get(), 3);
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );

    let far = Instant::now() + Duration::from_secs(600);
    let never = Cancellation::new();
    assert!(
        matches!(
            await_started(far, &never, poll, created, || true),
            Err(NotStarted::ClientEnded)
        ),
        "a client that ended while the container is still created is a start that failed"
    );
    assert!(
        matches!(
            await_started(far, &never, poll, || Ok(None), alive),
            Err(NotStarted::Gone)
        ),
        "a container that disappeared while starting"
    );
    assert!(
        matches!(
            await_started(
                far,
                &never,
                poll,
                || Err(RuntimeError::Unreachable {
                    operation: RuntimeOp::Observe,
                    detail: "down".to_owned(),
                }),
                alive,
            ),
            Err(NotStarted::Unobserved(_))
        ),
        "a state that cannot be read is not a start"
    );
    for (state, client_ended) in [("running", false), ("exited", false), ("exited", true)] {
        assert!(
            matches!(
                await_started(
                    far,
                    &never,
                    poll,
                    || Ok(Some(state.to_owned())),
                    || client_ended
                ),
                Ok(())
            ),
            "the control: a container that left `created` started ({state}, client ended: \
             {client_ended})"
        );
    }
}

/// J6, `PR12-ATTACHED-START-UNBOUNDED-DOCKER-OBSERVATION`. An attached start waits for its
/// container to leave `created` by asking `docker ps`. At the reviewed head each question was
/// an unbounded `Command::output`, so a stalled `docker` held the start past its deadline (a
/// 50 ms deadline took 1.001 s against a one-second stub) and past its cancellation. The
/// questions now run through the process funnel. A child of this test binary, whose `PATH`
/// alone carries a `docker` that never answers `ps`, waits once to its deadline and once to
/// its cancellation, and each wait ends promptly.
#[cfg(unix)]
#[test]
fn the_attached_starts_observation_ends_at_its_deadline_and_on_its_cancellation() {
    let tree = scratch("attached-start-observation");
    let bin = tree.path().join("bin");
    fs::create_dir(&bin).expect("the stub's directory");
    let stub = bin.join("docker");
    fs::write(
        &stub,
        "#!/bin/sh\ncase \"$1\" in\nps) exec sleep 60 ;;\n*) exit 93 ;;\nesac\n",
    )
    .expect("the stub");
    crate::workspace_manager::fixture::set_mode(&stub, 0o755);
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&inherited)))
            .expect("a PATH with the stub first");
    for mode in ["deadline", "cancel"] {
        let began = Instant::now();
        let status = crate::workspace_manager::fixture::run_kill_child_within(
            "runner::container::tests::attached_start_observation_child",
            &[
                ("PATH", path.as_os_str()),
                ("UPSTROKE_TEST_OBSERVATION", std::ffi::OsStr::new(mode)),
            ],
            Duration::from_secs(120),
        )
        .expect("the child ends within its bound");
        assert!(
            status.success(),
            "{mode}: the child's bounded wait failed ({status:?})"
        );
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "{mode}: the stalled `ps` held the child {:?}",
            began.elapsed()
        );
    }
}

/// The child of `the_attached_starts_observation_ends_at_its_deadline_and_on_its_cancellation`:
/// the production wait of an attached start, against the stalling `docker` on its `PATH`.
#[cfg(unix)]
#[test]
#[ignore = "spawned by the attached start's bounded-observation witness"]
fn attached_start_observation_child() {
    use super::NotStarted;
    use crate::runner::Cancellation;

    let mode = std::env::var("UPSTROKE_TEST_OBSERVATION").expect("the parent names the mode");
    let cli = DockerCli::default();
    let cancellation = Cancellation::new();
    let began = Instant::now();
    let deadline = if mode == "deadline" {
        began + Duration::from_millis(50)
    } else {
        began + Duration::from_secs(600)
    };
    let waited = std::thread::scope(|scope| {
        if mode == "cancel" {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                cancellation.cancel();
            });
        }
        cli.await_attached_start("upstroke-observed", deadline, &cancellation, || false)
    });
    let took = began.elapsed();
    if mode == "deadline" {
        assert!(
            matches!(waited, Err(NotStarted::DeadlinePassed)),
            "{waited:?}"
        );
    } else {
        assert!(matches!(waited, Err(NotStarted::Cancelled)), "{waited:?}");
    }
    assert!(
        took < Duration::from_secs(10),
        "{mode}: the stalled observation held the start {took:?}"
    );
}

#[cfg(unix)]
const EARLY_EXIT_DEADLINE: Duration = Duration::from_secs(3);

#[cfg(unix)]
const EARLY_EXIT_SLACK: Duration = Duration::from_millis(1500);

#[cfg(unix)]
#[test]
fn an_attached_start_whose_client_ended_early_asks_its_diagnostic_within_its_own_bounds() {
    assert!(
        EARLY_EXIT_DEADLINE + EARLY_EXIT_SLACK < super::CLIENT_GRACE,
        "the deadline mode's bound must stay below a fresh client grace, or the diagnostic \
         this witness exists to hold to its invocation could take one and pass"
    );
    let tree = scratch("attached-start-early-exit");
    let bin = tree.path().join("bin");
    fs::create_dir(&bin).expect("the stub's directory");
    let stub = bin.join("docker");
    super::write_program_in_its_own_process(
        &stub,
        "#!/bin/sh\ncase \"$1\" in\nstart) exit 0 ;;\nps) printf 'upstroke-early\\037created\\n' ;;\n\
         container) : > \"$UPSTROKE_TEST_INSPECTED\"; exec sleep 60 ;;\n*) exit 93 ;;\nesac\n",
    );
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&inherited)))
            .expect("a PATH with the stub first");
    for mode in ["deadline", "cancel"] {
        let inspected = tree.path().join(format!("inspected-{mode}"));
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "runner::container::tests::attached_start_early_exit_child",
            &[
                ("PATH", path.as_os_str()),
                ("UPSTROKE_TEST_EARLY_EXIT", std::ffi::OsStr::new(mode)),
                ("UPSTROKE_TEST_INSPECTED", inspected.as_os_str()),
            ],
            Duration::from_secs(120),
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "{mode}: the early-exit start was not held to its own invocation: {ended}"
        );
        assert!(
            inspected.exists(),
            "{mode}: the premise, the start asked its diagnostic"
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "spawned by the attached start's early-exit diagnostic witness"]
fn attached_start_early_exit_child() {
    use crate::runner::container::CoveredStart;

    let mode = std::env::var("UPSTROKE_TEST_EARLY_EXIT").expect("the parent names the mode");
    let inspected = std::env::var_os("UPSTROKE_TEST_INSPECTED")
        .map(PathBuf::from)
        .expect("the parent names the diagnostic's marker");
    let cli = DockerCli::default();
    let began = Instant::now();
    let (deadline, bound) = if mode == "deadline" {
        (
            began + EARLY_EXIT_DEADLINE,
            EARLY_EXIT_DEADLINE + EARLY_EXIT_SLACK,
        )
    } else {
        (began + Duration::from_secs(600), Duration::from_secs(10))
    };
    let covered = CoveredStart::without_a_reaper_until("upstroke-early", deadline);
    let started = std::thread::scope(|scope| {
        if mode == "cancel" {
            scope.spawn(|| {
                let until = Instant::now() + Duration::from_secs(60);
                while !inspected.exists() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(10));
                }
                covered.cancellation().cancel();
            });
        }
        cli.start_attached(RuntimeOp::Start, &covered, b"")
    });
    let took = began.elapsed();
    let Err(RuntimeError::Failed { detail, .. }) = &started else {
        panic!("{mode}: the start fails with its client settled: {started:?}");
    };
    assert!(
        detail.contains("ended while the container was still created, so it never started;"),
        "{mode}: the early-exit branch, to which the stalled diagnostic added nothing: {detail}"
    );
    assert!(inspected.exists(), "{mode}: the diagnostic was asked");
    assert!(
        took < bound,
        "{mode}: the stalled diagnostic held the start {took:?}, past its bound {bound:?}"
    );
    if mode == "deadline" {
        assert!(
            took >= EARLY_EXIT_DEADLINE,
            "deadline: the start ended {took:?}, before its {EARLY_EXIT_DEADLINE:?} deadline, so \
             something other than the deadline ended the stalled diagnostic"
        );
    }
}

/// `PR12-J6-OBSERVATION-FATE-DROPPED` (root's source finding on J6). A bounded docker question
/// keeps its supervisor's fate. Each result below is synthetic: a supervisor that never
/// started the question, one that saw its process gone, one that could not establish it gone,
/// and ordinary ends. Only the unresolved one is unresolved, and only it is held under the
/// container it was about.
#[test]
fn a_bounded_docker_question_keeps_its_supervisors_fate() {
    use super::ClientSettlement;
    use crate::agent::proc::ProcessFailure;
    use crate::error::ProcessFate;

    let cli = DockerCli::default();
    let ask = |name: &str, outcome| cli.answer_within(RuntimeOp::Observe, name, &["ps"], outcome);
    let failure = |fate| {
        Err(ProcessFailure {
            fate,
            error: UpstrokeError::Agent {
                message: "the supervisor's account".to_owned(),
            },
        })
    };
    let output = |code: Option<i32>, timed_out: bool| {
        Ok(crate::agent::ProcessOutput {
            code,
            stdout: "answer".to_owned(),
            stderr: "the daemon refused".to_owned(),
            duration: Duration::from_millis(1),
            timed_out,
            output_limited: false,
        })
    };

    let never = ask("upstroke-never", failure(ProcessFate::NeverStarted));
    assert!(
        matches!(never, Err(RuntimeError::Unreachable { .. })),
        "a question its supervisor never started found no runtime: {never:?}"
    );
    let gone = ask("upstroke-gone", failure(ProcessFate::Gone));
    assert!(
        matches!(gone, Err(RuntimeError::Failed { .. })),
        "a question whose process its supervisor saw gone failed: {gone:?}"
    );
    let held = ask("upstroke-held", failure(ProcessFate::Unresolved));
    assert!(
        matches!(held, Err(RuntimeError::Unresolved { .. })),
        "a question whose process could not be established gone is unresolved: {held:?}"
    );
    assert_eq!(
        ask("upstroke-ok", output(Some(0), false)),
        Ok("answer".to_owned())
    );
    let refused = ask("upstroke-ok", output(Some(1), false));
    assert!(
        refused.is_err() && !matches!(refused, Err(RuntimeError::Unresolved { .. })),
        "an ordinary nonzero exit is not an unresolved process: {refused:?}"
    );
    let ended = ask("upstroke-ok", output(None, true));
    assert!(
        matches!(ended, Err(RuntimeError::Failed { .. })),
        "a question the deadline or a cancellation killed and reaped is not unresolved: {ended:?}"
    );

    match cli.settle_client_of("upstroke-held") {
        ClientSettlement::Unresolved(fact) => assert!(
            fact.contains("without establishing its process gone"),
            "{fact}"
        ),
        other => panic!("{other:?}"),
    }
    for name in ["upstroke-never", "upstroke-gone", "upstroke-ok"] {
        assert!(
            matches!(cli.settle_client_of(name), ClientSettlement::Absent),
            "{name}: only an unresolved question is held"
        );
    }
}

/// An attached client whose supervisor ended cleanly, as a synthetic result.
fn an_attached_client_that_ended() -> super::AttachedClient {
    let supervisor = std::thread::spawn(|| {
        Ok::<_, crate::agent::proc::ProcessFailure>(crate::agent::ProcessOutput {
            code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
            duration: Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    });
    super::AttachedClient {
        stop: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        supervisor: Some(supervisor),
    }
}

/// The held fact belongs to its container and outlives every later settlement of it. The
/// attached start's optional diagnostic (`container inspect`) fails unresolved, and the start
/// drops that error with `.ok()` as before. Yet the container's attached client ending cleanly,
/// a removal, and a second removal all still settle unresolved, while another container's clean
/// end stays clean.
#[test]
fn an_unresolved_question_stays_with_its_container_through_every_later_settlement() {
    use super::ClientSettlement;
    use crate::error::ProcessFate;

    let cli = DockerCli::default();
    let name = "upstroke-held";
    let diagnostic = cli.answer_within(
        RuntimeOp::Start,
        name,
        &["container", "inspect", name, "--format", "{{.State.Error}}"],
        Err(crate::agent::proc::ProcessFailure {
            fate: ProcessFate::Unresolved,
            error: UpstrokeError::Agent {
                message: "the inspect's supervision ended".to_owned(),
            },
        }),
    );
    assert!(
        matches!(diagnostic, Err(RuntimeError::Unresolved { .. })),
        "the start drops this diagnostic's error and keeps its reason: {diagnostic:?}"
    );

    cli.own_client(name, an_attached_client_that_ended());
    match cli.settle_client_of(name) {
        ClientSettlement::Unresolved(fact) => assert!(
            fact.contains("its attached client ended") && fact.contains("container inspect"),
            "the clean client end does not clear the held question: {fact}"
        ),
        other => panic!("{other:?}"),
    }
    for removal in 1..=2 {
        assert!(
            matches!(
                cli.settle_removed_client(name),
                Err(RuntimeError::Unresolved { .. })
            ),
            "removal {removal}: the container's removal reports the held question"
        );
    }

    cli.own_client("upstroke-other", an_attached_client_that_ended());
    assert!(
        matches!(
            cli.settle_client_of("upstroke-other"),
            ClientSettlement::Ended(_)
        ),
        "another container's settlement is its own"
    );
}

#[test]
fn an_unresolved_credential_volume_question_is_held_under_the_volume_where_no_container_reads_it() {
    use super::ClientSettlement;
    use crate::agent::proc::ProcessFailure;
    use crate::error::ProcessFate;

    let cli = DockerCli::default();
    let ask = |volume: &str, fate| {
        cli.answer_within(
            RuntimeOp::InspectVolume,
            volume,
            &["volume", "inspect", volume, "--format", "{{.Name}}"],
            Err(ProcessFailure {
                fate,
                error: UpstrokeError::Agent {
                    message: "the supervisor's account".to_owned(),
                },
            }),
        )
    };

    let never = ask("upstroke-creds-never", ProcessFate::NeverStarted);
    assert!(
        matches!(never, Err(RuntimeError::Unreachable { .. })),
        "{never:?}"
    );
    let gone = ask("upstroke-creds-gone", ProcessFate::Gone);
    assert!(matches!(gone, Err(RuntimeError::Failed { .. })), "{gone:?}");
    let held = ask("upstroke-creds-held", ProcessFate::Unresolved);
    assert!(
        matches!(
            held,
            Err(RuntimeError::Unresolved {
                operation: RuntimeOp::InspectVolume,
                ..
            })
        ),
        "a volume question whose process could not be established gone is unresolved: {held:?}"
    );

    let container = "upstroke-mounts-the-held-volume";
    assert!(
        matches!(cli.settle_client_of(container), ClientSettlement::Absent),
        "the container that mounts the volume holds no fact of the volume's question"
    );
    assert!(
        cli.settle_removed_client(container).is_ok(),
        "so that container's clean removal reports nothing unresolved"
    );
    assert!(
        matches!(
            cli.settle_client_of("upstroke-creds-held"),
            ClientSettlement::Unresolved(_)
        ),
        "the fact is held under the volume the question was about"
    );
    for settled in ["upstroke-creds-never", "upstroke-creds-gone"] {
        assert!(
            matches!(cli.settle_client_of(settled), ClientSettlement::Absent),
            "{settled}: a question whose fate was established holds nothing"
        );
    }
}

/// An observation that could not establish its process gone is reported as itself even when the
/// deadline has passed or a cancellation fired at the same moment: that fact must reach the
/// start's settlement. An ordinary failed observation at the deadline is still the deadline.
#[test]
fn an_unresolved_observation_is_reported_as_itself_at_a_deadline_or_a_cancellation() {
    use super::{NotStarted, await_started};
    use crate::runner::Cancellation;

    let poll = Duration::from_millis(1);
    let unresolved = || {
        Err(RuntimeError::Unresolved {
            operation: RuntimeOp::Observe,
            detail: "the question's process could not be established gone".to_owned(),
        })
    };
    let never = Cancellation::new();
    let cancelled = Cancellation::new();
    cancelled.cancel();
    let far = Instant::now() + Duration::from_secs(600);
    let waited = await_started(far, &cancelled, poll, unresolved, || false);
    assert!(
        matches!(
            waited,
            Err(NotStarted::Unobserved(RuntimeError::Unresolved { .. }))
        ),
        "with a cancellation: {waited:?}"
    );
    let waited = await_started(Instant::now(), &never, poll, unresolved, || false);
    assert!(
        matches!(
            waited,
            Err(NotStarted::Unobserved(RuntimeError::Unresolved { .. }))
        ),
        "at the deadline: {waited:?}"
    );
    let failed = || {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::Observe,
            detail: "ended before it answered".to_owned(),
        })
    };
    let waited = await_started(Instant::now(), &never, poll, failed, || false);
    assert!(
        matches!(waited, Err(NotStarted::DeadlinePassed)),
        "an ordinary failed observation at the deadline is the deadline: {waited:?}"
    );
}

#[test]
fn an_attached_client_is_settled_or_reported_unresolved_within_its_bound() {
    use super::settle_client;
    use std::cell::Cell;

    let grace = Duration::from_millis(100);
    let poll = Duration::from_millis(5);

    let asked = Cell::new(false);
    assert!(
        settle_client(|| true, || asked.set(true), grace, poll),
        "a client that ended with its container is settled"
    );
    assert!(!asked.get(), "and is never asked to stop");

    let delayed = Instant::now() + Duration::from_millis(40);
    let asked = Cell::new(false);
    assert!(
        settle_client(
            || Instant::now() >= delayed,
            || asked.set(true),
            grace,
            poll
        ),
        "a client whose feeding and exit end a little later, within the grace, is settled"
    );
    assert!(!asked.get(), "without being stopped");

    let asked = Cell::new(false);
    let began = Instant::now();
    assert!(
        settle_client(|| asked.get(), || asked.set(true), grace, poll),
        "a client that outlives its container ends when it is asked to stop, and is settled"
    );
    assert!(asked.get());
    assert!(began.elapsed() < grace * 2 + Duration::from_secs(1));

    let asked = Cell::new(false);
    let began = Instant::now();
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
    use super::{ClientEnd, delivery_verdict};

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
fn the_fake_can_report_an_image_id_that_differs_from_the_one_create_asked_for() {
    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace);
    runtime.add_image(IMAGE_ID, None);
    let spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: Vec::new(),
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };

    let honest = runtime
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    assert_eq!(honest.reported_image_id, IMAGE_ID);
    runtime.remove(&spec.name).expect("removed");

    runtime.substitute_reported_image_id(&spec.name, OTHER_IMAGE_ID);
    let substituted = runtime
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    assert_eq!(substituted.reported_image_id, OTHER_IMAGE_ID);
    assert_ne!(
        substituted.reported_image_id, spec.image_id,
        "the reported id and the requested id are separate inputs; if this ever \
         becomes impossible, every image-verification test in this slice is vacuous"
    );

    let held = runtime.container(&spec.name).expect("held");
    assert_eq!(held.requested_image_id, IMAGE_ID);
    assert_eq!(held.reported_image_id, OTHER_IMAGE_ID);
}

#[test]
fn volume_presence_is_a_toggle_and_absence_refuses_a_create() {
    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace);
    runtime.add_image(IMAGE_ID, None);
    assert!(
        !runtime
            .volume_present("upstroke-claude")
            .expect("reachable")
    );
    runtime.add_volume("upstroke-claude");
    assert!(
        runtime
            .volume_present("upstroke-claude")
            .expect("reachable")
    );
    runtime.remove_volume("upstroke-claude");
    assert!(
        !runtime
            .volume_present("upstroke-claude")
            .expect("reachable")
    );

    let spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: vec![Mount::Volume {
            name: "upstroke-claude".to_owned(),
            target: "/home/upstroke/.claude".to_owned(),
            read_only: false,
        }],
        env: Vec::new(),
        command: Vec::new(),
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let refused = runtime
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect_err("an absent volume refuses");
    assert!(!refused.is_unreachable(), "the runtime answered; it failed");
    runtime.add_volume("upstroke-claude");
    assert!(
        runtime
            .create(CoveredCreate::without_a_reaper(&spec))
            .is_ok(),
        "and present, it creates"
    );
}

#[test]
fn the_availability_toggle_is_per_operation_so_ps_can_answer_while_inspect_cannot() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, None);
    runtime.set_unreachable(RuntimeOp::InspectImageById);

    assert_eq!(
        runtime
            .containers_with_label(LABEL_PRIVATE_ROOT, "/srv/private")
            .expect("ps is reachable"),
        Vec::new()
    );
    let error = runtime
        .image_by_id(IMAGE_ID)
        .expect_err("inspect is unreachable");
    assert!(error.is_unreachable());
    assert_eq!(error.operation(), RuntimeOp::InspectImageById);

    runtime.set_all_unreachable();
    let unreachable: BTreeSet<RuntimeOp> = RuntimeOp::ALL
        .iter()
        .filter(|op| match op {
            RuntimeOp::Probe => runtime.probe().is_err(),
            RuntimeOp::InspectImageByReference => runtime.image_by_reference("x").is_err(),
            RuntimeOp::InspectImageById => runtime.image_by_id("x").is_err(),
            RuntimeOp::InspectVolume => runtime.volume_present("x").is_err(),
            RuntimeOp::ListByLabel => runtime.containers_with_label("k", "v").is_err(),
            RuntimeOp::Observe => runtime.observe("x", QuestionBound::Runtime).is_err(),
            RuntimeOp::Collect => runtime.collect("x").is_err(),
            RuntimeOp::Create => runtime
                .create(CoveredCreate::without_a_reaper(&CreateSpec {
                    name: "x".to_owned(),
                    image_id: IMAGE_ID.to_owned(),
                    labels: BTreeMap::new(),
                    mounts: Vec::new(),
                    env: Vec::new(),
                    command: Vec::new(),
                    workdir: None,
                    read_only_root: true,
                    user: None,
                    open_stdin: false,
                }))
                .is_err(),
            RuntimeOp::Start => runtime.start(CoveredStart::without_a_reaper("x")).is_err(),
            RuntimeOp::Stop => runtime.stop("x", StopMode::Kill).is_err(),
            RuntimeOp::Remove => runtime.remove("x").is_err(),
        })
        .copied()
        .collect();
    assert_eq!(
        unreachable.len(),
        RuntimeOp::ALL.len(),
        "every operation of the seam has to be able to report unreachability, \
         or a refusal that depends on one of them cannot be written"
    );
    assert_eq!(RuntimeOp::ALL.len(), 11);
}

#[test]
fn an_unarmed_inspection_runtime_answers_as_an_absent_runtime() {
    use crate::engine::topology::entry::container_runtime;

    #[track_caller]
    fn absent<T: std::fmt::Debug>(operation: RuntimeOp, answer: Result<T, RuntimeError>) {
        assert_eq!(
            answer.map(|answered| format!("{answered:?}")),
            Err(RuntimeError::Unreachable {
                operation,
                detail: container_runtime::UNARMED.to_owned(),
            }),
            "the unarmed inspection runtime answers `{operation}` as an absent runtime"
        );
    }

    let name = "upstroke-unarmed-seam-question";
    let image = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let spec = CreateSpec {
        name: name.to_owned(),
        image_id: image.to_owned(),
        labels: std::collections::BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: Vec::new(),
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let runtime = container_runtime::for_inspection();
    absent(RuntimeOp::Probe, runtime.probe());
    absent(
        RuntimeOp::InspectImageByReference,
        runtime.image_by_reference(name),
    );
    absent(RuntimeOp::InspectImageById, runtime.image_by_id(image));
    absent(
        RuntimeOp::InspectImageById,
        runtime.image_environment(image),
    );
    absent(RuntimeOp::InspectVolume, runtime.volume_present(name));
    absent(
        RuntimeOp::ListByLabel,
        runtime.containers_with_label(name, name),
    );
    absent(
        RuntimeOp::Observe,
        runtime.observe(name, QuestionBound::Runtime),
    );
    absent(RuntimeOp::Collect, runtime.collect(name));
    absent(
        RuntimeOp::Create,
        runtime.create(CoveredCreate::without_a_reaper(&spec)),
    );
    absent(
        RuntimeOp::Start,
        runtime.start(CoveredStart::without_a_reaper(name)),
    );
    absent(RuntimeOp::Stop, runtime.stop(name, StopMode::Graceful));
    absent(RuntimeOp::Remove, runtime.remove(name));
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

    let probe = super::runtime::LockProbe;
    let liveness_root = scratch("liveness");
    assert!(
        !probe.is_running(liveness_root.path()),
        "a directory with no run.lock has no live owner"
    );
}

#[test]
fn the_call_log_is_ordered_and_holds_every_operation() {
    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace.clone());
    runtime.add_image(IMAGE_ID, None);
    let spec = CreateSpec {
        name: "upstroke-a-b-c-d".to_owned(),
        image_id: IMAGE_ID.to_owned(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: Vec::new(),
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    runtime.probe().expect("reachable");
    runtime
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    runtime
        .start(CoveredStart::without_a_reaper(&spec.name))
        .expect("started");
    runtime.stop(&spec.name, StopMode::Kill).expect("stopped");
    runtime
        .observe(&spec.name, QuestionBound::Runtime)
        .expect("observed");
    runtime.remove(&spec.name).expect("removed");

    assert_eq!(
        runtime.calls(),
        vec![
            RuntimeOp::Probe,
            RuntimeOp::Create,
            RuntimeOp::Start,
            RuntimeOp::Stop,
            RuntimeOp::Observe,
            RuntimeOp::Remove,
        ],
        "the call log is a sequence; a set would hold none of this slice's orderings"
    );
    assert_eq!(
        trace.rendered().first().map(String::as_str),
        Some("rt:probe:daemon")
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
fn windows_orphan_window_documented() {
    let window = super::orphan_window();
    if cfg!(windows) {
        assert_eq!(window, OrphanWindow::UntilNextWriteCommandStart);
        assert!(!window.closed_by_a_reaper());
    } else {
        assert_eq!(window, OrphanWindow::ClosedByTheUnixReaper);
        assert!(window.closed_by_a_reaper());
    }

    let answers: BTreeSet<OrphanWindow> = OrphanWindow::ALL.iter().copied().collect();
    assert_eq!(answers.len(), 2);
    assert_eq!(
        OrphanWindow::ALL
            .iter()
            .filter(|w| w.closed_by_a_reaper())
            .count(),
        1,
        "exactly one platform has a reaper; `os_matrix` says Windows has none"
    );

    let raw = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/runner/container.rs"),
    )
    .expect("src/runner/container.rs");
    let region = {
        let start = raw
            .find("/// Who closes the window between a coordinator's death")
            .expect("OrphanWindow's rustdoc in src/runner/container.rs");
        let end = raw
            .find("impl OrphanWindow {")
            .expect("`impl OrphanWindow {` in src/runner/container.rs");
        assert!(start < end);
        &raw[start..end]
    };
    let source: String = region
        .replace("//!", " ")
        .replace("///", " ")
        .replace(['>', '*', '`'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for phrase in [
        "orphan window",
        "next write-command start",
        "no reaper",
        "a portable watchdog is deferred",
    ] {
        assert!(
            source.contains(phrase),
            "the orphan window's documentation no longer says `{phrase}`"
        );
    }

    const UNIX: &str = "cfg(unix)";
    const WINDOWS: &str = "Windows";
    let mut markers: Vec<(usize, bool)> = source
        .match_indices(UNIX)
        .map(|(at, _)| (at, true))
        .chain(source.match_indices(WINDOWS).map(|(at, _)| (at, false)))
        .collect();
    markers.sort_unstable();
    assert!(
        markers.len() >= 2,
        "the documentation names fewer than two platforms: {source}"
    );
    let mut said: BTreeMap<bool, String> = BTreeMap::new();
    for (index, (at, is_unix)) in markers.iter().enumerate() {
        let end = markers
            .get(index + 1)
            .map_or(source.len(), |(next, _)| *next);
        said.entry(*is_unix)
            .or_default()
            .push_str(&source[*at..end]);
    }
    let unix_said = said.get(&true).map(String::as_str).unwrap_or_default();
    let windows_said = said.get(&false).map(String::as_str).unwrap_or_default();
    assert!(
        !unix_said.is_empty() && !windows_said.is_empty(),
        "both platforms must be named: {source}"
    );

    let unix_has_a_reaper = unix_said.contains("cleanup reaper");
    let windows_has_a_reaper = windows_said.contains("cleanup reaper");
    assert!(
        unix_has_a_reaper != windows_has_a_reaper,
        "exactly one platform has a reaper; `os_matrix` says Windows has none. \
         unix: `{unix_said}` / windows: `{windows_said}`"
    );

    assert_eq!(
        if cfg!(windows) {
            windows_has_a_reaper
        } else {
            unix_has_a_reaper
        },
        window.closed_by_a_reaper(),
        "the documentation and `orphan_window()`'s own `cfg` disagree about this platform. \
         unix: `{unix_said}` / windows: `{windows_said}`"
    );
    assert!(!unix_said.contains("no reaper"), "{unix_said}");
    assert!(
        windows_said.contains("next write-command start"),
        "{windows_said}"
    );

    let unarmable = crate::runner::container::census::ReaperContainerScope::new(
        "upstroke-definitely-not-a-real-docker",
        Path::new("/srv/upstroke-orphan-window/private"),
        "01KZTAAAAAAAAAAAAAAAAAAAAA",
    )
    .expect("a well-formed scope");
    assert_eq!(
        crate::agent::proc::set_container_reclaim_scope(Some(&unarmable)).is_err(),
        window.closed_by_a_reaper(),
        "a platform with a reaper checks the program that reaper would exec; a platform \
         without one has nothing to arm and must accept the call as the no-op it is"
    );
}

#[test]
fn every_container_site_is_taken_by_value_by_a_funnel_that_hooks_both_phases() {
    let fixture = Fixture::new("all-sites", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let name = fixture.plan.name.clone();

    let written = write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &name,
        &fixture.plan.intent,
    )
    .expect("intent");
    create_container(
        &mut hooks,
        ContainerSite::Create,
        &fixture.runtime,
        &written,
        CoveredCreate::without_a_reaper(&fixture.plan.spec),
    )
    .expect("created");
    let view_path = mount_git_view(
        &mut hooks,
        ContainerSite::MountGitView,
        &fixture.view,
        &fixture.plan.view,
    )
    .expect("view");
    start_container(
        &mut hooks,
        ContainerSite::Start,
        &fixture.runtime,
        &written,
        CoveredStart::without_a_reaper(&fixture.plan.spec.name),
    )
    .expect("started");
    stop_container(
        &mut hooks,
        ContainerSite::Stop,
        &fixture.runtime,
        &name,
        StopMode::Graceful,
    )
    .expect("stopped");
    remove_container(&mut hooks, ContainerSite::Remove, &fixture.runtime, &name).expect("removed");
    unmount_git_view(
        &mut hooks,
        ContainerSite::UnmountGitView,
        &fixture.view,
        &view_path,
    )
    .expect("unmounted");
    remove_intent(
        &mut hooks,
        ContainerSite::RemoveIntent,
        &fixture.root,
        &name,
    )
    .expect("intent removed");

    let sites = fixture.trace.sites();
    let expected: Vec<(ContainerSite, TracePhase)> = [
        ContainerSite::WriteIntent,
        ContainerSite::Create,
        ContainerSite::MountGitView,
        ContainerSite::Start,
        ContainerSite::Stop,
        ContainerSite::Remove,
        ContainerSite::UnmountGitView,
        ContainerSite::RemoveIntent,
    ]
    .into_iter()
    .flat_map(|site| [(site, TracePhase::Before), (site, TracePhase::After)])
    .collect();
    assert_eq!(sites, expected);
    let covered: BTreeSet<&str> = sites.iter().map(|(site, _)| site.name()).collect();
    assert_eq!(
        covered.len(),
        ContainerSite::ALL.len(),
        "a site with no funnel is the `PR5D-PROCESS-FUNNEL-TAKES-NO-SITE` shape; \
         the Container group must not become the third"
    );
}

#[test]
fn a_funnel_api_refuses_a_site_that_does_not_name_its_operation() {
    let mut accepted = 0;
    let mut refused = 0;
    for (index, own_site) in ContainerSite::ALL.iter().copied().enumerate() {
        let tree = scratch(&format!("site-guard-{index}"));
        let root = tree.path();
        let trace = ContainerTrace::recording();
        let runtime = FakeRuntime::new(trace.clone());
        runtime.add_image(IMAGE_ID, Some(MANIFEST_DIGEST));
        let view = DisposableDirView::new(trace.clone());
        let ordinal = u32::try_from(index).expect("eight sites");
        let invocation =
            InvocationId::probe(ProbeTarget::Shell, ordinal).expect("a probe identity");
        let name = name_for(RUN_A, INCARNATION_1, &invocation);
        let record = intent_for(RUN_A, INCARNATION_1, &invocation);
        let spec = spec_for(&name, &record, root, IMAGE_ID);
        let view_path = root.join("views").join(name.as_str());
        let request = GitViewRequest {
            path: view_path.clone(),
            workspace: PathBuf::from("/srv/work/task"),
            head: None,
        };
        let intent_path = name.intent_path(root);
        let labels = record.labels(root);
        let seed = |state: Liveness| {
            runtime.seed_container(name.as_str(), labels.clone(), IMAGE_ID, IMAGE_ID, state);
        };
        let proof = matches!(own_site, ContainerSite::Create | ContainerSite::Start).then(|| {
            fs::create_dir_all(containers_dir(root)).expect("the namespace");
            fs::write(
                &intent_path,
                serde_json::to_vec(&record).expect("a serializable record"),
            )
            .expect("the record this container's proof reads");
            crate::runner::container::intent::IntentWritten::certify(root, &name)
                .expect("the record is on disk, so it certifies")
        });

        match own_site {
            ContainerSite::WriteIntent => {}
            ContainerSite::Create => {}
            ContainerSite::Start => seed(Liveness::Exited),
            ContainerSite::MountGitView => {}
            ContainerSite::Stop => seed(Liveness::Running),
            ContainerSite::Remove => seed(Liveness::Exited),
            ContainerSite::UnmountGitView => {
                fs::create_dir_all(&view_path).expect("a view there is to remove");
            }
            ContainerSite::RemoveIntent => {
                fs::create_dir_all(containers_dir(root)).expect("the namespace");
                fs::write(&intent_path, b"{}").expect("a record there is to remove");
            }
        }

        let drive = |site: ContainerSite, hooks: &mut RecordingHooks| match own_site {
            ContainerSite::WriteIntent => {
                write_intent(hooks, site, root, &name, &record).map(|_| ())
            }
            ContainerSite::Create => {
                let proof = proof.as_ref().expect("the Create cell mints one");
                create_container(
                    hooks,
                    site,
                    &runtime,
                    proof,
                    CoveredCreate::without_a_reaper(&spec),
                )
                .map(|_| ())
            }
            ContainerSite::Start => {
                let proof = proof.as_ref().expect("the Start cell mints one");
                start_container(
                    hooks,
                    site,
                    &runtime,
                    proof,
                    CoveredStart::without_a_reaper(name.as_str()),
                )
                .map_err(|failure| failure.error)
            }

            ContainerSite::MountGitView => mount_git_view(hooks, site, &view, &request).map(|_| ()),
            ContainerSite::Stop => {
                stop_container(hooks, site, &runtime, &name, StopMode::Graceful).map(|_| ())
            }
            ContainerSite::Remove => remove_container(hooks, site, &runtime, &name).map(|_| ()),

            ContainerSite::UnmountGitView => unmount_git_view(hooks, site, &view, &view_path),
            ContainerSite::RemoveIntent => remove_intent(hooks, site, root, &name),
        };

        for wrong in ContainerSite::ALL.iter().copied() {
            if wrong == own_site {
                continue;
            }
            trace.clear();
            let mut hooks = RecordingHooks::new(trace.clone());
            let Err(error) = drive(wrong, &mut hooks) else {
                panic!(
                    "{} accepted `Container.{}`, which names another operation",
                    own_site.name(),
                    wrong.name()
                );
            };
            assert!(
                matches!(error, UpstrokeError::Refused { .. }),
                "{}/{}: {error}",
                own_site.name(),
                wrong.name()
            );
            assert_eq!(
                trace.rendered(),
                Vec::<String>::new(),
                "{} under `Container.{}` refused and something still happened",
                own_site.name(),
                wrong.name()
            );
            let held = runtime.container(name.as_str());
            match own_site {
                ContainerSite::WriteIntent => assert!(!intent_path.exists()),
                ContainerSite::Create => {
                    assert_eq!(runtime.container_names(), Vec::<String>::new())
                }
                ContainerSite::Start => {
                    assert_eq!(held.map(|c| c.state), Some(Liveness::Exited));
                }
                ContainerSite::MountGitView => assert!(!view_path.exists()),
                ContainerSite::Stop => {
                    assert_eq!(held.map(|c| c.state), Some(Liveness::Running));
                }
                ContainerSite::Remove => assert!(held.is_some()),
                ContainerSite::UnmountGitView => assert!(view_path.exists()),
                ContainerSite::RemoveIntent => assert!(intent_path.exists()),
            }
            refused += 1;
        }

        trace.clear();
        let mut hooks = RecordingHooks::new(trace.clone());
        drive(own_site, &mut hooks).expect("the site that names the operation is accepted");
        assert!(
            !trace.rendered().is_empty(),
            "{}: the accepted call recorded nothing, so the refusals above are vacuous",
            own_site.name()
        );
        let held = runtime.container(name.as_str());
        match own_site {
            ContainerSite::WriteIntent => assert!(intent_path.exists()),
            ContainerSite::Create => assert!(held.is_some()),
            ContainerSite::Start => assert_eq!(held.map(|c| c.state), Some(Liveness::Running)),
            ContainerSite::MountGitView => assert!(view_path.is_dir()),
            ContainerSite::Stop => assert_eq!(held.map(|c| c.state), Some(Liveness::Exited)),
            ContainerSite::Remove => assert!(held.is_none()),
            ContainerSite::UnmountGitView => assert!(!view_path.exists()),
            ContainerSite::RemoveIntent => assert!(!intent_path.exists()),
        }
        accepted += 1;
    }
    assert_eq!(
        (accepted, refused),
        (8, 56),
        "eight APIs, each accepting its own site and refusing the other seven"
    );
}

#[test]
fn a_hook_armed_at_a_phase_fails_the_funnel_at_that_phase() {
    let fixture = Fixture::new("hook-arm", RUN_A, INCARNATION_1, &shell_probe());
    let name = fixture.plan.name.clone();

    let mut hooks = fixture.hooks();
    hooks.fail_at(
        EffectSiteId::Container(ContainerSite::WriteIntent),
        crate::topology::effects::HookPhase::Before,
    );
    write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &name,
        &fixture.plan.intent,
    )
    .expect_err("armed before");
    assert!(!name.intent_path(&fixture.root).exists());

    let mut hooks = fixture.hooks();
    hooks.fail_at(
        EffectSiteId::Container(ContainerSite::WriteIntent),
        crate::topology::effects::HookPhase::After,
    );
    write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &name,
        &fixture.plan.intent,
    )
    .expect_err("armed after");
    assert!(
        name.intent_path(&fixture.root).exists(),
        "an Err from the After phase is returned after the primitive ran"
    );
}

struct ContainerFaultAt {
    inner: super::HarnessHooks,
    at: (EffectSiteId, crate::topology::effects::HookPhase),
}

impl super::ContainerHooks for ContainerFaultAt {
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

    use super::census::{Census, CensusStart, run_startup_census};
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
        inner: super::HarnessHooks::new(Arc::clone(&harness))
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
    let mut census_hooks =
        super::HarnessHooks::new(Arc::clone(&harness)).recording_trace(fixture.trace.clone());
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
fn the_intent_record_carries_the_six_fields_and_each_is_read_back() {
    let fixture = Fixture::new("six-fields", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let written = write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &fixture.plan.name,
        &fixture.plan.intent,
    )
    .expect("written");
    let path = written.path().to_path_buf();

    let read = read_intent(&path).expect("read back");
    assert_eq!(written.record(), &read, "the proof and the file disagree");
    assert_eq!(written.name(), &fixture.plan.name);
    assert_eq!(read.run_id, RUN_A);
    assert_eq!(read.run_dir, format!("/srv/public/{RUN_A}"));
    assert_eq!(read.incarnation, INCARNATION_1);
    assert_eq!(read.repo_key, REPO_KEY);
    assert_eq!(read.invocation, "p.shell.o0");
    assert_eq!(read.runner_policy_sha256, POLICY_DIGEST);
    assert_eq!(read, fixture.plan.intent);

    let values: BTreeSet<&str> = [
        read.run_id.as_str(),
        read.run_dir.as_str(),
        read.incarnation.as_str(),
        read.repo_key.as_str(),
        read.invocation.as_str(),
        read.runner_policy_sha256.as_str(),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        values.len(),
        6,
        "six independently meaningful fields, six distinct values"
    );

    let document: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("bytes")).expect("json");
    let object = document.as_object().expect("an object");
    assert_eq!(object.len(), 6);
    for key in [
        "run_id",
        "run_dir",
        "incarnation",
        "repo_key",
        "invocation",
        "runner_policy_sha256",
    ] {
        assert!(object.contains_key(key), "the record has no `{key}`");
    }
}

#[test]
fn an_intent_record_with_an_unknown_field_is_refused() {
    let tree = scratch("unknown-field");
    let root = tree.path();
    let path = root.join("bad.intent");
    fs::write(
        &path,
        br#"{"run_id":"r","run_dir":"d","incarnation":"i","repo_key":"k","invocation":"p.shell.o0","runner_policy_sha256":"s","extra":1}"#,
    )
    .expect("write");
    let error = read_intent(&path).expect_err("an unknown field is refused");
    assert!(matches!(error, UpstrokeError::Refused { .. }));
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
fn probe_name_reuse_across_incarnations_never_collides() {
    let tree = scratch("probe-reuse");
    let root = tree.path();
    let mut names = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for incarnation in [INCARNATION_1, INCARNATION_2] {
        for invocation in [shell_probe(), agent_probe()] {
            assert_eq!(
                invocation.render(),
                match invocation.probe_target() {
                    Some(ProbeTarget::Shell) => "p.shell.o0".to_owned(),
                    _ => "p.agent-claude-code.o0".to_owned(),
                }
            );
            let name = name_for(RUN_A, incarnation, &invocation);
            names.insert(name.as_str().to_owned());
            paths.insert(name.intent_path(root));
        }
    }
    assert_eq!(
        names.len(),
        4,
        "2 incarnations x 2 probe targets: {names:?}"
    );
    assert_eq!(paths.len(), 4, "and four distinct intent paths");

    let mut hooks = RecordingHooks::new(ContainerTrace::recording());
    for incarnation in [INCARNATION_1, INCARNATION_2] {
        for invocation in [shell_probe(), agent_probe()] {
            let name = name_for(RUN_A, incarnation, &invocation);
            write_intent(
                &mut hooks,
                ContainerSite::WriteIntent,
                root,
                &name,
                &intent_for(RUN_A, incarnation, &invocation),
            )
            .expect("written");
        }
    }
    let found = list_intents(root).expect("scanned");
    assert_eq!(found.len(), 4);
    let incarnations: BTreeSet<&str> = found
        .iter()
        .map(|entry| entry.record.incarnation.as_str())
        .collect();
    assert_eq!(incarnations.len(), 2);
    let invocations: BTreeSet<&str> = found
        .iter()
        .map(|entry| entry.record.invocation.as_str())
        .collect();
    assert_eq!(invocations.len(), 2);
}

#[test]
fn container_intent_written_before_run() {
    let fixture = Fixture::new("intent-before-run", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");

    let trace = &fixture.trace;
    let rendered = trace.rendered();
    let file = fixture.plan.name.intent_file_name();

    let synced = at(trace, &format!("durable:synced:{file}.tmp"));
    let renamed = at(trace, &format!("durable:renamed:{file}"));
    let dir_synced = trace
        .position_starting("durable:dir-synced:")
        .unwrap_or_else(|| panic!("no directory barrier in {rendered:#?}"));
    let created = at(trace, &format!("rt:create:{}", fixture.plan.name));
    let started = at(trace, &format!("rt:start:{}", fixture.plan.name));

    assert!(
        synced < renamed && renamed < dir_synced && dir_synced < created,
        "the intent must be SYNCED before docker create, not merely written: {rendered:#?}"
    );
    assert!(
        created < started,
        "and created before started: {rendered:#?}"
    );

    assert!(launched.intent_path.exists());
    assert_eq!(
        read_intent(&launched.intent_path).expect("read").run_id,
        RUN_A
    );
}

#[test]
fn container_created_from_recorded_image_id_and_verified() {
    let fixture = Fixture::new("created-from-id", RUN_A, INCARNATION_1, &shell_probe());
    fixture.runtime.move_tag(IMAGE_REFERENCE, OTHER_IMAGE_ID);
    assert_eq!(
        fixture
            .runtime
            .image_by_reference(IMAGE_REFERENCE)
            .expect("reachable")
            .expect("present")
            .id,
        OTHER_IMAGE_ID
    );

    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");

    assert_eq!(launched.reported_image_id, IMAGE_ID);
    let held = fixture
        .runtime
        .container(fixture.plan.name.as_str())
        .expect("held");
    assert_eq!(
        held.requested_image_id, IMAGE_ID,
        "created from the recorded id, not from what the reference now names"
    );
    assert_ne!(held.requested_image_id, OTHER_IMAGE_ID);
    let created = at(&fixture.trace, &format!("rt:create:{}", fixture.plan.name));
    let started = at(&fixture.trace, &format!("rt:start:{}", fixture.plan.name));
    assert!(created < started);
}

#[test]
fn substituted_image_id_refused_before_start() {
    let fixture = Fixture::new("substituted", RUN_A, INCARNATION_1, &shell_probe());
    fixture
        .runtime
        .substitute_reported_image_id(fixture.plan.name.as_str(), OTHER_IMAGE_ID);

    let mut hooks = fixture.hooks();
    let error = launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan)
        .expect_err("a substituted image id is refused");
    let message = error.to_string();
    assert!(message.contains(OTHER_IMAGE_ID), "{message}");
    assert!(message.contains(IMAGE_ID), "{message}");
    assert!(message.contains("before start"), "{message}");

    let rendered = fixture.trace.rendered();
    assert!(
        fixture.trace.position_starting("rt:start:").is_none(),
        "the container was started despite the mismatch: {rendered:#?}"
    );
    assert!(
        !fixture
            .trace
            .sites()
            .iter()
            .any(|(site, _)| *site == ContainerSite::Start),
        "the Start site executed despite the mismatch: {rendered:#?}"
    );
    let mounted = at(&fixture.trace, "site:MountGitView:after");
    let pruned = at(&fixture.trace, "site:UnmountGitView:after");
    assert!(
        mounted < pruned,
        "the view is mounted and then pruned by the cancel: {rendered:#?}"
    );

    assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
    assert!(
        !fixture.plan.view.path.exists(),
        "the refused launch left its R19 view behind"
    );
    assert!(!fixture.plan.name.intent_path(&fixture.root).exists());
    assert_eq!(list_intents(&fixture.root).expect("scan").len(), 0);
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
fn reclaim_converges_from_every_combination_of_intent_and_container() {
    for (has_intent, has_container) in [(true, true), (true, false), (false, true), (false, false)]
    {
        let fixture = Fixture::new(
            &format!("converge-{has_intent}-{has_container}"),
            RUN_A,
            INCARNATION_1,
            &shell_probe(),
        );
        let mut hooks = fixture.hooks();
        let name = fixture.plan.name.clone();
        let view_path = fixture.plan.view.path.clone();
        if has_intent {
            write_intent(
                &mut hooks,
                ContainerSite::WriteIntent,
                &fixture.root,
                &name,
                &fixture.plan.intent,
            )
            .expect("intent");
        }
        if has_container {
            fixture.runtime.seed_container(
                name.as_str(),
                fixture.plan.intent.labels(&fixture.root),
                IMAGE_ID,
                IMAGE_ID,
                Liveness::Running,
            );
            fs::create_dir_all(&view_path).expect("view");
        }

        for round in 0..2 {
            reclaim(
                &mut hooks,
                &fixture.runtime,
                &fixture.view,
                &fixture.root,
                &name,
                Some(&view_path),
            )
            .unwrap_or_else(|error| {
                panic!("round {round} of ({has_intent}, {has_container}) refused: {error}")
            });
            assert!(!name.intent_path(&fixture.root).exists());
            assert!(!view_path.exists());
            assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
        }
    }
}

#[test]
fn the_intents_durability_barriers_are_entered_and_not_merely_traced() {
    let fixture = Fixture::new("barriers", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();

    let before = crate::util::barriers_on_this_thread();
    let written = write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        &fixture.root,
        &fixture.plan.name,
        &fixture.plan.intent,
    )
    .expect("written");
    let path = written.path().to_path_buf();
    let after = crate::util::barriers_on_this_thread();

    assert_eq!(
        after.file - before.file,
        1,
        "`write_intent` must enter the FILE half of the durability barrier; the \
         staged record's own bytes have to be on stable storage before the rename"
    );
    assert_eq!(
        after.directory - before.directory,
        1,
        "`write_intent` must enter the DIRECTORY half; a rename is not durable \
         because the renamed file was synced — the durable thing is the entry"
    );

    let file = fixture.plan.name.intent_file_name();
    let rendered = fixture.trace.rendered();
    assert_eq!(
        rendered
            .iter()
            .filter(|entry| entry.starts_with("durable:synced:"))
            .count(),
        1,
        "{rendered:#?}"
    );
    assert!(
        fixture
            .trace
            .position(&format!("durable:synced:{file}.tmp"))
            < fixture.trace.position(&format!("durable:renamed:{file}"))
    );
    assert!(path.exists());

    let fixture = Fixture::new("barriers-launch", RUN_A, INCARNATION_1, &agent_probe());
    let mut hooks = fixture.hooks();
    let before = crate::util::barriers_on_this_thread();
    launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
    let after = crate::util::barriers_on_this_thread();
    assert_eq!(
        (after.file - before.file, after.directory - before.directory),
        (1, 1),
        "one file barrier and one directory barrier for one launch"
    );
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

fn step_phrase(site: ContainerSite) -> &'static str {
    match site {
        ContainerSite::Stop => "could not be stopped",
        ContainerSite::Remove => "could not be removed",
        ContainerSite::UnmountGitView => "R19 Git view could not be pruned",
        ContainerSite::RemoveIntent => "R26 intent record could not be removed",
        _ => "unreachable",
    }
}

fn daemon_already_stopped(name: &str) -> String {
    format!(
        "Error response from daemon: cannot kill container: {name}: container \
         0079320fdf5654fbf3aa45a154e4d49328c1cc1de3b1af4a6cc24540519ecede is not running"
    )
}

fn daemon_absent_on_kill(name: &str) -> String {
    format!("Error response from daemon: cannot kill container: {name}: No such container: {name}")
}

fn daemon_absent_on_stop(name: &str) -> String {
    format!("Error response from daemon: No such container: {name}")
}

const SETTLED_TARGET: &str = "upstroke-c";

fn observed(liveness: Liveness) -> impl FnOnce(&str) -> Result<Liveness, RuntimeError> {
    move |_| Ok(liveness)
}

fn never_observed(target: &str) -> Result<Liveness, RuntimeError> {
    panic!("`{target}` was observed for an outcome that needed no observation")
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
            super::settle_stop(SETTLED_TARGET, failed(detail), observed(agreeing)),
            Ok(Settled::ProcessGone),
            "a reclaimer that arrives second must converge on `{detail}`, and each of these is the \
             daemon saying the process is not running"
        );
        assert_eq!(
            super::settle_stop(SETTLED_TARGET, failed(detail), observed(Liveness::Running)),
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
        let error = super::settle_stop(SETTLED_TARGET, failed(detail), never_observed)
            .expect_err("a real failure is a failure");
        assert!(!error.is_unreachable(), "{error}");
        assert_eq!(error.operation(), RuntimeOp::Stop);
    }

    let unreachable = super::settle_stop(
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
        super::settle_stop(
            SETTLED_TARGET,
            Ok("upstroke-c\n".to_owned()),
            never_observed
        ),
        Ok(Settled::ProcessGone),
        "`docker stop` and `docker kill` return after the daemon has seen the exit, so their \
         success is the daemon's own answer and needs no second observation"
    );
}

const SETTLES_NOTHING: &[(&str, &str)] = &[
    (
        "the reviewer's witness: TLS material missing under a directory named for the phrase, \
         which the CLI quotes back after failing before it contacted the daemon",
        "Failed to initialize: unable to resolve docker endpoint: open \
         /tmp/pr8-docker-classifier-witness/no such container/ca.pem: no such file or directory",
    ),
    (
        "the same local failure under a path that names the container as well as the phrase",
        "Failed to initialize: unable to resolve docker endpoint: open \
         /srv/upstroke-c/no such container/ca.pem: no such file or directory",
    ),
    (
        "the daemon answering about a different container",
        "Error response from daemon: No such container: upstroke-other",
    ),
];

#[test]
fn a_diagnostic_that_is_not_the_daemon_answering_about_this_container_settles_nothing() {
    for (shape, detail) in SETTLES_NOTHING {
        assert!(
            !super::is_absent(SETTLED_TARGET, detail),
            "{shape}: read as an absent container, so the mounted view, the intent and the \
             snapshots go beside a container that is still there: {detail}"
        );
        assert_eq!(super::stop_answer(SETTLED_TARGET, detail), None, "{shape}");
        assert_eq!(
            super::removal_answer(SETTLED_TARGET, detail),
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
                super::settle_stop(SETTLED_TARGET, outcome(), never_observed),
                refused(),
                "{shape}: a stop settled on it"
            );
            assert_eq!(
                super::settle_remove(SETTLED_TARGET, outcome(), never_observed),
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
        super::is_absent(SETTLED_TARGET, &daemon_absent_on_stop(SETTLED_TARGET)),
        "and the daemon's own answer about this container is still an absence, or the refusals \
         above hold for no reason"
    );
}

#[test]
fn a_listing_answers_for_exactly_the_container_it_was_asked_about() {
    let listing = "upstroke-c-longer\u{1f}running\nupstroke-c\u{1f}exited\n";
    assert_eq!(
        super::listed_state(listing, SETTLED_TARGET),
        Some("exited"),
        "`--filter name=` is a regular expression and matches every longer name that contains \
         this one, so the exact comparison is what decides"
    );
    assert_eq!(
        super::listed_state(listing, "upstroke-c-longer"),
        Some("running")
    );
    assert_eq!(
        super::listed_state("", SETTLED_TARGET),
        None,
        "a listing that succeeded and holds nothing is the daemon saying the container is gone"
    );
    assert_eq!(
        super::listed_state("upstroke-other\u{1f}running\n", SETTLED_TARGET),
        None
    );
    assert_eq!(
        super::listed_state("upstroke-c\n", SETTLED_TARGET),
        None,
        "a line with no separator carries no state, and no state is not a state"
    );

    assert_eq!(super::liveness_of(None), Liveness::Gone);
    for live in ["running", "restarting", "paused", "removing"] {
        assert_eq!(super::liveness_of(Some(live)), Liveness::Running, "{live}");
    }
    for terminated in ["created", "exited", "dead"] {
        assert_eq!(
            super::liveness_of(Some(terminated)),
            Liveness::Exited,
            "{terminated}"
        );
    }

    for observed in [Liveness::Gone, Liveness::Exited] {
        assert!(
            super::establishes(Settled::ProcessGone, observed),
            "{observed:?}"
        );
    }
    assert!(
        !super::establishes(Settled::ProcessGone, Liveness::Running),
        "a container the runtime still lists running establishes no process gone"
    );
    for observed in [Liveness::Gone, Liveness::Exited, Liveness::Running] {
        assert!(
            super::establishes(Settled::RemovalInProgress, observed),
            "a removal another reclaimer holds claims nothing about the process, so there is \
             nothing for an observation to establish: {observed:?}"
        );
    }
}

struct DockerLikeStop<'a> {
    inner: &'a FakeRuntime,
    raw: std::sync::Mutex<Vec<String>>,
}

impl<'a> DockerLikeStop<'a> {
    fn new(inner: &'a FakeRuntime) -> Self {
        Self {
            inner,
            raw: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn raw_answers(&self) -> Vec<String> {
        self.raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl ContainerRuntime for DockerLikeStop<'_> {
    fn probe(&self) -> Result<(), RuntimeError> {
        self.inner.probe()
    }
    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.inner.image_by_reference(reference)
    }
    fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.inner.image_by_id(id)
    }
    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        self.inner.volume_present(name)
    }
    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<super::runtime::DiscoveredContainer>, RuntimeError> {
        self.inner.containers_with_label(key, value)
    }
    fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        self.inner.observe(name, bound)
    }
    fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {
        self.inner.collect(name)
    }
    fn create(
        &self,
        covered: CoveredCreate<'_>,
    ) -> Result<super::runtime::CreatedContainer, RuntimeError> {
        self.inner.create(covered)
    }
    fn start(&self, covered: CoveredStart<'_>) -> Result<(), RuntimeError> {
        self.inner.start(covered)
    }

    fn stop(&self, name: &str, mode: StopMode) -> Result<Settled, RuntimeError> {
        let outcome = match self.inner.observe(name, QuestionBound::Runtime)? {
            Liveness::Running => {
                self.inner.stop(name, mode)?;
                Ok(format!("{name}\n"))
            }
            Liveness::Exited => Err(RuntimeError::Failed {
                operation: RuntimeOp::Stop,
                detail: daemon_already_stopped(name),
            }),
            Liveness::Gone => Err(RuntimeError::Failed {
                operation: RuntimeOp::Stop,
                detail: daemon_absent_on_kill(name),
            }),
        };
        self.raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(match &outcome {
                Ok(text) => format!("ok:{}", text.trim()),
                Err(error) => format!("err:{error}"),
            });
        super::settle_stop(name, outcome, |target| {
            self.inner.observe(target, QuestionBound::Runtime)
        })
    }

    fn remove(&self, name: &str) -> Result<Settled, RuntimeError> {
        self.inner.remove(name)
    }
}

#[test]
fn a_reclaimer_arriving_after_another_killed_the_container_converges() {
    let fixture = Fixture::new("second-reclaimer", RUN_A, INCARNATION_1, &shell_probe());
    let name = fixture.plan.name.clone();
    let view_path = fixture.plan.view.path.clone();
    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
    assert!(view_path.is_dir() && launched.intent_path.exists());

    let docker_like = DockerLikeStop::new(&fixture.runtime);

    stop_container(
        &mut hooks,
        ContainerSite::Stop,
        &docker_like,
        &name,
        StopMode::Kill,
    )
    .expect("A killed it");
    assert_eq!(
        fixture.runtime.container(name.as_str()).map(|c| c.state),
        Some(Liveness::Exited),
        "A really did settle the container before crashing"
    );

    reclaim(
        &mut hooks,
        &docker_like,
        &fixture.view,
        &fixture.root,
        &name,
        Some(&view_path),
    )
    .expect("B converges on a container A already killed");

    let answers = docker_like.raw_answers();
    assert!(
        answers
            .iter()
            .any(|answer| answer.contains("is not running")),
        "the daemon's already-stopped answer was never produced: {answers:#?}"
    );
    assert_eq!(
        answers.len(),
        2,
        "one kill from A, one from B: {answers:#?}"
    );

    assert!(!view_path.exists(), "B stopped before pruning the view");
    assert!(
        !launched.intent_path.exists(),
        "B stopped before removing the intent"
    );
    assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
}

#[test]
fn two_reclaimers_racing_one_container_converge() {
    let fixture = Fixture::new("racing", RUN_A, INCARNATION_1, &shell_probe());
    let name = fixture.plan.name.clone();
    let view_path = fixture.plan.view.path.clone();
    let mut hooks = fixture.hooks();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");

    let docker_like = DockerLikeStop::new(&fixture.runtime);
    let gate = std::sync::Barrier::new(2);
    let view = &fixture.view;
    let root = &fixture.root;

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..2 {
            handles.push(scope.spawn(|| {
                let mut hooks = NoHooks;
                gate.wait();
                reclaim(
                    &mut hooks,
                    &docker_like,
                    view,
                    root,
                    &name,
                    Some(&view_path),
                )
            }));
        }
        for (index, handle) in handles.into_iter().enumerate() {
            handle
                .join()
                .expect("the reclaimer did not panic")
                .unwrap_or_else(|error| panic!("reclaimer {index} did not converge: {error}"));
        }
    });

    assert_eq!(docker_like.raw_answers().len(), 2, "both reclaimers ran");
    assert!(!view_path.exists());
    assert!(!launched.intent_path.exists());
    assert_eq!(fixture.runtime.container_names(), Vec::<String>::new());
}

#[test]
fn a_container_that_cannot_be_observed_terminated_refuses() {
    let fixture = Fixture::new("unobservable", RUN_A, INCARNATION_1, &shell_probe());
    let name = fixture.plan.name.clone();
    fixture.runtime.seed_container(
        name.as_str(),
        fixture.plan.intent.labels(&fixture.root),
        IMAGE_ID,
        IMAGE_ID,
        Liveness::Running,
    );
    let error = observe_terminated(&NeverTerminates(&fixture.runtime), &name)
        .expect_err("it cannot be observed terminated");
    let message = error.to_string();
    assert!(
        message.contains("cannot be observed terminated"),
        "{message}"
    );
    assert!(message.contains("blocks admission"), "{message}");
    assert_eq!(
        fixture
            .trace
            .ops()
            .iter()
            .filter(|op| **op == RuntimeOp::Observe)
            .count(),
        TERMINATION_OBSERVATIONS,
        "the bound is the bound, not one observation"
    );
}

#[test]
fn a_failed_operation_and_an_unreachable_one_are_different_answers() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, None);

    assert!(runtime.image_by_id(IMAGE_ID).expect("reachable").is_some());

    runtime.set_failing(RuntimeOp::InspectImageById);
    let failed = runtime.image_by_id(IMAGE_ID).expect_err("armed failing");
    assert!(!failed.is_unreachable(), "{failed}");
    assert_eq!(failed.operation(), RuntimeOp::InspectImageById);
    assert!(failed.to_string().contains("refused"), "{failed}");

    runtime.set_unreachable(RuntimeOp::InspectImageById);
    let unreachable = runtime
        .image_by_id(IMAGE_ID)
        .expect_err("armed unreachable");
    assert!(unreachable.is_unreachable(), "{unreachable}");
    assert!(
        unreachable.to_string().contains("cannot be reached"),
        "{unreachable}"
    );

    runtime.set_reachable(RuntimeOp::InspectImageById);
    let still_failing = runtime.image_by_id(IMAGE_ID).expect_err("still failing");
    assert!(
        !still_failing.is_unreachable(),
        "reachability and failure are independent arms, so clearing one must not \
         clear the other: {still_failing}"
    );

    let kinds: BTreeSet<bool> = [failed.is_unreachable(), unreachable.is_unreachable()]
        .into_iter()
        .collect();
    assert_eq!(kinds.len(), 2);
}

#[test]
fn a_containers_exit_status_and_streams_come_back_through_the_seam() {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.seed_container(
        "upstroke-a-b-c-d",
        BTreeMap::new(),
        IMAGE_ID,
        IMAGE_ID,
        Liveness::Running,
    );
    let mut seen = BTreeSet::new();
    for code in [Some(0), Some(17), None] {
        runtime.set_execution(
            "upstroke-a-b-c-d",
            ContainerExecution {
                exit_code: code,
                stdout: b"out".to_vec(),
                stderr: b"err".to_vec(),
                output_limited: false,
            },
        );
        let collected = runtime.collect("upstroke-a-b-c-d").expect("collected");
        assert_eq!(collected.exit_code, code);
        assert_eq!(collected.stdout, b"out");
        assert_eq!(collected.stderr, b"err");
        seen.insert(collected.exit_code);
    }
    assert_eq!(
        seen.len(),
        3,
        "signalled, zero and non-zero are three states"
    );

    runtime.set_container_state("upstroke-a-b-c-d", Liveness::Exited);
    assert_eq!(
        runtime
            .observe("upstroke-a-b-c-d", QuestionBound::Runtime)
            .expect("observed"),
        Liveness::Exited
    );
    assert!(!Liveness::Running.is_terminated());
    assert!(Liveness::Exited.is_terminated());
    assert!(
        Liveness::Gone.is_terminated(),
        "reclaim waits for exited OR removed; collapsing them makes two \
         concurrent reclaimers block each other"
    );
    assert_eq!(
        runtime
            .observe("never-existed", QuestionBound::Runtime)
            .expect("observed"),
        Liveness::Gone
    );
}

#[test]
fn the_docker_gate_refuses_an_uncounted_test_and_names_what_is_absent() {
    let reason = absent_reason();
    assert!(reason.contains(super::DOCKER_PROGRAM), "{reason}");
    assert!(reason.contains("daemon"), "{reason}");

    let unlisted = ["a", "test", "nobody", "listed"].join("_");
    let refused = std::panic::catch_unwind(|| docker_gate(&unlisted, ContainerTrace::off()));
    assert!(
        refused.is_err(),
        "the gate accepted a test that is not in DOCKER_GATED_TESTS, so a gated \
         test could exist that nothing counts"
    );
}

struct NeverTerminates<'a>(&'a FakeRuntime);

impl ContainerRuntime for NeverTerminates<'_> {
    fn probe(&self) -> Result<(), RuntimeError> {
        self.0.probe()
    }
    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.0.image_by_reference(reference)
    }
    fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.0.image_by_id(id)
    }
    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        self.0.volume_present(name)
    }
    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<super::runtime::DiscoveredContainer>, RuntimeError> {
        self.0.containers_with_label(key, value)
    }
    fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        self.0.observe(name, bound).map(|_| Liveness::Running)
    }
    fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {
        self.0.collect(name)
    }
    fn create(
        &self,
        covered: CoveredCreate<'_>,
    ) -> Result<super::runtime::CreatedContainer, RuntimeError> {
        self.0.create(covered)
    }
    fn start(&self, covered: CoveredStart<'_>) -> Result<(), RuntimeError> {
        self.0.start(covered)
    }
    fn stop(&self, name: &str, mode: StopMode) -> Result<Settled, RuntimeError> {
        self.0.stop(name, mode)
    }
    fn remove(&self, name: &str) -> Result<Settled, RuntimeError> {
        self.0.remove(name)
    }
}

#[test]
fn the_namespace_scan_reads_every_record_and_skips_the_staged_half() {
    let fixture = Fixture::new("scan", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    for (run, incarnation, invocation) in [
        (RUN_A, INCARNATION_1, shell_probe()),
        (RUN_A, INCARNATION_2, shell_probe()),
        (RUN_B, INCARNATION_1, agent_probe()),
    ] {
        write_intent(
            &mut hooks,
            ContainerSite::WriteIntent,
            &fixture.root,
            &name_for(run, incarnation, &invocation),
            &intent_for(run, incarnation, &invocation),
        )
        .expect("written");
    }
    let dir = containers_dir(&fixture.root);
    fs::write(dir.join("upstroke-a-b-c-d.intent.tmp"), b"{}").expect("staged");
    fs::write(dir.join("README"), b"not an intent").expect("stray");

    let found: Vec<FoundIntent> = list_intents(&fixture.root).expect("scanned");
    assert_eq!(
        found.len(),
        3,
        "{:?}",
        found.iter().map(|f| &f.name).collect::<Vec<_>>()
    );
    let runs: BTreeSet<&str> = found.iter().map(|f| f.record.run_id.as_str()).collect();
    let incarnations: BTreeSet<&str> = found
        .iter()
        .map(|f| f.record.incarnation.as_str())
        .collect();
    assert_eq!(runs.len(), 2);
    assert_eq!(incarnations.len(), 2);
    let mut sorted = found.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    sorted.sort();
    assert_eq!(
        found.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
        sorted
    );
}

#[test]
fn an_absent_containers_directory_is_an_empty_namespace() {
    let tree = scratch("empty-namespace");
    let root = tree.path();
    assert!(!containers_dir(root).exists());
    assert_eq!(list_intents(root).expect("scanned"), Vec::new());
}

#[test]
fn every_container_effect_in_the_tree_goes_through_the_funnel() {
    const PRIMITIVES: &[&str] = &[
        "runtime.create(",
        "runtime.start(",
        "runtime.stop(",
        "runtime.remove(",
        "view.materialize(",
        "view.discard(",
        ".materialize(",
        ".discard(",
    ];
    const FUNNEL: &str = "src/runner/container.rs";

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut offenders = Vec::new();
    let mut scanned = 0;
    for path in walk(&root.join("src")) {
        let relative = path
            .strip_prefix(&root)
            .expect("under the manifest")
            .to_string_lossy()
            .replace('\\', "/");
        if relative == FUNNEL {
            continue;
        }
        if relative == "src/runner/container/fake.rs"
            || relative == "src/runner/container/tests.rs"
            || relative == "src/runner/container/exec/tests.rs"
        {
            continue;
        }
        let source = fs::read_to_string(&path).expect("read source");
        let production =
            crate::effects::blank_comments_and_strings(&crate::effects::production_region(&source));
        scanned += 1;
        for primitive in PRIMITIVES {
            if production.contains(primitive) {
                offenders.push(format!("{relative} names `{primitive}`"));
            }
        }
    }
    assert!(scanned > 20, "the walk found the tree: {scanned}");
    assert!(offenders.is_empty(), "{offenders:#?}");

    let funnel = fs::read_to_string(root.join(FUNNEL)).expect("the funnel");
    let production =
        crate::effects::blank_comments_and_strings(&crate::effects::production_region(&funnel));
    for primitive in [
        "runtime.create(",
        "runtime.start(",
        "runtime.stop(",
        "runtime.remove(",
    ] {
        assert!(
            production.contains(primitive),
            "the funnel does not name `{primitive}`; the census above is measuring nothing"
        );
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read src")
        .map(|entry| entry.expect("entry").path())
        .collect();
    entries.sort();
    let mut found = Vec::new();
    for path in entries {
        if path.is_dir() {
            found.extend(walk(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
    found
}

fn stated_lint_level(source: &str, lint: &str) -> Option<&'static str> {
    crate::effects::lint_levels::file_level_lint_state(source, lint)
}

fn closes_the_hole(stated: Option<&str>) -> bool {
    matches!(stated, Some("allow" | "deny" | "forbid"))
}

fn allowlist_records(path: &str, lint: &str) -> bool {
    let raw = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("effects")
            .join("allowlist.toml"),
    )
    .expect("the allowlist");
    raw.split("[[")
        .filter(|block| block.contains(&format!("path = \"{path}\"")))
        .any(|block| {
            let Some(allows) = block.split("allows = [").nth(1) else {
                return false;
            };
            let end = allows.find(']').unwrap_or(allows.len());
            allows[..end].contains(lint)
        })
}

#[test]
fn every_child_module_of_the_container_funnel_states_its_own_lint_level() {
    const GOVERNED: [&str; 3] = [
        "clippy::disallowed_methods",
        "clippy::disallowed_types",
        "clippy::disallowed_macros",
    ];
    const FUNNELS: [&str; 5] = [
        "src/runner/container.rs",
        "src/agent/proc.rs",
        "src/runner/host.rs",
        "src/rundir.rs",
        "src/workspace_manager.rs",
    ];
    const FORBIDDEN_IN_A_FUNNEL: [(&str, &str); 6] = [
        ("src/runner/container.rs", "clippy::disallowed_macros"),
        ("src/agent/proc.rs", "clippy::disallowed_macros"),
        ("src/runner/host.rs", "clippy::disallowed_methods"),
        ("src/runner/host.rs", "clippy::disallowed_macros"),
        ("src/rundir.rs", "clippy::disallowed_macros"),
        ("src/workspace_manager.rs", "clippy::disallowed_macros"),
    ];
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let mut children: Vec<PathBuf> = Vec::new();
    let mut with_children = 0_usize;
    for funnel in FUNNELS {
        let directory = root.join(funnel.strip_suffix(".rs").unwrap_or(funnel));
        if !directory.is_dir() {
            continue;
        }
        with_children += 1;
        let arm = walk(&directory);
        assert!(
            !arm.is_empty(),
            "`{funnel}` has a child directory and the walk returned no file from it, so \
             this funnel's arm of the census is measuring nothing"
        );
        children.extend(arm);
    }
    children.sort();
    assert_eq!(
        with_children,
        FUNNELS.len(),
        "only {with_children} of the {} funnels have an out-of-line child directory; the \
         census is scoped to fewer module trees than the list names",
        FUNNELS.len()
    );
    assert!(
        children.len() >= 9,
        "the walk found only {} child modules; the census is measuring nothing",
        children.len()
    );
    assert!(
        children.contains(&root.join("src/agent/proc/test_support/readiness.rs")),
        "`src/agent/proc/test_support/readiness.rs` is not in the census domain: {children:#?}"
    );
    for child in [
        "src/rundir/classify.rs",
        "src/rundir/discovery.rs",
        "src/rundir/names.rs",
        "src/rundir/ownership.rs",
        "src/rundir/retention.rs",
    ] {
        assert!(
            children.contains(&root.join(child)),
            "the RunDir funnel's child `{child}` is not in the census domain: {children:#?}"
        );
    }
    for child in [
        "src/workspace_manager/containment.rs",
        "src/workspace_manager/fixture.rs",
        "src/workspace_manager/hooks.rs",
        "src/workspace_manager/naming.rs",
        "src/workspace_manager/object.rs",
        "src/workspace_manager/parsers.rs",
        "src/workspace_manager/residue.rs",
        "src/workspace_manager/snapshot_ref.rs",
        "src/workspace_manager/tests.rs",
        "src/workspace_manager/worktree.rs",
    ] {
        assert!(
            children.contains(&root.join(child)),
            "the schema-4 workspace funnel's child `{child}` is not in the census \
             domain: {children:#?}"
        );
    }

    let mut missing = Vec::new();
    let mut unlisted = Vec::new();
    let mut cells = 0;
    for path in &children {
        let relative = path
            .strip_prefix(&root)
            .expect("under the manifest")
            .to_string_lossy()
            .replace('\\', "/");
        let source = fs::read_to_string(path).expect("read source");
        for lint in GOVERNED {
            cells += 1;
            let stated = stated_lint_level(&source, lint);
            if stated == Some("allow") && !allowlist_records(&relative, lint) {
                unlisted.push(format!(
                    "{relative} allows `{lint}` and effects/allowlist.toml does not record it"
                ));
            } else if !closes_the_hole(stated) {
                missing.push(match stated {
                    None => format!("{relative} states no file-module-level level for `{lint}`"),
                    Some(weaker) => format!(
                        "{relative} states `{weaker}` for `{lint}`, which is not a build error"
                    ),
                });
            }
        }
    }
    assert!(
        missing.is_empty(),
        "a child of a Process or Container funnel inherits its allow instead of stating a \
         level of its own, which is `PR6-LANEF-004` reopening:\n{missing:#?}"
    );
    assert!(unlisted.is_empty(), "{unlisted:#?}");
    assert_eq!(cells, children.len() * 3);

    for funnel in FUNNELS {
        let source = fs::read_to_string(root.join(funnel)).expect("a funnel module");
        for lint in GOVERNED {
            let forbidden = FORBIDDEN_IN_A_FUNNEL.contains(&(funnel, lint));
            let level = if forbidden { "forbid" } else { "allow" };
            assert_eq!(
                stated_lint_level(&source, lint),
                Some(level),
                "the funnel `{funnel}` no longer states `{level}` for `{lint}`"
            );
            assert_eq!(
                allowlist_records(funnel, lint),
                !forbidden,
                "the allowlist row of `{funnel}` disagrees with its `{level}` of `{lint}`"
            );
        }
    }

    let readiness = fs::read_to_string(root.join("src/agent/proc/test_support/readiness.rs"))
        .expect("the readiness child");
    for lint in GOVERNED {
        let level = if lint == GOVERNED[0] {
            "deny"
        } else {
            "forbid"
        };
        assert_eq!(
            stated_lint_level(&readiness, lint),
            Some(level),
            "`readiness.rs` no longer states `{level}` for `{lint}` at file scope"
        );
    }
    assert!(allowlist_records(
        "src/agent/proc/test_support/readiness.rs",
        GOVERNED[0]
    ));
    for denied in [GOVERNED[1], GOVERNED[2]] {
        assert!(
            !allowlist_records("src/agent/proc/test_support/readiness.rs", denied),
            "the readiness row records `{denied}`, which the file denies without excepting \
             any site of it"
        );
    }

    assert!(closes_the_hole(Some("deny")));
    assert!(closes_the_hole(Some("forbid")));
    assert!(closes_the_hole(Some("allow")));
    assert!(!closes_the_hole(Some("warn")));
    assert!(!closes_the_hole(Some("expect")));
    assert!(!closes_the_hole(None));

    assert_eq!(
        stated_lint_level("fn go() {}\n", GOVERNED[0]),
        None,
        "a file that states nothing must read as stating nothing"
    );
    for item_level in [
        "#[deny(clippy::disallowed_methods)]\nfn go() {}\n",
        "#[allow(clippy::disallowed_methods)]\nfn go() {}\n",
        "fn go() {\n    #[deny(clippy::disallowed_methods)]\n    let _ = ();\n}\n",
        "mod inner {\n    #![deny(clippy::disallowed_methods)]\n}\n",
    ] {
        assert_eq!(
            stated_lint_level(item_level, GOVERNED[0]),
            None,
            "an attribute below the file module read as the file's own level: {item_level:?}"
        );
    }
    assert_eq!(
        stated_lint_level(
            "fn go() {}\n#![deny(clippy::disallowed_methods)]\n",
            GOVERNED[0]
        ),
        None,
        "an inner attribute after the first item is not a file-module-level one"
    );
    assert_eq!(
        stated_lint_level("#![forbid(clippy::disallowed_methods)]\n", GOVERNED[0]),
        Some("forbid")
    );
    assert_eq!(
        stated_lint_level("#![warn(clippy::disallowed_methods)]\n", GOVERNED[0]),
        Some("warn")
    );
    assert_eq!(
        stated_lint_level("#![deny(disallowed_methods)]\n", GOVERNED[0]),
        Some("deny")
    );
    assert_eq!(
        stated_lint_level(
            "//! docs\n#![allow(clippy::too_many_arguments)]\n#![deny(clippy::disallowed_types)]\n",
            GOVERNED[1]
        ),
        Some("deny")
    );
    assert_eq!(
        stated_lint_level("#![allowance(clippy::disallowed_methods)]\n", GOVERNED[0]),
        None,
        "a longer attribute name that merely starts with a level is not that level"
    );
    for (fixture, lint, expected) in [
        (
            "#![deny(clippy::disallowed_methods)]\n",
            GOVERNED[0],
            Some("deny"),
        ),
        (
            "#![forbid(clippy::disallowed_types)]\n",
            GOVERNED[1],
            Some("forbid"),
        ),
        (
            "//! docs\n#![allow(clippy::disallowed_methods)]\n#![deny(clippy::disallowed_macros)]\n",
            GOVERNED[2],
            Some("deny"),
        ),
        (
            "#[deny(clippy::disallowed_methods)]\nfn go() {}\n",
            GOVERNED[0],
            None,
        ),
        (
            "fn go() {}\n#![deny(clippy::disallowed_methods)]\n",
            GOVERNED[0],
            None,
        ),
    ] {
        assert_eq!(stated_lint_level(fixture, lint), expected, "{fixture:?}");
        assert_eq!(
            stated_lint_level(&fixture.replace('\n', "\r\n"), lint),
            expected,
            "CRLF changed the answer for {fixture:?}"
        );
    }
    for path in [
        "src/agent/proc/test_support/readiness.rs",
        "src/runner/container/env.rs",
    ] {
        let text = fs::read_to_string(root.join(path)).expect("a funnel child");
        for lint in GOVERNED {
            assert_eq!(
                stated_lint_level(&text, lint),
                stated_lint_level(&text.replace('\n', "\r\n"), lint),
                "{path} reads differently under CRLF for `{lint}`"
            );
        }
    }
    assert_eq!(
        stated_lint_level(
            "//! #![allow(clippy::disallowed_methods)]\nfn go() {}\n",
            GOVERNED[0]
        ),
        None,
        "a level quoted in a doc comment is not a level"
    );
    assert_eq!(
        stated_lint_level(
            "const P: &str = \"#![allow(clippy::disallowed_methods)]\";\n",
            GOVERNED[0]
        ),
        None,
        "a level quoted in a string literal is not a level"
    );
    assert_eq!(
        stated_lint_level("#![deny(clippy::disallowed_methods)]\n", GOVERNED[0]),
        Some("deny")
    );
    assert_eq!(
        stated_lint_level("#![allow(clippy::disallowed_methods)]\n", GOVERNED[0]),
        Some("allow")
    );
    assert!(!allowlist_records(
        "src/runner/container/env.rs",
        GOVERNED[0]
    ));
    assert!(allowlist_records(
        "src/runner/container/tests.rs",
        GOVERNED[0]
    ));
    assert!(!allowlist_records(
        "src/runner/container/tests.rs",
        GOVERNED[1]
    ));
    assert!(!allowlist_records(
        "src/agent/proc/test_support/readiness/nowhere.rs",
        GOVERNED[0]
    ));
}

fn collapsed_prose(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line
            .strip_prefix("//!")
            .or_else(|| line.strip_prefix("///"))
            .or_else(|| line.strip_prefix("//"))
            .unwrap_or(line);
        let line = line.strip_suffix('\\').unwrap_or(line);
        for wordish in line.split_whitespace() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(wordish);
        }
    }
    out
}

// These socket constructors take no receiver, so only `Type::func(` is a call of them.
const SOCKET_CONSTRUCTORS: &[&str] = &[
    "std::os::unix::net::UnixListener::bind",
    "std::os::unix::net::UnixListener::bind_addr",
    "std::os::unix::net::UnixStream::connect",
    "std::os::unix::net::UnixStream::connect_addr",
    "std::os::unix::net::UnixStream::pair",
    "std::os::unix::net::UnixDatagram::bind",
    "std::os::unix::net::UnixDatagram::bind_addr",
    "std::os::unix::net::UnixDatagram::unbound",
    "std::os::unix::net::UnixDatagram::pair",
    "std::net::TcpListener::bind",
    "std::net::TcpStream::connect",
    "std::net::TcpStream::connect_timeout",
    "std::net::UdpSocket::bind",
];

// `Pipes` is a module, so its functions take no receiver.
const NAMED_PIPES: &str = "windows_sys::Win32::System::Pipes::";
// Under these paths only, `Type::func(` inside a longer name is not a call.
const WHOLE_NAME_PATHS: &[&str] = &["std::net::", "std::os::unix::net::", NAMED_PIPES];

fn denied_call_needles() -> Vec<(String, Vec<String>)> {
    let denylist = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(crate::effects::CLIPPY_TOML),
    )
    .expect("clippy.toml");
    let table = denylist
        .split("disallowed-methods = [")
        .nth(1)
        .expect("the disallowed-methods table")
        .split("\n]")
        .next()
        .expect("the table ends");
    let mut needles = Vec::new();
    for line in table.lines() {
        let Some(rest) = line.split("path = \"").nth(1) else {
            continue;
        };
        let Some(path) = rest.split('"').next() else {
            continue;
        };
        let segments: Vec<&str> = path.split("::").collect();
        let Some(last) = segments.last() else {
            continue;
        };
        let mut forms = Vec::new();
        if let Some(penult) = segments.len().checked_sub(2).map(|at| segments[at]) {
            forms.push(format!("{penult}::{last}("));
            if penult.starts_with(char::is_uppercase)
                && !SOCKET_CONSTRUCTORS.contains(&path)
                && !path.starts_with(NAMED_PIPES)
            {
                forms.push(format!(".{last}("));
            }
        } else {
            forms.push(format!("{last}("));
        }
        needles.push((path.to_owned(), forms));
    }
    assert!(
        needles.len() > 72,
        "only {} denied methods were read out of clippy.toml",
        needles.len()
    );
    let parsed: toml::Value = toml::from_str(&denylist).expect("the denylist parses");
    let rows = parsed
        .get("disallowed-methods")
        .and_then(toml::Value::as_array)
        .expect("the disallowed-methods rows");
    assert_eq!(
        needles.len(),
        rows.len(),
        "each `disallowed-methods` row must be written `path = \"`, or this census skips it"
    );
    needles
}

fn denied_calls_in(source: &str) -> BTreeMap<String, usize> {
    let code = crate::effects::blank_comments_and_strings(source);
    let mut found = BTreeMap::new();
    let inside_a_name = |at: usize| {
        code.get(..at)
            .and_then(|before| before.chars().next_back())
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    };
    for (path, forms) in denied_call_needles() {
        let whole_name = WHOLE_NAME_PATHS
            .iter()
            .any(|prefix| path.starts_with(prefix));
        let counted =
            |form: &str, at: usize| !whole_name || form.starts_with('.') || !inside_a_name(at);
        let count: usize = forms
            .iter()
            .map(|form| {
                code.match_indices(form)
                    .filter(|(at, _)| counted(form, *at))
                    .count()
            })
            .sum();
        if count > 0 {
            found.insert(path, count);
        }
    }
    found
}

#[test]
fn the_readiness_allowance_names_the_paths_it_is_written_against() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let readiness = root.join("src/agent/proc/test_support/readiness.rs");
    let source = fs::read_to_string(&readiness).expect("the readiness module");

    let expected: BTreeMap<String, usize> = [
        ("std::fs::File::create_new", 1),
        ("std::io::Write::write_all", 1),
        ("std::io::Write::flush", 1),
        ("std::fs::rename", 1),
        ("std::fs::remove_file", 2),
    ]
    .into_iter()
    .map(|(path, count)| ((*path).to_owned(), count))
    .collect();

    let found = denied_calls_in(&source);
    assert_eq!(
        found, expected,
        "the denied primitives readiness.rs reaches are not the ones its allowlist row is \
         written against"
    );
    assert_eq!(found.len(), 5, "five distinct denied paths");
    assert_eq!(
        found.values().sum::<usize>(),
        6,
        "six sites across those five paths"
    );

    assert_eq!(
        denied_calls_in(&source.replace('\n', "\r\n")),
        found,
        "the denied-call census answers differently under CRLF"
    );

    let allowlist = fs::read_to_string(root.join("effects/allowlist.toml")).expect("the allowlist");
    let row = allowlist
        .split("[[")
        .find(|block| block.contains("path = \"src/agent/proc/test_support/readiness.rs\""))
        .expect("the readiness row");
    let readiness_source =
        fs::read_to_string(root.join("src/agent/proc/test_support/readiness.rs"))
            .expect("the readiness module");
    for (record, text, phrase) in [
        (
            "effects/allowlist.toml",
            row,
            "FIVE DISTINCT DENIED PATHS ACROSS SIX SITES",
        ),
        (
            "src/agent/proc/test_support/readiness.rs",
            readiness_source.as_str(),
            "five distinct denied paths across six sites",
        ),
    ] {
        for spelling in [text.to_owned(), text.replace('\n', "\r\n")] {
            assert!(
                collapsed_prose(&spelling).contains(phrase),
                "{record} no longer states `{phrase}`"
            );
        }
    }

    let collapsed_row = collapsed_prose(row);
    for path in expected.keys() {
        assert!(
            collapsed_row.contains(path.as_str()),
            "the readiness allowlist row does not name `{path}`"
        );
    }
}

#[test]
fn socket_constructors_are_counted_by_their_type_path_only() {
    let socket_rows: BTreeSet<String> = denied_call_needles()
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| path.starts_with("std::net::") || path.starts_with("std::os::unix::net::"))
        .collect();
    let classified: BTreeSet<String> = SOCKET_CONSTRUCTORS
        .iter()
        .copied()
        .chain(["std::net::ToSocketAddrs::to_socket_addrs"])
        .map(str::to_owned)
        .collect();
    assert_eq!(
        socket_rows, classified,
        "a socket method row must be classified here: a constructor in `SOCKET_CONSTRUCTORS`, \
         a method with a receiver beside `to_socket_addrs`"
    );
    for path in SOCKET_CONSTRUCTORS {
        let mut segments = path.rsplit("::");
        let func = segments.next().expect("a function segment");
        let ty = segments.next().expect("a type segment");
        assert_eq!(
            denied_calls_in(&format!("{ty}::{func}();")).get(*path),
            Some(&1),
            "`{path}` is counted once, through `{ty}::{func}(`"
        );
        assert_eq!(
            denied_calls_in(&format!("x.{func}();")).get(*path),
            None,
            "`{path}` takes no receiver, so `.{func}(` is not a call of it"
        );
    }
    assert_eq!(
        denied_calls_in("x.to_socket_addrs();").get("std::net::ToSocketAddrs::to_socket_addrs"),
        Some(&1),
        "`to_socket_addrs` takes a receiver, so `.to_socket_addrs(` is still a call of it"
    );
    assert_eq!(
        denied_calls_in("x.create();").get("std::fs::File::create"),
        Some(&1),
        "`std::fs::File::create` is not a socket constructor, so it keeps its receiver form"
    );
    assert_eq!(
        denied_calls_in("MockUnixStream::pair();").get("std::os::unix::net::UnixStream::pair"),
        None,
        "`MockUnixStream` is another type, so its `pair` is not a socket call"
    );
    assert_eq!(
        denied_calls_in("MockFile::create();").get("std::fs::File::create"),
        Some(&1),
        "only socket and named-pipe rows need the whole type name"
    );
}

#[test]
fn every_docker_gated_test_is_named_and_present() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut sources = String::new();
    for path in walk(&root.join("src").join("runner")) {
        sources.push_str(&fs::read_to_string(&path).expect("read source"));
    }
    assert!(!DOCKER_GATED_TESTS.is_empty());
    for name in DOCKER_GATED_TESTS {
        assert!(
            sources.contains(&format!("fn {name}(")),
            "`{name}` is in DOCKER_GATED_TESTS and is not a test in src/runner/**"
        );
    }
    let mut called: BTreeSet<String> = BTreeSet::new();
    let stripped = crate::effects::blank_comments(&sources);
    let opener = "docker_gate(";
    let mut rest = stripped.as_str();
    while let Some(index) = rest.find(opener) {
        rest = &rest[index + opener.len()..];
        let Some(open) = rest.find('"') else { break };
        let Some(end) = rest[open + 1..].find('"') else {
            break;
        };
        let name = &rest[open + 1..open + 1 + end];
        if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            called.insert(name.to_owned());
        }
        rest = &rest[open + 1 + end..];
    }
    let listed: BTreeSet<String> = DOCKER_GATED_TESTS.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(
        called, listed,
        "the set of tests that call the Docker gate and the set the list counts disagree"
    );
}

const PREFERRED_IMAGES: &[&str] = &["alpine:3.20", "busybox:latest", "debian:stable-slim"];

fn gated_image(docker: &dyn ContainerRuntime) -> Result<(String, ImageInspection), String> {
    for reference in PREFERRED_IMAGES {
        if let Ok(Some(found)) = docker.image_by_reference(reference) {
            return Ok(((*reference).to_owned(), found));
        }
    }
    Err(format!(
        "the container runtime holds none of {PREFERRED_IMAGES:?} and these tests          never pull (non_goals[1])"
    ))
}

#[test]
fn real_docker_reports_an_image_id_and_a_digest_for_a_reference_it_holds() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_reports_an_image_id_and_a_digest_for_a_reference_it_holds",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (reference, found) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };
    assert!(found.id.starts_with("sha256:"), "{}", found.id);
    assert!(
        found.references.contains(&reference),
        "{:?}",
        found.references
    );
    let by_id = docker
        .image_by_id(&found.id)
        .expect("reachable")
        .expect("present");
    assert_eq!(by_id.id, found.id);
    assert_eq!(by_id.digest, found.digest);
    assert_eq!(
        docker
            .image_by_id(&found.id[..found.id.len() - 8])
            .expect("reachable"),
        None,
        "an id prefix resolves in docker and is not the recorded id"
    );
    assert!(trace.ops().contains(&RuntimeOp::InspectImageByReference));
}

#[test]
fn real_docker_refuses_a_reference_it_does_not_hold_without_pulling() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_refuses_a_reference_it_does_not_hold_without_pulling",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let absent = "ghcr.io/upstroke-does-not-exist/nothing:v0";
    assert_eq!(
        docker.image_by_reference(absent).expect("reachable"),
        None,
        "an absent reference is absence, not a pull"
    );
    assert_eq!(
        docker
            .image_by_id("sha256:0000000000000000000000000000000000000000000000000000000000000000")
            .expect("reachable"),
        None
    );
    assert!(
        !docker
            .volume_present("upstroke-volume-that-does-not-exist")
            .expect("reachable")
    );
}

const TERMINATION_BUDGET: Duration = Duration::from_secs(30);

const TERMINATION_PAUSE: Duration = Duration::from_millis(25);

#[derive(Debug)]
struct StillRunningPastBudget {
    name: String,
    budget: Duration,
    pause: Duration,
    waited: Duration,
    observations: u32,
}

impl std::fmt::Display for StillRunningPastBudget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "`{}` is still running after {} observations over {:?}, the whole {:?} budget with \
             {:?} between observations",
            self.name, self.observations, self.waited, self.budget, self.pause
        )
    }
}

fn wait_until_terminated_within(
    docker: &dyn ContainerRuntime,
    name: &str,
    budget: Duration,
    pause: Duration,
) -> Result<Liveness, StillRunningPastBudget> {
    let started = Instant::now();
    let mut observations = 0_u32;
    loop {
        observations += 1;
        let state = docker
            .observe(name, QuestionBound::Runtime)
            .expect("reachable");
        if state.is_terminated() {
            return Ok(state);
        }
        let waited = started.elapsed();
        if waited >= budget {
            return Err(StillRunningPastBudget {
                name: name.to_owned(),
                budget,
                pause,
                waited,
                observations,
            });
        }
        std::thread::sleep(pause);
    }
}

fn wait_until_terminated(docker: &dyn ContainerRuntime, name: &str) -> Liveness {
    match wait_until_terminated_within(docker, name, TERMINATION_BUDGET, TERMINATION_PAUSE) {
        Ok(state) => state,
        Err(past_budget) => panic!("{past_budget}"),
    }
}

fn observations_of(runtime: &FakeRuntime) -> usize {
    runtime
        .calls()
        .into_iter()
        .filter(|op| *op == RuntimeOp::Observe)
        .count()
}

struct Scripted<'a, F>(&'a FakeRuntime, F);

impl<F: Fn(Liveness) -> Liveness + Send + Sync> ContainerRuntime for Scripted<'_, F> {
    fn probe(&self) -> Result<(), RuntimeError> {
        self.0.probe()
    }
    fn image_by_reference(&self, reference: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.0.image_by_reference(reference)
    }
    fn image_by_id(&self, id: &str) -> Result<Option<ImageInspection>, RuntimeError> {
        self.0.image_by_id(id)
    }
    fn volume_present(&self, name: &str) -> Result<bool, RuntimeError> {
        self.0.volume_present(name)
    }
    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<Vec<super::runtime::DiscoveredContainer>, RuntimeError> {
        self.0.containers_with_label(key, value)
    }
    fn observe(&self, name: &str, bound: QuestionBound<'_>) -> Result<Liveness, RuntimeError> {
        self.0.observe(name, bound).map(&self.1)
    }
    fn collect(&self, name: &str) -> Result<ContainerExecution, RuntimeError> {
        self.0.collect(name)
    }
    fn create(
        &self,
        covered: CoveredCreate<'_>,
    ) -> Result<super::runtime::CreatedContainer, RuntimeError> {
        self.0.create(covered)
    }
    fn start(&self, covered: CoveredStart<'_>) -> Result<(), RuntimeError> {
        self.0.start(covered)
    }
    fn stop(&self, name: &str, mode: StopMode) -> Result<Settled, RuntimeError> {
        self.0.stop(name, mode)
    }
    fn remove(&self, name: &str) -> Result<Settled, RuntimeError> {
        self.0.remove(name)
    }
}

fn a_running_container(name: &str) -> FakeRuntime {
    let runtime = FakeRuntime::new(ContainerTrace::recording());
    runtime.add_image(IMAGE_ID, None);
    runtime.seed_container(name, BTreeMap::new(), IMAGE_ID, IMAGE_ID, Liveness::Running);
    runtime
}

#[test]
fn a_container_that_exits_after_a_delay_is_waited_for_by_the_clock_and_not_by_a_count() {
    const NAME: &str = "upstroke-exits-later";
    let runtime = a_running_container(NAME);
    let delay = Duration::from_millis(250);
    let bound = Duration::from_secs(10);
    let (observed_running, running_was_observed) = std::sync::mpsc::sync_channel::<Instant>(1);
    let first_observation = std::sync::OnceLock::new();
    let container = Scripted(&runtime, |state| {
        let now = Instant::now();
        if first_observation.set((now, state)).is_ok() {
            observed_running
                .send(now)
                .expect("the exit publisher holds its end of the channel until it has heard this");
        }
        state
    });
    let (state, returned) = std::thread::scope(|scope| {
        let runtime = &runtime;
        let exiting = scope.spawn(move || {
            running_was_observed.recv_timeout(bound).expect(
                "the wait made no first observation, so there was no running container to exit",
            );
            std::thread::sleep(delay);
            runtime.set_container_state(NAME, Liveness::Exited);
        });
        let state = wait_until_terminated_within(&container, NAME, bound, Duration::from_millis(5))
            .unwrap_or_else(|past_budget| panic!("{past_budget}"));
        let returned = Instant::now();
        exiting.join().expect("the exit publisher panicked");
        (state, returned)
    });
    assert_eq!(state, Liveness::Exited);
    let (first_at, first_state) = first_observation
        .get()
        .copied()
        .expect("the wait returned without observing the container at all");
    assert_eq!(
        first_state,
        Liveness::Running,
        "the first observation has to find the container running: its exit is published only \
         after that observation has been made"
    );
    let waited = returned.duration_since(first_at);
    assert!(
        waited >= delay,
        "the wait returned {state:?} {waited:?} after first observing the container running, \
         before the exit it was to observe was published at {delay:?}"
    );
    let observations = observations_of(&runtime);
    assert!(
        observations >= 2,
        "{observations} observation(s): the container was observed running and then never \
         observed again, yet the wait returned {state:?}"
    );
}

#[test]
fn a_container_that_never_exits_fails_the_wait_at_its_budget_and_the_message_says_how_long() {
    const NAME: &str = "upstroke-never-exits";
    let runtime = a_running_container(NAME);
    let (answered, answers) = std::sync::mpsc::channel::<Instant>();
    let never = Scripted(&runtime, |_| {
        answered
            .send(Instant::now())
            .expect("the test holds the receiving end until the wait has returned");
        Liveness::Running
    });
    let budget = Duration::from_millis(500);
    let pause = Duration::from_millis(20);
    let started = Instant::now();
    let past_budget = wait_until_terminated_within(&never, NAME, budget, pause)
        .expect_err("a container that never exits cannot be observed terminated");
    let waited = started.elapsed();
    let answered_at: Vec<Instant> = answers.try_iter().collect();
    assert!(
        waited >= budget,
        "the wait gave up after {waited:?}, inside its {budget:?} budget"
    );
    assert!(
        past_budget.waited >= budget && past_budget.waited <= waited,
        "the report says it waited {:?}; the caller measured {waited:?} against {budget:?}",
        past_budget.waited
    );
    let observations = observations_of(&runtime);
    assert_eq!(
        usize::try_from(past_budget.observations).expect("a small count"),
        observations,
        "the report counts every observation made, and only those"
    );
    assert_eq!(
        answered_at.len(),
        observations,
        "every observation the fake counted was one the script answered"
    );
    for (earlier, later) in answered_at.iter().zip(answered_at.iter().skip(1)) {
        let gap = later.duration_since(*earlier);
        assert!(
            gap >= pause,
            "two observations {gap:?} apart, closer than the {pause:?} pause between observations"
        );
    }
    let most = budget.as_nanos().div_ceil(pause.as_nanos()) + 1;
    assert!(
        u128::try_from(observations).expect("a small count") <= most,
        "{observations} observations over {waited:?}: at most {most} fit a {budget:?} budget with \
         {pause:?} between them, so the wait went on observing after the budget was spent"
    );
    let message = past_budget.to_string();
    for needle in [
        NAME.to_owned(),
        format!("{observations} observations"),
        format!("{budget:?}"),
        format!("{:?}", past_budget.waited),
    ] {
        assert!(
            message.contains(&needle),
            "{message:?} does not say {needle:?}"
        );
    }
}

#[test]
fn a_terminal_first_observation_is_returned_at_once_without_a_pause_or_a_budget() {
    const NAME: &str = "upstroke-already-terminated";
    for terminal in [Liveness::Exited, Liveness::Gone] {
        let runtime = a_running_container(NAME);
        let terminated = Scripted(&runtime, |_| terminal);
        let pause = Duration::from_secs(60);
        let started = Instant::now();
        let state = wait_until_terminated_within(&terminated, NAME, Duration::ZERO, pause)
            .unwrap_or_else(|past_budget| {
                panic!("a terminal observation is the answer whatever the budget: {past_budget}")
            });
        let waited = started.elapsed();
        assert_eq!(
            state, terminal,
            "the terminal state observed is the one returned"
        );
        assert_eq!(
            observations_of(&runtime),
            1,
            "the container was observed again after it was observed {terminal:?}"
        );
        assert!(
            waited < pause,
            "the wait returned {terminal:?} only after {waited:?}: it paused after the terminal \
             observation instead of returning"
        );
    }
}

#[test]
fn a_first_observation_that_outlasts_the_budget_is_the_only_one_and_is_reported_in_full() {
    const NAME: &str = "upstroke-slow-daemon";
    let runtime = a_running_container(NAME);
    let round_trip = Duration::from_millis(100);
    let slow = Scripted(&runtime, |state| {
        std::thread::sleep(round_trip);
        state
    });
    let budget = Duration::from_millis(20);
    let started = Instant::now();
    let past_budget = wait_until_terminated_within(&slow, NAME, budget, Duration::from_millis(5))
        .expect_err(
            "the container is running once the observation completes, and the budget is spent",
        );
    let waited = started.elapsed();
    assert_eq!(
        observations_of(&runtime),
        1,
        "the observation that outlasted the budget is the last: the budget is checked once it \
         completes, and nothing is asked again"
    );
    assert_eq!(past_budget.observations, 1);
    assert!(
        past_budget.waited >= round_trip && past_budget.waited <= waited,
        "the report says {:?} against a {budget:?} budget; the one observation alone took \
         {round_trip:?} and the caller measured {waited:?}",
        past_budget.waited
    );
}

#[test]
fn a_terminal_observation_that_completes_past_the_budget_is_still_accepted() {
    const NAME: &str = "upstroke-slow-exit";
    let runtime = a_running_container(NAME);
    let round_trip = Duration::from_millis(100);
    let slow_exit = Scripted(&runtime, |_| {
        std::thread::sleep(round_trip);
        Liveness::Exited
    });
    let budget = Duration::from_millis(20);
    let started = Instant::now();
    let state = wait_until_terminated_within(&slow_exit, NAME, budget, Duration::from_millis(5))
        .unwrap_or_else(|past_budget| {
            panic!(
                "a terminal observation is the answer whenever it completes; the budget is \
                 consulted only after a running one: {past_budget}"
            )
        });
    let waited = started.elapsed();
    assert_eq!(state, Liveness::Exited);
    assert_eq!(observations_of(&runtime), 1);
    assert!(
        waited >= round_trip,
        "the wait returned after {waited:?}, before the observation could have completed at \
         {round_trip:?}"
    );
}

#[test]
fn real_docker_creates_from_an_id_reports_it_and_reclaims_idempotently() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_creates_from_an_id_reports_it_and_reclaims_idempotently",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let tree = scratch("real-docker");
    let root = tree.path().to_path_buf();
    let invocation = shell_probe();
    let record = intent_for(RUN_A, INCARNATION_1, &invocation);
    let name = name_for(RUN_A, INCARNATION_1, &invocation);
    let view = DisposableDirView::new(trace.clone());
    let view_path = root.join("views").join(name.as_str());
    let plan = LaunchPlan {
        private_root: root.clone(),
        name: name.clone(),
        invocation: invocation.clone(),
        intent: record.clone(),
        spec: CreateSpec {
            name: name.as_str().to_owned(),
            image_id: image.id.clone(),
            labels: record.labels(&root),
            mounts: vec![Mount::Path {
                source: view_path.clone(),
                target: "/upstroke/gitview".to_owned(),
                read_only: false,
            }],
            env: Vec::new(),
            command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
            workdir: None,
            read_only_root: true,
            user: None,
            open_stdin: false,
        },
        view: GitViewRequest {
            path: view_path.clone(),
            workspace: root.clone(),
            head: None,
        },
    };

    let mut hooks = RecordingHooks::new(trace.clone());
    let launched: Launched = match launch(&mut hooks, docker.as_ref(), &view, &plan) {
        Ok(launched) => launched,
        Err(error) => {
            let _ = reclaim(
                &mut hooks,
                docker.as_ref(),
                &view,
                &root,
                &name,
                Some(&plan.view.path),
            );
            panic!("the real runtime refused the launch: {error}");
        }
    };
    assert_eq!(launched.reported_image_id, image.id);
    assert!(launched.intent_path.exists());

    let discovered = docker
        .containers_with_label(LABEL_PRIVATE_ROOT, &private_root_label(&root))
        .expect("reachable");
    assert_eq!(discovered.len(), 1, "{discovered:?}");
    for label in LABELS {
        assert!(
            discovered[0].labels.contains_key(*label),
            "the real container is missing `{label}`"
        );
    }

    for round in 0..2 {
        reclaim(
            &mut hooks,
            docker.as_ref(),
            &view,
            &root,
            &name,
            Some(&launched.view_path),
        )
        .unwrap_or_else(|error| panic!("round {round} refused: {error}"));
    }
    assert!(!launched.intent_path.exists());
    assert!(!launched.view_path.exists());
    assert_eq!(
        docker
            .containers_with_label(LABEL_PRIVATE_ROOT, &private_root_label(&root))
            .expect("reachable")
            .len(),
        0
    );
}

#[test]
fn real_docker_kill_on_an_already_exited_container_is_tolerated() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_kill_on_an_already_exited_container_is_tolerated",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-f1-already-exited";
    let spec = CreateSpec {
        name: name.to_owned(),
        image_id: image.id.clone(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let _ = docker.remove(name);
    docker
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    docker
        .start(CoveredStart::without_a_reaper(name))
        .expect("started");
    assert!(
        wait_until_terminated(docker.as_ref(), name).is_terminated(),
        "the fixture container has to actually be exited"
    );

    let raw = docker
        .raw(RuntimeOp::Stop, name, &["kill", name])
        .expect_err("a kill of an exited container fails");
    let RuntimeError::Failed { detail, .. } = &raw else {
        panic!("the daemon was reached and answered a failure, not: {raw}");
    };
    assert!(
        detail.contains("is not running"),
        "the daemon's already-stopped wording moved, and the transcribed table in \
         this file no longer matches it: {detail}"
    );
    assert_eq!(
        super::stop_answer(name, detail),
        Some(Settled::ProcessGone),
        "the tolerance does not recognise the daemon's own answer: {detail}"
    );

    docker
        .stop(name, StopMode::Kill)
        .expect("a reclaimer arriving second converges on an already-stopped container");

    docker.remove(name).expect("removed");
    assert_eq!(
        docker
            .observe(name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Gone
    );
}

#[test]
fn real_docker_returns_both_streams_of_a_container_separately() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_returns_both_streams_of_a_container_separately",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-f1-two-streams";
    let spec = CreateSpec {
        name: name.to_owned(),
        image_id: image.id.clone(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec![
            "/bin/sh".to_owned(),
            "-c".to_owned(),
            "echo ON-STDOUT; echo ON-STDERR 1>&2; exit 3".to_owned(),
        ],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    let _ = docker.remove(name);
    docker
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("created");
    docker
        .start(CoveredStart::without_a_reaper(name))
        .expect("started");
    wait_until_terminated(docker.as_ref(), name);

    let collected = docker.collect(name).expect("collected");
    let stdout = String::from_utf8_lossy(&collected.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&collected.stderr).into_owned();
    docker.remove(name).expect("removed");

    assert_eq!(
        collected.exit_code,
        Some(3),
        "the exit status comes back too, and is not the CLI's own"
    );
    assert!(stdout.contains("ON-STDOUT"), "stdout was {stdout:?}");
    assert!(
        stderr.contains("ON-STDERR"),
        "the container's stderr was discarded; a failing gate's diagnostic is its \
         stderr and becomes retry feedback: stderr was {stderr:?}"
    );
    assert!(
        !stdout.contains("ON-STDERR"),
        "the two streams were merged into stdout: {stdout:?}"
    );
    assert!(
        !stderr.contains("ON-STDOUT"),
        "the two streams were merged into stderr: {stderr:?}"
    );
}

#[test]
fn real_docker_removing_a_container_reclaims_its_anonymous_volumes() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_removing_a_container_reclaims_its_anonymous_volumes",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-f1-anonymous-volume";
    let named = "upstroke-f1-operator-owned";
    let _ = docker.remove(name);
    let _ = docker.raw(
        RuntimeOp::InspectVolume,
        named,
        &["volume", "create", named],
    );
    assert!(
        docker.volume_present(named).expect("reachable"),
        "the operator-owned control volume was not created"
    );

    docker
        .raw(
            RuntimeOp::Create,
            name,
            &[
                "create",
                "--name",
                name,
                "--volume",
                "/upstroke-anonymous",
                "--volume",
                &format!("{named}:/upstroke-named"),
                &image.id,
                "/bin/sh",
                "-c",
                "exit 0",
            ],
        )
        .expect("created");

    let anonymous = docker
        .raw(
            RuntimeOp::Observe,
            name,
            &[
                "container",
                "inspect",
                name,
                "--format",
                "{{range .Mounts}}{{if not .Name}}{{else}}{{.Name}}\n{{end}}{{end}}",
            ],
        )
        .expect("reachable")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && *line != named)
        .map(str::to_owned)
        .next()
        .expect("the container carries an anonymous volume");
    assert!(
        docker.volume_present(&anonymous).expect("reachable"),
        "the fixture did not create an anonymous volume, so the assertion below \
         would hold vacuously"
    );

    docker.remove(name).expect("removed");

    let leaked = docker.volume_present(&anonymous).expect("reachable");
    let operators_survived = docker.volume_present(named).expect("reachable");
    let _ = docker.raw(
        RuntimeOp::InspectVolume,
        &anonymous,
        &["volume", "rm", &anonymous],
    );
    let _ = docker.raw(RuntimeOp::InspectVolume, named, &["volume", "rm", named]);

    assert!(
        !leaked,
        "`docker rm` left the container's anonymous volume `{anonymous}` behind; \
         nothing else can ever refer to it and no resource row accounts for it"
    );
    assert!(
        operators_survived,
        "the removal took the OPERATOR's named volume with it — R20 is \
         `operator_owned` and `persistent_output` in all five at_run_end outcomes"
    );
}

#[test]
fn the_ps_format_asks_for_exactly_the_labels_the_parser_names() {
    let mut asked = Vec::new();
    let mut rest = PS_FORMAT;
    while let Some(at) = rest.find("{{.Label \"") {
        rest = &rest[at + "{{.Label \"".len()..];
        let end = rest.find('"').expect("an unterminated .Label placeholder");
        asked.push(&rest[..end]);
        rest = &rest[end..];
    }
    assert_eq!(
        asked,
        PS_LABELS.to_vec(),
        "the format string and PS_LABELS disagree about which label is which field"
    );
    assert_eq!(
        asked.iter().collect::<BTreeSet<_>>().len(),
        LABELS.len(),
        "the census asks for all five labels the intent writes, each once"
    );
    assert_eq!(
        asked.iter().copied().collect::<BTreeSet<_>>(),
        LABELS.iter().copied().collect::<BTreeSet<_>>()
    );
    assert!(PS_FORMAT.starts_with("{{.Names}}"));
    assert_eq!(
        PS_FORMAT.matches(PS_FIELD_SEPARATOR).count(),
        PS_LABELS.len(),
        "one separator between each of the {} fields",
        PS_LABELS.len() + 1
    );
    assert!(
        !PS_FORMAT.contains("{{.Labels}}"),
        "`{{{{.Labels}}}}` renders every label as an unescaped comma-joined string and a label \
         value may contain commas; asking for it is `PR6-RECOV-002`"
    );
}

#[test]
fn a_label_value_carrying_a_comma_or_an_equals_is_read_whole() {
    let sep = PS_FIELD_SEPARATOR;
    let values = [
        "/repo/.upstroke/runs/B",
        "/repo/a%2Cb/.upstroke/runs/B",
        "/repo/a,b/.upstroke/runs/B",
        "/repo/a=b/.upstroke/runs/B",
        "/repo/a,upstroke.run=IMPOSTOR/.upstroke/runs/B",
    ];
    assert_eq!(
        values.iter().collect::<BTreeSet<_>>().len(),
        values.len(),
        "five distinct run directories"
    );
    for value in values {
        let line = format!(
            "upstroke-k-r-i-h{sep}/srv/private{sep}RUNB{sep}{value}{sep}INC2{sep}p.shell.o0"
        );
        let found = parse_ps_output(&line).expect("one container");
        assert_eq!(found.len(), 1, "`{value}`");
        assert_eq!(found[0].name, "upstroke-k-r-i-h", "`{value}`");
        assert_eq!(
            found[0].label(LABEL_RUN_DIR),
            Some(value),
            "`{value}`: the run directory was truncated, and arm (ii) probes a shorter path"
        );
        assert_eq!(found[0].label(LABEL_RUN), Some("RUNB"), "`{value}`");
        assert_eq!(found[0].label(LABEL_INCARNATION), Some("INC2"), "`{value}`");
        assert_eq!(
            found[0].label(LABEL_PRIVATE_ROOT),
            Some("/srv/private"),
            "`{value}`"
        );
        assert_eq!(
            found[0].label(LABEL_INVOCATION),
            Some("p.shell.o0"),
            "`{value}`"
        );
    }
}

#[test]
fn a_ps_line_whose_fields_do_not_line_up_is_refused() {
    let sep = PS_FIELD_SEPARATOR;
    let good = format!("c{sep}/srv/private{sep}RUNB{sep}/repo/runs/B{sep}INC2{sep}p.shell.o0");
    assert_eq!(parse_ps_output(&good).expect("well formed").len(), 1);

    for (what, line) in [
        (
            "a value carrying the field separator",
            format!("{good}{sep}extra"),
        ),
        ("a short line", format!("c{sep}/srv/private{sep}RUNB")),
        (
            "a value carrying a newline, which splits one container across two lines",
            good.replace("/repo/runs/B", "/repo/runs\nB"),
        ),
    ] {
        let error = parse_ps_output(&line).expect_err(what);
        assert!(
            !error.is_unreachable(),
            "{what}: the daemon answered, so this is not unreachability: {error}"
        );
        assert_eq!(error.operation(), RuntimeOp::ListByLabel, "{what}");
    }

    let empty = format!("c{sep}/srv/private{sep}RUNB{sep}{sep}INC2{sep}p.shell.o0");
    let found = parse_ps_output(&empty).expect("well formed");
    assert_eq!(found[0].label(LABEL_RUN_DIR), None);
    assert!(parse_ps_output("\n   \n").expect("blank").is_empty());
}

const UNREACHABLE_STDERR: &[(&str, &str)] = &[
    (
        "sudo -u nobody docker ps",
        "permission denied while trying to connect to the docker API at unix:///var/run/docker.sock",
    ),
    (
        "DOCKER_HOST=unix:///nonexistent/docker.sock docker ps",
        "failed to connect to the docker API at unix:///nonexistent/docker.sock; check if the \
         path is correct and if the daemon is running: dial unix /nonexistent/docker.sock: \
         connect: no such file or directory",
    ),
    (
        "DOCKER_HOST=tcp://127.0.0.1:1 docker ps",
        "Cannot connect to the Docker daemon at tcp://127.0.0.1:1. Is the docker daemon running?",
    ),
    (
        "an older client, kept because the wording is still shipped",
        "Got permission denied while trying to connect to the Docker daemon socket at \
         unix:///var/run/docker.sock: Head \"http://%2Fvar%2Frun%2Fdocker.sock/_ping\": dial unix \
         /var/run/docker.sock: connect: permission denied",
    ),
    (
        "docker on Windows with no engine, named pipe absent",
        "error during connect: Get \"http://%2F%2F.%2Fpipe%2Fdocker_engine/_ping\": open \
         //./pipe/docker_engine: The system cannot find the file specified.",
    ),
];

const ANSWERED_STDERR: &[&str] = &[
    "Error response from daemon: No such container: no-such-container-xyz",
    "Error response from daemon: cannot kill container: c: container 9f is not running",
    "Error response from daemon: conflict: unable to remove repository reference",
    "invalid reference format",
    "docker: 'nope' is not a docker command.",
    "Error response from daemon: pull access denied for private/image, repository does not exist",
];

#[test]
fn the_docker_diagnostic_classifier_tells_unreachable_from_answered() {
    for (command, detail) in UNREACHABLE_STDERR {
        assert!(
            is_unreachable_diagnostic(detail),
            "`{command}` produced a diagnostic classified as an answered failure, so a census \
             with no container evidence refuses instead of proceeding: {detail}"
        );
        let error = classify_docker_failure(RuntimeOp::ListByLabel, (*detail).to_owned());
        assert!(error.is_unreachable(), "`{command}`");
        assert!(
            super::census::proceeds_without(&error),
            "`{command}`: the census would refuse"
        );
    }
    for detail in ANSWERED_STDERR {
        assert!(
            !is_unreachable_diagnostic(detail),
            "a daemon that answered was classified unreachable, so a write command proceeds past \
             a runtime that will not list: {detail}"
        );
        let error = classify_docker_failure(RuntimeOp::ListByLabel, (*detail).to_owned());
        assert!(!error.is_unreachable(), "{detail}");
        assert!(!super::census::proceeds_without(&error), "{detail}");
    }
    assert!(UNREACHABLE_STDERR.len() >= 5 && ANSWERED_STDERR.len() >= 5);
}

#[test]
fn the_two_docker_diagnostic_tables_never_claim_one_message() {
    for (command, detail) in UNREACHABLE_STDERR {
        assert!(
            !super::is_absent(SETTLED_TARGET, detail),
            "`{command}`: an unreachable runtime read as an absent object, which is tolerated \
             silently: {detail}"
        );
    }
    for detail in ANSWERED_STDERR {
        assert!(!is_unreachable_diagnostic(detail), "{detail}");
    }
    let racing =
        "Error response from daemon: cannot kill container: c: container 9f is not running";
    assert_eq!(super::stop_answer("c", racing), Some(Settled::ProcessGone));
    assert!(!is_unreachable_diagnostic(racing));

    for (what, detail) in [
        (
            "a daemon quoting a label value that spells an unreachable diagnostic",
            "Error response from daemon: invalid filter \
             'label=upstroke.private_root=/srv/cannot connect to the docker daemon'",
        ),
        (
            "a daemon quoting a mount path that spells one",
            "Error response from daemon: invalid mount config: bind source path does not exist: \
             /srv/is the docker daemon running/view",
        ),
    ] {
        assert!(
            is_unreachable_diagnostic(
                &format!("{detail} (no daemon line)").replace("Error response from daemon: ", "")
            ),
            "{what}: the phrase table itself still matches the quoted text, which is what makes \
             the daemon line load-bearing"
        );
        assert!(
            !is_unreachable_diagnostic(detail),
            "{what}: the daemon answered, so it was reached, whatever its message quotes: {detail}"
        );
        let error = classify_docker_failure(RuntimeOp::ListByLabel, (*detail).to_owned());
        assert!(!error.is_unreachable(), "{what}");
        assert!(
            !super::census::proceeds_without(&error),
            "{what}: a census proceeded with no container evidence over a runtime that answered"
        );
    }
}

#[test]
fn real_docker_renders_a_comma_bearing_label_value_whole() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_renders_a_comma_bearing_label_value_whole",
        trace,
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let root = format!("/srv/private/r2-labels-{}", std::process::id());
    let hostile = "/repo/a,b=c/.upstroke/runs/RUNB";
    let name = format!("upstroke-r2labels-{}", std::process::id());
    let mut labels = BTreeMap::new();
    labels.insert(LABEL_PRIVATE_ROOT.to_owned(), root.clone());
    labels.insert(LABEL_RUN.to_owned(), "RUNB".to_owned());
    labels.insert(LABEL_RUN_DIR.to_owned(), hostile.to_owned());
    labels.insert(LABEL_INCARNATION.to_owned(), "INC2".to_owned());
    labels.insert(LABEL_INVOCATION.to_owned(), "p.shell.o0".to_owned());
    let spec = CreateSpec {
        name: name.clone(),
        image_id: image.id.clone(),
        labels,
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    docker
        .create(CoveredCreate::without_a_reaper(&spec))
        .expect("create the labelled container");

    let found = docker
        .containers_with_label(LABEL_PRIVATE_ROOT, &root)
        .expect("list by label");
    let listed = found
        .iter()
        .find(|container| container.name == name)
        .unwrap_or_else(|| panic!("the container is not in {found:#?}"));
    assert_eq!(
        listed.label(LABEL_RUN_DIR),
        Some(hostile),
        "the owner's run directory came back truncated, so arm (ii) would probe a shorter path"
    );
    assert_eq!(listed.label(LABEL_RUN), Some("RUNB"));
    assert_eq!(listed.label(LABEL_INCARNATION), Some("INC2"));

    let raw = docker
        .raw(
            RuntimeOp::ListByLabel,
            &root,
            &[
                "ps",
                "--all",
                "--filter",
                &format!("label={LABEL_PRIVATE_ROOT}={root}"),
                "--format",
                "{{.Labels}}",
            ],
        )
        .expect("the daemon answers");
    let line = raw.lines().next().expect("one line").to_owned();
    assert!(
        line.contains(hostile),
        "the daemon did not print the value at all: {line:?}"
    );
    let truncated = line
        .split(',')
        .find_map(|pair| pair.strip_prefix(&format!("{LABEL_RUN_DIR}=")))
        .expect("the shipped parser's answer");
    assert_ne!(
        truncated, hostile,
        "this test's premise is that `{{{{.Labels}}}}` is ambiguous, and on this daemon it was \
         not: {line:?}"
    );
    assert!(
        hostile.starts_with(truncated),
        "the shipped parser truncated to `{truncated}`, which is a prefix of the real value and \
         therefore a different, shorter directory"
    );

    docker.remove(&name).expect("reclaim the container");
}

#[test]
fn real_docker_prints_the_transcribed_unreachable_diagnostics() {
    let trace = ContainerTrace::recording();
    if let Err(reason) = docker_gate(
        "real_docker_prints_the_transcribed_unreachable_diagnostics",
        trace,
    ) {
        return skipped(&reason);
    }

    let mut cases: Vec<(&str, String)> = Vec::new();
    cases.push((
        "an absent socket",
        format!("unix:///nonexistent-{}/docker.sock", std::process::id()),
    ));

    // The unreadable directory is built INSIDE an acquired tree rather than
    // beside one. The fixture here built `temp_dir()/upstroke-r2-denied-<pid>`
    // and pre-cleaned it with a discarded `remove_dir_all` before it had any
    // claim on the name (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`); a chmod-000
    // directory is also one a reclaim cannot descend, so it is the child and
    // not the root, and the permissions are restored below before the guard
    // reclaims the tree (`PR7-SCRATCH-FIXTURE-LEAK`).
    #[cfg(unix)]
    let denied_tree = scratch("r2-denied");
    #[cfg(unix)]
    let denied = {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = denied_tree.path().join("denied");
        fs::create_dir(&dir).expect("a scratch directory");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).expect("chmod 000");
        let reachable = fs::read_dir(&dir).is_ok();
        if reachable {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))
                .expect("restore the directory the guard has to reclaim");
            None
        } else {
            cases.push((
                "a socket this process may not use",
                format!("unix://{}/docker.sock", dir.display()),
            ));
            Some(dir)
        }
    };

    for (what, host) in &cases {
        let spec = CommandSpec::new(super::DOCKER_PROGRAM)
            .arg("ps")
            .arg("--all")
            .arg("--quiet");
        let output = host::test_support::build_command(&spec)
            .env("DOCKER_HOST", host)
            .output()
            .expect("docker starts");
        assert!(!output.status.success(), "[{what}] docker succeeded");
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        assert!(
            is_unreachable_diagnostic(&stderr),
            "[{what}] the live CLI printed a diagnostic this classifier calls an answered \
             failure, so a census with no container evidence would refuse: {stderr:?}"
        );
        assert!(
            classify_docker_failure(RuntimeOp::ListByLabel, stderr.clone()).is_unreachable(),
            "[{what}] {stderr:?}"
        );
    }
    assert!(
        cases.len() >= 2 || cfg!(not(unix)),
        "the permission case did not run: this process may be root"
    );

    // The permissions go back before the guard drops: a chmod-000 directory
    // is one `remove_dir_all` cannot descend, so leaving it would turn the
    // reclaim into a reported failure. The removal itself is the guard's.
    #[cfg(unix)]
    if let Some(dir) = denied {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))
            .expect("restore the directory the guard has to reclaim");
    }
}

#[test]
fn real_docker_fails_locally_without_ever_saying_a_container_is_gone() {
    let trace = ContainerTrace::recording();
    if let Err(reason) = docker_gate(
        "real_docker_fails_locally_without_ever_saying_a_container_is_gone",
        trace,
    ) {
        return skipped(&reason);
    }

    let tree = scratch("local-failure-phrases");
    let root = tree.path();
    let target = "upstroke-c";
    let phrases = [
        "no such container",
        "no such object",
        "no such volume",
        "worker is not running",
        "removal is already in progress",
        &format!("{target} no such container"),
    ];
    let mut measured = 0_usize;
    for phrase in phrases {
        let certs = root.join(phrase);
        fs::create_dir_all(&certs).expect("a certificate directory named for the phrase");
        for (what, args) in [
            ("observe", vec!["container", "inspect", target]),
            ("stop", vec!["kill", target]),
            ("remove", vec!["rm", "--force", "--volumes", target]),
            ("listing", vec!["ps", "--all"]),
        ] {
            let mut spec = CommandSpec::new(super::DOCKER_PROGRAM);
            for arg in args {
                spec = spec.arg(arg);
            }
            let output = host::test_support::build_command(&spec)
                .env("DOCKER_TLS_VERIFY", "1")
                .env("DOCKER_CERT_PATH", &certs)
                .env("DOCKER_HOST", "tcp://127.0.0.1:2376")
                .output()
                .expect("docker starts");
            assert!(
                !output.status.success(),
                "[{phrase}/{what}] the CLI succeeded with no TLS material"
            );
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            assert!(
                stderr.contains(phrase),
                "[{phrase}/{what}] the CLI no longer quotes the path it could not read, so this \
                 measurement no longer reproduces the finding: {stderr:?}"
            );
            assert!(
                !super::is_absent(target, &stderr),
                "[{phrase}/{what}] a local CLI failure established an absent container: {stderr:?}"
            );
            assert_eq!(
                super::stop_answer(target, &stderr),
                None,
                "[{phrase}/{what}] {stderr:?}"
            );
            assert_eq!(
                super::removal_answer(target, &stderr),
                None,
                "[{phrase}/{what}] {stderr:?}"
            );
            let failed = |operation| {
                Err(RuntimeError::Failed {
                    operation,
                    detail: stderr.clone(),
                })
            };
            let refused = |operation| -> Result<Settled, RuntimeError> {
                Err(RuntimeError::Failed {
                    operation,
                    detail: stderr.clone(),
                })
            };
            assert_eq!(
                super::settle_stop(target, failed(RuntimeOp::Stop), never_observed),
                refused(RuntimeOp::Stop),
                "[{phrase}/{what}] {stderr:?}"
            );
            assert_eq!(
                super::settle_remove(target, failed(RuntimeOp::Remove), never_observed),
                refused(RuntimeOp::Remove),
                "[{phrase}/{what}] {stderr:?}"
            );
            measured += 1;
        }
    }
    assert_eq!(
        measured,
        phrases.len() * 4,
        "every phrase was measured against every command"
    );
}

#[test]
fn real_docker_lists_the_state_the_settlement_observation_reads() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_lists_the_state_the_settlement_observation_reads",
        trace,
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = format!("upstroke-r6-listing-{}", std::process::id());
    let longer = format!("{name}-longer");
    let spec = |name: &str| CreateSpec {
        name: name.to_owned(),
        image_id: image.id.clone(),
        labels: BTreeMap::new(),
        mounts: Vec::new(),
        env: Vec::new(),
        command: vec!["/bin/sh".to_owned(), "-c".to_owned(), "sleep 30".to_owned()],
        workdir: None,
        read_only_root: true,
        user: None,
        open_stdin: false,
    };
    for existing in [&name, &longer] {
        let _ = docker.remove(existing);
    }

    assert_eq!(
        docker
            .observe(&name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Gone,
        "a listing that succeeded and holds nothing is the daemon saying the container is gone"
    );

    docker
        .create(CoveredCreate::without_a_reaper(&spec(&name)))
        .expect("created");
    docker
        .create(CoveredCreate::without_a_reaper(&spec(&longer)))
        .expect("the colliding name created");
    docker
        .start(CoveredStart::without_a_reaper(&longer))
        .expect("the colliding name started");

    let listing = docker
        .raw(
            RuntimeOp::Observe,
            &name,
            &[
                "ps",
                "--all",
                "--filter",
                &format!("name={name}"),
                "--format",
                super::CONTAINER_STATE_FORMAT,
            ],
        )
        .expect("the daemon lists");
    assert!(
        listing.lines().count() >= 2,
        "the filter no longer matches the longer name, so the exact comparison is untested \
         here: {listing:?}"
    );
    assert_eq!(super::listed_state(&listing, &name), Some("created"));
    assert_eq!(super::listed_state(&listing, &longer), Some("running"));
    assert_eq!(
        docker
            .observe(&name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Exited,
        "a created container holds no process"
    );
    assert_eq!(
        docker
            .observe(&longer, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Running
    );

    docker
        .start(CoveredStart::without_a_reaper(&name))
        .expect("started");
    assert_eq!(
        docker
            .observe(&name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Running
    );
    assert_eq!(
        docker.stop(&name, StopMode::Kill).expect("killed"),
        Settled::ProcessGone
    );
    assert_eq!(
        docker
            .observe(&name, QuestionBound::Runtime)
            .expect("reachable"),
        Liveness::Exited
    );
    assert_eq!(
        docker.stop(&name, StopMode::Kill).expect(
            "a second kill is the daemon's `is not running`, established against its own listing"
        ),
        Settled::ProcessGone
    );

    for existing in [&name, &longer] {
        assert_eq!(
            docker.remove(existing).expect("removed"),
            Settled::ProcessGone
        );
        assert_eq!(
            docker
                .observe(existing, QuestionBound::Runtime)
                .expect("reachable"),
            Liveness::Gone
        );
    }
}

#[test]
#[ignore = "spawned as a subprocess by the_production_lock_probe_sees_a_lock_another_process_holds"]
fn container_lock_probe_child_holds_the_run() {
    let public = PathBuf::from(std::env::var("UPSTROKE_TEST_LOCK_DIR").expect("run dir"));
    let ready = PathBuf::from(std::env::var("UPSTROKE_TEST_READY").expect("readiness path"));
    let _held = crate::rundir::RunLock::acquire(&public).expect("the child takes the run lock");
    fs::write(&ready, b"held").expect("say the lock is held");
    std::thread::sleep(std::time::Duration::from_secs(30));
}

#[test]
fn the_production_lock_probe_sees_a_lock_another_process_holds() {
    let tree = scratch("lock-probe-held");
    let root = tree.path();
    let paths =
        crate::rundir::RunPaths::with_private_root(root, "01KZRN48A4ZK3AEDST3RJ8HMA4", root);
    paths.create().expect("the run directories");
    let ready = root.join("held");
    let probe = super::runtime::LockProbe;

    assert!(
        !probe.is_running(&paths.public),
        "a run nobody is driving reads as live"
    );

    let exe = std::env::current_exe().expect("test binary");
    let spec = CommandSpec::new(exe.to_string_lossy().into_owned())
        .arg("--exact")
        .arg("runner::container::tests::container_lock_probe_child_holds_the_run")
        .arg("--ignored");
    let mut child = host::test_support::build_command(&spec)
        .env("UPSTROKE_TEST_LOCK_DIR", &paths.public)
        .env("UPSTROKE_TEST_READY", &ready)
        .spawn()
        .expect("spawn the owner process");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !ready.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the owner process never took the lock"
        );
        assert!(
            child.try_wait().expect("child status").is_none(),
            "the owner process ended before taking the lock"
        );
        std::thread::yield_now();
    }

    let started = std::time::Instant::now();
    assert!(
        probe.is_running(&paths.public),
        "a run another process is really driving reads as dead, so a foreign census would kill \
         its containers"
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "the probe took {elapsed:?} on a held lock; a census that waits on a live neighbour \
         stalls every write command"
    );

    let _ = child.kill();
    let _ = child.wait();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while probe.is_running(&paths.public) {
        assert!(
            std::time::Instant::now() < deadline,
            "the lock was still held long after its owner died"
        );
        std::thread::yield_now();
    }
}

#[test]
fn every_view_discard_removes_through_the_one_racing_removal() {
    const SUBSTRATE: &[&str] = &[
        "src/runner/container/fake.rs",
        "src/runner/container/tests.rs",
        "src/runner/container/census/tests.rs",
        "src/runner/container/exec/tests.rs",
        "src/runner/container/resolve/tests.rs",
        "src/runner/host/tests.rs",
    ];

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut offenders = Vec::new();
    let mut occurrences = 0;
    let mut excluded = 0;
    for path in walk(&root.join("src/runner")) {
        let relative = path
            .strip_prefix(&root)
            .expect("under the manifest")
            .to_string_lossy()
            .replace('\\', "/");
        if SUBSTRATE.contains(&relative.as_str()) {
            excluded += 1;
            continue;
        }
        let source = fs::read_to_string(&path).expect("read source");
        let production =
            crate::effects::blank_comments_and_strings(&crate::effects::production_region(&source));
        let flat = production.split_whitespace().collect::<Vec<_>>().join(" ");
        let removals = flat.matches("remove_dir_all(").count();
        let authorised = flat
            .matches("racing_removal(path, || fs::remove_dir_all(path))")
            .count();
        occurrences += removals;
        if removals != authorised {
            offenders.push(format!(
                "{relative} has {removals} directory removal(s) and {authorised} of them go \
                 through `racing_removal`; a `match` on `remove_dir_all` that tolerates only \
                 `NotFound` refuses the loser of a Windows delete-pending race"
            ));
        }
    }
    assert_eq!(
        excluded,
        SUBSTRATE.len(),
        "a file named in SUBSTRATE is not in the tree, so the exclusion is stale"
    );
    assert!(
        occurrences >= 2,
        "the census found {occurrences} directory removals in the production region of \
         src/runner; it is measuring nothing"
    );
    assert!(offenders.is_empty(), "{offenders:#?}");
}

#[test]
fn discarding_a_role_view_twice_converges() {
    let trace = ContainerTrace::recording();
    let view: &dyn GitView = &super::view::RoleGitView::new(trace.clone());
    let tree = scratch("role-view-twice");
    let root = tree.path();
    let path = root.join("views").join("upstroke-k-r-i-h");
    fs::create_dir_all(path.join("objects").join("pack")).expect("a view with depth");
    fs::write(path.join("HEAD"), b"0000\n").expect("a file in it");

    view.discard(&path).expect("the first reclaimer");
    assert!(!path.exists());
    view.discard(&path)
        .expect("the second reclaimer must converge, not refuse");
    assert!(!path.exists());
}

#[test]
#[cfg(unix)]
fn a_role_view_that_cannot_be_removed_refuses_and_records_nothing() {
    use std::os::unix::fs::PermissionsExt as _;

    let trace = ContainerTrace::recording();
    let view: &dyn GitView = &super::view::RoleGitView::new(trace.clone());
    let tree = scratch("role-view-protected");
    let root = tree.path();
    let parent = root.join("views");
    let path = parent.join("upstroke-k-r-i-h");
    fs::create_dir_all(&path).expect("the view");
    fs::write(path.join("HEAD"), b"0000\n").expect("a file in it");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).expect("clear the write bit");
    if fs::remove_dir_all(&path).is_ok() {
        let _ = fs::set_permissions(&parent, fs::Permissions::from_mode(0o755));
        return;
    }

    let error = view
        .discard(&path)
        .expect_err("a view that is still there must not be reported discarded");
    assert!(
        matches!(error, UpstrokeError::Io { .. }),
        "the refusal must carry the IO error that stopped it: {error:?}"
    );
    assert!(
        path.exists(),
        "the fixture's premise: the view is still there"
    );
    assert!(
        !trace
            .rendered()
            .iter()
            .any(|entry| entry.contains("discard")),
        "a view that was not removed was recorded as discarded, so the census would remove the \
         intent that names it and leave R19 residue nothing can reclaim: {:#?}",
        trace.rendered()
    );

    let _ = fs::set_permissions(&parent, fs::Permissions::from_mode(0o755));
}

#[cfg(windows)]
fn windows_posix_delete_pending(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
        FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileDispositionInfoEx, SetFileInformationByHandle,
    };

    let handle = fs::File::options()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .expect("open the name for deletion, as the winner's last step does");
    let disposition = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    let size = u32::try_from(size_of::<FILE_DISPOSITION_INFO_EX>()).expect("a small struct");
    // SAFETY: `handle` is open for the duration of the call, `disposition` is a
    // fully initialised `FILE_DISPOSITION_INFO_EX` and `size` is its size, which
    // is the contract `FileDispositionInfoEx` documents.
    let set = unsafe {
        SetFileInformationByHandle(
            handle.as_raw_handle(),
            FileDispositionInfoEx,
            (&raw const disposition).cast(),
            size,
        )
    };
    assert_ne!(
        set,
        0,
        "mark the name delete-pending: {}",
        std::io::Error::last_os_error()
    );
    let error = fs::File::options()
        .access_mode(FILE_LIST_DIRECTORY)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .expect_err("premise: while the marking handle is open the name is still present");
    assert_eq!(
        error.raw_os_error(),
        Some(5),
        "premise: the loser's own open of a delete-pending name answers ERROR_ACCESS_DENIED, \
         not {error}"
    );
    handle
}

#[cfg(windows)]
fn windows_stalled_removal_budget() -> std::time::Duration {
    use super::{RACING_ACCESS_ATTEMPTS, RACING_SLEEP, RACING_YIELD_ATTEMPTS};

    let slept = u32::try_from(RACING_ACCESS_ATTEMPTS - RACING_YIELD_ATTEMPTS - 1)
        .expect("a small attempt count");
    RACING_SLEEP * slept
}

#[cfg(windows)]
const WINDOWS_RELEASE_AFTER_FAILURES: usize = super::RACING_YIELD_ATTEMPTS + 4;

#[cfg(windows)]
fn windows_stall_then_release(pending: fs::File, work: impl FnOnce()) -> Vec<(usize, RacingPause)> {
    let mut pending = Some(pending);
    let observation = observe_racing_attempts(Box::new(move |failed, _| {
        if failed == WINDOWS_RELEASE_AFTER_FAILURES {
            drop(pending.take());
        }
    }));
    work();
    let schedule = observation.schedule();
    observation.assert_every_pause_was_performed_as_decided("stall");
    observation.assert_every_sleep_was_slept("stall");
    drop(observation);
    schedule
}

#[cfg(windows)]
fn windows_assert_converged_through_the_wait(tag: &str, schedule: &[(usize, RacingPause)]) {
    assert_eq!(
        schedule,
        expected_racing_schedule(WINDOWS_RELEASE_AFTER_FAILURES),
        "[{tag}] the loser must fail exactly until the winner's close, on the documented \
         pause schedule, and converge on the attempt after it"
    );
}

#[test]
#[cfg(windows)]
fn windows_a_view_whose_remover_stalls_delete_pending_converges_once_the_stall_ends() {
    let views: [(&str, Box<dyn GitView>); 2] = [
        (
            "disposable",
            Box::new(DisposableDirView::new(ContainerTrace::recording())),
        ),
        (
            "role",
            Box::new(super::view::RoleGitView::new(ContainerTrace::recording())),
        ),
    ];
    for (tag, view) in views {
        let tree = scratch(&format!("stalled-remover-{tag}"));
        let root = tree.path();
        let path = root.join("views").join("upstroke-k-r-i-h");
        fs::create_dir_all(&path).expect("an orphan view, empty as the census seeds it");
        let pending = windows_posix_delete_pending(&path);

        let mut outcome = None;
        let schedule = windows_stall_then_release(pending, || outcome = Some(view.discard(&path)));

        outcome.expect("the discard ran").unwrap_or_else(|error| {
            panic!(
                "[{tag}] the loser of a removal race refused after {} failed attempts \
                     instead of waiting out a winner stalled between marking the name and \
                     closing its handle: {error}",
                schedule.len()
            )
        });
        windows_assert_converged_through_the_wait(tag, &schedule);
        assert!(
            !path.exists(),
            "[{tag}] the view is gone once the stall ends"
        );
    }
}

#[test]
#[cfg(windows)]
fn windows_a_view_held_delete_pending_past_the_budget_refuses_and_keeps_the_intent() {
    use std::time::Instant;

    use super::RACING_ACCESS_ATTEMPTS;

    let fixture = Fixture::new("held-past-budget", RUN_A, INCARNATION_1, &shell_probe());
    let mut hooks = fixture.hooks();
    let name = fixture.plan.name.clone();
    let view_path = fixture.plan.view.path.clone();
    let launched =
        launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan).expect("launched");
    let pending = windows_posix_delete_pending(&view_path);

    let observation = observe_racing_attempts(Box::new(|_, _| {}));
    let started = Instant::now();
    let error = reclaim(
        &mut hooks,
        &fixture.runtime,
        &fixture.view,
        &fixture.root,
        &name,
        Some(&view_path),
    )
    .expect_err("a view that is still delete-pending after the whole budget must refuse");
    let elapsed = started.elapsed();
    let schedule = observation.schedule();
    observation.assert_every_pause_was_performed_as_decided("held");
    observation.assert_every_sleep_was_slept("held");
    drop(observation);

    assert!(
        matches!(&error, UpstrokeError::Io { source, .. } if source.raw_os_error() == Some(5)),
        "the refusal carries the native error that stopped it: {error:?}"
    );
    assert_eq!(
        schedule,
        expected_racing_schedule(RACING_ACCESS_ATTEMPTS),
        "the refusal comes after exactly the bound, yields then sleeps strictly between \
         attempts, and nothing after the last"
    );
    let budget = windows_stalled_removal_budget();
    assert!(
        elapsed >= budget,
        "the refusal came after {elapsed:?}, before the {budget:?} sleep budget was spent"
    );
    assert!(
        elapsed < budget * 10,
        "the refusal came after {elapsed:?}: the wait is bounded, and this is not a bound"
    );
    assert!(
        launched.intent_path.exists(),
        "the intent is retained when the view could not be removed, so the next census can \
         finish the job rather than admit over residue nothing names"
    );
    assert!(
        !fixture
            .trace
            .rendered()
            .iter()
            .any(|entry| entry.contains("discard")),
        "a view that was not removed was recorded as discarded: {:#?}",
        fixture.trace.rendered()
    );

    drop(pending);
    reclaim(
        &mut hooks,
        &fixture.runtime,
        &fixture.view,
        &fixture.root,
        &name,
        Some(&view_path),
    )
    .expect("once the name has gone the retained intent is reclaimed by the next census");
    assert!(!view_path.exists());
    assert!(!launched.intent_path.exists());
}

#[test]
#[cfg(windows)]
fn windows_an_intent_whose_remover_stalls_delete_pending_is_read_and_removed_once_the_stall_ends() {
    let fixture = Fixture::new(
        "stalled-intent-remover",
        RUN_A,
        INCARNATION_1,
        &shell_probe(),
    );
    let mut hooks = fixture.hooks();
    let name = fixture.plan.name.clone();
    let write = |hooks: &mut RecordingHooks| {
        write_intent(
            hooks,
            ContainerSite::WriteIntent,
            &fixture.root,
            &name,
            &fixture.plan.intent,
        )
        .expect("the intent");
        name.intent_path(&fixture.root)
    };

    // The read half: a census discovering intents while another reclaimer is
    // mid-way through deleting one.
    let path = write(&mut hooks);
    let pending = windows_posix_delete_pending(&path);
    let mut found = None;
    let schedule =
        windows_stall_then_release(pending, || found = Some(list_intents(&fixture.root)));
    let found = found.expect("the listing ran").unwrap_or_else(|error| {
        panic!(
            "discovery refused after {} failed attempts over an intent another reclaimer \
                 was still closing: {error}",
            schedule.len()
        )
    });
    assert!(
        found.is_empty(),
        "an intent whose deletion completed during the wait is not a discovered record: \
         {found:?}"
    );
    windows_assert_converged_through_the_wait("discovery", &schedule);
    assert!(!path.exists());

    // The removal half: two reclaimers on one record.
    let path = write(&mut hooks);
    let pending = windows_posix_delete_pending(&path);
    let mut outcome = None;
    let schedule = windows_stall_then_release(pending, || {
        outcome = Some(remove_intent(
            &mut hooks,
            ContainerSite::RemoveIntent,
            &fixture.root,
            &name,
        ));
    });
    outcome.expect("the removal ran").unwrap_or_else(|error| {
        panic!(
            "the loser of an intent-removal race refused after {} failed attempts instead \
                 of waiting out the winner's close: {error}",
            schedule.len()
        )
    });
    windows_assert_converged_through_the_wait("removal", &schedule);
    assert!(!path.exists());
}

#[test]
fn a_create_whose_named_volume_is_absent_is_refused_before_any_effect() {
    const CREDENTIALS: &[(&str, &str)] = &[
        ("claude-code", "upstroke-creds-claude"),
        ("copilot", "upstroke-creds-copilot"),
        ("codex", "upstroke-creds-codex"),
    ];

    let mut refusals = BTreeSet::new();
    for (agent, volume) in CREDENTIALS {
        for (label, present, reachable) in [
            ("absent", false, true),
            ("present", true, true),
            ("unreachable", true, false),
        ] {
            let fixture = Fixture::new(
                &format!("volume-{agent}-{label}"),
                RUN_A,
                INCARNATION_1,
                &shell_probe(),
            );
            for (_, other) in CREDENTIALS {
                if other != volume {
                    fixture.runtime.add_volume(other);
                }
            }
            if present {
                fixture.runtime.add_volume(volume);
            }
            let mut spec = fixture.plan.spec.clone();
            spec.mounts.push(Mount::Volume {
                name: (*volume).to_owned(),
                target: format!("/upstroke/credentials/{agent}"),
                read_only: false,
            });
            if !reachable {
                fixture.runtime.set_unreachable(RuntimeOp::InspectVolume);
            }

            let mut hooks = fixture.hooks();
            let written = write_intent(
                &mut hooks,
                ContainerSite::WriteIntent,
                &fixture.root,
                &fixture.plan.name,
                &fixture.plan.intent,
            )
            .expect("the intent");
            let outcome = create_container(
                &mut hooks,
                ContainerSite::Create,
                &fixture.runtime,
                &written,
                CoveredCreate::without_a_reaper(&spec),
            );

            if present && reachable {
                outcome.expect("a provisioned volume creates");
                assert!(fixture.trace.position_starting("rt:create:").is_some());
                continue;
            }

            let error = outcome.expect_err("an unprovisioned R20 volume refuses");
            let message = error.to_string();
            assert!(
                fixture.trace.position_starting("rt:create:").is_none(),
                "[{agent}/{label}] the runtime was asked to create: {:#?}",
                fixture.trace.rendered()
            );
            assert!(
                !fixture
                    .trace
                    .rendered()
                    .iter()
                    .any(|entry| entry == "site:Create:before"),
                "[{agent}/{label}] the funnel entered `Container.Create`: {:#?}",
                fixture.trace.rendered()
            );
            assert!(
                message.contains(volume),
                "[{agent}/{label}] the refusal does not name the volume: {message}"
            );
            assert!(
                message.contains("R20"),
                "[{agent}/{label}] the refusal does not name the row: {message}"
            );
            refusals.insert(message);
            if reachable {
                assert!(!fixture.runtime.volume_present(volume).expect("reachable"));
            }
        }
    }
    assert_eq!(
        refusals.len(),
        6,
        "three agents x two refusing runtime states, each naming its own volume: a refusal that \
         did not name the volume would collapse these"
    );
}

#[test]
fn real_docker_creates_an_absent_named_volume_rather_than_refusing() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_creates_an_absent_named_volume_rather_than_refusing",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-r3b-implicit-volume";
    let volume = "upstroke-r3b-absent-credential-volume";
    let _ = docker.remove(name);
    let _ = docker.raw(
        RuntimeOp::InspectVolume,
        volume,
        &["volume", "rm", "--force", volume],
    );
    assert!(
        !docker.volume_present(volume).expect("reachable"),
        "the fixture could not clear `{volume}`, so the measurement below would be vacuous"
    );

    let created = docker.raw(
        RuntimeOp::Create,
        name,
        &[
            "create",
            "--name",
            name,
            "--mount",
            &format!("type=volume,source={volume},target=/upstroke/credentials/codex"),
            &image.id,
            "/bin/sh",
            "-c",
            "exit 0",
        ],
    );
    let now_present = docker.volume_present(volume).unwrap_or(false);
    let _ = docker.remove(name);
    let _ = docker.raw(
        RuntimeOp::InspectVolume,
        volume,
        &["volume", "rm", "--force", volume],
    );

    created.expect("`docker create` accepts a volume name it does not hold");
    assert!(
        now_present,
        "the daemon refused to create the absent volume, which would make \
         `expect_mounted_volumes_present` unnecessary — if this ever fails, re-derive \
         `PR6-ACCT-001` against this docker version before deleting anything"
    );
}

const DAEMON_REMOVAL_IN_PROGRESS: &str =
    "Error response from daemon: removal of container upstroke-c is already in progress";

#[test]
fn a_removal_answer_meaning_already_in_progress_is_tolerated_and_a_real_failure_is_not() {
    let failed = |detail: &str| {
        Err(RuntimeError::Failed {
            operation: RuntimeOp::Remove,
            detail: detail.to_owned(),
        })
    };

    let absent = daemon_absent_on_stop(SETTLED_TARGET);
    let tolerated = [
        (DAEMON_REMOVAL_IN_PROGRESS, Settled::RemovalInProgress),
        (absent.as_str(), Settled::ProcessGone),
        (
            "Error response from daemon: No such object: upstroke-c",
            Settled::ProcessGone,
        ),
    ];
    for (detail, settled) in tolerated {
        assert_eq!(
            super::settle_remove(SETTLED_TARGET, failed(detail), observed(Liveness::Gone)),
            Ok(settled),
            "a reclaimer that arrives second must converge on `{detail}`, and only an absent \
             container says the process is gone: the daemon sets its removal-in-progress flag \
             before it kills"
        );
        assert_eq!(
            super::settle_remove(SETTLED_TARGET, failed(detail), observed(Liveness::Running)),
            if settled.process_gone() {
                Err(RuntimeError::Failed {
                    operation: RuntimeOp::Remove,
                    detail: detail.to_owned(),
                })
            } else {
                Ok(settled)
            },
            "a runtime that still lists the container running contradicts an absence and \
             contradicts nothing about a removal another reclaimer holds: {detail}"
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
    assert!(
        !super::is_absent(SETTLED_TARGET, DAEMON_REMOVAL_IN_PROGRESS),
        "an in-progress removal is not an absent container; if `is_absent` starts covering it, \
         the tolerance below stops being an independently droppable predicate"
    );
    assert_eq!(
        super::removal_answer(SETTLED_TARGET, DAEMON_REMOVAL_IN_PROGRESS),
        Some(Settled::RemovalInProgress)
    );
    assert_eq!(
        super::removal_answer(
            SETTLED_TARGET,
            &DAEMON_REMOVAL_IN_PROGRESS.to_ascii_uppercase()
        ),
        Some(Settled::RemovalInProgress),
        "the daemon's marker, the phrase and the target are all matched without regard to case"
    );

    for detail in [
        "Error response from daemon: cannot remove container: upstroke-c: permission denied",
        "Error response from daemon: You cannot remove a running container upstroke-c",
    ] {
        let error = super::settle_remove(SETTLED_TARGET, failed(detail), never_observed)
            .expect_err("a real failure is a failure");
        assert!(!error.is_unreachable(), "{error}");
        assert_eq!(error.operation(), RuntimeOp::Remove);
    }

    let unreachable = super::settle_remove(
        SETTLED_TARGET,
        Err(RuntimeError::Unreachable {
            operation: RuntimeOp::Remove,
            detail: DAEMON_REMOVAL_IN_PROGRESS.to_owned(),
        }),
        never_observed,
    )
    .expect_err("unreachable is never `already settled`");
    assert!(unreachable.is_unreachable(), "{unreachable}");

    assert_eq!(
        super::stop_answer(SETTLED_TARGET, DAEMON_REMOVAL_IN_PROGRESS),
        Some(Settled::RemovalInProgress),
        "a kill answered with another reclaimer's removal lets the reclaimer continue and \
         establishes nothing about the process"
    );

    assert_eq!(
        super::settle_remove(
            SETTLED_TARGET,
            Ok("upstroke-c\n".to_owned()),
            never_observed
        ),
        Ok(Settled::ProcessGone),
        "`docker rm --force` kills and waits before it answers"
    );
}

#[test]
fn real_docker_prints_the_transcribed_removal_in_progress_diagnostic() {
    let trace = ContainerTrace::recording();
    let docker = match docker_gate(
        "real_docker_prints_the_transcribed_removal_in_progress_diagnostic",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => return skipped(&reason),
    };
    let (_, image) = match gated_image(docker.as_ref()) {
        Ok(image) => image,
        Err(reason) => return no_image(&reason),
    };

    let name = "upstroke-r3b-removal-race";
    let mut observed: Option<String> = None;
    for _ in 0..4 {
        let _ = docker.remove(name);
        docker
            .raw(
                RuntimeOp::Create,
                name,
                &[
                    "create",
                    "--name",
                    name,
                    &image.id,
                    "/bin/sh",
                    "-c",
                    "dd if=/dev/zero of=/big bs=1M count=800 2>/dev/null; sleep 5",
                ],
            )
            .expect("created");
        docker.raw(RuntimeOp::Start, name, &["start", name]).ok();
        std::thread::sleep(std::time::Duration::from_millis(1_500));

        let answers: Vec<Result<String, RuntimeError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        DockerCli::new(ContainerTrace::off()).raw(
                            RuntimeOp::Remove,
                            name,
                            &["rm", "--force", "--volumes", name],
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("a racer panicked"))
                .collect()
        });
        observed = answers.into_iter().find_map(|answer| match answer {
            Err(RuntimeError::Failed { detail, .. })
                if detail
                    .to_ascii_lowercase()
                    .contains(super::REMOVAL_IN_PROGRESS) =>
            {
                Some(detail)
            }
            _ => None,
        });
        if observed.is_some() {
            break;
        }
    }
    let _ = docker.remove(name);

    let Some(detail) = observed else {
        return no_image(
            "no `docker rm` lost the race after four rounds, so the removal-in-progress \
             diagnostic was not measured on this machine and these tests never pull (non_goals[1])",
        );
    };
    assert!(
        detail
            .to_ascii_lowercase()
            .contains(super::REMOVAL_IN_PROGRESS),
        "the daemon's answer is `{detail}`, and the transcribed shape is \
         `{}`",
        super::REMOVAL_IN_PROGRESS
    );
    assert!(
        detail.contains("removal of container"),
        "the daemon's answer changed shape: {detail}"
    );
    assert_eq!(
        super::settle_remove(
            name,
            Err(RuntimeError::Failed {
                operation: RuntimeOp::Remove,
                detail: detail.clone(),
            }),
            never_observed,
        ),
        Ok(Settled::RemovalInProgress),
        "the loser of a real removal race must continue without claiming the process gone: \
         {detail}"
    );
}

#[test]
fn a_release_whose_cleanup_fails_still_attempts_every_remaining_step() {
    use crate::topology::effects::HookPhase;

    let mut messages = BTreeSet::new();
    for armed in [
        ContainerSite::Stop,
        ContainerSite::Remove,
        ContainerSite::UnmountGitView,
        ContainerSite::RemoveIntent,
    ] {
        let fixture = Fixture::new(
            &format!("release-{}", armed.name()),
            RUN_A,
            INCARNATION_1,
            &shell_probe(),
        );
        let mut hooks = fixture.hooks();
        let launched = launch(&mut hooks, &fixture.runtime, &fixture.view, &fixture.plan)
            .expect("the launch itself succeeds");
        assert!(!fixture.runtime.container_names().is_empty());
        assert!(launched.view_path.exists());
        assert!(launched.intent_path.exists());

        hooks.fail_at(EffectSiteId::Container(armed), HookPhase::Before);
        let error = release(
            &mut hooks,
            &fixture.runtime,
            &fixture.view,
            &fixture.root,
            &launched,
        )
        .expect_err("a release that could not finish must say so");
        let message = error.to_string();
        assert!(
            message.contains("could not complete every step"),
            "{armed:?}: {message}"
        );
        assert!(
            message.contains(armed.name()) || message.contains(step_phrase(armed)),
            "{armed:?}: the error does not say which step failed: {message}"
        );
        messages.insert(message.clone());

        let container_left = !fixture.runtime.container_names().is_empty();
        let view_left = launched.view_path.exists();
        let intent_left = launched.intent_path.exists();
        let expected = match armed {
            ContainerSite::Stop => (false, false, false),
            ContainerSite::Remove => (true, false, false),
            ContainerSite::UnmountGitView => (false, true, true),
            ContainerSite::RemoveIntent => (false, false, true),
            _ => unreachable!("only the four release steps are armed"),
        };
        assert_eq!(
            (container_left, view_left, intent_left),
            expected,
            "{armed:?}: exactly the armed step's residue should remain, and every other step \
             should have run anyway"
        );
        if armed == ContainerSite::UnmountGitView {
            assert!(
                message.contains("deliberately retained"),
                "the R19 anchor rule does not hold on the completion path: {message}"
            );
        }
    }
    assert_eq!(
        messages.len(),
        4,
        "four armed steps, four distinct errors — an error that did not name the step would \
         collapse these"
    );
}

#[test]
fn the_image_environment_is_read_strictly_from_the_inspection_of_the_recorded_id() {
    const ID: &str = "sha256:0123456789abcdef";
    assert_eq!(
        super::image_environment_of(
            ID,
            "sha256:0123456789abcdef\u{1f}[\"PATH=/usr/bin:/bin\",\"LANG=C.UTF-8\",\"EMPTY=\"]\n",
        ),
        Ok(Some(vec![
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            ("LANG".to_owned(), "C.UTF-8".to_owned()),
            ("EMPTY".to_owned(), String::new()),
        ])),
        "every entry, in the image's order, split at its first `=`"
    );
    assert_eq!(
        super::image_environment_of(ID, "sha256:0123456789abcdef\u{1f}null\n"),
        Ok(Some(Vec::new())),
        "an image that declares no environment has an empty one, not an unreadable one"
    );
    assert_eq!(
        super::image_environment_of(ID, "sha256:fedcba9876543210\u{1f}[\"PATH=/bin\"]\n"),
        Ok(None),
        "an answer about another image is no answer about the recorded id"
    );
    for (text, why) in [
        ("sha256:0123456789abcdef\n", "no environment field"),
        (
            "sha256:0123456789abcdef\u{1f}{\"PATH\":\"/bin\"}\n",
            "not a JSON list",
        ),
        (
            "sha256:0123456789abcdef\u{1f}[\"PATH\"]\n",
            "names no value",
        ),
    ] {
        let error = super::image_environment_of(ID, text).expect_err(why);
        assert!(
            matches!(
                &error,
                RuntimeError::Failed {
                    operation: RuntimeOp::InspectImageById,
                    detail,
                } if detail.contains(why)
            ),
            "{why}: {error:?}"
        );
    }
}

#[test]
fn the_fake_runtime_reports_the_environment_its_image_declares() {
    let runtime = FakeRuntime::new(ContainerTrace::off());
    runtime.add_image("sha256:abc", None);
    assert_eq!(
        runtime.image_environment("sha256:abc"),
        Ok(Some(Vec::new())),
        "an image starts with no environment"
    );
    runtime.set_image_environment("sha256:abc", &[("PATH", "/usr/bin")]);
    assert_eq!(
        runtime.image_environment("sha256:abc"),
        Ok(Some(vec![("PATH".to_owned(), "/usr/bin".to_owned())]))
    );
    assert_eq!(
        runtime.image_environment("sha256:absent"),
        Ok(None),
        "an id the runtime does not hold is absent"
    );
}

#[test]
fn an_exit_status_the_runtime_reports_is_read_as_a_number_or_refused() {
    for (status, code) in [("0\n", 0), ("137", 137), (" -1 ", -1)] {
        assert_eq!(
            super::exit_status_of("upstroke-collected", status),
            Ok(code),
            "{status:?}"
        );
    }
    for status in ["", "\n", "running", "0x1", "137 1"] {
        let refused = super::exit_status_of("upstroke-collected", status)
            .expect_err("an exit status that is not a number is not a missing one");
        let RuntimeError::Failed { operation, detail } = &refused else {
            panic!("{status:?}: {refused:?}");
        };
        assert_eq!(*operation, RuntimeOp::Collect, "{status:?}");
        assert!(
            detail.contains("upstroke-collected") && detail.contains("not a number"),
            "{status:?}: {detail}"
        );
    }
}

// ---------------------------------------------------------------------------
// G7: the container capability observation record
// ---------------------------------------------------------------------------
//
// One ignored, cfg-free test. It asks the container CLI the version-2 contract's bounded,
// read-only questions (E0, P1-P5) through the product's own process path, reduces
// every endpoint-sensitive answer in memory, and prints the reduced record as
// numbered hex lines under the PR355 framing with a marker of its own.

/// The first field of every line of the record's framing.
const CAPABILITY_MARKER: &str = "UPSTROKE-CONTAINER-CAPABILITY-RECORD";

/// The framing's version, the second field of every line.
const CAPABILITY_FRAMING: &str = "v1";

/// Record bytes per chunk line: 192 hex characters.
const CAPABILITY_CHUNK: usize = 96;

const CAPABILITY_RECORD_KIND: &str = "upstroke-container-capability-record";

const CAPABILITY_PROTOCOL_VERSION: u64 = 1;

const CAPABILITY_TEST: &str = "runner::container::tests::container_capability_record";

/// The pass line libtest prints for the observation, which a reader of its stream requires
/// exactly once.
const CAPABILITY_PASS_LINE: &str =
    "test runner::container::tests::container_capability_record ... ok";

/// The only CI names the record reads: the run, attempt, job and runner a reader can check
/// it against. Provenance, never proof.
const CAPABILITY_CI_VARIABLES: [&str; 9] = [
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_JOB",
    "GITHUB_SHA",
    "RUNNER_NAME",
    "RUNNER_OS",
    "RUNNER_ARCH",
    "ImageOS",
    "ImageVersion",
];

/// The Docker selectors E0 reads: `DOCKER_HOST` by presence and, in memory only, by its
/// reduced class; the other two by presence only.
const CAPABILITY_SELECTORS: [&str; 3] = ["DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_CONFIG"];

/// The names that select another repository's Git context, removed from the binding's git
/// children, so the record names the checkout this test binary was built from.
const CAPABILITY_GIT_CONTEXT: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
];

const CAPABILITY_GIT_BOUND: Duration = Duration::from_secs(60);

const CAPABILITY_P2: [&str; 4] = [
    "context",
    "inspect",
    "--format",
    "{{.Endpoints.docker.Host}}",
];

const CAPABILITY_P2_BOUND: Duration = Duration::from_secs(10);

const CAPABILITY_P3: [&str; 3] = ["version", "--format", "{{.Server.Version}}"];

const CAPABILITY_P3_BOUND: Duration = Duration::from_secs(60);

const CAPABILITY_P4: [&str; 3] = [
    "version",
    "--format",
    "{{.Client.Version}}\u{1f}{{.Client.Os}}\u{1f}{{.Client.Arch}}\u{1f}{{.Server.Platform.Name}}\
     \u{1f}{{.Server.Version}}\u{1f}{{.Server.Os}}\u{1f}{{.Server.Arch}}",
];

const CAPABILITY_P4_BOUND: Duration = Duration::from_secs(20);

const CAPABILITY_P4_FIELDS: [(&str, CapabilityGrammar); 7] = [
    ("client_version", CapabilityGrammar::Version),
    ("client_os", CapabilityGrammar::Os),
    ("client_arch", CapabilityGrammar::Arch),
    ("daemon_platform_name", CapabilityGrammar::PlatformName),
    ("daemon_version", CapabilityGrammar::Version),
    ("daemon_os", CapabilityGrammar::Os),
    ("daemon_arch", CapabilityGrammar::Arch),
];

const CAPABILITY_P5_REFERENCES: [&str; 3] = ["alpine:3.20", "busybox:latest", "debian:stable-slim"];

const CAPABILITY_P5_FORMAT: &str = "{{.Id}}\u{1f}{{.Os}}\u{1f}{{.Architecture}}\u{1f}{{.Variant}}";

const CAPABILITY_P5_BOUND: Duration = Duration::from_secs(15);

const CAPABILITY_P5_FIELDS: [(&str, CapabilityGrammar); 4] = [
    ("image_id", CapabilityGrammar::ImageId),
    ("image_os", CapabilityGrammar::Os),
    ("image_arch", CapabilityGrammar::Arch),
    ("image_variant", CapabilityGrammar::Variant),
];

/// Strings only an unreduced endpoint would put in the record. The decoder refuses a record
/// holding any of them, so the test refuses to print one.
const CAPABILITY_UNREDUCED: [&str; 4] = ["://", "/pipe/", "\\pipe\\", ".sock"];

const CAPABILITY_ENDPOINT_CLASSES: [&str; 8] = [
    "unix-socket-path",
    "npipe-local-name-syntax",
    "REJECTED unix-malformed-syntax",
    "REJECTED npipe-non-local-syntax",
    "REJECTED tcp",
    "REJECTED ssh",
    "REJECTED other-scheme",
    "ENDPOINT_UNKNOWN",
];

const CAPABILITY_OUTCOMES: [&str; 7] = [
    "SPAWN_FAILED",
    "COMMAND_FAILED_SETTLED",
    "OUTPUT_LIMIT",
    "TIMEOUT",
    "SIGNAL",
    "EXITED_0",
    "EXITED_NONZERO",
];

const CAPABILITY_ROWS: [&str; 11] = [
    "ENDPOINT_UNKNOWN",
    "EXECUTABLE_ABSENT",
    "ENDPOINT_REJECTED",
    "SPAWN_FAILED",
    "COMMAND_FAILED_SETTLED",
    "TIMEOUT",
    "SIGNAL",
    "OUTPUT_LIMIT",
    "DAEMON_UNREACHABLE",
    "DAEMON_ERROR",
    "DAEMON_ANSWERED",
];

/// The contract's field grammars, as character-class checks: `version`
/// `^[0-9A-Za-z][0-9A-Za-z.+~-]{0,63}$`, `os` `^[a-z][a-z0-9]{0,15}$`, `arch`
/// `^[a-z0-9][a-z0-9_]{0,15}$`, `platform_name` `^[A-Za-z0-9][A-Za-z0-9 ._()+-]{0,63}$`,
/// `image_id` `^sha256:[0-9a-f]{64}$` and `variant` `^(v[0-9]{1,2})?$`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapabilityGrammar {
    Version,
    Os,
    Arch,
    PlatformName,
    ImageId,
    Variant,
}

impl CapabilityGrammar {
    fn admits(self, text: &str) -> bool {
        let bytes = text.as_bytes();
        let Some((&first, rest)) = bytes.split_first() else {
            return self == Self::Variant;
        };
        match self {
            Self::Version => {
                bytes.len() <= 64
                    && first.is_ascii_alphanumeric()
                    && rest
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || b".+~-".contains(b))
            }
            Self::Os => {
                bytes.len() <= 16
                    && first.is_ascii_lowercase()
                    && rest
                        .iter()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            }
            Self::Arch => {
                bytes.len() <= 16
                    && (first.is_ascii_lowercase() || first.is_ascii_digit())
                    && rest
                        .iter()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
            }
            Self::PlatformName => {
                bytes.len() <= 64
                    && first.is_ascii_alphanumeric()
                    && rest
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || b" ._()+-".contains(b))
            }
            Self::ImageId => text
                .strip_prefix("sha256:")
                .is_some_and(|hex| capability_lower_hex(hex, 64)),
            Self::Variant => {
                first == b'v'
                    && (1..=2).contains(&rest.len())
                    && rest.iter().all(u8::is_ascii_digit)
            }
        }
    }
}

/// One field's class: `VALID` with its value when in grammar (the variant grammar admits the
/// empty string), `FIELD_UNKNOWN` when empty or `<no value>`, and otherwise `MALFORMED`
/// with only the length and digest of its text.
fn capability_field(text: &str, grammar: CapabilityGrammar) -> serde_json::Value {
    if grammar.admits(text) {
        serde_json::json!({"class": "VALID", "value": text})
    } else if text.is_empty() || text == "<no value>" {
        serde_json::json!({"class": "FIELD_UNKNOWN"})
    } else {
        serde_json::json!({
            "class": "MALFORMED",
            "text_utf8_bytes": text.len(),
            "text_utf8_sha256": capability_sha256(text.as_bytes()),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapabilityNotOneRecord {
    Empty,
    Lines,
    ControlBytes,
}

impl CapabilityNotOneRecord {
    fn reason(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Lines => "not-one-record",
            Self::ControlBytes => "control-bytes",
        }
    }
}

/// The one record a command printed: one final CRLF or LF removed, then non-empty, with no
/// further line break and no other control byte. U+001F is admitted only where `separated`
/// says the format uses it between fields.
fn capability_one_record(text: &str, separated: bool) -> Result<&str, CapabilityNotOneRecord> {
    let record = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    if record.is_empty() {
        return Err(CapabilityNotOneRecord::Empty);
    }
    if record.contains(['\n', '\r']) {
        return Err(CapabilityNotOneRecord::Lines);
    }
    if record
        .chars()
        .any(|c| c.is_ascii_control() && !(separated && c == '\u{1f}'))
    {
        return Err(CapabilityNotOneRecord::ControlBytes);
    }
    Ok(record)
}

/// An endpoint reduced to its class. The spelling it was read from is never kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapabilityEndpoint {
    UnixSocketPath,
    NpipeLocalName,
    Rejected(&'static str),
    Unknown(&'static str),
}

impl CapabilityEndpoint {
    fn class(self) -> &'static str {
        match self {
            Self::UnixSocketPath => "unix-socket-path",
            Self::NpipeLocalName => "npipe-local-name-syntax",
            Self::Rejected(class) => class,
            Self::Unknown(_) => "ENDPOINT_UNKNOWN",
        }
    }

    fn reason(self) -> Option<&'static str> {
        match self {
            Self::Unknown(reason) => Some(reason),
            _ => None,
        }
    }
}

/// P2's record, or `DOCKER_HOST`'s value, reduced in memory: one exact record; then an exact
/// absolute Unix socket spelling or a local named-pipe spelling is accepted as a transport
/// class, every other scheme or malformed spelling is rejected, and what cannot be parsed
/// is unknown. Syntax only: the class is not proof of where the endpoint is.
fn capability_endpoint(text: &str) -> CapabilityEndpoint {
    let record = match capability_one_record(text, false) {
        Ok(record) => record,
        Err(why) => return CapabilityEndpoint::Unknown(why.reason()),
    };
    if record == "<no value>" {
        return CapabilityEndpoint::Unknown("no-value");
    }
    let Some((scheme, rest)) = record.split_once("://") else {
        return CapabilityEndpoint::Unknown("unparsed");
    };
    let mut letters = scheme.chars();
    let spelled = letters.next().is_some_and(|c| c.is_ascii_alphabetic())
        && letters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    if !spelled {
        return CapabilityEndpoint::Unknown("unparsed");
    }
    match scheme {
        "unix" if capability_absolute_path(rest) => CapabilityEndpoint::UnixSocketPath,
        "unix" => CapabilityEndpoint::Rejected("REJECTED unix-malformed-syntax"),
        "npipe"
            if rest
                .strip_prefix("//./pipe/")
                .is_some_and(capability_pipe_name) =>
        {
            CapabilityEndpoint::NpipeLocalName
        }
        "npipe" => CapabilityEndpoint::Rejected("REJECTED npipe-non-local-syntax"),
        "tcp" => CapabilityEndpoint::Rejected("REJECTED tcp"),
        "ssh" => CapabilityEndpoint::Rejected("REJECTED ssh"),
        _ => CapabilityEndpoint::Rejected("REJECTED other-scheme"),
    }
}

/// An exact absolute path: `/`-separated segments, none empty, `.` or `..`, each of
/// `[A-Za-z0-9._~+@%=,:-]`, and no trailing `/`.
fn capability_absolute_path(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(|inner| {
        !inner.is_empty()
            && inner.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment.chars().all(|c| {
                        c.is_ascii_alphanumeric()
                            || matches!(
                                c,
                                '.' | '_' | '~' | '+' | '@' | '%' | '=' | ',' | ':' | '-'
                            )
                    })
            })
    })
}

/// A local pipe's name after `//./pipe/`: one segment of `[A-Za-z0-9._-]`, at most 128 long.
fn capability_pipe_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// One process question of P2-P5: its id, the P5 reference it inspects, its arguments after
/// `docker`, and its bound.
struct CapabilityQuestion {
    id: &'static str,
    reference: Option<&'static str>,
    args: Vec<&'static str>,
    bound: Duration,
}

impl CapabilityQuestion {
    fn argv(&self) -> Vec<String> {
        std::iter::once(super::DOCKER_PROGRAM)
            .chain(self.args.iter().copied())
            .map(str::to_owned)
            .collect()
    }
}

/// P2, P3, P4 and the three P5 inspections, in the order the gates allow them.
fn capability_questions() -> Vec<CapabilityQuestion> {
    let mut questions = vec![
        CapabilityQuestion {
            id: "P2",
            reference: None,
            args: CAPABILITY_P2.to_vec(),
            bound: CAPABILITY_P2_BOUND,
        },
        CapabilityQuestion {
            id: "P3",
            reference: None,
            args: CAPABILITY_P3.to_vec(),
            bound: CAPABILITY_P3_BOUND,
        },
        CapabilityQuestion {
            id: "P4",
            reference: None,
            args: CAPABILITY_P4.to_vec(),
            bound: CAPABILITY_P4_BOUND,
        },
    ];
    for reference in CAPABILITY_P5_REFERENCES {
        questions.push(CapabilityQuestion {
            id: "P5",
            reference: Some(reference),
            args: vec![
                "image",
                "inspect",
                reference,
                "--format",
                CAPABILITY_P5_FORMAT,
            ],
            bound: CAPABILITY_P5_BOUND,
        });
    }
    questions
}

/// The fate of a process that returned no output. `Unresolved` never gets here: it fails the
/// observer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapabilityUnanswered {
    NeverStarted,
    Gone,
}

type CapabilityAnswer = Result<crate::agent::ProcessOutput, CapabilityUnanswered>;

/// What one bounded question returned, and the wall time the observer measured around it.
struct CapabilityAsked {
    answer: CapabilityAnswer,
    wall: Duration,
}

/// A settled answer: the process's output, the fate of one that returned none, or -- for a
/// process the product's supervision could not establish gone -- the observer's integrity
/// failure. The failure's error text is never kept: it can name what the record must not.
fn capability_settled(
    id: &str,
    outcome: Result<crate::agent::ProcessOutput, crate::agent::proc::ProcessFailure>,
) -> CapabilityAnswer {
    match outcome {
        Ok(output) => Ok(output),
        Err(failure) => match failure.fate {
            crate::error::ProcessFate::NeverStarted => Err(CapabilityUnanswered::NeverStarted),
            crate::error::ProcessFate::Gone => Err(CapabilityUnanswered::Gone),
            crate::error::ProcessFate::Unresolved => panic!(
                "OBSERVER_INTEGRITY_FAILURE: `{id}` ended its supervision without establishing \
                 its process gone (ProcessFate::Unresolved); no record is printed"
            ),
        },
    }
}

/// The process outcome, kept apart from what the command's text means.
fn capability_outcome(answer: &CapabilityAnswer) -> &'static str {
    match answer {
        Err(CapabilityUnanswered::NeverStarted) => "SPAWN_FAILED",
        Err(CapabilityUnanswered::Gone) => "COMMAND_FAILED_SETTLED",
        Ok(output) if output.output_limited => "OUTPUT_LIMIT",
        Ok(output) if output.timed_out => "TIMEOUT",
        Ok(output) => match output.code {
            None => "SIGNAL",
            Some(0) => "EXITED_0",
            Some(_) => "EXITED_NONZERO",
        },
    }
}

fn capability_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// A captured stream reduced to the length and digest of its text. The process API returns
/// text that drain decoded lossily, so this is the captured UTF-8, not the original bytes.
fn capability_text(text: &str) -> serde_json::Value {
    serde_json::json!({
        "text_utf8_bytes": text.len(),
        "text_utf8_sha256": capability_sha256(text.as_bytes()),
    })
}

/// A command's class, why it is that class when the reason is not the class itself, and
/// the fields it kept.
struct CapabilityVerdict {
    class: &'static str,
    reason: Option<&'static str>,
    fields: serde_json::Value,
}

/// One question that ran: its literal argv and bound, the process facts kept apart (result,
/// fate, exit, timeout, output limit, durations), the outcome class, the reduced streams, and
/// the command's verdict.
fn capability_asked_json(
    question: &CapabilityQuestion,
    asked: &CapabilityAsked,
    verdict: CapabilityVerdict,
) -> serde_json::Value {
    let (process, streams) = match &asked.answer {
        Ok(output) => (
            serde_json::json!({
                "result": "output",
                "fate": null,
                "exit_code": output.code,
                "timed_out": output.timed_out,
                "output_limited": output.output_limited,
                "duration_ms": capability_millis(output.duration),
                "wall_ms": capability_millis(asked.wall),
            }),
            serde_json::json!({
                "capture_representation": "utf8_lossy",
                "stdout": capability_text(&output.stdout),
                "stderr": capability_text(&output.stderr),
            }),
        ),
        Err(fate) => {
            let fate = match fate {
                CapabilityUnanswered::NeverStarted => "NeverStarted",
                CapabilityUnanswered::Gone => "Gone",
            };
            (
                serde_json::json!({
                    "result": "failure",
                    "fate": fate,
                    "exit_code": null,
                    "timed_out": null,
                    "output_limited": null,
                    "duration_ms": null,
                    "wall_ms": capability_millis(asked.wall),
                }),
                serde_json::json!({
                    "capture_representation": "utf8_lossy",
                    "stdout": null,
                    "stderr": null,
                }),
            )
        }
    };
    serde_json::json!({
        "id": question.id,
        "reference": question.reference,
        "argv": question.argv(),
        "bound_s": question.bound.as_secs(),
        "ran": true,
        "process": process,
        "outcome_class": capability_outcome(&asked.answer),
        "streams": streams,
        "class": verdict.class,
        "reason": verdict.reason,
        "fields": verdict.fields,
        "reduction_applied": true,
    })
}

/// A question its gate did not let run: listed with its literal argv, never asked.
fn capability_not_run_json(question: &CapabilityQuestion, gated_by: &str) -> serde_json::Value {
    serde_json::json!({
        "id": question.id,
        "reference": question.reference,
        "argv": question.argv(),
        "bound_s": question.bound.as_secs(),
        "ran": false,
        "class": "NOT_OBSERVED",
        "reason": format!("gated-by-{gated_by}"),
    })
}

fn capability_e0_json(both_selectors: bool) -> serde_json::Value {
    let (class, reason) = if both_selectors {
        ("ENDPOINT_UNKNOWN", Some("both-selectors-present"))
    } else {
        ("PROCEEDS", None)
    };
    serde_json::json!({
        "id": "E0",
        "kind": "in-process",
        "ran": true,
        "class": class,
        "reason": reason,
    })
}

fn capability_p1_json(present: Option<bool>) -> serde_json::Value {
    let (ran, class, reason) = match present {
        Some(true) => (true, "PRESENT", None),
        Some(false) => (true, "EXECUTABLE_ABSENT", None),
        None => (false, "NOT_OBSERVED", Some("gated-by-E0")),
    };
    serde_json::json!({
        "id": "P1",
        "kind": "in-process",
        "ran": ran,
        "present": present,
        "class": class,
        "reason": reason,
    })
}

/// The observer's entries and the facts its questions established.
#[derive(Default)]
struct CapabilityObserver {
    commands: Vec<serde_json::Value>,
    asked: usize,
    endpoint_transport: Option<&'static str>,
    metadata: Option<serde_json::Map<String, serde_json::Value>>,
    metadata_complete: Option<bool>,
    images: Vec<serde_json::Value>,
}

impl CapabilityObserver {
    /// One question through the product's bounded, contained and settled process path, the
    /// one `DockerCli::question` takes: `docker_command`, the Spawn/Terminate sites, no
    /// stdin, no leases, no stop predicate, no hooks.
    fn ask(&mut self, question: &CapabilityQuestion) -> CapabilityAsked {
        self.asked += 1;
        let began = Instant::now();
        let outcome = crate::agent::proc::run_with_timeout_classified(
            crate::topology::effects::ProcessSite::Spawn,
            crate::topology::effects::ProcessSite::Terminate,
            super::docker_command(&question.args),
            &[],
            None,
            question.bound,
            &[],
            &|| false,
            &mut crate::agent::proc::NoHooks,
        );
        let wall = began.elapsed();
        CapabilityAsked {
            answer: capability_settled(question.id, outcome),
            wall,
        }
    }

    fn gate(&mut self, questions: &[CapabilityQuestion], from: usize, gated_by: &str) {
        for question in &questions[from..] {
            self.commands
                .push(capability_not_run_json(question, gated_by));
        }
    }
}

/// The product's own reading of a failed question's diagnostic: unreachable only for one of
/// its seven shapes with no `error response from daemon:` line.
fn capability_daemon_class(stderr: &str) -> &'static str {
    if is_unreachable_diagnostic(stderr.trim()) {
        "DAEMON_UNREACHABLE"
    } else {
        "DAEMON_ERROR"
    }
}

/// Fields separated by U+001F in one record, each classified by its grammar; `None` when the
/// output is not one record of exactly that many fields.
fn capability_separated(
    text: &str,
    spec: &[(&str, CapabilityGrammar)],
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let record = capability_one_record(text, true).ok()?;
    let parts: Vec<&str> = record.split('\u{1f}').collect();
    (parts.len() == spec.len()).then(|| {
        spec.iter()
            .zip(parts)
            .map(|((name, grammar), part)| ((*name).to_owned(), capability_field(part, *grammar)))
            .collect()
    })
}

fn capability_all_valid(fields: &serde_json::Map<String, serde_json::Value>) -> bool {
    fields.values().all(|field| field["class"] == "VALID")
}

/// P3, the product's own probe: answered only with exit 0 and a version in grammar.
fn capability_p3(answer: &CapabilityAnswer) -> CapabilityVerdict {
    let outcome = capability_outcome(answer);
    let Ok(output) = answer else {
        return CapabilityVerdict {
            class: outcome,
            reason: None,
            fields: serde_json::json!({"server_version": "NOT_OBSERVED"}),
        };
    };
    let version = match capability_one_record(&output.stdout, false) {
        Ok(record) => capability_field(record, CapabilityGrammar::Version),
        Err(CapabilityNotOneRecord::Empty) => serde_json::json!({"class": "FIELD_UNKNOWN"}),
        Err(_) => capability_field(&output.stdout, CapabilityGrammar::Version),
    };
    let (class, reason) = match outcome {
        "EXITED_0" if version["class"] == "VALID" => ("DAEMON_ANSWERED", None),
        "EXITED_0" => ("DAEMON_ERROR", Some("exited-0-version-not-valid")),
        "EXITED_NONZERO" => (capability_daemon_class(&output.stderr), None),
        other => (other, None),
    };
    CapabilityVerdict {
        class,
        reason,
        fields: serde_json::json!({"server_version": version}),
    }
}

/// P4, asked only after P3 answered: complete when it exits 0 with seven fields all in
/// grammar, incomplete otherwise. Either way the earlier answer stands.
fn capability_p4(
    answer: &CapabilityAnswer,
) -> (
    CapabilityVerdict,
    Option<serde_json::Map<String, serde_json::Value>>,
) {
    let outcome = capability_outcome(answer);
    let (metadata, stderr_class) = match answer {
        Ok(output) => (
            capability_separated(&output.stdout, &CAPABILITY_P4_FIELDS),
            (outcome == "EXITED_NONZERO").then(|| capability_daemon_class(&output.stderr)),
        ),
        Err(_) => (None, None),
    };
    let complete = outcome == "EXITED_0" && metadata.as_ref().is_some_and(capability_all_valid);
    let (class, reason) = if complete {
        ("METADATA_COMPLETE", None)
    } else if outcome != "EXITED_0" {
        ("METADATA_INCOMPLETE", Some(outcome))
    } else if metadata.is_none() {
        ("METADATA_INCOMPLETE", Some("record-malformed"))
    } else {
        ("METADATA_INCOMPLETE", Some("fields-not-valid"))
    };
    let verdict = CapabilityVerdict {
        class,
        reason,
        fields: serde_json::json!({"metadata": metadata, "stderr_class": stderr_class}),
    };
    (verdict, metadata)
}

/// One P5 inspection: present only with exit 0 and four fields in grammar; absent only by the
/// product's own reading of the daemon's answer about this reference.
fn capability_p5(reference: &str, answer: &CapabilityAnswer) -> CapabilityVerdict {
    let outcome = capability_outcome(answer);
    let Ok(output) = answer else {
        return CapabilityVerdict {
            class: outcome,
            reason: None,
            fields: serde_json::json!({"image": null}),
        };
    };
    let image = capability_separated(&output.stdout, &CAPABILITY_P5_FIELDS);
    let (class, reason) = match outcome {
        "EXITED_0" if image.as_ref().is_some_and(capability_all_valid) => ("IMAGE_PRESENT", None),
        "EXITED_0" => ("IMAGE_ERROR", Some("exited-0-fields-not-valid")),
        "EXITED_NONZERO" if super::is_absent(reference, output.stderr.trim()) => {
            ("IMAGE_ABSENT", None)
        }
        "EXITED_NONZERO" => ("IMAGE_ERROR", None),
        other => (other, None),
    };
    CapabilityVerdict {
        class,
        reason,
        fields: serde_json::json!({"image": image}),
    }
}

/// E0, then P1-P5 under their gates. Returns the reduced selectors and the row: the first
/// terminal class, in order E0, P1, P2, P3, with its reason.
fn capability_observe(
    observer: &mut CapabilityObserver,
) -> (serde_json::Value, &'static str, Option<&'static str>) {
    let questions = capability_questions();

    // E0, by name only. DOCKER_HOST's value is classified here and dropped with this scope.
    let [host_name, context_name, config_name] = CAPABILITY_SELECTORS;
    let host =
        std::env::var_os(host_name).map(|value| capability_endpoint(&value.to_string_lossy()));
    let context = std::env::var_os(context_name).is_some();
    let config = std::env::var_os(config_name).is_some();
    let presence = |present: bool| if present { "present" } else { "absent" };
    let selectors = serde_json::json!({
        "DOCKER_HOST": presence(host.is_some()),
        "DOCKER_HOST_reduced_class": host.map(CapabilityEndpoint::class),
        "DOCKER_CONTEXT": presence(context),
        "DOCKER_CONFIG": presence(config),
    });
    let both = host.is_some() && context;
    observer.commands.push(capability_e0_json(both));
    if both {
        observer.commands.push(capability_p1_json(None));
        observer.gate(&questions, 0, "E0");
        return (
            selectors,
            "ENDPOINT_UNKNOWN",
            Some("both-selectors-present"),
        );
    }

    // P1, in process, as DockerCli::available asks it. The path is not kept.
    let present = crate::util::find_program(super::DOCKER_PROGRAM).is_some();
    observer.commands.push(capability_p1_json(Some(present)));
    if !present {
        observer.gate(&questions, 0, "P1");
        return (selectors, "EXECUTABLE_ABSENT", None);
    }

    // P2: the endpoint the CLI resolved, reduced in memory and cross-checked.
    let p2 = observer.ask(&questions[0]);
    let endpoint = match &p2.answer {
        Ok(output) if capability_outcome(&p2.answer) == "EXITED_0" => {
            capability_endpoint(&output.stdout)
        }
        _ => CapabilityEndpoint::Unknown(capability_outcome(&p2.answer)),
    };
    let agreement = host.map(|host| host.class() == endpoint.class());
    observer.endpoint_transport = Some(endpoint.class());
    observer.commands.push(capability_asked_json(
        &questions[0],
        &p2,
        CapabilityVerdict {
            class: endpoint.class(),
            reason: endpoint.reason(),
            fields: serde_json::json!({
                "endpoint_transport": endpoint.class(),
                "selector_agreement": agreement,
            }),
        },
    ));
    if let CapabilityEndpoint::Unknown(reason) = endpoint {
        observer.gate(&questions, 1, "P2");
        return (selectors, "ENDPOINT_UNKNOWN", Some(reason));
    }
    if agreement == Some(false) {
        observer.gate(&questions, 1, "P2");
        return (selectors, "ENDPOINT_UNKNOWN", Some("selector-disagreement"));
    }
    if let CapabilityEndpoint::Rejected(class) = endpoint {
        observer.gate(&questions, 1, "P2");
        return (selectors, "ENDPOINT_REJECTED", Some(class));
    }

    // P3: the daemon's answer, through the product's own probe and classifier.
    let p3 = observer.ask(&questions[1]);
    let verdict = capability_p3(&p3.answer);
    let (class, reason) = (verdict.class, verdict.reason);
    observer
        .commands
        .push(capability_asked_json(&questions[1], &p3, verdict));
    if class != "DAEMON_ANSWERED" {
        observer.gate(&questions, 2, "P3");
        return (selectors, class, reason);
    }

    // P4: selected client and daemon fields; their completeness is reported apart.
    let p4 = observer.ask(&questions[2]);
    let (verdict, metadata) = capability_p4(&p4.answer);
    observer.metadata_complete = Some(verdict.class == "METADATA_COMPLETE");
    observer.metadata = metadata;
    observer
        .commands
        .push(capability_asked_json(&questions[2], &p4, verdict));

    // P5: three literal references, inspected and never pulled.
    for question in &questions[3..] {
        let asked = observer.ask(question);
        let reference = question.reference.unwrap_or_default();
        let verdict = capability_p5(reference, &asked.answer);
        observer
            .images
            .push(serde_json::json!({"reference": reference, "class": verdict.class}));
        observer
            .commands
            .push(capability_asked_json(question, &asked, verdict));
    }
    (selectors, "DAEMON_ANSWERED", None)
}

/// The whole record: the binding, the reduced selectors, every command in order, the row, the
/// image sub-rows, and the platform facts kept apart.
fn capability_record(
    binding: serde_json::Value,
    selectors: serde_json::Value,
    observer: &CapabilityObserver,
    class: &str,
    reason: Option<&str>,
) -> serde_json::Value {
    let fact = |name: &str| {
        observer
            .metadata
            .as_ref()
            .and_then(|fields| fields.get(name))
            .cloned()
            .unwrap_or_else(|| serde_json::json!("NOT_OBSERVED"))
    };
    let images: Vec<serde_json::Value> = if observer.images.is_empty() {
        CAPABILITY_P5_REFERENCES
            .iter()
            .map(|reference| serde_json::json!({"reference": reference, "class": "NOT_OBSERVED"}))
            .collect()
    } else {
        observer.images.clone()
    };
    let role = if std::env::consts::OS == "linux" {
        "CONTROL"
    } else {
        "OBSERVATION"
    };
    let metadata = match observer.metadata_complete {
        Some(true) => "COMPLETE",
        Some(false) => "INCOMPLETE",
        None => "NOT_OBSERVED",
    };
    serde_json::json!({
        "record_kind": CAPABILITY_RECORD_KIND,
        "protocol_version": CAPABILITY_PROTOCOL_VERSION,
        "test": CAPABILITY_TEST,
        "binding": binding,
        "selectors": selectors,
        "commands": observer.commands,
        "docker_commands_asked": observer.asked,
        "row": {"class": class, "reason": reason, "role": role},
        "daemon_metadata": metadata,
        "images": images,
        "platform": {
            "coordinator_os": std::env::consts::OS,
            "coordinator_arch": std::env::consts::ARCH,
            "client_os": fact("client_os"),
            "client_arch": fact("client_arch"),
            "daemon_os": fact("daemon_os"),
            "daemon_arch": fact("daemon_arch"),
            "daemon_platform_name": fact("daemon_platform_name"),
            "endpoint_transport": observer.endpoint_transport.unwrap_or("NOT_OBSERVED"),
            "execution_location": "NOT_ESTABLISHED",
        },
        "m2_effect": "NONE",
        "scope": {
            "questions": "read-only questions to the container CLI and, through it, its daemon: \
                          E0 and P1-P5 of the version-2 contract, each through the product's \
                          bounded process path; no pull, create, start or configuration",
            "reduction": "endpoint-sensitive output is classified in memory; the record keeps \
                          classes, grammar-checked fields, and UTF-8 text lengths and SHA-256 \
                          digests (capture_representation utf8_lossy), never an endpoint, a \
                          path, a context name or diagnostic text",
            "limits": "a capability class is an observation, not M2 acceptance, N/A or a \
                       waiver; endpoint_transport is syntax, not proof of a physical machine; \
                       execution_location is NOT_ESTABLISHED; a Linux row is an observer \
                       CONTROL",
        },
    })
}

fn capability_sha256(bytes: &[u8]) -> String {
    format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes))
}

fn capability_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

fn capability_lower_hex(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn capability_object_id(text: &str) -> bool {
    capability_lower_hex(text, 40) || capability_lower_hex(text, 64)
}

/// Git in the checkout this test binary was compiled from, with [`CAPABILITY_GIT_CONTEXT`]
/// removed, through the same bounded process path. Anything but exit 0 is a binding failure.
fn capability_git(args: &[&str]) -> String {
    let mut spec = CommandSpec::new("git")
        .arg("-C")
        .arg(env!("CARGO_MANIFEST_DIR"));
    for arg in args {
        spec = spec.arg(*arg);
    }
    let mut git = host::test_support::build_command(&spec);
    for name in CAPABILITY_GIT_CONTEXT {
        git.env_remove(name);
    }
    let outcome = crate::agent::proc::run_with_timeout_classified(
        crate::topology::effects::ProcessSite::Spawn,
        crate::topology::effects::ProcessSite::Terminate,
        git,
        &[],
        None,
        CAPABILITY_GIT_BOUND,
        &[],
        &|| false,
        &mut crate::agent::proc::NoHooks,
    );
    let answer = capability_settled("git", outcome);
    match &answer {
        Ok(output) if capability_outcome(&answer) == "EXITED_0" => output.stdout.clone(),
        _ => panic!(
            "OBSERVER_INTEGRITY_FAILURE: binding: `git {}` in the harness checkout ended {}",
            args.join(" "),
            capability_outcome(&answer)
        ),
    }
}

/// The running test binary's SHA-256 and length, streamed, and checked against its length on
/// disk. Its path is not kept.
fn capability_current_exe() -> (String, u64) {
    use std::io::Read as _;

    let exe = std::env::current_exe()
        .expect("OBSERVER_INTEGRITY_FAILURE: binding: the test binary's own path");
    let mut file = fs::File::open(&exe)
        .expect("OBSERVER_INTEGRITY_FAILURE: binding: the test binary opens for reading");
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    let mut buffer = vec![0_u8; 1 << 20];
    let mut bytes: u64 = 0;
    loop {
        let read = file
            .read(&mut buffer)
            .expect("OBSERVER_INTEGRITY_FAILURE: binding: the test binary reads");
        if read == 0 {
            break;
        }
        sha2::Digest::update(&mut hasher, &buffer[..read]);
        bytes += u64::try_from(read).expect("one read fits in u64");
    }
    let on_disk = fs::metadata(&exe)
        .expect("OBSERVER_INTEGRITY_FAILURE: binding: the test binary's metadata")
        .len();
    assert_eq!(
        bytes, on_disk,
        "OBSERVER_INTEGRITY_FAILURE: binding: the whole test binary was hashed"
    );
    (format!("{:x}", sha2::Digest::finalize(hasher)), bytes)
}

/// Source head and tree, the test binary, the crate version and the allowlisted CI fields. A
/// `RUNNER_OS` naming another OS than this binary's is a binding failure; `GITHUB_SHA` is
/// provenance only, its equality with the head recorded and never required.
fn capability_binding() -> serde_json::Value {
    let head = capability_git(&["rev-parse", "HEAD"]).trim().to_owned();
    let tree = capability_git(&["rev-parse", "HEAD^{tree}"])
        .trim()
        .to_owned();
    let status = capability_git(&[
        "--no-optional-locks",
        "status",
        "--porcelain",
        "--untracked-files=no",
    ]);
    assert!(
        capability_object_id(&head) && capability_object_id(&tree),
        "OBSERVER_INTEGRITY_FAILURE: binding: the harness checkout's HEAD or tree is not an \
         object id"
    );
    let (exe_sha256, exe_bytes) = capability_current_exe();
    let mut variables = serde_json::Map::new();
    for name in CAPABILITY_CI_VARIABLES {
        let value = std::env::var_os(name).map_or(serde_json::Value::Null, |value| {
            serde_json::Value::String(value.to_string_lossy().into_owned())
        });
        variables.insert(name.to_owned(), value);
    }
    let runner_os_agrees = variables
        .get("RUNNER_OS")
        .and_then(serde_json::Value::as_str)
        .map(|os| os.eq_ignore_ascii_case(std::env::consts::OS));
    assert!(
        runner_os_agrees != Some(false),
        "OBSERVER_INTEGRITY_FAILURE: binding: RUNNER_OS names another OS than the one this \
         test binary was built for"
    );
    let github_sha_equals_source_head = variables
        .get("GITHUB_SHA")
        .and_then(serde_json::Value::as_str)
        .map(|sha| sha == head);
    let state = if variables.values().any(|value| !value.is_null()) {
        "present"
    } else {
        "absent"
    };
    let tracked_changes = !status.trim().is_empty();
    serde_json::json!({
        "source_head": head,
        "source_tree": tree,
        "source_tracked_changes": tracked_changes,
        "test_exe_sha256": exe_sha256,
        "test_exe_bytes": exe_bytes,
        "crate_version": env!("CARGO_PKG_VERSION"),
        "ci": {"state": state, "variables": variables},
        "runner_os_agrees": runner_os_agrees,
        "github_sha_equals_source_head": github_sha_equals_source_head,
    })
}

/// The record's bytes as numbered lines, PR355's framing under this record's marker: a
/// `BEGIN` summary, one line of [`CAPABILITY_CHUNK`] bytes in lowercase hex per chunk, and an
/// `END` summary repeating the `BEGIN` one. The summary is the tag (the digest's first
/// sixteen characters, which every chunk line repeats), the chunk count, the byte count and
/// the whole record's SHA-256.
fn capability_frame(record: &[u8]) -> String {
    let digest = capability_sha256(record);
    let tag = &digest[..16];
    let chunks: Vec<&[u8]> = record.chunks(CAPABILITY_CHUNK).collect();
    let summary = format!("{tag} {} {} {digest}", chunks.len(), record.len());
    let mut lines = vec![format!(
        "{CAPABILITY_MARKER} {CAPABILITY_FRAMING} BEGIN {summary}"
    )];
    lines.extend(chunks.iter().enumerate().map(|(index, chunk)| {
        format!(
            "{CAPABILITY_MARKER} {CAPABILITY_FRAMING} {tag} {} {}",
            index + 1,
            capability_hex(chunk)
        )
    }));
    lines.push(format!(
        "{CAPABILITY_MARKER} {CAPABILITY_FRAMING} END {summary}"
    ));
    lines.join("\n") + "\n"
}

/// Why the decoder refused: fixed text with counts and indices, never the record's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CapabilityRefusal(String);

fn capability_refused<T>(why: impl Into<String>) -> Result<T, CapabilityRefusal> {
    Err(CapabilityRefusal(why.into()))
}

fn capability_require(ok: bool, what: &str) -> Result<(), CapabilityRefusal> {
    if ok {
        Ok(())
    } else {
        capability_refused(format!("{what} is not what the protocol fixes"))
    }
}

fn capability_count(text: &str) -> Option<usize> {
    let decimal = !text.is_empty()
        && text.len() <= 12
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    if !decimal {
        return None;
    }
    text.parse().ok()
}

fn capability_unhex(hex: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    if hex.len() % 2 == 1 {
        return None;
    }
    hex.as_bytes()
        .chunks(2)
        .map(|pair| Some((digit(pair[0])? << 4) | digit(pair[1])?))
        .collect()
}

/// The decode procedure: the stream's frame lines (a marker anywhere but at the start of a
/// line refuses), `BEGIN` first and `END` last with one summary, chunk `k` at position `k`
/// with the tag and its exact length, the reconstruction's length and SHA-256, strict JSON
/// in its canonical serialization, no unreduced endpoint string, and the record's shape.
fn capability_decode(stream: &str) -> Result<serde_json::Value, CapabilityRefusal> {
    let mut frame: Vec<Vec<&str>> = Vec::new();
    for line in stream.split('\n') {
        if line.split(' ').next() == Some(CAPABILITY_MARKER) {
            frame.push(line.split(' ').collect());
        } else if line.contains(CAPABILITY_MARKER) {
            return capability_refused(
                "a frame marker stands somewhere other than the start of a line",
            );
        }
    }
    let [begin, chunk_lines @ .., end] = frame.as_slice() else {
        return capability_refused("the stream holds fewer than two frame lines");
    };
    if begin.len() != 7 || begin[1] != CAPABILITY_FRAMING || begin[2] != "BEGIN" {
        return capability_refused("the first frame line is not a v1 BEGIN summary");
    }
    if end.len() != 7 || end[1] != CAPABILITY_FRAMING || end[2] != "END" {
        return capability_refused("the last frame line is not a v1 END summary");
    }
    if begin[3..] != end[3..] {
        return capability_refused("the BEGIN and END summaries differ");
    }
    let (tag, digest) = (begin[3], begin[6]);
    let (Some(chunks), Some(bytes)) = (capability_count(begin[4]), capability_count(begin[5]))
    else {
        return capability_refused("the summary's chunk or byte count is not a decimal number");
    };
    if !capability_lower_hex(tag, 16)
        || !capability_lower_hex(digest, 64)
        || !digest.starts_with(tag)
    {
        return capability_refused(
            "the summary's tag or digest is not lowercase hex, or the tag does not open the \
             digest",
        );
    }
    if bytes == 0 || chunks != bytes.div_ceil(CAPABILITY_CHUNK) || chunks != chunk_lines.len() {
        return capability_refused(format!(
            "the summary declares {chunks} chunk(s) of {bytes} byte(s) and the stream holds {} \
             chunk line(s)",
            chunk_lines.len()
        ));
    }
    let mut record = Vec::with_capacity(bytes);
    for (position, line) in chunk_lines.iter().enumerate() {
        let index = position + 1;
        if line.len() != 5
            || line[1] != CAPABILITY_FRAMING
            || line[2] != tag
            || line[3] != index.to_string()
        {
            return capability_refused(format!(
                "frame line {index} is not chunk {index} of this record"
            ));
        }
        let expected = if index < chunks {
            2 * CAPABILITY_CHUNK
        } else {
            2 * (bytes - (chunks - 1) * CAPABILITY_CHUNK)
        };
        if line[4].len() != expected {
            return capability_refused(format!(
                "chunk {index} is not {expected} hex characters long"
            ));
        }
        let Some(decoded) = capability_unhex(line[4]) else {
            return capability_refused(format!(
                "chunk {index} holds a character that is not lowercase hex"
            ));
        };
        record.extend(decoded);
    }
    if record.len() != bytes || capability_sha256(&record) != digest {
        return capability_refused("the reconstruction's length or SHA-256 is not the summary's");
    }
    let Ok(text) = std::str::from_utf8(&record) else {
        return capability_refused("the record is not UTF-8");
    };
    if CAPABILITY_UNREDUCED
        .iter()
        .any(|unreduced| text.contains(unreduced))
    {
        return capability_refused("the record holds a string only an unreduced endpoint would");
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return capability_refused("the record is not JSON");
    };
    if serde_json::to_vec(&value).ok().as_deref() != Some(record.as_slice()) {
        return capability_refused(
            "the record is not in its canonical serialization (key order, spacing or a \
             duplicated key)",
        );
    }
    capability_validate(&value)?;
    Ok(value)
}

/// An object with exactly `keys`; `what` names it in a refusal, never its content.
fn capability_object<'a>(
    value: &'a serde_json::Value,
    keys: &[&str],
    what: &str,
) -> Result<&'a serde_json::Map<String, serde_json::Value>, CapabilityRefusal> {
    match value.as_object() {
        Some(map) if map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key)) => {
            Ok(map)
        }
        _ => capability_refused(format!("{what} is not an object with exactly its fields")),
    }
}

/// A field object as [`capability_field`] makes it: `VALID` with a value in `grammar`,
/// `FIELD_UNKNOWN`, or `MALFORMED` with a length and a digest.
fn capability_field_ok(field: &serde_json::Value, grammar: CapabilityGrammar) -> bool {
    let Some(object) = field.as_object() else {
        return false;
    };
    match object.get("class").and_then(serde_json::Value::as_str) {
        Some("VALID") => {
            object.len() == 2
                && object
                    .get("value")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|value| grammar.admits(value))
        }
        Some("FIELD_UNKNOWN") => object.len() == 1,
        Some("MALFORMED") => object.len() == 3 && capability_digest_ok(field),
        _ => false,
    }
}

fn capability_digest_ok(value: &serde_json::Value) -> bool {
    value
        .get("text_utf8_bytes")
        .is_some_and(serde_json::Value::is_u64)
        && value
            .get("text_utf8_sha256")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|digest| capability_lower_hex(digest, 64))
}

/// Fields separated in one record, as [`capability_separated`] makes them, or null.
fn capability_fields_ok(fields: &serde_json::Value, spec: &[(&str, CapabilityGrammar)]) -> bool {
    fields.is_null()
        || fields.as_object().is_some_and(|map| {
            map.len() == spec.len()
                && spec.iter().all(|(name, grammar)| {
                    map.get(*name)
                        .is_some_and(|f| capability_field_ok(f, *grammar))
                })
        })
}

/// One process question's entry: its literal argv and bound, and -- when it ran -- process
/// facts consistent with its outcome class, reduced streams, and a class and fields its
/// command can have.
fn capability_command_ok(
    question: &CapabilityQuestion,
    entry: &serde_json::Value,
) -> Result<(), CapabilityRefusal> {
    let what = question.id;
    let same = |map: &serde_json::Map<String, serde_json::Value>| {
        map["id"] == question.id
            && map["argv"] == serde_json::json!(question.argv())
            && map["bound_s"] == question.bound.as_secs()
            && match question.reference {
                Some(reference) => map["reference"] == reference,
                None => map["reference"].is_null(),
            }
    };
    if entry.get("ran") == Some(&serde_json::Value::Bool(false)) {
        let map = capability_object(
            entry,
            &[
                "argv",
                "bound_s",
                "class",
                "id",
                "ran",
                "reason",
                "reference",
            ],
            what,
        )?;
        return capability_require(
            same(map)
                && map["class"] == "NOT_OBSERVED"
                && map["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.starts_with("gated-by-")),
            what,
        );
    }
    let map = capability_object(
        entry,
        &[
            "argv",
            "bound_s",
            "class",
            "fields",
            "id",
            "outcome_class",
            "process",
            "ran",
            "reason",
            "reduction_applied",
            "reference",
            "streams",
        ],
        what,
    )?;
    let process = capability_object(
        &map["process"],
        &[
            "duration_ms",
            "exit_code",
            "fate",
            "output_limited",
            "result",
            "timed_out",
            "wall_ms",
        ],
        what,
    )?;
    let streams = capability_object(
        &map["streams"],
        &["capture_representation", "stderr", "stdout"],
        what,
    )?;
    let digest = |value: &serde_json::Value| {
        value.as_object().is_some_and(|map| map.len() == 2) && capability_digest_ok(value)
    };
    let derived = match process["result"].as_str() {
        Some("output")
            if process["fate"].is_null()
                && process["duration_ms"].is_u64()
                && digest(&streams["stdout"])
                && digest(&streams["stderr"]) =>
        {
            match (
                process["output_limited"].as_bool(),
                process["timed_out"].as_bool(),
                &process["exit_code"],
            ) {
                (Some(true), Some(_), code) if code.is_null() || code.is_i64() => {
                    Some("OUTPUT_LIMIT")
                }
                (Some(false), Some(true), code) if code.is_null() || code.is_i64() => {
                    Some("TIMEOUT")
                }
                (Some(false), Some(false), code) if code.is_null() => Some("SIGNAL"),
                (Some(false), Some(false), code) if code == 0 => Some("EXITED_0"),
                (Some(false), Some(false), code) if code.is_i64() => Some("EXITED_NONZERO"),
                _ => None,
            }
        }
        Some("failure")
            if process["exit_code"].is_null()
                && process["timed_out"].is_null()
                && process["output_limited"].is_null()
                && process["duration_ms"].is_null()
                && streams["stdout"].is_null()
                && streams["stderr"].is_null() =>
        {
            match process["fate"].as_str() {
                Some("NeverStarted") => Some("SPAWN_FAILED"),
                Some("Gone") => Some("COMMAND_FAILED_SETTLED"),
                _ => None,
            }
        }
        _ => None,
    };
    let outcome = map["outcome_class"].as_str();
    capability_require(
        same(map)
            && map["ran"] == true
            && map["reduction_applied"] == true
            && streams["capture_representation"] == "utf8_lossy"
            && process["wall_ms"].is_u64()
            && derived.is_some()
            && derived == outcome
            && (map["reason"].is_null() || map["reason"].is_string()),
        what,
    )?;
    let class = map["class"].as_str().unwrap_or_default();
    let fields = &map["fields"];
    let not_exited = outcome.is_some_and(|outcome| !outcome.starts_with("EXITED"));
    let fits = match question.id {
        "P2" => {
            CAPABILITY_ENDPOINT_CLASSES.contains(&class)
                && capability_object(fields, &["endpoint_transport", "selector_agreement"], what)
                    .is_ok_and(|fields| {
                        fields["endpoint_transport"] == class
                            && (fields["selector_agreement"].is_null()
                                || fields["selector_agreement"].is_boolean())
                    })
        }
        "P3" => {
            (["DAEMON_ANSWERED", "DAEMON_UNREACHABLE", "DAEMON_ERROR"].contains(&class)
                || (not_exited && Some(class) == outcome))
                && capability_object(fields, &["server_version"], what).is_ok_and(|fields| {
                    fields["server_version"] == "NOT_OBSERVED"
                        || capability_field_ok(
                            &fields["server_version"],
                            CapabilityGrammar::Version,
                        )
                })
        }
        "P4" => {
            ["METADATA_COMPLETE", "METADATA_INCOMPLETE"].contains(&class)
                && capability_object(fields, &["metadata", "stderr_class"], what).is_ok_and(
                    |fields| {
                        capability_fields_ok(&fields["metadata"], &CAPABILITY_P4_FIELDS)
                            && (fields["stderr_class"].is_null()
                                || fields["stderr_class"] == "DAEMON_UNREACHABLE"
                                || fields["stderr_class"] == "DAEMON_ERROR")
                    },
                )
        }
        _ => {
            (["IMAGE_PRESENT", "IMAGE_ABSENT", "IMAGE_ERROR"].contains(&class)
                || (not_exited && Some(class) == outcome))
                && capability_object(fields, &["image"], what).is_ok_and(|fields| {
                    capability_fields_ok(&fields["image"], &CAPABILITY_P5_FIELDS)
                })
        }
    };
    capability_require(fits, what)
}

/// The record's shape: its constants, binding, selectors, every command, the row, the images
/// and the platform facts, each field a value its grammar admits.
fn capability_validate(record: &serde_json::Value) -> Result<(), CapabilityRefusal> {
    let top = capability_object(
        record,
        &[
            "binding",
            "commands",
            "daemon_metadata",
            "docker_commands_asked",
            "images",
            "m2_effect",
            "platform",
            "protocol_version",
            "record_kind",
            "row",
            "scope",
            "selectors",
            "test",
        ],
        "the record",
    )?;
    capability_require(
        top["record_kind"] == CAPABILITY_RECORD_KIND
            && top["protocol_version"] == CAPABILITY_PROTOCOL_VERSION
            && top["test"] == CAPABILITY_TEST
            && top["m2_effect"] == "NONE",
        "the record's kind, protocol version, test or M2 effect",
    )?;

    let binding = capability_object(
        &top["binding"],
        &[
            "ci",
            "crate_version",
            "github_sha_equals_source_head",
            "runner_os_agrees",
            "source_head",
            "source_tracked_changes",
            "source_tree",
            "test_exe_bytes",
            "test_exe_sha256",
        ],
        "the binding",
    )?;
    capability_require(
        binding["source_head"]
            .as_str()
            .is_some_and(capability_object_id)
            && binding["source_tree"]
                .as_str()
                .is_some_and(capability_object_id)
            && binding["source_tracked_changes"].is_boolean()
            && binding["test_exe_sha256"]
                .as_str()
                .is_some_and(|digest| capability_lower_hex(digest, 64))
            && binding["test_exe_bytes"]
                .as_u64()
                .is_some_and(|bytes| bytes > 0)
            && binding["crate_version"]
                .as_str()
                .is_some_and(|version| CapabilityGrammar::Version.admits(version))
            && (binding["runner_os_agrees"].is_null() || binding["runner_os_agrees"] == true)
            && (binding["github_sha_equals_source_head"].is_null()
                || binding["github_sha_equals_source_head"].is_boolean()),
        "the binding's head, tree, executable, crate version or provenance flags",
    )?;
    let ci = capability_object(&binding["ci"], &["state", "variables"], "the CI provenance")?;
    let variables = capability_object(&ci["variables"], &CAPABILITY_CI_VARIABLES, "the CI fields")?;
    let set = variables.values().filter(|value| !value.is_null()).count();
    capability_require(
        variables
            .values()
            .all(|value| value.is_null() || value.is_string())
            && ci["state"] == if set > 0 { "present" } else { "absent" },
        "the CI provenance's state or fields",
    )?;

    let selectors = capability_object(
        &top["selectors"],
        &[
            "DOCKER_CONFIG",
            "DOCKER_CONTEXT",
            "DOCKER_HOST",
            "DOCKER_HOST_reduced_class",
        ],
        "the selectors",
    )?;
    let presence = |value: &serde_json::Value| value == "present" || value == "absent";
    let reduced = &selectors["DOCKER_HOST_reduced_class"];
    capability_require(
        presence(&selectors["DOCKER_HOST"])
            && presence(&selectors["DOCKER_CONTEXT"])
            && presence(&selectors["DOCKER_CONFIG"])
            && if selectors["DOCKER_HOST"] == "present" {
                reduced
                    .as_str()
                    .is_some_and(|class| CAPABILITY_ENDPOINT_CLASSES.contains(&class))
            } else {
                reduced.is_null()
            },
        "the selectors' presence or DOCKER_HOST's reduced class",
    )?;

    let questions = capability_questions();
    let Some(commands) = top["commands"]
        .as_array()
        .filter(|commands| commands.len() == 2 + questions.len())
    else {
        return capability_refused("the record does not list E0, P1 and six questions");
    };
    let e0 = capability_object(
        &commands[0],
        &["class", "id", "kind", "ran", "reason"],
        "E0",
    )?;
    capability_require(
        e0["id"] == "E0"
            && e0["kind"] == "in-process"
            && e0["ran"] == true
            && ((e0["class"] == "PROCEEDS" && e0["reason"].is_null())
                || (e0["class"] == "ENDPOINT_UNKNOWN" && e0["reason"] == "both-selectors-present")),
        "E0",
    )?;
    let p1 = capability_object(
        &commands[1],
        &["class", "id", "kind", "present", "ran", "reason"],
        "P1",
    )?;
    capability_require(
        p1["id"] == "P1"
            && p1["kind"] == "in-process"
            && match (p1["ran"].as_bool(), p1["class"].as_str()) {
                (Some(true), Some("PRESENT")) => p1["present"] == true && p1["reason"].is_null(),
                (Some(true), Some("EXECUTABLE_ABSENT")) => {
                    p1["present"] == false && p1["reason"].is_null()
                }
                (Some(false), Some("NOT_OBSERVED")) => {
                    p1["present"].is_null() && p1["reason"] == "gated-by-E0"
                }
                _ => false,
            },
        "P1",
    )?;
    for (question, entry) in questions.iter().zip(&commands[2..]) {
        capability_command_ok(question, entry)?;
    }

    let row = capability_object(&top["row"], &["class", "reason", "role"], "the row")?;
    capability_require(
        row["class"]
            .as_str()
            .is_some_and(|class| CAPABILITY_ROWS.contains(&class))
            && (row["role"] == "CONTROL" || row["role"] == "OBSERVATION")
            && (row["reason"].is_null() || row["reason"].is_string()),
        "the row",
    )?;
    capability_require(
        top["daemon_metadata"]
            .as_str()
            .is_some_and(|metadata| ["COMPLETE", "INCOMPLETE", "NOT_OBSERVED"].contains(&metadata))
            && top["docker_commands_asked"]
                .as_u64()
                .is_some_and(|asked| asked <= 6),
        "the daemon metadata status or the count of questions asked",
    )?;
    let Some(images) = top["images"].as_array().filter(|images| images.len() == 3) else {
        return capability_refused("the record does not list the three image references");
    };
    for (image, reference) in images.iter().zip(CAPABILITY_P5_REFERENCES) {
        let image = capability_object(image, &["class", "reference"], "an image sub-row")?;
        capability_require(
            image["reference"] == reference
                && image["class"].as_str().is_some_and(|class| {
                    [
                        "IMAGE_PRESENT",
                        "IMAGE_ABSENT",
                        "IMAGE_ERROR",
                        "NOT_OBSERVED",
                    ]
                    .contains(&class)
                        || CAPABILITY_OUTCOMES.contains(&class)
                }),
            "an image sub-row",
        )?;
    }

    let platform = capability_object(
        &top["platform"],
        &[
            "client_arch",
            "client_os",
            "coordinator_arch",
            "coordinator_os",
            "daemon_arch",
            "daemon_os",
            "daemon_platform_name",
            "endpoint_transport",
            "execution_location",
        ],
        "the platform facts",
    )?;
    capability_require(
        platform["execution_location"] == "NOT_ESTABLISHED"
            && platform["coordinator_os"] == std::env::consts::OS
            && platform["coordinator_arch"]
                .as_str()
                .is_some_and(|arch| CapabilityGrammar::Arch.admits(arch))
            && (platform["endpoint_transport"] == "NOT_OBSERVED"
                || platform["endpoint_transport"]
                    .as_str()
                    .is_some_and(|class| CAPABILITY_ENDPOINT_CLASSES.contains(&class))),
        "the platform facts",
    )?;
    for (name, grammar) in [
        ("client_os", CapabilityGrammar::Os),
        ("client_arch", CapabilityGrammar::Arch),
        ("daemon_os", CapabilityGrammar::Os),
        ("daemon_arch", CapabilityGrammar::Arch),
        ("daemon_platform_name", CapabilityGrammar::PlatformName),
    ] {
        capability_require(
            platform[name] == "NOT_OBSERVED" || capability_field_ok(&platform[name], grammar),
            "a platform fact read from P4",
        )?;
    }
    capability_require(
        top["scope"]
            .as_object()
            .is_some_and(|scope| scope.values().all(serde_json::Value::is_string)),
        "the scope statements",
    )
}

/// The observation command's stream as libtest printed it: exactly one `running 1 test`,
/// one summary and it `ok. 1 passed; 0 failed; 0 ignored;`, and the named test's pass line
/// once.
fn capability_stream_verdict(stream: &str) -> Result<(), CapabilityRefusal> {
    let lines: Vec<&str> = stream.split('\n').collect();
    let count = |wanted: &dyn Fn(&str) -> bool| lines.iter().filter(|line| wanted(line)).count();
    if count(&|line| line == "running 1 test") != 1 {
        return capability_refused("the stream does not run exactly one test");
    }
    if count(&|line| line.starts_with("test result:")) != 1
        || count(&|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored; ")) != 1
    {
        return capability_refused(
            "the stream's one summary is not `ok. 1 passed; 0 failed; 0 ignored;`",
        );
    }
    if count(&|line| line == CAPABILITY_PASS_LINE) != 1 {
        return capability_refused("the stream does not hold the observation's pass line once");
    }
    Ok(())
}

/// G7's container capability observation (root direction `ecf15a9c`, contract version 2 under
/// root audit 2). E0 and P1-P5 run in order under their gates through the product's process
/// path; every endpoint-sensitive answer is reduced in memory; the binding names the source,
/// the test binary and the allowlisted CI fields. The record's own decoder must accept the
/// frame before a byte is printed. Every capability class passes; an unresolved process, a
/// binding failure or a refused record fails the test with no record printed.
#[test]
#[ignore = "container capability observation record: run only by CI's observation step, which \
            selects it by its exact name after the native host acceptance record"]
fn container_capability_record() {
    use std::io::Write as _;

    let binding = capability_binding();
    let mut observer = CapabilityObserver::default();
    let (selectors, class, reason) = capability_observe(&mut observer);
    let record = capability_record(binding, selectors, &observer, class, reason);
    let bytes =
        serde_json::to_vec(&record).expect("OBSERVER_INTEGRITY_FAILURE: the record serializes");
    let frame = capability_frame(&bytes);
    match capability_decode(&frame) {
        Ok(decoded) => assert!(
            decoded == record,
            "OBSERVER_INTEGRITY_FAILURE: the record's own decoder reconstructed another record"
        ),
        Err(refusal) => panic!(
            "OBSERVER_INTEGRITY_FAILURE: the record's own decoder refused it ({}); no record is \
             printed",
            refusal.0
        ),
    }
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(frame.as_bytes())
        .expect("the record reaches stdout");
    stdout.flush().expect("the record is flushed");
}

#[test]
fn the_capability_endpoint_classifier_accepts_only_exact_local_spellings() {
    let cases: [(&str, &str, Option<&str>); 31] = [
        ("unix:///var/run/docker.sock\n", "unix-socket-path", None),
        ("unix:///var/run/docker.sock\r\n", "unix-socket-path", None),
        ("unix:///var/run/docker.sock", "unix-socket-path", None),
        (
            "unix:///Users/runner/.colima/default/docker.sock\n",
            "unix-socket-path",
            None,
        ),
        (
            "npipe:////./pipe/docker_engine\n",
            "npipe-local-name-syntax",
            None,
        ),
        (
            "npipe:////./pipe/dockerDesktopLinuxEngine\r\n",
            "npipe-local-name-syntax",
            None,
        ),
        (
            "npipe:////server/pipe/docker_engine\n",
            "REJECTED npipe-non-local-syntax",
            None,
        ),
        (
            "npipe://./pipe/docker_engine\n",
            "REJECTED npipe-non-local-syntax",
            None,
        ),
        (
            "npipe:////./pipe/\n",
            "REJECTED npipe-non-local-syntax",
            None,
        ),
        (
            "npipe:////./pipe/a/b\n",
            "REJECTED npipe-non-local-syntax",
            None,
        ),
        (
            "unix://var/run/docker.sock\n",
            "REJECTED unix-malformed-syntax",
            None,
        ),
        ("unix:///\n", "REJECTED unix-malformed-syntax", None),
        ("unix:///var/run/\n", "REJECTED unix-malformed-syntax", None),
        (
            "unix:///var//docker.sock\n",
            "REJECTED unix-malformed-syntax",
            None,
        ),
        (
            "unix:///var/../docker.sock\n",
            "REJECTED unix-malformed-syntax",
            None,
        ),
        (
            "unix:///var/run/docker sock\n",
            "REJECTED unix-malformed-syntax",
            None,
        ),
        ("tcp://127.0.0.1:2375\n", "REJECTED tcp", None),
        ("ssh://user@host:22\n", "REJECTED ssh", None),
        ("fd://\n", "REJECTED other-scheme", None),
        (
            "UNIX:///var/run/docker.sock\n",
            "REJECTED other-scheme",
            None,
        ),
        ("", "ENDPOINT_UNKNOWN", Some("empty")),
        ("\n", "ENDPOINT_UNKNOWN", Some("empty")),
        (
            "unix:///var/run/docker.sock\nunix:///var/run/docker.sock\n",
            "ENDPOINT_UNKNOWN",
            Some("not-one-record"),
        ),
        (
            "unix:///var/run/docker.sock\n\n",
            "ENDPOINT_UNKNOWN",
            Some("not-one-record"),
        ),
        (
            "unix:///var/run/docker.sock\r",
            "ENDPOINT_UNKNOWN",
            Some("not-one-record"),
        ),
        (
            "unix:///var/run/docker\0.sock\n",
            "ENDPOINT_UNKNOWN",
            Some("control-bytes"),
        ),
        (
            "unix:///var/run/\tdocker.sock\n",
            "ENDPOINT_UNKNOWN",
            Some("control-bytes"),
        ),
        ("<no value>\n", "ENDPOINT_UNKNOWN", Some("no-value")),
        (
            "/var/run/docker.sock\n",
            "ENDPOINT_UNKNOWN",
            Some("unparsed"),
        ),
        ("://x\n", "ENDPOINT_UNKNOWN", Some("unparsed")),
        ("1tcp://x\n", "ENDPOINT_UNKNOWN", Some("unparsed")),
    ];
    for (text, class, reason) in cases {
        let endpoint = capability_endpoint(text);
        assert_eq!(
            (endpoint.class(), endpoint.reason()),
            (class, reason),
            "{text:?}"
        );
        assert!(
            CAPABILITY_ENDPOINT_CLASSES.contains(&endpoint.class()),
            "{text:?}: a class outside the record's vocabulary"
        );
    }
}

#[test]
fn the_capability_field_grammars_admit_what_the_contract_writes() {
    let long_version = "9".repeat(65);
    let long_os = "a".repeat(17);
    let image_id = format!("sha256:{}", "0123456789abcdef".repeat(4));
    let short_id = format!("sha256:{}", "a".repeat(63));
    let upper_id = format!("sha256:{}", "A".repeat(64));
    let admitted = [
        (CapabilityGrammar::Version, "27.5.1"),
        (CapabilityGrammar::Version, "20.10.24+dfsg1"),
        (CapabilityGrammar::Version, "1.2.3-rc.1~ubuntu"),
        (CapabilityGrammar::Os, "linux"),
        (CapabilityGrammar::Os, "windows"),
        (CapabilityGrammar::Arch, "amd64"),
        (CapabilityGrammar::Arch, "arm64"),
        (CapabilityGrammar::Arch, "x86_64"),
        (CapabilityGrammar::Arch, "386"),
        (CapabilityGrammar::PlatformName, "Docker Engine - Community"),
        (
            CapabilityGrammar::PlatformName,
            "Docker Desktop 4.37.1 (178610)",
        ),
        (CapabilityGrammar::ImageId, image_id.as_str()),
        (CapabilityGrammar::Variant, ""),
        (CapabilityGrammar::Variant, "v8"),
        (CapabilityGrammar::Variant, "v10"),
    ];
    let refused = [
        (CapabilityGrammar::Version, ""),
        (CapabilityGrammar::Version, "-1"),
        (CapabilityGrammar::Version, "27.5.1 "),
        (CapabilityGrammar::Version, long_version.as_str()),
        (CapabilityGrammar::Os, "Linux"),
        (CapabilityGrammar::Os, "1linux"),
        (CapabilityGrammar::Os, long_os.as_str()),
        (CapabilityGrammar::Arch, "AMD64"),
        (CapabilityGrammar::Arch, "_x86"),
        (CapabilityGrammar::Arch, "amd-64"),
        (CapabilityGrammar::PlatformName, " Docker"),
        (CapabilityGrammar::PlatformName, "Docker/Engine"),
        (CapabilityGrammar::ImageId, short_id.as_str()),
        (CapabilityGrammar::ImageId, upper_id.as_str()),
        (CapabilityGrammar::Variant, "v"),
        (CapabilityGrammar::Variant, "v123"),
        (CapabilityGrammar::Variant, "8"),
        (CapabilityGrammar::Variant, "<no value>"),
    ];
    for (grammar, text) in admitted {
        assert!(grammar.admits(text), "{grammar:?} refuses {text:?}");
    }
    for (grammar, text) in refused {
        assert!(!grammar.admits(text), "{grammar:?} admits {text:?}");
    }
    assert_eq!(
        capability_field("", CapabilityGrammar::Os),
        serde_json::json!({"class": "FIELD_UNKNOWN"})
    );
    assert_eq!(
        capability_field("<no value>", CapabilityGrammar::Variant),
        serde_json::json!({"class": "FIELD_UNKNOWN"})
    );
    assert_eq!(
        capability_field("", CapabilityGrammar::Variant),
        serde_json::json!({"class": "VALID", "value": ""}),
        "the variant grammar admits the empty string: no variant"
    );
    assert_eq!(
        capability_field("Linux OS", CapabilityGrammar::Os),
        serde_json::json!({
            "class": "MALFORMED",
            "text_utf8_bytes": 8,
            "text_utf8_sha256": capability_sha256(b"Linux OS"),
        })
    );
}

/// A record the decoder accepts, made without a daemon or a binding: the executable-absent
/// row with fixed provenance.
fn capability_sample_record() -> serde_json::Value {
    let questions = capability_questions();
    let mut observer = CapabilityObserver::default();
    observer.commands.push(capability_e0_json(false));
    observer.commands.push(capability_p1_json(Some(false)));
    observer.gate(&questions, 0, "P1");
    let variables: serde_json::Map<String, serde_json::Value> = CAPABILITY_CI_VARIABLES
        .iter()
        .map(|name| ((*name).to_owned(), serde_json::Value::Null))
        .collect();
    let binding = serde_json::json!({
        "source_head": "a".repeat(40),
        "source_tree": "b".repeat(40),
        "source_tracked_changes": false,
        "test_exe_sha256": "c".repeat(64),
        "test_exe_bytes": 1024,
        "crate_version": env!("CARGO_PKG_VERSION"),
        "ci": {"state": "absent", "variables": variables},
        "runner_os_agrees": null,
        "github_sha_equals_source_head": null,
    });
    let selectors = serde_json::json!({
        "DOCKER_HOST": "absent",
        "DOCKER_HOST_reduced_class": null,
        "DOCKER_CONTEXT": "absent",
        "DOCKER_CONFIG": "absent",
    });
    capability_record(binding, selectors, &observer, "EXECUTABLE_ABSENT", None)
}

/// The decoder's refusals: a frame with a chunk missing, reordered, doubled, cut short or
/// corrupted, a marker inside a line, a record outside its canonical serialization, a field
/// outside its grammar, an unreduced endpoint string; and a stream that ran no test, an
/// ignored one or two. Each refusal is fixed text: none carries the bytes it refused.
#[test]
fn the_capability_decoder_refuses_without_printing_what_it_refused() {
    let sample = capability_sample_record();
    let frame = |record: &serde_json::Value| {
        capability_frame(&serde_json::to_vec(record).expect("the record serializes"))
    };
    let stream = |framed: &str| {
        format!(
            "\nrunning 1 test\n{framed}{CAPABILITY_PASS_LINE}\n\ntest result: ok. 1 passed; 0 \
             failed; 0 ignored; 0 measured; 2017 filtered out; finished in 0.01s\n\n"
        )
    };
    let accepted = frame(&sample);
    assert_eq!(capability_decode(&accepted), Ok(sample.clone()));
    assert_eq!(capability_decode(&stream(&accepted)), Ok(sample.clone()));
    assert_eq!(capability_stream_verdict(&stream(&accepted)), Ok(()));

    let lines: Vec<&str> = accepted.lines().collect();
    assert!(lines.len() >= 5, "the sample spans at least three chunks");
    let chunk_hex = |line: &str| line.rsplit(' ').next().unwrap_or_default().to_owned();
    let refuse = |what: &str, stream: &str, refused: &[&str]| {
        let refusal = capability_decode(stream).expect_err(what);
        for bytes in refused {
            assert!(
                !bytes.is_empty() && !refusal.0.contains(bytes),
                "{what}: the refusal carries what it refused"
            );
        }
    };
    let joined = |lines: &[&str]| {
        lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>()
    };

    let mut missing = lines.clone();
    let dropped = chunk_hex(missing.remove(2));
    refuse("a missing chunk", &joined(&missing), &[dropped.as_str()]);

    let mut reordered = lines.clone();
    reordered.swap(1, 2);
    refuse(
        "reordered chunks",
        &joined(&reordered),
        &[chunk_hex(lines[1]).as_str()],
    );

    let mut doubled = lines.clone();
    doubled.insert(2, lines[1]);
    refuse(
        "a doubled chunk",
        &joined(&doubled),
        &[chunk_hex(lines[1]).as_str()],
    );

    let cut = lines[1][..lines[1].len() - 2].to_owned();
    let mut short = lines.clone();
    short[1] = cut.as_str();
    refuse(
        "a chunk cut short",
        &joined(&short),
        &[chunk_hex(&cut).as_str()],
    );

    let corrupted_hex = chunk_hex(lines[1])
        .chars()
        .map(|c| {
            if c == '0' {
                '1'
            } else if c == '1' {
                '0'
            } else {
                c
            }
        })
        .collect::<String>();
    let corrupted = lines[1].replace(&chunk_hex(lines[1]), &corrupted_hex);
    let mut flipped = lines.clone();
    flipped[1] = corrupted.as_str();
    refuse(
        "a corrupted chunk",
        &joined(&flipped),
        &[corrupted_hex.as_str()],
    );

    let indented = format!("  {}", lines[1]);
    let mut shifted = lines.clone();
    shifted[1] = indented.as_str();
    refuse(
        "a marker inside a line",
        &joined(&shifted),
        &[chunk_hex(lines[1]).as_str()],
    );

    let pretty = serde_json::to_vec_pretty(&sample).expect("the record serializes");
    refuse(
        "a record outside its canonical serialization",
        &capability_frame(&pretty),
        &[CAPABILITY_RECORD_KIND],
    );

    let mut outside = sample.clone();
    outside["platform"]["daemon_os"] =
        serde_json::json!({"class": "VALID", "value": "Linux-Not-In-Grammar"});
    refuse(
        "a field outside its grammar",
        &frame(&outside),
        &["Linux-Not-In-Grammar"],
    );

    let mut unreduced = sample.clone();
    unreduced["selectors"]["DOCKER_HOST_reduced_class"] =
        serde_json::json!("unix:///run/g7-secret/docker.sock");
    refuse(
        "an unreduced socket",
        &frame(&unreduced),
        &["g7-secret", "unix:"],
    );

    let mut piped = sample.clone();
    piped["scope"]["limits"] = serde_json::json!("npipe:////fileserver-g7/pipe/docker_engine");
    refuse("an unreduced pipe", &frame(&piped), &["fileserver-g7"]);

    for (what, refused) in [
        (
            "no test ran",
            "\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; \
             2018 filtered out; finished in 0.00s\n"
                .to_owned(),
        ),
        (
            "the test was ignored",
            format!(
                "\nrunning 1 test\ntest {CAPABILITY_TEST} ... ignored, container capability \
                 observation record\n\ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 \
                 measured; 2017 filtered out; finished in 0.00s\n"
            ),
        ),
        (
            "two tests ran",
            format!(
                "\nrunning 2 tests\n{accepted}{CAPABILITY_PASS_LINE}\ntest \
                 runner::container::tests::other ... ok\n\ntest result: ok. 2 passed; 0 \
                 failed; 0 ignored; 0 measured; 2016 filtered out; finished in 0.01s\n"
            ),
        ),
        (
            "the pass line is split by the record",
            format!(
                "\nrunning 1 test\ntest {CAPABILITY_TEST} ... {accepted}ok\n\ntest result: ok. 1 \
                 passed; 0 failed; 0 ignored; 0 measured; 2017 filtered out; finished in 0.01s\n"
            ),
        ),
    ] {
        assert!(
            capability_stream_verdict(&refused).is_err(),
            "{what}: the stream was accepted"
        );
    }
}

/// What a control's child observation left: its streams, its decoded record and that
/// record's text, and the fake docker's logged invocations (`None` when it never ran).
#[cfg(unix)]
struct CapabilityControl {
    stdout: String,
    stderr: String,
    record: serde_json::Value,
    text: String,
    invocations: Option<Vec<String>>,
}

#[cfg(unix)]
impl CapabilityControl {
    fn row(&self) -> (&str, Option<&str>) {
        (
            self.record["row"]["class"].as_str().unwrap_or_default(),
            self.record["row"]["reason"].as_str(),
        )
    }

    fn ran(&self) -> Vec<bool> {
        self.record["commands"]
            .as_array()
            .map_or_else(Vec::new, |commands| {
                commands
                    .iter()
                    .map(|command| command["ran"] == true)
                    .collect()
            })
    }

    fn command(&self, index: usize) -> &serde_json::Value {
        &self.record["commands"][index]
    }

    fn asked(&self) -> Vec<&str> {
        self.invocations
            .iter()
            .flatten()
            .map(String::as_str)
            .collect()
    }

    fn assert_absent(&self, tag: &str, needles: &[&str]) {
        for needle in needles {
            assert!(
                !self.text.contains(needle)
                    && !self.stdout.contains(needle)
                    && !self.stderr.contains(needle),
                "[{tag}] `{needle}` reached the record or the child's streams"
            );
        }
    }
}

/// A fake `docker`: it logs each invocation's arguments to the file the control names, then
/// answers P2, P3, P4 and P5 with the given shell snippets, in which `$us` holds U+001F and
/// `$3` is P5's reference. Anything else exits 97.
#[cfg(unix)]
fn capability_fake(endpoint: &str, server: &str, metadata: &str, image: &str) -> String {
    format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"$UPSTROKE_TEST_FAKE_DOCKER_LOG\"\n\
         us=$(printf '\\037')\n\
         case \"$1 $2\" in\n\
         'context inspect') {endpoint} ;;\n\
         'version --format')\n\
         case \"$3\" in\n\
         '{{{{.Server.Version}}}}') {server} ;;\n\
         *) {metadata} ;;\n\
         esac ;;\n\
         'image inspect') {image} ;;\n\
         *) exit 97 ;;\n\
         esac\n"
    )
}

/// A snippet printing one record of `fields` separated by U+001F.
#[cfg(unix)]
fn capability_fake_record(fields: &[&str]) -> String {
    format!("printf '%s\\n' \"{}\"", fields.join("${us}"))
}

#[cfg(unix)]
const CAPABILITY_FAKE_UNIX: &str = "printf '%s\\n' 'unix:///var/run/docker.sock'";

#[cfg(unix)]
const CAPABILITY_FAKE_ANSWERED: &str = "printf '%s\\n' '27.5.1'";

#[cfg(unix)]
const CAPABILITY_FAKE_UNASKED: &str = "exit 96";

#[cfg(unix)]
const CAPABILITY_FAKE_NO_IMAGE: &str = "printf '%s\\n' '[]'; printf '%s\\n' \"Error response from \
                                        daemon: No such image: $3\" >&2; exit 1";

#[cfg(unix)]
fn capability_fake_metadata(daemon_os: &str) -> String {
    capability_fake_record(&[
        "27.5.1",
        "linux",
        "amd64",
        "Docker Engine - Community",
        "27.5.1",
        daemon_os,
        "amd64",
    ])
}

/// The arguments the fake logs for question `index` of [`capability_questions`].
#[cfg(unix)]
fn capability_asked_line(index: usize) -> String {
    capability_questions()[index].args.join(" ")
}

#[cfg(unix)]
const CAPABILITY_CONTROL_BOUND: Duration = Duration::from_secs(150);

/// One control. This test binary runs exactly `container_capability_record` as a child,
/// through the product's bounded process path, with a fake `docker` first on a test-owned
/// `PATH` -- or, with no fake, a `PATH` holding only a `git` wrapper -- and with the Docker
/// selectors, the CI fields and `UPSTROKE_REQUIRE_DOCKER` removed and only `selectors` set.
/// The child must pass; its stream and frame are read with the record's own decoder.
#[cfg(unix)]
fn capability_control(
    tag: &str,
    fake: Option<&str>,
    selectors: &[(&str, &str)],
) -> CapabilityControl {
    let tree = scratch(tag);
    let bin = tree.path().join("bin");
    fs::create_dir(&bin).expect("the control's program directory");
    let log = tree.path().join("docker-invocations");
    let path = if let Some(script) = fake {
        super::write_program_in_its_own_process(&bin.join(super::DOCKER_PROGRAM), script);
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&inherited)))
            .expect("a PATH with the fake first")
    } else {
        let git = crate::util::find_program("git").expect("git on this process's PATH");
        let git = git.to_str().expect("a UTF-8 path to git");
        assert!(
            !git.contains('\''),
            "a path to git a single-quoted shell word can carry: {git}"
        );
        super::write_program_in_its_own_process(
            &bin.join("git"),
            &format!("#!/bin/sh\nexec '{git}' \"$@\"\n"),
        );
        bin.clone().into_os_string()
    };
    let exe = std::env::current_exe().expect("this test binary");
    let spec = CommandSpec::new(exe.to_string_lossy())
        .arg(CAPABILITY_TEST)
        .arg("--exact")
        .arg("--ignored")
        .arg("--nocapture")
        .arg("--test-threads=2");
    let mut child = host::test_support::build_command(&spec);
    for name in CAPABILITY_SELECTORS.iter().chain(&CAPABILITY_CI_VARIABLES) {
        child.env_remove(name);
    }
    child
        .env_remove("UPSTROKE_REQUIRE_DOCKER")
        .env("PATH", &path)
        .env("UPSTROKE_TEST_FAKE_DOCKER_LOG", &log);
    for (name, value) in selectors {
        child.env(name, value);
    }
    let output = match crate::agent::proc::run_with_timeout_classified(
        crate::topology::effects::ProcessSite::Spawn,
        crate::topology::effects::ProcessSite::Terminate,
        child,
        &[],
        None,
        CAPABILITY_CONTROL_BOUND,
        &[],
        &|| false,
        &mut crate::agent::proc::NoHooks,
    ) {
        Ok(output) => output,
        Err(failure) => panic!(
            "[{tag}] the child observation did not run: {:?}",
            failure.fate
        ),
    };
    assert!(
        output.code == Some(0) && !output.timed_out && !output.output_limited,
        "[{tag}] the child observation did not pass: exit {:?}, timed out {}, limited {}\n\
         stdout:\n{}\nstderr:\n{}",
        output.code,
        output.timed_out,
        output.output_limited,
        output.stdout,
        output.stderr
    );
    if let Err(refusal) = capability_stream_verdict(&output.stdout) {
        panic!(
            "[{tag}] the child's stream: {}\nstdout:\n{}",
            refusal.0, output.stdout
        );
    }
    let record = capability_decode(&output.stdout)
        .unwrap_or_else(|refusal| panic!("[{tag}] the child's record: {}", refusal.0));
    let text = serde_json::to_string(&record).expect("the decoded record serializes");
    let invocations = fs::read_to_string(&log)
        .ok()
        .map(|log| log.lines().map(str::to_owned).collect());
    CapabilityControl {
        stdout: output.stdout,
        stderr: output.stderr,
        record,
        text,
        invocations,
    }
}

#[cfg(unix)]
#[test]
fn the_capability_observer_rejects_an_ssh_endpoint_and_keeps_its_parts_out_of_the_record() {
    let fake = capability_fake(
        "printf '%s\\n' 'ssh://user@host:22'",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-ssh", Some(&fake), &[]);
    assert_eq!(control.row(), ("ENDPOINT_REJECTED", Some("REJECTED ssh")));
    assert_eq!(
        control.record["platform"]["endpoint_transport"],
        "REJECTED ssh"
    );
    assert_eq!(
        control.ran(),
        [true, true, true, false, false, false, false, false]
    );
    assert_eq!(control.asked(), [capability_asked_line(0)]);
    assert_eq!(control.record["docker_commands_asked"], 1);
    control.assert_absent("ssh", &["user", "host:22"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_rejects_a_network_named_pipe_before_any_daemon_question() {
    let fake = capability_fake(
        "printf '%s\\n' 'npipe:////fileserver-g7/pipe/docker_engine'",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-network-pipe", Some(&fake), &[]);
    assert_eq!(
        control.row(),
        ("ENDPOINT_REJECTED", Some("REJECTED npipe-non-local-syntax"))
    );
    assert_eq!(control.asked(), [capability_asked_line(0)]);
    assert_eq!(
        control.ran(),
        [true, true, true, false, false, false, false, false]
    );
    control.assert_absent("network-pipe", &["fileserver-g7", "/pipe/"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_refuses_a_multiline_endpoint_before_any_daemon_question() {
    let fake = capability_fake(
        "printf '%s\\n' 'unix:///var/run/docker.sock' 'unix:///var/run/g7-second.sock'",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-multiline", Some(&fake), &[]);
    assert_eq!(control.row(), ("ENDPOINT_UNKNOWN", Some("not-one-record")));
    assert_eq!(control.asked(), [capability_asked_line(0)]);
    assert_eq!(
        control.record["platform"]["endpoint_transport"],
        "ENDPOINT_UNKNOWN"
    );
    control.assert_absent("multiline", &["g7-second", "/var/run"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_reads_an_unreachable_daemon_without_its_socket_path() {
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        "printf '%s\\n' 'Cannot connect to the Docker daemon at unix:///var/run/docker.sock. \
         Is the docker daemon running?' >&2; exit 1",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-unreachable", Some(&fake), &[]);
    assert_eq!(control.row(), ("DAEMON_UNREACHABLE", None));
    assert_eq!(
        control.record["platform"]["endpoint_transport"],
        "unix-socket-path"
    );
    assert_eq!(control.command(3)["outcome_class"], "EXITED_NONZERO");
    assert_eq!(
        control.ran(),
        [true, true, true, true, false, false, false, false]
    );
    assert_eq!(
        control.asked(),
        [capability_asked_line(0), capability_asked_line(1)]
    );
    control.assert_absent(
        "unreachable",
        &["/var/run", "docker.sock", "Cannot connect"],
    );
}

#[cfg(unix)]
#[test]
fn the_capability_observer_lets_a_daemon_answer_line_override_the_unreachable_shapes() {
    let answer = "Error response from daemon: client version 1.99 is too new";
    let unreachable = "Cannot connect to the Docker daemon. Is the docker daemon running?";
    assert!(
        is_unreachable_diagnostic(unreachable)
            && !is_unreachable_diagnostic(&format!("{answer}\n{unreachable}")),
        "the premise: the second line alone is an unreachable shape, and the daemon's line \
         overrides it"
    );
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        &format!("printf '%s\\n' '{answer}' '{unreachable}' >&2; exit 1"),
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-daemon-answer", Some(&fake), &[]);
    assert_eq!(control.row(), ("DAEMON_ERROR", None));
    assert_eq!(control.command(3)["class"], "DAEMON_ERROR");
    control.assert_absent("daemon-answer", &["too new", "Cannot connect"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_reads_a_question_past_its_bound_as_a_timeout_not_unreachable() {
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        "exec sleep 120",
        CAPABILITY_FAKE_UNASKED,
        CAPABILITY_FAKE_UNASKED,
    );
    let control = capability_control("capability-timeout", Some(&fake), &[]);
    assert_eq!(control.row(), ("TIMEOUT", None));
    let p3 = control.command(3);
    assert_eq!(p3["class"], "TIMEOUT");
    assert_eq!(p3["outcome_class"], "TIMEOUT");
    assert_eq!(
        p3["process"]["result"], "output",
        "the product's supervision settled the process and returned"
    );
    assert_eq!(p3["process"]["timed_out"], true);
    assert_eq!(p3["bound_s"], 60);
    assert!(
        p3["process"]["wall_ms"]
            .as_u64()
            .is_some_and(|wall| wall >= 60_000),
        "{p3}"
    );
    assert_eq!(
        control.ran(),
        [true, true, true, true, false, false, false, false]
    );
}

#[cfg(unix)]
#[test]
fn the_capability_observer_keeps_a_daemon_answer_when_its_metadata_is_malformed() {
    let malformed = "MALFORMED-DAEMON-OS-".repeat(15);
    assert_eq!(malformed.len(), 300);
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        CAPABILITY_FAKE_ANSWERED,
        &capability_fake_metadata(&malformed),
        CAPABILITY_FAKE_NO_IMAGE,
    );
    let control = capability_control("capability-malformed-metadata", Some(&fake), &[]);
    assert_eq!(control.row(), ("DAEMON_ANSWERED", None));
    assert_eq!(control.record["daemon_metadata"], "INCOMPLETE");
    assert_eq!(control.command(4)["class"], "METADATA_INCOMPLETE");
    assert_eq!(control.command(4)["reason"], "fields-not-valid");
    assert_eq!(
        control.record["platform"]["daemon_os"],
        serde_json::json!({
            "class": "MALFORMED",
            "text_utf8_bytes": 300,
            "text_utf8_sha256": capability_sha256(malformed.as_bytes()),
        })
    );
    assert_eq!(
        control.record["platform"]["daemon_arch"],
        serde_json::json!({"class": "VALID", "value": "amd64"})
    );
    assert_eq!(control.ran(), [true; 8]);
    control.assert_absent("malformed-metadata", &["MALFORMED-DAEMON-OS"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_asks_nothing_when_both_selectors_are_present() {
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        CAPABILITY_FAKE_ANSWERED,
        &capability_fake_metadata("linux"),
        CAPABILITY_FAKE_NO_IMAGE,
    );
    let control = capability_control(
        "capability-both-selectors",
        Some(&fake),
        &[
            ("DOCKER_HOST", "unix:///var/run/docker.sock"),
            ("DOCKER_CONTEXT", "g7-context-name"),
        ],
    );
    assert_eq!(
        control.row(),
        ("ENDPOINT_UNKNOWN", Some("both-selectors-present"))
    );
    assert!(control.invocations.is_none(), "{:?}", control.invocations);
    assert_eq!(control.record["docker_commands_asked"], 0);
    assert_eq!(
        control.ran(),
        [true, false, false, false, false, false, false, false]
    );
    assert_eq!(control.record["selectors"]["DOCKER_CONTEXT"], "present");
    assert_eq!(
        control.record["selectors"]["DOCKER_HOST_reduced_class"],
        "unix-socket-path"
    );
    control.assert_absent("both-selectors", &["g7-context-name", "/var/run"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_reads_disagreeing_selectors_as_unknown() {
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        CAPABILITY_FAKE_ANSWERED,
        &capability_fake_metadata("linux"),
        CAPABILITY_FAKE_NO_IMAGE,
    );
    let control = capability_control(
        "capability-disagreement",
        Some(&fake),
        &[("DOCKER_HOST", "tcp://127.0.0.1:2375")],
    );
    assert_eq!(
        control.row(),
        ("ENDPOINT_UNKNOWN", Some("selector-disagreement"))
    );
    assert_eq!(
        control.record["selectors"]["DOCKER_HOST_reduced_class"],
        "REJECTED tcp"
    );
    assert_eq!(control.command(2)["fields"]["selector_agreement"], false);
    assert_eq!(control.asked(), [capability_asked_line(0)]);
    control.assert_absent("disagreement", &["127.0.0.1", "/var/run"]);
}

#[cfg(unix)]
#[test]
fn the_capability_observer_spawns_nothing_without_a_docker_executable() {
    let control = capability_control("capability-no-executable", None, &[]);
    assert_eq!(control.row(), ("EXECUTABLE_ABSENT", None));
    assert!(control.invocations.is_none(), "{:?}", control.invocations);
    assert_eq!(control.record["docker_commands_asked"], 0);
    assert_eq!(control.command(1)["present"], false);
    assert_eq!(
        control.ran(),
        [true, true, false, false, false, false, false, false]
    );
    assert_eq!(control.record["daemon_metadata"], "NOT_OBSERVED");
}

#[cfg(unix)]
#[test]
fn the_capability_observer_reads_an_absent_image_without_pulling_it() {
    let present = capability_fake_record(&[
        &format!("sha256:{}", "0123456789abcdef".repeat(4)),
        "linux",
        "amd64",
        "",
    ]);
    let image = format!(
        "case \"$3\" in\n\
         alpine:3.20) {present} ;;\n\
         busybox:latest) printf '%s\\n' '[]'; printf '%s\\n' 'Error response from daemon: No \
         such image: busybox:latest' >&2; exit 1 ;;\n\
         *) printf '%s\\n' 'Error response from daemon: the image store is unavailable' >&2; \
         exit 1 ;;\n\
         esac"
    );
    let fake = capability_fake(
        CAPABILITY_FAKE_UNIX,
        CAPABILITY_FAKE_ANSWERED,
        &capability_fake_metadata("linux"),
        &image,
    );
    let control = capability_control("capability-absent-image", Some(&fake), &[]);
    assert_eq!(control.row(), ("DAEMON_ANSWERED", None));
    assert_eq!(control.record["daemon_metadata"], "COMPLETE");
    assert_eq!(
        control.record["images"],
        serde_json::json!([
            {"reference": "alpine:3.20", "class": "IMAGE_PRESENT"},
            {"reference": "busybox:latest", "class": "IMAGE_ABSENT"},
            {"reference": "debian:stable-slim", "class": "IMAGE_ERROR"},
        ])
    );
    assert_eq!(
        control.command(5)["fields"]["image"]["image_variant"],
        serde_json::json!({"class": "VALID", "value": ""})
    );
    assert_eq!(
        control.record["platform"]["daemon_os"],
        serde_json::json!({"class": "VALID", "value": "linux"})
    );
    let asked = control.asked();
    assert_eq!(
        asked,
        (0..6).map(capability_asked_line).collect::<Vec<_>>(),
        "every question once, in order"
    );
    let recorded: Vec<&str> = control.record["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|command| command["argv"].as_array())
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        !recorded.is_empty()
            && asked.iter().all(|line| !line.contains("pull"))
            && recorded.iter().all(|arg| !arg.contains("pull")),
        "a pull was asked or recorded: {asked:?} {recorded:?}"
    );
    control.assert_absent("absent-image", &["image store", "/var/run"]);
}

#[test]
fn an_unanswered_docker_question_names_the_end_it_met_and_the_time_it_ran() {
    use crate::agent::ProcessOutput;
    let cli = DockerCli::default();
    let op = RuntimeOp::ListByLabel;
    let args = ["ps", "--all"];
    let signal = ProcessOutput {
        code: None,
        stdout: String::new(),
        stderr: String::new(),
        duration: Duration::from_micros(4_999),
        timed_out: false,
        output_limited: false,
    };
    let bound = ProcessOutput {
        duration: Duration::from_millis(60_012),
        timed_out: true,
        ..signal.clone()
    };
    let bound_and_limit = ProcessOutput {
        duration: Duration::from_millis(60_004),
        timed_out: true,
        output_limited: true,
        ..signal.clone()
    };
    let limit = ProcessOutput {
        duration: Duration::from_millis(2_740),
        output_limited: true,
        ..signal.clone()
    };
    assert_eq!(
        cli.answer_within(op, "census", &args, Ok(bound)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was its bound, after 60012 ms"
                .to_owned(),
        })
    );
    assert_eq!(
        cli.answer_within(op, "census", &args, Ok(bound_and_limit)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was its bound, after 60004 ms"
                .to_owned(),
        })
    );
    assert_eq!(
        cli.answer_within(op, "census", &args, Ok(limit)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was the output limit or a signal, after 2740 ms"
                .to_owned(),
        })
    );
    assert_eq!(
        cli.answer_within(op, "census", &args, Ok(signal)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was a signal, after 4 ms"
                .to_owned(),
        })
    );
}

#[test]
fn an_unanswered_docker_question_names_its_cancellation_only_when_its_stop_fired() {
    use crate::agent::ProcessOutput;
    let cli = DockerCli::default();
    let op = RuntimeOp::Observe;
    let args = ["ps", "--all"];
    let signal = ProcessOutput {
        code: None,
        stdout: String::new(),
        stderr: String::new(),
        duration: Duration::from_millis(1_250),
        timed_out: false,
        output_limited: false,
    };
    let cancelled = crate::runner::Cancellation::new();
    cancelled.cancel();
    let live = crate::runner::Cancellation::new();

    let mut cancelled_answer = None;
    let stopped = cli.answer_recording_stop(op, "container", &args, &cancelled, |stop| {
        cancelled_answer = Some(stop());
        Ok(signal.clone())
    });
    assert_eq!(cancelled_answer, Some(true));
    assert_eq!(
        stopped,
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was its invocation's cancellation, after 1250 ms"
                .to_owned(),
        })
    );

    let mut live_answer = None;
    let unstopped = cli.answer_recording_stop(op, "container", &args, &live, |stop| {
        live_answer = Some(stop());
        Ok(signal.clone())
    });
    assert_eq!(live_answer, Some(false));
    assert_eq!(
        unstopped,
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was a signal, after 1250 ms"
                .to_owned(),
        })
    );

    assert_eq!(
        cli.answer_recording_stop(op, "container", &args, &cancelled, |_| Ok(signal)),
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was a signal, after 1250 ms"
                .to_owned(),
        })
    );
}

#[test]
fn an_unanswered_docker_question_names_its_cancellation_even_when_its_output_was_limited() {
    use crate::agent::ProcessOutput;
    let cli = DockerCli::default();
    let op = RuntimeOp::Observe;
    let args = ["ps", "--all"];
    let limited = ProcessOutput {
        code: None,
        stdout: String::new(),
        stderr: String::new(),
        duration: Duration::from_millis(27),
        timed_out: false,
        output_limited: true,
    };
    let cancelled = crate::runner::Cancellation::new();
    cancelled.cancel();

    let mut cancelled_answer = None;
    let stopped = cli.answer_recording_stop(op, "container", &args, &cancelled, |stop| {
        cancelled_answer = Some(stop());
        Ok(limited)
    });
    assert_eq!(cancelled_answer, Some(true));
    assert_eq!(
        stopped,
        Err(RuntimeError::Failed {
            operation: op,
            detail: "`docker ps --all` ended before it answered: the bound it was asked under \
                     passed, its invocation was cancelled, or a signal ended it; the end it met \
                     was its invocation's cancellation, after 27 ms"
                .to_owned(),
        })
    );
}
