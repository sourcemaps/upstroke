#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
#[cfg(target_os = "linux")]
use super::proc_children::children_of;
#[cfg(target_os = "linux")]
use super::pure_builders::IMAGE_ID;
#[cfg(target_os = "linux")]
use std::path::Path;

/// One process of the lease-kill or handoff fixtures, as it was identified
/// when `lease_kill_harness_child` or `handoff_harness_child` (in
/// `exec/tests.rs`) first found it: its pid, its start time (the clock ticks
/// `/proc/<pid>/stat` records, which a reused pid would not share), its
/// command name, and its process group.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Identified {
    pub(super) pid: libc::pid_t,
    pub(super) start: u64,
    pub(super) comm: String,
    pub(super) pgrp: libc::pid_t,
}

/// One `/proc/<pid>/stat` snapshot: the process's identity, its state letter,
/// and its virtual memory size in bytes (`vsize`, field 23). Every live
/// user-space process has `vsize > 0`; inside Linux `do_exit()`, `exit_mm()`
/// detaches `tsk->mm` (`vsize == 0`) strictly before `exit_files()` closes
/// open descriptors (releasing any `flock` hold) and before `exit_notify()`
/// marks the task `'Z'`.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProcStat {
    pub(super) id: Identified,
    pub(super) state: char,
    pub(super) vsize: u64,
}

/// `/proc/<pid>/stat` of a process that `lease_kill_harness_child` or
/// `handoff_harness_child` (in `exec/tests.rs`) found through its own
/// children lists, or one the kernel named ended: its identity, its state
/// letter, and its `vsize`. A zombie keeps its record, start time included,
/// until collected.
#[cfg(target_os = "linux")]
pub(super) fn stat_of(pid: libc::pid_t) -> Result<ProcStat, String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map_err(|error| format!("/proc/{pid}/stat: {error}"))?;
    parse_proc_stat(pid, &stat)
}

#[cfg(target_os = "linux")]
fn parse_proc_stat(pid: libc::pid_t, stat: &str) -> Result<ProcStat, String> {
    let open = stat
        .find('(')
        .ok_or_else(|| format!("/proc/{pid}/stat: no `(`"))?;
    let (comm, rest) = stat
        .get(open + 1..)
        .and_then(|after| after.rsplit_once(')'))
        .ok_or_else(|| format!("/proc/{pid}/stat: no `)`"))?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After the command: state(0) ppid(1) pgrp(2) ... starttime(19) vsize(20).
    let field = |index: usize| {
        fields
            .get(index)
            .copied()
            .ok_or_else(|| format!("/proc/{pid}/stat: field {index} is missing"))
    };
    let state = field(0)?.chars().next().unwrap_or('?');
    let pgrp = field(2)?
        .parse::<libc::pid_t>()
        .map_err(|error| format!("/proc/{pid}/stat: pgrp: {error}"))?;
    let start = field(19)?
        .parse::<u64>()
        .map_err(|error| format!("/proc/{pid}/stat: starttime: {error}"))?;
    let vsize = field(20)?
        .parse::<u64>()
        .map_err(|error| format!("/proc/{pid}/stat: vsize: {error}"))?;
    Ok(ProcStat {
        id: Identified {
            pid,
            start,
            comm: comm.to_owned(),
            pgrp,
        },
        state,
        vsize,
    })
}

/// What is established about a process that `lease_kill_harness_child` or
/// `handoff_harness_child` (in `exec/tests.rs`) identified. Only
/// [`Observed::Live`] is a positive premise of liveness; [`Observed::Ended`]
/// is an owned fact that the process reached zombie/dead or was collected;
/// [`Observed::Exiting`] is the Linux kernel `do_exit()` window after
/// `exit_mm()` (`vsize == 0`) and `exit_files()` (which releases `flock`
/// holds) and before `exit_notify()` marks the task `'Z'`;
/// [`Observed::Unknown`] is none of these and fails closed.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Observed {
    /// Its pid answers the start time it was identified with, with a live
    /// user-space address space (`vsize > 0`) and a state that is neither
    /// zombie nor dead.
    Live,
    /// Its pid answers the start time it was identified with, is not yet
    /// zombie or dead, and has already released its user-space address space
    /// (`vsize == 0`): Linux `do_exit()` has run `exit_mm()` and cannot return
    /// to user space, even though `exit_notify()` has not yet marked it `'Z'`.
    Exiting(String),
    /// Its ending is an owned fact: `lease_kill_harness_child` or
    /// `handoff_harness_child` (via `OwnedDescendants` in `exec/tests.rs`)
    /// collected it with that identity, or it has exited (a zombie answering
    /// that identity) and waits for that harness to collect it.
    Ended(String),
    /// Nothing establishes any of the above: an observation that could not be
    /// read, or a pid now naming another process.
    Unknown(String),
}

#[cfg(target_os = "linux")]
pub(super) fn classify_stat(who: &Identified, stat: Result<ProcStat, String>) -> Observed {
    match stat {
        Ok(now) if now.id.start == who.start && matches!(now.state, 'Z' | 'X') => Observed::Ended(
            format!("exited (state {}) and not yet collected", now.state),
        ),
        Ok(now) if now.id.start == who.start && now.vsize == 0 => Observed::Exiting(format!(
            "exiting in kernel (state {}, mm released) and not yet zombie",
            now.state
        )),
        Ok(now) if now.id.start == who.start => Observed::Live,
        Ok(now) => Observed::Unknown(format!(
            "pid {} now names another process: {} started at {} (state {})",
            who.pid, now.id.comm, now.id.start, now.state
        )),
        Err(error) => Observed::Unknown(error),
    }
}

#[cfg(target_os = "linux")]
pub(super) fn a_proc_stat_parser_reads_comm_pgrp_starttime_and_vsize_across_parentheses() {
    let synthetic = "4242 (upstroke (attach) 1) R 100 4242 100 0 -1 4194368 \
                     0 0 0 0 0 0 0 0 20 0 1 0 987654 18780160 2560";
    let parsed = parse_proc_stat(4242, synthetic).expect("a complete synthetic stat line");
    assert_eq!(parsed.id.pid, 4242);
    assert_eq!(parsed.id.comm, "upstroke (attach) 1");
    assert_eq!(parsed.id.pgrp, 4242);
    assert_eq!(parsed.id.start, 987_654);
    assert_eq!(parsed.state, 'R');
    assert_eq!(parsed.vsize, 18_780_160);

    let missing_vsize = "4242 (upstroke-attach) R 100 4242 100 0 -1 4194368 \
                         0 0 0 0 0 0 0 0 20 0 1 0 987654";
    assert!(
        parse_proc_stat(4242, missing_vsize)
            .expect_err("a stat line without vsize fails")
            .contains("field 20 is missing")
    );

    let self_pid = libc::pid_t::try_from(std::process::id()).expect("current pid fits pid_t");
    let self_stat = stat_of(self_pid).expect("current process /proc/pid/stat");
    assert!(
        self_stat.vsize > 0,
        "a live user-space process has a nonzero virtual address space: {self_stat:?}"
    );
    assert_eq!(
        classify_stat(&self_stat.id, Ok(self_stat.clone())),
        Observed::Live
    );
}

#[cfg(target_os = "linux")]
pub(super) fn a_covered_process_is_exiting_not_live_once_linux_do_exit_releases_its_mm() {
    let who = Identified {
        pid: 93117,
        start: 123_456,
        comm: "upstroke-attach".to_owned(),
        pgrp: 93117,
    };
    let stat_with = |start, state, vsize| {
        Ok(ProcStat {
            id: Identified {
                start,
                ..who.clone()
            },
            state,
            vsize,
        })
    };

    assert_eq!(
        classify_stat(&who, stat_with(123_456, 'S', 18_780_160)),
        Observed::Live,
        "a process with a live mm and non-zombie state is Live"
    );
    assert!(
        matches!(
            classify_stat(&who, stat_with(123_456, 'R', 0)),
            Observed::Exiting(_)
        ),
        "a process in Linux do_exit() after exit_mm() (vsize == 0) and before exit_notify() \
         ('Z') is Exiting, not Live"
    );
    assert!(
        matches!(
            classify_stat(&who, stat_with(123_456, 'Z', 0)),
            Observed::Ended(_)
        ),
        "a zombie stays Ended even though its vsize is also 0"
    );
    assert!(
        matches!(
            classify_stat(&who, stat_with(123_456, 'X', 0)),
            Observed::Ended(_)
        ),
        "a dead task stays Ended"
    );
    assert!(
        matches!(
            classify_stat(&who, stat_with(999_999, 'R', 0)),
            Observed::Unknown(_)
        ),
        "a reused pid with a different start time fails closed as Unknown even if vsize == 0"
    );
    assert!(
        matches!(
            classify_stat(&who, Err("read error".to_owned())),
            Observed::Unknown(_)
        ),
        "an unreadable stat fails closed as Unknown"
    );
}

/// The pids written at `path`, once it is there: possibly none.
#[cfg(target_os = "linux")]
pub(super) fn pids_at(path: &Path) -> Option<Vec<libc::pid_t>> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(
        text.split_whitespace()
            .filter_map(|pid| pid.parse().ok())
            .collect(),
    )
}

/// Every candidate for the command reaper that registered the paused
/// `helper`'s process group, each paired with the group anchor it forked into
/// that group: a child of the coordinator (`forks`) that is neither the helper
/// nor a member of the helper's group, and a child of that candidate's own in
/// the helper's group that is not the helper. The helper is never its own
/// candidate: until it execs its `sleep`, the stub's `mv` that publishes its
/// acknowledgement is a child of the helper in the helper's group. Each is
/// identified by pid and start time; the caller requires exactly one.
#[cfg(target_os = "linux")]
pub(super) fn helper_reaper_candidates(
    helper: libc::pid_t,
    forks: &[libc::pid_t],
) -> Vec<(Identified, Identified)> {
    let mut candidates = Vec::new();
    for fork in forks.iter().copied().filter(|fork| *fork != helper) {
        let Ok(reaper) = stat_of(fork).map(|stat| stat.id) else {
            continue;
        };
        if reaper.pgrp == helper {
            continue;
        }
        candidates.extend(
            children_of(&fork.to_string())
                .unwrap_or_default()
                .into_iter()
                .filter(|anchor| *anchor != helper)
                .filter_map(|anchor| stat_of(anchor).ok().map(|stat| stat.id))
                .filter(|anchor| anchor.pgrp == helper)
                .map(|anchor| (reaper.clone(), anchor)),
        );
    }
    candidates
}

/// A stateful `docker` the killed coordinator's runner, its container-label
/// backstop and the contender's real startup census all share, so that every
/// one of them sees the same containers. Each call is appended to
/// `$UPSTROKE_TEST_HANDOFF_STATE/calls` as its caller's pid (`$PPID`) and its
/// arguments, so the harness can attribute each removal to its owner. `create`
/// records the container's labels under `containers/<name>`; `ps` answers the
/// backstop's `--quiet` listing with names, an observation by `name=` with its
/// state, and the census's labelled listing with the six fields its format
/// asks for, each filtered on every `label=` it is given; `rm` removes the
/// record; every other verb succeeds with nothing to say.
#[cfg(target_os = "linux")]
pub(super) fn handoff_stub() -> String {
    format!(
        "#!/bin/sh\n\
         state=\"$UPSTROKE_TEST_HANDOFF_STATE\"\n\
         printf '%s %s\\n' \"$PPID\" \"$*\" >> \"$state/calls\"\n\
         case \"$1\" in\n\
         create)\n\
         \x20 name=''; labels=''; previous=''\n\
         \x20 for argument in \"$@\"; do\n\
         \x20   case \"$previous\" in\n\
         \x20     --name) name=\"$argument\" ;;\n\
         \x20     --label) labels=\"$labels$argument\n\"\n\
         \x20   esac\n\
         \x20   previous=\"$argument\"\n\
         \x20 done\n\
         \x20 printf '%s' \"$labels\" > \"$state/containers/$name\"\n\
         \x20 printf '%s\\n' \"$name\" ;;\n\
         container)\n\
         \x20 case \"$*\" in\n\
         \x20   *'{{{{.Image}}}}'*) printf '%s\\n' '{IMAGE_ID}' ;;\n\
         \x20 esac ;;\n\
         ps)\n\
         \x20 quiet=''; named=''; labelled=''; previous=''\n\
         \x20 for argument in \"$@\"; do\n\
         \x20   [ \"$argument\" = --quiet ] && quiet=yes\n\
         \x20   if [ \"$previous\" = --filter ]; then\n\
         \x20     case \"$argument\" in\n\
         \x20       name=*) named=\"${{argument#name=}}\" ;;\n\
         \x20       label=*) labelled=\"$labelled ${{argument#label=}}\" ;;\n\
         \x20     esac\n\
         \x20   fi\n\
         \x20   previous=\"$argument\"\n\
         \x20 done\n\
         \x20 for record in \"$state\"/containers/*; do\n\
         \x20   [ -f \"$record\" ] || continue\n\
         \x20   name=$(basename \"$record\")\n\
         \x20   [ -n \"$named\" ] && [ \"$name\" != \"$named\" ] && continue\n\
         \x20   selected=yes\n\
         \x20   for label in $labelled; do grep -qxF \"$label\" \"$record\" || selected=''; done\n\
         \x20   [ -n \"$selected\" ] || continue\n\
         \x20   if [ -n \"$quiet\" ]; then printf '%s\\n' \"$name\"\n\
         \x20   elif [ -n \"$named\" ]; then printf '%s\\037created\\n' \"$name\"\n\
         \x20   else\n\
         \x20     value() {{ sed -n \"s/^$1=//p\" \"$record\" | head -n 1; }}\n\
         \x20     printf '%s\\037%s\\037%s\\037%s\\037%s\\037%s\\n' \"$name\" \
         \"$(value upstroke.private_root)\" \"$(value upstroke.run)\" \
         \"$(value upstroke.run_dir)\" \"$(value upstroke.incarnation)\" \
         \"$(value upstroke.invocation)\"\n\
         \x20   fi\n\
         \x20 done ;;\n\
         rm)\n\
         \x20 for argument in \"$@\"; do\n\
         \x20   case \"$argument\" in rm|-*) ;; *) rm -f \"$state/containers/$argument\" ;; esac\n\
         \x20 done ;;\n\
         *) ;;\n\
         esac\n\
         exit 0\n"
    )
}

/// Whether the backstop has reached `point` of its ending: it writes one byte to
/// the point's arrival file, which the harness created empty to arm the point.
#[cfg(target_os = "linux")]
pub(super) fn arrived_at(gate: &Path, point: &str) -> bool {
    std::fs::metadata(format!("{}.{point}.arrived", gate.display()))
        .is_ok_and(|metadata| metadata.len() > 0)
}

/// The calls the stub recorded from `pid`, each as its arguments.
#[cfg(target_os = "linux")]
pub(super) fn calls_of(state: &Path, pid: libc::pid_t) -> Vec<String> {
    let prefix = format!("{pid} ");
    std::fs::read_to_string(state.join("calls"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix).map(str::to_owned))
        .collect()
}

/// The containers the stub's state holds, by name.
#[cfg(target_os = "linux")]
pub(super) fn stub_containers(state: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(state.join("containers"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}
