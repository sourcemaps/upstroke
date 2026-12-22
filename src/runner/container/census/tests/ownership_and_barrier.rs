#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::super::{
    Ownership, PrefixBytes, PrefixReplay, PrefixReread, PrefixSync, StablePrefixBarrier,
    WriteCommand,
};
use super::helpers::{
    Harness, INC_1, INC_2, INC_3, Owner, POLICY_A, POLICY_B, REPO_KEY_A, REPO_KEY_B, RUN_A, RUN_B,
    RUN_C, RecordingLiveness, agent_probe, at, fresh, refusal, resume, shell_probe,
};
use super::{Present, seed};
use crate::runner::container::runtime::{Liveness, OwnerLiveness, RuntimeOp};

pub(super) fn the_liveness_rule_classifies_every_cell_of_owner_run_by_incarnation_by_lock() {
    let mut liveness = RecordingLiveness::new();
    let live_dir = PathBuf::from("/repo/.upstroke/runs/live");
    let dead_dir = PathBuf::from("/repo/.upstroke/runs/dead");
    liveness.set_live(&live_dir);

    let mine = resume(RUN_A, INC_1);
    let cells: Vec<(&str, &str, &str, &Path, Ownership, bool)> = vec![
        (
            "own run, this incarnation, owner dir free",
            RUN_A,
            INC_1,
            dead_dir.as_path(),
            Ownership::OwnRunThisIncarnation,
            false,
        ),
        (
            "own run, this incarnation, owner dir held",
            RUN_A,
            INC_1,
            live_dir.as_path(),
            Ownership::OwnRunThisIncarnation,
            false,
        ),
        (
            "own run, earlier incarnation",
            RUN_A,
            INC_2,
            dead_dir.as_path(),
            Ownership::OwnRunEarlierIncarnation,
            false,
        ),
        (
            "own run, another earlier incarnation",
            RUN_A,
            INC_3,
            live_dir.as_path(),
            Ownership::OwnRunEarlierIncarnation,
            false,
        ),
        (
            "foreign run, lock held, my own incarnation",
            RUN_B,
            INC_1,
            live_dir.as_path(),
            Ownership::ForeignRunLiveOwner,
            true,
        ),
        (
            "foreign run, lock free, my own incarnation",
            RUN_B,
            INC_1,
            dead_dir.as_path(),
            Ownership::ForeignRunDeadOwner,
            true,
        ),
        (
            "foreign run, lock held, another incarnation",
            RUN_B,
            INC_2,
            live_dir.as_path(),
            Ownership::ForeignRunLiveOwner,
            true,
        ),
        (
            "foreign run, lock held, a third incarnation",
            RUN_B,
            INC_3,
            live_dir.as_path(),
            Ownership::ForeignRunLiveOwner,
            true,
        ),
        (
            "foreign run, lock free, another incarnation",
            RUN_B,
            INC_2,
            dead_dir.as_path(),
            Ownership::ForeignRunDeadOwner,
            true,
        ),
        (
            "foreign run, lock free, a third incarnation",
            RUN_B,
            INC_3,
            dead_dir.as_path(),
            Ownership::ForeignRunDeadOwner,
            true,
        ),
    ];

    let mut seen = BTreeSet::new();
    let mut probes = 0;
    for (what, run_id, incarnation, run_dir, expected, probed) in &cells {
        let before = liveness.with_probe_log(<[PathBuf]>::len);
        let got = super::super::classify_ownership(&mine, run_id, incarnation, run_dir, &liveness);
        assert_eq!(got, *expected, "{what}");
        liveness.with_probe_log(|log| {
            let asked = log.len() - before;
            assert_eq!(
                asked,
                usize::from(*probed),
                "{what}: the owner's lock was probed {asked} time(s) and the rule probes {}",
                usize::from(*probed)
            );
            if *probed {
                assert_eq!(
                    log.last().map(PathBuf::as_path),
                    Some(*run_dir),
                    "{what}: arm (ii) probed a directory that is not the owner's"
                );
            }
        });
        probes += usize::from(*probed);
        seen.insert(got);
    }
    assert_eq!(
        seen.len(),
        4,
        "the grid must reach all four classifications, not the three a one-axis fixture reaches"
    );
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        Ownership::ALL.to_vec(),
        "the classifications the grid reaches are exactly the ones the enum declares"
    );
    assert_eq!(liveness.with_probe_log(<[PathBuf]>::len), probes);

    assert_eq!(
        Ownership::ALL
            .iter()
            .filter(|ownership| ownership.refuses())
            .copied()
            .collect::<Vec<_>>(),
        vec![Ownership::OwnRunThisIncarnation]
    );
    for ownership in Ownership::ALL {
        assert!(
            !(ownership.refuses() && ownership.reclaims()),
            "{} both refuses and reclaims",
            ownership.name()
        );
    }
    assert_eq!(
        Ownership::ALL
            .iter()
            .map(|ownership| ownership.name())
            .collect::<BTreeSet<_>>()
            .len(),
        Ownership::ALL.len(),
        "two classifications share one reported name"
    );

    let brand_new = fresh(INC_1);
    let mut fresh_liveness = RecordingLiveness::new();
    fresh_liveness.set_live(&live_dir);
    let mut own_incarnation_cells = 0;
    for (what, run_id, incarnation, run_dir, _, _) in &cells {
        let got = super::super::classify_ownership(
            &brand_new,
            run_id,
            incarnation,
            run_dir,
            &fresh_liveness,
        );
        assert_ne!(
            got,
            Ownership::OwnRunEarlierIncarnation,
            "{what}: a fresh run drives no run, so nothing can be its earlier incarnation"
        );
        assert_ne!(got, Ownership::OwnRunThisIncarnation, "{what}");
        assert!(
            !got.refuses(),
            "{what}: a fresh run holds no run lock, so arm (i)'s refusal is unreachable for it \
             and every candidate is classified by the owner's lock"
        );
        let expected = if run_dir == &live_dir.as_path() {
            Ownership::ForeignRunLiveOwner
        } else {
            Ownership::ForeignRunDeadOwner
        };
        assert_eq!(got, expected, "{what}");
        if *incarnation == INC_1 {
            own_incarnation_cells += 1;
        }
    }
    assert!(
        own_incarnation_cells >= 4,
        "the grid must carry more than one cell naming this process's incarnation"
    );
    fresh_liveness.with_probe_log(|log| {
        assert_eq!(
            log.len(),
            cells.len(),
            "a fresh run's census left a candidate's owner lock unprobed: {log:?}"
        );
    });
}

pub(super) fn the_owner_lock_is_probed_exactly_once_per_candidate() {
    let held = PathBuf::from("/repo/.upstroke/runs/held");
    let free = PathBuf::from("/repo/.upstroke/runs/free");
    for (what, owner_dir, expected) in [
        ("held", &held, Ownership::ForeignRunLiveOwner),
        ("free", &free, Ownership::ForeignRunDeadOwner),
    ] {
        let mut liveness = RecordingLiveness::new();
        liveness.set_live(&held);
        let got = super::super::classify_ownership(
            &resume(RUN_A, INC_1),
            RUN_B,
            INC_2,
            owner_dir,
            &liveness,
        );
        assert_eq!(got, expected, "{what}");
        liveness.with_probe_log(|log| {
            assert_eq!(
                log,
                std::slice::from_ref(owner_dir),
                "{what}: a held lock must be probed exactly once without waiting"
            );
        });
    }
}

pub(super) fn arm_two_gives_one_answer_whatever_the_incarnation_that_reaches_it() {
    let mut liveness = RecordingLiveness::new();
    let held = PathBuf::from("/repo/.upstroke/runs/held");
    let free = PathBuf::from("/repo/.upstroke/runs/free");
    liveness.set_live(&held);
    let me = resume(RUN_A, INC_1);
    let incarnations = [INC_2, INC_3, "01KZTDDDDDDDDDDDDDDDDDDDDD", INC_1];
    assert_eq!(
        incarnations.iter().collect::<BTreeSet<_>>().len(),
        4,
        "four distinct incarnations, one of them this process's own"
    );
    assert!(
        incarnations.contains(&INC_1),
        "the domain must include this process's own incarnation: that is the value the rule was \
         wrongly reading before arm (ii) ever saw it"
    );

    let mut held_answers = BTreeSet::new();
    let mut free_answers = BTreeSet::new();
    for incarnation in incarnations {
        held_answers.insert(super::super::classify_ownership(
            &me,
            RUN_B,
            incarnation,
            &held,
            &liveness,
        ));
        free_answers.insert(super::super::classify_ownership(
            &me,
            RUN_B,
            incarnation,
            &free,
            &liveness,
        ));
    }
    assert_eq!(
        held_answers.into_iter().collect::<Vec<_>>(),
        vec![Ownership::ForeignRunLiveOwner],
        "four incarnations of a live foreign owner, one answer"
    );
    assert_eq!(
        free_answers.into_iter().collect::<Vec<_>>(),
        vec![Ownership::ForeignRunDeadOwner],
        "four incarnations of a dead foreign owner, one answer"
    );

    liveness.with_probe_log(|log| {
        assert_eq!(
            log.len(),
            8,
            "a foreign candidate was classified without its owner's lock being probed: {log:?}"
        );
    });
}

pub(super) fn a_live_runs_dead_earlier_incarnation_is_untouched_by_a_foreign_census() {
    for owner_is_live in [true, false] {
        let mut harness = Harness::new(if owner_is_live {
            "crossed-live"
        } else {
            "crossed-dead"
        });
        let earlier = Owner::new(RUN_B, INC_1, REPO_KEY_A);
        let current = Owner::new(RUN_B, INC_2, REPO_KEY_A);
        assert_eq!(
            earlier.run_dir, current.run_dir,
            "two incarnations of one run share one public run directory, which is what makes \
             this the crossed cell rather than two unrelated runs"
        );
        if owner_is_live {
            harness.liveness.set_live(&current.run_dir);
        }
        let old = seed(
            &harness.root,
            &harness.runtime,
            &earlier,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );
        let new = seed(
            &harness.root,
            &harness.runtime,
            &current,
            &agent_probe(),
            Present::Both,
            Liveness::Running,
        );
        assert_ne!(old, new, "the incarnation component separates the names");

        let complete = harness
            .census(&fresh(INC_3))
            .expect("a foreign census of another run's containers");
        let report = complete.report();

        if owner_is_live {
            assert!(report.reclaimed.is_empty(), "{:#?}", report.reclaimed);
            assert_eq!(report.untouched.len(), 2);
            assert!(report.was_untouched(&old) && report.was_untouched(&new));
            assert!(
                harness.holds(&old) && harness.holds(&new),
                "a live owner's containers were killed, including the dead incarnation's"
            );
            assert!(harness.intent_exists(&old) && harness.intent_exists(&new));
            for entry in &report.untouched {
                assert_eq!(entry.ownership, Ownership::ForeignRunLiveOwner);
            }
        } else {
            assert_eq!(report.reclaimed.len(), 2, "{:#?}", report.reclaimed);
            assert!(report.untouched.is_empty());
            assert!(!harness.holds(&old) && !harness.holds(&new));
            assert!(!harness.intent_exists(&old) && !harness.intent_exists(&new));
            for entry in &report.reclaimed {
                assert_eq!(entry.ownership, Ownership::ForeignRunDeadOwner);
            }
            let incarnations: BTreeSet<&str> = report
                .reclaimed
                .iter()
                .map(|entry| entry.incarnation.as_str())
                .collect();
            assert_eq!(
                incarnations.len(),
                2,
                "a dead owner's containers span both its incarnations"
            );
        }
    }
}

pub(super) fn the_census_learns_no_incarnation_from_the_owner_liveness_seam() {
    let harness = Harness::new("no-incarnation-from-lock");
    let dead = Owner::new(RUN_B, INC_2, REPO_KEY_A);
    seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    harness
        .census(&resume(RUN_A, INC_1))
        .expect("a census of a dead foreign owner");

    harness.liveness.with_probe_log(|log| {
        assert_eq!(log, std::slice::from_ref(&dead.run_dir));
    });
    let one_bit: bool = harness.liveness.is_running(&dead.run_dir);
    assert!(!one_bit);

    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/runner/container/census.rs"),
    )
    .expect("the census module");
    let production =
        crate::effects::blank_comments_and_strings(&crate::effects::production_region(&source));
    for needle in ["run.lock", "lock_file", "acquire", "holder"] {
        assert!(
            !production.contains(needle),
            "the census names `{needle}`; the incarnation comes from run_started(4)/\
             run_resumed(4) and is never read from lock-file contents"
        );
    }
    assert!(
        production.contains("is_running("),
        "the census asks the one-bit seam, so this scan is looking at the right file"
    );
}

pub(super) fn live_owner_untouched_while_dead_orphan_reclaimed() {
    let mut harness = Harness::new("live-and-dead");
    let live = Owner::new(RUN_A, INC_1, REPO_KEY_A);
    let dead = Owner::new(RUN_B, INC_2, REPO_KEY_B);
    assert_ne!(live.repo_key, dead.repo_key, "different repositories");
    assert_ne!(live.run_dir, dead.run_dir);
    harness.liveness.set_live(&live.run_dir);

    let a = seed(
        &harness.root,
        &harness.runtime,
        &live,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );
    let b = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );

    let complete = harness.census(&fresh(INC_3)).expect("the census completes");
    let report = complete.report();

    assert_eq!(report.reclaimed.len(), 1);
    assert_eq!(report.reclaimed[0].name, b);
    assert_eq!(report.untouched.len(), 1);
    assert_eq!(report.untouched[0].name, a);
    assert!(
        harness.holds(&a),
        "the live coordinator's container continues"
    );
    assert!(harness.intent_exists(&a));
    assert!(!harness.holds(&b));

    let named_a: Vec<String> = harness
        .trace
        .rendered()
        .into_iter()
        .filter(|entry| entry.starts_with("rt:") && entry.ends_with(a.as_str()))
        .collect();
    assert!(
        named_a.is_empty(),
        "the census issued operations against a live owner's container: {named_a:?}"
    );

    assert!(
        at(&harness.trace, &format!("rt:observe:{b}"))
            < at(&harness.trace, &format!("rt:remove:{b}"))
    );
    assert!(
        !harness.trace.ops().contains(&RuntimeOp::InspectVolume),
        "a census inspects no volume; the turn is taken by a consumer of the token"
    );
}

pub(super) fn same_run_resume_reclaims_earlier_incarnation_orphan() {
    let harness = Harness::new("resume-earlier-incarnation");
    let earlier = Owner::new(RUN_A, INC_1, REPO_KEY_A);
    let probe = shell_probe();
    let orphan = seed(
        &harness.root,
        &harness.runtime,
        &earlier,
        &probe,
        Present::Both,
        Liveness::Running,
    );

    let mine = Owner::new(RUN_A, INC_2, REPO_KEY_A);
    let would_be = mine.name(&probe);
    assert_eq!(
        probe.render(),
        shell_probe().render(),
        "the probe identity repeats across incarnations by construction, which is why the \
         name carries the incarnation"
    );
    assert_ne!(orphan, would_be, "the container names differ");
    assert_ne!(
        orphan.intent_path(&harness.root),
        would_be.intent_path(&harness.root),
        "the intent paths differ, so no earlier ownership evidence is overwritten"
    );

    let complete = harness
        .census(&resume(RUN_A, INC_2))
        .expect("the resume's census completes");
    let report = complete.report();
    assert_eq!(report.command, WriteCommand::Resume);
    assert_eq!(report.reclaimed.len(), 1);
    assert_eq!(report.reclaimed[0].name, orphan);
    assert_eq!(
        report.reclaimed[0].ownership,
        Ownership::OwnRunEarlierIncarnation,
        "dead by construction: the run lock is exclusive and this process holds it"
    );
    harness.liveness.with_probe_log(|log| {
        assert!(
            log.is_empty(),
            "arm (i) probed the lock of the run this process is itself driving: {log:?}"
        );
    });
    assert!(!harness.holds(&orphan) && !harness.intent_exists(&orphan));

    assert!(
        !harness.holds(&would_be),
        "this incarnation has started nothing yet; the census precedes every invocation"
    );
}

pub(super) fn schema4_probe_container_owned_during_preflight_untouched_by_foreign_census() {
    let mut harness = Harness::new("preflight-probes");
    let preflighting = Owner::new(RUN_A, INC_1, REPO_KEY_A).with_policy(POLICY_A);
    let dead = Owner::new(RUN_B, INC_2, REPO_KEY_B).with_policy(POLICY_B);
    harness.liveness.set_live(&preflighting.run_dir);

    let mut held = Vec::new();
    for invocation in [shell_probe(), agent_probe()] {
        held.push(seed(
            &harness.root,
            &harness.runtime,
            &preflighting,
            &invocation,
            Present::Both,
            Liveness::Running,
        ));
    }
    let orphan = seed(
        &harness.root,
        &harness.runtime,
        &dead,
        &shell_probe(),
        Present::Both,
        Liveness::Running,
    );

    let complete = harness
        .census(&fresh(INC_3))
        .expect("a concurrent foreign census");
    let report = complete.report();
    assert_eq!(report.untouched.len(), 2);
    for name in &held {
        assert!(report.was_untouched(name));
        assert!(harness.holds(name), "a preflighting run's probe was killed");
        assert!(harness.intent_exists(name));
    }
    assert_eq!(report.reclaimed.len(), 1);
    assert_eq!(report.reclaimed[0].name, orphan);
    assert!(!harness.holds(&orphan));

    assert_eq!(
        held.iter().collect::<BTreeSet<_>>().len(),
        2,
        "a shell probe and an agent probe, two distinct names"
    );
}

pub(super) fn an_intent_naming_this_processs_own_incarnation_is_refused_before_any_effect() {
    let cells: [(&str, &str, &str, bool, bool); 6] = [
        ("own-run-own-incarnation", RUN_A, INC_1, false, true),
        ("own-run-earlier-incarnation", RUN_A, INC_2, false, false),
        (
            "foreign-run-own-incarnation-lock-free",
            RUN_C,
            INC_1,
            false,
            false,
        ),
        (
            "foreign-run-own-incarnation-lock-held",
            RUN_C,
            INC_1,
            true,
            false,
        ),
        (
            "foreign-run-earlier-incarnation-lock-free",
            RUN_C,
            INC_2,
            false,
            false,
        ),
        (
            "foreign-run-earlier-incarnation-lock-held",
            RUN_C,
            INC_2,
            true,
            false,
        ),
    ];
    assert_eq!(
        cells
            .iter()
            .map(|(_, run, incarnation, held, _)| (run, incarnation, held))
            .collect::<BTreeSet<_>>()
            .len(),
        6,
        "six distinct cells of {{owner run}} x {{incarnation}} x {{lock}}"
    );
    assert_eq!(
        cells
            .iter()
            .filter(|(_, _, _, _, refuses)| *refuses)
            .count(),
        1,
        "exactly one cell of the grid is arm (i)'s own-incarnation refusal; if a second one \
         refuses, the comparison has been hoisted in front of the owner-run split again"
    );

    for (tag, run_id, incarnation, lock_held, refuses) in cells {
        let mut harness = Harness::new(&format!("own-incarnation-{tag}"));
        let orphan_owner = Owner::new(RUN_B, INC_3, REPO_KEY_B);
        let orphan = seed(
            &harness.root,
            &harness.runtime,
            &orphan_owner,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );
        let suspect_owner = Owner::new(run_id, incarnation, REPO_KEY_A);
        if lock_held {
            harness.liveness.set_live(&suspect_owner.run_dir);
        }
        let suspect = seed(
            &harness.root,
            &harness.runtime,
            &suspect_owner,
            &agent_probe(),
            Present::Both,
            Liveness::Running,
        );

        let outcome = harness.census(&resume(RUN_A, INC_1));
        if refuses {
            let error = outcome.expect_err("refused");
            let message = refusal(&error);
            assert!(message.contains("own incarnation"), "[{tag}] {message}");
            assert!(
                message.contains("cannot exist at census time"),
                "[{tag}] {message}"
            );
            assert!(
                harness.trace.sites().is_empty(),
                "[{tag}] the census reclaimed something and then refused: {:#?}",
                harness.trace.rendered()
            );
            assert!(
                harness.holds(&orphan) && harness.intent_exists(&orphan),
                "[{tag}] the other orphan was reclaimed on behalf of a write command that refused"
            );
            assert!(
                harness.holds(&suspect) && harness.intent_exists(&suspect),
                "[{tag}] the container the census refused over was killed anyway"
            );
        } else {
            let complete = outcome.expect("an earlier incarnation is reclaimable or skipped");
            assert!(!harness.holds(&orphan), "[{tag}] the dead orphan survived");
            assert_eq!(
                harness.holds(&suspect),
                lock_held,
                "[{tag}] a live foreign owner's container was killed, or a dead one survived"
            );
            assert_eq!(
                complete.report().was_untouched(&suspect),
                lock_held,
                "[{tag}] the report disagrees with what happened to the machine"
            );
        }
    }
}

pub(super) fn a_live_foreign_owners_container_naming_this_incarnation_is_refused_and_not_killed() {
    for (tag, incarnation) in [("own", INC_1), ("earlier", INC_2)] {
        let mut harness = Harness::new(&format!("held-foreign-{tag}"));
        let owner = Owner::new(RUN_C, incarnation, REPO_KEY_B);
        harness.liveness.set_live(&owner.run_dir);
        let container = seed(
            &harness.root,
            &harness.runtime,
            &owner,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );

        let complete = harness
            .census(&resume(RUN_A, INC_1))
            .expect("a live foreign owner is skipped, whatever its incarnation");
        assert!(complete.report().was_untouched(&container), "[{tag}]");
        assert_eq!(
            complete
                .report()
                .untouched
                .iter()
                .map(|entry| entry.ownership)
                .collect::<Vec<_>>(),
            vec![Ownership::ForeignRunLiveOwner],
            "[{tag}]"
        );
        assert!(
            harness.holds(&container),
            "[{tag}] a live owner's container was killed"
        );
        assert!(harness.intent_exists(&container), "[{tag}]");
        assert!(harness.view_exists(&container), "[{tag}]");
        assert!(
            harness.trace.sites().is_empty(),
            "[{tag}] the funnel touched a live owner's container: {:#?}",
            harness.trace.rendered()
        );
    }
}

pub(super) fn a_dead_foreign_owners_container_naming_this_incarnation_is_reclaimed() {
    for (tag, lock_held) in [("free", false), ("held", true)] {
        let mut harness = Harness::new(&format!("dead-foreign-own-incarnation-{tag}"));
        let owner = Owner::new(RUN_C, INC_1, REPO_KEY_B);
        if lock_held {
            harness.liveness.set_live(&owner.run_dir);
        }
        let container = seed(
            &harness.root,
            &harness.runtime,
            &owner,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );

        let complete = harness
            .census(&resume(RUN_A, INC_1))
            .expect("arm (ii) classifies by the owner's lock, whatever the incarnation");
        let report = complete.report();
        assert_eq!(
            report.was_untouched(&container),
            lock_held,
            "[{tag}] the report disagrees with the owner's lock"
        );
        assert_eq!(
            harness.holds(&container),
            lock_held,
            "[{tag}] a dead owner's container survived, or a live owner's was killed"
        );
        assert_eq!(
            harness.intent_exists(&container),
            lock_held,
            "[{tag}] the intent record and the container disagree"
        );
        assert_eq!(
            report
                .reclaimed
                .iter()
                .map(|entry| entry.ownership)
                .collect::<Vec<_>>(),
            if lock_held {
                Vec::new()
            } else {
                vec![Ownership::ForeignRunDeadOwner]
            },
            "[{tag}]"
        );
        harness.liveness.with_probe_log(|log| {
            assert_eq!(
                log,
                std::slice::from_ref(&owner.run_dir),
                "[{tag}] arm (ii) reached without probing the owner's run.lock"
            );
        });
    }
}

pub(super) fn a_resume_converges_on_a_container_a_foreign_fresh_census_already_removed() {
    for (tag, first, second) in [
        ("fresh then resume", fresh(INC_2), resume(RUN_A, INC_3)),
        ("resume then fresh", resume(RUN_A, INC_3), fresh(INC_2)),
    ] {
        let harness = Harness::new(&format!("cross-role-converge-{tag}"));
        let dead = Owner::new(RUN_B, INC_1, REPO_KEY_A);
        let name = seed(
            &harness.root,
            &harness.runtime,
            &dead,
            &shell_probe(),
            Present::Both,
            Liveness::Running,
        );

        let one = harness
            .census(&first)
            .unwrap_or_else(|error| panic!("[{tag}] the first reclaimer refused: {error}"));
        assert_eq!(one.report().reclaimed.len(), 1, "[{tag}]");
        assert!(
            !harness.holds(&name) && !harness.intent_exists(&name),
            "[{tag}]"
        );

        let two = harness.census(&second).unwrap_or_else(|error| {
            panic!(
                "[{tag}] the second reclaimer refused over state the first had already \
                 reclaimed: {error}"
            )
        });
        assert!(two.report().reclaimed.is_empty(), "[{tag}]");
        assert!(two.report().untouched.is_empty(), "[{tag}]");
        assert_eq!(
            two.report().command,
            second.command(),
            "[{tag}] the report names the wrong write command"
        );
        assert_ne!(one.report().command, two.report().command, "[{tag}]");
    }
}

pub(super) fn the_stable_prefix_barrier_refuses_each_of_its_four_predicates_independently() {
    const PREFIX: &[u8] = b"{\"event\":\"run_started\"}\n";
    const PREFIX_SHA: &str = "2f9864f5b2e0acc40bf4a8b9fb5ae52b142cdcd0870db42ddcac489991b5206d";
    const LONGER: &[u8] = b"{\"event\":\"run_started\"}\n{\"event\":\"attempt_started\"}\n";
    const LONGER_SHA: &str = "9f6a5ec6a50778f18bc1fc9b3ff2286a43c4130479cf391cf321743450e5acc8";
    const EMPTY_SHA: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    let measured = PrefixBytes::of(PREFIX);
    assert_eq!(measured.len, 24);
    assert_eq!(measured.sha256, PREFIX_SHA);
    assert_eq!(PrefixBytes::of(LONGER).sha256, LONGER_SHA);
    assert_eq!(PrefixBytes::of(b"").sha256, EMPTY_SHA);

    let healthy = || PrefixReread {
        first: measured.clone(),
        second: measured.clone(),
    };
    let synced = PrefixSync {
        synced_len: measured.len,
    };
    let replayed = || PrefixReplay {
        replayed: measured.clone(),
    };

    let established =
        StablePrefixBarrier::establish(synced, &healthy(), &replayed()).expect("a healthy barrier");
    assert_eq!(established.boundary(), 24);
    assert_eq!(established.digest(), PREFIX_SHA);

    let mut reasons = BTreeSet::new();

    let mut moved = healthy();
    moved.second = PrefixBytes::of(LONGER);
    let error =
        StablePrefixBarrier::establish(synced, &moved, &replayed()).expect_err("boundary moved");
    let message = refusal(&error);
    assert!(
        message.contains("bytes AND boundary unchanged"),
        "{message}"
    );
    reasons.insert("boundary");

    let mut rewritten = healthy();
    rewritten.second = PrefixBytes {
        len: measured.len,
        sha256: LONGER_SHA.to_owned(),
    };
    let error = StablePrefixBarrier::establish(synced, &rewritten, &replayed())
        .expect_err("bytes changed under a stable boundary");
    let message = refusal(&error);
    assert!(message.contains("proves the prefix stable"), "{message}");
    reasons.insert("bytes");

    let error = StablePrefixBarrier::establish(
        PrefixSync {
            synced_len: measured.len - 1,
        },
        &healthy(),
        &replayed(),
    )
    .expect_err("the prefix is not synced to its boundary");
    let message = refusal(&error);
    assert!(message.contains("is not durable"), "{message}");
    reasons.insert("synced");

    let error = StablePrefixBarrier::establish(
        synced,
        &healthy(),
        &PrefixReplay {
            replayed: PrefixBytes::of(LONGER),
        },
    )
    .expect_err("the replay was of other bytes");
    let message = refusal(&error);
    assert!(message.contains("exactly the reread bytes"), "{message}");
    reasons.insert("replayed");

    assert_eq!(
        reasons.len(),
        4,
        "four predicates, four distinct refusals; a barrier that checked three would pass a \
         suite that only counted that it refused"
    );

    assert!(
        StablePrefixBarrier::establish(
            synced,
            &healthy(),
            &PrefixReplay {
                replayed: PrefixBytes {
                    len: measured.len,
                    sha256: EMPTY_SHA.to_owned(),
                },
            },
        )
        .is_err()
    );
}
