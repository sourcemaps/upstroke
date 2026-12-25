#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

fn committed(repo: &Path, content: &str, message: &str) -> (String, String) {
    test_fixture::write_file(repo.join("f.txt"), content).expect("the committed content");
    run_git(repo, &["add", "-A"]);
    run_git(repo, &["commit", "-q", "-m", message]);
    let read = |revision: &str| {
        String::from_utf8(run_git(repo, &["rev-parse", revision]))
            .expect("an object id is ASCII")
            .trim()
            .to_owned()
    };
    (read("HEAD"), read("HEAD^{tree}"))
}

#[test]
fn a_replaced_parent_leaves_the_captured_candidate_unchanged() {
    let status = crate::workspace_manager::fixture::run_replacement_witness_child(
        "workspace::tests::replacements_and_census::replaced_parent_capture_helper",
    );
    assert!(
        status.success(),
        "the child captures one candidate with and without a replacement of its \
         parent installed, with every ambient control over `refs/replace/*` taken \
         away from it, and ended {status:?}"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn replaced_parent_capture_helper() {
    use crate::workspace_manager::fixture::{
        REPLACEMENT_WITNESS, assert_replacement_controls_pinned, pin_replacement_refs_in,
    };

    if env::var_os(REPLACEMENT_WITNESS).is_none() {
        return;
    }
    assert_replacement_controls_pinned("legacy-capture");

    let (_tree, repo) = temp_repo("replaced-parent");
    pin_replacement_refs_in(&repo);
    let (parent, _) = committed(&repo, "one\n", "the recorded parent");
    let (replacing, _) = committed(&repo, "two\n", "the replacing commit");
    run_git(&repo, &["reset", "-q", "--hard", &parent]);
    test_fixture::write_file(repo.join("f.txt"), "agent-edit\n").expect("the agent's edit");

    let ws = Workspace::open(&repo).expect("open");
    let without = ws
        .capture_candidate()
        .expect("capture with no replacement installed");
    assert_eq!(without.parent_oid, parent);
    assert!(
        without.diff.contains("\n-one\n") && without.diff.contains("\n+agent-edit\n"),
        "{}",
        without.diff
    );

    run_git(&repo, &["replace", &parent, &replacing]);
    assert_eq!(
        run_git(&repo, &["show", &format!("{parent}:f.txt")]),
        b"two\n",
        "a Git child that honours `refs/replace/*` reads the replacing commit \
         wherever the parent is named; without that this test measures nothing"
    );

    let with = ws
        .capture_candidate()
        .expect("capture with the parent replaced");
    assert_eq!(
        with, without,
        "the review payload must describe the parent the prepared commit records, \
         not the commit `refs/replace/` points it at"
    );
}

#[test]
fn a_replaced_candidate_tree_materialises_as_recorded() {
    let status = crate::workspace_manager::fixture::run_replacement_witness_child(
        "workspace::tests::replacements_and_census::replaced_tree_snapshot_helper",
    );
    assert!(
        status.success(),
        "the child materialises a gate snapshot of a tree that carries a \
         replacement, with every ambient control over `refs/replace/*` taken \
         away from it, and ended {status:?}"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn replaced_tree_snapshot_helper() {
    use crate::workspace_manager::fixture::{
        REPLACEMENT_WITNESS, assert_replacement_controls_pinned, pin_replacement_refs_in,
    };

    if env::var_os(REPLACEMENT_WITNESS).is_none() {
        return;
    }
    assert_replacement_controls_pinned("legacy-snapshot");

    let (_tree, repo) = temp_repo("replaced-tree");
    pin_replacement_refs_in(&repo);
    let (parent, recorded_tree) = committed(&repo, "recorded\n", "the recorded tree");
    let (_, replacing_tree) = committed(&repo, "replacing\n", "the replacing tree");
    run_git(&repo, &["reset", "-q", "--hard", &parent]);
    run_git(&repo, &["replace", &recorded_tree, &replacing_tree]);
    assert_eq!(
        run_git(&repo, &["show", &format!("{recorded_tree}:f.txt")]),
        b"replacing\n",
        "a Git child that honours `refs/replace/*` reads the replacing tree \
         wherever the recorded one is named; without that this test measures nothing"
    );

    let ws = Workspace::open(&repo).expect("open");
    let snapshot = ws
        .gate_snapshot_for_candidate(&parent, &recorded_tree)
        .expect("materialise the recorded tree");
    assert_eq!(
        fs::read_to_string(snapshot.workspace().root().join("f.txt"))
            .expect("the materialised file")
            .replace("\r\n", "\n"),
        "recorded\n",
        "a gate snapshot must hold the tree its ephemeral commit records"
    );
}

#[test]
fn a_rollback_over_a_replaced_tree_restores_the_recorded_bytes() {
    let status = crate::workspace_manager::fixture::run_replacement_witness_child(
        "workspace::tests::replacements_and_census::replaced_tree_rollback_helper",
    );
    assert!(
        status.success(),
        "the child rolls an edit back over a HEAD whose tree carries a replacement, \
         with every ambient control over `refs/replace/*` taken away from it, and \
         ended {status:?}"
    );
}

#[test]
#[ignore = "subprocess helper"]
fn replaced_tree_rollback_helper() {
    use crate::workspace_manager::fixture::{
        REPLACEMENT_WITNESS, assert_replacement_controls_pinned, pin_replacement_refs_in,
    };

    if env::var_os(REPLACEMENT_WITNESS).is_none() {
        return;
    }
    assert_replacement_controls_pinned("legacy-rollback");

    let (_tree, repo) = temp_repo("replaced-rollback");
    pin_replacement_refs_in(&repo);
    let (parent, recorded_tree) = committed(&repo, "recorded\n", "the recorded tree");
    let (_, replacing_tree) = committed(&repo, "replacing\n", "the replacing tree");
    run_git(&repo, &["reset", "-q", "--hard", &parent]);
    run_git(&repo, &["replace", &recorded_tree, &replacing_tree]);
    assert_eq!(
        run_git(&repo, &["show", "HEAD:f.txt"]),
        b"replacing\n",
        "a Git child that honours `refs/replace/*` reads the replacing tree at HEAD; \
         without that this test measures nothing"
    );
    test_fixture::write_file(repo.join("f.txt"), "agent-edit\n").expect("the agent's edit");

    Workspace::open(&repo)
        .expect("open")
        .discard_uncommitted()
        .expect("the rollback");
    assert_eq!(
        fs::read_to_string(repo.join("f.txt"))
            .expect("the rolled-back file")
            .replace("\r\n", "\n"),
        "recorded\n",
        "a rollback restores the bytes HEAD records, not the replacement's"
    );
}

fn test_module_span(code: &str) -> Result<(usize, usize), String> {
    let identifier =
        |byte: Option<&u8>| byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
    let bytes = code.as_bytes();
    let modules: Vec<usize> = code
        .match_indices("mod tests")
        .map(|(at, _)| at)
        .filter(|at| {
            !identifier(bytes.get(at.wrapping_sub(1)))
                && !identifier(bytes.get(at + "mod tests".len()))
        })
        .collect();
    let [module] = modules.as_slice() else {
        return Err(format!(
            "one test module, the only span this census does not read: {modules:?}"
        ));
    };
    let attribute = code
        .get(..*module)
        .map(str::trim_end)
        .filter(|before| before.ends_with("#[cfg(test)]"))
        .map(|before| before.len() - "#[cfg(test)]".len())
        .ok_or("the test module is not configured out of production by the attribute above it")?;
    let after = module + "mod tests".len();
    let rest = code.get(after..).unwrap_or_default();
    let next = after + (rest.len() - rest.trim_start().len());
    match bytes.get(next) {
        Some(b';') => Ok((attribute, next)),
        Some(b'{') => {
            let mut depth = 0_usize;
            for (at, byte) in bytes.iter().enumerate().skip(next) {
                match byte {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Ok((attribute, at));
                        }
                    }
                    _ => {}
                }
            }
            Err("the test module's body never closes".to_owned())
        }
        other => Err(format!(
            "`mod tests` is followed by {:?}, which is neither an inline body nor the end \
             of a declaration whose body lives in another file",
            other.map(|byte| char::from(*byte))
        )),
    }
}

#[test]
fn the_census_reads_past_a_test_module_declared_out_of_line() {
    let span = |source: &str| {
        let code = crate::effects::blank_comments_and_strings(source);
        test_module_span(&code).map(|(start, end)| {
            let mut kept = code.clone();
            kept.replace_range(start..=end, "");
            kept
        })
    };
    let inline = span("fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() { { } }\n}\nfn c() {}\n")
        .expect("an inline test module");
    assert!(
        inline.contains("fn a()")
            && inline.contains("fn c()")
            && !inline.contains("fn b()")
            && !inline.contains("mod tests"),
        "an inline test module is taken out through the brace that closes it: {inline:?}"
    );
    let out_of_line = span(
        "#[path = \"t.rs\"]\n#[cfg(test)]\nmod tests;\nfn helper() -> Command {\n    \
         Command::new(\"git\")\n}\n",
    )
    .expect("a test module declared out of line");
    assert!(
        out_of_line.contains("fn helper()")
            && out_of_line.contains("Command::new(")
            && !out_of_line.contains("mod tests"),
        "a test module declared out of line is taken out through its `;` alone, and the \
         helper after it stays where the census reads it: {out_of_line:?}"
    );
    for malformed in [
        "#[cfg(test)]\nmod tests\nfn helper() {}\n",
        "#[cfg(test)]\nmod tests {\n    fn b() {}\n",
        "mod tests {}\n",
        "#[cfg(test)]\nmod tests {}\n#[cfg(test)]\nmod tests;\n",
    ] {
        assert!(
            span(malformed).is_err(),
            "a shape the census cannot place is refused, never read: {malformed:?}"
        );
    }
}

const KEPT_INDEX_SOURCE: &str = include_str!("../kept_index.rs");

const CAPTURE_CHECK_SOURCE: &str = include_str!("../capture_check.rs");

#[test]
fn every_git_child_of_this_module_is_built_where_replacements_are_refused() {
    assert_git_census(KEPT_INDEX_SOURCE, CAPTURE_CHECK_SOURCE);
}

#[test]
#[should_panic(expected = "every Git child of this module is a call of `git_command`")]
fn the_census_rejects_an_extra_git_command_call_in_kept_index() {
    let mut child = KEPT_INDEX_SOURCE.to_owned();
    let start = child.find("fn commit_tree_oid(").expect("the moved method");
    let open = child
        .get(start..)
        .and_then(|method| method.find('{'))
        .expect("the body of commit_tree_oid");
    child.insert_str(
        start + open + 1,
        "\n        let _ = super::git_command(&self.root, self.scope());",
    );
    assert_git_census(&child, CAPTURE_CHECK_SOURCE);
}

#[test]
#[should_panic(expected = "every Git child of this module is a call of `git_command`")]
fn the_census_rejects_an_extra_git_command_call_in_capture_check() {
    let mut child = CAPTURE_CHECK_SOURCE.to_owned();
    let start = child
        .find("fn capture_problem(")
        .expect("the capture's question");
    let open = child
        .get(start..)
        .and_then(|method| method.find('{'))
        .expect("the body of capture_problem");
    child.insert_str(
        start + open + 1,
        "\n        let _ = super::git_command(&self.root, self.scope());",
    );
    assert_git_census(KEPT_INDEX_SOURCE, &child);
}

fn assert_git_census(kept_index: &str, capture_check: &str) {
    let source = include_str!("../../workspace.rs");
    let mut code = crate::effects::blank_comments_and_strings(source);
    assert_eq!(
        code.len(),
        source.len(),
        "the blanking must keep every byte where it was, or the span taken out \
         below is not the test module's"
    );
    let (attribute, end) =
        test_module_span(&code).expect("the one test module this census does not read");
    code.replace_range(attribute..=end, &" ".repeat(end + 1 - attribute));

    for present in [
        "mod kept_index;",
        "fn git_output(",
        "fn run_git_with_private_hooks(",
        "fn git_output_with_input(",
        "fn commit_tree_with_upstroke_identity(",
        "fn add_gate_worktree(",
        "fn verify_gate_worktree(",
        "fn prepared_pin_target(",
        "fn cleanup_gate_workspace(",
        "fn worktree_is_registered(",
        "impl Drop for GateWorkspace",
    ] {
        assert!(
            code.contains(present),
            "the blanked production region does not contain `{present}`, so the \
             census below measures nothing: {} bytes",
            code.len()
        );
    }

    // Only the parent declares `mod tests`. Append each entire child after
    // masking that span so the parent's builder and import offsets stay put.
    code.push('\n');
    code.push_str(&crate::effects::blank_comments_and_strings(kept_index));
    let child = code.get(source.len() + 1..).expect("the kept_index source");
    assert_eq!(child.len(), kept_index.len(), "blanking shifted kept_index");
    for present in [
        "fn leave_out(",
        "fn revert(",
        "fn tree_without(",
        "fn tree_of(",
        "fn check_reverted(",
        "fn private_tree(",
        "fn commit_tree_oid(",
        "fn changed_paths(",
    ] {
        assert!(
            child.contains(present),
            "the census missed `{present}` in kept_index"
        );
    }
    let after_kept_index = code.len();
    code.push('\n');
    code.push_str(&crate::effects::blank_comments_and_strings(capture_check));
    let child = code
        .get(after_kept_index + 1..)
        .expect("the capture_check source");
    assert_eq!(
        child.len(),
        capture_check.len(),
        "blanking shifted capture_check"
    );
    for present in [
        "fn capture_problem(",
        "fn repository_in_a_recorded_place<",
        "fn is_real_directory(",
        "fn on_disk(",
    ] {
        assert!(
            child.contains(present),
            "the census missed `{present}` in capture_check"
        );
    }

    let start = code
        .find("fn git_command(")
        .expect("the builder every Git child of this module comes from");
    let open = start
        + code
            .get(start..)
            .and_then(|rest| rest.find('{'))
            .expect("the builder's body");
    let mut depth = 0_usize;
    let mut close = None;
    for (at, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close.expect("the builder's body closes");
    let builder: String = code
        .get(start..=close)
        .expect("the builder's span")
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();

    assert_eq!(
        code.matches("Command::new(").count(),
        1,
        "LEGACY-WORKSPACE-READS-REPLACEMENT-OBJECTS: a Git child this module builds \
         anywhere but `git_command` reads whatever `refs/replace/*` describes"
    );
    assert_eq!(builder.matches("Command::new(").count(), 1);
    assert!(
        builder.contains(".env(NO_REPLACEMENT_OBJECTS.0,NO_REPLACEMENT_OBJECTS.1)"),
        "the builder must set the pair on every child it builds: {builder}"
    );
    assert!(
        builder.contains(".args(REPLACE_REFS_REFUSED)"),
        "and refuse replacements at command scope too, which on git 2.40 and 2.41 is \
         what outranks a `core.useReplaceRefs = true` in any configuration: {builder}"
    );
    assert_eq!(
        REPLACE_REFS_REFUSED,
        ["-c", "core.useReplaceRefs=false"],
        "the census blanks string literals, so the setting is read here"
    );

    let import = code.find("use std::process::").expect("the process import");
    let import_end = import
        + code
            .get(import..)
            .and_then(|rest| rest.find(';'))
            .expect("the import ends");
    let identifier =
        |byte: Option<&u8>| byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
    let named: Vec<usize> = code
        .match_indices("Command")
        .map(|(at, _)| at)
        .filter(|at| {
            !identifier(code.as_bytes().get(at.wrapping_sub(1)))
                && !identifier(code.as_bytes().get(at + "Command".len()))
        })
        .collect();
    let renamed: Vec<usize> = named
        .iter()
        .copied()
        .filter(|at| {
            code.get(at + "Command".len()..)
                .map(str::trim_start)
                .and_then(|rest| rest.strip_prefix("as"))
                .is_some_and(|rest| !identifier(rest.as_bytes().first()))
        })
        .collect();
    assert!(
        renamed.is_empty(),
        "`Command` is imported under another name at byte offsets {renamed:?}, and a \
         Git child built through that name is one the count above cannot see"
    );
    let elsewhere: Vec<usize> = named
        .iter()
        .copied()
        .filter(|at| !(import..import_end).contains(at) && !(start..=close).contains(at))
        .collect();
    assert!(
        elsewhere.is_empty(),
        "`Command` is named outside the process import and `git_command` at byte \
         offsets {elsewhere:?}"
    );

    let bytes = code.as_bytes();
    let mut callers: Vec<&str> = Vec::new();
    for (at, name) in code.match_indices("git_command") {
        if identifier(bytes.get(at.wrapping_sub(1)))
            || identifier(bytes.get(at + name.len()))
            || (start..=close).contains(&at)
        {
            continue;
        }
        assert!(
            code.get(at + name.len()..)
                .map(str::trim_start)
                .is_some_and(|rest| rest.starts_with('(')),
            "`git_command` is named at byte offset {at} without being called, and a \
             Git child built through that value is one the list below cannot place"
        );
        let keyword = code
            .get(..at)
            .and_then(|before| {
                before
                    .rmatch_indices("fn")
                    .map(|(keyword, _)| keyword)
                    .find(|keyword| {
                        !identifier(bytes.get(keyword.wrapping_sub(1)))
                            && bytes
                                .get(keyword + "fn".len())
                                .is_some_and(u8::is_ascii_whitespace)
                    })
            })
            .expect("every call of the builder sits inside a function");
        let signature = code
            .get(keyword + "fn".len()..)
            .map(str::trim_start)
            .expect("the enclosing function's name");
        let signature = signature.strip_prefix("r#").unwrap_or(signature);
        let end = signature
            .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
            .unwrap_or(signature.len());
        callers.push(signature.get(..end).expect("an identifier"));
    }
    assert_eq!(
        callers,
        [
            "git_output",
            "run_git_with_private_hooks",
            "git_output_with_input",
            "commit_tree_with_upstroke_identity",
            "current_branch_ref",
            "parent_sha",
            "branch_exists",
            "add_gate_worktree",
            "verify_gate_worktree",
            "prepared_commit_matches",
            "symbolic_ref_target",
            "prepared_pin_target",
            "cleanup_gate_workspace",
            "worktree_is_registered",
        ],
        "every Git child of this module is a call of `git_command`, so a new one moves \
         no `Command::new(` count anywhere: it moves this list, in source order, and \
         whoever adds it names its function here"
    );

    assert_eq!(
        code.matches("env_clear(").count(),
        0,
        "`env_clear(` can take the pair back off a child `git_command` built"
    );
    let removals_elsewhere: Vec<usize> = code
        .match_indices("env_remove(")
        .map(|(at, _)| at)
        .filter(|at| !(start..=close).contains(at))
        .collect();
    assert!(
        removals_elsewhere.is_empty(),
        "`env_remove(` outside `git_command` at byte offsets {removals_elsewhere:?} can take \
         the pair back off a child it built"
    );
    assert_eq!(
        builder.matches("env_remove(").count(),
        4,
        "`git_command` removes the work tree's names, the two that name a program and the one \
         that hides a missing object, and nothing else: {builder}"
    );
    assert!(
        builder.contains("command.env_remove(INDEX_SELECTOR);")
            && builder.contains("fornameinWORK_TREE_SELECTORS{command.env_remove(name);}")
            && builder.contains("fornameinPROGRAM_VARIABLES{command.env_remove(name);}")
            && builder.contains("command.env_remove(NO_LAZY_FETCH);"),
        "the four removals are the index selector, for a `git worktree` command, each of the \
         four work-tree selectors, for a child in a work tree the engine made, and, for every \
         child, each of the two program variables and the one that hides a missing object: \
         {builder}"
    );
    assert_eq!(
        WORK_TREE_SELECTORS.as_slice(),
        [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_IMPLICIT_WORK_TREE",
            "GIT_INDEX_FILE"
        ],
        "the census blanks string literals, so the names removed are read here"
    );
    assert_eq!(INDEX_SELECTOR, "GIT_INDEX_FILE");
    assert_eq!(PROGRAM_VARIABLES, ["GIT_ASK_YESNO", "GIT_STRACE_COMMANDS"]);
    assert_eq!(NO_LAZY_FETCH, "GIT_NO_LAZY_FETCH");
    assert!(
        WORK_TREE_SELECTORS
            .iter()
            .chain([&INDEX_SELECTOR, &COMMON_DIR])
            .chain(&PROGRAM_VARIABLES)
            .chain([&NO_LAZY_FETCH])
            .all(|name| *name != NO_REPLACEMENT_OBJECTS.0),
        "a name `git_command` removes or replaces must never be the replacement variable"
    );
    let pair = builder
        .find(".env(NO_REPLACEMENT_OBJECTS.0,NO_REPLACEMENT_OBJECTS.1)")
        .expect("the pair, asserted above");
    for scoped in ["env_remove(", ".env(COMMON_DIR,"] {
        assert!(
            builder.rfind(scoped).is_some_and(|at| at < pair),
            "the replacement variable is set after the work tree's names, `{scoped}` \
             included: {builder}"
        );
    }
}

#[test]
fn every_git_child_of_this_module_runs_with_automatic_maintenance_off() {
    let (_tree, repo) = temp_repo("legacy-maintenance");
    for (key, configured) in [
        ("maintenance.auto", "true"),
        ("gc.auto", "6700"),
        ("gc.autoDetach", "true"),
        ("maintenance.autoDetach", "true"),
    ] {
        run_git(&repo, &["config", key, configured]);
    }
    let ws = Workspace::open(&repo).expect("open");
    let seen: Vec<(&str, String)> = [
        "maintenance.auto",
        "gc.auto",
        "gc.autoDetach",
        "maintenance.autoDetach",
    ]
    .into_iter()
    .map(|key| {
        (
            key,
            ws.git(&["config", "--get", key])
                .expect("the setting reads")
                .trim()
                .to_owned(),
        )
    })
    .collect();
    assert_eq!(
        seen,
        [
            ("maintenance.auto", "false".to_owned()),
            ("gc.auto", "0".to_owned()),
            ("gc.autoDetach", "false".to_owned()),
            ("maintenance.autoDetach", "false".to_owned()),
        ],
        "a command-line setting outranks the repository's"
    );
}

#[test]
fn the_private_index_notes_tie_an_orphan_shared_index_to_the_checkouts_expiry() {
    const SOURCE: &str = include_str!("../../workspace.rs");

    let before = SOURCE
        .split_once("const PRIVATE_INDEX_CONTROLS: [&str; 4] = [")
        .expect("workspace.rs carries `PRIVATE_INDEX_CONTROLS`")
        .0;
    let section = before
        .lines()
        .rev()
        .take_while(|line| line.trim_start().starts_with("///"))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|line| line.trim_start().trim_start_matches("///"))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    for (proposition, pin) in [
        (
            "Git removes an orphan only at a later split write that creates a shared index file",
            "Git removes an orphan only at a later split write of the checkout's own index that \
             creates a shared index file",
        ),
        (
            "and only once the orphan is older than the configured expiry",
            "and only once the orphan is older than the checkout's configured \
             `splitIndex.sharedIndexExpire`",
        ),
        (
            "with the default expiry an orphan stays until it is older than two weeks",
            "With the default, `2.weeks.ago`, an orphan stays until it is older than two weeks \
             and such a write follows",
        ),
        (
            "with `never` automatic expiry never reclaims an orphan",
            "with `never`, automatic expiry never reclaims it",
        ),
        (
            "repeated captures can accumulate orphans",
            "repeated captures can accumulate them",
        ),
        (
            "the variable stays O3's class, with FUD-D4-ENV's",
            "the variable is O3's class, with FUD-D4-ENV's",
        ),
    ] {
        assert!(
            section.contains(pin),
            "the inline docs must state that {proposition}; looked for {pin:?} in:\n{section}"
        );
    }

    assert!(
        !section.contains(
            "leaving orphan shared index files that Git's next split write of the checkout's \
             own index removes"
        ),
        "the retired claim that Git's next split write of the checkout's own index removes \
         the orphans must not come back:\n{section}"
    );
}
