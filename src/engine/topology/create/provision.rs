use std::path::Path;

use crate::agent::antigravity;
use crate::error::UpstrokeError;
use crate::events::log::EventLog;
use crate::events::{ChainSummary, GateSummary};
use crate::rundir::{
    CreatingMarker, MARKER_STAGED, OWNER_RECORD_STAGED, OwnerRecord, RunLock, RunPaths,
    create_private_dir, create_private_skeleton, create_public_dir, publish_marker,
    publish_owner_record, stage_marker, stage_owner_record, write_plan,
};
use crate::topology::effects::EventSite;
use crate::topology::events::RunnerKind;
use crate::workspace_manager::FreshRootFailure;

use super::super::identity::PreflightIdentities;
use super::super::prelock::PreLockChecked;
use super::super::seams::TopologyHooks;
use super::steps::{
    ExecutionRootCreated, LogOpened, MarkerPublished, OwnerRecordPublished, PrivateDirCreated,
    ProbesCertified, PublicDirCreated, RunLockHeld,
};
use super::{Aborted, Prefix, Request, RootClaim, UnpublishedRoot};

/// P0 — `RunDir.CreatePublicDir`. The directory is **bare**: T-RUNSTART's own
/// word, and the census's reclaim of a bare directory depends on it.
pub(super) fn p0_create_public_dir(
    checked: PreLockChecked,
    request: &Request<'_>,
    hooks: &mut dyn TopologyHooks,
) -> Result<PublicDirCreated, Box<Aborted>> {
    let paths = RunPaths::from_parts(
        crate::rundir::public_dir(request.repo_root, checked.run_id()),
        checked.private_dir(),
    );
    let created = create_public_dir(&paths.public, hooks.rundir());
    let p0 = PublicDirCreated::new(checked, paths, request.repo_key.clone());
    match created {
        Ok(()) => Ok(p0),
        Err(error) => Err(p0.abort(Prefix::Nothing, error)),
    }
}

/// P1 — `RunDir.StageMarker` then `RunDir.PublishMarker`: write `.creating.tmp`,
/// fsync, rename, fsync the directory.
pub(super) fn p1_publish_marker(
    p0: PublicDirCreated,
    hooks: &mut dyn TopologyHooks,
) -> Result<MarkerPublished, Box<Aborted>> {
    let facts = p0.facts();
    let public = facts.paths().public.clone();
    let marker = CreatingMarker {
        run_id: facts.checked().run_id().to_owned(),
        repo_key: facts.repo_key().as_str().to_owned(),
        private_dir: facts.checked().private_dir().to_string_lossy().into_owned(),
        incarnation: facts.checked().incarnation().0.clone(),
        pid: facts.checked().pid(),
        runner_policy_sha256: facts.checked().runner_policy_sha256().to_owned(),
    };
    if let Err(error) = stage_marker(&public, &marker, hooks.rundir()) {
        let reached = if staged(&public.join(MARKER_STAGED)) {
            Prefix::P1Staged
        } else {
            Prefix::P0
        };
        return Err(p0.abort(reached, error));
    }
    if let Err(error) = publish_marker(&public, hooks.rundir()) {
        return Err(p0.abort(Prefix::P1Staged, error));
    }
    Ok(MarkerPublished::new(p0))
}

/// P2 — `Lock.AcquireRun` (R17) on `<public>/run.lock` (R21).
pub(super) fn p2_acquire_run_lock(
    p1: MarkerPublished,
    hooks: &mut dyn TopologyHooks,
) -> Result<RunLockHeld, Box<Aborted>> {
    let public = p1.facts().paths().public.clone();
    match RunLock::acquire_hooked(&public, hooks.rundir()) {
        Ok(lock) => Ok(RunLockHeld::new(p1, lock)),
        Err(error) => Err(p1.abort(Prefix::P1, error)),
    }
}

/// P3a — `RunDir.CreatePrivateDir` at the **recorded** locator.
pub(super) fn p3a_create_private_dir(
    p2: RunLockHeld,
    hooks: &mut dyn TopologyHooks,
) -> Result<PrivateDirCreated, Box<Aborted>> {
    let private = p2.facts().paths().private.clone();
    if let Err(error) = create_private_dir(&private, hooks.rundir()) {
        return Err(p2.abort(Prefix::P2, error));
    }
    Ok(PrivateDirCreated::new(p2))
}

/// P3b — the reciprocal owner record, **before any other private content**, then
/// the private skeleton.
pub(super) fn p3b_publish_owner_record(
    p3a: PrivateDirCreated,
    hooks: &mut dyn TopologyHooks,
) -> Result<OwnerRecordPublished, Box<Aborted>> {
    let facts = p3a.facts();
    let public = facts.paths().public.clone();
    let private = facts.paths().private.clone();
    let owner = OwnerRecord {
        run_id: facts.checked().run_id().to_owned(),
        repo_key: facts.repo_key().as_str().to_owned(),
        // The proof compares this against `canonicalize(<public>)`, so it is
        // taken the same way rather than assembled from the repo root.
        public_dir: canonical_string(&public),
        incarnation: facts.checked().incarnation().0.clone(),
        // The full policy, not its digest: the marker carries the digest and the
        // proof compares the two.
        runner: facts.checked().runner_policy().clone(),
    };
    if let Err(error) = stage_owner_record(&private, &owner, hooks.rundir()) {
        let reached = if staged(&private.join(OWNER_RECORD_STAGED)) {
            Prefix::P3aStaged
        } else {
            Prefix::P3a
        };
        return Err(p3a.abort(reached, error));
    }
    if let Err(error) = publish_owner_record(&private, hooks.rundir()) {
        return Err(p3a.abort(Prefix::P3aStaged, error));
    }
    if let Err(error) = create_private_skeleton(&private, hooks.rundir()) {
        return Err(p3a.abort(Prefix::P3b, error));
    }
    Ok(OwnerRecordPublished::new(p3a, owner))
}

/// P3c — `Worktree.CreateExecutionRoot`, under the marker that locates this run
/// and the owner record that authenticates it.
///
/// The root is **claimed**, not checked and then made: the create site makes
/// it with one exclusive create of the leaf, so a root that appeared at the
/// path since the admission before P0 ([`admit_execution_root`]) — empty
/// scaffolding included — is refused rather than adopted, and nothing at it is
/// touched ([`RootClaim::NotOurs`]). A claim that succeeded is carried into
/// every later abort, the create site's own later failures (a scaffolding
/// directory, the barrier, the after-phase hook) included, so cleanup settles
/// exactly the root this creator made ([`RootClaim::Owned`]).
///
/// The case policy is observed at the root just made, never at an ancestor:
/// the witness carries it to P5b, which stamps it into the record.
///
/// A run that could give an Antigravity worker a task is refused here where
/// that worker could not edit ([`refuse_antigravity_workers`]): the root shows
/// it, and no agent has started yet.
pub(super) fn p3c_create_execution_root(
    p3b: OwnerRecordPublished,
    request: &Request<'_>,
    hooks: &mut dyn TopologyHooks,
    warnings: &mut Vec<String>,
) -> Result<ExecutionRootCreated, Box<Aborted>> {
    match request.root.create(hooks.effects()) {
        Ok(()) => {}
        Err(FreshRootFailure::Unclaimed(error)) => {
            return Err(p3b.abort(Prefix::P3b, RootClaim::NotOurs, error));
        }
        Err(FreshRootFailure::Claimed(error)) => {
            return Err(p3b.abort(Prefix::P3b, RootClaim::Owned, error));
        }
    }
    let case_fold = request.root.case_fold(warnings);
    let p3c = ExecutionRootCreated::new(p3b, case_fold);
    let on_the_host = p3c.owner().runner.kind == RunnerKind::Host;
    match refuse_antigravity_workers(
        &request.record.chains,
        &request.record.gate_cmds,
        case_fold || cfg!(windows),
        request.root.path(),
        on_the_host,
    ) {
        Ok(()) => Ok(p3c),
        Err(error) => Err(p3c.abort(Prefix::P3c, error)),
    }
}

/// Refuses a run whose `chains` could give an Antigravity worker a task, where
/// that worker could not edit: where `spellings` says that another spelling may
/// name a folder its settings close, where `on_the_host` they close the folder
/// `checkouts`, which holds every checkout of the run, or where no rule can
/// name a path they must name or allow one of the `gates`, in a container too.
///
/// The adapter refuses the first kind of attempt too, but other agents may have
/// been paid by then.
pub(super) fn refuse_antigravity_workers(
    chains: &[ChainSummary],
    gates: &[GateSummary],
    spellings: bool,
    checkouts: &Path,
    on_the_host: bool,
) -> Result<(), UpstrokeError> {
    let worker = chains.iter().find_map(|chain| {
        let mut bindings = chain.bindings.iter().flatten();
        let worker = bindings.find(|binding| binding.agent == antigravity::ADAPTER_ID)?;
        Some((&chain.task, worker.tier))
    });
    let why = if spellings {
        Some(antigravity::OTHER_SPELLINGS.to_owned())
    } else {
        let mut gates = gates.iter();
        antigravity::closed_to_workers(checkouts, on_the_host)
            .or_else(|| gates.find_map(|gate| antigravity::gate_rule(&gate.cmd).err()))
    };
    match (worker, why) {
        (Some((task, tier)), Some(why)) => Err(UpstrokeError::Refused {
            message: format!("task `{task}` cannot run at tier `{tier}`: {why}"),
        }),
        _ => Ok(()),
    }
}

/// `Ok` when nothing is at the execution root's path, read with
/// `symlink_metadata` and never followed: the admission before P0, so a path
/// already occupied when this invocation begins never gets a husk that could
/// lead a census to it. It decides nothing about ownership; P3c's exclusive
/// claim does.
pub(super) fn admit_execution_root<R: UnpublishedRoot + ?Sized>(
    root: &R,
) -> Result<(), UpstrokeError> {
    let path = root.path();
    match std::fs::symlink_metadata(path) {
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(UpstrokeError::Refused {
            message: format!(
                "the execution root {} already exists, and a fresh run creates its own: nothing \
                 there was made by this run, so nothing there is touched",
                path.display()
            ),
        }),
        Err(source) => Err(UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Whether a probe executed through the pair creation granted it.
///
/// INV-23 requires each probe to be "a registered invocation **through the
/// run's Runner**", and the only thing this module can observe about a probe is
/// what reached the grant. An unmoved count means the probe ran somewhere else
/// or ran nothing; both are the same refusal, because both leave the run
/// uncertified and its closing balance vacuous.
fn used_the_grant(before: usize, after: usize, what: &str) -> Result<(), UpstrokeError> {
    if after > before {
        return Ok(());
    }
    Err(UpstrokeError::Refused {
        message: format!(
            "pre-flight: {what} returned success and registered nothing into the invocation \
             ledger and slot pair this run granted it. INV-23 requires each probe to be a \
             registered invocation through the run's Runner, so a probe that executed \
             elsewhere — or not at all — certifies nothing about the boundary this run will \
             spawn into"
        ),
    })
}

/// P4 — the `RunnerPreflight`: **the shell probe, then one probe per recorded
/// agent**, each a registered invocation.
///
/// The order is INV-23's and is not incidental: the shell is what every gate and
/// every agent process is executed *through*, so a machine whose shell does not
/// run `exit 0` cannot certify anything about a CLI, and asking anyway would
/// spend a slot and a container to learn nothing.
pub(super) fn p4_run_preflight(
    p3c: ExecutionRootCreated,
    request: &mut Request<'_>,
    hooks: &mut dyn TopologyHooks,
) -> Result<ProbesCertified, Box<Aborted>> {
    let _ = hooks;
    let _cleanup_scope = p3c.cleanup_scope();
    let expected = p3c.facts().checked().runner_policy_sha256().to_owned();

    if request.probes.policy_digest() != expected {
        let recorded = crate::runner::policy::runner_policy_sha256(&p3c.owner().runner);
        return Err(p3c.abort(
            Prefix::P3c,
            UpstrokeError::Refused {
                message: format!(
                    "the pre-flight probes execute under `{}`, and this run's recorded \
                     `RunnerPolicy` digests to `{expected}` (the owner record's own runner \
                     digests to `{recorded}`). INV-23 records the policy in the marker (P1) and \
                     in the owner record (P3b) before the first probe, and every container intent \
                     carries that digest — a probe under another boundary would own containers \
                     the owner record does not describe",
                    request.probes.policy_digest()
                ),
            },
        ));
    }

    // The shell probe: non-slotted, and the identity says so rather than a
    // comment — `is_slotted` is a total function of the id and answers `false`
    // for `ProbeTarget::Shell`.
    let shell_id = match PreflightIdentities::shell(0) {
        Ok(id) => id,
        Err(error) => return Err(p3c.abort(Prefix::P3c, error)),
    };
    // Same boundary as the agent probes below: the shell probe's own request
    // registers itself through `Registering`, so there is nothing to settle
    // here. The identity is still built here because the *ordinal* is this
    // module's — `recovery_order` (c) puts the shell probe first.
    // **The capability is built here, from the pair this module owns, and its
    // use is checked.** A probe is handed the boundary rather than its
    // ingredients — but handing it in cannot make an implementation call it, so
    // the grant is measured across the call. A probe that returns `Ok` without
    // registering anything into the pair executed somewhere this run does not
    // account, and a pre-flight that certifies it publishes a run whose closing
    // balance is clean because nothing ever used the pair it reads.
    //
    // The shell's boundary carries no slots: INV-23's non-slotted probe is this
    // one.
    let shell_through = request.pair.shell_probe(request.runner);
    let before = request.pair.accounted();
    if let Err(error) = request.probes.shell(shell_id.clone(), &shell_through) {
        return Err(p3c.abort(Prefix::P3c, error));
    }
    if let Err(error) = used_the_grant(before, request.pair.accounted(), "the shell probe") {
        return Err(p3c.abort(Prefix::P3c, error));
    }

    // **No outer registration around the adapter call.** This wrapped one
    // `probe(agent, 0)` identity, with one slot pair, around the *whole* of
    // `probes.agent(...)` — and an adapter runs a process per request. A current
    // Codex probe runs ten: version, two help probes, six strict-config probes
    // and the model catalog. Only ordinal 0 reached the ledger, so a failure at
    // ordinal 1 was recorded as **ordinal 0 cancelled**: the ledger named the
    // process that succeeded and held no record of the one that failed. The
    // `bf927f3` review's third P1.
    //
    // Registration now happens where the process is built, in
    // `preflight::Registering`, which `RunnerProbes` wraps its runner in — the
    // same boundary resume has used since it was written, and whose own doc says
    // "one place, so that 'each a registered invocation' is true of a process an
    // adapter built as much as of one this module built". This module was the
    // other place.
    // One capability per agent, and one grant check per agent: a single check
    // over the whole loop would be satisfied by the first agent that ran and
    // would certify every substituted probe behind it.
    let mut probed = Vec::with_capacity(request.agents.len());
    for agent in request.agents {
        let agent_through = request.pair.agent_probe(request.runner);
        let before = request.pair.accounted();
        if let Err(error) = request.probes.agent(agent, &agent_through) {
            return Err(p3c.abort(Prefix::P3c, error));
        }
        if let Err(error) = used_the_grant(
            before,
            request.pair.accounted(),
            &format!("the probe of agent `{agent}`"),
        ) {
            return Err(p3c.abort(Prefix::P3c, error));
        }
        probed.push(agent.clone());
    }
    Ok(ProbesCertified::new(p3c, probed))
}

/// P5 — `RunDir.WritePlan`, then `Event.OpenLog` (create, fsync the directory).
///
/// The log is left with **no committed first line**, which is the whole of what
/// makes P5 a distinguishable prefix: `rundir::classify_run_dir` reads exactly
/// that and calls the directory a Husk.
pub(super) fn p5_write_plan_and_open_log(
    p4: ProbesCertified,
    request: &Request<'_>,
    hooks: &mut dyn TopologyHooks,
    warnings: &mut Vec<String>,
) -> Result<LogOpened, Box<Aborted>> {
    let public = p4.facts().paths().public.clone();
    if let Err(error) = write_plan(&public, request.normalized_plan, hooks.rundir()) {
        return Err(p4.abort(Prefix::P4, error));
    }
    let events = p4.facts().paths().events();
    match EventLog::open_hooked(EventSite::OpenLog, &events, warnings, hooks.events()) {
        Ok(log) => Ok(LogOpened::new(p4, log)),
        Err(error) => Err(p4.abort(Prefix::P4, error)),
    }
}

/// Whether a staging file is on disk — the one label a `RunDir.Stage*` error
/// cannot decide on its own.
///
/// `stage_json` creates the `.tmp`, writes it, and *then* fsyncs it, so a
/// staging error is the second error in this sequence — `PublishCommitRecord`'s
/// is the first — whose residue is not a function of its value: nothing when the
/// create failed, a staging file when the sync did. The prefix is the coordinate
/// the operator is given and it is the census's own vocabulary (`P1Staged` is
/// reclaimable, `P3aStaged` is retained and **not** content-free), so it is
/// stat-ed rather than assumed. Read-only, and it deletes nothing: it decides a
/// name, not a disposition.
///
/// `symlink_metadata`, so a staging file that is a dangling symlink still reads
/// as residue — `startup::stale_marker_present` reads the marker the same way. A
/// stat that cannot answer reads as absent, which is what the census's own
/// `read_dir` of that directory would report for the same path.
fn staged(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// A path as the records spell it: canonical when the filesystem can say, and
/// the path itself when it cannot.
///
/// The fallback matters and is deliberate: the proof compares the record against
/// `canonicalize(<public>)` with the same fallback, so a filesystem that will
/// not canonicalize produces two equal non-canonical strings rather than one
/// canonical and one not.
pub(super) fn canonical_string(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}
