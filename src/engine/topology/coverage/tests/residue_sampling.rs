#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

// ---------------------------------------------------------------------------
// PR10 ST-07: kill sampling of the five residue-classified sites PR5's
// sampler does not run — its contract names four commands, and
// `Worktree.AddStaging`, `Snapshot.Add`, `Object.SnapshotCommitTree`,
// `Object.CandidateCommitTree` and `Object.RepairMaterialize` are the sites
// whose residue class has synthetic evidence and no sampling record at the
// base of this branch. The registry's residue entries need both halves for
// every class, so this samples each site's own command, through the argv
// its funnel shares with it, and writes the machine-varying half to
// `residue-histogram-sequential.json` beside the observation export, or
// under the build's own profile directory when no export is requested
// (`sequential_histogram_path`), the way PR5's sampler writes
// `effects/residue-histogram.json` under the manifest directory — a path
// every build of one checkout shares, which is why this one does not.
// ---------------------------------------------------------------------------

const REMAINING_SAMPLING_N: u32 = 8;

fn remaining_residue_sites() -> Vec<EffectSiteId> {
    use crate::topology::effects::ObjectSite;
    vec![
        EffectSiteId::Worktree(WorktreeSite::AddStaging),
        EffectSiteId::Snapshot(SnapshotSite::Add),
        EffectSiteId::Object(ObjectSite::SnapshotCommitTree),
        EffectSiteId::Object(ObjectSite::CandidateCommitTree),
        EffectSiteId::Object(ObjectSite::RepairMaterialize),
    ]
}

struct RemainingSample {
    argv: Vec<String>,
    after: std::time::Duration,
    fired: Option<std::time::Duration>,
    killed: bool,
    failed: Option<Option<i32>>,
    class: Option<crate::topology::effects::ObjectResidue>,
    recovered: bool,
    /// What the classifier or the recovery refused, with the registration
    /// store as it stood, for the assertion that reads it.
    diagnosis: Option<String>,
}

/// The linked-worktree registrations of `base` as bytes, and the checkout
/// at `worktree`, rendered for a failing sample's diagnostic: which of the
/// files `git worktree add` writes one at a time is present, and what it
/// holds.
fn registration_snapshot(
    fixture: &crate::workspace_manager::fixture::Fixture,
    worktree: &Path,
) -> String {
    let mut out = Vec::new();
    let store = fixture.manager.common_git_dir().join("worktrees");
    match std::fs::read_dir(&store) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let admin = entry.path();
                let mut line = format!("  {}:", entry.file_name().to_string_lossy());
                for name in ["locked", "gitdir", "commondir", "HEAD"] {
                    match std::fs::read(admin.join(name)) {
                        Ok(bytes) => line.push_str(&format!(
                            " {name}={:?}",
                            String::from_utf8_lossy(&bytes).trim_end()
                        )),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            line.push_str(&format!(" {name}=ABSENT"));
                        }
                        Err(error) => line.push_str(&format!(" {name}=ERR({error})")),
                    }
                }
                out.push(line);
            }
        }
        Err(error) => out.push(format!("  {}: {error}", store.display())),
    }
    let pointer = worktree.join(".git");
    let checkout = match std::fs::read(&pointer) {
        Ok(bytes) => format!(
            "checkout {} exists, .git={:?}",
            worktree.display(),
            String::from_utf8_lossy(&bytes).trim_end()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => format!(
            "checkout {} {}, .git absent",
            worktree.display(),
            if worktree.exists() {
                "exists"
            } else {
                "absent"
            }
        ),
        Err(error) => format!("checkout {}: .git {error}", worktree.display()),
    };
    format!("{checkout}\n  registrations:\n{}", out.join("\n"))
}

fn remaining_slot(
    site: EffectSiteId,
    fixture: &crate::workspace_manager::fixture::Fixture,
    run: u32,
) -> crate::workspace_manager::Slot {
    use crate::workspace_manager::{Slot, SnapshotName};
    match site {
        EffectSiteId::Worktree(WorktreeSite::AddStaging) => Slot::Staging {
            sequence: 100 + u64::from(run),
        },
        EffectSiteId::Snapshot(SnapshotSite::Add) => Slot::Snapshot {
            name: SnapshotName::gates(0, run, 1),
        },
        _ => fixture.task("sample", run),
    }
}

/// The sampled command of one site at `slot`, prepared the way the funnel
/// finds it — the worktree added and populated where the command runs
/// inside one — and where it runs: `(argv, cwd, the residue target's
/// worktree)`.
fn prepare_remaining_sample(
    site: EffectSiteId,
    fixture: &crate::workspace_manager::fixture::Fixture,
    slot: &crate::workspace_manager::Slot,
) -> (Vec<String>, PathBuf, PathBuf) {
    use crate::topology::effects::ObjectSite;
    use crate::workspace_manager::fixture::{git, write_file};
    use crate::workspace_manager::{NoHooks, WorkspaceManager};

    fixture
        .manager
        .write_intent(&mut NoHooks, slot)
        .expect("the slot's intent");
    let path = fixture.manager.slot_path(slot);
    match site {
        EffectSiteId::Worktree(WorktreeSite::AddStaging)
        | EffectSiteId::Snapshot(SnapshotSite::Add) => {
            let mut argv: Vec<String> = WorkspaceManager::WORKTREE_ADD_ARGV
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect();
            argv.push(path.to_string_lossy().into_owned());
            argv.push(fixture.head.clone());
            (argv, fixture.base.clone(), path)
        }
        EffectSiteId::Object(ObjectSite::SnapshotCommitTree | ObjectSite::CandidateCommitTree) => {
            fixture
                .manager
                .add_worktree(&mut NoHooks, slot, &fixture.head)
                .expect("the worktree the tree is written in");
            for directory in 0..40 {
                for index in 0..20 {
                    write_file(
                        &path.join(format!("bulk{directory}/f{index}.txt")),
                        format!("{directory}-{index}-{}", "x".repeat(1024)).as_bytes(),
                    );
                }
            }
            git(&path, &["add", "-A"]);
            let tree = git(&path, &["write-tree"]);
            let message = if site == EffectSiteId::Object(ObjectSite::SnapshotCommitTree) {
                "upstroke: ephemeral snapshot input"
            } else {
                "upstroke: sampled candidate"
            };
            let argv = vec![
                WorkspaceManager::COMMIT_TREE_ARGV[0].to_owned(),
                tree.trim().to_owned(),
                WorkspaceManager::COMMIT_TREE_PARENT_FLAG.to_owned(),
                fixture.head.clone(),
                WorkspaceManager::COMMIT_TREE_MESSAGE_FLAG.to_owned(),
                message.to_owned(),
            ];
            (argv, fixture.base.clone(), fixture.base.clone())
        }
        EffectSiteId::Object(ObjectSite::RepairMaterialize) => {
            fixture
                .manager
                .add_worktree(&mut NoHooks, slot, &fixture.head)
                .expect("the repair worktree");
            git(&path, &["read-tree", "--reset", "-u", "HEAD"]);
            let mut argv: Vec<String> = WorkspaceManager::REPAIR_CHERRY_PICK_ARGV
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect();
            argv.push(fixture.side.clone());
            (argv, path.clone(), path)
        }
        other => panic!("`{other}` is not one of the five remaining residue sites"),
    }
}

fn remaining_recovered(
    fixture: &crate::workspace_manager::fixture::Fixture,
    slot: &crate::workspace_manager::Slot,
) -> Result<bool, crate::error::UpstrokeError> {
    use crate::workspace_manager::{NoHooks, WriterProof};
    fixture
        .manager
        .remove_worktree_proving(&mut NoHooks, slot, WriterProof::NoWriterAlive)?;
    fixture.manager.remove_intent(&mut NoHooks, slot)?;
    let path = fixture.manager.slot_path(slot);
    Ok(!path.exists()
        && !fixture
            .manager
            .worktree_records()?
            .iter()
            .any(|record| crate::util::same_path(record.path(), &path)))
}

fn sample_remaining_site(site: EffectSiteId) -> Vec<RemainingSample> {
    use crate::workspace_manager::fixture::{
        Fixture, KillBudget, KillableGitChild, died_by_kill, time_git,
    };
    use crate::workspace_manager::{ResidueTarget, classify_object_residue};

    let fixture = Fixture::created(&format!("st07-sample-{}", site.variant().to_lowercase()));
    let mut probes = Vec::new();
    for probe in 0..3 {
        let slot = remaining_slot(site, &fixture, 900 + probe);
        let (argv, cwd, _) = prepare_remaining_sample(site, &fixture, &slot);
        probes.push(time_git(&cwd, &argv));
        assert!(
            remaining_recovered(&fixture, &slot).expect("the probe's forced removal converges"),
            "the probe slot is removed"
        );
    }
    // One fixed timescale for the whole ladder, so the N rungs are N
    // distinct, increasing fractions of one uninterrupted run; a ladder
    // recalibrated from the samples' own completions can step backwards.
    let budget = KillBudget::probed(&probes).probe();

    let mut samples = Vec::new();
    for run in 0..REMAINING_SAMPLING_N {
        let slot = remaining_slot(site, &fixture, run);
        let (argv, cwd, worktree) = prepare_remaining_sample(site, &fixture, &slot);
        let after = budget.mul_f64(f64::from(run + 1) / f64::from(REMAINING_SAMPLING_N + 1));
        let mut child = KillableGitChild::spawn(&cwd, &argv);
        let _ran = child.run_until(after);
        let status = child.wait();
        let group_ended = child.group_ended().unwrap_or_default();
        let target = ResidueTarget::new(&fixture.base)
            .at(&worktree)
            .from_base(&fixture.head);
        let (class, mut diagnosis) = match classify_object_residue(site, &target) {
            Ok(class) => (Some(class), None),
            Err(error) => (
                None,
                Some(format!(
                    "run {run}: the classifier refused: {error}; {}",
                    registration_snapshot(&fixture, &worktree)
                )),
            ),
        };
        let recovered = match remaining_recovered(&fixture, &slot) {
            Ok(recovered) => recovered,
            Err(error) => panic!(
                "{site}: forced removal converges (run {run}): {error}; the killed group was \
                 gone {group_ended:?} after its leader's reap (the bound is {:?}); {}",
                crate::workspace_manager::fixture::GROUP_END_BOUND,
                registration_snapshot(&fixture, &worktree)
            ),
        };
        if !recovered && diagnosis.is_none() {
            diagnosis = Some(format!(
                "run {run}: not recovered; the killed group was gone {group_ended:?} after its \
                 leader's reap (the bound is {:?}); {}",
                crate::workspace_manager::fixture::GROUP_END_BOUND,
                registration_snapshot(&fixture, &worktree)
            ));
        }
        samples.push(RemainingSample {
            argv,
            after,
            fired: child.fired(),
            killed: died_by_kill(&status),
            failed: (!status.success() && !died_by_kill(&status)).then(|| status.code()),
            class,
            recovered,
            diagnosis,
        });
    }
    samples
}

/// `decisions.effect_site_inventory.outputs`: "every residue class has
/// synthetic and sampling evidence". The five sites PR5's four-command
/// sampler leaves without a sampling record are kill-sampled here, each
/// through its own funnel's argv, every residue classified into a legal
/// class and recovered by the tabled action; the histogram is written to
/// `residue-histogram-sequential.json` beside the observation export, or
/// under the build's profile directory (`sequential_histogram_path`), for
/// the registry to embed.
pub(super) fn sampled_git_child_kills_of_the_remaining_residue_sites_are_classified_and_recovered()
{
    use crate::topology::effects::ObjectResidue;

    let mut per_site = Vec::new();
    for site in remaining_residue_sites() {
        let samples = sample_remaining_site(site);
        assert_eq!(samples.len(), REMAINING_SAMPLING_N as usize);
        let counted = |wanted: ObjectResidue| -> u32 {
            u32::try_from(
                samples
                    .iter()
                    .filter(|sample| sample.class == Some(wanted))
                    .count(),
            )
            .expect("a sample count fits in u32")
        };
        let histogram = ClassHistogram {
            none: counted(ObjectResidue::None),
            internal: counted(ObjectResidue::Internal),
            after: counted(ObjectResidue::After),
        };
        let unclassified = u32::try_from(
            samples
                .iter()
                .filter(|sample| sample.class.is_none())
                .count(),
        )
        .expect("a sample count fits in u32");
        assert_eq!(
            histogram.total() + u64::from(unclassified),
            u64::from(REMAINING_SAMPLING_N),
            "{site}: every sample is accounted for by exactly one class"
        );
        let diagnoses: Vec<&str> = samples
            .iter()
            .filter_map(|sample| sample.diagnosis.as_deref())
            .collect();
        assert_eq!(
            unclassified,
            0,
            "{site}: an unclassifiable residue is durable state no tabled action recovers: {}",
            diagnoses.join("\n")
        );
        assert!(
            samples.iter().all(|sample| sample.recovered),
            "{site}: every sample recovered by its classified action: {}",
            diagnoses.join("\n")
        );
        let failed: Vec<Option<i32>> = samples.iter().filter_map(|sample| sample.failed).collect();
        assert!(
            failed.is_empty(),
            "{site}: a sampled child neither died by the kill nor reached its own successful \
             exit (codes {failed:?}), so what the classifier saw is this fixture's failure"
        );
        let first = &samples[0].argv;
        assert!(
            samples.iter().all(|sample| sample.argv[0] == first[0]),
            "{site}: every sample ran the site's own command"
        );
        let delays: Vec<std::time::Duration> = samples.iter().map(|sample| sample.after).collect();
        assert!(
            delays.windows(2).all(|rungs| rungs[0] < rungs[1]) || delays.len() < 2,
            "{site}: the kills are aimed at increasing points through the command: {delays:?}"
        );
        for sample in &samples {
            if let Some(fired) = sample.fired {
                assert!(
                    fired >= sample.after,
                    "{site}: a kill fired {fired:?} after its child was spawned, sooner than \
                     the {:?} rung it was aimed at",
                    sample.after
                );
            }
        }
        let killed = samples.iter().filter(|sample| sample.killed).count();
        per_site.push((site, histogram, killed));
    }
    assert_eq!(per_site.len(), 5);
    let landed: usize = per_site.iter().map(|(_, _, killed)| *killed).sum();
    assert!(
        landed > 0,
        "not one of the {} sampled Git children died by the kill, so this sampled the residue \
         its commands left when they finished",
        5 * REMAINING_SAMPLING_N
    );

    let emitted = serde_json::to_string_pretty(&serde_json::json!({
        "note": "decisions.effect_site_inventory.outputs, the observed-class histogram half \
                 for the five residue-classified sites PR5's four-command sampler does not \
                 run: written by engine::topology::coverage::tests::\
                 sampled_git_child_kills_of_the_remaining_residue_sites_are_classified_and_recovered \
                 on every run. Machine-varying by construction -- which class a sample lands \
                 in is a race between the kill and Git -- so it is emitted here rather than \
                 pinned; effects/sequential-registry.json embeds the histogram this file \
                 held when it was regenerated, and the registry's pin compares everything \
                 but these counts.",
        "sampling_n": REMAINING_SAMPLING_N,
        "sites": per_site
            .iter()
            .map(|(site, histogram, killed)| serde_json::json!({
                "site": site.name(),
                "n": REMAINING_SAMPLING_N,
                "none": histogram.none,
                "internal": histogram.internal,
                "after": histogram.after,
                "unclassified": 0,
                "recovered": true,
                "killed": killed,
            }))
            .collect::<Vec<_>>(),
    }))
    .expect("the histogram serializes");
    crate::workspace_manager::fixture::write_file(
        &sequential_histogram_path(
            crate::util::test_ambient::env_var_os(OBSERVATIONS_ENV).as_deref(),
        ),
        format!("{emitted}\n").as_bytes(),
    );
}
