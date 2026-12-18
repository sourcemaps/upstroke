#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_an_over_limit_repair_spends_nothing_until_its_answer_activates_it() {
    let fixture = Fixture::build(
        "over-limit-waits",
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let (_rejection, repair) = plant_over_limit_repair(&fixture);
    let kinds_before = durable_kinds(&fixture);

    let driven = drive(&fixture, &DriveSeams::default(), 2);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Finished {
                outcome: RunOutcome::Parked,
                closed: 0,
                ..
            }))
        ),
        "an over-limit repair is `AwaitingInput`; the hard block asks its one question, nobody \
         answers, and the loop falls through to run-end closure, which ends the run parked with \
         nothing to spend on: {:?}",
        driven.progress
    );
    assert!(
        matches!(driven.progress.get(1), Some(Err(error)) if error.to_string().contains("already finished as `parked`")),
        "a step after the end is refused at the checkpoint, before any append: {:?}",
        driven.progress
    );
    assert_eq!(
        durable_kinds(&fixture),
        {
            let mut expected = kinds_before;
            expected.push("run_resumed".to_owned());
            expected.push("run_finished".to_owned());
            expected
        },
        "beyond the resume's own `run_resumed` and the parked end, nothing was appended while \
         the question stood: no dispatch, no attempt, no spend"
    );
    assert!(
        driven.runs.is_empty(),
        "no process ran for a repair a person has not approved: {:?}",
        driven.runs
    );
    assert!(
        (driven.spend_after - driven.spend_before).abs() < 1e-9,
        "and no spend was recorded"
    );
    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(repair), Some(TaskState::AwaitingInput));
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::AwaitingRepair));
}

pub(super) fn run_a_repair_admission_answer_activates_the_repair_which_materializes_and_merges_through_the_queue()
 {
    for delivery in [AnswerDelivery::Polled, AnswerDelivery::Blocking] {
        admission_answer_activates_the_repair(delivery);
    }
}

/// The whole of a repair's life at the loop, with the admission answer
/// arriving by one path only: polled before the step, or resolved at the
/// hard block. Each path activates on its own, so neither can hide the
/// other's absence.
fn admission_answer_activates_the_repair(delivery: AnswerDelivery) {
    let fixture = Fixture::build(
        &format!("repair-admission-answer-{delivery:?}"),
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_over_limit_repair(&fixture);
    let candidate = rejection.candidate.clone();
    let question_options = rejection
        .repair
        .admission
        .question()
        .expect("a human admission carries its question")
        .options
        .clone();
    let head_before =
        ref_target(&fixture, fixture.started.integration_ref.as_str()).expect("the ref exists");

    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Answered {
                text: question_options[0].clone(),
            }),
            answer_delivery: delivery,
            ..DriveSeams::default()
        },
        3,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: false,
                ..
            })) if *key == repair
        ),
        "step 1 ingests the over-limit activation: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(1),
            Some(Ok(Progress::Settled {
                key,
                accepted: true,
                ..
            })) if *key == repair
        ),
        "step 2 dispatches the activated repair, materializes its source candidate and runs its \
         first attempt through to a candidate: {:?}",
        driven.progress
    );
    assert!(
        matches!(
            driven.progress.get(2),
            Some(Ok(Progress::Integrated {
                key,
                sequence: crate::topology::events::SequenceId(2),
                ..
            })) if *key == repair
        ),
        "step 3 integrates the lineage candidate through the same queue: {:?}",
        driven.progress
    );

    let kinds: Vec<&str> = driven.log.iter().map(|event| event.body.kind()).collect();
    let position = |kind: &str| {
        kinds
            .iter()
            .rposition(|seen| *seen == kind)
            .unwrap_or_else(|| panic!("`{kind}` is not in the log: {kinds:?}"))
    };
    assert!(
        position("question_answered") < position("task_dispatched"),
        "`question_answered` before dispatch of an activated repair \
         (`side_effect_vs_event_ordering`): {kinds:?}"
    );

    let dispatched = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::TaskDispatched { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair was dispatched");
    assert_eq!(
        dispatched.lease,
        LeaseGrant::InheritedLineage { root: ALPHA },
        "a repair executes inside its root's lineage lease"
    );
    assert_eq!(
        dispatched.source_candidate.as_ref(),
        Some(&candidate),
        "and records the rejected candidate as the source it was materialized from"
    );
    assert_eq!(
        dispatched.base_sha.0, head_before,
        "at the integration head current at its actual dispatch"
    );

    let started = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::AttemptStarted { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair's attempt started");
    assert_eq!(
        started.materialization_observed,
        Some(crate::topology::events::Materialization::Clean),
        "the candidate's change applied cleanly onto the moved head, and the observation is \
         recorded before the spawn"
    );
    assert_eq!(started.resume_session, None, "a first attempt, not a retry");

    let prepared = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::CandidatePrepared { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the repair's candidate was prepared");
    assert!(
        matches!(
            &prepared.lease_effect,
            crate::topology::events::CandidateLeaseEffect::WidensLineage { root, .. } if *root == ALPHA
        ),
        "a lineage member's candidate widens its lineage and takes no lease of its own: {:?}",
        prepared.lease_effect
    );

    let merged = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::MergePrepared { data } if data.key == repair => Some(data),
            _ => None,
        })
        .expect("the lineage candidate was published");
    assert_eq!(
        merged.disposition,
        crate::topology::events::PreparedDisposition::Fast,
        "the repair's base is the head it merges onto, so the publication is exact-base"
    );
    assert_eq!(
        merged.satisfies,
        vec![ALPHA, repair],
        "`satisfies` is the canonical ordered closure: the root and its repair"
    );
    let task_merged = driven
        .log
        .iter()
        .find_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data }
                if data.sequence == crate::topology::events::SequenceId(2) =>
            {
                Some(data)
            }
            _ => None,
        })
        .expect("task_merged");
    assert_eq!(
        task_merged.lease_release,
        crate::topology::events::MergeLeaseRelease::Lineage { root: ALPHA },
        "the publication that settles the root releases the lineage lease"
    );

    let fold = replayed(&fixture);
    assert_eq!(fold.task_state(ALPHA), Some(TaskState::Merged));
    assert_eq!(fold.task_state(repair), Some(TaskState::Merged));
    assert!(
        !fold.leases().expect("started").any_candidate_or_lineage(),
        "no lineage lease survives the publication"
    );
    assert!(fold.queue().expect("started").is_empty());
    assert!(!driven.transaction_open);
    assert_eq!(driven.pipeline_held, 0);
    assert_eq!(driven.entitlements_held, 0);
    assert!(driven.invocations_balance);
    assert!(
        ref_target(&fixture, candidate.candidate_ref.as_str()).is_some(),
        "R11: the rejected candidate's candidates ref is never pruned while the run can resume"
    );
    assert_eq!(
        ref_target(&fixture, fixture.started.integration_ref.as_str()).as_deref(),
        Some(merged.proposed_sha.as_str()),
        "the integration ref is at the lineage candidate the publication named"
    );

    // What the worker saw and what was published, as bytes against the
    // commits, never as SHAs against each other: PR #249's refusals review
    // (M6) kept the index right and overwrote the checkout, and every SHA
    // oracle stayed green while the corruption was published.
    let blob = |commit: &str, path: &str| {
        String::from_utf8(
            crate::workspace_manager::fixture::git_out(
                &fixture.repo_root,
                &["show", &format!("{commit}:{path}")],
            )
            .stdout,
        )
        .expect("a text fixture file")
    };
    let source_bytes = blob(candidate.commit_sha.as_str(), "candidate.txt");
    let merged_before = blob(&head_before, "other.txt");
    assert_eq!(source_bytes, "the candidate edit\n");
    let worker = driven
        .runs
        .iter()
        .find(|run| run.role == crate::runner::ExecutionRole::Implement)
        .expect("the repair worker was invoked");
    assert_eq!(
        worker.checkout.get("candidate.txt"),
        Some(&source_bytes),
        "the clean materialization hands the worker the protected source's bytes: {:?}",
        worker.checkout
    );
    assert_eq!(
        worker.checkout.get("other.txt"),
        Some(&merged_before),
        "and the content already merged at its base, untouched: {:?}",
        worker.checkout
    );
    assert_eq!(
        blob(merged.proposed_sha.as_str(), "candidate.txt"),
        source_bytes,
        "with this fixture's no-edit worker, publishing the repair preserves the source's bytes"
    );
    assert_eq!(
        blob(merged.proposed_sha.as_str(), "other.txt"),
        merged_before,
        "and the already merged content"
    );
}

/// DESIGN §4 (6): "Questions never stop the runnable frontier", and the
/// loop's first branch: a delivered answer is ingested before any other work
/// is admitted. Beta is genuinely runnable and a halting decline is already
/// delivered — the decline is ingested first, beta never dispatches, and no
/// process runs. PR #249's refusals review showed the admission fixtures
/// could not tell: with nothing else runnable, ingestion removed (M4) or the
/// non-blocking poll replaced by the blocking resolve (M5) both passed,
/// because the hard block delivered the same answer a step later. Here the
/// poll is the only source that answers, and beta is what the step spends
/// on if the poll is skipped.
pub(super) fn run_a_delivered_answer_is_ingested_before_unrelated_runnable_work_dispatches() {
    let fixture = Fixture::build(
        "answer-before-frontier",
        Damage {
            two_tasks: true,
            no_automatic_repairs: true,
            ..Damage::default()
        },
    );
    let alpha = plant_queued_candidate(&fixture);
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("events parse");
    let fold = TopologyFold::replay(fixture.inputs(), &events).expect("events replay");
    let paths = PathSet::Prefixes {
        paths: vec![GitPath("candidate.txt".to_owned())],
    };
    let rejection = crate::engine::topology::repair::merge_rejected(
        &fold,
        &FixedIds,
        &alpha.candidate,
        fixture.base_sha.clone(),
        crate::topology::events::SequenceId(0),
        crate::topology::events::RejectionDisposition::Conflict {
            paths: paths.clone(),
        },
        paths,
    )
    .expect("alpha's rejection registers an over-limit repair");
    let repair = rejection.repair.key;
    append_events(
        &fixture,
        &[TopologyEventBody::MergeRejected {
            data: Box::new(rejection),
        }],
    );
    let fold = replayed(&fixture);
    assert!(
        fold.ready(BETA),
        "the unrelated task must really be runnable, or this test proves nothing"
    );
    assert_eq!(fold.task_state(repair), Some(TaskState::AwaitingInput));

    let driven = drive(
        &fixture,
        &DriveSeams {
            answer: Some(crate::ir::Answer::Declined),
            halts_run: true,
            ..DriveSeams::default()
        },
        1,
    );
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Answered {
                key,
                declined: true,
                ..
            })) if *key == repair
        ),
        "an already delivered halting decline is ingested before unrelated work: {:?}",
        driven.progress
    );
    assert!(
        !driven.log.iter().any(|event| matches!(
            &event.body,
            TopologyEventBody::TaskDispatched { data } if data.key == BETA
        )),
        "beta must not dispatch after a delivered halting decline"
    );
    assert!(driven.runs.is_empty(), "no process ran: {:?}", driven.runs);
    assert!(replayed(&fixture).run_is_ending());
}
