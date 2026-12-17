#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn darwin_exited_record_decision_accepts_own_exiting_or_zombie_child_and_rejects_every_other_case()
{
    const PID_AS_GROUP: u32 = 424_242;
    const PID: libc::pid_t = PID_AS_GROUP as libc::pid_t;
    const ANOTHER_GROUP: u32 = 4_242;
    // `PROC_FLAG_LP64` from Darwin `<sys/proc_info.h>`: an unrelated flag bit
    // that must never be mistaken for `PROC_FLAG_INEXIT`.
    const UNRELATED_FLAG: u32 = 0x10;

    for (case, pid, before, after, pgid, is_zombie, flags) in [
        (
            "this process's own exited, unreaped zombie with PROC_FLAG_INEXIT",
            PID,
            Ok(true),
            Ok(true),
            PID_AS_GROUP,
            true,
            UNRELATED_FLAG | DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "this process's own exited, unreaped zombie without PROC_FLAG_INEXIT \
             (witnesses the SZOMB arm independently)",
            PID,
            Ok(true),
            Ok(true),
            PID_AS_GROUP,
            true,
            0,
        ),
        (
            "this process's own child mid-teardown in XNU proc_exit() after \
             proc_prepareexit() set P_REF_DEAD and before p_stat = SZOMB",
            PID,
            Ok(false),
            Ok(false),
            PID_AS_GROUP,
            false,
            UNRELATED_FLAG | DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "this process's own child transitioning from proc_exit() teardown to \
             SZOMB during the observation (record observed as SRUN + INEXIT)",
            PID,
            Ok(false),
            Ok(true),
            PID_AS_GROUP,
            false,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "this process's own child reaching SZOMB between exited_before and \
             getpgid",
            PID,
            Ok(false),
            Ok(true),
            PID_AS_GROUP,
            true,
            DARWIN_PROC_FLAG_INEXIT,
        ),
    ] {
        assert!(
            darwin_exited_record_leads_own_group(pid, before, after, pgid, is_zombie, flags),
            "{case} must answer true"
        );
    }

    for (case, pid, before, after, pgid, is_zombie, flags) in [
        (
            "a live, non-exiting child of this process with no flags",
            PID,
            Ok(false),
            Ok(false),
            PID_AS_GROUP,
            false,
            0,
        ),
        (
            "a live, non-exiting child carrying only an unrelated pbsi_flags bit",
            PID,
            Ok(false),
            Ok(false),
            PID_AS_GROUP,
            false,
            UNRELATED_FLAG,
        ),
        (
            "this process's own unreaped zombie beside a non-exiting record \
             (witnesses the zombie/inexit check independently of waitid)",
            PID,
            Ok(true),
            Ok(true),
            PID_AS_GROUP,
            false,
            UNRELATED_FLAG,
        ),
        (
            "a zombie of this process that never moved to its own group",
            PID,
            Ok(true),
            Ok(true),
            ANOTHER_GROUP,
            true,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "a mid-exit child of this process that never moved to its own group",
            PID,
            Ok(false),
            Ok(false),
            ANOTHER_GROUP,
            false,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "a live stranger holding a reused pid",
            PID,
            Err(libc::ECHILD),
            Err(libc::ECHILD),
            PID_AS_GROUP,
            false,
            0,
        ),
        (
            "a zombie of some other parent holding a reused pid",
            PID,
            Err(libc::ECHILD),
            Err(libc::ECHILD),
            PID_AS_GROUP,
            true,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "a mid-exit process of some other parent holding a reused pid",
            PID,
            Err(libc::ECHILD),
            Err(libc::ECHILD),
            PID_AS_GROUP,
            false,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "not our child before the look alone (witnesses exited_before guard \
             independently of exited_after)",
            PID,
            Err(libc::ECHILD),
            Ok(true),
            PID_AS_GROUP,
            true,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "a zombie reaped mid-observation (witnesses exited_after guard \
             independently of exited_before)",
            PID,
            Ok(true),
            Err(libc::ECHILD),
            PID_AS_GROUP,
            true,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "a mid-exit child reaped mid-observation",
            PID,
            Ok(false),
            Err(libc::ECHILD),
            PID_AS_GROUP,
            false,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "a non-monotonic zombie-to-running bracket (reaped and pid reused by \
             a new direct child)",
            PID,
            Ok(true),
            Ok(false),
            PID_AS_GROUP,
            true,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "an unrepresentable negative pid even if pgid matches its bit cast",
            -1,
            Ok(true),
            Ok(true),
            u32::MAX,
            true,
            DARWIN_PROC_FLAG_INEXIT,
        ),
        (
            "pid zero even if pgid is also zero",
            0,
            Ok(true),
            Ok(true),
            0,
            true,
            DARWIN_PROC_FLAG_INEXIT,
        ),
    ] {
        assert!(
            !darwin_exited_record_leads_own_group(pid, before, after, pgid, is_zombie, flags),
            "{case} must answer false"
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn only_this_processs_own_zombie_answers_for_its_group_after_an_esrch() {
    const PID_AS_GROUP: u32 = 424_242;
    const PID: libc::pid_t = PID_AS_GROUP as libc::pid_t;
    const ANOTHER_GROUP: u32 = 4_242;
    const UNRELATED_FLAG: u32 = 0x10;

    let after_esrch = |exited_before: Result<bool, i32>,
                       exited_after: Result<bool, i32>,
                       zombie_group: Result<ZombieGroupAnswer, i32>| {
        GroupObservation {
            pid: PID,
            exited_before,
            group: Err(libc::ESRCH),
            zombie_group,
            exited_after,
        }
    };
    let own_group = |status: u32, flags: u32| {
        Ok(ZombieGroupAnswer {
            pgid: PID_AS_GROUP,
            status,
            flags,
        })
    };

    for (case, observation) in [
        (
            "this process's own exited, unreaped zombie carrying PROC_FLAG_INEXIT",
            after_esrch(
                Ok(true),
                Ok(true),
                own_group(libc::SZOMB, UNRELATED_FLAG | DARWIN_PROC_FLAG_INEXIT),
            ),
        ),
        (
            "this process's own exited, unreaped zombie without PROC_FLAG_INEXIT",
            after_esrch(Ok(true), Ok(true), own_group(libc::SZOMB, 0)),
        ),
        (
            "this process's own child mid-teardown in XNU proc_exit() (status SRUN \
             with PROC_FLAG_INEXIT after proc_prepareexit() set P_REF_DEAD)",
            after_esrch(
                Ok(false),
                Ok(false),
                own_group(libc::SRUN, UNRELATED_FLAG | DARWIN_PROC_FLAG_INEXIT),
            ),
        ),
        (
            "this process's own child transitioning to SZOMB mid-observation",
            after_esrch(
                Ok(false),
                Ok(true),
                own_group(libc::SRUN, DARWIN_PROC_FLAG_INEXIT),
            ),
        ),
        (
            "this process's own child already SZOMB by proc_pidinfo after running at \
             exited_before",
            after_esrch(
                Ok(false),
                Ok(true),
                own_group(libc::SZOMB, DARWIN_PROC_FLAG_INEXIT),
            ),
        ),
    ] {
        assert!(
            observation.leads_own_group(),
            "{case} did not answer for its own group: {observation}"
        );
    }

    for (case, observation) in [
        (
            "a live process holding the pid, which `proc_pidinfo` reaches through \
             `proc_find` before it ever consults the zombie list",
            after_esrch(
                Err(libc::ECHILD),
                Err(libc::ECHILD),
                own_group(libc::SRUN, 0),
            ),
        ),
        (
            "a zombie of some other parent holding the pid",
            after_esrch(
                Err(libc::ECHILD),
                Err(libc::ECHILD),
                own_group(libc::SZOMB, DARWIN_PROC_FLAG_INEXIT),
            ),
        ),
        (
            "a mid-exit process of some other parent holding the pid",
            after_esrch(
                Err(libc::ECHILD),
                Err(libc::ECHILD),
                own_group(libc::SRUN, DARWIN_PROC_FLAG_INEXIT),
            ),
        ),
        (
            "a zombie record that names another group",
            after_esrch(
                Ok(true),
                Ok(true),
                Ok(ZombieGroupAnswer {
                    pgid: ANOTHER_GROUP,
                    status: libc::SZOMB,
                    flags: DARWIN_PROC_FLAG_INEXIT,
                }),
            ),
        ),
        (
            "a mid-exit record that names another group",
            after_esrch(
                Ok(false),
                Ok(false),
                Ok(ZombieGroupAnswer {
                    pgid: ANOTHER_GROUP,
                    status: libc::SRUN,
                    flags: DARWIN_PROC_FLAG_INEXIT,
                }),
            ),
        ),
        (
            "no record at all",
            after_esrch(Ok(true), Ok(true), Err(libc::ESRCH)),
        ),
        (
            "a running, non-exiting child of this process, which `getpgid` would have \
             answered for",
            after_esrch(Ok(false), Ok(false), own_group(libc::SRUN, 0)),
        ),
        (
            "a running, non-exiting child with an unrelated flag bit set",
            after_esrch(Ok(false), Ok(false), own_group(libc::SRUN, UNRELATED_FLAG)),
        ),
        (
            "this process's own unreaped zombie beside a non-exiting record, so the \
             status/flag and waitid conditions bind independently",
            after_esrch(Ok(true), Ok(true), own_group(libc::SRUN, 0)),
        ),
        (
            "a pid not owned by this process before the look",
            after_esrch(
                Err(libc::ECHILD),
                Ok(true),
                own_group(libc::SZOMB, DARWIN_PROC_FLAG_INEXIT),
            ),
        ),
        (
            "a child reaped mid-observation before exited_after",
            after_esrch(
                Ok(true),
                Err(libc::ECHILD),
                own_group(libc::SZOMB, DARWIN_PROC_FLAG_INEXIT),
            ),
        ),
        (
            "a non-monotonic zombie-to-running observation bracket",
            after_esrch(
                Ok(true),
                Ok(false),
                own_group(libc::SZOMB, DARWIN_PROC_FLAG_INEXIT),
            ),
        ),
        (
            "a pid this process never had as a child, with no record",
            after_esrch(Err(libc::ECHILD), Err(libc::ECHILD), Err(libc::ESRCH)),
        ),
    ] {
        assert!(
            !observation.leads_own_group(),
            "{case} answered for its own group: {observation}"
        );
    }

    let refused = GroupObservation {
        pid: PID,
        exited_before: Ok(true),
        group: Err(libc::EPERM),
        zombie_group: own_group(libc::SZOMB, DARWIN_PROC_FLAG_INEXIT),
        exited_after: Ok(true),
    };
    assert!(
        !refused.leads_own_group(),
        "only `ESRCH` falls through to the exited record: {refused}"
    );
}
