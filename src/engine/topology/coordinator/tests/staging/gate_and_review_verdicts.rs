#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::{f_bounded_case, f_report, f_unavailable_of_gamma};

fn f_index_gate() -> FGate {
    Arc::new(|snapshot| {
        f_construct(Some("index"), snapshot);
        f_exit_of(&crate::workspace_manager::fixture::git_out(
            snapshot,
            &["ls-files", "--error-unmatch", "a.txt"],
        ))
    })
}

fn f_forbidden_gate(delete_the_index: bool) -> FGate {
    Arc::new(move |snapshot| {
        if delete_the_index {
            f_construct(Some("index"), snapshot);
        }
        let listed = crate::workspace_manager::fixture::git_out(
            snapshot,
            &["ls-files", "--", "*.forbidden"],
        );
        i32::from(!listed.stdout.is_empty() || !listed.status.success())
    })
}

fn f_blind_gate_in_a_pruned_snapshot() -> FGate {
    Arc::new(|snapshot| {
        f_construct(None, snapshot);
        0
    })
}

pub(super) fn f_drive_subject(
    tag: &str,
    tasks: &[WideTask],
    subject: FSubject,
    width: u32,
    responder: crate::engine::topology::scaffold::Responder,
    plans: WidePlans,
    reviews: Option<Arc<FReviewStub>>,
) -> (Wide, Result<Progress, UpstrokeError>) {
    let legacy = crate::engine::attempt::LegacyReviewPasses;
    match (subject, width) {
        (FSubject::Attempt, 1) => {
            let mut wide = Wide::started_with(
                tag,
                tasks,
                1,
                plans,
                RecordingRunner::new().answering(responder),
            );
            let mut hooks = wide.env.hooks();
            let seams = crate::engine::topology::run::RunSeams {
                reviews: match &reviews {
                    Some(stub) => &**stub,
                    None => &legacy,
                },
                ..wide.env.seams()
            };
            let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
            drop(hooks);
            (wide, result)
        }
        (FSubject::Attempt, _) => {
            let mut wide = Wide::started_with(
                tag,
                tasks,
                width,
                plans,
                RecordingRunner::new().answering(responder),
            );
            let mut hooks = wide.env.hooks();
            let mut pipelines = wide.env.pipelines();
            if let Some(stub) = reviews {
                pipelines.reviews = stub;
            }
            let result = wide
                .run
                .run_concurrently(&wide.env.seams(), &pipelines, &mut hooks, None);
            (wide, result)
        }
        (FSubject::Verification, 1) => {
            let mut wide = Wide::durable(tag, tasks, 3, plans, holding(tasks, &[]));
            let mut first = FHooks::over(&wide);
            first.effects.fail_at = Some((F_PICK, FPhase::Before));
            let pipelines = wide.env.pipelines();
            let held = Arc::clone(&wide.env.runner);
            let mut scheduler =
                Scheduler::scripted(&held, Box::new(alpha_waits_for_gammas_integration));
            let ended = wide.run.run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut first,
                Some(&mut scheduler),
            );
            drop(scheduler);
            drop(first);
            assert!(ended.is_err(), "the first command ends at gamma's pick");
            let (_, mut wide) = wide
                .resume(
                    "inc-2",
                    RecordingRunner::new().answering(responder),
                    crate::engine::topology::select::Ceiling::unlimited(),
                )
                .expect("the run resumes with gamma queued");
            let mut hooks = wide.env.hooks();
            let seams = crate::engine::topology::run::RunSeams {
                reviews: match &reviews {
                    Some(stub) => &**stub,
                    None => &legacy,
                },
                ..wide.env.seams()
            };
            let result = f_step_to_error(&mut wide.run, &seams, &mut hooks);
            drop(hooks);
            (wide, result)
        }
        (FSubject::Verification, _) => {
            let runner = RecordingRunner::new().answering(responder);
            runner.hold();
            let mut wide = Wide::durable(tag, tasks, 3, plans, runner);
            let mut hooks = wide.env.hooks();
            let mut pipelines = wide.env.pipelines();
            if let Some(stub) = reviews {
                pipelines.reviews = stub;
            }
            let held = Arc::clone(&wide.env.runner);
            let mut scheduler =
                Scheduler::scripted(&held, Box::new(alpha_waits_for_gammas_integration));
            let result = wide.run.run_concurrently(
                &wide.env.seams(),
                &pipelines,
                &mut hooks,
                Some(&mut scheduler),
            );
            drop(scheduler);
            drop(hooks);
            (wide, result)
        }
    }
}

pub(super) fn f_refused_case(
    label: String,
    wide: &Wide,
    result: Result<Progress, UpstrokeError>,
    words: &[&str],
) -> (String, Result<(), String>) {
    let outcome = match result {
        Err(UpstrokeError::RegistryRefused { message })
            if words.iter().all(|word| message.contains(word)) =>
        {
            Ok(())
        }
        other => Err(format!(
            "{other:?}: {:?}",
            kinds_of(&wide.env.durable_events())
        )),
    };
    (label, outcome)
}

pub(super) const F_MATRIX: [(FSubject, u32); 4] = [
    (FSubject::Attempt, 1),
    (FSubject::Attempt, 3),
    (FSubject::Verification, 1),
    (FSubject::Verification, 3),
];

pub(super) fn a_gate_verdict_read_in_a_snapshot_whose_registration_is_not_whole_is_refused() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        for (label, gate) in [
            ("pruned whole", f_rev_parse_gate(None)),
            ("HEAD removed", f_rev_parse_gate(Some("HEAD"))),
            ("commondir removed", f_rev_parse_gate(Some("commondir"))),
            ("index removed, an index gate", f_index_gate()),
        ] {
            let case = format!("{subject:?} width {width}: {label}");
            cases.push(f_bounded_case(format!("f-c1-p2-gate {case}"), move || {
                let tasks = f_tasks_of(subject, "src/work.txt");
                let tag = format!("f-p2-gate-{subject:?}-w{width}-{}", label.len());
                let responder = f_gate_responder(&tasks, subject, gate);
                let (wide, result) = f_drive_subject(
                    &tag,
                    &tasks,
                    subject,
                    width,
                    responder,
                    WidePlans::default(),
                    None,
                );
                f_refused_case(case, &wide, result, &["the gates' verdicts"])
            }));
        }
    }
    f_report(&cases);
}

pub(super) fn a_genuinely_failing_gate_in_a_whole_snapshot_is_judged() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-gate-control {case}"), move || {
            let tasks = f_tasks_of(subject, "src/work.txt");
            let responder = f_gate_responder(&tasks, subject, Arc::new(|_| 1));
            let (wide, result) = f_drive_subject(
                &format!("f-p2-gate-control-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            let progress =
                result.unwrap_or_else(|error| panic!("{subject:?} width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            let events = wide.env.durable_events();
            match subject {
                FSubject::Attempt => assert!(
                    count(&events, "attempt_started") >= 2,
                    "width {width}: the failing gate spends the attempt: {:?}",
                    kinds_of(&events)
                ),
                FSubject::Verification => assert!(
                    events
                        .iter()
                        .any(|event| merge_rejected_of_gamma(&event.body)),
                    "width {width}: the failing gate rejects gamma: {:?}",
                    kinds_of(&events)
                ),
            }
        });
    }
}

pub(super) fn a_gate_that_passes_through_a_deleted_index_is_refused_not_published() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        cases.push(f_bounded_case(format!("f-c1-p2-pass {case}"), move || {
            let tasks = f_tasks_of(subject, "x.forbidden");
            let responder = f_gate_responder(&tasks, subject, f_forbidden_gate(true));
            let (wide, result) = f_drive_subject(
                &format!("f-p2-pass-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            f_refused_case(case, &wide, result, &["the gates' verdicts", "index"])
        }));
    }
    f_report(&cases);
}

pub(super) fn a_gate_reading_a_whole_index_fails_on_the_forbidden_file() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-pass-control {case}"), move || {
            let tasks = f_tasks_of(subject, "x.forbidden");
            let responder = f_gate_responder(&tasks, subject, f_forbidden_gate(false));
            let (wide, result) = f_drive_subject(
                &format!("f-p2-pass-control-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            let progress =
                result.unwrap_or_else(|error| panic!("{subject:?} width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            let events = wide.env.durable_events();
            match subject {
                FSubject::Attempt => assert!(
                    count(&events, "attempt_started") >= 2,
                    "width {width}: the gate fails on the tracked file: {:?}",
                    kinds_of(&events)
                ),
                FSubject::Verification => assert!(
                    events
                        .iter()
                        .any(|event| merge_rejected_of_gamma(&event.body)),
                    "width {width}: the gate fails on the tracked file: {:?}",
                    kinds_of(&events)
                ),
            }
        });
    }
}

pub(super) fn a_passing_gate_that_reads_no_git_state_in_a_pruned_snapshot_is_refused() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        cases.push(f_bounded_case(
            format!("f-c1-p2-pass-liveness {case}"),
            move || {
                let tasks = f_tasks_of(subject, "src/work.txt");
                let responder =
                    f_gate_responder(&tasks, subject, f_blind_gate_in_a_pruned_snapshot());
                let (wide, result) = f_drive_subject(
                    &format!("f-p2-pass-liveness-{subject:?}-w{width}"),
                    &tasks,
                    subject,
                    width,
                    responder,
                    WidePlans::default(),
                    None,
                );
                f_refused_case(case, &wide, result, &["the gates' verdicts"])
            },
        ));
    }
    f_report(&cases);
}

pub(super) fn a_review_verdict_read_in_a_snapshot_whose_registration_is_not_whole_is_refused() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        for (label, at_pass, answer) in [
            ("pass 0 unavailable", 0, FAnswer::Unavailable),
            (
                "pass 1 unavailable after pass 0 passed",
                1,
                FAnswer::Unavailable,
            ),
            ("pass 0 passing", 0, FAnswer::Pass),
        ] {
            let case = format!("{subject:?} width {width}: {label}");
            cases.push(f_bounded_case(
                format!("f-c1-p2-review {case}"),
                move || {
                    let tasks = f_tasks_of(subject, "src/work.txt");
                    let stub = Arc::new(FReviewStub {
                        subject,
                        at_pass,
                        prune: true,
                        answer,
                    });
                    let (wide, result) = f_drive_subject(
                        &format!("f-p2-review-{subject:?}-w{width}-{at_pass}-{answer:?}"),
                        &tasks,
                        subject,
                        width,
                        wide_responder(&tasks, &[]),
                        f_two_reviewers(),
                        Some(stub),
                    );
                    f_refused_case(
                        case,
                        &wide,
                        result,
                        &[&format!("the verdict of review pass {at_pass}")],
                    )
                },
            ));
        }
    }
    f_report(&cases);
}

pub(super) fn a_review_verdict_read_in_a_whole_snapshot_is_judged() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-review-control {case}"), move || {
            let tasks = f_tasks_of(subject, "src/work.txt");
            let stub = Arc::new(FReviewStub {
                subject,
                at_pass: 0,
                prune: false,
                answer: FAnswer::Unavailable,
            });
            let (wide, result) = f_drive_subject(
                &format!("f-p2-review-control-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                wide_responder(&tasks, &[]),
                f_two_reviewers(),
                Some(stub),
            );
            let progress =
                result.unwrap_or_else(|error| panic!("{subject:?} width {width}: {error}"));
            assert!(matches!(progress, Progress::Finished { .. }));
            let events = wide.env.durable_events();
            match subject {
                FSubject::Attempt => assert!(
                    count(&events, "attempt_finished") >= 1,
                    "width {width}: the unavailable review is judged: {:?}",
                    kinds_of(&events)
                ),
                FSubject::Verification => assert!(
                    f_unavailable_of_gamma(&events),
                    "width {width}: the unavailable review settles an outage: {:?}",
                    kinds_of(&events)
                ),
            }
        });
    }
}

pub(super) fn a_review_whose_process_count_disagrees_keeps_that_refusal_when_its_snapshot_is_not_whole()
 {
    bounded("f-c1-p2-order", || {
        let tasks = f_tasks_of(FSubject::Attempt, "src/work.txt");
        let stub = Arc::new(FReviewStub {
            subject: FSubject::Attempt,
            at_pass: 0,
            prune: true,
            answer: FAnswer::MiscountedPass,
        });
        let (wide, result) = f_drive_subject(
            "f-p2-order",
            &tasks,
            FSubject::Attempt,
            1,
            wide_responder(&tasks, &[]),
            WidePlans::default(),
            Some(stub),
        );
        match result {
            Err(UpstrokeError::Refused { message }) => {
                assert!(message.contains("process(es)"), "{message}");
            }
            other => panic!(
                "the process-count refusal, which precedes placement 2: {other:?}: {:?}",
                kinds_of(&wide.env.durable_events())
            ),
        }
    });
}

pub(super) fn a_gate_index_written_again_before_the_check_reads_whole_and_is_judged() {
    bounded("f-residual-ii", || {
        let tasks = f_tasks_of(FSubject::Verification, "src/work.txt");
        let gate: FGate = Arc::new(|snapshot| {
            f_construct(Some("index"), snapshot);
            crate::workspace_manager::fixture::git(snapshot, &["read-tree", "HEAD"]);
            1
        });
        let responder = f_gate_responder(&tasks, FSubject::Verification, gate);
        let (wide, result) = f_drive_subject(
            "f-residual-ii",
            &tasks,
            FSubject::Verification,
            3,
            responder,
            WidePlans::default(),
            None,
        );
        let progress = result.expect("R-REWRITE: the rewritten index reads whole");
        assert!(matches!(progress, Progress::Finished { .. }));
        assert!(
            wide.env
                .durable_events()
                .iter()
                .any(|event| merge_rejected_of_gamma(&event.body)),
            "{:?}",
            kinds_of(&wide.env.durable_events())
        );
    });
}
