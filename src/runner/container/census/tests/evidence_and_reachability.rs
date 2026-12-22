#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use super::super::{Boundary, DiscoveredBy, WriteCommand, private_root_label};
use super::helpers::{
    Harness, IMAGE_ID, INC_1, INC_2, INC_3, Owner, POLICY_A, POLICY_B, REPO_KEY_A, REPO_KEY_B,
    RUN_A, RUN_B, RUN_C, agent_probe, fresh, refusal, resume, scratch, shell_probe,
};
use super::{Present, seed};
use crate::runner::container::intent::{
    ContainerIntent, LABEL_INCARNATION, LABEL_PRIVATE_ROOT, LABEL_RUN, LABEL_RUN_DIR,
    containers_dir, owner_run_dir,
};
use crate::runner::container::runtime::{ContainerRuntime, ContainerTrace, Liveness, RuntimeOp};
use crate::runner::container::{RecordingHooks, write_intent};
use crate::runner::{InvocationId, ProbeTarget};
use crate::topology::effects::ContainerSite;

pub(super) fn census_proceeds_without_runtime_when_no_intent_exists() {
    for (tag, command) in [("run", WriteCommand::Run), ("resume", WriteCommand::Resume)] {
        let harness = Harness::new(&format!("no-intent-no-runtime-{tag}"));
        harness.runtime.set_all_unreachable();
        assert!(
            harness.runtime.probe().is_err(),
            "the whole daemon is unreachable"
        );
        assert!(
            !containers_dir(&harness.root).exists(),
            "an empty namespace"
        );

        let start = match command {
            WriteCommand::Run => fresh(INC_1),
            WriteCommand::Resume => resume(RUN_A, INC_1),
        };
        let complete = harness
            .census(&start)
            .expect("with no intent and no reachable runtime it proceeds");
        let report = complete.report();
        assert_eq!(report.runtime_use, super::super::RuntimeUse::NotRequired);
        assert_eq!(report.command, command);
        assert!(report.reclaimed.is_empty() && report.untouched.is_empty());
        assert!(
            harness.trace.sites().is_empty(),
            "a census with nothing to do performed an effect"
        );
    }
}

pub(super) fn a_reachable_runtime_that_refuses_to_list_refuses_the_write_command() {
    let unreachable = Harness::new("list-unreachable");
    unreachable.runtime.set_unreachable(RuntimeOp::ListByLabel);
    assert!(
        unreachable.census(&fresh(INC_1)).is_ok(),
        "no intent, unreachable runtime: proceeds"
    );

    let failing = Harness::new("list-failing");
    failing.runtime.set_failing(RuntimeOp::ListByLabel);
    let error = failing
        .census(&fresh(INC_1))
        .expect_err("no intent, and a runtime that answered and would not list");
    let message = refusal(&error);
    assert!(message.contains("reached and refused"), "{message}");
    assert!(message.contains("cannot prove"), "{message}");
}

pub(super) fn census_refuses_when_intents_exist_without_reachable_runtime() {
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

pub(super) fn a_census_with_no_intents_proceeds_past_every_diagnostic_that_means_unreachable() {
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
                super::super::RuntimeUse::NotRequired,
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

pub(super) fn a_labeled_container_this_census_cannot_own_blocks_admission() {
    use std::collections::BTreeMap;

    let owner = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    let good = owner.name(&shell_probe());

    let cases: [(&str, &str, Option<&str>, &str); 4] = [
        (
            "a name no funnel could have written",
            "someone-elses-container",
            None,
            "not a upstroke container name",
        ),
        (
            LABEL_RUN,
            good.as_str(),
            Some(LABEL_RUN),
            "blocks admission",
        ),
        (
            LABEL_INCARNATION,
            good.as_str(),
            Some(LABEL_INCARNATION),
            "blocks admission",
        ),
        (
            LABEL_RUN_DIR,
            good.as_str(),
            Some(LABEL_RUN_DIR),
            "blocks admission",
        ),
    ];

    let mut errors = Vec::new();
    for (what, name, withheld, needle) in cases {
        let harness = Harness::new(&format!("unownable-{}", what.replace('.', "-")));
        let mut labels = BTreeMap::new();
        labels.insert(
            LABEL_PRIVATE_ROOT.to_owned(),
            private_root_label(&harness.root),
        );
        labels.insert(LABEL_RUN.to_owned(), RUN_B.to_owned());
        labels.insert(LABEL_INCARNATION.to_owned(), INC_1.to_owned());
        labels.insert(
            LABEL_RUN_DIR.to_owned(),
            "/repo/.upstroke/runs/x".to_owned(),
        );
        if let Some(key) = withheld {
            labels.remove(key);
        }
        harness
            .runtime
            .seed_container(name, labels, IMAGE_ID, IMAGE_ID, Liveness::Running);
        let error = harness
            .census(&fresh(INC_2))
            .expect_err("an unownable labeled container blocks admission");
        let message = refusal(&error);
        assert!(message.contains(needle), "{what}: {message}");
        assert!(
            harness.trace.sites().is_empty(),
            "{what}: the refusal came after an effect"
        );
        errors.push(error);
    }
    let messages: BTreeSet<_> = errors.iter().map(refusal).collect();
    assert_eq!(
        messages.len(),
        4,
        "four distinct causes must give four distinct diagnostics, or the operator cannot \
         tell which label is missing"
    );
}

pub(super) fn a_name_that_disagrees_with_its_own_record_refuses() {
    let owner = Owner::new(RUN_A, INC_1, REPO_KEY_A);
    let name = owner.name(&shell_probe());
    let cases: [(&str, ContainerIntent, &str); 3] = [
        (
            "run id",
            {
                let mut record = owner.record(&shell_probe());
                record.run_id = RUN_B.to_owned();
                record
            },
            "named for run",
        ),
        (
            "incarnation",
            {
                let mut record = owner.record(&shell_probe());
                record.incarnation = INC_2.to_owned();
                record
            },
            "named for incarnation",
        ),
        (
            "repo key",
            {
                let mut record = owner.record(&shell_probe());
                record.repo_key = REPO_KEY_B.to_owned();
                record
            },
            "named for repo key",
        ),
    ];

    let mut seen = BTreeSet::new();
    for (what, record, needle) in cases {
        let harness = Harness::new(&format!("name-disagrees-{}", what.replace(' ', "-")));
        let mut hooks = RecordingHooks::new(ContainerTrace::off());
        write_intent(
            &mut hooks,
            ContainerSite::WriteIntent,
            &harness.root,
            &name,
            &record,
        )
        .expect("a record that disagrees with the name it is filed under");
        let error = harness
            .census(&fresh(INC_3))
            .expect_err("a record disagreeing with its own name is not ownership evidence");
        let message = refusal(&error);
        assert!(message.contains(needle), "{what}: {message}");
        seen.insert(needle);
    }
    assert_eq!(seen.len(), 3, "three components, three diagnostics");
}

pub(super) fn labels_and_a_record_that_disagree_about_the_owner_refuse() {
    let owner = Owner::new(RUN_B, INC_1, REPO_KEY_A);
    for (key, forged) in [(LABEL_RUN, RUN_C), (LABEL_INCARNATION, INC_2)] {
        let harness = Harness::new(&format!("label-disagrees-{}", key.replace('.', "-")));
        let name = owner.name(&shell_probe());
        let record = owner.record(&shell_probe());
        let mut hooks = RecordingHooks::new(ContainerTrace::off());
        write_intent(
            &mut hooks,
            ContainerSite::WriteIntent,
            &harness.root,
            &name,
            &record,
        )
        .expect("write the intent");
        let mut labels = record.labels(&harness.root);
        labels.insert(key.to_owned(), forged.to_owned());
        harness.runtime.seed_container(
            name.as_str(),
            labels,
            IMAGE_ID,
            IMAGE_ID,
            Liveness::Running,
        );

        let error = harness
            .census(&fresh(INC_3))
            .expect_err("labels and record disagree");
        let message = refusal(&error);
        assert!(message.contains(key), "{message}");
        assert!(message.contains("will not choose"), "{message}");
        assert!(
            harness.trace.sites().is_empty(),
            "refused before any effect"
        );
    }
}

pub(super) fn a_run_directory_that_names_no_lock_blocks_admission_from_either_source() {
    let bad: [(&str, &str); 4] = [
        ("empty", ""),
        ("relative", "runs/B"),
        ("bare file name", "run.lock"),
        ("malformed encoding", "/repo/%zz/runs/B"),
    ];
    assert_eq!(
        bad.iter()
            .map(|(_, value)| value)
            .collect::<BTreeSet<_>>()
            .len(),
        bad.len(),
        "four distinct values"
    );

    for (tag, value) in bad {
        let harness = Harness::new(&format!("unownable-run-dir-label-{tag}"));
        let owner = Owner::new(RUN_B, INC_2, REPO_KEY_A);
        let name = owner.name(&shell_probe());
        let mut labels = owner.record(&shell_probe()).labels(&harness.root);
        labels.insert(LABEL_RUN_DIR.to_owned(), value.to_owned());
        harness.runtime.seed_container(
            name.as_str(),
            labels,
            IMAGE_ID,
            IMAGE_ID,
            Liveness::Running,
        );
        let error = harness.census(&fresh(INC_1)).expect_err(&format!(
            "[{tag}] labels: unownable evidence blocks admission"
        ));
        let message = refusal(&error);
        assert!(message.contains(LABEL_RUN_DIR), "[{tag}] labels: {message}");
        assert!(
            harness.holds(&name),
            "[{tag}] labels: the census killed the container it could not classify"
        );
        harness.liveness.with_probe_log(|log| {
            assert!(
                log.is_empty(),
                "[{tag}] labels: a lock was probed for a candidate whose owner directory is \
                 unreadable: {log:?}"
            );
        });

        let harness = Harness::new(&format!("unownable-run-dir-record-{tag}"));
        let mut record = owner.record(&shell_probe());
        record.run_dir = value.to_owned();
        let mut hooks = RecordingHooks::new(ContainerTrace::off());
        write_intent(
            &mut hooks,
            ContainerSite::WriteIntent,
            &harness.root,
            &name,
            &record,
        )
        .expect("write the intent");
        let error = harness.census(&fresh(INC_1)).expect_err(&format!(
            "[{tag}] record: unownable evidence blocks admission"
        ));
        assert!(
            refusal(&error).contains(LABEL_RUN_DIR),
            "[{tag}] record: {}",
            refusal(&error)
        );
        assert!(
            harness.trace.sites().is_empty(),
            "[{tag}] record: the census performed an effect and then refused: {:#?}",
            harness.trace.rendered()
        );
    }

    for good in ["/repo/.upstroke/runs/B", "/repo/a%5Cb/runs/B"] {
        owner_run_dir(good, "test").unwrap_or_else(|error| panic!("`{good}`: {error}"));
    }
}

pub(super) fn same_run_resume_censuses_recorded_root_after_default_changed() {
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

pub(super) fn both_halves_of_discovery_are_scanned_and_every_cell_is_classified() {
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

pub(super) fn census_report_names_reclaimed_probe_boundary() {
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

pub(super) fn every_reclaimed_container_settles_its_owner_interrupted_with_unknown_spend() {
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

pub(super) fn r20_is_persistent_output_in_every_at_run_end_outcome_and_no_census_path_touches_it() {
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

pub(super) fn r26_is_released_in_four_outcomes_and_the_census_is_the_mechanism_for_no_run_finished()
{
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

pub(super) fn an_intent_only_candidate_after_the_reaper_still_has_its_view_pruned() {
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

pub(super) fn an_unpruned_view_is_reclaimed_because_its_intent_survived() {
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
