use super::*;
use crate::events::{BudgetKind, RunOutcome};
use crate::ladder::Next;
use crate::topology::events::{
    CandidateLeaseEffect, CandidatePrepared, GitRef, RunStarted4, TaskCandidateCreated,
    TopologyEvent, TopologyEventBody, TopologyLimits,
};
use crate::topology::fold::{TaskState, TopologyFold};

use super::super::settle;
use super::super::settle::tests::{
    ALEPH, BET, GIMEL, apply, dispatch, ev, finished, in_flight, inputs, label, question_for,
    record, record_failing, region, resume_event, retained_generation, settle_into, sha, started,
};

#[cfg(test)]
mod budgets;
#[cfg(test)]
mod guards;
#[cfg(test)]
mod ordering;
#[cfg(test)]
mod verification;

fn candidate_of(key: TaskKey, generation: u32) -> CandidateRef {
    CandidateRef {
        key,
        generation: GenerationId(generation),
        commit_sha: sha(&format!("commit-{}", label(key))),
        candidate_ref: GitRef(format!(
            "refs/upstroke/select/candidates/{}/{generation}",
            label(key)
        )),
    }
}

fn queue_candidate(fold: &mut TopologyFold, key: TaskKey, generation: u32) -> CandidateRef {
    in_flight(fold, key, generation);
    let candidate = candidate_of(key, generation);
    apply(
        fold,
        &ev(TopologyEventBody::CandidatePrepared {
            data: Box::new(CandidatePrepared {
                key,
                generation: GenerationId(generation),
                attempt: Box::new(record(1, Some(0.25))),
                base_sha: sha("base"),
                parent_sha: sha("base"),
                tree_sha: sha(&format!("tree-{}", label(key))),
                commit_sha: candidate.commit_sha.clone(),
                message: format!("{}: select candidate", label(key)),
                prepared_ref: GitRef(format!("refs/upstroke/select/prepared/{}", label(key))),
                candidate_ref: candidate.candidate_ref.clone(),
                actual_paths: region(key),
                lease_effect: CandidateLeaseEffect::ReplacesPredicted { paths: region(key) },
            }),
        }),
    );
    apply(
        fold,
        &ev(TopologyEventBody::TaskCandidateCreated {
            data: TaskCandidateCreated {
                candidate: candidate.clone(),
            },
        }),
    );
    candidate
}

fn all_failed() -> TopologyFold {
    let mut fold = started();
    for key in [ALEPH, BET, GIMEL] {
        in_flight(&mut fold, key, 0);
        settle_into(&mut fold, &finished(key, 0, 1, Next::Fail));
    }
    fold
}

fn started_at_width(max_parallel: u32) -> TopologyFold {
    let base = settle::tests::run_started();
    let limits = TopologyLimits {
        max_parallel,
        ..base.limits
    };
    let mut fold = TopologyFold::new(inputs());
    apply(
        &mut fold,
        &ev(TopologyEventBody::RunStarted {
            data: Box::new(RunStarted4 { limits, ..base }),
        }),
    );
    fold
}

fn no_spend() -> Spend {
    Spend::new()
}

fn review_costing(cost: Option<f64>) -> crate::events::ReviewRecord {
    crate::events::ReviewRecord {
        pass: "review".to_owned(),
        agent: "aleph-Frontier-agent".to_owned(),
        model: "aleph-Frontier-model".to_owned(),
        adapter: None,
        preflight_cli_version: None,
        effort: None,
        pool: None,
        cost_usd: cost,
        outcome: crate::events::ReviewPassOutcome::Passed,
    }
}

fn dispatch_repair(fold: &TopologyFold, key: TaskKey) -> crate::topology::events::TopologyEvent {
    use crate::topology::events::{LeaseGrant, TaskDispatched};
    let root = fold
        .registry()
        .and_then(|registry| registry.get(key))
        .and_then(|entry| entry.lineage)
        .map(|lineage| lineage.root)
        .expect("the repair descends from a lineage");
    ev(TopologyEventBody::TaskDispatched {
        data: TaskDispatched {
            key,
            generation: GenerationId(0),
            base_sha: sha("moved-head"),
            worktree_path: format!("/private/workspaces/tasks/k{}-g0", key.0),
            lease: LeaseGrant::InheritedLineage { root },
            source_candidate: Some(candidate_of(root, 0)),
        },
    })
}
