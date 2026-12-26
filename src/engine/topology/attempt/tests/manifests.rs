use super::*;

#[test]
fn a_retained_retry_revises_a_declared_resolution_to_a_deletion_and_a_settled_deletion_is_not_reapplied()
 {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let mut run = Run::started("retained-revision");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "other side\n", "revision-other");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's first attempt starts");
    assert_eq!(
        run.fixture
            .manager
            .resolved_conflicts(&dispatched.slot)
            .expect("the resolve-undo read"),
        Vec::<String>::new(),
        "a fresh materialization has resolved nothing"
    );
    write_file(&dispatched.worktree.join("c.txt"), b"first resolution\n");
    declare(&dispatched.worktree, "resolved c.txt\n");
    let first = context!(run, process)
        .capture(dispatched.site())
        .expect("the first capture stages the declared resolution");
    assert!(first.unresolved.is_empty());
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "the capture that acted on the manifest consumed it"
    );
    assert_eq!(
        run.fixture
            .manager
            .resolved_conflicts(&dispatched.slot)
            .expect("the resolve-undo read"),
        vec!["c.txt".to_owned()],
        "the index records what the capture resolved from unmerged stages \
         (`git ls-files --resolve-undo`), and the read finds it"
    );

    // Attempt 2, in the retained worktree: nothing is unmerged any more, and
    // the worker corrects itself to a deletion its tools cannot perform.
    // PR #249's third-round regression review found this declaration went
    // unread, the tree kept `c.txt` and the capture reported success.
    let _second_attempt = retry_in_place(&mut run, &mut process, &dispatched, &first.tree, 2);
    declare(&dispatched.worktree, "deleted c.txt\n");
    let mark = run.mark();
    let second = context!(run, process)
        .capture(dispatched.site())
        .expect("the retry's capture");
    assert!(second.unresolved.is_empty(), "{:?}", second.unresolved);
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 1);
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "consumed again: the revision was applied once"
    );
    let names = tree_names(&dispatched.worktree, &second.tree);
    assert!(
        !names.iter().any(|name| name == "c.txt")
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST)
            && names.iter().any(|name| name == "a.txt"),
        "the revised resolution is a deletion, applied by the engine: {names:?}"
    );
    assert!(
        !dispatched.worktree.join("c.txt").exists(),
        "the engine's `git rm --force` removed the file whose staged content `rm` would \
         otherwise have refused to touch"
    );
    assert_ne!(first.tree, second.tree);
    assert_eq!(
        run.fixture
            .manager
            .resolved_conflicts(&dispatched.slot)
            .expect("the resolve-undo read"),
        Vec::<String>::new(),
        "a path resolved by deletion has no index entry left for a declaration to govern"
    );

    // Attempt 3, the worker repeating itself: `deleted c.txt` declared again
    // for a path with no entry left. The deletion stands, the declaration
    // governs nothing — the index holds nothing the manifest governs, so it
    // is not read — and no `git rm` runs against a pathspec that matches
    // nothing. The worker's other edit is captured as usual, and the unread
    // manifest is removed with the capture like any other: at `6448262e` it
    // stayed, and a path recreated in the next attempt was governed by it in
    // the one after (PR #249's fifth-round adequacy and manifest-contract
    // reviews; the four-attempt test below walks that sequence).
    let _third_attempt = retry_in_place(&mut run, &mut process, &dispatched, &second.tree, 3);
    declare(&dispatched.worktree, "deleted c.txt\n");
    agent_edits(&dispatched.worktree);
    let third = context!(run, process)
        .capture(dispatched.site())
        .expect("a settled deletion is not re-applied");
    assert!(third.unresolved.is_empty());
    let names = tree_names(&dispatched.worktree, &third.tree);
    assert!(
        names.iter().any(|name| name == WORKED_PATH)
            && !names.iter().any(|name| name == "c.txt")
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "{names:?}"
    );
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "a manifest the capture did not read does not outlive the capture either"
    );
    assert!(process.balances());
    run.replay_twice_equal();
}

#[test]
fn a_tracked_file_of_the_manifests_name_is_the_repositorys_and_a_conflict_repair_there_is_refused()
{
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    // An ordinary attempt in a repository that tracks the name: the worker's
    // edit to that file is captured like any other. The second round's
    // unconditional exclusion kept the file's old content in the tree with no
    // refusal (PR #249's third-round regression review, finding 1).
    let mut run = Run::started("tracked-name-ordinary");
    let head = run.fixture.head.clone();
    let tracking = run.commit_with(
        &head,
        RESOLUTION_MANIFEST,
        "old application data\n",
        "tracks-the-name",
    );
    run.fixture.head = tracking;
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    write_file(
        &dispatched.worktree.join(RESOLUTION_MANIFEST),
        b"new application data\n",
    );
    agent_edits(&dispatched.worktree);
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("an ordinary capture");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, RESOLUTION_MANIFEST),
        b"new application data\n",
        "the repository's file is captured with the worker's edit"
    );
    assert!(
        tree_names(&dispatched.worktree, &capture.tree)
            .iter()
            .any(|name| name == WORKED_PATH)
    );
    assert!(process.balances());

    // A conflict repair materialized from a candidate that carries a file of
    // the name (the third-round record review's witness): the pick puts it in
    // the index, and the capture that needs the manifest refuses before it
    // stages anything, naming the collision — the repository's bytes are not
    // declarations, and a repository that has taken the name cannot run the
    // protocol.
    let mut run = Run::started("tracked-name-repair");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "published\n", "tracked-published");
    let source = run.commit_changing(
        &head,
        &[
            ("c.txt", Some("candidate\n")),
            (RESOLUTION_MANIFEST, Some("the candidate's own file\n")),
        ],
        "tracked-candidate",
    );
    let (dispatched, plan) = repair_from(&mut run, &conflicting, &source);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    assert_eq!(
        git(
            &dispatched.worktree,
            &["ls-files", "--", RESOLUTION_MANIFEST]
        ),
        RESOLUTION_MANIFEST,
        "the pick placed the candidate's file in the index"
    );
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
    declare(&dispatched.worktree, "resolved c.txt\n");
    let mark = run.mark();
    let refusal = context!(run, process)
        .capture(dispatched.site())
        .expect_err("a conflict repair cannot be declared where the name is tracked");
    assert!(
        matches!(&refusal, UpstrokeError::Refused { message }
            if message.contains("tracks `.upstroke-resolved`")
                && message.contains("cannot be declared")),
        "{refusal}"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);
    assert_eq!(
        unmerged_paths(&dispatched.worktree),
        ["c.txt"],
        "nothing was staged"
    );
    assert!(process.balances());

    // The same candidate picked cleanly: no entry for the manifest to govern,
    // so it is not read, and the candidate's file is captured as the data it
    // is — "the manifest is never part of a candidate" is a statement about
    // the worker's file, not about the name.
    let mut run = Run::started("tracked-name-clean");
    let head = run.fixture.head.clone();
    let source = run.commit_changing(
        &head,
        &[
            ("c.txt", Some("candidate\n")),
            (RESOLUTION_MANIFEST, Some("the candidate's own file\n")),
        ],
        "tracked-clean-candidate",
    );
    let (dispatched, plan) = repair_from(&mut run, &head, &source);
    assert_eq!(unmerged_paths(&dispatched.worktree), Vec::<String>::new());
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a clean pick captures like an ordinary attempt");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, RESOLUTION_MANIFEST),
        b"the candidate's own file\n"
    );
    assert!(process.balances());
}

#[test]
fn an_ignored_manifest_is_read_and_kept_out_of_the_candidate_by_the_ignore_rules_alone() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    // The repository ignores the engine's bookkeeping file — a reasonable
    // thing to do — and a required clean filter is declared for it too, so
    // that any `add` reaching the file fails loudly. The second round's
    // exclusion, exactly naming an ignored path, made `git add -A` exit 1
    // (PR #249's third-round manifest-contract review, finding 1).
    let mut run = Run::started("ignored-manifest");
    let head = run.fixture.head.clone();
    let ignoring = run.commit_with(
        &head,
        ".gitignore",
        &format!("{RESOLUTION_MANIFEST}\n"),
        "ignores-the-name",
    );
    let conflicting = run.commit_with(&ignoring, "c.txt", "published\n", "ignored-published");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    write_file(
        &dispatched.worktree.join(".gitattributes"),
        format!("{RESOLUTION_MANIFEST} filter=manifest_probe\n").as_bytes(),
    );
    git(
        &dispatched.worktree,
        &["config", "filter.manifest_probe.clean", "false"],
    );
    git(
        &dispatched.worktree,
        &["config", "filter.manifest_probe.required", "true"],
    );
    write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
    declare(&dispatched.worktree, "resolved c.txt\n");
    assert_eq!(
        git(
            &dispatched.worktree,
            &["check-ignore", "--", RESOLUTION_MANIFEST]
        ),
        RESOLUTION_MANIFEST,
        "the manifest is ignored"
    );
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("an ignored manifest is read, and nothing tries to add it");
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == "c.txt")
            && names.iter().any(|name| name == ".gitattributes")
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "{names:?}"
    );
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "consumed like any manifest the capture acted on: `clean -x` reaches an ignored file"
    );
    assert!(process.balances());
}

#[test]
fn a_directory_of_the_manifests_name_is_the_repositorys_and_its_contents_are_captured() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let data = format!("{RESOLUTION_MANIFEST}/data.txt");

    // Untracked: the directory's contents are new files of the candidate.
    let mut run = Run::started("directory-untracked");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    agent_edits(&dispatched.worktree);
    write_file(
        &dispatched
            .worktree
            .join(RESOLUTION_MANIFEST)
            .join("data.txt"),
        b"ordinary project data\n",
    );
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("an ordinary capture");
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == WORKED_PATH) && names.contains(&data),
        "a directory is not the root-level protocol file, and its contents are captured: \
         {names:?}"
    );
    assert!(process.balances());

    // Tracked: an edit under it is captured. The second round's pathspec
    // excluded every descendant of the name and kept the old content
    // (PR #249's third-round manifest-contract review, finding 2).
    let mut run = Run::started("directory-tracked");
    let head = run.fixture.head.clone();
    let tracking = run.commit_with(&head, &data, "old project data\n", "tracks-a-directory");
    run.fixture.head = tracking;
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    write_file(
        &dispatched
            .worktree
            .join(RESOLUTION_MANIFEST)
            .join("data.txt"),
        b"new project data\n",
    );
    agent_edits(&dispatched.worktree);
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("an ordinary capture");
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, &data),
        b"new project data\n"
    );
    assert!(process.balances());

    // With a conflict to declare: the name is taken by a directory, the
    // worker cannot write the manifest there, and the capture refuses naming
    // what holds the name rather than failing on an I/O error.
    let mut run = Run::started("directory-conflict");
    let head = run.fixture.head.clone();
    let tracking = run.commit_with(&head, &data, "project data\n", "tracks-a-directory-too");
    let conflicting = run.commit_with(&tracking, "c.txt", "published\n", "directory-published");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
    let mark = run.mark();
    let refusal = context!(run, process)
        .capture(dispatched.site())
        .expect_err("the name is taken");
    assert!(
        matches!(&refusal, UpstrokeError::Refused { message }
            if message.contains("is a directory") && message.contains("cannot be declared")),
        "{refusal}"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);
    assert!(process.balances());
}

/// A file whose name begins and ends with a space, which Windows cannot hold
/// under its usual rules; the quoted form of the grammar exists for such names.
#[cfg(unix)]
#[test]
fn a_quoted_declaration_names_an_entry_exactly_whitespace_included() {
    let mut run = Run::started("quoted-whitespace");
    let head = run.fixture.head.clone();
    let spaced = " c.txt ";
    let ancestor = run.commit_with(&head, spaced, "shared\n", "space-shared");
    let base = run.commit_with(&ancestor, spaced, "published\n", "space-published");
    let source = run.commit_with(&ancestor, spaced, "candidate\n", "space-candidate");
    let (dispatched, plan) = repair_from(&mut run, &base, &source);
    assert_eq!(
        run.fixture
            .manager
            .unresolved_conflicts(&dispatched.slot)
            .expect("the unmerged read"),
        [spaced]
    );
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    write_file(&dispatched.worktree.join(spaced), b"resolved\n");

    // Unquoted, the whitespace is trimmed away and the entry stays undeclared.
    declare(&dispatched.worktree, "resolved  c.txt \n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    assert_eq!(capture.unresolved, [spaced]);

    // Quoted, the path is what the quotes hold. The second round's parser
    // trimmed inside the quotes as well, and PR #249's third-round
    // manifest-contract review (finding 4) found the real entry refused.
    declare(&dispatched.worktree, "resolved \" c.txt \"\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the quoted spelling captures");
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, spaced),
        b"resolved\n"
    );
    assert!(process.balances());
}

#[test]
fn a_declared_resolution_reaches_the_configured_checks_which_decide_what_they_detect() {
    // The worker declares a file resolved and leaves the markers in it. The
    // capture stages what is declared — the declaration is the worker's
    // signal, and no content read stands in for it — and what happens next
    // is the configured validation's: with no gate and no reviewer, nothing
    // detects the markers and the judgment accepts. `design/26` §26.4 says a
    // wrong declaration *reaches* the ordinary gates and review; it once said
    // it was *caught* by them, and PR #249's third-round record and
    // manifest-contract reviews both executed this shape against that word.
    let mut run = Run::started("wrong-declaration-reaches-judgment");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "published\n", "wrong-published");
    let (dispatched, mut plan) = repair_at(&mut run, &conflicting);
    plan.gates.clear();
    plan.reviewers.clear();
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let bytes = std::fs::read_to_string(dispatched.worktree.join("c.txt")).expect("c.txt");
    assert!(
        bytes.contains("<<<<<<<"),
        "the markers are in place:\n{bytes}"
    );
    declare(&dispatched.worktree, "resolved c.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the declaration is staged, markers and all");
    assert!(capture.unresolved.is_empty());
    assert!(
        String::from_utf8_lossy(&blob_in(&dispatched.worktree, &capture.tree, "c.txt"))
            .contains("<<<<<<<")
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
    assert!(
        assessed.failure.is_none(),
        "no cheap rung reads the markers: {:?}",
        assessed.failure
    );
    let inputs = run.review_inputs();
    let judgement = context!(run, process)
        .judge(
            dispatched.site(),
            &plan,
            Judging {
                run: &started,
                capture: &capture,
                assessed: &assessed,
            },
            &inputs,
            &|pass| crate::review::ReviewInvocations {
                pass: started.identities.review_pass(pass, 0),
                reask: started.identities.review_reask(pass, 0),
            },
        )
        .expect("judged");
    assert!(
        judgement.accepted(),
        "with no gate and no reviewer configured, the declared resolution is accepted: what \
         a wrong declaration reaches is the configured validation, which decides what it \
         detects"
    );
    assert!(process.balances());
}

#[test]
fn a_settled_deletion_is_not_revived_by_the_manifest_that_made_it_once_the_path_is_recreated() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    // PR #249's fourth-round regression and manifest-contract reviews, one
    // witness each: attempt 1 declares `deleted c.txt`; attempt 2 recreates
    // the file with a file write and leaves the manifest as it was; attempt 3
    // edits another file. At `b2946956` the third capture found the recreated
    // path governed again — the resolve-undo record survives the deletion,
    // and the ordinary addition put an index entry back beside it — reread
    // the standing declaration, and removed the file from the disk and the
    // candidate while reporting success. The capture that acts on a manifest
    // consumes it now, so attempts 2 and 3 have no declaration to reread, and
    // the recreated file is what it is: an ordinary addition.
    let mut run = Run::started("settled-deletion-recreated");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "published side\n", "recreated-published");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's first attempt starts");
    declare(&dispatched.worktree, "deleted c.txt\n");
    let first = context!(run, process)
        .capture(dispatched.site())
        .expect("the declared deletion captures");
    assert!(first.unresolved.is_empty());
    assert!(!dispatched.worktree.join("c.txt").exists());
    assert!(
        !tree_names(&dispatched.worktree, &first.tree)
            .iter()
            .any(|name| name == "c.txt")
    );
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "the capture that acted on the manifest consumed it"
    );
    assert_eq!(
        run.fixture
            .manager
            .resolved_conflicts(&dispatched.slot)
            .expect("the resolve-undo read"),
        Vec::<String>::new(),
        "a settled deletion governs nothing"
    );

    // Attempt 2: the worker recreates the path and declares nothing.
    let _second_attempt = retry_in_place(&mut run, &mut process, &dispatched, &first.tree, 2);
    write_file(
        &dispatched.worktree.join("c.txt"),
        b"replacement created on attempt 2\n",
    );
    let second = context!(run, process)
        .capture(dispatched.site())
        .expect("the recreated file is an ordinary addition");
    assert!(second.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &second.tree, "c.txt"),
        b"replacement created on attempt 2\n"
    );
    assert_eq!(
        run.fixture
            .manager
            .resolved_conflicts(&dispatched.slot)
            .expect("the resolve-undo read"),
        vec!["c.txt".to_owned()],
        "the index holds the path again beside the resolve-undo record that still names it: \
         governed once more, by whatever the next manifest says — and there is none"
    );

    // Attempt 3: another edit, still no manifest. The recreated file survives
    // on disk and in the candidate.
    let _third_attempt = retry_in_place(&mut run, &mut process, &dispatched, &second.tree, 3);
    agent_edits(&dispatched.worktree);
    let mark = run.mark();
    let third = context!(run, process)
        .capture(dispatched.site())
        .expect("an ordinary capture");
    assert!(third.unresolved.is_empty());
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 1);
    let names = tree_names(&dispatched.worktree, &third.tree);
    assert!(names.iter().any(|name| name == WORKED_PATH));
    assert!(
        dispatched.worktree.join("c.txt").is_file() && names.iter().any(|name| name == "c.txt"),
        "attempt 3 declared nothing, and the file recreated in attempt 2 is still on disk and \
         in the candidate: {names:?}"
    );
    assert_eq!(
        blob_in(&dispatched.worktree, &third.tree, "c.txt"),
        b"replacement created on attempt 2\n"
    );
    assert!(process.balances());
    run.replay_twice_equal();
}

#[test]
fn a_manifest_standing_where_a_tracked_directory_was_hides_none_of_its_deletions() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let data = format!("{RESOLUTION_MANIFEST}/data.txt");

    // An ordinary attempt (PR #249's fourth-round manifest-contract review,
    // finding 1): the base tracks a directory of the name; the worker deletes
    // its file and the directory with file operations, writes a regular file
    // at the name, and edits another file. The exclusion that keeps the
    // worker's file out is a directory prefix too, and at `b2946956` it kept
    // the deletion of `.upstroke-resolved/data.txt` out of the candidate with
    // it: the tree still held the file. What the index held under the name
    // is staged by its own pathspec now, deletions included, and the file at
    // the name — read by nothing here, since nothing is governed — stays out
    // of the candidate and is removed with the capture.
    let mut run = Run::started("displaced-directory");
    let head = run.fixture.head.clone();
    run.fixture.head = run.commit_with(
        &head,
        &data,
        "repository data\n",
        "tracks-a-directory-displaced",
    );
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    remove_file(
        &dispatched
            .worktree
            .join(RESOLUTION_MANIFEST)
            .join("data.txt"),
    );
    remove_dir(&dispatched.worktree.join(RESOLUTION_MANIFEST));
    agent_edits(&dispatched.worktree);
    declare(&dispatched.worktree, "resolved worked.txt\n");
    write_file(
        &dispatched.worktree.join("sub").join(RESOLUTION_MANIFEST),
        b"nested application data\n",
    );
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("an ordinary capture");
    assert!(capture.unresolved.is_empty());
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == WORKED_PATH)
            && names
                .iter()
                .any(|name| name == &format!("sub/{RESOLUTION_MANIFEST}"))
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST)
            && !names.iter().any(|name| name == &data),
        "the worker's edits and the directory's deletion are in the tree, the worker's file \
         is not: {names:?}"
    );
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "a manifest the capture did not read is removed all the same"
    );
    assert!(process.balances());

    // A conflict repair whose worker removes the directory and declares: the
    // regular file at the name is the worker's manifest, read and consumed,
    // and the directory's deletion is in the tree beside the resolution.
    let mut run = Run::started("displaced-directory-repair");
    let head = run.fixture.head.clone();
    let tracking = run.commit_with(
        &head,
        &data,
        "repository data\n",
        "tracks-a-directory-displaced-too",
    );
    let conflicting = run.commit_with(&tracking, "c.txt", "published\n", "displaced-published");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    remove_file(
        &dispatched
            .worktree
            .join(RESOLUTION_MANIFEST)
            .join("data.txt"),
    );
    remove_dir(&dispatched.worktree.join(RESOLUTION_MANIFEST));
    write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
    declare(&dispatched.worktree, "resolved c.txt\n");
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the file at the name is the worker's manifest");
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 1);
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == "c.txt")
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST)
            && !names.iter().any(|name| name == &data),
        "{names:?}"
    );
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, "c.txt"),
        b"resolved\n"
    );
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "consumed"
    );
    assert!(process.balances());
}

#[test]
fn a_tracked_file_of_the_manifests_name_in_another_case_is_the_repositorys_on_every_platform() {
    const UPPER: &str = ".UPSTROKE-RESOLVED";

    // PR #249's fourth-round manifest-contract review, finding 2, natively on
    // the Windows guest: the repository tracks `.UPSTROKE-RESOLVED` holding
    // application data; the worker resolves a conflict and writes its
    // manifest at the lowercase name — which, on a checkout that folds case,
    // *is* the tracked file. At `b2946956` both exact-spelling reads answered
    // nothing, the name was classified as the worker's manifest, the
    // repository's file was read as declarations, and the `add -A` staged the
    // declaration text into the candidate under the tracked name. A name the
    // index holds in any case is the repository's now, on every platform, so
    // that the repository means one thing wherever it is checked out; the
    // refusal names the index's spelling.
    let mut run = Run::started("tracked-name-in-another-case");
    let head = run.fixture.head.clone();
    let tracking = run.commit_with(
        &head,
        UPPER,
        "application data\n",
        "tracks-the-name-in-caps",
    );
    let conflicting = run.commit_with(&tracking, "c.txt", "published\n", "caps-published");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
    declare(&dispatched.worktree, "resolved c.txt\n");
    let folds_case = std::fs::read(dispatched.worktree.join(UPPER)).expect("the tracked file")
        == b"resolved c.txt\n";
    assert_eq!(
        folds_case,
        cfg!(any(windows, target_os = "macos")),
        "on a checkout that folds case the worker's write to the lowercase name lands in the \
         tracked file (measured on the Windows guest); on Linux it makes a second file"
    );
    let mark = run.mark();
    let refusal = context!(run, process)
        .capture(dispatched.site())
        .expect_err("the name is taken, in another case");
    assert!(
        matches!(&refusal, UpstrokeError::Refused { message }
            if message.contains("tracks `.UPSTROKE-RESOLVED`")
                && message.contains("by case alone")
                && message.contains("cannot be declared")),
        "{refusal}"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 0);
    assert_eq!(
        unmerged_paths(&dispatched.worktree),
        ["c.txt"],
        "nothing was staged"
    );
    assert!(process.balances());

    // An ordinary attempt in that repository: the worker's edit to the tracked
    // file is captured like any other, whatever the case of the name.
    let mut run = Run::started("tracked-name-in-another-case-ordinary");
    let head = run.fixture.head.clone();
    run.fixture.head = run.commit_with(
        &head,
        UPPER,
        "old application data\n",
        "tracks-caps-ordinary",
    );
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    write_file(&dispatched.worktree.join(UPPER), b"new application data\n");
    agent_edits(&dispatched.worktree);
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("an ordinary capture");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, UPPER),
        b"new application data\n"
    );
    assert!(
        tree_names(&dispatched.worktree, &capture.tree)
            .iter()
            .any(|name| name == WORKED_PATH)
    );
    assert!(process.balances());
}

#[test]
fn a_declaration_no_capture_read_does_not_outlive_it_so_a_recreated_path_is_governed_by_no_stale_one()
 {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    // PR #249's fifth-round adequacy and manifest-contract reviews, one
    // witness each, in their shape: the fourth round made the capture that
    // *acts on* a manifest remove it, and this sequence never acts on the one
    // it loses to. Attempt 1 declares `deleted c.txt`, consumed. Attempt 2
    // declares `deleted c.txt` again while the path has no entry, and edits
    // another file: nothing is governed, the manifest is not read — and at
    // `6448262e` it was kept. Attempt 3 recreates `c.txt`: an ordinary
    // addition, after which the index holds the path beside the resolve-undo
    // record that survived the deletion, so the path is governed again.
    // Attempt 4 edits another file — and at `6448262e` its capture read
    // attempt 2's standing declaration, ran `git rm --force`, and reported
    // success with the replacement gone from the disk and the candidate. The
    // capture that finds nothing for a manifest to govern removes it unread
    // now, so no declaration outlives the capture of the attempt that wrote
    // it, whether it was acted on or not, and there is nothing for attempt
    // 4's capture to read.
    let mut run = Run::started("unread-declaration-recreated");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "published side\n", "unread-published");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    let manifest = dispatched.worktree.join(RESOLUTION_MANIFEST);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's first attempt starts");

    // Attempt 1: the declared deletion, acted on and consumed.
    declare(&dispatched.worktree, "deleted c.txt\n");
    let first = context!(run, process)
        .capture(dispatched.site())
        .expect("the declared deletion captures");
    assert!(first.unresolved.is_empty());
    assert!(!dispatched.worktree.join("c.txt").exists());
    assert!(
        !manifest.exists(),
        "consumed by the capture that acted on it"
    );
    assert_eq!(
        run.fixture
            .manager
            .resolved_conflicts(&dispatched.slot)
            .expect("the resolve-undo read"),
        Vec::<String>::new(),
        "a settled deletion governs nothing"
    );

    // Attempt 2: the worker repeats itself for the settled path and edits
    // another file. Nothing is governed; the manifest is not read; the other
    // edit is captured; and the manifest is removed with the capture.
    let _second_attempt = retry_in_place(&mut run, &mut process, &dispatched, &first.tree, 2);
    declare(&dispatched.worktree, "deleted c.txt\n");
    agent_edits(&dispatched.worktree);
    let mark = run.mark();
    let second = context!(run, process)
        .capture(dispatched.site())
        .expect("a repeated settled deletion captures the other edit");
    assert!(second.unresolved.is_empty());
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 1);
    let names = tree_names(&dispatched.worktree, &second.tree);
    assert!(
        names.iter().any(|name| name == WORKED_PATH)
            && !names.iter().any(|name| name == "c.txt")
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "{names:?}"
    );
    assert!(!dispatched.worktree.join("c.txt").exists());
    assert!(
        !manifest.exists(),
        "the manifest no capture read does not outlive the capture that found it: at \
         `6448262e` it stayed here, unread, and attempt 4 read it"
    );
    assert_eq!(
        run.fixture
            .manager
            .resolved_conflicts(&dispatched.slot)
            .expect("the resolve-undo read"),
        Vec::<String>::new()
    );

    // Attempt 3: the worker recreates the path and declares nothing. An
    // ordinary addition — and the path is governed again, the resolve-undo
    // record having survived the deletion.
    let _third_attempt = retry_in_place(&mut run, &mut process, &dispatched, &second.tree, 3);
    write_file(
        &dispatched.worktree.join("c.txt"),
        b"replacement created on attempt 3\n",
    );
    let third = context!(run, process)
        .capture(dispatched.site())
        .expect("the recreated file is an ordinary addition");
    assert!(third.unresolved.is_empty());
    assert_eq!(
        blob_in(&dispatched.worktree, &third.tree, "c.txt"),
        b"replacement created on attempt 3\n"
    );
    assert_eq!(
        run.fixture
            .manager
            .resolved_conflicts(&dispatched.slot)
            .expect("the resolve-undo read"),
        vec!["c.txt".to_owned()],
        "governed once more, by whatever the next manifest says — and no earlier one is there \
         to say anything"
    );
    assert!(!manifest.exists());

    // Attempt 4: another edit, no manifest. The state the fifth round's
    // witnesses lost the replacement in.
    let _fourth_attempt = retry_in_place(&mut run, &mut process, &dispatched, &third.tree, 4);
    write_file(
        &dispatched.worktree.join(WORKED_PATH),
        b"unrelated fourth attempt edit\n",
    );
    let mark = run.mark();
    let fourth = context!(run, process)
        .capture(dispatched.site())
        .expect("an ordinary capture");
    assert!(fourth.unresolved.is_empty());
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 1);
    let names = tree_names(&dispatched.worktree, &fourth.tree);
    assert!(
        dispatched.worktree.join("c.txt").is_file() && names.iter().any(|name| name == "c.txt"),
        "attempt 4 declared nothing, and the file recreated in attempt 3 is on disk and in the \
         candidate: {names:?}"
    );
    assert_eq!(
        blob_in(&dispatched.worktree, &fourth.tree, "c.txt"),
        b"replacement created on attempt 3\n"
    );
    assert_eq!(
        blob_in(&dispatched.worktree, &fourth.tree, WORKED_PATH),
        b"unrelated fourth attempt edit\n"
    );
    assert!(process.balances());
    run.replay_twice_equal();
}

#[test]
fn an_ignored_manifest_standing_where_a_tracked_directory_was_captures() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let data = format!("{RESOLUTION_MANIFEST}/data.txt");

    // PR #249's fifth-round regression review: the base tracks
    // `.upstroke-resolved/data.txt` and ignores `.upstroke-resolved`; the
    // worker deletes the file and its directory with file operations, writes
    // its manifest at the name and edits another file. The fourth round's
    // `add -A` of what the index held under the name staged the deletion and
    // then exited 1 — its pathspec `<name>/` names an ignored regular file at
    // `<name>` as a path under it, and `add -A` collects the ignored paths its
    // pathspec names — so `git_ok` aborted the capture before the ordinary
    // staging, `write-tree` and the gates, with the declared resolution
    // already staged in the repair shape. `add -u` walks the index alone.
    // Both shapes the reviewer executed: an ordinary attempt, and a conflict
    // repair whose declaration is read from the ignored file.
    for repair in [false, true] {
        let mut run = Run::started(if repair {
            "ignored-displaced-repair"
        } else {
            "ignored-displaced"
        });
        let head = run.fixture.head.clone();
        let tracking = run.commit_with(
            &head,
            &data,
            "repository data\n",
            "ignored-displaced-tracks",
        );
        let ignoring = run.commit_with(
            &tracking,
            ".gitignore",
            &format!("{RESOLUTION_MANIFEST}\n"),
            "ignored-displaced-ignores",
        );
        let (dispatched, plan) = if repair {
            let conflicting = run.commit_with(
                &ignoring,
                "c.txt",
                "published\n",
                "ignored-displaced-published",
            );
            let (dispatched, plan) = repair_at(&mut run, &conflicting);
            assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
            (dispatched, plan)
        } else {
            run.fixture.head = ignoring;
            let dispatched = run.dispatch(ALPHA, 0);
            let plan = run.attempt_plan(ALPHA, 1);
            (dispatched, plan)
        };
        let mut process = Process::new();
        context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the attempt starts");
        remove_file(
            &dispatched
                .worktree
                .join(RESOLUTION_MANIFEST)
                .join("data.txt"),
        );
        remove_dir(&dispatched.worktree.join(RESOLUTION_MANIFEST));
        agent_edits(&dispatched.worktree);
        if repair {
            write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
            declare(&dispatched.worktree, "resolved c.txt\n");
        } else {
            declare(&dispatched.worktree, "resolved worked.txt\n");
        }
        assert_eq!(
            git(
                &dispatched.worktree,
                &["check-ignore", "--no-index", "--", RESOLUTION_MANIFEST]
            ),
            RESOLUTION_MANIFEST,
            "the manifest is ignored"
        );
        let mark = run.mark();
        let capture = context!(run, process)
            .capture(dispatched.site())
            .unwrap_or_else(|error| {
                panic!(
                    "repair={repair}: an ignored manifest standing where a tracked directory \
                     was must capture, and the capture failed: {error}"
                )
            });
        assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
        assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 1);
        let names = tree_names(&dispatched.worktree, &capture.tree);
        assert!(
            names.iter().any(|name| name == WORKED_PATH)
                && names.iter().any(|name| name == ".gitignore")
                && !names.iter().any(|name| name == &data)
                && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
            "repair={repair}: the edit is in the tree, the directory's file and the worker's \
             file are not: {names:?}"
        );
        if repair {
            assert_eq!(
                blob_in(&dispatched.worktree, &capture.tree, "c.txt"),
                b"resolved\n"
            );
        }
        assert!(
            !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
            "repair={repair}: removed, `clean -x` reaching an ignored file"
        );
        assert!(process.balances());
    }
}

#[test]
fn an_untracked_file_of_the_manifests_name_in_another_case_is_the_workers_where_the_checkout_folds_case()
 {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    const VARIANT: &str = ".Upstroke-Resolved";

    // PR #249's fifth-round manifest-contract review, natively on the Windows
    // guest: an untracked `.Upstroke-Resolved` is in the directory when the
    // worker writes its declaration through `.upstroke-resolved`. On a
    // checkout that folds case the two names are one file, listed by the
    // directory's spelling, and at `6448262e` the exact-spelling reads found
    // nothing under the lowercase name: the worker's manifest was classified
    // ignored, no exclusion was appended, the bare `add -A` staged it into the
    // candidate as `.Upstroke-Resolved` holding the declaration text, and the
    // `clean` — spelt as written — left it on disk. The classification now
    // carries the spelling the checkout lists the file by, and the read, the
    // exclusion and the removal all name it so. On a checkout that does not
    // fold case the variant is a second file of the repository's, captured as
    // one, and the file spelt as written is the manifest.
    let mut run = Run::started("untracked-name-in-another-case");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "published\n", "variant-published");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
    write_file(
        &dispatched.worktree.join(VARIANT),
        b"# written first, under another case\n",
    );
    declare(&dispatched.worktree, "resolved c.txt\n");
    let folds_case = std::fs::read(dispatched.worktree.join(VARIANT)).expect("the variant")
        == b"resolved c.txt\n";
    assert_eq!(
        folds_case,
        cfg!(any(windows, target_os = "macos")),
        "on a checkout that folds case the worker's write to the lowercase name lands in the \
         entry the directory already held (measured on the Windows guest); on Linux it makes \
         a second file"
    );
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the worker's manifest is read by the spelling the checkout lists");
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    assert_eq!(run.count_after(mark, STAGE, HookPhase::After), 1);
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, "c.txt"),
        b"resolved\n"
    );
    let names = tree_names(&dispatched.worktree, &capture.tree);
    if folds_case {
        assert!(
            !names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(RESOLUTION_MANIFEST)),
            "one file, the worker's manifest, kept out of the candidate under the spelling \
             the checkout lists: {names:?}"
        );
        assert!(
            !dispatched.worktree.join(RESOLUTION_MANIFEST).exists()
                && !dispatched.worktree.join(VARIANT).exists(),
            "and removed under that spelling"
        );
    } else {
        assert!(
            names.iter().any(|name| name == VARIANT)
                && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
            "the variant is a second file, captured as one; the manifest is not: {names:?}"
        );
        assert_eq!(
            blob_in(&dispatched.worktree, &capture.tree, VARIANT),
            b"# written first, under another case\n"
        );
        assert!(
            !dispatched.worktree.join(RESOLUTION_MANIFEST).exists()
                && dispatched.worktree.join(VARIANT).is_file(),
            "the manifest is removed and the second file is not"
        );
    }
    assert!(process.balances());
}

#[test]
fn a_capture_over_a_deleted_index_is_refused_at_its_first_read() {
    let mut run = Run::started("f-capture-index");
    let dispatched = run.dispatch(ALPHA, 0);
    agent_edits(&dispatched.worktree);
    let entry = git_dir(&dispatched.worktree);
    remove_file(&entry.join("index"));
    match super::capture_tree(&run.fixture.manager, &mut run.hooks, dispatched.site()) {
        Err(UpstrokeError::RegistryRefused { message }) => assert!(
            message.contains("the capture, in the checkout") && message.contains("index"),
            "{message}"
        ),
        other => panic!("the capture's first read refuses: {other:?}"),
    }
    assert!(
        !entry.join("index").exists(),
        "nothing the capture ran wrote the index again"
    );
}

/// A worktree whose `.git` file names a repository the worker made is refused
/// before Git runs there. That repository records a `.gitignore` it keeps out
/// of the worktree and whose object it lacks, and names a remote to fetch it
/// from: a command that reads the ignore files starts the program that remote
/// names, as the control shows with plain Git. The capture is refused by the
/// check that reads files alone, and the program has not run.
#[test]
fn a_worktree_whose_git_file_names_another_repository_is_refused_before_git_runs() {
    let mut run = Run::started("f-capture-git-file");
    let dispatched = run.dispatch(ALPHA, 0);
    let worktree = &dispatched.worktree;
    agent_edits(worktree);
    let marker = run.fixture.root.join("planted-ran");
    git(worktree, &["init", "-q", "--bare", ".own"]);
    let own = |args: &[&str]| {
        let mut argv = vec!["--git-dir=.own"];
        argv.extend(args);
        git(worktree, &argv);
    };
    own(&["config", "core.bare", "false"]);
    own(&["config", "core.worktree", &worktree.display().to_string()]);
    let recorded = format!("100644,{},.gitignore", "1".repeat(40));
    own(&["update-index", "--add", "--cacheinfo", &recorded]);
    own(&["update-index", "--skip-worktree", ".gitignore"]);
    let itself = worktree.join(".own").display().to_string();
    own(&["config", "remote.own.url", &itself]);
    own(&["config", "remote.own.promisor", "true"]);
    let planted = format!("printf 'ran\\n' >> '{}'; :", marker.display());
    own(&["config", "remote.own.uploadpack", &planted]);
    write_file(&worktree.join(".git"), b"gitdir: .own\n");

    #[cfg(unix)]
    {
        git(
            worktree,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        );
        assert!(
            marker.exists(),
            "plain Git starts the program the remote names, so the marker measures something"
        );
        remove_file(&marker);
    }
    match super::capture_tree(&run.fixture.manager, &mut run.hooks, dispatched.site()) {
        Err(UpstrokeError::RegistryRefused { message }) => assert!(
            message.starts_with("the capture, in the checkout") && message.contains(".git"),
            "{message}"
        ),
        other => panic!("the capture refuses the worktree: {other:?}"),
    }
    assert!(!marker.exists(), "no Git ran in the worker's repository");
}

/// Git takes `gitdir: ` with one space off a `.git` file and only line ends
/// off its end, so a second space begins the path and makes it relative to the
/// worktree. A worker can put a repository there and write the run's own entry
/// after the second space: the check that reads files alone must refuse what
/// Git would not open as that entry, before Git runs.
#[cfg(unix)]
#[test]
fn a_git_file_with_a_second_space_is_refused_before_git_runs() {
    let mut run = Run::started("f-capture-git-space");
    let dispatched = run.dispatch(ALPHA, 0);
    let worktree = &dispatched.worktree;
    agent_edits(worktree);
    let marker = run.fixture.root.join("planted-ran");
    let planted = format!(" {}", git_dir(worktree).display());
    git(worktree, &["init", "-q", "--bare", &planted]);
    let selected = format!("--git-dir={planted}");
    let own = |args: &[&str]| {
        let mut argv = vec![selected.as_str()];
        argv.extend(args);
        git(worktree, &argv);
    };
    own(&["config", "core.bare", "false"]);
    own(&["config", "core.worktree", &worktree.display().to_string()]);
    let recorded = format!("100644,{},.gitignore", "1".repeat(40));
    own(&["update-index", "--add", "--cacheinfo", &recorded]);
    own(&["update-index", "--skip-worktree", ".gitignore"]);
    let itself = worktree.join(&planted).display().to_string();
    own(&["config", "remote.own.url", &itself]);
    own(&["config", "remote.own.promisor", "true"]);
    let program = format!("printf 'ran\\n' >> '{}'; :", marker.display());
    own(&["config", "remote.own.uploadpack", &program]);
    write_file(
        &worktree.join(".git"),
        format!("gitdir: {planted}\n").as_bytes(),
    );

    git(
        worktree,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    );
    assert!(
        marker.exists(),
        "plain Git opens the planted repository, so the marker measures something"
    );
    remove_file(&marker);
    let captured = super::capture_tree(&run.fixture.manager, &mut run.hooks, dispatched.site());
    assert!(!marker.exists(), "no Git ran in the worker's repository");
    match captured {
        Err(UpstrokeError::RegistryRefused { message }) => assert!(
            message.starts_with("the capture, in the checkout") && message.contains(".git"),
            "{message}"
        ),
        other => panic!("the capture refuses the worktree: {other:?}"),
    }
}

#[test]
fn a_capture_whose_index_is_deleted_before_its_write_tree_is_refused_at_the_check_before_it() {
    let mut run = Run::started("f-capture-write-tree");
    let dispatched = run.dispatch(ALPHA, 0);
    agent_edits(&dispatched.worktree);
    let index = git_dir(&dispatched.worktree).join("index");
    let manager = run.fixture.manager.clone();
    let mut hooks = ActAtPhase {
        inner: &mut run.hooks,
        at: (WRITE_TREE, HookPhase::Before),
        act: Some(Box::new(move || remove_file(&index))),
    };
    match super::capture_tree(&manager, &mut hooks, dispatched.site()) {
        Err(UpstrokeError::RegistryRefused { message }) => {
            assert!(
                message.contains("write-tree") && message.contains("index"),
                "{message}"
            );
        }
        other => panic!("the check before the write refuses: {other:?}"),
    }
}

/// The words both of the capture's answers for a repository standing in the
/// worktree begin with — the untracked one's and the one in a recorded path's
/// place — for the repository at `path`.
fn a_repository_inside_the_worktree(path: &str) -> String {
    format!(
        "`{path}` is a Git repository inside the worktree, and Upstroke's Git does not look \
         inside one."
    )
}

/// What a worker leaves at `at` when it makes a Git repository there and
/// commits one file in it.
fn leave_a_repository_with_one_commit(at: &std::path::Path) {
    write_file(&at.join("inner.txt"), b"the nested repository's own file\n");
    git(at, &["init", "-q"]);
    git(at, &["add", "inner.txt"]);
    git(
        at,
        &[
            "-c",
            "user.name=upstroke tests",
            "-c",
            "user.email=test@upstroke.local",
            "commit",
            "-q",
            "-m",
            "the nested repository's commit",
        ],
    );
    assert_eq!(
        git(at, &["rev-list", "--count", "HEAD"]),
        "1",
        "a repository with one commit stands at {}",
        at.display()
    );
}

#[test]
fn a_repository_in_a_conflicted_files_place_is_refused_before_the_conflict() {
    use crate::ladder::FailureKind;
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let data = format!("{RESOLUTION_MANIFEST}/data.txt");

    // A repair whose `c.txt` is conflicted; the worker deletes the file and
    // leaves a repository with one commit under its name. The capture's first
    // question finds the repository, so the conflict, the manifest and the
    // staging are never reached: the capture names it, stages nothing,
    // carries the base's tree and leaves the index unmerged, and the attempt
    // is assessed on the capture's sentence. In the second run the manifest's
    // name is taken by a directory, which a capture that read the manifest
    // fails on, so the same answers there show the manifest was not read.
    for name_taken in [false, true] {
        let mut run = Run::started(if name_taken {
            "repository-in-a-conflicted-place-name-taken"
        } else {
            "repository-in-a-conflicted-place"
        });
        let tracks_a_directory = name_taken.then(|| {
            run.commit_with(
                &run.fixture.head,
                &data,
                "project data\n",
                "repository-in-a-conflicted-place-tracks-a-directory",
            )
        });
        let base = tracks_a_directory.as_deref().unwrap_or(&run.fixture.head);
        let conflicting = run.commit_with(
            base,
            "c.txt",
            "published\n",
            "repository-in-a-conflicted-place-published",
        );
        let (dispatched, plan) = repair_at(&mut run, &conflicting);
        assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
        let mut process = Process::new();
        let started = context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the repair's attempt starts");
        remove_file(&dispatched.worktree.join("c.txt"));
        leave_a_repository_with_one_commit(&dispatched.worktree.join("c.txt"));
        if name_taken {
            match run.fixture.manager.resolution_manifest(&dispatched.slot) {
                Err(UpstrokeError::Refused { message }) => assert!(
                    message.contains("is a directory") && message.contains("cannot be declared"),
                    "{message}"
                ),
                other => panic!(
                    "the manifest's name is taken by a directory, so reading the manifest is \
                     an error: {other:?}"
                ),
            }
        }

        let mark = run.mark();
        let capture = context!(run, process)
            .capture(dispatched.site())
            .unwrap_or_else(|error| {
                panic!(
                    "name_taken={name_taken}: a repository in the conflicted file's place is \
                     answered by the capture, and it failed: {error}"
                )
            });
        let refusal = capture.refused.as_deref().unwrap_or_else(|| {
            panic!("name_taken={name_taken}: the capture refuses the worktree: {capture:?}")
        });
        assert!(
            refusal.starts_with(&a_repository_inside_the_worktree("c.txt")),
            "name_taken={name_taken}: the refusal names `c.txt`: {refusal}"
        );
        assert!(
            capture.unresolved.is_empty(),
            "name_taken={name_taken}: the refusal comes before the conflict is read: {:?}",
            capture.unresolved
        );
        assert_eq!(
            run.count_after(mark, STAGE, HookPhase::Before),
            0,
            "name_taken={name_taken}: nothing was staged"
        );
        assert_eq!(
            run.count_after(mark, WRITE_TREE, HookPhase::Before),
            0,
            "name_taken={name_taken}: and no tree was written"
        );
        assert_eq!(
            capture.tree,
            tree_of(&run, &conflicting),
            "name_taken={name_taken}: the refused capture names the tree the worktree started \
             from"
        );
        let unmerged = git(&dispatched.worktree, &["ls-files", "--unmerged"]);
        assert!(
            unmerged.lines().count() >= 2 && unmerged.lines().all(|line| line.ends_with("\tc.txt")),
            "name_taken={name_taken}: the index still holds `c.txt` unmerged: {unmerged}"
        );
        let diff = run
            .fixture
            .manager
            .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
            .expect("diff");
        let failure = context!(run, process)
            .assess(
                dispatched.site(),
                &plan,
                &started,
                &capture,
                &diff,
                crate::ir::TaskKind::Fix,
            )
            .expect("assessed")
            .failure
            .unwrap_or_else(|| panic!("name_taken={name_taken}: a refused capture fails"));
        assert_eq!(failure.kind, FailureKind::ReviewInputOpaque);
        assert_eq!(failure.reason, refusal);
        if name_taken {
            assert!(
                dispatched.worktree.join(RESOLUTION_MANIFEST).is_dir()
                    && dispatched.worktree.join(&data).is_file(),
                "the directory at the manifest's name still stands"
            );
        }
        assert!(process.balances());
    }
}

/// A started repair whose one conflicted path is `path`: `commit_with` makes
/// an ancestor holding `content` there on the fixture's head, and two commits
/// on the ancestor that each add their own line to it, and `repair_from`
/// dispatches the repair at the first with the second as its candidate.
/// Returns the dispatched repair, its plan, its started attempt and its base.
/// `name` names the commits' scratch files.
fn a_repair_conflicted_at(
    run: &mut Run,
    process: &mut Process,
    path: &str,
    content: &str,
    name: &str,
) -> (Dispatched, AttemptPlan, AttemptRun, String) {
    let ancestor = run.commit_with(
        &run.fixture.head,
        path,
        content,
        &format!("{name}-ancestor"),
    );
    let base = run.commit_with(
        &ancestor,
        path,
        &format!("{content}# the base's line\n"),
        &format!("{name}-base"),
    );
    let candidate = run.commit_with(
        &ancestor,
        path,
        &format!("{content}# the candidate's line\n"),
        &format!("{name}-candidate"),
    );
    let (dispatched, plan) = repair_from(run, &base, &candidate);
    assert_eq!(unmerged_paths(&dispatched.worktree), [path]);
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    (dispatched, plan, started, base)
}

/// Captures and assesses the started `repair` once its worker has declared
/// `declared` deleted, and holds what a capture refused after the declared
/// resolutions holds: the staging was reached, so the first asking passed;
/// the capture is refused, carries the base's tree and leaves nothing
/// unresolved; the attempt is assessed as `ReviewInputOpaque` on the
/// refusal; and nothing but the declared deletion is staged, the manifest
/// standing unstaged. Returns the refusal.
fn refused_after_the_declared_deletion(
    run: &mut Run,
    process: &mut Process,
    repair: &(Dispatched, AttemptPlan, AttemptRun, String),
    declared: &str,
) -> String {
    use crate::ladder::FailureKind;
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let (dispatched, plan, started, base) = repair;
    declare(&dispatched.worktree, &format!("deleted {declared}\n"));
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .unwrap_or_else(|error| {
            panic!("a refusal after the declared resolutions is a capture, and it failed: {error}")
        });
    assert_eq!(
        run.count_after(mark, STAGE, HookPhase::Before),
        1,
        "the first asking passed, so the staging was reached"
    );
    assert_eq!(
        run.count_after(mark, WRITE_TREE, HookPhase::Before),
        0,
        "and no tree was written"
    );
    let refusal = capture
        .refused
        .as_deref()
        .unwrap_or_else(|| panic!("the capture refuses the worktree: {capture:?}"));
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    assert_eq!(
        capture.tree,
        tree_of(run, base),
        "the refused capture carries the base's tree"
    );
    assert_eq!(&capture.parent, base);
    assert_eq!(
        git(
            &dispatched.worktree,
            &["diff", "--cached", "--name-status", base]
        ),
        format!("D\t{declared}"),
        "nothing but the declared deletion is staged"
    );
    assert_eq!(git(&dispatched.worktree, &["ls-files", "--unmerged"]), "");
    assert!(
        dispatched.worktree.join(RESOLUTION_MANIFEST).is_file()
            && git(
                &dispatched.worktree,
                &["ls-files", "--", RESOLUTION_MANIFEST]
            )
            .is_empty(),
        "the manifest stands, unstaged"
    );
    let diff = run
        .fixture
        .manager
        .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
        .expect("diff");
    let failure = context!(run, process)
        .assess(
            dispatched.site(),
            plan,
            started,
            &capture,
            &diff,
            crate::ir::TaskKind::Fix,
        )
        .expect("assessed")
        .failure
        .expect("a refused capture fails");
    assert_eq!(failure.kind, FailureKind::ReviewInputOpaque);
    assert_eq!(failure.reason, refusal);
    assert!(process.balances());
    failure.reason
}

#[test]
fn a_declared_deletion_that_uncovers_a_repository_is_refused() {
    // A repair whose conflicted `vendored/c.txt` is the only tracked file of
    // its directory. The worker deletes the file, leaves a repository in the
    // directory and declares the file deleted. The capture's first asking
    // passes, because the index still records entries there, so Git walks
    // the directory as the worktree's own; the declared deletion leaves none,
    // the directory is then a repository to Git, and the staging's second
    // asking names it before its `add -A` would look inside. Held for a
    // repository without a commit and for one with a commit.
    for with_a_commit in [false, true] {
        let mut run = Run::started(if with_a_commit {
            "uncovered-repository-committed"
        } else {
            "uncovered-repository"
        });
        let mut process = Process::new();
        let repair = a_repair_conflicted_at(
            &mut run,
            &mut process,
            "vendored/c.txt",
            "vendored\n",
            if with_a_commit {
                "uncovered-committed"
            } else {
                "uncovered"
            },
        );
        let directory = repair.0.worktree.join("vendored");
        remove_file(&directory.join("c.txt"));
        if with_a_commit {
            leave_a_repository_with_one_commit(&directory);
        } else {
            git(&directory, &["init", "-q"]);
        }
        let refusal =
            refused_after_the_declared_deletion(&mut run, &mut process, &repair, "vendored/c.txt");
        assert!(
            refusal.starts_with(&a_repository_inside_the_worktree("vendored")),
            "with_a_commit={with_a_commit}: {refusal}"
        );
    }
}

#[test]
fn a_declared_deletion_of_an_ignore_file_is_asked_about_again() {
    // A repair whose conflicted file is the `.gitignore` that hides
    // `hidden/`, where the worker leaves a repository; the worker declares
    // the ignore file deleted, and the engine's `git rm` deletes it. The
    // first asking passes, because Git ignores the repository; once the
    // declared deletion has removed the ignore file, the staging's second
    // asking names the repository.
    let mut run = Run::started("declared-ignore-deletion");
    let mut process = Process::new();
    let repair =
        a_repair_conflicted_at(&mut run, &mut process, ".gitignore", "hidden/\n", "ignore");
    leave_a_repository_with_one_commit(&repair.0.worktree.join("hidden"));
    let refusal =
        refused_after_the_declared_deletion(&mut run, &mut process, &repair, ".gitignore");
    assert!(
        refusal.starts_with(&a_repository_inside_the_worktree("hidden")),
        "{refusal}"
    );
}

#[test]
fn a_repository_uncovered_by_a_declared_deletion_is_refused_when_git_cannot_open_it() {
    // The same repair, but Git cannot open the repository the worker leaves in
    // `hidden/`. While the ignore file stands Git does not look there, so the
    // first asking passes; the asking after the declared deletion gets no
    // listing, and that is the refusal.
    let mut run = Run::started("declared-ignore-deletion-shut");
    let mut process = Process::new();
    let repair = a_repair_conflicted_at(&mut run, &mut process, ".gitignore", "hidden/\n", "shut");
    let hidden = repair.0.worktree.join("hidden");
    leave_a_repository_with_one_commit(&hidden);
    write_file(&hidden.join(".git/commondir"), b"");
    let refusal =
        refused_after_the_declared_deletion(&mut run, &mut process, &repair, ".gitignore");
    assert!(
        refusal.starts_with("Git cannot list the files the worktree holds (")
            && refusal.contains("hidden/.git/commondir"),
        "{refusal}"
    );
}

#[test]
fn a_repository_uncovered_between_two_declared_resolutions_is_refused() {
    // A repair that conflicts at the `.gitignore` that hides `sub/nested/` and
    // at the file `sub`. The worker puts a folder in the place of `sub` with a
    // repository at `sub/nested`, declares the ignore file deleted and `sub`
    // resolved. The first asking passes, because Git ignores the repository;
    // the first resolution removes the ignore file, and the second would make
    // `git add` walk the folder and enter the repository, so the staging asks
    // before it. Without a repository the capture completes.
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    for left in ["nothing", "no-commit", "one-commit", "git-file"] {
        let name = format!("uncovered-between-{left}");
        let mut run = Run::started(&name);
        let mut process = Process::new();
        let side = |parent: &str, side: &str| {
            run.commit_changing(
                parent,
                &[
                    (".gitignore", Some(&format!("sub/nested/\n# {side}\n"))),
                    ("sub", Some(&format!("{side}\n"))),
                ],
                &format!("{name}-{side}"),
            )
        };
        let ancestor = side(&run.fixture.head, "ancestor");
        let base = side(&ancestor, "base");
        let candidate = side(&ancestor, "candidate");
        let (dispatched, plan) = repair_from(&mut run, &base, &candidate);
        let worktree = &dispatched.worktree;
        assert_eq!(unmerged_paths(worktree), [".gitignore", "sub"], "{left}");
        context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the repair's attempt starts");
        write_file(&worktree.join(".gitignore"), b"sub/nested/\n");
        remove_file(&worktree.join("sub"));
        write_file(&worktree.join("sub/plain.txt"), b"the worker's\n");
        let nested = worktree.join("sub/nested");
        if left != "nothing" {
            write_file(&nested.join("inner.txt"), b"not committed\n");
        }
        match left {
            "no-commit" => {
                git(&nested, &["init", "-q"]);
            }
            "one-commit" => leave_a_repository_with_one_commit(&nested),
            "git-file" => {
                let outside = run.fixture.root.join("outside-repository");
                let outside = outside.to_str().expect("a fixture path is UTF-8");
                git(&nested, &["init", "-q", "--separate-git-dir", outside]);
                leave_a_repository_with_one_commit(&nested);
                assert!(nested.join(".git").is_file(), "a file names the repository");
            }
            _ => {}
        }
        declare(worktree, "deleted .gitignore\nresolved sub\n");

        let mark = run.mark();
        let capture = context!(run, process)
            .capture(dispatched.site())
            .unwrap_or_else(|error| {
                panic!("{left}: the staging ends with an answer, and it failed: {error}")
            });
        assert_eq!(
            run.count_after(mark, STAGE, HookPhase::Before),
            1,
            "{left}: the first asking passed, so the staging was reached"
        );
        let recorded = git(worktree, &["ls-files", "--stage"]);
        assert!(!recorded.contains("160000 "), "{left}: {recorded}");
        if left == "nothing" {
            assert_eq!(capture.refused, None, "{left}");
            let names = tree_names(worktree, &capture.tree);
            assert!(
                names.iter().any(|held| held == "sub/plain.txt"),
                "{names:?}"
            );
            assert!(!names.iter().any(|held| held == ".gitignore"), "{names:?}");
        } else {
            let refusal = capture
                .refused
                .as_deref()
                .unwrap_or_else(|| panic!("{left}: the capture refuses: {capture:?}"));
            assert!(
                refusal.starts_with(&a_repository_inside_the_worktree("sub/nested")),
                "{left}: {refusal}"
            );
            assert_eq!(
                unmerged_paths(worktree),
                ["sub"],
                "{left}: the ignore file's deletion is staged and the folder is not"
            );
            assert_eq!(capture.tree, tree_of(&run, &base), "{left}");
            let diff = run
                .fixture
                .manager
                .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
                .expect("diff");
            assert!(diff.trim().is_empty(), "{left}: {diff}");
            assert!(
                worktree.join(RESOLUTION_MANIFEST).is_file(),
                "{left}: the manifest stands"
            );
        }
        assert!(process.balances(), "{left}");
    }
}

#[cfg(unix)]
#[test]
fn a_declared_deletion_of_an_override_is_asked_about_again() {
    // The root attributes put `overridden/` under a configured filter, and
    // the conflicted `overridden/.gitattributes` says `* -filter`; the worker
    // declares it deleted. The first asking passes, because the override
    // unsets the filter for every path there; once the declared deletion has
    // removed it `overridden/data.txt` is under the filter, and the staging's
    // second asking names the filter before its `add -A` could run it.
    let mut run = Run::started("declared-override-deletion");
    let mut process = Process::new();
    let filtered = run.commit_with(
        &run.fixture.head,
        ".gitattributes",
        "overridden/* filter=planted\n",
        "override-filtered",
    );
    run.fixture.head = run.commit_with(&filtered, "overridden/data.txt", "data\n", "override-data");
    let repair = a_repair_conflicted_at(
        &mut run,
        &mut process,
        "overridden/.gitattributes",
        "* -filter\n",
        "override",
    );
    let marker = run.fixture.root.join("planted-ran");
    git(
        &repair.0.worktree,
        &[
            "config",
            "filter.planted.clean",
            &format!("printf 'ran\\n' >> '{}'; cat", marker.display()),
        ],
    );
    let refusal = refused_after_the_declared_deletion(
        &mut run,
        &mut process,
        &repair,
        "overridden/.gitattributes",
    );
    assert!(refusal.contains("`planted`"), "{refusal}");
    assert!(
        !marker.exists(),
        "the filter never ran: {}",
        marker.display()
    );
}

/// Configures in `worktree` the clean filter `planted`, which appends a line
/// to `marker` when it runs.
#[cfg(unix)]
fn plant_a_filter(worktree: &std::path::Path, marker: &std::path::Path) {
    git(
        worktree,
        &[
            "config",
            "filter.planted.clean",
            &format!("printf 'ran\\n' >> '{}'; cat", marker.display()),
        ],
    );
}

#[cfg(unix)]
#[test]
fn a_manifest_or_a_deleted_path_under_a_filter_completes_its_capture() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    // A repair whose only path under the configured filter is the worker's
    // manifest, which the staging leaves out: the capture's question and the
    // staging's second asking pass, and the capture completes.
    let mut run = Run::started("filtered-manifest");
    let head = &run.fixture.head;
    let conflicting = run.commit_with(head, "c.txt", "published\n", "filtered-manifest-pub");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let marker = run.fixture.root.join("manifest-filter-ran");
    plant_a_filter(&dispatched.worktree, &marker);
    write_file(
        &dispatched.worktree.join(".gitattributes"),
        format!("{RESOLUTION_MANIFEST} filter=planted\n").as_bytes(),
    );
    write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
    declare(&dispatched.worktree, "resolved c.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the repair's capture");
    assert_eq!(capture.refused, None, "the manifest is not staged");
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == "c.txt")
            && names.iter().any(|name| name == ".gitattributes")
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "{names:?}"
    );
    assert!(
        !marker.exists(),
        "the filter never ran: {}",
        marker.display()
    );
    assert!(process.balances());

    // An ordinary attempt that deletes a tracked file and leaves an
    // attributes file that would put it under the filter: the staging only
    // takes the file out of the index, and the capture completes.
    let mut run = Run::started("filtered-deletion");
    let head = &run.fixture.head;
    let tracking = run.commit_with(head, "doomed.txt", "doomed\n", "filtered-deletion-tracks");
    run.fixture.head = tracking;
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    let marker = run.fixture.root.join("deletion-filter-ran");
    plant_a_filter(&dispatched.worktree, &marker);
    write_file(
        &dispatched.worktree.join(".gitattributes"),
        b"doomed.txt filter=planted\n",
    );
    remove_file(&dispatched.worktree.join("doomed.txt"));
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the attempt's capture");
    assert_eq!(capture.refused, None, "a deleted path is read by no filter");
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == ".gitattributes")
            && !names.iter().any(|name| name == "doomed.txt")
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "{names:?}"
    );
    assert!(
        !marker.exists(),
        "the filter never ran: {}",
        marker.display()
    );
    assert!(process.balances());
}

#[cfg(unix)]
#[test]
fn a_worktree_with_an_unreadable_directory_is_refused() {
    use crate::ladder::FailureKind;

    let mut run = Run::started("unreadable-directory");
    let head = &run.fixture.head;
    let tracking = run.commit_with(head, "locked/inside.txt", "inside\n", "unreadable-tracks");
    run.fixture.head = tracking;
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    let locked = dispatched.worktree.join("locked");
    // Declared after the run, so its `Drop` gives the directory its mode back
    // before the run's scratch folder is removed.
    let _restored = crate::workspace_manager::fixture::ModeRestored::of(&locked);
    crate::workspace_manager::fixture::set_mode(&locked, 0);
    assert!(
        std::fs::read_dir(&locked).is_err(),
        "a directory of mode 0 can still be read, so the test runs as root and its mode binds \
         nothing; run it as an ordinary user"
    );

    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    let refusal = capture
        .refused
        .as_deref()
        .unwrap_or_else(|| panic!("the capture refuses the worktree: {capture:?}"));
    assert_eq!(
        refusal,
        "`locked/inside.txt` cannot be read, so Upstroke cannot tell whether a Git repository \
         stands there. Say in your answer that the worker must leave every file and directory \
         readable. The next attempt starts in a fresh worktree."
    );
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    let diff = run
        .fixture
        .manager
        .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
        .expect("diff");
    let failure = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &diff,
            crate::ir::TaskKind::Fix,
        )
        .expect("assessed")
        .failure
        .expect("a refused capture fails");
    assert_eq!(failure.kind, FailureKind::ReviewInputOpaque);
    assert_eq!(failure.reason, refusal);
    assert!(process.balances());
}

/// The name an ordinary attempt's worker leaves an untracked repository under.
const LEFT_REPOSITORY: &str = "left-repository";

/// An ordinary attempt whose worker leaves an untracked repository beside no
/// other change, and the capture of it, which refuses the worktree.
struct RefusedOrdinary {
    run: Run,
    process: Process,
    dispatched: Dispatched,
    plan: AttemptPlan,
    started: AttemptRun,
    capture: Capture,
}

/// `name` becomes a folder, so keep it to 40 characters or fewer: Windows
/// refuses a path longer than 259, and Git's object files lie deep below it.
fn a_refused_ordinary_attempt(name: &str) -> RefusedOrdinary {
    let mut run = Run::started(name);
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    leave_a_repository_with_one_commit(&dispatched.worktree.join(LEFT_REPOSITORY));
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    let refusal = capture
        .refused
        .as_deref()
        .unwrap_or_else(|| panic!("the capture refuses the worktree: {capture:?}"));
    assert!(
        refusal.starts_with(&a_repository_inside_the_worktree(LEFT_REPOSITORY)),
        "{refusal}"
    );
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    RefusedOrdinary {
        run,
        process,
        dispatched,
        plan,
        started,
        capture,
    }
}

#[test]
fn a_refused_capture_replaces_an_empty_diff_and_never_the_workers_own_failure() {
    use crate::engine::topology::scaffold::ScaffoldAdapters;
    use crate::ladder::FailureKind;

    let RefusedOrdinary {
        mut run,
        mut process,
        dispatched,
        plan,
        started,
        capture,
    } = a_refused_ordinary_attempt("refusal-and-the-workers-end");
    let refusal = capture.refused.as_deref().expect("the capture refuses");
    let diff = run
        .fixture
        .manager
        .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
        .expect("diff");
    assert!(
        diff.trim().is_empty(),
        "a capture that staged nothing has an empty diff: {diff}"
    );
    let not_refused = Capture {
        refused: None,
        ..capture.clone()
    };

    // A worker that completed: over the empty diff it is reported as an empty
    // diff when the capture was not refused, and as the capture's sentence
    // when it was.
    let mut assessed = |adapters: &ScaffoldAdapters, capture: &Capture| {
        AttemptContext {
            adapters,
            ..context!(run, process)
        }
        .assess(
            dispatched.site(),
            &plan,
            &started,
            capture,
            &diff,
            crate::ir::TaskKind::Fix,
        )
        .expect("assessed")
        .failure
    };
    let completed = ScaffoldAdapters::new();
    let empty = assessed(&completed, &not_refused).expect("an empty diff fails");
    assert_eq!(empty.kind, FailureKind::EmptyDiff);
    let failure = assessed(&completed, &capture).expect("a refused capture fails");
    assert_eq!(failure.kind, FailureKind::ReviewInputOpaque);
    assert_eq!(
        failure.reason, refusal,
        "the reason is the capture's sentence, not an empty diff"
    );

    // A worker whose own end is a failure: the refusal leaves it as it is.
    for (adapters, own) in [
        (ScaffoldAdapters::erroring(), FailureKind::AgentError),
        (ScaffoldAdapters::asking(), FailureKind::NeedsHuman),
        (ScaffoldAdapters::rate_limiting(), FailureKind::RateLimited),
    ] {
        let unrefused = assessed(&adapters, &not_refused)
            .unwrap_or_else(|| panic!("{own:?}: the worker's own end is a failure"));
        assert_eq!(unrefused.kind, own);
        let refused = assessed(&adapters, &capture)
            .unwrap_or_else(|| panic!("{own:?}: the worker's own end is a failure"));
        assert_eq!(
            refused.kind, unrefused.kind,
            "{own:?}: the refusal does not replace the worker's own failure"
        );
        assert_eq!(
            refused.reason, unrefused.reason,
            "{own:?}: the reason is the worker's own"
        );
        assert!(
            !refused.reason.contains(LEFT_REPOSITORY),
            "{own:?}: the reason does not name the repository: {}",
            refused.reason
        );
    }
    assert!(process.balances());
}

/// A review-input read that counts how often it is asked and answers a
/// problem of its own.
struct CountingReviewInput {
    asked: std::cell::Cell<usize>,
}

const COUNTED_PROBLEM: &str = "the counting review-input read names a problem of its own";

impl ReviewInputPolicy for CountingReviewInput {
    fn problem(
        &self,
        _worktree: &std::path::Path,
        _tree: &str,
    ) -> Result<Option<String>, UpstrokeError> {
        self.asked.set(self.asked.get() + 1);
        Ok(Some(COUNTED_PROBLEM.to_owned()))
    }
}

/// A diff `diff_failure` refuses for a reason of its own: a binary file, whose
/// change it shows no text of.
const BINARY_DIFF: &str = "diff --git a/image.bin b/image.bin\n\
                           new file mode 100644\n\
                           index 0000000..d95f3ad\n\
                           Binary files /dev/null and b/image.bin differ\n";

#[test]
fn the_review_input_is_read_for_a_capture_that_was_not_refused_and_for_no_other() {
    use crate::ladder::FailureKind;

    let policy = CountingReviewInput {
        asked: std::cell::Cell::new(0),
    };

    // A capture that was not refused, whose diff adds one line of text to a
    // file: nothing before the review-input read fails it, so the read is
    // asked, once, and its problem is the attempt's failure.
    {
        let mut run = Run::started("review-input-read-for-an-unrefused-capture");
        let dispatched = run.dispatch(ALPHA, 0);
        let plan = run.attempt_plan(ALPHA, 1);
        let mut process = Process::new();
        let started = context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the attempt starts");
        agent_edits(&dispatched.worktree);
        let capture = context!(run, process)
            .capture(dispatched.site())
            .expect("an ordinary capture");
        assert_eq!(capture.refused, None);
        let diff = run
            .fixture
            .manager
            .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
            .expect("diff");
        assert_eq!(
            diff.lines()
                .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
                .count(),
            1,
            "the diff adds one line of text: {diff}"
        );
        let failure = AttemptContext {
            input_policy: &policy,
            ..context!(run, process)
        }
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            &diff,
            crate::ir::TaskKind::Fix,
        )
        .expect("assessed")
        .failure
        .expect("the review-input read's problem fails the attempt");
        assert_eq!(
            policy.asked.get(),
            1,
            "the review-input read was asked once"
        );
        assert_eq!(failure.kind, FailureKind::ReviewInputOpaque);
        assert_eq!(failure.reason, COUNTED_PROBLEM);
        assert!(process.balances());
    }

    // The refused capture, with a diff the diff's verdicts refuse for a
    // reason of their own and a worker whose own end is no failure: the
    // capture's sentence takes the place of no failure, and neither the
    // diff's verdicts nor the review-input read is reported or asked.
    let RefusedOrdinary {
        mut run,
        mut process,
        dispatched,
        plan,
        started,
        capture,
    } = a_refused_ordinary_attempt("input-unread-after-a-refusal");
    let refusal = capture.refused.as_deref().expect("the capture refuses");
    assert!(!plan.reviewers.is_empty(), "the plan has a reviewer");
    let premise = crate::engine::classify::diff_failure(
        BINARY_DIFF,
        crate::ir::TaskKind::Fix,
        !plan.reviewers.is_empty(),
    )
    .expect("the diff's verdicts refuse a binary diff");
    assert_ne!(
        premise.reason, refusal,
        "the diff's verdicts give a reason of their own"
    );
    let failure = AttemptContext {
        input_policy: &policy,
        ..context!(run, process)
    }
    .assess(
        dispatched.site(),
        &plan,
        &started,
        &capture,
        BINARY_DIFF,
        crate::ir::TaskKind::Fix,
    )
    .expect("assessed")
    .failure
    .expect("a refused capture fails");
    assert_eq!(
        policy.asked.get(),
        1,
        "the review-input read is not asked of a refused capture"
    );
    assert_eq!(failure.kind, FailureKind::ReviewInputOpaque);
    assert_eq!(
        failure.reason, refusal,
        "the reason is the capture's sentence, not the diff's verdict nor the review-input read's"
    );
    assert!(process.balances());
}

/// A repair dispatched where the base changes `d.txt`, the candidate deletes
/// it, and the candidate's attributes put it under the clean filter `planted`,
/// which writes to the returned marker when it runs: Git leaves the base's
/// `d.txt` on disk and the path unmerged. With `beside`, both change `e.txt`
/// as well, each in its own way, and it is conflicted too.
#[cfg(unix)]
fn a_filtered_path_the_candidate_deletes(
    run: &mut Run,
    process: &mut Process,
    attributes: &str,
    beside: bool,
    name: &str,
) -> (Dispatched, std::path::PathBuf) {
    let head = &run.fixture.head;
    let both = |content| [("d.txt", Some(content)), ("e.txt", Some(content))];
    let ancestor = run.commit_changing(head, &both("shared\n"), &format!("{name}-ancestor"));
    let changed = if beside { 2 } else { 1 };
    let base = run.commit_changing(
        &ancestor,
        &both("published\n")[..changed],
        &format!("{name}-base"),
    );
    let candidate = run.commit_changing(
        &ancestor,
        &[
            ("d.txt", None),
            (".gitattributes", Some(attributes)),
            (
                "e.txt",
                Some(if beside { "candidate\n" } else { "shared\n" }),
            ),
        ],
        &format!("{name}-candidate"),
    );
    let (dispatched, plan) = repair_from(run, &base, &candidate);
    assert_eq!(
        unmerged_paths(&dispatched.worktree),
        ["d.txt", "e.txt"][..changed]
    );
    assert!(dispatched.worktree.join("d.txt").is_file());
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    let marker = run.fixture.root.join(format!("{name}-filter-ran"));
    plant_a_filter(&dispatched.worktree, &marker);
    (dispatched, marker)
}

/// Where the index tracks the manifest's name in another case, an untracked
/// file at the exact name is staged like any other, and is asked about.
#[cfg(unix)]
#[test]
fn an_untracked_file_at_the_manifests_name_beside_a_tracked_one_in_another_case_is_asked_about() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    const UPPER: &str = ".UPSTROKE-RESOLVED";
    let mut run = Run::started("filtered-name-beside-a-tracked");
    let head = &run.fixture.head;
    run.fixture.head = run.commit_with(head, UPPER, "application data\n", "filtered-name-tracks");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    let marker = run.fixture.root.join("name-filter-ran");
    plant_a_filter(&dispatched.worktree, &marker);
    write_file(
        &dispatched.worktree.join(".gitattributes"),
        format!("{RESOLUTION_MANIFEST} filter=planted\n").as_bytes(),
    );
    write_file(&dispatched.worktree.join(RESOLUTION_MANIFEST), b"data\n");
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    let refusal = capture
        .refused
        .as_deref()
        .unwrap_or_else(|| panic!("the staging would take the file in: {capture:?}"));
    assert!(
        refusal.contains("`planted`") && refusal.to_ascii_lowercase().contains(RESOLUTION_MANIFEST),
        "{refusal}"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);
    assert!(!marker.exists(), "the filter never ran");
    assert!(process.balances());
}

/// The filter question leaves out the file the staging leaves out, under the
/// spelling the checkout lists it by, and no second file.
#[cfg(unix)]
#[test]
fn a_filtered_file_of_the_manifests_name_in_another_case_is_left_out_only_when_it_is_the_manifest()
{
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    const VARIANT: &str = ".Upstroke-Resolved";
    for ignored in [false, true] {
        let mut run = Run::started(if ignored {
            "filtered-variant-ignored-manifest"
        } else {
            "filtered-variant"
        });
        let head = &run.fixture.head;
        let conflicting = run.commit_with(head, "c.txt", "published\n", "filtered-variant-pub");
        let (dispatched, plan) = repair_at(&mut run, &conflicting);
        let mut process = Process::new();
        context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the repair's attempt starts");
        let marker = run.fixture.root.join("variant-filter-ran");
        plant_a_filter(&dispatched.worktree, &marker);
        write_file(
            &dispatched.worktree.join(".gitattributes"),
            format!("{VARIANT} filter=planted\n").as_bytes(),
        );
        if ignored {
            write_file(
                &dispatched.worktree.join(".gitignore"),
                format!("{RESOLUTION_MANIFEST}\n").as_bytes(),
            );
        }
        write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
        write_file(&dispatched.worktree.join(VARIANT), b"# written first\n");
        declare(&dispatched.worktree, "resolved c.txt\n");
        let folds_case = std::fs::read(dispatched.worktree.join(VARIANT)).expect("the variant")
            == b"resolved c.txt\n";
        assert_eq!(folds_case, cfg!(target_os = "macos"));
        let capture = context!(run, process)
            .capture(dispatched.site())
            .expect("the capture answers");
        if folds_case {
            assert_eq!(
                capture.refused, None,
                "ignored={ignored}: one file, the manifest"
            );
            let names = tree_names(&dispatched.worktree, &capture.tree);
            assert!(
                !names
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(RESOLUTION_MANIFEST)),
                "ignored={ignored}: {names:?}"
            );
            assert!(!dispatched.worktree.join(VARIANT).exists());
        } else {
            let refusal = capture
                .refused
                .as_deref()
                .unwrap_or_else(|| panic!("ignored={ignored}: a second file: {capture:?}"));
            assert!(
                refusal.contains(VARIANT) && refusal.contains("`planted`"),
                "ignored={ignored}: {refusal}"
            );
        }
        assert!(!marker.exists(), "ignored={ignored}: the filter never ran");
        assert!(process.balances());
    }
}

/// The engine only removes a path declared deleted, so a filter over it is no
/// reason to refuse the worktree.
#[cfg(unix)]
#[test]
fn a_declared_deletion_of_a_path_under_a_filter_completes_its_capture() {
    let mut run = Run::started("filtered-declared-deletion");
    let mut process = Process::new();
    let (dispatched, marker) = a_filtered_path_the_candidate_deletes(
        &mut run,
        &mut process,
        "d.txt filter=planted\n",
        false,
        "declared",
    );
    declare(&dispatched.worktree, "deleted d.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the repair's capture");
    assert_eq!(capture.refused, None, "the engine only removes the file");
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(!names.iter().any(|name| name == "d.txt"), "{names:?}");
    assert!(!dispatched.worktree.join("d.txt").exists());
    assert!(!marker.exists(), "the filter never ran");
    assert!(process.balances());
}

/// Only a deletion the plan carries out is left out of the filter question: no
/// path declared resolved, none the manifest does not govern, and none declared
/// both ways or in another case alone. A manifest that leaves a conflict
/// undeclared puts off no untracked file either.
#[cfg(unix)]
#[test]
fn a_path_under_a_filter_that_no_plan_deletes_is_refused_whatever_the_manifest_says() {
    for (name, attributes, manifest, named) in [
        (
            "resolved",
            "d.txt filter=planted\n",
            "resolved d.txt\n",
            "d.txt",
        ),
        (
            "beside",
            "d.txt filter=planted\ne.txt filter=planted\n",
            "deleted d.txt\nresolved e.txt\n",
            "e.txt",
        ),
        (
            "ungoverned",
            "a.txt filter=planted\n",
            "deleted d.txt\ndeleted a.txt\n",
            "a.txt",
        ),
        (
            "both-ways",
            "d.txt filter=planted\n",
            "deleted d.txt\nresolved d.txt\n",
            "d.txt",
        ),
        (
            "another-case",
            "d.txt filter=planted\n",
            "deleted D.txt\n",
            "d.txt",
        ),
        (
            "undeclared",
            "new.txt filter=planted\n",
            "deleted d.txt\n",
            "new.txt",
        ),
    ] {
        let mut run = Run::started(&format!("filtered-control-{name}"));
        let mut process = Process::new();
        let beside = matches!(name, "beside" | "undeclared");
        let (dispatched, marker) =
            a_filtered_path_the_candidate_deletes(&mut run, &mut process, attributes, beside, name);
        if beside {
            write_file(&dispatched.worktree.join("e.txt"), b"resolved\n");
        }
        if name == "undeclared" {
            write_file(&dispatched.worktree.join("new.txt"), b"new\n");
        }
        declare(&dispatched.worktree, manifest);
        let mark = run.mark();
        let capture = context!(run, process)
            .capture(dispatched.site())
            .expect("a refusal is a capture");
        let refusal = capture
            .refused
            .as_deref()
            .unwrap_or_else(|| panic!("{name}: the capture refuses: {capture:?}"));
        assert!(
            refusal.contains(&format!("`{named}`")) && refusal.contains("`planted`"),
            "{name}: {refusal}"
        );
        assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0, "{name}");
        // Before this test's own listing, whose Git runs the filter to compare a
        // file the checkout has just written.
        assert!(!marker.exists(), "{name}: the filter never ran");
        assert_eq!(
            unmerged_paths(&dispatched.worktree),
            ["d.txt", "e.txt"][..if beside { 2 } else { 1 }],
            "{name}"
        );
        assert!(process.balances());
    }
}

/// Leaving a deletion out of the filter question leaves no repository out: one
/// at the declared path is refused, and nothing is staged.
#[test]
fn a_repository_at_a_path_declared_deleted_is_refused_before_the_declaration_is_read() {
    let mut run = Run::started("repository-at-a-declared-deletion");
    let mut process = Process::new();
    let (dispatched, ..) =
        a_repair_conflicted_at(&mut run, &mut process, "d.txt", "shared\n", "at-repo");
    remove_file(&dispatched.worktree.join("d.txt"));
    leave_a_repository_with_one_commit(&dispatched.worktree.join("d.txt"));
    declare(&dispatched.worktree, "deleted d.txt\n");
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    let refusal = capture.refused.expect("the capture refuses");
    assert!(
        refusal.starts_with(&a_repository_inside_the_worktree("d.txt")),
        "{refusal}"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);
    assert!(process.balances());
}

/// Git's refresh of the index can read a path an earlier capture resolved, and
/// its removal runs no filter all the same.
#[cfg(unix)]
#[test]
fn a_resolved_path_put_under_a_filter_and_then_declared_deleted_runs_no_filter() {
    let mut run = Run::started("filtered-revision");
    let head = &run.fixture.head;
    let conflicting = run.commit_with(head, "c.txt", "other side\n", "filtered-revision-other");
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
    assert_eq!(first.refused, None);
    let _second_attempt = retry_in_place(&mut run, &mut process, &dispatched, &first.tree, 2);
    let marker = run.fixture.root.join("revision-filter-ran");
    plant_a_filter(&dispatched.worktree, &marker);
    write_file(
        &dispatched.worktree.join(".gitattributes"),
        b"c.txt filter=planted\n",
    );
    write_file(&dispatched.worktree.join("c.txt"), b"other resolution\n");
    declare(&dispatched.worktree, "deleted c.txt\n");
    let second = context!(run, process)
        .capture(dispatched.site())
        .expect("the retry's capture");
    assert_eq!(second.refused, None, "the engine only removes the file");
    assert!(second.unresolved.is_empty(), "{:?}", second.unresolved);
    let names = tree_names(&dispatched.worktree, &second.tree);
    assert!(!names.iter().any(|name| name == "c.txt"), "{names:?}");
    assert!(!marker.exists(), "the filter never ran");
    assert!(process.balances());
}

/// A filter is asked about before an error of the manifest's read is returned.
#[cfg(unix)]
#[test]
fn a_path_under_a_filter_is_refused_before_a_manifest_that_cannot_be_read() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let mut run = Run::started("filter-before-the-manifest");
    let mut process = Process::new();
    run.fixture.head = run.commit_with(
        &run.fixture.head,
        RESOLUTION_MANIFEST,
        "application data\n",
        "unreadable-tracks",
    );
    let (dispatched, ..) =
        a_repair_conflicted_at(&mut run, &mut process, "c.txt", "shared\n", "unreadable");
    let marker = run.fixture.root.join("unreadable-filter-ran");
    plant_a_filter(&dispatched.worktree, &marker);
    let attributes = dispatched.worktree.join(".gitattributes");
    write_file(&attributes, b"c.txt filter=planted\n");
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .unwrap_or_else(|error| panic!("the filter is refused first: {error}"));
    let refusal = capture.refused.expect("the capture refuses");
    assert!(
        refusal.contains("`c.txt`") && refusal.contains("`planted`"),
        "{refusal}"
    );
    remove_file(&attributes);
    let error = context!(run, process)
        .capture(dispatched.site())
        .expect_err("the repository's own file is no manifest");
    assert!(
        matches!(&error, UpstrokeError::Refused { message }
            if message.contains("the repository tracks") && message.contains(RESOLUTION_MANIFEST)),
        "{error}"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);
    assert!(!marker.exists(), "the filter never ran");
    assert_eq!(unmerged_paths(&dispatched.worktree), ["c.txt"]);
    assert!(process.balances());
}

/// The variable naming the file `name_read_fails_helper` writes at its end.
#[cfg(unix)]
const NAME_READ_DONE: &str = "UPSTROKE_NAME_READ_HELPER_DONE";

/// A path under a filter is refused before the error of a failed read of the
/// manifest's name. With `GIT_LITERAL_PATHSPECS` set, Git lists the manifest
/// under no spelling, and the capture's other questions still answer. The
/// variable binds a whole process, so a child of its own holds the capture.
#[cfg(unix)]
#[test]
fn a_path_under_a_filter_is_refused_before_a_name_read_that_fails() {
    let run = Run::started("name-read-parent");
    let done = run.fixture.root.join("helper-done");
    let status = crate::workspace_manager::fixture::run_challenged_replacement_witness_child(
        "engine::topology::attempt::tests::manifests::name_read_fails_helper",
        &[
            ("GIT_LITERAL_PATHSPECS", "1".into()),
            (NAME_READ_DONE, done.as_os_str().into()),
        ],
    );
    assert!(status.success(), "the helper ended {status:?}");
    assert!(done.exists(), "the helper never reached its end");
}

#[cfg(unix)]
#[test]
#[ignore = "subprocess helper"]
fn name_read_fails_helper() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    const UNLISTED: &str = "under no spelling of the name";
    let Some(done) = std::env::var_os(NAME_READ_DONE) else {
        return;
    };
    let mut run = Run::started("name-read-fails");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    let marker = run.fixture.root.join("name-read-filter-ran");
    plant_a_filter(&dispatched.worktree, &marker);
    let attributes = dispatched.worktree.join(".gitattributes");
    write_file(&attributes, b"covered.txt filter=planted\n");
    write_file(&dispatched.worktree.join("covered.txt"), b"covered\n");
    write_file(&dispatched.worktree.join(RESOLUTION_MANIFEST), b"");
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .unwrap_or_else(|error| panic!("the filter is refused first: {error}"));
    let refusal = capture.refused.expect("the capture refuses");
    assert!(
        refusal.contains("`covered.txt`") && refusal.contains("`planted`"),
        "{refusal}"
    );
    remove_file(&attributes);
    let error = context!(run, process)
        .capture(dispatched.site())
        .expect_err("then the name read's error is the answer");
    assert!(error.to_string().contains(UNLISTED), "{error}");
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);
    assert!(!marker.exists(), "the filter never ran");
    assert!(process.balances());
    write_file(done.as_ref(), b"");
}

/// Only the declared path itself is left out of the filter question, not what a
/// folder standing there holds: that is asked about once the path has left the
/// index, before anything reads it.
#[cfg(unix)]
#[test]
fn a_filtered_file_in_a_folder_at_a_path_declared_deleted_is_refused() {
    let mut run = Run::started("deletion-now-a-filtered-folder");
    let mut process = Process::new();
    let (dispatched, marker) = a_filtered_path_the_candidate_deletes(
        &mut run,
        &mut process,
        "d.txt filter=planted\ninner.txt filter=planted\n",
        false,
        "under",
    );
    remove_file(&dispatched.worktree.join("d.txt"));
    write_file(&dispatched.worktree.join("d.txt/inner.txt"), b"inner\n");
    declare(&dispatched.worktree, "deleted d.txt\n");
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a refusal is a capture");
    let refusal = capture.refused.expect("the staging would take the file in");
    assert!(
        refusal.contains("d.txt/inner.txt") && refusal.contains("`planted`"),
        "{refusal}"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 1);
    assert!(!marker.exists(), "the filter never ran");
    assert!(process.balances());
}

/// A declared deletion can take out the rule that decided about an untracked
/// file: the exception that showed it to Git, or the attribute that put it
/// under a filter. The staging then leaves the first file alone and stores the
/// second as it stands, so neither is a reason to refuse the worktree.
#[cfg(unix)]
#[test]
fn an_untracked_file_counts_by_the_rules_the_declared_deletions_leave() {
    const OUTPUT: &str = "logs/output.log";
    const SHOWN: &str = "!output.log\n";
    let filtered = (".gitattributes", Some("logs/output.log filter=planted\n"));
    let hidden = (".gitignore", Some("logs/output.log\n"));
    for (case, rules, excluded, path, content, file, captured) in [
        (
            "exception",
            &[filtered, hidden][..],
            false,
            "logs/.gitignore",
            SHOWN,
            OUTPUT,
            false,
        ),
        (
            "exclude",
            &[filtered][..],
            true,
            "logs/.gitignore",
            SHOWN,
            OUTPUT,
            false,
        ),
        (
            "rule",
            &[][..],
            false,
            ".gitattributes",
            "new.asset filter=planted\n",
            "new.asset",
            true,
        ),
    ] {
        let mut run = Run::started(&format!("left-rules-{case}"));
        let mut process = Process::new();
        run.fixture.head = run.commit_changing(&run.fixture.head, rules, &format!("{case}-rules"));
        let (dispatched, _plan, _started, base) =
            a_repair_conflicted_at(&mut run, &mut process, path, content, case);
        let worktree = &dispatched.worktree;
        if excluded {
            let exclude = git(
                worktree,
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-path",
                    "info/exclude",
                ],
            );
            write_file(exclude.as_ref(), b"logs/output.log\n");
        }
        let marker = run.fixture.root.join(format!("{case}-filter-ran"));
        plant_a_filter(worktree, &marker);
        write_file(&worktree.join(file), b"generated\n");
        declare(worktree, &format!("deleted {path}\n"));

        let capture = context!(run, process)
            .capture(dispatched.site())
            .unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(capture.refused, None, "{case}");
        assert!(
            capture.unresolved.is_empty(),
            "{case}: {:?}",
            capture.unresolved
        );
        let changed = if captured {
            format!("D\t{path}\nA\t{file}")
        } else {
            format!("D\t{path}")
        };
        assert_eq!(
            git(
                worktree,
                &["diff-tree", "-r", "--name-status", &base, &capture.tree]
            ),
            changed,
            "{case}"
        );
        let problem =
            crate::workspace::Workspace::open_work_tree(worktree, run.fixture.manager.base())
                .and_then(|opened| opened.review_input_problem_for_tree(&capture.tree))
                .expect("the review-input read");
        assert_eq!(problem, None, "{case}: a review can be shown the tree");
        assert!(worktree.join(file).is_file(), "{case}: the file stands");
        assert!(!marker.exists(), "{case}: the filter never ran");
        assert!(process.balances(), "{case}");
    }
}

/// What the declared deletions leave is asked about before the staging reads
/// it. A new file a deletion shows to Git refuses the worktree with only that
/// deletion staged, also in a folder at a path declared resolved, which is then
/// not staged. In such a folder a file a deletion hides is not read at all. A
/// tracked file is asked about before anything is staged, by the rules the
/// worktree holds then.
#[cfg(unix)]
#[test]
fn what_the_declared_deletions_leave_is_asked_about_before_it_is_read() {
    {
        let mut run = Run::started("left-asked-shown");
        let mut process = Process::new();
        run.fixture.head = run.commit_with(
            &run.fixture.head,
            ".gitattributes",
            "logs/output.log filter=planted\n",
            "shown-rules",
        );
        let path = "logs/.gitignore";
        let repair = a_repair_conflicted_at(&mut run, &mut process, path, "!output.log\n", "shown");
        let marker = run.fixture.root.join("shown-filter-ran");
        plant_a_filter(&repair.0.worktree, &marker);
        write_file(&repair.0.worktree.join("logs/output.log"), b"generated\n");
        let refusal = refused_after_the_declared_deletion(&mut run, &mut process, &repair, path);
        assert!(
            refusal.contains("`logs/output.log`") && refusal.contains("`planted`"),
            "{refusal}"
        );
        assert!(!marker.exists(), "the filter never ran");
    }

    for (case, ignore, folder, file, excluded) in [
        ("walk", "sub/secret.txt\n", "sub", "sub/secret.txt", None),
        ("order", "!x.txt\n", ".env", ".env/x.txt", Some("x.txt\n")),
    ] {
        let mut run = Run::started(&format!("left-asked-{case}"));
        let mut process = Process::new();
        run.fixture.head = run.commit_with(
            &run.fixture.head,
            ".gitattributes",
            &format!("{file} filter=planted\n"),
            &format!("{case}-rules"),
        );
        let side = |parent: &str, side: &str| {
            run.commit_changing(
                parent,
                &[
                    (".gitignore", Some(&format!("{ignore}# {side}\n"))),
                    (folder, Some(&format!("{side}\n"))),
                ],
                &format!("{case}-{side}"),
            )
        };
        let ancestor = side(&run.fixture.head, "ancestor");
        let base = side(&ancestor, "base");
        let candidate = side(&ancestor, "candidate");
        let (dispatched, plan) = repair_from(&mut run, &base, &candidate);
        let worktree = &dispatched.worktree;
        let mut conflicted = [".gitignore", folder];
        conflicted.sort_unstable();
        assert_eq!(unmerged_paths(worktree), conflicted, "{case}");
        context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the repair's attempt starts");
        if let Some(rule) = excluded {
            let exclude = git(
                worktree,
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-path",
                    "info/exclude",
                ],
            );
            write_file(exclude.as_ref(), rule.as_bytes());
        }
        let marker = run.fixture.root.join(format!("{case}-filter-ran"));
        plant_a_filter(worktree, &marker);
        remove_file(&worktree.join(folder));
        write_file(&worktree.join(folder).join("plain.txt"), b"the worker's\n");
        write_file(&worktree.join(file), b"not for the candidate\n");
        declare(
            worktree,
            &format!("deleted .gitignore\nresolved {folder}\n"),
        );

        let mark = run.mark();
        let capture = context!(run, process)
            .capture(dispatched.site())
            .unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 1, "{case}");
        assert!(!marker.exists(), "{case}: the filter never ran");
        if case == "walk" {
            let refusal = capture.refused.expect("the capture refuses");
            assert!(
                refusal.contains(&format!("`{file}`")) && refusal.contains("`planted`"),
                "{case}: {refusal}"
            );
            assert_eq!(
                unmerged_paths(worktree),
                [folder],
                "{case}: the folder is not staged"
            );
        } else {
            assert_eq!(capture.refused, None, "{case}");
            let names = tree_names(worktree, &capture.tree);
            assert!(
                names.iter().any(|name| name == ".env/plain.txt"),
                "{case}: {names:?}"
            );
            assert!(
                !names
                    .iter()
                    .any(|name| name == file || name == ".gitignore"),
                "{case}: {names:?}"
            );
        }
        assert!(process.balances(), "{case}");
    }

    {
        let mut run = Run::started("left-asked-tracked");
        let mut process = Process::new();
        run.fixture.head =
            run.commit_with(&run.fixture.head, "kept.txt", "kept\n", "tracked-keeps");
        let path = ".gitattributes";
        let rule = "kept.txt filter=planted\n";
        let (dispatched, ..) =
            a_repair_conflicted_at(&mut run, &mut process, path, rule, "tracked");
        let marker = run.fixture.root.join("tracked-filter-ran");
        plant_a_filter(&dispatched.worktree, &marker);
        declare(&dispatched.worktree, &format!("deleted {path}\n"));
        let mark = run.mark();
        let capture = context!(run, process)
            .capture(dispatched.site())
            .expect("a refusal is a capture");
        let refusal = capture.refused.expect("the capture refuses");
        assert!(
            refusal.contains("`kept.txt`") && refusal.contains("`planted`"),
            "{refusal}"
        );
        assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);
        assert!(!marker.exists(), "the filter never ran");
        assert_eq!(unmerged_paths(&dispatched.worktree), [path]);
        assert!(process.balances());
    }
}

/// Where the manifest stands beside a tracked directory of its name in another
/// case, the staging takes the files that directory lost out of the index
/// before its `add -A`, and asks after that: a repository in the directory is
/// refused, with a commit in it or none, and so is a `.git` file there that
/// leads to a repository outside the worktree, in an ordinary attempt and in a
/// repair with a declared resolution. The capture then carries the base's
/// tree, and neither the index nor the diff names the repository's commit.
/// Only a disk that tells the two names apart can hold both.
#[cfg(target_os = "linux")]
#[test]
fn a_repository_in_a_directory_the_manifest_displaces_is_refused() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    const DIRECTORY: &str = ".Upstroke-Resolved";
    for (case, outside, committed, repair) in [
        ("displaced-no-commit", false, false, false),
        ("displaced-commit", false, true, false),
        ("displaced-pointer-no-commit", true, false, false),
        ("displaced-pointer-commit", true, true, false),
        ("displaced-pointer-repair", true, true, true),
    ] {
        let mut run = Run::started(case);
        let mut base = run.commit_with(
            &run.fixture.head,
            &format!("{DIRECTORY}/a.txt"),
            "application data\n",
            &format!("{case}-tracks"),
        );
        let (dispatched, plan) = if repair {
            base = run.commit_with(&base, "c.txt", "published\n", &format!("{case}-published"));
            repair_at(&mut run, &base)
        } else {
            run.fixture.head = base.clone();
            (run.dispatch(ALPHA, 0), run.attempt_plan(ALPHA, 1))
        };
        let mut process = Process::new();
        context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the attempt starts");
        let place = dispatched.worktree.join(DIRECTORY);
        remove_file(&place.join("a.txt"));
        let beside_the_run = outside.then(|| run.fixture.root.join("outside"));
        let repository = beside_the_run.as_deref().unwrap_or(&place);
        if committed {
            leave_a_repository_with_one_commit(repository);
        } else {
            write_file(&repository.join("inner.txt"), b"in no commit\n");
            git(repository, &["init", "-q"]);
        }
        if outside {
            let pointer = format!("gitdir: {}\n", repository.join(".git").display());
            write_file(&place.join(".git"), pointer.as_bytes());
        }
        if repair {
            write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
            declare(&dispatched.worktree, "resolved c.txt\n");
        } else {
            write_file(&dispatched.worktree.join(RESOLUTION_MANIFEST), b"");
        }

        let capture = context!(run, process)
            .capture(dispatched.site())
            .unwrap_or_else(|error| panic!("{case}: a refusal is a capture: {error}"));
        let refusal = capture
            .refused
            .as_deref()
            .unwrap_or_else(|| panic!("{case}: a repository in {DIRECTORY}: {capture:?}"));
        assert!(
            refusal.starts_with(&a_repository_inside_the_worktree(DIRECTORY)),
            "{case}: {refusal}"
        );
        assert!(capture.unresolved.is_empty(), "{case}");
        assert_eq!(
            capture.tree,
            tree_of(&run, &base),
            "{case}: the refused capture carries the base's tree"
        );
        let recorded = git(&dispatched.worktree, &["ls-files", "--stage"]);
        assert!(!recorded.contains("160000"), "{case}: {recorded}");
        let diff = run
            .fixture
            .manager
            .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
            .expect("diff");
        assert_eq!(
            diff, "",
            "{case}: the diff names no commit of the repository"
        );
        assert!(
            dispatched.worktree.join(RESOLUTION_MANIFEST).is_file(),
            "{case}: the refused staging removed nothing"
        );
        assert!(process.balances(), "{case}");
    }
}

/// A declared deletion of a conflicted attributes file can uncover a filter
/// for a file the staging reads next: a changed file in a tracked directory
/// beside the manifest whose name differs from it only by case, and a path
/// declared resolved. So can an attributes file declared resolved that is
/// gone. The question is asked again before that file is staged: the filter
/// never starts, the worktree is refused, and the capture carries the base's
/// tree. Only a disk that tells the two names apart can hold the first.
#[cfg(target_os = "linux")]
#[test]
fn a_filter_a_declared_deletion_uncovers_never_starts_in_the_staging() {
    for (case, directory, beside, gone) in [
        ("uncovered-displaced", ".Upstroke-Resolved", false, false),
        ("uncovered-resolution", "sub", true, false),
        ("uncovered-by-absence", "sub", true, true),
    ] {
        let mut run = Run::started(case);
        let mut process = Process::new();
        let inner = format!("{directory}/.gitattributes");
        let file = format!("{directory}/a.txt");
        let rooted = format!("{file} filter=planted\n");
        let ancestor = run.commit_changing(
            &run.fixture.head,
            &[
                (".gitattributes", Some(rooted.as_str())),
                (inner.as_str(), Some("a.txt -filter\n")),
                (file.as_str(), Some("shared\n")),
            ],
            &format!("{case}-ancestor"),
        );
        let [base, candidate] = ["base", "candidate"].map(|side| {
            let attributes = format!("a.txt -filter\n# {side}\n");
            let content = format!("{side}\n");
            let mut changes = vec![(inner.as_str(), Some(attributes.as_str()))];
            if beside {
                changes.push((file.as_str(), Some(content.as_str())));
            }
            run.commit_changing(&ancestor, &changes, &format!("{case}-{side}"))
        });
        let (dispatched, plan) = repair_from(&mut run, &base, &candidate);
        let keyword = if gone { "resolved" } else { "deleted" };
        let (conflicted, declared) = if beside {
            (
                vec![inner.as_str(), file.as_str()],
                format!("{keyword} {inner}\nresolved {file}\n"),
            )
        } else {
            (vec![inner.as_str()], format!("{keyword} {inner}\n"))
        };
        assert_eq!(unmerged_paths(&dispatched.worktree), conflicted, "{case}");
        context!(run, process)
            .start(dispatched.site(), &plan)
            .expect("the repair's attempt starts");
        let marker = run.fixture.root.join(format!("{case}-filter-ran"));
        plant_a_filter(&dispatched.worktree, &marker);
        if gone {
            remove_file(&dispatched.worktree.join(&inner));
        } else {
            write_file(&dispatched.worktree.join(&inner), b"a.txt -filter\n");
        }
        write_file(&dispatched.worktree.join(&file), b"the worker's bytes\n");
        declare(&dispatched.worktree, &declared);

        let mark = run.mark();
        let capture = context!(run, process)
            .capture(dispatched.site())
            .unwrap_or_else(|error| panic!("{case}: a refusal is a capture: {error}"));
        assert_eq!(
            run.count_after(mark, STAGE, HookPhase::Before),
            1,
            "{case}: the staging began, so its own question refuses"
        );
        let refusal = capture
            .refused
            .as_deref()
            .unwrap_or_else(|| panic!("{case}: {file} is under a filter: {capture:?}"));
        assert!(
            refusal.contains(&file) && refusal.contains("`planted`"),
            "{case}: {refusal}"
        );
        assert!(!marker.exists(), "{case}: the filter never ran");
        if beside {
            assert_eq!(
                unmerged_paths(&dispatched.worktree),
                [file.as_str()],
                "{case}: the attributes file has left the index and nothing is staged after it"
            );
        } else {
            let staged = git(&dispatched.worktree, &["show", &format!(":{file}")]);
            assert!(!staged.contains("the worker's bytes"), "{case}: {staged}");
        }
        assert_eq!(
            capture.tree,
            tree_of(&run, &base),
            "{case}: the refused capture carries the base's tree"
        );
        assert!(process.balances(), "{case}");
    }
}

/// A started repair conflicted at `dir/d.txt` whose worker replaced `dir` by a
/// link to a folder outside the worktree that holds a `d.txt` of its own.
fn a_conflicted_path_behind_a_link(
    run: &mut Run,
    process: &mut Process,
    name: &str,
) -> (
    (Dispatched, AttemptPlan, AttemptRun, String),
    std::path::PathBuf,
) {
    let repair = a_repair_conflicted_at(run, process, "dir/d.txt", "shared\n", name);
    let outside = run.fixture.root.join(format!("{name}-outside"));
    write_file(&outside.join("d.txt"), b"outside the worktree\n");
    let dir = repair.0.worktree.join("dir");
    remove_file(&dir.join("d.txt"));
    remove_dir(&dir);
    crate::workspace_manager::fixture::link_directory(&outside, &dir);
    (repair, outside.join("d.txt"))
}

/// A declared deletion takes the path out of the index and removes no file that
/// a link on the way leads to.
#[cfg(unix)]
#[test]
fn a_declared_deletion_behind_a_link_leaves_the_file_the_link_leads_to() {
    let mut run = Run::started("deletion-behind-a-link");
    let mut process = Process::new();
    let ((dispatched, ..), outside) =
        a_conflicted_path_behind_a_link(&mut run, &mut process, "deleted-link");
    declare(&dispatched.worktree, "deleted dir/d.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the repair's capture");
    assert_eq!(
        std::fs::read(&outside).ok().as_deref(),
        Some(&b"outside the worktree\n"[..]),
        "the file outside the worktree stands"
    );
    assert_eq!(capture.refused, None);
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == "dir") && !names.iter().any(|name| name == "dir/d.txt"),
        "{names:?}"
    );
    assert!(
        git(&dispatched.worktree, &["ls-tree", &capture.tree, "dir"]).starts_with("120000 "),
        "the link is captured as a link"
    );
    assert!(process.balances());
}

/// Git stages nothing behind a link, so the declaration goes back to the worker.
#[cfg(unix)]
#[test]
fn a_path_declared_resolved_behind_a_link_goes_back_to_the_worker() {
    let mut run = Run::started("resolution-behind-a-link");
    let mut process = Process::new();
    let ((dispatched, plan, started, base), outside) =
        a_conflicted_path_behind_a_link(&mut run, &mut process, "resolved-link");
    declare(&dispatched.worktree, "resolved dir/d.txt\n");
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .unwrap_or_else(|error| panic!("the declaration is refused, not an error: {error}"));
    let entry = "dir/d.txt (declared `resolved`, but `dir` is a link, and Git stages nothing \
                 behind a link: put a real folder back and write the file there, or declare the \
                 path `deleted`)";
    assert_eq!(capture.unresolved, [entry]);
    assert_eq!(capture.refused, None);
    assert_eq!(capture.tree, tree_of(&run, &base));
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);
    assert_eq!(unmerged_paths(&dispatched.worktree), ["dir/d.txt"]);
    assert_eq!(
        std::fs::read(&outside).expect("the outside file"),
        b"outside the worktree\n"
    );
    let failure = context!(run, process)
        .assess(
            dispatched.site(),
            &plan,
            &started,
            &capture,
            "",
            crate::ir::TaskKind::Fix,
        )
        .expect("assessed")
        .failure
        .expect("a refused manifest fails");
    assert_eq!(failure.kind, crate::ladder::FailureKind::AgentError);
    assert!(
        failure
            .feedback
            .as_deref()
            .is_some_and(|feedback| feedback.contains(entry)),
        "{failure:?}"
    );
    assert!(process.balances());
}

/// A folder on the way that is a file now, or gone, leaves nothing at the path,
/// and Git records it as removed.
#[test]
fn a_path_declared_resolved_whose_folder_is_a_file_or_gone_is_captured_as_removed() {
    for now_a_file in [false, true] {
        let mut run = Run::started(if now_a_file {
            "resolved-folder-now-a-file"
        } else {
            "resolved-folder-gone"
        });
        let mut process = Process::new();
        let (dispatched, ..) =
            a_repair_conflicted_at(&mut run, &mut process, "dir/d.txt", "shared\n", "no-folder");
        let dir = dispatched.worktree.join("dir");
        remove_file(&dir.join("d.txt"));
        remove_dir(&dir);
        if now_a_file {
            write_file(&dir, b"a file now\n");
        }
        declare(&dispatched.worktree, "resolved dir/d.txt\n");
        let capture = context!(run, process)
            .capture(dispatched.site())
            .unwrap_or_else(|error| panic!("now_a_file={now_a_file}: {error}"));
        assert_eq!(capture.refused, None);
        assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
        let names = tree_names(&dispatched.worktree, &capture.tree);
        assert_eq!(names.iter().any(|name| name == "dir"), now_a_file);
        assert!(!names.iter().any(|name| name == "dir/d.txt"), "{names:?}");
        assert!(process.balances());
    }
}

/// A folder standing at a path declared deleted is captured with what it holds.
#[test]
fn a_declared_deletion_of_a_path_that_is_a_folder_now_captures_what_the_folder_holds() {
    let mut run = Run::started("deletion-now-a-folder");
    let mut process = Process::new();
    let (dispatched, ..) =
        a_repair_conflicted_at(&mut run, &mut process, "d.txt", "shared\n", "folder");
    remove_file(&dispatched.worktree.join("d.txt"));
    write_file(&dispatched.worktree.join("d.txt/inner.txt"), b"inner\n");
    declare(&dispatched.worktree, "deleted d.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .unwrap_or_else(|error| panic!("a folder at a declared deletion is captured: {error}"));
    assert_eq!(capture.refused, None);
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    assert_eq!(
        blob_in(&dispatched.worktree, &capture.tree, "d.txt/inner.txt"),
        b"inner\n"
    );
    assert!(process.balances());
}

/// On Windows Git goes through a junction on the way to a path and stages the
/// path again, as the plain repository here shows, so a declaration behind one
/// goes back to the worker under either keyword.
#[cfg(windows)]
#[test]
fn a_declaration_behind_a_junction_goes_back_to_the_worker() {
    for keyword in ["deleted", "resolved"] {
        let mut run = Run::started(&format!("junction-{keyword}"));
        let mut process = Process::new();
        let ((dispatched, _, _, base), outside) =
            a_conflicted_path_behind_a_link(&mut run, &mut process, keyword);
        let kind = std::fs::symlink_metadata(dispatched.worktree.join("dir"))
            .expect("the junction can be looked at")
            .file_type();
        assert!(
            kind.is_symlink() && !kind.is_dir(),
            "the standard library calls a junction a link"
        );

        let plain = run.fixture.root.join("plain");
        let dir = plain.join("dir");
        write_file(&dir.join("d.txt"), b"tracked\n");
        git(&plain, &["init", "-q"]);
        git(&plain, &["add", "-A"]);
        remove_file(&dir.join("d.txt"));
        remove_dir(&dir);
        crate::workspace_manager::fixture::link_directory(
            outside.parent().expect("the outside folder"),
            &dir,
        );
        git(
            &plain,
            &["rm", "--quiet", "--force", "--cached", "--", "dir/d.txt"],
        );
        assert_eq!(git(&plain, &["ls-files"]), "");
        git(&plain, &["add", "-A"]);
        assert_eq!(
            git(&plain, &["ls-files"]),
            "dir/d.txt",
            "Git stages the path again through the junction"
        );

        declare(&dispatched.worktree, &format!("{keyword} dir/d.txt\n"));
        let mark = run.mark();
        let capture = context!(run, process)
            .capture(dispatched.site())
            .unwrap_or_else(|error| panic!("{keyword}: refused, not an error: {error}"));
        assert_eq!(
            capture.unresolved,
            [format!(
                "dir/d.txt (declared `{keyword}`, but `dir` is a link, and Upstroke takes no \
                 declaration for a path behind a link on Windows: put a real folder back)"
            )]
        );
        assert_eq!(capture.refused, None, "{keyword}");
        assert_eq!(capture.tree, tree_of(&run, &base), "{keyword}");
        assert_eq!(
            run.count_after(mark, STAGE, HookPhase::Before),
            0,
            "{keyword}"
        );
        assert_eq!(
            unmerged_paths(&dispatched.worktree),
            ["dir/d.txt"],
            "{keyword}"
        );
        assert_eq!(
            std::fs::read(&outside).expect("the outside file"),
            b"outside the worktree\n",
            "{keyword}"
        );
        assert!(process.balances());
    }
}
