#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// A directory name no string spells: a byte UTF-8 never produces on Unix, an unpaired
/// surrogate on Windows.
#[cfg(unix)]
fn a_root_name_no_string_can_spell() -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt as _;
    std::ffi::OsString::from_vec(b"private-\xff".to_vec())
}

#[cfg(windows)]
fn a_root_name_no_string_can_spell() -> std::ffi::OsString {
    use std::os::windows::ffi::OsStringExt as _;
    let mut units: Vec<u16> = "private-".encode_utf16().collect();
    units.push(0xD800);
    std::ffi::OsString::from_wide(&units)
}

/// J4, `PR12-NONUTF8-PRIVATE-ROOT-LOSSY-IDENTITY`. A schema-4 run records its private half and
/// execution root as text. At the reviewed head a private root holding a byte UTF-8 never
/// produces was recorded lossily, and the resume then looked for another directory. The root
/// is now refused before any lock, and afterwards nothing of the run exists: no run directory
/// in the repository and nothing under the root. A filesystem that refuses such a name
/// (`EILSEQ`, APFS) cannot hold the root at all. There the run is refused earlier, where the
/// root is first read, and the test asserts that refusal and that nothing of the run exists,
/// under a label naming the assertions such a host cannot reach, as the `EILSEQ` cell of
/// `runner/container/resolve/tests.rs` does.
pub(super) fn run_a_schema_4_run_refuses_a_private_root_no_string_can_spell_before_any_state() {
    let (tree, repo) = temp_engine_repo("topology-unspellable-root");
    let private = tree.path().join(a_root_name_no_string_can_spell());
    // Where the name exists, the run reaches the UTF-8 guard, and its refusal and the empty root
    // are asserted. Where creating it fails with `EILSEQ`, no such root can exist: the run is
    // refused where the root is first read (`prelock::authorized_private_root`), before the
    // UTF-8 guard, and the root is asserted to be still absent. Any other outcome fails.
    let (label, needle, created) = match fs_create_dir(&private) {
        Ok(()) => ("not UTF-8", "is not valid UTF-8".to_owned(), true),
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => (
            "not UTF-8, refused by this host with EILSEQ: refused where the root is read, before \
             the UTF-8 guard, so the UTF-8 refusal and the empty-root check are not reached",
            format!("failed to read {}", private.display()),
            false,
        ),
        Err(error) => panic!("a private root UTF-8 cannot spell: {error}"),
    };
    let mut opts = topology_options(&repo);
    opts.private_root = Some(private.clone());
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let refused = run_with(&opts, &source).expect_err("an unspellable private root is refused");
    assert!(
        refused.to_string().contains(&needle),
        "{label}: the refusal says why: {refused}"
    );
    assert!(
        rundir::run_dir_names(&repo).is_empty(),
        "{label}: no run directory exists after the refusal"
    );
    if created {
        assert!(
            fs::read_dir(&private)
                .expect("the refused root is still readable")
                .next()
                .is_none(),
            "{label}: nothing was created under the refused root"
        );
    } else {
        assert!(
            fs::symlink_metadata(&private).is_err(),
            "{label}: the root this host refused was not created by the run"
        );
    }
}

/// J4's other side: a private root whose name holds U+FFFD is valid UTF-8, so it is not
/// refused, and the run records both paths that hang from it exactly. The resume finds the
/// run's private half through the recorded locator alone, and refuses only because the run
/// has finished. Each recorded path is spelled as the code that derives it spells it: the
/// private half from the root as `fs::canonicalize` resolves it (`prelock`), and the execution
/// root as the workspace manager spells the paths it derives, without Windows' verbatim prefix
/// (`fixture::canonical`). Native Windows CI run 41579577562 failed when this test compared the
/// execution root with the first spelling.
pub(super) fn run_a_private_root_named_with_the_replacement_character_is_recorded_exactly() {
    let (tree, repo) = temp_engine_repo("topology-replacement-root");
    let private = tree.path().join("private-\u{FFFD}");
    fs_create_dir(&private).expect("a private root whose name is valid UTF-8");
    let mut opts = topology_options(&repo);
    opts.private_root = Some(private.clone());
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&opts, &source).expect("the run completes");
    until_released(&repo, &report.run_id);
    let canonical = fs::canonicalize(&private).expect("the private root canonicalizes");
    let recorded = first_line_of_the_log(&repo, &report.run_id);
    assert_eq!(
        recorded["data"]["private_dir"].as_str(),
        canonical.join("runs").join(&report.run_id).to_str(),
        "the private half is recorded exactly"
    );
    // The root as the workspace manager spells it: `fs::canonicalize` above, through
    // `strip_verbatim` on Windows and unchanged elsewhere.
    let managed_root = crate::workspace_manager::fixture::canonical(&private);
    let execution_root = recorded["data"]["execution_root"]
        .as_str()
        .expect("the execution root is recorded");
    assert!(
        Path::new(execution_root).starts_with(managed_root.join("workspaces")),
        "the execution root is recorded exactly under the root: {execution_root}"
    );
    let mut resume = resume_options(&repo, &report.run_id);
    resume.private_root = None;
    let refused =
        resume_with(&resume, &source).expect_err("a finished run has nothing to continue");
    assert!(
        refused.to_string().contains("already finished"),
        "the recorded locator names the run's private half: {refused}"
    );
}

/// `engine::resume`, which the command line calls, refuses a schema-4 run whose
/// log records another folder than today's home gives, before anything asks how
/// far the run got. With that folder given as the private root, the answer is
/// about the run again.
pub(super) fn run_a_schema_4_run_recorded_outside_todays_home_is_not_resumed() {
    let (tree, repo) = temp_engine_repo("topology-other-home");
    let private = tree.path().join("private");
    fs_create_dir(&private).expect("a private root outside today's home");
    let mut opts = topology_options(&repo);
    opts.private_root = Some(private.clone());
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&opts, &source).expect("the run completes");
    until_released(&repo, &report.run_id);
    let recorded = fs::canonicalize(&private).expect("the private root canonicalizes");
    assert_eq!(
        private_dir_of(&repo, &report.run_id),
        recorded.join("runs").join(&report.run_id),
        "the premise: the log records the private half under that folder"
    );
    let home_root = crate::engine::topology::prelock::home_private_root()
        .expect("the premise: this process has a usable home");
    assert!(
        home_root != recorded
            && !fs::canonicalize(&home_root).is_ok_and(|resolved| resolved == recorded),
        "the premise: today's home gives another folder than the scratch one: {}",
        home_root.display()
    );

    // Removed as a witness: a resume that locks the run makes this file again.
    let lock = rundir::public_dir(&repo, &report.run_id).join("run.lock");
    fs_remove_file(&lock).expect("the lock file the finished run left");
    let stands = || {
        (
            snapshot_under(&repo, true, "the checkout"),
            private_snapshot(&private),
            every_ref(&repo),
        )
    };
    let before = stands();

    let mut again = resume_options(&repo, &report.run_id);
    again.private_root = None;
    for (name, refused) in [
        ("resume", resume(&again)),
        ("resume_with", public_resume_with(&again, &source)),
        (
            "resume_harness",
            public_resume_harness(&again, &Harness::new(&source)),
        ),
    ] {
        let refused = refused.expect_err("another folder is refused");
        let UpstrokeError::Refused { message } = &refused else {
            panic!("`engine::{name}` refused for another reason: {refused}");
        };
        assert!(
            message.contains(&recorded.display().to_string())
                && message
                    .contains("A resume goes on only in the folder today's home folder gives."),
            "`engine::{name}`: the refusal names the recorded folder and the rule: {message}"
        );
        assert!(
            !message.contains("already finished"),
            "`engine::{name}`: the folder is refused before the run is read: {message}"
        );
    }

    let after = stands();
    let mut moved = moved_entries(&before.0, &after.0);
    moved.extend(moved_entries(&before.1, &after.1));
    assert!(
        moved.is_empty(),
        "a resume got past the comparison: {moved:?}"
    );
    assert_eq!(after.2, before.2, "the refs moved");
    // Loading the invalid TOML first would report a configuration error.
    let settings = repo.join("upstroke.toml");
    fs_write(&settings, "this is not TOML\n").expect("settings nobody can use");
    let refused = resume(&again)
        .expect_err("another folder is refused")
        .to_string();
    assert!(
        refused.contains("A resume goes on only in the folder today's home folder gives."),
        "the settings were read first: {refused}"
    );
    fs_remove_file(&settings).expect("the settings, removed");

    again.private_root = Some(private);
    let refused = resume(&again).expect_err("a finished run has nothing to continue");
    assert!(
        refused.to_string().contains("already finished"),
        "a given root is the caller's own choice: {refused}"
    );
}

#[cfg(unix)]
const LINKED_PRIVATE_FOLDER_REPO: &str = "UPSTROKE_LINKED_PRIVATE_FOLDER_REPO";

/// A home folder whose `.upstroke` is a link to a folder elsewhere gives the
/// folder the log records, because a schema-4 run records its root with the
/// links resolved. The child asks `engine::resume` under that home.
#[cfg(unix)]
pub(super) fn run_a_schema_4_run_goes_on_under_a_home_whose_private_folder_is_a_link() {
    let (tree, repo) = temp_engine_repo("topology-linked-home");
    let elsewhere = tree.path().join("elsewhere");
    let private = elsewhere.join("upstroke");
    let home = tree.path().join("home");
    for folder in [&elsewhere, &private, &home] {
        fs_create_dir(folder).expect("a folder of the scratch tree");
    }
    fs_symlink(&private, home.join(".upstroke")).expect("a private folder that is a link");
    let mut opts = topology_options(&repo);
    opts.private_root = Some(private.clone());
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&opts, &source).expect("the run completes");
    until_released(&repo, &report.run_id);
    assert_eq!(
        private_dir_of(&repo, &report.run_id),
        fs::canonicalize(&private)
            .expect("the private root canonicalizes")
            .join("runs")
            .join(&report.run_id),
        "the premise: the log records the folder the link leads to"
    );

    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_profiles::linked_private_folder_child",
        &[
            ("HOME", home.as_os_str()),
            ("USERPROFILE", home.as_os_str()),
            (LINKED_PRIVATE_FOLDER_REPO, repo.as_os_str()),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the run goes on in the folder today's home links to: {ended}"
    );
}

#[cfg(unix)]
pub(super) fn run_linked_private_folder_child() {
    let Some(repo) =
        crate::util::test_ambient::env_var_os(LINKED_PRIVATE_FOLDER_REPO).map(PathBuf::from)
    else {
        return;
    };
    let home_root = crate::engine::topology::prelock::home_private_root()
        .expect("the premise: the parent set a home");
    assert!(
        fs::symlink_metadata(&home_root)
            .expect("the private folder of that home")
            .file_type()
            .is_symlink(),
        "the premise: {} is a link",
        home_root.display()
    );
    let runs = rundir::run_dir_names(&repo);
    let [run_id] = runs.as_slice() else {
        panic!("the premise: the repository holds the parent's run alone: {runs:?}");
    };
    let mut again = resume_options(&repo, run_id);
    again.private_root = None;
    let readings = crate::engine::topology::entry::initial_log_read_fault::arm_to_count(
        &rundir::public_dir(&repo, run_id).join(rundir::EVENT_LOG),
    );
    let refused = resume(&again).expect_err("a finished run has nothing to continue");
    assert!(
        refused.to_string().contains("already finished"),
        "the folder was accepted, so the answer is about the run: {refused}"
    );
    assert_eq!(
        readings.hits(),
        1,
        "the resume goes on from the reading it compared, and does not route the log again"
    );
}

/// The variables [`run_own_adapters_resume_child`] is told its repository and its run by.
#[cfg(unix)]
const OWN_ADAPTERS_REPO: &str = "UPSTROKE_OWN_ADAPTERS_REPO";
#[cfg(unix)]
const OWN_ADAPTERS_RUN: &str = "UPSTROKE_OWN_ADAPTERS_RUN";

/// A caller of the library that brings its own adapters goes on with a parked run through
/// `engine::resume_with`, given no private root, when today's home gives the folder the run
/// recorded. The child asks under that home.
#[cfg(unix)]
pub(super) fn run_a_callers_own_adapters_go_on_with_a_parked_run_under_todays_home() {
    let (tree, repo) = temp_engine_repo("topology-own-adapters");
    let home = tree.path().join("today");
    let private = home.join(".upstroke");
    for folder in [&home, &private] {
        fs_create_dir(folder).expect("a folder of the scratch tree");
    }
    let mut opts = topology_options(&repo);
    opts.private_root = Some(private);
    let stub = ObservedStub::new(1);
    let parked = run_with(&opts, &BorrowedObserved(&stub)).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let [asked] = parked.questions.as_slice() else {
        panic!("one question: {parked:#?}");
    };
    submit_answer(
        &repo,
        &asked.question.id.to_string(),
        crate::answer::Reply::Text("Go on.".to_owned()),
    )
    .expect("the answer is recorded");

    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_profiles::own_adapters_resume_child",
        &[
            ("HOME", home.as_os_str()),
            ("USERPROFILE", home.as_os_str()),
            (OWN_ADAPTERS_REPO, repo.as_os_str()),
            (OWN_ADAPTERS_RUN, std::ffi::OsStr::new(&parked.run_id)),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the run goes on with the caller's own adapters: {ended}"
    );
    let kinds = event_kinds(&repo, &parked.run_id);
    assert!(
        kinds.iter().any(|kind| kind == "run_resumed")
            && kinds.last().is_some_and(|kind| kind == "run_finished"),
        "the child went on with the parked run and finished it: {kinds:?}"
    );
}

#[cfg(unix)]
pub(super) fn run_own_adapters_resume_child() {
    let (Some(repo), Ok(run_id)) = (
        crate::util::test_ambient::env_var_os(OWN_ADAPTERS_REPO).map(PathBuf::from),
        crate::util::test_ambient::env_var(OWN_ADAPTERS_RUN),
    ) else {
        return;
    };
    let mut resume = resume_options(&repo, &run_id);
    resume.private_root = None;
    let stub = ObservedStub::new(0);
    let report = public_resume_with(&resume, &BorrowedObserved(&stub))
        .expect("the run goes on in the folder today's home gives");
    assert_eq!(report.outcome(), RunOutcome::Complete, "{report:#?}");
    assert!(
        !stub.workers().is_empty(),
        "the caller's adapter built the worker"
    );
}

/// The variable [`run_empty_home_resume_child`] is told its scratch tree by. The
/// checkout is the tree's `repo`.
#[cfg(unix)]
const EMPTY_HOME_TREE: &str = "UPSTROKE_EMPTY_HOME_TREE";

/// The refusal of `prelock::home_private_root`, word for word.
#[cfg(unix)]
const EMPTY_HOME_REFUSAL: &str = "HOME (on Windows USERPROFILE) holds no absolute path, so this \
                                  run has no private folder for its worktrees and logs. Set it \
                                  to your home folder and run the command again. No lock is \
                                  held, and nothing was created";

/// `engine::resume` with HOME and USERPROFILE both empty, asked in the root of a
/// checkout whose own `.upstroke` holds a settings file that is not valid TOML.
/// An empty value that counted would name that folder as the operator's.
#[cfg(unix)]
pub(super) fn run_a_schema_4_resume_with_an_empty_home_does_not_read_the_checkouts_own_settings() {
    let (tree, repo) = temp_engine_repo("topology-empty-home");
    let private = tree.path().join("private");
    fs_create_dir(&private).expect("the private root the run is given");
    let mut opts = topology_options(&repo);
    opts.private_root = Some(private);
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let report = run_with(&opts, &source).expect("the run completes");
    until_released(&repo, &report.run_id);
    fs_write(
        repo.join(".upstroke").join(crate::config::MACHINE_SETTINGS),
        "this is not TOML\n",
    )
    .expect("a settings file in the checkout's own `.upstroke`");

    let empty = std::ffi::OsStr::new("");
    let ended = crate::agent::proc::test_support::run_test_isolated(
        "engine::tests::topology_profiles::empty_home_resume_child",
        &[
            ("HOME", empty),
            ("USERPROFILE", empty),
            (EMPTY_HOME_TREE, tree.path().as_os_str()),
        ],
        Duration::from_secs(300),
    );
    assert!(
        ended.status.is_some_and(|status| status.success()) && ended.stdout.contains("1 passed"),
        "the resume is refused for want of a home folder and changes nothing: {ended}"
    );
}

#[cfg(unix)]
pub(super) fn run_empty_home_resume_child() {
    let Some(tree) = crate::util::test_ambient::env_var_os(EMPTY_HOME_TREE).map(PathBuf::from)
    else {
        return;
    };
    for name in ["HOME", "USERPROFILE"] {
        assert_eq!(
            crate::util::test_ambient::env_var_os(name),
            Some(std::ffi::OsString::new()),
            "the premise: {name} is set to the empty text"
        );
    }
    let repo = tree.join("repo");
    std::env::set_current_dir(&repo).expect("the checkout is the working folder");
    assert!(
        Path::new(".upstroke")
            .join(crate::config::MACHINE_SETTINGS)
            .is_file(),
        "the premise: a settings file stands where an empty HOME would lead"
    );
    let runs = rundir::run_dir_names(&repo);
    let [run_id] = runs.as_slice() else {
        panic!("the premise: the repository holds the parent's run alone: {runs:?}");
    };
    let mut again = resume_options(&repo, run_id);
    again.private_root = None;
    // As the command line leaves it, so that the operator's own folder would be looked in.
    again.pools_path = None;

    let before = every_path_under(&tree);
    let refused = resume(&again).expect_err("a resume without a home folder is refused");
    let after = every_path_under(&tree);
    let UpstrokeError::Refused { message } = &refused else {
        panic!("refused for another reason: {refused}");
    };
    assert_eq!(
        message, EMPTY_HOME_REFUSAL,
        "the refusal says why and what to do"
    );
    assert_eq!(
        after, before,
        "the refused resume made or removed something under the scratch tree"
    );
}

#[cfg(unix)]
const UNSPELLABLE_HOME_REPO: &str = "UPSTROKE_UNSPELLABLE_HOME_REPO";

#[cfg(unix)]
#[derive(Debug, Default, PartialEq, Eq)]
struct TreeSnapshot {
    entries: Vec<PathBuf>,
    unread: Vec<PathBuf>,
}

#[cfg(unix)]
fn every_path_under(root: &Path) -> TreeSnapshot {
    let not_found = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
    let relative = |path: &Path| {
        path.strip_prefix(root)
            .expect("an entry under the root")
            .to_path_buf()
    };
    let mut snapshot = TreeSnapshot::default();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let listed = match fs::read_dir(&directory) {
            Ok(listed) => listed,
            Err(error) if not_found(&error) => {
                snapshot.unread.push(relative(&directory));
                continue;
            }
            Err(error) => panic!("list {}: {error}", directory.display()),
        };
        for entry in listed {
            let entry = entry
                .unwrap_or_else(|error| panic!("an entry of {}: {error}", directory.display()));
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) => {
                    if kind.is_dir() {
                        pending.push(path.clone());
                    }
                    snapshot.entries.push(relative(&path));
                }
                Err(error) if not_found(&error) => snapshot.unread.push(relative(&path)),
                Err(error) => panic!("the type of {}: {error}", path.display()),
            }
        }
    }
    snapshot.entries.sort();
    snapshot.unread.sort();
    snapshot
}

#[cfg(unix)]
pub(super) fn run_the_tree_snapshot_lists_by_the_platforms_own_names_and_types_and_notes_what_it_cannot_read()
 {
    let tree = temp_engine_scratch("tree-snapshot");
    let directory = tree.path().join("d");
    fs_create_dir(&directory).expect("a directory");
    fs_write(directory.join("f"), "a file\n").expect("a file");
    fs_symlink(tree.path().join("absent"), tree.path().join("dangling"))
        .expect("a link to nothing");
    fs_symlink(&directory, tree.path().join("linked")).expect("a link to the directory");
    assert_eq!(
        every_path_under(tree.path()),
        TreeSnapshot {
            entries: ["d", "d/f", "dangling", "linked"]
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            unread: Vec::new(),
        },
        "every entry by its listed name, links not followed"
    );
    assert_eq!(
        every_path_under(&tree.path().join("absent")),
        TreeSnapshot {
            entries: Vec::new(),
            unread: vec![PathBuf::new()],
        },
        "a root that cannot be read is noted, not a panic"
    );
}

#[cfg(unix)]
pub(super) fn run_a_schema_4_run_refuses_an_unspellable_default_private_root_before_it_creates_anything()
 {
    for home_exists in [true, false] {
        let (tree, repo) = temp_engine_repo(&format!(
            "topology-unspellable-home-{}",
            u8::from(home_exists)
        ));
        let home = tree.path().join(a_root_name_no_string_can_spell());
        if home_exists {
            match fs_create_dir(&home) {
                Ok(()) => {}
                Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => continue,
                Err(error) => panic!("a home directory UTF-8 cannot spell: {error}"),
            }
        }
        let snapshot = || (every_path_under(tree.path()), every_path_under(&home));
        let before = snapshot();
        let ended = crate::agent::proc::test_support::run_test_isolated(
            "engine::tests::topology_profiles::unspellable_default_root_child",
            &[
                ("HOME", home.as_os_str()),
                ("USERPROFILE", home.as_os_str()),
                (UNSPELLABLE_HOME_REPO, repo.as_os_str()),
            ],
            Duration::from_secs(300),
        );
        let after = snapshot();
        assert_eq!(
            (&after.0.entries, &after.1.entries),
            (&before.0.entries, &before.1.entries),
            "home exists: {home_exists}: the refusal created nothing, the recorded-objects \
             include included. Listed and not read, under the tree and the home: before {:?}, \
             after {:?}: {ended}",
            (&before.0.unread, &before.1.unread),
            (&after.0.unread, &after.1.unread)
        );
        assert!(
            ended.status.is_some_and(|status| status.success())
                && ended.stdout.contains("1 passed"),
            "home exists: {home_exists}: the run is refused for its default root: {ended}"
        );
        assert!(
            fs::symlink_metadata(home.join(".upstroke")).is_err(),
            "home exists: {home_exists}: no default root under the home"
        );
    }
}

#[cfg(unix)]
pub(super) fn run_unspellable_default_root_child() {
    let Some(repo) =
        crate::util::test_ambient::env_var_os(UNSPELLABLE_HOME_REPO).map(PathBuf::from)
    else {
        return;
    };
    let mut opts = options(&repo);
    opts.legacy_writer = false;
    opts.private_root = None;
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let refused = run_with(&opts, &source).expect_err("an unspellable default root is refused");
    let said = refused.to_string();
    assert!(
        said.contains("the default private root") && said.contains("is not valid UTF-8"),
        "{said}"
    );
    assert!(said.contains("Nothing was locked or created"), "{said}");
    assert!(
        rundir::run_dir_names(&repo).is_empty(),
        "no run directory exists after the refusal"
    );
}

#[cfg(unix)]
pub(super) fn run_the_default_root_check_judges_the_path_the_root_will_resolve_to() {
    use std::os::unix::ffi::OsStrExt as _;

    let check = crate::engine::topology::prelock::refuse_unspellable_default_root;
    let tree = temp_engine_scratch("default-root-spelling");
    let home = tree.path().join("home");
    fs_create_dir(&home).expect("a home text spells");
    check(&home.join(".upstroke")).expect("a missing root under a home text spells");
    check(&home).expect("an existing root text spells");

    let unspellable = tree.path().join(std::ffi::OsStr::from_bytes(b"home-\xff"));
    let refused = check(&unspellable.join(".upstroke"))
        .expect_err("a missing root under a missing home no string spells");
    assert!(
        refused.to_string().contains("is not valid UTF-8")
            && refused
                .to_string()
                .contains("Nothing was locked or created"),
        "{refused}"
    );
    let linked = match fs_symlink(&home, &unspellable) {
        Ok(()) => {
            check(&unspellable.join(".upstroke"))
                .expect("a link no string spells that resolves to a home text spells");
            true
        }
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => false,
        Err(error) => panic!("a link whose name no string spells: {error}"),
    };
    let mut expected = vec![PathBuf::from("home")];
    if linked {
        expected.push(PathBuf::from(std::ffi::OsStr::from_bytes(b"home-\xff")));
    }
    expected.sort();
    assert_eq!(
        every_path_under(tree.path()),
        TreeSnapshot {
            entries: expected,
            unread: Vec::new(),
        },
        "the checks created nothing"
    );
}

/// Parks a run, and answers the options of its resume with an amendment as the offer left them.
fn parked_and_amended(
    tree: &Path,
    repo: &Path,
    source: &BorrowedObserved<'_>,
) -> (RunReport, ResumeOptions) {
    let parked = run_with(&topology_options(repo), source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(repo, &parked.run_id);
    let edit = tree.join("edit.md");
    fs_write(
        &edit,
        "## Implement the widget\n<!-- upstroke: id=t1 depends= -->\nMake it of oak.\n",
    )
    .expect("the edit file");
    let mut amended = resume_options(repo, &parked.run_id);
    let applied = crate::amend::offer(repo, &parked.run_id, &edit)
        .expect("the offer composes")
        .apply_to("The widget is made of oak.".to_owned(), &mut amended);
    assert!(matches!(applied, Ok(true)), "{applied:?}");
    (parked, amended)
}

/// Since the offer read it, the log was moved out of the checkout and a link to it put in its
/// place.
#[cfg(unix)]
pub(super) fn run_an_amended_resume_refuses_a_link_replacing_its_log() {
    let (tree, repo) = temp_engine_repo("topology-amend-linked-log");
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let (parked, amended) = parked_and_amended(tree.path(), &repo, &source);
    let log = rundir::public_dir(&repo, &parked.run_id).join(rundir::EVENT_LOG);
    let before = fs::read(&log).expect("the parked run's log");
    let archive = tree.path().join("archive.jsonl");
    fs_rename(&log, &archive).expect("the log, moved out of the checkout");
    fs_symlink(&archive, &log).expect("a link in its place");

    let answer = public_resume_harness(&amended, &Harness::new(&source));

    assert!(
        fs::read(&archive).expect("the archive") == before,
        "the amended resume wrote through the link: {answer:?}"
    );
    assert_eq!(fs::read_link(&log).expect("the link still stands"), archive);
    let refusal = answer.expect_err("a link stands in the log's place");
    assert_eq!(
        refusal.to_string(),
        format!(
            "{} is not a regular file, so it cannot be used as an event log",
            log.display()
        )
    );
}

/// The folder of the amended run is gone since the offer read it, and its id is the beginning of
/// another run's.
pub(super) fn run_an_amended_resume_never_goes_on_with_another_run() {
    let (tree, repo) = temp_engine_repo("topology-amend-gone");
    let stub = ObservedStub::new(1);
    let source = BorrowedObserved(&stub);
    let (other, mut amended) = parked_and_amended(tree.path(), &repo, &source);
    let looked_up = amended.with_full_id().expect("nothing is looked up");
    assert!(
        std::ptr::eq(looked_up.as_ref().unwrap_or(&amended), &amended),
        "the amended resume borrows its unchanged options"
    );

    // As an offer on a run that is gone by now left the options.
    let gone = other
        .run_id
        .get(..other.run_id.len() - 1)
        .expect("a run id is ASCII");
    amended.run_id = gone.to_owned();
    amended
        .composed_from
        .as_mut()
        .expect("the offer hands on its run's record")
        .run_id = gone.to_owned();
    assert_eq!(
        rundir::resolve_run_id(&repo, gone).expect("the premise: one run begins like this"),
        other.run_id,
        "the premise: a lookup leads to the other run"
    );
    let log = |run_id: &str| rundir::public_dir(&repo, run_id).join(rundir::EVENT_LOG);
    let before = fs::read(log(&other.run_id)).expect("the other run's log");

    let answer = public_resume_harness(&amended, &Harness::new(&source));

    assert!(
        fs::read(log(&other.run_id)).expect("the other run's log") == before,
        "the amended resume of `{gone}` wrote in the log of `{}`",
        other.run_id
    );
    match answer {
        Err(UpstrokeError::Io { path, .. }) => assert_eq!(path, log(gone)),
        answer => panic!("the missing log of `{gone}` was not named: {answer:?}"),
    }
}
