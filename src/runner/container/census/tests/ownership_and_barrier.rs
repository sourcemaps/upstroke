#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::super::{
    Ownership, PrefixBytes, PrefixReplay, PrefixReread, PrefixSync, StablePrefixBarrier,
};
use super::helpers::{
    INC_1, INC_2, INC_3, RUN_A, RUN_B, RecordingLiveness, fresh, refusal, resume,
};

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
