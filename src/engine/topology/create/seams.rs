//! The two seams P4 (`Probes`, `ProbePair`, `ShellProbe`, `AgentProbe`,
//! `RunnerProbes`) and P8 (`IntegrationRefs`) need during schema-4 run creation.

use std::path::PathBuf;
use std::sync::Mutex;

use crate::agent::{AdapterSource, Caps};
use crate::capacity::Pool;
use crate::error::UpstrokeError;
use crate::gates::ShellKind;
use crate::runner::{InvocationId, RunFuture, Runner, RunnerCall, RunnerError, RunnerRequest};

use super::super::identity::{self, InvocationLedger};
use super::super::preflight;

/// P4's `RunnerPreflight`, as this module drives it.
///
/// INV-23: "one non-slotted shell probe (the recorded shell executing `exit 0`)
/// and one slotted probe per recorded agent, each a registered invocation
/// **through the run's Runner**". The asymmetry is why these are two methods —
/// the shell probe takes the identity this module minted and no slot, an agent
/// probe takes a slot and is driven by its adapter, which mints the probe
/// identities of its own pre-flight processes.
///
/// A seam rather than a concrete `&dyn Runner` plus a `&dyn AdapterSource`
/// because the *ordering* is what this module owns and the ordering is only
/// observable if a test can see which probe ran first. [`RunnerProbes`] is the
/// production implementation and is a thin composition of two existing
/// functions.
/// The grant P4 hands its probes — R4's invocation ledger, which carries R3's slot table since
/// PR11's broker put the two in one ledger — as **one value**.
///
/// **The unit of the grant is the pair, so the pair is a type.** They were two
/// fields on the creation request beside a `&dyn Probes`, and nothing required
/// the probes to use them: an implementation could run its processes through a
/// pair of its own and let the closing balance inspect the supplied one. Moving
/// them onto the trait did not fix it either — a trait exposing `agent()`
/// beside `ledger()` cannot force `agent()` to use what the accessor returns —
/// and the `b1f54a5` review constructed exactly that. Both attempts phrased the
/// obligation as a claim about a *signature*, which is what
/// `PR7-G2-W1-PROBE-PAIR-NOT-OBLIGED` recorded as asserted-and-refuted four
/// times.
///
/// What is structural, and stated no wider than it is: the caller grants the
/// pair, builds the registration capability from it, and hands the probe **the
/// capability** rather than its ingredients. A probe receives a
/// [`ShellProbe`] or an [`AgentProbe`] — types whose fields are private to this
/// module and whose only constructors are [`Self::shell_probe`] and
/// [`Self::agent_probe`] — so the pair a probe registers into is the pair its
/// caller bound, and the production implementation has no runner, ledger or
/// slots of its own from which a second one could be built.
///
/// It is not a claim about every possible `impl Probes`: a test double may hold
/// whatever it likes and simply *not register*, which is what
/// `ContainerProbes` does. That is a probe running nothing through the run's
/// boundary, which the closing balance sees as an empty ledger — a different
/// failure from the one this closes, and one the fixture asserts on its own.
#[derive(Clone, Copy)]
pub struct ProbePair<'a> {
    ledger: &'a Mutex<InvocationLedger>,
}

impl<'a> ProbePair<'a> {
    /// Grant the pair. The caller owns the ledger, and the slot table inside it, for the run's
    /// lifetime.
    #[must_use]
    pub fn grant(ledger: &'a Mutex<InvocationLedger>) -> Self {
        Self { ledger }
    }

    /// The **non-slotted** capability the shell probe registers through.
    ///
    /// INV-23: "one non-slotted shell probe (the recorded shell executing
    /// `exit 0`)". The capability holds no slots at all rather than holding
    /// them and declining to use them, so "the shell probe takes no pair" is a
    /// property of what it was handed.
    #[must_use]
    pub fn shell_probe(&self, runner: &'a dyn Runner) -> ShellProbe<'a> {
        ShellProbe {
            through: preflight::Registering::new(runner, self.ledger, preflight::Slots::None),
        }
    }

    /// The **slotted** capability one agent probe registers through.
    ///
    /// INV-23: "one slotted probe per recorded agent, each a registered
    /// invocation through the run's Runner". Every request the adapter builds
    /// is its own registered invocation with its own slot, which is why the
    /// capability is a `Runner` handed to the adapter rather than a
    /// registration wrapped around the whole call.
    #[must_use]
    pub fn agent_probe(&self, runner: &'a dyn Runner) -> AgentProbe<'a> {
        AgentProbe {
            through: preflight::Registering::new(runner, self.ledger, preflight::Slots::Probe),
        }
    }

    /// How many invocations this pair has accounted, settled or still in flight.
    ///
    /// **What P4 uses to tell a probe that ran from one that only said it
    /// did.** Handing a probe a capability cannot make it call one: the trait
    /// takes `&ShellProbe`/`&AgentProbe` and an implementation is free to
    /// ignore the argument and execute through an authority of its own, which
    /// is what `ContainerProbes` did in this tree and what the `6c6cb3d`
    /// review named. So the obligation is not asserted about the signature —
    /// it is **checked against the grant**: this count does not move unless
    /// something was registered into the pair the caller owns, and P4 refuses
    /// a probe that returns `Ok` without moving it.
    ///
    /// Registered rather than completed, so a probe whose process failed still
    /// counts as having executed through the run's boundary. The question is
    /// *where* it ran, not whether it succeeded — [`Self::balances`] is the
    /// separate question of whether what ran was settled.
    #[must_use]
    pub fn accounted(&self) -> usize {
        self.ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .registered()
    }

    /// Whether every invocation registered into **this** pair settled exactly
    /// once, and no slot pair is still held.
    ///
    /// `permits.protocol` asks for "registered/completed/cancelled exactly
    /// once", and a held pair at the end of creation means a probe took a slot
    /// and did not give it back. Read here rather than from two fields at the
    /// call site, so the balance and the capabilities are demonstrably the same
    /// binding.
    #[must_use]
    pub fn balances(&self) -> bool {
        self.ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .balances()
    }
}

/// The shell probe's boundary: the run's Runner, registering into the caller's
/// ledger, with no slots.
///
/// A slotted invocation arriving here is **refused** —
/// [`preflight::Registering`] makes that decision, because it is the one
/// place register/slot/run/settle is implemented.
pub struct ShellProbe<'a> {
    through: preflight::Registering<'a, std::sync::Mutex<InvocationLedger>>,
}

impl Runner for ShellProbe<'_> {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        self.through.run(request, call)
    }
}

/// One agent probe's boundary: the run's Runner, registering into the caller's
/// ledger and taking the caller's slots.
///
/// A **non-slotted** invocation is refused here, which is the other half of
/// INV-23's asymmetry: the shell probe is the one non-slotted probe and it does
/// not run on this path.
pub struct AgentProbe<'a> {
    through: preflight::Registering<'a, std::sync::Mutex<InvocationLedger>>,
}

impl Runner for AgentProbe<'_> {
    fn run<'a>(&'a self, request: &'a RunnerRequest, call: RunnerCall<'a>) -> RunFuture<'a> {
        if !identity::is_slotted(&request.invocation) {
            return Box::pin(std::future::ready(Err(RunnerError::never_started(
                &request.invocation,
                UpstrokeError::Refused {
                    message: format!(
                        "`{}` takes no slot and this is an agent probe's boundary; INV-23's \
                         non-slotted probe is the recorded shell, which runs on its own path",
                        request.invocation
                    ),
                },
            ))));
        }
        self.through.run(request, call)
    }
}

/// Closes [`Probes`] to implementations outside `engine::topology::create`.
///
/// **A seam whose contract cannot be expressed in its signature is closed
/// instead.** `Probes` exists so a test can observe the *order* the two probes
/// run in; what it cannot express is that an implementation must execute
/// through the capability it is handed, and three attempts to phrase that as a
/// property of the signature were each refuted. Sealing removes the class of
/// implementor `engine::topology::create` cannot check: the only `impl Probes`
/// anywhere is one written here or in `engine::topology::create`'s own tests,
/// where P4's grant check (`ProbePair::accounted`) is the enforcement and the
/// doubles are read alongside it.
pub(super) mod sealed {
    pub trait Sealed {}
}

pub trait Probes: sealed::Sealed {
    /// `runner_policy_sha256` of the policy the probes execute under.
    ///
    /// P4 refuses when this is not the digest the pre-lock checks resolved and
    /// P1/P3b published. INV-23 requires the digest "carried by every container
    /// intent" to be the run's, and a probe running under some other policy
    /// would write intents naming a boundary the owner record does not
    /// describe — the exact disagreement the census reports a husk for.
    fn policy_digest(&self) -> &str;

    /// The shell probe: the recorded shell executing `exit 0`, non-slotted.
    ///
    /// # Errors
    ///
    /// [`UpstrokeError::Refused`] when the shell cannot be run, times out, or
    /// does not exit 0.
    fn shell(
        &self,
        invocation: InvocationId,
        through: &ShellProbe<'_>,
    ) -> Result<(), UpstrokeError>;

    /// One recorded agent's probe, slotted.
    ///
    /// **Takes the capability, not the pair's ingredients.** The ledger and the
    /// slots were arguments here for one round, and before that accessors on
    /// this trait; both phrasings claimed a signature-level guarantee and both
    /// were false — a trait exposing `agent()` beside `ledger()` cannot force
    /// `agent()` to use what the accessor returns, and passing the two halves
    /// in cannot force an implementation to build its boundary out of them.
    /// The `b1f54a5` review constructed the second case;
    /// `PR7-G2-W1-PROBE-PAIR-NOT-OBLIGED` recorded the claim as retracted.
    ///
    /// What is handed in now is an [`AgentProbe`]: the run's Runner with
    /// registration already wrapped around it, built by the caller from the
    /// pair the caller owns. An implementation registers by *running* through
    /// it, so the pair it registers into is the caller's — and
    /// [`RunnerProbes`], production's only implementation, holds no runner,
    /// ledger or slots from which a second boundary could be assembled.
    ///
    /// The claim stops there, deliberately. A double is still free to run
    /// nothing at all; that leaves the caller's ledger empty, which is a
    /// different failure and is asserted against on its own.
    ///
    /// # Errors
    ///
    /// [`UpstrokeError`] when the adapter is not registered, its CLI does not
    /// answer, or an account the run would use for it is not signed in.
    fn agent(&self, agent: &str, through: &AgentProbe<'_>) -> Result<(), UpstrokeError>;

    /// Each agent with the capabilities its probe reported, as an owned copy.
    ///
    /// None by default, so an implementation that reports nothing supports no Codex binding.
    fn reported_caps(&self) -> Vec<(String, Caps)> {
        Vec::new()
    }
}

/// The production [`Probes`]: both probes through the boundary they are handed.
///
/// **It holds no runner.** The run's Runner reaches a probe only inside the
/// [`ShellProbe`] or [`AgentProbe`] its caller built, so this implementation has
/// nothing from which a second boundary — or a second pair — could be
/// assembled. That is the whole of the structural claim, and it is a property
/// of *this type's fields* rather than of the trait's signature.
///
/// An agent's probe is followed by its sign-in check
/// (`preflight::refuse_signed_out`, the function a resume's
/// `RunPreflight::certify` calls), through the same [`AgentProbe`], under each
/// account the agent's pools in [`Self::with_pools`]'s pools use, once each and
/// in file order: a pool's profile, or the agent's default account for a pool
/// that names none, or the default account alone when the agent has no pool.
/// Only Claude Code's sign-in is checked (`preflight::SIGN_IN_CHECKED`); for
/// any other agent no discovery runs. The check stops at the first account
/// whose discovery fails or answers signed out, and a signed-out account
/// refuses P4 in the same words a resume refuses it in. An agent whose pools
/// use more than `preflight::MAX_ACCOUNTS_PER_AGENT` distinct accounts is
/// refused before any discovery, in the same words on both paths.
pub struct RunnerProbes<'a> {
    /// The recorded shell.
    pub shell: ShellKind,
    /// Where the shell probe runs. A probe has no workspace of its own; this is
    /// [`crate::agent::probe_workspace`]'s answer at the host boundary and is
    /// ignored at the container one, which gives a probe no worktree at all.
    pub workspace: PathBuf,
    /// Where an agent id resolves to its adapter.
    pub adapters: &'a dyn AdapterSource,
    /// The digest of the policy `runner` executes under.
    pub policy_digest: String,
    /// What each agent's probe reported, in probe order.
    ///
    /// P4's probe *is* the capability read: `AgentAdapter::probe` returns the
    /// agent's `Caps`, and a run that discarded them would have to probe
    /// again — another set of processes P4's ledger never accounted — to learn
    /// whether the CLI can resume a session or report its cost. They are kept
    /// here, beside the probe, so the loop's attempt plans read what P4
    /// certified. A value, not a boundary: nothing here can run anything.
    pub(super) probed: Mutex<Vec<(String, Caps)>>,
    /// The run's pools, in file order: whose accounts each agent's sign-in
    /// discovery runs under (`preflight::Account::of_agent`,
    /// `preflight::refuse_signed_out`). Empty unless the caller supplied them
    /// with [`Self::with_pools`]; with none, a checked agent's discovery runs
    /// once, under its default account. A value, like `probed`: nothing here can run
    /// anything.
    pub(super) pools: Vec<Pool>,
}

impl<'a> RunnerProbes<'a> {
    /// The production probes over `adapters`, with nothing probed yet.
    #[must_use]
    pub fn new(
        shell: ShellKind,
        workspace: PathBuf,
        adapters: &'a dyn AdapterSource,
        policy_digest: String,
    ) -> Self {
        Self {
            shell,
            workspace,
            adapters,
            policy_digest,
            probed: Mutex::new(Vec::new()),
            pools: Vec::new(),
        }
    }

    /// The run's pools, so each agent's sign-in is checked under every
    /// account the run would use for it. `entry` passes the configured pools,
    /// the slice `prepare_fresh` checked with `refuse_unusable_profiles` and
    /// `FreshLeased::run` handed `profiled`, as `RunPreflight::with_pools` is
    /// given on a resume.
    #[must_use]
    pub fn with_pools(mut self, pools: &[Pool]) -> Self {
        self.pools = pools.to_vec();
        self
    }

    /// Each probed agent's capabilities, in the order P4 probed them.
    #[must_use]
    pub fn probed_caps(&self) -> Vec<(String, Caps)> {
        self.probed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl sealed::Sealed for RunnerProbes<'_> {}

impl Probes for RunnerProbes<'_> {
    fn policy_digest(&self) -> &str {
        &self.policy_digest
    }

    fn shell(
        &self,
        invocation: InvocationId,
        through: &ShellProbe<'_>,
    ) -> Result<(), UpstrokeError> {
        crate::runner::host::run_shell_probe(
            through,
            self.shell,
            self.workspace.clone(),
            invocation,
        )
    }

    fn agent(&self, agent: &str, through: &AgentProbe<'_>) -> Result<(), UpstrokeError> {
        let adapter = self
            .adapters
            .get(agent)
            .ok_or_else(|| UpstrokeError::Agent {
                message: format!("no adapter registered for agent `{agent}`"),
            })?;
        // **Through the boundary the caller built.** Every process the adapter
        // builds is its own registered invocation with its own slot, so a probe
        // that fails at its fourth request is recorded at its fourth request.
        // Handing a raw runner here is what made the creation ledger account one
        // logical probe instead of the processes it ran — and there is no raw
        // runner here to hand.
        let caps = adapter.probe(through)?;
        // **Then its sign-in, under each account the run would use for it,**
        // through the same boundary: the check a resume makes in
        // `RunPreflight::certify`, the same function and the same refusal. The
        // account cap refuses before any discovery runs.
        let accounts = preflight::Account::of_agent(&self.pools, agent)?;
        preflight::refuse_signed_out(agent, adapter, &caps, through, &accounts)
            .map_err(preflight::SignIn::into_error)?;
        self.probed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((agent.to_owned(), caps));
        Ok(())
    }

    fn reported_caps(&self) -> Vec<(String, Caps)> {
        self.probed_caps()
    }
}

/// P8's ref funnel — as much of [`crate::workspace_manager::WorkspaceManager`]
/// as the creator needs.
///
/// A seam because P8 is the one prefix whose effect is a Git object-store
/// mutation: a test that could not stand in for it would need a real repository
/// and `git` subprocesses, and this module is a `TOPOLOGY_MODULE` in which
/// `std::process::Command` is a build error.
pub trait IntegrationRefs {
    /// `assert_publishable()` — a symbolic ref, or one checked out in some
    /// worktree, refuses.
    ///
    /// # Errors
    ///
    /// [`UpstrokeError::Refused`] for either.
    fn assert_publishable(&self, refname: &str) -> Result<(), UpstrokeError>;

    /// The ref's current direct target, or `None` when nothing is there.
    ///
    /// # Errors
    ///
    /// A Git error, or a symbolic ref.
    fn direct_target(&self, refname: &str) -> Result<Option<String>, UpstrokeError>;

    /// `Ref.CreateIntegration`: zero-old, `--no-deref`.
    ///
    /// # Errors
    ///
    /// [`UpstrokeError::Refused`] when `new` is not a full hexadecimal object
    /// id or is the null id (`workspace_manager::Refusal::MalformedObjectId`
    /// and `NullNew`, the latter what Git would read as "must not exist
    /// afterwards"); every implementation, the test doubles included, applies
    /// `workspace_manager::refuse_new` for it. A Git error, including the
    /// zero-old failure when the ref appeared between [`Self::direct_target`]
    /// and this call.
    fn create_zero_old(
        &self,
        hooks: &mut dyn crate::workspace_manager::EffectHooks,
        refname: &str,
        new: &str,
    ) -> Result<(), UpstrokeError>;
}

impl IntegrationRefs for crate::workspace_manager::WorkspaceManager {
    fn assert_publishable(&self, refname: &str) -> Result<(), UpstrokeError> {
        Self::assert_publishable(self, refname)
    }

    fn direct_target(&self, refname: &str) -> Result<Option<String>, UpstrokeError> {
        Self::direct_ref_target(self, refname)
    }

    fn create_zero_old(
        &self,
        hooks: &mut dyn crate::workspace_manager::EffectHooks,
        refname: &str,
        new: &str,
    ) -> Result<(), UpstrokeError> {
        self.create_ref_zero_old(
            hooks,
            crate::topology::effects::RefSite::CreateIntegration,
            refname,
            new,
        )
    }
}
