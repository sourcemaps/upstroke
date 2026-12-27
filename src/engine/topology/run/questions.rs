use super::super::preflight::{RunBinding, first_unsupported};
use super::*;
use crate::topology::events::BindingOverride;

impl TopologyRun {
    pub(in crate::engine::topology) fn ingest_answers(
        &mut self,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Option<Progress>, UpstrokeError> {
        if self.handle.fold.is_poisoned() || self.handle.fold.run_is_ending() {
            return Ok(None);
        }
        let open: Vec<QuestionId> = self
            .handle
            .fold
            .open_questions()
            .map(|questions| questions.keys().cloned().collect())
            .unwrap_or_default();
        for id in &open {
            let asked = self.open_question(id)?;
            let answer = match seams.answers.poll(&asked.question)? {
                Answer::Unanswered => continue,
                answer => answer,
            };
            let given = answer.clone();
            let answer4 = self.answer_for(id, &asked, answer, seams)?;
            return self
                .ingest_answer(id, &asked, answer4, &given, seams, hooks)
                .map(Some);
        }
        Ok(None)
    }

    pub(super) fn answer_for(
        &self,
        id: &QuestionId,
        asked: &OpenAsked,
        answer: Answer,
        seams: &RunSeams<'_>,
    ) -> Result<Answer4, UpstrokeError> {
        let text = match answer {
            Answer::Declined => {
                return Ok(Answer4::Declined {
                    decline_halts_run: seams.halts_run,
                });
            }
            Answer::Answered { text } => text,
            Answer::Unanswered => {
                return Err(UpstrokeError::Refused {
                    message: format!("question {} resolved to no answer to ingest", id.0),
                });
            }
        };
        if asked.question.kind == QuestionKind::ApproveSpend {
            // A spend is approved only by its own option, never by words that name none.
            return match chosen_index(&asked.question.options, &text) {
                Some(0) => Ok(Answer4::Answered {
                    option_index: 0,
                    binding_override: None,
                }),
                Some(1) => Ok(Answer4::Declined {
                    decline_halts_run: seams.halts_run,
                }),
                _ => Err(UpstrokeError::Refused {
                    message: format!(
                        "question {} asks to approve the spend of task {}'s escalation onto the \
                         frontier rung, and `{text}` is neither of its options; a spend is \
                         approved only by choosing its option, so nothing was appended",
                        id.0,
                        asked.key.index()
                    ),
                }),
            };
        }
        let (Some(authorized), QuestionOrigin::Admission) = (&asked.binding, asked.origin) else {
            return Ok(Answer4::Answered {
                option_index: chosen_index(&asked.question.options, &text).unwrap_or(0),
                binding_override: None,
            });
        };
        let option_index =
            chosen_index(&asked.question.options, &text).ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "question {} asks which agent runs task {}, and `{text}` is none of the {} \
                     it offers; a one-off binding activates only through an option the spawn \
                     froze, so nothing was appended",
                    id.0,
                    asked.key.index(),
                    asked.question.options.len()
                ),
            })?;
        let agent = authorized
            .get(usize::try_from(option_index).unwrap_or(usize::MAX))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "question {} offers {} option(s) and authorizes {} binding(s); option \
                     {option_index} exists in one and not the other, so nothing was appended",
                    id.0,
                    asked.question.options.len(),
                    authorized.len()
                ),
            })?;
        let entry = self
            .handle
            .fold
            .registry()
            .and_then(|registry| registry.get(asked.key))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "task {} is not in this run's frozen registry",
                    asked.key.index()
                ),
            })?;
        let one_off =
            super::super::repair::one_off_binding(entry, asked.key, id, option_index, agent)?;
        refuse_unsupported_choice(id, entry, &one_off, seams)?;
        Ok(Answer4::Answered {
            option_index,
            binding_override: Some(one_off),
        })
    }

    /// Append `question_answered` for `asked`, as `answer_for` read `given`. An `answered`
    /// record keeps the person's words (`text`, J2), and the brief takes them from the record
    /// it appended ([`Brief::record_answer`]), as a replay of the log takes them.
    pub(super) fn ingest_answer(
        &mut self,
        id: &QuestionId,
        asked: &OpenAsked,
        answer4: Answer4,
        given: &Answer,
        seams: &RunSeams<'_>,
        hooks: &mut dyn TopologyHooks,
    ) -> Result<Progress, UpstrokeError> {
        let declined = matches!(answer4, Answer4::Declined { .. });
        let text = match (&answer4, given) {
            (Answer4::Answered { .. }, Answer::Answered { text }) => Some(text.clone()),
            _ => None,
        };
        let answered = crate::topology::events::QuestionAnswered4 {
            key: asked.key,
            question: id.clone(),
            answer: answer4,
            via: seams.answers.id().to_owned(),
            text,
        };
        self.emit(
            TopologyEventBody::QuestionAnswered {
                data: answered.clone(),
            },
            seams,
            hooks,
        )?;
        self.brief
            .record_answer(asked.question.kind, &asked.question.options, &answered);
        Ok(Progress::Answered {
            key: asked.key,
            question: id.clone(),
            declined,
        })
    }

    pub(super) fn open_question(&self, id: &QuestionId) -> Result<OpenAsked, UpstrokeError> {
        let open = self
            .handle
            .fold
            .open_questions()
            .and_then(|open| open.get(id))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("question {} is not open in this run's fold", id.0),
            })?;
        let frozen = &open.question;
        Ok(OpenAsked {
            question: Question {
                id: frozen.id.clone(),
                kind: frozen.kind,
                affected_tasks: vec![crate::ir::TaskId(self.display_id(frozen.key)?)],
                context: frozen.context.clone(),
                options: frozen.options.clone(),
            },
            origin: open.origin,
            key: frozen.key,
            binding: open.binding.clone(),
        })
    }

    pub(super) fn open_to_continue(
        &self,
        key: TaskKey,
        generation: GenerationId,
    ) -> Result<(OpenGeneration, DispatchKind), UpstrokeError> {
        let base = self
            .handle
            .fold
            .task(key)
            .and_then(|task| task.generations.iter().find(|held| held.id == generation))
            .map(|held| held.base_sha.clone())
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "task {} has no generation {} to continue",
                    key.index(),
                    generation.0
                ),
            })?;
        let kind = match self.dispatch_kind(key)? {
            DispatchKind::Ordinary { paths } => DispatchKind::Ordinary { paths },
            DispatchKind::Repair { root, .. } => DispatchKind::Repair {
                root,
                source: dispatched_source(&self.handle.events, key, generation)?,
            },
        };
        let open = OpenGeneration {
            key,
            generation,
            base,
            slot: task_slot(key, generation),
            source: match &kind {
                DispatchKind::Ordinary { .. } => None,
                DispatchKind::Repair { source, .. } => Some(source.clone()),
            },
        };
        Ok((open, kind))
    }

    pub(super) fn park_question(
        &self,
        key: TaskKey,
        attempts_on_rung: u32,
        kind: crate::ir::QuestionKind,
        failure: &crate::ladder::AttemptFailure,
        ids: &dyn IdSource,
    ) -> Result<FrozenQuestion, UpstrokeError> {
        let entry = self
            .handle
            .fold
            .registry()
            .and_then(|registry| registry.get(key))
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's frozen registry", key.index()),
            })?;
        let task = self
            .handle
            .fold
            .task(key)
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!("task {} is not in this run's fold", key.index()),
            })?;
        let total_attempts: u32 = task
            .generations
            .iter()
            .map(|generation| generation.attempts)
            .sum();
        let rungs_spent = (task.rung as usize).saturating_add(1).max(1);
        let _ = attempts_on_rung;
        Ok(FrozenQuestion {
            id: ids.question_id(),
            key,
            kind,
            context: crate::engine::coordinator::question_context(
                crate::engine::coordinator::ParkSubject {
                    display_id: entry.display_id.as_str(),
                    title: &entry.spec.title,
                    acceptance: &entry.spec.acceptance,
                    attempts: total_attempts,
                    rungs_spent,
                },
                kind,
                failure,
            ),
            options: crate::engine::coordinator::topology_question_options(kind),
        })
    }
}

/// `Ok` when, by what the run's probes reported, its agent can run `one_off`, which an answer to
/// question `id` chose for the task of `entry`.
fn refuse_unsupported_choice(
    id: &QuestionId,
    entry: &TaskEntry,
    one_off: &BindingOverride,
    seams: &RunSeams<'_>,
) -> Result<(), UpstrokeError> {
    let chosen = [RunBinding::chosen(entry.display_id.as_str(), one_off)];
    let Some((bound, reason)) =
        first_unsupported(&chosen, &seams.plans.reported_caps(), seams.clock)
    else {
        return Ok(());
    };
    // It claims nothing about the rest of the run: a resume is recorded by now, and other tasks
    // may be running. It asks for no other answer, since a question takes only one.
    Err(UpstrokeError::Refused {
        message: format!(
            "question {id}: the chosen binding `{}` at effort `{}` cannot be used: {reason}. The \
             answer was not recorded, and the task it is for was not started. Restore support in \
             the recorded runner and resume this run, or start a new run with supported bindings.",
            bound.binding.describe(),
            bound.effort
        ),
    })
}
