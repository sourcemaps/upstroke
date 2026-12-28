//! Concurrent schema-4 topology coordinator.
//!
//! ### Budget overshoot
//!
//! `select` checks the ceiling against settled spend only. When a settlement
//! crosses the ceiling, live pipelines are drained rather than killed, so each
//! finishes the rest of its body (worker, gates, review passes and their
//! re-asks). A run can therefore overrun its ceiling by the remaining spend of
//! every pipeline admitted before the stop — not a count of invocations.

mod gate;
mod lifecycle;
mod messages;
mod protocol;
mod runtime;
mod spawn;

use std::collections::{BTreeMap, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;

use tokio::sync::mpsc;

use crate::error::UpstrokeError;
use crate::events::ReviewRecord;
use crate::runner::{Cancellation, InvocationId};
use crate::topology::events::{AttemptCharged, CandidateRef, SequenceId};
use crate::topology::registry::TaskKey;

use super::attempt::{AttemptJob, JudgeError, Judged, Judgement, Work, attempt_body};
use super::closure;
use super::identity::{Admission, InvocationEnd, SequenceIdentities, SlotPair};
use super::integrate::{self, Verified, VerifyRequest};
use super::preflight::Carried;
use super::run::{
    Charged, DrivenJournal, Driver, Operator, Progress, Retrying, RunSeams, SpendAccount,
    TopologyRun, VerificationJob, verification_body, verified,
};
use super::seams::TopologyHooks;
use super::select::{Admitted, Entitlements, Standing};

use self::gate::{Busy, GateMode, Interrupt, Live, Origin, SnapshotGate, VerifyEnd};
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "HooksFactory is part of PipelineSeams; preserve the engine::topology::coordinator::HooksFactory path"
    )
)]
pub use self::protocol::HooksFactory;
pub use self::protocol::{
    Identity, Injector, PipelineId, PipelineSeams, Quiescence, Quiescent, Release, Reply,
    ToCoordinator,
};
use self::runtime::{Client, Timer, cancelled, closed, panicked, stuck};

impl TopologyRun {
    pub fn run_concurrently(
        &mut self,
        seams: &RunSeams<'_>,
        pipelines: &PipelineSeams,
        hooks: &mut dyn TopologyHooks,
        observer: Option<&mut dyn Quiescence>,
    ) -> Result<Progress, UpstrokeError> {
        let _cleanup_scope = self.cleanup_scope();
        #[cfg(unix)]
        let leases = crate::rundir::active_cleanup_lease_paths();
        #[cfg(not(unix))]
        let leases = Vec::new();
        self.limit_slots(pipelines.slots)?;
        let width = Entitlements::of(self.fold()).max_parallel().max(1);
        let name = std::thread::current()
            .name()
            .unwrap_or("upstroke-coordinator")
            .to_owned();
        let (outbox, inbox) = mpsc::unbounded_channel();
        let (injector, injected) = mpsc::unbounded_channel();
        let timer = Timer::start(outbox.clone())?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .max_blocking_threads(usize::try_from(width).unwrap_or(usize::MAX))
            .thread_name(name)
            .build()
            .map_err(|error| UpstrokeError::Refused {
                message: format!(
                    "the coordinator's runtime could not be built ({error}); nothing was \
                     spawned or appended"
                ),
            })?;
        let ledger = hooks.effects().durability_ledger();
        // Asked by the signal monitor, on its thread. The registration outlives the coordinator.
        let stop = crate::agent::proc::stop::listen({
            let outbox = outbox.clone();
            move || {
                let _ = outbox.send(ToCoordinator::Shutdown);
            }
        });
        let mut coordinator = Coordinator {
            run: self,
            seams,
            hooks,
            pipelines,
            observer: match observer {
                Some(observer) => Some(observer),
                None => None,
            },
            leases,
            live: BTreeMap::new(),
            replies: BTreeMap::new(),
            gate: SnapshotGate::default(),
            next: 0,
            in_verify: None,
            arrived: None,
            abandoned: None,
            charged: None,
            interrupt: None,
            cancelled_work: closure::Cancelled::none(),
            unresolved: Vec::new(),
            buffer: Vec::new(),
            arrivals: 0,
            deferred: VecDeque::new(),
            wakes: 0,
            ledger,
            refusal: None,
            handles: Vec::new(),
            timer,
            inbox,
            outbox,
            injected,
            injector: Injector(injector),
            runtime,
        };
        let outcome = coordinator.drive(&stop);
        stop.recorded();
        coordinator.join();
        drop(coordinator);
        self.reopen();
        outcome
    }
}

// The coordinator's protocol (standards §10; the record's R-R, R-U, R-AA, R-AD).
// Owner: this struct, on the caller's thread, owns the run, its fold, the broker
// and the live table; a pipeline owns its job, its hooks and its seams' handles
// and reaches shared state only by message. Linearization point: applying a
// message here, one at a time; every append, grant, settlement and discard is
// made there. Transitions of a pipeline: Running until it asks (`Admit`,
// `SnapshotBegin`: Awaiting), then granted (Invoking; Running for a snapshot) or
// refused (Running), an end reported (Running), its completion (Done); on
// cancellation an Invoking pipeline is Running, an Awaiting one only once its
// request is answered (it may still be buffered); only `retire` removes it. Under an observer a grant is handed to it at once and
// nothing else is done until it returns, which it does when the invocation is
// inside the Runner, so no Invoking pipeline is still on its way there when the
// coordinator next acts. Winner and loser: a completion is settled only when its
// pipeline is live, not cancelled, bound to the identity it names, and that
// identity is open in the fold; any other message is discarded and counted and
// releases nothing twice; a fatal completion interrupts as it is received. A
// verification completion from a live pipeline of this coordinator, settled or
// discarded, has its review passes charged and kept, and they are recorded
// (`merge_verification_charged`) when the integration or the command ends with no
// terminal carrying them. An attempt's completion carries what the attempt was
// charged, a panic's too; when an accepted one is an error, or its settlement
// fails, or one from a live pipeline of this coordinator is discarded, that charge
// is kept, and `finish` records it (`attempt_charged`). An
// invocation is released only when its end established that its process is
// gone: one that ended unresolved, or was never reported ended, keeps its
// registration and pair for the rest of this process, and interrupts. Every
// admission pass first acts on a halt the fold records, before it reconciles
// anything, then stops each pipeline whose identity the fold has closed, and
// selects nothing while `verify`'s own transaction is gone. A grant, of a pair
// or a snapshot, reaches only a live, uncancelled pipeline whose identity the
// fold holds open, with no interrupt recorded and no halt in the fold; one freed
// for any other is withdrawn and its request refused. A halt interrupts every
// in-flight identity the fold shows, a verification whose result has arrived
// unprepared included; a budget stop interrupts nothing, and the pipelines it
// drains are granted as before. Cleanup: an interrupt cancels every live token,
// withdraws every pending registration and refuses every waiting reply; `finish`
// receives until no pipeline is live, and `join` awaits every handle, a panic
// being its pipeline's completion. The channels are bounded by this protocol, not
// by type: a pipeline has at most one request unanswered and at most three
// notifications (an end, a snapshot's end, its completion) sent since it, and the
// fold's entitlements bound the pipelines. The coordinator keeps the job it
// settles against; the pipeline takes its own copy.
//
// A registry access the coordinator makes waits only for messages (R-F, R-R;
// the follow-up B record's §9.13 and §9.16): the coordinator lends itself as the
// transition's hooks — a dispatch, a continuation, a retry, a settlement, an
// integration, the run-end closure and its finalization — and each wait of the
// access — a backoff, or a turn of its wait for R-X — is `registry_pause`, which
// answers messages until the wake its `Timer` sends into its own inbox. The timer
// is one thread, started with the coordinator before it acts, so no wait needs a
// thread it may not get. Inside the wait it applies grants, ends, snapshot
// requests and a shutdown, which append nothing, and defers a completion until
// the transition returns, so nothing is appended and nothing is selected inside
// another transition (R-S); under an observer it keeps the canonical buffer and
// releases an invocation at quiescence, and an observer's append inside the wait
// is refused. A stale wake is dropped. A wait that ends with an interrupt
// recorded — a shutdown it answered, or an error that ends the command — stops
// the run and returns an error: the access stops before another attempt, the
// run's emitter refuses every further append, and every further effect made
// through the coordinator's hooks is refused at its `Before`, so the transition
// publishes, appends and spawns nothing further whatever it does with the error.
// The appends made past the stop are O14(b)'s record of the review passes a
// verification charged, which an integration's recording point leaves to
// `finish`, and the record of each kept attempt's charge, in that order. While a
// terminating signal is requested, `finish` makes them on entry and after each
// receive, and in every case once more after its last receive, before anything
// settles or closes. Every transition has returned by then, and the stop is
// lifted for each append alone. A wait that begins with an interrupt recorded
// does not wait. The run reopens when the coordinator is gone.
//
// A signal that ends the process (`agent::proc::stop`) is a shutdown the signal
// monitor asks for before it kills the agents. The handler stores the signal
// first, and `heed_stop` reads it before each admission pass, before the pipeline
// of a verification is spawned, before a received message is applied, before the
// end of `finish` and at each `Before` of a transition, so an end the monitor
// caused is never settled as a failure. A halt whose closure has not begun is left
// to the next process. What the monitor waits for is `finish`'s records: at rest no
// charge is kept that the log would take, so none is owed. After the last one this
// thread parks until the signal ends the process, so that the command's own exit
// does not end it first.
struct Coordinator<'s> {
    run: &'s mut TopologyRun,
    seams: &'s RunSeams<'s>,
    hooks: &'s mut dyn TopologyHooks,
    pipelines: &'s PipelineSeams,
    observer: Option<&'s mut dyn Quiescence>,
    leases: Vec<PathBuf>,
    live: BTreeMap<PipelineId, Live>,
    replies: BTreeMap<InvocationId, (PipelineId, Reply)>,
    gate: SnapshotGate,
    next: u64,
    in_verify: Option<(PipelineId, Identity)>,
    arrived: Option<Verified>,
    abandoned: Option<SequenceId>,
    charged: Option<Unrecorded>,
    interrupt: Option<Interrupt>,
    cancelled_work: closure::Cancelled,
    unresolved: Vec<String>,
    buffer: Vec<(u64, ToCoordinator)>,
    arrivals: u64,
    deferred: VecDeque<(Origin, ToCoordinator)>,
    wakes: u64,
    ledger: crate::util::DurabilityLedger,
    refusal: Option<String>,
    handles: Vec<tokio::task::JoinHandle<()>>,
    timer: Timer,
    inbox: mpsc::UnboundedReceiver<ToCoordinator>,
    outbox: mpsc::UnboundedSender<ToCoordinator>,
    injected: mpsc::UnboundedReceiver<ToCoordinator>,
    injector: Injector,
    runtime: tokio::runtime::Runtime,
}

/// What has been charged and no event of the log holds yet: the open verification's review
/// passes, and each attempt that ended in an error or whose completion was discarded, in the
/// order their completions arrived.
#[derive(Default)]
struct Unrecorded {
    verification: Option<Charged>,
    attempts: Vec<AttemptCharged>,
}

impl Coordinator<'_> {
    fn drive(
        &mut self,
        stop: &crate::agent::proc::stop::Registration<'_>,
    ) -> Result<Progress, UpstrokeError> {
        loop {
            if let Err(error) = self.admit() {
                self.fail(error);
            }
            if self.interrupt.is_some() {
                return self.finish();
            }
            if self.live.is_empty() {
                // At rest no charge is kept that the log would take, so a signal has nothing to
                // wait for.
                stop.owes(false);
                let rested = self.idle();
                stop.owes(true);
                match rested {
                    Ok(progress @ Progress::Finished { .. }) => return Ok(progress),
                    Ok(_) => continue,
                    Err(error) => {
                        self.fail(error);
                        return self.finish();
                    }
                }
            }
            self.receive_one();
        }
    }

    fn receive_one(&mut self) {
        let received = self.next_message();
        // Read before the message is acted on: the end it reports may be the signal's doing.
        self.heed_stop();
        match received {
            Ok((origin, message)) => {
                if let Err(error) = self.handle(origin, message) {
                    self.fail(error);
                }
            }
            Err(error) => self.fail(error),
        }
    }
}

#[cfg(test)]
mod tests;
