#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;

/// Every site of the inventory and what its *after* phase leaves, written
/// out by dotted name from the packet's own words rather than derived from
/// the enums.
///
/// Independent of the production table in the way that matters: production
/// classifies by variant pattern, in eleven grouped matches, and this is a
/// flat list keyed by the name the wire format uses. A production arm that
/// merges two variants, moves one between buckets, or acquires a default
/// disagrees with a row here; a site added to a group and forgotten here
/// fails the totality assertion below rather than passing unclassified.
///
/// Reading:
///
/// * `Referenced` — the site publishes something and its own `row()`
///   references it afterwards.
/// * `Unreferenced` — "unreferenced R27 for the commit-tree sites".
/// * `Released` — a pruning site: "the release of objects to R27 is never
///   a separate effect but the after-phase residue of the pruning sites
///   (Worktree.Remove, Snapshot.Remove, Ref.Delete*), whose entries record
///   it", and `effect_phases_covered`'s "worktree/staging/snapshot ...
///   removals (forced; with the objects they referenced released to R27
///   and administrative residue removed)".
/// * `Removed` — a removal with no objects to release: the row that
///   accounted for what it removed holds nothing afterwards.
/// * `NoEffect` — the four sites the design says perform no effect.
pub(super) const AFTER_EFFECT_ORACLE: &[(&str, AfterEffect)] = &[
    ("Worktree.CreateExecutionRoot", AfterEffect::Referenced),
    ("Worktree.RemoveExecutionRoot", AfterEffect::Removed),
    ("Worktree.WriteIntent", AfterEffect::Referenced),
    ("Worktree.Add", AfterEffect::Referenced),
    ("Worktree.Verify", AfterEffect::NoEffect),
    ("Worktree.Remove", AfterEffect::Released),
    ("Worktree.RemoveIntent", AfterEffect::Removed),
    ("Worktree.WriteStagingIntent", AfterEffect::Referenced),
    ("Worktree.AddStaging", AfterEffect::Referenced),
    ("Worktree.RemoveStaging", AfterEffect::Released),
    ("Worktree.RemoveStagingIntent", AfterEffect::Removed),
    ("Snapshot.WriteIntent", AfterEffect::Referenced),
    ("Snapshot.Add", AfterEffect::Referenced),
    ("Snapshot.Remove", AfterEffect::Released),
    ("Snapshot.RemoveIntent", AfterEffect::Removed),
    ("Ref.CreateIntegration", AfterEffect::Referenced),
    ("Ref.CompareAndSwapIntegration", AfterEffect::Referenced),
    ("Ref.CreateCandidates", AfterEffect::Referenced),
    ("Ref.DeleteCandidatesRef", AfterEffect::Released),
    ("Ref.PinCandidatePrepared", AfterEffect::Referenced),
    ("Ref.DeleteCandidatePin", AfterEffect::Released),
    ("Ref.PinPrepared", AfterEffect::Referenced),
    ("Ref.DeletePreparedPin", AfterEffect::Released),
    ("Object.CandidateStage", AfterEffect::Referenced),
    ("Object.CandidateWriteTree", AfterEffect::Referenced),
    ("Object.SnapshotCommitTree", AfterEffect::Unreferenced),
    ("Object.CandidateCommitTree", AfterEffect::Unreferenced),
    ("Object.ProposalCherryPick", AfterEffect::Referenced),
    ("Object.RepairMaterialize", AfterEffect::Referenced),
    ("RunDir.CreatePublicDir", AfterEffect::Referenced),
    ("RunDir.StageMarker", AfterEffect::Referenced),
    ("RunDir.PublishMarker", AfterEffect::Referenced),
    ("RunDir.RemoveMarker", AfterEffect::Removed),
    ("RunDir.CreatePrivateDir", AfterEffect::Referenced),
    ("RunDir.StageOwnerRecord", AfterEffect::Referenced),
    ("RunDir.PublishOwnerRecord", AfterEffect::Referenced),
    ("RunDir.StageCommitRecord", AfterEffect::Referenced),
    ("RunDir.PublishCommitRecord", AfterEffect::Referenced),
    ("RunDir.WritePlan", AfterEffect::Referenced),
    ("RunDir.WriteReport", AfterEffect::Referenced),
    ("RunDir.WriteQuestionPayload", AfterEffect::Referenced),
    ("RunDir.RemovePrivateHusk", AfterEffect::Removed),
    ("RunDir.RemovePublicHusk", AfterEffect::Removed),
    ("Event.OpenLog", AfterEffect::Referenced),
    ("Event.ProvePrefixStable", AfterEffect::NoEffect),
    ("Event.AppendFirst", AfterEffect::Referenced),
    ("Event.Append", AfterEffect::Referenced),
    ("Event.AppendInformational", AfterEffect::Referenced),
    ("Event.LegacyOpenLog", AfterEffect::Referenced),
    ("Event.LegacyAppend", AfterEffect::Referenced),
    ("Answer.StageWrite", AfterEffect::Referenced),
    ("Answer.PublishRename", AfterEffect::Referenced),
    ("Answer.Ingest", AfterEffect::NoEffect),
    ("Lock.AcquireRun", AfterEffect::Referenced),
    ("Lock.AcquireWorktree", AfterEffect::Referenced),
    ("Lock.ProbeCleanupExclusive", AfterEffect::MomentaryHold),
    ("Lock.Release", AfterEffect::Removed),
    ("Lock.CreateWorktreeLockFile", AfterEffect::Referenced),
    ("Lock.ObserveCleanupHold", AfterEffect::NoEffect),
    ("Report.Write", AfterEffect::Referenced),
    ("Process.Spawn", AfterEffect::Referenced),
    ("Process.Terminate", AfterEffect::Removed),
    ("Container.WriteIntent", AfterEffect::Referenced),
    ("Container.Create", AfterEffect::Referenced),
    ("Container.Start", AfterEffect::Referenced),
    ("Container.MountGitView", AfterEffect::Referenced),
    ("Container.Stop", AfterEffect::Referenced),
    ("Container.Remove", AfterEffect::Removed),
    ("Container.UnmountGitView", AfterEffect::Removed),
    ("Container.RemoveIntent", AfterEffect::Removed),
];

/// Every site and the before-phase state the packet gives it, written by
/// name.
///
/// PR3-ST07-011's witness table. A second, independent statement of
/// `before_state()` — not a derivation from it and not a derivation from
/// `after_effect()` either, which is why it is a literal list of seventy
/// names rather than a rule. The shipped authority answered "nothing is
/// durable" for all seventy, which is a rule that is right for forty-nine
/// of them and inverts the registry's verdict on the other twenty-one.
///
/// The twenty-one are every removal and release, plus the two in-place
/// replacements the fault matrix puts after an artifact that exists:
/// `Ref.CompareAndSwapIntegration` (T-FAST reads the head H before the CAS)
/// and `Container.Start`/`Container.Stop` (T-CONTAINER: "container created
/// ... and verified; docker start issued; ... the invocation running").
pub(super) const BEFORE_STATE_ORACLE: &[(&str, BeforeState)] = &[
    ("Worktree.CreateExecutionRoot", BeforeState::Absent),
    ("Worktree.RemoveExecutionRoot", BeforeState::Present),
    ("Worktree.WriteIntent", BeforeState::Absent),
    ("Worktree.Add", BeforeState::PrecursorDurable),
    ("Worktree.Verify", BeforeState::Absent),
    ("Worktree.Remove", BeforeState::Present),
    ("Worktree.RemoveIntent", BeforeState::Present),
    ("Worktree.WriteStagingIntent", BeforeState::Absent),
    ("Worktree.AddStaging", BeforeState::PrecursorDurable),
    ("Worktree.RemoveStaging", BeforeState::Present),
    ("Worktree.RemoveStagingIntent", BeforeState::Present),
    ("Snapshot.WriteIntent", BeforeState::Absent),
    ("Snapshot.Add", BeforeState::PrecursorDurable),
    ("Snapshot.Remove", BeforeState::Present),
    ("Snapshot.RemoveIntent", BeforeState::Present),
    ("Ref.CreateIntegration", BeforeState::Absent),
    ("Ref.CompareAndSwapIntegration", BeforeState::Present),
    ("Ref.CreateCandidates", BeforeState::Absent),
    ("Ref.DeleteCandidatesRef", BeforeState::Present),
    ("Ref.PinCandidatePrepared", BeforeState::Absent),
    ("Ref.DeleteCandidatePin", BeforeState::Present),
    ("Ref.PinPrepared", BeforeState::Absent),
    ("Ref.DeletePreparedPin", BeforeState::Present),
    ("Object.CandidateStage", BeforeState::Absent),
    ("Object.CandidateWriteTree", BeforeState::Absent),
    ("Object.SnapshotCommitTree", BeforeState::Absent),
    ("Object.CandidateCommitTree", BeforeState::Absent),
    ("Object.ProposalCherryPick", BeforeState::Absent),
    ("Object.RepairMaterialize", BeforeState::Absent),
    ("RunDir.CreatePublicDir", BeforeState::Absent),
    ("RunDir.StageMarker", BeforeState::Absent),
    ("RunDir.PublishMarker", BeforeState::PrecursorDurable),
    ("RunDir.RemoveMarker", BeforeState::Present),
    ("RunDir.CreatePrivateDir", BeforeState::Absent),
    ("RunDir.StageOwnerRecord", BeforeState::Absent),
    ("RunDir.PublishOwnerRecord", BeforeState::PrecursorDurable),
    ("RunDir.StageCommitRecord", BeforeState::Absent),
    ("RunDir.PublishCommitRecord", BeforeState::PrecursorDurable),
    ("RunDir.WritePlan", BeforeState::Absent),
    ("RunDir.WriteReport", BeforeState::Absent),
    ("RunDir.WriteQuestionPayload", BeforeState::Absent),
    ("RunDir.RemovePrivateHusk", BeforeState::Present),
    ("RunDir.RemovePublicHusk", BeforeState::Present),
    ("Event.OpenLog", BeforeState::Absent),
    ("Event.ProvePrefixStable", BeforeState::Absent),
    ("Event.AppendFirst", BeforeState::Absent),
    ("Event.Append", BeforeState::Absent),
    ("Event.AppendInformational", BeforeState::Absent),
    ("Event.LegacyOpenLog", BeforeState::Absent),
    ("Event.LegacyAppend", BeforeState::Absent),
    ("Answer.StageWrite", BeforeState::Absent),
    ("Answer.PublishRename", BeforeState::PrecursorDurable),
    ("Answer.Ingest", BeforeState::Absent),
    ("Lock.AcquireRun", BeforeState::Absent),
    ("Lock.AcquireWorktree", BeforeState::Absent),
    ("Lock.ProbeCleanupExclusive", BeforeState::Absent),
    ("Lock.Release", BeforeState::Present),
    ("Lock.CreateWorktreeLockFile", BeforeState::Absent),
    ("Lock.ObserveCleanupHold", BeforeState::Absent),
    ("Report.Write", BeforeState::Absent),
    ("Process.Spawn", BeforeState::Absent),
    ("Process.Terminate", BeforeState::Present),
    ("Container.WriteIntent", BeforeState::Absent),
    ("Container.Create", BeforeState::PrecursorDurable),
    ("Container.Start", BeforeState::Present),
    ("Container.MountGitView", BeforeState::Absent),
    ("Container.Stop", BeforeState::Present),
    ("Container.Remove", BeforeState::Present),
    ("Container.UnmountGitView", BeforeState::Present),
    ("Container.RemoveIntent", BeforeState::Present),
];

/// The rows a fault at a point leaves holding something, as the packet
/// states them and not as `residue_rows` computes them.
///
/// Four answers, which is the point: the predecessor of `residue_rows`
/// returned the site's own row for thirteen of the fifteen points, and the
/// oracle that checked it recorded only a `bool` for "R27 or the site row"
/// — so it could not have expressed, let alone caught, a containment point
/// claiming R22 while its own artifact said the coordinator left no host
/// process at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OracleRows {
    /// The row the site's own `row()` names.
    SiteRow,
    /// R27 and nothing else.
    R27,
    /// R28 and nothing else — a surviving Unix reaper's cleanup hold (or a
    /// surviving engine `git update-ref` child's, which holds the same lease).
    R28,
    /// No row at all.
    NoRow,
}

impl OracleRows {
    /// The rows this answer names at a site whose own row is `site_row`.
    pub(super) fn rows(self, site_row: ResourceRow) -> Vec<ResourceRow> {
        match self {
            Self::SiteRow => vec![site_row],
            Self::R27 => vec![ResourceRow::R27],
            Self::R28 => vec![ResourceRow::R28],
            Self::NoRow => Vec::new(),
        }
    }
}

/// Every `(point, mode)` and the semantics the packet gives it: the rows
/// the residue sits at, the artifact, and the tabled recovery.
///
/// Total over the whole product, not only the pairs
/// [`SubEffectPoint::modes`] admits, because
/// [`SubEffectPoint::resume_action`] is.
pub(super) const POINT_ORACLE: &[(
    SubEffectPoint,
    InjectionMode,
    OracleRows,
    ResidueArtifact,
    ResumeAction,
)] = &[
    (
        SubEffectPoint::IdUnread,
        InjectionMode::Kill,
        OracleRows::R27,
        ResidueArtifact::IdNotRecorded,
        ResumeAction::ResumeUnperformed,
    ),
    (
        SubEffectPoint::IdUnread,
        InjectionMode::ErrorReturn,
        OracleRows::R27,
        ResidueArtifact::IdNotRecorded,
        ResumeAction::ResumeUnperformed,
    ),
    (
        SubEffectPoint::Written,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::UnsyncedBytes,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::Written,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::UnsyncedBytes,
        ResumeAction::AppendErrorProtocol,
    ),
    (
        SubEffectPoint::WrittenFull,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::UnsyncedLine,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::WrittenFull,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::UnsyncedLine,
        ResumeAction::AppendErrorProtocol,
    ),
    (
        SubEffectPoint::Synced,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::SyncedLine,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::Synced,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::SyncedLine,
        ResumeAction::AppendErrorProtocol,
    ),
    (
        SubEffectPoint::Create,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::LogCreated,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::Create,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::LogCreated,
        ResumeAction::RefuseResumably,
    ),
    (
        SubEffectPoint::TruncateTornTail,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::TornTailTruncated,
        ResumeAction::NextOpenConverges,
    ),
    (
        SubEffectPoint::TruncateTornTail,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::TornTailTruncated,
        ResumeAction::RefuseResumably,
    ),
    (
        SubEffectPoint::SyncPrefix,
        InjectionMode::Kill,
        OracleRows::SiteRow,
        ResidueArtifact::PrefixPossiblyNonDurable,
        ResumeAction::RefuseResumably,
    ),
    (
        SubEffectPoint::SyncPrefix,
        InjectionMode::ErrorReturn,
        OracleRows::SiteRow,
        ResidueArtifact::PrefixPossiblyNonDurable,
        ResumeAction::RefuseResumably,
    ),
    (
        SubEffectPoint::AmbientJobJoined,
        InjectionMode::Kill,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::AmbientJobJoined,
        InjectionMode::ErrorReturn,
        OracleRows::NoRow,
        ResidueArtifact::NoProcessSpawned,
        ResumeAction::RefuseUnspawned,
    ),
    (
        SubEffectPoint::CreatedSuspended,
        InjectionMode::Kill,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::CreatedSuspended,
        InjectionMode::ErrorReturn,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::PrivateJobAssigned,
        InjectionMode::Kill,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::PrivateJobAssigned,
        InjectionMode::ErrorReturn,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::Resumed,
        InjectionMode::Kill,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::Resumed,
        InjectionMode::ErrorReturn,
        OracleRows::NoRow,
        ResidueArtifact::NoHostProcess,
        ResumeAction::AmbientHandleTerminates,
    ),
    (
        SubEffectPoint::ReaperStarted,
        InjectionMode::Kill,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::ReaperStarted,
        InjectionMode::ErrorReturn,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::PreExecPgidAndRegister,
        InjectionMode::Kill,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::PreExecPgidAndRegister,
        InjectionMode::ErrorReturn,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::Exec,
        InjectionMode::Kill,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::Exec,
        InjectionMode::ErrorReturn,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::Registered,
        InjectionMode::Kill,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
    (
        SubEffectPoint::Registered,
        InjectionMode::ErrorReturn,
        OracleRows::R28,
        ResidueArtifact::ReaperHeldGroup,
        ResumeAction::ReaperSettlesGroup,
    ),
];
