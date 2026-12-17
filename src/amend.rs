#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;
use std::fmt::Display;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::engine::ResumeOptions;
use crate::engine::topology::observe::observe;
use crate::error::UpstrokeError;
use crate::events::RunOutcome;
use crate::plan::markdown::{EditFile, EditSection, parse_edit_file};
use crate::rundir;
use crate::topology::events::{
    AmendOp, AmendmentAuthor, AmendmentId, PlanAmended, RunStarted4, TopologyEvent,
    TopologyEventBody,
};
use crate::topology::registry::{TaskEntry, TaskKey, TaskRegistry};
use crate::util::terminal::TerminalLines;

const DRY_RUN: &str = "dry-run";

const AMENDMENT_DOMAIN: &[u8] = b"upstroke.plan_amended.amendment.v1\0";

const NO_SECTION: &str =
    "the file has no section: each task to edit is a section of its own, naming its task with id=";

pub struct DryRun {
    run: String,
    committed: usize,
    log: PathBuf,
    running: bool,
    edits: Vec<Edit>,
    answer: Answer,
}

struct Edit {
    key: TaskKey,
    display_id: String,
    changed: Vec<&'static str>,
}

enum Answer {
    Admit,
    Refuse {
        reason: String,
    },
    Problems {
        file: PathBuf,
        problems: Vec<String>,
    },
    Stopped {
        reason: &'static str,
        resume: Option<String>,
        note: Option<&'static str>,
    },
}

pub struct Offer {
    run: String,
    committed: usize,
    log: PathBuf,
    started: RunStarted4,
    file: PathBuf,
    edits: Vec<Edit>,
    composed: Result<Vec<AmendOp>, Vec<String>>,
    read: Vec<TaskEntry>,
}

pub fn dry_run(repo_root: &Path, run: &str, file: &Path) -> Result<DryRun, UpstrokeError> {
    let id = rundir::resolve_run_id(repo_root, run)?;
    let Some(observed) = observe(repo_root, &id)? else {
        return Err(UpstrokeError::Refused {
            message: format!(
                "run {id} is not a schema-4 run, and `upstroke amend` reads schema-4 runs only"
            ),
        });
    };
    let text = read_edit_text(file)?;
    let Some(registry) = observed.registry() else {
        return Err(UpstrokeError::Refused {
            message: format!("run {id}'s log records no task registry"),
        });
    };
    let (edits, answer) = match compose(parse_edit_file(&text), registry) {
        Err(problems) => (
            Vec::new(),
            Answer::Problems {
                file: file.to_path_buf(),
                problems,
            },
        ),
        Ok((edits, ops)) => {
            let stopped = observed
                .outcome()
                .and_then(|outcome| stopped_reason(outcome).map(|reason| (reason, outcome)));
            let answer = match stopped {
                Some((reason, outcome)) => {
                    let stopped_at = observed.budget_stop().map(|stop| stop.budget);
                    let note = match outcome {
                        RunOutcome::BudgetExceeded => {
                            crate::engine::RunReport::budget_stop_resume_note(stopped_at)
                        }
                        RunOutcome::Parked | RunOutcome::Complete | RunOutcome::Halted => None,
                    };
                    Answer::Stopped {
                        reason,
                        resume: resume_hint(&id, outcome, stopped_at),
                        note,
                    }
                }
                None => match observed.would_admit(&record(ops)) {
                    Ok(()) => Answer::Admit,
                    Err(error) => Answer::Refuse {
                        reason: error.to_string(),
                    },
                },
            };
            (edits, answer)
        }
    };
    Ok(DryRun {
        run: id,
        committed: observed.events().len(),
        log: observed.paths().events(),
        running: observed.running(),
        edits,
        answer,
    })
}

fn resume_hint(
    id: &str,
    outcome: &RunOutcome,
    stopped_at: Option<crate::events::BudgetKind>,
) -> Option<String> {
    let command = match outcome {
        RunOutcome::BudgetExceeded => {
            crate::engine::RunReport::budget_stop_resume_command(id, stopped_at)?
        }
        RunOutcome::Parked | RunOutcome::Complete | RunOutcome::Halted => {
            crate::util::terminal::resume_command(id, "")?
        }
    };
    Some(format!("{command} --amend <file>"))
}

impl DryRun {
    #[must_use]
    pub fn admitted(&self) -> bool {
        matches!(self.answer, Answer::Admit)
    }

    #[must_use]
    pub fn render(&self) -> String {
        let mut out = TerminalLines::default();
        out.push(format_args!(
            "amend --dry-run: run {}, {} committed line(s) of {}",
            crate::util::terminal::display_run_id(&self.run),
            self.committed,
            crate::util::terminal::display_run_id(&self.log.display().to_string())
        ));
        if self.running {
            out.push(format_args!(
                "the run is live: another process holds it, and its log may have grown since \
                 this read"
            ));
        }
        match &self.answer {
            Answer::Admit => {
                out.push(format_args!("would admit: {} edit(s)", self.edits.len()));
                for edit in &self.edits {
                    out.push(format_args!(
                        "  {} (task {}): {}",
                        edit.display_id,
                        edit.key,
                        edit.changed.join(", ")
                    ));
                }
            }
            Answer::Refuse { reason } => {
                out.push(format_args!("would refuse: {reason}"));
                for edit in &self.edits {
                    out.push(format_args!("  {} (task {})", edit.display_id, edit.key));
                }
            }
            Answer::Problems { file, problems } => {
                out.push(format_args!(
                    "not an edit this run can be asked about: {} problem(s) in {}",
                    problems.len(),
                    file.display()
                ));
                for problem in problems {
                    out.push(format_args!("  {problem}"));
                }
            }
            Answer::Stopped {
                reason,
                resume,
                note,
            } => {
                let run = &self.run;
                let shown_run = crate::util::terminal::display_run_id(run);
                match resume {
                    Some(command) => {
                        out.push(format_args!(
                            "not checked: run {shown_run} is stopped ({reason}) and takes no record \
                             until it is resumed. The resume that takes an edit file asks the fold \
                             itself, after its recovery and before it dispatches anything: \
                             {command}"
                        ));
                        if let Some(note) = note {
                            out.push(format_args!("{note}"));
                        }
                    }
                    None => {
                        out.push(format_args!(
                            "not checked: run {shown_run} is stopped ({reason}) and takes no record \
                             until it is resumed. The resume that takes an edit file asks the fold \
                             itself, after its recovery and before it dispatches anything."
                        ));
                        out.push(format_args!(
                            "{}",
                            crate::util::terminal::schema_4_non_shell_safe_resume_note(run)
                        ));
                    }
                }
            }
        }
        out.push(format_args!("nothing was appended or written"));
        out.into_string()
    }
}

pub fn offer(repo_root: &Path, run: &str, file: &Path) -> Result<Offer, UpstrokeError> {
    let text = read_edit_text(file)?;
    let id = rundir::resolve_run_id(repo_root, run)?;
    let Some(observed) = observe(repo_root, &id)? else {
        return Err(UpstrokeError::Refused {
            message: format!(
                "run {id} is not a schema-4 run, and `upstroke resume --amend` amends schema-4 \
                 runs only. Nothing was locked, appended or dispatched"
            ),
        });
    };
    let (Some(registry), Some(started)) = (observed.registry(), observed.started()) else {
        return Err(UpstrokeError::Refused {
            message: format!("run {id}'s log records no task registry"),
        });
    };
    let (edits, composed, read) = match compose(parse_edit_file(&text), registry) {
        Ok((edits, ops)) => {
            let mut read: Vec<TaskEntry> = Vec::new();
            for AmendOp::EditSpec { key, .. } in &ops {
                if read.iter().all(|entry| entry.key != *key) {
                    read.extend(registry.get(*key).cloned());
                }
            }
            (edits, Ok(ops), read)
        }
        Err(problems) => (Vec::new(), Err(problems), Vec::new()),
    };
    Ok(Offer {
        run: id,
        committed: observed.events().len(),
        log: observed.paths().events(),
        started: started.clone(),
        file: file.to_path_buf(),
        edits,
        composed,
        read,
    })
}

impl Offer {
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = TerminalLines::default();
        out.push(format_args!(
            "resume --amend: run {}, {} committed line(s) of {}",
            crate::util::terminal::display_run_id(&self.run),
            self.committed,
            crate::util::terminal::display_run_id(&self.log.display().to_string())
        ));
        match &self.composed {
            Err(problems) => {
                out.push(format_args!(
                    "not an edit this run can be asked about: {} problem(s) in {}",
                    problems.len(),
                    self.file.display()
                ));
                for problem in problems {
                    out.push(format_args!("  {problem}"));
                }
                out.push(format_args!("nothing was appended or dispatched"));
            }
            Ok(_) => {
                out.push(format_args!(
                    "offering {} edit(s) from {}:",
                    self.edits.len(),
                    self.file.display()
                ));
                for edit in &self.edits {
                    out.push(format_args!(
                        "  {} (task {}): {}",
                        edit.display_id,
                        edit.key,
                        edit.changed.join(", ")
                    ));
                }
                out.push(format_args!(
                    "the resume checks that each task is still as this offer read it, then \
                     offers the edits to the run's fold, after its recovery and before it \
                     dispatches anything; a refusal ends it there"
                ));
            }
        }
        out.into_string()
    }

    pub fn apply_to(self, basis: String, opts: &mut ResumeOptions) -> Result<bool, UpstrokeError> {
        let Ok(ops) = self.composed else {
            return Ok(false);
        };
        let amendment = amendment_id(&basis, &ops)?;
        opts.run_id = self.run;
        opts.composed_from = Some(self.started);
        opts.composed_over = Some(self.read);
        opts.amendment = Some(PlanAmended {
            amendment,
            author: AmendmentAuthor::Human {
                via: "resume --amend".to_owned(),
            },
            basis,
            ops,
        });
        Ok(true)
    }
}

fn read_edit_text(file: &Path) -> Result<String, UpstrokeError> {
    let bytes = std::fs::read(file).map_err(|source| UpstrokeError::Io {
        path: file.to_path_buf(),
        source,
    })?;
    String::from_utf8(bytes).map_err(|_| UpstrokeError::Refused {
        message: format!(
            "{} is not UTF-8 text, so it is not an edit file",
            file.display()
        ),
    })
}

fn amendment_id(basis: &str, ops: &[AmendOp]) -> Result<AmendmentId, UpstrokeError> {
    let bytes = serde_json::to_vec(&(basis, ops)).map_err(|error| UpstrokeError::Refused {
        message: format!("the amendment could not be encoded for its id: {error}"),
    })?;
    let mut hasher = Sha256::new();
    hasher.update(AMENDMENT_DOMAIN);
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = format!("{digest:x}");
    hex.truncate(32);
    Ok(AmendmentId(format!("a-{hex}")))
}

fn stopped_reason(outcome: &RunOutcome) -> Option<&'static str> {
    match outcome {
        RunOutcome::Parked => Some("parked on unanswered questions"),
        RunOutcome::BudgetExceeded => Some("at its budget"),
        RunOutcome::Complete | RunOutcome::Halted => None,
    }
}

fn compose(
    file: EditFile,
    registry: &TaskRegistry,
) -> Result<(Vec<Edit>, Vec<AmendOp>), Vec<String>> {
    let mut problems = file.warnings;
    if file.sections.is_empty() {
        problems.push(NO_SECTION.to_owned());
    }
    let mut edits = Vec::with_capacity(file.sections.len());
    let mut ops = Vec::with_capacity(file.sections.len());
    for section in file.sections {
        let title = &section.title;
        let Some(id) = section.written.id.as_deref() else {
            problems.push(format!(
                "section `{title}` names no task: its id= is missing or empty"
            ));
            continue;
        };
        let Some(entry) = registry.key_of(id).and_then(|key| registry.get(key)) else {
            problems.push(format!(
                "section `{title}`: id={id} is not a task of this run"
            ));
            continue;
        };
        problems.extend(attribute_problems(&section, entry));
        edits.push(edit(&section, entry));
        ops.push(AmendOp::EditSpec {
            key: entry.key,
            title: section.title,
            body: section.body,
            acceptance: section.acceptance,
            path_hints: section.path_hints,
        });
    }
    if problems.is_empty() {
        Ok((edits, ops))
    } else {
        Err(problems)
    }
}

fn attribute_problems(section: &EditSection, entry: &TaskEntry) -> Vec<String> {
    let written = &section.written;
    let spec = &entry.spec;
    let depends = written.depends.as_deref();
    let needs = written.needs.as_deref();
    let out = written.out.as_deref();
    let differing = [
        ("kind", scalar(written.kind, Some(spec.kind))),
        ("tier", scalar(written.tier, spec.suggested_tier)),
        ("min", scalar(written.min, spec.min_tier)),
        ("depends", list(depends, &entry.display_deps)),
        ("needs", list(needs, &spec.artifacts_in)),
        ("out", list(out, &spec.artifacts_out)),
    ];
    let title = &section.title;
    let task = &entry.display_id;
    differing
        .into_iter()
        .filter_map(|(name, values)| {
            let (written, run) = values?;
            Some(format!(
                "section `{title}` (task {task}): {name}={written} differs from the run's \
                 {name}={run}; an edit changes only title, body, acceptance and path hints"
            ))
        })
        .collect()
}

fn scalar<T: Eq + Display>(written: Option<T>, run: Option<T>) -> Option<(String, String)> {
    let written = written?;
    if run.as_ref() == Some(&written) {
        return None;
    }
    let run = run.map_or_else(String::new, |run| run.to_string());
    Some((written.to_string(), run))
}

fn list<T: Display>(written: Option<&[String]>, run: &[T]) -> Option<(String, String)> {
    let written = written?;
    let run: Vec<String> = run.iter().map(ToString::to_string).collect();
    let written_names: BTreeSet<&String> = written.iter().collect();
    let run_names: BTreeSet<&String> = run.iter().collect();
    if written_names == run_names {
        return None;
    }
    Some((format!("{written:?}"), format!("{run:?}")))
}

fn edit(section: &EditSection, entry: &TaskEntry) -> Edit {
    let spec = &entry.spec;
    let compared = [
        ("title", section.title != spec.title),
        ("body", section.body != spec.body),
        ("acceptance", section.acceptance != spec.acceptance),
        ("path hints", section.path_hints != spec.path_hints),
    ];
    let changed = compared
        .into_iter()
        .filter(|(_, differs)| *differs)
        .map(|(name, _)| name)
        .collect();
    Edit {
        key: entry.key,
        display_id: entry.display_id.to_string(),
        changed,
    }
}

fn record(ops: Vec<AmendOp>) -> TopologyEvent {
    TopologyEvent::now(TopologyEventBody::PlanAmended {
        data: PlanAmended {
            amendment: AmendmentId(DRY_RUN.to_owned()),
            author: AmendmentAuthor::Human {
                via: DRY_RUN.to_owned(),
            },
            basis: String::new(),
            ops,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::BudgetKind;
    use crate::plan::PlanAdapter;
    use crate::topology::fold::{AmendmentRefusal, FoldError};
    use crate::util::terminal::one_line;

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
            CommitSha, GitRef, IncarnationId, RunStarted4, RunnerContract, RunnerKind,
            RunnerPolicy, TopologyLimits,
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
                fold: crate::topology::fold::TopologyFold::new(
                    crate::topology::fold::FrozenInputs {
                        plan,
                        normalized_plan_digest,
                    },
                ),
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

    #[test]
    fn a_dry_run_admits_an_edit_and_names_what_it_changes() {
        let tree = crate::workspace_manager::fixture::scratch("amend-admits");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);

        let dry = dry_run_of(repo, "admit.md", &[RETITLED_PARSER, REACCEPTED_LEXER]);

        let lines = [
            "would admit: 2 edit(s)",
            "  parser (task 0): title, body",
            "  lexer (task 1): body, acceptance, path hints",
        ];
        assert_eq!(dry.render(), expected(&run, &lines));
        assert!(dry.admitted());
    }

    #[test]
    fn a_dry_run_prints_the_folds_own_refusal() {
        let tree = crate::workspace_manager::fixture::scratch("amend-refuses");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);

        let restated = dry_run_of(repo, "restated.md", &[LEXER]);
        let refusal = refused(AmendmentRefusal::Unchanged { key: 1 });
        let lines = [refusal.as_str(), "  lexer (task 1)"];
        assert_eq!(restated.render(), expected(&run, &lines));
        assert!(!restated.admitted());

        let twice = dry_run_of(repo, "twice.md", &[REWORDED_DOCS, REPHRASED_DOCS]);
        let refusal = refused(AmendmentRefusal::KeyTwice { key: 2 });
        let lines = [refusal.as_str(), "  docs (task 2)", "  docs (task 2)"];
        assert_eq!(twice.render(), expected(&run, &lines));
        assert!(!twice.admitted());
    }

    #[test]
    fn a_second_section_that_changes_nothing_refuses_the_whole_edit() {
        let tree = crate::workspace_manager::fixture::scratch("amend-second-unchanged");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);

        let second = dry_run_of(repo, "second.md", &[RETITLED_PARSER, LEXER]);
        let refusal = refused(AmendmentRefusal::Unchanged { key: 1 });
        let lines = [refusal.as_str(), "  parser (task 0)", "  lexer (task 1)"];
        assert_eq!(second.render(), expected(&run, &lines));
        assert!(!second.admitted());
    }

    #[test]
    fn every_file_problem_is_reported_and_the_fold_is_not_asked() {
        let tree = crate::workspace_manager::fixture::scratch("amend-problems");
        let repo = tree.path();
        let parsed = crate::plan::markdown::MarkdownPlanAdapter
            .parse_with_warnings(&[PARSER, LEXER, CHECKS].concat())
            .expect("a plan with a task of two dependencies parses");
        assert_eq!(parsed.warnings, Vec::<String>::new());
        let run = Schema4Run::started_with(repo, RUN, parsed.plan);

        let not_a_task = "section `Print the tokens`: id=printer is not a task of this run";
        let rows = [
            (
                "warned.md",
                lexer_writing("wibble=frob"),
                "unknown annotation attribute `wibble` in section `Build the lexer`; ignored"
                    .to_owned(),
            ),
            (
                "sectionless.md",
                "Tighten the lexer.\n\n- [ ] Build it\n- [ ] Check it\n".to_owned(),
                "the file has no section: each task to edit is a section of its own, naming its \
                 task with id="
                    .to_owned(),
            ),
            (
                "unnamed.md",
                "## Build the lexer\nTurn the source text into tokens.\n".to_owned(),
                "section `Build the lexer` names no task: its id= is missing or empty".to_owned(),
            ),
            ("unknown.md", PRINTER.to_owned(), not_a_task.to_owned()),
            (
                "kind.md",
                lexer_writing("kind=fix"),
                differs("kind", "fix", "implement"),
            ),
            (
                "tier.md",
                lexer_writing("tier=mid"),
                differs("tier", "mid", "frontier"),
            ),
            (
                "min.md",
                lexer_writing("min=small"),
                differs("min", "small", "mid"),
            ),
            (
                "depends.md",
                lexer_writing("depends=checks"),
                differs("depends", "[\"checks\"]", "[\"parser\"]"),
            ),
            (
                "needs.md",
                lexer_writing("needs=tokens"),
                differs("needs", "[\"tokens\"]", "[\"grammar\"]"),
            ),
            (
                "out.md",
                lexer_writing("out=grammar"),
                differs("out", "[\"grammar\"]", "[\"tokens\"]"),
            ),
        ];
        for (name, text, problem) in &rows {
            let file = repo.join(name);
            let dry = dry_run_of(repo, name, &[text.as_str()]);
            let render = dry.render();
            assert_eq!(render, not_an_edit(&run, &file, &[problem.as_str()]));
            assert!(!dry.admitted(), "{name}");
            assert!(!render.contains("would admit"), "{render}");
            assert!(!render.contains("would refuse"), "{render}");
        }

        let lexer_tier = lexer_writing("tier=mid");
        let two = dry_run_of(repo, "two.md", &[PRINTER, lexer_tier.as_str()]);
        let tier = differs("tier", "mid", "frontier");
        let problems = [not_a_task, tier.as_str()];
        assert_eq!(
            two.render(),
            not_an_edit(&run, &repo.join("two.md"), &problems)
        );
        assert!(!two.admitted());

        let restated = dry_run_of(repo, "restated.md", &[RESTATED_CHECKS]);
        let lines = ["would admit: 1 edit(s)", "  checks (task 2): body"];
        assert_eq!(restated.render(), expected(&run, &lines));
        assert!(restated.admitted());
    }

    #[test]
    fn an_absent_file_and_an_unknown_run_are_errors_not_verdicts() {
        let tree = crate::workspace_manager::fixture::scratch("amend-errors");
        let repo = tree.path();
        let _run = Schema4Run::started(repo, RUN);

        let absent = repo.join("absent.md");
        let Err(error) = dry_run(repo, RUN, &absent) else {
            panic!("an absent edit file is an error, not a verdict");
        };
        assert!(
            matches!(&error, UpstrokeError::Io { path, .. } if *path == absent),
            "{error}"
        );

        let garbled = repo.join("garbled.md");
        crate::workspace_manager::fixture::write_file(&garbled, b"## Lexer\n\xff\n");
        let Err(error) = dry_run(repo, RUN, &garbled) else {
            panic!("an edit file that is not UTF-8 is an error, not a verdict");
        };
        assert!(
            matches!(&error, UpstrokeError::Refused { message } if message.contains("UTF-8")),
            "{error}"
        );

        let good = dry_run_of(repo, "good.md", &[RETITLED_PARSER]);
        assert!(good.admitted());
        let file = repo.join("good.md");
        let unknown = dry_run(repo, "01AMENDNOSUCHRUN0000000001", &file);
        assert!(unknown.is_err(), "a run id that no run has is an error");
    }

    #[test]
    fn a_stopped_run_is_not_checked_and_a_halted_run_is_refused_by_the_fold() {
        let tree = crate::workspace_manager::fixture::scratch("amend-stopped");
        let repo = tree.path();
        let _run = Schema4Run::started(repo, RUN);
        let parked = Schema4Run::parked(repo, PARKED);
        let halted = Schema4Run::halted(repo, HALTED);
        let started = dry_run_of(repo, "edit.md", &[RETITLED_PARSER, REACCEPTED_LEXER]);
        assert!(started.admitted(), "{}", started.render());
        let file = repo.join("edit.md");

        let stopped = dry_run(repo, PARKED, &file).expect("the parked run answers");
        let render = stopped.render();
        let line = not_checked(PARKED, "parked on unanswered questions");
        assert_eq!(render, expected_for(PARKED, &parked, &[line.as_str()]));
        dry_run_of(
            repo,
            "it's a review.md",
            &[RETITLED_PARSER, REACCEPTED_LEXER],
        );
        let quoted = repo.join("it's a review.md");
        let stopped_quoted = dry_run(repo, PARKED, &quoted).expect("the parked run answers");
        assert_eq!(
            stopped_quoted.render(),
            expected_for(PARKED, &parked, &[line.as_str()]),
            "the hint names no file"
        );
        assert!(!render.contains("terminal"), "{render}");
        assert!(!stopped.admitted());

        let over = FoldError::RunIsOver {
            kind: "plan_amended",
            outcome: "halted",
        }
        .to_string();
        assert!(over.contains("terminal"), "{over}");
        let refusal = format!("would refuse: {over}");
        let ended = dry_run(repo, HALTED, &file).expect("the halted run answers");
        let render = ended.render();
        assert!(render.contains(&refusal), "{render}");
        let lines = [refusal.as_str(), "  parser (task 0)", "  lexer (task 1)"];
        assert_eq!(render, expected_for(HALTED, &halted, &lines));
        assert!(!ended.admitted());

        for (outcome, reason) in [
            (RunOutcome::Complete, None),
            (RunOutcome::Parked, Some("parked on unanswered questions")),
            (RunOutcome::Halted, None),
            (RunOutcome::BudgetExceeded, Some("at its budget")),
        ] {
            assert_eq!(stopped_reason(&outcome), reason, "{outcome:?}");
        }
    }

    #[test]
    fn a_budget_stopped_run_names_the_resume_command_the_run_end_report_names() {
        let tree = crate::workspace_manager::fixture::scratch("amend-budget");
        let repo = tree.path();
        let _run = Schema4Run::started(repo, RUN);
        let budget = Schema4Run::budget_stopped(repo, BUDGET, BudgetKind::Run);
        dry_run_of(repo, "edit.md", &[RETITLED_PARSER]);
        let file = repo.join("edit.md");

        let stopped = dry_run(repo, BUDGET, &file).expect("the budget-stopped run answers");
        let render = stopped.render();
        let line = "not checked: run 01AMENDBUDGET0000000000001 is stopped (at its budget) and \
                    takes no record until it is resumed. The resume that takes an edit file asks \
                    the fold itself, after its recovery and before it dispatches anything: \
                    upstroke resume 01AMENDBUDGET0000000000001 --budget <usd> --amend <file>"
            .to_owned();
        let note = crate::engine::RunReport::budget_stop_resume_note(Some(BudgetKind::Run))
            .expect("a stop at the run ceiling is given the config reminder note");
        assert_eq!(
            render,
            expected_for(BUDGET, &budget, &[line.as_str(), note])
        );
        let command = crate::engine::RunReport::budget_resume_command(BUDGET)
            .expect("canonical run id gets a resume command");
        assert!(render.contains(&command), "{command}: {render}");
        assert!(!stopped.admitted());
    }

    #[test]
    fn a_task_ceiling_stopped_run_is_given_the_resume_command_without_the_run_ceiling_flag() {
        let tree = crate::workspace_manager::fixture::scratch("amend-task-budget");
        let repo = tree.path();
        let _run = Schema4Run::started(repo, RUN);
        let budget = Schema4Run::budget_stopped(repo, TASK_BUDGET, BudgetKind::Task);
        dry_run_of(repo, "edit.md", &[RETITLED_PARSER]);
        let file = repo.join("edit.md");

        let stopped = dry_run(repo, TASK_BUDGET, &file).expect("the budget-stopped run answers");
        let render = stopped.render();
        let line = "not checked: run 01AMENDTASKBUDGET000000001 is stopped (at its budget) and \
                    takes no record until it is resumed. The resume that takes an edit file asks \
                    the fold itself, after its recovery and before it dispatches anything: \
                    upstroke resume 01AMENDTASKBUDGET000000001 --amend <file>"
            .to_owned();
        let note = crate::engine::RunReport::budget_stop_resume_note(Some(BudgetKind::Task))
            .expect("a stop at a task ceiling is given the note");
        assert_eq!(
            note,
            "note: a run ceiling given on an earlier command line \
             and a config given to an earlier resume are not kept by this resume; \
             to keep them, give them again on this command"
        );
        assert_eq!(
            render,
            expected_for(TASK_BUDGET, &budget, &[line.as_str(), note])
        );
        let command = crate::engine::RunReport::budget_stop_resume_command(
            TASK_BUDGET,
            Some(BudgetKind::Task),
        )
        .expect("canonical run id gets a resume command");
        assert!(render.contains(&command), "{command}: {render}");
        let mut lines = render.lines();
        let not_checked_line = lines
            .find(|text| text.starts_with("not checked:"))
            .expect("a line starts with `not checked:`");
        let note_line = lines.next().expect("a line follows `not checked:`");
        assert_eq!(note_line, note, "the note follows `not checked:`");
        for advice in [not_checked_line, note_line] {
            assert!(!advice.contains("--budget"), "{advice}");
        }
        assert!(!stopped.admitted());
    }

    #[test]
    fn a_dry_run_changes_nothing_on_disk() {
        let tree = crate::workspace_manager::fixture::scratch("amend-disk");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);
        let parked = Schema4Run::parked(repo, PARKED);
        let admit = repo.join("admit.md");
        let restated = repo.join("restated.md");
        let unknown = repo.join("unknown.md");
        let write = crate::workspace_manager::fixture::write_file;
        write(
            &admit,
            [RETITLED_PARSER, REACCEPTED_LEXER].concat().as_bytes(),
        );
        write(&restated, LEXER.as_bytes());
        write(&unknown, PRINTER.as_bytes());
        let before = snapshot(repo);
        for log in [&run.path, &parked.path] {
            assert!(
                matches!(before.get(log), Some(Some(bytes)) if !bytes.is_empty()),
                "the snapshot holds no bytes of {}",
                log.display()
            );
        }

        let admits = dry_run(repo, RUN, &admit).expect("answer A");
        let lines = [
            "would admit: 2 edit(s)",
            "  parser (task 0): title, body",
            "  lexer (task 1): body, acceptance, path hints",
        ];
        assert_eq!(admits.render(), expected(&run, &lines));
        assert!(admits.admitted());

        let refuses = dry_run(repo, RUN, &restated).expect("answer B");
        let refusal = refused(AmendmentRefusal::Unchanged { key: 1 });
        let lines = [refusal.as_str(), "  lexer (task 1)"];
        assert_eq!(refuses.render(), expected(&run, &lines));
        assert!(!refuses.admitted());

        let problem = "section `Print the tokens`: id=printer is not a task of this run";
        let reports = dry_run(repo, RUN, &unknown).expect("answer C");
        assert_eq!(reports.render(), not_an_edit(&run, &unknown, &[problem]));
        assert!(!reports.admitted());

        let stops = dry_run(repo, PARKED, &admit).expect("answer D");
        let line = not_checked(PARKED, "parked on unanswered questions");
        assert_eq!(
            stops.render(),
            expected_for(PARKED, &parked, &[line.as_str()])
        );
        assert!(!stops.admitted());

        let after = snapshot(repo);
        let changed: Vec<&PathBuf> = before
            .keys()
            .chain(after.keys())
            .filter(|path| before.get(*path) != after.get(*path))
            .collect();
        assert!(after == before, "a dry run changed {changed:?}");
    }

    #[test]
    fn a_dry_run_prints_file_text_one_line_per_line() {
        let tree = crate::workspace_manager::fixture::scratch("amend-escapes");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);
        let titled = "## Build \u{1b}[31mthe&#13;lexer\nTurn the source text into tokens.\n\n";
        let named = "## Check the tokens\n\
            <!-- upstroke: id=\u{1b}[2Jlexer -->\n\
            Check each token.\n";
        let parsed = parse_edit_file(&[titled, named].concat());
        let read: Vec<(&str, Option<&str>)> = parsed
            .sections
            .iter()
            .map(|section| (section.title.as_str(), section.written.id.as_deref()))
            .collect();
        assert_eq!(
            read,
            [
                ("Build \u{1b}[31mthe\rlexer", None),
                ("Check the tokens", Some("\u{1b}[2Jlexer")),
            ]
        );

        let name = if cfg!(unix) {
            "escapes\tedit\nfile.md"
        } else {
            "escapes edit file.md"
        };
        let dry = dry_run_of(repo, name, &[titled, named]);
        let render = dry.render();
        assert!(!render.contains('\u{1b}'), "{render:?}");
        assert!(!render.contains('\r'), "{render:?}");
        assert_eq!(render.lines().count(), 5, "{render:?}");
        assert!(render.contains("escapes edit file.md\n"), "{render:?}");
        let problems = [
            "section `Build \\u{1b}[31mthe lexer` names no task: its id= is missing or empty",
            "section `Check the tokens`: id=\\u{1b}[2Jlexer is not a task of this run",
        ];
        let file = repo.join(name);
        assert_eq!(render, not_an_edit(&run, &file, &problems));
        assert!(!dry.admitted());
    }

    #[test]
    fn a_differing_list_is_printed_name_by_name() {
        let tree = crate::workspace_manager::fixture::scratch("amend-lists");
        let repo = tree.path();
        let plan = "## Producer\n<!-- upstroke: id=a,b -->\n\n\
                    ## Consumer\n<!-- upstroke: id=consumer -->\n";
        let parsed = crate::plan::markdown::MarkdownPlanAdapter
            .parse_with_warnings(plan)
            .expect("a plan whose producer's id holds a comma parses");
        let run = Schema4Run::started_with(repo, RUN, parsed.plan);

        let rows = [
            (
                "two-names.md",
                "## Changed consumer\n<!-- upstroke: id=consumer depends=a,b -->\n",
                "section `Changed consumer` (task consumer): depends=[\"a\", \"b\"] differs from \
                 the run's depends=[\"a,b\"]; an edit changes only title, body, acceptance and \
                 path hints",
            ),
            (
                "no-names.md",
                "## Changed consumer\n<!-- upstroke: id=consumer depends= -->\n",
                "section `Changed consumer` (task consumer): depends=[] differs from the run's \
                 depends=[\"a,b\"]; an edit changes only title, body, acceptance and path hints",
            ),
            (
                "escaped-name.md",
                "## Changed consumer\n<!-- upstroke: id=consumer depends=q\"r\\s -->\n",
                "section `Changed consumer` (task consumer): depends=[\"q\\\"r\\\\s\"] differs \
                 from the run's depends=[\"a,b\"]; an edit changes only title, body, acceptance \
                 and path hints",
            ),
        ];
        for (name, text, problem) in rows {
            let dry = dry_run_of(repo, name, &[text]);
            assert_eq!(
                dry.render(),
                not_an_edit(&run, &repo.join(name), &[problem])
            );
            assert!(!dry.admitted(), "{name}");
        }
    }

    #[test]
    fn a_dry_run_reports_a_needs_or_an_out_written_empty_over_a_tasks_names() {
        let tree = crate::workspace_manager::fixture::scratch("amend-empty-lists");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);

        let rows = [
            (
                "needs.md",
                lexer_writing("needs="),
                differs("needs", "[]", "[\"grammar\"]"),
            ),
            (
                "out.md",
                lexer_writing("out="),
                differs("out", "[]", "[\"tokens\"]"),
            ),
        ];
        for (name, text, problem) in &rows {
            let dry = dry_run_of(repo, name, &[text.as_str()]);
            assert_eq!(
                dry.render(),
                not_an_edit(&run, &repo.join(name), &[problem.as_str()]),
                "{name}"
            );
            assert!(!dry.admitted(), "{name}");
        }
    }

    #[test]
    fn a_written_empty_list_matches_a_task_with_no_names_there() {
        let tree = crate::workspace_manager::fixture::scratch("amend-empty-matches");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);
        let written = REWORDED_DOCS.replacen("id=docs", "id=docs needs= out=", 1);
        let parsed = parse_edit_file(&written);
        let [section] = parsed.sections.as_slice() else {
            panic!("the edit is one section: {written}");
        };
        assert_eq!(section.written.needs, Some(Vec::new()), "{written}");
        assert_eq!(section.written.out, Some(Vec::new()), "{written}");

        let dry = dry_run_of(repo, "empty.md", &[written.as_str()]);
        let lines = ["would admit: 1 edit(s)", "  docs (task 2): body"];
        assert_eq!(dry.render(), expected(&run, &lines));
        assert!(dry.admitted());
    }

    #[test]
    fn a_refused_value_is_reported_with_no_plan_default() {
        let tree = crate::workspace_manager::fixture::scratch("amend-refused-values");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);

        let text = "## Fix the parser\n\
                    <!-- upstroke: id= kind=mistyped tier=mistyped min=mistyped -->\n";
        let dry = dry_run_of(repo, "mistyped.md", &[text]);
        let render = dry.render();
        let problems = [
            "empty id in section `Fix the parser`; an edit derives no id from the title",
            "unknown kind `mistyped` in section `Fix the parser`; an edit changes only \
             title, body, acceptance and path hints",
            "unknown tier `mistyped` in section `Fix the parser`; an edit changes only \
             title, body, acceptance and path hints",
            "unknown min tier `mistyped` in section `Fix the parser`; an edit changes only \
             title, body, acceptance and path hints",
            "section `Fix the parser` names no task: its id= is missing or empty",
        ];
        let file = repo.join("mistyped.md");
        assert_eq!(render, not_an_edit(&run, &file, &problems));
        assert!(!dry.admitted());
        let plan_clauses = [
            "the id is derived from the title",
            "falling back to heuristics",
            "ignored, routing chooses the tier",
            "ignored, so no floor binds and the task may run at any tier",
        ];
        for clause in plan_clauses {
            assert!(!render.contains(clause), "{clause}: {render}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_file_piped_through_a_fifo_is_read_to_its_end() {
        use std::sync::mpsc::RecvTimeoutError;
        use std::time::{Duration, Instant};

        // `REACCEPTED_LEXER` with its marker comment moved to the end, and no line feed after
        // it. The marker alone names the task and its last byte closes it, so the edit cut
        // short at any byte leaves no section that names the lexer.
        const LEXER_MARKED_LAST: &str = "## Build the lexer\n\
            Turn the source text into tokens.\n\
            \n\
            Acceptance:\n\
            - every token carries its span\n\
            - an unknown byte becomes an error token\n\
            <!-- upstroke: id=lexer paths=src/lexer,src/span -->";

        let tree = crate::workspace_manager::fixture::scratch("amend-fifo");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);
        // 2 MiB of line feeds, twice Linux's `pipe-max-size` (1 MiB by default), the largest pipe
        // buffer an unprivileged reader can set: no single read of the fifo can hold the whole
        // edit, so a reader that stops after one read never reaches the lexer's marker.
        let padding = "\n".repeat(2 * 1024 * 1024);
        let bytes = [RETITLED_PARSER, padding.as_str(), LEXER_MARKED_LAST]
            .concat()
            .into_bytes();
        let padded = RETITLED_PARSER.len() + padding.len();
        let lines = [
            "would admit: 2 edit(s)",
            "  parser (task 0): title, body",
            "  lexer (task 1): body, acceptance, path hints",
        ];
        let whole = expected(&run, &lines);
        let control = repo.join("control.md");
        let fifo = repo.join("piped.md");
        crate::workspace_manager::fixture::make_fifo(&fifo);

        // One deadline bounds everything from here on: the three controls, the fifo's dry run
        // and its writer. It catches a wedged end, and a healthy run ends long before it.
        let bound = Duration::from_secs(60);
        let deadline = Instant::now() + bound;
        let piped = fifo.clone();
        let piped_bytes = bytes.clone();
        let (wrote, writes) = std::sync::mpsc::channel();
        let writing = std::thread::spawn(move || {
            crate::workspace_manager::fixture::write_file(&piped, &piped_bytes);
            // Sent before the thread ends, and so before its thread-local destructors run.
            let _ = wrote.send(());
        });
        let (answered, answers) = std::sync::mpsc::channel();
        let repo = repo.to_path_buf();
        let reading = std::thread::spawn(move || {
            // The controls come first, through an ordinary file at one path, while the writer
            // waits for the fifo to be opened: the whole bytes give the answer the fifo must give,
            // and the bytes cut short give another.
            let render_of = |content: &[u8]| {
                crate::workspace_manager::fixture::write_file(&control, content);
                dry_run(&repo, RUN, &control)
                    .expect("the dry run answers an ordinary file")
                    .render()
            };
            let controls = [
                render_of(&bytes),
                render_of(&bytes[..bytes.len() - 1]),
                render_of(&bytes[..padded]),
            ];
            let answer = dry_run(&repo, RUN, &fifo)
                .map(|dry| (dry.render(), dry.admitted()))
                .map_err(|error| error.to_string());
            // A send fails only after the test has failed and stopped waiting.
            let _ = answered.send((controls, answer));
        });

        // Both waits take turns in short slices under the one deadline, so a thread that ends
        // without its message fails the test at once, with no wait for the other.
        let slice = Duration::from_millis(10);
        let mut reply = None;
        let mut written = false;
        loop {
            if !written {
                match writes.recv_timeout(slice) {
                    Ok(()) => written = true,
                    Err(RecvTimeoutError::Disconnected) => panic!(
                        "the writer failed: its thread ended without its message, so \
                         `write_file` did not write the whole edit file into the fifo"
                    ),
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
            if reply.is_none() {
                match answers.recv_timeout(slice) {
                    Ok(received) => reply = Some(received),
                    Err(RecvTimeoutError::Disconnected) => {
                        panic!("the dry run's thread ended without an answer")
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
            let missing = match (reply.is_some(), written) {
                (true, true) => break,
                (true, false) => "the writer did not finish writing the edit file into the fifo",
                (false, true) => "the dry run did not answer",
                (false, false) => "the dry run did not answer, and the writer did not finish",
            };
            assert!(Instant::now() < deadline, "{missing} within {bound:?}");
        }
        #[deny(clippy::unreachable)]
        let Some(([full, short, parser_only], answer)) = reply else {
            panic!("the wait ends only once the dry run has answered")
        };
        assert!(written, "the FIFO writer must finish before the wait ends");
        assert_eq!(full, whole, "the whole bytes");
        assert_ne!(short, whole, "the bytes without their last byte");
        assert_ne!(parser_only, whole, "the bytes cut where the padding ends");
        let (render, admitted) = answer.expect("the dry run answers");
        assert_eq!(render, whole, "the fifo's render");
        assert!(admitted);
        // Neither thread is joined: a join also waits for a thread's thread-local destructors,
        // and no deadline bounds that wait. Dropping a handle detaches its thread.
        drop(writing);
        drop(reading);
    }

    #[test]
    fn an_offer_holds_the_ops_a_dry_run_would_ask_about() {
        let tree = crate::workspace_manager::fixture::scratch("amend-offer");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);
        let file = repo.join("offer.md");
        crate::workspace_manager::fixture::write_file(
            &file,
            [RETITLED_PARSER, REACCEPTED_LEXER].concat().as_bytes(),
        );
        let prefix = &RUN[..14];

        let offered = offer(repo, prefix, &file).expect("the offer composes");

        let lines = [
            format!(
                "resume --amend: run {RUN}, {} committed line(s) of {}",
                run.committed,
                expected_path(&run.path)
            ),
            format!("offering 2 edit(s) from {}:", expected_path(&file)),
            "  parser (task 0): title, body".to_owned(),
            "  lexer (task 1): body, acceptance, path hints".to_owned(),
            "the resume checks that each task is still as this offer read it, then offers the \
             edits to the run's fold, after its recovery and before it dispatches anything; a \
             refusal ends it there"
                .to_owned(),
        ];
        let mut expected = String::new();
        for line in &lines {
            expected.push_str(line);
            expected.push('\n');
        }
        assert_eq!(offered.render(), expected);

        let basis = "the parser gains its precedence table and the lexer its error token";
        let mut opts = ResumeOptions::new(prefix.to_owned(), repo.to_path_buf());
        let applied = offered.apply_to(basis.to_owned(), &mut opts);
        assert!(matches!(applied, Ok(true)), "{applied:?}");
        assert_eq!(opts.run_id, RUN);

        let op = |key: TaskKey, text: &str| {
            let mut sections = parse_edit_file(text).sections.into_iter();
            let section = sections.next().expect("the constant is a section");
            assert!(sections.next().is_none(), "{text}");
            AmendOp::EditSpec {
                key,
                title: section.title,
                body: section.body,
                acceptance: section.acceptance,
                path_hints: section.path_hints,
            }
        };
        let ops = vec![
            op(TaskKey(0), RETITLED_PARSER),
            op(TaskKey(1), REACCEPTED_LEXER),
        ];
        let id = amendment_id(basis, &ops).expect("the expected ops encode");
        let hex = id.0.strip_prefix("a-").expect("the id begins with a-");
        assert_eq!(hex.len(), 32, "{id:?}");
        assert!(hex.bytes().all(|byte| byte.is_ascii_hexdigit()), "{id:?}");
        assert_eq!(hex, hex.to_ascii_lowercase(), "{id:?}");
        let amended = PlanAmended {
            amendment: id,
            author: AmendmentAuthor::Human {
                via: "resume --amend".to_owned(),
            },
            basis: basis.to_owned(),
            ops,
        };
        assert_eq!(opts.amendment, Some(amended));
        let started = run
            .fold
            .started()
            .expect("the started run's fold holds its run_started");
        assert_eq!(opts.composed_from.as_ref(), Some(started));
    }

    #[test]
    fn an_offer_hands_a_resume_each_task_it_edits_as_read_in_order_of_first_mention() {
        let tree = crate::workspace_manager::fixture::scratch("amend-offer-read");
        let repo = tree.path();
        let _run = Schema4Run::started(repo, RUN);
        let file = repo.join("offer.md");
        crate::workspace_manager::fixture::write_file(
            &file,
            [REACCEPTED_LEXER, RETITLED_PARSER].concat().as_bytes(),
        );

        let offered = offer(repo, RUN, &file).expect("the offer composes");
        let mut opts = ResumeOptions::new(RUN.to_owned(), repo.to_path_buf());
        let applied = offered.apply_to("the lexer, then the parser".to_owned(), &mut opts);
        assert!(matches!(applied, Ok(true)), "{applied:?}");

        let observed = observe(repo, RUN)
            .expect("the run is observed")
            .expect("the run is a schema-4 run");
        let registry = observed.registry().expect("the run records its registry");
        let entry = |id: &str| {
            registry
                .key_of(id)
                .and_then(|key| registry.get(key))
                .cloned()
                .expect("the fixture's plan names the task")
        };
        assert_eq!(
            opts.composed_over,
            Some(vec![entry("lexer"), entry("parser")])
        );
    }

    #[test]
    fn the_debug_of_applied_options_names_the_tasks_read_and_not_their_replaced_text() {
        let tree = crate::workspace_manager::fixture::scratch("amend-options-debug");
        let repo = tree.path();
        let _run = Schema4Run::started(repo, RUN);
        let file = repo.join("offer.md");
        crate::workspace_manager::fixture::write_file(
            &file,
            b"## Build the lexer\n<!-- upstroke: id=lexer -->\nReplacement.\n",
        );

        let offered = offer(repo, RUN, &file).expect("the offer composes");
        let mut opts = ResumeOptions::new(RUN.to_owned(), repo.to_path_buf());
        let applied = offered.apply_to(String::new(), &mut opts);
        assert!(matches!(applied, Ok(true)), "{applied:?}");

        let debug = format!("{opts:?}");
        assert!(debug.contains("Replacement."), "{debug}");
        assert!(
            !debug.contains("Turn the source text into tokens."),
            "{debug}"
        );
        assert!(debug.contains("composed_over: Some([TaskKey("), "{debug}");
    }

    #[test]
    fn an_offer_reads_a_task_once_however_many_sections_name_it() {
        let tree = crate::workspace_manager::fixture::scratch("amend-offer-read-once");
        let repo = tree.path();
        let _run = Schema4Run::started(repo, RUN);
        let file = repo.join("offer.md");
        crate::workspace_manager::fixture::write_file(
            &file,
            [REWORDED_DOCS, REPHRASED_DOCS].concat().as_bytes(),
        );

        let offered = offer(repo, RUN, &file).expect("the offer composes");
        let mut opts = ResumeOptions::new(RUN.to_owned(), repo.to_path_buf());
        let applied = offered.apply_to("the docs, worded twice".to_owned(), &mut opts);
        assert!(matches!(applied, Ok(true)), "{applied:?}");

        let observed = observe(repo, RUN)
            .expect("the run is observed")
            .expect("the run is a schema-4 run");
        let registry = observed.registry().expect("the run records its registry");
        let docs = registry
            .key_of("docs")
            .and_then(|key| registry.get(key))
            .cloned()
            .expect("the fixture's plan names the docs task");
        let Some(amended) = &opts.amendment else {
            panic!("the offer of two sections sets no amendment");
        };
        let keys: Vec<TaskKey> = amended
            .ops
            .iter()
            .map(|AmendOp::EditSpec { key, .. }| *key)
            .collect();
        assert_eq!(keys, [docs.key, docs.key], "{amended:?}");
        assert_eq!(opts.composed_over, Some(vec![docs]));
    }

    #[test]
    fn an_offer_with_file_problems_lists_them_and_holds_no_request() {
        let tree = crate::workspace_manager::fixture::scratch("amend-offer-problems");
        let repo = tree.path();
        let parsed = crate::plan::markdown::MarkdownPlanAdapter
            .parse_with_warnings(&[PARSER, LEXER, CHECKS].concat())
            .expect("a plan with a task of two dependencies parses");
        assert_eq!(parsed.warnings, Vec::<String>::new());
        let run = Schema4Run::started_with(repo, RUN, parsed.plan);
        let file = repo.join("two.md");
        let lexer_tier = lexer_writing("tier=mid");
        crate::workspace_manager::fixture::write_file(
            &file,
            [PRINTER, lexer_tier.as_str()].concat().as_bytes(),
        );

        let offered = offer(repo, RUN, &file).expect("the offer answers");

        let tier = differs("tier", "mid", "frontier");
        let expected = format!(
            "resume --amend: run {RUN}, {} committed line(s) of {}\n\
             not an edit this run can be asked about: 2 problem(s) in {}\n  \
             section `Print the tokens`: id=printer is not a task of this run\n  \
             {tier}\n\
             nothing was appended or dispatched\n",
            run.committed,
            expected_path(&run.path),
            expected_path(&file)
        );
        assert_eq!(offered.render(), expected);

        let basis = "the lexer is asked for a cheaper tier";
        let mut opts = ResumeOptions::new(RUN.to_owned(), repo.to_path_buf());
        let applied = offered.apply_to(basis.to_owned(), &mut opts);
        assert!(matches!(applied, Ok(false)), "{applied:?}");
        assert_eq!(opts.run_id, RUN);
        assert_eq!(opts.amendment, None);
        assert_eq!(opts.composed_from, None);
    }

    #[test]
    fn an_offer_reads_a_stopped_run_and_changes_nothing_on_disk() {
        let tree = crate::workspace_manager::fixture::scratch("amend-offer-stopped");
        let repo = tree.path();
        let run = Schema4Run::started(repo, RUN);
        let parked = Schema4Run::parked(repo, PARKED);
        let file = repo.join("offer.md");
        crate::workspace_manager::fixture::write_file(&file, RETITLED_PARSER.as_bytes());
        let before = snapshot(repo);
        for log in [&run.path, &parked.path] {
            assert!(
                matches!(before.get(log), Some(Some(bytes)) if !bytes.is_empty()),
                "the snapshot holds no bytes of {}",
                log.display()
            );
        }

        let offered = offer(repo, PARKED, &file).expect("the parked run offers");
        let render = offered.render();
        let first = format!(
            "resume --amend: run {PARKED}, {} committed line(s) of {}",
            parked.committed,
            expected_path(&parked.path)
        );
        assert_eq!(render.lines().next(), Some(first.as_str()), "{render}");
        assert!(render.contains("offering 1 edit(s)"), "{render}");

        let basis = "the parser gains its precedence table";
        let mut opts = ResumeOptions::new(PARKED.to_owned(), repo.to_path_buf());
        let applied = offered.apply_to(basis.to_owned(), &mut opts);
        assert!(matches!(applied, Ok(true)), "{applied:?}");
        assert_eq!(opts.run_id, PARKED);
        let Some(amended) = &opts.amendment else {
            panic!("an offer on a parked run sets no amendment");
        };
        let Some(started) = &opts.composed_from else {
            panic!("an offer on a parked run hands no run_started");
        };
        assert_eq!(started.run_id, PARKED);
        let [AmendOp::EditSpec { key, title, .. }] = amended.ops.as_slice() else {
            panic!("the amendment holds other than one edit: {amended:?}");
        };
        assert_eq!(*key, TaskKey(0), "{amended:?}");
        assert_eq!(title.as_str(), "Shape the parser grammar");

        let after = snapshot(repo);
        let changed: Vec<&PathBuf> = before
            .keys()
            .chain(after.keys())
            .filter(|path| before.get(*path) != after.get(*path))
            .collect();
        assert!(after == before, "an offer changed {changed:?}");
    }

    #[test]
    fn the_same_basis_and_edits_give_one_amendment_id_and_another_basis_another() {
        let _tree = crate::workspace_manager::fixture::scratch("amend-offer-id");
        let edit = |body: &str| {
            vec![AmendOp::EditSpec {
                key: TaskKey(0),
                title: "Shape the parser grammar".to_owned(),
                body: body.to_owned(),
                acceptance: vec!["the grammar names every token".to_owned()],
                path_hints: vec!["src/parser".to_owned()],
            }]
        };
        let first = edit("Write the grammar, with its precedence table.");
        let second = edit("Write the grammar, with its associativity table.");
        let basis = "the parser gains its precedence table";
        let other = "the parser gains its associativity table";

        let once = amendment_id(basis, &first).expect("the ops encode");
        let again = amendment_id(basis, &first).expect("the ops encode");
        assert_eq!(once, again);
        let rebased = amendment_id(other, &first).expect("the ops encode");
        assert_ne!(once, rebased);
        let reworded = amendment_id(basis, &second).expect("the ops encode");
        assert_ne!(once, reworded);

        for id in [&once, &rebased, &reworded] {
            let hex = id.0.strip_prefix("a-").expect("the id begins with a-");
            assert_eq!(hex.len(), 32, "{id:?}");
            assert!(hex.bytes().all(|byte| byte.is_ascii_hexdigit()), "{id:?}");
            assert_eq!(hex, hex.to_ascii_lowercase(), "{id:?}");
        }
    }

    #[test]
    fn dry_run_and_schema_4_status_omit_copyable_resume_command_for_non_shell_safe_run_ids() {
        #[cfg(unix)]
        const BAD_IDS: &[&str] = &[
            "review copy",
            "01ABCZT'JR'",
            "trial*",
            "x\u{2028}FORGED\u{2029}y",
        ];
        #[cfg(not(unix))]
        const BAD_IDS: &[&str] = &["review copy", "01ABCZT'JR'", "x\u{2028}FORGED\u{2029}y"];
        for &bad_id in BAD_IDS {
            let tree = crate::workspace_manager::fixture::scratch("amend-non-canonical");
            let repo = tree.path();
            let _interrupted = Schema4Run::started(repo, bad_id);
            let status = crate::status::load(repo, Some(bad_id)).expect("schema-4 status");
            let status_rendered = crate::status::render(&status);
            assert!(
                !status_rendered.contains('\u{2028}') && !status_rendered.contains('\u{2029}'),
                "schema-4 status must escape Unicode line/paragraph separators for {bad_id:?}:\n{status_rendered}"
            );
            assert!(
                !status_rendered.contains(&format!("upstroke resume {bad_id}")),
                "schema-4 status must not print unquoted resume for {bad_id:?}:\n{status_rendered}"
            );
            assert!(
                status_rendered.contains(&format!(
                    "no copyable resume command printed: run id {bad_id:?} is not shell-safe"
                )) && status_rendered.contains("schema-4 resume refuses non-ULID run ids")
                    && !status_rendered.contains("quote it for your shell"),
                "schema-4 status should explain ULID refusal for {bad_id:?}:\n{status_rendered}"
            );

            for budget_kind in [BudgetKind::Run, BudgetKind::Task] {
                let stopped_tree =
                    crate::workspace_manager::fixture::scratch("amend-non-canonical-budget");
                let stopped_repo = stopped_tree.path();
                let _budget = Schema4Run::budget_stopped(stopped_repo, bad_id, budget_kind);
                let file = stopped_repo.join("edit.md");
                crate::workspace_manager::fixture::write_file(&file, RETITLED_PARSER.as_bytes());
                let stopped = dry_run(stopped_repo, bad_id, &file).expect("amend dry_run");
                let amend_rendered = stopped.render();
                assert!(
                    !amend_rendered.contains('\u{2028}') && !amend_rendered.contains('\u{2029}'),
                    "amend --dry-run must escape Unicode line/paragraph separators for {bad_id:?}:\n{amend_rendered}"
                );
                let refusal = crate::workspace_manager::WorkspaceManager::derive(
                    stopped_repo,
                    stopped_repo,
                    bad_id,
                    "review",
                )
                .expect_err("schema-4 workspace rejects this run id");
                assert!(refusal.to_string().contains("ULID"), "{refusal}");
                assert!(
                    !amend_rendered.contains(&format!("upstroke resume {bad_id}")),
                    "amend --dry-run must not print unquoted resume for {bad_id:?}:\n{amend_rendered}"
                );
                assert!(
                    !amend_rendered.contains("on this command"),
                    "amend --dry-run must not emit a command note when the command is suppressed for {bad_id:?}:\n{amend_rendered}"
                );
                assert!(
                    amend_rendered.contains(&format!(
                        "no copyable resume command printed: run id {bad_id:?} is not shell-safe"
                    )) && amend_rendered.contains("schema-4 resume refuses non-ULID run ids")
                        && !amend_rendered.contains("quote it for your shell"),
                    "amend --dry-run should explain ULID refusal for {bad_id:?}:\n{amend_rendered}"
                );
            }
        }
    }
}
