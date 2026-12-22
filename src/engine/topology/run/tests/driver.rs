use super::*;

#[test]
fn every_branch_states_what_this_build_does_with_it() {
    let refused: Vec<&str> = LoopBranch::ALL
        .iter()
        .filter(|branch| branch.disposition() == Disposition::RefusedByCheckpoint)
        .map(|branch| branch.label())
        .collect();
    assert!(
        refused.is_empty(),
        "no branch of the loop is refused by this build: run-end closure, which PR7 through \
         PR9 refused at the checkpoint, is performed since PR10, so `checkpoint_refusals` \
         names no terminal this build does not implement. A branch here is a build refusing \
         something the packet did not let it refuse: {refused:?}"
    );

    let owed: Vec<&str> = LoopBranch::ALL
        .iter()
        .filter(|branch| branch.disposition() == Disposition::NotYetImplemented)
        .map(|branch| branch.label())
        .collect();
    assert!(
        owed.is_empty(),
        "the branches this build has not written. Every one of them is carried \
         in the type so that no instrument here has to notice its absence. \
         `defer backoff` left this list when `TopologyRun::step` grew its arm, \
         which is the shape every entry here is expected to leave by. It is \
         empty now: {owed:?}"
    );

    let elsewhere: Vec<&str> = LoopBranch::ALL
        .iter()
        .filter(|branch| matches!(branch.disposition(), Disposition::NotThisSlice { .. }))
        .map(|branch| branch.label())
        .collect();
    assert!(
        elsewhere.is_empty(),
        "every branch of the loop is this build's: `ingest answers` was PR9's by \
         `pr_sequence[10]` (`T-ANSWER`, `AwaitingInput -> Pending via validated answer`) and \
         PR9 performs it before every selection. A branch here left this build's scope \
         without saying which slice took it: {elsewhere:?}"
    );

    assert_eq!(
        LoopBranch::ReadyDispatch.disposition(),
        Disposition::Performed,
        "`loop` states this branch as four clauses and this build performs \
         three; the type says which three"
    );
}

#[test]
fn every_step_belongs_to_one_branch_or_to_none_for_a_reason() {
    let cases: Vec<(Step, Option<LoopBranch>)> = vec![
        (Step::Poisoned, None),
        (
            Step::Retry {
                key: TaskKey(0),
                generation: GenerationId(0),
                attempt: AttemptNumber(1),
            },
            Some(LoopBranch::ReadyRetry),
        ),
        (
            Step::Dispatch {
                key: TaskKey(0),
                generation: GenerationId(0),
                continuing: false,
            },
            Some(LoopBranch::ReadyDispatch),
        ),
        (
            Step::RepairDispatch {
                key: TaskKey(2),
                generation: GenerationId(0),
                continuing: true,
            },
            Some(LoopBranch::ReadyDispatch),
        ),
        (Step::Backoff, Some(LoopBranch::DeferBackoff)),
        (
            Step::HardBlock {
                questions: Vec::new(),
            },
            Some(LoopBranch::HardBlock),
        ),
        (
            Step::Closure(DerivedOutcome::NotEnding),
            Some(LoopBranch::Closure),
        ),
    ];
    for (step, expected) in cases {
        assert_eq!(
            LoopBranch::of(&step),
            expected,
            "`{step:?}` maps to the wrong branch"
        );
    }
}

#[test]
fn a_refusal_names_the_branch_and_says_whether_anything_happened() {
    let untouched = LoopBranch::HardBlock.unimplemented().to_string();
    assert!(
        untouched.contains("hard block"),
        "the refusal names the branch: {untouched}"
    );
    assert!(
        untouched.contains("no effect was performed")
            && untouched.contains("no event was appended"),
        "and says the run is untouched: {untouched}"
    );

    assert!(
        LoopBranch::ALL
            .iter()
            .all(|branch| !matches!(branch.disposition(), Disposition::PartlyImplemented { .. })),
        "a branch is partly built again — assert its `performed ... does not ...` \
         message here, because an operator reading `not implemented` would look \
         for a run that had not started"
    );

    for branch in LoopBranch::ALL {
        let refusal = branch.unimplemented().to_string();
        assert!(
            refusal.contains(branch.label()),
            "`{}`'s refusal does not name it: {refusal}",
            branch.label()
        );
    }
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

#[test]
fn the_blanked_region_count_falls_to_zero_when_nothing_was_removable() {
    let panic_message = |result: Result<(), Box<dyn std::any::Any + Send>>| -> String {
        let payload = result.expect_err("expected assert_blanked_region to panic");
        if let Some(msg) = payload.downcast_ref::<&str>() {
            (*msg).to_owned()
        } else if let Some(msg) = payload.downcast_ref::<String>() {
            msg.clone()
        } else {
            String::new()
        }
    };

    for (label, fixture) in [
        (
            "line comment",
            "// a line comment\nfn go() -> usize { 1 }\n",
        ),
        (
            "block comment",
            "/* a block comment */\nfn go() -> usize { 1 }\n",
        ),
        (
            "string literal",
            "fn go() -> &'static str { \"a string literal\" }\n",
        ),
        (
            "cfg(test) item",
            "fn go() -> usize { 1 }\n#[cfg(test)]\nmod fixture { fn one() -> usize { 1 } }\n",
        ),
    ] {
        let region = crate::effects::production_code(fixture);
        assert_eq!(
            region.len(),
            fixture.len(),
            "{label}: the region function is length-preserving by contract"
        );
        assert!(
            blanked_bytes(fixture, &region) > 0,
            "{label}: removable text was left standing: {region:?}"
        );
    }

    const NOTHING_REMOVABLE: &str = "fn go() -> usize {\n\
                                     1 + 1\n\
                                     }\n";
    let nothing = crate::effects::production_code(NOTHING_REMOVABLE);
    assert_eq!(
        blanked_bytes(NOTHING_REMOVABLE, &nothing),
        0,
        "a source with nothing removable in it must count zero, or the guard the censuses \
         open with is true of every input and proves nothing: {nothing:?}"
    );
    assert!(
        nothing.len() * 10 > NOTHING_REMOVABLE.len(),
        "the old length ratio is satisfied by a region that blanked nothing, which is \
         why it could not stand in for a blanked-region count"
    );

    let msg = panic_message(std::panic::catch_unwind(|| {
        assert_blanked_region("nothing.rs", NOTHING_REMOVABLE, &nothing, 10);
    }));
    assert!(
        msg.contains("nothing was blanked"),
        "zero-blanked control must trip the blanked > 0 check, got: {msg}"
    );

    const ALL_COMMENT: &str = "// only a comment\n";
    let all_comment = crate::effects::production_code(ALL_COMMENT);
    let msg = panic_message(std::panic::catch_unwind(|| {
        assert_blanked_region("all_comment.rs", ALL_COMMENT, &all_comment, 10);
    }));
    assert!(
        msg.contains("survived blanking"),
        "all-comment control must trip the retained-floor check, got: {msg}"
    );

    const MOSTLY_COMMENT: &str = "// a long comment padding out the file\nfn f(){}\n";
    let mostly_comment = crate::effects::production_code(MOSTLY_COMMENT);
    let msg = panic_message(std::panic::catch_unwind(|| {
        assert_blanked_region("mostly_comment.rs", MOSTLY_COMMENT, &mostly_comment, 2);
    }));
    assert!(
        msg.contains("survived blanking"),
        "partial-retained control must trip the proportional floor check, got: {msg}"
    );

    const WITH_COMMENT: &str = "// c\nfn go() -> usize { 1 }\n";
    let mut longer = crate::effects::production_code(WITH_COMMENT);
    longer.push(' ');
    let msg = panic_message(std::panic::catch_unwind(|| {
        assert_blanked_region("longer.rs", WITH_COMMENT, &longer, 10);
    }));
    assert!(
        msg.contains("did not blank in place"),
        "mismatched-length control must trip the length check, got: {msg}"
    );
}

fn unpropagated_driver_appends(files: &[(&str, &str)]) -> (usize, Vec<String>) {
    let needle = "self.emit(";
    let mut sites = 0;
    let mut unpropagated = Vec::new();
    for &(file, code) in files {
        for (at, _) in code.match_indices(needle) {
            sites += 1;
            let mut depth = 0_i32;
            let mut end = None;
            for (offset, ch) in code[at + needle.len() - 1..].char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(at + needle.len() - 1 + offset + 1);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(end) = end else {
                unpropagated.push(format!("{file}: unbalanced call at byte {at}"));
                continue;
            };
            if !code[end..].trim_start().starts_with('?') {
                let line = code[..at].matches('\n').count() + 1;
                unpropagated.push(format!("{file}: line {line} (of the blanked region)"));
            }
        }
    }
    (sites, unpropagated)
}

fn selector_and_checkpoint_calls(files: &[(&str, &str)]) -> (usize, usize) {
    let count = |needle: &str| -> usize {
        files
            .iter()
            .map(|&(_, code)| {
                code.match_indices(needle)
                    .filter(|(at, _)| !code[..*at].trim_end().ends_with("fn"))
                    .count()
            })
            .sum()
    };
    (count("select("), count("checkpoint("))
}

#[test]
fn every_driver_append_propagates_its_error() {
    let walked = run_production_sources();
    let combined_source: String = walked
        .iter()
        .map(|(_, source, _)| source.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let combined_code: String = walked
        .iter()
        .map(|(_, _, code)| code.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert_blanked_region("engine/topology/run", &combined_source, &combined_code, 10);

    let pairs: Vec<(&str, &str)> = walked
        .iter()
        .map(|(file, _, code)| (file.as_str(), code.as_str()))
        .collect();
    let (sites, unpropagated) = unpropagated_driver_appends(&pairs);

    assert!(
        sites >= 4,
        "only {sites} append sites found, so a green result here would prove nothing"
    );
    assert!(
        unpropagated.is_empty(),
        "these driver appends do not propagate their error, so the append-error \
         protocol never runs for them: {unpropagated:?}"
    );
}

#[test]
fn the_loop_selects_through_one_function() {
    let walked = run_production_sources();
    let combined_source: String = walked
        .iter()
        .map(|(_, source, _)| source.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let combined_code: String = walked
        .iter()
        .map(|(_, _, code)| code.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert_blanked_region("engine/topology/run", &combined_source, &combined_code, 10);

    let pairs: Vec<(&str, &str)> = walked
        .iter()
        .map(|(file, _, code)| (file.as_str(), code.as_str()))
        .collect();
    let (selects, checkpoints) = selector_and_checkpoint_calls(&pairs);

    assert_eq!(
        selects, 1,
        "the driver reaches its branch order through {selects} calls to `select`. Zero \
         means a second selector was written and this one bypassed — the branch \
         order the packet specifies is then not the order the run takes, and \
         `select`'s own tests still pass"
    );
    assert_eq!(
        checkpoints, 1,
        "`checkpoint` refuses the terminals this build does not implement. One \
         selector guarded by one checkpoint is the pair; a selected step that \
         reached the loop unguarded is `INV-07`'s failure"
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

#[test]
fn run_production_sources_covers_all_production_submodules_and_catches_submodule_bypasses() {
    let walked = run_production_sources();
    let paths: Vec<&str> = walked.iter().map(|(path, _, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "src/engine/topology/run.rs",
            "src/engine/topology/run/attempts.rs",
            "src/engine/topology/run/emitter.rs",
            "src/engine/topology/run/helpers.rs",
            "src/engine/topology/run/integration.rs",
            "src/engine/topology/run/operator.rs",
            "src/engine/topology/run/questions.rs",
            "src/engine/topology/run/spend_and_backoff.rs",
            "src/engine/topology/run/types.rs",
            "src/engine/topology/run/verification.rs",
        ],
        "driver censuses must walk run.rs and every non-test child submodule, excluding test files"
    );

    let mut pairs: Vec<(&str, &str)> = walked
        .iter()
        .map(|(file, _, code)| (file.as_str(), code.as_str()))
        .collect();
    pairs.push((
        "src/engine/topology/run/planted.rs",
        "fn bypass() { let _ = self.emit(body, seams, hooks); let _ = select(&fold); }",
    ));
    let (_, unpropagated) = unpropagated_driver_appends(&pairs);
    assert_eq!(
        unpropagated.len(),
        1,
        "an unpropagated self.emit in a child submodule must be reported: {unpropagated:?}"
    );
    assert!(unpropagated[0].starts_with("src/engine/topology/run/planted.rs:"));

    let (selects, checkpoints) = selector_and_checkpoint_calls(&pairs);
    assert_eq!(
        (selects, checkpoints),
        (2, 1),
        "a stray select() in a child submodule must be counted"
    );

    let (mut run, coordinator) = driver_sources();
    run.push_str(
        "\nfn bypass() { settle_judged(&mut Stepping { run: self, seams, hooks: &mut NoTopologyHooks::new() }, manager, &job, &judged); }\n",
    );
    assert!(
        !transition_bypasses(&run, &coordinator).is_empty(),
        "a foreign transition call in a child submodule must be reported by transition_bypasses"
    );
}

#[test]
fn coordinator_production_sources_covers_all_production_submodules_and_catches_submodule_bypasses()
{
    let walked = coordinator_production_sources();
    let paths: Vec<&str> = walked.iter().map(|(path, _, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "src/engine/topology/coordinator.rs",
            "src/engine/topology/coordinator/gate.rs",
            "src/engine/topology/coordinator/lifecycle.rs",
            "src/engine/topology/coordinator/messages.rs",
            "src/engine/topology/coordinator/protocol.rs",
            "src/engine/topology/coordinator/runtime.rs",
            "src/engine/topology/coordinator/spawn.rs",
        ],
        "driver censuses must walk coordinator.rs and every non-test child submodule, excluding test files"
    );

    let (run, mut coordinator) = driver_sources();
    coordinator.push_str("\nfn bypass() { settle_judged(&mut cx, manager, &job, &judged); }\n");
    assert!(
        !transition_bypasses(&run, &coordinator).is_empty(),
        "a foreign transition call in a coordinator child submodule must be reported by transition_bypasses"
    );
}

#[test]
fn both_drivers_run_each_transition_through_the_one_generic_function() {
    let (run, coordinator) = driver_sources();
    for (file, code, anchors) in [
        (
            "run.rs",
            &run,
            &["pub fn step(", "fn emit_undischarged("][..],
        ),
        (
            "coordinator.rs",
            &coordinator,
            &[
                "fn idle(&mut self)",
                "fn finish(&mut self)",
                "fn registry_pause(",
            ][..],
        ),
    ] {
        for anchor in anchors {
            assert!(
                code.contains(anchor),
                "the census reads {file} without `{anchor}`, so its domain is not the drivers' \
                 production code"
            );
        }
    }
    let bypasses = transition_bypasses(&run, &coordinator);
    assert!(
        bypasses.is_empty(),
        "every call of every transition runs through the one generic function, by the width-1 \
         step's own `Stepping` or by the coordinator as itself:\n{}",
        bypasses.join("\n")
    );
}

#[test]
fn the_r_t_census_reports_one_call_that_bypasses_its_driver() {
    let (run, coordinator) = driver_sources();
    assert!(transition_bypasses(&run, &coordinator).is_empty());
    let retry_arm = "settle_judged(&mut self.stepping(seams, hooks), manager, &job, &judged)";
    assert_eq!(
        run.matches(retry_arm).count(),
        2,
        "the two width-1 settlements"
    );
    for foreign in [
        "settle_judged(&mut Stepping { run: self, seams, hooks: &mut super::seams::NoTopologyHooks::new() }, manager, &job, &judged)",
        "settle_judged(&mut self.stepping(seams, &mut super::seams::NoTopologyHooks::new()), manager, &job, &judged)",
    ] {
        let one = run.replacen(retry_arm, foreign, 1);
        let bypasses = transition_bypasses(&one, &coordinator);
        assert_eq!(
            bypasses.len(),
            1,
            "the census reports the one settlement run through a foreign operator: {bypasses:?}"
        );
    }
    let mut coordinator_bypass = coordinator.replacen(
        "super::run::settle_judged(self, manager, &job, &judged)",
        "super::run::settle_judged(&mut super::run::Stepping { run: self.run, seams: self.seams, hooks: self.hooks }, manager, &job, &judged)",
        1,
    );
    assert_ne!(
        coordinator_bypass, coordinator,
        "the coordinator's settlement is spelled as expected"
    );
    assert_eq!(transition_bypasses(&run, &coordinator_bypass).len(), 1);
    coordinator_bypass = coordinator.replacen(
        "super::run::close_run(self, seams, ",
        "self.run.close_run(",
        1,
    );
    assert_ne!(
        coordinator_bypass, coordinator,
        "the coordinator's closure is spelled as expected"
    );
    assert!(
        !transition_bypasses(&run, &coordinator_bypass).is_empty(),
        "a closure called as the run's own method is reported"
    );
}

#[test]
fn the_frozen_pool_table_is_read_through_one_seam() {
    const FILE: &str = "src/engine/assembly.rs";

    let source =
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FILE))
            .expect("a source file");
    let code = crate::effects::production_code(&source);
    assert_blanked_region(FILE, &source, &code, 2);

    use crate::effects::census_domain::{Call, production_calls};

    let calls = production_calls(&code, "pool_for", Call::Free);
    assert_eq!(
        calls, 1,
        "{FILE} resolves an agent's pool from the frozen table in {calls} places. One is \
         `AttemptPlans::pool_for`, which is the seam every caller is supposed to ask; a second is \
         a rule with two implementations, and `wrong_internal_assumption` is how this project \
         pays for those"
    );

    assert_eq!(
        production_calls(
            "use crate::capacity::pool_for;\nfn second() { pool_for(agent, pools); }\n",
            "pool_for",
            Call::Free,
        ),
        1,
        "the needle this census reads {FILE} with does not see a bare `pool_for(` behind a \
         `use`, which is how a second implementation is ordinarily written"
    );
    assert_eq!(
        production_calls(
            "fn asks() { self.pool_for(agent); }\n",
            "pool_for",
            Call::Free
        ),
        0,
        "the needle counts the seam's own callers, so every caller asking correctly would be \
         reported as a second implementation"
    );
}

#[test]
fn both_attempt_started_arms_take_their_pool_from_an_authority() {
    const SITES: &[(&str, &str)] = &[
        (
            "src/engine/topology/attempt.rs",
            "the dispatch arm: `plan.pool`, resolved by the assembler that owns the pool table",
        ),
        (
            "src/engine/topology/settle.rs",
            "the retry arm: `request.pool`, which the driver fills from the record of the retained \
             attempt whose session the retry resumes",
        ),
    ];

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
    let mut arms: Vec<(String, usize)> = Vec::new();
    for path in &all {
        if test_modules.contains(path) {
            continue;
        }
        let source = std::fs::read_to_string(path).expect("a source file");
        let found = attempt_started_constructions(&crate::effects::production_code(&source)).len();
        if found > 0 {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            arms.push((relative, found));
        }
    }
    arms.sort();
    assert_eq!(
        arms,
        SITES
            .iter()
            .map(|(file, _)| ((*file).to_owned(), 1))
            .collect::<Vec<_>>(),
        "production appends `attempt_started` from exactly these two arms, once each; an arm this \
         list does not name is an arm whose pool nothing checks"
    );

    let mut invented: Vec<String> = Vec::new();
    let mut checked = 0_usize;
    for (file, why) in SITES {
        let source = std::fs::read_to_string(root.join(file)).expect("a source file");
        let code = crate::effects::production_code(&source);
        for at in attempt_started_constructions(&code) {
            let rest = &code[at..];
            let body = &rest[..rest.find("})").unwrap_or(rest.len())];
            let pool = body
                .lines()
                .find_map(|line| line.trim().strip_prefix("pool:"))
                .unwrap_or_else(|| panic!("{file}'s `AttemptStarted4` has no `pool` field"));
            checked += 1;
            if pool.trim().starts_with("None") {
                invented.push(format!("{file} — {why}"));
            }
        }
    }

    assert_eq!(checked, SITES.len(), "a site stopped being found");
    assert!(
        invented.is_empty(),
        "these append `attempt_started` with a hard-coded `pool: None`, so the ledger and the \
         plan disagree about which pool the attempt drained: {invented:?}"
    );
    assert_eq!(
        attempt_started_constructions(
            "pub struct AttemptStarted4 {}\nfn a() { x(AttemptStarted4 { pool: None }) }\n\
             fn b() { y(AttemptStarted4 {\n pool: None }) }\n"
        )
        .len(),
        2,
        "every construction is counted, the second as well as the first, and the definition is not"
    );
}

#[test]
fn a_cancelled_verification_is_never_classified_as_an_outage() {
    use crate::engine::topology::attempt::JudgeError;
    use crate::engine::topology::integrate::Verified;
    use crate::error::ProcessFate;
    use crate::runner::RunnerError;
    use crate::topology::events::SequenceId;

    let invocation =
        crate::engine::topology::identity::SequenceIdentities::new(SequenceId(3)).gate(0, 0);
    let cancelled = RunnerError::cancelled(&invocation, ProcessFate::Gone);
    let error = super::verified(
        Err(JudgeError::Runner(cancelled)),
        Vec::new(),
        SequenceId(3),
    )
    .err()
    .expect("a cancelled verification is an error, not a verdict");
    assert!(
        matches!(
            error,
            crate::error::UpstrokeError::Runner {
                fate: ProcessFate::Gone,
                ..
            }
        ),
        "{error:?}"
    );

    let gone = RunnerError::gone(
        &invocation,
        crate::error::UpstrokeError::Refused {
            message: "the runtime lost the process".to_owned(),
        },
    );
    assert!(
        matches!(
            super::verified(Err(JudgeError::Runner(gone)), Vec::new(), SequenceId(3)),
            Ok(Verified::Unavailable { .. })
        ),
        "the control: a process the Runner lost, uncancelled, is still an outage"
    );
}

/// J2, `PR249-ANSWER-TEXT-NOT-CARRIED`: the brief takes a person's words from
/// `question_answered`, live and on replay alike. Words that name none of the question's options
/// become an instruction from a person, which is also the review's decision. A chosen option, a
/// spend approval, a decline, and an older record with no words add nothing.
#[test]
fn the_brief_takes_an_answers_words_from_the_log_live_and_on_replay() {
    use crate::topology::events::{QuestionAnswered4, QuestionRaised4};

    let words = "Use UNIQUE_ZEBRA_FORMAT_739 for the widget.";
    let ask = |id: &str, kind: QuestionKind| FrozenQuestion {
        id: QuestionId(id.to_owned()),
        key: TaskKey(0),
        kind,
        context: "a person is asked".to_owned(),
        options: crate::engine::coordinator::topology_question_options(kind),
    };
    let answered = |id: &str, answer: Answer4, text: Option<&str>| QuestionAnswered4 {
        key: TaskKey(0),
        question: QuestionId(id.to_owned()),
        answer,
        via: "event-log".to_owned(),
        text: text.map(str::to_owned),
    };
    let chosen = Answer4::Answered {
        option_index: 0,
        binding_override: None,
    };
    let declined = Answer4::Declined {
        decline_halts_run: false,
    };
    let options = crate::engine::coordinator::topology_question_options(QuestionKind::Clarify);
    let retry = &options[0];
    let cases = [
        (
            ask("q-words", QuestionKind::Clarify),
            answered("q-words", chosen.clone(), Some(words)),
        ),
        (
            ask("q-option", QuestionKind::Clarify),
            answered("q-option", chosen.clone(), Some(retry)),
        ),
        (
            ask("q-spend", QuestionKind::ApproveSpend),
            answered("q-spend", chosen.clone(), Some("spend it")),
        ),
        (
            ask("q-older", QuestionKind::Unblock),
            answered("q-older", chosen, None),
        ),
        (
            ask("q-declined", QuestionKind::Continue),
            answered("q-declined", declined, None),
        ),
    ];

    let mut live = Brief::new();
    let mut events = Vec::new();
    for (question, answer) in &cases {
        live.record_answer(question.kind, &question.options, answer);
        for body in [
            TopologyEventBody::QuestionRaised {
                data: QuestionRaised4 {
                    question: question.clone(),
                },
            },
            TopologyEventBody::QuestionAnswered {
                data: answer.clone(),
            },
        ] {
            events.push(TopologyEvent {
                ts: "2026-11-03T00:00:00.000Z".to_owned(),
                body,
            });
        }
    }
    let replayed = Brief::replay(&events);
    assert_eq!(replayed, live, "the replay reaches the live brief");
    let lines = replayed.lines(TaskKey(0));
    let [line] = lines.as_slice() else {
        panic!("one instruction from a person: {lines:?}");
    };
    assert!(line.human, "{line:?}");
    assert_eq!(line.detail.as_deref(), Some(words));
    assert_eq!(replayed.decisions(TaskKey(0)), [words]);
}
