#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
use super::oracles::{AFTER_EFFECT_ORACLE, BEFORE_STATE_ORACLE, POINT_ORACLE};

pub(super) fn the_residue_and_recovery_authority_is_exhaustive_and_says_what_the_packet_says() {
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
