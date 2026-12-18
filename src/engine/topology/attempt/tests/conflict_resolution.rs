#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) fn run_an_unresolved_conflict_fails_the_capture_before_any_gate_and_a_declared_one_is_staged_by_the_engine()
 {
    use crate::ladder::{FailureKind, FailureOrigin};
    use crate::topology::events::Materialization;
    use crate::workspace_manager::{DELETED_KEYWORD, RESOLUTION_MANIFEST, RESOLVED_KEYWORD};

    let mut run = Run::started("unresolved-conflict");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "not the side's content\n", "c-other");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(dispatched.materialized, Some(Materialization::Conflict));
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");

    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the capture reads the conflict rather than failing");
    assert_eq!(
        capture.unresolved,
        vec!["c.txt".to_owned()],
        "the worker touched nothing and declared nothing, so the conflicted path is refused"
    );
    assert_eq!(
        run.count_after(mark, STAGE, HookPhase::Before),
        0,
        "nothing was staged: `git add -A` would have recorded the markers as the resolution"
    );
    assert_eq!(run.count_after(mark, WRITE_TREE, HookPhase::Before), 0);
    assert_eq!(
        capture.tree,
        tree_of(&run, &conflicting),
        "an unresolved capture names the tree the worktree started from"
    );
    assert!(
        git(&dispatched.worktree, &["ls-files", "--unmerged"])
            .lines()
            .count()
            >= 2,
        "and leaves the index unmerged"
    );

    let diff = run
        .fixture
        .manager
        .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
        .expect("diff");
    let assessed = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &diff,
            crate::ir::TaskKind::Fix,
        )
        .expect("assessed");
    let failure = assessed
        .failure
        .clone()
        .expect("an unresolved conflict fails the attempt before any gate");
    assert_eq!(failure.kind, FailureKind::AgentError);
    assert_eq!(failure.origin, FailureOrigin::Worker);
    assert!(
        failure.reason.contains("c.txt") && failure.reason.contains("unresolved"),
        "the failure names the paths: {}",
        failure.reason
    );
    let feedback = failure.feedback.clone().unwrap_or_default();
    assert!(
        feedback.contains(RESOLUTION_MANIFEST)
            && feedback.contains(&format!("`{RESOLVED_KEYWORD} <path>`"))
            && feedback.contains(&format!("`{DELETED_KEYWORD} <path>`"))
            && feedback.contains("Run no git command"),
        "the worker is told what to do next time — resolve with file tools and declare in the \
         manifest, never a git command: {feedback}"
    );
    assert!(
        !feedback.contains("git add") && !feedback.contains("git rm"),
        "no worker can run either (PR #249, second round): {feedback}"
    );

    let review_inputs = run.review_inputs();
    let judgement = context!(run, process)
        .judge(
            dispatched.site(),
            &plan,
            Judging {
                run: &started,
                capture: &capture,
                assessed: &assessed,
            },
            &review_inputs,
            &|pass| crate::review::ReviewInvocations {
                pass: started.identities.review_pass(pass, 0),
                reask: started.identities.review_reask(pass, 0),
            },
        )
        .expect("judged");
    assert!(
        judgement.gates.is_empty() && judgement.reviews.is_empty(),
        "no gate and no reviewer ran on an unresolved capture"
    );
    assert_eq!(
        run.runner.ran().len(),
        1,
        "the worker was the only process: {:?}",
        run.runner.ran()
    );

    write_file(
        &dispatched.worktree.join("c.txt"),
        b"resolved by the worker\n",
    );
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("an edited but undeclared conflict still captures as unresolved");
    assert_eq!(
        capture.unresolved,
        vec!["c.txt".to_owned()],
        "a file rewritten without its markers is still an unmerged index entry until the \
         worker declares it resolved: the rule is the index's and the manifest's, not the \
         file's — a `-merge` binary resolved keep-ours is byte-identical to one abandoned"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);

    declare(&dispatched.worktree, "resolved c.txt\n");
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a declared resolution captures");
    assert!(
        capture.unresolved.is_empty(),
        "the engine staged the resolution the worker declared"
    );
    assert_eq!(
        run.count_after(mark, STAGE, HookPhase::After),
        1,
        "one `Object.CandidateStage` execution: the declared `git add` and the `add -A` are \
         children of the same funnel invocation"
    );
    assert_eq!(
        git(&dispatched.worktree, &["ls-files", "--unmerged"]),
        "",
        "and the index holds no unmerged entry any more"
    );
    assert_eq!(
        git(
            &dispatched.worktree,
            &["cat-file", "-p", &format!("{}:c.txt", capture.tree)]
        ),
        "resolved by the worker",
        "the captured tree carries the resolution"
    );
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "the manifest is the engine's protocol file, never part of a candidate: {names:?}"
    );
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "and the capture that acted on it consumed it: a declaration is applied once"
    );
    assert!(process.balances());
    run.replay_twice_equal();
}

pub(super) fn run_a_retained_retry_reads_the_manifest_while_the_index_holds_what_a_capture_resolved()
 {
    let mut run = Run::started("retained-governed");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "other side\n", "governed-other");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's first attempt starts");
    write_file(&dispatched.worktree.join("c.txt"), b"first resolution\n");
    declare(&dispatched.worktree, "resolved c.txt\n");
    let first = context!(run, process)
        .capture(dispatched.site())
        .expect("the first capture");
    assert!(first.unresolved.is_empty());
    assert!(
        !dispatched
            .worktree
            .join(crate::workspace_manager::RESOLUTION_MANIFEST)
            .exists(),
        "consumed by the capture that acted on it"
    );

    // A manifest the grammar refuses, in the retry: the index still holds the
    // resolved entry, so the manifest is read and the capture refuses,
    // staging nothing — the malformed-manifest promise, in the one further
    // state it holds in (PR #249's third-round manifest-contract review,
    // finding 6, asked for the condition to be stated).
    let _second_attempt = retry_in_place(&mut run, &mut process, &dispatched, &first.tree, 2);
    write_file(&dispatched.worktree.join("c.txt"), b"second resolution\n");
    declare(&dispatched.worktree, "fixed c.txt\n");
    let mark = run.mark();
    let refused = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture, not an error");
    assert_eq!(refused.unresolved.len(), 2, "{:?}", refused.unresolved);
    assert_eq!(refused.unresolved[0], "c.txt");
    assert!(
        refused.unresolved[1].contains("line 1 of"),
        "{:?}",
        refused.unresolved
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);
    assert_eq!(refused.tree, tree_of(&run, &conflicting));
    assert_eq!(
        git(&dispatched.worktree, &["show", ":c.txt"]),
        "first resolution",
        "nothing was staged"
    );
    assert!(
        dispatched
            .worktree
            .join(crate::workspace_manager::RESOLUTION_MANIFEST)
            .is_file(),
        "a manifest the capture refuses stays for the worker to correct"
    );

    // The worker corrects the manifest: the resolution is re-staged with the
    // content the file now holds, and the manifest consumed.
    declare(&dispatched.worktree, "resolved c.txt\n");
    let revised = context!(run, process)
        .capture(dispatched.site())
        .expect("the corrected manifest captures");
    assert!(revised.unresolved.is_empty());
    assert_eq!(
        git(&dispatched.worktree, &["show", ":c.txt"]),
        "second resolution"
    );
    assert!(
        !dispatched
            .worktree
            .join(crate::workspace_manager::RESOLUTION_MANIFEST)
            .exists()
    );

    // No manifest, and the entry still governed: what the manifest does not
    // name is left to the ordinary `add -A`, which stages the file's new
    // content like any path's. Nothing is preserved from the previous capture
    // (PR #249's fourth-round record review, finding 1, found the notes and
    // the record promising that it was).
    write_file(&dispatched.worktree.join("c.txt"), b"third resolution\n");
    let plain = context!(run, process)
        .capture(dispatched.site())
        .expect("no manifest, nothing unmerged: an ordinary capture");
    assert!(plain.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &plain.tree, "c.txt"),
        b"third resolution\n"
    );
    assert!(process.balances());
    run.replay_twice_equal();
}

pub(super) fn run_a_declaration_in_another_case_is_refused_and_the_checkout_says_whether_it_named_the_file()
 {
    // `Dir/C.txt` conflicted. On a case-insensitive filesystem `dir/c.txt`
    // is that file; on a case-sensitive one it is nothing. The rule is the
    // same on both: the pair is a contradiction, the lone respelling names
    // nothing the index spells that way, and each is refused with the
    // index's spelling (PR #249's third-round manifest-contract review,
    // finding 3, whose filesystem half was reasoned; this test establishes it
    // on each platform the suite runs on).
    let mut run = Run::started("case-alias");
    let head = run.fixture.head.clone();
    let ancestor = run.commit_with(&head, "Dir/C.txt", "shared\n", "case-shared");
    let base = run.commit_with(&ancestor, "Dir/C.txt", "published\n", "case-published");
    let source = run.commit_with(&ancestor, "Dir/C.txt", "candidate\n", "case-candidate");
    let (dispatched, plan) = repair_from(&mut run, &base, &source);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["Dir/C.txt"]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let folds_case = dispatched.worktree.join("dir").join("c.txt").is_file();
    assert_eq!(
        folds_case,
        cfg!(any(windows, target_os = "macos")),
        "whether `dir/c.txt` names the conflicted `Dir/C.txt` is the checkout's filesystem's \
         answer, and this records it for the platform the suite runs on: Windows and macOS \
         fold case, Linux does not; a checkout on a volume that answers otherwise is not one \
         CI runs on"
    );
    write_file(
        &dispatched.worktree.join("Dir").join("C.txt"),
        b"resolved\n",
    );

    declare(
        &dispatched.worktree,
        "resolved Dir/C.txt\ndeleted dir/c.txt\n",
    );
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    assert_eq!(
        capture.unresolved,
        vec![
            "Dir/C.txt (declared `resolved`, and `deleted` as `dir/c.txt`, a spelling that \
             differs only by case)"
                .to_owned()
        ],
        "the pair is refused whether or not the filesystem reads it as one file (here it {})",
        if folds_case { "does" } else { "does not" }
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["Dir/C.txt"]);

    declare(&dispatched.worktree, "resolved dir/c.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    assert_eq!(
        capture.unresolved,
        vec![
            "Dir/C.txt (declared `resolved` only as `dir/c.txt`, which differs from the \
             index's spelling by case alone; spell the path as the index does)"
                .to_owned()
        ]
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);

    declare(&dispatched.worktree, "resolved Dir/C.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the index's spelling captures");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, "Dir/C.txt"),
        b"resolved\n"
    );
    assert!(process.balances());

    // Unicode normalization forms are not folded: the boundary
    // `PR249-MANIFEST-NORMALIZATION-ALIAS` records. `café.txt` (composed)
    // conflicted; the decomposed spelling names that file on a
    // normalization-insensitive volume (macOS) and nothing elsewhere, and the
    // engine reads it as nothing everywhere: the pair is not refused and the
    // composed declaration is staged. This pins the boundary so that folding
    // it moves this test with it.
    let mut run = Run::started("normalization-alias");
    let head = run.fixture.head.clone();
    let composed = "caf\u{e9}.txt";
    let decomposed = "cafe\u{301}.txt";
    let ancestor = run.commit_with(&head, composed, "shared\n", "nfc-shared");
    let base = run.commit_with(&ancestor, composed, "published\n", "nfc-published");
    let source = run.commit_with(&ancestor, composed, "candidate\n", "nfc-candidate");
    let (dispatched, plan) = repair_from(&mut run, &base, &source);
    assert_eq!(
        run.fixture
            .manager
            .unresolved_conflicts(&dispatched.slot)
            .expect("the unmerged read"),
        [composed]
    );
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let folds_normalization = dispatched.worktree.join(decomposed).is_file();
    assert_eq!(
        folds_normalization,
        cfg!(target_os = "macos"),
        "whether the decomposed spelling names the composed file is the checkout's \
         filesystem's answer, recorded for the platform the suite runs on"
    );
    write_file(&dispatched.worktree.join(composed), b"resolved\n");
    declare(
        &dispatched.worktree,
        &format!("resolved {composed}\ndeleted {decomposed}\n"),
    );
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert!(
        capture.unresolved.is_empty(),
        "the boundary: a normalization-form respelling is not read as an alias, so the \
         pair is not refused (the filesystem here {} read the two as one file): {:?}",
        if folds_normalization {
            "did"
        } else {
            "did not"
        },
        capture.unresolved
    );
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, composed),
        b"resolved\n"
    );
    assert!(process.balances());
}

pub(super) fn run_a_case_alias_is_read_per_character_so_a_final_sigma_hides_no_contradiction() {
    // `ΟΣ` conflicted, and the manifest declares it `resolved` beside
    // `deleted οσ`. The two are an ordinary capital/small pair — one file on
    // Windows, measured on the guest — but `str::to_lowercase` is contextual
    // and turns the final `Σ` into `ς`, so at `b2946956` the fold read the
    // pair as different names and production capture staged the resolution
    // with the contradictory deletion ignored (PR #249's fourth-round
    // manifest-contract and adequacy reviews, `ΟΣ`/`οσ` and `AΣ`/`aσ`; a
    // Unicode-to-ASCII mutation of the fold survived every scoped test). The
    // fold is per character now, and this test is what that mutation fails.
    let upper = "\u{39f}\u{3a3}";
    let lower = "\u{3bf}\u{3c3}";
    assert_ne!(
        upper.to_lowercase(),
        lower.to_lowercase(),
        "the contextual fold makes the pair unequal, which is the defect"
    );
    let mut run = Run::started("sigma-alias");
    let head = run.fixture.head.clone();
    let ancestor = run.commit_with(&head, upper, "shared\n", "sigma-shared");
    let base = run.commit_with(&ancestor, upper, "published\n", "sigma-published");
    let source = run.commit_with(&ancestor, upper, "candidate\n", "sigma-candidate");
    let (dispatched, plan) = repair_from(&mut run, &base, &source);
    // The production read, not `unmerged_paths`: `diff-files --name-only`
    // quotes a non-ASCII path under `core.quotePath`.
    let unmerged = || {
        run.fixture
            .manager
            .unresolved_conflicts(&dispatched.slot)
            .expect("the unmerged read")
    };
    assert_eq!(unmerged(), [upper]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let folds_case = dispatched.worktree.join(lower).is_file();
    assert_eq!(
        folds_case,
        cfg!(any(windows, target_os = "macos")),
        "whether `οσ` names the conflicted `ΟΣ` is the checkout's filesystem's answer, \
         recorded for the platform the suite runs on: the Windows guest said it does"
    );
    write_file(&dispatched.worktree.join(upper), b"resolved\n");
    declare(
        &dispatched.worktree,
        &format!("resolved {upper}\ndeleted {lower}\n"),
    );
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    assert_eq!(
        capture.unresolved,
        vec![format!(
            "{upper} (declared `resolved`, and `deleted` as `{lower}`, a spelling that \
             differs only by case)"
        )],
        "the pair is refused whether or not the filesystem reads it as one file (here it {})",
        if folds_case { "does" } else { "does not" }
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);
    assert_eq!(unmerged(), [upper]);

    declare(&dispatched.worktree, &format!("resolved {lower}\n"));
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    assert_eq!(
        capture.unresolved,
        vec![format!(
            "{upper} (declared `resolved` only as `{lower}`, which differs from the index's \
             spelling by case alone; spell the path as the index does)"
        )]
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);

    declare(&dispatched.worktree, &format!("resolved {upper}\n"));
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the index's spelling captures");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, upper),
        b"resolved\n"
    );
    assert!(process.balances());
}
