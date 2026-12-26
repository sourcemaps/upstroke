#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

/// **Defect 2, the discarded cleanup result.** A removal the helper could
/// not perform must not be swallowed into a fixture that is not fresh.
///
/// Unix-only because the failure has to be arranged: an empty child at
/// `0o000` ([`PlantedRoot::lock_a_child`]) makes `remove_dir_all` fail with
/// `EACCES` when it opens the child. At `d724fb16` `let _ =` discarded
/// exactly that error and the following `create_dir_all` succeeded over the
/// surviving directory, so the helper handed back a root still holding
/// another holder's child and said nothing. Here the removal does not happen
/// at all, so there is no result to discard: the root is a new one and it is
/// empty.
#[cfg(unix)]
#[test]
fn a_removal_the_helper_cannot_perform_never_becomes_a_fixture_that_is_not_fresh() {
    let tag = format!("undeletable-{}", crate::ulid::ulid());
    let mut planted = PlantedRoot::at(the_root_the_old_helper_would_have_taken(&tag));
    let child = planted.lock_a_child("undeletable-child");

    let tree = scratch(&tag);

    let entries: Vec<PathBuf> = fs::read_dir(tree.path())
        .expect("the fixture root is readable")
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert!(
        entries.is_empty(),
        "a fresh fixture has nothing in it, and this one holds {entries:?} -- a removal that \
         failed was discarded and the fixture is another holder's directory"
    );
    assert!(
        child.is_dir(),
        "the other holder's child was removed by a fixture with no claim on it"
    );
}
/// **Defect 4, the tree nothing reclaimed.** The root is gone when the
/// guard drops -- on the normal return, and on the unwind a failing
/// assertion raises.
///
/// At `d724fb16` `scratch` returned a bare `PathBuf` and no path in the
/// program removed it: both halves fail there. The unwinding half is the
/// one that matters for the measurement in this row, because a suite leaks
/// a directory per *failing* fixture and those are the runs a developer
/// repeats.
///
/// The unwinding half acquires its tree **before** the closure and moves
/// the guard in, so the closure owns it when the panic starts and the
/// unwind is what drops it. The path is read off the guard first, so
/// nothing has to carry it back out. It also keeps a refused acquisition
/// loud: that panic starts outside `catch_unwind` and fails this test,
/// where inside it would be caught as if it were the unwind under test.
#[test]
fn the_scratch_tree_is_reclaimed_on_both_exits() {
    let normal = {
        let tree = scratch("reclaimed-normally");
        let path = tree.path().to_path_buf();
        assert!(path.is_dir(), "the fixture exists while its guard is held");
        path
    };
    assert!(
        scratch_tree::proves_absent(&normal),
        "the fixture survived its guard's normal drop: {}",
        normal.display()
    );

    let tree = scratch("reclaimed-while-unwinding");
    let unwinding = tree.path().to_path_buf();
    assert!(
        unwinding.is_dir(),
        "the fixture exists while its guard is held"
    );
    let outcome = std::panic::catch_unwind(move || {
        let _held = tree;
        panic!("the assertion a fixture is abandoned by");
    });
    assert!(outcome.is_err(), "the witness has to actually unwind");
    assert!(
        scratch_tree::proves_absent(&unwinding),
        "the fixture survived an unwind, which is the run a leak is measured on: {}",
        unwinding.display()
    );
}
/// A refusal is loud.
///
/// If `acquire` refused and [`scratch`] answered with anything a test could
/// go on using, every fixture in this suite would become a gate that cannot
/// fail: the test would run against a directory it does not own, or against
/// none, and pass. `scratch_with` exists for this witness alone -- the
/// suite reaches [`scratch`] -- and the assertion is on the panic's own
/// message, so a refusal names the tag and the arm it refused on.
#[test]
fn a_refused_acquisition_panics_and_names_what_it_refused() {
    fn always_occupied(
        parent: &Path,
        tag: &str,
    ) -> Result<ScratchTree, scratch_tree::ScratchAcquireRefusal> {
        Err(scratch_tree::ScratchAcquireRefusal::Occupied {
            root: parent.join(tag),
        })
    }

    let outcome =
        std::panic::catch_unwind(|| scratch_with(always_occupied, "a-refusal-is-not-a-fixture"));
    let payload = outcome.expect_err("a refused acquisition must not return a usable tree");
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or_default()
        .to_owned();
    assert!(
        message.contains("a-refusal-is-not-a-fixture"),
        "the panic must name the tag that could not be acquired: {message}"
    );
    assert!(
        message.contains("Occupied"),
        "and the refusal it got: {message}"
    );
}
#[test]
fn agent_authored_files_land_outside_the_workspace() {
    // The whole point of the split: a reviewer with read access to the
    // repo has no path to the implementer's transcript.
    let tree = scratch("split");
    let root = tree.path();
    let paths = paths_in(root, "RUN1");
    paths.create().expect("create");

    let repo = root.join("repo");
    for private in [
        paths.transcripts(),
        paths.reviews(),
        paths.settings(),
        paths.gates(),
        paths.gate_worktrees(),
    ] {
        assert!(private.is_dir(), "{} should exist", private.display());
        assert!(
            !private.starts_with(&repo),
            "{} must not be inside the workspace",
            private.display()
        );
    }
    for public in [paths.questions(), paths.answers(), paths.artifacts()] {
        assert!(
            public.starts_with(&repo),
            "ops surface stays beside the repo"
        );
    }
    assert_eq!(
        paths.events(),
        repo.join(".upstroke/runs/RUN1/events.jsonl")
    );
}
#[test]
fn the_private_fallback_is_never_the_workspace() {
    // No HOME is a bad day, not a reason to quietly put transcripts back
    // where an agent can read them.
    let root = default_private_root();
    assert!(
        root.ends_with(".upstroke") || root.ends_with("upstroke"),
        "{root:?}"
    );
    assert!(root.is_absolute(), "{root:?}");
}
#[test]
fn runs_list_chronologically_and_resolve_by_prefix() {
    let tree = scratch("discover");
    let root = tree.path();
    let repo = root.join("repo");
    for id in ["01AAA", "01BBB", "01BCC"] {
        commit_run(&repo, id);
    }
    assert_eq!(list_runs(&repo), ["01AAA", "01BBB", "01BCC"]);
    assert_eq!(latest_run(&repo).as_deref(), Some("01BCC"));

    assert_eq!(resolve_run_id(&repo, "01AAA").expect("exact"), "01AAA");
    assert_eq!(resolve_run_id(&repo, "01A").expect("prefix"), "01AAA");
    assert_eq!(
        resolve_run_id(&repo, "01bcc").expect("case-insensitive"),
        "01BCC"
    );

    let err = resolve_run_id(&repo, "01B").expect_err("ambiguous");
    assert!(err.to_string().contains("matches 2 runs"), "got: {err}");
    let err = resolve_run_id(&repo, "02").expect_err("no match");
    assert!(err.to_string().contains("known runs"), "got: {err}");
}
#[test]
fn an_empty_repo_names_where_it_looked() {
    let tree = scratch("norun");
    let root = tree.path();
    let err = resolve_run_id(&root.join("repo"), "01A").expect_err("nothing to resume");
    assert!(err.to_string().contains("no runs found"), "got: {err}");
}
#[test]
fn a_run_can_only_be_held_once_at_a_time() {
    let tree = scratch("lock");
    let root = tree.path();
    let paths = paths_in(root, "RUN1");
    paths.create().expect("create");

    assert!(
        !is_running(&paths.public),
        "nothing holds a run that never started"
    );
    let held = RunLock::acquire(&paths.public).expect("first acquire");
    assert!(is_running(&paths.public), "status can see the run is live");

    // This one is `claims`, not the OS: `fcntl` locks belong to the process,
    // so both of these would succeed if the file were the only guard.
    // Cross-process exclusion — the property that actually matters — is
    // `a_second_process_is_refused_the_run_lock` below.
    let err = RunLock::acquire(&paths.public).expect_err("a second engine is refused");
    assert!(
        err.to_string().contains("already driving run"),
        "got: {err}"
    );

    // A refusal that failed still leaves the run exactly as claimed as it
    // was — a bookkeeping slip here would either free a live run or strand
    // a dead one.
    assert!(
        is_running(&paths.public),
        "the failed acquire changed nothing"
    );

    // Dropping releases it — which is also what a crash does, so resume
    // never has to clear a stale marker by hand.
    drop(held);
    assert!(!is_running(&paths.public));
    RunLock::acquire(&paths.public).expect("re-acquire after release");
}
#[cfg(unix)]
#[test]
fn same_process_handoff_closes_old_descriptor_before_publishing_claim_free() {
    let tree = scratch("orderedhandoff");
    let root = tree.path();
    let paths = paths_in(root, "RUN1");
    paths.create().expect("create");
    let mut held = RunLock::acquire(&paths.public).expect("first acquire");

    held.release_file_then(|| {
        let file = File::open(lock_file(&paths.public)).expect("inspect released lock");
        assert!(
            matches!(imp::holder(&file), Holder::Nobody),
            "the old descriptor must already be closed"
        );
        let error = RunLock::acquire(&paths.public)
            .expect_err("the in-process claim stays published until after close");
        assert!(error.to_string().contains("already driving run"), "{error}");
    });

    let replacement = RunLock::acquire(&paths.public).expect("handoff after ordered release");
    drop(replacement);
}
#[cfg(unix)]
#[test]
fn cleanup_lease_failure_closes_primary_before_releasing_claim() {
    let tree = scratch("cleanupfailurehandoff");
    let root = tree.path();
    let paths = paths_in(root, "RUN1");
    paths.create().expect("create");
    let mut held = RunLock::acquire(&paths.public).expect("primary acquired");
    let file = held._file.take();
    let claim = held.claim.clone();

    // This is the exact rollback primitive used when cleanup::take fails.
    // The callback is a deterministic observation point between closing
    // the POSIX descriptor and publishing the same-process claim as free.
    release_claim_after_file(file, &claim, || {
        let file = File::open(lock_file(&paths.public)).expect("inspect primary lock");
        assert!(matches!(imp::holder(&file), Holder::Nobody));
        RunLock::acquire(&paths.public)
            .expect_err("claim cannot be reused until the old descriptor is closed");
    });

    let replacement = RunLock::acquire(&paths.public).expect("clean rollback handoff");
    drop(replacement);
    drop(held);
}
#[test]
fn a_run_lock_remains_send_even_though_its_cleanup_scope_is_thread_local() {
    fn assert_send<T: Send>() {}
    assert_send::<RunLock>();
}
#[test]
fn the_lock_answers_at_once_rather_than_waiting_to_be_sure() {
    // There was a 500ms contention grace here, and it was paid in full
    // exactly when the answer was yes: a live engine never lets go, so the
    // retry loop always ran to the deadline. Every `upstroke status` and
    // `upstroke answer` against a working run paid it, and `--follow` paid it
    // once per idle poll until it was given a cheaper question to ask.
    //
    // The grace existed to disbelieve a `fork` window. The primitive now
    // rules that out outright, so there is nothing left to wait for.
    let tree = scratch("prompt");
    let root = tree.path();
    let paths = paths_in(root, "RUN1");
    paths.create().expect("create");
    let _held = RunLock::acquire(&paths.public).expect("acquire");

    let mut probe_durations = [Duration::ZERO; 20];
    let started = crate::util::test_ambient::instant_now();
    for duration in &mut probe_durations {
        let probe_started = crate::util::test_ambient::instant_now();
        let running = is_running(&paths.public);
        *duration = probe_started.elapsed();
        assert!(running);
    }
    let waited = started.elapsed();
    assert_run_lock_probe_time(waited, &probe_durations);
}
#[track_caller]
fn assert_run_lock_probe_time(waited: Duration, probe_durations: &[Duration; 20]) {
    assert!(
        waited < Duration::from_millis(100),
        "twenty probes of a live run took {waited:?} — something is waiting again. \
         Individual probe times in order were {probe_durations:?}"
    );
}
#[test]
fn the_run_lock_probe_failure_reports_each_duration() {
    let probe_durations = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 135, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
    ]
    .map(Duration::from_millis);
    let payload = std::panic::catch_unwind(|| {
        assert_run_lock_probe_time(Duration::from_millis(325), &probe_durations);
    })
    .expect_err("the timing assertion must reject 325 ms");
    let failure = payload
        .downcast_ref::<String>()
        .expect("the timing assertion must emit a formatted diagnostic");

    assert!(
        failure.ends_with(concat!(
            "[1ms, 2ms, 3ms, 4ms, 5ms, 6ms, 7ms, 8ms, 9ms, 135ms, ",
            "10ms, 11ms, 12ms, 13ms, 14ms, 15ms, 16ms, 17ms, 18ms, 19ms]"
        )),
        "{failure}"
    );
}
/// The production adapter with an error return armed at one `(site, phase)`:
/// the harness records the phase first, as the funnel's own hook call does,
/// and the armed coordinate answers [`Injection::Error`].
pub(super) struct FailingAt {
    pub(super) inner: HarnessHooks,
    pub(super) at: (EffectSiteId, HookPhase),
}
impl RunDirHooks for FailingAt {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        let answered = self.inner.hook(site, phase);
        if (site, phase) == self.at {
            Injection::Error
        } else {
            answered
        }
    }

    fn durability_ledger(&self) -> DurabilityLedger {
        self.inner.durability_ledger()
    }
}
#[test]
fn a_fault_before_the_worktree_lock_file_is_created_leaves_nothing_and_the_next_acquisition_creates_it()
 {
    a_fault_at_the_worktree_lease_converges_on_the_next_acquisition(
        LockSite::CreateWorktreeLockFile,
        HookPhase::Before,
        "lease-fault-create-before",
    );
}
#[test]
fn a_fault_after_the_worktree_lock_file_is_created_leaves_it_unheld_and_the_next_acquisition_adopts_it()
 {
    a_fault_at_the_worktree_lease_converges_on_the_next_acquisition(
        LockSite::CreateWorktreeLockFile,
        HookPhase::After,
        "lease-fault-create-after",
    );
}
#[test]
fn a_fault_before_the_worktree_lease_is_taken_leaves_no_hold_and_the_next_acquisition_takes_it() {
    a_fault_at_the_worktree_lease_converges_on_the_next_acquisition(
        LockSite::AcquireWorktree,
        HookPhase::Before,
        "lease-fault-acquire-before",
    );
}
#[test]
fn a_lock_the_os_will_not_report_on_is_not_a_free_lock() {
    // No filesystem CI runs on returns `ENOLCK`, so the decision is checked
    // where it is made. A lock the OS declines to report on must not come
    // back as "nobody is running", because that is the reading that tells
    // an operator to resume a run that is still in flight.
    let unknown = Holder::Unknown(io::Error::from_raw_os_error(ENOLCK_LIKE));
    assert!(
        !matches!(unknown, Holder::Nobody),
        "an error is not an answer"
    );
}
/// Any errno at all; the value is not what is under test.
const ENOLCK_LIKE: i32 = 37;
#[test]
fn an_exact_match_resolves_to_the_name_on_disk() {
    // The comparison is case-insensitive, so the answer has to be the
    // directory that actually exists: on a case-sensitive filesystem the
    // uppercased input names nothing, and every caller joins this id onto
    // a path.
    let tree = scratch("ondisk");
    let root = tree.path();
    let repo = root.join("repo");
    commit_run(&repo, "01AbCd");

    assert_eq!(resolve_run_id(&repo, "01abcd").expect("exact"), "01AbCd");
    assert_eq!(resolve_run_id(&repo, "01AB").expect("prefix"), "01AbCd");
}
/// How long a lease observed after its holder's release -- or a sentinel end
/// observed after this process's copy of it is closed -- may keep reading
/// held before the observation fails: a sibling's fork-to-exec window is
/// milliseconds, so this is ten thousand times the hold it tolerates, and it
/// is paid only by a failing run.
#[cfg(unix)]
pub(super) const LEASE_RELEASE_BOUND: Duration = Duration::from_secs(20);
/// What [`lease_released_within`] reports when the lease still read held at
/// the end of its bound: the bound, the time actually waited and how many
/// observations found it held, which is what tells a hold that never cleared
/// from one observed at a single instant.
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
pub(super) struct LeaseHeldPastBound {
    pub(super) bound: Duration,
    pub(super) waited: Duration,
    pub(super) observations: u32,
}
#[cfg(unix)]
impl std::fmt::Display for LeaseHeldPastBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the run's cleanup.lock was still held after the full {:?} bound, every one of {} \
             observations over {:?} finding it held",
            self.bound, self.observations, self.waited
        )
    }
}
/// Observe the run's cleanup lease every 50 ms until it reads free or
/// `bound` runs out: how long that took and how many observations it was, or
/// the report of a hold that outlasted the bound. The observation is
/// `observe_cleanup_hold`, production's own read. `on_held` runs after each
/// observation that found the lease held, with that observation's number
/// and before the bound is checked: it is how a test releases a holder only
/// once this observation has seen it, so that the order -- held, released,
/// free -- is acknowledged by the observation rather than timed. Each rest
/// between two observations is one `nanosleep`, capped at what is left of
/// the bound and never made again ([`rest_within`]): `std::thread::sleep`
/// made a refused rest again inside itself, and the wait never came back to
/// its bound (`PR320-R6-REG-001`,
/// `a_lease_wait_whose_every_rest_is_refused_returns_at_its_bound`).
#[cfg(unix)]
pub(super) fn lease_released_within(
    public: &Path,
    bound: Duration,
    on_held: &mut dyn FnMut(u32),
) -> Result<(Duration, u32), LeaseHeldPastBound> {
    let started = crate::util::test_ambient::instant_now();
    let mut observations = 0_u32;
    loop {
        observations += 1;
        if !observe_cleanup_hold(public, &mut NoHooks) {
            return Ok((started.elapsed(), observations));
        }
        on_held(observations);
        let waited = started.elapsed();
        if waited >= bound {
            return Err(LeaseHeldPastBound {
                bound,
                waited,
                observations,
            });
        }
        rest_within(
            Duration::from_millis(50),
            bound.saturating_sub(started.elapsed()),
        );
    }
}
/// Every descriptor of this process open on the file at `path`, by the
/// identity of what it is open on -- device and inode -- and never by number.
/// The listing is `/dev/fd`, and the lookup asks the kernel through each
/// listed number itself, `fstat`, for the identity of what that number is
/// open on ([`identity_of_the_descriptor`]), against the target's from a
/// `stat` of its path ([`identity_at`]), the two compared field by field.
/// The lookup owns nothing and has no precondition: a number closed between
/// the listing and its lookup answers `EBADF` and is skipped
/// (`a_descriptor_closed_between_the_listing_and_its_lookup_is_skipped_by_the_identity_scan`
/// constructs that window), any other answer than an identity fails the scan
/// with the number and the error -- a metadata read that failed is neither an
/// absent descriptor nor a present one, and a scan that read it as absent
/// would prove a release that never happened
/// (`a_lookup_that_fails_on_a_listed_descriptor_fails_the_identity_scan_instead_of_reading_absence`)
/// -- and the scan opens and closes nothing, so no lock this process holds
/// on a file it visits is touched. Not a `stat` of
/// the `/dev/fd` entry, which was this fn's lookup before: on macOS that
/// answers no open file's identity -- the native run of `1a1734cf` read an
/// empty scan through it while the hold was open -- and on Linux it is a
/// path operation on an entry another thread's close removes. A number
/// closed by a drop is the next number any
/// thread of this process opens, so a number that reads open is no evidence
/// that the file it used to name is still held, and a number that reads
/// closed is no evidence that nothing else of this process holds that file
/// (`a_lease_descriptors_number_reused_by_an_unrelated_file_is_not_read_as_the_lease_still_open`);
/// one reused for another file has that file's identity and is not counted.
/// Sorted.
#[cfg(unix)]
pub(super) fn descriptors_open_on(path: &Path) -> Vec<libc::c_int> {
    descriptors_open_on_observing(path, &mut |_| {})
}
/// [`descriptors_open_on`], with `on_listed` run for each number after it is
/// listed and before it is looked up: the seam through which a test closes a
/// listed number inside that window.
#[cfg(unix)]
pub(super) fn descriptors_open_on_observing(
    path: &Path,
    on_listed: &mut dyn FnMut(libc::c_int),
) -> Vec<libc::c_int> {
    descriptors_open_on_with(path, on_listed, &identity_of_the_descriptor)
}
/// [`descriptors_open_on_observing`] with `lookup` in place of
/// [`identity_of_the_descriptor`]: the seam through which the scan's reading
/// of a lookup's three answers -- an identity, a number not open, a read
/// that failed -- is driven with answers a test chooses.
#[cfg(unix)]
pub(super) fn descriptors_open_on_with(
    path: &Path,
    on_listed: &mut dyn FnMut(libc::c_int),
    lookup: &dyn Fn(libc::c_int) -> std::io::Result<Option<libc::stat>>,
) -> Vec<libc::c_int> {
    let target = identity_at(path).expect("the file whose descriptors are counted exists");
    let mut open = Vec::new();
    for entry in
        fs::read_dir("/dev/fd").expect("list this process's descriptor table through /dev/fd")
    {
        let entry = entry.expect("an entry of /dev/fd");
        let Ok(number) = entry.file_name().to_string_lossy().parse::<libc::c_int>() else {
            continue;
        };
        on_listed(number);
        match lookup(number) {
            Ok(Some(identity)) => {
                if identity.st_dev == target.st_dev && identity.st_ino == target.st_ino {
                    open.push(number);
                }
            }
            // Closed between the listing and the lookup: nothing is open there.
            Ok(None) => {}
            Err(error) => panic!(
                "the identity of descriptor {number} could not be read: {error}; a metadata read \
                 that failed is neither an absent descriptor nor a present one, and the scan \
                 does not answer through it"
            ),
        }
    }
    open.sort_unstable();
    open
}
/// The identity of the file at `path`, its `stat`, or the error: what
/// [`descriptors_open_on`] compares each descriptor's identity against, read
/// into the same struct so that the comparison is field by field.
#[cfg(unix)]
pub(super) fn identity_at(path: &Path) -> std::io::Result<libc::stat> {
    use std::os::unix::ffi::OsStrExt as _;

    let path = std::ffi::CString::new(path.as_os_str().as_bytes())
        .expect("a path this module made carries no interior NUL");
    let mut identity = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `stat` reads the NUL-terminated path and writes one `stat`
    // through the pointer; both live for the call.
    if unsafe { libc::stat(path.as_ptr(), identity.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `stat` answered 0, so it wrote the whole struct.
    Ok(unsafe { identity.assume_init() })
}
/// The identity of what `number` is open on, its `fstat`, asked of the
/// kernel through the number itself: `Ok(None)` for a number that is not
/// open (`EBADF`, the one answer that means absence), and the error for any
/// other failed read, which means neither absence nor identity and is the
/// caller's to fail on -- an I/O or permission failure of the read is not a
/// closed descriptor, and no retry is made. The call takes no ownership of
/// the number and has no precondition on it: a number closed since it was
/// listed is answered, not read through, and one closed and reused answers
/// the new file's identity. Nothing is opened or closed, so no lock this
/// process holds is touched -- which a lookup that opened or duplicated the
/// entry and then closed what it opened could not say, closing any
/// descriptor of a file releasing every record lock the process holds on it.
/// The reading of the call's answer is [`identity_answered_by`]'s, with
/// `fstat` as the call.
#[cfg(unix)]
pub(super) fn identity_of_the_descriptor(
    number: libc::c_int,
) -> std::io::Result<Option<libc::stat>> {
    // SAFETY: the call is `fstat` itself, which keeps the seam's contract:
    // it takes the number by value and writes one `stat` through the
    // pointer, which the seam keeps alive for the call, when it answers 0,
    // and nothing that is read otherwise. The closure is inside this block,
    // so the call is made under it.
    unsafe { identity_answered_by(number, |number, identity| libc::fstat(number, identity)) }
}
/// [`identity_of_the_descriptor`] with `call` in place of `fstat`: the one
/// place the call's answer is read -- zero, and the struct it wrote, is the
/// identity; nonzero, and the errno it left, is `EBADF` for a number not
/// open and the error for anything else -- so that a test drives the
/// reading with a call that fails as it chooses, which no policy can make
/// the real call do in the suite's shared process
/// (`a_failed_identity_call_is_read_at_the_call_ebadf_as_absence_and_any_other_errno_as_the_error`;
/// `PR320-R4-MAIN-004`, `PR320-R4-REG-004`).
///
/// # Safety
///
/// `call` answers as `fstat` answers: 0 only after writing the whole
/// `stat` through the pointer, and nonzero with errno set, having written
/// nothing that is read.
///
/// # Errors
///
/// The call's, for any errno but `EBADF`.
#[cfg(unix)]
pub(super) unsafe fn identity_answered_by(
    number: libc::c_int,
    mut call: impl FnMut(libc::c_int, *mut libc::stat) -> libc::c_int,
) -> std::io::Result<Option<libc::stat>> {
    let mut identity = std::mem::MaybeUninit::<libc::stat>::uninit();
    if call(number, identity.as_mut_ptr()) != 0 {
        let error = std::io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::EBADF) {
            Ok(None)
        } else {
            Err(error)
        };
    }
    // SAFETY: the call answered 0, so it wrote the whole struct, which is
    // what the caller promised of it.
    Ok(Some(unsafe { identity.assume_init() }))
}
/// When [`sentinel_closed_within`] observes no EOF within its bound, it
/// reports the bound, the time waited, the number of read timeouts and
/// whether the last read returned EOF late (`eof_late`).
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
pub(super) struct SentinelHeldPastBound {
    pub(super) bound: Duration,
    pub(super) waited: Duration,
    pub(super) observations: u32,
    /// The last read answered EOF only after the bound had passed
    /// (`PR320-R8-SENTINEL-READER-ACCEPTS-A-LATE-EOF`).
    pub(super) eof_late: bool,
}
#[cfg(unix)]
impl std::fmt::Display for SentinelHeldPastBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.eof_late {
            return write!(
                f,
                "the sentinel answered EOF only after the full {:?} bound, {:?} in, after {} \
                 reads finding a copy open: a close read after the bound is not one within it",
                self.bound, self.waited, self.observations
            );
        }
        write!(
            f,
            "a copy of the sentinel was still open after the full {:?} bound, every one of {} \
             reads over {:?} finding one",
            self.bound, self.observations, self.waited
        )
    }
}
/// Read `observer`, this process's end of a [`sentinel_pair`], every 50 ms --
/// its read timeout, set when the pair was made -- until it answers EOF or
/// `bound` runs out. On timely EOF, return the elapsed time and read count.
/// Otherwise return [`SentinelHeldPastBound`].
///
/// The lock protocol controls both ends of the pair. Holders drop their
/// sender descriptors without shutting down writes, so EOF proves that
/// every sender copy has closed. Test controls that call
/// `shutdown(Shutdown::Write)` force EOF even while a duplicate remains open.
///
/// A sibling fork can inherit a copy of the sender just as it does the lease,
/// which is why the read is observed within the bound the lease observations
/// use and never at one instant. `on_held` runs after each read that found a
/// copy open, with that read's number and before the bound is checked: how a
/// test releases a holder only once this observation has seen its copy, so
/// that held, released, EOF is an order the observation acknowledged rather
/// than one a timer arranged. A read a handled signal ended before its
/// timeout (`Interrupted`) observed nothing -- neither a copy open nor EOF --
/// so it is neither counted nor acknowledged; the bound, absolute from the
/// start, decides whether the read is made again, and no interruption
/// restarts it (`PR320-R3-MAIN-005`). EOF counts as timely only if the clock
/// is still within the bound when the read returns. A read can outlast the
/// bound because it uses the socket's timeout. The reader reports such an
/// EOF as late (`eof_late`). Previously the bound was checked only after a
/// read that found a copy open (`PR320-R8-SENTINEL-READER-ACCEPTS-A-LATE-EOF`,
/// `a_sentinel_eof_read_after_the_bound_on_a_real_socket_is_refused`). On
/// Linux a report is paired by the caller with the fork under test's own
/// table ([`sentinel_attribution`]), which says whose copy it was. Any
/// reader, so that the answers a socket gives -- EOF, a timeout, an
/// interruption -- are driven in an order a test chooses
/// (`an_interrupted_sentinel_read_is_made_again_within_the_same_bound`).
#[cfg(unix)]
pub(super) fn sentinel_closed_within(
    observer: &mut impl std::io::Read,
    bound: Duration,
    on_held: &mut dyn FnMut(u32),
) -> Result<(Duration, u32), SentinelHeldPastBound> {
    let started = crate::util::test_ambient::instant_now();
    let mut observations = 0_u32;
    let mut byte = [0_u8; 1];
    loop {
        match observer.read(&mut byte) {
            Ok(0) => {
                let waited = started.elapsed();
                if waited >= bound {
                    return Err(SentinelHeldPastBound {
                        bound,
                        waited,
                        observations,
                        eof_late: true,
                    });
                }
                return Ok((waited, observations + 1));
            }
            Ok(_) => panic!("nothing writes to a sentinel, yet a read answered bytes"),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                let waited = started.elapsed();
                if waited >= bound {
                    return Err(SentinelHeldPastBound {
                        bound,
                        waited,
                        observations,
                        eof_late: false,
                    });
                }
                continue;
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut =>
            {
                observations += 1;
            }
            Err(error) => panic!("read the sentinel: {error}"),
        }
        on_held(observations);
        let waited = started.elapsed();
        if waited >= bound {
            return Err(SentinelHeldPastBound {
                bound,
                waited,
                observations,
                eof_late: false,
            });
        }
    }
}
/// The identity a fork's table is searched for when a sentinel read has not
/// answered EOF within its bound: on Linux the `/proc` link of this process's
/// descriptor, `socket:[<inode>]` for a socket end, read while the descriptor
/// is still open.
#[cfg(target_os = "linux")]
pub(super) fn sentinel_identity(number: libc::c_int) -> std::ffi::OsString {
    std::fs::read_link(format!("/proc/self/fd/{number}"))
        .expect("this process's own descriptor has a /proc entry")
        .into_os_string()
}
/// On the Unixes without `/proc`, nothing here can name whose copy it is:
/// the identity is that statement, carried as a value so that a test binds
/// and passes it exactly as it does the Linux one.
#[cfg(all(unix, not(target_os = "linux")))]
pub(super) struct SentinelIdentityUnreadable;
/// See [`SentinelIdentityUnreadable`].
#[cfg(all(unix, not(target_os = "linux")))]
pub(super) fn sentinel_identity(_number: libc::c_int) -> SentinelIdentityUnreadable {
    SentinelIdentityUnreadable
}
/// Whose copy a sentinel read that has not answered EOF is reading, as far as
/// the platform can say: on Linux the fork under test's `/proc` table either
/// holds a descriptor with the sentinel's identity or it does not, and the
/// answer attributes the copy to that fork or explicitly to another process
/// of this test binary -- a sibling's fork window -- rather than to whichever
/// child the test happened to make.
#[cfg(target_os = "linux")]
pub(super) fn sentinel_attribution(holder: libc::pid_t, sentinel: &std::ffi::OsStr) -> String {
    let table = match std::fs::read_dir(format!("/proc/{holder}/fd")) {
        Ok(entries) => entries,
        Err(error) => return format!("fork {holder}'s table could not be read: {error}"),
    };
    let mut holds = false;
    for entry in table {
        let Ok(entry) = entry else {
            return format!("fork {holder}'s table could not be listed to its end");
        };
        if std::fs::read_link(entry.path()).is_ok_and(|link| link.as_os_str() == sentinel) {
            holds = true;
        }
    }
    if holds {
        format!("fork {holder}'s table holds a copy of the sentinel {sentinel:?}")
    } else {
        format!(
            "fork {holder}'s table holds no copy of the sentinel {sentinel:?}: the copy still open \
             belongs to another process of this test binary, a fork made while the sentinel was \
             open"
        )
    }
}
/// On the Unixes without `/proc`, nothing here can name whose copy it is.
#[cfg(all(unix, not(target_os = "linux")))]
pub(super) fn sentinel_attribution(
    holder: libc::pid_t,
    _sentinel: &SentinelIdentityUnreadable,
) -> String {
    format!("whether fork {holder} holds a copy cannot be read on this platform")
}
/// On Linux, the fork under test's own descriptor table, read from `/proc`:
/// exactly stdio, its lease copy and its socket end, the lease entry naming
/// `cleanup.lock`. The child-specific proof of what the fork holds, which no
/// read of a sentinel from this process can be. In the lock protocol, EOF
/// reflects the last sender copy closing across all processes.
#[cfg(target_os = "linux")]
pub(super) fn assert_the_forks_table_is_stdio_the_lease_and_its_socket(
    holder: libc::pid_t,
    lease_number: libc::c_int,
    socket_number: libc::c_int,
    under: &str,
) {
    let mut entries: Vec<(libc::c_int, PathBuf)> = std::fs::read_dir(format!("/proc/{holder}/fd"))
        .expect("the child's descriptor table")
        .map(|entry| {
            let entry = entry.expect("an entry of the table");
            let number = entry
                .file_name()
                .to_string_lossy()
                .parse()
                .expect("a descriptor number");
            (number, std::fs::read_link(entry.path()).unwrap_or_default())
        })
        .collect();
    entries.sort();
    let numbers: Vec<libc::c_int> = entries.iter().map(|(number, _)| *number).collect();
    let mut expected = vec![0, 1, 2, lease_number, socket_number];
    expected.sort_unstable();
    assert_eq!(
        numbers, expected,
        "{under}: the child's table is stdio, the lease copy and the socket: {entries:?}"
    );
    let lease_target = &entries
        .iter()
        .find(|(number, _)| *number == lease_number)
        .expect("the lease entry")
        .1;
    assert!(
        lease_target.ends_with("cleanup.lock"),
        "{under}: the kept descriptor is the run's lease: {lease_target:?}"
    );
}

/// The warden's one line of word, `warden armed <group>` or `warden refused:
/// <why>`, read from `words` -- whose reads each wait at most their timeout
/// -- one read per turn, `deadline` looked at before every turn: before a
/// word a read completed is accepted, as well as before another read is
/// made. A read begun in time can return after the deadline, its timeout
/// being the socket's and not the caller's, and a word it completed then
/// came late and is refused, as a report complete only after its deadline
/// is (`read_report_within_by`); before, the word was accepted first and the
/// deadline looked at only before the next read (`PR320-R7-MAIN-001`,
/// `PR320-R7-REG-001`,
/// `a_warden_word_completed_after_the_deadline_on_a_real_socket_is_refused`).
/// The lines libtest itself writes first are skipped.
///
/// # Errors
///
/// No word by the deadline -- none said, or one complete only after it --
/// the warden's end closed with none, or a read that failed.
#[cfg(unix)]
pub(super) fn read_the_wardens_word_within(
    words: &mut impl std::io::Read,
    deadline: Instant,
) -> Result<String, String> {
    let mut text = Vec::new();
    let mut buffer = [0_u8; 256];
    loop {
        let word = String::from_utf8_lossy(&text)
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'))
            .find(|line| line.starts_with("warden "))
            .map(|word| word.trim_end().to_owned());
        if crate::util::test_ambient::instant_now() >= deadline {
            return Err(match word {
                Some(word) => {
                    format!("the warden's word was complete only after its deadline: {word}")
                }
                None => format!(
                    "the warden said nothing within {WARDEN_BOUND:?}: {}",
                    String::from_utf8_lossy(&text)
                ),
            });
        }
        if let Some(word) = word {
            return Ok(word);
        }
        match words.read(&mut buffer) {
            Ok(0) => {
                return Err(format!(
                    "the warden closed its end unsaid: {}",
                    String::from_utf8_lossy(&text)
                ));
            }
            Ok(count) => text.extend_from_slice(buffer.get(..count).unwrap_or_default()),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) => {}
            Err(error) => return Err(format!("the warden's word could not be read: {error}")),
        }
    }
}

/// A reader whose every read answers what `answer` says: the seam through
/// which the drain, the report read and the sentinel observation are driven
/// with the answers a pipe or a socket gives -- bytes, EOF, `WouldBlock`,
/// `TimedOut`, `Interrupted` -- in an order a test chooses, without a signal
/// or a policy to arrange them.
#[cfg(unix)]
struct Answering<F: FnMut(&mut [u8]) -> std::io::Result<usize>>(F);
#[cfg(unix)]
impl<F: FnMut(&mut [u8]) -> std::io::Result<usize>> std::io::Read for Answering<F> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        (self.0)(buffer)
    }
}

#[cfg(unix)]
pub(super) fn answering(
    answer: impl FnMut(&mut [u8]) -> std::io::Result<usize>,
) -> impl std::io::Read {
    Answering(answer)
}

/// The report read keeps one deadline across interruptions: a socket that
/// answers `Interrupted` to every read is asked again until the deadline,
/// which no answer restarts, and the read then fails with `TimedOut`
/// (`PR320-R3-MAIN-004`). `read_exact` would retry inside itself, each
/// retry a fresh socket timeout.
#[cfg(unix)]
pub(super) fn a_report_read_keeps_one_deadline_across_interruptions() {
    use crate::workspace_manager::fixture::read_report_within;

    let mut reads = 0_u32;
    let mut interrupted = Answering(|_: &mut [u8]| {
        reads += 1;
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
    });
    let bound = Duration::from_millis(100);
    let started = crate::util::test_ambient::instant_now();
    let error = read_report_within(&mut interrupted, started + bound)
        .expect_err("a report that never arrives is a timeout, not a wait");
    let took = started.elapsed();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "{error}");
    assert!(
        took >= bound && took < bound * 20,
        "the deadline was kept, once: {took:?} against {bound:?} after {reads} interrupted reads"
    );
    assert!(reads > 1, "the interrupted read was made again: {reads}");
    assert!(
        error.to_string().contains("0 of 9 bytes read"),
        "the error says how much arrived: {error}"
    );
}

/// The report read keeps what a short read delivered: a socket answering one
/// byte at a time, with timeouts and interruptions between, assembles the
/// nine bytes; one that closes early fails with how much had arrived.
#[cfg(unix)]
pub(super) fn a_report_read_assembles_short_answers_and_reports_an_early_close() {
    use crate::workspace_manager::fixture::{REPORT_LEN, read_report_within};

    let report: Vec<u8> = (1..=REPORT_LEN).map(|byte| byte as u8).collect();
    let mut next = 0_usize;
    let mut interruptions = 0_u32;
    let mut byte_at_a_time = Answering(|buffer: &mut [u8]| {
        if interruptions < 2 * next as u32 + 1 {
            interruptions += 1;
            return Err(std::io::Error::from(if next % 2 == 0 {
                std::io::ErrorKind::Interrupted
            } else {
                std::io::ErrorKind::TimedOut
            }));
        }
        let byte = *report
            .get(next)
            .expect("the script ends at the report's length");
        *buffer.first_mut().expect("a buffer with room") = byte;
        next += 1;
        Ok(1)
    });
    let read = read_report_within(
        &mut byte_at_a_time,
        crate::util::test_ambient::instant_now() + Duration::from_secs(5),
    )
    .expect("the report assembles from short reads");
    assert_eq!(read.to_vec(), report);
    assert_eq!(next, REPORT_LEN);
    let mut remaining = 3_usize;
    let mut early_close = Answering(|buffer: &mut [u8]| {
        if remaining == 0 {
            return Ok(0);
        }
        remaining -= 1;
        *buffer.first_mut().expect("a buffer with room") = 7;
        Ok(1)
    });
    let error = read_report_within(
        &mut early_close,
        crate::util::test_ambient::instant_now() + Duration::from_secs(5),
    )
    .expect_err("a reader that closes before the report is an error");
    assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
    assert!(
        error.to_string().contains("after 3 of 9 report bytes"),
        "{error}"
    );
}

/// The report read looks at its deadline before every turn, a successful
/// short read included: a reader answering one byte per read, under a clock
/// that advances thirty milliseconds a reading against a fifty millisecond
/// deadline, is asked twice and the third turn is the timeout, naming the
/// two bytes; a deadline consulted only on a read that failed would accept
/// all nine bytes at 270 ms (`PR320-R4-MAIN-002`, `PR320-R4-REG-001`).
#[cfg(unix)]
pub(super) fn a_report_read_looks_at_its_deadline_before_every_turn_a_successful_short_read_included()
 {
    use crate::workspace_manager::fixture::read_report_within_by;

    let origin = crate::util::test_ambient::instant_now();
    let mut readings = 0_u32;
    let mut reads = 0_u32;
    let mut one_byte = Answering(|buffer: &mut [u8]| {
        reads += 1;
        *buffer.first_mut().expect("a buffer with room") = 7;
        Ok(1)
    });
    let error = read_report_within_by(&mut one_byte, origin + Duration::from_millis(50), || {
        let now = origin + Duration::from_millis(30) * readings;
        readings += 1;
        now
    })
    .expect_err("a report still arriving when the deadline passes is a timeout");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "{error}");
    assert_eq!(
        reads, 2,
        "two reads were made before the deadline was found passed"
    );
    assert_eq!(
        readings, 3,
        "the clock was read at the top of each of the three turns"
    );
    assert!(
        error
            .to_string()
            .contains("2 of 9 bytes read; the last read delivered bytes"),
        "the error says how much arrived and what the last read answered: {error}"
    );
}

/// A report complete only after its deadline is not accepted: a reader that
/// answers the nine bytes in one read, under a clock that reads past the
/// deadline on the completion turn, is a timeout naming nine of nine bytes,
/// and the same reader under a clock that has not passed it is the report.
/// One deadline, on completion as on progress.
#[cfg(unix)]
pub(super) fn a_report_complete_only_after_its_deadline_is_not_accepted() {
    use crate::workspace_manager::fixture::{REPORT_LEN, read_report_within_by};

    let origin = crate::util::test_ambient::instant_now();
    let deadline = origin + Duration::from_millis(50);
    let whole = |buffer: &mut [u8]| {
        assert_eq!(
            buffer.len(),
            REPORT_LEN,
            "the first read is offered the whole report"
        );
        buffer.fill(7);
        Ok(REPORT_LEN)
    };
    let mut readings = 0_u32;
    let error = read_report_within_by(&mut Answering(whole), deadline, || {
        readings += 1;
        // Before the deadline at the first turn, before the read; past it at
        // the second, the completion turn.
        origin + Duration::from_millis(60) * (readings - 1)
    })
    .expect_err("a report complete only after the deadline is not accepted");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "{error}");
    assert_eq!(readings, 2, "the clock was read at both turns");
    assert!(
        error.to_string().contains("9 of 9 bytes read"),
        "the error says the whole report had arrived, late: {error}"
    );
    let report = read_report_within_by(&mut Answering(whole), deadline, || origin)
        .expect("a report complete before the deadline is accepted");
    assert_eq!(report, [7; REPORT_LEN]);
}

/// An interrupted sentinel read is made again within the same bound: it
/// observed nothing, so it is neither counted nor acknowledged, and a socket
/// that answers `Interrupted` to every read ends in the bound's report with
/// zero observations, never a panic and never past the bound
/// (`PR320-R3-MAIN-005`); interruptions between timeouts and the EOF change
/// neither the count nor the acknowledgements.
#[cfg(unix)]
pub(super) fn an_interrupted_sentinel_read_is_made_again_within_the_same_bound() {
    let mut reads = 0_u32;
    let mut interrupted = Answering(|_: &mut [u8]| {
        reads += 1;
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
    });
    let bound = Duration::from_millis(100);
    let mut acknowledged = Vec::new();
    let started = crate::util::test_ambient::instant_now();
    let held = sentinel_closed_within(&mut interrupted, bound, &mut |read| acknowledged.push(read))
        .expect_err("a sentinel that is never read as closed is reported at the bound");
    let took = started.elapsed();
    assert_eq!(
        held.observations, 0,
        "an interrupted read observed nothing: {held}"
    );
    assert!(
        held.waited >= bound && took < bound * 20,
        "the bound was kept, once, across {reads} interruptions: {took:?}"
    );
    assert!(reads > 1, "the interrupted read was made again: {reads}");
    assert!(
        acknowledged.is_empty(),
        "and nothing was acknowledged: {acknowledged:?}"
    );

    let mut answers = vec![
        Ok(0),
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted)),
        Err(std::io::Error::from(std::io::ErrorKind::TimedOut)),
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted)),
        Err(std::io::Error::from(std::io::ErrorKind::Interrupted)),
        Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
    ];
    let mut scripted = Answering(move |_: &mut [u8]| {
        answers
            .pop()
            .expect("the script ends at EOF, which ends the observation")
    });
    let mut acknowledged = Vec::new();
    let (_, observations) =
        sentinel_closed_within(&mut scripted, Duration::from_secs(5), &mut |read| {
            acknowledged.push(read);
        })
        .expect("EOF ends the observation");
    assert_eq!(
        observations, 3,
        "two reads found a copy open and the third read EOF; the interruptions counted for nothing"
    );
    assert_eq!(
        acknowledged,
        vec![1, 2],
        "each read that found a copy open was acknowledged, once"
    );
}

/// A real [`sentinel_pair`] has a 50 ms read tick. EOF at 40 ms must be
/// refused against the 20 ms bound (`PR320-R8-SENTINEL-READER-ACCEPTS-A-LATE-EOF`).
/// If the closer misses the tick, the reader reports a copy still open.
/// Delaying entry past the old close time must exercise the same refusal
/// (`PR320-R8-REG-001`).
#[cfg(unix)]
pub(super) fn a_sentinel_eof_read_after_the_bound_on_a_real_socket_is_refused() {
    assert_late_sentinel_eof_refused(Duration::ZERO);
    assert_late_sentinel_eof_refused(Duration::from_millis(60));
    assert_late_eof_after_synchronous_close();
}

#[cfg(unix)]
fn assert_late_sentinel_eof_refused(entry_delay: Duration) {
    let (sentinel, mut observer) = sentinel_pair();
    let bound = Duration::from_millis(20);
    let answer = std::thread::scope(|scope| {
        let (arm, deadline) = std::sync::mpsc::sync_channel::<Instant>(1);
        let closing = scope.spawn(move || {
            let late = deadline
                .recv_timeout(Duration::from_secs(60))
                .expect("the reader starts its first read");
            while crate::util::test_ambient::instant_now() < late {
                std::thread::sleep(
                    late.saturating_duration_since(crate::util::test_ambient::instant_now()),
                );
            }
            drop(sentinel);
        });

        // The reader's bound is running by the first read. Send the absolute
        // deadline once so neither a retry nor a late wakeup restarts it.
        let mut arm = Some(arm);
        let mut reader = Answering(move |buffer: &mut [u8]| {
            if let Some(arm) = arm.take() {
                arm.try_send(crate::util::test_ambient::instant_now() + Duration::from_millis(40))
                    .expect("the closer waits for the first read");
            }
            observer.read(buffer)
        });
        if !entry_delay.is_zero() {
            std::thread::sleep(entry_delay);
        }
        let answer = sentinel_closed_within(&mut reader, bound, &mut |_| {});
        closing.join().expect("the closing thread ends");
        answer
    });
    let held = match answer {
        Ok((took, observations)) => panic!(
            "an EOF read only after the bound is not a close within it: read as one after \
             {took:?} and {observations} reads, against {bound:?}"
        ),
        Err(held) => held,
    };
    assert!(
        held.waited >= held.bound,
        "reported at the bound's end, not before it: {held}"
    );
    let report = held.to_string();
    assert!(
        (held.eof_late && report.starts_with("the sentinel answered EOF only after the full 20ms"))
            || (!held.eof_late && report.starts_with("a copy of the sentinel was still open")),
        "the report says which it was, the EOF late or a copy open at the tick: {report}"
    );
}

/// Both threaded cases can time out before the closer runs. Force EOF on
/// the first read by shutting down writes after the reader's bound has passed
/// and before the socket's read timeout starts.
#[cfg(unix)]
fn assert_late_eof_after_synchronous_close() {
    let (sentinel, mut observer) = sentinel_pair();
    let bound = Duration::from_millis(20);
    let mut sender = Some(sentinel);
    let mut reader = Answering(move |buffer: &mut [u8]| {
        if let Some(sender) = sender.take() {
            let deadline = crate::util::test_ambient::instant_now() + bound;
            while let Some(remaining) =
                deadline.checked_duration_since(crate::util::test_ambient::instant_now())
            {
                std::thread::sleep(remaining);
            }
            // A sibling fork may still hold a copy when we drop the sender.
            sender
                .shutdown(std::net::Shutdown::Write)
                .expect("close the sentinel's write half across all copies");
        }
        observer.read(buffer)
    });

    let held = sentinel_closed_within(&mut reader, bound, &mut |_| {})
        .expect_err("the reader must refuse EOF observed after the bound");
    assert!(held.eof_late, "the reader must report late EOF: {held}");
    assert!(held.waited >= bound, "EOF was reported too soon: {held}");
    assert_eq!(held.observations, 0, "the first read answered EOF: {held}");
}

/// Shutting down writes before observation gives EOF on the first read,
/// even if a sibling fork inherited the sender. Holding a duplicate through
/// the read exercises that case without relying on fork timing.
#[cfg(unix)]
pub(super) fn a_sentinel_eof_read_within_the_bound_on_a_real_socket_is_accepted() {
    for keep_copy in [false, true] {
        let (sentinel, mut observer) = sentinel_pair();
        let copy = keep_copy.then(|| sentinel.try_clone().expect("duplicate the sentinel"));
        sentinel
            .shutdown(std::net::Shutdown::Write)
            .expect("close the sentinel's write half across all copies");
        drop(sentinel);

        let (_, observations) =
            sentinel_closed_within(&mut observer, Duration::from_secs(5), &mut |_| {
                panic!("the first read found a copy open (keep_copy={keep_copy})");
            })
            .expect("an EOF read within the bound is a close within it");
        drop(copy);
        assert_eq!(observations, 1, "the first read answered EOF");
    }
}

/// A writer whose every write answers what `answer` says: the seam through
/// which the release write is driven with the answers a socket gives -- the
/// byte taken, nothing taken, an interruption -- and its attempts counted.
#[cfg(unix)]
struct Writing<F: FnMut(&[u8]) -> std::io::Result<usize>>(F);
#[cfg(unix)]
impl<F: FnMut(&[u8]) -> std::io::Result<usize>> std::io::Write for Writing<F> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        (self.0)(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A progressing write ends at the first answer that is not progress:
/// `write_while_progressing` asks a writer that answers an interruption
/// once and hands the interruption back, asks one that answers an error
/// once, stops at a write that takes nothing, and writes on only while each
/// write takes something -- so an interrupted or refused channel costs one
/// write and is never asked again (`PR320-R5-MAIN-001`, `PR320-R5-REG-001`).
/// Each writer answers otherwise when asked a second time, so a retry shows
/// as a second attempt, never as a hang.
#[cfg(unix)]
pub(super) fn a_progressing_write_ends_at_the_first_answer_that_is_not_progress() {
    use crate::workspace_manager::fixture::write_while_progressing;

    let line = b"[a line an owner's drop says]\n";
    let mut attempts = 0_usize;
    let mut interrupted = Writing(|bytes: &[u8]| {
        attempts += 1;
        if attempts == 1 {
            Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
        } else {
            Ok(bytes.len())
        }
    });
    assert_eq!(
        write_while_progressing(&mut interrupted, line).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::Interrupted),
        "the interruption is the answer"
    );
    assert_eq!(attempts, 1, "the interrupted write was not made again");

    let mut attempts = 0_usize;
    let mut failing = Writing(|bytes: &[u8]| {
        attempts += 1;
        if attempts == 1 {
            Err(std::io::Error::from_raw_os_error(libc::EIO))
        } else {
            Ok(bytes.len())
        }
    });
    assert_eq!(
        write_while_progressing(&mut failing, line).map_err(|error| error.raw_os_error()),
        Err(Some(libc::EIO)),
        "the error is the answer"
    );
    assert_eq!(attempts, 1, "the failed write was not made again");

    let mut attempts = 0_usize;
    let mut nothing = Writing(|bytes: &[u8]| {
        attempts += 1;
        if attempts == 1 {
            Ok(0)
        } else {
            Ok(bytes.len())
        }
    });
    assert_eq!(
        write_while_progressing(&mut nothing, line).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::WriteZero),
        "a write that took nothing is the end"
    );
    assert_eq!(attempts, 1, "and is not made again");

    let mut attempts = 0_usize;
    let mut taken = Vec::new();
    let mut short = Writing(|bytes: &[u8]| {
        attempts += 1;
        let piece = bytes.get(..3).unwrap_or(bytes);
        taken.extend_from_slice(piece);
        Ok(piece.len())
    });
    write_while_progressing(&mut short, line).expect("every write took something");
    assert_eq!(taken, line, "the whole line, in order");
    assert_eq!(
        attempts,
        line.len().div_ceil(3),
        "one write per piece of progress and no more"
    );
}

/// The release is one write of its byte and never a second: a writer that
/// answers `Interrupted` is asked once and the interruption is the answer,
/// one that answers the byte written is asked once, and one that answers
/// nothing written is a `WriteZero`. `write_all` would ask again on the
/// interruption inside itself, outside the reap bound the owner keeps
/// (`PR320-R4-REG-002`). The actual owner meets a refused send in processes
/// of their own
/// (`a_parked_forks_drop_whose_release_send_is_interrupted_says_the_child_was_killed_and_collected`,
/// `a_parked_forks_release_whose_send_is_interrupted_panics_saying_the_child_was_killed_and_collected`);
/// here the count of attempts is driven through the writer, the interrupted
/// case on a thread of its own so that a writer asked forever fails this
/// test rather than hangs it.
#[cfg(unix)]
pub(super) fn a_release_write_is_one_attempt_whatever_the_writer_answers() {
    use crate::workspace_manager::fixture::write_release;

    let (answered, writing) = on_a_thread_within(Duration::from_secs(10), || {
        let mut attempts = 0_u32;
        let mut interrupted = Writing(|_: &[u8]| {
            attempts += 1;
            Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
        });
        let answer = write_release(&mut interrupted).map_err(|error| error.kind());
        (answer, attempts)
    });
    let (answer, attempts) = answered.expect(
        "the release write returned; one that asks an interrupted writer again forever is the \
         defect this test holds",
    );
    writing.join().expect("the writing thread ends");
    assert_eq!(answer, Err(std::io::ErrorKind::Interrupted));
    assert_eq!(attempts, 1, "the interrupted write was not made again");
    let mut attempts = 0_u32;
    let mut written = Writing(|bytes: &[u8]| {
        attempts += 1;
        Ok(bytes.len())
    });
    write_release(&mut written).expect("the byte written is the release");
    assert_eq!(attempts, 1, "one write");
    let mut nothing = Writing(|_: &[u8]| Ok(0));
    assert_eq!(
        write_release(&mut nothing)
            .expect_err("nothing written is not a release")
            .kind(),
        std::io::ErrorKind::WriteZero
    );
}
