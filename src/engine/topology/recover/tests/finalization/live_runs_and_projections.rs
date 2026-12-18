#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

struct LiveVsReplay {
    state_equal: bool,
    live_digest: String,
    replay_digest: String,
    replay_twice_equal: bool,
}

fn live_vs_replay(
    fixture: &Fixture,
    run: &crate::engine::topology::run::TopologyRun,
) -> LiveVsReplay {
    use crate::engine::topology::report::TopologyReport;
    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("the log parses");
    let replayed = TopologyFold::replay(fixture.inputs(), &events).expect("the log replays");
    let again = TopologyFold::replay(fixture.inputs(), &events).expect("the log replays again");
    let live_report =
        TopologyReport::derive(RUN_ID, run.fold(), run.events()).expect("the live report derives");
    let replay_report =
        TopologyReport::derive(RUN_ID, &replayed, &events).expect("the replayed report derives");
    LiveVsReplay {
        state_equal: run.fold().state() == replayed.state(),
        live_digest: live_report.digest,
        replay_digest: replay_report.digest,
        replay_twice_equal: replayed.state() == again.state(),
    }
}

#[track_caller]
fn assert_live_equals_replay(
    fixture: &Fixture,
    run: &crate::engine::topology::run::TopologyRun,
    step: usize,
) {
    let compared = live_vs_replay(fixture, run);
    assert!(
        compared.state_equal,
        "after step {step}: the live fold and a replay of the bytes on disk disagree"
    );
    assert_eq!(
        compared.live_digest, compared.replay_digest,
        "after step {step}: the report derived live and the report derived from replay differ"
    );
    assert!(
        compared.replay_twice_equal,
        "after step {step}: replay twice equal"
    );
}

struct UserCheckout {
    head: String,
    tracked: BTreeMap<String, Vec<u8>>,
    status: String,
    untracked: BTreeMap<String, String>,
}

fn user_checkout(repo_root: &Path) -> UserCheckout {
    use crate::workspace_manager::fixture::git;
    use sha2::{Digest, Sha256};
    let head = git(repo_root, &["rev-parse", "HEAD"]);
    let tracked = git(repo_root, &["ls-files"])
        .lines()
        .map(|name| {
            (
                name.to_owned(),
                std::fs::read(repo_root.join(name)).expect("a tracked file"),
            )
        })
        .collect();
    let status = git(
        repo_root,
        &["status", "--porcelain", "--untracked-files=all"],
    )
    .lines()
    .filter(|line| !line.starts_with("?? .upstroke/"))
    .collect::<Vec<_>>()
    .join("\n");
    let listed = |args: &[&str]| -> Vec<String> {
        git(repo_root, args)
            .lines()
            .filter(|name| !name.starts_with(".upstroke/"))
            .map(str::to_owned)
            .collect()
    };
    let mut names = listed(&["ls-files", "--others", "--exclude-standard"]);
    names.extend(listed(&[
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
    ]));
    let untracked = names
        .into_iter()
        .map(|name| {
            let digest = format!(
                "{:x}",
                Sha256::digest(std::fs::read(repo_root.join(&name)).expect("an untracked file"))
            );
            (name, digest)
        })
        .collect();
    UserCheckout {
        head,
        tracked,
        status,
        untracked,
    }
}

pub(super) fn run_max_parallel_one_completes_a_two_task_chain_with_one_linear_commit_per_task_and_the_checkout_unchanged()
 {
    use crate::engine::topology::select::Ceiling;
    use crate::workspace_manager::fixture::git;

    let fixture = Fixture::build(
        "acceptance-chain",
        Damage {
            two_tasks: true,
            beta_depends_on_alpha: true,
            ..Damage::default()
        },
    );
    git(
        &fixture.repo_root,
        &[
            "update-ref",
            fixture.started.integration_ref.as_str(),
            fixture.base_sha.as_str(),
        ],
    );
    crate::workspace_manager::fixture::write_file(
        &fixture.repo_root.join("untracked-user.txt"),
        b"an untracked note the user keeps beside the checkout\n",
    );
    crate::workspace_manager::fixture::write_file(
        &fixture.repo_root.join(".git").join("info").join("exclude"),
        b"ignored-user.txt\n",
    );
    crate::workspace_manager::fixture::write_file(
        &fixture.repo_root.join("ignored-user.txt"),
        b"an ignored note the user keeps beside the checkout\n",
    );
    let checkout_before = user_checkout(&fixture.repo_root);
    assert_eq!(
        checkout_before.status.trim(),
        "?? untracked-user.txt",
        "the fixture's checkout is clean before the run but for the user's untracked note; \
         the ignored one is not status's to list"
    );
    assert_eq!(
        checkout_before.untracked.keys().collect::<Vec<_>>(),
        vec!["ignored-user.txt", "untracked-user.txt"]
    );
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::new();
    let manager = fixture.manager();

    let progress = with_live_run_hooked_runner(
        &fixture,
        &harness,
        Ceiling::unlimited(),
        &adapters,
        &RecordingRunner::editing_per_task(),
        |run, seams, hooks| {
            let mut progress = Vec::new();
            for step in 1..=6 {
                let outcome = run.step(seams, hooks);
                if outcome.is_ok() {
                    assert_live_equals_replay(&fixture, run, step);
                }
                progress.push(outcome);
            }
            progress
        },
    );
    let shapes: Vec<String> = progress
        .iter()
        .map(|step| match step {
            Ok(Progress::Settled { key, accepted, .. }) => {
                format!("settled(k{}, {accepted})", key.0)
            }
            Ok(Progress::Integrated { key, sequence, .. }) => {
                format!("integrated(k{}, s{})", key.0, sequence.0)
            }
            Ok(Progress::Finished {
                outcome,
                closed,
                report_written,
                execution_root_removed,
            }) => format!(
                "finished({outcome:?}, {closed}, {report_written}, {execution_root_removed})"
            ),
            Ok(other) => format!("{other:?}"),
            Err(error) if error.to_string().contains("already finished as `complete`") => {
                "refused(finished)".to_owned()
            }
            Err(error) => format!("error({error})"),
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            "settled(k0, true)",
            "integrated(k0, s0)",
            "settled(k1, true)",
            "integrated(k1, s1)",
            "finished(Complete, 0, true, true)",
            "refused(finished)",
        ],
        "alpha attempts and publishes, beta dispatches at alpha's head, attempts and publishes, \
         the run ends Complete, and a further step is refused"
    );

    let log = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    let merged: Vec<(u32, String, Vec<u32>)> = log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::TaskMerged { data } => Some((
                data.sequence.0,
                data.merged_sha.0.clone(),
                data.satisfies.iter().map(|key| key.0).collect(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].2, vec![0]);
    assert_eq!(merged[1].2, vec![1]);
    let dispositions: Vec<String> = log
        .iter()
        .filter_map(|event| match &event.body {
            TopologyEventBody::MergePrepared { data } => Some(format!("{:?}", data.disposition)),
            _ => None,
        })
        .collect();
    assert_eq!(
        dispositions,
        vec!["Fast", "Fast"],
        "each candidate's base was the head when it integrated, so each publishes the exact \
         commit its gates judged"
    );

    let head = ref_target(&fixture, fixture.started.integration_ref.as_str())
        .expect("the integration ref");
    assert_eq!(
        head, merged[1].1,
        "the integration ref is at beta's publication"
    );
    let lineage = git(
        &fixture.repo_root,
        &[
            "rev-list",
            "--parents",
            &format!("{}..{}", fixture.base_sha.as_str(), head),
        ],
    );
    let lineage: Vec<Vec<&str>> = lineage
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(
        lineage,
        vec![
            vec![merged[1].1.as_str(), merged[0].1.as_str()],
            vec![merged[0].1.as_str(), fixture.base_sha.as_str()],
        ],
        "one linear engine commit per plan task, beta's on alpha's on the base, no merge parents"
    );
    for (sequence, commit, _) in &merged {
        let tree_files = git(&fixture.repo_root, &["ls-tree", "--name-only", commit]);
        assert!(
            tree_files
                .lines()
                .any(|name| name == format!("worker-k{sequence}.txt")),
            "commit s{sequence} carries its task's edit: {tree_files}"
        );
    }

    let checkout_after = user_checkout(&fixture.repo_root);
    assert!(
        checkout_after.head == checkout_before.head
            && checkout_after.tracked == checkout_before.tracked
            && checkout_after.status == checkout_before.status
            && checkout_after.untracked == checkout_before.untracked,
        "the user's checkout — HEAD, every tracked file, the index, and every untracked file, \
         ignored or not, with its bytes — is byte-for-byte unchanged: status {:?} -> {:?}, \
         untracked {:?} -> {:?}",
        checkout_before.status,
        checkout_after.status,
        checkout_before.untracked,
        checkout_after.untracked
    );

    let report = report_of(&fixture);
    assert_eq!(report.outcome, Some(RunOutcome::Complete));
    assert_eq!(
        report
            .tasks
            .iter()
            .map(|task| task.state.as_str())
            .collect::<Vec<_>>(),
        vec!["merged", "merged"]
    );
    assert_eq!(
        report
            .integration_ledger
            .iter()
            .map(|row| (row.sequence, row.basis.as_str(), row.terminal.as_str()))
            .collect::<Vec<_>>(),
        vec![(0, "fast", "task_merged"), (1, "fast", "task_merged")],
        "the integration ledger section (INV-13)"
    );
    assert!(report.retained_candidates.is_empty());
    let ends = finished_events(&log);
    assert_eq!(ends.len(), 1);
    assert_eq!((ends[0].merged, ends[0].parked), (2, 0));
    assert!(
        candidates_refs_of(&fixture).is_empty(),
        "Complete pruned both candidates refs"
    );
    assert!(pins_of(&fixture).is_empty());
    assert!(manager.intents().expect("intents").is_empty());
    assert!(!manager.execution_root().exists());
    assert!(
        crate::workspace_manager::unreachable_objects(&fixture.repo_root)
            .expect("fsck")
            .iter()
            .all(|object| fixture.manager().object_exists(object).unwrap_or(false)),
        "every object the pruning released is still in Git's store (R27: left to Git, never \
         deleted)"
    );
}

pub(super) fn run_projections_are_equal_between_live_and_replay_at_every_prefix() {
    use crate::engine::topology::report::TopologyReport;
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::two_tasks("projection-equivalence");
    let durable_before = TopologyFold::parse_log(&fixture.log_bytes())
        .expect("the planted log parses")
        .len();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::rate_limiting();
    let mut hooks = HarnessTopologyHooks::new(harness());
    let steps = with_live_run_hooked(
        &fixture,
        &mut hooks,
        Ceiling {
            run_usd: Some(0.2),
            task_usd: None,
        },
        &adapters,
        |run, seams, hooks| {
            let mut steps = 0;
            loop {
                let outcome = run.step(seams, hooks);
                steps += 1;
                match outcome {
                    Ok(_) => assert_live_equals_replay(&fixture, run, steps),
                    Err(_) => break,
                }
                assert!(steps < 8, "the run did not end");
            }
            steps
        },
    );
    assert!(
        steps >= 4,
        "the run deferred, stopped, closed and refused: {steps} steps"
    );

    let events = TopologyFold::parse_log(&fixture.log_bytes()).expect("parses");
    assert_eq!(finished_events(&events).len(), 1);
    let live = hooks.live_projections();
    let first_appended = durable_before + 1;
    assert_eq!(
        live.first().map(|projection| projection.prefix),
        Some(first_appended),
        "the first live snapshot is the resume's `run_resumed`, the first append after the \
         {durable_before} events the fixture planted; a snapshot sequence that starts later \
         skipped a prefix this process appended"
    );
    assert_eq!(
        live.iter()
            .map(|projection| projection.prefix)
            .collect::<Vec<_>>(),
        (first_appended..=events.len()).collect::<Vec<_>>(),
        "every durable prefix this process appended, from `run_resumed` to `run_finished`, had \
         exactly one live snapshot, in order"
    );
    assert!(
        live.len() >= 5,
        "{} live snapshots: the resume, a deferral, a wait, a budget stop and an end",
        live.len()
    );
    for projection in &live {
        let prefix = projection.prefix;
        let replayed =
            TopologyFold::replay(fixture.inputs(), &events[..prefix]).expect("the prefix replays");
        let from_replay =
            TopologyReport::derive(RUN_ID, &replayed, &events[..prefix]).expect("derives");
        assert_eq!(
            projection.digest.as_deref(),
            Some(from_replay.digest.as_str()),
            "prefix {prefix}: the report derived from the live fold right after this append is \
             not the report derived from a replay of these bytes"
        );
    }

    for prefix in 1..=events.len() {
        let once = TopologyFold::replay(fixture.inputs(), &events[..prefix]).expect("replays");
        let twice = TopologyFold::replay(fixture.inputs(), &events[..prefix]).expect("replays");
        let first = TopologyReport::derive(RUN_ID, &once, &events[..prefix]).expect("derives");
        let second = TopologyReport::derive(RUN_ID, &twice, &events[..prefix]).expect("derives");
        assert_eq!(
            first, second,
            "prefix {prefix}: the projection is a function of the prefix"
        );
        assert!(
            first.is_fresh_against(serde_json::to_vec(&first).expect("serializes").as_slice()),
            "prefix {prefix}: a report is fresh against its own bytes"
        );
    }
}

pub(super) fn run_a_closed_settlement_scrubs_the_generations_worktree_and_intent() {
    use crate::engine::topology::select::Ceiling;

    let fixture = Fixture::healthy("closed-settlement-scrub");
    let harness = harness();
    let adapters = crate::engine::topology::scaffold::ScaffoldAdapters::rate_limiting();
    let manager = fixture.manager();
    let slot = crate::engine::topology::dispatch::task_slot(ALPHA, GEN);
    let worktree = manager.slot_path(&slot);
    let mut ordered = OrderedHooks::new(&harness);
    let timeline = ordered.timeline();
    with_live_run_hooked(
        &fixture,
        &mut ordered,
        Ceiling::unlimited(),
        &adapters,
        |run, seams, hooks| {
            let from = timeline
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len();
            let first = run.step(seams, hooks).expect("the outage defers alpha");
            let seen = timeline.lock().unwrap_or_else(PoisonError::into_inner);
            let step = &seen[from..];
            let appended = step
                .iter()
                .rposition(|(site, phase)| {
                    *site == EffectSiteId::Event(EventSite::Append) && *phase == HookPhase::After
                })
                .expect("the settlement was appended");
            let scrubbed = step
                .iter()
                .position(|(site, phase)| {
                    *site == EffectSiteId::Worktree(WorktreeSite::Remove)
                        && *phase == HookPhase::Before
                })
                .expect("the slot was scrubbed");
            assert!(
                appended < scrubbed,
                "the scrub follows the durable close: append after at {appended}, remove \
                 before at {scrubbed}: {step:?}"
            );
            drop(seen);
            assert!(
                matches!(
                    first,
                    Progress::Settled {
                        accepted: false,
                        ..
                    }
                ),
                "{first:?}"
            );
            assert_eq!(run.fold().task_state(ALPHA), Some(TaskState::Deferred));
            assert!(
                !worktree.exists(),
                "the closed generation's worktree is pruned with the settlement"
            );
            assert!(
                manager.intents().expect("intents").is_empty(),
                "and its intent: {:?}",
                manager.intents().expect("intents")
            );
            let kinds = durable_kinds(&fixture);
            assert_eq!(
                kinds.last().map(String::as_str),
                Some("attempt_finished"),
                "the scrub follows the durable close: {kinds:?}"
            );
        },
    );
}
