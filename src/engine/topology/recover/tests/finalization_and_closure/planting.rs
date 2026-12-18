#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum AlphaEnd {
    Queued,
    Published,
    Parked,
}

#[derive(Debug, Clone, Copy, Default)]
pub(in super::super) struct FinishedResidue {
    pub(in super::super) snapshot: bool,
    pub(in super::super) staging: bool,
    pub(in super::super) prepared_pin: bool,
}

pub(in super::super) struct FinishedPlanting {
    pub(in super::super) fixture: Fixture,
    pub(in super::super) candidate: crate::topology::events::CandidateRef,
    pub(in super::super) prepared_pin: GitRef,
    pub(super) surplus_candidate_pin: bool,
    pub(in super::super) beta_slot: crate::workspace_manager::Slot,
    pub(in super::super) beta_worktree: PathBuf,
    pub(in super::super) snapshot: Option<PathBuf>,
    pub(in super::super) staging: Option<PathBuf>,
    pub(super) proposal_pin: Option<GitRef>,
    pub(in super::super) answer_files: PlantedAnswerFiles,
    pub(super) orphan: String,
    pub(super) released: Vec<String>,
    pub(super) store: Vec<String>,
    pub(super) report_leftover: PathBuf,
}

pub(in super::super) struct PlantedAnswerFiles {
    pub(in super::super) published: PathBuf,
    pub(in super::super) published_bytes: Vec<u8>,
    pub(in super::super) partial: PathBuf,
    pub(in super::super) partial_bytes: Vec<u8>,
}

impl PlantedAnswerFiles {
    pub(in super::super) fn plant(fixture: &Fixture) -> Self {
        let answers = fixture.public().join("answers");
        mkdir(&answers);
        let id = crate::ir::QuestionId(PARKED_QUESTION.to_owned());
        publish_answer_file(&answers, &id, "go ahead");
        let published = crate::interaction::answer_path(&answers, &id);
        let partial = answers.join(format!(
            "q-another.json.{}-{}.partial",
            std::process::id(),
            crate::ulid::ulid()
        ));
        crate::workspace_manager::fixture::write_file(
            &partial,
            b"{\"answer\":\"answered\",\"text\":\"half",
        );
        Self {
            published_bytes: std::fs::read(&published).expect("published"),
            partial_bytes: std::fs::read(&partial).expect("partial"),
            published,
            partial,
        }
    }

    #[track_caller]
    pub(in super::super) fn assert_untouched(&self, tag: &str) {
        assert_eq!(
            std::fs::read(&self.published).expect("still published"),
            self.published_bytes,
            "{tag}: the published answer is byte-identical"
        );
        assert_eq!(
            std::fs::read(&self.partial).expect("still staged"),
            self.partial_bytes,
            "{tag}: the writer-owned residue is byte-identical"
        );
    }
}

pub(in super::super) const PARKED_QUESTION: &str = "q-alpha-parked";

pub(in super::super) fn plant_finished_run(tag: &str, outcome: RunOutcome) -> FinishedPlanting {
    let alpha = match outcome {
        RunOutcome::Complete => AlphaEnd::Published,
        RunOutcome::Halted | RunOutcome::Parked | RunOutcome::BudgetExceeded => AlphaEnd::Queued,
    };
    plant_finished_run_with(tag, outcome, alpha, FinishedResidue::default())
}

pub(in super::super) fn plant_finished_run_with(
    tag: &str,
    outcome: RunOutcome,
    alpha: AlphaEnd,
    residue: FinishedResidue,
) -> FinishedPlanting {
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::two_tasks(tag);
    let names = crate::engine::topology::candidate::CandidateNames::of(RUN_ID, ALPHA, GEN);
    let (candidate, head) = match alpha {
        AlphaEnd::Queued => {
            let planted = plant_queued_candidate(&fixture);
            prune_the_planted_candidate_pins(&fixture, &[ALPHA], tag);
            (planted.candidate, fixture.base_sha.clone())
        }
        AlphaEnd::Published => {
            let planted = publish_alpha(&fixture);
            prune_the_planted_candidate_pins(&fixture, &[ALPHA], tag);
            (planted.candidate, planted.commit)
        }
        AlphaEnd::Parked => {
            git(
                &fixture.repo_root,
                &[
                    "update-ref",
                    fixture.started.integration_ref.as_str(),
                    fixture.base_sha.as_str(),
                ],
            );
            append_events(
                &fixture,
                &[
                    dispatched_at(&fixture.base_sha),
                    attempt_started_in(&fixture, 1),
                    parked_settlement(1, PARKED_QUESTION),
                ],
            );
            (
                crate::topology::events::CandidateRef {
                    key: ALPHA,
                    generation: GEN,
                    commit_sha: fixture.base_sha.clone(),
                    candidate_ref: names.candidate_ref.clone(),
                },
                fixture.base_sha.clone(),
            )
        }
    };
    let halts_run = outcome == RunOutcome::Halted;
    append_events(
        &fixture,
        &[
            for_task(BETA, "beta", dispatched_at(&head)),
            for_task(BETA, "beta", attempt_started_in(&fixture, 1)),
            for_task(
                BETA,
                "beta",
                attempt_finished(
                    1,
                    AttemptSettlement::Closed {
                        transition: SettlementTransition::Failed {
                            halts_run,
                            reason: if halts_run {
                                "the ladder ran out".to_owned()
                            } else {
                                "the ladder ran out and the policy does not halt".to_owned()
                            },
                        },
                        lease: LeaseDisposition::PredictedReleased,
                    },
                ),
            ),
            run_finished(outcome, halts_run.then_some(BETA)),
        ],
    );
    let manager = fixture.manager();
    manager
        .create_execution_root(&mut crate::workspace_manager::NoHooks)
        .expect("the execution root the run left behind");
    let beta_worktree = plant_task_worktree(&fixture, BETA, head.as_str());
    let beta_slot = crate::engine::topology::dispatch::task_slot(BETA, GEN);
    let snapshot = residue
        .snapshot
        .then(|| plant_snapshot(&fixture, 7, fixture.base_sha.as_str()));
    let staging = residue
        .staging
        .then(|| plant_staging_worktree(&fixture, 7, fixture.base_sha.as_str()));
    let proposal_pin = residue.prepared_pin.then(|| {
        let pin = crate::engine::topology::integrate::prepared_pin_ref(
            RUN_ID,
            crate::topology::events::SequenceId(7),
        );
        git(
            &fixture.repo_root,
            &["update-ref", pin.as_str(), fixture.base_sha.as_str()],
        );
        pin
    });
    let answer_files = PlantedAnswerFiles::plant(&fixture);
    let orphan = plant_unreachable_object(&fixture, tag);
    let released = referenced_objects(&fixture);
    let store = store_objects(&fixture.repo_root);
    let report_leftover = plant_report_leftover(&fixture);
    FinishedPlanting {
        fixture,
        candidate,
        prepared_pin: names.prepared_ref,
        surplus_candidate_pin: false,
        beta_slot,
        beta_worktree,
        snapshot,
        staging,
        proposal_pin,
        answer_files,
        orphan,
        released,
        store,
        report_leftover,
    }
}

pub(in super::super) fn with_a_candidate_pin_no_crash_leaves(
    planted: FinishedPlanting,
) -> FinishedPlanting {
    assert_eq!(
        ref_target(&planted.fixture, planted.prepared_pin.as_str()),
        None,
        "the finished plant completed the candidate's promotion: no candidate-prepared pin stands"
    );
    crate::workspace_manager::fixture::git(
        &planted.fixture.repo_root,
        &[
            "update-ref",
            planted.prepared_pin.as_str(),
            planted.candidate.commit_sha.as_str(),
        ],
    );
    FinishedPlanting {
        surplus_candidate_pin: true,
        ..planted
    }
}

pub(in super::super) fn candidate_pins_on_disk(fixture: &Fixture) -> Vec<String> {
    upstroke_refs_on_disk(fixture)
        .into_iter()
        .filter(|line| line.contains("/candidate-prepared/"))
        .collect()
}

pub(in super::super) fn report_of(
    fixture: &Fixture,
) -> crate::engine::topology::report::TopologyReport {
    let bytes = std::fs::read(fixture.public().join("report.json")).expect("report.json exists");
    serde_json::from_slice(&bytes).expect("report.json parses as the schema-4 report")
}

pub(in super::super) fn publish_alpha(fixture: &Fixture) -> PlantedTransaction {
    use crate::workspace_manager::fixture::git;
    let planted = plant_queued_candidate(fixture);
    append_events(
        fixture,
        &[
            fast_prepared(fixture, &planted),
            TopologyEventBody::TaskMerged {
                data: crate::topology::events::TaskMerged {
                    sequence: crate::topology::events::SequenceId(0),
                    merged_sha: planted.commit.clone(),
                    satisfies: vec![ALPHA],
                    lease_release: crate::topology::events::MergeLeaseRelease::Candidate {
                        key: ALPHA,
                        generation: GEN,
                    },
                },
            },
        ],
    );
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            planted.commit.as_str(),
        ],
    );
    planted
}

pub(in super::super) fn outcome_short(outcome: &RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Complete => "complete",
        RunOutcome::Halted => "halted",
        RunOutcome::Parked => "parked",
        RunOutcome::BudgetExceeded => "budget",
    }
}

impl FinishedPlanting {
    pub(in super::super) fn candidates_ref_display(&self) -> &str {
        self.candidate.candidate_ref.as_str()
    }
}

pub(in super::super) fn publish_answer_file(
    answers: &Path,
    id: &crate::ir::QuestionId,
    text: &str,
) {
    let component = crate::util::filename_component(id.as_str());
    let staged = crate::rundir::stage_answer(
        answers,
        &component,
        &crate::ir::Answer::Answered {
            text: text.to_owned(),
        },
        &mut NoHooks,
    )
    .expect("the answer is staged");
    assert_eq!(
        crate::rundir::publish_answer(staged, &mut NoHooks).expect("the answer is published"),
        crate::interaction::AnswerPublication::Published
    );
}
