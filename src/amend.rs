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
mod tests;
