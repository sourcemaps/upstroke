use super::*;

#[test]
fn a_pruning_sites_after_phase_records_the_objects_it_released() {
    // `structure`: "the pruning sites' after-phase entries record the
    // released objects as R27 residue". The framework shipped with one
    // `After | Point => vec![self.row()]` arm, so the packet-required entry
    // was *refused* and the wrong one — a removed worktree still held by
    // R9 — was the only one the format would take.
    let removed = EffectSiteId::Worktree(WorktreeSite::Remove);
    assert_eq!(removed.row(), ResourceRow::R9, "the row it accounted for");
    assert_eq!(
        removed.expected_rows(EntryPhase::After),
        vec![ResourceRow::R27],
        "a forced removal releases its index-referenced objects and keeps nothing"
    );

    let mut entry = hook_entry(removed, EntryPhase::After);
    validate_entry(&entry).expect("the packet-required released-object entry");
    entry.expected_residue.rows = vec![removed.row()];
    assert!(
        matches!(
            validate_entry(&entry),
            Err(RegistryError::WrongResidueRows { .. })
        ),
        "a removed worktree is still accounted for by the row it no longer occupies"
    );

    // Every pruning site the packet names, and only those: `Worktree.Remove`
    // and `Worktree.RemoveStaging`, `Snapshot.Remove`, and `Ref.Delete*`.
    let released: BTreeSet<String> = EffectSiteId::all()
        .into_iter()
        .filter(|site| site.after_effect() == AfterEffect::Released)
        .map(|site| site.name())
        .collect();
    assert_eq!(
        released,
        BTreeSet::from([
            "Worktree.Remove".to_owned(),
            "Worktree.RemoveStaging".to_owned(),
            "Snapshot.Remove".to_owned(),
            "Ref.DeleteCandidatesRef".to_owned(),
            "Ref.DeleteCandidatePin".to_owned(),
            "Ref.DeletePreparedPin".to_owned(),
        ])
    );
    for site in EffectSiteId::all() {
        if site.after_effect() != AfterEffect::Released {
            continue;
        }
        assert_eq!(
            site.expected_rows(EntryPhase::After),
            vec![ResourceRow::R27],
            "{site}"
        );
        assert_eq!(
            site.semantics(EntryPhase::After).artifact,
            ResidueArtifact::Released,
            "{site}"
        );
    }
}

#[test]
fn both_commit_tree_sites_leave_an_unrecorded_id_at_r27() {
    // "IdUnread for the two commit-tree sites (hook; R27 object without a
    // recorded id)". Both, and stated rather than inherited from `row()`:
    // `row()` is R27 for both today, which is exactly why moving one of
    // them to R24 survived the suite.
    let id_unread = EntryPhase::Point {
        point: SubEffectPoint::IdUnread,
        mode: InjectionMode::Kill,
    };
    let sites: Vec<EffectSiteId> = EffectSiteId::all()
        .into_iter()
        .filter(|site| site.sub_effects().contains(&SubEffectPoint::IdUnread))
        .collect();
    assert_eq!(
        sites,
        vec![
            EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
            EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        ],
        "the two the packet names, in inventory order"
    );
    for site in sites {
        assert_eq!(
            site.expected_rows(id_unread),
            vec![ResourceRow::R27],
            "{site}"
        );
        let semantics = site.semantics(id_unread);
        assert_eq!(semantics.artifact, ResidueArtifact::IdNotRecorded, "{site}");
        assert_eq!(
            semantics.action,
            site.semantics(EntryPhase::Before).action,
            "{site}: \"resume action = the before-phase action\""
        );
        let mut entry = hook_entry(site, id_unread);
        validate_entry(&entry).expect("the packet's own entry");
        entry.expected_residue.rows = vec![ResourceRow::R24];
        assert!(matches!(
            validate_entry(&entry),
            Err(RegistryError::WrongResidueRows { .. })
        ));
    }
}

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
const AFTER_EFFECT_ORACLE: &[(&str, AfterEffect)] = &[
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
const BEFORE_STATE_ORACLE: &[(&str, BeforeState)] = &[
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
enum OracleRows {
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
    fn rows(self, site_row: ResourceRow) -> Vec<ResourceRow> {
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
const POINT_ORACLE: &[(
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

#[test]
fn the_residue_and_recovery_authority_is_exhaustive_and_says_what_the_packet_says() {
    // The class this test is against, not the three symptoms of it: before
    // the typed authority, `expected_rows` answered `vec![self.row()]` for
    // the after phase and every point of every site, `expected_residue.detail`
    // was read by nothing at all, and `resume_action` had to be non-blank
    // and, for two phases out of five, equal to another entry's string.
    // Three fields, one of them partly wrong and two of them unchecked, and
    // no per-site statement anywhere the compiler could see.
    //
    // So: every site, every phase, against a table written by name.

    // (1) The after-phase oracle is total over the inventory and agrees
    //     with the enums. Totality first: an oracle that silently omitted
    //     a site would let production answer for it unchallenged.
    let inventory: BTreeSet<String> = EffectSiteId::all()
        .into_iter()
        .map(|site| site.name())
        .collect();
    let oracle: BTreeMap<&str, AfterEffect> = AFTER_EFFECT_ORACLE.iter().copied().collect();
    assert_eq!(
        oracle.len(),
        AFTER_EFFECT_ORACLE.len(),
        "the oracle names a site twice"
    );
    assert_eq!(
        oracle
            .keys()
            .map(|name| (*name).to_owned())
            .collect::<BTreeSet<String>>(),
        inventory,
        "the oracle and the enums disagree about what the inventory is"
    );
    assert_eq!(oracle.len(), INVENTORY_SIZE);
    for site in EffectSiteId::all() {
        assert_eq!(
            site.after_effect(),
            oracle
                .get(site.name().as_str())
                .copied()
                .expect("the oracle is total over the inventory, asserted above"),
            "{site}'s after phase"
        );
    }

    // (1b) The before-phase oracle, the same way and to the same standard.
    let before_oracle: BTreeMap<&str, BeforeState> = BEFORE_STATE_ORACLE.iter().copied().collect();
    assert_eq!(
        before_oracle.len(),
        BEFORE_STATE_ORACLE.len(),
        "the before-state oracle names a site twice"
    );
    assert_eq!(
        before_oracle
            .keys()
            .map(|name| (*name).to_owned())
            .collect::<BTreeSet<String>>(),
        inventory,
        "the before-state oracle and the enums disagree about what the inventory is"
    );
    assert_eq!(before_oracle.len(), INVENTORY_SIZE);
    for site in EffectSiteId::all() {
        assert_eq!(
            site.before_state(),
            before_oracle
                .get(site.name().as_str())
                .copied()
                .expect("the oracle is total over the inventory, asserted above"),
            "{site}'s before phase"
        );
    }
    // All three classifications occur, and none is a rounding error: an
    // oracle that said `Absent` for sixty-nine sites would restate the
    // defect and pass, and one that collapsed the two non-empty answers
    // would restate PR3-ST07-014's.
    let count = |state: BeforeState| {
        EffectSiteId::all()
            .into_iter()
            .filter(|site| site.before_state() == state)
            .count()
    };
    let (absent, precursor, present) = (
        count(BeforeState::Absent),
        count(BeforeState::PrecursorDurable),
        count(BeforeState::Present),
    );
    assert_eq!(
        present, 21,
        "the sites whose primitive acts on something already durable"
    );
    assert_eq!(
        precursor, 8,
        "the second halves of the two-step pairs the packet names as pairs"
    );
    assert_eq!(absent, 41);
    assert_eq!(absent + precursor + present, EffectSiteId::all().len());
    // The two non-empty classifications name the same row and must not
    // carry the same words, or the third classification is decoration.
    assert_ne!(
        ResidueArtifact::PrecursorDurable.detail(),
        ResidueArtifact::TargetIntact.detail()
    );
    assert_ne!(
        ResidueArtifact::PrecursorDurable.detail(),
        ResidueArtifact::Nothing.detail()
    );
    // And every site classified `PrecursorDurable` is the second half of a
    // pair whose first half is a site of the same group and the same row,
    // classified `Absent`. A site with no such partner is not a two-step
    // protocol and does not belong here.
    for site in EffectSiteId::all() {
        if site.before_state() != BeforeState::PrecursorDurable {
            continue;
        }
        assert!(
            EffectSiteId::all().into_iter().any(|other| {
                other != site
                    && other.group() == site.group()
                    && other.row() == site.row()
                    && other.before_state() == BeforeState::Absent
                    && other.after_effect() == AfterEffect::Referenced
            }),
            "{site} claims a durable precursor and no site of its group and row makes one"
        );
    }
    // And it is *not* `after_effect` wearing a second name. If it were, a
    // mutation of one table would move the other and no test between them
    // could see it. Two sites separate them in each direction.
    let cas = EffectSiteId::Ref(RefSite::CompareAndSwapIntegration);
    assert_eq!(cas.after_effect(), AfterEffect::Referenced);
    assert_eq!(cas.before_state(), BeforeState::Present);
    let add = EffectSiteId::Worktree(WorktreeSite::Add);
    assert_eq!(add.after_effect(), AfterEffect::Referenced);
    assert_eq!(add.before_state(), BeforeState::PrecursorDurable);
    let intent = EffectSiteId::Worktree(WorktreeSite::WriteIntent);
    assert_eq!(intent.after_effect(), AfterEffect::Referenced);
    assert_eq!(intent.before_state(), BeforeState::Absent);
    let verify = EffectSiteId::Worktree(WorktreeSite::Verify);
    assert_eq!(verify.after_effect(), AfterEffect::NoEffect);
    assert_eq!(
        verify.before_state(),
        BeforeState::Absent,
        "a read-only observation performs nothing at either phase"
    );
    for state in [
        BeforeState::Absent,
        BeforeState::PrecursorDurable,
        BeforeState::Present,
    ] {
        assert!(
            EffectSiteId::all().into_iter().any(|site| {
                site.after_effect() == AfterEffect::Referenced && site.before_state() == state
            }),
            "the `Referenced` after-effect class does not reach {state:?}, so one table could \
                 be determining the other"
        );
    }
    // Every class is exercised by some site, so no arm of the enum is
    // asserted only against itself.
    for effect in [
        AfterEffect::NoEffect,
        AfterEffect::Referenced,
        AfterEffect::Unreferenced,
        AfterEffect::Released,
        AfterEffect::Removed,
        AfterEffect::MomentaryHold,
    ] {
        assert!(
            EffectSiteId::all()
                .into_iter()
                .any(|site| site.after_effect() == effect),
            "{effect:?} classifies no site"
        );
    }
    // `NoEffect` is exactly the read-only claim, from the other direction.
    for site in EffectSiteId::all() {
        assert_eq!(
            site.after_effect() == AfterEffect::NoEffect,
            site.is_read_only(),
            "{site}"
        );
    }

    // (2) The point oracle, over the whole (point, mode) product. Two
    //     probe rows, not one: a table that answered `vec![site_row]`
    //     everywhere would satisfy a single-probe check for every point
    //     whose oracle answer happens to be `SiteRow`, and the containment
    //     answers are exactly the ones that must *not* move with the site.
    assert_eq!(
        POINT_ORACLE.len(),
        SubEffectPoint::ALL.len() * InjectionMode::ALL.len(),
        "the point oracle is not total over the product"
    );
    for (point, mode, rows, artifact, action) in POINT_ORACLE.iter().copied() {
        for probe_row in [ResourceRow::R21, ResourceRow::R22] {
            assert_eq!(
                point.residue_rows(probe_row),
                rows.rows(probe_row),
                "{point}'s residue rows at a site whose row is {probe_row}"
            );
        }
        assert_eq!(
            point.residue_artifact(mode),
            artifact,
            "{point}/{mode:?}'s artifact"
        );
        assert_eq!(
            point.resume_action(mode),
            action,
            "{point}/{mode:?}'s resume action"
        );
    }
    // The four answers all occur, so no arm of the oracle is asserted only
    // against itself, and each occurs where the packet puts it.
    let probe_row = ResourceRow::R21;
    let answering = |rows: Vec<ResourceRow>| -> Vec<SubEffectPoint> {
        SubEffectPoint::ALL
            .iter()
            .copied()
            .filter(|point| point.residue_rows(probe_row) == rows)
            .collect()
    };
    assert_eq!(
        answering(vec![ResourceRow::R27]),
        vec![SubEffectPoint::IdUnread],
        "\"IdUnread ... R27 object without a recorded id\""
    );
    // `containment_sub_effects`, Windows: "a coordinator kill after any of
    // these leaves no host process".
    assert_eq!(
        answering(Vec::new()),
        vec![
            SubEffectPoint::AmbientJobJoined,
            SubEffectPoint::CreatedSuspended,
            SubEffectPoint::PrivateJobAssigned,
            SubEffectPoint::Resumed,
        ],
        "the Windows containment points"
    );
    // Unix: "leaves a group the reaper settles while holding R28".
    assert_eq!(
        answering(vec![ResourceRow::R28]),
        vec![
            SubEffectPoint::ReaperStarted,
            SubEffectPoint::PreExecPgidAndRegister,
            SubEffectPoint::Exec,
            SubEffectPoint::Registered,
        ],
        "the Unix containment points"
    );
    assert_eq!(
        answering(vec![probe_row]).len(),
        SubEffectPoint::ALL.len() - 9,
        "the append and open points"
    );
    // The platform half is not an accident of which points were listed:
    // every point that leaves no row is a Windows point and every point
    // that leaves R28 is a Unix one, stated from `platform()`.
    for point in SubEffectPoint::ALL.iter().copied() {
        match point.platform() {
            Platform::Windows => assert!(
                point.residue_rows(probe_row).is_empty(),
                "{point} is a Windows containment point and must leave no row"
            ),
            Platform::Unix => assert_eq!(
                point.residue_rows(probe_row),
                vec![ResourceRow::R28],
                "{point} is a Unix containment point and must leave the reaper's hold"
            ),
            Platform::Any => assert!(
                !point.residue_rows(probe_row).is_empty()
                    && point.residue_rows(probe_row) != vec![ResourceRow::R28],
                "{point}"
            ),
        }
    }
    // R22 is the row for a host-process handle, and no containment point
    // leaves one: that was the shipped answer for all eight of them.
    for point in SubEffectPoint::ALL.iter().copied() {
        if point.platform() == Platform::Any {
            continue;
        }
        assert!(
            !point
                .residue_rows(ResourceRow::R22)
                .contains(&ResourceRow::R22),
            "{point} still claims the R22 handle the dying coordinator does not have"
        );
    }
    assert!(
        SubEffectPoint::ALL
            .iter()
            .any(|point| point.resume_action(InjectionMode::Kill)
                != point.resume_action(InjectionMode::ErrorReturn)),
        "no point's recovery reads the mode, so the mode is not part of the coordinate"
    );

    // (3) The phase-uniform half, over every site — stated once here
    //     because `structure` states it once.
    for site in EffectSiteId::all() {
        let before = site.semantics(EntryPhase::Before);
        match site.before_state() {
            BeforeState::Absent => {
                assert!(before.rows.is_empty(), "{site}");
                assert_eq!(before.artifact, ResidueArtifact::Nothing, "{site}");
            }
            // The two classifications that name the same row and must not
            // carry the same words: the row holds the intent, or it holds
            // the target — and only one of the two is the thing this
            // site's primitive is about to act on.
            BeforeState::PrecursorDurable => {
                assert_eq!(before.rows, vec![site.row()], "{site}");
                assert_eq!(before.artifact, ResidueArtifact::PrecursorDurable, "{site}");
            }
            BeforeState::Present => {
                assert_eq!(before.rows, vec![site.row()], "{site}");
                assert_eq!(before.artifact, ResidueArtifact::TargetIntact, "{site}");
            }
        }
        // The action is the one thing the before phase *is* uniform in,
        // and it has to stay that way: `resumes_as_before` binds two other
        // phases to it.
        assert_eq!(before.action, ResumeAction::ResumeUnperformed, "{site}");

        let none = site.semantics(EntryPhase::NoExecution);
        assert!(none.rows.is_empty(), "{site}");
        assert_eq!(none.artifact, ResidueArtifact::NotReached, "{site}");
        assert_eq!(none.action, ResumeAction::NotExecuted, "{site}");

        let after = site.semantics(EntryPhase::After);
        match site.after_effect() {
            AfterEffect::NoEffect => {
                assert!(after.rows.is_empty(), "{site}");
                assert_eq!(after.artifact, ResidueArtifact::NoEffectPerformed, "{site}");
                assert_eq!(after.action, ResumeAction::RepeatObservation, "{site}");
            }
            AfterEffect::Referenced => {
                assert_eq!(after.rows, vec![site.row()], "{site}");
                assert_eq!(after.artifact, ResidueArtifact::Referenced, "{site}");
                assert_eq!(after.action, ResumeAction::AdoptPerformed, "{site}");
            }
            AfterEffect::Unreferenced => {
                assert_eq!(after.rows, vec![ResourceRow::R27], "{site}");
                assert_eq!(after.artifact, ResidueArtifact::Unreferenced, "{site}");
                assert_eq!(after.action, ResumeAction::AdoptPerformed, "{site}");
            }
            AfterEffect::Released => {
                assert_eq!(after.rows, vec![ResourceRow::R27], "{site}");
                assert_eq!(after.artifact, ResidueArtifact::Released, "{site}");
                assert_eq!(after.action, ResumeAction::ReclaimReleased, "{site}");
            }
            AfterEffect::Removed => {
                assert!(after.rows.is_empty(), "{site}");
                assert_eq!(after.artifact, ResidueArtifact::Removed, "{site}");
                assert_eq!(after.action, ResumeAction::AdoptPerformed, "{site}");
            }
            AfterEffect::MomentaryHold => {
                assert!(after.rows.is_empty(), "{site}");
                assert_eq!(after.artifact, ResidueArtifact::HoldReleased, "{site}");
                assert_eq!(after.action, ResumeAction::RepeatProbe, "{site}");
            }
        }

        for class in site.residue_classes() {
            let phase = EntryPhase::Residue { class: *class };
            let semantics = site.semantics(phase);
            if site.row() == ResourceRow::R27 {
                assert_eq!(semantics.rows, vec![ResourceRow::R27], "{site}");
                assert_eq!(
                    semantics.artifact,
                    ResidueArtifact::ObjectsUnreferenced,
                    "{site}"
                );
            } else {
                assert_eq!(semantics.rows, vec![ResourceRow::R27, site.row()], "{site}");
                assert_eq!(
                    semantics.artifact,
                    ResidueArtifact::ObjectsAndAdministrativeResidue,
                    "{site}"
                );
            }
            assert_eq!(semantics.action, ResumeAction::ResumeUnperformed, "{site}");
        }

        for point in site.sub_effects() {
            for mode in InjectionMode::ALL {
                let phase = EntryPhase::Point {
                    point: *point,
                    mode: *mode,
                };
                let semantics = site.semantics(phase);
                assert_eq!(
                    semantics.rows,
                    point.residue_rows(site.row()),
                    "{site}/{phase}"
                );
                assert_eq!(
                    semantics.artifact,
                    point.residue_artifact(*mode),
                    "{site}/{phase}"
                );
                assert_eq!(
                    semantics.action,
                    point.resume_action(*mode),
                    "{site}/{phase}"
                );
            }
        }
    }

    // (4) `resumes_as_before` is the authority's own answer and not a
    //     second opinion beside it: for every phase but the before phase
    //     itself, the phase is bound to the before-phase action exactly
    //     when the authority tables that action for it.
    for site in EffectSiteId::all() {
        let before = site.semantics(EntryPhase::Before).action;
        let mut phases = vec![EntryPhase::After, EntryPhase::NoExecution];
        for class in site.residue_classes() {
            phases.push(EntryPhase::Residue { class: *class });
        }
        for point in site.sub_effects() {
            for mode in InjectionMode::ALL {
                phases.push(EntryPhase::Point {
                    point: *point,
                    mode: *mode,
                });
            }
        }
        for phase in phases {
            assert_eq!(
                phase.resumes_as_before(),
                site.semantics(phase).action == before,
                "{site}/{phase}"
            );
        }
    }

    // (5) The words are distinguishable. Validation is by string equality,
    //     so two artifacts or two actions sharing a phrase would be one
    //     claim wearing two names, and a blank one would be no claim.
    let details: BTreeSet<&str> = ResidueArtifact::ALL
        .iter()
        .map(|artifact| artifact.detail())
        .collect();
    assert_eq!(details.len(), ResidueArtifact::ALL.len());
    assert!(details.iter().all(|detail| !detail.trim().is_empty()));
    let actions: BTreeSet<&str> = ResumeAction::ALL
        .iter()
        .map(|action| action.text())
        .collect();
    assert_eq!(actions.len(), ResumeAction::ALL.len());
    assert!(actions.iter().all(|action| !action.trim().is_empty()));
    // And `ALL` is every variant of each, checked by a match rather than a
    // count that a new variant would leave behind.
    for artifact in ResidueArtifact::ALL {
        match artifact {
            ResidueArtifact::Nothing
            | ResidueArtifact::TargetIntact
            | ResidueArtifact::PrecursorDurable
            | ResidueArtifact::NotReached
            | ResidueArtifact::NoEffectPerformed
            | ResidueArtifact::Referenced
            | ResidueArtifact::Unreferenced
            | ResidueArtifact::Released
            | ResidueArtifact::Removed
            | ResidueArtifact::IdNotRecorded
            | ResidueArtifact::ObjectsUnreferenced
            | ResidueArtifact::ObjectsAndAdministrativeResidue
            | ResidueArtifact::UnsyncedBytes
            | ResidueArtifact::UnsyncedLine
            | ResidueArtifact::SyncedLine
            | ResidueArtifact::LogCreated
            | ResidueArtifact::TornTailTruncated
            | ResidueArtifact::PrefixPossiblyNonDurable
            | ResidueArtifact::NoHostProcess
            | ResidueArtifact::NoProcessSpawned
            | ResidueArtifact::ReaperHeldGroup
            | ResidueArtifact::HoldReleased => {}
        }
    }
    assert_eq!(
        ResidueArtifact::ALL
            .iter()
            .copied()
            .collect::<BTreeSet<ResidueArtifact>>()
            .len(),
        ResidueArtifact::ALL.len()
    );
    for action in ResumeAction::ALL {
        match action {
            ResumeAction::ResumeUnperformed
            | ResumeAction::NotExecuted
            | ResumeAction::AdoptPerformed
            | ResumeAction::ReclaimReleased
            | ResumeAction::RepeatObservation
            | ResumeAction::AppendErrorProtocol
            | ResumeAction::NextOpenConverges
            | ResumeAction::RefuseResumably
            | ResumeAction::AmbientHandleTerminates
            | ResumeAction::ReaperSettlesGroup
            | ResumeAction::RefuseUnspawned
            | ResumeAction::RepeatProbe => {}
        }
    }
    assert_eq!(
        ResumeAction::ALL
            .iter()
            .copied()
            .collect::<BTreeSet<ResumeAction>>()
            .len(),
        ResumeAction::ALL.len()
    );
}

#[test]
fn the_format_reads_the_detail_and_the_action_of_every_claimed_coordinate() {
    // Exhaustiveness of the *check*, not only of the table: for every
    // claimed site and every phase that site admits, a wrong detail and a
    // wrong action are each refused. A typed authority nothing consults at
    // some coordinate is the same gap in a nicer shape.
    let mut coordinates = 0;
    for site in EffectSiteId::claimed() {
        let mut phases = vec![EntryPhase::Before, EntryPhase::After];
        if site.skipped_on_fast_path() {
            phases.push(EntryPhase::NoExecution);
        }
        for class in site.residue_classes() {
            phases.push(EntryPhase::Residue { class: *class });
        }
        for point in site.sub_effects() {
            for mode in point.modes() {
                phases.push(EntryPhase::Point {
                    point: *point,
                    mode: *mode,
                });
            }
        }
        for phase in phases {
            let semantics = site.semantics(phase);
            let sound = RegistryEntry {
                site,
                phase,
                order: if phase == EntryPhase::NoExecution {
                    None
                } else {
                    only_order(site)
                },
                fault_row: site.fault_row(),
                expected_residue: ExpectedResidue {
                    rows: semantics.rows.clone(),
                    detail: semantics.artifact.detail().to_owned(),
                },
                resume_action: semantics.action.text().to_owned(),
                label: phase.required_label(),
                evidence: match phase {
                    EntryPhase::NoExecution => Evidence::NotExecuted {
                        test: "st07::oracle".to_owned(),
                        passed: true,
                        sequences: vec!["fast/seq-0".to_owned()],
                    },
                    EntryPhase::Residue { .. } => Evidence::RecoveryProven {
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
                            n: 7,
                            histogram: ClassHistogram {
                                none: 7,
                                internal: 0,
                                after: 0,
                            },
                            unclassified: 0,
                            recovered: true,
                        },
                    },
                    EntryPhase::Before | EntryPhase::After | EntryPhase::Point { .. } => {
                        Evidence::Executed {
                            test: "st07::oracle".to_owned(),
                            passed: true,
                        }
                    }
                },
            };
            validate_entry(&sound).unwrap_or_else(|error| {
                panic!("{site}/{phase} is not a well-formed coordinate: {error}")
            });

            // The rows, at every coordinate and not only at the handful
            // the witness tests name. `structure`'s three fields are
            // checked by the same sweep or the weakest of them is checked
            // by nobody: before the per-site before-phase authority
            // existed, `rows` was the only one of the three that was read
            // at all, and it still answered one value for seventy sites.
            let mut wrong_rows = sound.clone();
            wrong_rows.expected_residue.rows = if semantics.rows.is_empty() {
                vec![ResourceRow::R27]
            } else {
                Vec::new()
            };
            assert!(
                matches!(
                    validate_entry(&wrong_rows),
                    Err(RegistryError::WrongResidueRows { .. })
                ),
                "{site}/{phase} accepted ledger rows it does not leave"
            );

            let mut wrong_detail = sound.clone();
            wrong_detail.expected_residue.detail = "durable state of some kind".to_owned();
            assert!(
                matches!(
                    validate_entry(&wrong_detail),
                    Err(RegistryError::WrongResidueDetail { .. })
                ),
                "{site}/{phase} accepted a residue description it does not have"
            );

            let mut wrong_action = sound.clone();
            wrong_action.resume_action = "resume somehow".to_owned();
            assert!(
                matches!(
                    validate_entry(&wrong_action),
                    Err(RegistryError::WrongResumeAction { .. })
                ),
                "{site}/{phase} accepted a resume action the matrix does not table"
            );

            coordinates += 1;
        }
    }
    assert!(
        coordinates > 150,
        "the sweep covered {coordinates} coordinates, which is not the inventory"
    );
}

#[test]
fn the_bijection_refuses_a_hand_edited_slice_that_keys_one_coordinate_twice() {
    // `check_bijection` is documented to revalidate a bare slice because a
    // registry.json hand-edited between a gate and a review never went
    // through `insert`. `structure` keys entries by site x phase x order,
    // so two entries at one key are two answers to one question — and
    // `check_evidence` reads whichever it reaches first. Both entries below
    // are individually valid and they disagree about the evidence, which is
    // the case a first-or-last policy decides silently.
    let host = Host::current();
    let commit_tree = EffectSiteId::Object(ObjectSite::CandidateCommitTree);
    let mut entries = self_test_registry(host);
    let position = entries
        .iter()
        .position(|entry| entry.site == commit_tree && entry.phase == EntryPhase::After)
        .expect("the fixture carries an after-phase entry");
    let original = entries
        .get(position)
        .cloned()
        .expect("the position the search above returned");
    let mut second = original.clone();
    second.evidence = Evidence::Executed {
        test: "st07::a-different-test".to_owned(),
        passed: false,
    };
    assert_eq!(second.key(), original.key(), "the same key");
    assert_ne!(second, original, "and a different claim");
    validate_entry(&second).expect("individually valid");
    entries.insert(position + 1, second.clone());

    let failures = check_bijection(
        &self_test_inventory(),
        &self_test_harness(host),
        &entries,
        host,
    );
    assert!(
        failures
            .iter()
            .any(|failure| matches!(failure, BijectionFailure::DuplicateEntry { count: 2, .. })),
        "a slice keying one coordinate twice passed: {failures:#?}"
    );

    // The order the two are written in must not decide the verdict: with
    // the failing entry first, the same duplicate is reported.
    let mut reversed = self_test_registry(host);
    reversed.insert(position, second);
    let failures = check_bijection(
        &self_test_inventory(),
        &self_test_harness(host),
        &reversed,
        host,
    );
    assert!(
        failures
            .iter()
            .any(|failure| matches!(failure, BijectionFailure::DuplicateEntry { count: 2, .. })),
        "the duplicate was reported only in one written order: {failures:#?}"
    );

    // The constructor refuses it too, so the two paths agree.
    let mut registry = FaultRegistry::new();
    for entry in self_test_registry(host) {
        registry.insert(entry).expect("the fixture inserts");
    }
    let held = registry
        .get(commit_tree, EntryPhase::After, only_order(commit_tree))
        .expect("the after-phase entry")
        .clone();
    assert!(matches!(
        registry.insert(held),
        Err(RegistryError::DuplicateEntry { .. })
    ));
}

#[test]
fn the_sampling_histogram_totals_its_three_counts_and_saturates() {
    // `ClassHistogram::total` is public and this family reads it nowhere:
    // `check_evidence` deliberately sums the three fields itself in `u64`,
    // because a saturating `u32` sum agrees with an `n` of `u32::MAX`
    // whatever the histogram holds — the reproduction the
    // "a histogram whose saturating total equals n" direction carries. That
    // makes the checker's arithmetic its own and leaves this function with no
    // caller here at all, so its own behaviour is stated here.
    assert_eq!(ClassHistogram::default().total(), 0);
    assert_eq!(
        ClassHistogram {
            none: 3,
            internal: 4,
            after: 5,
        }
        .total(),
        12
    );
    // Each field is added, and none is added twice.
    for (histogram, total) in [
        (
            ClassHistogram {
                none: 1,
                internal: 0,
                after: 0,
            },
            1,
        ),
        (
            ClassHistogram {
                none: 0,
                internal: 1,
                after: 0,
            },
            1,
        ),
        (
            ClassHistogram {
                none: 0,
                internal: 0,
                after: 1,
            },
            1,
        ),
    ] {
        assert_eq!(histogram.total(), total, "{histogram:?}");
    }
    // Exact, not saturating: `total` sums three `u32`s in `u64`, so the
    // boundary case that a `u32` sum answered as `u32::MAX` (wrong by one) is
    // answered correctly. Pinned here so a return to a narrower sum fails.
    let saturated = ClassHistogram {
        none: u32::MAX,
        internal: 1,
        after: 0,
    };
    assert_eq!(saturated.total(), u64::from(u32::MAX) + 1);
    assert_eq!(
        u64::from(saturated.none) + u64::from(saturated.internal) + u64::from(saturated.after),
        u64::from(u32::MAX) + 1,
        "the sum that does not saturate is the one the bijection makes"
    );
}
