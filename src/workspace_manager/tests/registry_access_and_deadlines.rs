#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// A failed attempt of a contract witness, numbered, so that a refusal's text
/// can be checked against the attempt it carries.
pub(super) fn attempt_failed(number: u32) -> UpstrokeError {
    UpstrokeError::Git {
        message: format!("attempt {number} failed"),
    }
}

/// A key no other test's access shares: R-X and `CONTENDED_ATTEMPTS` are keyed
/// by the common git dir as the caller passes it. The guard keeps it unique.
pub(super) fn contract_key(tag: &str) -> (crate::rundir::scratch_tree::ScratchTree, PathBuf) {
    let tree = scratch(tag);
    let key = tree.path().join("common");
    (tree, key)
}

/// The message of a registry refusal, or a panic naming what came instead.
pub(super) fn registry_refusal<T: std::fmt::Debug>(
    result: Result<T, UpstrokeError>,
    what: &str,
) -> String {
    match result {
        Err(UpstrokeError::RegistryRefused { message }) => message,
        other => panic!("{what}: expected a registry refusal, got {other:?}"),
    }
}

/// The real-time containment of a contract witness whose access runs on its
/// repository's [`super::RegistryClock`] (the record's §9.33, B16): a stated,
/// generous bound on wall time, checked at each step the witness sees and at
/// its end, and never its oracle. That clock moves only when the witness, or a
/// wait its access asks for, moves it, so an access that went round with
/// neither would never reach its deadline on it; this turns that into a
/// failure. It is wall time, so a stall of the host longer than it fails the
/// witness too.
const CLOCK_CONTAINMENT: std::time::Duration = std::time::Duration::from_secs(60);

/// Fail a witness on a [`super::RegistryClock`] once [`CLOCK_CONTAINMENT`] of
/// wall time has passed since `since`, naming the `step` it had reached.
pub(super) fn contained(since: std::time::Instant, step: &str) {
    let ran = since.elapsed();
    assert!(
        ran < CLOCK_CONTAINMENT,
        "{step}: {ran:?} of wall time, past the containment of {CLOCK_CONTAINMENT:?}, which \
         is not this witness's oracle"
    );
}

/// The `pause_for` of a witness on `clock`: each wait its access asks for
/// moves the clock by the wait's length and sleeps nothing, inside the
/// witness's containment.
pub(super) fn clock_pause(
    clock: &super::RegistryClock,
    since: std::time::Instant,
) -> impl FnMut(std::time::Duration) -> Result<(), UpstrokeError> + '_ {
    move |pause| {
        contained(since, "a wait");
        clock.advance(pause);
        Ok(())
    }
}

/// Whether the clock table holds an entry for `common_git_dir`, read from the
/// table itself. A reading through `registry_now` cannot tell: an entry left
/// behind still reads ahead of the monotonic clock once the test has moved it
/// on (B17-1, the record's §9.34).
pub(super) fn clock_entry_stands(common_git_dir: &Path) -> bool {
    super::REGISTRY_CLOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains_key(common_git_dir)
}

/// Wait, with a watchdog, until an access over `common_git_dir` has answered
/// `Attempt` more times than `before`: the handshake a test uses to change the
/// store only after an access has failed on it at least once.
pub(super) fn await_contended(common_git_dir: &Path, before: usize) -> usize {
    let deadline = crate::util::test_ambient::instant_now() + std::time::Duration::from_secs(60);
    loop {
        let now = contended_attempts(common_git_dir);
        if now > before {
            return now;
        }
        assert!(
            crate::util::test_ambient::instant_now() < deadline,
            "no access over {} answered `Attempt` within 60 s",
            common_git_dir.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Runs `act` once, at the `Before` phase of `site`: after the add's gate
/// (its `revalidate`, whose list would meet a tear first) and before the
/// destination step and Git's add — where another process's registry write in
/// flight meets the add itself.
pub(super) struct AtBefore<F: FnMut()> {
    pub(super) site: EffectSiteId,
    pub(super) act: Option<F>,
}

impl<F: FnMut()> AtBefore<F> {
    pub(super) fn new(site: EffectSiteId, act: F) -> Self {
        Self {
            site,
            act: Some(act),
        }
    }
}

impl<F: FnMut()> EffectHooks for AtBefore<F> {
    fn phase(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        if site == self.site && phase == HookPhase::Before {
            if let Some(mut act) = self.act.take() {
                act();
            }
        }
        Injection::Proceed
    }

    fn refusal_cause(&self) -> Option<String> {
        None
    }
}

/// The store's own registrations, for a before-and-after comparison: each
/// entry's name and the bytes of every file in it.
pub(super) fn store_listing(fixture: &Fixture) -> std::collections::BTreeMap<String, Vec<u8>> {
    let store = fixture.manager.common_git_dir().join("worktrees");
    let mut listing = std::collections::BTreeMap::new();
    let Ok(entries) = fs::read_dir(&store) else {
        return listing;
    };
    for entry in entries {
        let entry = entry.expect("a store entry");
        for file in fs::read_dir(entry.path())
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
        {
            let name = format!(
                "{}/{}",
                entry.file_name().to_string_lossy(),
                file.file_name().to_string_lossy()
            );
            listing.insert(name, fs::read(file.path()).unwrap_or_default());
        }
    }
    listing
}

/// T6 at the Rust level: an add whose own registry phase fails once, naming
/// the add's own entry, before Git takes its destination over, and then can
/// pass. Git's prune of an add's entry before its `locked` exists is that
/// failure ("could not open '.git/worktrees/<name>/locked' for writing"),
/// executed at the Git level by design rounds 6 and 7 (`prune-own`); it needs a
/// pause inside Git, so the suite reproduces the class with the store refusing
/// the add's entry once ("could not create directory of
/// '.git/worktrees/<name>'"). The destination is untouched, so the add is
/// attempted again, and the store is made writable again only after the add
/// has failed once (the handshake). The add waits to the production deadline
/// (the record's §9.31, B14).
#[cfg(unix)]
#[test]
fn an_add_whose_own_entry_cannot_be_made_once_succeeds_on_a_later_attempt() {
    let fixture = Fixture::created("registry-own-entry-once");
    let _deadline = super::RegistryDeadline::hold(
        fixture.manager.common_git_dir(),
        PRODUCTION_REGISTRY_DEADLINE,
    );
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let store = fixture.manager.common_git_dir().join("worktrees");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let restore = unwritable(&store);
    let restorer = {
        let common = common.clone();
        std::thread::spawn(move || {
            let seen = await_contended(&common, before);
            drop(restore);
            seen
        })
    };
    let path = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head)
        .expect("the add passes once its own entry can be made");
    let seen = restorer.join().expect("the restorer");
    assert!(seen > before, "the add failed once before it passed");
    assert!(path.join(".git").is_file(), "and checked the slot out");
}

/// FUB-D5-GENUINE's tree: a tree holding `.git/worktrees/fake-entry/file.txt`,
/// which no checkout may make. Git passes its registry phase, takes the
/// destination over, refuses the path in the checkout, and removes its junk.
pub(super) fn tree_with_a_git_path(fixture: &Fixture) -> String {
    let blob = git_with_input(&fixture.base, &["hash-object", "-w", "--stdin"], b"x\n");
    let file = git_with_input(
        &fixture.base,
        &["mktree"],
        format!("100644 blob {blob}\tfile.txt\n").as_bytes(),
    );
    let entry = git_with_input(
        &fixture.base,
        &["mktree"],
        format!("040000 tree {file}\tfake-entry\n").as_bytes(),
    );
    let store = git_with_input(
        &fixture.base,
        &["mktree"],
        format!("040000 tree {entry}\tworktrees\n").as_bytes(),
    );
    git_with_input(
        &fixture.base,
        &["mktree"],
        format!("040000 tree {store}\t.git\n100644 blob {blob}\tREADME.md\n").as_bytes(),
    )
}

/// A tree holding one file whose name is 300 bytes, past every supported
/// filesystem's limit on one name: the checkout cannot make it.
fn tree_with_a_name_too_long(fixture: &Fixture) -> String {
    let blob = git_with_input(&fixture.base, &["hash-object", "-w", "--stdin"], b"x\n");
    let long = "n".repeat(300);
    git_with_input(
        &fixture.base,
        &["mktree"],
        format!("100644 blob {blob}\t{long}\n").as_bytes(),
    )
}

/// A commit of `tree` on `fixture.head`, for an add of it.
pub(super) fn commit_of(fixture: &Fixture, tree: &str) -> String {
    git(
        &fixture.base,
        &["commit-tree", tree, "-p", &fixture.head, "-m", "b329"],
    )
}

/// T15 (record §7.8 and §8.10): an add whose checkout cannot be made fails
/// after Git took its destination over, and Git's junk removal took the
/// destination. Nothing outside Git tells that from another process's prune
/// deleting the add's entry after the takeover (§6.2), so it refuses at once,
/// after one attempt, as a registry refusal carrying Git's message, never as
/// Git state and never attempted again, with nothing left at the slot. That is
/// R14's narrowing (`PR329-A-GENUINE-CHECKOUT-FAILURE-AFTER-THE-TAKEOVER-REFUSES`).
///
/// **"At once" is judged by the add's own waits**
/// (`CI-FLAKE-WINDOWS-ADD-REFUSAL-PAST-REGISTRY-DEADLINE`): no wait of the
/// add's registry accesses slept, and none made an attempt beyond its first; it
/// is not a wall time of the host. The add runs under the production deadline
/// ([`PRODUCTION_REGISTRY_DEADLINE`]). A deadline bounds an access's waits and
/// further attempts, not the runtime of an attempt or of its veto, and `took`
/// times the whole add, with its two Git children: on hosted Windows this add
/// took 3.39 s on 2026-11-20 and 532.4 ms on 2026-11-27, past the test build's
/// 500 ms. Under the production deadline the wall bound on `took` is the
/// deadline the add ran under: a pass rules out a refusal at that deadline, and
/// a red says only that the whole add took that long. Both accesses, the gate's
/// list and the add's own, run on this test's thread, each attempt, veto and
/// wait inline, and every wait goes through [`NoHooks`]'s `registry_pause`,
/// which sleeps on the calling thread, so the thread-local count of slept waits
/// (`super::fixture::slept_pauses`) counts every wait of theirs that slept.
///
/// **A guarantee this test no longer makes**
/// (`CI-FLAKE-WINDOWS-ADD-REFUSAL-PAST-REGISTRY-DEADLINE`): before that finding
/// its wall bound was the test build's 500 ms
/// (`took < REGISTRY_ACCESS_DEADLINE`, on the monotonic clock). A delay in the
/// add that is not a registry wait, and keeps it under ten seconds, now passes.
#[test]
fn an_add_whose_checkout_cannot_be_made_refuses_after_one_attempt_and_leaves_nothing() {
    for (label, kind) in [("git-path", 0_u8), ("name-too-long", 1)] {
        if kind == 1 && !cfg!(unix) {
            continue;
        }
        let fixture = Fixture::created(&format!("registry-genuine-{label}"));
        let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
        let tree = if kind == 0 {
            tree_with_a_git_path(&fixture)
        } else {
            tree_with_a_name_too_long(&fixture)
        };
        let commit = commit_of(&fixture, &tree);
        let beta = fixture.task("beta", 1);
        fixture
            .manager
            .write_intent(&mut NoHooks, &beta)
            .expect("the intent");
        let common = fixture.manager.common_git_dir().to_path_buf();
        let _deadline = super::RegistryDeadline::hold(
            fixture.manager.common_git_dir(),
            PRODUCTION_REGISTRY_DEADLINE,
        );
        let before = contended_attempts(&common);
        let slept = super::fixture::slept_pauses();
        let started = crate::util::test_ambient::instant_now();
        let result = fixture.manager.add_worktree(&mut NoHooks, &beta, &commit);
        let took = started.elapsed();
        let message = registry_refusal(result, label);
        assert_eq!(
            contended_attempts(&common),
            before,
            "{label}: one attempt, never attempted again"
        );
        assert_eq!(
            super::fixture::slept_pauses(),
            slept,
            "{label}: no wait of the add slept: {took:?}"
        );
        assert!(
            took < PRODUCTION_REGISTRY_DEADLINE,
            "{label}: refused at once, not at its deadline: {took:?}"
        );
        assert!(
            message.contains("1 attempt(s)") && message.contains("is gone"),
            "{label}: {message}"
        );
        assert!(
            !fixture.manager.slot_path(&beta).exists(),
            "{label}: Git's junk removal took the destination"
        );
    }
}

/// T23 (§7.8): a failure after Git took the destination over is refused, not
/// returned and not attempted again. A prune of the add's entry after the
/// takeover needs a pause inside Git and is executed at the Git level (§6.2,
/// §7.3); the suite reproduces its end state with a required smudge filter that
/// fails its first run only. The add refuses after one attempt, carrying the
/// filter's failure; under option (i) it would be Git state after one attempt,
/// and under option (ii′) Ok after two.
#[cfg(unix)]
#[test]
fn a_failure_after_the_takeover_is_refused_not_returned_and_not_attempted_again() {
    let fixture = Fixture::created("registry-after-takeover");
    let _alpha = fixture.add_task(&mut NoHooks, "alpha", 1);
    let marker = fixture.root.join("b329-filter-ran");
    let script = fixture.root.join("b329-fails-once.sh");
    executable(
        &script,
        &format!(
            "#!/bin/sh\nif [ -e '{}' ]; then exec cat; fi\n: > '{}'\necho 'b329: the smudge \
             filter refuses its first run' >&2\nexit 1\n",
            marker.display(),
            marker.display()
        ),
    );
    require_smudge_filter(&fixture, "b329once", &script);
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let common = fixture.manager.common_git_dir().to_path_buf();
    let before = contended_attempts(&common);
    let result = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head);
    let message = registry_refusal(result, "an add whose checkout's filter failed once");
    assert!(marker.exists(), "the filter ran, inside the add's checkout");
    assert_eq!(
        contended_attempts(&common),
        before,
        "one attempt, never attempted again"
    );
    assert!(
        message.contains("1 attempt(s)") && message.contains("b329once"),
        "it carries the filter's failure: {message}"
    );
}

/// T9 at the manager (record §3.4): while R-X is held alone by another thread,
/// as the torn-registration plan holds it, an add refuses within its deadline
/// plus one backoff, with no Git child run and nothing left at its slot, and a
/// list runs at once. The same add succeeds once R-X is released.
#[test]
fn an_add_refuses_within_its_deadline_while_r_x_is_held_alone_and_a_list_does_not_wait() {
    let fixture = Fixture::created("registry-rx-held");
    let beta = fixture.task("beta", 1);
    fixture
        .manager
        .write_intent(&mut NoHooks, &beta)
        .expect("the intent");
    let bound = std::time::Duration::from_secs(60);
    let lock = registry_lock_of(fixture.manager.common_git_dir());
    let (held, holding) = std::sync::mpsc::channel::<()>();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _held = lock
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = held.send(());
        let _ = released.recv_timeout(bound);
    });
    holding.recv_timeout(bound).expect("R-X held alone");
    let started = crate::util::test_ambient::instant_now();
    let added = fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head);
    let add_took = started.elapsed();
    let started = crate::util::test_ambient::instant_now();
    let listed = fixture.manager.worktree_records();
    let list_took = started.elapsed();
    let _ = release.send(());
    holder.join().expect("the holder");
    let message = registry_refusal(added, "an add while R-X is held alone");
    assert!(message.contains("no attempt ran"), "{message}");
    assert!(
        add_took >= REGISTRY_ACCESS_DEADLINE
            && add_took < REGISTRY_ACCESS_DEADLINE + std::time::Duration::from_secs(5),
        "the add refused at its deadline: {add_took:?}"
    );
    assert!(
        !fixture.manager.slot_path(&beta).exists(),
        "and left no destination it made"
    );
    listed.expect("the list runs beside R-X");
    assert!(
        list_took < REGISTRY_ACCESS_DEADLINE,
        "the list takes no R-X and does not wait: {list_took:?}"
    );
    fixture
        .manager
        .add_worktree(&mut NoHooks, &beta, &fixture.head)
        .expect("the add passes once R-X is released");
}

/// T5's census: no production argv of this module names `prune`. A tripwire
/// over the production region's code lines;
/// `no_removal_prunes_another_processs_registration_and_the_store_goes_only_when_empty`
/// in `super` is the behaviour witness.
#[test]
fn no_production_argv_of_the_manager_names_prune() {
    let mut named: Vec<String> = Vec::new();
    for (file, source) in this_modules_sources() {
        let region = crate::effects::production_region(&source);
        for line in region
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .filter(|line| line.contains("\"prune\""))
        {
            named.push(format!("{}: {line}", file.display()));
        }
    }
    assert!(named.is_empty(), "{named:#?}");
}

/// The next line from a linked child that carries `prefix`, within the link's
/// bound; a panic carrying the child's stderr otherwise.
pub(super) fn line_from(
    lines: &std::sync::mpsc::Receiver<String>,
    prefix: &str,
    stderr: &Path,
) -> String {
    let deadline = crate::util::test_ambient::instant_now() + super::fixture::LINK_BOUND;
    loop {
        let left = deadline.saturating_duration_since(crate::util::test_ambient::instant_now());
        match lines.recv_timeout(left) {
            Ok(line) => {
                if let Some(at) = line.find(prefix) {
                    return line[at..].to_owned();
                }
            }
            Err(error) => panic!(
                "no `{prefix}` line from the linked child ({error}); its stderr:\n{}",
                fs::read_to_string(stderr).unwrap_or_default()
            ),
        }
    }
}

/// The `B329_RESULT` line of linked child `number`, read through the
/// `B329_CYCLE` line it says after each of its `cycles` cycles, each within
/// `bound` of the cycle line before it ([`super::fixture::LINK_BOUND`] in T1
/// and T3); a panic carrying the child's stderr otherwise, or when a round
/// arrives out of order or the result before the last round.
///
/// **Why the bound restarts at each cycle** (the record's §9.30, B13). The
/// link's bound only turns a silent peer into a failure, and a child that is
/// still cycling is not silent. Read with [`line_from`], the result's one
/// deadline timed the whole run instead, which is the runner's speed and not
/// the registry's: merge-queue run 37834058719 failed T1 on hosted
/// `windows-latest` at that deadline, with no result line and an empty
/// stderr, and on the persistent Windows guest under load every child was
/// still cycling when the same deadline ended T1 and T3. A child that stops is
/// still caught, `bound` after the last cycle it reported, and the message
/// says how many that was.
pub(super) fn result_through_cycles(
    lines: &std::sync::mpsc::Receiver<String>,
    number: u32,
    cycles: u32,
    stderr: &Path,
    bound: std::time::Duration,
) -> String {
    let mut reported = 0_u32;
    let mut deadline = crate::util::test_ambient::instant_now() + bound;
    loop {
        let left = deadline.saturating_duration_since(crate::util::test_ambient::instant_now());
        let line = match lines.recv_timeout(left) {
            Ok(line) => line,
            Err(error) => panic!(
                "no `B329_RESULT` line from the linked child ({error}): process {number} \
                 reported {reported} of its {cycles} cycles and then nothing for {bound:?}; \
                 its stderr:\n{}",
                fs::read_to_string(stderr).unwrap_or_default()
            ),
        };
        if let Some(result) = line.find("B329_RESULT").and_then(|at| line.get(at..)) {
            assert_eq!(
                reported, cycles,
                "process {number} reported its result after {reported} of {cycles} cycles: {result}"
            );
            return result.to_owned();
        }
        if let Some(cycle) = line.find("B329_CYCLE ").and_then(|at| line.get(at..)) {
            reported += 1;
            assert!(
                reported <= cycles && cycle == format!("B329_CYCLE {number} {reported}"),
                "process {number} said `{cycle}` where cycle {reported} of {cycles} was due"
            );
            deadline = crate::util::test_ambient::instant_now() + bound;
        }
    }
}

/// T1 and T3: `processes` coordinators of one repository, each in its own
/// checkout — the first in the main checkout, the others in linked checkouts
/// added with plain Git — each holding its own worktree lock and run lock,
/// run their registry work at once. Each one's R-X is its own; tolerance is
/// what keeps every cycle from failing on another's write in flight. Each
/// child's result is read through its cycle lines
/// ([`result_through_cycles`]), so the link's bound ends a child that stops
/// and never one still cycling, however long its cycles take on the runner.
pub(super) fn registry_cycles_across(tag: &str, processes: u32, cycles: u32) {
    let fixture = Fixture::created(tag);
    let mut children = Vec::new();
    for number in 0..processes {
        let base = if number == 0 {
            fixture.base.clone()
        } else {
            let linked = fixture.root.join(format!("linked-{number}"));
            git_os(
                &fixture.base,
                &[
                    OsStr::new("worktree"),
                    OsStr::new("add"),
                    OsStr::new("-q"),
                    OsStr::new("--detach"),
                    linked.as_os_str(),
                    OsStr::new(&fixture.head),
                ],
            );
            linked
        };
        let stderr = fixture.root.join(format!("child-{number}.stderr"));
        let number_text = number.to_string();
        let cycles_text = cycles.to_string();
        let (child, lines) = super::fixture::LinkedChild::spawn(
            "workspace_manager::tests::registry_cycles_child",
            &[
                ("B329_BASE", base.as_os_str()),
                ("B329_PRIVATE", fixture.private.as_os_str()),
                ("B329_NUMBER", OsStr::new(&number_text)),
                ("B329_CYCLES", OsStr::new(&cycles_text)),
            ],
            &stderr,
        );
        line_from(&lines, "B329_READY", &stderr);
        children.push((number, child, lines, stderr));
    }
    for (_, child, _, _) in &children {
        assert!(child.send("GO"), "every process is told to start");
    }
    let mut failed = Vec::new();
    for (number, child, lines, stderr) in &children {
        let result =
            result_through_cycles(lines, *number, cycles, stderr, super::fixture::LINK_BOUND);
        loop {
            let line = line_from(lines, "B329_", stderr);
            if line.starts_with("B329_DONE") {
                break;
            }
            failed.push(line);
        }
        let status = child
            .wait_within(super::fixture::LINK_BOUND)
            .unwrap_or_else(|| {
                panic!(
                    "process {number} did not end; its stderr:\n{}",
                    fs::read_to_string(stderr).unwrap_or_default()
                )
            });
        assert!(
            status.success() && result.ends_with("failures=0"),
            "process {number}: {result}, {status:?}; its failures: {failed:#?}"
        );
    }
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(
        processes * cycles >= if cfg!(windows) { 300 } else { 1_000 },
        "the test runs the cycles it claims"
    );
}

/// A [`registry_writer_child`] for `fixture`'s repository, its entry named
/// `name`, once it has said its registration is torn.
pub(super) fn torn_by_another_process(
    fixture: &Fixture,
    name: &str,
) -> (
    std::sync::Arc<super::fixture::LinkedChild>,
    std::sync::mpsc::Receiver<String>,
    PathBuf,
    PathBuf,
) {
    let admin = fixture
        .manager
        .common_git_dir()
        .join("worktrees")
        .join(name);
    let checkout = fixture.root.join(format!("{name}-checkout"));
    let stderr = fixture.root.join(format!("{name}.stderr"));
    let (child, lines) = super::fixture::LinkedChild::spawn(
        "workspace_manager::tests::registry_writer_child",
        &[
            ("B329_ADMIN", admin.as_os_str()),
            ("B329_CHECKOUT", checkout.as_os_str()),
            ("B329_HEAD", OsStr::new(&fixture.head)),
        ],
        &stderr,
    );
    line_from(&lines, "B329_TORN", &stderr);
    (child, lines, admin, stderr)
}

/// The production registry deadline: `REGISTRY_ACCESS_DEADLINE`'s
/// `#[cfg(not(test))]` value, which a test build cannot name. A test holds it
/// for its repository ([`super::RegistryDeadline`]), as the coordinator's tear
/// witnesses hold `WITNESS_REGISTRY_DEADLINE`, when an access of its must be
/// attempted again before what the test is about can happen: its accesses race
/// real writers, or its own act ends the contention an access meets -- a
/// writer finishing the registration it tore, a remover, a restorer, a wait
/// made through its hooks. Under the test build's 500 ms one attempt the
/// platform makes slow can spend the whole deadline first, and the access
/// refuses with no second attempt (the record's §9.30.10 and §9.31). A test
/// whose tear stays, and whose oracle is the refusal at the deadline, keeps
/// the test build's. A test whose oracle is a refusal at once, and not at the
/// deadline, holds it as well, so that its wall bound is the deadline the
/// access ran under and not the test build's 500 ms, which an add of such a
/// test outlasted on hosted Windows
/// (`CI-FLAKE-WINDOWS-ADD-REFUSAL-PAST-REGISTRY-DEADLINE`).
pub(super) const PRODUCTION_REGISTRY_DEADLINE: std::time::Duration =
    std::time::Duration::from_secs(10);

// The controlled-clock tests keep their entry points and contract docs in
// `registry_cycles` so their qualified test paths stay stable.

pub(super) fn run_a_registry_access_passes_two_failures_and_returns_the_success_after_them() {
    let (_tree, key) = contract_key("registry-access-success");
    let clock = super::RegistryClock::hold(&key);
    let wall = crate::util::test_ambient::instant_now();
    let mut made = 0_u32;
    let result = tolerant_registry_access(
        &key,
        RegistryHold::Unheld,
        &mut clock_pause(&clock, wall),
        &mut || Again::Attempt,
        &mut || {
            contained(wall, "an attempt");
            made += 1;
            if made < 3 {
                Err(attempt_failed(made))
            } else {
                Ok(30_u32)
            }
        },
    );
    contained(wall, "the success");
    assert_eq!(
        result.expect("the third attempt succeeds"),
        30,
        "its own value"
    );
    assert_eq!(made, 3);
    assert_eq!(contended_attempts(&key), 2);
}

pub(super) fn run_an_undecidable_veto_refuses_at_once_naming_why() {
    let (_tree, key) = contract_key("registry-access-undecidable");
    let clock = super::RegistryClock::hold(&key);
    let wall = crate::util::test_ambient::instant_now();
    let mut made = 0_u32;
    let started = clock.now();
    let result: Result<(), _> = tolerant_registry_access(
        &key,
        RegistryHold::Unheld,
        &mut clock_pause(&clock, wall),
        &mut || Again::Undecidable {
            why: "the destination now holds a file".to_owned(),
        },
        &mut || {
            contained(wall, "an attempt");
            made += 1;
            Err(attempt_failed(made))
        },
    );
    let took = clock.now().saturating_duration_since(started);
    contained(wall, "the refusal");
    let message = registry_refusal(result, "an undecidable veto");
    assert_eq!(made, 1, "no attempt after an undecidable veto");
    assert!(
        took < REGISTRY_ACCESS_DEADLINE,
        "it refused at once, not at the deadline: {took:?}"
    );
    assert_eq!(
        took,
        std::time::Duration::ZERO,
        "it asked for no wait on its clock: {took:?}"
    );
    assert!(
        message.contains("the destination now holds a file")
            && message.contains("1 attempt(s)")
            && message.ends_with("git error: attempt 1 failed"),
        "{message}"
    );
    assert_eq!(contended_attempts(&key), 0);
}

pub(super) fn run_the_final_attempt_passes_a_failure_repaired_by_the_deadline() {
    let (_tree, key) = contract_key("registry-access-final");
    let clock = super::RegistryClock::hold(&key);
    let wall = crate::util::test_ambient::instant_now();
    let mut made = 0_u32;
    let repaired = clock.now() + REGISTRY_ACCESS_DEADLINE;
    let result = tolerant_registry_access(
        &key,
        RegistryHold::Unheld,
        &mut clock_pause(&clock, wall),
        &mut || Again::Attempt,
        &mut || {
            contained(wall, "an attempt");
            made += 1;
            if clock.now() >= repaired {
                Ok(made)
            } else {
                Err(attempt_failed(made))
            }
        },
    );
    contained(wall, "the final attempt");
    let last = result.expect("the final attempt, at the deadline, meets the repaired store");
    assert!(
        last >= 2,
        "the store was repaired only at the deadline, so earlier attempts failed: {last}"
    );
    assert_eq!(
        contended_attempts(&key),
        usize::try_from(last - 1).expect("a count fits"),
        "every attempt before the final one failed and answered `Attempt`"
    );
}

pub(super) fn run_the_final_attempt_follows_an_attempt_the_deadline_passed_during() {
    let (_tree, key) = contract_key("registry-access-straddle");
    let clock = super::RegistryClock::hold(&key);
    let wall = crate::util::test_ambient::instant_now();
    let mut made = 0_u32;
    let repaired = clock.now() + REGISTRY_ACCESS_DEADLINE;
    let result = tolerant_registry_access(
        &key,
        RegistryHold::Unheld,
        &mut clock_pause(&clock, wall),
        &mut || Again::Attempt,
        &mut || {
            contained(wall, "an attempt");
            made += 1;
            let whole = clock.now() >= repaired;
            if made == 1 {
                clock.advance(REGISTRY_ACCESS_DEADLINE + std::time::Duration::from_millis(100));
            }
            if whole {
                Ok(made)
            } else {
                Err(attempt_failed(made))
            }
        },
    );
    contained(wall, "the final attempt");
    assert_eq!(
        result.expect("the final attempt, after the deadline, meets the repaired store"),
        2,
        "the first attempt read the store before its repair; the second is the final one"
    );
    assert_eq!(
        contended_attempts(&key),
        1,
        "one failure, answered `Attempt`"
    );
}

pub(super) fn run_contended_attempts_counts_exactly_the_attempt_answers() {
    let (_tree, key) = contract_key("registry-access-counted");
    let clock = super::RegistryClock::hold(&key);
    let wall = crate::util::test_ambient::instant_now();
    let mut answers = [Again::Attempt, Again::Attempt, Again::Return].into_iter();
    let mut made = 0_u32;
    let result: Result<(), _> = tolerant_registry_access(
        &key,
        RegistryHold::Unheld,
        &mut clock_pause(&clock, wall),
        &mut || answers.next().unwrap_or(Again::Return),
        &mut || {
            contained(wall, "an attempt");
            made += 1;
            Err(attempt_failed(made))
        },
    );
    contained(wall, "the third failure");
    match result {
        Err(UpstrokeError::Git { message }) => assert_eq!(message, "attempt 3 failed"),
        other => panic!("the third failure is returned as it was: {other:?}"),
    }
    assert_eq!((made, contended_attempts(&key)), (3, 2));
}

pub(super) fn run_a_veto_that_blocks_past_the_deadline_is_followed_by_the_final_attempt_alone() {
    let (_tree, key) = contract_key("registry-access-slow-veto");
    let clock = super::RegistryClock::hold(&key);
    let wall = crate::util::test_ambient::instant_now();
    let blocked = REGISTRY_ACCESS_DEADLINE + std::time::Duration::from_millis(100);
    let mut made = 0_u32;
    let mut began: Vec<std::time::Instant> = Vec::new();
    let started = clock.now();
    let result: Result<(), _> = tolerant_registry_access(
        &key,
        RegistryHold::Unheld,
        &mut clock_pause(&clock, wall),
        &mut || {
            contained(wall, "a veto");
            clock.advance(blocked);
            Again::Attempt
        },
        &mut || {
            contained(wall, "an attempt");
            made += 1;
            began.push(clock.now());
            Err(attempt_failed(made))
        },
    );
    let took = clock.now().saturating_duration_since(started);
    contained(wall, "the refusal");
    let message = registry_refusal(result, "an access whose veto blocked past its deadline");
    assert_eq!(
        made, 2,
        "the final attempt after the veto, and none after it"
    );
    assert!(
        began
            .get(1)
            .is_some_and(|second| *second >= started + REGISTRY_ACCESS_DEADLINE),
        "the final attempt began after the deadline: {began:?}"
    );
    assert!(
        took >= blocked + blocked,
        "it returned after the final attempt's veto: {took:?}"
    );
    assert!(message.contains("2 attempt(s)"), "{message}");
}

pub(super) fn run_r_x_held_alone_refuses_a_shared_access_with_no_attempt_and_passes_an_unheld_one()
{
    let (_tree, key) = contract_key("registry-access-rx");
    let clock = super::RegistryClock::hold(&key);
    let wall = crate::util::test_ambient::instant_now();
    let bound = std::time::Duration::from_secs(60);
    for (holder_alone, hold) in [
        (true, RegistryHold::Shared),
        (true, RegistryHold::Unheld),
        (false, RegistryHold::Shared),
        (false, RegistryHold::Exclusive),
    ] {
        let lock = registry_lock_of(&key);
        let (held, holding) = std::sync::mpsc::channel::<()>();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            if holder_alone {
                let _held = lock
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let _ = held.send(());
                let _ = released.recv_timeout(bound);
            } else {
                let _held = lock
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let _ = held.send(());
                let _ = released.recv_timeout(bound);
            }
        });
        holding
            .recv_timeout(bound)
            .expect("the other thread holds R-X");
        let mut made = 0_u32;
        let started = clock.now();
        let result = tolerant_registry_access(
            &key,
            hold,
            &mut clock_pause(&clock, wall),
            &mut || Again::Attempt,
            &mut || {
                contained(wall, "an attempt");
                made += 1;
                Ok(made)
            },
        );
        let took = clock.now().saturating_duration_since(started);
        let _ = release.send(());
        holder.join().expect("the holder thread");
        contained(wall, "a case");
        let waits = match hold {
            RegistryHold::Unheld => false,
            RegistryHold::Shared => holder_alone,
            RegistryHold::Exclusive => true,
        };
        if waits {
            let message = registry_refusal(
                result,
                &format!("a {hold:?} access beside R-X held (alone: {holder_alone})"),
            );
            assert_eq!(made, 0, "{hold:?}: no attempt ran");
            assert!(
                message.contains("no attempt ran")
                    && message.contains(&format!("{REGISTRY_ACCESS_DEADLINE:?}")),
                "{message}"
            );
            assert!(took >= REGISTRY_ACCESS_DEADLINE, "{hold:?}: {took:?}");
        } else {
            assert_eq!(
                took,
                std::time::Duration::ZERO,
                "{hold:?} (holder alone: {holder_alone}) asked for no wait on its clock; the \
                 access returned {result:?}"
            );
            assert_eq!(
                result.expect("the access runs beside the holder"),
                1,
                "{hold:?} (holder alone: {holder_alone})"
            );
            assert!(
                took < REGISTRY_ACCESS_DEADLINE,
                "{hold:?} (holder alone: {holder_alone}) did not wait: {took:?}"
            );
        }
    }
}
