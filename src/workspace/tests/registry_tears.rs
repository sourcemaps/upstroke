#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(target_os = "linux")]
use super::test_fixture::{Served, release_commondir_readers, serving_commondir};
use super::*;
use std::ffi::OsStr;
use std::time::Duration;

#[cfg(target_os = "linux")]
struct SnapshotRepo {
    _tree: crate::rundir::scratch_tree::ScratchTree,
    repo: PathBuf,
    ws: Workspace,
    parent: String,
    tree_oid: String,
    store: PathBuf,
}

#[cfg(target_os = "linux")]
impl SnapshotRepo {
    fn new(tag: &str) -> Self {
        let (tree, repo) = temp_repo(tag);
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let tree_oid = ws.staged_tree_oid().expect("tree");
        let store = tree.path().join("store");
        Self {
            _tree: tree,
            repo,
            ws,
            parent,
            tree_oid,
            store,
        }
    }

    fn snapshot(&self) -> Result<GateWorkspace, UpstrokeError> {
        self.ws
            .gate_snapshot_for_candidate_in_store(&self.parent, &self.tree_oid, &self.store)
    }

    fn registered(&self, path: &Path) -> bool {
        run_git(&self.repo, &["worktree", "list", "--porcelain", "-z"])
            .split(|byte| *byte == 0)
            .filter_map(|field| field.strip_prefix(b"worktree "))
            .any(|field| git_path_field_matches(field, path))
    }

    fn commondir_as_git_names_it(id: &std::ffi::OsStr) -> PathBuf {
        Path::new(".git")
            .join("worktrees")
            .join(id)
            .join("commondir")
    }

    fn plant_another_registration(&self, id: &str) -> PathBuf {
        let entry = self.repo.join(".git").join("worktrees").join(id);
        test_fixture::create_dir_all(&entry).expect("another checkout's registration");
        let checkout = self.repo.with_file_name(id).join(".git");
        test_fixture::write_file(
            entry.join("gitdir"),
            [checkout.as_os_str().as_encoded_bytes(), b"\n"].concat(),
        )
        .expect("its gitdir");
        test_fixture::write_file(
            entry.join("HEAD"),
            run_git(&self.repo, &["rev-parse", "HEAD"]),
        )
        .expect("its HEAD");
        entry
    }
}

#[cfg(target_os = "linux")]
const WEDGED_TEAR_FIXTURE: Duration = Duration::from_secs(30);

#[cfg(target_os = "linux")]
const PRODUCTION_REGISTRY_DEADLINE: Duration = Duration::from_secs(10);

#[cfg(target_os = "linux")]
fn refusal_attempts(message: &str) -> usize {
    let (before, _) = message
        .split_once(" attempt(s)")
        .expect("a registry refusal names its attempts");
    before
        .rsplit(' ')
        .next()
        .and_then(|count| count.parse().ok())
        .expect("the attempt count before ` attempt(s)`")
}

#[cfg(target_os = "linux")]
#[test]
fn a_snapshot_add_is_attempted_again_past_another_registrations_empty_commondir() {
    let fixture = SnapshotRepo::new("w924-add-past-a-tear");
    let entry = fixture.plant_another_registration("w924-other");
    let (added, served) =
        serving_commondir(&entry, &[Served::Torn], &|_| {}, || fixture.snapshot());
    assert_eq!(
        served,
        [Served::Torn],
        "the add's first attempt read the other registration's commondir empty"
    );
    let snapshot =
        added.unwrap_or_else(|error| panic!("the add met the tear and stopped: {error}"));
    let path = snapshot.path.clone();
    assert!(fixture.registered(&path), "the snapshot is registered");
    drop(snapshot);
    assert!(!fixture.registered(&path), "and its cleanup removed it");
}

#[cfg(target_os = "linux")]
#[test]
fn a_snapshots_removal_and_its_list_are_attempted_again_past_another_registrations_empty_commondir()
{
    let fixture = SnapshotRepo::new("w924-cleanup-past-a-tear");
    let _deadline = crate::workspace_manager::RegistryDeadline::hold(
        &common_git_dir_of(&fixture.repo),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let snapshot = fixture.snapshot().expect("a snapshot");
    let (path, hooks, intent) = (
        snapshot.path.clone(),
        snapshot.hooks_path.clone(),
        snapshot.intent_path.clone(),
    );
    let entry = fixture.plant_another_registration("w924-other");
    let ((), served) = serving_commondir(
        &entry,
        &[Served::Torn, Served::Whole, Served::Whole, Served::Torn],
        &|_| {},
        || drop(snapshot),
    );
    assert_eq!(
        served,
        [Served::Torn, Served::Whole, Served::Whole, Served::Torn],
        "the first attempt's removal read the other registration's commondir empty and its \
         list read it whole; the next attempt's removal read it whole, and its list, after \
         that removal had passed, read it empty"
    );
    assert!(
        !fixture.registered(&path),
        "the removal was attempted again past the tear"
    );
    assert!(
        !path.exists() && !hooks.exists() && !intent.exists(),
        "and so was the list, so the cleanup ran to its end"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn an_empty_commondir_of_the_snapshots_own_registration_is_attempted_again_until_the_deadline_and_refused()
 {
    let fixture = SnapshotRepo::new("w924-own-tear");
    let snapshot = fixture.snapshot().expect("a snapshot");
    let own = fixture
        .repo
        .join(".git")
        .join("worktrees")
        .join(snapshot.path.file_name().expect("a snapshot's name"));
    let commondir = own.join("commondir");
    let whole = fs::read(&commondir).expect("its own commondir");
    test_fixture::write_file(&commondir, "").expect("its own commondir, emptied");
    let common = common_git_dir_of(&fixture.repo);
    let before = crate::workspace_manager::contended_attempts(&common);
    let started = crate::util::test_ambient::instant_now();
    let cleaned = cleanup_gate_workspace(
        &snapshot.source_root,
        &snapshot.path,
        &snapshot.hooks_path,
        &snapshot.intent_path,
    );
    let elapsed = started.elapsed();
    test_fixture::write_file(&commondir, whole).expect("its own commondir, restored");
    let message = registry_refusal(cleaned, "a cleanup over its own empty commondir");
    let named = format!(
        "the last failed with: git error: verifying gate-worktree reclamation failed: fatal: \
         failed to read {}: Success",
        SnapshotRepo::commondir_as_git_names_it(
            snapshot.path.file_name().expect("a snapshot's name")
        )
        .display()
    );
    assert!(
        message.ends_with(&named),
        "the refusal names its own registration's empty read as the last failure: {message}"
    );
    assert!(
        message.contains("kept this access from completing until its deadline (500ms)"),
        "its own registration is attempted again like any other, until the access's \
         nominal deadline: {message}"
    );
    let attempts = refusal_attempts(&message);
    assert!(attempts >= 2, "it was attempted again: {message}");
    assert_eq!(
        crate::workspace_manager::contended_attempts(&common) - before,
        attempts,
        "every failed attempt was answered `Attempt`: {message}"
    );
    assert!(
        elapsed >= Duration::from_millis(500),
        "it was waited on until the nominal deadline: {elapsed:?}"
    );
    let path = snapshot.path.clone();
    drop(snapshot);
    assert!(!fixture.registered(&path), "restored, it is reclaimed");
}

#[cfg(target_os = "linux")]
#[test]
fn another_registrations_commondir_git_cannot_read_is_attempted_again_until_the_deadline_and_refused()
 {
    let fixture = SnapshotRepo::new("w924-unreadable");
    let entry = fixture.plant_another_registration("w924-other");
    test_fixture::create_dir(entry.join("commondir")).expect("a commondir Git cannot read");
    let common = common_git_dir_of(&fixture.repo);
    let before = crate::workspace_manager::contended_attempts(&common);
    let started = crate::util::test_ambient::instant_now();
    let added = fixture.snapshot().map(drop);
    let elapsed = started.elapsed();
    let message = registry_refusal(added, "an add over an unreadable commondir");
    let named = format!(
        "the last failed with: git error: git worktree add failed: fatal: failed to read {}: \
         Is a directory",
        SnapshotRepo::commondir_as_git_names_it(std::ffi::OsStr::new("w924-other")).display()
    );
    assert!(
        message.ends_with(&named),
        "the refusal names the add's own Git error as the last failure: {message}"
    );
    assert!(
        message.contains("kept this access from completing until its deadline (500ms)"),
        "a failure that is not an empty read is attempted again too, until the access's \
         nominal deadline: {message}"
    );
    let attempts = refusal_attempts(&message);
    assert!(attempts >= 2, "it was attempted again: {message}");
    assert!(
        crate::workspace_manager::contended_attempts(&common) - before >= attempts,
        "every failed attempt of the add was answered `Attempt`: {message}"
    );
    assert!(
        elapsed >= Duration::from_millis(500),
        "it was waited on until the nominal deadline: {elapsed:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn another_registrations_empty_commondir_that_outlasts_the_deadline_refuses_naming_the_adds_error()
{
    let fixture = SnapshotRepo::new("w924-outlasting-tear");
    let entry = fixture.plant_another_registration("w924-other");
    let commondir = entry.join("commondir");
    test_fixture::write_file(&commondir, "").expect("an empty commondir nobody writes");
    let commit = fixture
        .ws
        .git(&[
            "commit-tree",
            &fixture.tree_oid,
            "-p",
            &fixture.parent,
            "-m",
            "w924",
        ])
        .expect("a commit to add");
    let destination = fixture.store.join("w924-destination");
    let hooks = fixture.store.join("w924-hooks");
    test_fixture::create_dir_all(&destination).expect("an empty destination");
    test_fixture::create_dir_all(&hooks).expect("an empty hooks directory");
    let common = common_git_dir_of(&fixture.repo);
    let before = crate::workspace_manager::contended_attempts(&common);
    let (sender, receiver) = std::sync::mpsc::channel();
    let ended = std::thread::scope(|scope| {
        scope.spawn(|| {
            let started = crate::util::test_ambient::instant_now();
            let added = fixture
                .ws
                .add_gate_worktree(&destination, &hooks, commit.trim());
            let _ = sender.send((added, started.elapsed()));
        });
        let ended = receiver.recv_timeout(WEDGED_TEAR_FIXTURE);
        if ended.is_err() {
            test_fixture::write_file(&commondir, "../..\n")
                .expect("the tear ended, so the add can stop");
        }
        ended
    });
    let (added, elapsed) = ended.unwrap_or_else(|_| {
        panic!("the add was still attempting {WEDGED_TEAR_FIXTURE:?} after it began")
    });
    let message = registry_refusal(added, "an add over a tear nobody ends");
    let named = format!(
        "the last failed with: git error: git worktree add failed: fatal: failed to read {}: \
         Success",
        SnapshotRepo::commondir_as_git_names_it(std::ffi::OsStr::new("w924-other")).display()
    );
    assert!(
        message.ends_with(&named),
        "the refusal names the add's own Git error as the last failure: {message}"
    );
    assert!(
        message.contains("kept this access from completing until its deadline (500ms)"),
        "the refusal is the access's, past its nominal deadline: {message}"
    );
    let attempts = refusal_attempts(&message);
    assert!(attempts >= 2, "it was attempted again: {message}");
    assert_eq!(
        crate::workspace_manager::contended_attempts(&common) - before,
        attempts,
        "every failed attempt was answered `Attempt`, the last included: {message}"
    );
    assert!(
        elapsed >= Duration::from_millis(500),
        "it was attempted again until its nominal deadline: {elapsed:?}"
    );
    assert!(
        fs::read_dir(&destination).is_ok_and(|mut entries| entries.next().is_none()),
        "and the destination is an empty directory, never taken"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_destination_no_longer_empty_refuses_at_once_naming_the_adds_first_error() {
    let fixture = SnapshotRepo::new("w924-touched-destination");
    let entry = fixture.plant_another_registration("w924-other");
    let worktrees = fixture.store.join("worktrees");
    let touch = |_: usize| {
        for destination in fs::read_dir(&worktrees).expect("the store's worktrees") {
            let destination = destination.expect("a destination").path();
            test_fixture::write_file(destination.join("w924-planted"), "not the add's\n")
                .expect("a file in the add's destination");
        }
    };
    let common = common_git_dir_of(&fixture.repo);
    let before = crate::workspace_manager::contended_attempts(&common);
    let (added, served) = serving_commondir(&entry, &[Served::Torn], &touch, || {
        fixture.snapshot().map(drop)
    });
    assert_eq!(served, [Served::Torn], "the add read the tear once");
    let message = registry_refusal(added, "an add whose destination was touched");
    let named = format!(
        "the last attempt failed with: git error: git worktree add failed: fatal: failed to \
         read {}: Success",
        SnapshotRepo::commondir_as_git_names_it(std::ffi::OsStr::new("w924-other")).display()
    );
    assert!(
        message.ends_with(&named),
        "the add's first failure, named as it was: {message}"
    );
    assert!(
        message.contains("stopped after 1 attempt(s)") && message.contains("is not empty"),
        "a destination Git may have taken refuses at once, at the add's veto: {message}"
    );
    assert_eq!(
        crate::workspace_manager::contended_attempts(&common),
        before,
        "with no further attempt: {message}"
    );
}

#[cfg(target_os = "linux")]
fn serving_commondir_under_containment(
    fixture: &SnapshotRepo,
    entry: &Path,
    script: &[Served],
    on_serve: &(dyn Fn(usize) + Sync),
) -> (
    std::thread::Result<Vec<Served>>,
    Option<Result<(), String>>,
    bool,
) {
    let (ended, wait) = std::sync::mpsc::channel();
    let mut added = None;
    std::thread::scope(|scope| {
        let containment = scope.spawn(move || {
            let wedged = wait.recv_timeout(WEDGED_TEAR_FIXTURE)
                == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
            if wedged {
                let commondir = entry.join("commondir");
                release_commondir_readers(&commondir, &entry.join("commondir.whole"));
            }
            wedged
        });
        let served = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            serving_commondir(entry, script, on_serve, || {
                added = Some(
                    fixture
                        .snapshot()
                        .map(drop)
                        .map_err(|error| error.to_string()),
                );
            })
            .1
        }));
        let _ = ended.send(());
        let contained = containment
            .join()
            .unwrap_or_else(|panicked| std::panic::resume_unwind(panicked));
        (served, added, contained)
    })
}

#[cfg(target_os = "linux")]
#[test]
fn a_commondir_server_that_panics_releases_its_reader_and_its_panic_reaches_the_caller() {
    let fixture = SnapshotRepo::new("w924-server-panics");
    let entry = fixture.plant_another_registration("w924-other");
    let (served, added, contained) =
        serving_commondir_under_containment(&fixture, &entry, &[Served::Torn], &|_| {
            panic!("w924: the commondir's server failed")
        });
    assert!(
        !contained,
        "the server's unwinding left the add's next Git waiting on its FIFO, until the \
         witness's containment released it"
    );
    let panicked = match served {
        Ok(served) => panic!("a server that panicked returned {served:?}"),
        Err(panicked) => panicked,
    };
    assert_eq!(
        panicked.downcast_ref::<&str>(),
        Some(&"w924: the commondir's server failed"),
        "the server's own panic reached the caller"
    );
    assert_eq!(
        added,
        Some(Ok(())),
        "the add read the tear, and then the whole commondir the release put in place"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_commondir_server_that_fails_releases_its_reader_and_its_error_reaches_the_caller() {
    let fixture = SnapshotRepo::new("w924-server-fails");
    let entry = fixture.plant_another_registration("w924-other");
    let (served, added, contained) = serving_commondir_under_containment(
        &fixture,
        &entry,
        &[Served::Torn, Served::Whole],
        &|_| {
            test_fixture::write_file(entry.join("commondir.next"), "")
                .expect("a file where the next FIFO would go");
        },
    );
    assert!(
        !contained,
        "the server's failure left the add's next Git waiting on its FIFO, until the \
         witness's containment released it"
    );
    let panicked = match served {
        Ok(served) => panic!("a server that failed returned {served:?}"),
        Err(panicked) => panicked,
    };
    let message = panicked
        .downcast_ref::<String>()
        .map(String::as_str)
        .unwrap_or_default();
    assert!(
        message.starts_with("the commondir's server: ") && message.contains("mkfifo"),
        "the server's own error reached the caller: {message:?}"
    );
    assert_eq!(
        added,
        Some(Ok(())),
        "the add read the tear, and then the whole commondir the release put in place"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_commondir_server_that_serves_its_script_ends_without_the_containment() {
    let fixture = SnapshotRepo::new("w924-server-serves");
    let entry = fixture.plant_another_registration("w924-other");
    let (served, added, contained) =
        serving_commondir_under_containment(&fixture, &entry, &[Served::Torn], &|_| {});
    assert!(
        !contained,
        "a server that serves its script needs no release"
    );
    assert_eq!(served.ok(), Some(vec![Served::Torn]), "it served the tear");
    assert_eq!(added, Some(Ok(())), "and the add went on past it");
}

fn common_git_dir_of(repo: &Path) -> PathBuf {
    let common = String::from_utf8(run_git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ))
    .expect("a common git dir this test names is UTF-8");
    fs::canonicalize(common.trim()).expect("the canonical common git dir")
}

fn as_git_writes_it(path: &Path) -> Vec<u8> {
    GitdirRule::native().spelling(path.as_os_str().as_encoded_bytes())
}

fn plant_a_torn_registration(repo: &Path, name: &str) -> PathBuf {
    let admin = common_git_dir_of(repo).join("worktrees").join(name);
    test_fixture::create_dir_all(&admin).expect("the foreign registration's directory");
    let checkout = repo.with_file_name(format!("{name}-checkout")).join(".git");
    let mut gitdir = as_git_writes_it(&checkout);
    gitdir.push(b'\n');
    test_fixture::write_file(admin.join("gitdir"), gitdir).expect("its gitdir");
    test_fixture::write_file(admin.join("commondir"), b"")
        .expect("its commondir, opened and not yet written");
    admin
}

fn finish_the_registration(admin: &Path, head: &str) {
    test_fixture::write_file(admin.join("HEAD"), format!("{head}\n"))
        .expect("the writer writes HEAD");
    test_fixture::write_file(admin.join("commondir"), "../..\n").expect("and then commondir");
}

struct OnceContended<T> {
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    writer: std::thread::JoinHandle<Option<(usize, T)>>,
}

impl<T: Send + 'static> OnceContended<T> {
    fn spawn(common: PathBuf, finish: impl FnOnce() -> T + Send + 'static) -> Self {
        let before = crate::workspace_manager::contended_attempts(&common);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = std::sync::Arc::clone(&done);
        let writer = std::thread::spawn(move || {
            let watchdog = crate::util::test_ambient::instant_now() + Duration::from_secs(60);
            while crate::util::test_ambient::instant_now() < watchdog
                && !stop.load(std::sync::atomic::Ordering::SeqCst)
            {
                let now = crate::workspace_manager::contended_attempts(&common);
                if now > before {
                    return Some((now - before, finish()));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            None
        });
        Self { done, writer }
    }

    fn join(self) -> Option<(usize, T)> {
        self.done.store(true, std::sync::atomic::Ordering::SeqCst);
        self.writer.join().expect("the writer thread")
    }
}

fn snapshot_store(tree: &crate::rundir::scratch_tree::ScratchTree) -> PathBuf {
    let store = tree.path().join("gate-store");
    test_fixture::create_dir(&store).expect("a private snapshot store");
    store
}

fn entries_of(directory: &Path) -> Vec<PathBuf> {
    match fs::read_dir(directory) {
        Ok(entries) => entries
            .map(|entry| entry.expect("a store entry").path())
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("listing {}: {error}", directory.display()),
    }
}

fn registry_refusal<T>(result: Result<T, UpstrokeError>, what: &str) -> String {
    match result {
        Err(UpstrokeError::RegistryRefused { message }) => message,
        Err(other) => panic!("{what}: a registry refusal, never {other:?}"),
        Ok(_) => panic!("{what}: a registry refusal, not success"),
    }
}

#[test]
fn a_snapshot_add_beside_a_tear_its_writer_finishes_is_attempted_past() {
    let (tree, repo) = temp_repo("legacy-add-tear");
    let ws = Workspace::open(&repo).expect("open");
    let parent = ws.head_sha_full().expect("parent");
    let candidate = ws.staged_tree_oid().expect("tree");
    let store = snapshot_store(&tree);
    let admin = plant_a_torn_registration(&repo, "foreign-add");
    let destinations = store.join("worktrees");
    let writer = OnceContended::spawn(common_git_dir_of(&repo), {
        let (admin, head) = (admin.clone(), parent.clone());
        move || {
            let seen: Vec<(String, bool)> = entries_of(&destinations)
                .into_iter()
                .map(|path| {
                    let empty =
                        fs::read_dir(&path).is_ok_and(|mut entries| entries.next().is_none());
                    (path.to_string_lossy().into_owned(), empty)
                })
                .collect();
            finish_the_registration(&admin, &head);
            seen
        }
    });
    let result = ws.gate_snapshot_for_candidate_in_store(&parent, &candidate, &store);
    let finished = writer.join();
    let snapshot = result.expect("the add is attempted past a tear its writer finished");
    assert!(
        snapshot.workspace().root().join("README.md").is_file(),
        "the snapshot holds the candidate"
    );
    let (contended, seen) = finished.expect("the add failed on the tear at least once");
    assert!(contended >= 1, "{contended}");
    assert_eq!(seen.len(), 1, "one snapshot destination: {seen:?}");
    assert!(
        seen.iter().all(|(_, empty)| *empty),
        "after the failed attempt the destination is still the empty directory the \
         snapshot made: {seen:?}"
    );
}

#[test]
fn a_snapshot_add_beside_a_tear_that_stays_refuses_as_the_registrys_and_leaves_its_intent() {
    let (tree, repo) = temp_repo("legacy-add-static");
    let ws = Workspace::open(&repo).expect("open");
    let parent = ws.head_sha_full().expect("parent");
    let candidate = ws.staged_tree_oid().expect("tree");
    let store = snapshot_store(&tree);
    let admin = plant_a_torn_registration(&repo, "foreign-static");
    let common = common_git_dir_of(&repo);
    let before = crate::workspace_manager::contended_attempts(&common);
    let message = registry_refusal(
        ws.gate_snapshot_for_candidate_in_store(&parent, &candidate, &store),
        "an add beside a tear that stays",
    );
    assert!(
        crate::workspace_manager::contended_attempts(&common) > before,
        "the add was attempted again"
    );
    assert!(
        message.contains(&common.join("worktrees").display().to_string())
            && message.contains("deadline"),
        "the refusal names the store and its deadline: {message}"
    );
    assert_eq!(
        entries_of(&store.join("intents")).len(),
        1,
        "the snapshot's intent stays for the reclaim"
    );
    test_fixture::remove_dir_all(&admin).expect("the operator removes the torn registration");
    assert_eq!(
        ws.reclaim_gate_workspaces(&store)
            .expect("the reclaim takes the refused snapshot once the store is whole"),
        1
    );
    assert!(entries_of(&store.join("intents")).is_empty());
}

fn run_git_with_input(repo: &Path, args: &[&str], input: &[u8]) -> String {
    let stdout = Workspace::open(repo)
        .expect("open")
        .git_output_with_input(args, input.to_vec())
        .expect("run git");
    String::from_utf8(stdout)
        .expect("git's output is UTF-8")
        .trim()
        .to_owned()
}

fn a_tree_no_checkout_can_make(repo: &Path, shape: &str) -> String {
    let blob = run_git_with_input(repo, &["hash-object", "-w", "--stdin"], b"x\n");
    if shape == "name-too-long" {
        return run_git_with_input(
            repo,
            &["mktree"],
            format!("100644 blob {blob}\t{}\n", "n".repeat(300)).as_bytes(),
        );
    }
    let file = run_git_with_input(
        repo,
        &["mktree"],
        format!("100644 blob {blob}\tfile.txt\n").as_bytes(),
    );
    let entry = run_git_with_input(
        repo,
        &["mktree"],
        format!("040000 tree {file}\tfake-entry\n").as_bytes(),
    );
    let store = run_git_with_input(
        repo,
        &["mktree"],
        format!("040000 tree {entry}\tworktrees\n").as_bytes(),
    );
    run_git_with_input(
        repo,
        &["mktree"],
        format!("040000 tree {store}\t.git\n100644 blob {blob}\tREADME.md\n").as_bytes(),
    )
}

#[test]
fn a_snapshot_whose_checkout_cannot_be_made_refuses_after_one_attempt_and_leaves_nothing() {
    for shape in ["git-path", "name-too-long"] {
        if shape == "name-too-long" && !cfg!(unix) {
            continue;
        }
        let (tree, repo) = temp_repo("legacy-add-cannot");
        let ws = Workspace::open(&repo).expect("open");
        let parent = ws.head_sha_full().expect("parent");
        let candidate = a_tree_no_checkout_can_make(&repo, shape);
        let store = snapshot_store(&tree);
        let common = common_git_dir_of(&repo);
        let before = crate::workspace_manager::contended_attempts(&common);
        let message = registry_refusal(
            ws.gate_snapshot_for_candidate_in_store(&parent, &candidate, &store),
            shape,
        );
        assert_eq!(
            crate::workspace_manager::contended_attempts(&common),
            before,
            "{shape}: one attempt, never attempted again"
        );
        assert!(
            message.contains("1 attempt(s)") && message.contains("is gone"),
            "{shape}: refused at once, because Git's junk removal took the destination: \
             {message}"
        );
        assert!(
            entries_of(&store.join("worktrees")).is_empty(),
            "{shape}: nothing is left at the destination"
        );
        assert!(
            !String::from_utf8_lossy(&run_git(&repo, &["worktree", "list", "--porcelain"]))
                .contains("upstroke-gates-"),
            "{shape}: and nothing stays registered"
        );
    }
}

#[test]
fn a_snapshot_removal_beside_a_tear_its_writer_finishes_takes_the_registration() {
    let (tree, repo) = temp_repo("legacy-remove-tear");
    let ws = Workspace::open(&repo).expect("open");
    let parent = ws.head_sha_full().expect("parent");
    let candidate = ws.staged_tree_oid().expect("tree");
    let store = snapshot_store(&tree);
    let snapshot = ws
        .gate_snapshot_for_candidate_in_store(&parent, &candidate, &store)
        .expect("a gate snapshot");
    let root = snapshot.workspace().root().to_path_buf();
    let (path, intent) = (snapshot.path.clone(), snapshot.intent_path.clone());
    let admin = plant_a_torn_registration(&repo, "foreign-remove");
    let common = common_git_dir_of(&repo);
    let before = crate::workspace_manager::contended_attempts(&common);
    let writer = OnceContended::spawn(common_git_dir_of(&repo), {
        let (admin, head) = (admin.clone(), parent.clone());
        move || finish_the_registration(&admin, &head)
    });
    drop(snapshot);
    let finished = writer.join();
    let report = format!(
        "the cleanup held {}; intent exists: {}; attempts failed: {}; counted by the \
         writer: {:?}",
        path.display(),
        intent.exists(),
        crate::workspace_manager::contended_attempts(&common) - before,
        finished.map(|(count, ())| count)
    );
    assert!(
        finished.is_some(),
        "the removal failed on the tear at least once: {report}"
    );
    assert!(!root.exists(), "the snapshot's directory is gone: {report}");
    let listed =
        String::from_utf8_lossy(&run_git(&repo, &["worktree", "list", "--porcelain"])).into_owned();
    let found = listed
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .any(|field| git_path_field_matches(field.as_bytes(), &path));
    assert!(
        !listed.contains("upstroke-gates-"),
        "the snapshot's registration is gone: {report}; the cleanup's comparison finds \
         it listed: {found}: {listed}"
    );
    assert!(
        entries_of(&store.join("intents")).is_empty(),
        "and so is its intent"
    );
}

#[test]
fn a_failed_removal_in_a_store_git_spells_otherwise_is_not_counted_as_reclaimed() {
    let (tree, repo) = temp_repo("legacy-remove-spelling");
    let ws = Workspace::open(&repo).expect("open");
    let parent = ws.head_sha_full().expect("parent");
    let candidate = ws.staged_tree_oid().expect("tree");
    let directory = snapshot_store(&tree);
    #[cfg(unix)]
    let store = {
        let link = tree.path().join("gate-store-link");
        test_fixture::symlink(&directory, &link).expect("a link to the store");
        link
    };
    #[cfg(windows)]
    let store = directory.join("..").join("gate-store");
    assert_ne!(
        strip_verbatim(fs::canonicalize(&store).expect("the store resolves")),
        store,
        "the store resolves to another spelling than the one the cleanup holds"
    );

    let never_added = PendingGateWorkspace::create_in_store(&repo, &store)
        .expect("a snapshot destination never registered");
    assert_eq!(
        ws.reclaim_gate_workspaces(&store)
            .expect("a destination never registered is reclaimed"),
        1
    );
    assert!(
        entries_of(&store.join("intents")).is_empty(),
        "the reclaim takes the intent of a destination never registered"
    );
    drop(never_added);

    let snapshot = ws
        .gate_snapshot_for_candidate_in_store(&parent, &candidate, &store)
        .expect("a gate snapshot");
    let name = snapshot.path.file_name().expect("the snapshot's name");
    let named = |field: &[u8]| {
        field
            .rsplit(|byte| std::path::is_separator(char::from(*byte)))
            .next()
            .is_some_and(|last| last == name.as_encoded_bytes())
    };
    let worktree = |verb: &str| {
        wm_fixture::git_os(
            &repo,
            &[
                OsStr::new("worktree"),
                OsStr::new(verb),
                snapshot.path.as_os_str(),
            ],
        );
    };
    worktree("lock");
    let message = registry_refusal(
        ws.reclaim_gate_workspaces(&store),
        "a reclaim while Git keeps the registration",
    );
    assert!(
        message.contains("could not reclaim registered gate worktree"),
        "the list finds the registration the removal left: {message}"
    );
    assert!(
        snapshot.path.exists(),
        "the snapshot's directory stays: {message}"
    );
    assert!(
        snapshot.intent_path.exists(),
        "and so does its intent: {message}"
    );
    let listing = run_git(&repo, &["worktree", "list", "--porcelain", "-z"]);
    let fields = listing
        .split(|byte| *byte == 0)
        .filter_map(|field| field.strip_prefix(b"worktree "))
        .filter(|field| named(field))
        .collect::<Vec<_>>();
    let listed = String::from_utf8_lossy(&listing);
    assert_eq!(fields.len(), 1, "Git lists the snapshot once: {listed}");
    assert!(
        fields
            .iter()
            .all(|field| !git_path_field_spells(field, &snapshot.path)),
        "under another spelling than the one the cleanup holds: {listed}"
    );

    worktree("unlock");
    assert_eq!(
        ws.reclaim_gate_workspaces(&store)
            .expect("the reclaim takes the snapshot once Git lets it go"),
        1
    );
    let listing = run_git(&repo, &["worktree", "list", "--porcelain", "-z"]);
    assert!(
        !listing
            .split(|byte| *byte == 0)
            .filter_map(|field| field.strip_prefix(b"worktree "))
            .any(named),
        "the snapshot's registration is gone: {}",
        String::from_utf8_lossy(&listing)
    );
    assert!(!snapshot.path.exists(), "the snapshot's directory is gone");
    assert!(
        entries_of(&store.join("intents")).is_empty(),
        "and so is its intent"
    );
}

#[cfg(unix)]
#[test]
fn a_removal_behind_a_link_git_cannot_search_is_not_counted_as_reclaimed() {
    struct RestoreSearch<'a>(&'a Path);

    impl Drop for RestoreSearch<'_> {
        fn drop(&mut self) {
            match test_fixture::set_mode(self.0, 0o700) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("restore search on {}: {error}", self.0.display()),
            }
        }
    }

    let (tree, repo) = temp_repo("legacy-remove-unsearchable");
    let ws = Workspace::open(&repo).expect("open");
    let parent = ws.head_sha_full().expect("parent");
    let candidate = ws.staged_tree_oid().expect("tree");
    let store = snapshot_store(&tree);
    let hidden = tree.path().join("hidden");
    let target = hidden.join("worktrees");
    test_fixture::create_dir_all(&target).expect("the link's target");
    test_fixture::symlink(&target, store.join("worktrees"))
        .expect("the store's worktrees, a link into hidden");
    let snapshot = ws
        .gate_snapshot_for_candidate_in_store(&parent, &candidate, &store)
        .expect("a gate snapshot");
    let name = snapshot.path.file_name().expect("the snapshot's name");
    let listed = || {
        run_git(&repo, &["worktree", "list", "--porcelain", "-z"])
            .split(|byte| *byte == 0)
            .filter_map(|field| field.strip_prefix(b"worktree "))
            .any(|field| {
                field
                    .rsplit(|byte| std::path::is_separator(char::from(*byte)))
                    .next()
                    .is_some_and(|last| last == name.as_encoded_bytes())
            })
    };

    {
        let _restore = RestoreSearch(&hidden);
        test_fixture::set_mode(&hidden, 0o600).expect("search on hidden removed");
        assert!(
            fs::symlink_metadata(&snapshot.path).is_err(),
            "prerequisite not met: the mode bit did not bind (running as root or with \
             CAP_DAC_OVERRIDE); this test needs an unprivileged user"
        );
        registry_refusal(
            ws.reclaim_gate_workspaces(&store),
            "a reclaim while Git cannot search the link's target",
        );
    }
    assert!(snapshot.intent_path.exists(), "the snapshot's intent stays");
    assert!(snapshot.path.exists(), "and so does its directory");
    assert!(listed(), "and Git still lists the snapshot");

    assert_eq!(
        ws.reclaim_gate_workspaces(&store)
            .expect("the reclaim takes the snapshot once Git can search again"),
        1
    );
    assert!(!listed(), "the snapshot's registration is gone");
    assert!(!snapshot.path.exists(), "the snapshot's directory is gone");
    assert!(
        entries_of(&store.join("intents")).is_empty(),
        "and so is its intent"
    );
}

#[test]
fn the_cleanups_comparison_finds_a_snapshot_by_its_name() {
    let held = Path::new("held/upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3");
    for (field, registers, what) in [
        (
            "real/upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3",
            true,
            "the name under another directory",
        ),
        (
            "held/upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3-2",
            false,
            "a longer last component",
        ),
        (
            "held/x-upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3",
            false,
            "the name as the suffix of a longer one",
        ),
        (
            "upstroke-gates-7-01JDQX3V9J4MZ6T8R2N5Q0W1E3/repo",
            false,
            "the name as a directory on the way",
        ),
        (
            "upstroke-gates-temp/repo",
            false,
            "`upstroke-gates-` in a parent only",
        ),
    ] {
        assert_eq!(
            git_path_field_matches(field.as_bytes(), held),
            registers,
            "{what}: {field}"
        );
    }

    let whole = Path::new("held/..");
    assert!(
        git_path_field_matches(b"held/..", whole),
        "a path with no last component is compared whole"
    );
    assert!(
        !git_path_field_matches(b"elsewhere/..", whole),
        "and not by the field's last component"
    );
}

#[test]
fn a_branch_switch_beside_a_tear_its_writer_finishes_switches() {
    let (_tree, repo) = temp_repo("legacy-switch-tear");
    let head = String::from_utf8(run_git(&repo, &["rev-parse", "HEAD"]))
        .expect("an object id is ASCII")
        .trim()
        .to_owned();
    let other = String::from_utf8(run_git(
        &repo,
        &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "other"],
    ))
    .expect("an object id is ASCII")
    .trim()
    .to_owned();
    run_git(&repo, &["branch", "other", &other]);
    let ws = Workspace::open(&repo).expect("open");
    let admin = plant_a_torn_registration(&repo, "foreign-switch");
    let common = common_git_dir_of(&repo);
    let before = crate::workspace_manager::contended_attempts(&common);
    let refused = registry_refusal(
        ws.switch_branch("other"),
        "a switch beside a tear that stays",
    );
    assert!(
        crate::workspace_manager::contended_attempts(&common) > before,
        "the switch failed on the tear and was attempted again: {refused}"
    );
    let branch = String::from_utf8_lossy(&run_git(&repo, &["symbolic-ref", "HEAD"]))
        .trim()
        .to_owned();
    let status = String::from_utf8_lossy(&run_git(&repo, &["status", "--porcelain"])).into_owned();
    assert_eq!(
        (branch.as_str(), status.as_str()),
        ("refs/heads/main", ""),
        "a failed attempt changed neither HEAD nor the checkout"
    );
    let writer = OnceContended::spawn(common, move || finish_the_registration(&admin, &head));
    let switched = ws.switch_branch("other");
    let finished = writer.join();
    switched.expect("the switch is attempted past a tear its writer finished");
    let (_, ()) = finished.expect("the switch failed on the tear at least once");
    assert_eq!(ws.current_branch().expect("the branch"), "other");
}

#[test]
fn the_snapshot_add_veto_attempts_again_only_over_an_empty_destination_it_can_remove() {
    let (tree, _repo) = temp_repo("legacy-add-veto");
    let destination = |tag: &str| tree.path().join(format!("dest-{tag}"));

    let empty = destination("empty");
    test_fixture::create_dir(&empty).expect("an empty destination");
    assert_eq!(legacy_add_veto(&empty), Again::Attempt);
    assert!(
        fs::read_dir(&empty).is_ok_and(|mut entries| entries.next().is_none()),
        "the destination is an empty directory again"
    );

    let gone = destination("gone");
    assert!(
        matches!(legacy_add_veto(&gone), Again::Undecidable { why } if why.contains("is gone")),
        "a destination Git's junk removal took"
    );
    assert!(!gone.exists(), "and nothing is made there");

    let stray = destination("stray");
    test_fixture::create_dir(&stray).expect("a destination");
    test_fixture::write_file(stray.join("stray.txt"), "stray\n").expect("a file in it");
    assert!(matches!(
        legacy_add_veto(&stray),
        Again::Undecidable { why } if why.contains("is not empty")
    ));
    assert!(
        stray.join("stray.txt").is_file(),
        "and nothing in it is touched"
    );

    let file = destination("file");
    test_fixture::write_file(&file, "a file where the destination was\n").expect("a file");
    assert!(matches!(
        legacy_add_veto(&file),
        Again::Undecidable { why } if why.contains("is not a directory")
    ));

    #[cfg(unix)]
    {
        let target = destination("target");
        test_fixture::create_dir(&target).expect("an empty directory");
        let link = destination("link");
        test_fixture::symlink(&target, &link).expect("a link to it");
        assert!(matches!(
            legacy_add_veto(&link),
            Again::Undecidable { why } if why.contains("is not a directory")
        ));
        assert!(target.is_dir(), "the link's target is untouched");

        let parent = destination("read-only-parent");
        test_fixture::create_dir(&parent).expect("a parent");
        let pinned = parent.join("dest");
        test_fixture::create_dir(&pinned).expect("an empty destination");
        test_fixture::set_mode(&parent, 0o555).expect("a parent nothing can write");
        let probe = test_fixture::create_dir(parent.join("probe"));
        let answer = legacy_add_veto(&pinned);
        let still_there = pinned.is_dir();
        test_fixture::set_mode(&parent, 0o755).expect("writable again");
        assert!(
            probe.is_err(),
            "prerequisite not met: the mode bit did not bind (root, or CAP_DAC_OVERRIDE)"
        );
        assert!(
            matches!(&answer, Again::Undecidable { why } if why.contains("cannot remove")),
            "an empty destination this access cannot remove: {answer:?}"
        );
        assert!(still_there, "and it stays where it is");
    }
}
