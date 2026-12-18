#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
use crate::events::EventBody;
use crate::topology::events::TopologyEventBody;

#[cfg(test)]
mod estimation;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod gathering;
#[cfg(test)]
mod machine_scope;
#[cfg(test)]
mod report_settings;
#[cfg(test)]
mod signals;
#[cfg(test)]
mod usage_keys;

pub(crate) use self::fixtures::{
    Schema4Run, legacy_run_with_a_line_that_is_not_json, schema_4_run_limited_then_drawing,
    schema_4_run_signalling,
};

pub(super) fn pool(name: &str) -> Pool {
    Pool::discovered(
        name,
        PoolKind::SubscriptionWindow,
        "claude-code",
        vec![Source::Signals, Source::SelfMetered],
    )
}

pub(super) fn api_pool(allowance: f64) -> Pool {
    let mut pool = pool("api");
    pool.kind = PoolKind::ApiKey;
    pool.monthly_allowance = Allowance::Units(allowance);
    pool.usage = Some(UsageSource {
        provider: UsageProvider::AnthropicCost,
        token_env: Some("KEY".to_owned()),
        account: None,
    });
    pool
}

pub(super) const FIVE_HOUR_LIMIT: &str = "You've hit your 5-hour limit · resets 5:30am (UTC)";
pub(super) const FABLE_LIMIT: &str = "You've hit your Fable limit · resets Nov 14, 9am (UTC)";
pub(super) const NOV_11_2026_AT_3AM: u64 = 1_794_355_200 + 3 * 3_600;

pub(super) fn settled(
    pool: Option<&str>,
    reviews: Vec<crate::events::ReviewRecord>,
) -> AttemptRecord {
    AttemptRecord {
        attempt: 1,
        tier: "small".to_owned(),
        model: "m".to_owned(),
        pool: pool.map(str::to_owned),
        resumed: false,
        duration: Duration::ZERO,
        cost_usd: None,
        reviews,
        session_id: None,
        usage: None,
        failure: None,
    }
}

pub(super) fn review_on(agent: &str, pool: Option<&str>) -> crate::events::ReviewRecord {
    crate::events::ReviewRecord {
        pass: "review".to_owned(),
        agent: agent.to_owned(),
        model: "m".to_owned(),
        adapter: None,
        preflight_cli_version: None,
        effort: None,
        pool: pool.map(str::to_owned),
        cost_usd: None,
        outcome: ReviewPassOutcome::Unavailable,
    }
}

pub(super) fn rate_limited(reason: &str) -> AttemptFailure {
    AttemptFailure::new(FailureKind::RateLimited, reason)
}

pub(super) const STAMPED_AT: &str = "2026-11-11T03:00:00Z";

pub(super) fn topology(body: TopologyEventBody) -> TopologyEvent {
    TopologyEvent {
        ts: STAMPED_AT.to_owned(),
        body,
    }
}

pub(super) fn stamped(ts: &str, event: TopologyEvent) -> TopologyEvent {
    TopologyEvent {
        ts: ts.to_owned(),
        ..event
    }
}

pub(super) fn signalled(pool: &str, reset_at: Option<&str>) -> TopologyEvent {
    topology(TopologyEventBody::PoolExhausted {
        data: PoolExhausted {
            pool: pool.to_owned(),
            agent: crate::agent::claude::ADAPTER_ID.to_owned(),
            reset_at: reset_at.map(str::to_owned),
            detail: FIVE_HOUR_LIMIT.to_owned(),
        },
    })
}

pub(super) fn failed(
    record: AttemptRecord,
    kind: FailureKind,
    origin: FailureOrigin,
) -> AttemptRecord {
    AttemptRecord {
        failure: Some(crate::events::FailureRecord {
            kind,
            origin,
            reason: FIVE_HOUR_LIMIT.to_owned(),
            detail: None,
        }),
        ..record
    }
}

pub(super) fn finished(record: AttemptRecord) -> TopologyEvent {
    use crate::topology::events::{
        AttemptFinished4, AttemptNumber, AttemptSettlement, GenerationId, LeaseDisposition,
        SettlementTransition,
    };
    topology(TopologyEventBody::AttemptFinished {
        data: Box::new(AttemptFinished4 {
            key: crate::topology::registry::TaskKey(0),
            generation: GenerationId(0),
            attempt: AttemptNumber(record.attempt),
            record: Box::new(record),
            settlement: AttemptSettlement::Closed {
                transition: SettlementTransition::Deferred {
                    defers: 1,
                    reason: FIVE_HOUR_LIMIT.to_owned(),
                },
                lease: LeaseDisposition::PredictedReleased,
            },
        }),
    })
}

pub(super) fn prepared(record: AttemptRecord) -> TopologyEvent {
    use crate::topology::events::{
        CandidateLeaseEffect, CandidatePrepared, CommitSha, GenerationId, GitRef,
    };
    use crate::topology::paths::PathSet;
    let sha = |digit: &str| CommitSha(digit.repeat(40));
    topology(TopologyEventBody::CandidatePrepared {
        data: Box::new(CandidatePrepared {
            key: crate::topology::registry::TaskKey(1),
            generation: GenerationId(0),
            attempt: Box::new(record),
            base_sha: sha("a"),
            parent_sha: sha("a"),
            tree_sha: sha("b"),
            commit_sha: sha("c"),
            message: "upstroke: beta attempt 1".to_owned(),
            prepared_ref: GitRef("refs/upstroke/prepared/beta".to_owned()),
            candidate_ref: GitRef("refs/upstroke/candidates/beta".to_owned()),
            actual_paths: PathSet::RepoWide,
            lease_effect: CandidateLeaseEffect::ReplacesPredicted {
                paths: PathSet::RepoWide,
            },
        }),
    })
}

pub(super) fn started(
    key: crate::topology::registry::TaskKey,
    pool: Option<&str>,
) -> TopologyEvent {
    use crate::topology::events::{AttemptNumber, AttemptStarted4, GenerationId, RungBinding};
    topology(TopologyEventBody::AttemptStarted {
        data: AttemptStarted4 {
            key,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            rung: 0,
            binding: RungBinding {
                tier: crate::ir::Tier::Mid,
                agent: crate::agent::claude::ADAPTER_ID.to_owned(),
                model: "m".to_owned(),
                pinned: false,
                effort: crate::ir::Effort::High,
            },
            pool: pool.map(str::to_owned),
            resume_session: None,
            materialization_observed: None,
        },
    })
}

pub(super) fn interrupted(key: crate::topology::registry::TaskKey) -> TopologyEvent {
    use crate::topology::events::{
        AttemptInterrupted4, AttemptNumber, GenerationId, LeaseDisposition,
    };
    topology(TopologyEventBody::AttemptInterrupted {
        data: AttemptInterrupted4 {
            key,
            generation: GenerationId(0),
            attempt: AttemptNumber(1),
            lease: LeaseDisposition::PredictedReleased,
            detail: "the process ended before the attempt settled".to_owned(),
        },
    })
}

pub(super) fn exhausted(pools: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
    pools
        .iter()
        .map(|(pool, reset_at)| ((*pool).to_owned(), reset_at.map(str::to_owned)))
        .collect()
}

pub(super) const FIVE_THIRTY: &str = "2026-11-11T05:30:00Z";
pub(super) const NOV_14_AT_9AM: &str = "2026-11-14T09:00:00Z";

pub(super) const ALPHA: crate::topology::registry::TaskKey = crate::topology::registry::TaskKey(0);
pub(super) const BETA: crate::topology::registry::TaskKey = crate::topology::registry::TaskKey(1);
pub(super) const SCHEMA_4_RUN: &str = "01CAPACITYSCHEMA4000000001";
pub(super) const LEGACY_RUN: &str = "01CAPACITYLEGACY0000000001";
pub(super) const NOT_AN_EVENT: &[u8] = b"this committed line is not JSON\n";

pub(super) fn priced(record: AttemptRecord, cost_usd: f64) -> AttemptRecord {
    AttemptRecord {
        cost_usd: Some(cost_usd),
        ..record
    }
}

pub(super) fn priced_review(
    pass: &str,
    pool: &str,
    cost_usd: f64,
    outcome: ReviewPassOutcome,
) -> crate::events::ReviewRecord {
    crate::events::ReviewRecord {
        pass: pass.to_owned(),
        cost_usd: Some(cost_usd),
        outcome,
        ..review_on("copilot", Some(pool))
    }
}

pub(super) fn claude_max_pools_file(repo: &std::path::Path) -> std::path::PathBuf {
    let pools = repo.join("pools.toml");
    crate::workspace_manager::fixture::write_file(
        &pools,
        b"[pools.claude-max]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n\
          window = \"5h\"\nsources = [\"signals\", \"self\"]\n",
    );
    pools
}

pub(super) struct NoAdapters;

impl crate::agent::AdapterSource for NoAdapters {
    fn get(&self, _id: &str) -> Option<&dyn crate::agent::AgentAdapter> {
        None
    }
}

pub(super) const FIXTURE_NOW: u64 = 1_794_369_600;

pub(super) fn capacity_report(repo: &std::path::Path) -> CapacityReport {
    report(
        &CapacityOptions {
            config_path: None,
            pools_path: Some(claude_max_pools_file(repo)),
            repo_root: repo.to_path_buf(),
            scope: None,
            now_unix: Some(FIXTURE_NOW),
        },
        &NoAdapters,
    )
    .expect("the capacity report")
}

pub(super) fn folded(repo: &std::path::Path) -> (Gathered, Vec<String>) {
    let mut warnings = Vec::new();
    let gathered = machine::gather(
        &machine::GatherOptions {
            scope: Scope::Repo,
            repo_root: repo,
            machine_dir: None,
            pools: &[],
            now_unix: FIXTURE_NOW,
        },
        &mut warnings,
    );
    (gathered, warnings)
}
