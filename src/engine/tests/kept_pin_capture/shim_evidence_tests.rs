#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

#[cfg(unix)]
use super::shapes_and_children::ChildEngine;
#[cfg(unix)]
use super::shim_evidence::{
    EVIDENCE_HEAD, EVIDENCE_TAIL, EVIDENCE_TEXT, evidence_at, evidence_parent, push_capped,
    read_window, unfired_evidence,
};
#[cfg(unix)]
use super::*;

#[cfg(unix)]
fn evidence_fixture(tag: &str) -> (ScratchTree, GitShim, ChildEngine) {
    let tree = temp_engine_scratch(tag);
    let dir = tree.path().join("t-shim");
    let log = dir.join("calls.log");
    let shim = GitShim { dir, log };
    let child = ChildEngine {
        report: tree.path().join("t.report"),
        log: tree.path().join("t.log"),
    };
    (tree, shim, child)
}

#[cfg(unix)]
#[track_caller]
fn assert_observed(evidence: &str, path: &Path, observation: &str) {
    let line = format!("  {path:?}: {observation}");
    assert!(
        evidence.split('\n').any(|seen| seen == line),
        "{line}\nis not a line of:{evidence}"
    );
}

#[cfg(unix)]
#[track_caller]
fn assert_observed_starting(evidence: &str, path: &Path, prefix: &str) {
    let start = format!("  {path:?}: {prefix}");
    assert!(
        evidence.split('\n').any(|seen| seen.starts_with(&start)),
        "{start}\nbegins no line of:{evidence}"
    );
}

#[cfg(unix)]
fn refused_with(result: &Result<String, String>, prefix: &str) -> bool {
    matches!(result, Err(refusal) if refusal.starts_with(prefix))
}

#[cfg(unix)]
fn is_regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

#[cfg(unix)]
const FIFO_WAIT: Duration = Duration::from_secs(60);

// The protocol of a FIFO control's worker, stated at its site as §10 and §13 require. The calling
// test owns the worker's `JoinHandle` from the spawn to the join, and the descriptor that releases
// it; the worker owns what `work` moves into it, and its value or its panic reaches the caller
// through `join` alone. No early return lies between the spawn and the join, so the handle is not
// dropped unjoined. The mechanism is timed polls of `is_finished`, one every 5 ms; a join only
// once a poll has observed the worker finished; a release opened before the second poll; and an
// abort if the second poll expires. A worker observed finished within `wait` is joined and its
// value returned. One not observed finished is taken as waiting, which is what the control exists
// to catch, even if it finishes as that poll ends: with its id kept from the spawn, `fifo` is
// opened for reading and writing, which gives an open waiting on the FIFO for a writer the writer
// it waits for, and with that descriptor held the second poll gives the worker `FIFO_WAIT` more;
// one observed finished then is joined and reported as `Err`, with its id, the descriptor and its
// late value. A panic in the worker is resumed in the caller wherever it is joined. If the second
// poll expires, the worker is neither joined nor detached: the process aborts. What the polls do
// not bound: `is_finished` can answer true before the thread's teardown is complete, so a join is
// expected to return quickly but has no deadline of its own, and neither has the release open,
// which is expected not to wait on a FIFO, on Linux as fifo(7) documents and on macOS as XNU's
// source reads, though no native macOS run has shown it yet. The polls bound their own waits, not
// every wall-clock path, and no test here executes the abort.
#[cfg(unix)]
fn fifo_bounded<T: std::fmt::Debug + Send + 'static>(
    fifo: &Path,
    wait: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let worker = std::thread::Builder::new()
        .name("fifo-control".to_owned())
        .spawn(work)
        .map_err(|error| format!("no worker: {error}"))?;
    let id = worker.thread().id();
    if finished_within(&worker, wait) {
        return Ok(joined(worker));
    }
    let release = open_fifo_read_write(fifo);
    if !finished_within(&worker, FIFO_WAIT) {
        std::process::abort();
    }
    let late = joined(worker);
    let reported = format!(
        "the worker {id:?} had not returned in {wait:?}; it returned once {fifo:?} was opened \
         ({release:?}), and was joined: {late:?}"
    );
    Err(reported)
}

#[cfg(unix)]
fn finished_within<T>(worker: &std::thread::JoinHandle<T>, wait: Duration) -> bool {
    let start = crate::util::test_ambient::instant_now();
    while !worker.is_finished() {
        if start.elapsed() >= wait {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

#[cfg(unix)]
fn joined<T>(worker: std::thread::JoinHandle<T>) -> T {
    match worker.join() {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

#[cfg(unix)]
pub(super) fn run_the_unfired_evidence_reports_missing_and_unreadable_files_as_such() {
    let (_tree, shim, child) = evidence_fixture("evidence-missing");
    let missing = "NotFound: No such file or directory (os error 2)";
    let gone = format!("not read: {:?}: {missing}", shim.dir);
    let absent = format!("not read: its open: {missing}");
    let evidence = unfired_evidence(&shim, &child, "err\nno marker", &[]);
    assert_observed(&evidence, &shim.dir.join("rule-0.fired"), &gone);
    assert_observed(&evidence, &shim.dir, &absent);
    assert_observed(&evidence, &shim.log, &gone);
    assert_observed(&evidence, &child.log, &absent);
    assert_observed(&evidence, &shim.dir.join("git"), &gone);
    let report = "\n  the child's report, 13 B: 0..13 requested, 13 B read: \"err\\nno marker\"";
    assert!(evidence.contains(report), "{evidence}");

    fs_create_dir(&shim.dir).expect("the shim's directory");
    fs_write(&child.log, "words nobody may read\n").expect("the child's log");
    mode_of(&child.log, 0o000).expect("an unreadable log");
    let binds = fs::File::open(&child.log).is_err();
    assert!(
        binds,
        "prerequisite not met: the mode bit did not bind (root, or CAP_DAC_OVERRIDE)"
    );
    let evidence = unfired_evidence(&shim, &child, "err\nno marker", &[]);
    let denied = "not read: its open: PermissionDenied: Permission denied (os error 13)";
    assert_observed(&evidence, &child.log, denied);
    assert_observed(&evidence, &shim.dir, "a directory, not read");
    assert_observed(&evidence, &shim.dir.join("rule-0.fired"), &absent);
    assert!(!evidence.contains("nobody may read"), "{evidence}");
}

#[cfg(unix)]
pub(super) fn run_the_unfired_evidence_reads_a_large_file_only_in_its_two_windows() {
    let (_tree, shim, child) = evidence_fixture("evidence-large");
    fs_create_dir(&shim.dir).expect("the shim's directory");
    let mut large = b"FIRST".to_vec();
    large.resize((1 << 20) - 4, b'm');
    large.extend_from_slice(b"LAST");
    fs_write(&shim.log, large).expect("a large calls.log");
    let evidence = unfired_evidence(&shim, &child, "ok", &[]);
    let head = format!("FIRST{}", "m".repeat(2043));
    let tail = format!("{}LAST", "m".repeat(6140));
    let read = format!(
        "a regular file, 1048576 B at its open, truncated: 0..2048 requested, 2048 B read: \
         \"{head}\"; 1042432..1048576 requested, 6144 B read: \"{tail}\""
    );
    assert_observed(&evidence, &shim.log, &read);

    let mut file = fs::File::open(&shim.log).expect("the large calls.log");
    let first = read_window(&mut file, 0, u64::from(EVIDENCE_HEAD)).expect("its first window");
    let last = read_window(&mut file, 1042432, u64::from(EVIDENCE_TAIL)).expect("its last one");
    let (head, tail) = (usize::from(EVIDENCE_HEAD), usize::from(EVIDENCE_TAIL));
    assert_eq!((first.len(), first.capacity()), (head, head));
    assert_eq!((last.len(), last.capacity()), (tail, tail));

    let controls = "\u{1}".repeat(1 << 20);
    fs_write(&shim.log, &controls).expect("calls.log, all control bytes");
    fs_write(shim.dir.join("git"), &controls).expect("the script, all control bytes");
    fs_write(&child.log, controls).expect("the child's log, all control bytes");
    let evidence = unfired_evidence(&shim, &child, "ok", &[]);
    let mark = format!("\n  [the evidence stops at its cap, {EVIDENCE_TEXT} B]");
    let size = evidence.len();
    assert!(evidence.ends_with(&mark), "{size} B");
    assert!(size <= EVIDENCE_TEXT, "{size} B");
    assert!(size >= EVIDENCE_TEXT - 3, "{size} B");

    let mut wide = String::new();
    let line = "\u{e9}".repeat(EVIDENCE_TEXT);
    assert!(!push_capped(&mut wide, &line));
    let kept = "\u{e9}".repeat((EVIDENCE_TEXT - mark.len()) / 2);
    assert_eq!(wide, format!("{kept}{mark}"));
    let mut full = "x".repeat(EVIDENCE_TEXT - 1);
    assert!(!push_capped(&mut full, "yz"));
    let room = "x".repeat(EVIDENCE_TEXT - mark.len());
    assert_eq!(full, format!("{room}{mark}"));
}

#[cfg(unix)]
pub(super) fn run_the_unfired_evidence_follows_no_link_and_opens_no_special_file() {
    let (tree, shim, child) = evidence_fixture("evidence-links");
    let outside = temp_engine_scratch("evidence-outside");
    let secret = outside.path().join("outside.txt");
    fs_write(&secret, "BYTES OUTSIDE THE FIXTURE\n").expect("a file outside the fixture");
    fs_create_dir(&shim.dir).expect("the shim's directory");
    fs_symlink(&secret, &shim.log).expect("a link as calls.log");
    let made = TestCommand::new("mkfifo")
        .arg(&child.log)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "prerequisite not met: mkfifo failed");
    fs_create_dir(shim.dir.join("git")).expect("a directory as the script");
    let linked = tree.path().join("linked");
    fs_symlink(outside.path(), &linked).expect("a link to a directory");
    let plain = tree.path().join("plain");
    fs_write(&plain, "a file\n").expect("a file where a directory would be");
    let calls = shim.log.clone();
    let fifo = child.log.clone();
    let script = shim.dir.join("git");
    let extra = [
        linked.join("outside.txt"),
        plain.join("inner"),
        secret.clone(),
    ];
    let work = move || unfired_evidence(&shim, &child, "ok", &extra);
    let evidence = fifo_bounded(&fifo, FIFO_WAIT, work)
        .expect("the evidence returns without waiting on the FIFO");
    assert_observed_starting(&evidence, &calls, "not read: its open: FilesystemLoop: ");
    assert_observed(&evidence, &fifo, "a FIFO, not read");
    assert_observed(&evidence, &script, "a directory, not read");
    let through = format!("not read: {linked:?}: ");
    assert_observed_starting(&evidence, &linked.join("outside.txt"), &through);
    let on_a_file = format!("not read: {plain:?}: NotADirectory: ");
    assert_observed_starting(&evidence, &plain.join("inner"), &on_a_file);
    let elsewhere = "not read: outside the fixture's tree";
    assert_observed(&evidence, &secret, elsewhere);
    assert!(!evidence.contains("BYTES OUTSIDE"), "{evidence}");
}

#[cfg(unix)]
pub(super) fn run_the_unfired_evidence_refuses_what_is_swapped_in_after_its_check() {
    let (tree, shim, _child) = evidence_fixture("evidence-swaps");
    let outside = temp_engine_scratch("evidence-swaps-outside");
    let secret = outside.path().join("calls.log");
    fs_write(&secret, "BYTES OUTSIDE THE FIXTURE\n").expect("a file outside the fixture");
    fs_create_dir(&shim.dir).expect("the shim's directory");

    fs_write(&shim.log, "checked inside\n").expect("a regular calls.log");
    let (dir, name) = evidence_parent(Some(tree.path()), &shim.log).expect("its descent");
    assert!(is_regular(&shim.log), "the check sees a regular file");
    fs_remove_file(&shim.log).expect("the checked file, removed");
    fs_symlink(secret, &shim.log).expect("a link in its place");
    let linked = evidence_at(&dir, &name, &shim.log, true);
    assert!(
        refused_with(&linked, "not read: its open: FilesystemLoop: "),
        "{linked:?}"
    );

    let script = shim.dir.join("git");
    fs_write(&script, "checked inside\n").expect("a regular script");
    let (dir, name) = evidence_parent(Some(tree.path()), &script).expect("its descent");
    assert!(is_regular(&script), "the check sees a regular file");
    fs_remove_file(&script).expect("the checked file, removed");
    let made = TestCommand::new("mkfifo")
        .arg(&script)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "prerequisite not met: mkfifo failed");
    let fifo = script.clone();
    let work = move || evidence_at(&dir, &name, &script, true);
    let opened =
        fifo_bounded(&fifo, FIFO_WAIT, work).expect("the open returns without waiting on the FIFO");
    assert_eq!(opened.as_deref(), Ok("a FIFO, not read"));

    let sub = tree.path().join("sub");
    let inner = sub.join("inner.txt");
    fs_create_dir(&sub).expect("a directory on the way");
    fs_write(&inner, "BYTES INSIDE\n").expect("a file inside it");
    let elsewhere = outside.path().join("sub");
    fs_create_dir(&elsewhere).expect("a directory outside");
    fs_write(elsewhere.join("inner.txt"), "BYTES OUTSIDE\n").expect("a file outside");
    let (dir, name) = evidence_parent(Some(tree.path()), &inner).expect("its descent");
    fs_rename(&sub, tree.path().join("sub-moved")).expect("the directory, moved away");
    fs_symlink(elsewhere, sub).expect("a link in its place");
    let held = evidence_at(&dir, &name, &inner, true);
    let want = concat!(
        "a regular file, 13 B at its open: 0..13 requested, 13 B read: \"BYTES INSIDE\\n\"",
        "; a later lookup found another file"
    );
    assert_eq!(held.as_deref(), Ok(want));

    let locked = tree.path().join("locked");
    let deeper = locked.join("sub");
    fs_create_dir_all(&deeper).expect("two directories on the way");
    let hidden = deeper.join("inner.txt");
    fs_write(&hidden, "BYTES INSIDE\n").expect("a file below them");
    let (dir, name) = evidence_parent(Some(tree.path()), &hidden).expect("its descent");
    mode_of(&locked, 0o000).expect("a directory on the way, unsearchable");
    let binds = fs::symlink_metadata(&hidden).is_err();
    let looked = evidence_at(&dir, &name, &hidden, true);
    mode_of(&locked, 0o700).expect("searchable again");
    assert!(
        binds,
        "prerequisite not met: the mode bit did not bind (root, or CAP_DAC_OVERRIDE)"
    );
    let want = concat!(
        "a regular file, 13 B at its open: 0..13 requested, 13 B read: \"BYTES INSIDE\\n\"",
        "; a later lookup: PermissionDenied: Permission denied (os error 13)"
    );
    assert_eq!(looked.as_deref(), Ok(want));
}

#[cfg(unix)]
pub(super) fn run_a_fifo_control_releases_and_joins_a_waiting_worker_and_resumes_a_panicking_one() {
    let tree = temp_engine_scratch("evidence-workers");
    let waiting = tree.path().join("fifo");
    let made = TestCommand::new("mkfifo")
        .arg(&waiting)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "prerequisite not met: mkfifo failed");
    let (sender, receiver) = std::sync::mpsc::channel();
    let opening = waiting.clone();
    let work = move || {
        let opened = fs::File::open(&opening).is_ok();
        let id = std::thread::current().id();
        sender.send(id).map(|()| opened)
    };
    let waited = fifo_bounded(&waiting, Duration::from_millis(100), work);
    let id = receiver
        .try_recv()
        .expect("the worker returned before it was reported");
    let reported = waited.expect_err("a worker that waits on the FIFO is reported");
    let named = format!("the worker {id:?} had not returned in 100ms; ");
    assert!(reported.starts_with(&named), "{reported}");
    let released = format!("it returned once {waiting:?} was opened (Ok(File ");
    assert!(reported.contains(&released), "{reported}");
    let tail = ", and was joined: Ok(true)";
    assert!(reported.ends_with(tail), "{reported}");

    let panics = || -> bool { panic!("the worker's own panic") };
    let panicked = std::panic::catch_unwind(|| fifo_bounded(&waiting, FIFO_WAIT, panics));
    let payload = panicked.expect_err("the worker's panic reaches its caller");
    let message = payload.downcast_ref::<&str>();
    assert_eq!(message, Some(&"the worker's own panic"));
}

#[cfg(unix)]
pub(super) fn run_the_shim_fired_assertion_fails_as_before_and_its_message_keeps_the_evidence() {
    let (_tree, shim, child) = evidence_fixture("evidence-assert");
    fs_create_dir(&shim.dir).expect("the shim's directory");
    fs_write(&shim.log, "diff --no-textconv HEAD\n").expect("a calls.log");
    fs_write(&child.log, "words of the child\n").expect("a child log");
    let failed = std::panic::catch_unwind(|| {
        assert_the_shim_fired(
            &shim,
            &child,
            "err\nwhile capturing the candidate",
            &[],
            format_args!("ctl: the branch moved during the capture"),
        );
    });
    let payload = failed.expect_err("the assertion fails while the marker is absent");
    let Some(message) = payload.downcast_ref::<String>() else {
        panic!("the assertion's message is not a String");
    };
    assert!(
        message.starts_with("ctl: the branch moved during the capture\n"),
        "{message}"
    );
    for kept in [
        "ctl: the branch moved during the capture\n  observed after exists() answered false",
        "rule-0.fired\": not read: its open: NotFound: No such file or directory (os error 2)",
        "t-shim\": a directory, not read",
        "\n  the child's report, 33 B: 0..33 requested, 33 B read: ",
        "\"err\\nwhile capturing the candidate\"",
        "calls.log\": a regular file, 24 B at its open: 0..24 requested, 24 B read: ",
        "\"diff --no-textconv HEAD\\n\"",
        "t.log\": a regular file, 19 B at its open: 0..19 requested, 19 B read: ",
        "\"words of the child\\n\"",
    ] {
        assert!(message.contains(kept), "{kept}\nis not in:\n{message}");
    }

    fs_write(shim.dir.join("rule-0.fired"), "").expect("the marker");
    assert_the_shim_fired(
        &shim,
        &child,
        "ok",
        &[],
        format_args!("ctl: the marker exists"),
    );
}
