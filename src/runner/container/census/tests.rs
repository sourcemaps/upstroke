// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]
#![forbid(clippy::disallowed_types, clippy::disallowed_macros)]

#[cfg(test)]
mod this_file_is_test_only {}

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use super::{
    Boundary, Census, CensusStart, DiscoveredBy, LABEL_FILTER, Ownership, WriteCommand,
    private_root_label, run_startup_census, view_path,
};
#[cfg(unix)]
use crate::error::UpstrokeError;
use crate::runner::container::intent::{
    ContainerName, LABEL_INCARNATION, LABEL_PRIVATE_ROOT, containers_dir,
};
use crate::runner::container::runtime::{
    ContainerRuntime, ContainerTrace, Liveness, OwnerLiveness, QuestionBound, RuntimeOp,
};
use crate::runner::container::{
    ContainerHooks, DisposableDirView, FakeRuntime, RecordingHooks, TERMINATION_OBSERVATIONS,
    write_intent,
};
use crate::runner::{InvocationId, ProbeTarget};
use crate::topology::effects::ContainerSite;

use helpers::{
    Harness, IMAGE_ID, INC_1, INC_2, INC_3, Owner, POLICY_A, POLICY_B, REPO_KEY_A, REPO_KEY_B,
    RUN_A, RUN_B, RUN_C, RecordingLiveness, agent_probe, at, fresh, refusal, resume, scratch,
    shell_probe,
};

struct WedgedRuntime {
    inner: Arc<FakeRuntime>,
}

impl ContainerRuntime for WedgedRuntime {
    fn probe(&self) -> Result<(), crate::runner::container::runtime::RuntimeError> {
        self.inner.probe()
    }
    fn image_by_reference(
        &self,
        reference: &str,
    ) -> Result<
        Option<crate::runner::container::runtime::ImageInspection>,
        crate::runner::container::runtime::RuntimeError,
    > {
        self.inner.image_by_reference(reference)
    }
    fn image_by_id(
        &self,
        id: &str,
    ) -> Result<
        Option<crate::runner::container::runtime::ImageInspection>,
        crate::runner::container::runtime::RuntimeError,
    > {
        self.inner.image_by_id(id)
    }
    fn volume_present(
        &self,
        name: &str,
    ) -> Result<bool, crate::runner::container::runtime::RuntimeError> {
        self.inner.volume_present(name)
    }
    fn containers_with_label(
        &self,
        key: &str,
        value: &str,
    ) -> Result<
        Vec<crate::runner::container::runtime::DiscoveredContainer>,
        crate::runner::container::runtime::RuntimeError,
    > {
        self.inner.containers_with_label(key, value)
    }
    fn observe(
        &self,
        name: &str,
        bound: QuestionBound<'_>,
    ) -> Result<Liveness, crate::runner::container::runtime::RuntimeError> {
        self.inner.observe(name, bound)
    }
    fn collect(
        &self,
        name: &str,
    ) -> Result<
        crate::runner::container::runtime::ContainerExecution,
        crate::runner::container::runtime::RuntimeError,
    > {
        self.inner.collect(name)
    }
    fn create(
        &self,
        _covered: crate::runner::container::CoveredCreate<'_>,
    ) -> Result<
        crate::runner::container::runtime::CreatedContainer,
        crate::runner::container::runtime::RuntimeError,
    > {
        unreachable!("a census creates nothing")
    }
    fn start(
        &self,
        _covered: crate::runner::container::CoveredStart<'_>,
    ) -> Result<(), crate::runner::container::runtime::RuntimeError> {
        unreachable!("a census starts nothing")
    }
    fn stop(
        &self,
        _name: &str,
        _mode: crate::runner::container::runtime::StopMode,
    ) -> Result<
        crate::runner::container::runtime::Settled,
        crate::runner::container::runtime::RuntimeError,
    > {
        Ok(crate::runner::container::runtime::Settled::ProcessGone)
    }
    fn remove(
        &self,
        _name: &str,
    ) -> Result<
        crate::runner::container::runtime::Settled,
        crate::runner::container::runtime::RuntimeError,
    > {
        unreachable!("reclaim refuses before `rm` when termination cannot be observed")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Present {
    Both,
    IntentOnly,
    IntentAndViewAfterReaper,
    LabelOnly,
}

fn seed(
    root: &Path,
    runtime: &FakeRuntime,
    owner: &Owner,
    invocation: &InvocationId,
    present: Present,
    state: Liveness,
) -> ContainerName {
    let name = owner.name(invocation);
    let record = owner.record(invocation);
    if present != Present::LabelOnly {
        let mut hooks = RecordingHooks::new(ContainerTrace::off());
        write_intent(&mut hooks, ContainerSite::WriteIntent, root, &name, &record)
            .expect("write the intent");
    }
    if !matches!(
        present,
        Present::IntentOnly | Present::IntentAndViewAfterReaper
    ) {
        runtime.seed_container(
            name.as_str(),
            record.labels(root),
            IMAGE_ID,
            IMAGE_ID,
            state,
        );
    }
    if present != Present::IntentOnly {
        fs::create_dir_all(view_path(root, &name)).expect("an orphan view directory");
    }
    name
}

#[test]
fn the_liveness_rule_classifies_every_cell_of_owner_run_by_incarnation_by_lock() {
    ownership_and_barrier::the_liveness_rule_classifies_every_cell_of_owner_run_by_incarnation_by_lock();
}

#[test]
fn the_owner_lock_is_probed_exactly_once_per_candidate() {
    ownership_and_barrier::the_owner_lock_is_probed_exactly_once_per_candidate();
}

#[test]
fn a_live_runs_dead_earlier_incarnation_is_untouched_by_a_foreign_census() {
    for owner_is_live in [true, false] {
        let mut harness = Harness::new(if owner_is_live {
            "crossed-live"
        } else {
            "crossed-dead"
        });
        let earlier = Owner::new(RUN_B, INC_1, REPO_KEY_A);
        let current = Owner::new(RUN_B, INC_2, REPO_KEY_A);
        assert_eq!(
            earlier.run_dir, current.run_dir,
            "two incarnations of one run share one public run directory, which is what makes \
             this the crossed cell rather than two unrelated runs"
        );
        if owner_is_live {
            harness.liveness.set_live(&current.run_dir);
        }
        let old = seed(
            &harness.root,
            &harness.runtime,
            &earlier,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );
        let new = seed(
            &harness.root,
            &harness.runtime,
            &current,
            &agent_probe(),
            Present::Both,
            Liveness::Running,
        );
        assert_ne!(old, new, "the incarnation component separates the names");

        let complete = harness
            .census(&fresh(INC_3))
            .expect("a foreign census of another run's containers");
        let report = complete.report();

        if owner_is_live {
            assert!(report.reclaimed.is_empty(), "{:#?}", report.reclaimed);
            assert_eq!(report.untouched.len(), 2);
            assert!(report.was_untouched(&old) && report.was_untouched(&new));
            assert!(
                harness.holds(&old) && harness.holds(&new),
                "a live owner's containers were killed, including the dead incarnation's"
            );
            assert!(harness.intent_exists(&old) && harness.intent_exists(&new));
            for entry in &report.untouched {
                assert_eq!(entry.ownership, Ownership::ForeignRunLiveOwner);
            }
        } else {
            assert_eq!(report.reclaimed.len(), 2, "{:#?}", report.reclaimed);
            assert!(report.untouched.is_empty());
            assert!(!harness.holds(&old) && !harness.holds(&new));
            assert!(!harness.intent_exists(&old) && !harness.intent_exists(&new));
            for entry in &report.reclaimed {
                assert_eq!(entry.ownership, Ownership::ForeignRunDeadOwner);
            }
            let incarnations: BTreeSet<&str> = report
                .reclaimed
                .iter()
                .map(|entry| entry.incarnation.as_str())
                .collect();
            assert_eq!(
                incarnations.len(),
                2,
                "a dead owner's containers span both its incarnations"
            );
        }
    }
}

#[test]
fn arm_two_gives_one_answer_whatever_the_incarnation_that_reaches_it() {
    ownership_and_barrier::arm_two_gives_one_answer_whatever_the_incarnation_that_reaches_it();
}

#[test]
fn the_census_learns_no_incarnation_from_the_owner_liveness_seam() {
    let harness = Harness::new("no-incarnation-from-lock");
    let dead = Owner::new(RUN_B, INC_2, REPO_KEY_A);
    seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    harness
        .census(&resume(RUN_A, INC_1))
        .expect("a census of a dead foreign owner");

    harness.liveness.with_probe_log(|log| {
        assert_eq!(log, std::slice::from_ref(&dead.run_dir));
    });
    let one_bit: bool = harness.liveness.is_running(&dead.run_dir);
    assert!(!one_bit);

    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/runner/container/census.rs"),
    )
    .expect("the census module");
    let production =
        crate::effects::blank_comments_and_strings(&crate::effects::production_region(&source));
    for needle in ["run.lock", "lock_file", "acquire", "holder"] {
        assert!(
            !production.contains(needle),
            "the census names `{needle}`; the incarnation comes from run_started(4)/\
             run_resumed(4) and is never read from lock-file contents"
        );
    }
    assert!(
        production.contains("is_running("),
        "the census asks the one-bit seam, so this scan is looking at the right file"
    );
}

#[test]
fn orphan_reclaimed_before_slot_reset() {
    let harness = Harness::new("before-slot-reset");
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let name = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );

    let complete = harness.census(&fresh(INC_2)).expect("the census completes");

    let sites: Vec<ContainerSite> = harness
        .trace
        .sites()
        .into_iter()
        .map(|(site, _)| site)
        .collect();
    let ordered: Vec<ContainerSite> = {
        let mut seen = Vec::new();
        for site in sites {
            if seen.last() != Some(&site) {
                seen.push(site);
            }
        }
        seen
    };
    assert_eq!(
        ordered,
        vec![
            ContainerSite::Stop,
            ContainerSite::Remove,
            ContainerSite::UnmountGitView,
            ContainerSite::RemoveIntent,
        ],
        "reclaim is kill -> observe -> rm -> remove view -> remove intent"
    );
    assert!(
        at(&harness.trace, &format!("rt:observe:{name}"))
            < at(&harness.trace, &format!("rt:remove:{name}")),
        "the observation wait was dropped: `rm` before termination was proven"
    );
    assert!(!harness.holds(&name) && !harness.intent_exists(&name) && !harness.view_exists(&name));
    assert_eq!(complete.report().reclaimed.len(), 1);
    assert_eq!(complete.private_root(), harness.root.as_path());

    let tree = scratch("blocks-admission");
    let root = tree.path();
    let inner = Arc::new(FakeRuntime::new(ContainerTrace::off()));
    let stuck = seed(
        root,
        &inner,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let wedged = WedgedRuntime {
        inner: Arc::clone(&inner),
    };
    let liveness = RecordingLiveness::new();
    let view = DisposableDirView::new(ContainerTrace::off());
    let mut hooks = RecordingHooks::new(ContainerTrace::off());
    let start = fresh(INC_2);
    let error = run_startup_census(
        &mut hooks,
        &Census {
            private_root: root,
            start: &start,
            runtime: &wedged,
            liveness: &liveness,
            view: &view,
        },
    )
    .expect_err("a container that cannot be observed terminated blocks admission");
    let message = refusal(&error);
    assert!(
        message.contains("cannot be observed terminated"),
        "{message}"
    );
    assert!(message.contains("blocks admission"), "{message}");
    assert!(
        inner.container(stuck.as_str()).is_some(),
        "the container is still there, and nothing admitted over it"
    );
}

#[test]
fn live_owner_untouched_while_dead_orphan_reclaimed() {
    let mut harness = Harness::new("live-and-dead");
    let live = Owner::new(RUN_A, INC_1, REPO_KEY_A);
    let dead = Owner::new(RUN_B, INC_2, REPO_KEY_B);
    assert_ne!(live.repo_key, dead.repo_key, "different repositories");
    assert_ne!(live.run_dir, dead.run_dir);
    harness.liveness.set_live(&live.run_dir);

    let a = seed(
        &harness.root,
        &harness.runtime,
        &live,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let b = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );

    let complete = harness.census(&fresh(INC_3)).expect("the census completes");
    let report = complete.report();

    assert_eq!(report.reclaimed.len(), 1);
    assert_eq!(report.reclaimed[0].name, b);
    assert_eq!(report.untouched.len(), 1);
    assert_eq!(report.untouched[0].name, a);
    assert!(
        harness.holds(&a),
        "the live coordinator's container continues"
    );
    assert!(harness.intent_exists(&a));
    assert!(!harness.holds(&b));

    let named_a: Vec<String> = harness
        .trace
        .rendered()
        .into_iter()
        .filter(|entry| entry.starts_with("rt:") && entry.ends_with(a.as_str()))
        .collect();
    assert!(
        named_a.is_empty(),
        "the census issued operations against a live owner's container: {named_a:?}"
    );

    assert!(
        at(&harness.trace, &format!("rt:observe:{b}"))
            < at(&harness.trace, &format!("rt:remove:{b}"))
    );
    assert!(
        !harness.trace.ops().contains(&RuntimeOp::InspectVolume),
        "a census inspects no volume; the turn is taken by a consumer of the token"
    );
}

#[test]
fn labeled_orphan_without_intent_reclaimed() {
    let harness = Harness::new("labeled-orphan");
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let recorded = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let unrecorded = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &agent_probe(),
        Present::LabelOnly,
        Liveness::Running,
    );
    assert!(!harness.intent_exists(&unrecorded));

    let complete = harness.census(&fresh(INC_2)).expect("the census completes");
    let report = complete.report();
    assert_eq!(report.reclaimed.len(), 2);
    assert!(!harness.holds(&recorded) && !harness.holds(&unrecorded));

    let by_discovery: Vec<(ContainerName, DiscoveredBy, Boundary)> = report
        .reclaimed
        .iter()
        .map(|entry| {
            (
                entry.name.clone(),
                entry.discovered_by,
                entry.boundary.clone(),
            )
        })
        .collect();
    let recorded_entry = by_discovery
        .iter()
        .find(|(name, ..)| name == &recorded)
        .expect("the recorded one");
    let unrecorded_entry = by_discovery
        .iter()
        .find(|(name, ..)| name == &unrecorded)
        .expect("the unrecorded one");
    assert_eq!(recorded_entry.1, DiscoveredBy::IntentAndLabel);
    assert_eq!(unrecorded_entry.1, DiscoveredBy::LabelOnly);
    assert_eq!(
        recorded_entry.2,
        Boundary::FromIntent(POLICY_A.to_owned()),
        "a record-backed container's boundary is its runner_policy_sha256"
    );
    assert_eq!(
        unrecorded_entry.2,
        Boundary::NoIntentRecord,
        "a labeled orphan with no record has no boundary from this side; PR7's owner \
         record is the other half, and saying so beats inventing a digest"
    );

    let verdicts: BTreeSet<Ownership> = report
        .reclaimed
        .iter()
        .map(|entry| entry.ownership)
        .collect();
    assert_eq!(
        verdicts.into_iter().collect::<Vec<_>>(),
        vec![Ownership::ForeignRunDeadOwner]
    );
}

#[test]
fn same_run_resume_reclaims_earlier_incarnation_orphan() {
    let harness = Harness::new("resume-earlier-incarnation");
    let earlier = Owner::new(RUN_A, INC_1, REPO_KEY_A);
    let probe = shell_probe();
    let orphan = seed(
        &harness.root,
        &harness.runtime,
        &earlier,
        &probe,
        Present::Both,
        Liveness::Running,
    );

    let mine = Owner::new(RUN_A, INC_2, REPO_KEY_A);
    let would_be = mine.name(&probe);
    assert_eq!(
        probe.render(),
        shell_probe().render(),
        "the probe identity repeats across incarnations by construction, which is why the \
         name carries the incarnation"
    );
    assert_ne!(orphan, would_be, "the container names differ");
    assert_ne!(
        orphan.intent_path(&harness.root),
        would_be.intent_path(&harness.root),
        "the intent paths differ, so no earlier ownership evidence is overwritten"
    );

    let complete = harness
        .census(&resume(RUN_A, INC_2))
        .expect("the resume's census completes");
    let report = complete.report();
    assert_eq!(report.command, WriteCommand::Resume);
    assert_eq!(report.reclaimed.len(), 1);
    assert_eq!(report.reclaimed[0].name, orphan);
    assert_eq!(
        report.reclaimed[0].ownership,
        Ownership::OwnRunEarlierIncarnation,
        "dead by construction: the run lock is exclusive and this process holds it"
    );
    harness.liveness.with_probe_log(|log| {
        assert!(
            log.is_empty(),
            "arm (i) probed the lock of the run this process is itself driving: {log:?}"
        );
    });
    assert!(!harness.holds(&orphan) && !harness.intent_exists(&orphan));

    assert!(
        !harness.holds(&would_be),
        "this incarnation has started nothing yet; the census precedes every invocation"
    );
}

#[test]
fn same_run_resume_censuses_recorded_root_after_default_changed() {
    let recorded = Harness::new("recorded-root");
    let tree = scratch("default-root-that-moved");
    let other_root = tree.path();
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);

    let in_recorded = seed(
        &recorded.root,
        &recorded.runtime,
        &dead,
        &shell_probe(),
        Present::IntentOnly,
        Liveness::Gone,
    );
    let mut hooks = RecordingHooks::new(ContainerTrace::off());
    write_intent(
        &mut hooks,
        ContainerSite::WriteIntent,
        other_root,
        &in_recorded,
        &dead.record(&shell_probe()),
    )
    .expect("an intent under the other root");

    let complete = recorded
        .census(&resume(RUN_A, INC_2))
        .expect("the census completes");
    assert_eq!(complete.private_root(), recorded.root.as_path());
    assert_eq!(complete.report().reclaimed.len(), 1);
    assert!(!recorded.intent_exists(&in_recorded));
    assert!(
        in_recorded.intent_path(other_root).exists(),
        "the census reached into a root it was not given: different private roots are \
         disjoint worlds"
    );

    let filtered: Vec<String> = recorded
        .trace
        .rendered()
        .into_iter()
        .filter(|entry| entry.starts_with("rt:list-by-label:"))
        .collect();
    assert_eq!(
        filtered,
        vec![format!(
            "rt:list-by-label:{}",
            private_root_label(&recorded.root)
        )]
    );
}

#[test]
fn repeated_crashes_reclaim_every_dead_incarnation() {
    const INCARNATIONS: &[&str] = &[INC_1, INC_2, INC_3, "01KZTDDDDDDDDDDDDDDDDDDDDD"];
    const RESUMING: &str = "01KZTEEEEEEEEEEEEEEEEEEEEE";

    for dead_count in 1..=3_usize {
        let harness = Harness::new(&format!("incarnations-{dead_count}"));
        let probe = shell_probe();
        let mut names = Vec::new();
        for (ordinal, incarnation) in INCARNATIONS.iter().take(dead_count).enumerate() {
            let owner = Owner::new(RUN_A, incarnation, REPO_KEY_A);
            let invocation = if ordinal + 1 == dead_count {
                agent_probe()
            } else {
                probe.clone()
            };
            names.push(seed(
                &harness.root,
                &harness.runtime,
                &owner,
                &invocation,
                Present::Both,
                Liveness::Running,
            ));
        }

        assert_eq!(
            names.iter().collect::<BTreeSet<_>>().len(),
            dead_count,
            "{dead_count} distinct container names"
        );
        assert_eq!(
            names
                .iter()
                .map(|name| name.intent_path(&harness.root))
                .collect::<BTreeSet<_>>()
                .len(),
            dead_count,
            "{dead_count} distinct intent paths: no earlier ownership evidence was overwritten"
        );
        assert_eq!(
            fs::read_dir(containers_dir(&harness.root))
                .expect("the namespace")
                .count(),
            dead_count
        );

        let complete = harness
            .census(&resume(RUN_A, RESUMING))
            .expect("the census completes");
        let report = complete.report();
        assert_eq!(
            report.reclaimed.len(),
            dead_count,
            "{dead_count} dead incarnations, {} reclaimed",
            report.reclaimed.len()
        );
        let reclaimed_incarnations: BTreeSet<&str> = report
            .reclaimed
            .iter()
            .map(|entry| entry.incarnation.as_str())
            .collect();
        assert_eq!(
            reclaimed_incarnations,
            INCARNATIONS
                .iter()
                .take(dead_count)
                .copied()
                .collect::<BTreeSet<_>>(),
            "the reclaimed set is not exactly the dead incarnations"
        );
        for name in &names {
            assert!(!harness.holds(name) && !harness.intent_exists(name));
        }
        assert_eq!(
            fs::read_dir(containers_dir(&harness.root))
                .expect("the namespace")
                .count(),
            0,
            "the namespace is empty: every record was removed, not merely the last one"
        );
    }
}

#[test]
fn concurrent_reclaimers_converge() {
    const ROUNDS: usize = 24;
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let probe = shell_probe();
    let mut interleaved = 0_usize;

    for round in 0..ROUNDS {
        let tree = scratch(&format!("converge-{round}"));
        let root = tree.path().to_path_buf();
        let trace = ContainerTrace::off();
        let runtime = Arc::new(FakeRuntime::new(trace.clone()));
        let names: Vec<ContainerName> = (0..4)
            .map(|ordinal| {
                let invocation =
                    InvocationId::probe(ProbeTarget::Shell, ordinal).expect("a probe identity");
                seed(
                    &root,
                    &runtime,
                    &dead,
                    &invocation,
                    Present::Both,
                    Liveness::Running,
                )
            })
            .collect();
        let _ = &probe;
        assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), 4);
        let gate = Arc::new(Barrier::new(2));

        let starts = [
            ("resuming incarnation", resume(RUN_B, INC_2)),
            (
                "foreign write command",
                CensusStart::FreshRun {
                    incarnation: INC_3.to_owned(),
                },
            ),
        ];
        let mut handles = Vec::new();
        for (label, start) in starts {
            let root = root.clone();
            let runtime = Arc::clone(&runtime);
            let gate = Arc::clone(&gate);
            handles.push(std::thread::spawn(move || {
                let liveness = RecordingLiveness::new();
                let view = DisposableDirView::new(ContainerTrace::off());
                let mut hooks = RecordingHooks::new(ContainerTrace::off());
                gate.wait();
                let outcome = run_startup_census(
                    &mut hooks,
                    &Census {
                        private_root: &root,
                        start: &start,
                        runtime: runtime.as_ref(),
                        liveness: &liveness,
                        view: &view,
                    },
                )
                .map(|complete| {
                    let report = complete.report();
                    (
                        report.reclaimed.len(),
                        report
                            .reclaimed
                            .iter()
                            .map(|entry| entry.ownership)
                            .collect::<BTreeSet<_>>(),
                    )
                });
                (label, outcome)
            }));
        }
        let outcomes: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.join().expect("a reclaimer panicked"))
            .collect();
        for (label, outcome) in &outcomes {
            assert!(
                outcome.is_ok(),
                "the {label} refused instead of converging: {outcome:?}"
            );
            if let Ok((_, arms)) = outcome {
                let expected = if *label == "resuming incarnation" {
                    Ownership::OwnRunEarlierIncarnation
                } else {
                    Ownership::ForeignRunDeadOwner
                };
                for arm in arms {
                    assert_eq!(
                        *arm, expected,
                        "the {label} reclaimed through the wrong arm of the liveness rule"
                    );
                }
            }
        }
        for name in &names {
            assert!(runtime.container(name.as_str()).is_none());
            assert!(!name.intent_path(&root).exists());
            assert!(!view_path(&root, name).exists());
        }
        let counts: Vec<usize> = outcomes
            .iter()
            .map(|(_, outcome)| outcome.as_ref().map_or(0, |(count, _)| *count))
            .collect();
        let total: usize = counts.iter().sum();
        assert!(
            total >= names.len(),
            "round {round}: two reclaimers between them reported {total} of {} orphans they \
             removed",
            names.len()
        );
        if counts.iter().all(|count| *count > 0) {
            interleaved += 1;
        }
    }
    assert!(
        interleaved > 0,
        "in none of {ROUNDS} rounds did both reclaimers remove anything, so this fixture never \
         interleaved and `T-CONTAINER.resume_action`'s \"concurrent reclaimers converge\" was \
         not measured"
    );
}

#[test]
fn a_reclaimer_suspended_mid_sequence_converges_with_one_that_finished() {
    struct BlockAt {
        trace: ContainerTrace,
        site: crate::topology::effects::EffectSiteId,
        phase: crate::topology::effects::HookPhase,
        release: Option<std::sync::mpsc::Receiver<()>>,
        arrived: Option<std::sync::mpsc::Sender<()>>,
    }
    impl ContainerHooks for BlockAt {
        fn phase(
            &mut self,
            site: crate::topology::effects::EffectSiteId,
            phase: crate::topology::effects::HookPhase,
        ) -> crate::topology::effects::Injection {
            if site == self.site && phase == self.phase {
                if let Some(arrived) = self.arrived.take() {
                    let _ = arrived.send(());
                }
                if let Some(release) = self.release.take() {
                    let _ = release.recv();
                }
            }
            crate::topology::effects::Injection::Proceed
        }
        fn trace(&self) -> ContainerTrace {
            self.trace.clone()
        }
    }

    let tree = scratch("suspended-reclaimer");
    let root = tree.path().to_path_buf();
    let runtime = Arc::new(FakeRuntime::new(ContainerTrace::off()));
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let name = seed(
        &root,
        &runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );

    let (arrived_tx, arrived_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let slow_root = root.clone();
    let slow_runtime = Arc::clone(&runtime);
    let slow = std::thread::spawn(move || {
        let liveness = RecordingLiveness::new();
        let view = DisposableDirView::new(ContainerTrace::off());
        let mut hooks = BlockAt {
            trace: ContainerTrace::off(),
            site: crate::topology::effects::EffectSiteId::Container(ContainerSite::Remove),
            phase: crate::topology::effects::HookPhase::Before,
            release: Some(release_rx),
            arrived: Some(arrived_tx),
        };
        let start = CensusStart::FreshRun {
            incarnation: INC_2.to_owned(),
        };
        run_startup_census(
            &mut hooks,
            &Census {
                private_root: &slow_root,
                start: &start,
                runtime: slow_runtime.as_ref(),
                liveness: &liveness,
                view: &view,
            },
        )
        .map(|complete| complete.report().reclaimed.len())
    });

    arrived_rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("the slow reclaimer reached Container.Remove");

    let fast = {
        let liveness = RecordingLiveness::new();
        let view = DisposableDirView::new(ContainerTrace::off());
        let mut hooks = RecordingHooks::new(ContainerTrace::off());
        let start = CensusStart::FreshRun {
            incarnation: INC_3.to_owned(),
        };
        run_startup_census(
            &mut hooks,
            &Census {
                private_root: &root,
                start: &start,
                runtime: runtime.as_ref(),
                liveness: &liveness,
                view: &view,
            },
        )
    };
    assert!(fast.is_ok(), "the second reclaimer refused: {fast:?}");
    assert!(!name.intent_path(&root).exists());

    release_tx.send(()).expect("release the slow reclaimer");
    let slow = slow.join().expect("the slow reclaimer panicked");
    assert!(
        slow.is_ok(),
        "a reclaimer resumed into an already-converged machine and refused: {slow:?}"
    );
    assert!(runtime.container(name.as_str()).is_none());
    assert!(!view_path(&root, &name).exists());
}

#[test]
fn schema4_probe_container_owned_during_preflight_untouched_by_foreign_census() {
    let mut harness = Harness::new("preflight-probes");
    let preflighting = Owner::new(RUN_A, INC_1, REPO_KEY_A).with_policy(POLICY_A);
    let dead = Owner::new(RUN_B, INC_2, REPO_KEY_B).with_policy(POLICY_B);
    harness.liveness.set_live(&preflighting.run_dir);

    let mut held = Vec::new();
    for invocation in [shell_probe(), agent_probe()] {
        held.push(seed(
            &harness.root,
            &harness.runtime,
            &preflighting,
            &invocation,
            Present::Both,
            Liveness::Running,
        ));
    }
    let orphan = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );

    let complete = harness
        .census(&fresh(INC_3))
        .expect("a concurrent foreign census");
    let report = complete.report();
    assert_eq!(report.untouched.len(), 2);
    for name in &held {
        assert!(report.was_untouched(name));
        assert!(harness.holds(name), "a preflighting run's probe was killed");
        assert!(harness.intent_exists(name));
    }
    assert_eq!(report.reclaimed.len(), 1);
    assert_eq!(report.reclaimed[0].name, orphan);
    assert!(!harness.holds(&orphan));

    assert_eq!(
        held.iter().collect::<BTreeSet<_>>().len(),
        2,
        "a shell probe and an agent probe, two distinct names"
    );
}

#[test]
fn census_refuses_when_intents_exist_without_reachable_runtime() {
    let harness = Harness::new("intents-without-runtime");
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let name = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::IntentOnly,
        Liveness::Gone,
    );
    harness.runtime.set_unreachable(RuntimeOp::ListByLabel);
    assert!(
        harness.runtime.probe().is_ok(),
        "`probe` still answers: an implementation that gated on it would proceed here"
    );

    let error = harness
        .census(&fresh(INC_2))
        .expect_err("intents exist and the runtime cannot be reached");
    let message = refusal(&error);
    assert!(message.contains("cannot be reached"), "{message}");
    assert!(
        message.contains("prove those containers terminated"),
        "{message}"
    );
    assert!(
        harness.intent_exists(&name),
        "the refusal happened before any effect: the record is untouched"
    );
    assert!(
        harness.trace.sites().is_empty(),
        "the refusal reached a funnel site: {:#?}",
        harness.trace.rendered()
    );

    harness.runtime.set_reachable(RuntimeOp::ListByLabel);
    let complete = harness.census(&fresh(INC_2)).expect("now it proceeds");
    assert_eq!(complete.report().reclaimed.len(), 1);
    assert!(!harness.intent_exists(&name));
}

#[test]
fn census_proceeds_without_runtime_when_no_intent_exists() {
    evidence_and_reachability::census_proceeds_without_runtime_when_no_intent_exists();
}

#[test]
fn a_reachable_runtime_that_refuses_to_list_refuses_the_write_command() {
    evidence_and_reachability::a_reachable_runtime_that_refuses_to_list_refuses_the_write_command();
}

#[test]
fn census_report_names_reclaimed_probe_boundary() {
    let harness = Harness::new("boundary-from-digest");
    let one = Owner::new(RUN_B, INC_1, REPO_KEY_A).with_policy(POLICY_A);
    let two = Owner::new(RUN_C, INC_2, REPO_KEY_B).with_policy(POLICY_B);
    assert_ne!(one.policy, two.policy, "two distinct runner policies");

    let first = seed(
        &harness.root,
        &harness.runtime,
        &one,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let second = seed(
        &harness.root,
        &harness.runtime,
        &two,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );

    let complete = harness.census(&fresh(INC_3)).expect("the census completes");
    let report = complete.report();
    assert_eq!(report.reclaimed.len(), 2);
    assert_eq!(
        report.boundary_of(&first),
        Some(&Boundary::FromIntent(POLICY_A.to_owned()))
    );
    assert_eq!(
        report.boundary_of(&second),
        Some(&Boundary::FromIntent(POLICY_B.to_owned()))
    );
    let digests: BTreeSet<Option<&str>> = report
        .reclaimed
        .iter()
        .map(|entry| entry.boundary.digest())
        .collect();
    assert_eq!(
        digests.len(),
        2,
        "the report carried one boundary for two containers with different policies"
    );

    let recorded: BTreeSet<String> = [POLICY_A, POLICY_B]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let reported: BTreeSet<String> = report
        .reclaimed
        .iter()
        .filter_map(|entry| entry.boundary.digest().map(str::to_owned))
        .collect();
    assert_eq!(reported, recorded);

    assert!(!harness.root.join("events.jsonl").exists());
}

#[test]
fn an_intent_naming_this_processs_own_incarnation_is_refused_before_any_effect() {
    let cells: [(&str, &str, &str, bool, bool); 6] = [
        ("own-run-own-incarnation", RUN_A, INC_1, false, true),
        ("own-run-earlier-incarnation", RUN_A, INC_2, false, false),
        (
            "foreign-run-own-incarnation-lock-free",
            RUN_C,
            INC_1,
            false,
            false,
        ),
        (
            "foreign-run-own-incarnation-lock-held",
            RUN_C,
            INC_1,
            true,
            false,
        ),
        (
            "foreign-run-earlier-incarnation-lock-free",
            RUN_C,
            INC_2,
            false,
            false,
        ),
        (
            "foreign-run-earlier-incarnation-lock-held",
            RUN_C,
            INC_2,
            true,
            false,
        ),
    ];
    assert_eq!(
        cells
            .iter()
            .map(|(_, run, incarnation, held, _)| (run, incarnation, held))
            .collect::<BTreeSet<_>>()
            .len(),
        6,
        "six distinct cells of {{owner run}} x {{incarnation}} x {{lock}}"
    );
    assert_eq!(
        cells
            .iter()
            .filter(|(_, _, _, _, refuses)| *refuses)
            .count(),
        1,
        "exactly one cell of the grid is arm (i)'s own-incarnation refusal; if a second one \
         refuses, the comparison has been hoisted in front of the owner-run split again"
    );

    for (tag, run_id, incarnation, lock_held, refuses) in cells {
        let mut harness = Harness::new(&format!("own-incarnation-{tag}"));
        let orphan_owner = Owner::new(RUN_B, INC_3, REPO_KEY_B);
        let orphan = seed(
            &harness.root,
            &harness.runtime,
            &orphan_owner,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );
        let suspect_owner = Owner::new(run_id, incarnation, REPO_KEY_A);
        if lock_held {
            harness.liveness.set_live(&suspect_owner.run_dir);
        }
        let suspect = seed(
            &harness.root,
            &harness.runtime,
            &suspect_owner,
            &agent_probe(),
            Present::Both,
            Liveness::Running,
        );

        let outcome = harness.census(&resume(RUN_A, INC_1));
        if refuses {
            let error = outcome.expect_err("refused");
            let message = refusal(&error);
            assert!(message.contains("own incarnation"), "[{tag}] {message}");
            assert!(
                message.contains("cannot exist at census time"),
                "[{tag}] {message}"
            );
            assert!(
                harness.trace.sites().is_empty(),
                "[{tag}] the census reclaimed something and then refused: {:#?}",
                harness.trace.rendered()
            );
            assert!(
                harness.holds(&orphan) && harness.intent_exists(&orphan),
                "[{tag}] the other orphan was reclaimed on behalf of a write command that refused"
            );
            assert!(
                harness.holds(&suspect) && harness.intent_exists(&suspect),
                "[{tag}] the container the census refused over was killed anyway"
            );
        } else {
            let complete = outcome.expect("an earlier incarnation is reclaimable or skipped");
            assert!(!harness.holds(&orphan), "[{tag}] the dead orphan survived");
            assert_eq!(
                harness.holds(&suspect),
                lock_held,
                "[{tag}] a live foreign owner's container was killed, or a dead one survived"
            );
            assert_eq!(
                complete.report().was_untouched(&suspect),
                lock_held,
                "[{tag}] the report disagrees with what happened to the machine"
            );
        }
    }
}

#[test]
fn a_live_foreign_owners_container_naming_this_incarnation_is_refused_and_not_killed() {
    for (tag, incarnation) in [("own", INC_1), ("earlier", INC_2)] {
        let mut harness = Harness::new(&format!("held-foreign-{tag}"));
        let owner = Owner::new(RUN_C, incarnation, REPO_KEY_B);
        harness.liveness.set_live(&owner.run_dir);
        let container = seed(
            &harness.root,
            &harness.runtime,
            &owner,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );

        let complete = harness
            .census(&resume(RUN_A, INC_1))
            .expect("a live foreign owner is skipped, whatever its incarnation");
        assert!(complete.report().was_untouched(&container), "[{tag}]");
        assert_eq!(
            complete
                .report()
                .untouched
                .iter()
                .map(|entry| entry.ownership)
                .collect::<Vec<_>>(),
            vec![Ownership::ForeignRunLiveOwner],
            "[{tag}]"
        );
        assert!(
            harness.holds(&container),
            "[{tag}] a live owner's container was killed"
        );
        assert!(harness.intent_exists(&container), "[{tag}]");
        assert!(harness.view_exists(&container), "[{tag}]");
        assert!(
            harness.trace.sites().is_empty(),
            "[{tag}] the funnel touched a live owner's container: {:#?}",
            harness.trace.rendered()
        );
    }
}

#[test]
fn a_dead_foreign_owners_container_naming_this_incarnation_is_reclaimed() {
    for (tag, lock_held) in [("free", false), ("held", true)] {
        let mut harness = Harness::new(&format!("dead-foreign-own-incarnation-{tag}"));
        let owner = Owner::new(RUN_C, INC_1, REPO_KEY_B);
        if lock_held {
            harness.liveness.set_live(&owner.run_dir);
        }
        let container = seed(
            &harness.root,
            &harness.runtime,
            &owner,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );

        let complete = harness
            .census(&resume(RUN_A, INC_1))
            .expect("arm (ii) classifies by the owner's lock, whatever the incarnation");
        let report = complete.report();
        assert_eq!(
            report.was_untouched(&container),
            lock_held,
            "[{tag}] the report disagrees with the owner's lock"
        );
        assert_eq!(
            harness.holds(&container),
            lock_held,
            "[{tag}] a dead owner's container survived, or a live owner's was killed"
        );
        assert_eq!(
            harness.intent_exists(&container),
            lock_held,
            "[{tag}] the intent record and the container disagree"
        );
        assert_eq!(
            report
                .reclaimed
                .iter()
                .map(|entry| entry.ownership)
                .collect::<Vec<_>>(),
            if lock_held {
                Vec::new()
            } else {
                vec![Ownership::ForeignRunDeadOwner]
            },
            "[{tag}]"
        );
        harness.liveness.with_probe_log(|log| {
            assert_eq!(
                log,
                std::slice::from_ref(&owner.run_dir),
                "[{tag}] arm (ii) reached without probing the owner's run.lock"
            );
        });
    }
}

#[test]
fn a_labeled_container_this_census_cannot_own_blocks_admission() {
    evidence_and_reachability::a_labeled_container_this_census_cannot_own_blocks_admission();
}

#[test]
fn a_name_that_disagrees_with_its_own_record_refuses() {
    evidence_and_reachability::a_name_that_disagrees_with_its_own_record_refuses();
}

#[test]
fn labels_and_a_record_that_disagree_about_the_owner_refuse() {
    evidence_and_reachability::labels_and_a_record_that_disagree_about_the_owner_refuse();
}

#[test]
fn the_stable_prefix_barrier_refuses_each_of_its_four_predicates_independently() {
    ownership_and_barrier::the_stable_prefix_barrier_refuses_each_of_its_four_predicates_independently();
}

#[test]
fn both_halves_of_discovery_are_scanned_and_every_cell_is_classified() {
    let harness = Harness::new("both-halves");
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let invocations = [
        InvocationId::probe(ProbeTarget::Shell, 0).expect("shell probe 0"),
        InvocationId::probe(ProbeTarget::Shell, 1).expect("shell probe 1"),
        agent_probe(),
    ];
    let cells = [Present::Both, Present::IntentOnly, Present::LabelOnly];
    let mut expected = Vec::new();
    for (invocation, present) in invocations.iter().zip(cells) {
        let name = seed(
            &harness.root,
            &harness.runtime,
            &dead,
            invocation,
            present,
            Liveness::Running,
        );
        expected.push((
            name,
            match present {
                Present::Both => DiscoveredBy::IntentAndLabel,
                Present::IntentOnly | Present::IntentAndViewAfterReaper => DiscoveredBy::IntentOnly,
                Present::LabelOnly => DiscoveredBy::LabelOnly,
            },
        ));
    }

    let complete = harness.census(&fresh(INC_2)).expect("the census completes");
    let report = complete.report();
    assert_eq!(report.reclaimed.len(), 3);
    for (name, discovered_by) in &expected {
        let entry = report
            .reclaimed
            .iter()
            .find(|entry| &entry.name == name)
            .unwrap_or_else(|| panic!("`{name}` was not reclaimed: {:#?}", report.reclaimed));
        assert_eq!(entry.discovered_by, *discovered_by);
        assert!(!harness.holds(name) && !harness.intent_exists(name));
    }
    let cells: BTreeSet<DiscoveredBy> = report
        .reclaimed
        .iter()
        .map(|entry| entry.discovered_by)
        .collect();
    assert_eq!(
        cells.into_iter().collect::<Vec<_>>(),
        DiscoveredBy::ALL.to_vec(),
        "the fixture reached every cell the enum declares"
    );

    let empty = Harness::new("neither-half");
    let complete = empty.census(&fresh(INC_2)).expect("an empty namespace");
    assert!(complete.report().reclaimed.is_empty());
}

#[test]
fn the_private_root_label_this_census_filters_on_is_the_one_the_intent_writes() {
    path_labels::the_private_root_label_this_census_filters_on_is_the_one_the_intent_writes();
}

#[test]
fn the_private_root_label_is_injective_over_hostile_roots() {
    path_labels::the_private_root_label_is_injective_over_hostile_roots();
}

#[test]
fn every_topology_write_command_performs_the_census() {
    let mut reclaimed_by = Vec::new();
    for command in WriteCommand::ALL {
        let harness = Harness::new(&format!("write-command-{}", command.name()));
        let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
        let name = seed(
            &harness.root,
            &harness.runtime,
            &dead,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );
        let start = match command {
            WriteCommand::Run => fresh(INC_2),
            WriteCommand::Resume => resume(RUN_A, INC_2),
        };
        let complete = harness.census(&start).expect("the census completes");
        assert_eq!(complete.report().command, *command);
        assert_eq!(complete.report().reclaimed.len(), 1);
        assert!(!harness.holds(&name));
        reclaimed_by.push(*command);
    }
    assert_eq!(reclaimed_by, WriteCommand::ALL.to_vec());
    assert_eq!(WriteCommand::ALL.len(), 2);
}

#[test]
fn census_returns_the_only_token_that_reaches_a_consumer() {
    token_census::census_returns_the_only_token_that_reaches_a_consumer();
}

#[test]
fn the_token_scan_excuses_a_return_position_and_nothing_else() {
    token_census::the_token_scan_excuses_a_return_position_and_nothing_else();

    #[cfg(unix)]
    {
        let tree = scratch("token-census-metadata");
        let unavailable = tree.path().join("unavailable");
        std::os::unix::fs::symlink(tree.path().join("missing-target"), &unavailable)
            .expect("metadata failure fixture");
        let expected_error = fs::metadata(&unavailable).expect_err("the link target is absent");
        let failure = std::panic::catch_unwind(|| token_census::walk(tree.path()))
            .expect_err("the token census reports source metadata failures");
        let message = failure
            .downcast_ref::<String>()
            .expect("the metadata failure includes a diagnostic");
        assert_eq!(
            message,
            &format!("metadata {}: {expected_error}", unavailable.display())
        );
    }
}

#[test]
fn r20_is_persistent_output_in_every_at_run_end_outcome_and_no_census_path_touches_it() {
    const AT_RUN_END: &[(&str, &str)] = &[
        ("Complete", "persistent_output"),
        ("Parked", "persistent_output"),
        ("Halted", "persistent_output"),
        ("BudgetExceeded", "persistent_output"),
        ("NoRunFinished", "persistent_output"),
    ];
    assert_eq!(AT_RUN_END.len(), 5);
    let dispositions: BTreeSet<&str> = AT_RUN_END.iter().map(|(_, value)| *value).collect();
    assert_eq!(
        dispositions.into_iter().collect::<Vec<_>>(),
        vec!["persistent_output"],
        "R20 is operator-owned in every outcome; a row with a `pruned` cell is a row a run \
         may clean up"
    );

    let harness = Harness::new("r20-untouched");
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    harness.runtime.add_volume("upstroke-claude-code");
    for invocation in [shell_probe(), agent_probe()] {
        seed(
            &harness.root,
            &harness.runtime,
            &dead,
            &invocation,
            Present::Both,
            Liveness::Running,
        );
    }
    let complete = harness.census(&fresh(INC_2)).expect("the census completes");
    assert_eq!(complete.report().reclaimed.len(), 2);
    assert!(
        !harness.trace.ops().contains(&RuntimeOp::InspectVolume),
        "a census inspected a volume: {:?}",
        harness.trace.ops()
    );
    assert!(
        harness
            .runtime
            .volume_present("upstroke-claude-code")
            .expect("ask the runtime"),
        "the volume this census reclaimed containers around is still there"
    );

    let production =
        crate::effects::blank_comments_and_strings(&crate::effects::production_region(
            &fs::read_to_string(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/runner/container/census.rs"),
            )
            .expect("the census module"),
        ));
    for needle in ["volume_present", "add_volume", "remove_volume"] {
        assert!(!production.contains(needle), "the census names `{needle}`");
    }
}

#[test]
fn r26_is_released_in_four_outcomes_and_the_census_is_the_mechanism_for_no_run_finished() {
    const AT_RUN_END: &[(&str, &str)] = &[
        ("Complete", "released"),
        ("Parked", "released"),
        ("Halted", "released"),
        ("BudgetExceeded", "released"),
        ("NoRunFinished", "reclaimed at the next write-command start"),
    ];
    assert_eq!(AT_RUN_END.len(), 5);
    assert_eq!(
        AT_RUN_END
            .iter()
            .filter(|(_, value)| *value == "released")
            .count(),
        4,
        "a container surviving a park or a budget stop keeps spending while the run is \
         supposed to be quiescent"
    );

    let harness = Harness::new("r26-no-run-finished");
    let never_finished = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let name = seed(
        &harness.root,
        &harness.runtime,
        &never_finished,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    assert!(
        harness.view_exists(&name),
        "R19's directory is there to prune"
    );
    harness.census(&fresh(INC_2)).expect("the census completes");
    assert!(!harness.holds(&name), "R26: the container");
    assert!(!harness.view_exists(&name), "R19: the view");
    assert!(!harness.intent_exists(&name), "R26: the intent record");
    assert!(
        fs::read_dir(containers_dir(&harness.root))
            .expect("the namespace")
            .next()
            .is_none(),
        "the ledgers balance: nothing is left in the namespace"
    );
}

#[test]
fn a_container_that_never_terminates_exhausts_the_bounded_observation_and_refuses() {
    let tree = scratch("never-terminates");
    let root = tree.path();
    let trace = ContainerTrace::recording();
    let inner = Arc::new(FakeRuntime::new(trace.clone()));
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let name = seed(
        root,
        &inner,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let wedged = WedgedRuntime {
        inner: Arc::clone(&inner),
    };
    let liveness = RecordingLiveness::new();
    let view = DisposableDirView::new(trace.clone());
    let mut hooks = RecordingHooks::new(trace.clone());
    let start = fresh(INC_2);
    let error = run_startup_census(
        &mut hooks,
        &Census {
            private_root: root,
            start: &start,
            runtime: &wedged,
            liveness: &liveness,
            view: &view,
        },
    )
    .expect_err("a container that never terminates cannot be reclaimed");
    let message = refusal(&error);
    assert!(
        message.contains(&format!("after {TERMINATION_OBSERVATIONS} observations")),
        "{message}"
    );
    assert!(message.contains("blocks admission"), "{message}");
    assert_eq!(
        trace
            .ops()
            .into_iter()
            .filter(|op| *op == RuntimeOp::Observe)
            .count(),
        TERMINATION_OBSERVATIONS,
        "the wait is bounded: exactly the declared number of observations, not a spin"
    );
    assert!(
        trace.position_starting("rt:remove:").is_none(),
        "`docker rm` was issued before termination was proven: {:#?}",
        trace.rendered()
    );
    assert!(inner.container(name.as_str()).is_some());
}

#[test]
fn the_reapers_container_selector_names_the_incarnation_and_not_the_root_alone() {
    let roots = [Path::new("/srv/a"), Path::new("/srv/b")];
    let incarnations = [INC_1, INC_2];
    let mut rendered = BTreeSet::new();
    for root in roots {
        for incarnation in incarnations {
            let scope = super::ReaperContainerScope::new("/usr/bin/docker", root, incarnation)
                .expect("a scope");
            let argv = scope.list_argv();
            assert_eq!(argv[0], "/usr/bin/docker");
            assert_eq!(argv[1], "ps");
            assert!(
                argv.contains(&"--all".to_owned()),
                "an exited container still holds its name, its labels and its layer: {argv:?}"
            );
            let filters: Vec<&String> = argv
                .iter()
                .filter(|argument| argument.starts_with("label="))
                .collect();
            assert_eq!(filters.len(), 2, "{argv:?}");
            assert!(filters.contains(&&format!(
                "label={LABEL_PRIVATE_ROOT}={}",
                private_root_label(root)
            )));
            assert!(filters.contains(&&format!("label={LABEL_INCARNATION}={incarnation}")));
            assert_eq!(
                filters.iter().collect::<BTreeSet<_>>().len(),
                2,
                "two filters carrying one value is one filter"
            );
            rendered.insert(argv.join(" "));
        }
    }
    assert_eq!(
        rendered.len(),
        4,
        "two roots and two incarnations, varied independently, must give four distinct \
         selectors; a selector that dropped either component gives two"
    );

    let scope = super::ReaperContainerScope::new("docker", roots[0], INC_1).expect("a scope");
    assert_eq!(scope.kill_argv("abc"), vec!["docker", "kill", "abc"]);
    assert_eq!(
        scope.remove_argv("abc"),
        vec!["docker", "rm", "--force", "--volumes", "abc"]
    );
    assert_eq!(scope.program(), Path::new("docker"));
}

#[test]
fn a_reaper_scope_whose_label_value_could_widen_the_filter_cannot_reach_the_reaper() {
    let good_root = Path::new("/srv/private");
    let hostile = ["", "01KZ\nlabel=upstroke.run", "a,b", "a=b"];
    assert_eq!(
        hostile.iter().collect::<BTreeSet<_>>().len(),
        4,
        "four distinct hostile values"
    );
    for value in hostile {
        assert!(
            super::ReaperContainerScope::new("docker", good_root, value).is_err(),
            "`{value}` was accepted as an incarnation"
        );
    }

    assert!(
        super::ReaperContainerScope::new("docker", Path::new(""), INC_1).is_err(),
        "an empty private root renders an empty filter value"
    );
    for value in ["01KZ\nlabel=upstroke.run", "a,b", "a=b"] {
        let scope = super::ReaperContainerScope::new("docker", Path::new(value), INC_1)
            .unwrap_or_else(|error| {
                panic!("`{value}` is a legal directory name and was refused: {error}")
            });
        let argv = scope.list_argv();
        let filters: Vec<&String> = argv
            .iter()
            .filter(|argument| argument.starts_with(LABEL_FILTER))
            .collect();
        assert_eq!(
            filters.len(),
            2,
            "`{value}` produced {filters:?}, not two filters"
        );
        assert!(
            filters.contains(&&format!(
                "{LABEL_FILTER}{LABEL_PRIVATE_ROOT}={}",
                private_root_label(Path::new(value))
            )),
            "{argv:?}"
        );
        assert!(
            filters.contains(&&format!("{LABEL_FILTER}{LABEL_INCARNATION}={INC_1}")),
            "{argv:?}"
        );
    }

    assert!(super::ReaperContainerScope::new("docker", good_root, INC_1).is_ok());
}

fn real_docker_census_owners() -> (Owner, Owner) {
    const REAL_RUN_LIVE: &str = "01KZTREALLIVE00000000000AA";
    const REAL_RUN_DEAD: &str = "01KZTREALDEAD00000000000BB";
    let key = crate::runner::container::fake::slot_repo_key();
    (
        Owner::new(REAL_RUN_LIVE, INC_1, key),
        Owner::new(REAL_RUN_DEAD, INC_2, key),
    )
}

#[test]
fn the_gated_censuss_names_are_scoped_to_this_build_slot() {
    let (live, dead) = real_docker_census_owners();
    let names = [live.name(&shell_probe()), dead.name(&shell_probe())];
    let borrowed: Vec<&crate::runner::container::intent::ContainerName> = names.iter().collect();

    assert_ne!(
        names[0], names[1],
        "the two owners build one name, so the census creates one container and its \
         dead-versus-live comparison has nothing to compare"
    );
    assert!(
        crate::runner::container::fake::unscoped_names(&borrowed).is_empty(),
        "a name this test's pre-clean will kill is one another build slot's suite asks for too, \
         so the kill lands on that suite's live container: {:?}",
        crate::runner::container::fake::unscoped_names(&borrowed)
    );
}

#[test]
fn real_docker_census_reclaims_a_dead_owner_and_spares_a_live_one() {
    let trace = ContainerTrace::recording();
    let docker = match crate::runner::container::docker_gate(
        "real_docker_census_reclaims_a_dead_owner_and_spares_a_live_one",
        trace.clone(),
    ) {
        Ok(docker) => docker,
        Err(reason) => {
            assert_eq!(
                reason,
                crate::runner::container::fake::absent_reason(),
                "a Docker-gated test skipped for a reason the gate does not know about"
            );
            return;
        }
    };
    let mut image_errors = Vec::new();
    let image = ["alpine:3.20", "busybox:latest", "debian:stable-slim"]
        .into_iter()
        .find_map(|reference| match docker.image_by_reference(reference) {
            Ok(image) => image,
            Err(error) => {
                image_errors.push(format!("{reference}: {error}"));
                None
            }
        });
    let Some(image) = image else {
        assert!(
            image_errors.is_empty(),
            "Docker fixture image lookup failures: {image_errors:?}"
        );
        assert!(
            std::env::var_os(crate::runner::container::fake::REQUIRE_DOCKER).is_none(),
            "UPSTROKE_REQUIRE_DOCKER is set and the runtime holds none of the images these \
             tests may use; they never pull (non_goals[1])"
        );
        return;
    };

    let tree = scratch("real-docker-census");
    let root = tree.path();
    let (live, dead) = real_docker_census_owners();
    let live_name = live.name(&shell_probe());
    let dead_name = dead.name(&shell_probe());
    let mut liveness = RecordingLiveness::new();
    liveness.set_live(&live.run_dir);

    crate::runner::container::fake::preclean_names(
        docker.as_ref(),
        &DisposableDirView::new(ContainerTrace::off()),
        root,
        &[&live_name, &dead_name],
    );

    let run = || -> Result<_, String> {
        for (owner, name) in [(&live, &live_name), (&dead, &dead_name)] {
            let record = owner.record(&shell_probe());
            let mut hooks = RecordingHooks::new(ContainerTrace::off());
            write_intent(&mut hooks, ContainerSite::WriteIntent, root, name, &record)
                .map_err(|error| format!("write the intent for {name}: {error}"))?;
            let plan = crate::runner::container::LaunchPlan {
                private_root: root.to_path_buf(),
                name: name.clone(),
                invocation: shell_probe(),
                spec: crate::runner::container::runtime::CreateSpec {
                    name: name.as_str().to_owned(),
                    image_id: image.id.clone(),
                    labels: record.labels(root),
                    mounts: Vec::new(),
                    env: Vec::new(),
                    command: vec!["sleep".to_owned(), "120".to_owned()],
                    workdir: None,
                    read_only_root: true,
                    user: None,
                    open_stdin: false,
                },
                intent: record,
                view: crate::runner::container::GitViewRequest {
                    path: view_path(root, name),
                    workspace: root.to_path_buf(),
                    head: None,
                },
            };
            let view = DisposableDirView::new(ContainerTrace::off());
            let mut hooks = RecordingHooks::new(ContainerTrace::off());
            crate::runner::container::launch(&mut hooks, docker.as_ref(), &view, &plan)
                .map_err(|error| format!("launch Docker fixture {name}: {error}"))?;
        }

        let view = DisposableDirView::new(trace.clone());
        let mut hooks = RecordingHooks::new(trace.clone());
        let start = fresh(INC_3);
        let complete = run_startup_census(
            &mut hooks,
            &Census {
                private_root: root,
                start: &start,
                runtime: docker.as_ref(),
                liveness: &liveness,
                view: &view,
            },
        )
        .map_err(|error| format!("the census refused against real Docker: {error}"))?;
        let live_state = docker
            .observe(live_name.as_str(), QuestionBound::Runtime)
            .map_err(|error| format!("observe the live owner's container: {error}"))?;
        let dead_state = docker
            .observe(dead_name.as_str(), QuestionBound::Runtime)
            .map_err(|error| format!("observe the dead owner's container: {error}"))?;
        Ok((complete, live_state, dead_state))
    };
    let outcome = run();
    let cleanup = |name: &ContainerName| -> Result<(), String> {
        let view = DisposableDirView::new(ContainerTrace::off());
        let mut hooks = RecordingHooks::new(ContainerTrace::off());
        crate::runner::container::reclaim(
            &mut hooks,
            docker.as_ref(),
            &view,
            root,
            name,
            Some(&view_path(root, name)),
        )
        .map_err(|error| format!("reclaim Docker fixture {name}: {error}"))?;
        for _ in 0..TERMINATION_OBSERVATIONS {
            let state = docker
                .observe(name.as_str(), QuestionBound::Runtime)
                .map_err(|error| format!("observe Docker fixture {name} after reclaim: {error}"))?;
            if state == Liveness::Gone {
                return Ok(());
            }
        }
        Err(format!(
            "Docker fixture {name} remained after {TERMINATION_OBSERVATIONS} observations"
        ))
    };
    let cleanup_failures: Vec<_> = [&live_name, &dead_name]
        .into_iter()
        .filter_map(|name| cleanup(name).err())
        .collect();
    let (complete, live_still_there, dead_gone) = outcome.unwrap_or_else(|error| {
        panic!("{error}. Docker fixture cleanup failures: {cleanup_failures:?}")
    });
    assert!(
        cleanup_failures.is_empty(),
        "Docker fixture cleanup failures: {cleanup_failures:?}"
    );

    let report = complete.report();
    let [reclaimed] = report.reclaimed.as_slice() else {
        panic!("expected one reclaimed container: {report:#?}");
    };
    let [untouched] = report.untouched.as_slice() else {
        panic!("expected one untouched container: {report:#?}");
    };
    assert_eq!(reclaimed.name, dead_name);
    assert_eq!(
        reclaimed.boundary,
        Boundary::FromIntent(POLICY_A.to_owned())
    );
    assert_eq!(untouched.name, live_name);
    assert_eq!(
        dead_gone,
        Liveness::Gone,
        "the real runtime still holds the dead owner's container"
    );
    assert_eq!(
        live_still_there,
        Liveness::Running,
        "a live owner's real container was stopped by a foreign census"
    );
}

#[cfg(unix)]
#[test]
fn a_record_that_vanishes_between_the_scan_and_the_read_is_skipped() {
    let harness = Harness::new("vanishing-record");
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let real = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let vanished = dead.name(&agent_probe());
    let path = vanished.intent_path(&harness.root);
    std::os::unix::fs::symlink(harness.root.join("this-record-is-gone"), &path)
        .expect("a dangling entry in the namespace");
    assert!(fs::symlink_metadata(&path).is_ok(), "read_dir will list it");
    assert_eq!(
        fs::read(&path)
            .expect_err("and reading it answers NotFound")
            .kind(),
        std::io::ErrorKind::NotFound,
        "the fixture must produce the losing reclaimer's exact answer"
    );

    let complete = harness
        .census(&fresh(INC_2))
        .expect("a record another reclaimer removed is not a reason to refuse a write command");
    let report = complete.report();
    assert_eq!(report.reclaimed.len(), 1, "{:#?}", report.reclaimed);
    assert_eq!(report.reclaimed[0].name, real);
    assert!(!harness.holds(&real));

    let malformed = Harness::new("malformed-record");
    let torn = dead.name(&shell_probe());
    let torn_path = torn.intent_path(&malformed.root);
    fs::create_dir_all(torn_path.parent().expect("the namespace")).expect("namespace");
    fs::write(&torn_path, b"{ this is not a container intent").expect("a damaged record");
    assert!(
        malformed.census(&fresh(INC_2)).is_err(),
        "a damaged record was treated as an absent one"
    );

    let protected = Harness::new("unreadable-record");
    let locked = dead.name(&agent_probe());
    let locked_path = locked.intent_path(&protected.root);
    fs::create_dir_all(locked_path.parent().expect("the namespace")).expect("namespace");
    fs::write(&locked_path, b"{}").expect("a record");
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&locked_path, fs::Permissions::from_mode(0o000))
            .expect("make the record unreadable");
    }
    let outcome = protected.census(&fresh(INC_2));
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(&locked_path, fs::Permissions::from_mode(0o600));
    }
    assert!(
        outcome.is_err(),
        "a record that is THERE and cannot be read was treated as one that is gone; the \
         already-gone tolerance is about a delete in flight, not about every PermissionDenied"
    );
}

#[test]
fn the_recorded_run_directory_distinguishes_directories_a_lossy_rendering_merged() {
    path_labels::the_recorded_run_directory_distinguishes_directories_a_lossy_rendering_merged();
}

#[test]
#[cfg(unix)]
fn a_live_owner_under_a_hostile_run_directory_is_probed_where_it_actually_is() {
    let mut harness = Harness::new("hostile-run-dir-live-owner");
    let real = PathBuf::from(r"/repo\a/.upstroke/runs/B");
    let lossy = PathBuf::from("/repo/a/.upstroke/runs/B");
    assert_ne!(real, lossy);

    let live = Owner::new(RUN_B, INC_2, REPO_KEY_A).with_run_dir(real);
    harness.liveness.set_live(&live.run_dir);
    let held = seed(
        &harness.root,
        &harness.runtime,
        &live,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let dead = Owner::new(RUN_C, INC_3, REPO_KEY_B);
    let orphan = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &agent_probe(),
        Present::Both,
        Liveness::Running,
    );

    let complete = harness.census(&fresh(INC_1)).expect("a foreign census");
    harness.liveness.with_probe_log(|log| {
        assert!(
            log.contains(&live.run_dir),
            "the census never asked about the directory the owner actually locked: {log:?}"
        );
        assert!(
            !log.contains(&lossy),
            "the census probed `{}`, a different real directory, where there is no lock: {log:?}",
            lossy.display()
        );
    });
    assert!(
        complete.report().was_untouched(&held),
        "a live owner's container was reclaimed"
    );
    assert!(harness.holds(&held) && harness.intent_exists(&held));
    assert!(
        !harness.holds(&orphan),
        "the dead orphan beside it survived"
    );
}

#[test]
#[cfg(unix)]
fn a_label_only_container_under_a_hostile_run_directory_reaches_the_same_lock() {
    let mut harness = Harness::new("hostile-run-dir-label-only");
    let real = PathBuf::from(r"/repo\a/.upstroke/runs/B");
    let live = Owner::new(RUN_B, INC_2, REPO_KEY_A).with_run_dir(real);
    harness.liveness.set_live(&live.run_dir);
    let held = seed(
        &harness.root,
        &harness.runtime,
        &live,
        &shell_probe(),
        Present::LabelOnly,
        Liveness::Running,
    );

    let complete = harness.census(&fresh(INC_1)).expect("a foreign census");
    harness.liveness.with_probe_log(|log| {
        assert_eq!(
            log,
            std::slice::from_ref(&live.run_dir),
            "the label half of discovery probed a different directory than the record half"
        );
    });
    assert!(complete.report().was_untouched(&held));
    assert_eq!(
        complete.report().untouched[0].discovered_by,
        DiscoveredBy::LabelOnly
    );
    assert!(harness.holds(&held));
}

#[test]
fn a_path_label_decodes_exactly_or_refuses() {
    path_labels::a_path_label_decodes_exactly_or_refuses();
}

#[test]
fn a_run_directory_that_names_no_lock_blocks_admission_from_either_source() {
    evidence_and_reachability::a_run_directory_that_names_no_lock_blocks_admission_from_either_source();
}

#[test]
fn a_census_with_no_intents_proceeds_past_every_diagnostic_that_means_unreachable() {
    let diagnostics: [(&str, &str, bool); 4] = [
        (
            "the process cannot use the socket",
            "permission denied while trying to connect to the docker API at \
             unix:///var/run/docker.sock",
            true,
        ),
        (
            "the socket is not there",
            "failed to connect to the docker API at unix:///nonexistent/docker.sock; check if \
             the path is correct and if the daemon is running: dial unix \
             /nonexistent/docker.sock: connect: no such file or directory",
            true,
        ),
        (
            "the daemon is not listening",
            "Cannot connect to the Docker daemon at tcp://127.0.0.1:1. Is the docker daemon \
             running?",
            true,
        ),
        (
            "the daemon answered and would not list",
            "Error response from daemon: conflict: unable to list containers",
            false,
        ),
    ];

    for (what, stderr, unreachable) in diagnostics {
        let harness = Harness::new("no-intents-diagnostic");
        harness
            .runtime
            .set_docker_stderr(RuntimeOp::ListByLabel, stderr);
        let outcome = harness.census(&fresh(INC_1));
        if unreachable {
            let complete = outcome.unwrap_or_else(|error| {
                panic!(
                    "[{what}] a machine with no container evidence refused to run at all: {error}"
                )
            });
            assert_eq!(
                complete.report().runtime_use,
                super::RuntimeUse::NotRequired,
                "[{what}] the report claims the runtime was consulted"
            );
            assert!(complete.report().reclaimed.is_empty(), "[{what}]");
        } else {
            let error = outcome.expect_err("a runtime that answered and would not list");
            let message = refusal(&error);
            assert!(
                message.contains("reached and refused"),
                "[{what}] {message}"
            );
        }

        let harness = Harness::new("one-intent-diagnostic");
        let owner = Owner::new(RUN_B, INC_2, REPO_KEY_A);
        seed(
            &harness.root,
            &harness.runtime,
            &owner,
            &shell_probe(),
            Present::IntentOnly,
            Liveness::Gone,
        );
        harness
            .runtime
            .set_docker_stderr(RuntimeOp::ListByLabel, stderr);
        let error = harness
            .census(&fresh(INC_1))
            .expect_err("an intent exists and the runtime did not list");
        let message = refusal(&error);
        assert!(
            message.contains(stderr.split(':').next().unwrap_or(stderr)),
            "[{what}] the refusal must quote what the runtime said: {message}"
        );
        assert!(
            harness.trace.sites().is_empty(),
            "[{what}] the census performed an effect before refusing: {:#?}",
            harness.trace.rendered()
        );
    }
}

#[test]
fn a_resume_converges_on_a_container_a_foreign_fresh_census_already_removed() {
    for (tag, first, second) in [
        ("fresh then resume", fresh(INC_2), resume(RUN_A, INC_3)),
        ("resume then fresh", resume(RUN_A, INC_3), fresh(INC_2)),
    ] {
        let harness = Harness::new(&format!("cross-role-converge-{tag}"));
        let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
        let name = seed(
            &harness.root,
            &harness.runtime,
            &dead,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );

        let one = harness
            .census(&first)
            .unwrap_or_else(|error| panic!("[{tag}] the first reclaimer refused: {error}"));
        assert_eq!(one.report().reclaimed.len(), 1, "[{tag}]");
        assert!(
            !harness.holds(&name) && !harness.intent_exists(&name),
            "[{tag}]"
        );

        let two = harness.census(&second).unwrap_or_else(|error| {
            panic!(
                "[{tag}] the second reclaimer refused over state the first had already \
                 reclaimed: {error}"
            )
        });
        assert!(two.report().reclaimed.is_empty(), "[{tag}]");
        assert!(two.report().untouched.is_empty(), "[{tag}]");
        assert_eq!(
            two.report().command,
            second.command(),
            "[{tag}] the report names the wrong write command"
        );
        assert_ne!(one.report().command, two.report().command, "[{tag}]");
    }
}

#[test]
fn a_fresh_and_a_resuming_census_race_one_container_and_converge() {
    const ROUNDS: usize = 24;
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);

    for round in 0..ROUNDS {
        let tree = scratch(&format!("cross-role-race-{round}"));
        let root = tree.path().to_path_buf();
        let runtime = Arc::new(FakeRuntime::new(ContainerTrace::off()));
        let names: Vec<ContainerName> = (0..4)
            .map(|ordinal| {
                let invocation =
                    InvocationId::probe(ProbeTarget::Shell, ordinal).expect("a probe identity");
                seed(
                    &root,
                    &runtime,
                    &dead,
                    &invocation,
                    Present::Both,
                    Liveness::Running,
                )
            })
            .collect();
        assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), 4);
        let gate = Arc::new(Barrier::new(2));

        let mut handles = Vec::new();
        for start in [
            CensusStart::FreshRun {
                incarnation: INC_2.to_owned(),
            },
            resume(RUN_A, INC_3),
        ] {
            let root = root.clone();
            let runtime = Arc::clone(&runtime);
            let gate = Arc::clone(&gate);
            handles.push(std::thread::spawn(move || {
                let liveness = RecordingLiveness::new();
                let view = DisposableDirView::new(ContainerTrace::off());
                let mut hooks = RecordingHooks::new(ContainerTrace::off());
                gate.wait();
                run_startup_census(
                    &mut hooks,
                    &Census {
                        private_root: &root,
                        start: &start,
                        runtime: runtime.as_ref(),
                        liveness: &liveness,
                        view: &view,
                    },
                )
                .map(|complete| (complete.report().command, complete.report().reclaimed.len()))
            }));
        }
        let outcomes: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.join().expect("a reclaimer panicked"))
            .collect();
        let mut commands = BTreeSet::new();
        let mut total = 0;
        for outcome in &outcomes {
            let (command, reclaimed) = outcome.as_ref().unwrap_or_else(|error| {
                panic!("[round {round}] a racer refused instead of converging: {error}")
            });
            commands.insert(*command);
            total += reclaimed;
        }
        assert_eq!(
            commands.len(),
            2,
            "[round {round}] both racers reported the same write command, so the roles did not \
             actually differ"
        );
        assert!(
            total >= names.len(),
            "[round {round}] the two racers between them reported {total} of {} orphans removed",
            names.len()
        );
        for name in &names {
            assert!(
                runtime.container(name.as_str()).is_none(),
                "[round {round}]"
            );
            assert!(!name.intent_path(&root).exists(), "[round {round}]");
            assert!(!view_path(&root, name).exists(), "[round {round}]");
        }
    }
}

#[test]
fn st16_j_refuses_before_any_effect_and_before_the_token_that_precedes_recovery() {
    let harness = Harness::new("st16-j-before-any-effect");
    let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let name = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::IntentOnly,
        Liveness::Gone,
    );
    harness.runtime.set_unreachable(RuntimeOp::ListByLabel);

    let outcome = harness.census(&fresh(INC_2));
    let message = refusal(
        outcome
            .as_ref()
            .expect_err("intents exist, runtime unreachable"),
    );
    assert!(message.contains("cannot be reached"), "{message}");

    assert!(
        harness.trace.sites().is_empty(),
        "a funnel site ran before the refusal: {:#?}",
        harness.trace.rendered()
    );
    assert_eq!(
        harness.runtime.calls(),
        vec![RuntimeOp::ListByLabel],
        "the census asked the runtime something other than the reachability question before \
         refusing: {:?}",
        harness.runtime.calls()
    );
    assert!(
        harness.intent_exists(&name),
        "the record was touched before the refusal"
    );
    harness.liveness.with_probe_log(|log| {
        assert!(
            log.is_empty(),
            "an owner's lock was probed on behalf of a write command that refused: {log:?}"
        );
    });

    assert!(
        outcome.is_err(),
        "a refusing census must produce no CensusComplete"
    );
}

#[test]
fn an_intent_only_candidate_after_the_reaper_still_has_its_view_pruned() {
    for (label, present, view_seeded) in [
        ("crashed before docker create", Present::IntentOnly, false),
        (
            "the Unix reaper removed the container",
            Present::IntentAndViewAfterReaper,
            true,
        ),
    ] {
        let harness = Harness::new(&format!("post-reaper-{}", present as u8));
        let dead = Owner::new(RUN_A, INC_1, REPO_KEY_A);
        let name = seed(
            &harness.root,
            &harness.runtime,
            &dead,
            &shell_probe(),
            present,
            Liveness::Gone,
        );
        assert_eq!(
            harness.view_exists(&name),
            view_seeded,
            "[{label}] the fixture did not build the state it names"
        );
        assert!(!harness.holds(&name), "[{label}] the container is gone");
        assert!(harness.intent_exists(&name));

        let complete = harness
            .census(&resume(RUN_A, INC_2))
            .expect("the census completes");
        let report = complete.report();
        assert_eq!(report.reclaimed.len(), 1, "[{label}]");
        assert_eq!(
            report.reclaimed[0].discovered_by,
            DiscoveredBy::IntentOnly,
            "[{label}] both situations report the same discovery, which is why the view cannot \
             be handled by discovery"
        );
        assert!(
            !harness.view_exists(&name),
            "[{label}] the R19 view survived the reclaim; R19's `NoRunFinished` cell is `pruned \
             at the next write-command start after the owning container is observed terminated`, \
             and the intent that named it has just been removed"
        );
        assert!(!harness.intent_exists(&name), "[{label}]");
        assert_eq!(
            fs::read_dir(containers_dir(&harness.root))
                .expect("the namespace")
                .count(),
            0,
            "[{label}]"
        );
    }
}

#[test]
fn an_unpruned_view_is_reclaimed_because_its_intent_survived() {
    use crate::topology::effects::{EffectSiteId, HookPhase};

    let harness = Harness::new("anchor");
    let dead = Owner::new(RUN_A, INC_1, REPO_KEY_A);
    let name = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    assert!(harness.view_exists(&name), "the fixture's premise");

    let mut hooks = RecordingHooks::new(harness.trace.clone());
    hooks.fail_at(
        EffectSiteId::Container(ContainerSite::UnmountGitView),
        HookPhase::Before,
    );
    let refused = harness
        .run_with(&mut hooks, &resume(RUN_A, INC_2))
        .expect_err("a census that could not prune a view must not report completion");
    let _ = refusal(&refused);

    assert!(!harness.holds(&name), "the container was removed");
    assert!(harness.view_exists(&name), "the fixture's obstruction held");
    assert!(
        harness.intent_exists(&name),
        "the R26 record was removed while the R19 view it is the only handle on survived; \
         `<R>/views` is never enumerated, so nothing can ever find that directory again"
    );

    let complete = harness
        .census(&resume(RUN_A, INC_3))
        .expect("the census completes");
    assert_eq!(complete.report().reclaimed.len(), 1);
    assert!(!harness.view_exists(&name), "R19 still has residue");
    assert!(!harness.intent_exists(&name));

    let clean = Harness::new("anchor-control");
    let name = seed(
        &clean.root,
        &clean.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    clean
        .census(&resume(RUN_A, INC_2))
        .expect("the census completes");
    assert!(!clean.view_exists(&name) && !clean.intent_exists(&name));
}

#[test]
fn every_reclaimed_container_settles_its_owner_interrupted_with_unknown_spend() {
    use crate::runner::container::census::OwnerSettlement;

    let cells = [
        (Present::Both, DiscoveredBy::IntentAndLabel),
        (Present::IntentOnly, DiscoveredBy::IntentOnly),
        (Present::IntentAndViewAfterReaper, DiscoveredBy::IntentOnly),
        (Present::LabelOnly, DiscoveredBy::LabelOnly),
    ];
    let mut covered = BTreeSet::new();
    for (present, expected) in cells {
        let harness = Harness::new(&format!("settle-{}", present as u8));
        let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
        let name = seed(
            &harness.root,
            &harness.runtime,
            &dead,
            &shell_probe(),
            present,
            Liveness::Running,
        );
        let complete = harness.census(&fresh(INC_2)).expect("the census completes");
        let report = complete.report();
        assert_eq!(report.reclaimed.len(), 1, "{present:?}");
        let entry = &report.reclaimed[0];
        assert_eq!(entry.name, name);
        assert_eq!(entry.discovered_by, expected, "{present:?}");
        assert_eq!(
            entry.settlement,
            OwnerSettlement::InterruptedWithUnknownSpend,
            "{present:?}: a reclaimed container's owning identity settles interrupted, and its \
             spend is unknown — a container with no record and no runtime object is the state \
             the Unix reaper leaves behind, not evidence that nothing ran"
        );
        assert!(
            !entry.settlement.spend_is_known(),
            "{present:?}: `authoritative_state` opens `unknown spend`"
        );
        covered.insert(entry.discovered_by);
    }
    assert_eq!(
        covered,
        DiscoveredBy::ALL.iter().copied().collect::<BTreeSet<_>>(),
        "every cell of the discovery grid must produce a settlement"
    );
    assert_eq!(
        OwnerSettlement::ALL.len(),
        1,
        "a second settlement would need a rule saying which candidates get it"
    );
    assert_eq!(
        OwnerSettlement::InterruptedWithUnknownSpend.name(),
        "interrupted-unknown-spend"
    );
}

#[test]
fn a_staged_intent_with_no_published_half_is_accounted_for() {
    use crate::runner::container::census::StagedDisposition;

    let harness = Harness::new("staged");
    let probe = shell_probe();

    let adopted_owner = Owner::new(RUN_A, INC_1, REPO_KEY_A);
    let adopted = adopted_owner.name(&probe);
    let staged_path = |name: &ContainerName| {
        containers_dir(&harness.root).join(format!("{}.intent.tmp", name.as_str()))
    };
    fs::create_dir_all(containers_dir(&harness.root)).expect("the namespace");
    fs::write(
        staged_path(&adopted),
        serde_json::to_vec(&adopted_owner.record(&probe)).expect("serialize"),
    )
    .expect("a staged record");
    fs::create_dir_all(view_path(&harness.root, &adopted)).expect("a view");

    let mine = Owner::new(RUN_A, INC_2, REPO_KEY_A).name(&agent_probe());
    fs::write(staged_path(&mine), b"{\"run_id\":\"01KZ").expect("a torn record");

    let foreign = Owner::new(RUN_C, INC_1, REPO_KEY_B).name(&probe);
    fs::write(staged_path(&foreign), b"").expect("a torn record");

    assert!(
        crate::runner::container::list_intents(&harness.root)
            .expect("scan")
            .is_empty(),
        "a staged file was adopted by discovery, which is a different defect"
    );

    let complete = harness
        .census(&resume(RUN_A, INC_3))
        .expect("the census completes");
    let report = complete.report();
    let by_name: BTreeMap<&str, StagedDisposition> = report
        .staged
        .iter()
        .map(|entry| (entry.name.as_str(), entry.disposition))
        .collect();
    assert_eq!(by_name.len(), 3, "{:?}", report.staged);
    assert_eq!(
        by_name[adopted.as_str()],
        StagedDisposition::Adopted,
        "a complete staged record carries the owner's run directory, so it classifies under the \
         ordinary rule"
    );
    assert_eq!(by_name[mine.as_str()], StagedDisposition::Removed);
    assert_eq!(
        by_name[foreign.as_str()],
        StagedDisposition::RetainedForeignOwner,
        "arm (ii) probes the owner's `run.lock` and a torn record names no run directory, so \
         this census cannot establish that its owner is dead"
    );

    assert!(!staged_path(&adopted).exists());
    assert!(!harness.view_exists(&adopted));
    assert_eq!(
        report
            .reclaimed
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        vec![adopted.as_str()],
        "the adopted staged record is a candidate; the torn ones are not"
    );

    assert!(!staged_path(&mine).exists(), "this run's own torn residue");
    assert!(
        staged_path(&foreign).exists(),
        "another run's torn residue was removed on evidence this census does not have"
    );
    assert_eq!(
        StagedDisposition::ALL.len(),
        3,
        "every disposition is exercised above; a fourth would be unexercised"
    );
    assert_eq!(
        fs::read_dir(containers_dir(&harness.root))
            .expect("the namespace")
            .count(),
        1
    );
}

#[test]
#[cfg(unix)]
fn a_view_removal_that_never_succeeds_blocks_admission() {
    use std::os::unix::fs::PermissionsExt as _;

    let harness = Harness::new("removal-exhausted");
    let dead = Owner::new(RUN_A, INC_1, REPO_KEY_A);
    let name = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let view = view_path(&harness.root, &name);
    fs::write(view.join("HEAD"), b"0000\n").expect("a file in the view");
    let views = view.parent().expect("the views directory").to_path_buf();
    fs::set_permissions(&views, fs::Permissions::from_mode(0o500)).expect("clear the write bit");
    if fs::remove_dir_all(&view).is_ok() {
        let _ = fs::set_permissions(&views, fs::Permissions::from_mode(0o755));
        return;
    }

    let error = harness
        .census(&resume(RUN_A, INC_2))
        .expect_err("a census that could not prune an orphan view must not hand out its token");
    assert!(
        matches!(error, UpstrokeError::Io { .. }),
        "the refusal must carry the IO error that stopped it, after the retry bound: {error:?}"
    );
    assert!(
        view.exists(),
        "the fixture's premise: the view is still there"
    );
    assert!(
        harness.intent_exists(&name),
        "the only handle on the unreclaimed view was deleted"
    );

    let _ = fs::set_permissions(&views, fs::Permissions::from_mode(0o755));
    let complete = harness
        .census(&resume(RUN_A, INC_3))
        .expect("the census completes once the view can be removed");
    assert_eq!(complete.report().reclaimed.len(), 1);
    assert!(!view.exists() && !harness.intent_exists(&name));
}

#[cfg(test)]
mod evidence_and_reachability;
#[cfg(test)]
mod helpers;
#[cfg(test)]
mod ownership_and_barrier;
#[cfg(test)]
mod path_labels;
#[cfg(test)]
mod token_census;
