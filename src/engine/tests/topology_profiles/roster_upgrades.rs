#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use super::*;
#[cfg(unix)]
use crate::agent::codex::fixture::{ConfiguredCodex, Roster};

#[cfg(unix)]
struct RosterAdapters<'a> {
    worker: &'a dyn AgentAdapter,
    codex: &'a ConfiguredCodex,
}

#[cfg(unix)]
impl AdapterSource for RosterAdapters<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        if id == self.worker.id() {
            Some(self.worker)
        } else {
            self.codex.get(id)
        }
    }
}

#[cfg(unix)]
pub(super) fn run_a_roster_upgrade_preserves_sequential_review_identity_until_a_compatible_retry() {
    for (schema, recorded) in [(3, true), (2, true), (2, false)] {
        let (tree, repo) = temp_engine_repo("roster-resume");
        seed(
            &repo,
            "## Work\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
            Some(&format!(
                "{FRONTIER_IMPLEMENTS_CONFIG}\n[interaction]\nmode = \"never\"\n"
            )),
        );
        let codex = ConfiguredCodex::new(&tree.path().join("codex"));
        let initial_worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
        let initial = run_with(
            &options(&repo),
            &RosterAdapters {
                worker: &initial_worker,
                codex: &codex,
            },
        )
        .expect("a compatible run parks with an independent reviewer");
        assert_eq!(initial.outcome(), RunOutcome::Parked);
        let paths = paths_of(&repo, &initial.run_id);
        let original = events::recorded_reviews(&events_of(&repo, &initial.run_id))
            .cloned()
            .expect("review plan recorded");
        assert_eq!(
            original
                .alternative
                .as_ref()
                .map(|binding| binding.model.as_str()),
            Some("gpt-6-astra")
        );
        if schema == 2 {
            rewrite_run_started_as_schema_two_missing_review_fields(
                &paths,
                &["pass_timeout_secs", "enabled", "alternative_available"],
            );
            if !recorded {
                strip_run_started_field(&paths, "reviews");
            }
        }

        let before = fs::read(paths.events()).expect("persisted run");
        let called = codex.calls();
        let worker = CountedStub::new();
        let mut outside_the_tests = resume_options(&repo, &initial.run_id);
        outside_the_tests.legacy_resume = false;
        for listed in [Roster::Full, Roster::ReviewerMissing]
            .into_iter()
            .chain(Roster::WITH_THE_REVIEWER)
        {
            codex.roster(listed);
            let error = resume_with(
                &outside_the_tests,
                &RosterAdapters {
                    worker: &worker,
                    codex: &codex,
                },
            )
            .expect_err("no build outside the tests goes on with an old log")
            .to_string();
            let case = format!("schema {schema}, recorded {recorded}, {listed:?}");
            assert!(error.contains("Start a new run"), "{case}: {error}");
            assert_eq!(
                fs::read(paths.events()).expect("unchanged log"),
                before,
                "{case}"
            );
            assert_eq!(worker.asked(), (0, 0), "{case}: no probe and no build");
            assert_eq!(codex.calls(), called, "{case}: the CLI is not called");
        }

        codex.roster(Roster::Full);
        let retry_worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
        let answer = || {
            ScriptedAnswers::new(vec![Answer::Answered {
                text: "continue with the original plan".to_owned(),
            }])
        };
        let retry = resume_harness(
            &resume_options(&repo, &initial.run_id),
            &Harness {
                adapters: &RosterAdapters {
                    worker: &retry_worker,
                    codex: &codex,
                },
                answers: Some(&answer()),
                sleeper: None,
            },
        )
        .expect("the test field and the full roster permit the original plan");
        assert_eq!(retry.outcome(), RunOutcome::Parked);
        let established = events::recorded_complete_reviews(&events_of(&repo, &initial.run_id))
            .cloned()
            .expect("the retry records complete review identity");
        assert_eq!(established, original);
        let completed = resume_harness(
            &resume_options(&repo, &initial.run_id),
            &Harness {
                adapters: &RosterAdapters {
                    worker: &worker,
                    codex: &codex,
                },
                answers: Some(&answer()),
                sleeper: None,
            },
        )
        .expect("subsequent full-roster resume replays the preserved plan");
        assert_eq!(completed.outcome(), RunOutcome::Complete);
        assert_eq!(task(&completed, "t1").review_models, ["gpt-6-astra"]);
        assert!(codex.calls().contains("--model gpt-6-astra"));
        assert_eq!(
            events::recorded_complete_reviews(&events_of(&repo, &initial.run_id)),
            Some(&original)
        );
    }
}

#[cfg(unix)]
pub(super) fn run_unrelated_codex_unavailability_keeps_the_sequential_optional_alternative_fallback()
 {
    for (listed, reviewer) in [
        (Roster::UnrelatedFailure, "claude-opus-5"),
        (Roster::Malformed, "claude-opus-5"),
        (Roster::Absent, "claude-opus-5"),
        (Roster::EarlierModelMissing, "gpt-6-astra"),
        (Roster::EarlierEffortMissing, "gpt-6-astra"),
        (Roster::ReviewerMissing, "gpt-6-astra"),
    ] {
        let (tree, repo) = temp_engine_repo("roster-optional");
        seed(
            &repo,
            "## Work\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
            Some(&format!(
                "{FRONTIER_IMPLEMENTS_CONFIG}\n[interaction]\nmode = \"never\"\n"
            )),
        );
        let codex = ConfiguredCodex::new(&tree.path().join("codex"));
        let initial_worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
        let initial = run_with(
            &options(&repo),
            &RosterAdapters {
                worker: &initial_worker,
                codex: &codex,
            },
        )
        .expect("compatible initial run");
        assert_eq!(initial.outcome(), RunOutcome::Parked);
        codex.roster(listed);
        let worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
        let answers = ScriptedAnswers::new(vec![Answer::Answered {
            text: "continue".to_owned(),
        }]);
        let resumed = resume_harness(
            &resume_options(&repo, &initial.run_id),
            &Harness {
                adapters: &RosterAdapters {
                    worker: &worker,
                    codex: &codex,
                },
                answers: Some(&answers),
                sleeper: None,
            },
        )
        .unwrap_or_else(|error| panic!("{listed:?}: the resume goes on: {error}"));
        assert_eq!(resumed.outcome(), RunOutcome::Complete, "{listed:?}");
        assert_eq!(
            task(&resumed, "t1").review_models,
            [reviewer],
            "{listed:?}: only a CLI that gives no list drops the alternative"
        );
        assert_eq!(
            resumed
                .warnings
                .iter()
                .any(|warning| warning.contains("same-model review")),
            reviewer == "claude-opus-5",
            "{listed:?}: {:?}",
            resumed.warnings
        );
    }
}

/// A schema-4 run that started under the list `listed` and waits for an answer.
#[cfg(unix)]
fn parked_schema_four_run(listed: Roster) -> (ScratchTree, PathBuf, ConfiguredCodex, String) {
    let (tree, repo) = temp_engine_repo("roster-schema4");
    seed(
        &repo,
        "## Work\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some(FRONTIER_IMPLEMENTS_CONFIG),
    );
    let codex = ConfiguredCodex::new(&tree.path().join("codex"));
    codex.roster(listed);
    let worker = TopologyStub::new(TOPOLOGY_STUB_EDIT, 1);
    let initial = run_with(
        &topology_options(&repo),
        &RosterAdapters {
            worker: &worker,
            codex: &codex,
        },
    )
    .unwrap_or_else(|error| panic!("a schema-4 run starts under {listed:?}: {error}"));
    assert_eq!(initial.outcome(), RunOutcome::Parked, "{listed:?}");
    let first = first_line_of_the_log(&repo, &initial.run_id);
    assert_eq!(first["data"]["schema"], 4);
    assert_eq!(
        first["data"]["probed_agents"],
        serde_json::json!(["claude-code", "codex"])
    );
    (tree, repo, codex, initial.run_id)
}

#[cfg(unix)]
pub(super) fn run_schema_four_replays_its_codex_reviewer_after_roster_restoration() {
    let goes_on = |repo: &Path, run_id: &str, codex: &ConfiguredCodex, worker: &CountedStub| {
        let first = first_line_of_the_log(repo, run_id);
        let answers = ScriptedAnswers::new(vec![Answer::Answered {
            text: "continue".to_owned(),
        }]);
        let resumed = resume_harness(
            &resume_options(repo, run_id),
            &Harness {
                adapters: &RosterAdapters { worker, codex },
                answers: Some(&answers),
                sleeper: None,
            },
        )
        .expect("a list that holds what the run binds lets it go on");
        assert_eq!(resumed.outcome(), RunOutcome::Complete);
        assert_eq!(task(&resumed, "t1").review_models, ["gpt-6-astra"]);
        assert_eq!(first_line_of_the_log(repo, run_id), first);
        until_released(repo, run_id);
    };

    let (_tree, repo, codex, run_id) = parked_schema_four_run(Roster::Full);
    let log = paths_of(&repo, &run_id).events();
    let before = fs::read(&log).expect("the parked run's log");
    let worker = CountedStub::new();
    for (listed, reason) in Roster::WITHOUT_THE_REVIEWER.into_iter().zip([
        "codex 0.147.0 does not list model `gpt-6-astra`",
        "codex 0.147.0 lists model `gpt-6-astra` without the effort level `high`",
        "model `gpt-6-astra` was retired on 2020-01-01T00:00:00Z",
    ]) {
        codex.roster(listed);
        let error = resume_with(
            &resume_options(&repo, &run_id),
            &RosterAdapters {
                worker: &worker,
                codex: &codex,
            },
        )
        .expect_err("schema 4 still requires its recorded reviewer")
        .to_string();
        assert!(error.contains(reason), "{listed:?}: {error}");
        assert_eq!(worker.asked().1, 0, "{listed:?}");
        assert_eq!(fs::read(&log).expect("the log"), before, "{listed:?}");
    }
    codex.roster(Roster::Full);
    goes_on(&repo, &run_id, &codex, &worker);

    // The last one also starts without the model that it does not bind.
    for (started, listed) in Roster::WITH_THE_REVIEWER
        .map(|listed| (Roster::Full, listed))
        .into_iter()
        .chain([(Roster::EarlierModelMissing, Roster::EarlierModelMissing)])
    {
        let (_tree, repo, codex, run_id) = parked_schema_four_run(started);
        codex.roster(listed);
        goes_on(&repo, &run_id, &codex, &CountedStub::new());
    }
}
