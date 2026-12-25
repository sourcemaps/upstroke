// LEGACY-EFFECT: this module is in the frozen legacy section of
// `effects/allowlist.toml`, which carries its justification.
#![allow(clippy::disallowed_methods)]

use std::path::Path;

use crate::engine::topology::observe::{self, FoundOpen};
use crate::error::UpstrokeError;
use crate::events::{self, Event, RunState};
use crate::interaction::{self, QuestionRecord};
use crate::ir::{Answer, Question, QuestionId};
use crate::rundir::{self, FoundQuestion, RunDirClass};

#[derive(Debug, Clone)]
pub enum Reply {
    Option(usize),
    Text(String),
    Decline,
    /// Asks a person: called with the question as it is shown, it returns the text typed for it. The
    /// answer is written only while that question stands as shown.
    Ask(fn(&str) -> Result<String, UpstrokeError>),
}

#[derive(Debug)]
pub struct Answered {
    pub run_id: String,
    pub question_id: String,
    pub answer: Answer,
    pub run_is_live: bool,
}

pub fn answer(repo_root: &Path, wanted: &str, reply: Reply) -> Result<Answered, UpstrokeError> {
    let found = match locate(repo_root, wanted)? {
        Located::Legacy(found) => found,
        Located::Topology(open) => return answer_open(repo_root, open, reply),
    };
    let id = QuestionId(found.question_id.clone());
    let record = question_record(&found)?;

    if let Some(existing) = &record.answer {
        return Err(already_answered(&found.question_id, Some(existing)));
    }

    let asks = matches!(reply, Reply::Ask(_));
    let answer = reply_answer(&record.question, reply)?;
    if asks {
        still_as_shown(repo_root, &found.question_id, &found.run_id, &record)?;
    }

    let answers = found.public.join("answers");
    std::fs::create_dir_all(&answers).map_err(|source| UpstrokeError::Io {
        path: answers.clone(),
        source,
    })?;
    let record = interaction::AnswerRecord::unattributed(answer);
    publish(&answers, &id, &record)?;

    let run_is_live = rundir::is_running(&found.public);
    Ok(Answered {
        run_id: found.run_id,
        question_id: found.question_id,
        answer: record.answer,
        run_is_live,
    })
}

pub fn show(repo_root: &Path, wanted: &str) -> Result<String, UpstrokeError> {
    let (_, record) = as_shown(locate(repo_root, wanted)?)?;
    Ok(interaction::render_question(&record.question))
}

fn question_record(found: &FoundQuestion) -> Result<QuestionRecord, UpstrokeError> {
    let path = found
        .public
        .join("questions")
        .join(format!("{}.json", found.question_id));
    let text = std::fs::read_to_string(&path).map_err(|source| UpstrokeError::Io {
        path: path.clone(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|e| UpstrokeError::Parse {
        message: format!("{}: {e}", path.display()),
    })
}

/// The run `located` belongs to, and its question as it is shown.
fn as_shown(located: Located) -> Result<(String, QuestionRecord), UpstrokeError> {
    match located {
        Located::Legacy(found) => {
            let record = question_record(&found)?;
            Ok((found.run_id, record))
        }
        Located::Topology(open) => Ok((open.run_id, QuestionRecord::open(open.asked.question))),
    }
}

/// Refuses unless the question's full id still finds it in the same run, open and word for word as a
/// person was shown it: while they thought, the run can have moved on, or another have come.
fn still_as_shown(
    repo_root: &Path,
    id: &str,
    run_id: &str,
    shown: &QuestionRecord,
) -> Result<(), UpstrokeError> {
    let why = match locate(repo_root, id).and_then(as_shown) {
        Ok((now_in, now)) if now_in == run_id && now == *shown => return Ok(()),
        Ok((now_in, _)) if now_in == run_id => "it was answered or changed meanwhile".to_owned(),
        Ok((now_in, _)) => format!("that id now finds a question of run {now_in}"),
        Err(refused) => refused.to_string(),
    };
    Err(UpstrokeError::Refused {
        message: format!(
            "the question you were shown, {id} of run {run_id}, is not there as shown any more, so \
             your answer was not recorded: {why}. `upstroke answer {id}` shows what is there now"
        ),
    })
}

fn reply_answer(question: &Question, reply: Reply) -> Result<Answer, UpstrokeError> {
    let answer = match reply {
        Reply::Decline => Answer::Declined,
        Reply::Text(text) => interaction::interpret(question, &text),
        Reply::Ask(ask) => {
            interaction::interpret(question, &ask(&interaction::render_question(question))?)
        }
        Reply::Option(choice) => {
            interaction::answer_for_option(question, choice).ok_or_else(|| {
                UpstrokeError::Refused {
                    message: format!(
                        "there is no option {choice} on this question; it offers {}",
                        if question.options.is_empty() {
                            "none (answer it in your own words instead)".to_owned()
                        } else {
                            format!("1-{}", question.options.len())
                        }
                    ),
                }
            })?
        }
    };
    if answer == Answer::Unanswered {
        return Err(UpstrokeError::Refused {
            message: "an empty answer would leave the task exactly as it is; pass --text with \
                      the guidance, --option N, or --decline to give up on the task"
                .to_owned(),
        });
    }
    Ok(answer)
}

enum Located {
    Legacy(FoundQuestion),
    Topology(FoundOpen),
}

struct Census {
    committed: Vec<String>,
    unclassified: Vec<String>,
    /// The runs whose log shows no start of a run, and which may have asked something all the same.
    unread: Vec<String>,
}

fn census(repo_root: &Path) -> Census {
    let mut census = Census {
        committed: Vec::new(),
        unclassified: Vec::new(),
        unread: Vec::new(),
    };
    for run_id in rundir::run_dir_names(repo_root) {
        let public = rundir::public_dir(repo_root, &run_id);
        match rundir::classify_run_dir(&public) {
            RunDirClass::Committed => census.committed.push(run_id),
            RunDirClass::Husk if has_asked_nothing(&public) => {}
            RunDirClass::Husk => census.unread.push(run_id),
            RunDirClass::Indeterminate => census.unclassified.push(run_id),
        }
    }
    census
}

/// Whether this folder looks like that of a run that stopped while it was being made: its log is not
/// there, or is a plain file that reads to its end without one whole line, and nothing else shows
/// that a run had started or asked. Anything else may hold a question.
fn has_asked_nothing(public: &Path) -> bool {
    let log = public.join(rundir::EVENT_LOG);
    let unwritten = match std::fs::symlink_metadata(&log) {
        Ok(entry) => {
            entry.is_file()
                && crate::util::read_file_bounded(&log).is_ok_and(|bytes| !bytes.contains(&b'\n'))
        }
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    };
    let there = |name: &str| std::fs::symlink_metadata(public.join(name)).is_ok();
    // The log was read first: a run that starts in between writes its first line before any question.
    // A folder gets its plan before its log, and before the plan a marker (schema 4) or `questions`
    // (schemas 1 to 3). A plan with neither is left by a schema-4 run that had started.
    unwritten
        && (there(rundir::QUESTIONS_DIR) || there(rundir::MARKER) || !there(rundir::PLAN))
        && question_files(&public.join("questions"))
            .is_ok_and(|names| !names.iter().any(|name| name.ends_with(".json")))
}

struct LegacyCandidates {
    exact: Vec<FoundQuestion>,
    prefixed: Vec<FoundQuestion>,
    /// The runs whose question files could not be listed, or lack one that the log names.
    unlisted: Vec<String>,
}

/// The names in a run's `questions` folder. A run without one has asked nothing. A link to nothing in
/// its place does not say that.
fn question_files(questions: &Path) -> std::io::Result<Vec<String>> {
    match std::fs::read_dir(questions) {
        Ok(entries) => entries
            .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
            .collect(),
        Err(missing)
            if missing.kind() == std::io::ErrorKind::NotFound
                && std::fs::symlink_metadata(questions).is_err() =>
        {
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

/// Whether the log of a run of schema 1 to 3 holds an open question that has no file. The run writes
/// the log first, so one that was killed or met a full disk in between leaves such a question until
/// it is resumed. A log that does not read to its end is not compared.
fn lacks_a_question_file(public: &Path) -> bool {
    events::read_all(&public.join(rundir::EVENT_LOG), &mut Vec::new()).is_ok_and(|events| {
        let tasks = events.iter().filter_map(Event::task).map(str::to_owned);
        let mut state = RunState::new(tasks.collect());
        for event in &events {
            state.apply(event);
        }
        state.open_questions().iter().any(|asked| {
            let file = interaction::answer_path(&public.join("questions"), &asked.question.id);
            std::fs::symlink_metadata(file).is_err()
        })
    })
}

fn legacy_candidates(repo_root: &Path, runs: &[String], wanted: &str) -> LegacyCandidates {
    let wanted_upper = wanted.to_ascii_uppercase();
    let mut candidates = LegacyCandidates {
        exact: Vec::new(),
        prefixed: Vec::new(),
        unlisted: Vec::new(),
    };
    for run_id in runs {
        let public = rundir::public_dir(repo_root, run_id);
        let Ok(names) = question_files(&public.join("questions")) else {
            candidates.unlisted.push(run_id.clone());
            continue;
        };
        if lacks_a_question_file(&public) {
            candidates.unlisted.push(run_id.clone());
        }
        for name in names {
            let Some(question_id) = name.strip_suffix(".json") else {
                continue;
            };
            let found = FoundQuestion {
                run_id: run_id.clone(),
                public: public.clone(),
                question_id: question_id.to_owned(),
            };
            if question_id.eq_ignore_ascii_case(wanted) {
                candidates.exact.push(found);
            } else if question_id.to_ascii_uppercase().starts_with(&wanted_upper) {
                candidates.prefixed.push(found);
            }
        }
    }
    candidates
}

fn locate(repo_root: &Path, wanted: &str) -> Result<Located, UpstrokeError> {
    locate_in(repo_root, wanted, &census(repo_root))
}

/// Looks only among the runs of this one census: a second look could take a run the first one did
/// not see, and answer it from a file its log never wrote.
fn locate_in(repo_root: &Path, wanted: &str, census: &Census) -> Result<Located, UpstrokeError> {
    let mut topology = observe::open_question_candidates(repo_root, &census.committed, wanted);
    topology.unread.extend_from_slice(&census.unread);
    let legacy = legacy_candidates(repo_root, &topology.legacy, wanted);
    decide(
        wanted,
        &rundir::runs_root(repo_root),
        legacy,
        topology,
        &census.unclassified,
    )
}

fn decide(
    wanted: &str,
    runs_root: &Path,
    mut legacy: LegacyCandidates,
    mut topology: observe::OpenCandidates,
    unclassified: &[String],
) -> Result<Located, UpstrokeError> {
    let refused = |message: String| UpstrokeError::Refused { message };
    let settled: Vec<&observe::SettledQuestion> = topology
        .settled
        .iter()
        .filter(|settled| settled.question_id.eq_ignore_ascii_case(wanted))
        .collect();
    let holders: Vec<String> = legacy
        .exact
        .iter()
        .map(|found| (found.question_id.as_str(), found.run_id.as_str()))
        .chain(
            topology
                .exact
                .iter()
                .map(|open| (open.asked.question.id.as_str(), open.run_id.as_str())),
        )
        .chain(
            settled
                .iter()
                .map(|settled| (settled.question_id.as_str(), settled.run_id.as_str())),
        )
        .map(|(id, run_id)| format!("{id} in run {run_id}"))
        .collect();
    if holders.len() > 1 {
        return Err(refused(format!(
            "`{wanted}` is the id of {} questions ({}); an answer to one id cannot say which run it \
             is for, so nothing was written. If one of these run folders is a copy, move it out \
             of {} first",
            holders.len(),
            holders.join(", "),
            runs_root.display()
        )));
    }
    if let Some(settled) = settled.first() {
        return Err(refused(no_longer_open(settled)));
    }
    if let Some(found) = legacy.exact.pop() {
        return Ok(Located::Legacy(found));
    }
    if let Some(open) = topology.exact.pop() {
        return Ok(Located::Topology(open));
    }
    let matched = legacy.prefixed.len() + topology.prefixed.len() + topology.settled.len();
    if matched == 1
        && unclassified.is_empty()
        && topology.unread.is_empty()
        && legacy.unlisted.is_empty()
    {
        if let Some(found) = legacy.prefixed.pop() {
            return Ok(Located::Legacy(found));
        }
        if let Some(open) = topology.prefixed.pop() {
            return Ok(Located::Topology(open));
        }
        if let Some(settled) = topology.settled.first() {
            return Err(refused(no_longer_open(settled)));
        }
    }
    let note = unread_note(unclassified, &topology.unread, &legacy.unlisted);
    let mut named: Vec<&str> = legacy
        .prefixed
        .iter()
        .map(|found| found.question_id.as_str())
        .collect();
    named.extend(
        topology
            .prefixed
            .iter()
            .map(|open| open.asked.question.id.as_str()),
    );
    named.extend(
        topology
            .settled
            .iter()
            .map(|settled| settled.question_id.as_str()),
    );
    Err(refused(match named.as_slice() {
        [] => format!(
            "no question with that id under {}{note}",
            runs_root.display()
        ),
        [only] if topology.unread.is_empty() && legacy.unlisted.is_empty() => format!(
            "that prefix matches one question ({only}) among the runs that classified, and a \
             run that did not may hold another; use the full question id{note}"
        ),
        [only] => format!(
            "that prefix matches one question ({only}) among the runs that could be read, and a \
             run that could not may hold another; use the full question id{note}"
        ),
        several => format!(
            "that prefix matches {} questions ({}); use more characters{note}",
            several.len(),
            several.join(", ")
        ),
    }))
}

fn no_longer_open(settled: &observe::SettledQuestion) -> String {
    format!(
        "question {} of run {} is no longer open: the run's log has settled it, so an answer \
         now would be applied to nothing. Nothing was written",
        settled.question_id, settled.run_id
    )
}

fn unread_note(unclassified: &[String], unobserved: &[String], unlisted: &[String]) -> String {
    let unclassified = match unclassified {
        [] => String::new(),
        [only] => format!(
            "; and `{only}` could not be classified, so whether a run committed there is \
             unknown — nothing has been deleted, and the next command classifies it again from \
             its own read"
        ),
        several => format!(
            "; and {} directories could not be classified ({}), so whether a run committed in \
             them is unknown — nothing has been deleted, and the next command classifies them \
             again from its own read",
            several.len(),
            several.join(", ")
        ),
    };
    let unobserved = match unobserved {
        [] => String::new(),
        [only] => format!(
            "; and the log of run `{only}` could not be read, so whether it holds a question \
             with that id is unknown"
        ),
        several => format!(
            "; and the logs of {} runs could not be read ({}), so whether one of them holds a \
             question with that id is unknown",
            several.len(),
            several.join(", ")
        ),
    };
    let unlisted = if unlisted.is_empty() {
        String::new()
    } else {
        format!(
            "; and the question files of run {} could not be listed, or one its log names is \
             missing, so whether that id is among them is unknown",
            unlisted.join(" and run ")
        )
    };
    format!("{unclassified}{unobserved}{unlisted}")
}

fn answer_open(repo_root: &Path, open: FoundOpen, reply: Reply) -> Result<Answered, UpstrokeError> {
    let question = &open.asked.question;
    let answers = open.paths.answers();
    if let Some(existing) = interaction::read_answer(&answers, &question.id)? {
        return Err(already_answered(question.id.as_str(), Some(&existing)));
    }
    let asks = matches!(reply, Reply::Ask(_));
    let answer = reply_answer(question, reply)?;
    observe::check_reply(&open.asked, &answer)?;
    if asks {
        let shown = QuestionRecord::open(question.clone());
        still_as_shown(repo_root, question.id.as_str(), &open.run_id, &shown)?;
    }
    std::fs::create_dir_all(&answers).map_err(|source| UpstrokeError::Io {
        path: answers.clone(),
        source,
    })?;
    let record = interaction::AnswerRecord::unattributed(answer);
    publish(&answers, &question.id, &record)?;
    let run_is_live = rundir::is_running(&open.paths.public);
    Ok(Answered {
        run_id: open.run_id.clone(),
        question_id: question.id.as_str().to_owned(),
        answer: record.answer,
        run_is_live,
    })
}

/// Publish `record` in the run's own folder, refusing as already answered if another was published
/// first. `stage_answer` refuses a folder that is a link, for every caller.
fn publish(
    answers: &Path,
    id: &QuestionId,
    record: &interaction::AnswerRecord,
) -> Result<(), UpstrokeError> {
    match interaction::write_answer(answers, id, record)? {
        interaction::AnswerPublication::Published => Ok(()),
        interaction::AnswerPublication::AlreadyAnswered => {
            let existing = interaction::read_answer(answers, id)?;
            Err(already_answered(id.as_str(), existing.as_ref()))
        }
    }
}

fn already_answered(id: &str, existing: Option<&Answer>) -> UpstrokeError {
    let existing = existing.map_or_else(String::new, |answer| format!(" ({})", describe(answer)));
    UpstrokeError::Refused {
        message: format!(
            "question {id} was already answered{existing}. Answers are applied once; if the task \
             needs different guidance it will raise a new question."
        ),
    }
}

fn describe(answer: &Answer) -> String {
    match answer {
        Answer::Answered { text } => format!("\"{}\"", crate::util::head(text, 60)),
        Answer::Declined => "declined".to_owned(),
        Answer::Unanswered => "left parked".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Question, QuestionKind, TaskId};
    use crate::rundir::scratch_tree::ScratchTree;

    /// A scratch tree for one test, guarded by the token that authorises
    /// its deletion.
    ///
    /// The helper here built `temp_dir()/upstroke-answer-<tag>-<pid>` and
    /// pre-cleaned it with a discarded `remove_dir_all` before it had any
    /// claim on the name, then returned a root nothing reclaimed
    /// (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`).
    /// `acquire` refuses an occupied root rather than emptying it, keys on
    /// a ULID no recycled pid can supply, and reclaims on drop.
    ///
    /// **Bind the guard to a live local**: `let _ = scratch("x")` drops it
    /// at the end of that statement and deletes the fixture.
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

    fn seed(repo: &Path, run: &str, id: &str) {
        let public = rundir::public_dir(repo, run);
        let questions = public.join("questions");
        std::fs::create_dir_all(&questions).expect("questions dir");
        std::fs::write(
            public.join("events.jsonl"),
            format!(
                "{{\"ts\":\"2026-08-20T00:00:00Z\",\"event\":\"run_started\",\
                 \"data\":{{\"schema\":3,\"run_id\":\"{run}\"}}}}\n"
            ),
        )
        .expect("committed first line");
        let record = QuestionRecord::open(Question {
            id: QuestionId::from(id),
            kind: QuestionKind::Unblock,
            affected_tasks: vec![TaskId::from("t1")],
            context: "every rung failed on the same assertion".to_owned(),
            options: vec![
                "retry on frontier".to_owned(),
                interaction::GIVE_UP_OPTION.to_owned(),
            ],
        });
        interaction::write_question(&questions, &record).expect("write question");
    }

    #[test]
    fn a_run_the_census_missed_answers_for_nothing() {
        let tree = scratch("missed");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-01ABC");
        let log = rundir::public_dir(&repo, "01RUN").join("events.jsonl");
        let header = std::fs::read_to_string(&log).expect("header");
        let schema_4 = header.replacen("\"schema\":3", "\"schema\":4", 1);
        assert_ne!(schema_4, header);
        std::fs::write(&log, schema_4).expect("a schema-4 header");
        let missed = Census {
            committed: Vec::new(),
            unclassified: Vec::new(),
            unread: Vec::new(),
        };
        for wanted in ["q-01ABC", "q-01A"] {
            let Err(refused) = locate_in(&repo, wanted, &missed) else {
                panic!("`{wanted}` was answered from a run the census had not seen");
            };
            let message = refused.to_string();
            assert!(message.contains("no question with that id"), "{message}");
        }
    }

    #[test]
    fn a_run_whose_first_line_cannot_be_read_answers_for_nothing() {
        let tree = scratch("unreadable");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-01ABC");
        let log = rundir::public_dir(&repo, "01RUN").join("events.jsonl");
        let header = std::fs::read_to_string(&log).expect("header");
        let listed = header.replacen("{\"schema\":3,\"run_id\":\"01RUN\"}", "[4,\"01RUN\"]", 1);
        assert_ne!(listed, header);
        std::fs::write(&log, listed).expect("a first line in another form");
        assert_eq!(census(&repo).committed, ["01RUN"]);
        for wanted in ["q-01ABC", "q-01A"] {
            let refused = answer(&repo, wanted, Reply::Option(1))
                .expect_err("a run whose first line cannot be read");
            let message = refused.to_string();
            assert!(
                message.contains("the log of run `01RUN` could not be read"),
                "{message}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_answer_is_never_written_through_a_link() {
        let tree = scratch("linked");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-01ABC");
        seed(&repo, "02RUN", "q-02DEF");
        let other = rundir::public_dir(&repo, "01RUN").join("answers");
        std::fs::create_dir_all(&other).expect("the other run's answers");
        let link = rundir::public_dir(&repo, "02RUN").join("answers");
        std::os::unix::fs::symlink(&other, &link).expect("link");

        let refused = answer(&repo, "q-02DEF", Reply::Option(1)).expect_err("a linked folder");
        assert!(
            refused
                .to_string()
                .contains("no answer was read or written"),
            "{refused}"
        );
        assert_eq!(std::fs::read_dir(&other).expect("the folder").count(), 0);

        std::fs::remove_file(&link).expect("the link");
        answer(&repo, "q-02DEF", Reply::Option(1)).expect("the run's own folder");

        let elsewhere = tree.path().join("elsewhere");
        seed(&elsewhere, "03RUN", "q-03GHI");
        let whole = rundir::public_dir(&repo, "03RUN");
        std::os::unix::fs::symlink(rundir::public_dir(&elsewhere, "03RUN"), &whole).expect("link");
        answer(&repo, "q-03GHI", Reply::Option(1)).expect("a run whose whole folder is a link");
    }

    #[test]
    fn an_answer_lands_where_the_engine_will_find_it() {
        let tree = scratch("basic");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-01ABC");

        let recorded = answer(
            &repo,
            "q-01A",
            Reply::Text("write it in src/widget.rs".to_owned()),
        )
        .expect("answer by prefix");
        assert_eq!(recorded.run_id, "01RUN");
        assert_eq!(recorded.question_id, "q-01ABC");
        assert!(!recorded.run_is_live, "nothing is driving this run");

        let answers = rundir::public_dir(&repo, "01RUN").join("answers");
        let read = interaction::read_answer(&answers, &QuestionId::from("q-01ABC"))
            .expect("read")
            .expect("present");
        assert_eq!(
            read,
            Answer::Answered {
                text: "write it in src/widget.rs".to_owned()
            }
        );
    }

    #[test]
    fn an_option_number_preserves_the_option_action() {
        let tree = scratch("option");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-1");
        let recorded = answer(&repo, "q-1", Reply::Option(2)).expect("answer");
        assert_eq!(recorded.answer, Answer::Declined);

        seed(&repo, "02RUN", "q-2");
        let err = answer(&repo, "q-2", Reply::Option(9)).expect_err("no option 9");
        assert!(err.to_string().contains("1-2"), "got: {err}");
        assert!(
            !err.to_string().contains("1..2"),
            "`1..2` is the range excluding 2 to anyone who writes Rust: {err}"
        );
    }

    #[test]
    fn declining_is_expressible_and_distinct_from_answering() {
        let tree = scratch("decline");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-1");
        let recorded = answer(&repo, "q-1", Reply::Decline).expect("decline");
        assert_eq!(recorded.answer, Answer::Declined);
    }

    #[test]
    fn an_empty_answer_is_refused_rather_than_written() {
        let tree = scratch("empty");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-1");
        let err = answer(&repo, "q-1", Reply::Text("   ".to_owned())).expect_err("refused");
        assert!(err.to_string().contains("--decline"), "got: {err}");
        assert!(
            !rundir::public_dir(&repo, "01RUN")
                .join("answers")
                .join("q-1.json")
                .exists(),
            "nothing written"
        );
    }

    #[test]
    fn a_question_is_answered_once() {
        let tree = scratch("twice");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-1");

        let questions = rundir::public_dir(&repo, "01RUN").join("questions");
        let path = questions.join("q-1.json");
        let mut record: QuestionRecord =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("parse");
        record.answer = Some(Answer::Answered {
            text: "already handled".to_owned(),
        });
        interaction::write_question(&questions, &record).expect("rewrite");

        let err = answer(&repo, "q-1", Reply::Text("again".to_owned())).expect_err("refused");
        assert!(err.to_string().contains("already answered"), "got: {err}");
        assert!(
            err.to_string().contains("already handled"),
            "says what: {err}"
        );
    }

    #[test]
    fn a_second_answer_to_a_parked_legacy_question_is_refused_and_keeps_the_first() {
        let tree = scratch("second");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-1");

        let first = "retry with the fixture regenerated";
        answer(&repo, "q-1", Reply::Text(first.to_owned())).expect("the first answer lands");
        let path = rundir::public_dir(&repo, "01RUN")
            .join("answers")
            .join("q-1.json");
        let kept = std::fs::read(&path).expect("the first answer is on disk");

        let err = answer(
            &repo,
            "q-1",
            Reply::Text("skip the fixture entirely".to_owned()),
        )
        .expect_err("a second answer is refused");
        assert!(
            matches!(err, UpstrokeError::Refused { .. }),
            "a refusal: {err:?}"
        );
        assert!(err.to_string().contains("already answered"), "got: {err}");
        assert!(
            err.to_string().contains(first),
            "names the kept answer: {err}"
        );
        assert_eq!(
            std::fs::read(&path).expect("still on disk"),
            kept,
            "the first answer's bytes are untouched"
        );
    }

    #[test]
    fn an_unknown_question_says_where_it_looked() {
        let tree = scratch("missing");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-1");
        let err = answer(&repo, "q-nope", Reply::Decline).expect_err("no such question");
        assert!(err.to_string().contains("no question"), "got: {err}");
    }

    #[test]
    fn showing_a_question_renders_its_options() {
        let tree = scratch("show");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-1");
        let rendered = show(&repo, "q-1").expect("show");
        assert!(rendered.contains("1) retry on frontier"), "{rendered}");
        assert!(rendered.contains("t1"), "names what parked: {rendered}");
    }

    fn legacy_at(run_id: &str, question_id: &str) -> FoundQuestion {
        FoundQuestion {
            run_id: run_id.to_owned(),
            public: std::path::PathBuf::from("/nonexistent").join(run_id),
            question_id: question_id.to_owned(),
        }
    }

    fn open_at(run_id: &str, question_id: &str) -> FoundOpen {
        FoundOpen {
            run_id: run_id.to_owned(),
            paths: rundir::RunPaths::from_parts(
                std::path::PathBuf::from("/nonexistent/public").join(run_id),
                std::path::PathBuf::from("/nonexistent/private").join(run_id),
            ),
            asked: observe::OpenAsked {
                question: Question {
                    id: QuestionId::from(question_id),
                    kind: QuestionKind::Unblock,
                    affected_tasks: vec![TaskId::from("t1")],
                    context: String::new(),
                    options: Vec::new(),
                },
                binds_an_agent: false,
            },
        }
    }

    fn settled_at(run_id: &str, question_id: &str) -> observe::SettledQuestion {
        observe::SettledQuestion {
            run_id: run_id.to_owned(),
            question_id: question_id.to_owned(),
        }
    }

    fn legacy(exact: Option<FoundQuestion>, prefixed: Vec<FoundQuestion>) -> LegacyCandidates {
        LegacyCandidates {
            exact: exact.into_iter().collect(),
            prefixed,
            unlisted: Vec::new(),
        }
    }

    fn schema_4(
        exact: Option<FoundOpen>,
        prefixed: Vec<FoundOpen>,
        settled: Vec<observe::SettledQuestion>,
        unread: &[&str],
    ) -> observe::OpenCandidates {
        observe::OpenCandidates {
            exact: exact.into_iter().collect(),
            prefixed,
            settled,
            unread: unread.iter().map(|run_id| (*run_id).to_owned()).collect(),
            legacy: Vec::new(),
        }
    }

    /// What `decide` chose, as a value a test can compare: the schema and the
    /// question, or the refusal's sentence.
    fn decided(
        wanted: &str,
        legacy: LegacyCandidates,
        topology: observe::OpenCandidates,
        unclassified: &[&str],
    ) -> Result<(&'static str, String), String> {
        let unclassified: Vec<String> = unclassified
            .iter()
            .map(|run_id| (*run_id).to_owned())
            .collect();
        match decide(
            wanted,
            Path::new("/repo/.upstroke/runs"),
            legacy,
            topology,
            &unclassified,
        ) {
            Ok(Located::Legacy(found)) => Ok(("legacy", found.question_id)),
            Ok(Located::Topology(open)) => Ok(("schema 4", open.asked.question.id.to_string())),
            Err(refused) => Err(refused.to_string()),
        }
    }

    #[test]
    fn a_prefix_is_accepted_only_when_both_schemas_and_every_unread_run_leave_one_candidate() {
        let refused = |result: Result<(&'static str, String), String>| match result {
            Ok(chosen) => panic!("chose {chosen:?}"),
            Err(message) => message,
        };

        let message = refused(decided(
            "q-1",
            legacy(
                None,
                vec![legacy_at("01A", "q-1A"), legacy_at("01B", "q-1B")],
            ),
            schema_4(None, vec![open_at("01T", "q-1T")], Vec::new(), &[]),
            &[],
        ));
        assert!(
            message.contains(
                "that prefix matches 3 questions (q-1A, q-1B, q-1T); use more characters"
            ),
            "{message}"
        );
        let message = refused(decided(
            "q-1",
            legacy(None, vec![legacy_at("01A", "q-1A")]),
            schema_4(
                None,
                vec![open_at("01T", "q-1T"), open_at("01T", "q-1V")],
                Vec::new(),
                &[],
            ),
            &[],
        ));
        assert!(
            message.contains("that prefix matches 3 questions (q-1A, q-1T, q-1V)"),
            "{message}"
        );
        let message = refused(decided(
            "q-1",
            legacy(None, vec![legacy_at("01A", "q-1A")]),
            schema_4(None, vec![open_at("01T", "q-1T")], Vec::new(), &[]),
            &[],
        ));
        assert!(
            message.contains("that prefix matches 2 questions (q-1A, q-1T)"),
            "{message}"
        );

        assert_eq!(
            decided(
                "q-1",
                legacy(None, vec![legacy_at("01A", "q-1A")]),
                schema_4(None, Vec::new(), Vec::new(), &[]),
                &[],
            ),
            Ok(("legacy", "q-1A".to_owned()))
        );
        assert_eq!(
            decided(
                "q-1",
                legacy(None, Vec::new()),
                schema_4(None, vec![open_at("01T", "q-1T")], Vec::new(), &[]),
                &[],
            ),
            Ok(("schema 4", "q-1T".to_owned()))
        );

        let message = refused(decided(
            "q-1",
            legacy(None, Vec::new()),
            schema_4(None, vec![open_at("01T", "q-1T")], Vec::new(), &[]),
            &["01DIR"],
        ));
        assert!(
            message.contains(
                "that prefix matches one question (q-1T) among the runs that classified, and a \
                 run that did not may hold another; use the full question id; and `01DIR` could \
                 not be classified"
            ),
            "the census's unclassified directory reaches a schema-4 prefix: {message}"
        );
        let message = refused(decided(
            "q-1",
            legacy(None, vec![legacy_at("01A", "q-1A")]),
            schema_4(None, Vec::new(), Vec::new(), &["01RUN4"]),
            &[],
        ));
        assert!(
            message.contains(
                "that prefix matches one question (q-1A) among the runs that could be read, and \
                 a run that could not may hold another; use the full question id; and the log \
                 of run `01RUN4` could not be read"
            ),
            "a schema-4 log that could not be read reaches a legacy prefix: {message}"
        );

        let message = refused(decided(
            "q-1",
            legacy(None, vec![legacy_at("01A", "q-1A")]),
            schema_4(None, Vec::new(), vec![settled_at("01T", "q-1S")], &[]),
            &[],
        ));
        assert!(
            message.contains("that prefix matches 2 questions (q-1A, q-1S)"),
            "a settled question is still a candidate: {message}"
        );
        let message = refused(decided(
            "q-1",
            legacy(None, Vec::new()),
            schema_4(None, Vec::new(), vec![settled_at("01T", "q-1S")], &[]),
            &[],
        ));
        assert!(
            message.contains("question q-1S of run 01T is no longer open"),
            "{message}"
        );
    }

    #[test]
    fn a_full_id_answers_whatever_else_matches_or_went_unread() {
        assert_eq!(
            decided(
                "q-1A",
                legacy(Some(legacy_at("01A", "q-1A")), Vec::new()),
                schema_4(
                    None,
                    vec![open_at("01T", "q-1AT"), open_at("01T", "q-1AV")],
                    Vec::new(),
                    &["01RUN4"],
                ),
                &["01DIR"],
            ),
            Ok(("legacy", "q-1A".to_owned()))
        );
        assert_eq!(
            decided(
                "q-1T",
                legacy(
                    None,
                    vec![legacy_at("01A", "q-1TA"), legacy_at("01B", "q-1TB")]
                ),
                schema_4(Some(open_at("01T", "q-1T")), Vec::new(), Vec::new(), &[]),
                &["01DIR"],
            ),
            Ok(("schema 4", "q-1T".to_owned()))
        );
        let both = decided(
            "q-1",
            legacy(Some(legacy_at("01A", "q-1")), Vec::new()),
            schema_4(Some(open_at("01T", "q-1")), Vec::new(), Vec::new(), &[]),
            &[],
        );
        assert!(
            both.as_ref()
                .is_err_and(|message| message.contains("cannot say which run it is for")),
            "{both:?}"
        );
        let settled = decided(
            "q-1S",
            legacy(None, vec![legacy_at("01A", "q-1SA")]),
            schema_4(None, Vec::new(), vec![settled_at("01T", "q-1S")], &[]),
            &[],
        );
        assert!(
            settled
                .as_ref()
                .is_err_and(|message| message.contains("q-1S of run 01T is no longer open")),
            "{settled:?}"
        );
    }

    /// Where only legacy runs answer, the composed path refuses in the legacy
    /// finder's own sentences: checked against `rundir::find_question` itself for
    /// the three refusals a fixture can reach (no fixture classifies a directory
    /// `Indeterminate`; see `RunDirClass`).
    #[test]
    fn the_composed_refusals_are_the_legacy_finders_sentences_where_only_legacy_runs_answer() {
        let tree = scratch("composed");
        let repo = tree.path().join("repo");
        seed(&repo, "01RUN", "q-1A");
        seed(&repo, "02RUN", "q-1B");
        for run in ["01RUN", "02RUN"] {
            seed(&repo, run, "q-2");
        }
        for wanted in ["q-1", "q-2", "q-nope"] {
            let committed = census(&repo).committed;
            let composed = decide(
                wanted,
                &rundir::runs_root(&repo),
                legacy_candidates(&repo, &committed, wanted),
                schema_4(None, Vec::new(), Vec::new(), &[]),
                &[],
            )
            .err()
            .map(|refused| refused.to_string());
            let today = rundir::find_question(&repo, wanted)
                .err()
                .map(|refused| refused.to_string());
            assert!(composed.is_some(), "{wanted}: refused");
            assert_eq!(composed, today, "{wanted}");
        }
    }

    /// A run folder copied beside itself brings its questions along, and their ids say nothing about
    /// which of the two is meant.
    #[test]
    fn an_id_two_runs_hold_is_refused_and_names_both() {
        let tree = scratch("copied-run");
        let repo = tree.path().join("repo");
        for run in ["01RUN", "02RUN"] {
            seed(&repo, run, "q-01ABC");
        }
        for refused in [
            answer(&repo, "q-01ABC", Reply::Option(1)).map(|_| ()),
            show(&repo, "q-01ABC").map(|_| ()),
        ] {
            let message = refused.expect_err("one id in two runs").to_string();
            assert!(
                message.contains("cannot say which run it is for"),
                "{message}"
            );
            assert!(
                message.contains("q-01ABC in run 01RUN, q-01ABC in run 02RUN"),
                "{message}"
            );
        }
        for run in ["01RUN", "02RUN"] {
            assert!(!rundir::public_dir(&repo, run).join("answers").exists());
        }
        let settled_elsewhere = decided(
            "q-1",
            legacy(None, Vec::new()),
            schema_4(
                Some(open_at("01A", "q-1")),
                Vec::new(),
                vec![settled_at("01B", "q-1")],
                &[],
            ),
            &[],
        );
        assert!(
            settled_elsewhere
                .as_ref()
                .is_err_and(|message| message.contains("cannot say which run it is for")),
            "{settled_elsewhere:?}"
        );
    }

    /// A run that is there and cannot be read may hold the question a prefix means, so it is named
    /// and the prefix refused. A full id still answers.
    #[test]
    fn a_prefix_is_refused_beside_a_run_that_cannot_be_read() {
        type Break = fn(&Path);
        let cases: &[(&str, Break, &str)] = &[
            (
                "log",
                |run| {
                    let log = run.join(rundir::EVENT_LOG);
                    std::fs::remove_file(&log).expect("the log");
                    std::fs::create_dir(&log).expect("no file any more");
                    std::fs::remove_dir_all(run.join("questions")).expect("the questions");
                },
                "the log of run `01RUN` could not be read",
            ),
            (
                "line",
                |run| {
                    std::fs::write(run.join(rundir::EVENT_LOG), "no start of a run\n")
                        .expect("the log");
                    std::fs::remove_dir_all(run.join("questions")).expect("the questions");
                },
                "the log of run `01RUN` could not be read",
            ),
            #[cfg(unix)]
            (
                "away",
                |run| {
                    let (log, away) = (run.join(rundir::EVENT_LOG), run.join("away.jsonl"));
                    std::fs::remove_file(&log).expect("the log");
                    std::fs::write(&away, "").expect("an empty file");
                    std::os::unix::fs::symlink(&away, &log).expect("a link to it");
                    std::fs::remove_dir_all(run.join("questions")).expect("the questions");
                },
                "the log of run `01RUN` could not be read",
            ),
            (
                "lost",
                |run| {
                    std::fs::remove_file(run.join(rundir::EVENT_LOG)).expect("the log");
                },
                "the log of run `01RUN` could not be read",
            ),
            (
                "cut",
                |run| {
                    std::fs::write(run.join(rundir::EVENT_LOG), "{\"ts\":").expect("the log");
                },
                "the log of run `01RUN` could not be read",
            ),
            #[cfg(unix)]
            (
                "both",
                |run| {
                    std::fs::remove_file(run.join(rundir::EVENT_LOG)).expect("the log");
                    let questions = run.join("questions");
                    std::fs::remove_dir_all(&questions).expect("the questions");
                    std::fs::write(&questions, "").expect("no folder any more");
                },
                "the log of run `01RUN` could not be read",
            ),
            #[cfg(unix)]
            (
                "list",
                |run| {
                    let questions = run.join("questions");
                    std::fs::remove_dir_all(&questions).expect("the questions");
                    std::fs::write(&questions, "").expect("no folder any more");
                },
                "the question files of run 01RUN could not be listed",
            ),
            #[cfg(unix)]
            (
                "link",
                |run| {
                    let questions = run.join("questions");
                    std::fs::remove_dir_all(&questions).expect("the questions");
                    std::os::unix::fs::symlink("gone", &questions).expect("a link to nothing");
                },
                "the question files of run 01RUN could not be listed",
            ),
        ];
        for (case, broken, named) in cases {
            let tree = scratch(case);
            let repo = tree.path().join("repo");
            seed(&repo, "01RUN", "q-01ABC");
            seed(&repo, "02RUN", "q-01XYZ");
            broken(&rundir::public_dir(&repo, "01RUN"));
            let refused = answer(&repo, "q-01", Reply::Option(1))
                .expect_err(case)
                .to_string();
            assert!(refused.contains(named), "{case}: {refused}");
            assert!(
                refused.contains("matches one question (q-01XYZ)"),
                "{case}: {refused}"
            );
            answer(&repo, "q-01XYZ", Reply::Option(1)).expect("by its full id");
        }
    }

    /// A run that stopped while it was being made leaves no log, or one without a whole line, and no
    /// question file, for good. It has asked nothing, so a prefix still finds the one question there
    /// is.
    #[test]
    fn a_prefix_answers_beside_a_run_that_never_wrote_a_whole_line() {
        for (case, log, folder) in [
            ("bare", None, false),
            ("none", None, true),
            ("empty", Some(""), true),
            ("torn", Some("{\"ts\":\"2026-08-20T00:00:00Z\",\"ev"), false),
        ] {
            let tree = scratch(case);
            let repo = tree.path().join("repo");
            seed(&repo, "02RUN", "q-01XYZ");
            let husk = rundir::public_dir(&repo, "01RUN");
            std::fs::create_dir_all(&husk).expect("a run being made");
            if folder {
                let questions = husk.join("questions");
                std::fs::create_dir(&questions).expect("its questions");
                std::fs::write(questions.join(".DS_Store"), "").expect("no question file");
                std::fs::write(husk.join(rundir::PLAN), "{}").expect("its plan");
            }
            if let Some(log) = log {
                std::fs::write(husk.join(rundir::EVENT_LOG), log).expect("its log");
            }
            show(&repo, "q-01").expect(case);
            let recorded = answer(&repo, "q-01", Reply::Option(1)).expect(case);
            assert_eq!(recorded.run_id, "02RUN", "{case}");
        }
    }

    thread_local! {
        /// What happens to the runs while a person is still thinking.
        static MEANWHILE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Types `1` for the question it is shown, once what the test put in `MEANWHILE` has happened.
    fn the_first_option(shown: &str) -> Result<String, UpstrokeError> {
        assert!(shown.contains("question q-01ABC "), "{shown}");
        if let Some(change) = MEANWHILE.take() {
            change();
        }
        Ok("1\n".to_owned())
    }

    fn rewrite(repo: &Path, change: impl FnOnce(&mut QuestionRecord)) {
        let questions = rundir::public_dir(repo, "01RUN").join("questions");
        let text = std::fs::read_to_string(questions.join("q-01ABC.json")).expect("the file");
        let mut record: QuestionRecord = serde_json::from_str(&text).expect("a question record");
        change(&mut record);
        interaction::write_question(&questions, &record).expect("the file, rewritten");
    }

    fn unlog(repo: &Path) {
        let log = rundir::public_dir(repo, "01RUN").join(rundir::EVENT_LOG);
        std::fs::remove_file(log).expect("the log");
    }

    /// The number typed at the prompt counts in the options that were shown. What comes in that
    /// question's place while a person thinks takes no answer.
    #[test]
    fn a_question_that_is_not_there_as_shown_takes_no_answer() {
        type Change = fn(&Path);
        let cases: [(&str, Change, &str); 5] = [
            (
                "gone",
                |repo| {
                    unlog(repo);
                    seed(repo, "02RUN", "q-01XYZ");
                },
                "no question with that id",
            ),
            (
                "moved",
                |repo| {
                    unlog(repo);
                    seed(repo, "02RUN", "q-01ABC");
                },
                "that id now finds a question of run 02RUN",
            ),
            (
                "copied",
                |repo| seed(repo, "02RUN", "q-01ABC"),
                "cannot say which run it is for",
            ),
            (
                "turned",
                |repo| rewrite(repo, |record| record.question.options.reverse()),
                "it was answered or changed meanwhile",
            ),
            (
                "answered",
                |repo| rewrite(repo, |record| record.answer = Some(Answer::Declined)),
                "it was answered or changed meanwhile",
            ),
        ];
        let asked_while = |case: &str, change: Change| {
            let tree = scratch(case);
            let repo = tree.path().join("repo");
            seed(&repo, "01RUN", "q-01ABC");
            let changed = repo.clone();
            MEANWHILE.set(Some(Box::new(move || change(&changed))));
            let given = answer(&repo, "q-01", Reply::Ask(the_first_option));
            (tree, repo, given)
        };
        for (case, change, why) in cases {
            let (_tree, repo, given) = asked_while(case, change);
            let refused = given.expect_err(case).to_string();
            assert!(
                refused.contains("the question you were shown, q-01ABC of run 01RUN,"),
                "{case}: {refused}"
            );
            assert!(refused.contains(why), "{case}: {refused}");
            for run in ["01RUN", "02RUN"] {
                let answers = rundir::public_dir(&repo, run).join("answers");
                assert!(!answers.exists(), "{case}: {run} took an answer");
            }
        }
        let (_tree, _repo, given) = asked_while("stays", |repo| seed(repo, "02RUN", "q-01XYZ"));
        let recorded = given.expect("the question shown, though its prefix now fits two");
        assert_eq!(
            (recorded.run_id.as_str(), recorded.question_id.as_str()),
            ("01RUN", "q-01ABC")
        );
        assert_eq!(
            recorded.answer,
            Answer::Answered {
                text: "retry on frontier".to_owned()
            }
        );
    }
}
