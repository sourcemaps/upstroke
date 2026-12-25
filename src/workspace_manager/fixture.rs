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
#[cfg(unix)]
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
#[cfg(unix)]
use std::marker::PhantomData;

use crate::rundir::scratch_tree::ScratchTree;

#[cfg(test)]
mod observations;
#[cfg(test)]
mod parked_protocol;
#[cfg(test)]
mod paths;
#[cfg(test)]
mod replacement;
#[cfg(test)]
mod sampling;

use self::observations::act_at;
pub(crate) use self::observations::{
    AccessAct, AccessPlanting, WriteMoment, at_next_write, before_registry_access,
    note_access_start, note_marker_read_attempt, note_removal_attempt, note_slept_pause,
    observe_marker_read_attempts, observe_removal_attempts, slept_pauses,
};
#[cfg(any(unix, windows))]
pub(crate) use self::parked_protocol::rest_within;
#[cfg(unix)]
pub(crate) use self::parked_protocol::{
    READY_BOUND, READY_TICK, REAP_BOUND, REPORT_LEN, read_report_within, read_report_within_by,
    rest,
};
#[cfg(unix)]
use self::parked_protocol::{
    REPORT_CLOSE_FAILED, REPORT_PARKED, decode_report, descriptor_ceiling, encode_report,
    listed_descriptors,
};
use self::paths::relative_between;
pub(crate) use self::paths::{
    EQUAL_DEPTH_BASE, RegistrationConstruction, as_git_writes_it, canonical, fan_out_directory,
    manager_registration_found, refuse_git_dir_over_the_windows_budget, registration_of, scratch,
};
pub(crate) use self::replacement::{
    REPLACEMENT_CONTROL_PREFIXES, REPLACEMENT_CONTROLS_REMOVED, REPLACEMENT_DISABLED_EXIT,
    REPLACEMENT_WITNESS, ReplacementLiveness, ambient_replacement_controls,
    assert_replacement_controls_pinned, environment_without_ambient_replacement_controls,
    pinned_replacement_controls, replacement_liveness, run_replacement_witness_child,
};
pub(crate) use self::sampling::{KillBudget, died_by_abort, died_by_kill, time_git};

// -----------------------------------------------------------------------
// Fixtures
// -----------------------------------------------------------------------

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

/// Every construction closure 1's readers are run over, each in a task slot of
/// its own added to `fixture`'s repository at its head: a whole registration;
/// each of the entry's four names removed, or the first three empty; the
/// checkout's `.git` removed, made a directory, or not a pointer; an entry
/// outside this repository's store; `commondir` naming another repository,
/// one with a registration store of its own, so that a reader checking the
/// record against the store that holds the entry compares two stores;
/// `gitdir` naming another checkout; the relative pointers Git 2.48 writes;
/// the spellings of the three files by which a reader looser than Git's would
/// find the entry, and the line ends both take off; and, where the platform
/// makes one without privilege, a link in place of `index`.
pub(crate) fn registration_constructions(fixture: &Fixture) -> Vec<RegistrationConstruction> {
    // What the check says of a Windows path Git can read as another one. A
    // whole path behind a blank is one: it holds a `:` and does not begin with
    // its drive.
    const READ_OTHERWISE: &str = "can read as another path";
    let behind_a_blank = if cfg!(windows) {
        READ_OTHERWISE
    } else {
        "cannot be resolved"
    };
    let manager = &fixture.manager;
    // Every slot is added before any is damaged: Git's worktree list dies on
    // some of the damaged entries, and an add lists the registry first.
    let mut slots: Vec<(PathBuf, PathBuf)> = (1..=27)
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
        expected: Err("does not begin `gitdir: `"),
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

    // Git takes `gitdir: ` off the front of a `.git` file and line ends off its
    // end, and nothing else: any other blank is part of the path it opens.
    for (label, before, after, expected) in [
        (
            "two spaces after gitdir:",
            "gitdir:  ",
            "\n",
            Err(behind_a_blank),
        ),
        (
            "no space after gitdir:",
            "gitdir:",
            "\n",
            Err("does not begin `gitdir: `"),
        ),
        // Windows drops a space at the end of a name, for Git as for the check.
        #[cfg(unix)]
        (
            "a space after the entry",
            "gitdir: ",
            " \n",
            Err("cannot be read"),
        ),
        (
            "a NUL after the entry",
            "gitdir: ",
            "\0\n",
            Err("cannot be read"),
        ),
        (
            "more line ends after the entry",
            "gitdir: ",
            "\r\n\r\n",
            Ok(()),
        ),
    ] {
        let (checkout, entry) = next();
        fs::write(
            checkout.join(".git"),
            format!("{before}{}{after}", as_git_writes_it(&entry)),
        )
        .expect("another spelling of the pointer to the entry");
        constructions.push(RegistrationConstruction {
            label,
            checkout,
            expected,
        });
    }
    for (label, name) in [
        ("a space before the path in commondir", "commondir"),
        ("a space before the path in gitdir", "gitdir"),
    ] {
        let (checkout, entry) = next();
        let named = if name == "commondir" {
            manager.common_git_dir().to_path_buf()
        } else {
            checkout.join(".git")
        };
        fs::write(entry.join(name), format!(" {}\n", as_git_writes_it(&named)))
            .expect("a space before the path the entry records");
        constructions.push(RegistrationConstruction {
            label,
            checkout,
            expected: Err(behind_a_blank),
        });
    }

    // A path that ends in `..` names no entry, also behind a link to the
    // store. Windows takes the link away again by text and finds these four
    // files in the checkout.
    let (checkout, entry) = next();
    for name in ["gitdir", "HEAD", "index"] {
        fs::copy(entry.join(name), checkout.join(name)).expect("copy the entry's names");
    }
    fs::write(
        checkout.join("commondir"),
        format!("{}\n", as_git_writes_it(manager.common_git_dir())),
    )
    .expect("name the common directory from the checkout");
    link_directory(
        &manager.common_git_dir().join("worktrees"),
        &checkout.join("link"),
    );
    fs::write(checkout.join(".git"), "gitdir: link/..\n").expect("a path that ends above the link");
    constructions.push(RegistrationConstruction {
        label: "a path that ends in .. behind a link to the store",
        checkout,
        expected: Err(if cfg!(windows) {
            READ_OTHERWISE
        } else {
            "not an entry of this repository's registration store"
        }),
    });

    // A link on the way to the store. Linux and macOS follow it for Git and
    // for the check alike; Git for Windows can follow it by other rules.
    let (checkout, entry) = next();
    link_directory(manager.common_git_dir(), &checkout.join("link"));
    let way = Path::new("link")
        .join("worktrees")
        .join(entry.file_name().expect("an entry has a name"));
    fs::write(
        checkout.join(".git"),
        format!("gitdir: {}\n", as_git_writes_it(&way)),
    )
    .expect("the entry by way of a link");
    constructions.push(RegistrationConstruction {
        label: "a link on the way to the store",
        checkout,
        expected: if cfg!(windows) {
            Err(READ_OTHERWISE)
        } else {
            Ok(())
        },
    });

    #[cfg(windows)]
    {
        for label in [
            "a drive without its slash",
            "a drive that is no letter",
            "a verbatim path",
            "a way back after a name",
        ] {
            let (checkout, entry) = next();
            let whole = as_git_writes_it(&entry);
            let spelled = match label {
                "a drive without its slash" => whole.replacen(":/", ":", 1),
                "a drive that is no letter" => format!(
                    "1:/../{}",
                    as_git_writes_it(&relative_between(&checkout, &entry))
                ),
                "a verbatim path" => format!("//?/{whole}"),
                _ => format!(
                    "a/../{}",
                    as_git_writes_it(&relative_between(&checkout, &entry))
                ),
            };
            fs::write(checkout.join(".git"), format!("gitdir: {spelled}\n"))
                .expect("a spelling Git for Windows can read as another path");
            constructions.push(RegistrationConstruction {
                label,
                checkout,
                expected: Err(READ_OTHERWISE),
            });
        }
    }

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

/// Make a folder at `link` and turn it into a junction that stores `target` as
/// it is; `mklink` puts `\??\` in front of every target. It needs no privilege.
///
/// # Errors
///
/// What the system answers when it does not make the folder or the junction.
#[cfg(windows)]
pub(crate) fn junction_storing(target: &str, link: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    // Declared here because the manifest enables neither `windows-sys` feature
    // that exports them.
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

    fs::create_dir(link)?;
    let folder = fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(link)?;

    // `REPARSE_DATA_BUFFER` for a mount point, by hand and in native byte
    // order: the tag; the length of all that follows the first eight bytes; two
    // reserved bytes; offset and length of the stored name, then of the shown
    // one, which is empty; both names, each with a NUL after it.
    let name: Vec<u8> = target.encode_utf16().flat_map(u16::to_ne_bytes).collect();
    let length = u16::try_from(name.len()).expect("a short target");
    let mut buffer = Vec::new();
    buffer.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_ne_bytes());
    for field in [length + 12, 0, 0, length, length + 2, 0] {
        buffer.extend_from_slice(&field.to_ne_bytes());
    }
    buffer.extend_from_slice(&name);
    buffer.extend_from_slice(&[0; 4]);
    let size = u32::try_from(buffer.len()).expect("a small buffer");
    let mut returned: u32 = 0;

    // SAFETY: `folder` is open for the whole call, so its handle is valid.
    // `buffer` is initialised and `size` is its whole length, which is all the
    // call reads. The output buffer is null with a length of zero, which this
    // control code allows because it returns no data. `returned` is a live `u32`
    // the call may write to. The `OVERLAPPED` pointer is null, which is right
    // because the handle was not opened with `FILE_FLAG_OVERLAPPED`.
    let set = unsafe {
        DeviceIoControl(
            folder.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            size,
            std::ptr::null_mut(),
            0,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    if set == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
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
// reason (see `observations.rs`): a test's lease waits run on the thread of the test that armed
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

    /// One observation of the child, `waitpid` with `WNOHANG`, as the
    /// kernel answers it: ended with its status, not ended -- running or
    /// stopped -- or the error the call answered, an interruption included.
    /// Nothing is retried here: the caller's loop, and its deadline, decide
    /// whether another observation is made (`PR320-R4-MAIN-001`,
    /// `PR320-R4-REG-002`).
    fn observe(&self) -> std::io::Result<Observed> {
        observe_child(self.pid)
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

/// Take every ambient control over `refs/replace/*` away from `command`'s
/// child, so what the child measures is what the code under test installs.
///
/// Rounds 1 and 2 of PR #271 each shipped a witness that passed without its
/// own fix, through two different controls -- `GIT_NO_REPLACE_OBJECTS` and
/// then `core.useReplaceRefs=false`. This is the enumeration both were
/// missing, applied in one place. It is not closed by construction, so the
/// witnesses that could pass silently also call
/// [`self::replacement::assert_replacement_refs_are_live`], which closes it by measurement.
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

/// The common child-launch door for replacement witnesses, with `challenge` set
/// on the child **after** every ambient control is taken away.
///
/// **Every replacement witness in the crate goes through here** (PR #271,
/// round 4). Rounds 1, 2 and 3 each shipped a witness that could pass without
/// its fix, and each repair reached only the witness a reviewer had named.
///
/// Witnesses that supply extra environment variables call this launcher
/// directly. See [`run_replacement_witness_child`] for the remaining callers
/// and the locations of their ignored helpers.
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
