#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
#[cfg(target_os = "linux")]
use std::collections::BTreeSet;
#[cfg(target_os = "linux")]
use std::path::Path;

/// The children of `pid`, read from the children list of each of its tasks
/// (`/proc/<pid>/task/<tid>/children`). An unreadable list is an error, never
/// an answer of "no children"; and a list read empty is discovery only, never
/// evidence that no child remains.
#[cfg(target_os = "linux")]
pub(super) fn children_of(pid: &str) -> Result<Vec<libc::pid_t>, String> {
    let task_dir = Path::new("/proc").join(pid).join("task");
    let gone = |error: &std::io::Error| {
        error.kind() == std::io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
    };
    children_in_passes(
        || {
            // A task is its id and its start time, since ids are reused. The
            // start time is the twentieth field after the command, which
            // closes at the last `)`. A task whose `stat` is gone is left out.
            let mut listed = BTreeSet::new();
            for task in std::fs::read_dir(&task_dir)? {
                let id = task?.file_name();
                let stat = task_dir.join(&id).join("stat");
                let text = match std::fs::read_to_string(&stat) {
                    Ok(text) => text,
                    Err(error) if gone(&error) => continue,
                    Err(error) => return Err(error),
                };
                let start = text
                    .rsplit_once(')')
                    .and_then(|(_, rest)| rest.split_whitespace().nth(19))
                    .ok_or_else(|| {
                        std::io::Error::other(format!("{}: no starttime field", stat.display()))
                    })?
                    .parse::<u64>()
                    .map_err(|error| {
                        std::io::Error::other(format!("{}: starttime: {error}", stat.display()))
                    })?;
                listed.insert((id, start));
            }
            Ok(listed)
        },
        |(task, _): &(std::ffi::OsString, u64)| {
            std::fs::read_to_string(task_dir.join(task).join("children"))
        },
        |(task, _): &(std::ffi::OsString, u64)| {
            // The state is the first field after the command, which closes at
            // the last `)`. A zombie (`Z`) or dead (`X`, `x`) task is ending,
            // and so is one whose `stat` is gone.
            let stat = task_dir.join(task).join("stat");
            match std::fs::read_to_string(&stat) {
                Ok(text) => {
                    let state = text
                        .rsplit_once(')')
                        .and_then(|(_, rest)| rest.split_whitespace().next())
                        .ok_or_else(|| {
                            std::io::Error::other(format!("{}: no state field", stat.display()))
                        })?;
                    Ok(!matches!(state, "Z" | "X" | "x"))
                }
                Err(error) if gone(&error) => Ok(false),
                Err(error) => Err(error),
            }
        },
        std::thread::sleep,
    )
    .map_err(|error| format!("{}: {error}", task_dir.display()))
}

/// The rule of [`children_of`], with its readers passed in as testable hooks.
#[cfg(target_os = "linux")]
fn children_in_passes<T: Ord + std::fmt::Debug>(
    mut list_tasks: impl FnMut() -> std::io::Result<BTreeSet<T>>,
    mut read_children: impl FnMut(&T) -> std::io::Result<String>,
    mut running_normally: impl FnMut(&T) -> std::io::Result<bool>,
    mut pause: impl FnMut(std::time::Duration),
) -> Result<Vec<libc::pid_t>, String> {
    const PASSES: usize = 5;
    // The pause before the second pass, the third, the fourth and the fifth:
    // growing, so that the passes span long enough for a thread that is
    // ending, and still listed in its dead state, to be released.
    const PAUSES: [std::time::Duration; PASSES - 1] = [
        std::time::Duration::from_millis(1),
        std::time::Duration::from_millis(5),
        std::time::Duration::from_millis(20),
        std::time::Duration::from_millis(50),
    ];
    let mut last = String::new();
    for pass in 0..PASSES {
        if let Some(wait) = pass.checked_sub(1).and_then(|before| PAUSES.get(before)) {
            pause(*wait);
        }
        let before = list_tasks().map_err(|error| error.to_string())?;
        let mut children = Vec::new();
        let mut changed = Vec::new();
        for task in &before {
            match read_children(task) {
                Ok(text) => {
                    for child in text.split_whitespace() {
                        let pid = child.parse::<libc::pid_t>().map_err(|error| {
                            format!("the children list of task {task:?}: {child}: {error}")
                        })?;
                        children.push(pid);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    changed.push(format!(
                        "the children list of task {task:?} was not found ({error})"
                    ));
                }
                Err(error) => return Err(format!("the children list of task {task:?}: {error}")),
            }
        }
        for task in &before {
            match running_normally(task) {
                Ok(true) => {}
                Ok(false) => changed.push(format!(
                    "task {task:?} was not running normally after the reads"
                )),
                Err(error) => return Err(format!("the state of task {task:?}: {error}")),
            }
        }
        let after = list_tasks().map_err(|error| error.to_string())?;
        if after != before {
            changed.push(format!(
                "the tasks listed after the reads, {after:?}, were not those listed before them, \
                 {before:?}"
            ));
        }
        if changed.is_empty() {
            children.sort_unstable();
            children.dedup();
            return Ok(children);
        }
        last = changed.join(", and ");
    }
    Err(format!(
        "none of {PASSES} passes over the tasks counted; in the last, {last}"
    ))
}

#[cfg(target_os = "linux")]
pub(super) fn an_engines_children_are_not_lost_when_a_task_ends_after_its_list_was_opened() {
    // B ends after its list was opened and hands its child to A, already read.
    let mut listings = [
        BTreeSet::from(["A", "B"]),
        BTreeSet::from(["A"]),
        BTreeSet::from(["A"]),
        BTreeSet::from(["A"]),
    ]
    .into_iter();
    let mut reads = [("A", ""), ("B", ""), ("A", "4242 ")].into_iter();
    let mut listed = 0;
    let answer = children_in_passes(
        || {
            listed += 1;
            listings
                .next()
                .ok_or_else(|| std::io::Error::other("no listing is scripted"))
        },
        |task| {
            let (expected, list) = reads.next().expect("a read the script holds");
            assert_eq!(*task, expected, "the reads follow the listed tasks");
            Ok(list.to_owned())
        },
        |_| Ok(true),
        |_| {},
    );
    assert_eq!(
        answer,
        Ok(vec![4242]),
        "the child B handed to A is found by a second pass, not lost to a first pass that read \
         B's list empty after B ended"
    );
    assert_eq!(
        listed, 4,
        "two passes, each listing the tasks before and after its reads"
    );
    assert_eq!(reads.next(), None, "every scripted read was made");
}

#[cfg(target_os = "linux")]
pub(super) fn an_engines_children_are_not_lost_when_a_task_id_is_reused_between_the_listings() {
    // B ends after its list was opened and hands its child to A, already read;
    // a new thread takes B's id, with a new start time, before the second
    // listing. Its state, read through the id, is running.
    let mut listings = [
        BTreeSet::from([("A", 1), ("B", 1)]),
        BTreeSet::from([("A", 1), ("B", 2)]),
        BTreeSet::from([("A", 1), ("B", 2)]),
        BTreeSet::from([("A", 1), ("B", 2)]),
    ]
    .into_iter();
    let mut reads = [
        (("A", 1), ""),
        (("B", 1), ""),
        (("A", 1), "4242 "),
        (("B", 2), ""),
    ]
    .into_iter();
    let mut listed = 0;
    let answer = children_in_passes(
        || {
            listed += 1;
            listings
                .next()
                .ok_or_else(|| std::io::Error::other("no listing is scripted"))
        },
        |task| {
            let (expected, list) = reads.next().expect("a read the script holds");
            assert_eq!(*task, expected, "the reads follow the listed tasks");
            Ok(list.to_owned())
        },
        |_| Ok(true),
        |_| {},
    );
    assert_eq!(
        answer,
        Ok(vec![4242]),
        "the child B handed to A is found by a second pass, not lost to a first pass whose two \
         listings held the same task ids, B's taken by a new thread"
    );
    assert_eq!(
        listed, 4,
        "two passes, each listing the tasks before and after its reads"
    );
    assert_eq!(reads.next(), None, "every scripted read was made");
}

#[cfg(target_os = "linux")]
pub(super) fn an_engines_children_are_not_lost_when_a_task_still_listed_is_ending() {
    // B is in both listings of the first pass, but begins to end after its
    // list was read empty and hands its child to A, already read.
    let events = std::cell::RefCell::new(Vec::new());
    let mut listings = [
        BTreeSet::from(["A", "B"]),
        BTreeSet::from(["A", "B"]),
        BTreeSet::from(["A"]),
        BTreeSet::from(["A"]),
    ]
    .into_iter();
    let mut reads = [("A", ""), ("B", ""), ("A", "4242 ")].into_iter();
    let mut states = [("A", true), ("B", false), ("A", true)].into_iter();
    let answer = children_in_passes(
        || {
            events.borrow_mut().push("list".to_owned());
            listings
                .next()
                .ok_or_else(|| std::io::Error::other("no listing is scripted"))
        },
        |task| {
            events.borrow_mut().push(format!("read {task}"));
            let (expected, list) = reads.next().expect("a read the script holds");
            assert_eq!(*task, expected, "the reads follow the listed tasks");
            Ok(list.to_owned())
        },
        |task| {
            events.borrow_mut().push(format!("state {task}"));
            let (expected, running) = states.next().expect("a state the script holds");
            assert_eq!(*task, expected, "the states asked follow the listed tasks");
            Ok(running)
        },
        |_| {},
    );
    assert_eq!(
        answer,
        Ok(vec![4242]),
        "the child B handed to A is found by a second pass, not lost to a first pass whose two \
         listings agreed while B was ending"
    );
    assert_eq!(
        events.into_inner(),
        [
            "list", "read A", "read B", "state A", "state B", "list", "list", "read A", "state A",
            "list",
        ],
        "two passes, each asking every listed task's state after its reads and before its second \
         listing"
    );
}

#[cfg(target_os = "linux")]
pub(super) fn an_engines_children_are_found_after_pauses_when_a_task_stays_listed_while_ending() {
    // B has handed its child to A and stays listed, ending, for three passes;
    // on the fourth it is gone and the child is in A's list.
    let events = std::cell::RefCell::new(Vec::new());
    let mut pauses = Vec::new();
    let ending = || BTreeSet::from(["A", "B"]);
    let mut listings = [
        ending(),
        ending(),
        ending(),
        ending(),
        ending(),
        ending(),
        BTreeSet::from(["A"]),
        BTreeSet::from(["A"]),
    ]
    .into_iter();
    let mut reads = [
        ("A", ""),
        ("B", ""),
        ("A", ""),
        ("B", ""),
        ("A", ""),
        ("B", ""),
        ("A", "4242 "),
    ]
    .into_iter();
    let mut states = [
        ("A", true),
        ("B", false),
        ("A", true),
        ("B", false),
        ("A", true),
        ("B", false),
        ("A", true),
    ]
    .into_iter();
    let answer = children_in_passes(
        || {
            events.borrow_mut().push("list".to_owned());
            listings
                .next()
                .ok_or_else(|| std::io::Error::other("no listing is scripted"))
        },
        |task| {
            events.borrow_mut().push(format!("read {task}"));
            let (expected, list) = reads.next().expect("a read the script holds");
            assert_eq!(*task, expected, "the reads follow the listed tasks");
            Ok(list.to_owned())
        },
        |task| {
            events.borrow_mut().push(format!("state {task}"));
            let (expected, running) = states.next().expect("a state the script holds");
            assert_eq!(*task, expected, "the states asked follow the listed tasks");
            Ok(running)
        },
        |wait| {
            events.borrow_mut().push("pause".to_owned());
            pauses.push(wait);
        },
    );
    assert_eq!(
        pauses,
        [
            std::time::Duration::from_millis(1),
            std::time::Duration::from_millis(5),
            std::time::Duration::from_millis(20),
        ],
        "a pause after each of the three discarded passes, each longer than the one before"
    );
    assert_eq!(
        answer,
        Ok(vec![4242]),
        "the child B handed to A is found by the fourth pass, made after B, ending through three \
         passes, was released"
    );
    let pass_with_b_ending = [
        "list", "read A", "read B", "state A", "state B", "list", "pause",
    ];
    let mut expected = pass_with_b_ending.repeat(3);
    expected.extend(["list", "read A", "state A", "list"]);
    assert_eq!(
        events.into_inner(),
        expected,
        "three passes discarded for B ending, each followed by a pause, then a fourth that counts"
    );
    assert_eq!(listings.next(), None, "every scripted listing was made");
    assert_eq!(reads.next(), None, "every scripted read was made");
    assert_eq!(states.next(), None, "every scripted state was asked");
}

#[cfg(target_os = "linux")]
pub(super) fn an_engines_children_are_read_in_another_pass_when_a_list_is_not_found() {
    // The listings agree, so the not-found read alone discards the first pass.
    let mut listings = [
        BTreeSet::from(["A", "B"]),
        BTreeSet::from(["A", "B"]),
        BTreeSet::from(["A"]),
        BTreeSet::from(["A"]),
    ]
    .into_iter();
    let mut reads = [("A", Some("7 ")), ("B", None), ("A", Some("8 "))].into_iter();
    let mut listed = 0;
    let answer = children_in_passes(
        || {
            listed += 1;
            listings
                .next()
                .ok_or_else(|| std::io::Error::other("no listing is scripted"))
        },
        |task| {
            let (expected, list) = reads.next().expect("a read the script holds");
            assert_eq!(*task, expected, "the reads follow the listed tasks");
            list.map(str::to_owned)
                .ok_or_else(|| std::io::ErrorKind::NotFound.into())
        },
        |_| Ok(true),
        |_| {},
    );
    assert_eq!(
        answer,
        Ok(vec![8]),
        "a pass in which B's list was not found is discarded whole, its read of A included, and \
         the next pass's answer is returned"
    );
    assert_eq!(
        listed, 4,
        "two passes, each listing the tasks before and after its reads"
    );
    assert_eq!(reads.next(), None, "every scripted read was made");
}

#[cfg(target_os = "linux")]
pub(super) fn an_engines_tasks_that_change_under_every_pass_end_in_an_error_after_five_passes() {
    let mut listed = 0;
    let mut pauses = Vec::new();
    let answer = children_in_passes(
        || {
            listed += 1;
            if listed > 10 {
                return Err(std::io::Error::other("a listing after the fifth pass"));
            }
            Ok(BTreeSet::from([listed]))
        },
        |_| Ok("4242 ".to_owned()),
        |_| Ok(true),
        |wait| pauses.push(wait),
    );
    assert_eq!(
        answer,
        Err(
            "none of 5 passes over the tasks counted; in the last, the tasks listed after the \
             reads, {10}, were not those listed before them, {9}"
                .to_owned()
        ),
        "tasks that change under every pass end in an error that says what changed in the last \
         pass, never in the children its reads found"
    );
    assert_eq!(
        listed, 10,
        "five passes, each listing the tasks before and after its reads"
    );
    assert_eq!(
        pauses,
        [
            std::time::Duration::from_millis(1),
            std::time::Duration::from_millis(5),
            std::time::Duration::from_millis(20),
            std::time::Duration::from_millis(50),
        ],
        "a growing pause between each pass and the next, and none after the fifth"
    );
}
