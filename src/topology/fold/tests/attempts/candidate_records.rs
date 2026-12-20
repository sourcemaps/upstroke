use super::*;

pub(super) fn run_a_candidate_prepared_whose_record_failed_is_refused() {
    let base = sha("base");
    let mut fold = started();
    apply(&mut fold, &dispatch(ZETA, 0, &base));
    let start = attempt_started(&fold, ZETA, 0, 1, 0);
    apply(&mut fold, &start);

    accepts(&fold, &candidate_prepared(ZETA, 0, &base));

    let mut failed = candidate_prepared(ZETA, 0, &base);
    let data = candidate_prepared_mut(&mut failed);
    data.attempt.failure = Some(crate::events::FailureRecord {
        kind: crate::ladder::FailureKind::GateFailed,
        origin: crate::ladder::FailureOrigin::Worker,
        reason: "gate `clippy` failed".to_owned(),
        detail: None,
    });

    let error = refuse(&fold, &failed);
    assert!(
        matches!(error, FoldError::InconsistentRecord { .. }),
        "the fold accepted a successful settlement whose record failed: {error:?}"
    );
    assert!(
        format!("{error}").contains("succeeded"),
        "the refusal must say what it required: {error}"
    );

    let generation = fold
        .task(ZETA)
        .and_then(|task| task.generations.first())
        .expect("the generation is open");
    assert!(generation.candidate.is_none());
}

pub(super) fn run_a_candidate_prepared_whose_review_did_not_pass_is_refused() {
    for outcome in [ReviewPassOutcome::Failed, ReviewPassOutcome::Unavailable] {
        let base = sha("base");
        let mut fold = started();
        apply(&mut fold, &dispatch(ZETA, 0, &base));
        let start = attempt_started(&fold, ZETA, 0, 1, 0);
        apply(&mut fold, &start);

        accepts(&fold, &candidate_prepared(ZETA, 0, &base));

        let mut judged = candidate_prepared(ZETA, 0, &base);
        let data = candidate_prepared_mut(&mut judged);
        assert!(data.attempt.failure.is_none());
        data.attempt
            .reviews
            .last_mut()
            .expect("the premise carries the primary pass")
            .outcome = outcome;

        let error = refuse(&fold, &judged);
        assert!(
            matches!(error, FoldError::InconsistentRecord { .. }),
            "a `{outcome:?}` review was settled as a success: {error:?}"
        );
        let text = format!("{error}");
        assert!(
            text.contains("review outcomes") && text.contains(&format!("{outcome:?}")),
            "the refusal must name the outcome that decided it: {text}"
        );

        let generation = fold
            .task(ZETA)
            .and_then(|task| task.generations.first())
            .expect("the generation is open");
        assert!(generation.candidate.is_none());
    }
}

fn reviews_off_started() -> TopologyFold {
    let plan = plan();
    let unauthenticated = RunStarted4 {
        reviews: ReviewPlan {
            second_opinion: vec![None; plan.tasks.len()],
            ..ReviewPlan::default()
        },
        registry_digest: String::new(),
        ..run_started_unauthenticated()
    };
    let digest = TaskRegistry::originals_with_agents(
        &plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("a review-free record derives a registry")
    .digest();
    let event = ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            registry_digest: digest,
            ..unauthenticated
        }),
    });
    let mut fold = TopologyFold::new(inputs());
    apply(&mut fold, &event);
    fold
}

type ObligationRow = (
    &'static str,
    TopologyFold,
    TaskKey,
    Vec<(&'static str, ReviewPassOutcome)>,
    Vec<(&'static str, Vec<(&'static str, ReviewPassOutcome)>)>,
);

fn prepared_with_passes(
    key: TaskKey,
    base: &CommitSha,
    passes: &[(&str, ReviewPassOutcome)],
) -> TopologyEvent {
    let mut event = candidate_prepared(key, 0, base);
    let data = candidate_prepared_mut(&mut event);
    data.attempt.reviews = passes
        .iter()
        .map(|(pass, outcome)| review_pass(pass, *outcome))
        .collect();
    event
}

fn in_flight_at(fold: &mut TopologyFold, key: TaskKey, base: &CommitSha) {
    apply(fold, &dispatch(key, 0, base));
    let start = attempt_started(fold, key, 0, 1, 0);
    apply(fold, &start);
}

pub(super) fn run_candidate_success_is_judged_against_the_tasks_frozen_review_plan() {
    let base = sha("base");
    const REVIEW: &str = "review";
    const SECOND: &str = "second-opinion";
    let pass = |name: &'static str| (name, ReviewPassOutcome::Passed);

    let rows: Vec<ObligationRow> = vec![
        (
            "none configured",
            reviews_off_started(),
            ZETA,
            vec![],
            vec![
                ("a pass nobody configured", vec![pass(REVIEW)]),
                ("a second opinion nobody configured", vec![pass(SECOND)]),
            ],
        ),
        (
            "one configured",
            started(),
            ZETA,
            vec![pass(REVIEW)],
            vec![
                ("a lone second opinion", vec![pass(SECOND)]),
                ("no passes at all", vec![]),
                (
                    "the configured pass duplicated",
                    vec![pass(REVIEW), pass(REVIEW)],
                ),
                (
                    "a pass nobody configured, beside it",
                    vec![pass(REVIEW), pass(SECOND)],
                ),
                (
                    "a pass name nobody has ever configured",
                    vec![pass("security")],
                ),
                (
                    "the configured pass, failed",
                    vec![(REVIEW, ReviewPassOutcome::Failed)],
                ),
            ],
        ),
        (
            "two configured",
            started(),
            MID,
            vec![pass(REVIEW), pass(SECOND)],
            vec![
                ("the primary omitted", vec![pass(SECOND)]),
                ("the second opinion omitted", vec![pass(REVIEW)]),
                ("both in the other order", vec![pass(SECOND), pass(REVIEW)]),
                (
                    "one of the two failed",
                    vec![pass(REVIEW), (SECOND, ReviewPassOutcome::Failed)],
                ),
                (
                    "an unconfigured third",
                    vec![pass(REVIEW), pass(SECOND), pass("security")],
                ),
            ],
        ),
    ];

    for (label, mut fold, key, obliged, refusals) in rows {
        in_flight_at(&mut fold, key, &base);

        accepts(&fold, &prepared_with_passes(key, &base, &obliged));

        for (why, passes) in refusals {
            let error = refuse(&fold, &prepared_with_passes(key, &base, &passes));
            assert!(
                matches!(error, FoldError::InconsistentRecord { .. }),
                "{label}/{why}: refused as {error:?} rather than as a record disagreement"
            );
            let generation = fold
                .task(key)
                .and_then(|task| task.generations.first())
                .expect("the generation is open");
            assert!(generation.candidate.is_none(), "{label}/{why}");
        }
    }
}

pub(super) fn run_a_run_that_froze_verification_off_obliges_no_pass_whatever_it_resolved() {
    let base = sha("base");
    let plan = plan();
    let unauthenticated = RunStarted4 {
        reviews: ReviewPlan {
            enabled: Some(false),
            ..review_plan(plan.tasks.len())
        },
        registry_digest: String::new(),
        ..run_started_unauthenticated()
    };
    let digest = TaskRegistry::originals_with_agents(
        &plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("the record derives a registry")
    .digest();
    let event = ev(TopologyEventBody::RunStarted {
        data: Box::new(RunStarted4 {
            registry_digest: digest,
            ..unauthenticated
        }),
    });

    for key in [ZETA, MID] {
        let mut fold = TopologyFold::new(inputs());
        apply(&mut fold, &event);

        let entry = fold
            .registry()
            .and_then(|registry| registry.get(key))
            .expect("a registered task")
            .clone();
        assert!(
            entry.reviews.primary.is_some(),
            "task {}: the fixture resolved no primary, so the flag is not what is under test",
            key.0
        );
        assert!(
            entry.reviews.obliged_lenses().is_empty(),
            "task {}: a run that judged nothing obliged a pass",
            key.0
        );

        in_flight_at(&mut fold, key, &base);
        accepts(&fold, &prepared_with_passes(key, &base, &[]));
        for present in [
            vec![("review", ReviewPassOutcome::Passed)],
            vec![("second-opinion", ReviewPassOutcome::Passed)],
        ] {
            let error = refuse(&fold, &prepared_with_passes(key, &base, &present));
            assert!(
                matches!(error, FoldError::InconsistentRecord { .. }),
                "task {}: a pass the run never configured was admitted: {error:?}",
                key.0
            );
        }
    }
}

pub(super) fn run_the_door_accepts_exactly_the_passes_the_frozen_entry_obliges() {
    let base = sha("base");
    for key in [ZETA, ALPHA, MID] {
        let mut fold = started();
        in_flight_at(&mut fold, key, &base);
        let entry = fold
            .registry()
            .and_then(|registry| registry.get(key))
            .expect("a registered task")
            .clone();
        let obliged: Vec<(&str, ReviewPassOutcome)> = entry
            .reviews
            .obliged_lenses()
            .iter()
            .map(|lens| (lens.name(), ReviewPassOutcome::Passed))
            .collect();
        accepts(&fold, &prepared_with_passes(key, &base, &obliged));
        assert!(
            !obliged.is_empty(),
            "task {} obliges nothing under a plan that enabled review",
            key.0
        );
        for dropped in 0..obliged.len() {
            let mut short = obliged.clone();
            short.remove(dropped);
            let error = refuse(&fold, &prepared_with_passes(key, &base, &short));
            assert!(
                matches!(error, FoldError::InconsistentRecord { .. }),
                "task {} without its pass {dropped} was admitted: {error:?}",
                key.0
            );
        }
    }
}
