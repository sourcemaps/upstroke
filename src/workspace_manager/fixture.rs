// Allowlist placement: the **funnel section** of `effects/allowlist.toml`, by
// attachment to `src/workspace_manager.rs` -- the shape
// `src/runner/container/tests.rs` and `src/agent/proc/test_support/readiness.rs`
// established for a funnel's out-of-line child. This file builds the scratch
// repositories the Worktree/Snapshot/Ref/Object suites measure against, so it
// names `fs::write`, `fs::create_dir_all` and `std::process::Command` directly.
//
// `PR6-LANEF-004`: a Rust lint level is scoped by the MODULE TREE and not by
// the file, so without an attribute here the parent's inner allow of all three
// would reach this file silently and no reviewed record would name the file
// doing the work. `clippy::disallowed_macros` is RE-DENIED rather than
// inherited -- measured at zero sites -- so a `println!` here is still a build
// error. `decisions.effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![forbid(clippy::disallowed_macros)]

use super::*;

// `OsStr` came from the parent's import list until the `m4-workspace` split
// moved its last production user into a child; named here for the same reason.
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::marker::PhantomData;

use crate::rundir::scratch_tree::ScratchTree;

// -----------------------------------------------------------------------
// Fixtures
// -----------------------------------------------------------------------

// -----------------------------------------------------------------------
// Observing the removal retry
// -----------------------------------------------------------------------

/// What to run after each of this thread's removal attempts.
///
/// A named alias because the raw shape trips `clippy::type_complexity`, and
/// because the two `thread_local!` slots below read better for having it.
type AttemptObserver = Box<dyn FnMut(u32)>;

// The most attempts one call of `remove_tree_once_handles_close` has made **on
// this thread**, and the observer to run after each attempt.
//
// Thread-local rather than global, and that is the whole reason it is sound:
// the suite runs tests in parallel and several of them remove worktrees, so a
// process-wide counter would be another test's number as often as this one's.
// The primitive runs on the thread that called `remove_worktree`, so a
// thread-local counts exactly the removals the observing test drove.
//
// `PR5-R1-CFG-TEST-SHRINKS-THE-DOMAIN` is why the parent's half of this seam
// is declared at the bottom of `src/workspace_manager.rs` rather than beside
// the primitive: `effects::production_region` truncates a source at its first
// `#[cfg(test)]`, so a `#[cfg(test)]` item above `update_ref` and the Git
// runners would hide them from every census that reads that file's production
// half.
//
// `//` rather than `///`: rustdoc does not document a macro invocation, and
// `-D unused-doc-comments` says so.
thread_local! {
    static REMOVAL_ATTEMPTS: Cell<u32> = const { Cell::new(0) };
    static REMOVAL_ATTEMPT_OBSERVER: RefCell<Option<AttemptObserver>> =
        const { RefCell::new(None) };
    static MARKER_READ_ATTEMPTS: Cell<u32> = const { Cell::new(0) };
    static SLEPT_PAUSES: Cell<u64> = const { Cell::new(0) };
    static MARKER_READ_ATTEMPT_OBSERVER: RefCell<Option<AttemptObserver>> =
        const { RefCell::new(None) };
    static ACCESS_PLANT: RefCell<Option<AccessPlant>> = const { RefCell::new(None) };
    static WRITE_ACT: RefCell<Option<(WriteMoment, WriteAct)>> = const { RefCell::new(None) };
}

/// A live observation of this thread's removal attempts, ended by dropping it.
///
/// Held by the observing test for exactly as long as the observation is wanted;
/// its `Drop` uninstalls the observer, so a test that unwinds cannot leave a
/// closure behind for whatever runs next on this thread.
pub(crate) struct AttemptObservation {
    /// Not `Send`: the counter and the observer are this thread's.
    _not_send: PhantomData<*const ()>,
}

impl AttemptObservation {
    /// The most attempts one removal made since the observation began. Each
    /// call of the primitive numbers its attempts from one, and a forced
    /// removal makes two calls — the checkout's and, since #329's targeted
    /// removal, its registration's — so this is the larger count, never their
    /// sum and never the later call's alone.
    pub(crate) fn count(&self) -> u32 {
        REMOVAL_ATTEMPTS.with(Cell::get)
    }
}

impl Drop for AttemptObservation {
    fn drop(&mut self) {
        REMOVAL_ATTEMPT_OBSERVER.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

/// Start counting this thread's removal attempts, running `observer` after each.
///
/// The observer runs **on the removing thread, after the attempt has already
/// returned**, which is the property the closing-handle control is built on: a
/// test that releases a held handle from here knows the attempt it is releasing
/// against has completed, rather than hoping it has. Nothing outside the loop
/// can establish that, which is why this seam exists at all.
pub(crate) fn observe_removal_attempts(observer: AttemptObserver) -> AttemptObservation {
    REMOVAL_ATTEMPTS.with(|count| count.set(0));
    REMOVAL_ATTEMPT_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(observer);
        }
    });
    AttemptObservation {
        _not_send: PhantomData,
    }
}

/// Record that attempt `attempt` has completed, and run the observer.
///
/// Called from `super::note_removal_attempt`, the `#[cfg(test)]` half of the
/// primitive's seam. `try_borrow_mut` rather than `borrow_mut` so that an
/// observer which somehow removes a tree of its own is a no-op here instead of
/// a panic inside production code.
pub(crate) fn note_removal_attempt(attempt: u32) {
    REMOVAL_ATTEMPTS.with(|count| count.set(count.get().max(attempt)));
    REMOVAL_ATTEMPT_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(observer) = slot.as_mut() {
                observer(attempt);
            }
        }
    });
}

/// A live observation of this thread's registration-marker read attempts
/// (`read_marker_once_handles_close`), ended by dropping it: the removal
/// seam's twin for the classifier's read, kept apart from it so a control
/// that counts one is never counting the other.
pub(crate) struct MarkerReadObservation {
    /// Not `Send`: the counter and the observer are this thread's.
    _not_send: PhantomData<*const ()>,
}

impl MarkerReadObservation {
    /// Attempts made since the observation began.
    pub(crate) fn count(&self) -> u32 {
        MARKER_READ_ATTEMPTS.with(Cell::get)
    }
}

impl Drop for MarkerReadObservation {
    fn drop(&mut self) {
        MARKER_READ_ATTEMPT_OBSERVER.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

/// Start counting this thread's marker read attempts, running `observer`
/// after each — on the reading thread, after the attempt has returned, as
/// [`observe_removal_attempts`] does, and for the same reason.
pub(crate) fn observe_marker_read_attempts(observer: AttemptObserver) -> MarkerReadObservation {
    MARKER_READ_ATTEMPTS.with(|count| count.set(0));
    MARKER_READ_ATTEMPT_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(observer);
        }
    });
    MarkerReadObservation {
        _not_send: PhantomData,
    }
}

/// Record that marker read attempt `attempt` has completed, and run the
/// observer. Called from `super::note_marker_read_attempt`.
pub(crate) fn note_marker_read_attempt(attempt: u32) {
    MARKER_READ_ATTEMPTS.with(|count| count.set(attempt));
    MARKER_READ_ATTEMPT_OBSERVER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(observer) = slot.as_mut() {
                observer(attempt);
            }
        }
    });
}

// -----------------------------------------------------------------------
// Acting just before one registry access
// -----------------------------------------------------------------------

/// What a test does just before one registry access of its own thread, given
/// the access's common git dir: plant a registration the access will meet.
pub(crate) type AccessAct = Box<dyn FnOnce(&Path)>;

/// The armed act and how many accesses on this thread are still to start
/// before it runs (1: the next).
struct AccessPlant {
    skip: usize,
    act: AccessAct,
}

/// An act armed before one registry access of this thread, disarmed by
/// dropping it, so a test that unwinds leaves nothing for whatever runs next
/// on this thread.
pub(crate) struct AccessPlanting {
    /// Not `Send`: the armed act is this thread's.
    _not_send: PhantomData<*const ()>,
}

impl Drop for AccessPlanting {
    fn drop(&mut self) {
        ACCESS_PLANT.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

/// Run `act` on this thread just before the `nth` registry access that starts
/// on it from now (1: the next one), before that access's first attempt.
///
/// Thread-local for the reason the removal observer is: the suite runs tests
/// in parallel, and a pipeline's accesses run on its own thread, so only the
/// accesses of the thread that armed it are counted — the coordinator's, when
/// a test arms it from a hook the coordinator calls.
pub(crate) fn before_registry_access(nth: usize, act: AccessAct) -> AccessPlanting {
    ACCESS_PLANT.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(AccessPlant {
                skip: nth.max(1),
                act,
            });
        }
    });
    AccessPlanting {
        _not_send: PhantomData,
    }
}

/// Refuse the syscall `number` for this thread and every process it forks,
/// answering `errno` instead: four seccomp instructions, installed the way
/// `rundir`'s tests install theirs (`PR_SET_NO_NEW_PRIVS`, then
/// `PR_SET_SECCOMP` in filter mode). A policy cannot be removed, so it is for
/// an isolated child's thread, or a thread a test starts for it, alone.
#[cfg(target_os = "linux")]
pub(crate) fn refuse_syscall_on_this_thread(number: libc::c_long, errno: libc::c_int) {
    let instruction = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF instruction class fits the kernel's field"),
        jt,
        jf,
        k,
    };
    let word = |value: libc::c_long| {
        u32::try_from(value).expect("a syscall number or errno fits the kernel's field")
    };
    let mut program = [
        instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        instruction(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            0,
            1,
            word(number),
        ),
        instruction(
            libc::BPF_RET | libc::BPF_K,
            0,
            0,
            libc::SECCOMP_RET_ERRNO | word(libc::c_long::from(errno)),
        ),
        instruction(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    let filter = libc::sock_fprog {
        len: u16::try_from(program.len()).expect("the program fits the count"),
        filter: program.as_mut_ptr(),
    };
    // SAFETY: `prctl` takes its five arguments by value and reads through no
    // pointer for `PR_SET_NO_NEW_PRIVS`, which the kernel refuses unless the
    // remaining four are 1, 0, 0 and 0.
    let allowed = unsafe {
        libc::syscall(
            libc::SYS_prctl,
            libc::c_long::from(libc::PR_SET_NO_NEW_PRIVS),
            1_i64,
            0_i64,
            0_i64,
            0_i64,
        )
    };
    assert_eq!(
        allowed,
        0,
        "PR_SET_NO_NEW_PRIVS: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `PR_SET_SECCOMP` reads the `sock_fprog` behind the third
    // argument and the instructions behind that program's own pointer; both
    // live for the call and the kernel copies them.
    let installed = unsafe {
        libc::syscall(
            libc::SYS_prctl,
            libc::c_long::from(libc::PR_SET_SECCOMP),
            libc::c_long::from(libc::SECCOMP_MODE_FILTER),
            std::ptr::from_ref(&filter),
            0_i64,
            0_i64,
        )
    };
    assert_eq!(
        installed,
        0,
        "PR_SET_SECCOMP: {}",
        std::io::Error::last_os_error()
    );
}

/// Probe raw `SYS_clone` with an invalid flag combination (`CLONE_SIGHAND`
/// without `CLONE_VM`, `newsp = 0`, and all remaining pointer arguments zero).
///
/// Linux `s390x` uses `CONFIG_CLONE_BACKWARDS2` (`sys_clone(newsp,
/// clone_flags, parent_tidptr, child_tidptr, tls)`), whereas all other Linux
/// architectures take `(clone_flags, newsp, ...)` in the first two register
/// arguments; this helper selects the argument order via runtime `cfg!` so the
/// kernel always reads `CLONE_SIGHAND` without `CLONE_VM` as `clone_flags`.
/// Without a seccomp filter, the kernel rejects the call with `EINVAL` before
/// touching memory or creating a child or thread; under a seccomp filter
/// intercepting `SYS_clone`, seccomp answers `-1` with its configured `errno`.
#[cfg(target_os = "linux")]
pub(crate) fn probe_invalid_clone_syscall() -> libc::c_long {
    // Linux UAPI `CLONE_SIGHAND` without `CLONE_VM`.
    const CLONE_SIGHAND_WITHOUT_VM: usize = 0x0800;

    let (arg1, arg2) = if cfg!(target_arch = "s390x") {
        (0_usize, CLONE_SIGHAND_WITHOUT_VM)
    } else {
        (CLONE_SIGHAND_WITHOUT_VM, 0_usize)
    };
    // SAFETY: Linux `sys_clone` takes `(newsp, clone_flags, parent_tidptr,
    // child_tidptr, tls)` on `s390x` (`CONFIG_CLONE_BACKWARDS2`) and
    // `(clone_flags, newsp, ...)` on all other Linux architectures. With
    // `clone_flags = CLONE_SIGHAND` (without `CLONE_VM`), `newsp = 0`, and all
    // pointer arguments zero, the kernel rejects the call with `EINVAL` before
    // touching memory or creating a child or thread; under a seccomp filter
    // intercepting `SYS_clone`, seccomp answers `-1` with its configured
    // `errno`.
    unsafe { libc::syscall(libc::SYS_clone, arg1, arg2, 0_usize, 0_usize, 0_usize) }
}

/// Refuse thread creation for this thread and every process it forks,
/// answering `errno` instead: five seccomp instructions refusing both
/// `SYS_clone3` (glibc) and `SYS_clone` (musl), installed through
/// `PR_SET_NO_NEW_PRIVS` and `PR_SET_SECCOMP` like
/// [`refuse_syscall_on_this_thread`], then immediately probing both raw
/// syscalls to prove both paths are refused with `errno`. A policy cannot be
/// removed, so it is for an isolated child's thread, or a thread a test starts
/// for it, alone.
#[cfg(target_os = "linux")]
pub(crate) fn refuse_thread_creation_on_this_thread(errno: libc::c_int) {
    const NONE: libc::c_long = 0;
    const NO_NEW_PRIVS: libc::c_long = 1;

    assert_ne!(
        errno,
        libc::EINVAL,
        "the post-install probes distinguish seccomp refusal from kernel EINVAL"
    );

    let instruction = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF instruction class fits the kernel's field"),
        jt,
        jf,
        k,
    };
    let word = |value: libc::c_long| {
        u32::try_from(value).expect("a syscall number or errno fits the kernel's field")
    };
    let mut program = [
        instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        instruction(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            1,
            0,
            word(libc::SYS_clone3),
        ),
        instruction(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            0,
            1,
            word(libc::SYS_clone),
        ),
        instruction(
            libc::BPF_RET | libc::BPF_K,
            0,
            0,
            libc::SECCOMP_RET_ERRNO | word(libc::c_long::from(errno)),
        ),
        instruction(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    let filter = libc::sock_fprog {
        len: u16::try_from(program.len()).expect("the program fits the count"),
        filter: program.as_mut_ptr(),
    };
    // SAFETY: `prctl` takes its five arguments by value and reads through no
    // pointer for `PR_SET_NO_NEW_PRIVS`, which the kernel refuses unless the
    // remaining four are 1, 0, 0 and 0.
    let allowed = unsafe {
        libc::syscall(
            libc::SYS_prctl,
            libc::c_long::from(libc::PR_SET_NO_NEW_PRIVS),
            NO_NEW_PRIVS,
            NONE,
            NONE,
            NONE,
        )
    };
    assert_eq!(
        allowed,
        0,
        "PR_SET_NO_NEW_PRIVS: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `PR_SET_SECCOMP` reads the `sock_fprog` behind the third
    // argument and the instructions behind that program's own pointer; both
    // live for the call and the kernel copies them.
    let installed = unsafe {
        libc::syscall(
            libc::SYS_prctl,
            libc::c_long::from(libc::PR_SET_SECCOMP),
            libc::c_long::from(libc::SECCOMP_MODE_FILTER),
            std::ptr::from_ref(&filter),
            NONE,
            NONE,
        )
    };
    assert_eq!(
        installed,
        0,
        "PR_SET_SECCOMP: {}",
        std::io::Error::last_os_error()
    );

    // SAFETY: `clone3` with a null `clone_args` pointer and size 0 never
    // dereferences memory and never spawns anything (without seccomp the
    // kernel rejects it with `EINVAL`); under the filter above, seccomp
    // intercepts `SYS_clone3` and answers `errno`.
    let clone3_answered =
        unsafe { libc::syscall(libc::SYS_clone3, std::ptr::null::<libc::c_void>(), 0_usize) };
    let clone3_error = std::io::Error::last_os_error();
    assert_eq!(
        (clone3_answered, clone3_error.raw_os_error()),
        (-1, Some(errno)),
        "SYS_clone3 probe was not refused by seccomp with errno {errno}: answered {clone3_answered} ({clone3_error})"
    );
    let clone_answered = probe_invalid_clone_syscall();
    let clone_error = std::io::Error::last_os_error();
    assert_eq!(
        (clone_answered, clone_error.raw_os_error()),
        (-1, Some(errno)),
        "SYS_clone probe was not refused by seccomp with errno {errno}: answered {clone_answered} ({clone_error})"
    );
}

/// One more wait of a registry access slept on this thread (`super::sleep_for`).
/// Called from `super::note_slept_pause`.
pub(crate) fn note_slept_pause() {
    SLEPT_PAUSES.with(|slept| slept.set(slept.get().saturating_add(1)));
}

/// How many waits of a registry access have slept on this thread. A test reads
/// it before and after a topology coordinator's call, on the coordinator's own
/// thread: no difference means that no wait of an access the coordinator made
/// slept there (the record's §9.16, I2-2).
pub(crate) fn slept_pauses() -> u64 {
    SLEPT_PAUSES.with(Cell::get)
}

/// A registry access over `common_git_dir` is about to make its first attempt
/// on this thread: run the armed act when it is this access's turn. Called
/// from `super::note_access_start`; the act runs with nothing borrowed.
pub(crate) fn note_access_start(common_git_dir: &Path) {
    let due = ACCESS_PLANT.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return None;
        };
        match slot.as_mut() {
            Some(plant) if plant.skip > 1 => {
                plant.skip -= 1;
                None
            }
            Some(_) => slot.take().map(|plant| plant.act),
            None => None,
        }
    });
    if let Some(act) = due {
        act(common_git_dir);
    }
}

/// A scratch tree for one fixture, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-wm-<tag>-<pid>-<ordinal>` from a
/// process-wide counter, pre-cleaned it with a discarded `remove_dir_all`
/// before it had any claim on the name, and returned a root nothing reclaimed
/// (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`, `PR7-SCRATCH-FIXTURE-LEAK`). The
/// counter made two *concurrent* fixtures distinct, which is what its comment
/// claimed, and did nothing about a second process or a second run of this one
/// under a pid Windows recycled -- each of which starts its counter at zero
/// again. `acquire` refuses an occupied root rather than emptying it, keys on
/// a ULID no recycled pid can supply, and reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at the
/// end of that statement and deletes the fixture.
pub(crate) fn scratch(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

pub(crate) fn git_out(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("run git")
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let output = git_out(dir, args);
    assert!(
        output.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// [`git`] with arguments passed as the bytes they are, for an argument that
/// is a path: `to_string_lossy` would hand Git a path holding U+FFFD wherever
/// the real one holds a byte no UTF-8 spells, and Git would act on that
/// other path (the round-1 fix-check lens of #308, with `TMPDIR` under a
/// directory named with byte `0xff`).
pub(crate) fn git_os(dir: &Path, args: &[&OsStr]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// The administrative directory of the linked worktree at `worktree`, bound
/// the way the forced removal binds it: by its `gitdir`, never by the name
/// Git generated for it.
pub(crate) fn registration_of(manager: &WorkspaceManager, worktree: &Path) -> PathBuf {
    manager
        .revalidate_removal_proving(worktree, WriterProof::Unknown)
        .expect("the store binds the worktree")
        .admin
        .expect("the worktree is registered")
}

/// Tear the registration of the linked worktree at `worktree` the way a `git
/// worktree add` killed while it writes `commondir` leaves it: `locked`
/// holding `initializing`, which the add writes first and unlinks last, and a
/// `commondir` opened and never written. Returns the registration's
/// administrative directory, found the way the removal binds it — by its
/// `gitdir` — and never by its Git-generated name.
///
/// Git's enumeration dies on the result (`fatal: failed to read
/// .git/worktrees/<name>/commondir: Success` on glibc, `Undefined error: 0`
/// on macOS), which is `PR5-RD-002`'s fixture V8 for one slot.
pub(crate) fn tear_registration(manager: &WorkspaceManager, worktree: &Path) -> PathBuf {
    let admin = registration_of(manager, worktree);
    fs::write(admin.join("locked"), "initializing\n")
        .expect("the lock the add holds until it finishes");
    fs::write(admin.join("commondir"), []).expect("the file the add opened and never wrote");
    admin
}

/// `path` as Git writes it into a registration's `gitdir` and a checkout's
/// `.git`: a plant on Windows must use Git for Windows' `/`, or Git lists it
/// with `.git` still on (the path's own bytes elsewhere).
pub(crate) fn as_git_writes_it(path: &Path) -> String {
    String::from_utf8(
        crate::runner::host::GitdirRule::native().spelling(path.as_os_str().as_encoded_bytes()),
    )
    .expect("a fixture's path is UTF-8")
}

/// [`WorkspaceManager::add_worktree`]'s Windows refusal of a worktree at
/// `checkout`, asked on any platform by a test outside this module, which
/// cannot name the private guard: `Ok` where Git for Windows' `$GIT_DIR`
/// budget admits the path a Windows run would hand Git, and the add's own
/// refusal where it does not. A test that builds a Windows path is judged by
/// the refusal itself, not by a length the test computes.
///
/// # Errors
///
/// [`Refusal::GitDirOverBudget`] where the budget does not admit `checkout`,
/// or a Git error for a path that is not UTF-8.
pub(crate) fn refuse_git_dir_over_the_windows_budget(checkout: &Path) -> Result<(), UpstrokeError> {
    refuse_git_dir_over_budget(checkout, crate::runner::host::GitdirRule::Windows)
}

/// One state of a checkout's worktree registration that closure 1's two
/// readers are run over (the external-prune follow-up's T-C1-READERS): the
/// checkout, and what the check must find there — `Ok` for a whole
/// registration, or words the first failed condition's text holds.
pub(crate) struct RegistrationConstruction {
    pub(crate) label: &'static str,
    pub(crate) checkout: PathBuf,
    pub(crate) expected: Result<(), &'static str>,
}

/// What the manager's own reader, [`super::registration_whole`], finds of the
/// registration of the checkout at `checkout` for a guarded child started with
/// the `GIT_COMMON_DIR` `composed` reports: `Ok` when it is whole, or the first
/// condition that failed. The topology twin's test compares it with its own
/// reader on every construction.
pub(crate) fn manager_registration_found(
    checkout: &Path,
    common_git_dir: &Path,
    composed: &super::ComposedCommonDir,
) -> Result<(), String> {
    match super::registration_whole(checkout, common_git_dir, composed) {
        Whole::Yes => Ok(()),
        Whole::No(found) => Err(found),
    }
}

/// `to`, spelt relative to the directory `from`, both canonicalized first:
/// the form Git 2.48's `worktree.useRelativePaths` writes.
fn relative_between(from: &Path, to: &Path) -> PathBuf {
    let from = fs::canonicalize(from).expect("a fixture path resolves");
    let to = fs::canonicalize(to).expect("a fixture path resolves");
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = to.components().collect();
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative = PathBuf::new();
    for _ in shared..from.len() {
        relative.push("..");
    }
    for component in to.iter().skip(shared) {
        relative.push(component.as_os_str());
    }
    relative
}

/// Every construction closure 1's readers are run over, each in a task slot of
/// its own added to `fixture`'s repository at its head: a whole registration;
/// each of the entry's four names removed, or the first three empty; the
/// checkout's `.git` removed, made a directory, or not a pointer; an entry
/// outside this repository's store; `commondir` naming another repository,
/// one with a registration store of its own, so that a reader checking the
/// record against the store that holds the entry compares two stores;
/// `gitdir` naming another checkout; the relative pointers Git 2.48 writes;
/// and, where the platform makes one without privilege, a link in place of
/// `index`.
pub(crate) fn registration_constructions(fixture: &Fixture) -> Vec<RegistrationConstruction> {
    let manager = &fixture.manager;
    // Every slot is added before any is damaged: Git's worktree list dies on
    // some of the damaged entries, and an add lists the registry first.
    let mut slots: Vec<(PathBuf, PathBuf)> = (1..=16)
        .map(|generation| {
            let slot = fixture.add_task(&mut NoHooks, "readers", generation);
            let checkout = manager.slot_path(&slot);
            let entry = registration_of(manager, &checkout);
            (checkout, entry)
        })
        .collect();
    let mut next = move || slots.remove(0);
    let mut constructions = Vec::new();

    let (whole, _) = next();
    constructions.push(RegistrationConstruction {
        label: "whole",
        checkout: whole.clone(),
        expected: Ok(()),
    });
    for name in ["HEAD", "commondir", "index", "gitdir"] {
        let (checkout, entry) = next();
        fs::remove_file(entry.join(name)).expect("remove one name of the entry");
        constructions.push(RegistrationConstruction {
            label: name,
            checkout,
            expected: Err("cannot be read"),
        });
    }
    for name in ["HEAD", "commondir", "gitdir"] {
        let (checkout, entry) = next();
        fs::write(entry.join(name), []).expect("empty one name of the entry");
        constructions.push(RegistrationConstruction {
            label: name,
            checkout,
            expected: Err("is empty"),
        });
    }

    let (checkout, _) = next();
    fs::remove_file(checkout.join(".git")).expect("remove the checkout's .git");
    constructions.push(RegistrationConstruction {
        label: "the checkout's .git removed",
        checkout,
        expected: Err(".git cannot be read"),
    });

    let (checkout, _) = next();
    fs::remove_file(checkout.join(".git")).expect("remove the checkout's .git");
    fs::create_dir(checkout.join(".git")).expect("a directory in its place");
    constructions.push(RegistrationConstruction {
        label: "the checkout's .git a directory",
        checkout,
        expected: Err("is a directory, not a regular file"),
    });

    let (checkout, _) = next();
    fs::write(checkout.join(".git"), "not a pointer\n").expect("a .git that names nothing");
    constructions.push(RegistrationConstruction {
        label: "the checkout's .git not a gitdir pointer",
        checkout,
        expected: Err("does not begin `gitdir:`"),
    });

    let (checkout, entry) = next();
    let elsewhere = fixture.root.join("elsewhere").join("readers");
    fs::create_dir_all(&elsewhere).expect("a directory outside the store");
    for name in ["gitdir", "commondir", "HEAD", "index"] {
        fs::copy(entry.join(name), elsewhere.join(name)).expect("copy the entry's names");
    }
    fs::write(
        checkout.join(".git"),
        format!("gitdir: {}\n", as_git_writes_it(&elsewhere)),
    )
    .expect("point the checkout outside the store");
    constructions.push(RegistrationConstruction {
        label: "an entry outside this repository's store",
        checkout,
        expected: Err("not an entry of this repository's registration store"),
    });

    let other = fixture.root.join("other-repository");
    fs::create_dir_all(&other).expect("another repository's directory");
    git(&other, &["init", "-q"]);
    fs::create_dir_all(other.join(".git").join("worktrees"))
        .expect("the other repository's registration store");
    let (checkout, entry) = next();
    fs::write(
        entry.join("commondir"),
        format!("{}\n", as_git_writes_it(&other.join(".git"))),
    )
    .expect("name another repository");
    constructions.push(RegistrationConstruction {
        label: "commondir naming another repository",
        checkout,
        expected: Err("not this repository's common git dir"),
    });

    let (checkout, entry) = next();
    fs::write(
        entry.join("gitdir"),
        format!("{}\n", as_git_writes_it(&whole.join(".git"))),
    )
    .expect("name another checkout");
    constructions.push(RegistrationConstruction {
        label: "gitdir naming another checkout",
        checkout,
        expected: Err("not this checkout's"),
    });

    let (checkout, entry) = next();
    let to_entry = relative_between(&checkout, &entry);
    let to_checkout = relative_between(&entry, &checkout.join(".git"));
    fs::write(
        checkout.join(".git"),
        format!("gitdir: {}\n", as_git_writes_it(&to_entry)),
    )
    .expect("a relative pointer to the entry");
    fs::write(
        entry.join("gitdir"),
        format!("{}\n", as_git_writes_it(&to_checkout)),
    )
    .expect("a relative pointer back to the checkout");
    constructions.push(RegistrationConstruction {
        label: "relative pointers",
        checkout,
        expected: Ok(()),
    });

    #[cfg(unix)]
    {
        let (checkout, entry) = next();
        let index = entry.join("index");
        let real = entry.join("index.real");
        fs::rename(&index, &real).expect("move the index aside");
        std::os::unix::fs::symlink(&real, &index).expect("a link in place of index");
        constructions.push(RegistrationConstruction {
            label: "a link in place of index",
            checkout,
            expected: Err("is a symbolic link, not a regular file"),
        });
    }
    constructions
}

/// A real repository, a real private root, and a manager over both.
/// The fixture's run id: a canonical ULID, as `derive` requires
/// (`DESIGN.md` §15, "run-id = ULID"), spelt to be recognisable in a path.
pub(crate) const RUN_ID: &str = "01KZSWEEP00000000000000001";

/// Where a fixture's managed base sits below its root unless a layout says
/// otherwise: `<root>/repo`, beside the private root `<root>/private`.
const BASE: &str = "repo";

/// Where the managed base sits in C5's layout, the proposal's "C5 equal
/// depth" (PROP:2129): six directories below the root, as deep as every work
/// tree the manager makes there, at
/// `<root>/private/workspaces/<repo-key>/<run-id>/<tasks|merge|snapshots>/<component>`.
/// One relative `GIT_COMMON_DIR` then names the same directory from the base
/// and from each work tree, which Git's own checkout child of `git worktree
/// add` needs before Git 2.55, since it reads the value from the new work
/// tree. A test that uses it derives that relationship from the actual paths
/// and asserts it, so a change to either depth fails there first.
pub(crate) const EQUAL_DEPTH_BASE: &str = "checkouts/user/x/y/z/repo";

pub(crate) struct Fixture {
    /// The guard over the root [`Fixture::with_layout`] acquired, kept for
    /// the fixture's whole life so the tree is reclaimed when it drops -- on
    /// a panicking assertion as much as on a normal return. `None` for
    /// [`Fixture::adopt_based`], whose root is a dead child's and is bound by
    /// no token of this process's.
    _tree: Option<ScratchTree>,
    pub(crate) root: PathBuf,
    pub(crate) base: PathBuf,
    pub(crate) private: PathBuf,
    pub(crate) manager: WorkspaceManager,
    /// The first commit.
    pub(crate) seed: String,
    /// The tip of `main`.
    pub(crate) head: String,
    /// A commit on a side branch, based on `seed`, for the cherry-picks.
    pub(crate) side: String,
}

impl Fixture {
    /// A SHA-1 repository, whatever `GIT_DEFAULT_HASH` says in the
    /// environment: the object format is part of what a test asserts about
    /// (an object id's length, the null id's spelling), so the fixture pins
    /// it rather than inheriting it (§12). [`Self::with_object_format`] is
    /// the other format.
    pub(crate) fn new(tag: &str) -> Self {
        Self::with_object_format(tag, "sha1")
    }

    /// A repository of the given object format, `sha1` or `sha256`.
    pub(crate) fn with_object_format(tag: &str, object_format: &str) -> Self {
        Self::with_layout(tag, object_format, Path::new(BASE))
    }

    /// [`Self::with_object_format`] with the managed base at `below` the root
    /// rather than at `<root>/repo`. The private root stays `<root>/private`,
    /// and every other step, the scratch tree's guard included, is the same.
    fn with_layout(tag: &str, object_format: &str, below: &Path) -> Self {
        let tree = scratch(tag);
        let root = tree.path().to_path_buf();
        let base = root.join(below);
        let private = root.join("private");
        fs::create_dir_all(&base).expect("repo directory");
        fs::create_dir_all(&private).expect("private root");

        let object_format = format!("--object-format={object_format}");
        git(&base, &["init", "-q", "-b", "main", &object_format]);
        git(&base, &["config", "user.email", "tests@upstroke.local"]);
        git(&base, &["config", "user.name", "upstroke tests"]);
        // Line endings are pinned for the same reason the object format is
        // (§12, and `PR126-REVIEW2-NULL-TESTS-INHERIT-THE-HASH-FORMAT`): an
        // ambient Git setting that silently changes what a test observes.
        // With `core.autocrlf` on, as it is on the Windows guest, a blob
        // written as `A\n` is checked out as `A\r\n`, so a test comparing
        // checked-out content against what it wrote fails on that platform
        // alone while the blob is the one it asked for.
        git(&base, &["config", "core.autocrlf", "false"]);
        git(&base, &["config", "core.eol", "lf"]);
        // Whether `refs/replace/*` is honoured is pinned for the same reason
        // and against the same class of accident: an operator's
        // `core.useReplaceRefs = false`, or one an `init.templateDir` copied
        // into this repository's own config, decides what four of these
        // suites measure. See `pin_replacement_refs_in`, and
        // `without_ambient_replacement_controls` for the half a repository's
        // configuration cannot reach.
        pin_replacement_refs_in(&base);
        // `git worktree add` writes a reflog entry; keep the repository
        // self-contained so nothing depends on a global config.
        git(&base, &["config", "core.logAllRefUpdates", "true"]);
        fs::write(base.join("a.txt"), "one\n").expect("seed file");
        git(&base, &["add", "-A"]);
        git(&base, &["commit", "-q", "-m", "seed"]);
        let seed = git(&base, &["rev-parse", "HEAD"]);

        fs::write(base.join("b.txt"), "two\n").expect("second file");
        git(&base, &["add", "-A"]);
        git(&base, &["commit", "-q", "-m", "second"]);
        let head = git(&base, &["rev-parse", "HEAD"]);

        git(&base, &["checkout", "-q", "-b", "side", &seed]);
        fs::write(base.join("c.txt"), "side\n").expect("side file");
        git(&base, &["add", "-A"]);
        git(&base, &["commit", "-q", "-m", "side"]);
        let side = git(&base, &["rev-parse", "HEAD"]);
        git(&base, &["checkout", "-q", "main"]);

        // The run's public directory, where `RunLock::acquire` would have
        // created the cleanup lease a coordinator's ref writes hold
        // (`rundir::hold_cleanup_lease_for_child`). No run lock is taken over
        // this fixture, so the directory is made here for the lease file to
        // land in, exactly where the engine's own run directory puts it.
        fs::create_dir_all(crate::rundir::public_dir(&base, RUN_ID))
            .expect("the run's public directory");
        let manager =
            WorkspaceManager::derive(&base, &private, RUN_ID, "inc-1").expect("derive the manager");
        Self {
            _tree: Some(tree),
            root,
            base,
            private,
            manager,
            seed,
            head,
            side,
        }
    }

    /// Re-open a fixture a **previous process** built.
    ///
    /// A kill child dies by `std::process::abort()`, so its `Drop` never
    /// runs and its scratch tree survives it. The parent then has to speak
    /// about that tree — which repository, which private root, which
    /// commits — and re-deriving it is the only honest way: a value passed
    /// through an environment variable would be the child's belief about
    /// its own state, and the whole point of a kill test is that the
    /// child's beliefs did not survive.
    ///
    /// The manager is derived with the **same** run id and incarnation as
    /// [`Self::new`], because an intent records both and a reclaim that
    /// derived a different pair would be reclaiming another run's residue.
    pub(crate) fn adopt(root: PathBuf) -> Self {
        Self::adopt_based(root, Path::new(BASE))
    }

    /// [`Self::adopt`] over a fixture whose managed base is `below` its root,
    /// as [`Self::with_layout`] laid it out.
    pub(crate) fn adopt_based(root: PathBuf, below: &Path) -> Self {
        let base = root.join(below);
        let private = root.join("private");
        let head = git(&base, &["rev-parse", "main"]);
        let seed = git(&base, &["rev-parse", "main~1"]);
        let side = git(&base, &["rev-parse", "side"]);
        let manager = WorkspaceManager::derive(&base, &private, RUN_ID, "inc-1")
            .expect("derive the manager over an adopted fixture");
        Self {
            // The child aborted and handed no token over, so nothing this
            // process holds authorises the root. `Drop` reclaims it the way
            // it always did; see the note there.
            _tree: None,
            root,
            base,
            private,
            manager,
            seed,
            head,
            side,
        }
    }

    pub(crate) fn created(tag: &str) -> Self {
        let fixture = Self::new(tag);
        fixture
            .manager
            .create_execution_root(&mut NoHooks)
            .expect("create the execution root");
        fixture
    }

    /// [`Self::created`] with the managed base at `below` the root: C5's
    /// layout, [`EQUAL_DEPTH_BASE`].
    pub(crate) fn created_based(tag: &str, below: &Path) -> Self {
        let fixture = Self::with_layout(tag, "sha1", below);
        fixture
            .manager
            .create_execution_root(&mut NoHooks)
            .expect("create the execution root");
        fixture
    }

    /// [`Self::created`] over a SHA-256 repository, for the tests that assert
    /// something about both object formats.
    pub(crate) fn created_sha256(tag: &str) -> Self {
        let fixture = Self::with_object_format(tag, "sha256");
        fixture
            .manager
            .create_execution_root(&mut NoHooks)
            .expect("create the execution root");
        fixture
    }

    pub(crate) fn task(&self, key: &str, generation: u32) -> Slot {
        Slot::Task {
            key: key.to_owned(),
            generation,
        }
    }

    /// A task worktree at `head`, intent first.
    pub(crate) fn add_task(&self, hooks: &mut dyn EffectHooks, key: &str, generation: u32) -> Slot {
        let slot = self.task(key, generation);
        self.manager
            .write_intent(hooks, &slot)
            .expect("write the intent");
        self.manager
            .add_worktree(hooks, &slot, &self.head)
            .expect("add the worktree");
        slot
    }
}

impl Drop for Fixture {
    /// An acquired fixture is reclaimed by its own guard, whose `Drop`
    /// **matches** the reclaim's result -- panicking on a normal return and
    /// reporting on an unwinding one. This body is therefore only the
    /// adopted case.
    ///
    /// An adopted root is a dead child's tree. The child died by
    /// `std::process::abort()`, so its guard's `Drop` never ran and no token
    /// of this process's binds the root; [`ScratchTreeOwnership`] cannot be
    /// minted for a path `acquire` did not create, and it is right that it
    /// cannot. The removal is therefore made here, and its result is
    /// discarded rather than raised for the reason `ScratchTree`'s own
    /// unwinding arm gives: a panic raised from a `Drop` while the thread is
    /// already unwinding aborts the process and destroys the diagnosis of
    /// whatever actually failed. This file may name no print macro (its
    /// `effects/allowlist.toml` row allows `disallowed_methods` and
    /// `disallowed_types` and not `disallowed_macros`), so there is no
    /// channel to report it on either.
    fn drop(&mut self) {
        if self._tree.is_some() {
            return;
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

// -----------------------------------------------------------------------
// The primitives a topology module's test cannot reach for itself
// -----------------------------------------------------------------------

/// Write `bytes` at `path`, creating the parent directories.
///
/// This is a test's *worker*: in production an agent subprocess edits files
/// and the engine never does (DESIGN.md §4). A test has no agent, so it
/// writes what the agent would have written — and it does it here, where
/// the write is inside the reviewed funnel module, rather than in the
/// topology module whose whole point is that it cannot.
///
/// The file is created and then written, the two steps of `fs::write`, so a
/// test can act between them ([`WriteMoment::Created`]).
pub(crate) fn write_file(path: &Path, bytes: &[u8]) {
    use std::io::Write as _;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("the parent directory of a fixture file");
    }
    let mut file = fs::File::create(path).expect("write a fixture file");
    act_at(WriteMoment::Created, path);
    file.write_all(bytes).expect("write a fixture file");
}

/// Make a fifo at `path`, readable and writable by its owner alone.
#[cfg(unix)]
pub(crate) fn make_fifo(path: &Path) {
    let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .expect("a fixture path holds no interior NUL");
    // SAFETY: `name` is a live NUL-terminated path; `mkfifo` borrows it for
    // the duration of the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(
        made,
        0,
        "could not make the fifo {}: {}",
        path.display(),
        std::io::Error::last_os_error()
    );
}

/// Each path [`update_file`] has updated in this process, and the lock its
/// updates take turns on. Never pruned, one entry per path; shared ownership
/// is the lifecycle, as in `REGISTRY_LOCKS`: an update holds the `Arc` only
/// while it holds or waits for the lock. A poisoned lock is taken anyway: it
/// orders the updates and guards no value.
static UPDATES: std::sync::Mutex<
    std::collections::BTreeMap<PathBuf, std::sync::Arc<std::sync::Mutex<()>>>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Replace the file at `path` with the bytes `update` makes of the ones it
/// holds now, or leave it as it is when `update` answers `None`. `update` is
/// given `None` when there is no file or it cannot be read.
///
/// Nothing is written into `path` itself. The replacement is written beside
/// it, under its name with this process's id and `.tmp` appended, and renamed
/// over it, so a reader of `path` meets the file it held or its replacement
/// and never a part of either. An update cut short after its write began --
/// the process killed from another thread, or a panic -- leaves `path` as it
/// was and its part under the temporary name. Nothing is synced: the cut this
/// guards against is the process's, not the machine's.
///
/// Updates of one path in this process take turns, each holding the path's
/// lock from its read to its rename, so none reads a file another is about to
/// replace and none replaces one published since its own read. An update that
/// finds the turn taken acts at [`WriteMoment::Queued`] and then waits for it.
/// The lock is the last one taken: `update` runs inside the turn and takes no
/// lock and updates no fixture file. Another process is not kept out, so
/// `path` must be one this process alone updates.
pub(crate) fn update_file(path: &Path, update: impl FnOnce(Option<&[u8]>) -> Option<Vec<u8>>) {
    use std::sync::{Arc, PoisonError, TryLockError};

    let lock = {
        let mut table = UPDATES.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(table.entry(path.to_path_buf()).or_default())
    };
    let _turn = match lock.try_lock() {
        Ok(turn) => turn,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => {
            act_at(WriteMoment::Queued, path);
            lock.lock().unwrap_or_else(PoisonError::into_inner)
        }
    };
    let held = fs::read(path).ok();
    let Some(bytes) = update(held.as_deref()) else {
        return;
    };
    let mut name = path
        .file_name()
        .expect("a fixture file has a name")
        .to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary = path.with_file_name(name);
    write_file(&temporary, &bytes);
    fs::rename(temporary, path).expect("publish a fixture file");
}

/// Create `path` and every missing parent.
pub(crate) fn create_dir(path: &Path) {
    fs::create_dir_all(path).expect("create a fixture directory");
}

/// `fs::canonicalize`, spelt as the manager spells the paths it derives: on
/// Windows without the verbatim prefix (`strip_verbatim`), and elsewhere
/// exactly as `fs::canonicalize` returns it. A test that compares a path it
/// resolved with one the manager derived compares like spellings this way.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    super::strip_verbatim(
        fs::canonicalize(path)
            .unwrap_or_else(|error| panic!("canonicalizing {}: {error}", path.display())),
    )
}

/// Append `line` and a newline to the file at `path`, creating it: one line
/// of the log a hosted test's Windows role stand-ins share, written as the
/// Unix role scripts' `>>` writes it.
#[cfg(windows)]
pub(crate) fn append_line(path: &Path, line: &str) {
    use std::io::Write as _;

    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap_or_else(|error| panic!("opening {} to append: {error}", path.display()));
    file.write_all(format!("{line}\n").as_bytes())
        .unwrap_or_else(|error| panic!("appending to {}: {error}", path.display()));
}

/// A directory link at `link` naming `target`: the hand-made layout the
/// linked-registry tests plant where a run's `worktrees` registry would be
/// (R-C-REGISTRY). A topology module's test cannot make one.
///
/// A symbolic link on Unix. On Windows a junction, which needs no privilege
/// where a directory symbolic link does. A junction is a name-surrogate
/// reparse point, so std's `FileType::is_symlink` answers true for it and
/// `fs::canonicalize` follows it, and the manager pins it as it pins any
/// reparse point (`RegistrationStore::of`).
#[cfg(unix)]
pub(crate) fn link_directory(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap_or_else(|error| {
        panic!(
            "linking {} to {}: {error}",
            link.display(),
            target.display()
        )
    });
}

/// See the Unix half. `mklink` is `cmd`'s own command, so `cmd /D /C` makes
/// the junction, its line passed raw: `cmd` reads its command line itself
/// rather than as a program's runtime splits arguments.
#[cfg(windows)]
pub(crate) fn link_directory(target: &Path, link: &Path) {
    use std::os::windows::process::CommandExt as _;

    let output = Command::new("cmd")
        .args(["/D", "/C"])
        .raw_arg(format!(
            "mklink /J \"{}\" \"{}\"",
            link.display(),
            target.display()
        ))
        .output()
        .unwrap_or_else(|error| {
            panic!(
                "linking {} to {}: {error}",
                link.display(),
                target.display()
            )
        });
    assert!(
        output.status.success(),
        "linking {} to {}: {}{}",
        link.display(),
        target.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Remove the directory link at `link`, of the kind [`link_directory`] makes,
/// and nothing it names: a junction is removed as a directory, a symbolic link
/// as a file.
pub(crate) fn unlink_directory(link: &Path) {
    #[cfg(windows)]
    let removed = fs::remove_dir(link);
    #[cfg(not(windows))]
    let removed = fs::remove_file(link);
    removed.unwrap_or_else(|error| panic!("unlinking {}: {error}", link.display()));
}

/// Set the Unix mode of `path`: how a test in a topology module, which cannot
/// name `set_permissions`, makes a directory one the engine cannot write.
#[cfg(unix)]
pub(crate) fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|error| panic!("set the mode of {}: {error}", path.display()));
}

/// Restores a directory's mode to `0755` when dropped, so a fixture a test
/// made unwritable is reclaimable again whatever the test did.
#[cfg(unix)]
pub(crate) struct ModeRestored {
    path: PathBuf,
}

#[cfg(unix)]
impl ModeRestored {
    pub(crate) fn of(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
        }
    }
}

#[cfg(unix)]
impl Drop for ModeRestored {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;
        if fs::set_permissions(&self.path, fs::Permissions::from_mode(0o755)).is_err() {
            // Gone already, or not ours to restore: the scratch tree's own
            // reclaim reports what it cannot remove.
        }
    }
}

/// A fan-out directory the object store already holds, to construct Git's
/// temporary object file in.
///
/// Git creates the fan-out directory when it is missing and writes the
/// temporary file inside it, so any two-hexadecimal-digit name would do; one
/// that already exists puts the file beside real objects, which is the shape
/// the trace in
/// [`temporary_object_files`](crate::workspace_manager::temporary_object_files)
/// records. Shared by the three places a test constructs the element —
/// `construct_element`, `plant_stage_residue` and the dispatch
/// materialization test — so that none of them plants at the object root,
/// where the arm the scan always had would see it and the fan-out arm this
/// element is evidence for would not be exercised
/// (`PR258-GRID-PLANTS-AT-THE-OBJECT-ROOT`).
pub(crate) fn fan_out_directory(objects: &Path) -> PathBuf {
    let mut names: Vec<PathBuf> = fs::read_dir(objects)
        .expect("the object directory")
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path.file_name().is_some_and(|name| {
                    let name = name.to_string_lossy();
                    name.len() == 2 && name.chars().all(|character| character.is_ascii_hexdigit())
                })
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .next()
        .expect("a store with objects in it has a fan-out directory")
}

/// Remove `path` if it is there. Idempotent, like every reclaim.
pub(crate) fn remove_file(path: &Path) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("removing {}: {error}", path.display()),
    }
}

/// Remove the empty directory at `path`: a worker's file operation, standing
/// for a tool that removes a directory it has emptied.
pub(crate) fn remove_dir(path: &Path) {
    fs::remove_dir(path)
        .unwrap_or_else(|error| panic!("removing the directory {}: {error}", path.display()));
}

/// Rename `from` to `to`: an operator's file operation, standing for someone
/// who moves a directory aside and later puts it back.
pub(crate) fn rename(from: &Path, to: &Path) {
    fs::rename(from, to)
        .unwrap_or_else(|error| panic!("renaming {} to {}: {error}", from.display(), to.display()));
}

/// Run this test binary again, `--exact --ignored`, with `env` set, and
/// return its exit status.
///
/// The kill-test shape `src/rundir.rs` established: `Injection::Kill` is
/// `std::process::abort()`, a real process death, so the child has to be a
/// real process and the claim is what it left on disk. `env` is a list
/// rather than a map so a caller can pass the same key twice and see the
/// last win, exactly as `Command` does.
pub(crate) fn run_kill_child(test: &str, env: &[(&str, &OsStr)]) -> std::process::ExitStatus {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    command
        .args(["--exact", test, "--ignored", "--nocapture"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (key, value) in env {
        command.env(key, value);
    }
    command.status().expect("spawn the kill child")
}

/// Run this test binary with `--list --format=terse`, passing `current_exe()`
/// directly as an OS path without UTF-8 conversion. On Unix, sets an ASCII
/// `argv[0]` so libtest's `std::env::args()` succeeds even when `current_exe()`
/// resolves to a non-UTF-8 path via an ASCII symlink.
pub(crate) fn list_current_tests() -> Output {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.arg0("upstroke-test");
    }
    command
        .args(["--list", "--format=terse"])
        .output()
        .expect("libtest listing executes the current test binary")
}

/// [`run_kill_child`] with a deadline: `Some` with the child's exit status
/// once it ends within `bound`, and `None` when it has not — and then the
/// child has been killed and reaped before this returns, so a child that
/// wedges neither holds its caller past the bound nor outlives the call.
///
/// Spawned exactly as [`run_kill_child`] spawns it, and polled (`try_wait`,
/// then a 10 ms sleep) rather than blocked on, so a child that ends is
/// answered for within one poll of its end. The kill is the child's own
/// (`Child::kill`): a process the child started is not killed with it.
pub(crate) fn run_kill_child_within(
    test: &str,
    env: &[(&str, &OsStr)],
    bound: std::time::Duration,
) -> Option<std::process::ExitStatus> {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    command
        .args(["--exact", test, "--ignored", "--nocapture"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command.spawn().expect("spawn the kill child");
    let deadline = std::time::Instant::now() + bound;
    loop {
        if let Some(status) = child.try_wait().expect("poll the kill child") {
            return Some(status);
        }
        if std::time::Instant::now() >= deadline {
            child
                .kill()
                .expect("kill the kill child the deadline ended");
            child
                .wait()
                .expect("reap the kill child the deadline ended");
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Run this test binary again, `--exact --ignored --nocapture`, with `env` set
/// and its stdout piped, adopted by a [`readiness::Producer`]: the caller waits
/// for the line the helper prints once it is ready, and the child is
/// terminated, reaped and its reader joined when the producer drops, however
/// the caller's scope ends.
///
/// For the suites under `src/engine/topology/**`, where `clippy.toml` denies
/// `std::process::Command` to tests as well as production and which therefore
/// cannot spawn a helper of their own.
///
/// Unix only, because its one caller is: the helper it spawns holds a shared
/// `flock`, which Windows has no counterpart of. An ungated definition with a
/// `cfg(unix)` caller is dead code on the Windows legs, and CI's `-D warnings`
/// makes that a build error the Linux box cannot see (`#275`, CI run
/// 34693369689).
#[cfg(unix)]
pub(crate) fn spawn_ready_helper(
    test: &str,
    env: &[(&str, &OsStr)],
) -> crate::agent::proc::test_support::readiness::Producer {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    command
        .args(["--exact", test, "--ignored", "--nocapture"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (key, value) in env {
        command.env(key, value);
    }
    crate::agent::proc::test_support::readiness::Producer::adopt(
        command.spawn().expect("spawn the ready helper"),
    )
}

// -----------------------------------------------------------------------
// Acting at one moment of a fixture write
// -----------------------------------------------------------------------

/// A moment of [`write_file`] or [`update_file`] at which a test can act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteMoment {
    /// `write_file` has created its file, and so emptied it, and has not
    /// written its bytes: where a write cut short leaves its file empty.
    Created,
    /// `update_file` has found its path's turn taken by another update of
    /// this process, and is about to wait for it.
    Queued,
}

/// What a test does at that moment, given the path written or updated.
pub(crate) type WriteAct = Box<dyn FnOnce(&Path)>;

/// An act armed at the next moment of its kind on this thread, disarmed by
/// dropping it, so a test that unwinds leaves nothing for whatever runs next
/// on this thread.
pub(crate) struct WritePlanting {
    /// Not `Send`: the armed act is this thread's.
    _not_send: PhantomData<*const ()>,
}

impl Drop for WritePlanting {
    fn drop(&mut self) {
        WRITE_ACT.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        });
    }
}

/// Run `act` once, on this thread, at the next `moment` that comes on it. An
/// act that panics cuts the write short there.
///
/// Thread-local for the reason the removal observer is: the suite runs tests
/// in parallel, so only the thread that armed it is watched.
pub(crate) fn at_next_write(moment: WriteMoment, act: WriteAct) -> WritePlanting {
    WRITE_ACT.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some((moment, act));
        }
    });
    WritePlanting {
        _not_send: PhantomData,
    }
}

/// Take this thread's act if it is armed at `moment`, and run it on `path`.
/// Taken before it runs, so it runs once, and a fixture write it makes itself
/// runs unwatched.
fn act_at(moment: WriteMoment, path: &Path) {
    let mut armed = None;
    WRITE_ACT.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if slot.as_ref().is_some_and(|(at, _)| *at == moment) {
                armed = slot.take();
            }
        }
    });
    if let Some((_, act)) = armed {
        act(path);
    }
}

// -----------------------------------------------------------------------
// A run's cleanup lease, observed told apart, and made unobservable
// -----------------------------------------------------------------------

/// One observation of the cleanup lease of the run whose public directory is
/// `public`, made as `rundir`'s own probe makes it and answered told apart:
/// `Ok(true)` held, `Ok(false)` free, or the error that answered neither.
///
/// The production observation (`rundir::observe_cleanup_hold`, through
/// `cleanup::is_held`) is fail-closed: a lease file that will not open, or a
/// `flock` that fails other than `EWOULDBLOCK`, reads held, because an
/// inspection that failed is no evidence that cleanup finished. That answer
/// is right for a resume deciding whether to take a run, and wrong for a test
/// deciding whether to wait: a wait that reads an inspection error as a holder
/// retries the error until it passes. So the probe is the same -- the lease
/// file opened for reading and writing and never created, an exclusive
/// `flock` asked for without blocking and given straight back -- and only the
/// answer differs: what the production observation reads held because it
/// failed is the error here. A lease file that does not exist is free, as
/// there. A release that fails is an error too, because the exclusive hold
/// would then outlive the observation in any fork made meanwhile.
///
/// # Errors
///
/// The open's error other than `NotFound`, the take's other than
/// `EWOULDBLOCK`, or the release's.
#[cfg(unix)]
pub(crate) fn observe_cleanup_lease(public: &Path) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd as _;

    let lease = match fs::File::options()
        .read(true)
        .write(true)
        .open(public.join("cleanup.lock"))
    {
        Ok(lease) => lease,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    // SAFETY: `lease` owns a live descriptor, and `flock` takes an integer
    // and a flag and reads nothing through a pointer.
    if unsafe { libc::flock(lease.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = std::io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN => Ok(true),
            _ => Err(error),
        };
    }
    // SAFETY: as above.
    if unsafe { libc::flock(lease.as_raw_fd(), libc::LOCK_UN) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(false)
}

/// [`observe_cleanup_lease`] where there is no lease: the cleanup lease is
/// Unix's (`rundir::hold_cleanup_lease_for_child`), and the production
/// observation answers free elsewhere without opening anything, so there is
/// nothing to tell apart and nothing that can fail.
#[cfg(not(unix))]
pub(crate) fn observe_cleanup_lease(public: &Path) -> std::io::Result<bool> {
    Ok(crate::rundir::observe_cleanup_hold(
        public,
        &mut crate::rundir::NoHooks,
    ))
}

// The file a test on this thread made unreadable, and the mode to put back,
// until a lease wait's observation reads the lease held
// (`a_wait_read_the_lease_held`). Thread-local for the removal observer's
// reason above: a test's lease waits run on the thread of the test that armed
// it, and a process-wide slot would be another test's as often as this one's.
#[cfg(unix)]
thread_local! {
    static UNREADABLE_UNTIL_READ_HELD: RefCell<Option<(PathBuf, u32)>> =
        const { RefCell::new(None) };
}

/// Make the file at `path` unreadable to this process, mode `000`, until a
/// lease wait on this thread reads the run's cleanup lease held: that wait's
/// acknowledgement puts the mode back ([`a_wait_read_the_lease_held`]), and
/// dropping the answer puts it back otherwise. The inspection error a wait
/// meets is then real, `EACCES`, and lasts exactly until a wait has read it as
/// a holder: a wait that tells an inspection error from a holder fails on it,
/// and one that reads the error as a holder clears it by reading it so, and
/// passes.
///
/// # Panics
///
/// When a file is already armed on this thread; when the mode cannot be read
/// or set; and when `path` still opens for reading at mode `000`: root, or a
/// process holding `CAP_DAC_OVERRIDE`, opens through it, and a test built on
/// the error would then measure nothing. The mode has been put back before
/// that panic.
#[cfg(unix)]
pub(crate) fn unreadable_until_read_held(path: &Path) -> UnreadableUntilReadHeld {
    use std::os::unix::fs::PermissionsExt as _;

    let mode = fs::metadata(path)
        .unwrap_or_else(|error| panic!("the mode of {}: {error}", path.display()))
        .permissions()
        .mode();
    UNREADABLE_UNTIL_READ_HELD.with(|slot| {
        let mut slot = slot.borrow_mut();
        assert!(
            slot.is_none(),
            "one file is made unreadable at a time on this thread"
        );
        *slot = Some((path.to_path_buf(), mode));
    });
    let armed = UnreadableUntilReadHeld {
        _not_send: PhantomData,
    };
    set_mode(path, 0o000);
    match fs::File::open(path) {
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => armed,
        opened => panic!(
            "prerequisite not met: {} answered {opened:?} at mode 000, so the mode bit did not \
             bind (running as root or with CAP_DAC_OVERRIDE); this needs an unprivileged user",
            path.display()
        ),
    }
}

/// [`unreadable_until_read_held`]'s file, armed on this thread: whether it is
/// unreadable still, and its mode put back when this drops, if no lease wait
/// put it back first.
#[cfg(unix)]
pub(crate) struct UnreadableUntilReadHeld {
    /// Not `Send`: the slot it ends is this thread's.
    _not_send: PhantomData<*const ()>,
}

#[cfg(unix)]
impl UnreadableUntilReadHeld {
    /// Whether no lease wait on this thread has read the lease held since the
    /// file was made unreadable: it is unreadable still.
    pub(crate) fn never_read_held(&self) -> bool {
        UNREADABLE_UNTIL_READ_HELD.with(|slot| slot.borrow().is_some())
    }
}

#[cfg(unix)]
impl Drop for UnreadableUntilReadHeld {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;

        let Some((path, mode)) = UNREADABLE_UNTIL_READ_HELD.with(|slot| slot.borrow_mut().take())
        else {
            return;
        };
        if fs::set_permissions(&path, fs::Permissions::from_mode(mode)).is_err() {
            // Gone already, with the scratch tree it was in: nothing to put
            // back, and the tree's own reclaim reports what it cannot remove.
        }
    }
}

/// A lease wait's acknowledgement of an observation that read the run's
/// cleanup lease held, on this thread: put back the mode of the file
/// [`unreadable_until_read_held`] armed, if one is armed, and nothing
/// otherwise.
#[cfg(unix)]
pub(crate) fn a_wait_read_the_lease_held() {
    if let Some((path, mode)) = UNREADABLE_UNTIL_READ_HELD.with(|slot| slot.borrow_mut().take()) {
        set_mode(&path, mode);
    }
}

// -----------------------------------------------------------------------
// A fork parked with one inherited descriptor, held until it is released
// -----------------------------------------------------------------------

/// A child of this process, forked and parked before it exits, holding the
/// one descriptor it was forked to hold.
///
/// A `fork` copies the whole descriptor table, so the child holds a copy of
/// every descriptor this process had open at that instant, and a copy of a
/// run's cleanup lease -- open in this process for the life of a ref write,
/// `rundir::hold_cleanup_lease_for_child` -- holds the shared `flock` with
/// it. That is the window every spawn in this process has between its
/// `fork` and its `exec`; this value makes one such window last as long as
/// a test needs, with the one descriptor it is meant to model and nothing
/// of any other test's.
///
/// **The protocol, as it runs.** The parent computes the ceiling of its own
/// descriptor table ([`descriptor_ceiling`]) and forks. The child, before
/// anything else, closes every inherited descriptor above stdio except the
/// one it keeps and its end of a socket pair, each close checked
/// ([`close_above_stdio_except`]); writes one report to the socket -- its
/// pid after a complete sweep, or the descriptor it could not close and
/// the errno -- and then, parked, blocks on a read of the same socket until
/// [`Self::release`] writes to it or the parent dies, on which it `_exit`s.
/// The child never `exec`s: its exit closes its copy exactly as an `exec`'s
/// `CLOEXEC` would, and there is no `Command`, no spawn whose return could
/// come early and no thread to join. The report arriving is the proof that
/// the child is alive, parked and holding its copy with nothing else, and
/// the constructor returns only once it has; nothing about the child is
/// inferred from a clock. A report of a failed sweep, or none within
/// [`READY_BOUND`], fails the constructor after the child has been
/// collected -- killed first if it is still there -- so a helper that could
/// not isolate its child never announces one. The child's copy of the
/// parent's socket end goes with the sweep, so the parent's death ends the
/// read with EOF and the child does not outlive it parked.
///
/// Every stage that can block is bounded, and each bound starts when its
/// stage does: the wait for the report by `READY_BOUND`, one deadline the
/// reads look at before every turn; the reap after a release, or after a
/// drop, by [`REAP_BOUND`] ([`Self::reap_bound`] lowers it), past which
/// the child is killed and then collected within the same bound again --
/// every observation one `waitpid` with `WNOHANG` that nothing retries,
/// every rest between two of them one `nanosleep` that nothing makes again
/// ([`rest_within`]), and the release one write that is not made again.
/// [`Self::is_alive`] asks the kernel whether the child has ended rather
/// than the signal table whether its pid exists, and collects a child that
/// has, so a zombie never reads as alive. Dropping this value releases and
/// reaps the child, while unwinding too, never panics doing it, and says on
/// stderr ([`say_on_stderr`], nothing made again) what it could not do and
/// the state the child is left in: collected with its status when only the
/// release failed, uncollected with the step that failed otherwise.
/// [`Self::kept`] names the two descriptors the child holds above stdio.
#[cfg(unix)]
pub(crate) struct ParkedFork {
    pid: libc::pid_t,
    kept: libc::c_int,
    socket: libc::c_int,
    release: Option<std::os::unix::net::UnixStream>,
    reap_bound: std::time::Duration,
    /// The status of a child already collected, by [`Self::is_alive`] or by
    /// a release, so it is never waited for twice.
    ended: Cell<Option<std::process::ExitStatus>>,
}

/// How long [`ParkedFork::holding`] waits for the child's report before it
/// collects the child and fails: a bound on a child that wedges before it
/// parks, never a measure of a healthy one, which reports in microseconds.
#[cfg(unix)]
pub(crate) const READY_BOUND: std::time::Duration = std::time::Duration::from_secs(60);

/// The tick of each read the constructor makes while it waits for the report:
/// the handshake socket's own timeout, set once, before the fork, while both
/// ends are open. The bound on the whole wait is [`READY_BOUND`], one deadline
/// from the fork that no tick, interruption or short read restarts
/// ([`read_report_within`]); the tick only bounds a single read so that the
/// deadline is looked at.
#[cfg(unix)]
pub(crate) const READY_TICK: std::time::Duration = std::time::Duration::from_millis(100);

/// How long a release, or a drop, waits for the released child to exit
/// before it kills it.
#[cfg(unix)]
pub(crate) const REAP_BOUND: std::time::Duration = std::time::Duration::from_secs(10);

/// The child's report: a tag byte and two native-endian `c_int`s -- the
/// pid and zero after a complete sweep, the descriptor and the errno after
/// a close that failed.
#[cfg(unix)]
pub(crate) const REPORT_LEN: usize = 9;
#[cfg(unix)]
const REPORT_PARKED: u8 = 0;
#[cfg(unix)]
const REPORT_CLOSE_FAILED: u8 = 1;

#[cfg(unix)]
impl ParkedFork {
    /// Park a fork that holds a copy of the cleanup lease of the run whose
    /// public directory is `public`, taken exactly as a ref write takes it.
    ///
    /// The copy is opened on a `Command` this never spawns, the fork is made
    /// while the copy is open, and the copy is then closed: what remains is
    /// the parked child's inherited descriptor, the shared `flock` with it.
    pub(crate) fn holding_the_lease_of(public: &Path) -> Self {
        use std::os::fd::AsRawFd as _;

        let mut never_spawned = Command::new("true");
        let copy = crate::rundir::hold_cleanup_lease_for_child(&mut never_spawned, public)
            .expect("the run directory exists, so its lease can be taken")
            .expect("Unix hands the child a hold");
        let parked = Self::holding(copy.as_raw_fd());
        drop(copy);
        parked
    }

    /// Park a fork that keeps `kept`, a descriptor open in this process, and
    /// nothing else of this process's above stdio. Returns once the child has
    /// reported itself parked.
    ///
    /// # Panics
    ///
    /// When the child reports a descriptor its sweep could not close, or
    /// reports nothing within [`READY_BOUND`] of the fork -- one deadline,
    /// whatever interrupts or shortens the reads that wait for the report.
    /// The child has been collected -- killed first if it was still there --
    /// before the panic, whose message names its pid and, for a failed close,
    /// the descriptor and the error.
    pub(crate) fn holding(kept: libc::c_int) -> Self {
        use std::os::fd::AsRawFd as _;

        let (release, child_end) =
            std::os::unix::net::UnixStream::pair().expect("a socket pair for the park handshake");
        release
            .set_read_timeout(Some(READY_TICK))
            .expect("bound each read of the child's report, while both ends are open");
        let socket = child_end.as_raw_fd();
        let listed = listed_descriptors();
        let ceiling = descriptor_ceiling(&listed);
        // SAFETY: `fork` takes nothing and reads nothing. Its child runs
        // `park` as its first act and nothing else: only async-signal-safe
        // syscalls, no allocation, no lock, and it never returns into this
        // process's state, which is what forking a threaded process asks of
        // the child.
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            // SAFETY: this is that child, before anything else.
            unsafe { park(kept, socket, ceiling, &listed) }
        }
        assert!(pid > 0, "fork: {}", std::io::Error::last_os_error());
        let report_deadline = std::time::Instant::now() + READY_BOUND;
        // This process's copy of the child's end is closed now, so the
        // child's read can only be ended by a release or by this process's
        // death.
        drop(child_end);
        let parked = Self {
            pid,
            kept,
            socket,
            release: Some(release),
            reap_bound: REAP_BOUND,
            ended: Cell::new(None),
        };
        let mut parent_end = parked
            .release
            .as_ref()
            .expect("the parent's end is open until a release");
        let report = match read_report_within(&mut parent_end, report_deadline) {
            Ok(report) => report,
            Err(error) => {
                let collected = parked.collect(std::time::Duration::ZERO);
                panic!(
                    "the parked child {pid} reported nothing within {READY_BOUND:?}: {error}; \
                     killed and reaped: {collected:?}"
                );
            }
        };
        let (tag, first, second) = decode_report(&report);
        match tag {
            REPORT_PARKED => {
                assert_eq!(
                    first, pid,
                    "the child that reported itself parked is the one that was forked"
                );
                parked
            }
            REPORT_CLOSE_FAILED => {
                let collected = parked.collect(REAP_BOUND);
                let reason = if second == 0 {
                    String::from("the close answered success and the descriptor read open after it")
                } else {
                    std::io::Error::from_raw_os_error(second).to_string()
                };
                panic!(
                    "the parked child {pid} could not close inherited descriptor {first}: {reason}; \
                     it exited before parking and was reaped: {collected:?}"
                );
            }
            other => {
                let collected = parked.collect(std::time::Duration::ZERO);
                panic!(
                    "the parked child {pid} sent a report tagged {other}, which is neither \
                     outcome; killed and reaped: {collected:?}"
                );
            }
        }
    }

    /// The parked child's pid.
    pub(crate) fn pid(&self) -> libc::pid_t {
        self.pid
    }

    /// The two descriptors the child holds above stdio, by the numbers this
    /// process opened them under, which the child's table shares: the one it
    /// was forked to hold, then its socket end.
    pub(crate) fn kept(&self) -> [libc::c_int; 2] {
        [self.kept, self.socket]
    }

    /// This fork with `bound` in place of [`REAP_BOUND`] as the time a
    /// release or a drop gives the child to exit before killing it: for a
    /// test whose child is meant to be killed, so that it does not pay ten
    /// seconds to see the kill.
    pub(crate) fn reap_bound(mut self, bound: std::time::Duration) -> Self {
        self.reap_bound = bound;
        self
    }

    /// Whether the child has not ended, as the kernel answers it: `waitpid`
    /// with `WNOHANG` on this child's pid reports nothing while the child
    /// runs or is stopped, and collects it once it has ended. A child found
    /// ended is collected here and its status kept for the release, so a
    /// zombie never reads as alive and the pid is never waited for twice.
    /// An observation a signal interrupted observed nothing and is made
    /// again, after a rest of the observation tick ([`rest_within`]), within
    /// the reap bound of this call; one that failed otherwise, or was
    /// interrupted for the whole bound, answered neither alive nor ended,
    /// and this panics saying so rather than answer either.
    pub(crate) fn is_alive(&self) -> bool {
        if self.ended.get().is_some() {
            return false;
        }
        let started = std::time::Instant::now();
        loop {
            match self.observe() {
                Ok(Observed::NotEnded) => return true,
                Ok(Observed::Ended(status)) => {
                    self.ended.set(Some(status));
                    return false;
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                    assert!(
                        started.elapsed() < self.reap_bound,
                        "waitpid({}, WNOHANG) was interrupted at every observation for {:?}: {error}",
                        self.pid,
                        self.reap_bound
                    );
                }
                Err(error) => panic!("waitpid({}, WNOHANG): {error}", self.pid),
            }
            rest_within(
                OBSERVE_TICK,
                self.reap_bound.saturating_sub(started.elapsed()),
            );
        }
    }

    /// One observation of the child, `waitpid` with `WNOHANG`, as the
    /// kernel answers it: ended with its status, not ended -- running or
    /// stopped -- or the error the call answered, an interruption included.
    /// Nothing is retried here: the caller's loop, and its deadline, decide
    /// whether another observation is made (`PR320-R4-MAIN-001`,
    /// `PR320-R4-REG-002`).
    fn observe(&self) -> std::io::Result<Observed> {
        observe_child(self.pid)
    }

    /// Let the child go on to its exit, and reap it: its exit status, within
    /// the reap bound of the release or after a kill.
    ///
    /// # Panics
    ///
    /// When the release could not be written and the child then had to be
    /// killed -- the message says both, and the status the killed child was
    /// collected with -- or when the child could not be observed, killed or
    /// collected within the bounds: the message names the pid, the step and
    /// the state the child is left in, and the release's own failure when
    /// there was one too. Whatever the kernel allowed has been collected
    /// before the panic.
    pub(crate) fn release(mut self) -> std::process::ExitStatus {
        let reaped = self.release_and_reap();
        match (reaped.collected, reaped.released) {
            (Ok((status, false)), _) | (Ok((status, true)), Ok(())) => status,
            (Ok((status, true)), Err(write)) => panic!(
                "release the parked child {}: its release could not be written: {write}; it was \
                 killed at the end of {:?} and collected: {status}",
                self.pid, self.reap_bound
            ),
            (Err(collect), Ok(())) => panic!("release the parked child {}: {collect}", self.pid),
            (Err(collect), Err(write)) => panic!(
                "release the parked child {}: {collect}; its release could not be written \
                 either: {write}",
                self.pid
            ),
        }
    }

    /// The release and the reap, shared by [`Self::release`] and `Drop`: the
    /// release byte is written once ([`write_release`]) -- a write that
    /// neither waits for the child to read it, so a stopped child does not
    /// block it, nor is made again, so an interruption does not hold the
    /// owner outside its bound -- this process's end of the socket is
    /// dropped, so a child the byte did not reach reads EOF instead, and the
    /// child is then collected within the reap bound, killed first if it is
    /// still there at the end. Never panics, so `Drop` can run it while
    /// unwinding. The answer keeps the collection and the write apart
    /// ([`Reaped`]): a child killed and collected after a write that failed
    /// is collected, and the write failed, and neither is read as the other
    /// (`PR320-R5-MAIN-003`, `PR320-R5-REG-003`). A child that ended by
    /// itself, before or despite a failed write, ended the way its status
    /// says.
    fn release_and_reap(&mut self) -> Reaped {
        if let Some(status) = self.ended.get() {
            return Reaped {
                collected: Ok((status, false)),
                released: Ok(()),
            };
        }
        let released = match self.release.take() {
            // The stream is dropped at the end of this arm: the EOF that
            // releases a child the byte did not reach.
            Some(mut release) => write_release(&mut release),
            None => Ok(()),
        };
        Reaped {
            collected: self.collect(self.reap_bound),
            released,
        }
    }

    /// Collect the child within `bound`, killing it first if it is still
    /// there at the end of it: its status, and whether the kill was needed.
    /// Observed through `waitpid` with `WNOHANG` every [`OBSERVE_TICK`]
    /// rather than blocked on, so the bound is the bound whatever the child
    /// is doing and whatever the observations answer: one a signal
    /// interrupted observed nothing and costs the tick, never a retry of its
    /// own, a rest a signal or a policy cuts short costs less than the tick
    /// and is not made again ([`rest_within`], `PR320-R5-MAIN-006`), and the
    /// collection after the kill is observed the same way, within the reap
    /// bound from the kill, never blocked on (`PR320-R4-MAIN-001`,
    /// `PR320-R4-REG-002`). `bound` is how long the
    /// child is given to end by itself -- the reap bound after a release,
    /// nothing at all when the constructor failed -- and the reap bound is
    /// how long a killed child is given to be collected.
    ///
    /// # Errors
    ///
    /// Each names the pid, the step and what was observed -- the child
    /// alive at the last observation, or unobserved with the last answer --
    /// never more than was observed: a kill that was sent is a kill that
    /// was sent, and a child that read its release and ended on its own
    /// while its owner's observations were interrupted is a child that was
    /// sent a signal it never received, which the collection of it says by
    /// its status. So that a release can panic with it and a drop can print
    /// it: an observation that failed otherwise than by interruption, after
    /// which nothing is killed -- a pid that a failed observation cannot
    /// prove uncollected is not this fork's to signal; a kill the OS refused;
    /// or a kill sent and the child not collected within the reap bound of it.
    fn collect(
        &self,
        bound: std::time::Duration,
    ) -> std::io::Result<(std::process::ExitStatus, bool)> {
        if let Some(status) = self.ended.get() {
            return Ok((status, false));
        }
        let before_the_kill = match self.observed_within(bound) {
            Ok(Collected::Ended(status)) => return Ok((status, false)),
            Ok(Collected::Outlasted(last)) => last,
            Err(error) => {
                return Err(std::io::Error::new(
                    error.kind(),
                    format!(
                        "waitpid({}, WNOHANG): {error}; the child is left as it was, uncollected",
                        self.pid
                    ),
                ));
            }
        };
        // SAFETY: `kill` takes a pid and a signal by value. The pid is this
        // fork's child, which no observation above collected -- each
        // answered not ended, or nothing at all -- and so is still this
        // process's uncollected child: it cannot have been reused.
        if unsafe { libc::kill(self.pid, libc::SIGKILL) } == -1 {
            let error = std::io::Error::last_os_error();
            return Err(std::io::Error::new(
                error.kind(),
                format!(
                    "kill the parked child {} at the end of {bound:?}: {error}; the child is \
                     left uncollected, {}",
                    self.pid,
                    match before_the_kill {
                        None => String::from("alive at the last observation"),
                        Some(last) => format!("unobserved, the last observation answering: {last}"),
                    }
                ),
            ));
        }
        match self.observed_within(self.reap_bound) {
            Ok(Collected::Ended(status)) => Ok((status, true)),
            Ok(Collected::Outlasted(last)) => Err(std::io::Error::other(format!(
                "the parked child {} was sent SIGKILL at the end of {bound:?} and not collected \
                 within another {:?}; {}",
                self.pid,
                self.reap_bound,
                match last {
                    None => String::from("not ended at the last observation"),
                    Some(last) => format!("unobserved, the last observation answering: {last}"),
                }
            ))),
            Err(error) => Err(std::io::Error::new(
                error.kind(),
                format!(
                    "waitpid({}, WNOHANG) after the kill: {error}; the child was sent SIGKILL and \
                     is left uncollected",
                    self.pid
                ),
            )),
        }
    }

    /// Observe the child every [`OBSERVE_TICK`] until it has ended or
    /// `bound` runs out, from now: its status, kept for the release, or what
    /// the last observation answered at the end of the bound -- nothing, or
    /// the interruption. A `bound` of zero is one observation. Each rest
    /// between two observations is one `nanosleep` of the tick, or of what
    /// is left of `bound` when that is less, and a rest a signal or a policy
    /// cuts short is not made again ([`rest_within`]): the loop looks at the
    /// bound next, whatever the rest answered (`PR320-R5-MAIN-006`).
    ///
    /// # Errors
    ///
    /// An observation that failed otherwise than by interruption, as it was.
    fn observed_within(&self, bound: std::time::Duration) -> std::io::Result<Collected> {
        let started = std::time::Instant::now();
        // What the observation answered, set by every observation that did
        // not end the loop before it is read.
        let mut interrupted: Option<std::io::Error>;
        loop {
            match self.observe() {
                Ok(Observed::Ended(status)) => {
                    self.ended.set(Some(status));
                    return Ok(Collected::Ended(status));
                }
                Ok(Observed::NotEnded) => interrupted = None,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                    interrupted = Some(error);
                }
                Err(error) => return Err(error),
            }
            if started.elapsed() >= bound {
                return Ok(Collected::Outlasted(interrupted));
            }
            rest_within(OBSERVE_TICK, bound.saturating_sub(started.elapsed()));
        }
    }
}

/// What a release and reap came to ([`ParkedFork::release_and_reap`]): the
/// collection and the release write, each as it answered. A write that
/// failed and a child the kill then ended and the owner collected are both
/// facts, and neither stands in for the other (`PR320-R5-MAIN-003`,
/// `PR320-R5-REG-003`).
#[cfg(unix)]
struct Reaped {
    /// The child's status and whether the kill was needed, or the error that
    /// names the step and the state the child is left in
    /// ([`ParkedFork::collect`]).
    collected: std::io::Result<(std::process::ExitStatus, bool)>,
    /// The release write's own answer: `Ok` when the byte was written or
    /// there was nothing left to write.
    released: std::io::Result<()>,
}

#[cfg(unix)]
impl Drop for ParkedFork {
    fn drop(&mut self) {
        // Best effort by nature: a drop has no caller to answer to, the
        // status is `release`'s to return, and a panic here would abort a
        // test already unwinding through it. What a drop guarantees is what
        // `release_and_reap` does before it returns anything at all: the
        // child is released and collected, killed first past the reap bound,
        // every step bounded. What it could not do is said on stderr, the
        // one channel a drop has, each state as it is (`PR320-R4-MAIN-003`):
        // a release that could not be written, with the child killed and
        // collected after it and its status (`PR320-R5-MAIN-003`,
        // `PR320-R5-REG-003`); or a child left uncollected -- alive after a
        // kill the OS refused, killed and not collected, or not observed --
        // with the error that names the step, and the release's failure too
        // when there was one. Said through `say_on_stderr`, which writes the
        // descriptor itself and makes nothing again: an interrupted or
        // refused write ends the saying and never the drop's bound, and an
        // error is never a panic (`PR320-R5-MAIN-001`, `PR320-R5-REG-001`).
        // This file forbids the print macros (`PR6-LANEF-004`, the header).
        // A stderr that cannot be written leaves a drop no channel at all.
        let reaped = self.release_and_reap();
        let line = match (&reaped.collected, &reaped.released) {
            (Ok((_, false)), _) | (Ok((_, true)), Ok(())) => return,
            (Ok((status, true)), Err(write)) => format!(
                "[the parked child {} could not be released by its owner's drop: {write}; it was \
                 killed at the end of {:?} and collected: {status}]\n",
                self.pid, self.reap_bound
            ),
            (Err(collect), Ok(())) => format!(
                "[the parked child {} was left uncollected by its owner's drop: {collect}]\n",
                self.pid
            ),
            (Err(collect), Err(write)) => format!(
                "[the parked child {} was left uncollected by its owner's drop: {collect}; its \
                 release could not be written either: {write}]\n",
                self.pid
            ),
        };
        say_on_stderr(&line);
    }
}

/// What one observation of a child answered ([`observe_child`]).
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
enum Observed {
    /// The child has ended, with this status, and is now collected.
    Ended(std::process::ExitStatus),
    /// The child has not ended: running, or stopped.
    NotEnded,
}

/// What observing a child until a bound answered
/// ([`ParkedFork::observed_within`]).
#[cfg(unix)]
#[derive(Debug)]
enum Collected {
    /// The child ended within the bound, with this status.
    Ended(std::process::ExitStatus),
    /// The child had not ended at the end of the bound; the last observation
    /// answered nothing, or this interruption.
    Outlasted(Option<std::io::Error>),
}

/// How often a child is observed while it is given time to end: the tick of
/// [`ParkedFork::collect`], [`ParkedFork::observed_within`] and an
/// interrupted [`ParkedFork::is_alive`].
#[cfg(unix)]
const OBSERVE_TICK: std::time::Duration = std::time::Duration::from_millis(5);

/// One `waitpid` on `pid` with `WNOHANG`, as it answers: the child ended
/// with its status, not ended, or the error -- an interruption included --
/// and nothing retried.
///
/// # Errors
///
/// What `waitpid` answered, as it was.
#[cfg(unix)]
fn observe_child(pid: libc::pid_t) -> std::io::Result<Observed> {
    use std::os::unix::process::ExitStatusExt as _;

    let mut status = 0;
    // SAFETY: `waitpid` writes one int through `status`, which lives for
    // the call, and takes the pid and the flags by value; the pid is a
    // child of this process.
    let answered = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
    if answered == pid {
        return Ok(Observed::Ended(std::process::ExitStatus::from_raw(status)));
    }
    if answered == 0 {
        return Ok(Observed::NotEnded);
    }
    Err(std::io::Error::last_os_error())
}

/// The release byte, written once to `writer`: one attempt, made whatever
/// it answers and never made again -- not on an interruption, not on a
/// short write. A write that failed is answered as it was; what releases
/// the child then is the EOF the caller's drop of the socket gives it, or
/// the kill at the end of the reap bound. `write_all` would make an
/// interrupted write again inside itself, outside every bound the owner
/// keeps (`PR320-R4-REG-002`); the one byte cannot block, the socket's
/// buffer being empty, so there is nothing a second attempt could wait for.
///
/// # Errors
///
/// The write's own error, or `WriteZero` for a write that answered fewer
/// bytes than the one.
#[cfg(unix)]
pub(crate) fn write_release(writer: &mut impl std::io::Write) -> std::io::Result<()> {
    match writer.write(&[1]) {
        Ok(1) => Ok(()),
        Ok(count) => Err(std::io::Error::new(
            std::io::ErrorKind::WriteZero,
            format!("the release wrote {count} of 1 byte"),
        )),
        Err(error) => Err(error),
    }
}

/// Clamps `seconds` to the representable range of a Unix `tv_sec` field
/// (`i64` on 64-bit Unix and time64 targets, `i32` on legacy 32-bit Unix),
/// letting the field's concrete integer type choose the width.
#[cfg(unix)]
fn saturating_tv_sec<T>(seconds: u64) -> T
where
    T: TryFrom<u64> + TryFrom<i64> + From<i32>,
{
    T::try_from(seconds)
        .or_else(|_| T::try_from(i64::MAX))
        .unwrap_or_else(|_| T::from(i32::MAX))
}

/// Rest for `span`, once: one `nanosleep`, whatever it answers. A signal that
/// interrupts it, or a policy that refuses it, ends the rest early, and the
/// rest is not made again: the caller's loop, and the bound it keeps, decide
/// what happens next. `std::thread::sleep` makes an interrupted sleep again
/// inside itself for what it had left, and a refused one again for all of it,
/// so an owner whose rests were refused never came back to look at its bound
/// (`PR320-R5-MAIN-006`).
#[cfg(unix)]
pub(crate) fn rest(span: std::time::Duration) {
    let request = libc::timespec {
        tv_sec: saturating_tv_sec(span.as_secs()),
        tv_nsec: libc::c_long::from(span.subsec_nanos()),
    };
    // SAFETY: `nanosleep` reads the one `timespec` it is handed, which lives
    // for the call, and writes nothing: the remainder pointer is null.
    if unsafe { libc::nanosleep(&request, std::ptr::null_mut()) } == -1 {
        // Interrupted or refused: the rest ended early, which is all a rest
        // can do wrong, and the caller's bound is what ends its loop.
    }
}

/// [`rest`] on Windows: `std::thread::sleep`, which there is one wait of the
/// span -- a high-resolution waitable timer, or `Sleep` where there is none --
/// and nothing it makes again, no signal interrupting it and no thread policy
/// refusing it. For the waits shared with the Unix suites
/// (`wait_for_cleanup_hold_release_observing`, `await_signal_by`), whose rest
/// is one attempt on every platform.
#[cfg(windows)]
pub(crate) fn rest(span: std::time::Duration) {
    std::thread::sleep(span);
}

/// [`rest`] for `tick`, or for `remaining` when that is less: the rest an
/// owner's loop takes between two turns never carries it past the bound it
/// keeps, and one cut short costs less than the tick.
#[cfg(any(unix, windows))]
pub(crate) fn rest_within(tick: std::time::Duration, remaining: std::time::Duration) {
    rest(tick.min(remaining));
}

/// Refuse every rest this thread takes, and every rest of every process it
/// forks: a seccomp policy answering `EINTR` to both `clock_nanosleep` and
/// `nanosleep`, then one `libc::nanosleep` and one direct `SYS_nanosleep`
/// syscall, both of which it must refuse with `EINTR`, so that a test built on
/// it enters the refused rest rather than assuming it. For the suites that
/// cannot reach the rundir suite's own policies (`Refusal::Rests` is that
/// module's): the recovery trunks' lease-wait regressions, which run it in a
/// process of their own, a policy being its thread's for good
/// (`PR320-R6-REG-001`). Alongside those callers,
/// `rundir::tests::rest_refusal_enforces_both_clock_nanosleep_and_direct_nanosleep_probes`
/// directly exercises it on a dedicated thread.
///
/// # Errors
///
/// The refusal is not in force: either `libc::nanosleep` or direct
/// `SYS_nanosleep` was made, or answered something other than `EINTR`.
///
/// # Panics
///
/// When the kernel refuses the policy itself.
#[cfg(target_os = "linux")]
pub(crate) fn refuse_rests_on_this_thread() -> Result<(), String> {
    const NONE: libc::c_long = 0;
    const NO_NEW_PRIVS: libc::c_long = 1;

    let instruction = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF instruction class fits the kernel's field"),
        jt,
        jf,
        k,
    };
    let word = |value: libc::c_long| {
        u32::try_from(value).expect("a syscall number or errno fits the kernel's field")
    };
    let mut program = [
        instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        instruction(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            1,
            0,
            word(libc::SYS_clock_nanosleep),
        ),
        instruction(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            0,
            1,
            word(libc::SYS_nanosleep),
        ),
        instruction(
            libc::BPF_RET | libc::BPF_K,
            0,
            0,
            libc::SECCOMP_RET_ERRNO | word(libc::c_long::from(libc::EINTR)),
        ),
        instruction(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    let filter = libc::sock_fprog {
        len: u16::try_from(program.len()).expect("the program fits the count"),
        filter: program.as_mut_ptr(),
    };
    // SAFETY: `prctl` takes its five arguments by value and reads through no
    // pointer for `PR_SET_NO_NEW_PRIVS`, which the kernel refuses unless the
    // remaining four are 1, 0, 0 and 0.
    let allowed = unsafe {
        libc::syscall(
            libc::SYS_prctl,
            libc::c_long::from(libc::PR_SET_NO_NEW_PRIVS),
            NO_NEW_PRIVS,
            NONE,
            NONE,
            NONE,
        )
    };
    assert_eq!(
        allowed,
        0,
        "PR_SET_NO_NEW_PRIVS: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `PR_SET_SECCOMP` reads the `sock_fprog` behind the third
    // argument and the instructions behind that program's own pointer; both
    // live for the call and the kernel copies them.
    let installed = unsafe {
        libc::syscall(
            libc::SYS_prctl,
            libc::c_long::from(libc::PR_SET_SECCOMP),
            libc::c_long::from(libc::SECCOMP_MODE_FILTER),
            std::ptr::from_ref(&filter),
            NONE,
            NONE,
        )
    };
    assert_eq!(
        installed,
        0,
        "PR_SET_SECCOMP: {}",
        std::io::Error::last_os_error()
    );
    let request = libc::timespec {
        tv_sec: 0,
        tv_nsec: 1,
    };
    // SAFETY: `nanosleep` reads the one `timespec`, which lives for the call;
    // the remainder pointer is null.
    let answered = unsafe { libc::nanosleep(&request, std::ptr::null_mut()) };
    let error = std::io::Error::last_os_error();
    match (answered, error.raw_os_error()) {
        (-1, Some(libc::EINTR)) => {}
        (-1, _) => return Err(format!("nanosleep answered {error}, not the refusal")),
        _ => {
            return Err(String::from(
                "nanosleep was made: the refusal is not in force",
            ));
        }
    }
    // SAFETY: `SYS_nanosleep` reads the one `timespec`, which lives for the
    // call; the remainder pointer is null.
    let raw = unsafe {
        libc::syscall(
            libc::SYS_nanosleep,
            std::ptr::from_ref(&request),
            std::ptr::null_mut::<libc::timespec>(),
        )
    };
    let error = std::io::Error::last_os_error();
    match (raw, error.raw_os_error()) {
        (-1, Some(libc::EINTR)) => Ok(()),
        (-1, _) => Err(format!(
            "syscall(SYS_nanosleep) answered {error}, not the refusal"
        )),
        _ => Err(String::from(
            "syscall(SYS_nanosleep) was made: the refusal is not in force",
        )),
    }
}

/// Say `line` on this process's standard error, as far as the descriptor
/// takes it and no further: [`write_while_progressing`] on descriptor 2
/// itself ([`StandardError`]), so every write is one `write(2)`, no lock is
/// shared with the rest of the process, and the first answer that is not
/// progress -- an interruption, a refusal, an error, nothing taken -- ends
/// the saying, never a retry and never a panic. This is how an owner's drop
/// reports what it could not do: a drop that retried a refused channel
/// would not return, and one that panicked on a broken channel would abort
/// the test it was cleaning up after (`PR320-R5-MAIN-001`,
/// `PR320-R5-REG-001`, `PR320-R5-REG-002`). A channel the OS refuses
/// carries nothing, and that is the OS's answer, not the owner's failure.
#[cfg(unix)]
pub(crate) fn say_on_stderr(line: &str) {
    if write_while_progressing(&mut StandardError, line.as_bytes()).is_err() {
        // The channel refused, was interrupted or took nothing: there is no
        // other channel to say so on, and nothing to do about it here.
    }
}

/// Write `bytes` to `writer` for as long as every write makes progress: one
/// write per turn, a turn that wrote something followed by a write of the
/// rest, and the first answer that is not progress -- an error, an
/// interruption included, or nothing written -- the end, answered as it was
/// and never made again. At most `bytes.len()` writes, whatever the writer
/// answers. `write_all` makes an interrupted write again inside itself, and
/// forever when every write is interrupted (`PR320-R5-MAIN-001`,
/// `PR320-R5-REG-001`).
///
/// # Errors
///
/// The first error a write answered, or `WriteZero` for a write that took
/// nothing, saying how much had been written.
#[cfg(unix)]
pub(crate) fn write_while_progressing(
    writer: &mut impl std::io::Write,
    bytes: &[u8],
) -> std::io::Result<()> {
    let mut written = 0_usize;
    while let Some(rest) = bytes.get(written..).filter(|rest| !rest.is_empty()) {
        match writer.write(rest) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    format!(
                        "a write took nothing after {written} of {} bytes",
                        bytes.len()
                    ),
                ));
            }
            Ok(count) => written = written.saturating_add(count),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// This process's standard error as descriptor 2 itself: each write one
/// `write(2)`, answered as it was -- no buffer, no lock shared with the rest
/// of the process, nothing made again. `std::io::stderr()` takes a lock every
/// thread shares and retries an interruption in `write_all`; the print
/// macros do the same and panic on an error ([`say_on_stderr`]).
#[cfg(unix)]
struct StandardError;

#[cfg(unix)]
impl std::io::Write for StandardError {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // SAFETY: `write` reads `bytes` for its length and writes no memory;
        // descriptor 2 is whatever this process holds as its standard error,
        // and a closed one is answered `EBADF`.
        let written =
            unsafe { libc::write(libc::STDERR_FILENO, bytes.as_ptr().cast(), bytes.len()) };
        usize::try_from(written).map_err(|_| std::io::Error::last_os_error())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// This process's descriptor table as `/dev/fd` lists it now, sorted: the
/// numbers the child's sweep is verified against after a range close, and
/// what the ceiling below is read from. Computed by the parent before it
/// forks: listing a directory is not something the forked child of a
/// threaded process may do. The listing's own directory descriptor is among
/// the numbers and is closed again before the fork, so the child finds it
/// closed like any other.
///
/// # Panics
///
/// When `/dev/fd` cannot be listed: the domain of the child's sweep would
/// then be a guess, and a helper that guesses announces an isolation it did
/// not check. Linux and macOS, the two Unix targets CI runs, both have it.
#[cfg(unix)]
fn listed_descriptors() -> Vec<libc::c_int> {
    let mut listed: Vec<libc::c_int> = std::fs::read_dir("/dev/fd")
        .expect("list this process's descriptor table through /dev/fd")
        .filter_map(|entry| {
            entry
                .expect("an entry of /dev/fd")
                .file_name()
                .to_string_lossy()
                .parse::<libc::c_int>()
                .ok()
        })
        .collect();
    listed.sort_unstable();
    listed
}

/// One past the highest number a descriptor of this process can have at a
/// fork made now: the larger of `_SC_OPEN_MAX` -- the soft limit every open
/// made from here on stays below -- and one past the highest number this
/// process's own table holds as `/dev/fd` lists it (`listed`, from
/// [`listed_descriptors`]), which is where a descriptor opened before the
/// soft limit was lowered still sits, above what `sysconf` alone would say.
#[cfg(unix)]
fn descriptor_ceiling(listed: &[libc::c_int]) -> libc::c_int {
    // SAFETY: `sysconf` reads a process limit and touches no memory.
    let soft = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    // A limit `sysconf` cannot report (-1) contributes nothing; the listing
    // still covers every descriptor that exists. A limit above what a
    // `c_int` holds exists on neither supported Unix and is read the same.
    let soft = libc::c_int::try_from(soft).unwrap_or(0).max(0);
    let highest = listed.last().copied().unwrap_or(-1);
    soft.max(highest.saturating_add(1))
}

/// The child of [`ParkedFork::holding`]'s fork, from its first instruction
/// to its `_exit`: the sweep, the report, the park, the exit. `listed` is the
/// parent's table at the fork ([`listed_descriptors`]), read here and never
/// written or freed: the child `_exit`s.
///
/// # Safety
///
/// For the child of a `fork` of a threaded process, as its first act, and
/// nowhere else: it calls only async-signal-safe syscalls -- `close`,
/// `close_range` through `syscall`, `fcntl`, `getpid`, `write`, `read`,
/// `_exit` -- on descriptors the child inherited, allocates nothing and
/// takes no lock.
#[cfg(unix)]
unsafe fn park(
    kept: libc::c_int,
    socket: libc::c_int,
    ceiling: libc::c_int,
    listed: &[libc::c_int],
) -> ! {
    // SAFETY: the sweep's own contract, which is this fn's.
    let swept = unsafe { close_above_stdio_except([kept, socket], ceiling, listed) };
    let (tag, first, second) = match swept {
        // SAFETY: `getpid` takes nothing and reads nothing.
        Ok(()) => (REPORT_PARKED, unsafe { libc::getpid() }, 0),
        Err(failed) => (REPORT_CLOSE_FAILED, failed.descriptor, failed.errno),
    };
    let report = encode_report(tag, first, second);
    // SAFETY: `write` reads `report` for its length; `socket` is the child's
    // own end, which the sweep kept.
    let reported = unsafe { write_fully(socket, &report) };
    if reported.is_err() || tag != REPORT_PARKED {
        // SAFETY: `_exit` ends this child without unwinding, which is the
        // only way out of the forked child of a threaded process.
        unsafe { libc::_exit(1) }
    }
    let mut byte = [0_u8; 1];
    loop {
        // SAFETY: `read` writes at most one byte into `byte`.
        let read = unsafe { libc::read(socket, byte.as_mut_ptr().cast(), 1) };
        // One byte is the release; zero is EOF, the parent gone.
        if read >= 0 {
            break;
        }
        if errno() != libc::EINTR {
            // SAFETY: as above.
            unsafe { libc::_exit(2) }
        }
    }
    // SAFETY: as above.
    unsafe { libc::_exit(0) }
}

/// The nine bytes of a report.
#[cfg(unix)]
fn encode_report(tag: u8, first: libc::c_int, second: libc::c_int) -> [u8; REPORT_LEN] {
    let mut report = [0_u8; REPORT_LEN];
    let (head, numbers) = report.split_at_mut(1);
    let (first_bytes, second_bytes) = numbers.split_at_mut(4);
    head.copy_from_slice(&[tag]);
    first_bytes.copy_from_slice(&first.to_ne_bytes());
    second_bytes.copy_from_slice(&second.to_ne_bytes());
    report
}

/// The tag and the two numbers of a report.
#[cfg(unix)]
fn decode_report(report: &[u8; REPORT_LEN]) -> (u8, libc::c_int, libc::c_int) {
    let (head, numbers) = report.split_at(1);
    let (first_bytes, second_bytes) = numbers.split_at(4);
    let mut first = [0_u8; 4];
    let mut second = [0_u8; 4];
    first.copy_from_slice(first_bytes);
    second.copy_from_slice(second_bytes);
    (
        head.first().copied().unwrap_or(u8::MAX),
        libc::c_int::from_ne_bytes(first),
        libc::c_int::from_ne_bytes(second),
    )
}

/// Read one report from `reader` before `deadline`: the nine bytes, or the
/// error. One absolute deadline for the whole report, whatever the reads
/// answer, looked at before every turn: a read that is interrupted, would
/// block or times out -- the reader's own tick, [`READY_TICK`] on the
/// handshake socket -- is made again against the same deadline and never a
/// fresh one; the bytes a short read did deliver are kept and the next read
/// is made against the same deadline too; and a report complete only after
/// the deadline is not accepted, so progress and completion cross the one
/// deadline exactly as interruptions do (`PR320-R4-MAIN-002`,
/// `PR320-R4-REG-001`). `read_exact` would retry an interruption itself,
/// each retry a fresh socket timeout, so a signal handled more often than
/// the timeout would hold the caller for as long as the signals came
/// (`PR320-R3-MAIN-004`). EOF before the report is the child gone before it
/// reported: an error saying how much arrived.
///
/// # Errors
///
/// `TimedOut` once the deadline has passed, saying how many bytes had
/// arrived and what the last read answered; `UnexpectedEof` for a reader
/// that ended early; and any other error the reader answered, as it was.
#[cfg(unix)]
pub(crate) fn read_report_within(
    reader: &mut impl std::io::Read,
    deadline: std::time::Instant,
) -> std::io::Result<[u8; REPORT_LEN]> {
    read_report_within_by(reader, deadline, std::time::Instant::now)
}

/// [`read_report_within`] with `now` in place of `Instant::now`: the clock
/// the deadline is read against, once at the top of every turn, so that a
/// test drives what the clock answers between reads rather than arranging
/// it with a scheduler -- the seam `readiness::await_signal_by` gives its
/// wait, for the same reason.
///
/// # Errors
///
/// As [`read_report_within`].
#[cfg(unix)]
pub(crate) fn read_report_within_by(
    reader: &mut impl std::io::Read,
    deadline: std::time::Instant,
    mut now: impl FnMut() -> std::time::Instant,
) -> std::io::Result<[u8; REPORT_LEN]> {
    let mut report = [0_u8; REPORT_LEN];
    let mut filled = 0_usize;
    let mut reads = 0_u32;
    let mut last: Option<std::io::Error> = None;
    loop {
        if now() >= deadline {
            let answered = match (reads, last.as_ref()) {
                (0, _) => String::from("no read was made"),
                (_, None) => String::from("the last read delivered bytes"),
                (_, Some(error)) => format!("the last read answered: {error}"),
            };
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!(
                    "the report deadline passed with {filled} of {REPORT_LEN} bytes read; {answered}"
                ),
            ));
        }
        let Some(rest) = report.get_mut(filled..).filter(|rest| !rest.is_empty()) else {
            return Ok(report);
        };
        reads += 1;
        match reader.read(rest) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    format!("the child's end closed after {filled} of {REPORT_LEN} report bytes"),
                ));
            }
            Ok(count) => {
                filled += count;
                last = None;
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                ) =>
            {
                last = Some(error);
            }
            Err(error) => return Err(error),
        }
    }
}

/// `write` until every byte of `bytes` is written, `EINTR` retried; the
/// errno of a write that failed otherwise.
///
/// # Safety
///
/// For the forked child only, as [`park`]: async-signal-safe because it is
/// one syscall in a loop and nothing more.
#[cfg(unix)]
unsafe fn write_fully(fd: libc::c_int, bytes: &[u8]) -> Result<(), libc::c_int> {
    let mut written = 0_usize;
    while let Some(rest) = bytes.get(written..).filter(|rest| !rest.is_empty()) {
        // SAFETY: `write` reads `rest` for its length from a live descriptor.
        let count = unsafe { libc::write(fd, rest.as_ptr().cast(), rest.len()) };
        match usize::try_from(count) {
            Ok(count) => written += count,
            Err(_) => {
                let errno = errno();
                if errno != libc::EINTR {
                    return Err(errno);
                }
            }
        }
    }
    Ok(())
}

/// The calling thread's errno, as the last OS error reports it.
#[cfg(unix)]
fn errno() -> libc::c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// A descriptor the sweep left open: which, and what its close answered --
/// the errno, or 0 for a close that answered success while the descriptor
/// read open after it, which a policy can do as easily as it answers an errno.
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
struct CloseFailed {
    descriptor: libc::c_int,
    errno: libc::c_int,
}

/// Close one descriptor for [`close_above_stdio_except`], returning the
/// errno when the close answers `-1` and `0` otherwise.
///
/// On Linux this invokes raw `SYS_close` via `libc::syscall` rather than
/// `libc::close`: musl's `close(2)` wrapper normalises `-EINTR` to `0`, which
/// would drop the errno when a seccomp policy refuses a close with `EINTR`
/// while leaving the descriptor open. Calling the raw syscall remains
/// async-signal-safe in the forked child.
///
/// # Safety
///
/// Callers must satisfy one of the following contracts so no live descriptor
/// owned elsewhere in the process is closed out from under its owner:
///
/// 1. The forked child's descriptor sweep ([`close_above_stdio_except`])
///    before the child does anything else, closing numeric descriptors it does
///    not own in its isolated descriptor table.
/// 2. Direct test calls passing a solely owned raw descriptor transferred out
///    of its owner (for example via `into_raw_fd()`), a descriptor whose close
///    is intercepted and refused by a thread-local seccomp policy while its
///    owner keeps it alive until after the calling thread joins, or an invalid
///    descriptor such as `-1`.
#[cfg(target_os = "linux")]
pub(crate) unsafe fn close_descriptor_for_sweep(descriptor: libc::c_int) -> libc::c_int {
    // SAFETY: raw `SYS_close` takes one numeric descriptor by value and
    // touches no memory; async-signal-safe in the forked child under this
    // function's contract.
    if unsafe { libc::syscall(libc::SYS_close, libc::c_long::from(descriptor)) } == -1 {
        errno()
    } else {
        0
    }
}

/// Close one descriptor for [`close_above_stdio_except`], returning the
/// errno when the close answers `-1` and `0` otherwise.
///
/// # Safety
///
/// Callers must satisfy one of the following contracts so no live descriptor
/// owned elsewhere in the process is closed out from under its owner:
///
/// 1. The forked child's descriptor sweep ([`close_above_stdio_except`])
///    before the child does anything else, closing numeric descriptors it does
///    not own in its isolated descriptor table.
/// 2. Direct test calls passing a solely owned raw descriptor transferred out
///    of its owner (for example via `into_raw_fd()`), a descriptor whose close
///    is intercepted and refused by a thread-local seccomp policy while its
///    owner keeps it alive until after the calling thread joins, or an invalid
///    descriptor such as `-1`.
#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) unsafe fn close_descriptor_for_sweep(descriptor: libc::c_int) -> libc::c_int {
    // SAFETY: `close` takes one numeric descriptor by value and touches no
    // memory; async-signal-safe in the forked child under this function's
    // contract.
    if unsafe { libc::close(descriptor) } == -1 {
        errno()
    } else {
        0
    }
}

/// Close every descriptor of the calling process from 3 up to `ceiling`,
/// exclusive, except the two in `keep`, and say so or say which descriptor
/// is still open. Whether a descriptor is closed is read from the kernel's
/// descriptor table, `fcntl` with `F_GETFD`, and never from what a close
/// answered: a policy answers `EBADF`, `EINTR` or success without making the
/// close, and an errno says nothing about whether the operation it names was
/// made (`PR320-R2-MAIN-004`, `PR320-R3-REG-002`). On Linux, `close_range`
/// over each gap between the kept descriptors and above the last
/// ([`close_ranges_except`]); when every call answers success, each number the
/// parent listed at the fork (`listed`) except the kept two is asked and must
/// read `EBADF`, or it is reported with its close's answer, 0. When any of
/// those calls fails -- unavailable, `ENOSYS` before Linux 5.9; refused,
/// `EPERM` under a seccomp policy; or anything else -- and on every other
/// Unix, one pass by number: a number that reads `EBADF` before any close is
/// not open and is skipped, so a closed number costs what it cost before;
/// one that reads open is closed through [`close_descriptor_for_sweep`] (raw
/// `SYS_close` on Linux, `libc::close` elsewhere) and asked again, `EBADF`
/// then being the close, and any other reading a descriptor still open,
/// reported with the close's answer -- `EIO`, `EINTR`, `EBADF` or 0 alike
/// (`rundir::tests::a_parked_fork_whose_sweep_is_denied_a_close_with_eintr_fails_before_announcing_the_child`,
/// `rundir::tests::a_parked_fork_whose_sweep_is_denied_a_close_with_ebadf_fails_before_announcing_the_child`).
/// Nothing is retried: a close that did not close is a failed sweep, and the
/// constructor collects the child and fails. The forked child is
/// single-threaded and opens nothing, so the number a close was asked about
/// is the number the readings before and after it are of. The ceiling is the
/// caller's ([`descriptor_ceiling`]), never `sysconf` alone, because a soft
/// limit lowered after a descriptor was opened leaves that descriptor above
/// `_SC_OPEN_MAX`.
///
/// # Safety
///
/// For the child of a `fork` before it does anything else, and nowhere
/// else: it closes descriptors the caller does not own, and it is
/// async-signal-safe only because it makes syscalls and nothing more.
#[cfg(unix)]
unsafe fn close_above_stdio_except(
    keep: [libc::c_int; 2],
    ceiling: libc::c_int,
    listed: &[libc::c_int],
) -> Result<(), CloseFailed> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: the range sweep's contract, which is this fn's.
        if unsafe { close_ranges_except(keep) } {
            for &descriptor in listed {
                if descriptor < 3 || keep.contains(&descriptor) {
                    continue;
                }
                // SAFETY: `fcntl` with `F_GETFD` reads one flag of this
                // process's own descriptor table and touches no memory;
                // async-signal-safe.
                if unsafe { libc::fcntl(descriptor, libc::F_GETFD) } == -1 && errno() == libc::EBADF
                {
                    continue;
                }
                return Err(CloseFailed {
                    descriptor,
                    errno: 0,
                });
            }
            return Ok(());
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = listed;
    for descriptor in 3..ceiling {
        if keep.contains(&descriptor) {
            continue;
        }
        // SAFETY: `fcntl` with `F_GETFD` reads one flag of this process's
        // own descriptor table and touches no memory; async-signal-safe.
        if unsafe { libc::fcntl(descriptor, libc::F_GETFD) } == -1 {
            let unreadable = errno();
            if unreadable == libc::EBADF {
                continue;
            }
            return Err(CloseFailed {
                descriptor,
                errno: unreadable,
            });
        }
        // SAFETY: a numeric close in the forked child; the fn's own contract.
        let answered = unsafe { close_descriptor_for_sweep(descriptor) };
        // SAFETY: as above, on the number the close was just asked about,
        // which nothing in this child can have reused.
        if unsafe { libc::fcntl(descriptor, libc::F_GETFD) } == -1 && errno() == libc::EBADF {
            continue;
        }
        return Err(CloseFailed {
            descriptor,
            errno: answered,
        });
    }
    Ok(())
}

/// `close_range` over every gap between the kept descriptors, from 3, and
/// above the last of them: `true` when every call succeeded, `false` at the
/// first that did not, after which the caller's loop closes everything
/// itself and the ranges already closed answer `EBADF` to it.
///
/// # Safety
///
/// As [`close_above_stdio_except`].
#[cfg(target_os = "linux")]
unsafe fn close_ranges_except(keep: [libc::c_int; 2]) -> bool {
    let mut keep = keep;
    keep.sort_unstable();
    let mut first = 3_u32;
    for kept in keep {
        let Ok(kept) = u32::try_from(kept) else {
            continue;
        };
        if kept < first {
            continue;
        }
        // SAFETY: a raw syscall over a numeric range; the fn's own contract.
        if kept > first
            && unsafe { libc::syscall(libc::SYS_close_range, first, kept - 1, 0_u32) } != 0
        {
            return false;
        }
        first = kept + 1;
    }
    // SAFETY: as above.
    unsafe { libc::syscall(libc::SYS_close_range, first, u32::MAX, 0_u32) == 0 }
}

// -----------------------------------------------------------------------
// The ambient controls over `refs/replace/*`
// -----------------------------------------------------------------------

/// Removed outright from a Git child that measures replacement behaviour:
/// each of these decides that behaviour by its **presence**, or hands the
/// child a path or a ref namespace the fixture did not write.
///
/// `GIT_NO_REPLACE_OBJECTS` and `GIT_REPLACE_REF_BASE` are `git-replace(1)`'s
/// and `git(1)`'s own; `GIT_CONFIG_PARAMETERS` is the undocumented variable
/// Git itself uses to propagate `-c` into its subprocesses, and it reaches
/// `core.useReplaceRefs` exactly as `-c` does; `GIT_CONFIG` redirects
/// `git config`'s **writes**, so a fixture that pins a key with it set would
/// pin it in the operator's file and not in its own repository.
///
/// `GIT_TEMPLATE_DIR` is the seventeenth mechanism, and the one that says why
/// the enumeration is no longer what correctness rests on: it was found by a
/// reviewer within the hour of the previous sixteen being written down.
/// Measured on git 2.43.0, `git init` copies a template's `config` **into the
/// new repository**, above everything `git init` itself writes there, so a
/// template naming `[core] useReplaceRefs = false` decides the question for a
/// repository the fixture created and never asked -- and it does it at
/// creation, which no later environment neutralisation can undo. The same
/// value arrives through `init.templateDir` in a global or system file
/// (measured), and that half is closed by the two pins below.
pub(crate) const REPLACEMENT_CONTROLS_REMOVED: &[&str] = &[
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG",
    "GIT_TEMPLATE_DIR",
];

/// Removed by prefix: the indexed configuration pairs, every index of them.
///
/// **The claim this carried until round 4 was an artefact of the environment it
/// was measured in, and is corrected rather than left standing.** It said that
/// on git 2.43.0 a lone `GIT_CONFIG_KEY_0`/`GIT_CONFIG_VALUE_0` takes effect
/// with `GIT_CONFIG_COUNT` absent. It does not: measured 2026-09-12 with the
/// count genuinely unset, `git config --get core.useReplaceRefs` exits `1` and
/// prints nothing, and exits `0` printing `false` with the count at `1`. What
/// made the earlier reading come out the other way is that this box's build
/// wrapper exports `GIT_CONFIG_COUNT=1` and an indexed pair of its own into
/// every `cargo test` it runs, so the "uncounted" pair was counted by an
/// inherited count nobody had taken away. `git-config(1)` describes the
/// documented behaviour and git 2.43.0 has it.
///
/// What closes the vector is the `GIT_CONFIG_COUNT=0` pin below, and these
/// removals are a second, independent way: measured on git 2.43.0, emptying
/// this list leaves the grid green, so it is defence in depth and not the
/// load-bearing half. They also close the case the pin cannot -- a pair set on
/// the `Command` itself rather than inherited, which the sweep over this
/// process's environment would not see.
pub(crate) const REPLACEMENT_CONTROL_PREFIXES: &[&str] = &["GIT_CONFIG_KEY_", "GIT_CONFIG_VALUE_"];

/// Pinned to a fixed value rather than removed, because an absent value is
/// not a neutral one: absent `GIT_CONFIG_GLOBAL` means *read `$HOME`'s and
/// `$XDG_CONFIG_HOME`'s*, and absent `GIT_CONFIG_COUNT` means *read whatever
/// indexed pairs are there*.
///
/// The two file variables are pinned at a file this process wrote empty, so
/// no `[core] useReplaceRefs`, and no `include.path`/`includeIf` reaching
/// one, survives at either level -- including at `git init`, where a global
/// `init.templateDir` otherwise copies a `config` **into the new repository**
/// and lands below every later `git config` (measured). With both pinned,
/// `git config --show-scope --list` reports `command` and `local` and nothing
/// else (measured), which is the whole claim.
///
/// `GIT_CONFIG_NOSYSTEM` is redundant while `GIT_CONFIG_SYSTEM` is pinned --
/// git(1) says setting the latter means the build-time system file is not
/// read, and the scope listing above confirms it. It is pinned anyway so that
/// neither variable is alone in carrying the claim. The grid does go red when
/// it is dropped, but that is `assert_replacement_controls_pinned`'s own
/// precondition failing, not a measured vector; do not read it as evidence
/// this one is load-bearing.
pub(crate) const REPLACEMENT_CONTROLS_PINNED: &[&str] = &[
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
];

/// An empty Git configuration file, written once per test process.
///
/// A file this process wrote rather than a path it expects to be absent: Git
/// reads a missing file as empty today, but "nothing created this path" is a
/// claim about the rest of the run, and "this file is empty" is a fact.
/// `/dev/null` is not portable to the Windows leg of the matrix.
pub(crate) fn neutral_git_config() -> &'static Path {
    /// The file and the tree it is in. Held in a `OnceLock` for the life of
    /// the process, so the tree is not reclaimed while a child is still
    /// reading the file -- and, being a `static`, it is one of the two
    /// things in this suite whose `Drop` genuinely never runs (the other is
    /// a process that aborts). The alternative is worse: a file per caller
    /// in the shared temporary directory, which is what
    /// `PR7-SCRATCH-FIXTURE-LEAK` measured at 15 surviving directories per
    /// green suite run.
    struct Neutral {
        _tree: ScratchTree,
        path: PathBuf,
    }

    static FILE: std::sync::OnceLock<Neutral> = std::sync::OnceLock::new();
    FILE.get_or_init(|| {
        let tree = scratch("neutral-gitconfig");
        let path = tree.path().join("gitconfig");
        fs::write(&path, b"").unwrap_or_else(|error| {
            panic!(
                "writing the neutral Git configuration {}: {error}",
                path.display()
            )
        });
        Neutral { _tree: tree, path }
    })
    .path
    .as_path()
}

/// [`REPLACEMENT_CONTROLS_PINNED`] with the values they are pinned to.
pub(crate) fn pinned_replacement_controls() -> Vec<(&'static str, OsString)> {
    let neutral = neutral_git_config().as_os_str().to_owned();
    vec![
        ("GIT_CONFIG_COUNT", OsString::from("0")),
        ("GIT_CONFIG_GLOBAL", neutral.clone()),
        ("GIT_CONFIG_SYSTEM", neutral),
        ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
    ]
}

/// Whether `key` is one of the enumerated ambient controls, under either
/// name rule: Windows matches environment keys case-insensitively, so a
/// filter that matched only the documented spelling would pass
/// `git_no_replace_objects` straight through on that leg of the matrix.
pub(crate) fn is_ambient_replacement_control(key: &OsStr) -> bool {
    let name = key.to_string_lossy().to_ascii_uppercase();
    REPLACEMENT_CONTROLS_REMOVED.contains(&name.as_str())
        || REPLACEMENT_CONTROLS_PINNED.contains(&name.as_str())
        || REPLACEMENT_CONTROL_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// Take every ambient control over `refs/replace/*` away from `command`'s
/// child, so what the child measures is what the code under test installs.
///
/// Rounds 1 and 2 of PR #271 each shipped a witness that passed without its
/// own fix, through two different controls -- `GIT_NO_REPLACE_OBJECTS` and
/// then `core.useReplaceRefs=false`. This is the enumeration both were
/// missing, applied in one place. It is not closed by construction, so the
/// witnesses that could pass silently also call
/// [`assert_replacement_refs_are_live`], which closes it by measurement.
///
/// `the_neutraliser_defeats_every_ambient_control_it_enumerates` is where
/// this function is exercised: CI exports none of these, so without that grid
/// a name could be dropped here and nothing would go red until a reviewer
/// exported it, which is how rounds 1 and 2 were found. Measured against it,
/// dropping `GIT_NO_REPLACE_OBJECTS`, `GIT_CONFIG_PARAMETERS`,
/// `GIT_REPLACE_REF_BASE`, the `GIT_CONFIG_COUNT` pin, the
/// `GIT_CONFIG_GLOBAL` pin or the `GIT_CONFIG_SYSTEM` pin each turns it red.
/// `GIT_CONFIG` is not one of that grid's rows -- it does not change what a
/// Git child reads -- and has its own witness,
/// `a_redirected_git_config_cannot_capture_a_fixtures_own_pin`, which goes red
/// when it is dropped from the list here.
pub(crate) fn without_ambient_replacement_controls(command: &mut Command) {
    for key in REPLACEMENT_CONTROLS_REMOVED {
        command.env_remove(key);
    }
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if REPLACEMENT_CONTROL_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            command.env_remove(&key);
        }
    }
    for (key, value) in pinned_replacement_controls() {
        command.env(key, value);
    }
}

/// This process's environment as [`without_ambient_replacement_controls`]
/// would leave it, for a boundary that takes a base rather than a `Command`.
pub(crate) fn environment_without_ambient_replacement_controls() -> Vec<(OsString, OsString)> {
    let mut base: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(key, _)| !is_ambient_replacement_control(key))
        .collect();
    for (key, value) in pinned_replacement_controls() {
        base.push((OsString::from(key), value));
    }
    base
}

/// Every enumerated control this process still carries, with its value, for
/// a diagnostic that says what the environment actually was.
///
/// **Two of them carry their value redacted, and that is not caution.** This
/// box's build wrapper derives `GIT_CONFIG_COUNT=1`,
/// `GIT_CONFIG_KEY_0=http.https://github.com/.extraHeader` and a
/// `GIT_CONFIG_VALUE_0` holding a GitHub personal access token, and exports all
/// three into every `cargo test` it runs (measured 2026-09-12). A diagnostic
/// that prints an enumerated control's value therefore prints that token into a
/// failing test's output, and into CI's log, the first time one of these
/// assertions fires. `GIT_CONFIG_PARAMETERS` is redacted for the same reason:
/// it is how Git propagates `-c` to its own subprocesses, so it carries the
/// same pairs. The length is kept, because "set and empty" and "set to
/// something" are different diagnoses.
pub(crate) fn ambient_replacement_controls() -> Vec<String> {
    let mut seen: Vec<String> = std::env::vars_os()
        .filter(|(key, _)| is_ambient_replacement_control(key))
        .map(|(key, value)| {
            let name = key.to_string_lossy().into_owned();
            if carries_a_credential(&key) {
                format!("{name}=<redacted, {} bytes>", value.len())
            } else {
                format!("{name}={}", value.to_string_lossy())
            }
        })
        .collect();
    seen.sort();
    seen
}

/// Whether `key`'s **value** may be a credential, and so must never reach a
/// panic message. See [`ambient_replacement_controls`] for the measurement.
fn carries_a_credential(key: &OsStr) -> bool {
    let name = key.to_string_lossy().to_ascii_uppercase();
    name.starts_with("GIT_CONFIG_VALUE_") || name == "GIT_CONFIG_PARAMETERS"
}

/// Refuse to measure replacement behaviour in a process that still carries an
/// ambient control over it, and then refuse again on the evidence.
///
/// The first half is the enumeration by name: nothing in
/// [`REPLACEMENT_CONTROLS_REMOVED`] survived, `GIT_CONFIG_COUNT` is the `0`
/// that closes the indexed pairs whatever indices are present, and the two
/// configuration files are files this process can see and that are **empty**
/// -- their *paths* are per-process, so what a child checks is what they hold
/// and never which path the parent chose.
///
/// The second half is [`assert_replacement_refs_are_live`], which is the one
/// that does not depend on the list being complete.
pub(crate) fn assert_replacement_controls_pinned(tag: &str) {
    for key in REPLACEMENT_CONTROLS_REMOVED {
        assert!(
            std::env::var_os(key).is_none(),
            "`{tag}`: `{key}` reached this process, and the reads it governs \
             would answer about the environment rather than about the code \
             under test: {:?}",
            ambient_replacement_controls()
        );
    }
    assert_eq!(
        std::env::var_os("GIT_CONFIG_COUNT").as_deref(),
        Some(OsStr::new("0")),
        "`{tag}`: `GIT_CONFIG_COUNT` must be pinned at `0`; absent, a lone \
         `GIT_CONFIG_KEY_0` still takes effect (measured on git 2.43.0): {:?}",
        ambient_replacement_controls()
    );
    assert!(
        std::env::var_os("GIT_CONFIG_NOSYSTEM").is_some(),
        "`{tag}`: `GIT_CONFIG_NOSYSTEM` must be pinned: {:?}",
        ambient_replacement_controls()
    );
    for key in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"] {
        let Some(path) = std::env::var_os(key) else {
            panic!(
                "`{tag}`: `{key}` must be pinned at an empty file, or the level \
                 it names -- and every `include.path` reaching one -- decides \
                 what this process measures: {:?}",
                ambient_replacement_controls()
            );
        };
        let path = PathBuf::from(path);
        let bytes = fs::read(&path).unwrap_or_else(|error| {
            panic!(
                "`{tag}`: reading the pinned `{key}` at {}: {error}",
                path.display()
            )
        });
        assert!(
            bytes.is_empty(),
            "`{tag}`: the pinned `{key}` at {} is not empty, so it is not neutral",
            path.display()
        );
    }
    assert_replacement_refs_are_live(tag);
}

/// What a probe found when it asked whether `refs/replace/*` is honoured.
///
/// A verdict rather than a panic because two of its answers are *evidence* --
/// the grid's controlled leg wants to be told that a treatment really did
/// disable replacements -- and because the third thing that can happen, a
/// `git` command failing outright, must never be counted as either. See
/// [`replacement_liveness`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReplacementLiveness {
    /// `git replace` wrote under `refs/replace/` and a child read through it.
    Live,
    /// `git replace` wrote somewhere else, so this process is not speaking
    /// about the namespace the design and the finding name.
    RefsElsewhere { found: String },
    /// The refs are where they belong and a child ignored them.
    NotHonoured { read: String },
}

/// The exit status the grid's probe helper uses for
/// [`ReplacementLiveness::RefsElsewhere`] and
/// [`ReplacementLiveness::NotHonoured`].
///
/// Distinct from `0` (live) and from the `101` a panicking `git` helper gives,
/// so a caller can tell *the treatment disabled replacements* from *the setup
/// never ran*. A grid that cannot tell them apart credits a malformed
/// configuration file as evidence of replacement suppression, which is what the
/// include-path row did with a backslash in `TMPDIR` (PR #271, round 3).
pub(crate) const REPLACEMENT_DISABLED_EXIT: i32 = 3;

/// Measure -- in **this process's** environment, over a throwaway repository
/// -- whether a Git child still honours `refs/replace/*`.
///
/// The enumeration above is a list of names, and a list of names is exactly
/// what cost this pull request three rounds: a witness sensitive to one vector
/// and blind to the next passes silently. This is the closure that does not
/// depend on the list being complete, and every replacement witness in the
/// crate runs it before it measures anything, so a control nobody enumerated
/// costs a loud failure rather than a false green.
///
/// The child is `read_only_git`'s and `HostEnvironment::from_process`'s own
/// child: both inherit this process's environment, less the work-tree context a
/// Git child or a role in a work tree the engine made sheds there, the four
/// selectors, and with a relative `GIT_COMMON_DIR` given as the absolute path it
/// names at the started checkout, which is why measuring this process is
/// measuring theirs.
///
/// **Every `git` here runs in this process's environment, `git init`
/// included.** That is deliberate, and it is what closes `GIT_TEMPLATE_DIR`
/// honestly rather than by exclusion: a template writes its `config` into the
/// repository at creation, so a probe whose own `init` were neutralised would
/// build a clean instrument, report `Live`, and say nothing about the
/// repositories the witness then builds. The probe pins no repository-local
/// `core.useReplaceRefs` for the same reason -- a local pin would outrank the
/// operator's `~/.gitconfig` and hide a control this exists to find.
pub(crate) fn replacement_liveness(tag: &str) -> ReplacementLiveness {
    let tree = scratch(&format!("replacement-live-{tag}"));
    let repo = tree.path().join("repo");
    create_dir(&repo);
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "tests@upstroke.local"]);
    git(&repo, &["config", "user.name", "upstroke tests"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    git(&repo, &["config", "core.eol", "lf"]);

    write_file(&repo.join("probe.txt"), b"recorded\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "recorded"]);
    let recorded = git(&repo, &["rev-parse", "HEAD"]);

    write_file(&repo.join("probe.txt"), b"replacing\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "replacing"]);
    let replacing = git(&repo, &["rev-parse", "HEAD"]);
    assert_ne!(recorded, replacing, "two distinct commits");

    git(&repo, &["replace", &recorded, &replacing]);
    let found = git(
        &repo,
        &["for-each-ref", "--format=%(refname)", "refs/replace/"],
    );

    if found == format!("refs/replace/{recorded}") {
        let read = git(&repo, &["show", &format!("{recorded}:probe.txt")]);
        if read == "replacing" {
            ReplacementLiveness::Live
        } else {
            ReplacementLiveness::NotHonoured { read }
        }
    } else {
        ReplacementLiveness::RefsElsewhere { found }
    }
}

/// [`replacement_liveness`], as the precondition a witness states before it
/// trusts anything it measures.
pub(crate) fn assert_replacement_refs_are_live(tag: &str) {
    let controls = ambient_replacement_controls();
    match replacement_liveness(tag) {
        ReplacementLiveness::Live => {}
        ReplacementLiveness::RefsElsewhere { found } => panic!(
            "`{tag}`: `git replace` wrote `{found}` rather than under \
             `refs/replace/`, so this process is not speaking about the \
             namespace the design and the finding name. `GIT_REPLACE_REF_BASE` \
             moves it, and a probe that writes and reads through the same moved \
             base would answer yes to a question it was not asked. The \
             enumerated controls this process carries are {controls:?}"
        ),
        ReplacementLiveness::NotHonoured { read } => panic!(
            "`{tag}`: this process cannot witness replacement isolation, \
             because a Git child of it does not honour `refs/replace/*` in the \
             first place -- it read `{read}` where the replacing object says \
             `replacing`. The enumerated controls it carries are {controls:?}; \
             if none of them explains this, the enumeration in \
             `REPLACEMENT_CONTROLS_REMOVED` and `REPLACEMENT_CONTROLS_PINNED` \
             is missing a mechanism, and closing it is the fix -- never \
             weakening this check"
        ),
    }
}

/// The repository configuration a fixture that measures replacement
/// behaviour pins for itself, for the reason `Fixture::new` pins
/// `core.autocrlf` and `core.eol` (§12).
///
/// Repository-local configuration outranks the system and global files and
/// everything they include, so this is what survives an operator's
/// `core.useReplaceRefs = false` in `~/.gitconfig`. It does **not** outrank
/// `-c`, `GIT_CONFIG_COUNT` or `GIT_NO_REPLACE_OBJECTS` (measured, all
/// three), which is why it is the second half of the closure and never the
/// whole of it.
///
/// The write itself goes through [`without_ambient_replacement_controls`],
/// because `GIT_CONFIG` sends `git config`'s writes to the file it names: a
/// pin made under it would land in the operator's file, succeed, and leave
/// this repository saying nothing.
pub(crate) fn pin_replacement_refs_in(repo: &Path) {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repo)
        .args(["config", "core.useReplaceRefs", "true"]);
    without_ambient_replacement_controls(&mut command);
    let out = command.output().expect("run git");
    assert!(
        out.status.success(),
        "pinning core.useReplaceRefs in {}: {}",
        repo.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Write `include.path = <included>` into the Git configuration file `file`,
/// **using Git's own configuration writer**.
///
/// A path is not a configuration value, and spelling one with `format!` was a
/// measured defect (PR #271, round 3): on git 2.43.0 an unquoted path
/// containing `#` is truncated at the comment character, so the include
/// silently stops including anything, and one containing a backslash is read as
/// an escape -- `git config --list` over the result exits `128` with `bad
/// config line 2`. `git config --file` quotes the first and doubles the second,
/// and both then resolve. It creates the file if it is not there.
///
/// The write goes through [`without_ambient_replacement_controls`] for the
/// reason [`pin_replacement_refs_in`]'s does: `GIT_CONFIG` redirects `git
/// config`'s writes.
pub(crate) fn write_include_path(file: &Path, included: &Path) {
    let mut command = Command::new("git");
    command
        .args(["config", "--file"])
        .arg(file)
        .arg("include.path")
        .arg(included);
    without_ambient_replacement_controls(&mut command);
    let out = command.output().expect("run git");
    assert!(
        out.status.success(),
        "writing `include.path` into {}: {}",
        file.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Where a replacement witness tells its helper to do the work.
///
/// Guarded by a variable because each helper is `#[ignore]`, and a run with
/// `--include-ignored` would otherwise execute its body in a process that still
/// carries whatever the machine exported -- which is the one environment a
/// replacement witness must never be measured in.
pub(crate) const REPLACEMENT_WITNESS: &str = "UPSTROKE_PR271_REPLACEMENT_WITNESS";

/// Run this test binary again at `test`, `--exact --ignored`, with **every**
/// ambient control over `refs/replace/*` taken away from the child, and return
/// its exit status.
///
/// [`run_kill_child`] sets variables; this one takes away the ones that would
/// make a witness pass for the wrong reason. `Command` inherits the parent's
/// environment, so a suite run under an exported `GIT_NO_REPLACE_OBJECTS=1` --
/// which is what this pull request makes upstroke's own gates supply -- would
/// hand the child the protection the child exists to prove the code installs.
/// Round 2 removed that one variable and the reviewer reached the same silent
/// pass through `core.useReplaceRefs=false` instead, so what is removed here is
/// the enumeration [`without_ambient_replacement_controls`] carries, and the
/// child measures what is left before it trusts it.
///
/// Convenience wrapper over [`run_challenged_replacement_witness_child`] with no
/// extra challenge variables (called by replacement witnesses in
/// `src/workspace_manager/tests/snapshots_and_diffs.rs` — with child helpers in
/// `src/workspace_manager/tests.rs` — as well as `src/gates.rs`,
/// `src/workspace.rs`, `src/engine/tests.rs`, and `src/runner/host/tests.rs`,
/// each keeping its child helper in its own test module).
pub(crate) fn run_replacement_witness_child(test: &str) -> std::process::ExitStatus {
    run_challenged_replacement_witness_child(test, &[])
}

/// The common child-launch door for replacement witnesses, with `challenge` set
/// on the child **after** every ambient control is taken away.
///
/// **Every replacement witness in the crate goes through here** (PR #271,
/// round 4) — either via [`run_replacement_witness_child`]
/// (`src/workspace_manager/tests/snapshots_and_diffs.rs`, `src/gates.rs`,
/// `src/workspace.rs`, `src/engine/tests.rs`, `src/runner/host/tests.rs`) or
/// directly (`src/workspace_manager/tests/staging_and_scrub.rs`,
/// `src/engine/tests.rs`), with workspace-manager child helpers retained in
/// `src/workspace_manager/tests.rs`. Rounds 1, 2 and 3 each shipped one witness
/// that could pass without its fix, and each repair reached only the witness a
/// reviewer had named; there is now one door and no witness beside it.
///
/// For witnesses that must beat a configured `core.useReplaceRefs = true`,
/// setting `challenge` before neutralisation would let neutralisation strip it
/// and the witness would measure an environment that never challenged it; set
/// after, the child carries the challenge and nothing else ambient. Each such
/// witness asserts that its challenge reached Git, at every scope it names,
/// before it measures.
pub(crate) fn run_challenged_replacement_witness_child(
    test: &str,
    challenge: &[(&str, OsString)],
) -> std::process::ExitStatus {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    command
        .args(["--exact", test, "--ignored", "--nocapture"])
        .env(REPLACEMENT_WITNESS, "1");
    without_ambient_replacement_controls(&mut command);
    for (key, value) in challenge {
        command.env(key, value);
    }
    command.status().expect("spawn the witness child")
}

/// A `git` child a test can kill at a chosen moment.
///
/// The residue sampler's child, and deliberately **blind to what it is
/// running**: no argv reaches [`Self::kill`], so a per-command count taken
/// over these cannot be defeated inside this type. It is the same shape
/// `mod tests`'s `SampledChild` uses, which stays there because the
/// four-command sampler stays there; this one exists because the
/// two-command sampler of `T-ATTEMPT` lives in a module that cannot name
/// [`Command`].
pub(crate) struct KillableGitChild {
    child: std::process::Child,
    /// The origin of every clock below, read before `Command::spawn` is
    /// called, so the child's run — the exec the parent never sees, the
    /// pick, the exit — begins after it and ends before any reading below
    /// that is taken once its exit was established; [`time_git`]'s probe is
    /// timed from the same place. Until 2026-09-10 it was read once the
    /// spawn had returned (the ultra review of `d1fef26d`, finding 1): a
    /// parent paused 20 ms between the two let a 1.02 ms pick complete
    /// before the origin existed, the poll found it gone at 4.5 µs, the
    /// samplers fed that back, and every later rung was aimed at 22–178 µs,
    /// under the pick's first write.
    origin: std::time::Instant,
    /// The clock once `Command::spawn` had returned: the spawn's own
    /// latency, which every clock below includes, and during which the
    /// child may already be running, or done. The two samplers of this
    /// fixture aim from the origin and subtract nothing; the `T-ATTEMPT`
    /// sampler sets its rungs as delays after the spawn's return and reads
    /// its clocks from there ([`Self::spawned`]).
    spawned: std::time::Duration,
    /// The clock once a kill attempt at this child had returned, or `None`
    /// if none was ever made. Written only by [`Self::kill`], read after
    /// [`std::process::Child::kill`] returned, whatever it returned. It
    /// orders the attempt against the child's clock and nothing more: it
    /// does not say the signal was sent ([`Self::kill_error`] does), and it
    /// does not say the child had exited ([`Self::reaped`] does).
    fired: Option<std::time::Duration>,
    /// What [`std::process::Child::kill`] returned when it did not return
    /// `Ok`: nothing was sent, and the child ran on.
    kill_error: Option<std::io::Error>,
    /// The clock once [`Self::wait`] had returned the child's status, or
    /// `None` until it has.
    reaped: Option<std::time::Duration>,
    /// How long after the leader's reap its whole process group was gone
    /// ([`await_group_end`]), or `None` until [`Self::wait`] has run.
    group_ended: Option<std::time::Duration>,
}

/// The `git` a sampled child runs, so that a kill of the child is a kill of
/// git.
///
/// On Unix that is `git` on the `PATH`. On Windows `git` on the `PATH` is Git
/// for Windows' `cmd\git.exe`, a 46 KB launcher that starts the real
/// `mingw64\bin\git.exe` as its own child and waits for it, so a
/// `Child::kill` there ends the launcher and the pick runs on to completion:
/// the winguest lane at `56ea88c9` recorded 30 kills, ten of which found no
/// write and twenty a finished pick, none an interruption
/// (`PR249-KILL-SAMPLER-WINDOWS-WRAPPER`). So the sampled child is the real
/// binary, found through `git --exec-path` (`<prefix>/mingw64/libexec/git-core`)
/// as `<prefix>/mingw64/bin/git.exe`, whose DLLs sit beside it. Resolved
/// once per process; `git` when that layout is absent.
pub(crate) fn sampled_git() -> &'static Path {
    static RESOLVED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    RESOLVED.get_or_init(|| {
        let fallback = PathBuf::from("git");
        if !cfg!(windows) {
            return fallback;
        }
        let Ok(output) = Command::new("git")
            .arg("--exec-path")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            return fallback;
        };
        if !output.status.success() {
            return fallback;
        }
        let exec_path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        match exec_path
            .parent()
            .and_then(Path::parent)
            .map(|prefix| prefix.join("bin").join("git.exe"))
        {
            Some(real) if real.is_file() => real,
            _ => fallback,
        }
    })
}

impl KillableGitChild {
    /// Spawn `git -C cwd <args>` with its streams discarded; [`sampled_git`]
    /// says which `git`.
    pub(crate) fn spawn(cwd: &Path, args: &[String]) -> Self {
        let origin = std::time::Instant::now();
        let mut command = Command::new(sampled_git());
        command
            .arg("-C")
            .arg(cwd)
            .args(["-c", "core.fsmonitor=false"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        let child = command.spawn().expect("spawn the sampled git child");
        let spawned = origin.elapsed();
        Self {
            child,
            origin,
            spawned,
            fired: None,
            kill_error: None,
            reaped: None,
            group_ended: None,
        }
    }

    /// Send the kill, recording the clock once the attempt has returned and
    /// what it returned.
    ///
    /// Neither says the child has exited. `Child::kill` returns `Ok` once
    /// the signal is sent, and also for a child that has already exited
    /// (std documents that; on Windows `TerminateProcess` answers
    /// `ERROR_ACCESS_DENIED` for a process that has ended or is ending, and
    /// std reports that as `Ok`), and it returns `Err` when nothing was
    /// sent at all and the child runs on. So the clock recorded here
    /// orders the attempt and bounds nothing: a child that was still
    /// running at a failed attempt, or that exited between the poll that
    /// found it running and the system call, ends with a completion's
    /// status, and what the samplers feed back for it is [`Self::reaped`],
    /// read once [`Self::wait`] has returned that status.
    /// Until 2026-09-10 the samplers fed such a child back as this clock:
    /// first as the clock read *before* the call (the ultra review of
    /// `2d3fa9d1`, finding 1: a 20 ms pause between the read and the call
    /// fed a completed 1.09 ms pick back as 121 µs, below the pick and
    /// clamped to [`KillBudget::FLOOR`], and seven kills of children that
    /// had not begun were the evidence of a batch), then as the clock read
    /// after it (the ultra review of `8441c5fe`, finding 1: an attempt made
    /// to fail on the first kill fed a child still running at 117 µs back
    /// as 117 µs, and the batch collapsed the same way).
    pub(crate) fn kill(&mut self) {
        let outcome = self.kill_group();
        self.fired = Some(self.origin.elapsed());
        self.kill_error = outcome.err();
    }

    /// The kill itself: [`kill_process_group`] — the child's whole process
    /// group on Unix, the direct child elsewhere.
    fn kill_group(&mut self) -> std::io::Result<()> {
        kill_process_group(&mut self.child)
    }

    /// Whether the child has exited on its own, and when the parent saw it.
    ///
    /// The duration is the clock at the poll that found the child gone, from
    /// the origin read before its spawn: the parent's observation of the
    /// exit, not the child's own time, which no platform hands a parent —
    /// `wait4` carries a child's CPU times and no wall-clock exit, and
    /// Windows' `GetProcessTimes`, which does, is not bound here. The poll
    /// is the next one when the parent holds a core — at once while
    /// [`Self::run_until`] spins, after a sleep of a millisecond before then
    /// — and the one after the scheduler's wake-up when it does not, and
    /// [`KillBudget`] follows the number as the poll read it.
    ///
    /// `None` while it is still running.
    pub(crate) fn exited(&mut self) -> Option<std::time::Duration> {
        match self.child.try_wait() {
            Ok(Some(_)) => Some(self.origin.elapsed()),
            _ => None,
        }
    }

    /// Reap it, recording the clock once its status is in. The wait status
    /// is the only thing a kill changes.
    pub(crate) fn wait(&mut self) -> std::process::ExitStatus {
        let status = self.child.wait().expect("reap the sampled git child");
        self.reaped = Some(self.origin.elapsed());
        let pgid = i32::try_from(self.child.id()).expect("a pid fits in i32");
        self.group_ended = Some(await_group_end(pgid).unwrap_or_else(|outlived| {
            panic!("the sampled git child's group outlived its leader: {outlived}")
        }));
        status
    }

    /// Leave the child running until `aim` after its spawn or until it
    /// exits on its own, and say which the parent saw: `Some` with how long
    /// it ran, as the parent saw it, if a poll found it gone before the
    /// parent read the aim passed; `None` if none did — and then **the kill
    /// has been attempted**, straight after the last poll, which did not
    /// find the child gone, and [`Self::fired`] says when the attempt
    /// returned. Not finding it gone is all that poll observed: its
    /// `try_wait` answered either that the child was still running or with
    /// an error — `ECHILD`, say, if another reaper had collected it — and
    /// [`Self::exited`] answers `None` to both alike. That poll came before
    /// the clock read that found the aim passed — by however long the
    /// parent took between the two, descheduled or not — so it fell at a
    /// time this does not claim is the aim: `None` says the last poll did
    /// not find the child gone, not that the child was running then, at the
    /// aim or at the kill.
    ///
    /// Polled, never slept through. `sleep(aim)` then `kill` reports nothing
    /// about the child and wakes when the scheduler pleases, so on a loaded
    /// host the kill is late by the wake-up and the sampler cannot tell a
    /// child it missed from one it never aimed inside. Here [`Self::exited`]
    /// is asked once a millisecond while the aim is far and continuously
    /// once it is within [`Self::SPIN_WITHIN`], each poll that does not find
    /// the child gone is followed by a read of the clock, and when that read
    /// finds the aim passed the kill is attempted at once, with no return to
    /// the caller between that poll and the kill. What remains is the
    /// platform's: between that poll's `try_wait` and the kill's own system
    /// call the parent can be descheduled, and a child that exits in that
    /// window, whether before the aim or after it, is missed by the kill and
    /// ends on its own terms — its status is a completion, not the kill's
    /// signature, and the samplers feed it back like any completion, as
    /// [`Self::reaped`], the clock once [`Self::wait`] has returned that
    /// status.
    pub(crate) fn run_until(&mut self, aim: std::time::Duration) -> Option<std::time::Duration> {
        let deadline = self.origin + aim;
        loop {
            if let Some(ran) = self.exited() {
                return Some(ran);
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                self.kill();
                return None;
            }
            if deadline - now > Self::SPIN_WITHIN {
                std::thread::sleep(std::time::Duration::from_millis(1));
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// How close to its aim [`Self::run_until`] stops sleeping and polls
    /// continuously: wider than a loaded host's wake-up from a
    /// one-millisecond sleep.
    const SPIN_WITHIN: std::time::Duration = std::time::Duration::from_millis(4);

    /// The clock once `Command::spawn` had returned, from the origin read
    /// before it: the spawn's own latency, which [`Self::fired`],
    /// [`Self::exited`] and [`Self::reaped`] all include. The two samplers
    /// of this fixture aim from the origin, feed back from it and subtract
    /// nothing. The `T-ATTEMPT` sampler (`engine::topology::attempt::tests`)
    /// sets each rung as a delay after the spawn's return and asserts that
    /// its kill fired no sooner than the rung, so it subtracts this from
    /// `fired`, and from the clock `exited` read, to bring both to the
    /// reference its rungs and its retry budget have. Read from the origin,
    /// its `fired` counted the spawn's latency toward the rung: the ultra
    /// review of `ec87d6ed` (finding 1) paused the spawn one second after
    /// the origin and removed that sampler's deadline loop, and every kill,
    /// fired the instant the spawn returned, read 1.0002 s against rungs of
    /// 0.66–7.5 ms and passed.
    pub(crate) fn spawned(&self) -> std::time::Duration {
        self.spawned
    }

    /// The clock once a kill attempt at this child had returned, if one was
    /// ever made — whatever it returned. It orders the attempt against the
    /// child's clock and says nothing else: not that the signal was sent
    /// ([`Self::kill_error`]), not that the child had exited
    /// ([`Self::reaped`]).
    pub(crate) fn fired(&self) -> Option<std::time::Duration> {
        self.fired
    }

    /// What the kill attempt returned when it was not `Ok`: nothing was
    /// sent, and the child ran on to an end of its own.
    pub(crate) fn kill_error(&self) -> Option<&std::io::Error> {
        self.kill_error.as_ref()
    }

    /// The clock once [`Self::wait`] had returned the child's status, if it
    /// has, from the origin read before its spawn — whichever way the child
    /// ended: killed, missed by the kill, or never reached by a failed
    /// attempt. For a child that ended with a completion's status this is
    /// what the samplers feed back.
    pub(crate) fn reaped(&self) -> Option<std::time::Duration> {
        self.reaped
    }

    /// How long after the leader's reap its whole process group was gone
    /// ([`await_group_end`]), once [`Self::wait`] has run.
    pub(crate) fn group_ended(&self) -> Option<std::time::Duration> {
        self.group_ended
    }
}

/// How long a killed process group is given to be gone after its leader's
/// reap before [`await_group_end`] gives up.
pub(crate) const GROUP_END_BOUND: std::time::Duration = std::time::Duration::from_secs(10);

/// A killed process group that still had a member when [`GROUP_END_BOUND`]
/// ran out.
#[derive(Debug)]
pub(crate) struct GroupOutlivedItsLeader {
    pgid: i32,
    waited: std::time::Duration,
}

impl std::fmt::Display for GroupOutlivedItsLeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "process group {} still had a member {:?} after its leader was reaped (the bound is {:?})",
            self.pgid, self.waited, GROUP_END_BOUND
        )
    }
}

/// `SIGKILL` to the child's whole process group on Unix — `git worktree add`
/// runs its `reset --hard` as a child of its own, and a kill of the leader
/// alone leaves that child populating the worktree after the sample is
/// taken — and to the direct child elsewhere. Both samplers' children are
/// killed through here on Unix since PR10's round 5; until then only
/// [`KillableGitChild`]'s were (round 2), and PR5's own sampler killed its
/// leader alone (`PR136`'s first fingerprint, met on CI's macOS leg at
/// `869e336a`). On Windows PR5's sampler (`mod tests`'s `SampledChild`)
/// kills a private job of its own instead, which holds every process its git
/// started.
#[cfg(unix)]
pub(crate) fn kill_process_group(child: &mut std::process::Child) -> std::io::Result<()> {
    let pid =
        i32::try_from(child.id()).map_err(|_| std::io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: the spawn put the child in a new process group whose id is
    // its pid; a negative pid targets that group only, and the call hands
    // over no memory.
    if unsafe { libc::kill(-pid, libc::SIGKILL) } == 0 {
        return Ok(());
    }
    Err(std::io::Error::last_os_error())
}

#[cfg(not(unix))]
pub(crate) fn kill_process_group(child: &mut std::process::Child) -> std::io::Result<()> {
    child.kill()
}

/// Wait until no process of the group `pgid` exists, and say how long that
/// took after the leader's reap: the proof that no writer the sampled child
/// started is alive, which the leader's reap alone is not. A member
/// `SIGKILL` reached is dead, but its last system call can complete after
/// the leader's reap and after `remove_dir_all` listed a directory —
/// `DirectoryNotEmpty` at the forced removal, seen on CI's macOS leg at
/// `869e336a` — and a member reparented to this process stays a zombie of
/// the group until reaped, so each poll reaps what it can
/// (`waitpid(-pgid, WNOHANG)`) and then asks the group
/// ([`group_has_a_member`]: `kill(-pgid, 0)`, `ESRCH` once it is empty).
/// Bounded by [`GROUP_END_BOUND`]. `cfg(unix)`: only there is the sampled
/// child a group; elsewhere the kill is the direct child's and its reap the
/// whole wait, as before.
#[cfg(unix)]
pub(crate) fn await_group_end(pgid: i32) -> Result<std::time::Duration, GroupOutlivedItsLeader> {
    let started = std::time::Instant::now();
    loop {
        // SAFETY: a negative pid waits for any child of this process in that
        // group, `WNOHANG` never blocks, and a null status pointer is
        // permitted; nothing else is handed over.
        while unsafe { libc::waitpid(-pgid, std::ptr::null_mut(), libc::WNOHANG) } > 0 {}
        if !group_has_a_member(pgid) {
            return Ok(started.elapsed());
        }
        let waited = started.elapsed();
        if waited >= GROUP_END_BOUND {
            return Err(GroupOutlivedItsLeader { pgid, waited });
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[cfg(not(unix))]
pub(crate) fn await_group_end(_pgid: i32) -> Result<std::time::Duration, GroupOutlivedItsLeader> {
    Ok(std::time::Duration::ZERO)
}

/// Whether a process of the group `pgid` exists at this moment: the
/// question [`await_group_end`] asks on each poll, through this very call,
/// asked once. Any answer but `ESRCH` is a member, as it is there, so a
/// zombie member nobody has reaped yet counts. Nothing is reaped here: the
/// census sampler's report of a failed sample asks it, and a report changes
/// no state. `cfg(unix)`: only there is the sampled child a group.
#[cfg(unix)]
pub(crate) fn group_has_a_member(pgid: i32) -> bool {
    // SAFETY: signal 0 delivers nothing; the call only asks whether a
    // process of the group exists, and hands over no memory.
    !(unsafe { libc::kill(-pgid, 0) } == -1
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH))
}

/// Whether `status` is the death `std::process::abort()` produces.
///
/// **Not `!status.success()`.** A kill child that reaches its own
/// `unreachable!` panics, and a panic also fails to succeed — so a parent
/// that accepted any unsuccessful exit would read "the injection stopped
/// killing" as "the injection killed", and would then go on to inspect a
/// directory the panicking child's `Drop` had already deleted. Measured:
/// exactly that, on a kill armed at a site the child never reached.
///
/// **A value per platform, as [`died_by_kill`] is.** On Unix it is `SIGABRT`,
/// which no Rust panic raises and no exit carries. On Windows it is the exit
/// status `std::process::abort()` ends a process with there, `0xC0000409`
/// (`STATUS_STACK_BUFFER_OVERRUN`, the status of a fast fail). Measured on the
/// Windows guest, through this test binary's own abort, beside exits of 1, 2
/// and 134 and a panic, each of which ended with its own code (#292's review
/// round 5). Until then this arm was the negation of the panic's 101, which
/// read every one of those exits as an abort.
/// `the_abort_oracle_separates_an_abort_from_an_exit_of_one` applies this
/// predicate to a real abort on every run, so a Windows whose abort ended with
/// another status would fail there.
pub(crate) fn died_by_abort(status: &std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::process::ExitStatusExt::signal(status) == Some(libc::SIGABRT)
    }
    #[cfg(windows)]
    {
        /// `STATUS_STACK_BUFFER_OVERRUN`, the status a fast-failed process
        /// exits with, as `ExitStatus::code` reads it.
        const FAST_FAIL: i32 = 0xC000_0409_u32 as i32;
        status.code() == Some(FAST_FAIL)
    }
}

/// Whether `status` carries this platform's signature of a
/// [`std::process::Child::kill`].
///
/// A **value** per platform, not `!status.success()`: a command that merely
/// failed also fails to succeed, and reading that as a kill is how a
/// kill-count keeps counting after the kill is gone.
pub(crate) fn died_by_kill(status: &std::process::ExitStatus) -> bool {
    // `Child::kill` sends `SIGKILL`, and no exit a child reaches on its own
    // carries a signal at all.
    #[cfg(unix)]
    {
        std::os::unix::process::ExitStatusExt::signal(status) == Some(libc::SIGKILL)
    }
    // `Child::kill` is `TerminateProcess(handle, 1)`; the sampler's probe
    // asserts the same command exits 0 when nothing kills it, so 1 is not
    // an end these commands reach by themselves.
    #[cfg(windows)]
    {
        status.code() == Some(1)
    }
}

/// Time one uninterrupted run of `git -C cwd <args>`.
///
/// The kill ladder is fractions of this duration, which is the only
/// variance a replay can pin — see `mod tests`'s `measure_budget` for the
/// argument, and for why the measurement runs in a **probe slot of its
/// own** rather than in the worktree the samples will kill in.
pub(crate) fn time_git(cwd: &Path, args: &[String]) -> std::time::Duration {
    let start = std::time::Instant::now();
    let output = git_out(cwd, &args.iter().map(String::as_str).collect::<Vec<_>>());
    let elapsed = start.elapsed();
    assert!(
        output.status.success(),
        "the probe must really run: git {args:?} in {}: {}",
        cwd.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    elapsed
}

/// A kill sampler's budget: how long an uninterrupted run of the sampled
/// command takes on this machine, now.
///
/// A sampler aims its kills at fixed fractions of one duration, and every
/// sampler in this tree that took that duration from a single measured run
/// has been red on a hosted macOS runner with every kill landing after its
/// child had already finished (`PR7-SAMPLER-SCHEDULES-FROM-A-COLD-PROBE`,
/// `PR80-MACOS-WORKSPACE-SAMPLER-COLD-PROBE-RECURRENCE`,
/// `RECOVER-CHERRY-PICK-SAMPLER-COLD-PROBE`,
/// `G4B-O10-REPAIR-MATERIALIZE-SAMPLER-MACOS-KILL-FLOOR`). So the budget is
/// never one number. It starts as the median of a probe's runs after a
/// discarded warm-up, and it follows the sampled children themselves: a
/// child that finished before its kill has measured the command under the
/// sampler's own conditions, at that moment, and the next kill is aimed
/// inside what it took. An inflated probe is corrected by the first child
/// that outruns it; a host that drifts is tracked rung by rung.
///
/// It follows in both directions and is not capped at the probe: a host
/// that slows after the probe needs rungs past it to reach the pick's
/// writes, and a completion the parent saw late — woken after the exit, or
/// a child the kill did not stop, fed back as the clock once its `wait` had
/// returned — is followed as it was read, never as a ceiling. What the
/// ladder follows is the median of the last [`KillBudget::RECENT`] such
/// completions, over however many exist: the first sets the budget alone,
/// of two the longer is taken, and from three on one late observation
/// among three is outvoted by the other two while two are not — so a late
/// first observation holds until two shorter completions follow it, and
/// three late ones hold until two do ([`KillBudget::current`]).
pub(crate) struct KillBudget {
    probe: std::time::Duration,
    /// The clock at which the parent established the exit of each child
    /// that ended with a completion's status, from the origin read before
    /// its spawn, oldest first.
    completed: Vec<std::time::Duration>,
}

impl KillBudget {
    /// No budget below this: a measurement that small is the clock's, not
    /// the command's.
    pub(crate) const FLOOR: std::time::Duration = std::time::Duration::from_micros(200);

    /// How many of the most recent completions the budget follows: three,
    /// so that once three exist one late observation among them is outvoted
    /// by the other two, and so that the first completion replaces the probe
    /// at once. Until three exist nothing is outvoted: one completion sets
    /// the ladder alone, and of two the longer is taken.
    pub(crate) const RECENT: usize = 3;

    /// From a probe's uninterrupted runs, in order. The first is the
    /// warm-up and is discarded — the first run in a fresh worktree pays
    /// for cold caches and, on Windows, an antivirus pass — and the budget
    /// is the median of the rest, because the failure mode of one
    /// measurement is one outlier, which a median discards and a mean
    /// keeps.
    pub(crate) fn probed(runs: &[std::time::Duration]) -> Self {
        assert!(
            runs.len() > 1,
            "a budget needs a warm-up run and at least one after it: {runs:?}"
        );
        let after_warm_up = runs.get(1..).unwrap_or_default();
        Self {
            probe: median(after_warm_up)
                .unwrap_or(Self::FLOOR)
                .max(Self::FLOOR),
            completed: Vec::new(),
        }
    }

    /// What the probe measured, for the record a red run carries.
    pub(crate) fn probe(&self) -> std::time::Duration {
        self.probe
    }

    /// The budget now: the median of the last [`Self::RECENT`] children
    /// that finished before their kill, over however many have — one alone,
    /// the longer of two, the middle of three — or the probe's while none
    /// has. [`median`] takes the upper of an even count, so a late first
    /// completion is not displaced by one shorter one; two are needed.
    pub(crate) fn current(&self) -> std::time::Duration {
        let recent: Vec<std::time::Duration> = self
            .completed
            .iter()
            .rev()
            .take(Self::RECENT)
            .copied()
            .collect();
        median(&recent).unwrap_or(self.probe).max(Self::FLOOR)
    }

    /// Where the kill of rung `rung` (from zero) of `rungs` is aimed: the
    /// ladder's fraction `(rung + 1) / (rungs + 1)` of the current budget,
    /// so the rungs stay spread through the command and never reach its
    /// measured end.
    pub(crate) fn aim(&self, rung: u32, rungs: u32) -> std::time::Duration {
        self.current()
            .mul_f64(f64::from(rung + 1) / f64::from(rungs + 1))
    }

    /// A child ended with a completion's status: `clock` is the clock at
    /// which the parent established its exit, from the origin read before
    /// its spawn — the poll that found it gone, or, when the kill attempt
    /// did not stop it, the return of the `wait` that reaped it. The two
    /// differ in what the parent did, not in where the exit fell against
    /// the aim, which the parent cannot see: on the first, no poll reached
    /// the aim with the child running and no kill was sent — a parent
    /// descheduled across the aim and the exit alike finds the child gone
    /// at its next poll, whichever of the two came first; on the second, the
    /// parent read the aim passed with no poll having found the child gone,
    /// and attempted the kill against a child whose state at that instant it
    /// had not observed — one that may have exited after the last poll,
    /// before the aim or after it — and the attempt missed it, or sent
    /// nothing ([`KillableGitChild::kill_error`]). The budget follows what
    /// the child took either way, as the parent read it.
    pub(crate) fn completed(&mut self, clock: std::time::Duration) {
        self.completed.push(clock);
    }

    /// How many children have moved the budget.
    pub(crate) fn completions(&self) -> usize {
        self.completed.len()
    }
}

/// The median of `durations`; `None` of none.
pub(crate) fn median(durations: &[std::time::Duration]) -> Option<std::time::Duration> {
    let mut sorted = durations.to_vec();
    sorted.sort_unstable();
    sorted.get(sorted.len() / 2).copied()
}

// -----------------------------------------------------------------------
// A second process of this test binary, linked to its parent by its stdio
// -----------------------------------------------------------------------

/// How long either end of a [`LinkedChild`] link waits for the other: a
/// bound that decides nothing but a failure, never an order.
pub(crate) const LINK_BOUND: std::time::Duration = std::time::Duration::from_secs(120);

/// How long [`LinkedChild::kill`] and the link's drop wait for a child they
/// killed to become collectable, and the drop for the reader of its stdout to
/// end: a bound that decides nothing but a failure. A child the kernel will not
/// hand back after `SIGKILL` -- held at its exit stop by a tracer, or in
/// uninterruptible sleep with the signal pending -- fails the test that killed
/// it, rather than holding that test, and the suite with it, until the child
/// ends by itself (`PR328-LINKED-CHILD-KILL-WAITS-WITHOUT-A-DEADLINE`).
pub(crate) const COLLECT_BOUND: std::time::Duration = std::time::Duration::from_secs(10);

/// A second process of this test binary, run `--exact <test> --ignored`, whose
/// stdin and stdout are pipes to this process: the parent's end of a link that
/// carries one line per message in each direction.
///
/// **Why a pipe and not a file.** Every message a child sends is a line its
/// parent reads with a blocking read, and every line a parent sends is one a
/// child reads the same way, so neither end rests on a clock to learn that the
/// other has spoken ([`LINK_BOUND`] only turns a silent peer into a failure).
/// A process's stdio is also the one channel both platforms give a child
/// without a path or a name another test could guess.
///
/// **What else arrives on the child's stdout.** libtest's own lines (`running
/// 1 test`, the result) share it, so a reader keeps the lines it understands
/// and ignores the rest. The child's stderr goes to the file `spawn` is given,
/// so a failing child can be diagnosed after the fact without interleaving its
/// panic into the protocol.
///
/// **Ownership.** The child is killed and reaped, and the reader thread
/// joined, when the value drops, however the caller's scope ends: a test that
/// fails midway leaves no process and no thread behind. The value owns the
/// child from the moment `spawn` returns it, before anything else is asked of
/// the system -- the reader thread above all, whose creation can fail -- so a
/// constructor that fails after the spawn unwinds through the same drop
/// (`R4-REG-1`: the reader's creation once came first, and a child whose reader
/// could not be started was left neither killed nor reaped). `kill` is
/// `Child::kill` -- `SIGKILL` on Unix, `TerminateProcess` on Windows -- so a
/// killed child is a coordinator that died without running a line of its
/// own cleanup, which is the death the resume tests are about.
///
/// **Every wait after a kill is bounded** ([`COLLECT_BOUND`]). A child still
/// not collectable at the bound fails the test, naming what the kill answered
/// and carrying the child's stderr, and is left to this process's exit; the
/// drop does the same without panicking while the thread is already
/// unwinding, and says so on stderr instead. A reader still reading at the
/// bound -- the child gone, and something it started still holding its end of
/// the pipe -- is left running, and the drop says so.
///
/// **Another program.** [`Self::spawn_program`] links and owns a program
/// other than this test binary in the same way, for a helper command whose end
/// a test bounds with [`Self::wait_within`] and which its drop kills and reaps
/// like any other link.
///
/// **Shared, and locked per resource.** The link is returned in an `Arc`
/// because a test may hand it to a thread that serves the child while the
/// test keeps it (the topology scaffold's `Served` does): the child is killed
/// and reaped when the last holder drops it. Every method takes `&self`, so
/// each resource it uses is behind a lock of its own -- the `Child` for
/// `try_wait` and `kill`, the stdin pipe for `send` and its close, the
/// reader's handle for the drop's join -- and no method holds two at once.
pub(crate) struct LinkedChild {
    child: std::sync::Mutex<std::process::Child>,
    stdin: std::sync::Mutex<Option<std::process::ChildStdin>>,
    reader: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
    stderr: PathBuf,
}

impl LinkedChild {
    /// Spawn `test` from this test binary with `env` set, its stderr written to
    /// `stderr`, and return the link and the receiver of every line its stdout
    /// carries, in order, without their terminators.
    pub(crate) fn spawn(
        test: &str,
        env: &[(&str, &OsStr)],
        stderr: &Path,
    ) -> (std::sync::Arc<Self>, std::sync::mpsc::Receiver<String>) {
        Self::spawn_with(test, env, stderr, |_| std::thread::Builder::new())
    }

    /// [`Self::spawn`], its reader thread started from the builder `reader`
    /// returns when it is handed the child's pid: for the test that makes that
    /// thread's creation fail
    /// (`a_linked_child_whose_reader_cannot_be_started_is_killed_and_reaped`,
    /// with `readiness::unstartable_reader`) and learns which child it has to
    /// find gone.
    pub(crate) fn spawn_with(
        test: &str,
        env: &[(&str, &OsStr)],
        stderr: &Path,
        reader: impl FnOnce(u32) -> std::thread::Builder,
    ) -> (std::sync::Arc<Self>, std::sync::mpsc::Receiver<String>) {
        let mut command = Command::new(std::env::current_exe().expect("this test binary"));
        command.args([
            "--exact",
            test,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ]);
        for (key, value) in env {
            command.env(key, value);
        }
        Self::adopt(command, stderr, reader)
    }

    /// `program` run with `args`, linked and owned as [`Self::spawn`] links and
    /// owns a test of this binary: for a command whose end a test bounds with
    /// [`Self::wait_within`] and which must not outlive the test however it
    /// ends -- the `kill` that delivers the signal test's signal
    /// (`engine::tests::signal_mid_attempt`, J15). It speaks no protocol; the
    /// receiver hands on whatever it prints.
    ///
    /// Unix only, because its one caller is; on Windows it would be dead code.
    #[cfg(unix)]
    pub(crate) fn spawn_program(
        program: &OsStr,
        args: &[&OsStr],
        stderr: &Path,
    ) -> (std::sync::Arc<Self>, std::sync::mpsc::Receiver<String>) {
        let mut command = Command::new(program);
        command.args(args);
        Self::adopt(command, stderr, |_| std::thread::Builder::new())
    }

    /// Start `command`, its stdin and stdout piped and its stderr written to
    /// `stderr`, and own it as a link from that moment: the one constructor
    /// [`Self::spawn_with`] and [`Self::spawn_program`] share. The reader ends
    /// at the end of the child's stdout, and a read that fails ends it the
    /// same way: what it forwards is best-effort, and every wait on it is its
    /// caller's, bounded.
    fn adopt(
        mut command: Command,
        stderr: &Path,
        reader: impl FnOnce(u32) -> std::thread::Builder,
    ) -> (std::sync::Arc<Self>, std::sync::mpsc::Receiver<String>) {
        let log = fs::File::create(stderr).expect("the linked child's stderr log");
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log));
        let mut child = command.spawn().expect("spawn the linked child");
        let pid = child.id();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let mut linked = Self {
            child: std::sync::Mutex::new(child),
            stdin: std::sync::Mutex::new(stdin),
            reader: std::sync::Mutex::new(None),
            stderr: stderr.to_path_buf(),
        };
        let stdout = stdout.expect("the linked child's stdout");
        let (lines, received) = std::sync::mpsc::channel();
        let started = reader(pid)
            .spawn(move || {
                use std::io::BufRead as _;
                let mut stdout = std::io::BufReader::new(stdout);
                loop {
                    let mut line = String::new();
                    match stdout.read_line(&mut line) {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {
                            let line = line.trim_end_matches(['\r', '\n']).to_owned();
                            if lines.send(line).is_err() {
                                return;
                            }
                        }
                    }
                }
            })
            .unwrap_or_else(|error| panic!("start the reader of the linked child {pid}: {error}"));
        *linked
            .reader
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(started);
        (std::sync::Arc::new(linked), received)
    }

    /// Send one line to the child's stdin; `false` once the child can no
    /// longer read it (it exited, was killed, or its input was closed).
    pub(crate) fn send(&self, line: &str) -> bool {
        let mut stdin = self
            .stdin
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(pipe) = stdin.as_mut() else {
            return false;
        };
        let mut framed = String::with_capacity(line.len() + 1);
        framed.push_str(line);
        framed.push('\n');
        pipe.write_all(framed.as_bytes()).is_ok() && pipe.flush().is_ok()
    }

    /// Kill the child (`Child::kill`) and reap it within [`COLLECT_BOUND`],
    /// returning how it ended.
    ///
    /// # Panics
    ///
    /// When the child is still not collectable at the bound: the test fails,
    /// naming what the kill answered and carrying the child's stderr, and the
    /// child is left to this process's exit.
    pub(crate) fn kill(&self) -> std::process::ExitStatus {
        self.kill_within(COLLECT_BOUND)
            .unwrap_or_else(|still| panic!("{still}"))
    }

    /// [`Self::kill`]'s kill and collection, the collection polled with
    /// `try_wait` and a 10 ms rest for at most `bound`: `Err` saying so when
    /// the child is still not collectable then. The rest paces the question
    /// and orders nothing.
    pub(crate) fn kill_within(
        &self,
        bound: std::time::Duration,
    ) -> Result<std::process::ExitStatus, String> {
        let mut child = self
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Ok(Some(status)) = child.try_wait() {
            return Ok(status);
        }
        let killed = child.kill();
        let deadline = std::time::Instant::now() + bound;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => {}
                Err(error) => {
                    return Err(format!(
                        "the linked child {} could not be polled after its kill: {error}",
                        child.id()
                    ));
                }
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                let killed = match &killed {
                    Ok(()) => "delivered".to_owned(),
                    Err(error) => error.to_string(),
                };
                return Err(format!(
                    "the linked child {} was still not collectable {bound:?} after its kill \
                     ({killed}): this test fails rather than wait for it, and leaves it to this \
                     process's exit; its stderr:\n{}",
                    child.id(),
                    fs::read_to_string(&self.stderr).unwrap_or_default()
                ));
            }
            rest_within(
                std::time::Duration::from_millis(10),
                deadline.saturating_duration_since(now),
            );
        }
    }

    /// The child's exit status once it ends within `bound`; `None` when it has
    /// not, and then it is still running. Polled with `try_wait` and a 10 ms
    /// rest, as [`run_kill_child_within`] polls: the rest paces the question and
    /// orders nothing.
    pub(crate) fn wait_within(
        &self,
        bound: std::time::Duration,
    ) -> Option<std::process::ExitStatus> {
        let deadline = std::time::Instant::now() + bound;
        loop {
            {
                let mut child = self
                    .child
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Ok(Some(status)) = child.try_wait() {
                    return Some(status);
                }
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

impl Drop for LinkedChild {
    fn drop(&mut self) {
        drop(
            self.stdin
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take(),
        );
        let collected = self.kill_within(COLLECT_BOUND);
        let reader = self
            .reader
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        match collected {
            Ok(_) => {
                let Some(reader) = reader else {
                    return;
                };
                let deadline = std::time::Instant::now() + COLLECT_BOUND;
                while !reader.is_finished() {
                    let now = std::time::Instant::now();
                    if now >= deadline {
                        say(&format!(
                            "the reader of a linked child's stdout was still reading \
                             {COLLECT_BOUND:?} after the child was collected -- something the \
                             child started holds its end of the pipe -- and is left running"
                        ));
                        return;
                    }
                    rest_within(
                        std::time::Duration::from_millis(10),
                        deadline.saturating_duration_since(now),
                    );
                }
                if reader.join().is_err() {
                    say("the reader of a linked child's stdout panicked");
                }
            }
            // The reader cannot reach the end of a pipe a live child holds:
            // it is left with the child.
            Err(still) => {
                drop(reader);
                if std::thread::panicking() {
                    say(&still);
                } else {
                    panic!("{still}");
                }
            }
        }
    }
}

/// Say `line` on this process's stderr: through [`say_on_stderr`] on Unix,
/// and one unretried write on Windows, where this file names no print macro.
pub(crate) fn say(line: &str) {
    #[cfg(unix)]
    say_on_stderr(&format!("{line}\n"));
    #[cfg(windows)]
    {
        use std::io::Write as _;
        if std::io::stderr()
            .write_all(format!("{line}\n").as_bytes())
            .is_err()
        {
            // No other channel to say so on.
        }
    }
}

/// The child's end of a [`LinkedChild`] link: lines written to this process's
/// stdout, and lines read from its stdin by a thread that ends when the parent
/// closes the pipe or dies.
///
/// The reader thread is not joined: it blocks in a read of the parent's pipe
/// until end of file, and the child process -- a test run `--exact` for the one
/// test that attached it -- ends with the test, which ends the thread with it.
///
/// `attach` sends an empty line first. libtest prints `test <name> ... ` with no
/// newline before it runs the test, so the child's first line would otherwise
/// arrive glued behind it; a reader that looks for its prefix anywhere in a
/// line is the other half of the same care.
pub(crate) struct ParentLink {
    out: std::sync::Mutex<std::io::Stdout>,
    lines: std::sync::Mutex<std::sync::mpsc::Receiver<String>>,
}

impl ParentLink {
    /// Attach to this process's stdio. Call it once, in the child test.
    pub(crate) fn attach() -> std::sync::Arc<Self> {
        let (lines, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead as _;
            let stdin = std::io::stdin();
            loop {
                let mut line = String::new();
                match stdin.lock().read_line(&mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {
                        let line = line.trim_end_matches(['\r', '\n']).to_owned();
                        if lines.send(line).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        let link = std::sync::Arc::new(Self {
            out: std::sync::Mutex::new(std::io::stdout()),
            lines: std::sync::Mutex::new(received),
        });
        link.send("");
        link
    }

    /// Send one line to the parent, flushed.
    pub(crate) fn send(&self, line: &str) {
        let mut out = self
            .out
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut framed = String::with_capacity(line.len() + 1);
        framed.push_str(line);
        framed.push('\n');
        out.write_all(framed.as_bytes())
            .expect("write a line to the parent");
        out.flush().expect("flush a line to the parent");
    }

    /// The next line from the parent within `bound`; `None` when none came or
    /// the parent's end closed.
    pub(crate) fn recv_within(&self, bound: std::time::Duration) -> Option<String> {
        self.lines
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recv_timeout(bound)
            .ok()
    }
}

/// Whether the process `pid` still exists (a zombie counts), asked with signal
/// 0, which delivers nothing. For a test that waits for another process's
/// reaper to settle a group it cannot `wait` on itself.
#[cfg(unix)]
pub(crate) fn process_exists(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 performs no delivery; `kill` reads no memory.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}
