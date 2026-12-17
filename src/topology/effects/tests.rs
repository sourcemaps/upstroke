use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::topology::events::TOPOLOGY_EVENT_KINDS;

#[cfg(test)]
mod bijection;
#[cfg(test)]
mod inventory;
#[cfg(test)]
mod registry;
#[cfg(test)]
mod self_test;

// -----------------------------------------------------------------------
// The independent tables
//
// Every expected value below is read off `decisions.effect_site_inventory`,
// `decisions.resource_accounting.rows` and `transaction_fault_matrix` and
// written here as a literal. Nothing in this module computes an expected
// value by calling the function under test: `row()` is never its own
// oracle, and neither is `fault_row()`, `scope()` or `adjacent()`.
//
// The tables are keyed by dotted name and asserted *total* over
// `EffectSiteId::all()`, so a site added without a table row fails rather
// than passing unchecked.
// -----------------------------------------------------------------------

/// `(site, row, fault row, scope, adjacency)` for every site in the
/// inventory.
///
/// One table rather than four, so that a site can only be missing from all
/// four at once — four separate lists would let one of them quietly lose a
/// row while the totality assertion on the others still passed.
#[allow(clippy::type_complexity)]
fn expected_attributes() -> Vec<(&'static str, ResourceRow, FaultRow, SiteScope, Adjacent)> {
    use Adjacent::{After, Before, None as NoAdjacent};
    use DurableEvent as E;
    use FaultRow as F;
    use ResourceRow as R;
    use SiteScope::{Legacy, Shared, Topology};
    vec![
        // Worktree: R9 task, R10 staging, R18 execution root.
        (
            "Worktree.CreateExecutionRoot",
            R::R18,
            F::TRunstart,
            Topology,
            Before(E::RunStarted),
        ),
        (
            "Worktree.RemoveExecutionRoot",
            R::R18,
            F::TFinalize,
            Topology,
            After(E::RunFinished),
        ),
        (
            "Worktree.WriteIntent",
            R::R9,
            F::TDispatch,
            Topology,
            After(E::TaskDispatched),
        ),
        (
            "Worktree.Add",
            R::R9,
            F::TDispatch,
            Topology,
            After(E::TaskDispatched),
        ),
        (
            "Worktree.Verify",
            R::R9,
            F::TRetry,
            Topology,
            Before(E::AttemptStarted),
        ),
        (
            "Worktree.Remove",
            R::R9,
            F::TScrub,
            Topology,
            After(E::TaskCandidateCreated),
        ),
        (
            "Worktree.RemoveIntent",
            R::R9,
            F::TScrub,
            Topology,
            After(E::TaskCandidateCreated),
        ),
        (
            "Worktree.WriteStagingIntent",
            R::R10,
            F::TProposal,
            Topology,
            Before(E::MergeVerificationStarted),
        ),
        (
            "Worktree.AddStaging",
            R::R10,
            F::TProposal,
            Topology,
            Before(E::MergeVerificationStarted),
        ),
        (
            "Worktree.RemoveStaging",
            R::R10,
            F::TProposal,
            Topology,
            After(E::TaskMerged),
        ),
        (
            "Worktree.RemoveStagingIntent",
            R::R10,
            F::TProposal,
            Topology,
            After(E::TaskMerged),
        ),
        // Snapshot: R24 throughout.
        (
            "Snapshot.WriteIntent",
            R::R24,
            F::TAttempt,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Snapshot.Add",
            R::R24,
            F::TAttempt,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Snapshot.Remove",
            R::R24,
            F::TScrub,
            Topology,
            Before(E::AttemptFinished),
        ),
        (
            "Snapshot.RemoveIntent",
            R::R24,
            F::TScrub,
            Topology,
            Before(E::AttemptFinished),
        ),
        // Ref: R11 candidates, R12 prepared pin, R23 candidate pin, R21 integration.
        (
            "Ref.CreateIntegration",
            R::R21,
            F::TRunstart,
            Topology,
            Before(E::RunStarted),
        ),
        (
            "Ref.CompareAndSwapIntegration",
            R::R21,
            F::TFast,
            Topology,
            Before(E::TaskMerged),
        ),
        (
            "Ref.CreateCandidates",
            R::R11,
            F::TCandRef,
            Topology,
            Before(E::TaskCandidateCreated),
        ),
        (
            "Ref.DeleteCandidatesRef",
            R::R11,
            F::TFinalize,
            Topology,
            After(E::RunFinished),
        ),
        (
            "Ref.PinCandidatePrepared",
            R::R23,
            F::TCandObj,
            Topology,
            Before(E::CandidatePrepared),
        ),
        (
            "Ref.DeleteCandidatePin",
            R::R23,
            F::TCandRef,
            Topology,
            After(E::TaskCandidateCreated),
        ),
        (
            "Ref.PinPrepared",
            R::R12,
            F::TProposal,
            Topology,
            Before(E::MergeVerificationStarted),
        ),
        (
            "Ref.DeletePreparedPin",
            R::R12,
            F::TFinalize,
            Topology,
            After(E::TaskMerged),
        ),
        // Object: the row that references the object immediately after the effect.
        (
            "Object.CandidateStage",
            R::R9,
            F::TAttempt,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Object.CandidateWriteTree",
            R::R9,
            F::TAttempt,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Object.SnapshotCommitTree",
            R::R27,
            F::TAttempt,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Object.CandidateCommitTree",
            R::R27,
            F::TCandObj,
            Topology,
            Before(E::CandidatePrepared),
        ),
        (
            "Object.ProposalCherryPick",
            R::R10,
            F::TProposal,
            Topology,
            Before(E::MergeVerificationStarted),
        ),
        (
            "Object.RepairMaterialize",
            R::R9,
            F::TRepairDispatch,
            Topology,
            After(E::TaskDispatched),
        ),
        // RunDir: all R21, the packet says so in as many words.
        (
            "RunDir.CreatePublicDir",
            R::R21,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "RunDir.StageMarker",
            R::R21,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "RunDir.PublishMarker",
            R::R21,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "RunDir.RemoveMarker",
            R::R21,
            F::TRunstart,
            Shared,
            After(E::RunStarted),
        ),
        (
            "RunDir.CreatePrivateDir",
            R::R21,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "RunDir.StageOwnerRecord",
            R::R21,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "RunDir.PublishOwnerRecord",
            R::R21,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "RunDir.StageCommitRecord",
            R::R21,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "RunDir.PublishCommitRecord",
            R::R21,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "RunDir.WritePlan",
            R::R21,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "RunDir.WriteReport",
            R::R21,
            F::TFinalize,
            Shared,
            After(E::RunFinished),
        ),
        (
            "RunDir.WriteQuestionPayload",
            R::R21,
            F::TFailed,
            Shared,
            Before(E::QuestionRaised),
        ),
        (
            "RunDir.RemovePrivateHusk",
            R::R21,
            F::TRunstart,
            Shared,
            NoAdjacent,
        ),
        (
            "RunDir.RemovePublicHusk",
            R::R21,
            F::TRunstart,
            Shared,
            NoAdjacent,
        ),
        // Event: R21, T-APPEND, Shared but for the two legacy sites.
        ("Event.OpenLog", R::R21, F::TAppend, Shared, NoAdjacent),
        (
            "Event.ProvePrefixStable",
            R::R21,
            F::TAppend,
            Shared,
            NoAdjacent,
        ),
        ("Event.AppendFirst", R::R21, F::TAppend, Shared, NoAdjacent),
        ("Event.Append", R::R21, F::TAppend, Shared, NoAdjacent),
        (
            "Event.AppendInformational",
            R::R21,
            F::TAppend,
            Shared,
            NoAdjacent,
        ),
        (
            "Event.LegacyOpenLog",
            R::R21,
            F::TAppend,
            Legacy,
            NoAdjacent,
        ),
        ("Event.LegacyAppend", R::R21, F::TAppend, Legacy, NoAdjacent),
        // Answer: R21, T-ANSWER.
        (
            "Answer.StageWrite",
            R::R21,
            F::TAnswer,
            Shared,
            Before(E::QuestionAnswered),
        ),
        (
            "Answer.PublishRename",
            R::R21,
            F::TAnswer,
            Shared,
            Before(E::QuestionAnswered),
        ),
        (
            "Answer.Ingest",
            R::R21,
            F::TAnswer,
            Shared,
            Before(E::QuestionAnswered),
        ),
        // Lock: R17 holds, R25 the file, R28 the observed reaper hold.
        (
            "Lock.AcquireRun",
            R::R17,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "Lock.AcquireWorktree",
            R::R17,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "Lock.ProbeCleanupExclusive",
            R::R17,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "Lock.Release",
            R::R17,
            F::TFinalize,
            Shared,
            After(E::RunFinished),
        ),
        (
            "Lock.CreateWorktreeLockFile",
            R::R25,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        (
            "Lock.ObserveCleanupHold",
            R::R28,
            F::TRunstart,
            Shared,
            Before(E::RunStarted),
        ),
        // Report.
        (
            "Report.Write",
            R::R21,
            F::TFinalize,
            Shared,
            After(E::RunFinished),
        ),
        // Process: R22.
        (
            "Process.Spawn",
            R::R22,
            F::TAttempt,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Process.Terminate",
            R::R22,
            F::TAttempt,
            Topology,
            Before(E::AttemptFinished),
        ),
        // Container: R19 the view, R26 the container.
        (
            "Container.WriteIntent",
            R::R26,
            F::TContainer,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Container.Create",
            R::R26,
            F::TContainer,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Container.Start",
            R::R26,
            F::TContainer,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Container.MountGitView",
            R::R19,
            F::TContainer,
            Topology,
            After(E::AttemptStarted),
        ),
        (
            "Container.Stop",
            R::R26,
            F::TContainer,
            Topology,
            Before(E::AttemptFinished),
        ),
        (
            "Container.Remove",
            R::R26,
            F::TContainer,
            Topology,
            Before(E::AttemptFinished),
        ),
        (
            "Container.UnmountGitView",
            R::R19,
            F::TContainer,
            Topology,
            Before(E::AttemptFinished),
        ),
        (
            "Container.RemoveIntent",
            R::R26,
            F::TContainer,
            Topology,
            Before(E::AttemptFinished),
        ),
    ]
}

/// Every site the packet names in prose, by dotted name.
///
/// Kept separate from [`expected_attributes`] on purpose: that table is
/// this module's own inventory, and this list is the packet's. A site that
/// exists in the enums and is missing from the design would pass the first
/// and fail nothing; this list is what makes the second direction — the
/// design names it and the enums must have it — an assertion.
const NAMED_IN_THE_DESIGN: &[&str] = &[
    "RunDir.CreatePublicDir",
    "RunDir.StageMarker",
    "RunDir.PublishMarker",
    "RunDir.RemoveMarker",
    "RunDir.CreatePrivateDir",
    "RunDir.StageOwnerRecord",
    "RunDir.PublishOwnerRecord",
    "RunDir.StageCommitRecord",
    "RunDir.PublishCommitRecord",
    "RunDir.WritePlan",
    "RunDir.WriteReport",
    "RunDir.WriteQuestionPayload",
    "RunDir.RemovePrivateHusk",
    "RunDir.RemovePublicHusk",
    "Event.OpenLog",
    "Event.ProvePrefixStable",
    "Event.AppendFirst",
    "Event.Append",
    "Event.AppendInformational",
    "Answer.StageWrite",
    "Answer.PublishRename",
    "Answer.Ingest",
    "Lock.AcquireRun",
    "Lock.AcquireWorktree",
    "Lock.ProbeCleanupExclusive",
    "Lock.Release",
    "Lock.ObserveCleanupHold",
    "Object.CandidateStage",
    "Object.CandidateWriteTree",
    "Object.SnapshotCommitTree",
    "Object.CandidateCommitTree",
    "Object.ProposalCherryPick",
    "Object.RepairMaterialize",
    "Worktree.Verify",
    "Worktree.Remove",
    "Worktree.Add",
    "Worktree.AddStaging",
    "Snapshot.Add",
    "Snapshot.Remove",
    "Ref.PinCandidatePrepared",
    "Ref.PinPrepared",
    "Ref.DeleteCandidatesRef",
    "Ref.DeleteCandidatePin",
    "Ref.DeletePreparedPin",
    "Container.Create",
    "Container.Start",
    "Process.Spawn",
];

fn attribute_map() -> BTreeMap<&'static str, (ResourceRow, FaultRow, SiteScope, Adjacent)> {
    expected_attributes()
        .into_iter()
        .map(|(name, row, fault, scope, adjacent)| (name, (row, fault, scope, adjacent)))
        .collect()
}

// -----------------------------------------------------------------------
// ST-07: the framework self-test
//
// A synthetic exercise — nothing here performs an effect — of the whole
// loop: sites out of the enums, executions into the harness, entries into
// the registry format, and the bijection over the three.
//
// Fixture hostility, stated as counts rather than as a claim (§8.2 of this
// slice's contract). Across the thirty entries of `self_test_registry`:
//
//   order              3 distinct  (None, EffectBeforeEvent, EventBeforeEffect)
//   fault_row          5 distinct  (T-APPEND, T-CAND-OBJ, T-ATTEMPT,
//                                 T-REPAIR-DISPATCH, T-PROPOSAL)
//   expected_residue.rows  6 distinct row sets, incl. the empty one
//   expected_residue.detail  30 distinct (one per entry)
//   resume_action      30 distinct (one per entry)
//   label               2 distinct
//   evidence kind       3 distinct (Executed, RecoveryProven, NotExecuted)
//   evidence test name 28 distinct (the two residue entries name none)
//   sampling.n          2 distinct (61 and 23)
//   sampling histogram  2 distinct, one with internal == 0 and one > 0
//   synthetic element   4 distinct across the two residue entries
//
// The counts are asserted by `the_self_test_fixture_varies_every_field_it_reads`,
// so they cannot drift away from this comment silently.
// -----------------------------------------------------------------------

/// The sites the self-test drives.
///
/// Chosen to cover every shape the framework has: a site with three points
/// in two modes each (`Event.OpenLog`), one with two points in two modes
/// (`Event.AppendFirst`), one with a kill-only point *and* a residue class
/// (`Object.CandidateCommitTree`), one with a residue class and no points
/// (`Object.RepairMaterialize`), one whose points are platform-scoped
/// (`Process.Spawn`), one whose before phase finds its target already
/// durable (`Worktree.Remove`), the three a fast sequence skips, and a
/// Legacy site that must be exempt.
///
/// `Worktree.Remove` is here because a fixture in which a classification
/// never occurs cannot show that the format reads it: the entry a
/// packet-correct registry writes for `Worktree.Remove`'s before phase
/// carries `[R9]`, and the authority that predated PR3-ST07-011 refused
/// exactly that entry. All three [`BeforeState`] answers now occur here —
/// `Worktree.Remove` is [`BeforeState::Present`], `Worktree.AddStaging`
/// (already present as one of the three sites a fast sequence skips) is
/// [`BeforeState::PrecursorDurable`], and the rest are
/// [`BeforeState::Absent`] — and
/// `the_self_test_fixture_varies_every_field_it_reads` asserts that,
/// because the two non-empty answers name the same row and differ only in
/// the words the format checks.
fn self_test_inventory() -> Vec<EffectSiteId> {
    vec![
        EffectSiteId::Event(EventSite::OpenLog),
        EffectSiteId::Event(EventSite::AppendFirst),
        EffectSiteId::Event(EventSite::LegacyAppend),
        EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        EffectSiteId::Object(ObjectSite::RepairMaterialize),
        EffectSiteId::Process(ProcessSite::Spawn),
        EffectSiteId::Worktree(WorktreeSite::Remove),
        EffectSiteId::Worktree(WorktreeSite::AddStaging),
        EffectSiteId::Object(ObjectSite::ProposalCherryPick),
        EffectSiteId::Ref(RefSite::PinPrepared),
    ]
}

/// The sites the self-test asserts did *not* run.
fn fast_path_skipped() -> Vec<EffectSiteId> {
    vec![
        EffectSiteId::Worktree(WorktreeSite::AddStaging),
        EffectSiteId::Object(ObjectSite::ProposalCherryPick),
        EffectSiteId::Ref(RefSite::PinPrepared),
    ]
}

/// The one order an entry for this site must carry, or `None`.
fn only_order(site: EffectSiteId) -> Option<ObservableOrder> {
    site.observable_orders().first().copied()
}

/// Run one site through both hook phases and every point required on
/// `host`, exactly as a funnel would.
fn drive(harness: &mut HookHarness, site: EffectSiteId, host: Host) {
    harness.hook(site, HookPhase::Before);
    for point in site.sub_effects() {
        if !point.platform().required_on(host) {
            continue;
        }
        for mode in point.modes() {
            harness
                .arm(site, *point, *mode)
                .expect("the site exposes this point in this mode");
            harness.hook(
                site,
                HookPhase::Point {
                    point: *point,
                    mode: *mode,
                },
            );
        }
    }
    harness.disarm();
    harness.hook(site, HookPhase::After);
}

/// A harness that has driven every site of the inventory that is supposed
/// to run, and none of the three a fast sequence skips.
fn self_test_harness(host: Host) -> HookHarness {
    let mut harness = HookHarness::new();
    // Every fast sequence the suite runs is recorded by name, and the
    // sites a fast publication skips run in none of them. A harness that
    // exercised no sequence would substantiate the no-execution record by
    // having done nothing, which is what this shape exists to prevent.
    for sequence in FAST_SEQUENCES {
        harness.begin_fast_sequence(sequence);
        for site in self_test_inventory() {
            if site.skipped_on_fast_path() || !site.scope().is_claimed() {
                continue;
            }
            drive(&mut harness, site, host);
        }
        harness.end_fast_sequence();
    }
    // And the stale-candidate path, outside every fast sequence: a staging
    // worktree is added, the proposal is cherry-picked and a prepared pin
    // is taken. These are ordinary claimed sites and ST-07 requires their
    // hook phases observed; the no-execution record says only that they do
    // not run *inside* a fast sequence. A suite that never drove them
    // would have no coverage of them at all, which is the report the
    // no-execution entry used to stand in for.
    harness.end_fast_sequence();
    for site in self_test_inventory() {
        if !site.skipped_on_fast_path() || !site.scope().is_claimed() {
            continue;
        }
        drive(&mut harness, site, host);
    }
    harness
}

/// The rows the fixture writes, which are the site's own semantics.
///
/// Deliberately the production authority rather than a second copy of it:
/// the fixture's job is to be a registry the format accepts, and a fixture
/// carrying its own table would only prove the two tables agree. What the
/// *values* are is asserted separately, against the packet's words, in
/// `the_expected_residue_of_a_phase_is_the_sites_own_semantics`.
fn residue_rows(site: EffectSiteId, phase: EntryPhase) -> Vec<ResourceRow> {
    site.expected_rows(phase)
}

/// The resume action an entry in this phase must name.
///
/// The production authority, for the same reason [`residue_rows`] is: the
/// fixture's job is to be a registry the format accepts. What the values
/// *are* is asserted against the packet's words by the independent oracle
/// in `the_residue_and_recovery_authority_is_exhaustive_and_says_what_the_packet_says`.
fn resume_action(site: EffectSiteId, phase: EntryPhase) -> String {
    site.semantics(phase).action.text().to_owned()
}

/// The residue detail an entry in this phase must carry.
fn residue_detail(site: EffectSiteId, phase: EntryPhase) -> String {
    site.semantics(phase).artifact.detail().to_owned()
}

fn hook_entry(site: EffectSiteId, phase: EntryPhase) -> RegistryEntry {
    let name = format!("{site}/{phase}");
    RegistryEntry {
        site,
        phase,
        order: only_order(site),
        fault_row: site.fault_row(),
        expected_residue: ExpectedResidue {
            rows: residue_rows(site, phase),
            detail: residue_detail(site, phase),
        },
        resume_action: resume_action(site, phase),
        label: EvidenceLabel::ExecutionObserved,
        evidence: Evidence::Executed {
            test: format!("st07::{name}"),
            passed: true,
        },
    }
}

/// A residue-class entry. `internal` is how many of the `n` samples landed
/// in the internal window — zero is legal and is one of the two cases the
/// self-test carries.
fn residue_entry(site: EffectSiteId, n: u32, internal: u32) -> RegistryEntry {
    let phase = EntryPhase::Residue {
        class: ResidueClass::ObjectInternal,
    };
    let none = (n - internal) / 2;
    let after = n - internal - none;
    RegistryEntry {
        site,
        phase,
        order: only_order(site),
        fault_row: site.fault_row(),
        expected_residue: ExpectedResidue {
            rows: residue_rows(site, phase),
            detail: residue_detail(site, phase),
        },
        resume_action: resume_action(site, phase),
        label: EvidenceLabel::RecoveryProven,
        evidence: Evidence::RecoveryProven {
            synthetic: site
                .residue_elements()
                .iter()
                .map(|element| SyntheticRecord {
                    element: *element,
                    constructed: true,
                    classified: ObjectResidue::Internal,
                    recovered: true,
                })
                .collect(),
            sampling: SamplingRecord {
                n,
                histogram: ClassHistogram {
                    none,
                    internal,
                    after,
                },
                unclassified: 0,
                recovered: true,
            },
        },
    }
}

/// The fast integration sequences the self-test drives.
///
/// Two, and named, because a no-execution record is measured against every
/// one the suite exercised: one sequence cannot show that the second did
/// not reach a site the first skipped.
const FAST_SEQUENCES: [&str; 2] = ["fast/seq-0", "fast/seq-1"];

fn no_execution_entry(site: EffectSiteId) -> RegistryEntry {
    RegistryEntry {
        site,
        phase: EntryPhase::NoExecution,
        order: None,
        fault_row: site.fault_row(),
        expected_residue: ExpectedResidue {
            rows: residue_rows(site, EntryPhase::NoExecution),
            detail: residue_detail(site, EntryPhase::NoExecution),
        },
        resume_action: resume_action(site, EntryPhase::NoExecution),
        label: EvidenceLabel::ExecutionObserved,
        evidence: Evidence::NotExecuted {
            test: format!("st07::fast-path::{site}"),
            passed: true,
            sequences: FAST_SEQUENCES
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
        },
    }
}

/// The frozen sample count and internal-window hit count for one site.
///
/// Distinct per site, because `N` is frozen per site and a fixture that
/// wrote one number for four sites could not show that anything reads it.
/// One of the four is deliberately zero: "hitting Internal is recorded but
/// never required".
///
/// `None` for every other site, rather than an `unreachable!` arm: §7 denies
/// that macro in tests too, having no Clippy allowance to take, and the one
/// caller fails its own setup with a message naming the premise.
fn sampling_for(site: EffectSiteId) -> Option<(u32, u32)> {
    match site {
        EffectSiteId::Object(ObjectSite::CandidateCommitTree) => Some((61, 0)),
        EffectSiteId::Object(ObjectSite::RepairMaterialize) => Some((23, 4)),
        EffectSiteId::Object(ObjectSite::ProposalCherryPick) => Some((37, 9)),
        EffectSiteId::Worktree(WorktreeSite::AddStaging) => Some((19, 2)),
        _ => None,
    }
}

/// Every entry the inventory needs, built through the format so that a
/// fixture the format would refuse cannot be the thing the bijection
/// passes on.
fn self_test_registry(host: Host) -> Vec<RegistryEntry> {
    let mut registry = FaultRegistry::new();
    for site in self_test_inventory() {
        if !site.scope().is_claimed() {
            continue;
        }
        if site.skipped_on_fast_path() {
            // Additive, not instead of: the no-execution record goes in
            // *and* the site carries the ordinary entries every claimed
            // site carries.
            registry
                .insert(no_execution_entry(site))
                .expect("a no-execution record for a site a fast sequence skips");
        }
        for phase in [EntryPhase::Before, EntryPhase::After] {
            registry
                .insert(hook_entry(site, phase))
                .expect("hook entry");
        }
        for point in site.sub_effects() {
            if !point.platform().required_on(host) {
                continue;
            }
            for mode in point.modes() {
                registry
                    .insert(hook_entry(
                        site,
                        EntryPhase::Point {
                            point: *point,
                            mode: *mode,
                        },
                    ))
                    .expect("point entry");
            }
        }
        // A frozen sample count per site — "N frozen per site in the
        // registry" — and one class deliberately never hit.
        for class in site.residue_classes() {
            assert_eq!(*class, ResidueClass::ObjectInternal);
            let (n, internal) = sampling_for(site).expect(
                "the fixture drives only the four residue-class sites `sampling_for` names",
            );
            registry
                .insert(residue_entry(site, n, internal))
                .expect("residue entry");
        }
    }
    registry.entries().to_vec()
}

// -----------------------------------------------------------------------
// effect_sites.json and the wire forms
// -----------------------------------------------------------------------

#[test]
fn the_generated_inventory_describes_every_site_and_invents_none() {
    let export = effect_sites();
    let sites = EffectSiteId::all();
    assert_eq!(export.len(), sites.len());
    assert_eq!(export.len(), 70, "the inventory this slice ships");
    for (entry, site) in export.iter().zip(&sites) {
        // Generated *from* the enums, so every field is the enum's answer
        // and not a second copy that could disagree with it.
        assert_eq!(entry.site, *site);
        assert_eq!(entry.group, site.group());
        assert_eq!(entry.row, site.row());
        assert_eq!(entry.domain, site.row().domain());
        assert_eq!(entry.adjacent, site.adjacent());
        assert_eq!(entry.observable_orders, site.observable_orders());
        assert_eq!(entry.fault_row, site.fault_row());
        assert_eq!(entry.scope, site.scope());
        assert_eq!(entry.module, site.module());
        assert_eq!(entry.read_only, site.is_read_only());
        assert_eq!(entry.sub_effect_points.len(), site.sub_effects().len());
        for (point, expected) in entry.sub_effect_points.iter().zip(site.sub_effects()) {
            assert_eq!(point.point, *expected);
            assert_eq!(point.platform, expected.platform());
            assert_eq!(point.modes, expected.modes());
        }
        assert_eq!(entry.residue_classes.len(), site.residue_classes().len());
        for class in &entry.residue_classes {
            assert_eq!(class.label, EvidenceLabel::RecoveryProven);
            assert_eq!(class.classified_as, ObjectResidue::Internal);
            assert_eq!(class.elements, site.residue_elements());
        }
    }

    // The document itself: a real JSON array of objects that names the
    // sites by their dotted names and round-trips.
    let json = effect_sites_json().expect("the inventory serializes");
    assert!(
        json.contains(r#""site": "RunDir.PublishCommitRecord""#),
        "{json:.400}"
    );
    assert!(json.contains(r#""row": "r21""#));
    assert!(json.contains(r#""point": "sync_prefix""#));
    assert!(json.contains(r#""class": "object_internal""#));
    assert!(json.contains(r#""label": "recovery_proven""#));
    let back: Vec<EffectSiteExport> =
        serde_json::from_str(&json).expect("the inventory round-trips");
    assert_eq!(back, export);

    // Every group, every row, both claimed scopes and the legacy one, and
    // both adjacency directions appear, so the document is a description
    // of the whole inventory rather than of one corner of it.
    let groups: BTreeSet<FunnelGroup> = export.iter().map(|entry| entry.group).collect();
    assert_eq!(groups.len(), 11);
    let rows: BTreeSet<ResourceRow> = export.iter().map(|entry| entry.row).collect();
    assert_eq!(rows.len(), 15);
    let scopes: BTreeSet<SiteScope> = export.iter().map(|entry| entry.scope).collect();
    assert_eq!(scopes.len(), 3);
    let modules: BTreeSet<&str> = export.iter().map(|entry| entry.module.as_str()).collect();
    assert_eq!(modules.len(), 7, "{modules:?}");
}

/// Every JSON pointer in `value` that addresses an object.
fn object_pointers(value: &serde_json::Value, prefix: &str, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            out.push(prefix.to_owned());
            for (key, child) in map {
                let escaped = key.replace('~', "~0").replace('/', "~1");
                object_pointers(child, &format!("{prefix}/{escaped}"), out);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                object_pointers(child, &format!("{prefix}/{index}"), out);
            }
        }
        _ => {}
    }
}

#[test]
fn every_reachable_object_of_both_wire_forms_refuses_an_unknown_field() {
    // Strictness applied recursively and *proved* recursively: rather than
    // naming the types that carry `deny_unknown_fields`, this walks the
    // serialized documents and injects a key at every object node there
    // is. A type reachable only through a payload — the shape A1's review
    // found unprotected — is a node here like any other.
    let mut checked = 0;

    let inventory = serde_json::to_value(effect_sites()).expect("serialize");
    let mut pointers = Vec::new();
    object_pointers(&inventory, "", &mut pointers);
    assert!(pointers.len() > 100, "{}", pointers.len());
    for pointer in &pointers {
        let mut document = inventory.clone();
        document
            .pointer_mut(pointer)
            .and_then(serde_json::Value::as_object_mut)
            .expect("an object pointer addresses an object")
            .insert("upstroke_unknown_probe".to_owned(), serde_json::json!(1));
        assert!(
            serde_json::from_value::<Vec<EffectSiteExport>>(document).is_err(),
            "effect_sites.json accepted an unknown field at `{pointer}`"
        );
        checked += 1;
    }

    // The registry's own document, built to contain every variant that has
    // an object form: all five phases, all three evidence shapes, both
    // orders, and a residue entry with its synthetic and sampling records.
    let mut entries = self_test_registry(Host::current());
    entries.push(hook_entry(
        EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        EntryPhase::Point {
            point: SubEffectPoint::IdUnread,
            mode: InjectionMode::Kill,
        },
    ));
    let shapes: BTreeSet<String> = entries
        .iter()
        .map(|entry| format!("{}", entry.phase))
        .collect();
    assert!(shapes.len() >= 5, "{shapes:?}");
    let registry = serde_json::to_value(&entries).expect("serialize");
    let mut pointers = Vec::new();
    object_pointers(&registry, "", &mut pointers);
    assert!(pointers.len() > 60, "{}", pointers.len());
    for pointer in &pointers {
        let mut document = registry.clone();
        document
            .pointer_mut(pointer)
            .and_then(serde_json::Value::as_object_mut)
            .expect("an object pointer addresses an object")
            .insert("upstroke_unknown_probe".to_owned(), serde_json::json!(1));
        assert!(
            serde_json::from_value::<Vec<RegistryEntry>>(document).is_err(),
            "registry.json accepted an unknown field at `{pointer}`"
        );
        checked += 1;
    }

    // The coverage record the harness produces is the third document a
    // gate attaches, and it is walked too.
    let mut harness = HookHarness::new();
    for site in self_test_inventory() {
        if site.skipped_on_fast_path() || !site.scope().is_claimed() {
            continue;
        }
        drive(&mut harness, site, Host::current());
    }
    let coverage = serde_json::to_value(harness.coverage()).expect("serialize");
    let mut pointers = Vec::new();
    object_pointers(&coverage, "", &mut pointers);
    assert!(pointers.len() > 20, "{}", pointers.len());
    for pointer in &pointers {
        let mut document = coverage.clone();
        document
            .pointer_mut(pointer)
            .and_then(serde_json::Value::as_object_mut)
            .expect("an object pointer addresses an object")
            .insert("upstroke_unknown_probe".to_owned(), serde_json::json!(1));
        assert!(
            serde_json::from_value::<Vec<Observation>>(document).is_err(),
            "the coverage record accepted an unknown field at `{pointer}`"
        );
        checked += 1;
    }

    assert!(checked > 200, "only {checked} object paths were probed");
}

#[test]
fn the_wire_form_refuses_an_entry_naming_a_site_the_enums_do_not_declare() {
    // `completeness_rule`: "entries for sites absent from the enums are
    // refused". In Rust the type says so; on the wire, this does.
    let entries = vec![hook_entry(
        EffectSiteId::Event(EventSite::AppendFirst),
        EntryPhase::Before,
    )];
    let json = serde_json::to_string(&entries).expect("serialize");
    assert!(json.contains(r#""site":"Event.AppendFirst""#), "{json}");
    let back: Vec<RegistryEntry> = serde_json::from_str(&json).expect("round-trips");
    assert_eq!(back, entries);

    for invented in [
        "Event.AppendSecond",
        "Ledger.Append",
        "Event.appendfirst",
        "Event.AppendFirst.Written",
    ] {
        let forged = json.replace("Event.AppendFirst", invented);
        assert_ne!(forged, json);
        let error = serde_json::from_str::<Vec<RegistryEntry>>(&forged)
            .expect_err("a site no enum declares");
        assert!(error.to_string().contains(invented), "{error}");
    }
    // The same for the generated inventory.
    let inventory = effect_sites_json().expect("serialize");
    let forged = inventory.replace("Lock.ObserveCleanupHold", "Lock.ObserveCleanupLease");
    assert!(serde_json::from_str::<Vec<EffectSiteExport>>(&forged).is_err());
}

#[test]
fn the_coverage_record_round_trips_and_names_its_phases() {
    let host = Host::current();
    let harness = self_test_harness(host);
    let json = serde_json::to_string(harness.coverage()).expect("serialize");
    let back: Vec<Observation> = serde_json::from_str(&json).expect("round-trips");
    assert_eq!(back, harness.coverage());
    assert!(json.contains(r#""phase":"before""#), "{json:.300}");
    assert!(json.contains(r#""phase":"after""#));
    assert!(
        json.contains(r#""point":{"point":"sync_prefix","mode":"error_return"}"#),
        "{json}"
    );
    // Nothing in the record can name a residue class: the type has no
    // variant for one, which is the first half of "a residue class is
    // never counted as an executed hook".
    assert!(!json.contains("residue"), "{json}");
    assert!(!json.contains("object_internal"), "{json}");
}
