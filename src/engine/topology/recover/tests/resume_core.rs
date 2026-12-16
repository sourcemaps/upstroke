use super::*;

thread_local! {
    pub(super) static ABANDONED_AT: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn abandon_the_build(owner: &mut OwnerRecord) {
    ABANDONED_AT.set(Some(PathBuf::from(&owner.public_dir)));
    panic!("the build is abandoned half-way");
}

#[derive(Debug)]
struct StubAdapter;

impl AgentAdapter for StubAdapter {
    fn id(&self) -> &'static str {
        AGENT
    }

    fn probe(&self, runner: &dyn Runner) -> Result<Caps, UpstrokeError> {
        let request = crate::agent::probe_request(
            AGENT,
            CommandSpec::new("claude").arg("--version"),
            0,
            Duration::from_secs(30),
        )?;
        let output = runner.run_blocking(&request)?;
        if output.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!("`claude --version` exited {:?}", output.code),
            });
        }
        Ok(Caps {
            version: output.stdout.trim().to_owned(),
            json_output: true,
            session_resume: true,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: true,
        })
    }

    fn build(&self, _run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        Ok(CommandSpec::new("claude"))
    }

    fn parse(&self, _out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "the fixture adapter runs no attempt".to_owned(),
        })
    }
}

struct StubAdapters;

impl AdapterSource for StubAdapters {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == AGENT).then_some(&StubAdapter as &dyn AgentAdapter)
    }
}

#[test]
fn the_recording_refs_refuse_a_null_new_value_as_the_real_primitive_does() {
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

struct ArmedHooks {
    inner: HarnessTopologyHooks,
    rundir: ArmedRunDir,
}

struct ArmedRunDir {
    harness: Arc<Mutex<HookHarness>>,
    site: RunDirSite,
    phase: HookPhase,
    nth: usize,
    seen: usize,
}

impl ArmedHooks {
    fn new(
        harness: &Arc<Mutex<HookHarness>>,
        (site, phase, nth): (RunDirSite, HookPhase, usize),
    ) -> Self {
        Self {
            inner: HarnessTopologyHooks::new(Arc::clone(harness)),
            rundir: ArmedRunDir {
                harness: Arc::clone(harness),
                site,
                phase,
                nth,
                seen: 0,
            },
        }
    }
}

impl rundir::RunDirHooks for ArmedRunDir {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hook(site, phase);
        if site != EffectSiteId::RunDir(self.site) || phase != self.phase {
            return Injection::Proceed;
        }
        self.seen += 1;
        if self.seen == self.nth {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }
}

impl TopologyHooks for ArmedHooks {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn rundir::RunDirHooks {
        &mut self.rundir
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
}

fn any_lock_site_ran(harness: &Arc<Mutex<HookHarness>>) -> Vec<&'static str> {
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    LockSite::ALL
        .iter()
        .copied()
        .filter(|site| seen.touched(EffectSiteId::Lock(*site)))
        .map(LockSite::name)
        .collect()
}

#[test]
fn resume_with_explicit_private_root_mismatch_refused_before_any_lock() {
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

#[test]
fn malformed_recorded_locator_refused_before_any_lock() {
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

#[test]
fn resume_derives_private_root_from_record_when_default_changed() {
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

#[test]
fn resume_refuses_missing_private_half() {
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

#[test]
fn resume_refuses_missing_or_disagreeing_owner_record() {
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

#[test]
fn resume_refuses_commit_record_digest_mismatch() {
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

#[test]
fn resume_refuses_commit_record_digest_that_is_not_a_digest_as_malformed() {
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

#[test]
fn resume_refuses_owner_record_runner_mismatch() {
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

#[test]
fn resume_refuses_digest_mismatch() {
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

#[test]
fn resume_establishes_stable_prefix_barrier_before_any_fold_derived_effect() {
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

#[test]
fn resume_refuses_before_any_fold_derived_effect_when_prefix_sync_fails() {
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

#[test]
fn resume_finalizes_halted_then_refuses() {
    for (tag, outcome) in [
        ("halted", RunOutcome::Halted),
        ("complete", RunOutcome::Complete),
    ] {
        let planted = with_a_candidate_pin_no_crash_leaves(plant_finished_run(
            &format!("finished-{tag}"),
            outcome.clone(),
        ));
        let fixture = &planted.fixture;
        let manager = fixture.manager();
        assert!(
            planted.beta_worktree.exists()
                && manager
                    .intents()
                    .expect("intents")
                    .contains(&planted.beta_slot),
            "the closed generation's worktree and intent are what step (i) prunes ({tag})"
        );
        assert_eq!(
            ref_target(fixture, planted.candidate.candidate_ref.as_str()).as_deref(),
            Some(planted.candidate.commit_sha.as_str()),
            "the candidates ref is there before finalization ({tag})"
        );
        assert!(
            ref_target(fixture, planted.prepared_pin.as_str()).is_some(),
            "and so is the candidate-prepared pin ({tag})"
        );
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(fixture, &runtime, &certifies);

        let orphan = manager
            .execution_root()
            .join("intents")
            .join(format!(".stage-task-{}.tmp", crate::ulid::ulid()));
        crate::workspace_manager::fixture::write_file(&orphan, b"{\"half\":");
        let torn_slot = crate::engine::topology::dispatch::task_slot(
            crate::topology::registry::TaskKey(9),
            GEN,
        );
        manager
            .write_intent(&mut crate::workspace_manager::NoHooks, &torn_slot)
            .expect("the torn add's intent, durable before the add");
        let torn_path = manager.slot_path(&torn_slot);
        let torn_admin = manager.common_git_dir().join("worktrees").join(
            torn_path
                .file_name()
                .expect("a slot path has a final component"),
        );
        crate::workspace_manager::fixture::write_file(
            &torn_admin.join("locked"),
            b"initializing\n",
        );
        crate::workspace_manager::fixture::write_file(&torn_admin.join("gitdir"), b"");
        crate::workspace_manager::fixture::create_dir(&torn_path);
        let torn_before = (
            std::fs::read(torn_admin.join("locked")).expect("the torn lock"),
            std::fs::read(torn_admin.join("gitdir")).expect("the torn gitdir"),
        );
        let before = fixture.log_bytes();
        let (result, _) = resume(fixture, &harness, &given);

        let text = message(&result.expect_err("a finished run does not continue"));
        assert!(
            text.contains("already finished as"),
            "the refusal says the run is over ({tag}): {text}"
        );
        assert!(
            text.contains("finalized"),
            "and that step (b) finalized it before refusing ({tag}): {text}"
        );
        assert!(
            text.contains(match outcome {
                RunOutcome::Halted => "halted",
                _ => "complete",
            }),
            "and names the outcome ({tag}): {text}"
        );
        assert!(
            !orphan.exists(),
            "the staging orphan is reclaimed by finalization, which holds the ownership proof \
             reclaim lacks ({tag})"
        );
        assert!(
            text.contains("passed over and left as found")
                && text.contains(&torn_admin.display().to_string()),
            "the refusal names the registration finalization could not bind ({tag}): {text}"
        );
        assert!(
            !torn_path.exists(),
            "the torn add's contained checkout is reclaimed under the finalizer's proof ({tag})"
        );
        assert_eq!(
            (
                std::fs::read(torn_admin.join("locked")).expect("the torn lock stands"),
                std::fs::read(torn_admin.join("gitdir")).expect("the torn gitdir stands"),
            ),
            torn_before,
            "the registration nothing binds is left byte-identical ({tag})"
        );
        assert_eq!(
            fixture.log_bytes(),
            before,
            "finalization appends nothing: the log is byte-identical ({tag})"
        );

        let report = report_of(fixture);
        assert_eq!(report.outcome, Some(outcome.clone()), "{tag}");
        assert_eq!(
            report.runner, fixture.started.runner,
            "the report names the run's runner: kind, policy, image reference, id and digest \
             from `run_started` ({tag})"
        );
        assert_eq!(report.run_id, RUN_ID);
        {
            let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(
                seen.count(
                    EffectSiteId::RunDir(RunDirSite::WriteReport),
                    HookPhase::After
                ),
                1,
                "`RunDir.WriteReport` ran once ({tag})"
            );
            assert!(
                seen.touched(EffectSiteId::Worktree(WorktreeSite::RemoveExecutionRoot)),
                "step (vi) ran ({tag})"
            );
        }

        assert!(
            !planted.beta_worktree.exists(),
            "step (i) prunes the closed generation's worktree ({tag})"
        );
        assert!(
            !manager
                .intents()
                .expect("intents")
                .contains(&planted.beta_slot),
            "and its intent ({tag})"
        );
        assert!(
            ref_target(fixture, planted.prepared_pin.as_str()).is_none(),
            "step (iv) prunes the candidate-prepared pin ({tag})"
        );
        match outcome {
            RunOutcome::Halted => {
                assert_eq!(
                    ref_target(fixture, planted.candidate.candidate_ref.as_str()).as_deref(),
                    Some(planted.candidate.commit_sha.as_str()),
                    "Halted retains the candidates ref as forensic output (R11)"
                );
                assert_eq!(
                    report
                        .retained_candidates
                        .iter()
                        .map(|retained| (
                            retained.key,
                            retained.generation,
                            retained.candidates_ref.as_str(),
                            retained.commit_sha.as_str(),
                        ))
                        .collect::<Vec<_>>(),
                    vec![(
                        ALPHA.0,
                        GEN.0,
                        planted.candidate.candidate_ref.as_str(),
                        planted.candidate.commit_sha.as_str(),
                    )],
                    "and the report lists it with its SHA"
                );
            }
            _ => {
                assert_eq!(
                    ref_target(fixture, planted.candidate.candidate_ref.as_str()),
                    None,
                    "Complete prunes the candidates ref (step (v))"
                );
                assert!(
                    report.retained_candidates.is_empty(),
                    "and the report, written before the pruning, already describes the pruned \
                     state: {:?}",
                    report.retained_candidates
                );
            }
        }
        assert!(
            !manager.execution_root().exists(),
            "step (vi) removes the emptied execution root (R18) ({tag})"
        );
        assert!(
            manager
                .refs_under(&crate::engine::topology::candidate::run_namespace(RUN_ID))
                .expect("refs")
                .iter()
                .all(|(refname, _)| !refname.contains("/candidate-prepared/")),
            "no candidate-prepared pin survives finalization ({tag})"
        );

        let report_bytes = std::fs::read(fixture.public().join("report.json")).expect("report");
        let (again, _) = resume(fixture, &harness, &given);
        let text = message(&again.expect_err("a finalized run refuses again"));
        assert!(
            text.contains("already finished as") && text.contains("already current"),
            "the second resume finds the report current and refuses ({tag}): {text}"
        );
        assert_eq!(
            std::fs::read(fixture.public().join("report.json")).expect("report"),
            report_bytes,
            "the report is regenerated only when missing or stale ({tag})"
        );
        assert_eq!(
            harness
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .count(
                    EffectSiteId::RunDir(RunDirSite::WriteReport),
                    HookPhase::After
                ),
            2,
            "and the second resume consulted the report's sites again — the fresh branch's \
             directory barrier runs through them since round 5 — and wrote nothing: the bytes \
             above are byte-identical ({tag})"
        );
        assert_eq!(
            fixture.log_bytes(),
            before,
            "still nothing appended ({tag})"
        );
    }
}

#[test]
fn resume_rebuilds_runner_from_record_and_warns_on_config_drift() {
    let fixture = Fixture::healthy("config-drift");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let mut given = Given::healthy(&fixture, &runtime, &certifies);
    given.today.credential_volumes = [(AGENT.to_owned(), "somebody-elses-volume".to_owned())]
        .into_iter()
        .collect();
    runtime.add_volume("somebody-elses-volume");

    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a config that differs is a warning, not a refusal");

    assert!(
        recovered
            .warnings
            .iter()
            .any(|warning| warning.contains("credential volume set")),
        "the warning names which field differs: {:?}",
        recovered.warnings
    );
    let log = String::from_utf8(fixture.log_bytes()).expect("the log is utf-8");
    let resumed = log.lines().last().expect("run_resumed is last");
    assert!(
        resumed.contains(VOLUME) && !resumed.contains("somebody-elses-volume"),
        "run_resumed records the recorded runner, not today's config: {resumed}"
    );
}

#[test]
fn resume_warns_when_reference_moved_and_uses_recorded_image_id() {
    let fixture = Fixture::healthy("moved-reference");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let other = format!("sha256:{}", "3".repeat(64));
    runtime.add_image(&other, None);
    runtime.move_tag(IMAGE_REF, &other);
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a moved reference is a warning, not a refusal");

    assert!(
        recovered
            .warnings
            .iter()
            .any(|warning| warning.contains(IMAGE_REF) && warning.contains(&other)),
        "the warning names the reference and where it now points: {:?}",
        recovered.warnings
    );
    let log = String::from_utf8(fixture.log_bytes()).expect("the log is utf-8");
    let resumed = log.lines().last().expect("run_resumed is last");
    assert!(
        resumed.contains(IMAGE_ID) && !resumed.contains(&other),
        "the run continues from its recorded image id: {resumed}"
    );
}

#[test]
fn resume_refuses_by_inspection_before_any_spawn_when_runtime_image_id_or_volume_absent() {
    struct NeverRuns;

    impl RunnerPreflight for NeverRuns {
        fn certify(&self, _policy: &RunnerPolicy) -> Result<(), UpstrokeError> {
            unreachable!("an inspection refusal precedes every spawn");
        }
    }

    type Damage = fn(&FakeRuntime);
    let cases: [(&str, Damage, &str); 3] = [
        (
            "runtime",
            |runtime| runtime.set_all_unreachable(),
            "cannot be reached",
        ),
        (
            "image-id",
            |runtime| runtime.move_tag(IMAGE_REF, "sha256:absent"),
            "no longer holds the recorded image id",
        ),
        (
            "volume",
            |runtime| runtime.remove_volume(VOLUME),
            "credential volume",
        ),
    ];
    for (tag, damage, expected) in cases {
        let fixture = Fixture::healthy(&format!("inspection-{tag}"));
        let harness = harness();
        let runtime = runtime_holding_the_record();
        if tag == "image-id" {
            runtime.add_image("sha256:absent", None);
        }
        damage(&runtime);
        if tag == "image-id" {
            let fresh = FakeRuntime::new(ContainerTrace::default());
            fresh.add_image("sha256:absent", None);
            fresh.tag(IMAGE_REF, "sha256:absent");
            fresh.add_volume(VOLUME);
            let never = NeverRuns;
            let mut given = Given::healthy(&fixture, &runtime, &never);
            given.runtime = &fresh;
            let (result, _) = resume(&fixture, &harness, &given);
            let text = message(&result.expect_err("an absent recorded id refuses"));
            assert!(
                text.contains(expected) && text.contains(IMAGE_ID),
                "the refusal names the recorded id ({tag}): {text}"
            );
            continue;
        }
        let never = NeverRuns;
        let given = Given::healthy(&fixture, &runtime, &never);
        let (result, _) = resume(&fixture, &harness, &given);
        let text = message(&result.expect_err("an inspection refusal"));
        assert!(
            text.contains(expected),
            "the refusal names what could not be re-established ({tag}): {text}"
        );
    }
}

#[test]
fn resume_of_nondefault_root_run_reclaims_earlier_incarnation_intents_in_recorded_root() {
    let fixture = Fixture::healthy("earlier-incarnation");
    let harness = harness();
    let runtime = runtime_holding_the_record();

    let invocation = crate::runner::InvocationId::probe(
        crate::runner::ProbeTarget::Agent(crate::runner::AgentId::new(AGENT)),
        0,
    )
    .expect("the agent probe identity");
    let name = crate::runner::container::intent::ContainerName::new(
        fixture.repo_key.as_str(),
        RUN_ID,
        CREATOR,
        &invocation,
    )
    .expect("a container name for the creator incarnation");
    let record = crate::runner::container::intent::ContainerIntent::new(
        RUN_ID.to_owned(),
        &fixture.public(),
        CREATOR.to_owned(),
        fixture.repo_key.as_str().to_owned(),
        invocation.render(),
        crate::runner::policy::runner_policy_sha256(&fixture.started.runner),
    );
    let mut container_hooks = crate::runner::container::NoHooks;
    crate::runner::container::write_intent(
        &mut container_hooks,
        crate::topology::effects::ContainerSite::WriteIntent,
        &fixture.private_root,
        &name,
        &record,
    )
    .expect("the container funnel writes the intent");
    runtime.seed_container(
        name.as_str(),
        record.labels(&fixture.private_root),
        IMAGE_ID,
        IMAGE_ID,
        crate::runner::container::runtime::Liveness::Running,
    );

    let censused = chain_to_census(
        &fixture,
        &harness,
        &runtime,
        &IncarnationId(RESUMER.to_owned()),
    )
    .expect("the census completes");
    let report = censused.containers();

    assert_eq!(
        report.private_root, fixture.private_root,
        "the census scanned the recorded root, not today's default"
    );
    assert!(
        report
            .reclaimed
            .iter()
            .any(|entry| entry.name == name && entry.incarnation == CREATOR),
        "the creator incarnation's container is dead by construction and is reclaimed: {:?}",
        report.reclaimed
    );
    assert!(
        !runtime
            .container_names()
            .contains(&name.as_str().to_owned()),
        "and it is gone from the runtime"
    );
}

#[test]
fn resume_reclaims_a_provable_husk_beside_the_run_and_retains_a_possibly_committed_one() {
    const RECLAIMED: &str = "01KZTHUSK00000000000000002";
    const RETAINED: &str = "01KZTKEEP00000000000000003";

    let fixture = Fixture::healthy("husk-beside");
    let harness = harness();
    let runtime = runtime_holding_the_record();

    let reclaimed = plant_husk(&fixture, RECLAIMED, false);
    let retained = plant_husk(&fixture, RETAINED, true);
    let retained_before = tree_bytes(&retained.private);
    assert!(
        !retained_before.is_empty(),
        "the retained husk must have a private half, or its comparison proves nothing"
    );

    let censused = chain_to_census(
        &fixture,
        &harness,
        &runtime,
        &IncarnationId(RESUMER.to_owned()),
    )
    .expect("the census completes");
    let report = censused.run_dirs();

    assert_eq!(
        report
            .of(RECLAIMED)
            .expect("the provable husk is censused")
            .outcome,
        RunDirOutcome::ReclaimedBothHalves,
        "a resume reclaims under the ownership proof; it does not merely report"
    );
    assert!(!reclaimed.private.exists(), "the private half is gone");
    assert!(!reclaimed.public.exists(), "and so is the public directory");

    let private_at = first_observation(
        &harness,
        EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk),
    )
    .expect("the private half went through the proof-token funnel");
    let public_at = first_observation(&harness, EffectSiteId::RunDir(RunDirSite::RemovePublicHusk))
        .expect("and the public directory through its own");
    assert!(
        private_at < public_at,
        "the private half first ({private_at}), the public directory with the marker last \
         ({public_at})"
    );

    assert_eq!(
        report
            .of(RETAINED)
            .expect("the retained husk is censused")
            .outcome,
        RunDirOutcome::Retained(RetainReason::PossiblyCommitted),
    );
    assert_eq!(
        tree_bytes(&retained.private),
        retained_before,
        "nothing private that carries a commit record is deleted by any census"
    );
    assert!(retained.public.exists(), "nor is its public half");

    assert_eq!(
        report
            .of(RUN_ID)
            .expect("the resuming run is censused too")
            .outcome,
        RunDirOutcome::RepairedStaleMarker,
    );
    assert!(!fixture.public().join(rundir::MARKER).exists());
    assert!(fixture.log().exists(), "and the run itself is untouched");
}

#[test]
fn resume_completes_past_a_husk_whose_private_half_cannot_be_removed() {
    const STUCK: &str = "01AAAASTUCK000000000000000";
    assert!(STUCK < RUN_ID, "the husk must sort before this run's id");

    let fixture = Fixture::healthy("husk-unreclaimable");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let stuck = plant_husk(&fixture, STUCK, false);
    let before = tree_bytes(&stuck.private);
    assert!(
        !before.is_empty(),
        "the husk must have a private half, or its comparison proves nothing"
    );
    assert!(
        fixture.public().join(rundir::MARKER).exists(),
        "this run's own stale marker must be there, or the second claim is vacuous"
    );

    let mut hooks = ArmedHooks::new(
        &harness,
        (RunDirSite::RemovePrivateHusk, HookPhase::Before, 1),
    );
    let (outcome, _) = resume_with(&fixture, &mut hooks, &given);

    let (_, handle) = outcome.expect("a husk beside the run cannot end the resume");

    assert!(stuck.public.exists(), "the public half was removed anyway");
    assert!(
        stuck.public.join(rundir::MARKER).exists(),
        "`.creating` is the private half's only locator and it is gone"
    );
    assert_eq!(
        tree_bytes(&stuck.private),
        before,
        "the arming is `Before`, so the removal never ran"
    );

    assert!(
        !fixture.public().join(rundir::MARKER).exists(),
        "the own-run stale-marker repair was skipped because a husk sorting \
         earlier could not be reclaimed"
    );
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        seen.touched(EffectSiteId::RunDir(RunDirSite::RemoveMarker)),
        "recovery step (a1)'s own repair never reached its funnel"
    );
    assert!(
        !seen.touched(EffectSiteId::RunDir(RunDirSite::RemovePublicHusk)),
        "the public half was removed after the private removal refused, which \
         orphans the private half permanently"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
}

#[test]
fn the_resume_census_reports_the_husk_it_could_not_reclaim() {
    const STUCK: &str = "01AAAASTUCK000000000000000";

    let fixture = Fixture::healthy("husk-unreclaimable-report");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let stuck = plant_husk(&fixture, STUCK, false);

    let mut hooks = ArmedHooks::new(
        &harness,
        (RunDirSite::RemovePrivateHusk, HookPhase::Before, 1),
    );
    let censused = chain_to_census_with(
        &fixture,
        &mut hooks,
        &runtime,
        &IncarnationId(RESUMER.to_owned()),
    )
    .expect("the census completes over a husk it could not reclaim");
    let report = censused.run_dirs();

    let entry = report.of(STUCK).expect("the husk is still an entry");
    let RunDirOutcome::Unreclaimable { step, detail } = &entry.outcome else {
        panic!("the failure is not an outcome: {:?}", entry.outcome);
    };
    assert_eq!(*step, FailedStep::PrivateHalf);
    assert!(!detail.is_empty(), "the error was dropped");
    assert!(
        !entry.outcome.deleted_a_private_half(),
        "a removal that returned an error claims the half is gone"
    );
    assert!(
        entry.outcome.may_have_deleted_a_private_half(),
        "a removal that may have emptied the tree reports it untouched"
    );
    assert_eq!(
        entry.locator.as_deref(),
        Some(stuck.private.as_path()),
        "retained and reported **with its locator**"
    );
    assert_eq!(report.unreclaimable().len(), 1);

    assert_eq!(
        report
            .of(RUN_ID)
            .expect("the resuming run is censused too")
            .outcome,
        RunDirOutcome::RepairedStaleMarker,
    );
}

#[test]
fn resume_refused_while_reaper_hold_observed_then_succeeds() {
    let fixture = Fixture::healthy("reaper-hold");

    #[cfg(unix)]
    {
        let cleanup = fixture.public().join("cleanup.lock");
        mkdir(&cleanup);
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let certifies = AlwaysCertifies;
        let given = Given::healthy(&fixture, &runtime, &certifies);
        let started = std::time::Instant::now();
        let (result, _) = resume(&fixture, &harness, &given);
        let refused_after = started.elapsed();
        let text = message(&result.expect_err("a surviving reaper hold refuses"));
        assert!(
            text.contains("still has a process of its own alive"),
            "the refusal names the hold it observed: {text}"
        );
        assert!(
            refused_after < Duration::from_secs(5),
            "a first resume never waits for a hold it observes: refused after {refused_after:?}"
        );
        assert!(
            harness
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observed(
                    EffectSiteId::Lock(LockSite::ObserveCleanupHold),
                    HookPhase::Before
                ),
            "R28 is observed, never owned — and the site says so"
        );
        rundir::remove_public_husk(&cleanup, &mut NoHooks).expect("the reaper released its hold");
    }

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume_holding(&fixture, &harness, &given);
    let (_, handle) = result.expect("with no hold observed, the resume proceeds");
    let seen = harness.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        seen.observed(
            EffectSiteId::Lock(LockSite::ObserveCleanupHold),
            HookPhase::Before
        ),
        "the hold is observed on every resume, not only when one is held"
    );
    assert!(
        seen.observed(
            EffectSiteId::Lock(LockSite::AcquireWorktree),
            HookPhase::Before
        ) && seen.observed(EffectSiteId::Lock(LockSite::AcquireRun), HookPhase::Before),
        "and both R17 holds were taken"
    );
    assert!(
        seen.observed(
            EffectSiteId::Lock(LockSite::ProbeCleanupExclusive),
            HookPhase::Before
        ) && seen.observed(
            EffectSiteId::Lock(LockSite::ProbeCleanupExclusive),
            HookPhase::After
        ),
        "and the run lock's exclusive cleanup probe was taken and given back"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the resume");
}

#[test]
fn resume_clears_budget_stop_and_wakes_deferred() {
    let fixture = Fixture::build(
        "budget-stop",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Deferred {
                            defers: 1,
                            reason: "the pool was exhausted".to_owned(),
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
                budget_exceeded(0),
            ],
            ..Damage::default()
        },
    );

    let before = replayed(&fixture);
    assert!(
        before.budget_stop().is_some(),
        "the fixture must carry a stop, or this test proves nothing"
    );
    assert_eq!(
        before.task_state(ALPHA),
        Some(TaskState::Deferred),
        "and a deferred task"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a budget-stopped run resumes");

    assert!(recovered.resumed.budget_stop_cleared);
    assert_eq!(
        recovered.resumed.epoch, 1,
        "the resume opens the next epoch"
    );
    let after = replayed(&fixture);
    assert!(
        after.budget_stop().is_none(),
        "the stop belongs to the epoch that hit the old ceiling"
    );
    assert_eq!(
        after.task_state(ALPHA),
        Some(TaskState::Pending),
        "and every Deferred task is woken by the resume"
    );
}

#[test]
fn steps_d_and_e_reach_every_generation_not_the_first() {
    const BETA: TaskKey = TaskKey(1);

    let fixture = Fixture::build(
        "loops-reach-every",
        Damage {
            two_tasks: true,
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Retained {
                        retained_session: SessionId("alpha-session".to_owned()),
                        retained_incarnation: Epoch(0),
                    },
                ),
                for_task(BETA, "beta", dispatched()),
                for_task(BETA, "beta", attempt_started(1)),
                for_task(
                    BETA,
                    "beta",
                    attempt_finished(
                        1,
                        AttemptSettlement::Retained {
                            retained_session: SessionId("beta-session".to_owned()),
                            retained_incarnation: Epoch(0),
                        },
                    ),
                ),
            ],
            ..Damage::default()
        },
    );

    let before = replayed(&fixture);
    assert!(
        before.ready_retry(ALPHA) && before.ready_retry(BETA),
        "both tasks must be retryable before the resume, or a `.take(1)` would \
         pass this test by accident"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a run with two retained sessions resumes");

    assert_eq!(
        recovered.retained_closed, 2,
        "step (e) closed {} of two retained generations — a loop that stops at \
         the first leaves the rest holding their entitlements for the whole run",
        recovered.retained_closed
    );

    let after = replayed(&fixture);
    for (key, name) in [(ALPHA, "alpha"), (BETA, "beta")] {
        assert!(
            !after.ready_retry(key),
            "{name}'s retained generation survived the resume"
        );
    }
    assert_replays_twice_equal(&fixture, "loops-reach-every");
}

/// `T-ATTEMPT.resume_action`: "the task worktree scrubbed with force". Step
/// (d) closes the interrupted attempt's generation; the worktree that
/// generation owned (R9) goes with the close.
#[test]
fn an_interrupted_attempts_worktree_and_intent_are_reclaimed_by_recovery() {
    let fixture = Fixture::build(
        "interrupted-worktree-reclaimed",
        Damage {
            open_generation: true,
            extra: vec![attempt_started(1)],
            ..Damage::default()
        },
    );
    let worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    assert!(
        worktree.exists()
            && fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&slot),
        "the dead incarnation left the in-flight attempt's worktree and intent"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a run with an in-flight attempt resumes");
    assert_eq!(
        recovered.interrupted, 1,
        "(d) settles the attempt interrupted"
    );
    assert_eq!(
        replayed(&fixture).task_state(ALPHA),
        Some(TaskState::Pending),
        "and the task returns to Pending for a fresh generation"
    );
    assert!(
        !worktree.exists()
            && !fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&slot),
        "the closed generation's worktree and intent are reclaimed (worktree={}, intent={})",
        worktree.exists(),
        fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&slot)
    );
}

/// PR #249's adequacy review, finding 4's second half. Recovery stops right
/// after its closing append is durable — `attempt_interrupted` for an
/// in-flight attempt, `generation_closed` for a retained generation — and
/// before the scrub. The next recovery finds the generation already `Closed`,
/// so neither (d) nor (e) selects it: the reclaim has to be derived from the
/// durable closed state itself, or the checkout and intent outlive every
/// later resume ([`reclaim_closed_generations`]).
fn a_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next(retained: bool) {
    let fixture = Fixture::build(
        if retained {
            "retained-close-then-death"
        } else {
            "interrupted-close-then-death"
        },
        Damage {
            two_tasks: true,
            ..Damage::default()
        },
    );
    let (rejection, repair) = plant_rejected_repair(&fixture);
    let worktree = plant_repair_worktree(&fixture, repair, rejection.rejecting_head.as_str());
    let slot = crate::engine::topology::dispatch::task_slot(repair, GEN);
    let mut planted = vec![
        repair_dispatched(&rejection, repair, GEN),
        repair_attempt_started(repair, 1),
    ];
    if retained {
        planted.push(for_task(
            repair,
            "repair",
            attempt_finished(1, retained_by_the_creator("retained-session")),
        ));
    }
    append_events(&fixture, &planted);
    let has_intent = || {
        fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&slot)
    };
    assert!(worktree.exists() && has_intent());
    let expected = if retained {
        "generation_closed"
    } else {
        "attempt_interrupted"
    };

    // The first recovery: its closing append returns an error at `Synced`,
    // so the close is durable and nothing after the append runs.
    let first = harness();
    first
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Synced,
            InjectionMode::ErrorReturn,
        )
        .expect("Event.Append has a Synced point");
    let mut first_hooks = HarnessTopologyHooks::new(Arc::clone(&first));
    let Err(error) = resume_as(
        &fixture,
        RESUMER,
        &runtime_holding_the_record(),
        &mut first_hooks,
    ) else {
        panic!("the first recovery stops at its durable close append");
    };
    assert!(
        error.to_string().contains(expected),
        "the interruption is the {expected} append: {error}"
    );
    let closed = replayed(&fixture);
    assert!(
        matches!(
            closed
                .task(repair)
                .expect("the repair")
                .generations
                .first()
                .expect("its generation")
                .class,
            crate::topology::fold::GenerationClass::Closed
        ),
        "the close is durable"
    );
    assert!(
        worktree.exists() && has_intent(),
        "and the interruption precedes the scrub"
    );

    // The next recovery has nothing in flight and nothing retained to close,
    // and reclaims the closed generation's checkout and intent all the same.
    let removes = |harness: &Arc<Mutex<HookHarness>>| {
        harness
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(
                EffectSiteId::Worktree(WorktreeSite::Remove),
                HookPhase::After,
            )
    };
    let second = harness();
    let mut second_hooks = HarnessTopologyHooks::new(Arc::clone(&second));
    let (recovered, handle) = resume_as(
        &fixture,
        RESUMER,
        &runtime_holding_the_record(),
        &mut second_hooks,
    )
    .expect("the next recovery resumes");
    assert_eq!(recovered.interrupted, 0, "(d) closes nothing");
    assert_eq!(recovered.retained_closed, 0, "(e) closes nothing");
    drop(handle);
    assert!(
        !worktree.exists() && !has_intent(),
        "{expected}: a durable close whose scrub never ran is reclaimed by the next recovery \
         from the closed state (worktree={}, intent={})",
        worktree.exists(),
        has_intent()
    );

    assert!(
        removes(&second) >= 1,
        "the reclaim went through `Worktree.Remove`, as every scrub does"
    );

    // A third recovery finds nothing left to reclaim — not the closed
    // generation's checkout and nothing else — so the reclaim was complete.
    // (The second also finished the promotions the interrupted first never
    // reached, step (f), which is why its removals are not counted exactly.)
    let third = harness();
    let mut third_hooks = HarnessTopologyHooks::new(Arc::clone(&third));
    let (_, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut third_hooks,
    )
    .expect("another complete resume");
    drop(handle);
    assert_eq!(
        removes(&third),
        0,
        "after the reclaim a further recovery removes no worktree at all"
    );
    assert!(!worktree.exists() && !has_intent());
}

#[test]
fn an_interrupted_attempts_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next() {
    a_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next(false);
}

#[test]
fn a_retained_generations_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next() {
    a_reclaim_the_closing_recovery_never_reached_is_finished_by_the_next(true);
}

#[test]
fn retry_refused_after_resume() {
    let fixture = Fixture::build(
        "retained-retry",
        Damage {
            extra: vec![
                dispatched(),
                attempt_started(1),
                attempt_finished(
                    1,
                    AttemptSettlement::Retained {
                        retained_session: SessionId("session-of-the-dead-incarnation".to_owned()),
                        retained_incarnation: Epoch(0),
                    },
                ),
            ],
            ..Damage::default()
        },
    );

    let before = replayed(&fixture);
    assert!(
        before.ready_retry(ALPHA),
        "before the resume the retained generation is retryable, or this test proves nothing"
    );

    let retained_worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    let retained_slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let recovered = result.expect("a run with a retained session resumes");

    assert_eq!(
        recovered.retained_closed, 1,
        "step (e) closes every RetainedIdle generation"
    );
    let after = replayed(&fixture);
    assert!(
        !after.ready_retry(ALPHA),
        "the retained session is gone, so there is no same-session retry to take"
    );
    assert!(
        !retained_worktree.exists()
            && !fixture
                .manager()
                .intents()
                .expect("intents")
                .contains(&retained_slot),
        "an ordinary generation (e) closes is reclaimed like a repair's: the class, not \
         the instance the review walked (worktree={}, intent={})",
        retained_worktree.exists(),
        fixture
            .manager()
            .intents()
            .expect("intents")
            .contains(&retained_slot)
    );
    let refused = after
        .plan_transition(&event(attempt_started(2)))
        .expect_err("a retry into a closed generation is refused");
    assert!(
        format!("{refused}").contains("generation"),
        "the refusal is about the generation: {refused}"
    );
    assert_replays_twice_equal(&fixture, "retained-retry");
}

/// Rows 9 and 10 of Gate 5's audit, `Worktree.Verify` before and after: the retry row's prefix
/// built as a crash leaves it. A stepping incarnation has always resumed once (the creator never
/// steps), so the run is resumed first — the creator's marker removed, the execution root and the
/// integration ref created, `run_resumed` durable, the handle released — and only then does the
/// dead incarnation's work go in: the dispatch at the recorded base, the attempt, and its
/// settlement retained for that incarnation's epoch, with the attempt's worktree standing at the
/// base and the worker's edit staged in it (R9). The next resume closes the retained generation
/// at step (e), reclaims the worktree and its intent through their own funnels, verifies nothing
/// and repairs nothing else, and its first step runs a fresh generation to an accepted attempt.
#[test]
fn a_retained_generation_left_by_a_dead_incarnation_is_closed_by_the_next_resume_and_its_worktree_reclaimed()
 {
    use crate::topology::events::GenerationCloseReason;
    use crate::topology::fold::GenerationClass;
    use crate::workspace_manager::fixture::{git, git_out, write_file};

    let tag = "retained-idle-exact";
    let fixture = Fixture::healthy(tag);
    let marker = fixture.public().join(rundir::MARKER);
    {
        let (_, handle) = resume_as(
            &fixture,
            RESUMER,
            &runtime_holding_the_record(),
            &mut HarnessTopologyHooks::new(harness()),
        )
        .expect("the run's first resume");
        drop(handle);
    }
    assert!(
        !marker.exists() && fixture.manager().execution_root().is_dir(),
        "{tag}: the first resume removed the creator's marker and created the execution root"
    );
    let epoch = replayed(&fixture)
        .epoch()
        .expect("a resumed run has an epoch");
    assert_eq!(
        epoch,
        Epoch(1),
        "{tag}: one resume, so the retaining incarnation is epoch 1"
    );
    let planted = durable_kinds(&fixture).len();

    append_events(
        &fixture,
        &[
            dispatched_at(&fixture.base_sha),
            attempt_started(1),
            attempt_finished(
                1,
                AttemptSettlement::Retained {
                    retained_session: SessionId("session-of-the-dead-incarnation".to_owned()),
                    retained_incarnation: epoch,
                },
            ),
        ],
    );
    let retained_worktree = plant_task_worktree(&fixture, ALPHA, fixture.base_sha.as_str());
    write_file(
        &retained_worktree.join("worker.txt"),
        b"the worker's edit\n",
    );
    git(&retained_worktree, &["add", "--", "worker.txt"]);
    let edit = git(&retained_worktree, &["hash-object", "worker.txt"]);
    let retained_slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let manager = fixture.manager();
    assert!(
        replayed(&fixture).ready_retry(ALPHA),
        "{tag}: the retained generation is retryable by the incarnation that retained it, or the \
         close below closes nothing"
    );
    assert!(
        retained_worktree.is_dir()
            && registered_with_git(&manager, &retained_worktree)
            && manager.intents().expect("intents").contains(&retained_slot),
        "{tag}: the dead incarnation left the retained generation's worktree, registered with \
         Git, and its intent"
    );
    assert!(
        !crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&edit),
        "{tag}: R9: the retained worktree's index keeps the staged edit reachable"
    );
    assert!(
        !rundir::is_running(&fixture.public()),
        "{tag}: no process holds the run"
    );

    let observed = harness();
    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&observed));
    let (recovered, handle) = resume_as(
        &fixture,
        "01KZTCCCCCCCCCCCCCCCCCCCCC",
        &runtime_holding_the_record(),
        &mut hooks,
    )
    .expect("the next incarnation resumes");
    assert_eq!(
        recovered.retained_closed, 1,
        "{tag}: step (e) closes the retained generation"
    );
    assert_eq!(recovered.interrupted, 0, "{tag}: nothing is in flight");
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "task_dispatched",
            "attempt_started",
            "attempt_finished",
            "generation_closed",
            "run_resumed",
        ],
        "{tag}: the close is appended by the recovery, before its `run_resumed`"
    );
    let closed = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("parses")
        .into_iter()
        .find_map(|event| match event.body {
            TopologyEventBody::GenerationClosed { data } if data.key == ALPHA => Some(data),
            _ => None,
        })
        .expect("the generation is closed");
    assert_eq!(
        closed.reason,
        GenerationCloseReason::ResumeDiscardsRetainedSession,
        "{tag}: the session died with its incarnation"
    );
    let after = replayed(&fixture);
    assert!(
        !after.ready_retry(ALPHA),
        "{tag}: the retained session is gone, so there is no retry to verify a worktree for"
    );
    assert_eq!(
        after
            .task(ALPHA)
            .and_then(|task| task.generations.first())
            .map(|generation| generation.class.clone()),
        Some(GenerationClass::Closed),
        "{tag}"
    );
    assert!(
        !retained_worktree.exists()
            && !registered_with_git(&manager, &retained_worktree)
            && !manager.intents().expect("intents").contains(&retained_slot),
        "{tag}: the closed generation's worktree is reclaimed with the close, its Git \
         registration and its intent with it"
    );
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .contains(&edit)
            && git_out(&fixture.repo_root, &["cat-file", "-e", &edit])
                .status
                .success(),
        "{tag}: R27: the scrub released the staged edit to Git, neither adopted nor deleted"
    );
    {
        let seen = observed.lock().unwrap_or_else(PoisonError::into_inner);
        for phase in [HookPhase::Before, HookPhase::After] {
            assert!(
                seen.observed(EffectSiteId::Worktree(WorktreeSite::Remove), phase)
                    && seen.observed(EffectSiteId::Worktree(WorktreeSite::RemoveIntent), phase),
                "{tag}: the reclaim went through the worktree's own funnels ({phase})"
            );
        }
        assert!(
            !seen.observed(
                EffectSiteId::Worktree(WorktreeSite::Verify),
                HookPhase::Before
            ),
            "{tag}: the resume verifies nothing: a retained generation is closed, never retried"
        );
        assert_eq!(
            seen.count(
                EffectSiteId::RunDir(RunDirSite::RemoveMarker),
                HookPhase::Before
            ),
            0,
            "{tag}: the prefix carries no marker for the resume to remove"
        );
        assert_eq!(
            seen.count(
                EffectSiteId::Worktree(WorktreeSite::CreateExecutionRoot),
                HookPhase::Before
            ),
            0,
            "{tag}: nor a missing execution root to recreate"
        );
    }
    assert_replays_twice_equal(&fixture, tag);

    let runner = RecordingRunner::editing();
    let driven = drive_handle(
        &fixture,
        handle,
        &DriveSeams::default(),
        1,
        &runner,
        &mut hooks,
    );
    drop(hooks);
    assert!(
        matches!(
            driven.progress.first(),
            Some(Ok(Progress::Settled {
                key: ALPHA,
                accepted: true,
                ..
            }))
        ),
        "{tag}: the next generation's attempt is accepted: {:?}",
        driven
            .progress
            .iter()
            .map(progress_shape)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        kinds_after(&fixture, planted),
        vec![
            "task_dispatched",
            "attempt_started",
            "attempt_finished",
            "generation_closed",
            "run_resumed",
            "task_dispatched",
            "attempt_started",
            "candidate_prepared",
            "task_candidate_created",
        ],
        "{tag}: the close, then a fresh generation's whole attempt"
    );
    assert_eq!(
        repair_dispatches(&driven.log, ALPHA)
            .iter()
            .map(|dispatched| dispatched.generation)
            .collect::<Vec<_>>(),
        vec![GEN, GenerationId(1)],
        "{tag}: a closed generation is never retried; the task opens its next one"
    );
    assert_replays_twice_equal(&fixture, &format!("{tag}: after the next step"));
}

#[test]
fn run_resumed_records_identical_runner_identity() {
    let fixture = Fixture::healthy("identical-runner");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let (result, _) = resume(&fixture, &harness, &given);
    result.expect("the healthy resume completes");

    let bytes = fixture.log_bytes();
    let events = TopologyFold::parse_log(&bytes).expect("the log parses");
    let resumed = events
        .iter()
        .rev()
        .find_map(|event| match &event.body {
            TopologyEventBody::RunResumed { data } => Some(data.clone()),
            _ => None,
        })
        .expect("the log ends with a run_resumed");

    assert_eq!(
        fixture.started.runner.difference(&resumed.runner),
        None,
        "the incarnation established exactly the recorded runner"
    );
    assert_eq!(resumed.incarnation.0, RESUMER, "and recorded its own id");
    assert_eq!(
        resumed.probed_agents, fixture.started.probed_agents,
        "and the agents its pre-flight certified"
    );
}

#[test]
fn forged_run_resumed_with_different_runner_identity_refused_on_replay() {
    let fixture = Fixture::healthy("forged-runner");
    let mut forged = fixture.started.runner.clone();
    if let Some(image) = forged.image.as_mut() {
        image.id = format!("sha256:{}", "9".repeat(64));
    }
    let mut warnings = Vec::new();
    let mut log =
        EventLog::open(EventSite::OpenLog, &fixture.log(), &mut warnings).expect("the log reopens");
    let (line, _) = TopologyLine::round_trip(&event(TopologyEventBody::RunResumed {
        data: Box::new(RunResumed4 {
            incarnation: IncarnationId(RESUMER.to_owned()),
            runner: forged,
            probed_agents: vec![AGENT.to_owned()],
            upstroke_version: env!("CARGO_PKG_VERSION").to_owned(),
        }),
    }))
    .expect("the forged event serializes — the wire format is not the check");
    log.append_topology(EventSite::Append, &line)
        .expect("nothing stops a forged line reaching the file");
    drop(log);

    let bytes = fixture.log_bytes();
    let events = TopologyFold::parse_log(&bytes).expect("the forged log still parses");
    let error = TopologyFold::replay(fixture.inputs(), &events)
        .expect_err("the checked fold refuses the forged identity");
    assert!(
        format!("{error}").contains("image id"),
        "the refusal names which field moved: {error}"
    );

    let harness = harness();
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume(&fixture, &harness, &given);
    let text = message(&result.expect_err("the barrier refuses a forged prefix"));
    assert!(
        text.contains(BarrierStep::CheckedReplay.name()),
        "the refusal names the barrier step: {text}"
    );
}

#[test]
fn resume_after_append_error_follows_surviving_prefix() {
    let fixture = Fixture::healthy("append-error");
    let first = harness();
    first
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Synced,
            InjectionMode::ErrorReturn,
        )
        .expect("the Synced point supports an error return");
    let runtime = runtime_holding_the_record();
    let certifies = AlwaysCertifies;
    let given = Given::healthy(&fixture, &runtime, &certifies);

    let lines_before = fixture.log_bytes().iter().filter(|b| **b == b'\n').count();
    let (result, _) = resume(&fixture, &first, &given);
    let text = message(&result.expect_err("an errored append ends the command"));
    assert!(
        text.contains(crate::events::log::INJECTED_PREFIX),
        "the error is the funnel's own: {text}"
    );
    assert!(
        !text.contains(crate::events::log::POISONED_PREFIX),
        "the command ended at the errored append; it did not attempt a second one: {text}"
    );
    let lines_after = fixture.log_bytes().iter().filter(|b| **b == b'\n').count();
    assert_eq!(
        lines_after,
        lines_before + 1,
        "the line is durable — this is the after-append order of T-APPEND (e-s)"
    );

    assert!(text.contains(RUN_ID), "the report names the run: {text}");
    assert!(
        text.contains("run_resumed"),
        "and the event kind whose outcome is unknown: {text}"
    );
    assert!(
        text.contains("Event.Append"),
        "and the site it was filed at: {text}"
    );
    assert!(
        text.contains("the proven prefix contains the line"),
        "and whether the proven prefix contains the line. Present here, and asserted as the \
         sentence rather than as \"some outcome\": the injection is at `Synced`, after the bytes \
         reached the file, so a protocol that reported `absent` would be wrong in the direction \
         that loses a durable transition: {text}"
    );
    assert!(
        text.contains("resumable"),
        "and the run is reported resumable, which is what makes ending here safe: {text}"
    );

    let seen = first.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        seen.count(EffectSiteId::Event(EventSite::OpenLog), HookPhase::Before),
        2,
        "`Event.OpenLog` twice: recovery step (a1)'s barrier, then the protocol's reopen after \
         the failed append. Once means no reopen happened and the outcome was never established."
    );
    assert_eq!(
        seen.count(
            EffectSiteId::Event(EventSite::ProvePrefixStable),
            HookPhase::Before
        ),
        2,
        "and the stable-prefix barrier is re-established over the reopened log before anything is \
         reported"
    );
    assert_eq!(
        seen.count(EffectSiteId::Event(EventSite::Append), HookPhase::Before),
        1,
        "and the append itself is never retried"
    );
    drop(seen);

    let second = harness();
    let runtime = runtime_holding_the_record();
    let given = Given::healthy(&fixture, &runtime, &certifies);
    let (result, _) = resume_holding(&fixture, &second, &given);
    let (recovered, handle) =
        result.expect("the next resume establishes its own barrier and continues");
    assert_eq!(
        recovered.resumed.epoch, 2,
        "the surviving prefix already carried one resume, so this is the second epoch"
    );
    assert!(
        first_observation(&second, EffectSiteId::Event(EventSite::ProvePrefixStable)).is_some(),
        "and it proved the prefix before acting on it"
    );
    assert_log_replays_twice_equal(&fixture, Some(&handle.fold), "after the next resume");
}

#[test]
fn an_append_error_during_recovery_cancels_the_reservation_and_every_running_invocation() {
    let fixture = Fixture::healthy("append-error-ledgers");
    let harness = harness();
    harness
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .arm(
            EffectSiteId::Event(EventSite::Append),
            SubEffectPoint::Synced,
            InjectionMode::ErrorReturn,
        )
        .expect("the Synced point supports an error return");
    let runtime = runtime_holding_the_record();
    let incarnation = IncarnationId(RESUMER.to_owned());

    let censused =
        chain_to_census(&fixture, &harness, &runtime, &incarnation).expect("the census completes");
    let rebuilt = RunnerRebuilt::rebuild(censused, &container_selection(), Some(&runtime))
        .expect("the recorded runner rebuilds by inspection");
    let certified =
        PreflightCertified::certify(rebuilt, &AlwaysCertifies).expect("the pre-flight certifies");

    let mut reservations = Reservations::new();
    reservations
        .take(ALPHA, ReservationKind::Dispatch)
        .expect("a provisional reservation is held");
    let mut invocations = InvocationLedger::new();
    let invocation = crate::runner::InvocationId::probe(crate::runner::ProbeTarget::Shell, 11)
        .expect("an invocation identity");
    invocations
        .register(&invocation)
        .expect("and one invocation is running");
    assert!(
        !reservations.is_empty() && invocations.running().len() == 1,
        "the ledgers must be non-empty, or this test proves nothing"
    );

    let mut hooks = HarnessTopologyHooks::new(Arc::clone(&harness));
    let mut warnings = Vec::new();
    let mut context = EmitContext {
        clock: &Frozen,
        hooks: &mut hooks,
        inputs: fixture.inputs(),
        reservations: &mut reservations,
        invocations: &mut invocations,
        warnings: &mut warnings,
    };
    let error = run_resumed(certified, &mut context, &incarnation)
        .expect_err("the injected append error ends the command");
    let text = message(&error);
    assert!(
        text.contains(crate::events::log::INJECTED_PREFIX),
        "the report carries the funnel's own error as its cause: {text}"
    );

    assert!(
        reservations.is_empty(),
        "obligation (2): whatever reservation was held is cancelled"
    );
    assert!(
        reservations.balances(),
        "and the reservation ledger balances — taken once, cancelled once"
    );
    assert_eq!(
        invocations.cancelled(),
        1,
        "obligation (3): every still-running invocation is cancelled"
    );
    assert!(
        invocations.running().is_empty() && invocations.balances(),
        "and the invocation ledger balances: no entry is left running"
    );
}

fn real_preflight<'a>(
    runner: &'a dyn Runner,
    adapters: &'a StubAdapters,
    fixture: &Fixture,
) -> RunPreflight<'a> {
    RunPreflight::new(
        runner,
        adapters,
        ShellKind::Bash,
        &fixture.repo_root,
        fixture.started.probed_agents.clone(),
    )
}

#[test]
fn resume_refuses_by_preflight_probe_when_shell_or_cli_fails_before_any_recovery_event() {
    for (tag, program, expected) in [
        ("shell", "bash", "the recorded shell"),
        ("cli", "claude", "the `claude-code` CLI"),
    ] {
        let fixture = Fixture::healthy(&format!("probe-{tag}"));
        let harness = harness();
        let runtime = runtime_holding_the_record();
        let runner = RecordingRunner::failing(program);
        let adapters = StubAdapters;
        let preflight = real_preflight(&runner, &adapters, &fixture);
        let given = Given::healthy(&fixture, &runtime, &preflight);

        let before = fixture.log_bytes();
        let (result, _) = resume(&fixture, &harness, &given);

        let text = message(&result.expect_err("a failing probe refuses"));
        assert!(
            text.contains(expected),
            "the refusal names what did not answer ({tag}): {text}"
        );
        assert!(
            text.contains(IMAGE_REF),
            "and the image it was probed inside ({tag}): {text}"
        );
        assert_eq!(
            fixture.log_bytes(),
            before,
            "a probe refusal precedes every recovery event ({tag})"
        );
        assert!(
            preflight.ledgers_balance(),
            "every probe invocation is settled and every slot released ({tag}); still running: \
             {:?}",
            preflight.running()
        );
        let programs: Vec<String> = runner
            .requests()
            .into_iter()
            .map(|request| request.command.program)
            .collect();
        if tag == "shell" {
            assert_eq!(
                programs,
                vec!["bash".to_owned()],
                "no agent is probed after the shell fails"
            );
        } else {
            assert_eq!(
                programs,
                vec!["bash".to_owned(), "claude".to_owned()],
                "the shell probe runs first and the agent probe second"
            );
        }
    }
}

#[test]
fn ledgers_empty_after_resume() {
    let fixture = Fixture::healthy("ledgers-empty");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let runner = RecordingRunner::default();
    let adapters = StubAdapters;
    let preflight = real_preflight(&runner, &adapters, &fixture);
    let given = Given::healthy(&fixture, &runtime, &preflight);

    let (result, _) = resume(&fixture, &harness, &given);
    result.expect("the healthy resume completes");

    assert!(
        preflight.ledgers_balance(),
        "R3 and R4 balance at the end of the pre-flight"
    );
    assert!(
        preflight.running().is_empty(),
        "no invocation is still registered as running: {:?}",
        preflight.running()
    );
    let roles: Vec<(String, bool)> = runner
        .requests()
        .into_iter()
        .map(|request| {
            (
                request.command.program.clone(),
                crate::engine::topology::identity::is_slotted(&request.invocation),
            )
        })
        .collect();
    assert_eq!(
        roles,
        vec![("bash".to_owned(), false), ("claude".to_owned(), true)],
        "the shell probe is non-slotted and the agent probe is slotted"
    );
    assert!(crate::engine::topology::identity::Reservations::new().is_empty());
    assert!(crate::engine::topology::identity::SlotTable::new().is_empty());
    assert!(crate::engine::topology::identity::InvocationLedger::new().balances());
}

struct ProbeContainerRunner<'a> {
    runtime: &'a dyn ContainerRuntime,
    private_root: PathBuf,
    run_dir: PathBuf,
    repo_key: String,
    incarnation: String,
    policy_digest: String,
    failing: String,
}

impl crate::runner::contract::tests::InlineRunner for ProbeContainerRunner<'_> {
    fn run_inline(&self, request: &RunnerRequest) -> Result<ProcessOutput, RunnerError> {
        use crate::runner::container::intent::{ContainerIntent, ContainerName};
        use crate::runner::container::runtime::CreateSpec;
        use crate::runner::container::{
            GitViewRequest, NoHooks as ContainerNoHooks, launch, release,
        };

        let name = ContainerName::new(
            &self.repo_key,
            RUN_ID,
            &self.incarnation,
            &request.invocation,
        )
        .map_err(|error| RunnerError::never_started(&request.invocation, error))?;
        let intent = ContainerIntent::new(
            RUN_ID.to_owned(),
            &self.run_dir,
            self.incarnation.clone(),
            self.repo_key.clone(),
            request.invocation.render(),
            self.policy_digest.clone(),
        );
        let plan = crate::runner::container::LaunchPlan {
            private_root: self.private_root.clone(),
            name: name.clone(),
            invocation: request.invocation.clone(),
            intent: intent.clone(),
            spec: CreateSpec {
                name: name.as_str().to_owned(),
                image_id: IMAGE_ID.to_owned(),
                labels: intent.labels(&self.private_root),
                mounts: Vec::new(),
                env: Vec::new(),
                command: std::iter::once(request.command.program.clone())
                    .chain(request.command.args.iter().cloned())
                    .collect(),
                workdir: Some("/".to_owned()),
                read_only_root: true,
                user: None,
                open_stdin: false,
            },
            view: GitViewRequest {
                path: crate::runner::container::exec::view_dir(&self.private_root, &name),
                workspace: request.workspace.clone(),
                head: None,
            },
        };
        let mut hooks = ContainerNoHooks;
        let view = DisposableDirView::new(ContainerTrace::off());
        let launched = launch(&mut hooks, self.runtime, &view, &plan)
            .map_err(|error| RunnerError::never_started(&request.invocation, error))?;
        let code = if request.command.program == self.failing {
            127
        } else {
            0
        };
        release(
            &mut hooks,
            self.runtime,
            &view,
            &self.private_root,
            &launched,
        )
        .map_err(|error| RunnerError::unresolved(&request.invocation, error))?;
        Ok(ProcessOutput {
            code: Some(code),
            stdout: String::new(),
            stderr: "the recorded shell is not in this image".to_owned(),
            duration: Duration::from_millis(1),
            timed_out: false,
            output_limited: false,
        })
    }
}

#[test]
fn resume_preflight_probe_containers_reclaimed_after_refusal() {
    let fixture = Fixture::healthy("probe-reclaim");
    let harness = harness();
    let runtime = runtime_holding_the_record();
    let runner = ProbeContainerRunner {
        runtime: &runtime,
        private_root: fixture.private_root.clone(),
        run_dir: fixture.public(),
        repo_key: fixture.repo_key.as_str().to_owned(),
        incarnation: RESUMER.to_owned(),
        policy_digest: crate::runner::policy::runner_policy_sha256(&fixture.started.runner),
        failing: "bash".to_owned(),
    };
    let adapters = StubAdapters;
    let preflight = real_preflight(&runner, &adapters, &fixture);
    let given = Given::healthy(&fixture, &runtime, &preflight);

    let before = fixture.log_bytes();
    let (result, _) = resume(&fixture, &harness, &given);

    let text = message(&result.expect_err("a shell that fails inside the image refuses"));
    assert!(text.contains("the recorded shell"), "{text}");
    assert_eq!(
        fixture.log_bytes(),
        before,
        "the refusal precedes every recovery event"
    );
    assert!(
        runtime.container_names().is_empty(),
        "every probe container is reclaimed: {:?}",
        runtime.container_names()
    );
    assert!(
        crate::runner::container::list_intents(&fixture.private_root)
            .expect("the namespace scans")
            .is_empty(),
        "and its intent went with it"
    );
    assert!(
        preflight.ledgers_balance(),
        "and the probe invocations are settled: {:?}",
        preflight.running()
    );
}

#[test]
fn kill_after_run_started_creates_integration_ref() {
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

#[test]
fn a_resume_adopts_an_integration_ref_already_at_the_recorded_base() {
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

#[test]
fn a_resume_refuses_an_integration_ref_at_another_sha_before_touching_anything() {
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

#[test]
fn a_resume_refuses_a_symbolic_or_checked_out_integration_ref() {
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

#[test]
fn the_p7_p8_step_runs_after_the_refusals_that_bound_it() {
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
