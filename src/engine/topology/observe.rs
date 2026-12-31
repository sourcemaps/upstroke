use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::engine::RunReport;
use crate::error::UpstrokeError;
use crate::events::RunOutcome;
use crate::interaction::Sleeper;
use crate::ir::{Question, TaskId};
use crate::rundir::{self, RunPaths};
use crate::topology::events::{
    AttemptSettlement, BudgetStop, FrozenQuestion, FrozenSpawn, RunStarted4, RunnerKind,
    SettlementTransition, SpawnAdmission, TopologyEvent, TopologyEventBody, UnavailableOutcome,
};
use crate::topology::fold::FoldError;
use crate::topology::fold::{OpenQuestion, QuestionOrigin, TopologyFold};
use crate::topology::registry::{TaskKey, TaskRegistry};
use crate::topology::schema::{
    MAX_READABLE_SCHEMA, ReaderSelection, probe_header, select_for_schema, select_reader,
};
use crate::util::terminal::{TerminalLines, one_line};

use super::closure;
use super::report::{TopologyReport, outcome_label};

const STABLE_READ_ATTEMPTS: usize = 8;

pub struct Observed {
    run_id: String,
    log: PathBuf,
    paths: RunPaths,
    torn_tail: usize,
    running: bool,
    events: Vec<TopologyEvent>,
    fold: TopologyFold,
}

pub fn is_topology_log(bytes: &[u8], log: &Path) -> Result<bool, UpstrokeError> {
    let Ok(header) = probe_header(bytes) else {
        return Ok(false);
    };
    match select_for_schema(header.schema, MAX_READABLE_SCHEMA) {
        Ok(ReaderSelection::Topology) => Ok(true),
        Ok(ReaderSelection::Legacy { .. }) => Ok(false),
        Err(refusal) => Err(UpstrokeError::Refused {
            message: format!("{refusal} ({})", log.display()),
        }),
    }
}

pub fn observe(repo_root: &Path, run_id: &str) -> Result<Option<Observed>, UpstrokeError> {
    let public = rundir::public_dir(repo_root, run_id);
    let log = public.join(rundir::EVENT_LOG);
    let probe = super::entry::read_initial_log(&log)?;
    if !is_topology_log(&probe, &log)? {
        return Ok(None);
    }
    let (bytes, running) = stable_read(&log, &public)?;
    observe_bytes(run_id, &public, &bytes, running).map(Some)
}

pub fn observe_bytes(
    run_id: &str,
    public: &Path,
    bytes: &[u8],
    running: bool,
) -> Result<Observed, UpstrokeError> {
    let log = public.join(rundir::EVENT_LOG);
    // `committed_len` never exceeds `bytes.len()`, so this split always succeeds. Its
    // checked form turns a defect there into "no committed line", never a panic (§7).
    let (committed, tail) = bytes
        .split_at_checked(committed_len(bytes))
        .unwrap_or((Default::default(), bytes));
    let (paths, events, fold) = checked_replay(run_id, public, &log, committed)?;
    Ok(Observed {
        run_id: run_id.to_owned(),
        log,
        paths,
        torn_tail: tail.len(),
        running,
        events,
        fold,
    })
}

fn committed_len(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |last| last + 1)
}

fn read_log(log: &Path) -> Result<Vec<u8>, UpstrokeError> {
    crate::util::read_file_bounded(log).map_err(|source| UpstrokeError::Io {
        path: log.to_path_buf(),
        source,
    })
}

fn stable_read(log: &Path, public: &Path) -> Result<(Vec<u8>, bool), UpstrokeError> {
    for _ in 0..STABLE_READ_ATTEMPTS {
        let held_before = rundir::is_running(public);
        let first = read_log(log)?;
        let second = read_log(log)?;
        let held_after = rundir::is_running(public);
        let kept = committed_len(&first);
        if held_before == held_after && second.get(..kept) == first.get(..kept) {
            return Ok((second, held_after));
        }
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "{} kept changing under its committed lines, or its run changed hands, across {} \
             reads; a log only grows at its end, so nothing is reported from it. Retry once the \
             transition settles",
            log.display(),
            STABLE_READ_ATTEMPTS
        ),
    })
}

fn checked_replay(
    run_id: &str,
    public: &Path,
    log: &Path,
    committed: &[u8],
) -> Result<(RunPaths, Vec<TopologyEvent>, TopologyFold), UpstrokeError> {
    let refused = |message: String| UpstrokeError::EventLog {
        path: log.to_path_buf(),
        message,
    };
    let events = TopologyFold::parse_log(committed).map_err(|error| refused(error.to_string()))?;
    let Some(TopologyEventBody::RunStarted { data: started }) =
        events.first().map(|event| &event.body)
    else {
        return Err(refused(
            "the log's first committed line is not a schema-4 `run_started`".to_owned(),
        ));
    };
    if started.run_id != run_id {
        return Err(refused(format!(
            "run_started id `{}` does not match directory `{run_id}`",
            started.run_id
        )));
    }
    let paths = RunPaths::from_parts(public.to_path_buf(), PathBuf::from(&started.private_dir));
    let inputs = super::entry::frozen_inputs(&paths, started)?;
    let fold = TopologyFold::replay(inputs, &events).map_err(|error| refused(error.to_string()))?;
    Ok((paths, events, fold))
}

impl Observed {
    #[must_use]
    pub fn paths(&self) -> &RunPaths {
        &self.paths
    }

    #[must_use]
    pub fn running(&self) -> bool {
        self.running
    }

    #[must_use]
    pub fn torn_tail(&self) -> usize {
        self.torn_tail
    }

    #[must_use]
    pub fn events(&self) -> &[TopologyEvent] {
        &self.events
    }

    #[must_use]
    pub fn started(&self) -> Option<&RunStarted4> {
        self.fold.started()
    }

    #[must_use]
    pub fn registry(&self) -> Option<&TaskRegistry> {
        self.fold.registry()
    }

    #[must_use]
    pub fn finished(&self) -> bool {
        self.fold.finished().is_some()
    }

    #[must_use]
    pub fn outcome(&self) -> Option<&RunOutcome> {
        self.fold.finished()
    }

    #[must_use]
    pub fn budget_stop(&self) -> Option<BudgetStop> {
        self.fold.budget_stop()
    }

    pub fn would_admit(&self, event: &TopologyEvent) -> Result<(), FoldError> {
        self.fold.plan_transition(event)?;
        Ok(())
    }

    pub fn report(&self) -> Result<TopologyReport, UpstrokeError> {
        TopologyReport::derive(&self.run_id, &self.fold, &self.events)
    }

    #[must_use]
    pub fn display_id(&self, key: TaskKey) -> String {
        self.registry()
            .and_then(|registry| registry.get(key))
            .map_or_else(
                || format!("k{}", key.0),
                |entry| entry.display_id.to_string(),
            )
    }

    #[must_use]
    pub fn open_questions(&self) -> Vec<OpenAsked> {
        self.fold
            .open_questions()
            .map(|open| open.values().map(|asked| self.asked(asked)).collect())
            .unwrap_or_default()
    }

    fn asked(&self, open: &OpenQuestion) -> OpenAsked {
        let frozen = &open.question;
        OpenAsked {
            question: Question {
                id: frozen.id.clone(),
                kind: frozen.kind,
                affected_tasks: vec![TaskId(self.display_id(frozen.key))],
                context: frozen.context.clone(),
                options: frozen.options.clone(),
            },
            binds_an_agent: open.origin == QuestionOrigin::Admission && open.binding.is_some(),
        }
    }

    pub fn render(&self) -> Result<String, UpstrokeError> {
        let report = self.report()?;
        let mut rendered = report.render();
        let accounting = self.accounting();
        let mut warned = TerminalLines::default();
        for warning in &accounting.warnings {
            warned.push(format_args!("warning: {warning}"));
        }
        rendered.push_str(&warned.into_string());
        rendered.push_str(&accounting.render_ledger());
        rendered.push_str(&accounting.render_amendments());
        let mut out = TerminalLines::default();
        out.push(format_args!(
            "log: schema 4, {} committed line(s) in {}",
            self.events.len(),
            crate::util::terminal::display_run_id(&self.log.display().to_string())
        ));
        if self.running {
            out.push(format_args!(
                "state: running now (another process holds this run)"
            ));
        } else if report.outcome.is_none() {
            match crate::util::terminal::resume_command(&self.run_id, "") {
                Some(command) => {
                    out.push(format_args!(
                        "state: interrupted — this run stopped without finishing. Continue it with:"
                    ));
                    out.push(format_args!("    {command}"));
                }
                None => {
                    out.push(format_args!(
                        "state: interrupted — this run stopped without finishing."
                    ));
                    out.push(format_args!(
                        "{}",
                        crate::util::terminal::schema_4_non_shell_safe_resume_note(&self.run_id)
                    ));
                }
            }
        }
        if self.torn_tail > 0 {
            out.push(format_args!(
                "warning: the log ends in {} byte(s) after its last commit marker; they are not \
                 an event, status leaves them where they are, and the next write command on this \
                 run settles them",
                self.torn_tail
            ));
        }
        let open = self.open_questions();
        if !open.is_empty() {
            out.push(format_args!("waiting on {} answer(s):", open.len()));
            for asked in &open {
                out.push(format_args!("    upstroke answer {}", asked.question.id));
            }
        }
        out.push(format_args!(
            "transcripts: {}",
            crate::util::terminal::display_run_id(&self.paths.private.display().to_string())
        ));
        rendered.push_str(&out.into_string());
        Ok(rendered)
    }

    /// The accounting projection `run` reports (`RunReport::from_topology`): the
    /// task ledger, the known total and its floors, the per-pool drain and the
    /// integration reviews each task paid for. For an interrupted run it is read
    /// over the committed log followed by the interrupted settlements its resume
    /// will append for what is in flight, so the spend nobody can know is a floor
    /// here as it will be in the log. An attempt whose `attempt_charged` is in the
    /// log keeps the prices that charge recorded, and its total is a floor all the
    /// same: what it spent beyond the charge is unknown.
    fn accounting(&self) -> RunReport {
        RunReport::from_topology(&self.fold, &self.accounting_events(), Vec::new())
    }

    #[must_use]
    pub(crate) fn accounting_events(&self) -> Cow<'_, [TopologyEvent]> {
        if self.running || self.finished() {
            return Cow::Borrowed(&self.events);
        }
        // An owned snapshot is the intended semantics: the view adds settlements the
        // log does not hold yet, and `self.events` stays the committed log that
        // `describe` and `follow` print. Closure's settlement bodies are reused for
        // their identities; their halt details reach no line of the ledger.
        let mut settled = self.events.clone();
        settled.extend(
            closure::in_flight(&self.fold)
                .iter()
                .map(|item| TopologyEvent::now(item.interrupted())),
        );
        Cow::Owned(settled)
    }

    #[must_use]
    pub fn describe(&self, event: &TopologyEvent) -> String {
        let detail = match &event.body {
            TopologyEventBody::RunStarted { data } => format!(
                " run {} (schema {}, {} runner)",
                crate::util::terminal::display_run_id(&data.run_id),
                data.schema,
                runner_kind(data.runner.kind)
            ),
            TopologyEventBody::RunResumed { data } => {
                format!(" incarnation {}", data.incarnation)
            }
            TopologyEventBody::AttemptStarted { data } => format!(
                " task {} attempt {} rung {} ({} {})",
                self.display_id(data.key),
                data.attempt.0,
                data.rung,
                data.binding.agent,
                data.binding.model
            ),
            TopologyEventBody::AttemptFinished { data } => format!(
                " task {} attempt {}{}",
                self.display_id(data.key),
                data.attempt.0,
                if data.record.failure.is_some() {
                    ": failed"
                } else {
                    ""
                }
            ),
            TopologyEventBody::AttemptCharged { data } => format!(
                " task {} attempt {}: {}{} review pass(es)",
                self.display_id(data.key),
                data.attempt.0,
                data.cost_usd
                    .map_or_else(String::new, |usd| format!("worker ${usd:.4}, ")),
                data.reviews.len()
            ),
            TopologyEventBody::AttemptInterrupted { data } => format!(
                " task {} attempt {}",
                self.display_id(data.key),
                data.attempt.0
            ),
            TopologyEventBody::TaskMerged { data } => format!(
                " {} ({})",
                data.merged_sha.0,
                data.satisfies
                    .iter()
                    .map(|key| self.display_id(*key))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            TopologyEventBody::QuestionRaised { data } => format!(
                " {} for task {}",
                data.question.id.0,
                self.display_id(data.question.key)
            ),
            TopologyEventBody::QuestionAnswered { data } => format!(
                " {} for task {}",
                data.question.0,
                self.display_id(data.key)
            ),
            TopologyEventBody::RunFinished { data } => {
                format!(" {}", outcome_label(&data.outcome))
            }
            _ => String::new(),
        };
        one_line(format!("{} {}{detail}", event.ts, event.body.kind()))
    }
}

fn spawn_question(spawn: &FrozenSpawn) -> Option<&FrozenQuestion> {
    match &spawn.admission {
        SpawnAdmission::Runnable => None,
        SpawnAdmission::HumanRequired { question, .. }
        | SpawnAdmission::HumanBinding { question, .. } => Some(question),
    }
}

/// The question `event` opened, if it opened one: what an answer to it answers.
pub(super) fn question_opened_by(event: &TopologyEvent) -> Option<&FrozenQuestion> {
    match &event.body {
        TopologyEventBody::QuestionRaised { data } => Some(&data.question),
        TopologyEventBody::AttemptFinished { data } => match &data.settlement {
            AttemptSettlement::Closed {
                transition: SettlementTransition::Parked { question },
                ..
            } => Some(question),
            AttemptSettlement::Closed { .. } | AttemptSettlement::Retained { .. } => None,
        },
        TopologyEventBody::MergeVerificationUnavailable { data } => match &data.outcome {
            UnavailableOutcome::Parked { question } => Some(question),
            UnavailableOutcome::Deferred { .. } => None,
        },
        TopologyEventBody::TaskSpawned { data } => spawn_question(&data.spawn),
        TopologyEventBody::MergeRejected { data } => spawn_question(&data.repair),
        _ => None,
    }
}

const fn runner_kind(kind: RunnerKind) -> &'static str {
    match kind {
        RunnerKind::Host => "host",
        RunnerKind::Container => "container",
    }
}

pub struct OpenAsked {
    pub question: Question,
    pub binds_an_agent: bool,
}

pub struct FoundOpen {
    pub run_id: String,
    pub paths: RunPaths,
    pub asked: OpenAsked,
}

pub struct OpenCandidates {
    /// Every open question with exactly that id: a copied run folder brings its questions along.
    pub exact: Vec<FoundOpen>,
    pub prefixed: Vec<FoundOpen>,
    pub settled: Vec<SettledQuestion>,
    pub unread: Vec<String>,
    /// The runs whose first line reads as schema 1 to 3: only these keep their questions in files.
    pub legacy: Vec<String>,
}

pub struct SettledQuestion {
    pub run_id: String,
    pub question_id: String,
}

/// Whether the run's first line reads as schema 1 to 3. A line that cannot be read does not say
/// where the run keeps its questions.
fn reads_as_legacy(repo_root: &Path, run_id: &str) -> bool {
    let log = rundir::public_dir(repo_root, run_id).join(rundir::EVENT_LOG);
    super::entry::read_initial_log(&log)
        .is_ok_and(|bytes| matches!(select_reader(&bytes), Ok(ReaderSelection::Legacy { .. })))
}

pub fn open_question_candidates(repo_root: &Path, runs: &[String], wanted: &str) -> OpenCandidates {
    let wanted_upper = wanted.to_ascii_uppercase();
    let answers_to = |id: &str| id.to_ascii_uppercase().starts_with(&wanted_upper);
    let mut candidates = OpenCandidates {
        exact: Vec::new(),
        prefixed: Vec::new(),
        settled: Vec::new(),
        unread: Vec::new(),
        legacy: Vec::new(),
    };
    for run_id in runs {
        let observed = match observe(repo_root, run_id) {
            Ok(Some(observed)) => observed,
            Ok(None) if reads_as_legacy(repo_root, run_id) => {
                candidates.legacy.push(run_id.clone());
                continue;
            }
            Ok(None) | Err(_) => {
                candidates.unread.push(run_id.clone());
                continue;
            }
        };
        let open = observed.open_questions();
        for raised in observed.events.iter().filter_map(question_opened_by) {
            let id = raised.id.as_str();
            let still_open = open.iter().any(|asked| asked.question.id == raised.id);
            let listed = candidates
                .settled
                .iter()
                .any(|settled| settled.run_id == *run_id && settled.question_id == id);
            if answers_to(id) && !still_open && !listed {
                candidates.settled.push(SettledQuestion {
                    run_id: run_id.clone(),
                    question_id: id.to_owned(),
                });
            }
        }
        for asked in open {
            let id = asked.question.id.as_str().to_owned();
            let found = FoundOpen {
                run_id: run_id.clone(),
                paths: observed.paths().clone(),
                asked,
            };
            if id.eq_ignore_ascii_case(wanted) {
                candidates.exact.push(found);
            } else if answers_to(&id) {
                candidates.prefixed.push(found);
            }
        }
    }
    candidates
}

pub fn check_reply(asked: &OpenAsked, answer: &crate::ir::Answer) -> Result<(), UpstrokeError> {
    let crate::ir::Answer::Answered { text } = answer else {
        return Ok(());
    };
    if asked.question.options.iter().any(|option| option == text) {
        return Ok(());
    }
    if asked.question.kind == crate::ir::QuestionKind::ApproveSpend {
        return Err(UpstrokeError::Refused {
            message: format!(
                "question {} asks to approve the spend of an escalation onto the frontier rung, \
                 and `{text}` is neither of its {} option(s); a spend is approved only by \
                 choosing its option, so answer it with --option N or --decline. Nothing was \
                 written",
                asked.question.id,
                asked.question.options.len()
            ),
        });
    }
    if !asked.binds_an_agent {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "question {} asks which agent runs task {}, and `{text}` is none of its {} option(s); \
             a binding is chosen only through an option the run froze, so answer it with \
             --option N. Nothing was written",
            asked.question.id,
            asked
                .question
                .affected_tasks
                .first()
                .map_or_else(String::new, ToString::to_string),
            asked.question.options.len()
        ),
    })
}

pub fn follow(
    repo_root: &Path,
    run_id: &str,
    sleeper: &dyn Sleeper,
    poll: Duration,
    max_idle_polls: u32,
    emit: &mut dyn FnMut(&str),
) -> Result<(), UpstrokeError> {
    let mut printed = 0_usize;
    let mut idle = 0_u32;
    loop {
        let Some(observed) = observe(repo_root, run_id)? else {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "run `{run_id}`'s log no longer reads as schema 4, so following it as one \
                     stopped"
                ),
            });
        };
        let fresh = observed.events().get(printed..).unwrap_or_default();
        if fresh.is_empty() {
            if observed.finished() && !observed.running() {
                return Ok(());
            }
            if observed.running() {
                idle = 0;
            } else {
                idle += 1;
                if idle > max_idle_polls {
                    return Ok(());
                }
            }
            sleeper.sleep(poll);
            continue;
        }
        idle = 0;
        for event in fresh {
            emit(&observed.describe(event));
        }
        printed = observed.events().len();
        if observed.finished() && !observed.running() {
            return Ok(());
        }
    }
}
