#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::effectful_tests::scratch_config;
use super::*;
use crate::ir::{TaskId, TaskKind};
use crate::runner::RunnerRequest;
use crate::runner::invocation::AttemptRole;
use crate::topology::events::AttemptNumber;
use crate::topology::registry::TaskKey;

#[cfg(test)]
mod ask_loop;
#[cfg(test)]
mod cross_adapter;
#[cfg(test)]
mod efforts;
#[cfg(test)]
mod planning;
#[cfg(test)]
mod verdicts_and_prompts;

pub(super) fn review_ids() -> ReviewInvocations {
    ReviewInvocations {
        pass: InvocationId::legacy_attempt(
            TaskKey(0),
            AttemptNumber(1),
            AttemptRole::ReviewPass(0),
            0,
        ),
        reask: InvocationId::legacy_attempt(
            TaskKey(0),
            AttemptNumber(1),
            AttemptRole::ReviewReask(0),
            0,
        ),
    }
}

pub(super) fn task() -> Task {
    Task {
        id: TaskId::from("t1"),
        kind: TaskKind::Implement,
        title: "Implement cursor encoding".to_owned(),
        body: "Implement opaque cursor encode/decode.".to_owned(),
        depends_on: Vec::new(),
        acceptance: vec!["Cursors round-trip".to_owned()],
        path_hints: Vec::new(),
        suggested_tier: None,
        min_tier: None,
        artifacts_in: Vec::new(),
        artifacts_out: Vec::new(),
    }
}

pub(super) fn binding(agent: &str, model: &str) -> PassBinding {
    PassBinding::new(agent, model)
}

pub(super) fn review_tree(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

fn auth_plan(cfg: &Config) -> (Plan, Vec<ResolvedChain>) {
    let mut task = task();
    task.path_hints = vec!["src/auth/login.rs".to_owned()];
    task.suggested_tier = Some(Tier::Frontier);
    let plan = Plan {
        source: crate::ir::PlanSource {
            adapter: "markdown".to_owned(),
            hash: "test".to_owned(),
        },
        tasks: vec![task],
        artifacts: Vec::new(),
    };
    let chains = plan
        .tasks
        .iter()
        .map(|t| crate::route::resolve(t, cfg))
        .collect();
    (plan, chains)
}

fn claude_only(agent: &str) -> bool {
    agent == "claude-code"
}

fn claude_and_antigravity(agent: &str) -> bool {
    matches!(agent, "claude-code" | "antigravity")
}

pub(super) fn assert_names(message: &str, parts: &[&str]) {
    for part in parts {
        assert!(message.contains(part), "must name {part}: {message}");
    }
}

pub(super) fn antigravity_only(agent: &str) -> bool {
    agent == "antigravity"
}

pub(super) fn implement_plan(cfg: &Config) -> (Plan, Vec<ResolvedChain>) {
    let mut task = task();
    task.path_hints = vec!["src/auth/login.rs".to_owned()];
    let plan = Plan {
        source: crate::ir::PlanSource {
            adapter: "markdown".to_owned(),
            hash: "test".to_owned(),
        },
        tasks: vec![task],
        artifacts: Vec::new(),
    };
    let chains = plan
        .tasks
        .iter()
        .map(|t| crate::route::resolve(t, cfg))
        .collect();
    (plan, chains)
}

pub(super) fn refused_result<T: std::fmt::Debug>(
    outcome: Result<T, UpstrokeError>,
    context: &str,
) -> String {
    match outcome {
        Err(UpstrokeError::Refused { message }) => message,
        other => panic!("{context}: expected Refused, got {other:?}"),
    }
}

pub(super) struct Reply {
    pub(super) status: OutcomeStatus,
    pub(super) detail: &'static str,
    pub(super) cost_usd: Option<f64>,
    pub(super) session: Option<&'static str>,
    pub(super) after: Duration,
    pub(super) timed_out: bool,
    pub(super) output_limited: bool,
    pub(super) parse_after: Duration,
}

pub(super) fn reply(status: OutcomeStatus, detail: &'static str) -> Reply {
    Reply {
        status,
        detail,
        cost_usd: None,
        session: None,
        after: Duration::ZERO,
        timed_out: false,
        output_limited: false,
        parse_after: Duration::ZERO,
    }
}

pub(super) enum Call {
    Reply(Reply),
    Fails(crate::error::ProcessFate),
}

pub(super) struct RunnerCall {
    pub(super) invocation: String,
    pub(super) timeout: Duration,
    pub(super) stdin: Vec<u8>,
}

pub(super) struct Scripted {
    pub(super) calls: Vec<Call>,
    pub(super) built: std::sync::Mutex<Vec<(String, Option<String>)>>,
    pub(super) ran: std::sync::Mutex<Vec<RunnerCall>>,
    pub(super) fails_at: Option<ScriptedStage>,
    pub(super) stems: std::sync::Mutex<Vec<String>>,
}

pub(super) fn scripted(calls: Vec<Call>) -> Scripted {
    Scripted {
        calls,
        built: std::sync::Mutex::new(Vec::new()),
        ran: std::sync::Mutex::new(Vec::new()),
        fails_at: None,
        stems: std::sync::Mutex::new(Vec::new()),
    }
}

impl AgentAdapter for Scripted {
    fn id(&self) -> &'static str {
        "scripted"
    }

    fn probe(&self, _runner: &dyn Runner) -> Result<crate::agent::Caps, UpstrokeError> {
        panic!("a scripted reviewer is not probed")
    }

    fn build(&self, run: &TaskRun) -> Result<crate::runner::CommandSpec, UpstrokeError> {
        self.built
            .lock()
            .expect("the built commands")
            .push((run.prompt.clone(), run.resume_session.clone()));
        self.fail_at(ScriptedStage::Build)?;
        Ok(crate::runner::CommandSpec::new("scripted-reviewer"))
    }

    fn parse(
        &self,
        out: &crate::agent::ProcessOutput,
    ) -> Result<crate::ir::Outcome, UpstrokeError> {
        self.fail_at(ScriptedStage::Parse)?;
        let index: usize = out.stdout.parse().expect("a call index");
        let Some(Call::Reply(reply)) = self.calls.get(index) else {
            panic!("call {index} has no scripted reply")
        };
        std::thread::sleep(reply.parse_after);
        Ok(crate::ir::Outcome {
            status: reply.status,
            diff: String::new(),
            detail: Some(reply.detail.to_owned()),
            session_id: reply.session.map(str::to_owned),
            usage: None,
            cost_usd: reply.cost_usd,
            transcript_path: PathBuf::new(),
            duration: out.duration,
        })
    }

    fn materialize_permissions(
        &self,
        _profile: &WorkerProfile,
        _gate_cmds: &[String],
        _dir: &Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        self.stems
            .lock()
            .expect("the stems given")
            .push(stem.to_owned());
        self.fail_at(ScriptedStage::Permissions)?;
        Ok(None)
    }
}

impl crate::runner::contract::tests::InlineRunner for Scripted {
    fn run_inline(
        &self,
        request: &RunnerRequest,
    ) -> Result<crate::agent::ProcessOutput, crate::runner::RunnerError> {
        let mut ran = self.ran.lock().expect("the calls run");
        let index = ran.len();
        ran.push(RunnerCall {
            invocation: request.invocation.render(),
            timeout: request.timeout,
            stdin: request.command.stdin.clone(),
        });
        drop(ran);
        match self.calls.get(index) {
            Some(Call::Reply(reply)) => {
                std::thread::sleep(reply.after);
                Ok(crate::agent::ProcessOutput {
                    code: Some(0),
                    stdout: index.to_string(),
                    stderr: String::new(),
                    duration: reply.after,
                    timed_out: reply.timed_out,
                    output_limited: reply.output_limited,
                })
            }
            Some(Call::Fails(fate)) => Err(crate::runner::RunnerError::new(
                &request.invocation,
                *fate,
                UpstrokeError::Agent {
                    message: "scripted runner failure".to_owned(),
                },
            )),
            None => panic!("no call {index} was scripted"),
        }
    }
}

pub(super) fn ask_scripted(
    helper: &Scripted,
    root: &Path,
    timeout: Duration,
    accept: Acceptance,
) -> (Result<AskOutcome<()>, AskError>, u32) {
    let started = crate::util::test_ambient::instant_now();
    ask_scripted_on(helper, root, timeout, accept, &|| started.elapsed())
}

fn ask_scripted_on(
    helper: &Scripted,
    root: &Path,
    timeout: Duration,
    accept: Acceptance,
    clock: &dyn Fn() -> Duration,
) -> (Result<AskOutcome<()>, AskError>, u32) {
    let profile = profile_for("scripted", "test-model", "review", Effort::High);
    let transcript = root.join("scripted-review.json");
    let reask_transcript = root.join("scripted-review-reask.json");
    let ask = Ask {
        adapter: helper,
        profile: &profile,
        workspace: root,
        settings_dir: root,
        settings_stem: "scripted-review",
        transcripts: [&transcript, &reask_transcript],
        timeout,
        clock,
        noun: "review",
        pass: "review pass",
        accept,
        spent: None,
    };
    ask_for_a_yes(&ask, helper)
}

/// [`ask_scripted`] for a pass that takes each reply as returned, writes its transcripts where the
/// caller says and tells `spent` its cost.
fn ask_scripted_watched(
    helper: &Scripted,
    root: &Path,
    transcripts: [&Path; 2],
    spent: &dyn Fn(Option<f64>),
) -> (Result<AskOutcome<()>, AskError>, u32) {
    let profile = profile_for("scripted", "test-model", "review", Effort::High);
    let ask = Ask {
        adapter: helper,
        profile: &profile,
        workspace: root,
        settings_dir: root,
        settings_stem: "scripted-review",
        transcripts,
        timeout: Duration::from_secs(60),
        clock: &|| Duration::ZERO,
        noun: "review",
        pass: "review pass",
        accept: Acceptance::AsReturned,
        spent: Some(spent),
    };
    ask_for_a_yes(&ask, helper)
}

/// Asks with a judge that accepts `yes` and nothing else, and counts the replies it read.
fn ask_for_a_yes(ask: &Ask<'_>, helper: &Scripted) -> (Result<AskOutcome<()>, AskError>, u32) {
    let mut judged = 0;
    let mut judge = |answer: &str| {
        judged += 1;
        if answer == "yes" {
            Judged::Accepted(())
        } else {
            Judged::Reask("answer yes".to_owned())
        }
    };
    let asked = ask_twice(ask, helper, &review_ids(), "first prompt", &mut judge);
    (asked, judged)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScriptedStage {
    Permissions,
    Build,
    Parse,
}

impl Scripted {
    fn fail_at(&self, stage: ScriptedStage) -> Result<(), UpstrokeError> {
        if self.fails_at == Some(stage) {
            return Err(UpstrokeError::Agent {
                message: format!("scripted {stage:?} failure"),
            });
        }
        Ok(())
    }

    fn timeouts(&self) -> Vec<Duration> {
        self.ran
            .lock()
            .expect("the calls run")
            .iter()
            .map(|call| call.timeout)
            .collect()
    }
}
