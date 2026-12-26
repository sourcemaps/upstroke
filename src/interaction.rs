// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods, clippy::disallowed_macros)]
#![expect(
    clippy::print_stderr,
    reason = "terminal question delivery and the answer prompt are this module's §13 output surface"
)]

mod render;

use std::cell::Cell;
use std::fmt;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use self::render::{announcement, waiting_shown};
use crate::error::UpstrokeError;
use crate::events::{EffectiveAttribution, QuestionAttribution, UncitedConviction, cited};
use crate::ir::{Answer, Question, QuestionId};
use crate::ulid;
use crate::util;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionMode {
    Never,
    #[default]
    OnBlock,
    OnMilestone,
}

impl InteractionMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().replace('-', "_").as_str() {
            "never" => Some(Self::Never),
            "on_block" => Some(Self::OnBlock),
            "on_milestone" => Some(Self::OnMilestone),
            _ => None,
        }
    }

    pub fn interactive(self) -> bool {
        self != Self::Never
    }
}

impl fmt::Display for InteractionMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Never => "never",
            Self::OnBlock => "on_block",
            Self::OnMilestone => "on_milestone",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionRecord {
    pub question: Question,
    pub answer: Option<Answer>,
}

impl QuestionRecord {
    pub fn open(question: Question) -> Self {
        Self {
            question,
            answer: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.answer.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerRecord {
    #[serde(flatten)]
    pub answer: Answer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<QuestionAttribution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citation: Option<String>,
}

impl AnswerRecord {
    #[must_use]
    pub fn unattributed(answer: Answer) -> Self {
        Self {
            answer,
            attribution: None,
            citation: None,
        }
    }

    #[must_use]
    pub fn discovered(answer: Answer) -> Self {
        Self {
            answer,
            attribution: Some(QuestionAttribution::DiscoveredHole),
            citation: None,
        }
    }

    pub fn convicted(answer: Answer, citation: String) -> Result<Self, UncitedConviction> {
        if !cited(&citation) {
            return Err(UncitedConviction);
        }
        Ok(Self {
            answer,
            attribution: Some(QuestionAttribution::DesignDefect),
            citation: Some(citation),
        })
    }

    #[must_use]
    pub fn effective_attribution(&self) -> EffectiveAttribution<'_> {
        EffectiveAttribution::derive(self.attribution, self.citation.as_deref())
    }
}

pub fn new_question_id() -> QuestionId {
    QuestionId(format!("q-{}", ulid::ulid()))
}

pub fn write_question(dir: &Path, record: &QuestionRecord) -> Result<(), UpstrokeError> {
    crate::rundir::write_question_payload(
        dir,
        &util::filename_component(record.question.id.as_str()),
        record,
        &mut crate::rundir::NoHooks,
    )
}

pub fn answer_path(dir: &Path, id: &QuestionId) -> PathBuf {
    dir.join(format!("{}.json", util::filename_component(id.as_str())))
}

/// What [`write_answer`] did with an answer it was allowed to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerPublication {
    /// This answer is the published `<qid>.json`.
    Published,
    /// `<qid>.json` already existed and is untouched; this answer was not
    /// published.
    AlreadyAnswered,
}

// The answer writer stages complete JSON in a file of its own, created
// exclusively, then publishes it create-once by hard link; engine readers may
// poll concurrently and must never see a partial payload, and an answer
// already published is never replaced (`AlreadyAnswered`). Failed staging or
// publication can leave writer-owned .partial residue, which readers ignore.
pub fn write_answer(
    dir: &Path,
    id: &QuestionId,
    record: &AnswerRecord,
) -> Result<AnswerPublication, UpstrokeError> {
    if record.attribution == Some(QuestionAttribution::DesignDefect)
        && !record.citation.as_deref().is_some_and(cited)
    {
        return Err(UpstrokeError::Refused {
            message: format!("answer {id} is not written: {UncitedConviction}"),
        });
    }
    let component = util::filename_component(id.as_str());
    let hooks = &mut crate::rundir::NoHooks;
    let staged = crate::rundir::stage_answer(dir, &component, record, hooks)?;
    crate::rundir::publish_answer(staged, hooks)
}

pub fn read_answer_record(
    dir: &Path,
    id: &QuestionId,
) -> Result<Option<AnswerRecord>, UpstrokeError> {
    read_answer_as(dir, id)
}

pub fn read_answer(dir: &Path, id: &QuestionId) -> Result<Option<Answer>, UpstrokeError> {
    read_answer_as(dir, id)
}

fn read_answer_as<T: serde::de::DeserializeOwned>(
    dir: &Path,
    id: &QuestionId,
) -> Result<Option<T>, UpstrokeError> {
    let component = util::filename_component(id.as_str());
    let path = answer_path(dir, id);
    match crate::rundir::ingest_answer(dir, &component, &mut crate::rundir::NoHooks)? {
        Some(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| UpstrokeError::Parse {
                message: format!("{}: {e}", path.display()),
            }),
        None => Ok(None),
    }
}

/// Returns the question header, trimmed context and options numbered from one
/// as newline-terminated terminal lines. Control characters within each line
/// become spaces or visible escapes.
pub fn render_question(question: &Question) -> String {
    render::question(question)
}

pub trait Notifier {
    fn id(&self) -> &'static str;
    fn ask(&self, question: &Question) -> Result<(), UpstrokeError>;
    fn waiting(&self, _line: &str) {}
}

pub struct CliNotifier;

impl Notifier for CliNotifier {
    fn id(&self) -> &'static str {
        "cli"
    }

    fn waiting(&self, line: &str) {
        let _ = writeln!(std::io::stderr(), "{}", waiting_shown(line));
    }

    fn ask(&self, question: &Question) -> Result<(), UpstrokeError> {
        let shown = announcement(question);
        writeln!(std::io::stderr(), "{shown}").map_err(|source| UpstrokeError::Filesystem {
            operation: "write",
            path: "standard error".into(),
            source,
        })
    }
}

static CLI_NOTIFIER: CliNotifier = CliNotifier;

pub fn notifiers_for(ids: &[String], warnings: &mut Vec<String>) -> Vec<&'static dyn Notifier> {
    let mut chosen: Vec<&'static dyn Notifier> = Vec::new();
    for id in ids {
        match id.as_str() {
            "cli" => chosen.push(&CLI_NOTIFIER),
            "desktop" => warnings.push(
                "[interaction] notify `desktop` is not available in this build; questions are \
                 announced on the CLI and written to the run's questions/ directory"
                    .to_owned(),
            ),
            "telegram" | "slack" => warnings.push(format!(
                "[interaction] notify `{id}` arrives in v0.2; using the CLI notifier"
            )),
            other => warnings.push(format!(
                "unknown [interaction] notifier `{other}` (known: cli)"
            )),
        }
    }
    if chosen.is_empty() {
        chosen.push(&CLI_NOTIFIER);
    }
    chosen
}

pub trait AnswerSource {
    fn id(&self) -> &'static str;
    fn resolve(&self, question: &Question) -> Result<Answer, UpstrokeError>;

    // The non-blocking half: what an answer already delivered says, without
    // prompting anyone or waiting for anything. The schema-4 loop's ingest branch
    // asks this before every selection while other work is runnable; `resolve`
    // is the hard block's "attached-terminal prompt or wait_on_block".
    fn poll(&self, _question: &Question) -> Result<Answer, UpstrokeError> {
        Ok(Answer::Unanswered)
    }
}

pub struct UnattendedAnswers;

impl AnswerSource for UnattendedAnswers {
    fn id(&self) -> &'static str {
        "unattended"
    }

    fn resolve(&self, _question: &Question) -> Result<Answer, UpstrokeError> {
        Ok(Answer::Unanswered)
    }
}

pub struct TerminalAnswers;

impl AnswerSource for TerminalAnswers {
    fn id(&self) -> &'static str {
        "terminal"
    }

    fn resolve(&self, question: &Question) -> Result<Answer, UpstrokeError> {
        let stdin = std::io::stdin();
        if !stdin.is_terminal() {
            return Ok(Answer::Unanswered);
        }
        eprint!("\n{}{PROMPT_LEGEND}", render_question(question));
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        match stdin.read_line(&mut line) {
            Ok(0) => Ok(Answer::Unanswered),
            Ok(_) => Ok(interpret(question, &line)),
            Err(error) => {
                eprintln!("could not read an answer ({error}); leaving the task parked");
                Ok(Answer::Unanswered)
            }
        }
    }
}

const PROMPT_LEGEND: &str = "answer (a number picks an option, `skip` fails this task, empty \
                             leaves it parked): ";

pub struct EventLogAnswers<'a> {
    dir: PathBuf,
    poll: Duration,
    remaining: Cell<Duration>,
    sleeper: &'a dyn Sleeper,
}

impl<'a> EventLogAnswers<'a> {
    pub const DEFAULT_POLL: Duration = Duration::from_secs(5);

    pub fn new(dir: PathBuf, budget: Duration, sleeper: &'a dyn Sleeper) -> Self {
        Self::with_poll(dir, budget, Self::DEFAULT_POLL, sleeper)
    }

    /// Builds a detached answer source with an explicit poll interval.
    ///
    /// A zero `poll` interval is normalized to [`Self::DEFAULT_POLL`] so a
    /// positive wait `budget` always advances toward expiry instead of looping
    /// indefinitely.
    pub fn with_poll(
        dir: PathBuf,
        budget: Duration,
        poll: Duration,
        sleeper: &'a dyn Sleeper,
    ) -> Self {
        let poll = if poll.is_zero() {
            Self::DEFAULT_POLL
        } else {
            poll
        };
        Self {
            dir,
            poll,
            remaining: Cell::new(budget),
            sleeper,
        }
    }
}

impl AnswerSource for EventLogAnswers<'_> {
    fn id(&self) -> &'static str {
        "event-log"
    }

    fn poll(&self, question: &Question) -> Result<Answer, UpstrokeError> {
        Ok(read_answer(&self.dir, &question.id)?.unwrap_or(Answer::Unanswered))
    }

    fn resolve(&self, question: &Question) -> Result<Answer, UpstrokeError> {
        if let Some(answer) = read_answer(&self.dir, &question.id)? {
            return Ok(answer);
        }
        if self.remaining.get().is_zero() {
            return Ok(Answer::Unanswered);
        }
        writeln!(
            std::io::stderr(),
            "\n{}\nNobody is attached to this run, so it is waiting for an answer. From another \
             terminal:\n\n    upstroke answer {}\n",
            render_question(question),
            util::terminal::one_line(question.id.to_string())
        )
        .map_err(|source| UpstrokeError::Filesystem {
            operation: "write",
            path: "standard error".into(),
            source,
        })?;
        while !self.remaining.get().is_zero() {
            let wait = self.poll.min(self.remaining.get());
            self.sleeper.sleep(wait);
            let left = self.remaining.get().saturating_sub(wait);
            self.remaining.set(left);
            if let Some(answer) = read_answer(&self.dir, &question.id)? {
                return Ok(answer);
            }
        }
        writeln!(
            std::io::stderr(),
            "no answer arrived for {}; the task stays parked and `upstroke resume` will pick up \
             an answer written later",
            util::terminal::one_line(question.id.to_string())
        )
        .map_err(|source| UpstrokeError::Filesystem {
            operation: "write",
            path: "standard error".into(),
            source,
        })?;
        Ok(Answer::Unanswered)
    }
}

pub fn interpret(question: &Question, raw: &str) -> Answer {
    let text = raw.trim();
    if text.is_empty() {
        return Answer::Unanswered;
    }
    if matches!(
        text.to_ascii_lowercase().as_str(),
        "skip" | "decline" | "fail" | "abandon"
    ) {
        return Answer::Declined;
    }
    if let Ok(choice) = text.parse::<usize>() {
        if let Some(answer) = answer_for_option(question, choice) {
            return answer;
        }
    }
    Answer::Answered {
        text: text.to_owned(),
    }
}

pub(crate) fn answer_for_option(question: &Question, choice: usize) -> Option<Answer> {
    let index = choice.checked_sub(1)?;
    let option = question.options.get(index)?;
    Some(if is_decline_option(option) {
        Answer::Declined
    } else {
        Answer::Answered {
            text: option.clone(),
        }
    })
}

pub(crate) const DECLINE_SPEND_OPTION: &str =
    "decline (`skip`) — this task fails and its dependents are blocked";

pub(crate) const GIVE_UP_OPTION: &str =
    "give up on this task (`skip`) — its dependents will be blocked";

pub(crate) const DECLINE_OPTIONS: [&str; 2] = [DECLINE_SPEND_OPTION, GIVE_UP_OPTION];

pub(crate) fn is_decline_option(option: &str) -> bool {
    DECLINE_OPTIONS.contains(&option)
}

pub fn answers_for<'a>(
    mode: InteractionMode,
    answers_dir: PathBuf,
    wait_on_block: Duration,
    sleeper: &'a dyn Sleeper,
) -> Box<dyn AnswerSource + 'a> {
    if !mode.interactive() {
        return Box::new(UnattendedAnswers);
    }
    if std::io::stdin().is_terminal() {
        return Box::new(TerminalAnswers);
    }
    Box::new(EventLogAnswers::new(answers_dir, wait_on_block, sleeper))
}

pub trait Sleeper {
    fn sleep(&self, duration: Duration);
}

pub struct RealSleeper;

impl Sleeper for RealSleeper {
    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

pub const DEFAULT_DEFER_BACKOFF: Duration = Duration::from_secs(60);
pub const MAX_DEFER_BACKOFF: Duration = Duration::from_secs(600);
pub const RESET_WAIT_BOUND: Duration = Duration::from_secs(5 * 60 * 60 + 15 * 60);
pub const RESET_WAIT_MARGIN: Duration = Duration::from_secs(120);

pub fn defer_backoff(base: Duration, round: u32) -> Duration {
    base.saturating_mul(2u32.saturating_pow(round.min(16)))
        .min(MAX_DEFER_BACKOFF)
}

pub fn reset_wait_until(now_unix: u64, resets_unix: impl IntoIterator<Item = u64>) -> Option<u64> {
    let bound = RESET_WAIT_BOUND.as_secs();
    resets_unix
        .into_iter()
        .filter(|&reset| now_unix < reset && reset - now_unix <= bound)
        .min()
        .map(|reset| reset.saturating_add(RESET_WAIT_MARGIN.as_secs()))
}

/// Returns a reset notice with `pool` and `reset_at` inserted verbatim.
/// Pass the time remaining until two minutes after the reset as `wait`.
/// During that grace period, pass only the time left in it. The display
/// rounds whole seconds up to minutes and shows the result in hours and minutes.
pub fn reset_wait_line(pool: &str, reset_at: &str, wait: Duration) -> String {
    render::reset_wait_line(pool, reset_at, wait)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{QuestionKind, TaskId};
    use crate::rundir::scratch_tree::ScratchTree;

    /// A scratch tree for one test, guarded by the token that authorises its
    /// deletion.
    ///
    /// Each of these fixtures built `temp_dir()/upstroke-<what>-<pid>` and
    /// pre-cleaned it with a discarded `remove_dir_all` before it had any
    /// claim on the name, then left the root behind
    /// (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`).
    /// `acquire` refuses an occupied root rather than emptying it, keys on a
    /// ULID no recycled pid can supply, and reclaims on drop.
    ///
    /// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at
    /// the end of that statement and deletes the fixture.
    fn scratch(tag: &str) -> ScratchTree {
        let parent = std::env::temp_dir();
        match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        }
    }

    fn question() -> Question {
        Question {
            id: QuestionId::from("q-TEST"),
            kind: QuestionKind::Unblock,
            affected_tasks: vec![TaskId::from("fix-obo")],
            context: "Every rung failed on the same assertion.".to_owned(),
            options: vec!["retry on frontier".to_owned(), GIVE_UP_OPTION.to_owned()],
        }
    }

    #[test]
    fn an_empty_line_parks_but_skip_declines() {
        assert_eq!(interpret(&question(), "\n"), Answer::Unanswered);
        assert_eq!(interpret(&question(), "   \n"), Answer::Unanswered);
        for typed in ["skip", "SKIP", "decline", "fail", "abandon"] {
            assert_eq!(
                interpret(&question(), typed),
                Answer::Declined,
                "typed: {typed}"
            );
        }
    }

    #[test]
    fn a_number_picks_an_option_and_anything_else_is_free_text() {
        assert_eq!(
            interpret(&question(), "1\n"),
            Answer::Answered {
                text: "retry on frontier".to_owned()
            }
        );
        assert_eq!(
            interpret(&question(), "2"),
            Answer::Declined,
            "the numbered give-up option is the same action as typing `skip`"
        );
        for decline in DECLINE_OPTIONS {
            let mut q = question();
            q.options = vec![decline.to_owned(), "retry on frontier".to_owned()];
            assert_eq!(
                interpret(&q, "1"),
                Answer::Declined,
                "a decline option is a decline wherever the list puts it: {decline:?}"
            );
            assert_eq!(
                interpret(&q, "2"),
                Answer::Answered {
                    text: "retry on frontier".to_owned()
                },
                "and the option after it is not one"
            );
        }
        assert_eq!(
            interpret(&question(), "7"),
            Answer::Answered {
                text: "7".to_owned()
            }
        );
        assert_eq!(
            interpret(&question(), "use base64 cursors\n"),
            Answer::Answered {
                text: "use base64 cursors".to_owned()
            }
        );
    }

    /// PR #249's conformance review, finding 1: a schema-4 `HumanBinding`
    /// question offers agents, and the person picks one of them by number.
    /// Choosing the last agent offered is choosing that agent; a decline is
    /// what the engine's own decline option says, or what `skip` says.
    #[test]
    fn picking_the_last_agent_offered_by_number_names_that_agent_and_declines_nothing() {
        let binding = Question {
            id: QuestionId::from("q-BIND"),
            kind: QuestionKind::Unblock,
            affected_tasks: vec![TaskId::from("fix-obo-repair-1")],
            context: "the merge repair's tier floor of mid intersected empty with the task's \
                      frozen pin and ceiling; a person must name an agent to run it, or \
                      decline the lineage"
                .to_owned(),
            options: vec!["claude-code".to_owned(), "copilot".to_owned()],
        };
        assert_eq!(
            interpret(&binding, "2\n"),
            Answer::Answered {
                text: "copilot".to_owned()
            },
            "the second of two agents is an agent, not the decline the last option of a \
             coordinator-authored list stands for"
        );
        assert_eq!(
            answer_for_option(&binding, 2),
            Some(Answer::Answered {
                text: "copilot".to_owned()
            })
        );
        assert_eq!(
            interpret(&binding, "1"),
            Answer::Answered {
                text: "claude-code".to_owned()
            }
        );
        assert_eq!(interpret(&binding, "skip"), Answer::Declined);
        assert_eq!(answer_for_option(&binding, 3), None);
    }

    #[test]
    fn a_question_with_no_options_still_takes_free_text() {
        let mut q = question();
        q.options.clear();
        assert_eq!(
            interpret(&q, "1"),
            Answer::Answered {
                text: "1".to_owned()
            },
            "no options to index into, so `1` is the answer itself"
        );
    }

    #[test]
    fn rendering_names_the_id_kind_and_parked_tasks() {
        let rendered = render_question(&question());
        assert!(rendered.contains("q-TEST"));
        assert!(rendered.contains("unblock"));
        assert!(rendered.contains("fix-obo"), "the human sees what parked");
        assert!(rendered.contains("1) retry on frontier"));
    }

    #[test]
    fn questions_are_written_where_a_ui_can_read_them() {
        let tree = scratch("questions");
        let dir = tree.path().to_path_buf();

        let mut record = QuestionRecord::open(question());
        write_question(&dir, &record).expect("write open question");
        assert!(record.is_open());
        let path = dir.join("q-TEST.json");
        let text = std::fs::read_to_string(&path).expect("question file");
        let back: QuestionRecord = serde_json::from_str(&text).expect("round-trips");
        assert_eq!(back.question.id.as_str(), "q-TEST");
        assert!(back.answer.is_none());

        record.answer = Some(Answer::Answered {
            text: "retry on frontier".to_owned(),
        });
        write_question(&dir, &record).expect("rewrite answered");
        let text = std::fs::read_to_string(&path).expect("question file");
        let back: QuestionRecord = serde_json::from_str(&text).expect("round-trips");
        assert_eq!(
            back.answer,
            Some(Answer::Answered {
                text: "retry on frontier".to_owned()
            }),
            "the whole exchange survives for a late reader"
        );
    }

    #[test]
    fn question_ids_are_unique_and_filename_safe() {
        let a = new_question_id();
        let b = new_question_id();
        assert_ne!(a, b);
        assert!(a.as_str().starts_with("q-"));
        assert_eq!(util::filename_component(a.as_str()), a.as_str());
    }

    #[test]
    fn modes_parse_and_only_never_is_non_interactive() {
        assert_eq!(
            InteractionMode::parse("never"),
            Some(InteractionMode::Never)
        );
        assert_eq!(
            InteractionMode::parse("on-block"),
            Some(InteractionMode::OnBlock),
            "hyphen and underscore both accepted"
        );
        assert_eq!(
            InteractionMode::parse("ON_MILESTONE"),
            Some(InteractionMode::OnMilestone)
        );
        assert_eq!(InteractionMode::parse("sometimes"), None);
        assert!(!InteractionMode::Never.interactive());
        assert!(InteractionMode::OnBlock.interactive());
        assert_eq!(InteractionMode::default(), InteractionMode::OnBlock);
    }

    #[test]
    fn the_answer_channel_follows_the_mode_and_the_situation() {
        let dir = std::env::temp_dir().join("upstroke-answers-for");
        let budget = Duration::from_secs(60);
        let idle = CountingSleeper::default();
        assert_eq!(
            answers_for(InteractionMode::Never, dir.clone(), budget, &idle).id(),
            "unattended",
            "CI never waits on a human"
        );
        assert_eq!(
            answers_for(InteractionMode::OnBlock, dir.clone(), budget, &idle).id(),
            "event-log"
        );
        let immediate = answers_for(InteractionMode::OnBlock, dir, Duration::ZERO, &idle);
        assert_eq!(immediate.id(), "event-log");
        assert_eq!(
            immediate.resolve(&question()).expect("resolve"),
            Answer::Unanswered
        );
    }

    #[test]
    fn answers_survive_the_trip_through_a_file() {
        let tree = scratch("answer-io");
        let dir = tree.path().to_path_buf();
        for (id, answer) in [
            (
                QuestionId::from("q-TEST"),
                Answer::Answered {
                    text: "use base64 cursors".to_owned(),
                },
            ),
            (QuestionId::from("q-TEST-DECLINED"), Answer::Declined),
        ] {
            assert_eq!(
                read_answer(&dir, &id).expect("absent is not an error"),
                None
            );
            let record = AnswerRecord::unattributed(answer);
            assert_eq!(
                write_answer(&dir, &id, &record).expect("write"),
                AnswerPublication::Published
            );
            assert_eq!(read_answer(&dir, &id).expect("read"), Some(record.answer));
        }
        let leftovers: Vec<String> = std::fs::read_dir(&dir)
            .expect("list")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".partial"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn two_concurrent_answers_publish_exactly_one() {
        const ROUNDS: usize = 256;
        let tree = scratch("answer-concurrent");
        let id = QuestionId::from("q-TEST");
        let records = [
            AnswerRecord::unattributed(Answer::Answered {
                text: "from publisher A".to_owned(),
            }),
            AnswerRecord::unattributed(Answer::Answered {
                text: "from publisher B".to_owned(),
            }),
        ];
        let expected: Vec<Vec<u8>> = records
            .iter()
            .enumerate()
            .map(|(which, record)| {
                let alone = tree.path().join(format!("alone-{which}"));
                std::fs::create_dir(&alone).expect("a directory to publish alone in");
                assert_eq!(
                    write_answer(&alone, &id, record).expect("publish alone"),
                    AnswerPublication::Published
                );
                std::fs::read(answer_path(&alone, &id)).expect("the answer published alone")
            })
            .collect();
        assert_ne!(
            expected[0], expected[1],
            "the two answers must be told apart by their bytes"
        );

        for round in 0..ROUNDS {
            let dir = tree.path().join(format!("round-{round}"));
            std::fs::create_dir(&dir).expect("the round's answers directory");
            let barrier = std::sync::Barrier::new(records.len());
            let outcomes: Vec<AnswerPublication> = std::thread::scope(|scope| {
                let publishers: Vec<_> = records
                    .iter()
                    .map(|record| {
                        let (barrier, dir, id) = (&barrier, &dir, &id);
                        scope.spawn(move || {
                            barrier.wait();
                            write_answer(dir, id, record).expect("write")
                        })
                    })
                    .collect();
                publishers
                    .into_iter()
                    .map(|publisher| publisher.join().expect("the publisher thread"))
                    .collect()
            });

            let published: Vec<usize> = outcomes
                .iter()
                .enumerate()
                .filter(|(_, outcome)| **outcome == AnswerPublication::Published)
                .map(|(which, _)| which)
                .collect();
            let already = outcomes
                .iter()
                .filter(|outcome| **outcome == AnswerPublication::AlreadyAnswered)
                .count();
            assert_eq!(published.len(), 1, "round {round}: {outcomes:?}");
            assert_eq!(already, 1, "round {round}: {outcomes:?}");
            assert_eq!(
                std::fs::read(answer_path(&dir, &id)).expect("the retained answer"),
                expected[published[0]],
                "round {round}: the retained answer is the one told it published"
            );
            let mut left: Vec<String> = std::fs::read_dir(&dir)
                .expect("list")
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            left.sort();
            assert_eq!(left, ["q-TEST.json"], "round {round}");
        }
    }

    #[test]
    fn a_detached_run_waits_for_an_answer_file_then_gives_up() {
        let tree = scratch("answer-wait");
        let dir = tree.path().to_path_buf();

        let counting = CountingSleeper::default();
        let answers = EventLogAnswers::with_poll(
            dir.clone(),
            Duration::from_secs(10),
            Duration::from_secs(2),
            &counting,
        );
        assert_eq!(
            answers.resolve(&question()).expect("resolve"),
            Answer::Unanswered
        );
        assert_eq!(counting.count(), 5, "10s budget in 2s polls");

        assert_eq!(
            answers.resolve(&question()).expect("resolve"),
            Answer::Unanswered
        );
        assert_eq!(counting.count(), 5, "the budget was already spent");

        let arriving = ArrivingSleeper {
            dir: dir.clone(),
            id: question().id,
            record: AnswerRecord::unattributed(Answer::Answered {
                text: "opaque cursors".to_owned(),
            }),
            after: std::cell::Cell::new(2),
        };
        let answers = EventLogAnswers::with_poll(
            dir,
            Duration::from_secs(60),
            Duration::from_secs(1),
            &arriving,
        );
        assert_eq!(
            answers.resolve(&question()).expect("resolve"),
            Answer::Answered {
                text: "opaque cursors".to_owned()
            }
        );
    }

    struct RecordingSleeper {
        max_calls: usize,
        sleeps: std::cell::RefCell<Vec<Duration>>,
    }

    impl RecordingSleeper {
        fn bounded(max_calls: usize) -> Self {
            Self {
                max_calls,
                sleeps: std::cell::RefCell::new(Vec::new()),
            }
        }

        fn sleeps(&self) -> Vec<Duration> {
            self.sleeps.borrow().clone()
        }
    }

    impl Sleeper for RecordingSleeper {
        fn sleep(&self, duration: Duration) {
            let mut sleeps = self.sleeps.borrow_mut();
            let call = sleeps.len() + 1;
            assert!(
                call <= self.max_calls,
                "poll {call}, wait {duration:?}, exceeded cap {}",
                self.max_calls
            );
            sleeps.push(duration);
        }
    }

    #[test]
    fn positive_budget_expires_with_a_zero_poll_interval() {
        let tree = scratch("zero-poll-budget");
        let dir = tree.path().to_path_buf();
        let question = Question {
            id: QuestionId::from("q-488-budget"),
            kind: QuestionKind::Clarify,
            affected_tasks: vec![],
            context: "Budget check".into(),
            options: vec![],
        };
        for poll in [Duration::from_nanos(1), Duration::ZERO] {
            let sleeper = RecordingSleeper::bounded(4);
            let source =
                EventLogAnswers::with_poll(dir.clone(), Duration::from_nanos(1), poll, &sleeper);
            assert_eq!(
                source.resolve(&question).expect("read fixture"),
                Answer::Unanswered
            );
            assert_eq!(
                sleeper.sleeps(),
                vec![Duration::from_nanos(1)],
                "poll {poll:?} with 1ns budget should sleep 1ns once and expire"
            );
        }
    }

    #[test]
    fn a_zero_poll_interval_falls_back_to_default_poll_and_spends_the_budget() {
        let tree = scratch("zero-poll-fallback");
        let dir = tree.path().to_path_buf();

        let ten_secs = RecordingSleeper::bounded(4);
        let answers = EventLogAnswers::with_poll(
            dir.clone(),
            Duration::from_secs(10),
            Duration::ZERO,
            &ten_secs,
        );
        assert_eq!(
            answers.resolve(&question()).expect("resolve 10s"),
            Answer::Unanswered
        );
        assert_eq!(
            ten_secs.sleeps(),
            vec![EventLogAnswers::DEFAULT_POLL, EventLogAnswers::DEFAULT_POLL]
        );
        assert_eq!(
            answers.resolve(&question()).expect("resolve after expiry"),
            Answer::Unanswered
        );
        assert_eq!(
            ten_secs.sleeps().len(),
            2,
            "spent budget stays exhausted on subsequent calls"
        );

        let seven_secs = RecordingSleeper::bounded(4);
        let answers = EventLogAnswers::with_poll(
            dir.clone(),
            Duration::from_secs(7),
            Duration::ZERO,
            &seven_secs,
        );
        assert_eq!(
            answers.resolve(&question()).expect("resolve 7s"),
            Answer::Unanswered
        );
        assert_eq!(
            seven_secs.sleeps(),
            vec![EventLogAnswers::DEFAULT_POLL, Duration::from_secs(2)]
        );

        let zero_budget = RecordingSleeper::bounded(0);
        let answers =
            EventLogAnswers::with_poll(dir.clone(), Duration::ZERO, Duration::ZERO, &zero_budget);
        assert_eq!(
            answers.resolve(&question()).expect("resolve 0s"),
            Answer::Unanswered
        );
        assert!(zero_budget.sleeps().is_empty());

        struct RecordingArrivingSleeper {
            dir: std::path::PathBuf,
            id: QuestionId,
            record: AnswerRecord,
            after: std::cell::Cell<usize>,
            max_calls: usize,
            sleeps: std::cell::RefCell<Vec<Duration>>,
        }

        impl Sleeper for RecordingArrivingSleeper {
            fn sleep(&self, duration: Duration) {
                let mut sleeps = self.sleeps.borrow_mut();
                let call = sleeps.len() + 1;
                assert!(
                    call <= self.max_calls,
                    "poll {call}, wait {duration:?}, exceeded cap {}",
                    self.max_calls
                );
                sleeps.push(duration);
                let remaining = self.after.get();
                if remaining == 0 {
                    return;
                }
                self.after.set(remaining - 1);
                if remaining == 1 {
                    write_answer(&self.dir, &self.id, &self.record)
                        .expect("publish the arriving answer");
                }
            }
        }

        let arriving = RecordingArrivingSleeper {
            dir: dir.clone(),
            id: question().id,
            record: AnswerRecord::unattributed(Answer::Answered {
                text: "arrived under fallback poll".to_owned(),
            }),
            after: std::cell::Cell::new(2),
            max_calls: 6,
            sleeps: std::cell::RefCell::new(Vec::new()),
        };
        let answers =
            EventLogAnswers::with_poll(dir, Duration::from_secs(20), Duration::ZERO, &arriving);
        assert_eq!(
            answers.resolve(&question()).expect("resolve arriving"),
            Answer::Answered {
                text: "arrived under fallback poll".to_owned()
            }
        );
        assert_eq!(
            *arriving.sleeps.borrow(),
            vec![EventLogAnswers::DEFAULT_POLL, EventLogAnswers::DEFAULT_POLL]
        );
        let unanswered = Question {
            id: QuestionId::from("q-488-unanswered"),
            ..question()
        };
        assert_eq!(
            answers.resolve(&unanswered).expect("resolve remainder"),
            Answer::Unanswered
        );
        assert_eq!(
            *arriving.sleeps.borrow(),
            vec![
                EventLogAnswers::DEFAULT_POLL,
                EventLogAnswers::DEFAULT_POLL,
                EventLogAnswers::DEFAULT_POLL,
                EventLogAnswers::DEFAULT_POLL,
            ]
        );
    }

    #[test]
    fn event_log_answers_new_polls_at_the_five_second_default_interval() {
        let tree = scratch("default-poll-interval");
        let dir = tree.path().to_path_buf();
        let recording = RecordingSleeper::bounded(4);
        let answers = EventLogAnswers::new(dir, Duration::from_secs(12), &recording);
        assert_eq!(
            answers.resolve(&question()).expect("resolve 12s"),
            Answer::Unanswered
        );
        assert_eq!(
            recording.sleeps(),
            vec![
                Duration::from_secs(5),
                Duration::from_secs(5),
                Duration::from_secs(2),
            ]
        );
    }

    #[derive(Default)]
    struct CountingSleeper(std::cell::Cell<usize>);

    impl CountingSleeper {
        fn count(&self) -> usize {
            self.0.get()
        }
    }

    impl Sleeper for CountingSleeper {
        fn sleep(&self, _duration: Duration) {
            self.0.set(self.0.get() + 1);
        }
    }

    struct ArrivingSleeper {
        dir: std::path::PathBuf,
        id: QuestionId,
        record: AnswerRecord,
        after: std::cell::Cell<usize>,
    }

    impl Sleeper for ArrivingSleeper {
        fn sleep(&self, _duration: Duration) {
            let remaining = self.after.get();
            if remaining == 0 {
                return;
            }
            self.after.set(remaining - 1);
            if remaining == 1 {
                write_answer(&self.dir, &self.id, &self.record)
                    .expect("publish the arriving answer");
            }
        }
    }

    #[test]
    #[should_panic(expected = "publish the arriving answer")]
    fn the_arriving_sleeper_fails_on_a_publication_error_rather_than_erasing_it() {
        let tree = scratch("arriving-unpublishable");
        let blocker = tree.path().join("not-a-directory");
        std::fs::write(&blocker, b"").expect("the file the answer directory would sit under");
        let arriving = ArrivingSleeper {
            dir: blocker.join("answers"),
            id: question().id,
            record: AnswerRecord::unattributed(Answer::Declined),
            after: std::cell::Cell::new(1),
        };
        arriving.sleep(Duration::from_secs(1));
    }

    const CITATION: &str =
        "design checklist item 2: the pagination contract is settled before execution";

    fn both_shapes(answer: Answer) -> [AnswerRecord; 2] {
        let convicted = AnswerRecord::convicted(answer.clone(), CITATION.to_owned())
            .expect("a cited conviction is writable");
        assert_ne!(
            serde_json::to_string_pretty(&convicted).expect("the convicted record"),
            serde_json::to_string_pretty(&answer).expect("the bare answer"),
            "the attributed shape carries bytes a bare `Answer` cannot reproduce"
        );
        [AnswerRecord::unattributed(answer), convicted]
    }

    fn noncanonical_answer_bytes(record: &AnswerRecord) -> Vec<u8> {
        let mut value = serde_json::to_value(record).expect("serialize the answer record");
        let fields = value
            .as_object_mut()
            .expect("the answer record is an object");
        fields.insert("external_publisher".to_owned(), serde_json::json!(true));
        serde_json::to_vec(&value).expect("serialize compact JSON with the extra field")
    }

    fn publish_with_writer(dir: &Path, id: &QuestionId, record: &AnswerRecord) -> Vec<u8> {
        assert_eq!(
            write_answer(dir, id, record).expect("publish with the answer writer"),
            AnswerPublication::Published
        );
        std::fs::read(answer_path(dir, id)).expect("the writer-produced answer")
    }

    fn publish_fixtures(id: &QuestionId, record: &AnswerRecord) -> [(ScratchTree, Vec<u8>); 2] {
        let writer = scratch("writer-answer");
        let canonical = publish_with_writer(writer.path(), id, record);
        let external = scratch("external-answer");
        let noncanonical = noncanonical_answer_bytes(record);
        std::fs::write(answer_path(external.path(), id), &noncanonical)
            .expect("publish the answer fixture");
        [(writer, canonical), (external, noncanonical)]
    }

    fn assert_read_never_took(path: &Path, published: &[u8], read: &str) {
        assert!(
            path.is_file(),
            "R21's read-never-take rule for {read}: the published answer {} must still be \
             present after the read",
            path.display()
        );
        assert_eq!(
            std::fs::read(path).expect("the answer file after the read"),
            published,
            "R21's read-never-take rule for {read}: the published answer must be byte-identical \
             to what was published"
        );
    }

    #[test]
    fn polling_a_published_answer_reads_it_and_leaves_the_file_byte_identical() {
        let question = question();
        for record in both_shapes(Answer::Answered {
            text: "retry on frontier".to_owned(),
        }) {
            for (tree, published) in publish_fixtures(&question.id, &record) {
                let dir = tree.path().to_path_buf();
                let path = answer_path(&dir, &question.id);
                let idle = CountingSleeper::default();
                let answers = EventLogAnswers::new(dir, Duration::from_secs(60), &idle);
                assert_eq!(answers.poll(&question).expect("poll"), record.answer);
                assert_read_never_took(&path, &published, "`poll`");
            }
        }
    }

    #[test]
    fn resolving_a_published_answer_reads_it_at_once_and_leaves_the_file_byte_identical() {
        let question = question();
        for record in both_shapes(Answer::Declined) {
            for (tree, published) in publish_fixtures(&question.id, &record) {
                let dir = tree.path().to_path_buf();
                let path = answer_path(&dir, &question.id);
                let counting = CountingSleeper::default();
                let answers = EventLogAnswers::new(dir, Duration::from_secs(60), &counting);
                assert_eq!(answers.resolve(&question).expect("resolve"), record.answer);
                assert_eq!(
                    counting.count(),
                    0,
                    "the immediate read returned the answer: `resolve` never waited"
                );
                assert_read_never_took(&path, &published, "`resolve`'s immediate read");
            }
        }
    }

    #[test]
    fn an_answer_published_during_the_wait_is_read_by_the_loop_and_left_byte_identical() {
        struct PublishOnSleep<'a> {
            path: &'a Path,
            bytes: Cell<Option<&'a [u8]>>,
        }

        impl Sleeper for PublishOnSleep<'_> {
            fn sleep(&self, _duration: Duration) {
                if let Some(bytes) = self.bytes.take() {
                    std::fs::write(self.path, bytes).expect("publish the arriving answer fixture");
                }
            }
        }

        fn assert_waiting_read(
            dir: &Path,
            question: &Question,
            sleeper: &dyn Sleeper,
            expected: &Answer,
            published: &[u8],
        ) {
            let path = answer_path(dir, &question.id);
            let answers = EventLogAnswers::with_poll(
                dir.to_path_buf(),
                Duration::from_secs(60),
                Duration::from_secs(1),
                sleeper,
            );
            assert!(
                !path.exists(),
                "nothing is published before `resolve`, so its immediate read finds nothing"
            );
            let answer = answers.resolve(question).expect("resolve");
            assert_read_never_took(&path, published, "`resolve`'s waiting read");
            assert_eq!(&answer, expected);
        }

        let question = question();
        for record in both_shapes(Answer::Answered {
            text: "opaque cursors".to_owned(),
        }) {
            let reference = scratch("wait-read-reference");
            let canonical = publish_with_writer(reference.path(), &question.id, &record);
            let noncanonical = noncanonical_answer_bytes(&record);

            let tree = scratch("wait-read");
            let arriving = ArrivingSleeper {
                dir: tree.path().to_path_buf(),
                id: question.id.clone(),
                record,
                after: Cell::new(1),
            };
            let expected = &arriving.record.answer;
            assert_waiting_read(tree.path(), &question, &arriving, expected, &canonical);

            let external = scratch("wait-read-external");
            let dir = external.path();
            let path = answer_path(dir, &question.id);
            let arriving = PublishOnSleep {
                path: &path,
                bytes: Cell::new(Some(&noncanonical)),
            };
            assert_waiting_read(dir, &question, &arriving, expected, &noncanonical);
        }
    }

    #[test]
    fn unknown_notifiers_warn_and_the_cli_is_always_reachable() {
        let mut warnings = Vec::new();
        let chosen = notifiers_for(&["cli".to_owned(), "desktop".to_owned()], &mut warnings);
        assert_eq!(chosen.iter().map(|n| n.id()).collect::<Vec<_>>(), ["cli"]);
        assert!(
            warnings.iter().any(|w| w.contains("desktop")),
            "a channel that does nothing must say so: {warnings:?}"
        );

        let mut warnings = Vec::new();
        let chosen = notifiers_for(&["carrier-pigeon".to_owned()], &mut warnings);
        assert_eq!(
            chosen.len(),
            1,
            "a run never loses its last delivery channel"
        );
        assert!(warnings.iter().any(|w| w.contains("carrier-pigeon")));
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let base = Duration::from_secs(60);
        assert_eq!(defer_backoff(base, 0), Duration::from_secs(60));
        assert_eq!(defer_backoff(base, 1), Duration::from_secs(120));
        assert_eq!(defer_backoff(base, 3), Duration::from_secs(480));
        assert_eq!(defer_backoff(base, 4), MAX_DEFER_BACKOFF);
        assert_eq!(
            defer_backoff(base, u32::MAX),
            MAX_DEFER_BACKOFF,
            "no overflow, no absurd wait"
        );
        assert_eq!(
            defer_backoff(Duration::ZERO, 9),
            Duration::ZERO,
            "tests can opt out of waiting entirely"
        );
    }

    const NOW: u64 = 1_794_366_000;

    #[test]
    fn the_reset_wait_bound_and_margin_are_the_owners_ruling() {
        assert_eq!(RESET_WAIT_BOUND, Duration::from_secs(18_900));
        assert_eq!(
            RESET_WAIT_BOUND,
            Duration::from_secs(5 * 3600 + 15 * 60),
            "five hours and a quarter"
        );
        assert_eq!(RESET_WAIT_MARGIN, Duration::from_secs(120));
    }

    #[test]
    fn a_reset_two_and_a_half_hours_ahead_is_waited_for_until_two_minutes_past_it() {
        let reset = NOW + 2 * 3600 + 30 * 60;
        assert_eq!(reset_wait_until(NOW, [reset]), Some(reset + 120));
    }

    #[test]
    fn of_several_resets_the_earliest_in_range_wins() {
        let past = NOW - 60;
        let early = NOW + 3600;
        let later = NOW + 2 * 3600;
        let beyond = NOW + RESET_WAIT_BOUND.as_secs() + 1;
        assert_eq!(
            reset_wait_until(NOW, [later, beyond, early, past]),
            Some(early + 120),
            "the reset already past is earlier but out of range, and order does not matter"
        );
        assert_eq!(
            reset_wait_until(NOW, [beyond, later]),
            Some(later + 120),
            "a reset past the bound never wins, even alongside one in range"
        );
    }

    #[test]
    fn a_reset_exactly_at_the_bound_is_waited_for_and_one_second_past_it_is_not() {
        let at_bound = NOW + 18_900;
        assert_eq!(reset_wait_until(NOW, [at_bound]), Some(at_bound + 120));
        assert_eq!(reset_wait_until(NOW, [at_bound + 1]), None);
    }

    #[test]
    fn a_reset_at_or_before_now_is_not_waited_for() {
        assert_eq!(reset_wait_until(NOW, [NOW]), None);
        assert_eq!(reset_wait_until(NOW, [NOW - 1]), None);
        assert_eq!(reset_wait_until(NOW, [0]), None);
        assert_eq!(
            reset_wait_until(NOW, [NOW + 1]),
            Some(NOW + 1 + 120),
            "one second ahead is ahead"
        );
    }

    #[test]
    fn no_resets_is_no_wait() {
        assert_eq!(reset_wait_until(NOW, std::iter::empty()), None);
        assert_eq!(reset_wait_until(NOW, Vec::new()), None);
    }

    #[test]
    fn the_reset_wait_line_names_the_pool_the_reset_and_the_wait() {
        assert_eq!(
            reset_wait_line(
                "claude-max",
                "2026-11-11T05:30:00Z",
                Duration::from_secs(2 * 3600 + 32 * 60)
            ),
            "waiting for pool claude-max's usage limit to reset at 2026-11-11T05:30:00Z: 2h 32m, \
             to two minutes past it"
        );
        assert_eq!(
            RESET_WAIT_MARGIN,
            Duration::from_secs(120),
            "the line spells the margin out in words"
        );
        let line = reset_wait_line(
            "codex-plus",
            "2026-11-11T05:30:00Z",
            Duration::from_secs(2 * 3600 + 31 * 60 + 1),
        );
        assert!(
            line.contains(": 2h 32m,"),
            "a part minute rounds up, so the line never promises the run back early: {line}"
        );
        let line = reset_wait_line(
            "codex-plus",
            "2026-11-11T05:30:00Z",
            Duration::from_secs(45 * 60),
        );
        assert!(line.contains("pool codex-plus's"), "{line}");
        assert!(line.contains(": 0h 45m,"), "{line}");
    }

    #[test]
    fn unattended_parks_rather_than_declining() {
        let answer = UnattendedAnswers.resolve(&question()).expect("resolve");
        assert_eq!(answer, Answer::Unanswered);
    }

    fn residue_of(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("list")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect()
    }

    /// The writer a library caller has refuses a linked folder, as `upstroke answer` does.
    #[cfg(unix)]
    #[test]
    fn the_answer_writer_refuses_a_linked_folder_for_every_caller() {
        let tree = scratch("linked-answers");
        let (other, linked) = (tree.path().join("other"), tree.path().join("linked"));
        std::fs::create_dir_all(other.join("sub")).expect("another run's answers");
        std::os::unix::fs::symlink(&other, &linked).expect("link");
        let id = QuestionId::from("q-LINKED");
        let record = AnswerRecord::unattributed(Answer::Declined);
        let spelled = |folder: &Path, tail: &str| {
            let mut spelled = folder.as_os_str().to_owned();
            spelled.push(tail);
            PathBuf::from(spelled)
        };
        for tail in [
            "",
            "/",
            "//",
            "/.",
            "/./",
            "/..",
            "/../other",
            "/sub/..",
            "/sub/../..",
            "/sub/../../other",
            "/gone/..",
        ] {
            let refused = write_answer(&spelled(&linked, tail), &id, &record).expect_err(tail);
            assert!(
                matches!(&refused, UpstrokeError::Refused { message }
                    if message.contains("no answer was read or written")),
                "`{tail}`: {refused}"
            );
            assert_eq!(residue_of(&other), ["sub"], "`{tail}`");
        }
        assert_eq!(
            write_answer(&spelled(&other, "/gone/.."), &id, &record).expect("a folder of its own"),
            AnswerPublication::Published
        );
        let missing = write_answer(&tree.path().join("none"), &id, &record).expect_err("no folder");
        assert!(matches!(missing, UpstrokeError::Io { .. }), "{missing}");
    }

    #[test]
    fn an_attributed_answer_file_is_read_back_with_its_ruling() {
        let tree = scratch("ruling");
        let dir = tree.path().to_path_buf();
        let convicted = AnswerRecord::convicted(
            Answer::Answered {
                text: "use base64 cursors".to_owned(),
            },
            CITATION.to_owned(),
        )
        .expect("a cited conviction is writable");
        let canonical_id = QuestionId::from("q-CANONICAL");
        let canonical = publish_with_writer(&dir, &canonical_id, &convicted);
        let on_disk: serde_json::Value = serde_json::from_slice(&canonical).expect("json");
        let mut keys: Vec<&str> = on_disk
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["answer", "attribution", "citation", "text"],
            "the ruling sits beside the answer, on the answered record: {on_disk}"
        );
        assert_eq!(on_disk["attribution"], "design_defect");

        let id = QuestionId::from("q-RULED");
        let path = answer_path(&dir, &id);
        let published = noncanonical_answer_bytes(&convicted);
        std::fs::write(&path, &published).expect("publish the answer fixture");

        for (id, published) in [(canonical_id, canonical), (id, published)] {
            let path = answer_path(&dir, &id);
            let back = read_answer_record(&dir, &id)
                .expect("read")
                .expect("present");
            assert_eq!(back, convicted);
            assert_eq!(
                back.effective_attribution(),
                EffectiveAttribution::Convicted { citation: CITATION }
            );
            assert_read_never_took(&path, &published, "`read_answer_record`");
            assert_eq!(
                read_answer(&dir, &id).expect("read").as_ref(),
                Some(&convicted.answer),
                "the legacy reader sees the answer and nothing of the ruling"
            );
            assert_read_never_took(&path, &published, "`read_answer`");
        }

        let declined = AnswerRecord::discovered(Answer::Declined);
        write_answer(&dir, &QuestionId::from("q-DECLINED"), &declined).expect("write");
        let back = read_answer_record(&dir, &QuestionId::from("q-DECLINED"))
            .expect("read")
            .expect("present");
        assert_eq!(back, declined, "a decline carries its attribution too");
        assert_eq!(
            back.effective_attribution(),
            EffectiveAttribution::Discovered
        );

        let id = QuestionId::from("q-CITED-DECLINE");
        let cited_decline = AnswerRecord::convicted(Answer::Declined, CITATION.to_owned())
            .expect("a cited decline is writable");
        let published = publish_with_writer(&dir, &id, &cited_decline);
        assert_eq!(
            read_answer_record(&dir, &id).expect("read the cited decline"),
            Some(cited_decline)
        );
        assert_read_never_took(&answer_path(&dir, &id), &published, "`read_answer_record`");

        assert!(
            residue_of(&dir)
                .iter()
                .all(|name| !name.ends_with(".partial")),
            "{:?}",
            residue_of(&dir)
        );
    }

    #[test]
    fn an_unattributed_answer_file_keeps_the_bytes_the_writer_always_wrote() {
        let tree = scratch("bytes");
        let dir = tree.path().to_path_buf();
        for (index, answer) in [
            Answer::Answered {
                text: "use base64 cursors".to_owned(),
            },
            Answer::Declined,
            Answer::Unanswered,
        ]
        .into_iter()
        .enumerate()
        {
            let record = AnswerRecord::unattributed(answer.clone());
            assert_eq!(
                serde_json::to_string(&record).expect("record"),
                serde_json::to_string(&answer).expect("answer"),
                "the record without a ruling is the answer's own bytes"
            );
            let id = QuestionId::from(format!("q-{index}").as_str());
            write_answer(&dir, &id, &record).expect("write");
            assert_eq!(
                std::fs::read_to_string(answer_path(&dir, &id)).expect("file"),
                format!(
                    "{}\n",
                    serde_json::to_string_pretty(&answer).expect("answer")
                ),
                "the file `upstroke answer` writes is unchanged"
            );
        }

        let pre_change = QuestionId::from("q-PRE");
        std::fs::write(
            answer_path(&dir, &pre_change),
            "{\n  \"answer\": \"answered\",\n  \"text\": \"use base64 cursors\"\n}\n",
        )
        .expect("a file written before the taxonomy");
        let back = read_answer_record(&dir, &pre_change)
            .expect("read")
            .expect("present");
        assert_eq!(
            back,
            AnswerRecord::unattributed(Answer::Answered {
                text: "use base64 cursors".to_owned(),
            })
        );
        assert_eq!(
            back.effective_attribution(),
            EffectiveAttribution::Unclassified,
            "no ruling in the file: unclassified, never defaulted"
        );
    }

    #[test]
    fn the_writer_refuses_a_conviction_without_a_citation() {
        let tree = scratch("uncited");
        let dir = tree.path().to_path_buf();
        let id = QuestionId::from("q-UNCITED");
        for citation in [None, Some(String::new()), Some("   ".to_owned())] {
            let uncited = AnswerRecord {
                answer: Answer::Answered {
                    text: "use base64 cursors".to_owned(),
                },
                attribution: Some(QuestionAttribution::DesignDefect),
                citation: citation.clone(),
            };
            let refused =
                write_answer(&dir, &id, &uncited).expect_err("no citation, no conviction");
            assert!(
                matches!(&refused, UpstrokeError::Refused { message }
                    if message.contains("q-UNCITED") && message.contains("no citation, no conviction")),
                "citation {citation:?}: {refused}"
            );
            assert!(
                residue_of(&dir).is_empty(),
                "nothing staged and nothing published for {citation:?}: {:?}",
                residue_of(&dir)
            );
        }
        for citation in [String::new(), "   ".to_owned(), " \n".to_owned()] {
            assert_eq!(
                AnswerRecord::convicted(Answer::Declined, citation.clone()),
                Err(UncitedConviction),
                "the constructor refuses what the writer refuses: {citation:?}"
            );
        }
        assert_eq!(read_answer_record(&dir, &id).expect("read"), None);
    }

    #[test]
    fn a_conviction_without_a_citation_in_the_file_reads_as_a_discovery() {
        let tree = scratch("hand-edited");
        let dir = tree.path().to_path_buf();
        let id = QuestionId::from("q-HAND");
        std::fs::write(
            answer_path(&dir, &id),
            r#"{"answer":"answered","text":"use base64 cursors","attribution":"design_defect"}"#,
        )
        .expect("a file no writer of this crate produces");
        let back = read_answer_record(&dir, &id)
            .expect("read")
            .expect("present");
        assert_eq!(
            back.attribution,
            Some(QuestionAttribution::DesignDefect),
            "the stored value is kept as written"
        );
        assert_eq!(back.citation, None);
        assert_eq!(
            back.effective_attribution(),
            EffectiveAttribution::Discovered,
            "and read as a discovery, derived rather than re-decided"
        );
        assert_eq!(
            read_answer(&dir, &id).expect("read"),
            Some(Answer::Answered {
                text: "use base64 cursors".to_owned()
            })
        );
    }

    #[test]
    fn a_rendered_question_shows_each_control_character_as_text() {
        let question = Question {
            id: QuestionId::from("q-\u{8}CTRL"),
            kind: QuestionKind::Clarify,
            affected_tasks: vec![TaskId::from("t\u{7}1")],
            context: "Task `t1` — Review\u{1b}[31mred\tcolumns\n\
                      The implementing agent asked:\n\
                      ```\n\
                      which width?\r\n\
                      ring\u{7}\n\
                      ```\n\
                      Acceptance criteria this task must meet:\n\
                      - align\tcolumns\n\
                      - align\u{1b}[2Jcleared\n"
                .to_owned(),
            options: vec!["use \u{1b}[1mbold\nor not".to_owned()],
        };
        assert_eq!(
            render_question(&question),
            "question q-\\u{8}CTRL [clarify] — parks: t\\u{7}1\n\
             Task `t1` — Review\\u{1b}[31mred columns\n\
             The implementing agent asked:\n\
             ```\n\
             which width? \n\
             ring\\u{7}\n\
             ```\n\
             Acceptance criteria this task must meet:\n\
             - align columns\n\
             - align\\u{1b}[2Jcleared\n  \
             1) use \\u{1b}[1mbold or not\n"
        );
        assert_eq!(
            interpret(&question, "1"),
            Answer::Answered {
                text: "use \u{1b}[1mbold\nor not".to_owned()
            },
            "an answer that picks the option carries it as written"
        );
    }

    #[test]
    fn a_rendered_question_with_no_control_character_reads_as_before() {
        assert_eq!(
            render_question(&question()),
            format!(
                "question q-TEST [unblock] — parks: fix-obo\n\
                 Every rung failed on the same assertion.\n  \
                 1) retry on frontier\n  \
                 2) {GIVE_UP_OPTION}\n"
            )
        );
        let mut spaced = question();
        spaced.context = "\n  First line.\n\n  Second, after a blank.  \n\n".to_owned();
        spaced.options = Vec::new();
        assert_eq!(
            render_question(&spaced),
            "question q-TEST [unblock] — parks: fix-obo\nFirst line.\n\n  Second, after a blank.\n"
        );
        let mut empty = question();
        empty.context = String::new();
        empty.options = Vec::new();
        assert_eq!(
            render_question(&empty),
            "question q-TEST [unblock] — parks: fix-obo\n\n"
        );
    }

    #[test]
    fn the_announcement_shows_each_control_character_as_text() {
        let mut asked = question();
        asked.id = QuestionId::from("q-\u{8}TEST");
        asked.context = "\nTask `t1` — Review\u{1b}[31mred\tcolumns\nmore\n".to_owned();
        asked.affected_tasks = vec![TaskId::from("t\u{7}1"), TaskId::from("t2")];
        assert_eq!(
            announcement(&asked),
            "question q-\\u{8}TEST [unblock]: Task `t1` — Review\\u{1b}[31mred columns — \
             parking t\\u{7}1, t2; the run continues"
        );
        asked.context = format!("\u{1b}{}", "x".repeat(170));
        asked.affected_tasks = vec![TaskId::from("t1")];
        assert_eq!(
            announcement(&asked),
            format!(
                "question q-\\u{{8}}TEST [unblock]: \\u{{1b}}{}… — parking t1; the run continues",
                "x".repeat(159)
            )
        );
    }

    #[test]
    fn the_announcement_with_no_control_character_reads_as_before() {
        assert_eq!(
            announcement(&question()),
            "question q-TEST [unblock]: Every rung failed on the same assertion. — parking \
             fix-obo; the run continues"
        );
        let mut asked = question();
        asked.context = "\n   \n  First real line.  \nsecond\n".to_owned();
        assert_eq!(
            announcement(&asked),
            "question q-TEST [unblock]: First real line. — parking fix-obo; the run continues"
        );
        asked.context = String::new();
        assert_eq!(
            announcement(&asked),
            "question q-TEST [unblock]: (no context) — parking fix-obo; the run continues"
        );
        asked.context = "y".repeat(200);
        assert_eq!(
            announcement(&asked),
            format!(
                "question q-TEST [unblock]: {}… — parking fix-obo; the run continues",
                "y".repeat(160)
            )
        );
    }

    #[test]
    fn a_waiting_line_shows_each_control_character_as_text() {
        let line = reset_wait_line(
            "max\u{1b}[2J",
            "2026-11-11T05:30:00Z",
            Duration::from_secs(45 * 60),
        );
        assert_eq!(
            waiting_shown(&line),
            "waiting for pool max\\u{1b}[2J's usage limit to reset at 2026-11-11T05:30:00Z: 0h \
             45m, to two minutes past it"
        );
        let clean = reset_wait_line(
            "claude-max",
            "2026-11-11T05:30:00Z",
            Duration::from_secs(45 * 60),
        );
        assert_eq!(waiting_shown(&clean), clean);
    }

    #[test]
    fn a_typed_escape_reads_apart_from_the_control_it_spells() {
        let mut asked = question();
        asked.context = "- Accept A\u{1f}B\n- Reject A\\u{1f}B\n".to_owned();
        asked.options = vec!["A\\u{1b}".to_owned()];
        assert_eq!(
            render_question(&asked),
            "question q-TEST [unblock] — parks: fix-obo\n\
             - Accept A\\u{1f}B\n\
             - Reject A\\u{5c}u{1f}B\n  \
             1) A\\u{5c}u{1b}\n"
        );
        asked.context = "A\u{1f}B or A\\u{1f}B".to_owned();
        assert_eq!(
            announcement(&asked),
            "question q-TEST [unblock]: A\\u{1f}B or A\\u{5c}u{1f}B — parking fix-obo; the run \
             continues"
        );
        assert_eq!(
            waiting_shown("pool A\u{1f}B or A\\u{1f}B"),
            "pool A\\u{1f}B or A\\u{5c}u{1f}B"
        );
    }

    #[test]
    fn a_tab_or_carriage_return_still_reads_as_a_space_on_one_line() {
        let mut asked = question();
        asked.context = "A\tB\rC \\u{1f}".to_owned();
        assert_eq!(
            announcement(&asked),
            "question q-TEST [unblock]: A B C \\u{1f} — parking fix-obo; the run continues"
        );
        assert_eq!(waiting_shown("pool A\tB\rC \\u{1f}"), "pool A B C \\u{1f}");
    }

    #[test]
    fn a_typed_escape_with_no_control_character_reads_as_written() {
        let mut asked = question();
        asked.context = "- Reject A\\u{1f}B\n".to_owned();
        asked.options = vec!["A\\u{1b}".to_owned()];
        assert_eq!(
            render_question(&asked),
            "question q-TEST [unblock] — parks: fix-obo\n- Reject A\\u{1f}B\n  1) A\\u{1b}\n"
        );
        assert_eq!(
            announcement(&asked),
            "question q-TEST [unblock]: - Reject A\\u{1f}B — parking fix-obo; the run continues"
        );
        assert_eq!(waiting_shown("pool A\\u{1f}B"), "pool A\\u{1f}B");
    }
}
