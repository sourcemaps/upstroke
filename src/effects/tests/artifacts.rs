#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;

use crate::topology::effects::{
    ContainerSite, EffectSiteId, RunDirSite, SnapshotSite, WorktreeSite,
};

pub(super) fn artifact_content(text: &str) -> String {
    text.replace("\r\n", "\n")
}

pub(super) fn funnel_module_record() -> String {
    let mut disagreements = Vec::new();
    for site in EffectSiteId::all() {
        let inventory = site.module();
        let actual = funnel_module(site);
        if inventory != actual {
            disagreements.push(serde_json::json!({
                "site": site.name(),
                "group": site.group().name(),
                "inventory_module": inventory,
                "funnel_module": actual,
            }));
        }
    }
    format!(
        "{}\n",
        serde_json::to_string_pretty(&serde_json::json!({
            "note": "PR5-CONF-018. effect_sites.json's `module` column is \
                     EffectSiteId::module(), which is PR3's frozen answer and the \
                     packet's -- mechanism (2) places the answer funnels in \
                     src/interaction.rs. PR5 lane B put those three funnel BODIES in \
                     src/rundir.rs and left interaction::{write_question, write_answer, \
                     read_answer} as delegations. Both files are allowlisted funnel \
                     modules and enforcement is unchanged either way, so Fable ruled \
                     this a preference and Sol a low defect; what is not a matter of \
                     taste is that a gate-attached artifact stated something untrue of \
                     this tree with nothing checked in saying otherwise. The generator \
                     is src/topology/effects.rs, frozen, so the column is corrected \
                     here rather than in place, and the funnel bodies are NOT moved. \
                     PR10 (PR3-REPORT-DOUBLE-NAME): `Report.Write` names the same \
                     report.json as `RunDir.WriteReport`, and ST-07's full-inventory \
                     bijection executes both names around the one write in \
                     rundir::write_report; its inventory module, src/util.rs, still \
                     holds the write primitive and no funnel. \
                     PR #624 (workspace_manager split): the 29 Worktree, Snapshot, \
                     Ref, and Object funnel bodies moved from the declared facade \
                     src/workspace_manager.rs into five allowlisted [[funnel]] \
                     children (root.rs, intents.rs, worktree_ops.rs, refs.rs, \
                     objects.rs); each site's actual funnel file is recorded here. \
                     rundir split: the 20 RunDir and Lock funnel bodies (declared \
                     at src/rundir.rs), the 3 Answer funnel bodies (declared at \
                     src/interaction.rs), and Report.Write (declared at \
                     src/util.rs) now live in five allowlisted [[funnel]] children \
                     of src/rundir/ (publication.rs, report.rs, husks.rs, \
                     answers.rs, locks.rs); each site's actual funnel file is \
                     recorded here. \
                     container split: the 8 Container funnel bodies (declared at \
                     src/runner/container.rs) now live in two allowlisted [[funnel]] \
                     children of src/runner/container/ (intent_store.rs for \
                     WriteIntent and RemoveIntent; ops.rs for Create, Start, \
                     MountGitView, Stop, Remove, and UnmountGitView); each site's \
                     actual funnel file is recorded here.",
            "sites_checked": EffectSiteId::all().len(),
            "disagreements": disagreements,
        }))
        .expect("the funnel-module record serializes")
    )
}

pub(super) fn funnel_module(site: EffectSiteId) -> &'static str {
    match site {
        EffectSiteId::Worktree(
            WorktreeSite::CreateExecutionRoot | WorktreeSite::RemoveExecutionRoot,
        ) => "src/workspace_manager/root.rs",
        EffectSiteId::Worktree(
            WorktreeSite::WriteIntent
            | WorktreeSite::RemoveIntent
            | WorktreeSite::WriteStagingIntent
            | WorktreeSite::RemoveStagingIntent,
        )
        | EffectSiteId::Snapshot(SnapshotSite::WriteIntent | SnapshotSite::RemoveIntent) => {
            "src/workspace_manager/intents.rs"
        }
        EffectSiteId::Worktree(
            WorktreeSite::Add
            | WorktreeSite::Verify
            | WorktreeSite::Remove
            | WorktreeSite::AddStaging
            | WorktreeSite::RemoveStaging,
        )
        | EffectSiteId::Snapshot(SnapshotSite::Add | SnapshotSite::Remove) => {
            "src/workspace_manager/worktree_ops.rs"
        }
        EffectSiteId::Ref(_) => "src/workspace_manager/refs.rs",
        EffectSiteId::Object(_) => "src/workspace_manager/objects.rs",
        EffectSiteId::RunDir(RunDirSite::WriteReport) | EffectSiteId::Report(_) => {
            "src/rundir/report.rs"
        }
        EffectSiteId::RunDir(RunDirSite::RemovePrivateHusk | RunDirSite::RemovePublicHusk) => {
            "src/rundir/husks.rs"
        }
        EffectSiteId::RunDir(_) => "src/rundir/publication.rs",
        EffectSiteId::Answer(_) => "src/rundir/answers.rs",
        EffectSiteId::Lock(_) => "src/rundir/locks.rs",
        EffectSiteId::Container(ContainerSite::WriteIntent | ContainerSite::RemoveIntent) => {
            "src/runner/container/intent_store.rs"
        }
        EffectSiteId::Container(_) => "src/runner/container/ops.rs",
        _ => site.module(),
    }
}

pub(super) const SITES_WITHOUT_A_FUNNEL: &[&str] = &[];

pub(super) const SAMPLING_N: u32 = 8;

pub(super) fn residue_record() -> String {
    let mut sites = Vec::new();
    for site in EffectSiteId::all() {
        if site.residue_classes().is_empty() {
            continue;
        }
        sites.push(serde_json::json!({
            "site": site.name(),
            "group": site.group().name(),
            "row": site.row(),
            "module": site.module(),
            "sampling_n": SAMPLING_N,
            "classes": site
                .residue_classes()
                .iter()
                .map(|class| serde_json::json!({
                    "class": class,
                    "label": class.label(),
                    "classified_as": class.classified_as(),
                }))
                .collect::<Vec<_>>(),
            "elements": site.residue_elements(),
        }));
    }
    format!(
        "{}\n",
        serde_json::to_string_pretty(&serde_json::json!({
            "note": "decisions.effect_site_inventory.outputs: the residue-class \
                     evidence record, DECLARATIONS half. Per element: constructed, \
                     classified, recovered -- proven by workspace_manager::tests. Per \
                     site: the frozen sampling N. The observed-class histogram is \
                     machine-varying and cannot be pinned in a file compared \
                     byte-for-byte, so it is emitted to effects/residue-histogram.json \
                     on every run by \
                     sampled_git_child_kills_every_residue_classified_and_recovered, \
                     which reads it back and checks it accounts for every sample \
                     (PR5-CONF-004).",
            "sites": sites,
        }))
        .expect("the residue record serializes")
    )
}

pub(super) fn assert_funnel_module_record(on_disk: &str) {
    let parsed: serde_json::Value = serde_json::from_str(on_disk).expect("the record parses");
    assert_eq!(
        parsed["sites_checked"].as_u64().expect("a count"),
        EffectSiteId::all().len() as u64,
        "the record must cover the whole inventory; a record over a corner of it \
         would report agreement it never looked for"
    );
    let disagreements: Vec<&str> = parsed["disagreements"]
        .as_array()
        .expect("an array")
        .iter()
        .map(|entry| entry["site"].as_str().expect("a site name"))
        .collect();
    assert_eq!(
        disagreements,
        [
            "Worktree.CreateExecutionRoot",
            "Worktree.RemoveExecutionRoot",
            "Worktree.WriteIntent",
            "Worktree.Add",
            "Worktree.Verify",
            "Worktree.Remove",
            "Worktree.RemoveIntent",
            "Worktree.WriteStagingIntent",
            "Worktree.AddStaging",
            "Worktree.RemoveStaging",
            "Worktree.RemoveStagingIntent",
            "Snapshot.WriteIntent",
            "Snapshot.Add",
            "Snapshot.Remove",
            "Snapshot.RemoveIntent",
            "Ref.CreateIntegration",
            "Ref.CompareAndSwapIntegration",
            "Ref.CreateCandidates",
            "Ref.DeleteCandidatesRef",
            "Ref.PinCandidatePrepared",
            "Ref.DeleteCandidatePin",
            "Ref.PinPrepared",
            "Ref.DeletePreparedPin",
            "Object.CandidateStage",
            "Object.CandidateWriteTree",
            "Object.SnapshotCommitTree",
            "Object.CandidateCommitTree",
            "Object.ProposalCherryPick",
            "Object.RepairMaterialize",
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
            "Answer.StageWrite",
            "Answer.PublishRename",
            "Answer.Ingest",
            "Lock.AcquireRun",
            "Lock.AcquireWorktree",
            "Lock.ProbeCleanupExclusive",
            "Lock.Release",
            "Lock.CreateWorktreeLockFile",
            "Lock.ObserveCleanupHold",
            "Report.Write",
            "Container.WriteIntent",
            "Container.Create",
            "Container.Start",
            "Container.MountGitView",
            "Container.Stop",
            "Container.Remove",
            "Container.UnmountGitView",
            "Container.RemoveIntent",
        ],
        "the set of sites whose funnel bodies are not where the inventory says \
         moved. Each one is a claim a gate report carries about this tree."
    );
    let sites_by_name: BTreeMap<String, EffectSiteId> = EffectSiteId::all()
        .into_iter()
        .map(|site| (site.name(), site))
        .collect();
    for entry in parsed["disagreements"].as_array().expect("an array") {
        let name = entry["site"].as_str().expect("a site name");
        let site = sites_by_name[name];
        assert_eq!(entry["inventory_module"], site.module());
        assert_eq!(entry["funnel_module"], funnel_module(site));
        assert_ne!(
            entry["inventory_module"], entry["funnel_module"],
            "disagreement entry {name} must record a genuine module difference"
        );
    }
}
