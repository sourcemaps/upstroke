#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

fn any_lock_site_ran(harness: &Arc<Mutex<HookHarness>>) -> Vec<&'static str> {
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    LockSite::ALL
        .iter()
        .copied()
        .filter(|site| seen.touched(EffectSiteId::Lock(*site)))
        .map(LockSite::name)
        .collect()
}

pub(super) fn resume_with_explicit_private_root_mismatch_refused_before_any_lock() {
    let fixture = Fixture::healthy("explicit-root");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let mut given = Given::healthy(&fixture, &runtime, &certifies);
    given.explicit_root = Some(fixture.root.join("somewhere-else"));

    let (outcome, _) = resume(&fixture, &harness, &given);

    let error = outcome.expect_err("a root the run did not record is refused");
    let text = message(&error);
    assert!(
        text.contains(&fixture.private_root.display().to_string()),
        "the refusal must name the recorded root: {text}"
    );
    assert!(
        text.contains("somewhere-else"),
        "the refusal must name the root that was asked for: {text}"
    );
    assert!(
        any_lock_site_ran(&harness).is_empty(),
        "a refusal at (a0) precedes Lock.AcquireWorktree, so no R17 hold is taken: {:?}",
        any_lock_site_ran(&harness)
    );
    assert!(
        !fixture.worktree_lock_file().exists(),
        "no R25 lock file is created by a refusal that precedes the acquisition"
    );
}

/// The recorded root is compared as the log spells it, and only the given one's
/// links are resolved. So a recorded link that leads to the given root now is
/// refused, and the two controls are the two ways a given root is accepted.
pub(super) fn a_given_private_root_is_compared_with_the_recorded_one_as_that_is_written() {
    use crate::workspace_manager::fixture::link_directory;

    // The links lie in a tree of their own, because the log names one before the fixture exists.
    let tree = fixture_tree("compared-root-links");
    let recording = |tag: &str, root: &std::path::Path| {
        let locator = root.join("runs").join(RUN_ID);
        Fixture::build(
            tag,
            Damage {
                locator: Some(
                    locator
                        .to_str()
                        .expect("the scratch path is UTF-8")
                        .to_owned(),
                ),
                ..Damage::default()
            },
        )
    };

    let recorded_link = tree.path().join("recorded-link");
    let fixture = recording("compared-recorded-link", &recorded_link);
    link_directory(&fixture.private_root, &recorded_link);
    assert_eq!(
        std::fs::canonicalize(&recorded_link).expect("the recorded link resolves"),
        std::fs::canonicalize(&fixture.private_root).expect("the given root resolves"),
        "the premise: the recorded root is a link to the given one"
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let mut given = Given::healthy(&fixture, &runtime, &certifies);
    given.explicit_root = Some(fixture.private_root.clone());

    let (outcome, _) = resume(&fixture, &harness, &given);

    match outcome.expect_err("a recorded link is not the folder it leads to") {
        UpstrokeError::Refused { message } => assert_eq!(
            message,
            format!(
                "run `{RUN_ID}` records its private folder under `{}`, and the private root \
                 given is `{}`. A run goes on only in the folder it recorded. That path is \
                 compared as it is written, and no link on it is followed. No lock is held, \
                 and nothing was created or changed.",
                recorded_link.display(),
                fixture.private_root.display()
            ),
            "the refusal names both roots and says how they are compared"
        ),
        other => panic!("refused for another reason: {other}"),
    }
    assert!(
        any_lock_site_ran(&harness).is_empty(),
        "the refusal at (a0) precedes every lock: {:?}",
        any_lock_site_ran(&harness)
    );
    assert!(
        !fixture.worktree_lock_file().exists(),
        "no R25 lock file is created by a refusal that precedes the acquisition"
    );

    let accepted = fixture
        .derive(Some(&recorded_link))
        .expect("the recorded root, given as the log spells it, is accepted");
    assert_eq!(
        accepted.private_root(),
        recorded_link,
        "the run goes on under the root it recorded"
    );

    let folder = tree.path().join("recorded-folder");
    mkdir(&folder);
    let recorded = std::fs::canonicalize(&folder).expect("the recorded folder resolves");
    let given_link = tree.path().join("given-link");
    link_directory(&folder, &given_link);
    assert_ne!(
        given_link, recorded,
        "the premise: the given root is spelled otherwise than the recorded one"
    );
    let accepted = recording("compared-given-link", &recorded)
        .derive(Some(&given_link))
        .expect("a given link that leads to the recorded root is accepted");
    assert_eq!(
        accepted.private_root(),
        recorded,
        "the run goes on under the root it recorded"
    );
}

/// A given root whose links form a loop leads nowhere, and that is not the answer that the run
/// recorded another folder.
#[cfg(unix)]
pub(super) fn a_given_private_root_that_cannot_be_resolved_is_an_io_error_and_not_a_refusal() {
    let fixture = Fixture::healthy("given-root-loop");
    let looped = fixture.root.join("looped");
    crate::workspace_manager::fixture::link_directory(&looped, &looped);
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let mut given = Given::healthy(&fixture, &runtime, &certifies);
    given.explicit_root = Some(looped.clone());

    let (outcome, _) = resume(&fixture, &harness, &given);

    match outcome.expect_err("a given root that cannot be resolved is not the recorded one") {
        UpstrokeError::Io { path, .. } => {
            assert_eq!(path, looped, "the error names the given root")
        }
        other => panic!("the given root was compared although it cannot be resolved: {other}"),
    }
    assert!(
        any_lock_site_ran(&harness).is_empty(),
        "the error at (a0) precedes every lock: {:?}",
        any_lock_site_ran(&harness)
    );
    assert!(
        !fixture.worktree_lock_file().exists(),
        "no R25 lock file is created by an error that precedes the acquisition"
    );
}

/// A given root that is a link whose target is away answers "not found", and that is not the answer
/// that the run recorded another folder either, with an ending after it or without.
#[cfg(unix)]
pub(super) fn a_given_private_root_that_leads_nowhere_is_an_io_error_and_not_another_root() {
    let fixture = Fixture::healthy("given-root-away");
    let link = fixture.root.join("link");
    crate::workspace_manager::fixture::link_directory(&fixture.root.join("away"), &link);
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let mut given = Given::healthy(&fixture, &runtime, &certifies);
    for ending in ["", "/", "/."] {
        given.explicit_root = Some(format!("{}{ending}", link.display()).into());

        let (outcome, _) = resume(&fixture, &harness, &given);

        match outcome.expect_err("a given root that leads nowhere is not the recorded one") {
            UpstrokeError::Io { path, .. } => assert_eq!(path, link, "the error names the link"),
            other => panic!("ending `{ending}`: it was taken for another root: {other}"),
        }
    }
    assert!(
        any_lock_site_ran(&harness).is_empty(),
        "the error at (a0) precedes every lock: {:?}",
        any_lock_site_ran(&harness)
    );
    assert!(
        !fixture.worktree_lock_file().exists(),
        "no R25 lock file is created by an error that precedes the acquisition"
    );
}

pub(super) fn malformed_recorded_locator_refused_before_any_lock() {
    for (tag, locator) in [
        ("no-runs", format!("/tmp/upstroke-pr7e-root/{RUN_ID}")),
        (
            "wrong-tail",
            "/tmp/upstroke-pr7e-root/runs/another".to_owned(),
        ),
        (
            "escapes",
            format!("/tmp/upstroke-pr7e-root/runs/other/../runs/{RUN_ID}"),
        ),
    ] {
        let fixture = Fixture::build(
            &format!("locator-{tag}"),
            Damage {
                locator: Some(locator.clone()),
                ..Damage::default()
            },
        );
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(&fixture, &runtime, &certifies);

        let (outcome, _) = resume(&fixture, &harness, &given);

        let error = outcome.expect_err("a locator of another shape is refused");
        let text = message(&error);
        assert!(
            text.contains(&locator) && text.contains("is not of the shape"),
            "the refusal must quote the locator it refused ({tag}): {text}"
        );
        assert!(
            any_lock_site_ran(&harness).is_empty(),
            "no R17 hold is taken for a locator refusal ({tag}): {:?}",
            any_lock_site_ran(&harness)
        );
        assert!(
            !fixture.worktree_lock_file().exists(),
            "no R25 lock file is created for a locator refusal ({tag})"
        );
    }
}

pub(super) fn resume_derives_private_root_from_record_when_default_changed() {
    let fixture = Fixture::healthy("nondefault-root");
    let root = fixture.derive(None).expect("(a0) derives");

    let canonical =
        |path: &std::path::Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    assert_eq!(
        canonical(root.private_root()),
        canonical(&fixture.private_root),
        "the authorized root is the one `run_started.private_dir` names"
    );
    assert_ne!(
        root.private_root(),
        rundir::default_private_root(),
        "the fixture must not accidentally be the default root, or this test proves nothing"
    );
    assert_eq!(root.run_id(), RUN_ID);
    assert_eq!(root.first_line(), fixture.first_line.as_slice());
}

pub(super) fn resume_refuses_missing_private_half() {
    let fixture = Fixture::build(
        "no-private-half",
        Damage {
            no_private_half: true,
            ..Damage::default()
        },
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);

    let text = message(&outcome.expect_err("a missing private half refuses"));
    assert!(
        text.contains("is not recreated"),
        "the refusal says the half is not recreated: {text}"
    );
    assert!(
        !fixture.private_root.join("runs").join(RUN_ID).exists(),
        "the private half must still be absent: nothing recreates it"
    );
}

/// The folder above the private half is here a link to itself, so nobody can say whether the
/// private half is there.
#[cfg(unix)]
pub(super) fn a_private_half_that_cannot_be_looked_at_under_the_locks_is_an_io_error() {
    let fixture = Fixture::build(
        "looped-private-half",
        Damage {
            no_private_half: true,
            ..Damage::default()
        },
    );
    let runs = fixture.private_root.join("runs");
    crate::workspace_manager::fixture::link_directory(&runs, &runs);
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);

    match outcome.expect_err("a private half that cannot be looked at is not a missing one") {
        UpstrokeError::Io { path, source } => {
            assert_eq!(
                path,
                fixture.private(),
                "the error names the private folder"
            );
            assert_ne!(
                source.kind(),
                std::io::ErrorKind::NotFound,
                "the error is the one the file system gave: {source}"
            );
        }
        other => panic!("the private half was taken for a missing one: {other}"),
    }
}

/// A link whose target is away stands above the private half, and then in place of its owner record.
/// Either is there again once the target is back, so neither is a missing one.
#[cfg(unix)]
pub(super) fn a_private_half_behind_a_link_that_leads_nowhere_is_an_io_error_under_the_locks() {
    for (at_the_record, damage) in [
        (
            false,
            Damage {
                no_private_half: true,
                ..Damage::default()
            },
        ),
        (
            true,
            Damage {
                no_owner_record: true,
                ..Damage::default()
            },
        ),
    ] {
        let fixture = Fixture::build(&format!("private-away-{at_the_record}"), damage);
        let link = if at_the_record {
            fixture.private().join(crate::rundir::OWNER_RECORD)
        } else {
            fixture.private_root.join("runs")
        };
        crate::workspace_manager::fixture::link_directory(&fixture.root.join("away"), &link);
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(&fixture, &runtime, &certifies);

        let (outcome, _) = resume(&fixture, &harness, &given);

        match outcome.expect_err("what a link that leads nowhere hides is not missing") {
            UpstrokeError::Io { path, .. } => assert_eq!(path, link, "the error names the link"),
            other => panic!("{} was taken for a missing one: {other}", link.display()),
        }
    }
}

/// The recorded private half is a link here, and the half it leads to holds every record that
/// proves the run. The look under the locks follows the link at no spelling of the recorded path.
#[cfg(unix)]
pub(super) fn a_link_in_place_of_the_private_half_is_refused_under_the_locks_however_the_recorded_path_ends()
 {
    for ending in ["", "/", "//", "/.", "/./"] {
        // The link lies in a tree of its own, because the log names it before the fixture exists.
        let tree = fixture_tree("linked-half-link");
        let runs = tree.path().join("runs");
        let link = runs.join(RUN_ID);
        let fixture = Fixture::build(
            "linked-half",
            Damage {
                locator: Some(format!("{}{ending}", link.display())),
                ..Damage::default()
            },
        );
        mkdir(&runs);
        crate::workspace_manager::fixture::link_directory(&fixture.private(), &link);
        let before = fixture.log_bytes();
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(&fixture, &runtime, &certifies);

        let (outcome, _) = resume(&fixture, &harness, &given);

        let text = match outcome {
            Ok(_) => panic!("ending `{ending}`: the resume followed the link and went on"),
            Err(refused) => message(&refused),
        };
        assert!(
            text.contains(&format!(
                "records its private half at `{}` and there is no directory there",
                link.display()
            )),
            "ending `{ending}`: {text}"
        );
        assert!(
            !any_lock_site_ran(&harness).is_empty(),
            "ending `{ending}`: the premise: this is the look under the locks"
        );
        assert!(
            fixture.log_bytes() == before,
            "ending `{ending}`: the refused resume wrote the log"
        );
    }
}

pub(super) fn resume_refuses_missing_or_disagreeing_owner_record() {
    let cases: Vec<(&str, Damage, &str)> = vec![
        (
            "absent",
            Damage {
                no_owner_record: true,
                ..Damage::default()
            },
            "owner.json",
        ),
        (
            "run-id",
            Damage {
                owner: Some(|owner| owner.run_id = "01KZTPR7E00000000000000009".to_owned()),
                ..Damage::default()
            },
            "run id",
        ),
        (
            "repo-key",
            Damage {
                owner: Some(|owner| owner.repo_key = "0123456789abcdef".to_owned()),
                ..Damage::default()
            },
            "repo key",
        ),
        (
            "public-dir",
            Damage {
                owner: Some(|owner| owner.public_dir = "/elsewhere/runs/x".to_owned()),
                ..Damage::default()
            },
            "public directory",
        ),
        (
            "incarnation",
            Damage {
                owner: Some(|owner| owner.incarnation = RESUMER.to_owned()),
                ..Damage::default()
            },
            "incarnation",
        ),
    ];
    for (tag, damage, expected) in cases {
        let fixture = Fixture::build(&format!("owner-{tag}"), damage);
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(&fixture, &runtime, &certifies);

        let (outcome, _) = resume(&fixture, &harness, &given);

        let text = message(&outcome.expect_err("a disagreeing owner record refuses"));
        assert!(
            text.contains(expected),
            "the refusal for `{tag}` must name `{expected}`: {text}"
        );
        let private = fixture.private_root.join("runs").join(RUN_ID);
        assert!(
            !private.join("questions").exists() && !private.join("report.json").exists(),
            "a record refusal precedes every private write ({tag})"
        );
    }
}

pub(super) fn resume_refuses_commit_record_digest_mismatch() {
    let fixture = Fixture::build(
        "commit-digest",
        Damage {
            commit: Some(|commit| {
                commit.run_started_sha256 = format!("sha256:{}", "0".repeat(64));
            }),
            ..Damage::default()
        },
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);

    let text = message(&outcome.expect_err("a commit record that names another line refuses"));
    let actual = rundir::run_started_sha256(&fixture.first_line);
    assert!(
        text.contains(&format!("sha256:{}", "0".repeat(64))) && text.contains(&actual),
        "the refusal quotes what the record says and what the line digests: {text}"
    );
    assert!(
        !harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .touched(EffectSiteId::Event(EventSite::OpenLog)),
        "a commit-record refusal is at (a) and precedes the barrier's Event.OpenLog"
    );
}

pub(super) fn resume_refuses_commit_record_digest_that_is_not_a_digest_as_malformed() {
    let fixture = Fixture::build(
        "commit-digest-malformed",
        Damage {
            commit: Some(|commit| {
                commit.run_started_sha256 = "refs/heads/master".to_owned();
            }),
            ..Damage::default()
        },
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);

    let text = message(&outcome.expect_err("a commit record whose digest is a ref name refuses"));
    assert!(
        text.contains("malformed") && text.contains("is not a `sha256:` digest"),
        "the refusal calls the record malformed, naming the field's shape: {text}"
    );
    assert!(
        text.contains("refs/heads/master"),
        "the refusal quotes the value the record holds: {text}"
    );
    let actual = rundir::run_started_sha256(&fixture.first_line);
    assert!(
        !text.contains("moved") && !text.contains(&actual),
        "a value that is not a digest is not reported as a digest that moved: {text}"
    );
    assert!(
        !harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .touched(EffectSiteId::Event(EventSite::OpenLog)),
        "a malformed commit record is refused at (a), before the barrier's Event.OpenLog"
    );
}

pub(super) fn resume_refuses_owner_record_runner_mismatch() {
    let fixture = Fixture::build(
        "owner-runner",
        Damage {
            owner: Some(|owner| {
                if let Some(image) = owner.runner.image.as_mut() {
                    image.reference = "ghcr.io/example/another:9.9".to_owned();
                }
            }),
            ..Damage::default()
        },
    );
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (outcome, _) = resume(&fixture, &harness, &given);

    let text = message(&outcome.expect_err("a runner the two records disagree on refuses"));
    assert!(
        text.contains("image reference"),
        "the refusal names which field moved: {text}"
    );
    assert!(
        !harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .touched(EffectSiteId::Event(EventSite::OpenLog)),
        "the runner comparison is at (a), before the barrier"
    );
}

pub(super) fn resume_refuses_digest_mismatch() {
    let fixture = Fixture::healthy("digest-mismatch");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let mut given = Given::healthy(&fixture, &runtime, &certifies);
    given.inputs.normalized_plan_digest = "sha256:not-the-recorded-one".to_owned();

    let before = fixture.log_bytes();
    let (outcome, _) = resume(&fixture, &harness, &given);

    let text = message(&outcome.expect_err("a moved plan digest refuses"));
    assert!(
        text.contains(BarrierStep::CheckedReplay.name()),
        "the refusal names the barrier step: {text}"
    );
    assert!(
        text.contains("normalized plan"),
        "and the digest that disagreed: {text}"
    );
    assert_eq!(
        fixture.log_bytes(),
        before,
        "a barrier refusal appends nothing"
    );
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        !seen.touched(EffectSiteId::RunDir(RunDirSite::RemoveMarker)),
        "no census effect follows a refused replay"
    );
}

pub(super) fn resume_establishes_stable_prefix_barrier_before_any_fold_derived_effect() {
    let fixture = Fixture::healthy("barrier-order");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    assert_eq!(
        rundir::run_dir_names(&fixture.repo_root),
        vec![RUN_ID.to_owned()],
        "the anchor is the census's first effect only while this run's \
         directory is the only one in the tree"
    );

    let (outcome, _) = resume_holding(&fixture, &harness, &given);
    let (_, handle) = outcome.expect("the healthy resume completes");

    let marker = first_observation(&harness, EffectSiteId::RunDir(RunDirSite::RemoveMarker))
        .expect("the census removes this run's stale marker");
    let open = first_observation(&harness, EffectSiteId::Event(EventSite::OpenLog))
        .expect("Event.OpenLog ran");
    let proven = first_observation(&harness, EffectSiteId::Event(EventSite::ProvePrefixStable))
        .expect("Event.ProvePrefixStable ran");
    let append = first_observation(&harness, EffectSiteId::Event(EventSite::Append))
        .or_else(|| first_observation(&harness, EffectSiteId::Event(EventSite::AppendFirst)));

    assert!(
        open < marker,
        "Event.OpenLog ({open}) before the census ({marker})"
    );
    assert!(
        proven < marker,
        "Event.ProvePrefixStable ({proven}) before the census ({marker})"
    );
    if let Some(append) = append {
        assert!(
            proven < append,
            "the barrier ({proven}) before every recovery event ({append}) — O33 and O18"
        );
    }
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        seen.reached_point(
            EffectSiteId::Event(EventSite::OpenLog),
            SubEffectPoint::SyncPrefix,
            InjectionMode::ErrorReturn
        ),
        "the SyncPrefix point is consulted, which is what makes it armable"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
}

pub(super) fn resume_refuses_before_any_fold_derived_effect_when_prefix_sync_fails() {
    let fixture = Fixture::healthy("sync-fails");
    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::OpenLog),
            SubEffectPoint::SyncPrefix,
            InjectionMode::ErrorReturn,
        )
        .expect("SyncPrefix supports an error return");
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let before = fixture.log_bytes();
    let (outcome, _) = resume(&fixture, &harness, &given);

    let text = message(&outcome.expect_err("a failed SyncPrefix refuses"));
    assert!(
        text.contains(BarrierStep::SyncPrefix.name()),
        "the refusal names the failed step: {text}"
    );
    assert_eq!(fixture.log_bytes(), before, "no append handle was used");
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        !seen.touched(EffectSiteId::RunDir(RunDirSite::RemoveMarker)),
        "no census reclaim follows a failed sync"
    );
    assert!(
        !seen.touched(EffectSiteId::Event(EventSite::Append)),
        "and no recovery event"
    );
}

pub(in super::super) fn run_an_error_after_the_logs_torn_tail_is_truncated_refuses_the_resume_before_any_effect_and_the_next_resume_converges()
 {
    use crate::topology::effects::{EntryPhase, ResourceRow};

    let tag = "open-log-truncate-error";
    let fixture = Fixture::healthy(tag);
    let planted = the_runs_first_resume_by_an_incarnation_that_then_dies(&fixture, tag);
    let committed = fixture.log_bytes();
    crate::workspace_manager::fixture::write_file(
        &fixture.log(),
        &[
            committed.as_slice(),
            b"{\"ts\":\"2026-08-23T09:41".as_slice(),
        ]
        .concat(),
    );
    let site = EffectSiteId::Event(EventSite::OpenLog);
    let point = SubEffectPoint::TruncateTornTail;
    let mode = InjectionMode::ErrorReturn;
    assert_eq!(
        site.semantics(EntryPhase::Point { point, mode }).rows,
        vec![ResourceRow::R21],
        "{tag}"
    );
    assert_the_creation_prefix_is_complete(&fixture, tag);

    // Each resume shares a harness with its observer. Lock only to arm the
    // fault or inspect coverage, never across the resume itself.
    let faulted = harness();
    faulted
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(site, point, mode)
        .expect("TruncateTornTail supports an error return");
    let text = message(
        &resume_with_real_refs(&fixture, &faulted)
            .map(|_| ())
            .expect_err("the error after the truncation refuses the resume"),
    );
    assert!(
        text.contains(point.name()) && text.contains("the run is resumable"),
        "{tag}: the write command refuses resumably, naming the point: {text}"
    );
    assert_eq!(
        fixture.log_bytes(),
        committed,
        "{tag}: the unterminated final line is truncated and nothing is appended"
    );
    {
        let seen = faulted.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(site, HookPhase::Point { point, mode }),
            "{tag}: the armed point fired"
        );
        assert!(
            !seen.touched(EffectSiteId::Event(EventSite::ProvePrefixStable))
                && !seen.touched(EffectSiteId::RunDir(RunDirSite::RemoveMarker))
                && !seen.touched(EffectSiteId::Event(EventSite::Append)),
            "{tag}: no proof, no census effect and no recovery event follow the refusal"
        );
        let beyond_the_open: Vec<EffectSiteId> = seen
            .coverage()
            .iter()
            .map(|observation| observation.site)
            .filter(|site| {
                !matches!(
                    site,
                    EffectSiteId::Lock(_) | EffectSiteId::Event(EventSite::OpenLog)
                )
            })
            .collect();
        assert!(
            beyond_the_open.is_empty(),
            "{tag}: the refused resume entered nothing but its locks and the open: \
             {beyond_the_open:?}"
        );
    }

    let observed = harness();
    let (_, handle) =
        resume_with_real_refs(&fixture, &observed).expect("the next resume converges");
    drop(handle);
    assert_no_repair_of_the_creation_prefix(&observed, tag);
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(site, HookPhase::After)
                && seen.observed(
                    EffectSiteId::Event(EventSite::ProvePrefixStable),
                    HookPhase::After
                ),
            "{tag}: the next open repeats the barrier"
        );
        assert!(
            !seen.reached_point(site, point, mode),
            "{tag}: the truncation the refused open made stands, so nothing is truncated again"
        );
    }
    assert!(
        fixture.log_bytes().starts_with(&committed),
        "{tag}: the committed prefix survives"
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec!["run_resumed"],
        "{tag}: the next resume appends after the committed prefix"
    );
    assert_replays_twice_equal(&fixture, tag);
}
