#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;

use super::super::{WriteCommand, private_root_label};
use super::helpers::{
    Harness, IMAGE_ID, INC_1, INC_2, INC_3, Owner, REPO_KEY_A, REPO_KEY_B, RUN_A, RUN_B, RUN_C,
    fresh, refusal, resume, shell_probe,
};
use crate::runner::container::intent::{
    ContainerIntent, LABEL_INCARNATION, LABEL_PRIVATE_ROOT, LABEL_RUN, LABEL_RUN_DIR,
    containers_dir, owner_run_dir,
};
use crate::runner::container::runtime::{ContainerRuntime, ContainerTrace, Liveness, RuntimeOp};
use crate::runner::container::{RecordingHooks, write_intent};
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

pub(super) fn a_labeled_container_this_census_cannot_own_blocks_admission() {
    use crate::runner::container::runtime::DiscoveredContainer;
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

    let mut messages = BTreeSet::new();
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
        let container = DiscoveredContainer {
            name: name.to_owned(),
            labels,
        };
        harness.runtime.seed_container(
            &container.name,
            container.labels.clone(),
            IMAGE_ID,
            IMAGE_ID,
            Liveness::Running,
        );
        let error = harness
            .census(&fresh(INC_2))
            .expect_err("an unownable labeled container blocks admission");
        let message = refusal(&error);
        assert!(message.contains(needle), "{what}: {message}");
        assert!(
            harness.trace.sites().is_empty(),
            "{what}: the refusal came after an effect"
        );
        messages.insert(message);
    }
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
        assert!(
            harness.liveness.asked().is_empty(),
            "[{tag}] labels: a lock was probed for a candidate whose owner directory is \
             unreadable: {:?}",
            harness.liveness.asked()
        );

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
