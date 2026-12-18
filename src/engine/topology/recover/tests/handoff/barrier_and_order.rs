#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

pub(super) fn run_the_barrier_is_the_only_topology_route_from_a_proven_prefix_to_an_append_handle()
{
    const ENTRY: &str = "into_log_and_fold(";
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let test_modules = {
        let mut all = Vec::new();
        let mut stack = vec![src.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("src is readable") {
                let path = entry.expect("a directory entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    all.push(path);
                }
            }
        }
        crate::effects::census_domain::whole_file_test_modules(&src, &all, 13)
    };
    let mut stack = vec![src.clone()];
    let mut callers: Vec<(String, usize)> = Vec::new();
    let mut regions: Vec<(String, usize, usize)> = Vec::new();
    let mut scanned = 0_usize;
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("src is readable") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let relative = path
                .strip_prefix(&src)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if !relative.starts_with("engine/topology") {
                continue;
            }
            if test_modules.contains(&path) {
                continue;
            }
            scanned += 1;
            let source = std::fs::read_to_string(&path).expect("a source file");
            let production = crate::effects::production_code(&source);
            let production = production.as_str();
            regions.push((relative.clone(), production.len(), source.len()));

            let count = production
                .match_indices(ENTRY)
                .filter(|(at, _)| !production[..*at].trim_end().ends_with("fn"))
                .count();
            if count > 0 {
                callers.push((relative, count));
            }
        }
    }
    callers.sort();

    assert!(
        scanned >= 4,
        "the walk found only {scanned} topology sources, so its zero counts would prove nothing"
    );
    for (file, region, whole) in &regions {
        assert!(
            *region * 10 > *whole,
            "{file}'s production region is {region} of {whole} bytes. A census over a fraction \
             of a file reports zero for the part it never read — this is `PR4-CENSUS-COMMENT-ORACLE`, \
             and it is how the driver was scanned at 4.7% while reading as a pass"
        );
    }
    assert_eq!(
        callers,
        vec![("engine/topology/recover/chain.rs".to_owned(), 1)],
        "a proven prefix becomes an append handle in exactly one production place in the topology \
         engine, and that place is `BarrierHeld::from`"
    );
}

pub(super) fn run_the_recovery_order_performs_every_step_the_packet_names() {
    let fixture = Fixture::healthy("every-step");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);
    let recovered = outcome.expect("the healthy resume completes");

    let owed: Vec<RecoveryStep> = RecoveryStep::ALL
        .into_iter()
        .filter(|step| step.performer() == Performer::ThisOrder)
        .collect();

    let mut performed = recovered.steps.clone();
    performed.sort_unstable();
    let mut expected = owed.clone();
    expected.sort_unstable();
    assert_eq!(
        performed,
        expected,
        "the order performed {:?} and the packet names {:?} for it; a step in \
         the second list and not the first is a step no code performs, which \
         is the defect this test exists for",
        recovered
            .steps
            .iter()
            .map(|step| step.label())
            .collect::<Vec<_>>(),
        owed.iter().map(|step| step.label()).collect::<Vec<_>>()
    );

    let packet_order: Vec<RecoveryStep> = owed
        .iter()
        .copied()
        .filter(|step| step.position_override().is_none())
        .collect();
    let performed_order: Vec<RecoveryStep> = recovered
        .steps
        .iter()
        .copied()
        .filter(|step| step.position_override().is_none())
        .collect();
    assert_eq!(
        performed_order, packet_order,
        "the steps the packet alone positions ran out of order; a step that \
         must move carries the clause that moves it"
    );

    let at = |step: RecoveryStep| {
        recovered
            .steps
            .iter()
            .position(|performed| *performed == step)
            .expect("every owed step was performed")
    };
    assert!(
        at(RecoveryStep::D) < at(RecoveryStep::F) && at(RecoveryStep::E) < at(RecoveryStep::F),
        "(f)'s converging half appends, so it belongs with (d) and (e) rather \
         than before them. Its refusing half is unmarked because a refusal ends \
         the command and records no step"
    );
    assert!(
        at(RecoveryStep::F) < at(RecoveryStep::G) && at(RecoveryStep::G) < at(RecoveryStep::H),
        "and it stays in the packet's position: after (e), before (g) and (h)"
    );
}

pub(super) fn run_the_transcribed_recovery_steps_are_the_packets_eleven() {
    assert_eq!(
        RecoveryStep::ALL
            .iter()
            .map(|step| step.label())
            .collect::<Vec<_>>(),
        vec!["a0", "a", "a1", "b", "c", "d", "e", "f", "g", "h", "i"],
        "transcribed from `decisions.sequential_substrate.recovery_order`"
    );
    assert_eq!(
        RecoveryStep::ALL
            .iter()
            .filter(|step| step.performer() != Performer::ThisOrder)
            .map(|step| (step.label(), step.performer()))
            .collect::<Vec<_>>(),
        vec![("a0", Performer::CallerBefore), ("i", Performer::LoopAfter)],
        "exactly two steps are delegated, and each is delegated to a named \
         performer with a reason: a step whose performer nobody states is \
         indistinguishable from a step nobody performs"
    );
}

pub(super) fn run_resume_recreates_an_open_no_attempt_worktree_at_its_base() {
    let fixture = Fixture::build(
        "step-g-recreate",
        Damage {
            open_generation: true,
            ..Damage::default()
        },
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    assert!(
        !worktree.exists(),
        "the fixture leaves the generation open with no worktree, which is what \
         the kill leaves and what (g) has to answer"
    );

    let (outcome, _) = resume(&fixture, &harness, &given);
    let recovered = outcome.expect("the resume completes");

    assert_eq!(
        recovered
            .recreated
            .iter()
            .map(|(key, generation, _)| (*key, *generation))
            .collect::<Vec<_>>(),
        vec![(ALPHA, GEN)],
        "(g) acts on exactly the open generation, and on nothing else"
    );
    assert!(
        worktree.exists(),
        "(g) recreates the worktree the generation records; without it the \
         resumed loop has a dispatched generation whose checkout does not exist"
    );
    assert_eq!(
        crate::workspace_manager::fixture::git(&worktree, &["rev-parse", "HEAD"]),
        fixture.base_sha.0,
        "at its **base** — `recovery_order` (g) says where, and a worktree cut \
         anywhere else silently changes what the next attempt starts from"
    );
}

pub(super) fn run_an_inherited_lease_on_an_ordinary_task_is_refused_at_the_barrier_before_step_g() {
    let repair = {
        let TopologyEventBody::TaskDispatched { mut data } = dispatched() else {
            unreachable!("`dispatched` builds a `TaskDispatched`")
        };
        data.lease = LeaseGrant::InheritedLineage { root: TaskKey(1) };
        TopologyEventBody::TaskDispatched { data }
    };
    let fixture = Fixture::build(
        "step-g-repair",
        Damage {
            extra: vec![repair],
            ..Damage::default()
        },
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);
    let text = outcome
        .expect_err("the fold refuses the shape before any step sees it")
        .to_string();
    assert!(
        text.contains("an ordinary task belongs to no lineage and cannot inherit one's lease"),
        "the refusal is the fold's, at the replay, and not step (g)'s: {text}"
    );
    assert!(
        text.contains("stable-prefix barrier"),
        "and it lands at the barrier, so nothing fold-derived was acted on: {text}"
    );

    let registry = TaskRegistry::originals_with_agents(
        &fixture.plan,
        &fixture.started.registry_record(),
        &fixture.started.probed_agents,
    )
    .expect("the fixture's plan registers");
    assert!(
        !registry.entries().is_empty(),
        "a registry with no entries would satisfy the next assertion by having \
         nothing to check"
    );
    assert!(
        registry
            .entries()
            .iter()
            .all(|entry| entry.lineage.is_none()),
        "no original entry descends from a lineage; lineage members enter the registry \
         only through `merge_rejected`, so an inherited lease on an original is never valid \
         (a repair generation's own path through (g) is \
         `a_repair_dispatch_interrupted_before_its_attempt_is_recreated_at_its_base_and_materialized_once`)"
    );
}

pub(super) fn run_the_recovery_order_hands_the_run_on_rather_than_dropping_it() {
    let fixture = Fixture::healthy("hand-on");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (recovered, handle) = outcome.expect("the healthy resume completes");

    assert_eq!(
        handle.started.run_id, RUN_ID,
        "the handle names the run the order recovered"
    );
    assert!(
        !handle.fold.is_poisoned(),
        "and hands on a fold that may still be transitioned"
    );
    assert_eq!(
        handle.fold.epoch().map(|epoch| epoch.0),
        Some(recovered.resumed.epoch),
        "the fold in the handle is the one `(h)` incremented, not a second \
         derivation of the same log — a rebuilt fold is a rule that can \
         disagree with the one the barrier proved"
    );

    let contested = rundir::RunLock::acquire(&rundir::public_dir(&fixture.repo_root, RUN_ID));
    assert!(
        contested.is_err(),
        "the run lock is still held by the handle; a loop that had to retake \
         it would be racing itself"
    );

    drop(handle);
    rundir::RunLock::acquire(&rundir::public_dir(&fixture.repo_root, RUN_ID))
        .expect("dropping the handle releases the run lock");
}

pub(super) fn run_the_loop_inherits_the_committed_digest_recovery_verified() {
    let fixture = Fixture::healthy("digest-inherited");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_recovered, handle) = outcome.expect("the healthy resume completes");

    let expected = crate::rundir::run_started_sha256(&fixture.first_line);

    assert_eq!(
        handle.committed_first_line_sha256, expected,
        "the handle carries a digest that is not the committed first line's"
    );
    assert!(
        !handle.committed_first_line_sha256.is_empty(),
        "an empty digest asserts nothing: this fixture must publish a commit \
         record for the comparison to mean anything"
    );

    let run = crate::engine::topology::run::TopologyRun::resumed(
        handle,
        fixture.inputs(),
        crate::engine::topology::select::Ceiling::unlimited(),
    );
    assert_eq!(
        run.commitment_digest(),
        Some(expected.as_str()),
        "the loop's appends cannot prove their committed first line"
    );
}

pub(super) fn run_a_prepared_pin_without_a_candidate_record_is_orphan_residue() {
    let fixture = Fixture::build(
        "e6-orphan",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let commit = seed_candidate_commit(&fixture, 0);

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (recovered, _handle) = outcome.expect("the resume completes rather than refusing");

    assert_eq!(
        recovered.interrupted, 1,
        "the attempt was running and nothing settled it, so the resume settles it \
         interrupted"
    );
    assert!(
        recovered.finished.is_empty(),
        "there is no candidate record, so there is no promotion to carry through: {:?}",
        recovered.finished
    );

    let prepared: Vec<_> = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the log parses")
        .into_iter()
        .filter(|event| matches!(event.body, TopologyEventBody::CandidatePrepared { .. }))
        .collect();
    assert!(
        prepared.is_empty(),
        "recovery synthesised a candidate around the pinned commit {commit:?}; with one \
         atomic settlement a pin without a record is residue, not authorization"
    );
}
