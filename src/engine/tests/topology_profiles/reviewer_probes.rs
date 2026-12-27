#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// The program a configured reviewer's adapter asks the runner for in P12-W17.
/// Nothing installs it.
const ABSENT_REVIEWER_CLI: &str = "upstroke-p12-w17-absent-reviewer-cli";

fn probe_an_absent_cli(
    adapter: &'static str,
    program: &'static str,
    runner: &dyn crate::runner::Runner,
) -> Result<Caps, UpstrokeError> {
    let request = crate::agent::probe_request(
        adapter,
        CommandSpec::new(program).arg("--version"),
        0,
        Duration::from_secs(60),
    )?;
    let output = runner.run_blocking(&request).map_err(|cause| {
        crate::agent::bin::boundary_refused(
            program,
            "nothing installs it",
            &UpstrokeError::from(cause),
        )
    })?;
    Err(UpstrokeError::Agent {
        message: format!(
            "`{program}` answered with {:?}, so the witness's premise, an absent CLI, does not \
             hold",
            output.code
        ),
    })
}

/// A `copilot` adapter whose CLI is not installed: its probe asks the run's own
/// runner to start a program that is not on `PATH`, and refuses the way
/// `CopilotAdapter` does when its CLI is absent (`agent::bin::boundary_refused`).
struct AbsentReviewerCli;

impl AgentAdapter for AbsentReviewerCli {
    fn id(&self) -> &'static str {
        crate::agent::copilot::ADAPTER_ID
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        probe_an_absent_cli(
            crate::agent::copilot::ADAPTER_ID,
            ABSENT_REVIEWER_CLI,
            runner,
        )
    }

    fn build(&self, _run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "an absent CLI is never built".to_owned(),
        })
    }

    fn parse(&self, _out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "an absent CLI is never parsed".to_owned(),
        })
    }
}

/// The same `copilot` reviewer with its CLI present: it probes the shell and
/// reviews as the topology stub does.
struct PresentReviewerCli<'a>(&'a TopologyStub);

impl AgentAdapter for PresentReviewerCli<'_> {
    fn id(&self) -> &'static str {
        crate::agent::copilot::ADAPTER_ID
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        let request = crate::agent::probe_request(
            crate::agent::copilot::ADAPTER_ID,
            shell_spec("exit 0"),
            0,
            Duration::from_secs(60),
        )?;
        let output = runner.run_blocking(&request)?;
        if output.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!("the present reviewer's probe exited {:?}", output.code),
            });
        }
        Ok(Caps {
            version: "0.0.0-present-reviewer".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
            models: None,
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        self.0.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.0.parse(out)
    }
}

/// The topology stub for the chain, and one reviewer adapter beside it.
struct StubAndReviewer<'a> {
    stub: &'a TopologyStub,
    reviewer: &'a dyn AgentAdapter,
}

impl AdapterSource for StubAndReviewer<'_> {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        if id == TOPOLOGY_STUB {
            Some(self.stub as &dyn AgentAdapter)
        } else {
            (id == self.reviewer.id()).then_some(self.reviewer)
        }
    }
}

/// The review tier pinned to `copilot`, and the chain held to a rung the stub
/// serves, so `copilot` is a configured reviewer and nothing else.
const COPILOT_REVIEWER_CONFIG: &str = "[routing]\n\
                                       implement = { chain = [\"small\"], attempts_per = 1 }\n\
                                       review = { tier = \"frontier\" }\n\n\
                                       [[pins]]\ntier = \"frontier\"\nagent = \"copilot\"\n\
                                       model = \"gpt-5.3-codex\"\n";

pub(super) fn run_a_configured_reviewer_whose_cli_is_absent_fails_creation_before_p5b_and_commits_nothing()
 {
    let (_tree, repo) = temp_engine_repo("topology-absent-reviewer");
    seed(&repo, ONE_ATTEMPT_PLAN, Some(COPILOT_REVIEWER_CONFIG));
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let refused = run_with(
        &topology_options(&repo),
        &StubAndReviewer {
            stub: &stub,
            reviewer: &AbsentReviewerCli,
        },
    )
    .expect_err("an absent reviewer CLI refuses creation");
    let said = refused.to_string();
    assert!(
        said.contains("stopped at P3c"),
        "after the execution root's claim, before P4 certified: {said}"
    );
    assert!(said.contains(ABSENT_REVIEWER_CLI), "{said}");
    assert!(said.contains("could not be executed"), "{said}");
    assert_a_refused_creation_left_nothing(&repo, &said);

    let present = PresentReviewerCli(&stub);
    let report = run_with(
        &topology_options(&repo),
        &StubAndReviewer {
            stub: &stub,
            reviewer: &present,
        },
    )
    .expect("with its CLI present, the same configuration creates the run");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    let first = first_line_of_the_log(&repo, &report.run_id);
    assert_eq!(
        first["data"]["probed_agents"],
        serde_json::json!(["claude-code", "copilot"]),
        "{first}"
    );
    until_released(&repo, &report.run_id);
}

pub(super) fn run_an_absent_alternative_reviewer_cli_refusal_check_fails_on_a_runs_it_cannot_list()
{
    let (_tree, repo) = temp_engine_repo("refusal-check-unlistable-runs");
    let private_root = private_root_for(&repo);
    fs_create_dir_all(&private_root).expect("create the private root");
    fs_write(private_root.join("runs"), "not a directory")
        .expect("put a file where the private runs directory would be");
    assert_a_refused_creation_left_nothing(&repo, "a fixture, not a refusal");
}

const ABSENT_ALTERNATIVE_CLI: &str = "upstroke-absent-codex-alternative-cli";

#[derive(Default)]
struct AbsentAlternativeCli {
    probes: std::sync::atomic::AtomicUsize,
    builds: std::sync::atomic::AtomicUsize,
}

impl AbsentAlternativeCli {
    fn asked(&self) -> (usize, usize) {
        (
            self.probes.load(std::sync::atomic::Ordering::SeqCst),
            self.builds.load(std::sync::atomic::Ordering::SeqCst),
        )
    }
}

impl AgentAdapter for AbsentAlternativeCli {
    fn id(&self) -> &'static str {
        crate::agent::codex::ADAPTER_ID
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.probes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        probe_an_absent_cli(
            crate::agent::codex::ADAPTER_ID,
            ABSENT_ALTERNATIVE_CLI,
            runner,
        )
    }

    fn build(&self, _run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        self.builds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(UpstrokeError::Agent {
            message: "an absent CLI is never built".to_owned(),
        })
    }

    fn parse(&self, _out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        Err(UpstrokeError::Agent {
            message: "an absent CLI is never parsed".to_owned(),
        })
    }
}

const FRONTIER_IMPLEMENTS_CROSS_FAMILY_OFF_CONFIG: &str = "[routing]\n\
     implement = { chain = [\"frontier\"], attempts_per = 1 }\n\
     review = { cross_family = false }\n";

pub(super) fn run_an_absent_alternative_reviewer_cli_refuses_creation_while_cross_family_is_unset()
{
    let (_tree, repo) = temp_engine_repo("topology-absent-alternative-unset");
    seed(&repo, ONE_ATTEMPT_PLAN, Some(FRONTIER_IMPLEMENTS_CONFIG));
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let codex = AbsentAlternativeCli::default();
    let refused = run_with(
        &topology_options(&repo),
        &StubAndReviewer {
            stub: &stub,
            reviewer: &codex,
        },
    )
    .expect_err("with cross_family unset, the alternative's absent CLI refuses creation");
    let said = refused.to_string();
    assert!(
        said.contains("stopped at P3c"),
        "after the execution root's claim, before P4 certified: {said}"
    );
    assert!(said.contains(ABSENT_ALTERNATIVE_CLI), "{said}");
    assert!(said.contains("could not be executed"), "{said}");
    assert_eq!(
        codex.asked(),
        (1, 0),
        "the alternative was probed once and never built: {said}"
    );
    assert_a_refused_creation_left_nothing(&repo, &said);
}

pub(super) fn run_an_absent_alternative_reviewer_cli_is_never_probed_once_cross_family_is_false() {
    let (_tree, repo) = temp_engine_repo("topology-absent-alternative-off");
    seed(
        &repo,
        ONE_ATTEMPT_PLAN,
        Some(FRONTIER_IMPLEMENTS_CROSS_FAMILY_OFF_CONFIG),
    );
    let stub = TopologyStub::new(TOPOLOGY_STUB_EDIT, 0);
    let codex = AbsentAlternativeCli::default();
    let report = run_with(
        &topology_options(&repo),
        &StubAndReviewer {
            stub: &stub,
            reviewer: &codex,
        },
    )
    .expect("with cross_family = false, the alternative's absent CLI does not refuse creation");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        committed(&report, "t1") && committed(&report, "t2"),
        "{report:#?}"
    );
    let first = first_line_of_the_log(&repo, &report.run_id);
    assert_eq!(
        first["data"]["probed_agents"],
        serde_json::json!(["claude-code"]),
        "{first}"
    );
    assert_eq!(
        codex.asked(),
        (0, 0),
        "the alternative's CLI was neither probed nor run"
    );
    for id in ["t1", "t2"] {
        assert_eq!(
            task(&report, id).review_models,
            ["claude-opus-5"],
            "the primary reviewed `{id}`, the work its own model implemented"
        );
    }
    let switched: Vec<&String> = report
        .warnings
        .iter()
        .filter(|warning| warning.contains("cross_family = false"))
        .collect();
    assert_eq!(
        switched.len(),
        1,
        "exactly one cross_family = false warning: {:?}",
        report.warnings
    );
    assert!(
        switched[0].contains("claude-code/claude-opus-5"),
        "it names the primary that reviews its own work: {switched:?}"
    );
    until_released(&repo, &report.run_id);
}
