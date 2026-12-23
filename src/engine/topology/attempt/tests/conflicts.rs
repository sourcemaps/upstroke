use super::*;

#[test]
fn a_declared_deletion_resolves_a_conflict_and_an_undeclared_missing_file_does_not() {
    use crate::topology::events::Materialization;

    let mut run = Run::started("resolved-by-deletion");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "not the side's content\n", "c-other");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(dispatched.materialized, Some(Materialization::Conflict));
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");

    remove_file(&dispatched.worktree.join("c.txt"));
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert_eq!(
        capture.unresolved,
        vec!["c.txt".to_owned()],
        "a conflicted path whose file is gone is still unmerged: nothing has said the \
         absence is the resolution"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);

    declare(&dispatched.worktree, "deleted c.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert!(
        capture.unresolved.is_empty(),
        "a deletion the worker declared is staged by the engine's `git rm`"
    );
    assert_eq!(git(&dispatched.worktree, &["ls-files", "--unmerged"]), "");
    assert!(
        !tree_names(&dispatched.worktree, &capture.tree)
            .iter()
            .any(|name| name == "c.txt"),
        "the captured tree records the deletion"
    );
    assert!(process.balances());
}

/// PR #249's conformance review, finding 2: a conflict rendered with a
/// legitimate `conflict-marker-size` is a conflict all the same. The worker
/// edits another file and leaves the unmerged path alone, and the capture
/// refuses it before staging anything, whatever the markers look like.
#[test]
fn a_conflict_rendered_with_a_longer_marker_size_is_unresolved_at_capture() {
    use crate::topology::events::Materialization;

    let mut run = Run::started("unresolved-marker-size");
    let head = run.fixture.head.clone();
    let with_attributes = run.commit_with(
        &head,
        ".gitattributes",
        "c.txt conflict-marker-size=8\n",
        "attrs-marker-size",
    );
    let conflicting = run.commit_with(
        &with_attributes,
        "c.txt",
        "not the side's content\n",
        "c-other-marker-size",
    );
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(dispatched.materialized, Some(Materialization::Conflict));
    let rendered =
        std::fs::read_to_string(dispatched.worktree.join("c.txt")).expect("the conflicted file");
    assert!(
        rendered.lines().any(|line| line.starts_with("<<<<<<<< ")),
        "the attribute rendered eight-character markers, or this test proves nothing:\n{rendered}"
    );
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    agent_edits(&dispatched.worktree);

    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the capture reads the conflict rather than failing");
    assert_eq!(
        capture.unresolved,
        vec!["c.txt".to_owned()],
        "the unmerged index entry is what makes the path unresolved, not the width of \
         its markers"
    );
    assert_eq!(
        run.count_after(mark, STAGE, HookPhase::Before),
        0,
        "nothing was staged: the worker's other edit does not carry an unresolved \
         conflict into a candidate"
    );
    assert_eq!(
        capture.tree,
        tree_of(&run, &conflicting),
        "an unresolved capture names the tree the worktree started from"
    );

    write_file(&dispatched.worktree.join("c.txt"), b"resolved\n");
    declare(&dispatched.worktree, "resolved c.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a declared resolution captures");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        git(
            &dispatched.worktree,
            &["cat-file", "-p", &format!("{}:c.txt", capture.tree)]
        ),
        "resolved",
        "the captured tree carries the resolution"
    );
    assert!(process.balances());
}

/// PR #249's conformance review, finding 2, the other format: a path whose
/// `-merge` attribute makes Git leave the current side in place with no
/// marker at all. Untouched, it is as unresolved as a text conflict, and an
/// oracle that reads markers would pass it and publish the wrong side. And
/// the resolution a worker most often wants for it — keep the published
/// side — leaves the bytes exactly as abandonment does, which is why the
/// declaration and not the content carries the intent.
#[test]
fn an_untouched_binary_conflict_is_unresolved_at_capture_and_a_declared_keep_ours_is_staged() {
    use crate::topology::events::Materialization;

    let mut run = Run::started("unresolved-binary");
    let head = run.fixture.head.clone();
    let with_attributes =
        run.commit_with(&head, ".gitattributes", "c.bin -merge\n", "attrs-binary");
    let base = run.commit_with(
        &with_attributes,
        "c.bin",
        "\u{0}\u{1}the published side\n",
        "bin-published",
    );
    let source_commit = run.commit_with(
        &head,
        "c.bin",
        "\u{0}\u{1}the candidate side\n",
        "bin-candidate",
    );
    let (dispatched, plan) = repair_from(&mut run, &base, &source_commit);
    assert_eq!(dispatched.materialized, Some(Materialization::Conflict));
    let published = b"\0\x01the published side\n";
    assert_eq!(
        std::fs::read(dispatched.worktree.join("c.bin")).expect("the conflicted file"),
        published,
        "Git leaves the current side in the working tree, with no marker to read"
    );
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");
    agent_edits(&dispatched.worktree);

    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("the capture reads the conflict rather than failing");
    assert_eq!(
        capture.unresolved,
        vec!["c.bin".to_owned()],
        "an unmerged binary path is unresolved until the worker declares it resolved"
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);
    assert_eq!(capture.tree, tree_of(&run, &base));

    // Keep-ours: the worker changes not one byte and declares the path
    // resolved. Abandonment and this resolution are the same bytes on disk;
    // only the declaration tells them apart.
    declare(&dispatched.worktree, "resolved c.bin\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("a declared resolution captures");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        crate::workspace_manager::fixture::git_out(
            &dispatched.worktree,
            &["cat-file", "-p", &format!("{}:c.bin", capture.tree)]
        )
        .stdout,
        published,
        "the captured tree carries the side the worker chose, which is the published one"
    );
    assert!(process.balances());
}

#[test]
fn four_conflict_shapes_declared_at_once_are_staged_by_the_engine_into_one_tree() {
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let mut run = Run::started("four-shapes-declared");
    let (dispatched, plan) = four_shape_conflict(&mut run);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");

    // The worker: two files rewritten, the binary kept as it is, the deleted
    // side chosen for d.txt — and every one of them declared. File writes and
    // nothing else; its tools cannot even remove d.txt.
    write_file(&dispatched.worktree.join("c.txt"), b"resolved c\n");
    write_file(&dispatched.worktree.join("m8.txt"), b"resolved m8\n");
    declare(
        &dispatched.worktree,
        "# the paths this repair resolved\nresolved c.txt\nresolved m8.txt\nresolved c.bin\ndeleted d.txt\n",
    );

    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("four declared resolutions capture");
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    assert_eq!(
        run.count_after(mark, STAGE, HookPhase::After),
        1,
        "three `git add`, one `git rm` and the `add -A`: one funnel invocation"
    );
    assert_eq!(unmerged_paths(&dispatched.worktree), Vec::<String>::new());
    assert!(
        !dispatched.worktree.join("d.txt").exists(),
        "the engine's `git rm` removed the file the worker declared deleted"
    );
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == "c.txt")
            && names.iter().any(|name| name == "m8.txt")
            && names.iter().any(|name| name == "c.bin")
            && !names.iter().any(|name| name == "d.txt")
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "the tree carries the three kept paths, not the deleted one and not the manifest: \
         {names:?}"
    );
    for (path, content) in [
        ("c.txt", &b"resolved c\n"[..]),
        ("m8.txt", b"resolved m8\n"),
        ("c.bin", b"\0\x01published\n"),
    ] {
        assert_eq!(
            crate::workspace_manager::fixture::git_out(
                &dispatched.worktree,
                &["cat-file", "-p", &format!("{}:{path}", capture.tree)]
            )
            .stdout,
            content,
            "{path}"
        );
    }
    assert!(process.balances());
    run.replay_twice_equal();
}

#[test]
fn four_conflict_shapes_undeclared_are_all_refused_before_any_gate_and_nothing_is_staged() {
    use crate::ladder::{FailureKind, FailureOrigin};
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let mut run = Run::started("four-shapes-undeclared");
    let (dispatched, plan) = four_shape_conflict(&mut run);
    let base_tree = git(&dispatched.worktree, &["rev-parse", "HEAD^{tree}"]);
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the repair's attempt starts");

    // A worker that resolves nothing and declares nothing: refused on all four.
    agent_edits(&dispatched.worktree);
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert_eq!(capture.unresolved, FOUR_PATHS.map(str::to_owned).to_vec());
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);
    assert_eq!(capture.tree, base_tree);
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
    let failure = assessed.failure.clone().expect("refused before any gate");
    assert_eq!(failure.kind, FailureKind::AgentError);
    assert_eq!(failure.origin, FailureOrigin::Worker);
    for path in FOUR_PATHS {
        assert!(
            failure.reason.contains(path),
            "the refusal names `{path}`: {}",
            failure.reason
        );
    }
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
    assert!(judgement.gates.is_empty() && judgement.reviews.is_empty());
    assert_eq!(run.runner.ran().len(), 1, "only the worker ran");

    // A worker that resolved three of the four and forgot to declare the
    // fourth: the capture is all or nothing, so the three are not staged and
    // the one undeclared path is what it is told about.
    write_file(&dispatched.worktree.join("c.txt"), b"resolved c\n");
    write_file(&dispatched.worktree.join("m8.txt"), b"resolved m8\n");
    declare(
        &dispatched.worktree,
        "resolved c.txt\nresolved m8.txt\ndeleted d.txt\n",
    );
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert_eq!(
        capture.unresolved,
        vec!["c.bin".to_owned()],
        "only the undeclared path is refused, and it is named"
    );
    assert_eq!(
        run.count_after(mark, STAGE, HookPhase::Before),
        0,
        "an unresolved capture stages nothing, declared paths included"
    );
    assert_eq!(
        unmerged_paths(&dispatched.worktree),
        FOUR_PATHS.map(str::to_owned).to_vec()
    );
    assert!(
        dispatched.worktree.join("d.txt").exists(),
        "and removes nothing: the declared deletion waits for a capture that proceeds"
    );

    // A manifest with a line the grammar does not admit: nothing is staged
    // from it, every unmerged path is refused, and the line is quoted back.
    declare(
        &dispatched.worktree,
        "resolved c.txt\nresolved m8.txt\nfixed c.bin\ndeleted d.txt\n",
    );
    let mark = run.mark();
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert_eq!(capture.unresolved.len(), 5, "{:?}", capture.unresolved);
    assert_eq!(&capture.unresolved[..4], &FOUR_PATHS.map(str::to_owned)[..]);
    assert!(
        capture.unresolved[4].contains("line 3")
            && capture.unresolved[4].contains(RESOLUTION_MANIFEST)
            && capture.unresolved[4].contains("fixed c.bin"),
        "the manifest's problem is one refused entry naming the line: {}",
        capture.unresolved[4]
    );
    assert_eq!(run.count_after(mark, STAGE, HookPhase::Before), 0);
    assert!(process.balances());
}

/// PR #249's regression review, the P1, in the reviewer's own shape: the
/// production worker command for a Claude Code edit profile is assembled, its
/// generated permissions read back, Copilot's checked beside it — neither
/// admits a git command — and the conflict repair is then completed through
/// the one kind of operation both admit, a file write. No privileged helper
/// stands in for anything the real worker cannot do.
#[test]
fn an_edit_only_worker_completes_a_conflict_repair_through_file_writes_alone() {
    use crate::engine::assembly::{
        ImplementerBinding, WorkerAssembly, WorkerSubject, implementer_profile,
    };
    use crate::topology::events::Materialization;
    use crate::workspace_manager::RESOLUTION_MANIFEST;

    let mut run = Run::started("edit-only-worker");
    let head = run.fixture.head.clone();
    let conflicting = run.commit_with(&head, "c.txt", "conflicting current side\n", "c-current");
    let (dispatched, plan) = repair_at(&mut run, &conflicting);
    assert_eq!(dispatched.materialized, Some(Materialization::Conflict));

    let profile = implementer_profile(ImplementerBinding::of_frozen(&plan.binding), None);
    let gates = vec!["cargo test".to_owned()];
    let registry = run.emitter.fold().registry().expect("registry");
    let entry = registry.get(dispatched.key).expect("the repair's entry");
    let command = WorkerAssembly {
        adapter: &crate::agent::claude::ClaudeCodeAdapter,
        profile: &profile,
        task: WorkerSubject::of_frozen(&entry.spec),
        gate_cmds: &gates,
        paths: &run.paths,
        stem: "edit-only-worker",
        attempt: 1,
        retry: None,
        workspace: &dispatched.worktree,
        resume_session: None,
    }
    .command()
    .expect("the production worker command and its permission file");
    assert!(
        command
            .args
            .windows(2)
            .any(|args| args == ["--permission-mode", "dontAsk"])
    );
    let settings_path = command
        .args
        .windows(2)
        .find(|args| args[0] == "--settings")
        .expect("the settings flag")[1]
        .clone();
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&settings_path).expect("the materialized settings"))
            .expect("settings JSON");
    let allow: Vec<&str> = settings["permissions"]["allow"]
        .as_array()
        .expect("allow list")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert_eq!(
        allow,
        vec!["Read", "Glob", "Grep", "Edit(./**)", "Bash(cargo test)"],
        "file tools and the gate, nothing else: no rule admits a git command"
    );
    assert!(allow.iter().all(|rule| !rule.contains("git")), "{allow:?}");
    let denied: Vec<&str> = settings["permissions"]["deny"]
        .as_array()
        .expect("deny list")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        !RESOLUTION_MANIFEST.contains('/')
            && denied.iter().all(|rule| {
                // `Write(.upstroke/**)` and its siblings deny directories; the
                // manifest is a root-level file under none of them.
                let prefix = rule
                    .trim_start_matches("Write(")
                    .trim_start_matches("Edit(")
                    .trim_start_matches("Read(")
                    .trim_start_matches("**/")
                    .trim_end_matches(')')
                    .trim_end_matches("**");
                prefix.is_empty() || !RESOLUTION_MANIFEST.starts_with(prefix)
            }),
        "the worker can write the manifest under the production deny list {denied:?}"
    );
    assert_eq!(
        crate::agent::copilot::permission_args(&profile, &gates),
        vec!["--allow-tool=write", "--allow-tool=shell(cargo test)"],
        "Copilot's grant is the same shape: writes and the gate"
    );
    let prompt = String::from_utf8(command.stdin).expect("the prompt");
    assert!(
        prompt.contains("any other shell command is denied")
            && prompt.contains("NEVER run git commit, branch, merge, push, or reset")
    );

    // What such a worker can do, and all it needs to do.
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    write_file(
        &dispatched.worktree.join("c.txt"),
        b"resolved by permitted file edit\n",
    );
    declare(&dispatched.worktree, "resolved c.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert!(
        capture.unresolved.is_empty(),
        "a worker with the generated allow list completed the repair through file writes, \
         and capture refused {:?}",
        capture.unresolved
    );
    assert_eq!(
        git(&dispatched.worktree, &["show", ":c.txt"]),
        "resolved by permitted file edit"
    );
    assert!(process.balances());
}

/// The worker's prompt orders its artifacts by path and its command line allows them by rule.
/// Both come from the parsed plan here, so neither list can be empty or differ unseen.
#[test]
fn a_workers_command_names_the_artifact_files_its_prompt_orders() {
    use crate::engine::assembly::{
        ImplementerBinding, WorkerAssembly, WorkerSubject, implementer_profile,
    };
    use crate::plan::PlanAdapter as _;

    let run = Run::started("ordered-artifacts");
    let run_id = run
        .paths
        .public
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .expect("the run's public folder is named after the run");
    let profile = implementer_profile(
        ImplementerBinding {
            tier: crate::ir::Tier::Mid,
            agent: crate::agent::claude::ADAPTER_ID,
            model: "claude-sonnet-5",
            effort: crate::ir::Effort::Medium,
        },
        None,
    );
    let gates = vec!["cargo test".to_owned()];

    let default_artifact = "## Design the codec\n\
        <!-- upstroke: id=sketch kind=design -->\n\
        Sketch it.\n";
    let named_artifacts = "## Agree on the contract\n\
        <!-- upstroke: id=agree out=wire-contract -->\n\
        Agree on it.\n\
        \n\
        ## Describe the codec\n\
        <!-- upstroke: id=describe depends=agree needs=wire-contract out=codec:notes,token-list -->\n\
        Describe it.\n";
    for (plan, task_id, needed, ordered_ids) in [
        (
            default_artifact,
            "sketch",
            Vec::new(),
            vec!["conventions-brief"],
        ),
        (
            named_artifacts,
            "describe",
            vec!["wire-contract"],
            vec!["codec:notes", "token-list"],
        ),
    ] {
        let parsed = crate::plan::markdown::MarkdownPlanAdapter
            .parse_with_warnings(plan)
            .expect("the plan parses");
        assert_eq!(parsed.warnings, Vec::<String>::new(), "{task_id}");
        let task = parsed
            .plan
            .tasks
            .iter()
            .find(|task| task.id.as_str() == task_id)
            .expect("the plan's task");
        let inputs: Vec<&str> = task.artifacts_in.iter().map(|id| id.as_str()).collect();
        assert_eq!(inputs, needed, "{task_id}: the input the plan names");

        let command = WorkerAssembly {
            adapter: &crate::agent::claude::ClaudeCodeAdapter,
            profile: &profile,
            task: WorkerSubject {
                title: &task.title,
                body: &task.body,
                acceptance: &task.acceptance,
                artifacts_in: &task.artifacts_in,
                artifacts_out: &task.artifacts_out,
            },
            gate_cmds: &gates,
            paths: &run.paths,
            stem: task_id,
            attempt: 1,
            retry: None,
            workspace: &run.fixture.base,
            resume_session: None,
        }
        .command()
        .expect("the production worker command");

        let prompt = String::from_utf8(command.stdin).expect("the prompt");
        let mut lines = prompt.lines();
        let mut prompted_ids = Vec::new();
        let mut rules = Vec::new();
        while let Some(line) = lines.next() {
            if !line.starts_with("Before you finish, write artifact") {
                continue;
            }
            prompted_ids.push(line.split('`').nth(1).expect("the artifact's id"));
            let ordered = PathBuf::from(lines.next().expect("the ordered path"));
            let file_name = ordered
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .expect("the ordered file's name");
            rules.push(format!(
                "Edit(//**/.upstroke/runs/{run_id}/artifacts/{file_name})"
            ));
        }
        assert!(!rules.is_empty(), "{task_id}: no path ordered in {prompt}");
        assert_eq!(
            prompted_ids, ordered_ids,
            "{task_id}: the prompt orders the artifacts the plan names"
        );

        let allowed: Vec<String> = command
            .args
            .iter()
            .skip_while(|arg| *arg != "--allowedTools")
            .skip(1)
            .take_while(|arg| *arg != "--permission-mode")
            .cloned()
            .collect();
        assert_eq!(
            allowed, rules,
            "{task_id}: one rule for each ordered file, in the prompt's order: {:?}",
            command.args
        );
        for input in needed {
            let file_name = format!("{input}.md");
            assert!(
                command.args.iter().all(|arg| !arg.contains(&file_name)),
                "{task_id}: the input {file_name} is not allowed: {:?}",
                command.args
            );
        }
    }
}

/// The index spells a path; the manifest may spell it a little differently,
/// and the staging command must name it exactly.
#[test]
fn a_declared_path_is_staged_literally_whatever_characters_it_holds() {
    use crate::topology::events::Materialization;

    let mut run = Run::started("literal-paths");
    let head = run.fixture.head.clone();
    let ancestor = run.commit_with(&head, "a[1].txt", "shared\n", "glob-ancestor");
    let ancestor = run.commit_with(&ancestor, "sp ace.txt", "shared\n", "space-ancestor");
    let base = run.commit_with(&ancestor, "a[1].txt", "published\n", "glob-base");
    let base = run.commit_with(&base, "sp ace.txt", "published\n", "space-base");
    let source = run.commit_changing(
        &ancestor,
        &[
            ("a[1].txt", Some("candidate\n")),
            ("sp ace.txt", Some("candidate\n")),
        ],
        "literal-source",
    );
    let (dispatched, plan) = repair_from(&mut run, &base, &source);
    assert_eq!(dispatched.materialized, Some(Materialization::Conflict));
    assert_eq!(
        unmerged_paths(&dispatched.worktree),
        vec!["a[1].txt".to_owned(), "sp ace.txt".to_owned()]
    );
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");

    write_file(&dispatched.worktree.join("a[1].txt"), b"resolved glob\n");
    // Quoted, `./`-prefixed, a Windows worker's CRLF: the grammar's tolerances.
    declare(
        &dispatched.worktree,
        "resolved `./a[1].txt`\r\ndeleted \"sp ace.txt\"\r\n",
    );
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert!(capture.unresolved.is_empty(), "{:?}", capture.unresolved);
    assert_eq!(unmerged_paths(&dispatched.worktree), Vec::<String>::new());
    assert_eq!(
        git(&dispatched.worktree, &["show", ":a[1].txt"]),
        "resolved glob",
        "`a[1].txt` was staged as itself, not as the glob `a[1].txt` would be"
    );
    assert!(
        !tree_names(&dispatched.worktree, &capture.tree)
            .iter()
            .any(|name| name == "sp ace.txt")
    );
    assert!(process.balances());
}

#[test]
fn a_resolution_manifest_written_where_nothing_conflicted_is_ignored_and_stays_out_of_the_candidate()
 {
    use crate::workspace_manager::{RESOLUTION_MANIFEST, ResolutionManifest};

    let mut run = Run::started("manifest-without-conflict");
    let dispatched = run.dispatch(ALPHA, 0);
    let plan = run.attempt_plan(ALPHA, 1);
    let mut process = Process::new();
    context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("the attempt starts");
    agent_edits(&dispatched.worktree);
    declare(&dispatched.worktree, "resolved worked.txt\n");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert!(capture.unresolved.is_empty());
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == WORKED_PATH)
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "the work is captured and the manifest is not: {names:?}"
    );
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "the manifest nothing governed is removed with the capture, unread"
    );

    // The same with a manifest the grammar refuses: the index holds nothing
    // the manifest governs, so it is not read, and what it says — well-formed
    // or not — has no effect. "A malformed manifest stages nothing" is a
    // promise about a capture that reads it (PR #249's third-round
    // manifest-contract review, finding 6).
    declare(&dispatched.worktree, "fixed worked.txt\n");
    assert!(
        matches!(
            run.fixture
                .manager
                .resolution_manifest(&dispatched.slot)
                .expect("the manifest reads"),
            ResolutionManifest::Malformed { .. }
        ),
        "read on its own, the file is malformed"
    );
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("an ordinary capture does not read the manifest");
    assert!(capture.unresolved.is_empty());
    let names = tree_names(&dispatched.worktree, &capture.tree);
    assert!(
        names.iter().any(|name| name == WORKED_PATH)
            && !names.iter().any(|name| name == RESOLUTION_MANIFEST),
        "{names:?}"
    );
    assert!(
        !dispatched.worktree.join(RESOLUTION_MANIFEST).exists(),
        "removed unread, well-formed or not"
    );
    assert!(process.balances());
}

#[test]
fn the_resolution_manifest_grammar_reads_what_a_worker_writes_and_refuses_the_rest() {
    use crate::workspace_manager::{
        Declaration, DeclaredResolution, ResolutionKind, ResolutionManifest,
    };

    let declared = |text: &str| match ResolutionManifest::parse(text) {
        ResolutionManifest::Declared(declared) => declared,
        other => panic!("{text:?} parsed as {other:?}"),
    };
    let entry = |path: &str, kind| Declaration {
        path: path.to_owned(),
        kind,
    };
    assert_eq!(
        declared("resolved c.txt\n"),
        vec![entry("c.txt", ResolutionKind::Resolved)]
    );
    assert_eq!(
        declared("# comment\n\nresolved c.txt\r\ndeleted d.txt\r\n"),
        vec![
            entry("c.txt", ResolutionKind::Resolved),
            entry("d.txt", ResolutionKind::Deleted),
        ],
        "CRLF, comments and blank lines"
    );
    assert_eq!(
        declared("- resolved: `c.txt`\n* deleted \"sp ace.txt\"\n  resolved ./dir/e.txt  \n"),
        vec![
            entry("c.txt", ResolutionKind::Resolved),
            entry("sp ace.txt", ResolutionKind::Deleted),
            entry("dir/e.txt", ResolutionKind::Resolved),
        ],
        "bullets, a colon, quotes, `./` and surrounding whitespace"
    );
    assert_eq!(
        declared("resolved \" c.txt \"\ndeleted `\t d.txt`\nresolved \"./e.txt\"\n"),
        vec![
            entry(" c.txt ", ResolutionKind::Resolved),
            entry("\t d.txt", ResolutionKind::Deleted),
            entry("e.txt", ResolutionKind::Resolved),
        ],
        "what is inside the quotes is the path, whitespace included; `./` still comes off"
    );
    assert_eq!(
        declared(""),
        Vec::<Declaration>::new(),
        "an empty file declares nothing"
    );
    for (text, line) in [
        ("fixed c.txt\n", 1),
        ("resolved c.txt\nresolved\n", 2),
        ("resolved c.txt\n\nc.txt\n", 3),
        ("resolved ``\n", 1),
        ("resolved::: c.txt\n", 1),
        ("resolved:: c.txt\n", 1),
        ("resolved c.txt\ndeleted:  \n", 2),
    ] {
        let ResolutionManifest::Malformed { detail } = ResolutionManifest::parse(text) else {
            panic!("{text:?} parsed");
        };
        assert!(
            detail.contains(&format!("line {line} of")),
            "{text:?}: {detail}"
        );
    }

    let names =
        |declared: &str, index: &str| entry(declared, ResolutionKind::Resolved).names(index);
    assert!(names("dir/f.txt", "dir/f.txt"));
    assert!(!names("dir/g.txt", "dir/f.txt"));
    assert!(!names("f.txt", "dir/f.txt"));
    assert_eq!(
        names("dir\\f.txt", "dir/f.txt"),
        cfg!(windows),
        "a backslash is a separator exactly where the platform's Git reads it as one"
    );
    let another_case = |declared: &str, index: &str| {
        entry(declared, ResolutionKind::Resolved).names_in_another_case(index)
    };
    assert!(another_case("dir/c.txt", "Dir/C.txt"));
    assert!(another_case("DIR/C.TXT", "Dir/C.txt"));
    assert!(
        !another_case("Dir/C.txt", "Dir/C.txt") && !another_case("./Dir/C.txt/", "Dir/C.txt"),
        "the index's own spelling, however decorated, is not another case of itself"
    );
    assert!(!another_case("dir/d.txt", "Dir/C.txt"));
    assert!(
        !another_case("cafe\u{301}.txt", "caf\u{e9}.txt"),
        "a normalization form is not a case: the boundary `PR249-MANIFEST-NORMALIZATION-ALIAS` records"
    );
    assert!(
        another_case("\u{3bf}\u{3c3}", "\u{39f}\u{3a3}") && another_case("a\u{3c3}", "A\u{3a3}"),
        "case is folded one character at a time: `str::to_lowercase` turns a final capital \
         sigma into `ς`, and left `ΟΣ` beside `οσ` — one file on the Windows guest — unrefused \
         (PR #249's fourth-round manifest-contract and adequacy reviews)"
    );
    assert!(
        !another_case("\u{3bf}\u{3c2}", "\u{39f}\u{3a3}"),
        "`ς` against `σ` is not a case alias here, and not one on the guest's filesystem either"
    );

    let unmerged = ["c.txt".to_owned(), "d.txt".to_owned()];
    assert_eq!(
        plan_resolutions(&unmerged, &[], &ResolutionManifest::Absent),
        ResolutionPlan {
            staged: Vec::new(),
            refused: unmerged.to_vec(),
        },
        "no manifest: every unmerged entry is refused"
    );
    assert_eq!(
        plan_resolutions(
            &unmerged,
            &[],
            &ResolutionManifest::Declared(vec![
                entry("c.txt", ResolutionKind::Resolved),
                entry("d.txt", ResolutionKind::Deleted),
                entry("unrelated.txt", ResolutionKind::Deleted),
            ])
        ),
        ResolutionPlan {
            staged: vec![
                DeclaredResolution {
                    path: "c.txt".to_owned(),
                    kind: ResolutionKind::Resolved,
                },
                DeclaredResolution {
                    path: "d.txt".to_owned(),
                    kind: ResolutionKind::Deleted,
                },
            ],
            refused: Vec::new(),
        },
        "each unmerged entry takes the kind declared for it; a declaration of a path that \
         is not unmerged is nothing"
    );
    let plan = plan_resolutions(
        &unmerged,
        &[],
        &ResolutionManifest::Declared(vec![
            entry("c.txt", ResolutionKind::Resolved),
            entry("c.txt", ResolutionKind::Deleted),
        ]),
    );
    assert!(plan.staged.is_empty());
    assert_eq!(plan.refused.len(), 2);
    assert!(
        plan.refused[0].starts_with("c.txt (declared both"),
        "a path declared both ways is refused, not guessed: {:?}",
        plan.refused
    );
    assert_eq!(plan.refused[1], "d.txt");
    let plan = plan_resolutions(
        &unmerged,
        &[],
        &ResolutionManifest::Malformed {
            detail: "line 1 is odd".to_owned(),
        },
    );
    assert!(plan.staged.is_empty());
    assert_eq!(
        plan.refused,
        vec![
            "c.txt".to_owned(),
            "d.txt".to_owned(),
            "(line 1 is odd)".to_owned()
        ],
        "a malformed manifest refuses everything and says why"
    );

    // Another case of a governed path: refused, never matched.
    let upper = ["Dir/C.txt".to_owned()];
    let plan = plan_resolutions(
        &upper,
        &[],
        &ResolutionManifest::Declared(vec![
            entry("Dir/C.txt", ResolutionKind::Resolved),
            entry("dir/c.txt", ResolutionKind::Deleted),
        ]),
    );
    assert!(plan.staged.is_empty());
    assert_eq!(
        plan.refused,
        vec![
            "Dir/C.txt (declared `resolved`, and `deleted` as `dir/c.txt`, a spelling that \
             differs only by case)"
                .to_owned()
        ],
        "a contradiction in two cases is refused on every platform"
    );
    let plan = plan_resolutions(
        &upper,
        &[],
        &ResolutionManifest::Declared(vec![entry("dir/c.txt", ResolutionKind::Deleted)]),
    );
    assert_eq!(
        plan.refused,
        vec![
            "Dir/C.txt (declared `deleted` only as `dir/c.txt`, which differs from the \
             index's spelling by case alone; spell the path as the index does)"
                .to_owned()
        ],
        "a lone declaration in another case is refused naming the index's spelling"
    );
    let both_spellings = ["Dir/C.txt".to_owned(), "dir/c.txt".to_owned()];
    let plan = plan_resolutions(
        &both_spellings,
        &[],
        &ResolutionManifest::Declared(vec![
            entry("Dir/C.txt", ResolutionKind::Resolved),
            entry("dir/c.txt", ResolutionKind::Deleted),
        ]),
    );
    assert!(
        plan.refused.is_empty() && plan.staged.len() == 2,
        "two index entries that differ only by case are two files, and each takes its own \
         declaration: {plan:?}"
    );
    let plan = plan_resolutions(
        &["caf\u{e9}.txt".to_owned()],
        &[],
        &ResolutionManifest::Declared(vec![
            entry("caf\u{e9}.txt", ResolutionKind::Resolved),
            entry("cafe\u{301}.txt", ResolutionKind::Deleted),
        ]),
    );
    assert!(
        plan.refused.is_empty() && plan.staged.len() == 1,
        "a pair that differs only in normalization form is not read as a contradiction — \
         the recorded boundary, `PR249-MANIFEST-NORMALIZATION-ALIAS`: {plan:?}"
    );

    // What a previous capture of the generation resolved: governed while the
    // index holds it, revisable, and left alone when undeclared.
    let resolved = ["c.txt".to_owned()];
    assert_eq!(
        plan_resolutions(&[], &resolved, &ResolutionManifest::Absent),
        ResolutionPlan::default(),
        "a resolved path with no manifest is left to the ordinary add -A, the plan naming nothing"
    );
    assert_eq!(
        plan_resolutions(
            &[],
            &resolved,
            &ResolutionManifest::Declared(vec![entry("c.txt", ResolutionKind::Deleted)])
        ),
        ResolutionPlan {
            staged: vec![DeclaredResolution {
                path: "c.txt".to_owned(),
                kind: ResolutionKind::Deleted,
            }],
            refused: Vec::new(),
        },
        "a retained retry revises the resolution to a deletion"
    );
    let plan = plan_resolutions(
        &[],
        &resolved,
        &ResolutionManifest::Declared(vec![
            entry("c.txt", ResolutionKind::Resolved),
            entry("c.txt", ResolutionKind::Deleted),
        ]),
    );
    assert!(
        plan.staged.is_empty() && plan.refused[0].starts_with("c.txt (declared both"),
        "{plan:?}"
    );
    let plan = plan_resolutions(
        &[],
        &resolved,
        &ResolutionManifest::Malformed {
            detail: "line 1 is odd".to_owned(),
        },
    );
    assert_eq!(
        plan.refused,
        vec!["c.txt".to_owned(), "(line 1 is odd)".to_owned()],
        "a malformed manifest refuses what it governs, resolved paths included"
    );
    assert_eq!(
        plan_resolutions(&resolved, &resolved, &ResolutionManifest::Absent).refused,
        vec!["c.txt".to_owned()],
        "a path in both lists is governed once, as unmerged"
    );
}

#[test]
fn an_already_present_source_proceeds_as_an_ordinary_attempt_whose_empty_diff_fails_honestly() {
    use crate::ladder::FailureKind;
    use crate::topology::events::Materialization;

    let mut run = Run::started("already-present-source");
    let side = run.fixture.side.clone();
    let (dispatched, plan) = repair_at(&mut run, &side);
    assert_eq!(
        dispatched.materialized,
        Some(Materialization::Empty),
        "the candidate's change is already present on this base"
    );
    let mut process = Process::new();
    let started = context!(run, process)
        .start(dispatched.site(), &plan)
        .expect("`repairs.empty_source`: an Empty observation proceeds as an ordinary attempt");
    let capture = context!(run, process)
        .capture(dispatched.site())
        .expect("capture");
    assert!(capture.unresolved.is_empty());
    assert_eq!(
        capture.tree,
        tree_of(&run, &side),
        "the worker changed nothing, so the captured tree is the base's"
    );
    let diff = run
        .fixture
        .manager
        .candidate_diff(&dispatched.slot, &capture.parent, &capture.tree)
        .expect("diff");
    assert!(diff.trim().is_empty(), "there is nothing to judge: {diff}");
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
    assert_eq!(
        assessed.failure.as_ref().map(|failure| failure.kind),
        Some(FailureKind::EmptyDiff),
        "an empty diff fails under the existing rule; no special no-candidate settlement exists \
         (it is a deferred decision)"
    );
    assert!(process.balances());
}
