#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(windows)]
pub(super) fn run_a_git_dir_over_the_byte_budget_is_refused_before_any_registry_access_on_windows()
{
    use crate::runner::host::GitdirRule;

    let fixture = Fixture::created("winpathbytes");
    let private = fixture.root.join("p\u{e9}\u{e9}");
    create_dir(&private);
    let manager =
        WorkspaceManager::derive(&fixture.base, &private, super::fixture::RUN_ID, "inc-1")
            .expect("derive under the accented private root");
    manager
        .create_execution_root(&mut NoHooks)
        .expect("the execution root");
    let root = manager
        .execution_root()
        .to_str()
        .expect("the execution root is UTF-8")
        .len();
    // `<root>/tasks/k<key>-g1_<tag>/.git`, as Git for Windows renders it.
    let fixed = root + "/tasks/k".len() + "-g1_".len() + InstanceTag::LEN + "/.git".len();
    let task = |bytes: usize| {
        let key = "a".repeat(
            bytes
                .checked_sub(fixed)
                .filter(|length| *length > 0)
                .unwrap_or_else(|| panic!("the fixture's root ({root} bytes) leaves no key")),
        );
        fixture.task(&key, 1)
    };
    let rendered = |slot: &Slot| {
        let git_dir = manager.slot_path(slot).join(".git");
        String::from_utf8(GitdirRule::Windows.spelling(git_dir.to_str().expect("UTF-8").as_bytes()))
            .expect("UTF-8")
    };

    let over = task(221);
    let spelled = rendered(&over);
    assert_eq!(
        (spelled.len(), spelled.chars().count()),
        (221, 219),
        "{spelled}"
    );
    manager
        .write_intent(&mut NoHooks, &over)
        .expect("the intent");
    let store = manager.common_git_dir().join("worktrees");
    let registered_before = fs::read_dir(&store).map_or(0, |entries| entries.count());
    let message = match manager.add_worktree(&mut NoHooks, &over, &fixture.head) {
        Err(UpstrokeError::Refused { message }) => message,
        other => panic!("the add is refused by its budget: {other:?}"),
    };
    assert!(
        message.contains("221 bytes") && message.contains("220"),
        "{message}"
    );
    assert!(
        !manager.slot_path(&over).exists(),
        "no destination was made: the refusal came before the registry phase"
    );
    assert_eq!(
        fs::read_dir(&store).map_or(0, |entries| entries.count()),
        registered_before,
        "and nothing was registered"
    );

    let at = task(220);
    assert_eq!(rendered(&at).len(), 220);
    manager.write_intent(&mut NoHooks, &at).expect("the intent");
    let added = manager
        .add_worktree(&mut NoHooks, &at, &fixture.head)
        .expect("a 220-byte $GIT_DIR is within Git for Windows' budget");
    assert!(added.join(".git").exists());
}

pub(super) fn run_closure_one_reader_answers_every_registration_construction_as_the_check_states() {
    let fixture = Fixture::created("f-readers-manager");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let cases: Vec<(String, Result<(), String>)> =
        super::fixture::registration_constructions(&fixture)
            .into_iter()
            .map(|construction| {
                let found = super::fixture::manager_registration_found(
                    &construction.checkout,
                    &common,
                    &super::ComposedCommonDir::Unknown,
                );
                let outcome = match (construction.expected, &found) {
                    (Ok(()), Ok(())) => Ok(()),
                    (Err(words), Err(text)) if text.contains(words) => Ok(()),
                    (expected, found) => Err(format!("expected {expected:?}, found {found:?}")),
                };
                (construction.label.to_owned(), outcome)
            })
            .collect();
    assert!(cases.len() >= 15, "every construction was made");
    report_cases(&cases);
}

#[cfg(unix)]
pub(super) fn run_a_linked_registry_keeps_the_managers_guarded_reads_under_the_inherited_common_dir()
 {
    let mut cases: Vec<(String, Result<(), String>)> = Vec::new();
    for sequence in ["C4", "C5", "C4 with nothing inherited"] {
        let tree = scratch("f-linked-manager");
        let root = fs::canonicalize(tree.path()).expect("the canonical scratch root");
        assert!(
            root.parent().is_some(),
            "the scratch root is not the filesystem root"
        );
        let below = Path::new(if sequence == "C5" {
            super::fixture::EQUAL_DEPTH_BASE
        } else {
            "repo"
        });
        let base = root.join(below);
        create_dir(&base);
        create_dir(&root.join("private"));
        git(&base, &["init", "-q", "-b", "main"]);
        git(&base, &["config", "user.email", "tests@upstroke.local"]);
        git(&base, &["config", "user.name", "upstroke tests"]);
        write_file(&base.join("a.txt"), b"one\n");
        git(&base, &["add", "-A"]);
        git(&base, &["commit", "-q", "-m", "seed"]);
        let other = root.join("other");
        git(
            &root,
            &[
                "clone",
                "-q",
                &base.to_string_lossy(),
                &other.to_string_lossy(),
            ],
        );
        let elsewhere = other.join(".git").join("worktrees");
        create_dir(&elsewhere);
        let common = fs::canonicalize(base.join(".git")).expect("the run's common directory");
        let depth = below.components().count();
        let named = common
            .strip_prefix(&root)
            .expect("the common directory is below the root");
        let slot_path = WorkspaceManager::derive(
            &base,
            &root.join("private"),
            super::fixture::RUN_ID,
            "inc-linked",
        )
        .expect("derive the manager the child derives")
        .slot_path(&Slot::Task {
            key: "linked".to_owned(),
            generation: 1,
        });
        if sequence != "C4 with nothing inherited" {
            super::fixture::link_directory(&elsewhere, &base.join(".git").join("worktrees"));
        }
        let mut relative = PathBuf::new();
        for _ in 0..depth {
            relative.push("..");
        }
        relative.push(named);
        if sequence == "C5" {
            for from in [&base, &slot_path] {
                assert_eq!(
                    from.ancestors().nth(depth).map(|top| top.join(named)),
                    Some(common.clone()),
                    "`{}` from {} names the run's common directory, climbing to the scratch \
                     root and no further",
                    relative.display(),
                    from.display()
                );
            }
        }
        let value = if sequence == "C5" {
            relative.into_os_string()
        } else {
            common.clone().into_os_string()
        };
        let mut vars: Vec<(&str, &OsStr)> = vec![
            (F_LINKED_ROOT, root.as_os_str()),
            (F_LINKED_BASE, below.as_os_str()),
            (F_LINKED_SEQUENCE, OsStr::new(sequence)),
        ];
        if sequence != "C4 with nothing inherited" {
            vars.push(("GIT_COMMON_DIR", value.as_os_str()));
        }
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "workspace_manager::tests::linked_registry_guarded_reads_child",
            &vars,
            std::time::Duration::from_secs(180),
        );
        let outcome = if ended.status.is_some_and(|status| status.success())
            && ended.stdout.contains("1 passed")
        {
            Ok(())
        } else {
            Err(ended.to_string())
        };
        cases.push((sequence.to_owned(), outcome));
        drop(tree);
    }
    report_cases(&cases);
}

pub(super) fn run_a_pinned_store_lost_before_its_removal_refuses_before_the_checkout_is_touched() {
    let mut cases: Vec<(String, Result<(), String>)> = Vec::new();
    for (index, (case, _)) in PIN_LOSS_CASES.into_iter().enumerate() {
        let fixture = Fixture::created(&format!("pin-lost-{index}"));
        fixture.add_task(&mut NoHooks, "alpha", 1);
        link_store_to(&fixture, &fixture.root.join("pinned"));
        let outcome = run_pin_child("pinned_store_lost_child", &fixture, case, &[]);
        cases.push((case.to_owned(), outcome));
    }
    report_cases(&cases);
}

pub(super) fn run_a_pinned_target_exchanged_for_a_link_at_the_before_hook_refuses_the_removal() {
    let fixture = Fixture::created("pin-target-exchanged");
    fixture.add_task(&mut NoHooks, "alpha", 1);
    link_store_to(&fixture, &fixture.root.join("pinned"));
    let outcome = run_pin_child(
        "pinned_target_exchanged_child",
        &fixture,
        "pin-target-exchanged",
        &[],
    );
    report_cases(&[("pin-target-exchanged".to_owned(), outcome)]);
}

pub(super) fn run_a_registration_rebound_under_a_pinned_store_keeps_its_admin_state() {
    let fixture = Fixture::created("pin-rebound");
    fixture.add_task(&mut NoHooks, "alpha", 1);
    link_store_to(&fixture, &fixture.root.join("pinned"));
    let outcome = run_pin_child(
        "registration_rebound_under_pin_child",
        &fixture,
        "pin-rebound",
        &[],
    );
    report_cases(&[("pin-rebound".to_owned(), outcome)]);
}

pub(super) fn run_derive_refuses_a_linked_worktrees_registry_while_no_common_dir_is_inherited() {
    assert!(
        crate::util::test_ambient::env_var_os(COMMON_DIR).is_none(),
        "the condition under test is that no `GIT_COMMON_DIR` is inherited, and this process \
         inherits one"
    );
    for layout in [
        "into another repository",
        "through a chain of links",
        "inside the common directory",
    ] {
        let fixture = Fixture::new("linked-registry-derive");
        let common = strip_verbatim(
            fs::canonicalize(fixture.base.join(".git")).expect("the run's common directory"),
        );
        let entry = common.join("worktrees");
        let other = fixture.root.join("other");
        create_dir(&other);
        git(&other, &["init", "-q", "-b", "main"]);
        let registry = other.join(".git").join("worktrees");
        create_dir(&registry);
        let target = match layout {
            "into another repository" => {
                plant_directory_link(&registry, &entry);
                registry
            }
            "through a chain of links" => {
                let hop = fixture.root.join("hop");
                plant_directory_link(&registry, &hop);
                plant_directory_link(&hop, &entry);
                registry
            }
            _ => {
                let nested = common.join("nested").join("worktrees");
                create_dir(&nested);
                plant_directory_link(&nested, &entry);
                nested
            }
        };
        let target =
            strip_verbatim(fs::canonicalize(&target).expect("the link's canonical target"));
        let error = WorkspaceManager::derive(
            &fixture.base,
            &fixture.private,
            super::fixture::RUN_ID,
            "inc-linked",
        )
        .expect_err("a linked registry refuses while no `GIT_COMMON_DIR` is inherited");
        assert_names_entry_and_target(&error, &entry, &target);
        assert!(
            !fixture.manager.execution_root().exists(),
            "{layout}: the refusal made nothing"
        );
    }
}
