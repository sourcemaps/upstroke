use super::types::{Disposition, LoopBranch};
use super::*;
use crate::engine::topology::seams::TimeSource;
use crate::engine::topology::select::Step;
use crate::interaction::Sleeper;
use crate::topology::events::{
    AttemptNumber, AttemptSettlement, DerivedOutcome, GenerationId, SettlementTransition,
};
use crate::topology::registry::TaskKey;

#[test]
fn the_transcribed_loop_branches_are_the_packets_seven() {
    assert_eq!(
        LoopBranch::ALL
            .iter()
            .map(|branch| branch.label())
            .collect::<Vec<_>>(),
        vec![
            "ingest answers",
            "integration",
            "ready_retry",
            "ready dispatch",
            "defer backoff",
            "hard block",
            "run-end closure",
        ],
        "transcribed from `decisions.sequential_substrate.loop`, in its order"
    );
}

fn blanked_bytes(source: &str, code: &str) -> usize {
    assert_eq!(
        code.len(),
        source.len(),
        "a production region of {} bytes against {} of source did not blank in place, so \
         every line number derived from an offset into it names a different line",
        code.len(),
        source.len()
    );
    source
        .as_bytes()
        .iter()
        .zip(code.as_bytes())
        .filter(|(from, to)| from != to)
        .count()
}

fn assert_blanked_region(file: &str, source: &str, code: &str, retained_floor: usize) {
    let blanked = blanked_bytes(source, code);
    assert!(
        blanked > 0,
        "nothing was blanked out of {file}'s {} bytes. Either the file carries no comment \
         and no literal, or the blanker has stopped removing them — and the second reads \
         exactly like a clean file to every needle below",
        source.len()
    );
    let source_non_ws = source
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .count();
    let retained_non_ws = code
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .count();
    assert!(
        retained_non_ws * retained_floor > source_non_ws,
        "{retained_non_ws} of {file}'s {source_non_ws} non-whitespace bytes survived blanking, \
         at or below 1/{retained_floor} of it — a census over a fraction of a file reports zero \
         for the part it never read"
    );
}

const DRIVEN_TRANSITIONS: [(&str, usize, usize); 5] = [
    ("begin_dispatch", 1, 1),
    ("begin_retry", 1, 1),
    ("settle_judged", 2, 1),
    ("close_run", 2, 2),
    ("hard_block", 1, 1),
];

fn transition_calls(code: &str, transition: &str) -> Vec<(String, bool)> {
    let needle = format!("{transition}(");
    let bytes = code.as_bytes();
    code.match_indices(&needle)
        .filter_map(|(at, _)| {
            let before = at
                .checked_sub(1)
                .and_then(|index| bytes.get(index))
                .copied();
            if before.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
                return None;
            }
            let rest = code.get(at + needle.len()..)?;
            let mut depth = 0_usize;
            let mut end = rest.len();
            for (index, character) in rest.char_indices() {
                match character {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' if depth == 0 => {
                        end = index;
                        break;
                    }
                    ')' | ']' | '}' => depth -= 1,
                    ',' if depth == 0 => {
                        end = index;
                        break;
                    }
                    _ => {}
                }
            }
            let operator = rest
                .get(..end)?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            Some((operator, before == Some(b'.')))
        })
        .collect()
}

fn transition_bypasses(run: &str, coordinator: &str) -> Vec<String> {
    let mut bypasses = Vec::new();
    for (transition, in_run, in_coordinator) in DRIVEN_TRANSITIONS {
        let defined = run
            .matches(&format!(
                "pub(in crate::engine::topology) fn {transition}<O: Operator + ?Sized>("
            ))
            .count();
        if defined != 1 {
            bypasses.push(format!(
                "`{transition}` is defined {defined} time(s) generic over its operator, not once"
            ));
        }
        let calls = transition_calls(run, transition);
        if calls.len() != in_run {
            bypasses.push(format!(
                "engine/topology/run calls `{transition}` {} time(s), not {in_run}: {calls:?}",
                calls.len()
            ));
        }
        for (operator, method) in &calls {
            if *method
                || !["&mut self.stepping(seams, hooks)", "operator"].contains(&operator.as_str())
            {
                bypasses.push(format!(
                    "engine/topology/run calls `{transition}` with `{operator}`, which is neither \
                     the width-1 step's own `Stepping` nor the operator it was handed"
                ));
            }
        }
        let calls = transition_calls(coordinator, transition);
        if calls.len() != in_coordinator {
            bypasses.push(format!(
                "coordinator.rs calls `{transition}` {} time(s), not {in_coordinator}: {calls:?}",
                calls.len()
            ));
        }
        for (operator, method) in &calls {
            if *method || operator != "self" {
                bypasses.push(format!(
                    "coordinator.rs calls `{transition}` with `{operator}`, not with itself as the \
                     operator"
                ));
            }
        }
    }
    bypasses
}

fn module_production_sources(
    rel_file: &str,
    rel_dir: &str,
    min_children: usize,
) -> Vec<(String, String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let source_root = root.join("src");
    let mut all = Vec::new();
    let mut stack = vec![source_root.clone()];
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
    let test_modules =
        crate::effects::census_domain::whole_file_test_modules(&source_root, &all, 13);
    let mod_root = source_root.join(rel_file);
    let mod_dir = source_root.join(rel_dir);
    let expected_root = format!("src/{rel_file}");
    let expected_prefix = format!("src/{rel_dir}/");
    let mut files: Vec<(String, String, String)> = Vec::new();
    for path in &all {
        if test_modules.contains(path) {
            continue;
        }
        if path != &mod_root && !path.starts_with(&mod_dir) {
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let source = std::fs::read_to_string(path)
            .expect("a driver production source file")
            .replace("\r\n", "\n");
        let code = crate::effects::production_code(&source);
        files.push((relative, source, code));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(
        files.iter().any(|(path, _, _)| path == &expected_root),
        "the walk did not find `{expected_root}`"
    );
    let children = files
        .iter()
        .filter(|(path, _, _)| path.starts_with(&expected_prefix))
        .count();
    assert!(
        children >= min_children,
        "the walk found only {children} production children under `{expected_prefix}`, \
         so driver censuses would cover only a fraction of the module"
    );
    files
}

fn run_production_sources() -> Vec<(String, String, String)> {
    module_production_sources("engine/topology/run.rs", "engine/topology/run", 5)
}

fn coordinator_production_sources() -> Vec<(String, String, String)> {
    module_production_sources(
        "engine/topology/coordinator.rs",
        "engine/topology/coordinator",
        3,
    )
}

fn driver_sources() -> (String, String) {
    let run = run_production_sources()
        .into_iter()
        .map(|(_, _, code)| code)
        .collect::<Vec<_>>()
        .join("\n");
    let coordinator = coordinator_production_sources()
        .into_iter()
        .map(|(_, _, code)| code)
        .collect::<Vec<_>>()
        .join("\n");
    (run, coordinator)
}

fn attempt_started_constructions(code: &str) -> Vec<usize> {
    code.match_indices("AttemptStarted4 {")
        .filter(|(at, _)| !code[..*at].trim_end().ends_with("struct"))
        .map(|(at, _)| at)
        .collect()
}

fn doc_before(source: &str, anchor: &str) -> String {
    let normalized = source.replace("\r\n", "\n");
    let before = normalized
        .split_once(anchor)
        .unwrap_or_else(|| panic!("source carries no {anchor:?}"))
        .0;
    let before = before.rsplit_once('\n').map_or("", |(head, _)| head);
    let mut lines: Vec<&str> = Vec::new();
    for line in before.lines().rev() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("///").or_else(|| t.strip_prefix("//")) {
            lines.push(rest);
        } else if t.starts_with("#[") && lines.is_empty() {
            continue;
        } else {
            break;
        }
    }
    lines.reverse();
    lines
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn the_settled_notes_separate_the_successful_and_the_failed_settlement() {
    const SOURCE: &str = include_str!("../run/types.rs");

    let settled = doc_before(SOURCE, "    Settled {\n        key: TaskKey,");
    let crlf = SOURCE.replace("\r\n", "\n").replace('\n', "\r\n");
    assert_eq!(
        doc_before(&crlf, "    Settled {\n        key: TaskKey,"),
        settled,
        "doc_before must read identically under CRLF"
    );

    for (proposition, pin) in [
        (
            "which settlement is appended depends on `accepted`",
            "depends on `accepted`",
        ),
        (
            "a rejected attempt settles with `attempt_finished`",
            "rejected attempt ends at `attempt_finished`",
        ),
        (
            "an accepted attempt appends no `attempt_finished`",
            "never appends `attempt_finished`",
        ),
        (
            "an accepted attempt settles at `candidate_prepared`",
            "`candidate_prepared`",
        ),
        (
            "and `task_candidate_created` follows it",
            "`task_candidate_created`",
        ),
    ] {
        assert!(
            settled.contains(pin),
            "the `Settled {{` summary must state that {proposition}; looked for {pin:?} in:\n{settled}"
        );
    }

    assert!(
        !settled.contains("the attempt through the Runner, and `attempt_finished`."),
        "the retired claim that the whole ready-dispatch branch ends in \
         `attempt_finished` must not come back:\n{settled}"
    );
}

#[test]
fn the_ready_branch_notes_do_not_owe_the_attempt_the_branch_runs() {
    const SOURCE: &str = include_str!("../run/types.rs");
    const ARM: &str = "Self::";

    let section = |anchor: &str| -> String { doc_before(SOURCE, anchor) };

    for (branch, variant, states, retired) in [
        (
            LoopBranch::ReadyDispatch,
            "ReadyDispatch",
            &[
                (
                    "the branch performs all four of its clauses",
                    "All four clauses",
                ),
                (
                    "the fourth of which is the attempt and its settlement",
                    "run one attempt through the Runner and settle",
                ),
            ][..],
            &[
                (
                    "only the first three clauses are performed",
                    "The first three are here",
                ),
                (
                    "the branch stops before the attempt, at `OpenNoAttempt`",
                    "leaves instead is `OpenNoAttempt`",
                ),
            ][..],
        ),
        (
            LoopBranch::ReadyRetry,
            "ReadyRetry",
            &[
                (
                    "the branch performs its clause whole",
                    "generation\", whole:",
                ),
                (
                    "the attempt and its settlement included",
                    "the attempt itself and its settlement",
                ),
                (
                    "reached through the ready-dispatch branch's own machinery",
                    "the same `attempt` and `settle`",
                ),
            ][..],
            &[(
                "running and settling the retry is still owed",
                "half still owed",
            )][..],
        ),
    ] {
        assert_eq!(
            branch.disposition(),
            Disposition::Performed,
            "`{}` is no longer `Performed`; these pins describe a branch that \
             runs its attempt and settles it, so they are the wrong assertions \
             for whatever it does now",
            branch.label()
        );

        let notes = section(&format!("{ARM}{variant} => Disposition::Performed,"));
        for (proposition, pin) in states {
            assert!(
                notes.contains(pin),
                "the `{variant}` section must state that {proposition}; looked \
                 for {pin:?} in:\n{notes}"
            );
        }
        for (claim, pin) in retired {
            assert!(
                !notes.contains(pin),
                "the retired claim that {claim} must not come back — \
                 `TopologyRun::step` and `TopologyRun::retry_ready` both reach \
                 `attempt` and `settle`; found {pin:?} in:\n{notes}"
            );
        }
    }

    let partly = section("    PartlyImplemented {");
    assert!(
        partly.contains("No branch is `PartlyImplemented` today"),
        "the `PartlyImplemented` section must say the variant has no \
         inhabitants, because its example is a build that no longer \
         exists:\n{partly}"
    );
    assert!(
        !partly.contains("the ready-dispatch branch's first three clauses are"),
        "the retired claim that the ready-dispatch branch is presently \
         half-built must not come back:\n{partly}"
    );
}

#[test]
fn the_closure_notes_say_what_closure_does_under_concurrency_and_what_it_still_refuses() {
    const SOURCE: &str = include_str!("../run/types.rs");
    let closure = doc_before(SOURCE, "Self::Closure => Disposition::Performed,");
    for (proposition, pin) in [
        (
            "closure under concurrency is phase 4's, in `close_run`",
            "The concurrent half of closure is PR11 phase 4's, done in the same `close_run`",
        ),
        (
            "a halt's vouched identities are settled interrupted",
            "settles interrupted with their residue",
        ),
        (
            "a budget stop drains before the closure runs",
            "a budget stop drains its pipelines before the closure runs",
        ),
        (
            "what is still refused is in-flight work nothing vouches for",
            "is in-flight work nothing vouches for",
        ),
    ] {
        assert!(
            closure.contains(pin),
            "the `Self::Closure` section must state that {proposition}; looked for {pin:?} \
             in:\n{closure}"
        );
    }
    assert!(
        !closure.contains("is refused by `closure::refuse_unclosable` naming PR11"),
        "the retired claim that closure under concurrency is refused must not come back — \
         `TopologyRun::close_run` settles, promotes and publishes it:\n{closure}"
    );
}

#[test]
fn the_verification_notes_say_a_registry_another_process_is_writing_never_reaches_the_git_arm() {
    use crate::engine::topology::attempt::JudgeError;
    use crate::engine::topology::integrate::Verified;
    use crate::topology::events::SequenceId;

    const SOURCE: &str = include_str!("../run/verification.rs");
    let arm = doc_before(
        SOURCE,
        "Err(JudgeError::Other(UpstrokeError::Git { message })) => Ok(Verified::Unavailable {",
    );
    for (proposition, pin) in [
        (
            "a registry another process is half-way through writing never reaches this arm",
            "A registry another process is half-way through writing never reaches this arm",
        ),
        (
            "every registry access is attempted again until its deadline",
            "attempted again until its deadline",
        ),
        (
            "a registration still in the way then refuses as a registry refusal",
            "refuses as `UpstrokeError::RegistryRefused`",
        ),
        (
            "the command then ends resumably with nothing appended",
            "the command ends resumably, with the transaction open and nothing appended",
        ),
        (
            "a coordinator in a linked checkout of the same repository was the case",
            "`PR11-LINKED-CHECKOUTS-RACE-THE-SHARED-WORKTREE-REGISTRY`",
        ),
        (
            "a genuine checkout failure after Git's takeover no longer reaches it",
            "`PR329-A-GENUINE-CHECKOUT-FAILURE-AFTER-THE-TAKEOVER-REFUSES`",
        ),
        (
            "a prune's deletion after the add returned still does",
            "`PR329-AN-EXTERNAL-PRUNE-DELETES-AN-ENGINE-WORKTREES-REGISTRATION`",
        ),
        (
            "a host agent's own prune is one starter of it",
            "`PR11-HOST-AGENT-PRUNE-RACES-AN-ENGINE-ADD`",
        ),
        (
            "an attempt's Git error is the pipeline's and ends the command resumably instead",
            "its Git error is the pipeline's, and the command ends resumably",
        ),
    ] {
        assert!(
            arm.contains(pin),
            "the verification's Git arm must state that {proposition}; looked for {pin:?} \
             in:\n{arm}"
        );
    }

    let torn = super::verified(
        Err(JudgeError::Other(crate::error::UpstrokeError::Git {
            message: "git worktree list --porcelain -z failed: fatal: failed to read \
                      .git/worktrees/half-written/commondir: Success"
                .to_owned(),
        })),
        Vec::new(),
        SequenceId(1),
    );
    match torn {
        Ok(Verified::Unavailable { detail, .. }) => assert!(
            detail.contains("half-written/commondir"),
            "the outage carries what Git said: {detail}"
        ),
        Ok(Verified::Judged(_)) => {
            panic!("a Git error in a verification must not be mapped to Verified::Judged")
        }
        Err(error) => panic!(
            "a Git error in a verification's judgement must map to Verified::Unavailable (an \
             outage of its sequence), not an error that ends the command: {error}"
        ),
    }

    let refused = super::verified(
        Err(JudgeError::Other(
            crate::error::UpstrokeError::RegistryRefused {
                message: "the worktree registry kept this access from completing until its \
                          deadline"
                    .to_owned(),
            },
        )),
        Vec::new(),
        SequenceId(1),
    );
    match refused {
        Err(crate::error::UpstrokeError::RegistryRefused { .. }) => {}
        Ok(Verified::Unavailable { detail, .. }) => panic!(
            "a registry refusal is never an outage of the sequence, and this one was mapped to \
             Verified::Unavailable: {detail}"
        ),
        Ok(Verified::Judged(_)) => panic!("a registry refusal is not a verdict"),
        Err(error) => panic!("the registry refusal is passed on as it is, not as {error:?}"),
    }
}

mod scaffold_runner {
    use std::task::{Context, Waker};
    use std::time::Duration;

    use super::super::super::scaffold::{Ending, ProbeFailure, RecordingRunner};
    use crate::agent::ProcessOutput;
    use crate::error::ProcessFate;
    use crate::gates::ShellKind;
    use crate::runner::invocation::AttemptRole;
    use crate::runner::{
        AgentId, Cancellation, InvocationId, ProbeTarget, Runner, RunnerCall, RunnerRequest,
    };
    use crate::topology::events::{
        AttemptNumber, GenerationId, ImageIdentity, RunnerContract, RunnerKind, RunnerPolicy,
    };
    use crate::topology::registry::TaskKey;

    fn gate(ordinal: u32) -> RunnerRequest {
        crate::runner::gate_request(
            ShellKind::native().spec("exit 0"),
            std::env::temp_dir(),
            Duration::from_secs(5),
            InvocationId::attempt(
                TaskKey(0),
                GenerationId(0),
                AttemptNumber(1),
                AttemptRole::Gate(ordinal),
                0,
            ),
        )
    }

    fn output(code: i32) -> ProcessOutput {
        ProcessOutput {
            code: Some(code),
            stdout: String::new(),
            stderr: String::new(),
            duration: Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        }
    }

    #[test]
    fn the_scaffold_runner_holds_each_invocation_until_the_test_completes_it_in_any_order() {
        let runner = RecordingRunner::new();
        runner.hold();
        let requests: Vec<RunnerRequest> = (0..3).map(gate).collect();
        let codes = std::thread::scope(|scope| {
            let drivers: Vec<_> = requests
                .iter()
                .map(|request| scope.spawn(|| runner.run_blocking(request)))
                .collect();
            let waiting = runner.await_waiting(3, Duration::from_secs(30));
            assert_eq!(
                waiting.len(),
                3,
                "every invocation started and waits: {waiting:?}"
            );
            for (request, code) in requests.iter().zip([10, 11, 12]).rev() {
                runner
                    .complete(&request.invocation, Ok(output(code)))
                    .expect("a held invocation takes its completion");
            }
            drivers
                .into_iter()
                .map(|driver| {
                    driver
                        .join()
                        .expect("a driving thread")
                        .expect("completed")
                        .code
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(
            codes,
            vec![Some(10), Some(11), Some(12)],
            "each invocation got its own completion, whatever the order they were delivered in"
        );
        assert_eq!(
            runner.endings(),
            requests
                .iter()
                .rev()
                .map(|request| (request.invocation.clone(), Ending::Completed))
                .collect::<Vec<_>>(),
            "the endings are recorded in the order the test delivered them"
        );
        let ran: Vec<InvocationId> = runner
            .ran()
            .into_iter()
            .map(|ran| ran.request.invocation)
            .collect();
        let mut expected: Vec<InvocationId> = requests
            .iter()
            .map(|request| request.invocation.clone())
            .collect();
        let mut recorded = ran.clone();
        recorded.sort_by_key(InvocationId::render);
        expected.sort_by_key(InvocationId::render);
        assert_eq!(
            recorded, expected,
            "every request is recorded with its identity"
        );
        assert!(runner.waiting().is_empty());
    }

    #[test]
    fn the_scaffold_runner_refuses_and_counts_a_second_completion_and_an_unknown_one() {
        let runner = RecordingRunner::new();
        runner.hold();
        let request = gate(0);
        let outcome = std::thread::scope(|scope| {
            let driver = scope.spawn(|| runner.run_blocking(&request));
            assert_eq!(runner.await_waiting(1, Duration::from_secs(30)).len(), 1);
            runner
                .complete(&request.invocation, Ok(output(0)))
                .expect("the first completion");
            let second = runner.complete(&request.invocation, Ok(output(1)));
            let outcome = driver.join().expect("the driving thread");
            (second, outcome)
        });
        let (second, finished) = outcome;
        assert!(
            second.is_err(),
            "a second completion of one invocation is refused"
        );
        assert_eq!(
            finished.expect("completed").code,
            Some(0),
            "the first completion stood"
        );
        assert!(
            runner.complete(&gate(7).invocation, Ok(output(0))).is_err(),
            "a completion for an invocation this runner never held is refused"
        );
        assert_eq!(runner.refused_completions(), 2, "both refusals are counted");
        assert_eq!(runner.endings().len(), 1, "one invocation, one ending");
    }

    #[test]
    fn the_scaffold_runner_ends_a_cancelled_or_dropped_invocation_exactly_once() {
        let runner = RecordingRunner::new();
        runner.hold();
        let cancelled = gate(0);
        let cancellation = Cancellation::new();
        let outcome = std::thread::scope(|scope| {
            let driver = scope.spawn(|| {
                runner.run_blocking_with(&cancelled, RunnerCall::new(cancellation.clone()))
            });
            assert_eq!(runner.await_waiting(1, Duration::from_secs(30)).len(), 1);
            cancellation.cancel();
            driver.join().expect("the driving thread")
        });
        let error = outcome.expect_err("a cancelled invocation reports an error");
        assert!(error.is_cancelled(), "{error}");
        assert_eq!(error.fate, ProcessFate::Gone);
        assert!(
            runner
                .complete(&cancelled.invocation, Ok(output(0)))
                .is_err(),
            "a completion after the cancellation finds nothing to complete"
        );

        let dropped = gate(1);
        {
            let mut future = runner.run(&dropped, RunnerCall::default());
            let mut context = Context::from_waker(Waker::noop());
            assert!(future.as_mut().poll(&mut context).is_pending(), "held");
            assert_eq!(runner.waiting(), vec![dropped.invocation.clone()]);
        }
        assert!(
            runner.waiting().is_empty(),
            "dropping the future released the hold"
        );

        let unstarted = gate(2);
        let before = Cancellation::new();
        before.cancel();
        let error = runner
            .run_blocking_with(&unstarted, RunnerCall::new(before))
            .expect_err("a call cancelled before it starts reports an error");
        assert!(error.is_cancelled(), "{error}");
        assert_eq!(error.fate, ProcessFate::NeverStarted);
        assert!(
            !runner
                .ran()
                .iter()
                .any(|ran| ran.invocation == unstarted.invocation),
            "no process of it started"
        );
        assert_eq!(
            runner.endings(),
            vec![
                (cancelled.invocation.clone(), Ending::Cancelled),
                (dropped.invocation.clone(), Ending::Abandoned),
                (unstarted.invocation.clone(), Ending::CancelledBeforeStart),
            ]
        );
    }

    #[test]
    fn a_late_call_waits_at_the_door_until_admitted_and_a_barred_one_until_cancelled() {
        let runner = RecordingRunner::new();
        runner.hold();
        runner.enter_late();
        let late = gate(0);
        let barred = gate(1);
        runner.bar(barred.invocation.clone());
        let cancellation = Cancellation::new();
        let (admitted, cancelled) = std::thread::scope(|scope| {
            let admitted = scope.spawn(|| runner.run_blocking(&late));
            let cancelled = scope
                .spawn(|| runner.run_blocking_with(&barred, RunnerCall::new(cancellation.clone())));
            assert!(
                runner.admit(&barred.invocation, Duration::from_secs(30)),
                "a barred call is inside the runner once it waits at its door"
            );
            assert!(
                !runner.inside(&late.invocation) && runner.ran().is_empty(),
                "a late call starts only when it is admitted"
            );
            assert!(runner.admit(&late.invocation, Duration::from_secs(30)));
            assert_eq!(
                runner.waiting(),
                vec![late.invocation.clone()],
                "admitting a late call starts it; the barred one still waits at its door"
            );
            runner
                .complete(&late.invocation, Ok(output(0)))
                .expect("the admitted call is held");
            cancellation.cancel();
            (
                admitted.join().expect("the late call's thread"),
                cancelled.join().expect("the barred call's thread"),
            )
        });
        assert_eq!(admitted.expect("completed").code, Some(0));
        let error = cancelled.expect_err("the barred call was cancelled");
        assert!(error.is_cancelled(), "{error}");
        assert_eq!(error.fate, ProcessFate::NeverStarted);
        let started: Vec<InvocationId> =
            runner.ran().into_iter().map(|ran| ran.invocation).collect();
        assert_eq!(started, vec![late.invocation.clone()]);
        assert_eq!(
            runner.endings(),
            vec![
                (late.invocation.clone(), Ending::Completed),
                (barred.invocation.clone(), Ending::CancelledBeforeStart),
            ]
        );
    }

    #[test]
    fn the_scaffold_runner_records_the_policy_and_image_each_invocation_ran_under() {
        let host = RecordingRunner::new();
        host.run_blocking(&gate(0)).expect("runs");
        let recorded = host.ran();
        assert_eq!(recorded.len(), 1);
        for ran in &recorded {
            assert_eq!(ran.policy, crate::runner::policy::host_policy());
            assert_eq!(ran.image_id, None, "a host boundary has no image");
        }

        let declared = RunnerPolicy {
            kind: RunnerKind::Container,
            policy: RunnerContract::ContainerV1,
            image: Some(ImageIdentity {
                reference: "upstroke/agents:2026-09".to_owned(),
                id: "sha256:0f0e0d0c".to_owned(),
                digest: None,
            }),
            credential_volumes: None,
            mounts: Vec::new(),
        };
        let container = RecordingRunner::new().declaring(declared.clone());
        container.run_blocking(&gate(1)).expect("runs");
        let recorded = container.ran();
        assert_eq!(recorded.len(), 1);
        for ran in &recorded {
            assert_eq!(ran.policy, declared);
            assert_eq!(ran.image_id.as_deref(), Some("sha256:0f0e0d0c"));
            assert_eq!(ran.request.invocation, gate(1).invocation);
        }
    }

    #[test]
    fn the_scaffold_runner_fails_a_shell_or_agent_probe_on_demand() {
        let runner = RecordingRunner::new();
        runner.fail_probe(
            ProbeTarget::Shell,
            ProbeFailure::Exit {
                code: 127,
                stderr: "sh: not found".to_owned(),
            },
        );
        let refused = crate::runner::host::run_shell_probe(
            &runner,
            ShellKind::native(),
            std::env::temp_dir(),
            InvocationId::probe(ProbeTarget::Shell, 0).expect("a probe identity"),
        )
        .expect_err("the shell probe fails when told to");
        assert!(refused.to_string().contains("127"), "{refused}");
        crate::runner::host::run_shell_probe(
            &runner,
            ShellKind::native(),
            std::env::temp_dir(),
            InvocationId::probe(ProbeTarget::Shell, 1).expect("a probe identity"),
        )
        .expect("a failure is used once; the next shell probe passes");

        let agent = AgentId::new(crate::agent::claude::ADAPTER_ID);
        runner.fail_probe(
            ProbeTarget::Agent(agent.clone()),
            ProbeFailure::NeverStarted,
        );
        let probe = crate::agent::probe_request(
            crate::agent::claude::ADAPTER_ID,
            ShellKind::native().spec("exit 0"),
            0,
            Duration::from_secs(5),
        )
        .expect("a probe request");
        let error = runner
            .run_blocking(&probe)
            .expect_err("the agent probe fails when told to");
        assert_eq!(error.fate, ProcessFate::NeverStarted);
        assert!(!error.is_cancelled());
        assert_eq!(
            runner.ran().len(),
            3,
            "failed probes are recorded like any request"
        );
    }
}

const FIVE_HOUR_LIMIT: &str = "You've hit your 5-hour limit · resets 5:30am (UTC)";
const WEEKLY_LIMIT: &str = "You've hit your weekly limit · resets Nov 14, 5pm (UTC)";

struct RunClock;

impl TimeSource for RunClock {
    fn now_rfc3339(&self) -> String {
        "2026-11-11T03:00:00Z".to_owned()
    }
}

fn on_claude_max(
    tag: &str,
    tasks: &[crate::engine::topology::scaffold::WideTask],
    limited: &[(TaskKey, GenerationId, &'static str)],
    failing_gates: &[(u32, u32)],
) -> crate::engine::topology::scaffold::Wide {
    use crate::engine::topology::scaffold::{Wide, WidePlans};

    Wide::started_with(
        tag,
        tasks,
        1,
        WidePlans {
            pool: Some("claude-max".to_owned()),
            ..WidePlans::default()
        },
        limited_runner(tasks, limited, failing_gates),
    )
}

fn limited_runner(
    tasks: &[crate::engine::topology::scaffold::WideTask],
    limited: &[(TaskKey, GenerationId, &'static str)],
    failing_gates: &[(u32, u32)],
) -> crate::engine::topology::scaffold::RecordingRunner {
    use crate::engine::topology::scaffold::{RecordingRunner, exited, wide_responder};
    use crate::runner::InvocationId;
    use crate::runner::invocation::AttemptRole;

    let otherwise = wide_responder(tasks, failing_gates);
    let limited = limited.to_vec();
    RecordingRunner::new().answering(Box::new(move |request| {
        if let InvocationId::Attempt {
            key,
            generation,
            role: AttemptRole::Worker,
            ..
        } = &request.invocation
        {
            let limit = limited
                .iter()
                .find(|(on, of, _)| on == key && of == generation);
            if let Some((_, _, limit)) = limit {
                return Ok(crate::agent::ProcessOutput {
                    stderr: (*limit).to_owned(),
                    ..exited(1, String::new())
                });
            }
        }
        otherwise(request)
    }))
}

fn step_answered_by(
    wide: &mut crate::engine::topology::scaffold::Wide,
    adapters: crate::engine::topology::scaffold::ScaffoldAdapters,
    hooks: &mut dyn TopologyHooks,
) -> Progress {
    wide.env.adapters = std::sync::Arc::new(adapters);
    let seams = RunSeams {
        clock: &RunClock,
        ..wide.env.seams()
    };
    wide.run.step(&seams, hooks).expect("a step")
}

fn rate_limited_step_past_any_wait(
    wide: &mut crate::engine::topology::scaffold::Wide,
    hooks: &mut dyn TopologyHooks,
) -> Progress {
    use crate::engine::topology::scaffold::ScaffoldAdapters;

    for _ in 0..64 {
        let progress = step_answered_by(wide, ScaffoldAdapters::rate_limiting(), hooks);
        if !matches!(progress, Progress::Waiting { .. }) {
            return progress;
        }
    }
    panic!("the run never came back from its wait toward the reset");
}

fn pools_exhausted(
    wide: &crate::engine::topology::scaffold::Wide,
) -> Vec<(String, Option<String>)> {
    wide.env
        .durable_events()
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::PoolExhausted { data } => Some((data.pool, data.reset_at)),
            _ => None,
        })
        .collect()
}

fn failures_of(
    wide: &crate::engine::topology::scaffold::Wide,
    key: TaskKey,
) -> Vec<Option<crate::ladder::FailureKind>> {
    wide.env
        .durable_events()
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } if data.key == key => {
                Some(data.record.failure.map(|failure| failure.kind))
            }
            _ => None,
        })
        .collect()
}

fn signal(reset_at: &str) -> (String, Option<String>) {
    ("claude-max".to_owned(), Some(reset_at.to_owned()))
}

fn durable_on_claude_max(
    tag: &str,
    tasks: &[crate::engine::topology::scaffold::WideTask],
    limited: &[(TaskKey, GenerationId, &'static str)],
) -> crate::engine::topology::scaffold::Wide {
    use crate::engine::topology::scaffold::{Wide, WidePlans};

    Wide::durable(
        tag,
        tasks,
        1,
        WidePlans {
            pool: Some("claude-max".to_owned()),
            ..WidePlans::default()
        },
        limited_runner(tasks, limited, &[]),
    )
}

fn resumed_limiting(
    wide: crate::engine::topology::scaffold::Wide,
    tasks: &[crate::engine::topology::scaffold::WideTask],
    limited: &[(TaskKey, GenerationId, &'static str)],
) -> crate::engine::topology::scaffold::Wide {
    let (_, resumed) = wide
        .resume(
            "inc-2",
            limited_runner(tasks, limited, &[]),
            Ceiling::unlimited(),
        )
        .expect("the next process resumes the run");
    resumed
}

struct CutAfterPoolExhausted {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    harness: std::sync::Arc<std::sync::Mutex<crate::topology::effects::HookHarness>>,
}

impl TopologyHooks for CutAfterPoolExhausted {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        if matches!(
            events.last().map(|event| &event.body),
            Some(TopologyEventBody::PoolExhausted { .. })
        ) {
            self.harness
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .arm(
                    crate::topology::effects::EffectSiteId::Event(
                        crate::topology::effects::EventSite::Append,
                    ),
                    crate::topology::effects::SubEffectPoint::Written,
                    crate::topology::effects::InjectionMode::ErrorReturn,
                )
                .expect("the Event append supports an error return while it writes");
        }
    }
}

#[derive(Default)]
struct RecordingSleeper(std::cell::RefCell<Vec<std::time::Duration>>);

impl RecordingSleeper {
    fn slept(&self) -> Vec<std::time::Duration> {
        self.0.borrow().clone()
    }
}

impl Sleeper for RecordingSleeper {
    fn sleep(&self, duration: std::time::Duration) {
        self.0.borrow_mut().push(duration);
    }
}

fn defer_waits(wide: &crate::engine::topology::scaffold::Wide) -> Vec<(u64, u32)> {
    wide.env
        .durable_events()
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::DeferWaitElapsed { data } => Some((data.waited_ms, data.round)),
            _ => None,
        })
        .collect()
}

#[derive(Debug)]
struct Stepped {
    progress: Progress,
    defer_waits: Vec<(u64, u32)>,
    slices: usize,
}

fn stepped_until_waited(
    wide: &mut crate::engine::topology::scaffold::Wide,
    clock: &dyn TimeSource,
    sleeper: &RecordingSleeper,
    answers: Option<&dyn crate::interaction::AnswerSource>,
    hooks: &mut dyn TopologyHooks,
) -> Vec<Stepped> {
    let mut steps: Vec<Stepped> = Vec::new();
    while !matches!(
        steps.last(),
        Some(Stepped {
            progress: Progress::Waited { .. },
            ..
        })
    ) {
        assert!(
            steps.len() < 64,
            "the run never came back from its back-off: {steps:?}"
        );
        let defaults = wide.env.seams();
        let seams = RunSeams {
            clock,
            sleeper,
            answers: answers.unwrap_or(defaults.answers),
            ..defaults
        };
        let progress = wide.run.step(&seams, hooks).expect("a step");
        steps.push(Stepped {
            progress,
            defer_waits: defer_waits(wide),
            slices: sleeper.slept().len(),
        });
    }
    steps
}

fn deferred_on_claude_max(
    tag: &str,
    tasks: &[crate::engine::topology::scaffold::WideTask],
    limit: &'static str,
) -> crate::engine::topology::scaffold::Wide {
    use crate::engine::topology::scaffold::ScaffoldAdapters;

    let mut wide = on_claude_max(tag, tasks, &[(TaskKey(0), GenerationId(0), limit)], &[]);
    let mut hooks = wide.env.hooks();
    let settled = step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks);
    assert!(
        matches!(
            settled,
            Progress::Settled {
                key: TaskKey(0),
                accepted: false,
                ..
            }
        ),
        "{tag}: {settled:?}"
    );
    assert_eq!(
        wide.run.fold().task(TaskKey(0)).map(|task| task.state),
        Some(crate::topology::fold::TaskState::Deferred),
        "{tag}: the rate limit defers the task"
    );
    wide
}

fn assert_backs_off_as_before(tag: &str, steps: &[Stepped], sleeper: &RecordingSleeper) {
    assert_eq!(
        sleeper.slept(),
        [std::time::Duration::from_secs(60)],
        "{tag}: one minute, the first round of the doubling backoff"
    );
    let [step] = steps else {
        panic!("{tag}: one step, which waited: {steps:?}");
    };
    assert_eq!(
        step.progress,
        Progress::Waited {
            waited_ms: 60_000,
            round: 1
        },
        "{tag}"
    );
    assert_eq!(step.defer_waits, [(60_000, 1)], "{tag}");
}

const UNREAD_LIMIT: &str = "429 Too Many Requests";

struct AfterTheReset;

impl TimeSource for AfterTheReset {
    fn now_rfc3339(&self) -> String {
        "2026-11-11T06:00:00Z".to_owned()
    }
}

struct OnMarchThird;

impl TimeSource for OnMarchThird {
    fn now_rfc3339(&self) -> String {
        "2026-03-03T00:00:00Z".to_owned()
    }
}

struct AnsweredAfterSlices<'a> {
    sleeper: &'a RecordingSleeper,
    slices: usize,
    answer: Answer,
}

impl crate::interaction::AnswerSource for AnsweredAfterSlices<'_> {
    fn id(&self) -> &'static str {
        "after-slices"
    }

    fn resolve(&self, question: &Question) -> Result<Answer, UpstrokeError> {
        self.poll(question)
    }

    fn poll(&self, _question: &Question) -> Result<Answer, UpstrokeError> {
        Ok(if self.sleeper.slept().len() >= self.slices {
            self.answer.clone()
        } else {
            Answer::Unanswered
        })
    }
}

struct WaitingLines(std::sync::Mutex<Vec<String>>);

impl WaitingLines {
    fn lines(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Notifier for WaitingLines {
    fn id(&self) -> &'static str {
        "waiting-lines"
    }

    fn ask(&self, _question: &Question) -> Result<(), UpstrokeError> {
        Ok(())
    }

    fn waiting(&self, line: &str) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(line.to_owned());
    }
}

static WAITING_LINES: WaitingLines = WaitingLines(std::sync::Mutex::new(Vec::new()));

struct MovingClock<'a>(&'a RecordingSleeper);

impl TimeSource for MovingClock<'_> {
    fn now_rfc3339(&self) -> String {
        let from = unix_seconds_of(&RunClock.now_rfc3339()).expect("`RunClock` reads as UTC");
        let slept: std::time::Duration = self.0.slept().iter().sum();
        crate::util::rfc3339_utc(from + slept.as_secs())
    }
}

fn on_two_claude_max_pools(
    tag: &str,
    tasks: &[crate::engine::topology::scaffold::WideTask],
    limited: &[(TaskKey, GenerationId, &'static str)],
    failing_gates: &[(u32, u32)],
) -> crate::engine::topology::scaffold::Wide {
    use crate::engine::topology::scaffold::{AGENT, Wide, WidePlans};

    Wide::started_with(
        tag,
        tasks,
        1,
        WidePlans {
            pools: vec![
                (AGENT, Some("claude-max".to_owned())),
                (AGENT, Some("claude-max-2".to_owned())),
            ],
            ..WidePlans::default()
        },
        limited_runner(tasks, limited, failing_gates),
    )
}

fn served_steps_until_settled(
    wide: &mut crate::engine::topology::scaffold::Wide,
    key: TaskKey,
    hooks: &mut dyn TopologyHooks,
) -> Vec<Progress> {
    use crate::engine::topology::scaffold::ScaffoldAdapters;

    let mut steps = Vec::new();
    while steps.len() < 64 {
        let progress = step_answered_by(wide, ScaffoldAdapters::new(), hooks);
        let settled = matches!(&progress, Progress::Settled { key: of, .. } if *of == key);
        steps.push(progress);
        if settled {
            return steps;
        }
    }
    panic!("task {key} settled no attempt in 64 steps: {steps:?}");
}

fn attempts_started(
    wide: &crate::engine::topology::scaffold::Wide,
    key: TaskKey,
) -> Vec<crate::topology::events::AttemptStarted4> {
    wide.env
        .durable_events()
        .into_iter()
        .filter_map(|event| match event.body {
            TopologyEventBody::AttemptStarted { data } if data.key == key => Some(data),
            _ => None,
        })
        .collect()
}

fn limited_once_on_two_pools(
    tag: &str,
    failing_gates: &[(u32, u32)],
) -> crate::engine::topology::scaffold::Wide {
    use crate::engine::topology::scaffold::{ScaffoldAdapters, WideTask};

    let mut wide = on_two_claude_max_pools(
        tag,
        &[WideTask::independent("alpha")],
        &[(TaskKey(0), GenerationId(0), FIVE_HOUR_LIMIT)],
        failing_gates,
    );
    let mut hooks = wide.env.hooks();
    let limited = step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks);
    assert!(
        matches!(
            limited,
            Progress::Settled {
                key: TaskKey(0),
                accepted: false,
                ..
            }
        ),
        "{tag}: generation 0 is rate limited: {limited:?}"
    );
    assert_eq!(
        pools_exhausted(&wide),
        [signal("2026-11-11T05:30:00Z")],
        "{tag}: the limit is signalled on `claude-max`, the first pool of the agent"
    );
    wide
}

fn last_settlement(
    wide: &crate::engine::topology::scaffold::Wide,
    key: TaskKey,
) -> Option<AttemptSettlement> {
    wide.env
        .durable_events()
        .into_iter()
        .rev()
        .find_map(|event| match event.body {
            TopologyEventBody::AttemptFinished { data } if data.key == key => Some(data.settlement),
            _ => None,
        })
}

fn deferral_of(wide: &crate::engine::topology::scaffold::Wide, key: TaskKey) -> (TaskState, u32) {
    let task = wide.run.fold().task(key).expect("the task is in the fold");
    (task.state, task.defers)
}

const LIMIT_RESET_A_MINUTE_AGO: &str = "You've hit your 5-hour limit · resets 2:59am (UTC)";

const SEVEN_AM_LIMIT: &str = "You've hit your 5-hour limit · resets 7am (UTC)";

struct SleptClock<'a>(&'a RecordingSleeper);

impl TimeSource for SleptClock<'_> {
    fn now_rfc3339(&self) -> String {
        let slept: u64 = self
            .0
            .slept()
            .iter()
            .map(std::time::Duration::as_secs)
            .sum();
        let at = 3 * 3_600 + slept;
        format!(
            "2026-11-11T{:02}:{:02}:{:02}Z",
            at / 3_600,
            at / 60 % 60,
            at % 60
        )
    }
}

fn on_primary_and_spare(
    tag: &str,
    limited: &[(TaskKey, GenerationId, &'static str)],
    durable: bool,
) -> crate::engine::topology::scaffold::Wide {
    use crate::engine::topology::scaffold::{AGENT, Wide, WidePlans, WideTask};

    let tasks = [WideTask::independent("alpha")];
    let plans = WidePlans {
        pools: vec![
            (AGENT, Some("primary".to_owned())),
            (AGENT, Some("spare".to_owned())),
        ],
        ..WidePlans::default()
    };
    let runner = limited_runner(&tasks, limited, &[]);
    if durable {
        Wide::durable(tag, &tasks, 1, plans, runner)
    } else {
        Wide::started_with(tag, &tasks, 1, plans, runner)
    }
}

fn stepped_on_a_clock_that_sleeps(
    wide: &mut crate::engine::topology::scaffold::Wide,
    limits: usize,
    sleeper: &RecordingSleeper,
    hooks: &mut dyn TopologyHooks,
    done: impl Fn(&crate::engine::topology::scaffold::Wide, &Progress) -> bool,
) -> Vec<Progress> {
    use crate::engine::topology::scaffold::ScaffoldAdapters;

    let clock = SleptClock(sleeper);
    let mut steps = Vec::new();
    loop {
        assert!(steps.len() < 64, "the run never got there: {steps:?}");
        let adapters = if attempts_started(wide, TaskKey(0)).len() < limits {
            ScaffoldAdapters::rate_limiting()
        } else {
            ScaffoldAdapters::new()
        };
        wide.env.adapters = std::sync::Arc::new(adapters);
        let seams = RunSeams {
            clock: &clock,
            sleeper,
            ..wide.env.seams()
        };
        let progress = wide.run.step(&seams, hooks).expect("a step");
        let finished = done(wide, &progress);
        steps.push(progress);
        if finished {
            return steps;
        }
    }
}

fn accepted(_: &crate::engine::topology::scaffold::Wide, progress: &Progress) -> bool {
    matches!(progress, Progress::Settled { accepted: true, .. })
}

fn pools_of_attempts(wide: &crate::engine::topology::scaffold::Wide) -> Vec<Option<String>> {
    attempts_started(wide, TaskKey(0))
        .into_iter()
        .map(|attempt| attempt.pool)
        .collect()
}

const LIMIT_RESET_AT_THREE_OH_ONE: &str = "You've hit your 5-hour limit · resets 3:01am (UTC)";

const MIRRORED: [(TaskKey, GenerationId, &str); 3] = [
    (TaskKey(0), GenerationId(0), LIMIT_RESET_AT_THREE_OH_ONE),
    (TaskKey(0), GenerationId(1), FIVE_HOUR_LIMIT),
    (TaskKey(0), GenerationId(2), UNREAD_LIMIT),
];

const NAMING_THREE_OH_ONE_AGAIN: [(TaskKey, GenerationId, &str); 3] = [
    (TaskKey(0), GenerationId(0), LIMIT_RESET_AT_THREE_OH_ONE),
    (TaskKey(0), GenerationId(1), FIVE_HOUR_LIMIT),
    (TaskKey(0), GenerationId(2), LIMIT_RESET_AT_THREE_OH_ONE),
];

struct ResumedAt(&'static str);

impl TimeSource for ResumedAt {
    fn now_rfc3339(&self) -> String {
        self.0.to_owned()
    }
}

fn refused_again_on_resume(tag: &str, at: &'static str) -> crate::engine::topology::scaffold::Wide {
    use crate::engine::topology::scaffold::{ScaffoldAdapters, WideTask};

    let mut wide = on_primary_and_spare(tag, &NAMING_THREE_OH_ONE_AGAIN, true);
    let mut hooks = wide.env.hooks();
    for _ in 0..2 {
        step_answered_by(&mut wide, ScaffoldAdapters::rate_limiting(), &mut hooks);
    }
    assert_eq!(
        deferral_of(&wide, TaskKey(0)),
        (TaskState::Deferred, 1),
        "{tag}: at 03:00 `primary` refuses naming 03:01 and `spare` naming 05:30, so the task is \
         deferred"
    );

    let (_, mut resumed) = wide
        .resume(
            "inc-2",
            limited_runner(
                &[WideTask::independent("alpha")],
                &NAMING_THREE_OH_ONE_AGAIN,
                &[],
            ),
            Ceiling::unlimited(),
        )
        .expect("the next process resumes the run");
    resumed.env.adapters = std::sync::Arc::new(ScaffoldAdapters::rate_limiting());
    let mut hooks = resumed.env.hooks();
    let clock = ResumedAt(at);
    let refused = {
        let seams = RunSeams {
            clock: &clock,
            ..resumed.env.seams()
        };
        resumed.run.step(&seams, &mut hooks).expect("a step")
    };
    assert!(
        matches!(
            refused,
            Progress::Settled {
                key: TaskKey(0),
                accepted: false,
                ..
            }
        ),
        "{tag}: the resume wakes the task, and generation 2 is refused: {refused:?}"
    );
    assert_eq!(
        pools_of_attempts(&resumed).last().cloned(),
        Some(Some("primary".to_owned())),
        "{tag}: generation 2 binds `primary`, first in file order"
    );
    assert_eq!(
        pools_exhausted(&resumed),
        [
            (
                "primary".to_owned(),
                Some("2026-11-11T03:01:00Z".to_owned())
            ),
            ("spare".to_owned(), Some("2026-11-11T05:30:00Z".to_owned())),
        ],
        "{tag}: the refusal names 03:01 again, so it writes no new `pool_exhausted`"
    );
    assert_eq!(
        deferral_of(&resumed, TaskKey(0)).0,
        TaskState::Deferred,
        "{tag}: both pools are held, so the refusal defers the task again"
    );
    resumed
}

fn escalated_log(interrupted_first: bool) -> (TopologyFold, Vec<TopologyEvent>) {
    use crate::engine::topology::settle::tests::{
        ALEPH, apply, attempt_started, dispatch, ev, finished, settle_into, started,
    };
    use crate::topology::events::{AttemptInterrupted4, LeaseDisposition};

    let mut fold = started();
    let mut events = Vec::new();
    let mut generation = 0;
    if interrupted_first {
        for event in [
            dispatch(ALEPH, 0),
            attempt_started(&fold, ALEPH, 0, 1),
            ev(TopologyEventBody::AttemptInterrupted {
                data: AttemptInterrupted4 {
                    key: ALEPH,
                    generation: GenerationId(0),
                    attempt: AttemptNumber(1),
                    lease: LeaseDisposition::PredictedReleased,
                    detail: "the coordinator that started this attempt did not survive it"
                        .to_owned(),
                },
            }),
        ] {
            apply(&mut fold, &event);
            events.push(event);
        }
        generation = 1;
    }
    let dispatched = dispatch(ALEPH, generation);
    apply(&mut fold, &dispatched);
    events.push(dispatched);
    let start = attempt_started(&fold, ALEPH, generation, 1);
    apply(&mut fold, &start);
    events.push(start);
    let settled = settle_into(
        &mut fold,
        &finished(ALEPH, generation, 1, crate::ladder::Next::Escalate),
    );
    events.push(ev(TopologyEventBody::AttemptFinished {
        data: Box::new(settled),
    }));
    (fold, events)
}

#[cfg(test)]
mod driver;
#[cfg(test)]
mod failover;
#[cfg(test)]
mod resets;
