#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::events::BudgetKind;
use crate::plan::PlanAdapter;
use crate::topology::fold::{AmendmentRefusal, FoldError};
use crate::util::terminal::one_line;

#[cfg(test)]
mod dry_run;
#[cfg(test)]
mod file_problems;
#[cfg(test)]
mod offer;

const RUN: &str = "01AMENDSCHEMA4000000000001";

const PARKED: &str = "01AMENDPARKED0000000000001";

const HALTED: &str = "01AMENDHALTED0000000000001";

const BUDGET: &str = "01AMENDBUDGET0000000000001";

const TASK_BUDGET: &str = "01AMENDTASKBUDGET000000001";

const PARSER: &str = "## Shape the parser\n\
    <!-- upstroke: id=parser kind=design paths=src/parser out=grammar -->\n\
    Write the grammar the parser reads.\n\
    \n\
    Acceptance:\n\
    - the grammar names every token\n\
    \n";

const LEXER: &str = "## Build the lexer\n\
    <!-- upstroke: id=lexer kind=implement tier=frontier min=mid depends=parser \
    needs=grammar out=tokens paths=src/lexer -->\n\
    Turn the source text into tokens.\n\
    \n\
    Acceptance:\n\
    - every token carries its span\n\
    \n";

const DOCS: &str = "## Document the tokens\n\
    <!-- upstroke: id=docs paths=docs/tokens -->\n\
    Explain each token to a reader.\n\
    \n\
    Acceptance:\n\
    - each token has an example\n";

const RETITLED_PARSER: &str = "## Shape the parser grammar\n\
    <!-- upstroke: id=parser paths=src/parser -->\n\
    Write the grammar the parser reads, with its precedence table.\n\
    \n\
    Acceptance:\n\
    - the grammar names every token\n\
    \n";

const REACCEPTED_LEXER: &str = "## Build the lexer\n\
    <!-- upstroke: id=lexer paths=src/lexer,src/span -->\n\
    Turn the source text into tokens.\n\
    \n\
    Acceptance:\n\
    - every token carries its span\n\
    - an unknown byte becomes an error token\n\
    \n";

const REWORDED_DOCS: &str = "## Document the tokens\n\
    <!-- upstroke: id=docs paths=docs/tokens -->\n\
    Explain each token to a reader, with an example of it.\n\
    \n\
    Acceptance:\n\
    - each token has an example\n\
    \n";

const REPHRASED_DOCS: &str = "## Document the tokens\n\
    <!-- upstroke: id=docs paths=docs/tokens -->\n\
    Explain each token to a reader new to the language.\n\
    \n\
    Acceptance:\n\
    - each token has an example\n\
    \n";

const CHECKS: &str = "## Check the tokens\n\
    <!-- upstroke: id=checks kind=test tier=frontier min=mid depends=parser,lexer \
    needs=grammar,tokens out=report paths=tests/tokens -->\n\
    Check each token against the grammar.\n\
    \n\
    Acceptance:\n\
    - every token is checked\n";

const RESTATED_CHECKS: &str = "## Check the tokens\n\
    <!-- upstroke: id=checks kind=test tier=frontier min=mid depends=lexer,parser \
    needs=tokens,grammar out=report paths=tests/tokens -->\n\
    Check each token against the grammar and the source text.\n\
    \n\
    Acceptance:\n\
    - every token is checked\n";

const PRINTER: &str = "## Print the tokens\n\
    <!-- upstroke: id=printer -->\n\
    Print each token.\n";

fn fixture_plan() -> crate::ir::Plan {
    let parsed = crate::plan::markdown::MarkdownPlanAdapter
        .parse_with_warnings(&[PARSER, LEXER, DOCS].concat())
        .expect("the fixture's plan parses");
    assert_eq!(parsed.warnings, Vec::<String>::new());
    parsed.plan
}

fn schema_4_run_started(
    run_id: &str,
    plan: &crate::ir::Plan,
    normalized_plan_digest: &str,
) -> crate::topology::events::RunStarted4 {
    use crate::events::{BindingSummary, ChainSummary, GateSummary};
    use crate::gates::ShellKind;
    use crate::ir::{Effort, ResolvedEffortPolicy, Tier};
    use crate::review::{PassBinding, ReviewPlan};
    use crate::topology::events::{
        CommitSha, GitRef, IncarnationId, RunStarted4, RunnerContract, RunnerKind, RunnerPolicy,
        TopologyLimits,
    };
    use crate::topology::paths::{PathGrammar, PathPolicy, PathPolicyVersion};

    let chain = |task: &str| ChainSummary {
        task: task.to_owned(),
        tiers: vec![Tier::Mid, Tier::Frontier],
        attempts_per: 2,
        bindings: Some(vec![
            BindingSummary {
                tier: Tier::Mid,
                agent: crate::agent::claude::ADAPTER_ID.to_owned(),
                model: format!("{task}-mid-model"),
                pinned: false,
            },
            BindingSummary {
                tier: Tier::Frontier,
                agent: crate::agent::claude::ADAPTER_ID.to_owned(),
                model: format!("{task}-frontier-model"),
                pinned: true,
            },
        ]),
    };
    let unauthenticated = RunStarted4 {
        schema: crate::topology::schema::TOPOLOGY_SCHEMA,
        upstroke_version: "0.2.0-amend".to_owned(),
        run_id: run_id.to_owned(),
        incarnation: IncarnationId("01AMENDINC0000000000000000".to_owned()),
        runner: RunnerPolicy {
            kind: RunnerKind::Host,
            policy: RunnerContract::HostV1,
            image: None,
            credential_volumes: None,
            mounts: Vec::new(),
        },
        probed_agents: vec![
            crate::agent::claude::ADAPTER_ID.to_owned(),
            "copilot".to_owned(),
        ],
        shell: ShellKind::Bash,
        branch: format!("upstroke/run-{run_id}"),
        integration_ref: GitRef(format!("refs/heads/upstroke/run-{run_id}")),
        base_sha: CommitSha("a".repeat(40)),
        execution_root: "/var/lib/upstroke/execution".to_owned(),
        private_dir: format!("/var/lib/upstroke/runs/{run_id}"),
        plan_path: "docs/plan.md".to_owned(),
        config_path: Some("upstroke.toml".to_owned()),
        plan_hash: plan.source.hash.clone(),
        normalized_plan_digest: normalized_plan_digest.to_owned(),
        registry_digest: String::new(),
        path_policy: PathPolicy {
            version: PathPolicyVersion::V2,
            case_fold: true,
            grammar: PathGrammar::Globset,
        },
        limits: TopologyLimits {
            max_parallel: 1,
            max_defers: 2,
            max_merge_repairs: 3,
        },
        gates: vec!["fmt".to_owned()],
        gates_from_config: true,
        gate_cmds: vec![GateSummary {
            name: "fmt".to_owned(),
            cmd: "cargo fmt --check".to_owned(),
            timeout: std::time::Duration::from_secs(60),
            shell: ShellKind::Bash,
        }],
        interaction_mode: "never".to_owned(),
        chains: plan.tasks.iter().map(|t| chain(t.id.as_str())).collect(),
        effort_policy: ResolvedEffortPolicy {
            small: Effort::Low,
            mid: Effort::High,
            frontier: Effort::Max,
            review: Effort::Medium,
        },
        reviews: ReviewPlan {
            enabled: Some(true),
            alternative_available: Some(true),
            pass_timeout_secs: Some(900),
            primary: Some(PassBinding::new(crate::agent::claude::ADAPTER_ID, "opus")),
            alternative: Some(PassBinding::new("copilot", "gpt")),
            second_opinion: vec![None; plan.tasks.len()],
        },
    };
    let registry_digest = crate::topology::registry::TaskRegistry::originals_with_agents(
        plan,
        &unauthenticated.registry_record(),
        &unauthenticated.probed_agents,
    )
    .expect("the fixture record derives a registry")
    .digest();
    RunStarted4 {
        registry_digest,
        ..unauthenticated
    }
}

struct Schema4Run {
    log: crate::events::EventLog,
    path: PathBuf,
    fold: crate::topology::fold::TopologyFold,
    committed: usize,
}

impl Schema4Run {
    fn started(repo: &Path, run_id: &str) -> Self {
        Self::started_with(repo, run_id, fixture_plan())
    }

    fn started_with(repo: &Path, run_id: &str, plan: crate::ir::Plan) -> Self {
        let mut plan_bytes = serde_json::to_vec_pretty(&plan).expect("the plan serializes");
        plan_bytes.push(b'\n');
        let normalized_plan_digest = crate::events::normalized_plan_digest(&plan_bytes);
        let public = crate::rundir::public_dir(repo, run_id);
        let hooks = &mut crate::rundir::NoHooks;
        crate::rundir::create_public_dir(&public, hooks).expect("the run's public directory");
        crate::rundir::write_plan(&public, &plan_bytes, hooks).expect("the frozen plan");
        let path = public.join(crate::rundir::EVENT_LOG);
        let log = crate::events::EventLog::open(
            crate::topology::effects::EventSite::OpenLog,
            &path,
            &mut Vec::new(),
        )
        .expect("open the run's log");
        let started = schema_4_run_started(run_id, &plan, &normalized_plan_digest);
        let mut run = Self {
            log,
            path,
            fold: crate::topology::fold::TopologyFold::new(crate::topology::fold::FrozenInputs {
                plan,
                normalized_plan_digest,
            }),
            committed: 0,
        };
        run.push(TopologyEvent::now(TopologyEventBody::RunStarted {
            data: Box::new(started),
        }));
        run
    }

    #[track_caller]
    fn push(&mut self, event: TopologyEvent) {
        let (line, checked) = crate::events::log::TopologyLine::round_trip(&event)
            .expect("the event survives its own wire format");
        let delta = self.fold.plan_transition(&checked).unwrap_or_else(|error| {
            panic!(
                "the fold refuses this fixture's `{}`: {error}",
                checked.body.kind()
            )
        });
        self.log
            .append_topology(line.site(), &line)
            .expect("append the committed line");
        self.fold.apply_delta(delta);
        self.committed += 1;
    }

    fn parked(repo: &Path, run_id: &str) -> Self {
        let mut run = Self::started(repo, run_id);
        run.raise("q-parser", "parser");
        run.raise("q-docs", "docs");
        run.finish(RunOutcome::Parked, None, 2);
        run
    }

    fn halted(repo: &Path, run_id: &str) -> Self {
        use crate::topology::events::{Answer4, QuestionAnswered4};

        let mut run = Self::started(repo, run_id);
        let parser = run.raise("q-halt", "parser");
        run.push(TopologyEvent::now(TopologyEventBody::QuestionAnswered {
            data: QuestionAnswered4 {
                key: parser,
                question: crate::ir::QuestionId::from("q-halt"),
                answer: Answer4::Declined {
                    decline_halts_run: true,
                },
                via: "upstroke answer".to_owned(),
                text: None,
            },
        }));
        run.finish(RunOutcome::Halted, Some(parser), 0);
        run
    }

    fn budget_stopped(repo: &Path, run_id: &str, budget: BudgetKind) -> Self {
        use crate::topology::events::BudgetExceeded4;

        let mut run = Self::started(repo, run_id);
        let epoch = run.fold.epoch().expect("a started run is in an epoch");
        run.push(TopologyEvent::now(TopologyEventBody::BudgetExceeded {
            data: BudgetExceeded4 {
                epoch,
                budget,
                limit_usd: 2.0,
                spent_usd: 2.5,
                key: None,
            },
        }));
        run.finish(RunOutcome::BudgetExceeded, None, 0);
        run
    }

    fn raise(&mut self, question: &str, task: &str) -> TaskKey {
        use crate::topology::events::{FrozenQuestion, QuestionRaised4};

        let key = self
            .fold
            .registry()
            .and_then(|registry| registry.key_of(task))
            .expect("the fixture's plan names the task");
        self.push(TopologyEvent::now(TopologyEventBody::QuestionRaised {
            data: QuestionRaised4 {
                question: FrozenQuestion {
                    id: crate::ir::QuestionId::from(question),
                    key,
                    kind: crate::ir::QuestionKind::Unblock,
                    context: format!("Is task {task} still wanted?"),
                    options: vec!["yes".to_owned(), "no".to_owned()],
                },
            },
        }));
        key
    }

    fn finish(&mut self, outcome: RunOutcome, halted_at: Option<TaskKey>, parked: u32) {
        self.push(TopologyEvent::now(TopologyEventBody::RunFinished {
            data: crate::topology::events::RunFinished4 {
                outcome,
                halted_at,
                merged: 0,
                parked,
            },
        }));
    }
}

fn dry_run_of(repo: &Path, name: &str, sections: &[&str]) -> DryRun {
    let file = repo.join(name);
    crate::workspace_manager::fixture::write_file(&file, sections.concat().as_bytes());
    dry_run(repo, RUN, &file).expect("the dry run answers")
}

fn expected_path(path: &Path) -> String {
    one_line(path.display().to_string())
}

fn expected(run: &Schema4Run, answer: &[&str]) -> String {
    expected_for(RUN, run, answer)
}

fn refused(refusal: AmendmentRefusal) -> String {
    let error = FoldError::AmendmentRefused {
        amendment: "dry-run".to_owned(),
        refusal,
    };
    format!("would refuse: {error}")
}

fn not_an_edit(run: &Schema4Run, file: &Path, problems: &[&str]) -> String {
    let header = format!(
        "not an edit this run can be asked about: {} problem(s) in {}",
        problems.len(),
        expected_path(file)
    );
    let mut owned = vec![header];
    owned.extend(problems.iter().map(|problem| format!("  {problem}")));
    let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
    expected(run, &lines)
}

fn lexer_writing(attributes: &str) -> String {
    format!(
        "## Build the lexer\n\
         <!-- upstroke: id=lexer {attributes} paths=src/lexer -->\n\
         Turn the source text into tokens.\n"
    )
}

fn differs(name: &str, written: &str, run: &str) -> String {
    format!(
        "section `Build the lexer` (task lexer): {name}={written} differs from the run's \
         {name}={run}; an edit changes only title, body, acceptance and path hints"
    )
}

fn expected_for(run_id: &str, run: &Schema4Run, answer: &[&str]) -> String {
    let mut text = format!(
        "amend --dry-run: run {run_id}, {} committed line(s) of {}\n",
        run.committed,
        expected_path(&run.path)
    );
    for line in answer {
        text.push_str(line);
        text.push('\n');
    }
    text.push_str("nothing was appended or written\n");
    text
}

fn not_checked(run_id: &str, reason: &str) -> String {
    format!(
        "not checked: run {run_id} is stopped ({reason}) and takes no record until it is \
         resumed. The resume that takes an edit file asks the fold itself, after its recovery \
         and before it dispatches anything: upstroke resume {run_id} --amend <file>"
    )
}

fn snapshot(root: &Path) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut tree = std::collections::BTreeMap::new();
    let mut directories = vec![root.to_path_buf()];
    while let Some(directory) = directories.pop() {
        let entries = std::fs::read_dir(directory).expect("list a directory of the tree");
        for entry in entries {
            let path = entry.expect("an entry of the tree").path();
            let metadata = std::fs::symlink_metadata(&path).expect("the entry's metadata");
            if metadata.is_dir() {
                directories.push(path.clone());
                tree.insert(path, None);
            } else {
                let bytes = std::fs::read(&path).expect("read a file of the tree");
                tree.insert(path, Some(bytes));
            }
        }
    }
    tree
}
