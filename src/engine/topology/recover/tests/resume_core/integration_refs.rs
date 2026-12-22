#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::runner_and_preflight::{StubAdapters, real_preflight};

pub(super) fn the_recording_refs_refuse_a_null_new_value_as_the_real_primitive_does() {
    let refs = RecordingRefs::with_log(Path::new("no-log"), RefShape::Direct, None);
    let null = "0".repeat(40);
    let error = refs
        .create_zero_old(
            &mut crate::workspace_manager::NoHooks,
            "refs/heads/upstroke/run-1",
            &null,
        )
        .expect_err("the double refuses a null new value");
    assert!(
        error.to_string().contains("null object id"),
        "the refusal must name its reason: {error}"
    );
    assert_eq!(refs.created(), Vec::<(String, String)>::new());
    assert_eq!(refs.target(), None);
    assert_eq!(
        refs.log_bytes_at_entries(),
        Vec::<Vec<u8>>::new(),
        "the funnel was not entered"
    );
}

pub(super) fn kill_after_run_started_creates_integration_ref() {
    let fixture = Fixture::healthy("ref-p78-create");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let committed = fixture.log_bytes();
    assert_eq!(
        given.refs.target(),
        None,
        "the fixture is the P6/P7 prefix: nothing created the ref"
    );

    let (result, _) = resume(&fixture, &harness, &given);
    result.expect("a resume of a run killed before P8 completes");

    assert_eq!(
        given.refs.created(),
        vec![(
            fixture.started.integration_ref.as_str().to_owned(),
            fixture.started.base_sha.as_str().to_owned(),
        )],
        "the ref is created once, at the name and base the record carries"
    );
    assert_eq!(
        create_ref_entries(&harness),
        1,
        "and the funnel was entered exactly once"
    );

    assert_eq!(
        given.refs.log_kinds_at_entries(),
        vec![vec!["run_started".to_owned()]],
        "the ref was created after a recovery event had already been appended"
    );
    assert_eq!(
        given.refs.log_bytes_at_entries(),
        vec![committed.clone()],
        "the log the funnel saw was not byte-identical to the committed prefix"
    );
    let after = fixture.log_bytes();
    assert!(
        after.len() > committed.len()
            && String::from_utf8_lossy(&after).contains("\"run_resumed\""),
        "the resume did not reach (h), so `before any recovery event` proves nothing"
    );
}

pub(super) fn a_resume_adopts_an_integration_ref_already_at_the_recorded_base() {
    {
        let fixture = Fixture::healthy("ref-p78-adopt");
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let mut given = Given::healthy(&fixture, &runtime, &certifies);
        given.refs = RecordingRefs::at(&fixture, fixture.started.base_sha.as_str());

        let (result, _) = resume(&fixture, &harness, &given);
        result.expect("present == base continues");

        assert_eq!(
            create_ref_entries(&harness),
            0,
            "the funnel was entered for a ref that was already at the base"
        );
        assert!(
            given.refs.created().is_empty(),
            "and nothing was created: {:?}",
            given.refs.created()
        );
        assert_eq!(
            given.refs.target().as_deref(),
            Some(fixture.started.base_sha.as_str()),
            "the ref still names the recorded base"
        );
    }

    {
        let fixture = Fixture::healthy("ref-p78-twice");
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(&fixture, &runtime, &certifies);

        let first = harness();
        let (result, _) = resume(&fixture, &first, &given);
        let opened = result.expect("the first resume completes").resumed.epoch;
        assert_eq!(create_ref_entries(&first), 1, "the first resume creates it");

        let second = harness();
        let (result, _) = resume(&fixture, &second, &given);
        let reopened = result.expect("the second resume completes").resumed.epoch;

        assert_eq!(
            create_ref_entries(&second),
            0,
            "the second resume entered `Ref.CreateIntegration` again; `no spend repeats` is not \
             held"
        );
        assert_eq!(
            given.refs.created().len(),
            1,
            "the ref was created twice: {:?}",
            given.refs.created()
        );
        assert!(
            reopened > opened,
            "the second resume did not open an epoch of its own ({opened} then {reopened}), so \
             it never reached the step this test is about"
        );
    }
}

pub(super) fn a_resume_refuses_an_integration_ref_at_another_sha_before_touching_anything() {
    let fixture = Fixture::healthy("ref-p78-elsewhere");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let mut given = Given::healthy(&fixture, &runtime, &certifies);
    let elsewhere = "b".repeat(40);
    given.refs = RecordingRefs::at(&fixture, &elsewhere);

    let committed = fixture.log_bytes();
    let (result, _) = resume(&fixture, &harness, &given);

    let text = message(&result.expect_err("a ref at another commit refuses"));
    assert!(
        text.contains(fixture.started.integration_ref.as_str())
            && text.contains(&elsewhere)
            && text.contains(fixture.started.base_sha.as_str()),
        "the refusal names the ref, where it is, and where the record says it should be: {text}"
    );
    assert_eq!(
        create_ref_entries(&harness),
        0,
        "the funnel was entered for a ref the step must have refused on sight"
    );
    assert!(given.refs.created().is_empty());
    assert_eq!(
        given.refs.target().as_deref(),
        Some(elsewhere.as_str()),
        "the ref was moved to make room for the run"
    );
    assert_eq!(
        fixture.log_bytes(),
        committed,
        "a P7/P8 refusal precedes every recovery event"
    );
}

pub(super) fn a_resume_refuses_a_symbolic_or_checked_out_integration_ref() {
    for (tag, shape, expected) in [
        ("symbolic", RefShape::Symbolic, "it is a symbolic ref"),
        (
            "checked-out",
            RefShape::CheckedOut,
            "it is checked out in the worktree",
        ),
    ] {
        let fixture = Fixture::healthy(&format!("ref-p78-{tag}"));
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let mut given = Given::healthy(&fixture, &runtime, &certifies);
        given.refs = RecordingRefs::shaped(&fixture, shape);

        let committed = fixture.log_bytes();
        let (result, _) = resume(&fixture, &harness, &given);

        let text = message(&result.expect_err("an unpublishable ref refuses"));
        assert!(
            text.contains(expected),
            "the refusal says which shape it found ({tag}): {text}"
        );
        assert!(
            text.contains(fixture.started.integration_ref.as_str()),
            "and names the recorded ref ({tag}): {text}"
        );
        assert_eq!(
            create_ref_entries(&harness),
            0,
            "the funnel ran for an unpublishable ref ({tag})"
        );
        assert_eq!(
            given.refs.target(),
            None,
            "and nothing was written to it ({tag})"
        );
        assert_eq!(
            given.refs.targets_read(),
            0,
            "`assert_publishable` did not refuse first: the target was read for an \
             unpublishable ref ({tag})"
        );
        assert_eq!(
            fixture.log_bytes(),
            committed,
            "a P7/P8 refusal precedes every recovery event ({tag})"
        );
    }
}

pub(super) fn the_p7_p8_step_runs_after_the_refusals_that_bound_it() {
    {
        let fixture = Fixture::build(
            "ref-p78-after-b",
            Damage {
                extra: vec![
                    dispatched(),
                    attempt_started(1),
                    attempt_finished(
                        1,
                        AttemptSettlement::Closed {
                            transition: SettlementTransition::Failed {
                                halts_run: true,
                                reason: "the ladder ran out".to_owned(),
                            },
                            lease: LeaseDisposition::PredictedReleased,
                        },
                    ),
                    run_finished(RunOutcome::Halted, Some(ALPHA)),
                ],
                ..Damage::default()
            },
        );
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(&fixture, &runtime, &certifies);

        let text = message(
            &resume(&fixture, &harness, &given)
                .0
                .expect_err("a finished run does not continue"),
        );
        assert!(text.contains("already finished"), "{text}");
        assert_eq!(
            create_ref_entries(&harness),
            0,
            "(b) refused and the ref was published anyway"
        );
        assert_eq!(given.refs.target(), None);
    }

    {
        let fixture = Fixture::healthy("ref-p78-after-c");
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let runner = RecordingRunner::failing("bash");
        let adapters = StubAdapters;
        let preflight = real_preflight(&runner, &adapters, &fixture);
        let given = Given::healthy(&fixture, &runtime, &preflight);

        let text = message(
            &resume(&fixture, &harness, &given)
                .0
                .expect_err("a failing probe refuses"),
        );
        assert!(text.contains("the recorded shell"), "{text}");
        assert_eq!(
            create_ref_entries(&harness),
            0,
            "(c) refused and the ref was published anyway"
        );
        assert_eq!(given.refs.target(), None);
    }
}

fn integration_ref_reflog(fixture: &Fixture) -> Vec<String> {
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "reflog",
            "show",
            "--format=%H",
            fixture.started.integration_ref.as_str(),
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

pub(in super::super) fn upstroke_refs_on_disk(fixture: &Fixture) -> Vec<String> {
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/upstroke/",
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

pub(in super::super) fn a_resume_over_a_creation_that_stopped_after_its_marker_was_removed_converges(
    ref_created: bool,
    tag: &str,
    before_the_resume: &dyn Fn(&Fixture),
) {
    let fixture = Fixture::healthy(tag);
    crate::workspace_manager::fixture::git(
        &fixture.repo_root,
        &["config", "core.logAllRefUpdates", "always"],
    );
    let manager = fixture.manager();
    let integration_ref = fixture.started.integration_ref.as_str().to_owned();
    // Give each target check an owned copy and keep the original SHA for the reflog.
    let base = fixture.started.base_sha.as_str().to_owned();
    let remove_marker = EffectSiteId::RunDir(RunDirSite::RemoveMarker);
    let create_ref = EffectSiteId::Ref(RefSite::CreateIntegration);
    let committed = fixture.log_bytes();
    let marker = fixture.public().join(rundir::MARKER);
    assert!(
        marker.exists(),
        "{tag}: the fixture's creator left its marker standing (P6)"
    );

    // The marker and ref hooks share a history with the test. Inspect each
    // harness under its lock only after the writers return.
    let constructed = harness();
    rundir::remove_marker(
        &fixture.public(),
        &mut rundir::HarnessHooks::new(Arc::clone(&constructed)),
    )
    .expect("P7: the creator's marker is removed through its funnel");
    if ref_created {
        ensure_integration_ref(
            &manager,
            &mut crate::workspace_manager::HarnessEffects::new(Arc::clone(&constructed)),
            &integration_ref,
            &base,
        )
        .expect("P8: the integration ref is created through its funnel");
    }
    {
        let seen = constructed.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            seen.observed(remove_marker, HookPhase::After)
                && seen.observed(create_ref, HookPhase::After) == ref_created,
            "{tag}: the prefix was built through the funnels whose phases it ends at"
        );
    }
    assert!(!marker.exists(), "{tag}: the marker is gone");
    assert_eq!(
        ref_target(&fixture, &integration_ref),
        ref_created.then(|| base.clone()),
        "{tag}: the ref exists exactly when its creation was performed"
    );
    assert_eq!(
        upstroke_refs_on_disk(&fixture),
        if ref_created {
            vec![format!("{integration_ref} {base}")]
        } else {
            Vec::new()
        },
        "{tag}: and it is the repository's own ref, as Git lists it, beside no other ref of the run"
    );
    assert!(
        !manager.execution_root().exists(),
        "{tag}: nothing the run does after its creation is on disk"
    );
    assert_eq!(
        fixture.log_bytes(),
        committed,
        "{tag}: the log is the creator's committed prefix"
    );

    before_the_resume(&fixture);
    // This process wrote the prefix above through the funnels, as the
    // creator's incarnation, and P8's ref write held the run's cleanup lease
    // here: the resume is a later incarnation's, and this process's own copies
    // of the lease are waited out first, as before every later resume, with
    // its bound and its refusal's note. Only a lease an observation finds held
    // is waited on: an observation that fails fails here at once.
    let past_bound = match await_own_lease_copies_release(&fixture) {
        Ok(()) => None,
        Err(LeaseCopyWait::PastBound(held)) => Some(held),
        Err(unobservable) => {
            panic!("{tag}: the run's cleanup lease, observed before the resume: {unobservable}")
        }
    };
    let recovery = harness();
    let (_, handle) = resume_with_real_refs(&fixture, &recovery)
        .map_err(|error| refusal_after_an_expired_wait(error, past_bound))
        .expect("the resume over the creation's prefix converges");
    drop(handle);
    assert_eq!(
        recovery
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(remove_marker, HookPhase::Before),
        0,
        "{tag}: the resume adopts the marker's removal and enters no `{remove_marker}`"
    );
    assert_eq!(
        create_ref_entries(&recovery),
        u32::from(!ref_created),
        "{tag}: the resume creates the ref only when the prefix does not hold it"
    );
    assert_eq!(
        ref_target(&fixture, &integration_ref),
        Some(base.clone()),
        "{tag}"
    );
    assert_eq!(
        upstroke_refs_on_disk(&fixture),
        vec![format!("{integration_ref} {base}")],
        "{tag}: the repository holds the run's integration ref at the recorded base, and no \
         other ref of the run"
    );
    assert_eq!(
        integration_ref_reflog(&fixture),
        vec![base],
        "{tag}: across the prefix and the resume the ref was created once, at the recorded name \
         and base"
    );
    let after = fixture.log_bytes();
    assert!(
        after.starts_with(&committed)
            && event_kinds(&after).last().map(String::as_str) == Some("run_resumed"),
        "{tag}: the resume appended its `run_resumed` after the committed prefix"
    );
    assert_replays_twice_equal(&fixture, tag);
}
