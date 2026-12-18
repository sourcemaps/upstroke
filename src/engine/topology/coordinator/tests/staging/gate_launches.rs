#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::gate_and_review_verdicts::{F_MATRIX, f_drive_subject, f_refused_case};
use super::{f_bounded_case, f_report};

fn f_gate_of(subject: FSubject, invocation: &InvocationId) -> bool {
    matches!(
        (invocation, subject),
        (
            InvocationId::Attempt {
                role: AttemptRole::Gate(_),
                ..
            },
            FSubject::Attempt,
        ) | (
            InvocationId::Sequence {
                role: crate::runner::invocation::SequenceRole::Gate(_),
                ..
            },
            FSubject::Verification,
        )
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FLaunch {
    HeadRemoved,
    PrunedWhole,
    Intact,
    CreateFailing,
    Lost,
    Cancelled,
    Unresolved,
}

#[derive(Debug, Clone)]
struct FLaunched {
    failed: Option<(crate::error::ProcessFate, bool)>,
    message: String,
    head: PathBuf,
    head_after: bool,
}

type FLaunches = Arc<std::sync::Mutex<Vec<FLaunched>>>;

fn f_launch(
    request: &crate::runner::RunnerRequest,
    launch: FLaunch,
) -> Result<crate::agent::ProcessOutput, crate::runner::RunnerError> {
    match launch {
        FLaunch::HeadRemoved | FLaunch::Lost | FLaunch::Cancelled | FLaunch::Unresolved => {
            crate::workspace_manager::fixture::remove_file(
                &f_entry_of(&request.workspace).join("HEAD"),
            );
        }
        FLaunch::PrunedWhole => f_prune_own_entry(&request.workspace),
        FLaunch::Intact | FLaunch::CreateFailing => {}
    }
    let stub = |what: &str| UpstrokeError::Refused {
        message: format!("the stub gate's run {what}"),
    };
    match launch {
        FLaunch::Lost => {
            return Err(crate::runner::RunnerError::gone(
                &request.invocation,
                stub("lost its process after it started"),
            ));
        }
        FLaunch::Cancelled => {
            return Err(crate::runner::RunnerError::cancelled(
                &request.invocation,
                crate::error::ProcessFate::NeverStarted,
            ));
        }
        FLaunch::Unresolved => {
            return Err(crate::runner::RunnerError::unresolved(
                &request.invocation,
                stub("could not establish that its process ended"),
            ));
        }
        FLaunch::HeadRemoved | FLaunch::PrunedWhole | FLaunch::Intact | FLaunch::CreateFailing => {}
    }
    let context = crate::workspace_manager::fixture::Fixture::new("f-container-gate");
    let runtime = crate::engine::topology::scaffold::container_host()
        .starting(crate::engine::topology::scaffold::exiting());
    if launch == FLaunch::CreateFailing {
        runtime.set_failing(crate::runner::container::runtime::RuntimeOp::Create);
    }
    let runner = crate::engine::topology::scaffold::container_runner(
        crate::runner::container::exec::RunIdentity {
            private_root: context.private.clone(),
            run_id: crate::workspace_manager::fixture::RUN_ID.to_owned(),
            run_dir: context.root.join("container-run"),
            incarnation: "f_container_gate".to_owned(),
            repo_key: "f_container_gate".to_owned(),
        },
        &context.base,
        Box::new(runtime),
        Duration::from_millis(1),
    )
    .with_view(Box::new(crate::runner::container::view::RoleGitView::new(
        crate::runner::container::runtime::ContainerTrace::off(),
    )));
    runner.run_blocking(request)
}

fn f_launching_gate_responder(
    tasks: &[WideTask],
    subject: FSubject,
    launch: FLaunch,
    launched: FLaunches,
) -> crate::engine::topology::scaffold::Responder {
    let base = wide_responder(tasks, &[]);
    Box::new(move |request: &crate::runner::RunnerRequest| {
        if !f_gate_of(subject, &request.invocation) {
            return base(request);
        }
        let head = f_entry_of(&request.workspace).join("HEAD");
        let result = f_launch(request, launch);
        launched
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(FLaunched {
                failed: result
                    .as_ref()
                    .err()
                    .map(|error| (error.fate, error.is_cancelled())),
                message: result
                    .as_ref()
                    .err()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                head_after: head.exists(),
                head,
            });
        result
    })
}

fn f_first_launch(launched: &FLaunches) -> Result<FLaunched, String> {
    launched
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .first()
        .cloned()
        .ok_or_else(|| "no gate of the subject was launched".to_owned())
}

fn f_names_path(message: &str, path: &std::path::Path) -> bool {
    let spelled = |text: &str| text.replace('\\', "/");
    spelled(message).contains(&spelled(&path.display().to_string()))
}

fn f_launch_witnessed(launched: &FLaunches, launch: FLaunch) -> Result<(), String> {
    let first = f_first_launch(launched)?;
    let fate = match launch {
        FLaunch::Lost => crate::error::ProcessFate::Gone,
        _ => crate::error::ProcessFate::NeverStarted,
    };
    let names_head = launch == FLaunch::Lost || f_names_path(&first.message, &first.head);
    if first.failed == Some((fate, false)) && names_head && !first.head_after {
        Ok(())
    } else {
        Err(format!(
            "the launch was not the failure the construction makes ({fate:?}, HEAD named \
             and still absent): {first:?}"
        ))
    }
}

const F_WINGUEST_LAUNCHES: [(&str, FLaunch, &str, &str); 8] = [
    (
        "Attempt width 1",
        FLaunch::HeadRemoved,
        r"the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Attempt-w1-HeadRemoved-WT5SPRCJHR\repo\.git\worktrees\k0-g0-a1-gates_WG9T4H5MXCSP\HEAD: The system cannot find the file specified. (os error 2)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Attempt-w1-HeadRemoved-WT5SPRCJHR/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Attempt width 1",
        FLaunch::PrunedWhole,
        r"the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Attempt-w1-PrunedWhole-7JXKYQN9EN\repo\.git\worktrees\k0-g0-a1-gates_WG9T4H5MXCSP\HEAD: The system cannot find the path specified. (os error 3)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Attempt-w1-PrunedWhole-7JXKYQN9EN/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Attempt width 3",
        FLaunch::HeadRemoved,
        r"the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Attempt-w3-HeadRemoved-QTTBDR2DRH\repo\.git\worktrees\k0-g0-a1-gates_WG9T4H5MXCSP\HEAD: The system cannot find the file specified. (os error 2)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Attempt-w3-HeadRemoved-QTTBDR2DRH/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Attempt width 3",
        FLaunch::PrunedWhole,
        r"the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Attempt-w3-PrunedWhole-ENJM7WFVHB\repo\.git\worktrees\k0-g0-a1-gates_WG9T4H5MXCSP\HEAD: The system cannot find the path specified. (os error 3)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Attempt-w3-PrunedWhole-ENJM7WFVHB/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Verification width 1",
        FLaunch::HeadRemoved,
        r"the Runner could not complete `s1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Verification-w1-HeadRemoved-X183YXRX9H\repo\.git\worktrees\s1-integration_M8TPQSPRW3HB\HEAD: The system cannot find the file specified. (os error 2)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Verification-w1-HeadRemoved-X183YXRX9H/repo/.git/worktrees/s1-integration_M8TPQSPRW3HB\HEAD",
    ),
    (
        "Verification width 1",
        FLaunch::PrunedWhole,
        r"the Runner could not complete `s1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Verification-w1-PrunedWhole-XJMT3Z76HF\repo\.git\worktrees\s1-integration_M8TPQSPRW3HB\HEAD: The system cannot find the path specified. (os error 3)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Verification-w1-PrunedWhole-XJMT3Z76HF/repo/.git/worktrees/s1-integration_M8TPQSPRW3HB\HEAD",
    ),
    (
        "Verification width 3",
        FLaunch::HeadRemoved,
        r"the Runner could not complete `s1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Verification-w3-HeadRemoved-CEVDNZ555A\repo\.git\worktrees\s1-integration_WG9T4H5MXCSP\HEAD: The system cannot find the file specified. (os error 2)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Verification-w3-HeadRemoved-CEVDNZ555A/repo/.git/worktrees/s1-integration_WG9T4H5MXCSP\HEAD",
    ),
    (
        "Verification width 3",
        FLaunch::PrunedWhole,
        r"the Runner could not complete `s1.gate0.o0` (no process of it was started): failed to read C:\Users\Administrator\AppData\Local\Temp\upstroke-f-p2-launch-Verification-w3-PrunedWhole-7YF46G19N6\repo\.git\worktrees\s1-integration_WG9T4H5MXCSP\HEAD: The system cannot find the path specified. (os error 3)",
        r"C:/Users/Administrator/AppData/Local/Temp/upstroke-f-p2-launch-Verification-w3-PrunedWhole-7YF46G19N6/repo/.git/worktrees/s1-integration_WG9T4H5MXCSP\HEAD",
    ),
];

const F_LINUX_LAUNCHES: [(&str, FLaunch, &str, &str); 2] = [
    (
        "Attempt width 1",
        FLaunch::HeadRemoved,
        "the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read /tmp/upstroke-f-p2-launch-Attempt-w1-HeadRemoved-378Z7T187T/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD: No such file or directory (os error 2)",
        "/tmp/upstroke-f-p2-launch-Attempt-w1-HeadRemoved-378Z7T187T/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD",
    ),
    (
        "Attempt width 1",
        FLaunch::PrunedWhole,
        "the Runner could not complete `k0.g0.a1.gate0.o0` (no process of it was started): failed to read /tmp/upstroke-f-p2-launch-Attempt-w1-PrunedWhole-7M7TD3C7JZ/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD: No such file or directory (os error 2)",
        "/tmp/upstroke-f-p2-launch-Attempt-w1-PrunedWhole-7M7TD3C7JZ/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD",
    ),
];

const F_LINUX_LOST_LAUNCH: (&str, &str) = (
    "the Runner could not complete `k0.g0.a1.gate0.o0` (its process is gone): the stub gate's run lost its process after it started",
    "/tmp/upstroke-f-p2-launch-Attempt-w1-Lost-TGWCYTJX30/repo/.git/worktrees/k0-g0-a1-gates_WG9T4H5MXCSP/HEAD",
);

fn f_premise_of(
    launch: FLaunch,
    failed: Option<(crate::error::ProcessFate, bool)>,
    message: &str,
    head: &str,
    head_after: bool,
) -> Result<(), String> {
    let launched = FLaunches::default();
    launched
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(FLaunched {
            failed,
            message: message.to_owned(),
            head: PathBuf::from(head),
            head_after,
        });
    f_launch_witnessed(&launched, launch)
}

pub(super) fn the_launch_premise_names_the_deleted_head_in_either_separator_spelling_and_nothing_else()
 {
    let never = Some((crate::error::ProcessFate::NeverStarted, false));
    let gone = Some((crate::error::ProcessFate::Gone, false));
    let mut cases = Vec::new();
    for (spelling, launches, raw) in [
        ("winguest", F_WINGUEST_LAUNCHES.as_slice(), false),
        ("linux", F_LINUX_LAUNCHES.as_slice(), true),
    ] {
        for &(cell, launch, message, head) in launches {
            cases.push((
                format!("{spelling} {cell}: {launch:?}, as printed"),
                match f_premise_of(launch, never, message, head, false) {
                    Ok(()) if message.contains(head) == raw => Ok(()),
                    other => Err(format!(
                        "{other:?}; the raw comparison finds the head: {}",
                        message.contains(head)
                    )),
                },
            ));
        }
    }
    let [winguest, winguest_elsewhere, ..] = F_WINGUEST_LAUNCHES;
    let [linux, linux_elsewhere] = F_LINUX_LAUNCHES;
    for (spelling, separator, (cell, launch, message, head), (_, _, elsewhere, _)) in [
        ("winguest", '\\', winguest, winguest_elsewhere),
        ("linux", '/', linux, linux_elsewhere),
    ] {
        let swapped = |from: &str, to: &str| {
            let text = message.replacen(from, to, 1);
            assert_ne!(text, message, "{spelling}: {from:?} is in the message");
            text
        };
        let other_entry = swapped("k0-g0-a1-gates", "k1-g0-a1-gates");
        let gitdir = swapped(
            &format!("{separator}HEAD: "),
            &format!("{separator}gitdir: "),
        );
        let directory = swapped(&format!("{separator}HEAD: "), ": ");
        let cut = message
            .split_once("failed to read ")
            .map(|(before, _)| before.to_owned())
            .expect("the message reads a path");
        for (what, judged) in [
            (
                "another snapshot's HEAD",
                f_premise_of(launch, never, elsewhere, head, false),
            ),
            (
                "another entry's HEAD in the same store",
                f_premise_of(launch, never, &other_entry, head, false),
            ),
            (
                "the entry's gitdir instead of HEAD",
                f_premise_of(launch, never, &gitdir, head, false),
            ),
            (
                "the entry directory alone",
                f_premise_of(launch, never, &directory, head, false),
            ),
            (
                "no path: the error cut before it",
                f_premise_of(launch, never, &cut, head, false),
            ),
            (
                "no path: no error text",
                f_premise_of(launch, never, "", head, false),
            ),
            (
                "HEAD there after the launch",
                f_premise_of(launch, never, message, head, true),
            ),
            (
                "a cancellation",
                f_premise_of(
                    launch,
                    Some((crate::error::ProcessFate::NeverStarted, true)),
                    message,
                    head,
                    false,
                ),
            ),
            (
                "no failure",
                f_premise_of(launch, None, message, head, false),
            ),
            (
                "the Lost fate under the container's construction",
                f_premise_of(launch, gone, message, head, false),
            ),
            (
                "the container's fate under the Lost construction",
                f_premise_of(FLaunch::Lost, never, message, head, false),
            ),
        ] {
            cases.push((
                format!("{spelling} {cell}: {launch:?}, refused: {what}"),
                match judged {
                    Err(_) => Ok(()),
                    Ok(()) => Err("accepted".to_owned()),
                },
            ));
        }
    }
    let (lost_message, lost_head) = F_LINUX_LOST_LAUNCH;
    cases.push((
        "linux Attempt width 1: Lost, kept apart: its stub error names no path".to_owned(),
        f_premise_of(FLaunch::Lost, gone, lost_message, lost_head, false),
    ));
    f_report(&cases);
}

pub(super) fn a_gate_run_failing_in_a_snapshot_whose_registration_is_not_whole_is_refused() {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        for launch in [FLaunch::HeadRemoved, FLaunch::PrunedWhole, FLaunch::Lost] {
            let label = format!("{subject:?} width {width}: {launch:?}");
            cases.push(f_bounded_case(
                format!("f-c1-p2-launch {label}"),
                move || {
                    let tasks = f_tasks_of(subject, "src/work.txt");
                    let launched = FLaunches::default();
                    let responder =
                        f_launching_gate_responder(&tasks, subject, launch, Arc::clone(&launched));
                    let (wide, result) = f_drive_subject(
                        &format!("f-p2-launch-{subject:?}-w{width}-{launch:?}"),
                        &tasks,
                        subject,
                        width,
                        responder,
                        WidePlans::default(),
                        None,
                    );
                    match f_launch_witnessed(&launched, launch) {
                        Ok(()) => {
                            f_refused_case(label, &wide, result, &["'s run, which failed", "HEAD"])
                        }
                        Err(why) => (label, Err(why)),
                    }
                },
            ));
        }
    }
    f_report(&cases);
}

pub(super) fn a_container_gate_launched_in_a_whole_snapshot_is_judged() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-launch-control {case}"), move || {
            let tasks = f_tasks_of(subject, "src/work.txt");
            let launched = FLaunches::default();
            let responder =
                f_launching_gate_responder(&tasks, subject, FLaunch::Intact, Arc::clone(&launched));
            let (wide, result) = f_drive_subject(
                &format!("f-p2-launch-control-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            let progress =
                result.unwrap_or_else(|error| panic!("{subject:?} width {width}: {error}"));
            assert_eq!(outcome_of(&progress), RunOutcome::Complete);
            let launched = launched
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            assert!(
                !launched.is_empty() && launched.iter().all(|one| one.failed.is_none()),
                "{subject:?} width {width}: the real Git-view reader materialized every \
                 gate's view: {launched:?}"
            );
            let events = wide.env.durable_events();
            assert_eq!(
                count(&events, "merge_verification_unavailable"),
                0,
                "{subject:?} width {width}: no outage: {:?}",
                kinds_of(&events)
            );
        });
    }
}

pub(super) fn a_gate_launch_failing_in_a_whole_snapshot_is_the_outage_it_was() {
    for (subject, width) in F_MATRIX {
        let case = format!("{subject:?} width {width}");
        bounded(&format!("f-c1-p2-launch-outage {case}"), move || {
            let tasks = f_tasks_of(subject, "src/work.txt");
            let launched = FLaunches::default();
            let responder = f_launching_gate_responder(
                &tasks,
                subject,
                FLaunch::CreateFailing,
                Arc::clone(&launched),
            );
            let (wide, result) = f_drive_subject(
                &format!("f-p2-launch-outage-{subject:?}-w{width}"),
                &tasks,
                subject,
                width,
                responder,
                WidePlans::default(),
                None,
            );
            let first = f_first_launch(&launched)
                .unwrap_or_else(|why| panic!("{subject:?} width {width}: {why}"));
            assert!(
                first.failed == Some((crate::error::ProcessFate::NeverStarted, false))
                    && first.head_after,
                "{subject:?} width {width}: the create fails in a whole snapshot: {first:?}"
            );
            let events = wide.env.durable_events();
            match subject {
                FSubject::Attempt => assert!(
                    matches!(
                        result,
                        Err(UpstrokeError::Runner {
                            fate: crate::error::ProcessFate::NeverStarted,
                            ..
                        })
                    ),
                    "width {width}: the Runner's error ends the command as it did: {result:?}"
                ),
                FSubject::Verification => {
                    let progress = result.unwrap_or_else(|error| panic!("width {width}: {error}"));
                    assert!(matches!(progress, Progress::Finished { .. }));
                    assert!(
                        count(&events, "merge_verification_unavailable") >= 1,
                        "width {width}: the failed launch settles an outage: {:?}",
                        kinds_of(&events)
                    );
                }
            }
        });
    }
}

pub(super) fn a_cancelled_or_unresolved_gate_run_ends_the_command_as_it_did_whatever_the_registration()
 {
    let mut cases = Vec::new();
    for (subject, width) in F_MATRIX {
        for launch in [FLaunch::Cancelled, FLaunch::Unresolved] {
            let case = format!("{subject:?} width {width}: {launch:?}");
            cases.push(f_bounded_case(
                format!("f-c1-p2-launch-fates {case}"),
                move || {
                    let tasks = f_tasks_of(subject, "src/work.txt");
                    let launched = FLaunches::default();
                    let responder =
                        f_launching_gate_responder(&tasks, subject, launch, Arc::clone(&launched));
                    let (wide, result) = f_drive_subject(
                        &format!("f-p2-launch-fates-{subject:?}-w{width}-{launch:?}"),
                        &tasks,
                        subject,
                        width,
                        responder,
                        WidePlans::default(),
                        None,
                    );
                    let as_it_did = match (launch, &result) {
                        (FLaunch::Cancelled, Err(UpstrokeError::Runner { source, .. })) => {
                            source.to_string().contains("cancelled")
                        }
                        (
                            FLaunch::Unresolved,
                            Err(UpstrokeError::Runner {
                                fate: crate::error::ProcessFate::Unresolved,
                                ..
                            }),
                        ) => width == 1,
                        (FLaunch::Unresolved, Err(UpstrokeError::Refused { message })) => {
                            width != 1 && message.contains("ended with its process unresolved")
                        }
                        _ => false,
                    };
                    let witnessed = f_first_launch(&launched)
                        .map(|first| first.failed.is_some() && !first.head_after)
                        .unwrap_or(false);
                    (
                        case,
                        if as_it_did && witnessed {
                            Ok(())
                        } else {
                            Err(format!(
                                "{result:?}; the launch removed HEAD and failed: {witnessed}; {:?}",
                                kinds_of(&wide.env.durable_events())
                            ))
                        },
                    )
                },
            ));
        }
    }
    f_report(&cases);
}
