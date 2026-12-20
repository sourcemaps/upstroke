#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fs;
use std::path::{Path, PathBuf};

use super::super::WriteCommand;
use super::helpers::{
    Harness, INC_1, INC_2, Owner, REPO_KEY_A, RUN_A, RUN_B, fresh, refusal, resume, shell_probe,
};
use super::{Present, seed};
use crate::runner::container::runtime::{Liveness, RuntimeOp};

pub(super) fn every_topology_write_command_performs_the_census() {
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

pub(super) fn st16_j_refuses_before_any_effect_and_before_the_token_that_precedes_recovery() {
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

pub(super) fn census_returns_the_only_token_that_reaches_a_consumer() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let census_module = root.join("src/runner/container/census.rs");
    let mut offenders = Vec::new();
    let mut scanned = 0;
    let mut scanned_bytes = 0_usize;
    for path in walk(&root.join("src")) {
        let source = fs::read_to_string(&path).expect("read source");
        let production = crate::effects::production_code(&source);
        let dense = production
            .as_bytes()
            .iter()
            .filter(|byte| !byte.is_ascii_whitespace())
            .count();
        assert!(
            dense > 0,
            "{}'s region is empty, so it contributes nothing to the count below",
            path.display()
        );
        scanned += 1;
        scanned_bytes += dense;
        if path == census_module {
            continue;
        }
        if constructs_the_token(&production) {
            offenders.push(path.display().to_string());
        }
    }
    assert!(scanned > 20, "the walk found the tree: {scanned}");
    assert!(
        scanned_bytes > 1_000_000,
        "the {scanned} regions hold {scanned_bytes} non-whitespace bytes between them; a file \
         count passes with every region empty and this is what does not"
    );
    assert!(
        offenders.is_empty(),
        "`CensusComplete` is constructed outside the census: {offenders:#?}"
    );

    let production = crate::effects::production_code(
        &fs::read_to_string(&census_module).expect("the census module"),
    );
    assert_eq!(
        production.matches("Ok(CensusComplete {").count(),
        1,
        "the census constructs its token exactly once, so the scan above is measuring \
         something"
    );
    assert_eq!(production.matches("CensusComplete {").count(), 3);

    let harness = Harness::new("token-shape");
    let complete = harness.census(&fresh(INC_1)).expect("an empty census");
    assert_eq!(complete.report().incarnation, INC_1);
    assert_eq!(
        complete.report().orphan_window,
        super::super::orphan_window()
    );
}

fn constructs_the_token(production: &str) -> bool {
    production.match_indices("CensusComplete {").any(|(at, _)| {
        let before = production
            .get(..at)
            .expect("a string match starts at a character boundary")
            .trim_end();
        let before = before.strip_suffix('&').unwrap_or(before);
        !before.trim_end().ends_with("->")
    })
}

pub(super) fn the_token_scan_excuses_a_return_position_and_nothing_else() {
    for excused in [
        "fn containers(&self) -> &CensusComplete {",
        "fn into_inner(self) -> CensusComplete {",
        "    pub fn report(&self) -> &CensusComplete  {",
    ] {
        assert!(
            !constructs_the_token(excused),
            "a return position was read as a construction: {excused}"
        );
    }

    for construction in [
        "let token = CensusComplete { report };",
        "consume(&CensusComplete { report });",
        "Ok(CensusComplete { report })",
        "Self::CensusComplete { report }",
    ] {
        assert!(
            constructs_the_token(construction),
            "a construction was excused: {construction}"
        );
    }
}

pub(super) fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("read_dir {}: {error}", dir.display()))
        .map(|entry| entry.expect("entry").path())
        .collect();
    entries.sort();
    let mut found = Vec::new();
    for path in entries {
        let metadata = fs::metadata(&path)
            .unwrap_or_else(|error| panic!("metadata {}: {error}", path.display()));
        if metadata.is_dir() {
            found.extend(walk(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
    found
}
