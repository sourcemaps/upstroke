// Allowlist placement: the **funnel section** of `effects/allowlist.toml`, by
// attachment to `src/rundir.rs` -- the shape `src/runner/container/tests.rs`
// established for a funnel's own test module. This suite plants husks and
// residue with raw `fs` calls, forks and locks real descriptors, and re-execs
// this test binary, so it names those primitives directly.
//
// `PR6-LANEF-004`: a Rust lint level is scoped by the MODULE TREE and not by
// the file, so without an attribute here the parent's inner allow would reach
// this file silently and no reviewed record would name the file doing the work.
// All three are needed and all three are measured; none is inherited.
// `decisions.effect_site_inventory.mechanism` (2).
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;
// The split moved the classification probe into a child. `use super::*` reaches the
// parent's namespace only, so the five items this suite drives directly --
// `FIRST_LINE_WINDOW`, `SCAN_CHUNK`, `first_line`, `first_line_within` and
// `RunStartedHeader` -- are reached through the child's own `pub(super)` surface, and
// the three `std::io` traits it drove them with are named here rather than borrowed
// from the parent's import list, which no longer needs them. No test is renamed, no
// assertion changes and no body moves; these two lines are the whole of what the
// extraction owes this file.
use super::classify::*;
use super::scratch_tree::ScratchTree;

use std::io::{Read, Seek, SeekFrom};
use std::time::{Duration, Instant};

use crate::agent::proc::test_support::readiness;
#[cfg(unix)]
use crate::workspace_manager::fixture::{rest_within, say_on_stderr};

#[cfg(test)]
mod classification;
#[cfg(test)]
mod locks_and_scratch;
#[cfg(test)]
mod ownership_and_husks;
#[cfg(test)]
mod parked_fork_faults;
#[cfg(test)]
mod publication_and_records;
#[cfg(test)]
mod scenario_harness;

use locks_and_scratch::FailingAt;
#[cfg(unix)]
use locks_and_scratch::LEASE_RELEASE_BOUND;
#[cfg(unix)]
use locks_and_scratch::SentinelHeldPastBound;
#[cfg(target_os = "linux")]
use locks_and_scratch::assert_the_forks_table_is_stdio_the_lease_and_its_socket;
#[cfg(unix)]
use locks_and_scratch::descriptors_open_on;
#[cfg(unix)]
use locks_and_scratch::descriptors_open_on_observing;
#[cfg(unix)]
use locks_and_scratch::descriptors_open_on_with;
#[cfg(unix)]
use locks_and_scratch::identity_answered_by;
#[cfg(unix)]
use locks_and_scratch::identity_at;
#[cfg(unix)]
use locks_and_scratch::identity_of_the_descriptor;
#[cfg(unix)]
use locks_and_scratch::lease_released_within;
#[cfg(unix)]
use locks_and_scratch::sentinel_attribution;
#[cfg(unix)]
use locks_and_scratch::sentinel_closed_within;
#[cfg(unix)]
use locks_and_scratch::sentinel_identity;
use ownership_and_husks::nothing;
#[cfg(target_os = "linux")]
use parked_fork_faults::assert_the_scenario_ran_to_its_end;
#[cfg(target_os = "linux")]
use parked_fork_faults::drop_under;
#[cfg(unix)]
use parked_fork_faults::on_a_thread_within;
#[cfg(target_os = "linux")]
use parked_fork_faults::refuse_closing_on_this_thread;
#[cfg(target_os = "linux")]
use parked_fork_faults::refuse_nondirectory_opens_on_this_thread;
#[cfg(target_os = "linux")]
use parked_fork_faults::refuse_on_this_thread;
#[cfg(target_os = "linux")]
use parked_fork_faults::refuse_sleep_syscalls_on_this_thread;
#[cfg(target_os = "linux")]
use parked_fork_faults::refuse_stderr_writes_on_this_thread;
#[cfg(target_os = "linux")]
use parked_fork_faults::refuse_syscall_on_this_thread;
#[cfg(target_os = "linux")]
use parked_fork_faults::refused_with;
#[cfg(target_os = "linux")]
use parked_fork_faults::settled_within;
#[cfg(unix)]
use parked_fork_faults::try_collect_within;
#[cfg(target_os = "linux")]
use parked_fork_faults::unwind_through_under;
use publication_and_records::commit_json;
#[cfg(unix)]
use publication_and_records::is_staged_report;
use publication_and_records::marker_json;
use publication_and_records::owner_json;
use publication_and_records::sites_this_module_owns;
#[cfg(unix)]
use scenario_harness::Cut;
#[cfg(unix)]
use scenario_harness::DrainTurn;
#[cfg(unix)]
use scenario_harness::GroupSeen;
#[cfg(unix)]
use scenario_harness::LEFTOVER_BOUND;
#[cfg(unix)]
use scenario_harness::Leftovers;
#[cfg(target_os = "linux")]
use scenario_harness::SCENARIO_BOUND;
#[cfg(unix)]
use scenario_harness::SCENARIO_GROUP_BOUND;
#[cfg(unix)]
use scenario_harness::SCENARIO_HARNESS_GROUP;
#[cfg(unix)]
use scenario_harness::WARDEN;
#[cfg(unix)]
use scenario_harness::WARDEN_BOUND;
#[cfg(unix)]
use scenario_harness::Writing;
#[cfg(unix)]
use scenario_harness::cut_answered;
#[cfg(target_os = "linux")]
use scenario_harness::descendants_named_in;
#[cfg(unix)]
use scenario_harness::drain_turn;
#[cfg(unix)]
use scenario_harness::every_process_had_exited_when_the_wrapper_returned;
#[cfg(unix)]
use scenario_harness::group_observed_empty_within;
#[cfg(target_os = "linux")]
use scenario_harness::group_observed_empty_within_by;
#[cfg(target_os = "linux")]
use scenario_harness::group_seen_in;
#[cfg(target_os = "linux")]
use scenario_harness::proc_stat_of;
#[cfg(unix)]
use scenario_harness::run_parked_fork_scenario;
#[cfg(target_os = "linux")]
use scenario_harness::run_parked_fork_scenario_within;
#[cfg(target_os = "linux")]
use scenario_harness::state_by_proc;
#[cfg(unix)]
use scenario_harness::the_cut_ended_everything;

/// A scratch tree for one test, guarded by the token that authorises its
/// deletion.
///
/// `pub(crate)` for the sibling suite in `discovery.rs`: the fixtures live here
/// because this file carries the funnel allowance that `std::fs::create_dir_all`
/// and `std::fs::write` need, and `discovery.rs` denies all three governed
/// lints and takes no allowlist row. What crosses the boundary is a guarded
/// directory, never a primitive.
///
/// # What this replaces, and why none of it is left
///
/// The helper here built `temp_dir()/upstroke-rundir-<tag>-<pid>`, opened with
/// `let _ = fs::remove_dir_all(&dir)` and then created the root over whatever
/// survived. Four defects in five lines, and [`scratch_tree::acquire`] closes
/// all four at once:
///
/// * the recursive deletion ran **before** any ownership claim, on a name
///   another holder could be using, so it deleted that holder's content
///   (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`). `acquire` never deletes: an
///   occupied root and an undecidable one are both refusals;
/// * the deletion's result was discarded, so a removal that failed left the
///   test running against a fixture that was not fresh and said nothing.
///   Nothing is discarded here — acquisition returns a refusal and this
///   function panics on it, and the reclaim's result is matched by
///   `ScratchTree`'s `Drop`;
/// * the name was keyed on the process id, and Windows recycles pids, so a
///   "fresh" fixture could be another process's leftovers. The ULID in
///   `acquire`'s name is not something a recycled pid can supply; and
/// * the root was returned as a bare `PathBuf` that nothing ever reclaimed
///   (`PR7-SCRATCH-FIXTURE-LEAK`, measured at roughly 45.7 million leaked
///   inodes on the build box). The guard reclaims on the normal return and on
///   an unwind alike.
///
/// # Bind the return value to a live local
///
/// [`scratch_tree::ScratchTree`] is an RAII guard. `let tree = scratch("x");`
/// keeps the tree for the rest of the scope; `let _ = scratch("x");` drops the
/// guard at the end of that statement and deletes the fixture before the
/// test's first assertion. Bind it, then take `tree.path()`.
///
/// # Panics
///
/// If the root cannot be acquired. A refusal is not recoverable here: the
/// caller asked for a tree it owns, and nothing this helper could do next
/// would give it one without deleting somebody else's.
pub(crate) fn scratch(tag: &str) -> ScratchTree {
    scratch_with(scratch_tree::acquire, tag)
}

/// [`scratch`] over an injectable acquisition.
///
/// The one thing a test cannot arrange for itself is a **refusal**, and a
/// helper that answered a refusal with anything usable would make every
/// fixture in this suite a gate that cannot fail. The seam exists for
/// `a_refused_acquisition_panics_and_names_what_it_refused` and for nothing
/// else; the suite reaches [`scratch`].
fn scratch_with(acquire: Acquire, tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}

/// The shape of [`scratch_tree::acquire`], so a witness can supply a
/// refusing one.
type Acquire = fn(&Path, &str) -> Result<ScratchTree, scratch_tree::ScratchAcquireRefusal>;

// =======================================================================
// The scratch helper's own witnesses
//
// `PR64-CLEANUP-003-SCRATCH-PRECLEAN` and `PR7-SCRATCH-FIXTURE-LEAK` were
// both defects of [`scratch`], not of the authority it now calls:
// `scratch_tree`'s own suite already pins that an occupied root refuses and
// keeps its bytes, that one tag twice draws two ULID-named roots, that an
// undecidable answer refuses, and that a guard reclaims on an unwind. What
// those tests cannot say is which of the two the *fixtures* reach. These
// four do, one per defect, and each fails against the helper this replaced.
// =======================================================================

/// The exact root the helper this replaced would have built for `tag`.
///
/// Not a guess at its shape: `temp_dir()/upstroke-rundir-<tag>-<pid>` is
/// what `d724fb16`'s five lines computed, and the witnesses below plant at
/// this path so that the old body would have deleted what they planted.
fn the_root_the_old_helper_would_have_taken(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("upstroke-rundir-{tag}-{}", std::process::id()))
}

/// A directory this test planted, with an owner that is not [`scratch`].
///
/// It exists so that the witnesses have something to lose. Its `Drop`
/// restores any permission a witness changed and removes it, so a witness
/// that fails still leaves nothing -- the defect it is testing for.
struct PlantedRoot {
    root: PathBuf,
    /// The child [`PlantedRoot::lock_a_child`] made unreadable, whose mode
    /// the drop restores before it removes the tree.
    #[cfg(unix)]
    locked: Option<PathBuf>,
}

impl PlantedRoot {
    /// Create the root **exclusively**, so the witness refuses rather than
    /// adopting a path some other holder is already using. The tag carries
    /// a ULID for the same reason: two suites on one box can draw the same
    /// pid, and a witness that raced one would be a flake.
    fn at(root: PathBuf) -> Self {
        fs::create_dir(&root).unwrap_or_else(|error| {
            panic!(
                "the witness must own the root it plants, and {} was not free: {error}",
                root.display()
            )
        });
        Self {
            root,
            #[cfg(unix)]
            locked: None,
        }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    /// Plant an **empty** child at mode `0o000`: `remove_dir_all` fails on it
    /// with `EACCES`, because it opens every child directory to recurse into
    /// it, and nothing else about the root changes.
    ///
    /// Not `0o500` on the root, which is what this witness first used: a
    /// process killed between that `chmod` and this type's drop left a root
    /// no `rm -rf` can remove, and the build box's out-of-tree sweeper runs
    /// exactly that on every `upstroke-*` root, so it would fail on it every
    /// hour for good. `rm -rf` removes an empty directory it cannot read.
    #[cfg(unix)]
    fn lock_a_child(&mut self, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let child = self.root.join(name);
        fs::create_dir(&child).expect("the child a failing removal leaves behind");
        self.locked = Some(child.clone());
        fs::set_permissions(&child, fs::Permissions::from_mode(0o000))
            .expect("a child no removal can open");
        child
    }
}

impl Drop for PlantedRoot {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(child) = &self.locked {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = fs::set_permissions(child, fs::Permissions::from_mode(0o755));
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// **Defect 1, the helper finding's whole sequence.** A root another owner
/// holds is not deleted, and the helper's own root is not one that owner's
/// name could have predicted.
///
/// At `d724fb16` the helper opened with `let _ = fs::remove_dir_all(&dir)`
/// on exactly this path, so the sentinel is gone before `scratch` returns
/// and the returned root *is* the planted one. Both assertions fail there.
#[test]
fn the_scratch_helper_deletes_nothing_on_its_way_in() {
    let tag = format!("preclean-{}", crate::ulid::ulid());
    let planted = PlantedRoot::at(the_root_the_old_helper_would_have_taken(&tag));
    let sentinel = planted.path().join("another-holders-content");
    fs::write(&sentinel, b"this is not the fixture's to delete").expect("the other holder's bytes");

    let tree = scratch(&tag);

    assert_eq!(
        fs::read(&sentinel).expect("the other holder's content survives acquisition"),
        b"this is not the fixture's to delete",
        "the helper deleted a root it had no claim on"
    );
    assert_ne!(
        tree.path(),
        planted.path(),
        "the helper's root is still one a tag and a pid predict, so another holder can be \
         standing on it"
    );
}

/// **Defect 3, the recycled pid.** Two acquisitions for one tag, in one
/// process and therefore under one pid, get distinct roots, and the second
/// is empty.
///
/// This is the only form a single process can put the Windows symptom in:
/// there, a *later* process drawing a recycled pid found the earlier one's
/// fixture at the name it computed, and `emit/tests.rs`'s
/// `assert!(bytes.is_empty(), "a fresh run has no prefix")` failed on
/// content it had not written -- sixteen failures indistinguishable from a
/// real defect. Same tag, same pid, one name: at `d724fb16` the second call
/// returns the first call's path *and pre-cleans it*, so both assertions
/// fail. The emptiness assertion here is the same assertion as
/// `emit/tests.rs`'s, made where the name is chosen.
#[test]
fn one_tag_twice_in_one_process_is_two_roots_and_the_second_is_fresh() {
    let tag = format!("recycled-{}", crate::ulid::ulid());

    let first = scratch(&tag);
    let written = first.path().join("events.jsonl");
    fs::write(&written, b"the first fixture's bytes").expect("the first fixture writes");

    let second = scratch(&tag);

    assert_ne!(
        first.path(),
        second.path(),
        "one tag and one pid gave one name, so a second process drawing this pid finds this \
         fixture's content where it expects its own"
    );
    let bytes = fs::read(second.path().join("events.jsonl")).unwrap_or_default();
    assert!(bytes.is_empty(), "a fresh run has no prefix");
    assert_eq!(
        fs::read(&written).expect("the first fixture's bytes survive the second acquisition"),
        b"the first fixture's bytes",
        "the second acquisition pre-cleaned the first's root"
    );
}

/// The residual this repair leaves, driven rather than argued.
///
/// A process that dies between `acquire`'s exclusive `fs::create_dir` and
/// the token binding leaves a root of the acquired shape that no token
/// binds. Nothing adopts it and nothing revisits it: the next acquisition
/// draws a fresh ULID, so it never collides with the orphan and never
/// cleans over it. That is the whole of the trade this design makes -- the
/// helper this replaced leaked a root on *every* run and a later run with
/// the same pid eventually cleaned over the wreckage; this leaks one root
/// per crashed process and nothing in the tree ever removes it.
///
/// The witness plants a root of that shape by hand, because `acquire_named`
/// is private to `scratch_tree` and rightly so, and then shows both halves:
/// a later acquisition succeeds beside the orphan, and the orphan is still
/// there afterwards **with its bytes**. The shape is read off a real
/// acquisition for the same tag rather than restated, so a change to
/// `acquire`'s name cannot leave this planting a name `acquire` no longer
/// produces -- which a sweep of same-shaped siblings would then pass by.
///
/// **And the orphan is old.** A reclaimer that sweeps only siblings past an
/// age floor is the shape #322's round-2 delta review called the likeliest
/// for one written into `acquire`, and the shape the build box's own sweeper
/// has (six hours, on the top-level entry's modification time). An orphan
/// planted a moment ago is younger than any such floor: under a one-hour
/// reclaimer in `acquire` the witness planting one stayed green, and the
/// same reclaimer removed a two-hour-old orphan planted beside another test
/// (that review's D4). This one is dated to 2001 -- decades past the box
/// sweeper's six hours and the thirty days the box's `systemd-tmpfiles` rule
/// gives `/tmp` -- and the date is read back before the acquisition, so a
/// filesystem that ignored it fails here rather than passing vacuously. No
/// process can date back the change time, so a reclaimer gated on that is
/// outside this witness.
#[test]
fn a_root_left_by_a_process_that_died_mid_acquisition_is_never_revisited() {
    let tag = format!("orphaned-{}", crate::ulid::ulid());
    let prefix = format!("upstroke-{tag}-");
    let suffix_len = {
        let probe = scratch(&tag);
        probe
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix(&prefix))
            .map(str::len)
            .expect("an acquired root is named `upstroke-<tag>-<suffix>`")
    };
    let id = crate::ulid::ulid();
    let suffix = id.get(id.len().saturating_sub(suffix_len)..).unwrap_or(&id);
    let orphan = PlantedRoot::at(std::env::temp_dir().join(format!("{prefix}{suffix}")));
    let half_built = orphan.path().join("half-built");
    fs::write(&half_built, b"a dead process's fixture").expect("what the dead process had written");
    let long_ago = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    date_back(&half_built, long_ago);
    date_back(orphan.path(), long_ago);
    let dated = fs::metadata(orphan.path())
        .and_then(|metadata| metadata.modified())
        .expect("the orphan's modification time");
    assert!(
        dated <= long_ago + Duration::from_secs(2),
        "the orphan reads as modified at {dated:?}, not in 2001, so an age-gated reclaimer \
         would pass it by and this witness would measure nothing about one"
    );

    let tree = scratch(&tag);

    assert_ne!(
        tree.path(),
        orphan.path(),
        "a fresh ULID cannot draw the orphan's name"
    );
    assert_eq!(
        fs::read(&half_built).ok().as_deref(),
        Some(&b"a dead process's fixture"[..]),
        "the orphan is the residual this design accepts, and a repair that removed it here \
         would be pre-cleaning a root it has no claim on all over again"
    );
}

/// Date `path` back to `when`: its access and its modification time both.
///
/// std sets a time only through a handle, and a directory's handle has to
/// be asked for on Windows: `CreateFileW` opens a directory only with
/// `FILE_FLAG_BACKUP_SEMANTICS`, and setting its times needs
/// `FILE_WRITE_ATTRIBUTES` -- the shape `scratch_tree`'s `open_directory`
/// opens with, the write right in place of the read one. On Unix a
/// read-only descriptor is enough: `futimens` asks whether the caller owns
/// the file, not how it was opened.
fn date_back(path: &Path, when: std::time::SystemTime) {
    let times = fs::FileTimes::new().set_accessed(when).set_modified(when);
    open_to_set_times(path)
        .and_then(|handle| handle.set_times(times))
        .unwrap_or_else(|error| panic!("date {} back: {error}", path.display()));
}

#[cfg(unix)]
fn open_to_set_times(path: &Path) -> std::io::Result<fs::File> {
    fs::File::open(path)
}

#[cfg(windows)]
fn open_to_set_times(path: &Path) -> std::io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt as _;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES,
    };
    fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// Make `<repo>/.upstroke/runs/<run_id>` a husk: a directory whose log holds no
/// committed `run_started`. `pub(crate)` for the reason [`scratch`] is.
pub(crate) fn husk_run(repo: &Path, run_id: &str) -> PathBuf {
    let public = public_dir(repo, run_id);
    fs::create_dir_all(&public).expect("husk dir");
    fs::write(public.join(EVENT_LOG), b"{\"event\":\"other\"}\n").expect("an uncommitted log");
    public
}

/// Put a question in a committed run's `questions` directory. `pub(crate)` for
/// the reason [`scratch`] is.
pub(crate) fn question_in(repo: &Path, run_id: &str, question_id: &str) {
    let dir = commit_run(repo, run_id).join("questions");
    fs::create_dir_all(&dir).expect("questions dir");
    fs::write(dir.join(format!("{question_id}.json")), "{}").expect("question");
}

/// Make a committed run's `questions` path unreadable as a directory, and
/// return it. A regular file stands where the directory belongs, so listing it
/// fails with an error other than not-found on Linux, macOS and Windows alike,
/// and no permission bit has to be set. Permission bits are not honoured for a
/// root test process. `pub(crate)` for the reason [`scratch`] is.
pub(crate) fn questions_not_a_dir(repo: &Path, run_id: &str) -> PathBuf {
    let questions = commit_run(repo, run_id).join(QUESTIONS_DIR);
    fs::write(&questions, "not a directory").expect("a file where the questions dir belongs");
    questions
}

fn paths_in(root: &Path, run_id: &str) -> RunPaths {
    RunPaths::with_private_root(&root.join("repo"), run_id, &root.join("home"))
}

/// The exact bytes of a committed first line, written by hand.
///
/// Not `serde_json::to_string(&Event::now(…))`: the classifier is judged
/// against the **wire**, and a fixture that serialized through the same
/// types the classifier reads would agree with any symmetric change to
/// both (`PR3-WIRE-PINNING`). Every field here is one the packet names —
/// the `event` tag, and `schema` and `run_id` inside `data`, which is what
/// recovery step (a0) means by "probe the header of the committed first
/// line … select the engine by schema".
fn committed_line(run_id: &str, schema: u32) -> String {
    format!(
        "{{\"ts\":\"2026-08-20T00:00:00Z\",\"event\":\"run_started\",\
             \"data\":{{\"schema\":{schema},\"run_id\":\"{run_id}\",\
             \"branch\":\"upstroke/run-{run_id}\"}}}}"
    )
}

/// Make `<repo>/.upstroke/runs/<run_id>` a committed run. `pub(crate)` for the
/// reason [`scratch`] is.
pub(crate) fn commit_run(repo: &Path, run_id: &str) -> PathBuf {
    let public = public_dir(repo, run_id);
    fs::create_dir_all(&public).expect("run dir");
    fs::write(
        public.join(EVENT_LOG),
        format!("{}\n", committed_line(run_id, 3)),
    )
    .expect("committed first line");
    public
}

#[test]
fn fresh_runs_with_equal_ids_cannot_share_private_artifacts() {
    let root = scratch_tree::acquire(&std::env::temp_dir(), "equal-run-ids")
        .expect("a root owned by this regression test");
    let private_root = root.path().join("home");
    let run_id = "01M191Y2PSVX78RNEP31D23K02";
    let first = RunPaths::with_private_root(&root.path().join("repo-a"), run_id, &private_root);
    let second = RunPaths::with_private_root(&root.path().join("repo-b"), run_id, &private_root);
    assert_ne!(first.public, second.public);
    assert_eq!(first.private, second.private);
    first
        .create_fresh()
        .expect("the first run allocates both halves");
    let transcript = first.transcripts().join("task-1.json");
    fs::write(&transcript, b"first run transcript").expect("first run transcript is present");

    let error = second
        .create_fresh()
        .expect_err("the occupied private half must refuse a fresh run");
    assert!(error.to_string().contains("private"), "{error}");
    assert_eq!(
        fs::read(&transcript).expect("the first run's transcript survives"),
        b"first run transcript"
    );
    assert!(
        scratch_tree::proves_absent(&second.public),
        "the refused run leaves no public husk"
    );
}

#[test]
fn an_occupied_public_root_is_preserved_and_its_private_reservation_is_removed() {
    let root = scratch_tree::acquire(&std::env::temp_dir(), "occupied-public-run")
        .expect("a root owned by this regression test");
    let paths = paths_in(root.path(), "OCCUPIED");
    fs::create_dir_all(&paths.public).expect("an older public run exists");
    fs::write(paths.events(), b"older event log").expect("the older run has content");

    let error = paths
        .create_fresh()
        .expect_err("fresh creation refuses the old public root");
    assert!(error.to_string().contains("public"), "{error}");
    assert_eq!(
        fs::read(paths.events()).expect("the old log survives"),
        b"older event log"
    );
    assert!(
        scratch_tree::proves_absent(&paths.private),
        "the unused private reservation is removed"
    );
}

#[test]
fn ensuring_existing_run_directories_preserves_resume_contents() {
    let root = scratch_tree::acquire(&std::env::temp_dir(), "resume-run-dirs")
        .expect("a root owned by this regression test");
    let paths = paths_in(root.path(), "RESUME");
    paths.create_fresh().expect("fresh creation succeeds");
    fs::write(paths.events(), b"existing event log").expect("existing log");
    paths
        .create()
        .expect("resume may ensure existing skeleton directories");
    assert_eq!(
        fs::read(paths.events()).expect("read resumed log"),
        b"existing event log"
    );
}

#[test]
fn questions_resolve_to_their_run_by_prefix() {
    let tree = scratch("questions");
    let root = tree.path();
    let repo = root.join("repo");
    for (run, question) in [
        ("01AAA", "q-ONE"),
        ("01BBB", "q-TWO"),
        ("01BBB", "q-TWENTY"),
    ] {
        let dir = commit_run(&repo, run).join("questions");
        fs::create_dir_all(&dir).expect("questions dir");
        fs::write(dir.join(format!("{question}.json")), "{}").expect("question");
    }

    let found = find_question(&repo, "q-ONE").expect("exact");
    assert_eq!(found.run_id, "01AAA");
    assert_eq!(found.question_id, "q-ONE");
    assert_eq!(found.public, public_dir(&repo, "01AAA"));

    // A full id wins even though `q-TWO` is also a prefix of `q-TWENTY`.
    let found = find_question(&repo, "q-TWO").expect("exact beats prefix");
    assert_eq!(found.question_id, "q-TWO");
    assert_eq!(found.run_id, "01BBB");

    let err = find_question(&repo, "q-TW").expect_err("ambiguous");
    assert!(
        err.to_string().contains("matches 2 questions"),
        "got: {err}"
    );
    let err = find_question(&repo, "q-NONE").expect_err("no match");
    assert!(err.to_string().contains("no question"), "got: {err}");
}

/// A `fork` that has not reached its `exec` yet, held open on purpose.
///
/// The child does nothing but sleep and `_exit`, both of which are safe in
/// the child of a threaded process — no allocation, no locks, no
/// destructors.
#[cfg(unix)]
fn fork_a_sleeper(ms: u64) -> libc::pid_t {
    let pid = unsafe { libc::fork() };
    if pid == 0 {
        std::thread::sleep(Duration::from_millis(ms));
        unsafe { libc::_exit(0) };
    }
    assert!(pid > 0, "fork failed");
    pid
}

#[cfg(unix)]
#[test]
fn a_fork_cannot_keep_a_released_run_locked() {
    // The bug the whole design turns on, deterministically.
    //
    // `flock` belongs to the open file description, and `fork` duplicates
    // every descriptor — so a child holds the run's lock until it execs,
    // and an engine that has finished and let go still reads as live for
    // that whole window. It was measured at 50 false positives in 3000
    // probes under a suite that spawns subprocesses, and each one made a
    // run refuse to start against an engine that did not exist, or a
    // finished run report itself as running.
    //
    // Against `flock` this test fails outright: the probe below sees the
    // lock held by the sleeping child. `fcntl` locks are not inherited, so
    // releasing really releases.
    let tree = scratch("forkwindow");
    let root = tree.path();
    let paths = paths_in(root, "RUN1");
    paths.create().expect("create");

    let held = RunLock::acquire(&paths.public).expect("acquire");
    let sleeper = fork_a_sleeper(400);
    // The engine finishes while that child is still between fork and exec.
    drop(held);

    assert!(
        !is_running(&paths.public),
        "a forked child was still holding the run's lock"
    );
    RunLock::acquire(&paths.public).expect("and a second engine can start");

    let mut status = 0;
    unsafe { libc::waitpid(sleeper, &mut status, 0) };
}

/// The child half of `a_second_process_is_refused_the_run_lock`: takes the
/// lock, says so, and holds it until it is killed.
///
/// An `#[ignore]`d test re-invoked as a subprocess, which is how
/// `killing_a_run_mid_attempt_leaves_a_resumable_record` gets a real second
/// process too.
#[test]
#[ignore = "spawned as a subprocess by a_second_process_is_refused_the_run_lock"]
fn lock_child_holds_the_run() {
    let public = PathBuf::from(std::env::var("UPSTROKE_TEST_LOCK_DIR").expect("run dir"));
    let _held = RunLock::acquire(&public).expect("the child takes the lock");
    println!("held");
    std::io::Write::flush(&mut std::io::stdout()).expect("flush");
    std::thread::sleep(Duration::from_secs(30));
}

#[test]
#[ignore = "spawned as a subprocess by two_run_ids_cannot_drive_one_worktree_concurrently"]
fn worktree_lock_child_holds_run_a() {
    let repo = PathBuf::from(std::env::var("UPSTROKE_TEST_WORKTREE_DIR").expect("repo"));
    let git_dir = PathBuf::from(std::env::var("UPSTROKE_TEST_WORKTREE_GIT_DIR").expect("git dir"));
    let public = PathBuf::from(std::env::var("UPSTROKE_TEST_LOCK_DIR").expect("run dir"));
    let _worktree = WorktreeLock::acquire_in(&repo, &git_dir).expect("child takes worktree lease");
    let _run = RunLock::acquire(&public).expect("child takes run A lock");
    println!("held");
    std::io::Write::flush(&mut std::io::stdout()).expect("flush");
    std::thread::sleep(Duration::from_secs(30));
}

#[test]
fn two_run_ids_cannot_drive_one_worktree_concurrently() {
    let tree = scratch("two-runs-one-worktree");
    let root = tree.path();
    let repo = root.join("repo");
    let git_dir = root.join("git-dir");
    fs::create_dir_all(&git_dir).expect("worktree git dir");
    let run_a = paths_in(&repo, "RUNA");
    let run_b = paths_in(&repo, "RUNB");
    run_a.create().expect("run A dirs");
    run_b.create().expect("run B dirs");

    let exe = std::env::current_exe().expect("test binary");
    // Adopted, so the child is terminated, reaped and its reader joined
    // when this scope ends however it ends -- including a panicking
    // assertion between here and the teardown below.
    let mut producer = readiness::Producer::adopt(
        std::process::Command::new(exe)
            .args([
                "--exact",
                "rundir::tests::worktree_lock_child_holds_run_a",
                "--ignored",
                "--nocapture",
            ])
            .env("UPSTROKE_TEST_WORKTREE_DIR", &repo)
            .env("UPSTROKE_TEST_WORKTREE_GIT_DIR", &git_dir)
            .env("UPSTROKE_TEST_LOCK_DIR", &run_a.public)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("spawn run A engine"),
    );

    // Producer-aware and *effectively* bounded, at the bound this test
    // already used. The loop it replaces checked its deadline only after
    // `read_line` returned, so against a producer that stayed alive and
    // silent -- the one case CODING_STANDARDS.md §12 says the bound exists
    // for -- the read blocked and the deadline was never reached at all.
    producer
        .await_line("held", Duration::from_secs(30))
        .or_fail("run A child never took its leases");

    // The per-run lock alone would allow this: the identifiers and files
    // differ. The outer lease is what owns shared HEAD/index/worktree state.
    let run_b_only = RunLock::acquire(&run_b.public).expect("run B lock is independent");
    drop(run_b_only);
    let error =
        WorktreeLock::acquire_in(&repo, &git_dir).expect_err("run B must lose the worktree lease");
    assert!(
        error.to_string().contains("already driving worktree"),
        "{error}"
    );

    drop(producer);
}

/// The probe of the worktree-lease fault witnesses: from a process of its
/// own, answers `absent` when the persistent lock file is not there (and
/// creates nothing), `free` when it takes the lease (and gives it back as it
/// exits), and `refused` when another process holds it.
#[test]
#[ignore = "spawned as a subprocess by the worktree-lease fault witnesses"]
fn worktree_lease_probe_child() {
    let repo = PathBuf::from(std::env::var("UPSTROKE_TEST_WORKTREE_DIR").expect("repo"));
    let git_dir = PathBuf::from(std::env::var("UPSTROKE_TEST_WORKTREE_GIT_DIR").expect("git dir"));
    let answer = if !worktree_lock_file(&git_dir).exists() {
        "absent"
    } else {
        match WorktreeLock::acquire_in(&repo, &git_dir) {
            Ok(_lease) => "free",
            Err(error) if error.to_string().contains("already driving worktree") => "refused",
            Err(error) => panic!("the probe's acquisition failed for another reason: {error}"),
        }
    };
    println!("{answer}");
    std::io::Write::flush(&mut std::io::stdout()).expect("flush");
}

/// Ask [`worktree_lease_probe_child`] about the lease and require `expected`.
fn probe_worktree_lease(repo: &Path, git_dir: &Path, expected: &str, context: &str) {
    let mut producer = readiness::Producer::adopt(
        std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "rundir::tests::worktree_lease_probe_child",
                "--ignored",
                "--nocapture",
            ])
            .env("UPSTROKE_TEST_WORKTREE_DIR", repo)
            .env("UPSTROKE_TEST_WORKTREE_GIT_DIR", git_dir)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("spawn the lease probe"),
    );
    producer
        .await_line(expected, Duration::from_secs(30))
        .or_fail(&format!("{context}: the probe did not answer `{expected}`"));
}

/// A fault at one phase of the worktree lease's two sites, on a repository
/// whose persistent lock file (R25, "never removed by a run") an earlier
/// write command left and something has since removed — the planted
/// absence — and then the tabled action, which for a lease is the next write
/// command's acquisition.
///
/// The residue is read against the authority, not restated: the create's
/// rows name R25 exactly when the lock file is left, and the acquisition's
/// before phase names no row, since no hold is taken before it. No hold
/// survives an acquisition that returned an error, which a second process
/// taking the lease at once proves (an in-process probe cannot: `fcntl` locks
/// do not conflict with their own process). The action is the authority's
/// too: before a phase nothing was performed, so the next acquisition
/// performs it; after `CreateWorktreeLockFile` the file is adopted, so a byte
/// written into it survives the next acquisition.
fn a_fault_at_the_worktree_lease_converges_on_the_next_acquisition(
    site: LockSite,
    phase: HookPhase,
    tag: &str,
) {
    use crate::topology::effects::{EntryPhase, ResourceRow, ResumeAction};

    // Held until this witness returns or unwinds, which reclaims the tree:
    // `scratch_tree`'s guard, whose failed reclaim fails the test naming the
    // root, or on an unwind is reported without a second panic (#292's review
    // round 6: the root was the pid-named `scratch`, which nothing removed).
    let root = scratch_tree::acquire(&std::env::temp_dir(), tag).expect("a scratch tree");
    let repo = root.path().join("repo");
    let git_dir = root.path().join("git-dir");
    fs::create_dir_all(&repo).expect("repository");
    fs::create_dir_all(&git_dir).expect("worktree git dir");
    let lock_file = worktree_lock_file(&git_dir);
    fs::write(&lock_file, b"").expect("the lock file an earlier write command left");
    fs::remove_file(&lock_file).expect("the planted absence");

    let site = EffectSiteId::Lock(site);
    let entry = match phase {
        HookPhase::Before => EntryPhase::Before,
        HookPhase::After => EntryPhase::After,
        HookPhase::Point { .. } => panic!("a lease site's coordinates are its two hook phases"),
    };
    let semantics = site.semantics(entry);

    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let mut faulted = FailingAt {
        inner: HarnessHooks::new(Arc::clone(&harness)),
        at: (site, phase),
    };
    let error = WorktreeLock::acquire_in_hooked(&repo, &git_dir, &mut faulted)
        .expect_err("the armed fault ends the acquisition");
    drop(faulted);
    assert!(
        error
            .to_string()
            .contains(&format!("was made to fail at `{site}` ({phase})")),
        "{tag}: the injected error is the one returned: {error}"
    );
    assert!(
        harness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .observed(site, phase),
        "{tag}: the armed coordinate was reached through the production adapter"
    );

    let create = EffectSiteId::Lock(LockSite::CreateWorktreeLockFile);
    let create_performed = (site, phase) != (create, HookPhase::Before);
    assert_eq!(
        lock_file.exists(),
        create_performed,
        "{tag}: the lock file is left exactly when the create was performed"
    );
    if site == create {
        assert_eq!(
            semantics.rows,
            if create_performed {
                vec![ResourceRow::R25]
            } else {
                Vec::new()
            },
            "{tag}: and the authority's rows say the same"
        );
    } else {
        assert!(
            semantics.rows.is_empty(),
            "{tag}: before the hold is taken R17 holds nothing ({:?})",
            semantics.rows
        );
    }
    if create_performed {
        probe_worktree_lease(&repo, &git_dir, "free", &format!("{tag}: after the fault"));
        fs::write(&lock_file, b"adopted").expect("mark the file the fault left");
    } else {
        probe_worktree_lease(
            &repo,
            &git_dir,
            "absent",
            &format!("{tag}: after the fault"),
        );
    }

    let recovery = Arc::new(Mutex::new(HookHarness::new()));
    let mut hooks = HarnessHooks::new(Arc::clone(&recovery));
    let lease = WorktreeLock::acquire_in_hooked(&repo, &git_dir, &mut hooks)
        .unwrap_or_else(|error| panic!("{tag}: the next acquisition takes the lease: {error}"));
    drop(hooks);
    for (converged, phase) in [
        (LockSite::CreateWorktreeLockFile, HookPhase::Before),
        (LockSite::CreateWorktreeLockFile, HookPhase::After),
        (LockSite::AcquireWorktree, HookPhase::Before),
        (LockSite::AcquireWorktree, HookPhase::After),
    ] {
        assert!(
            recovery
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .observed(EffectSiteId::Lock(converged), phase),
            "{tag}: the next acquisition runs `Lock.{}` ({phase})",
            converged.name()
        );
    }
    assert!(lock_file.is_file(), "{tag}: R25's file stands");
    assert_eq!(
        semantics.action,
        match phase {
            HookPhase::Before => ResumeAction::ResumeUnperformed,
            _ => ResumeAction::AdoptPerformed,
        },
        "{tag}: the action the authority tables for `{site}` ({phase})"
    );
    probe_worktree_lease(&repo, &git_dir, "refused", &format!("{tag}: while held"));
    drop(lease);
    probe_worktree_lease(
        &repo,
        &git_dir,
        "free",
        &format!("{tag}: after the release"),
    );
    // Read only now: closing any descriptor of the file drops this process's
    // `fcntl` lock on it, so a read while the lease was held would release it.
    if create_performed {
        assert_eq!(
            fs::read(&lock_file).expect("the lock file reads"),
            b"adopted",
            "{tag}: the file the create performed was adopted, not replaced"
        );
    }
}

#[test]
fn a_second_process_is_refused_the_run_lock() {
    // The property `claims` cannot provide and the file lock exists for.
    // Two engines are two processes, and `fcntl` locks are per-process —
    // which is exactly why this has to be tested across a real process
    // boundary rather than against a second `acquire` here.
    let tree = scratch("twoprocs");
    let root = tree.path();
    let paths = paths_in(root, "RUN1");
    paths.create().expect("create");

    let exe = std::env::current_exe().expect("test binary");
    // Adopted, so the child is terminated, reaped and its reader joined
    // when this scope ends however it ends -- including a panicking
    // assertion between here and the teardown below.
    let mut producer = readiness::Producer::adopt(
        std::process::Command::new(exe)
            .args([
                "--exact",
                "rundir::tests::lock_child_holds_the_run",
                "--ignored",
                "--nocapture",
            ])
            .env("UPSTROKE_TEST_LOCK_DIR", &paths.public)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("spawn the second engine"),
    );

    // Wait for it to say it has the lock, rather than sleeping and hoping.
    // Producer-aware and effectively bounded, at the bound this test
    // already used; see `two_run_ids_cannot_drive_one_worktree_concurrently`
    // for what the loop this replaces could not do.
    producer
        .await_line("held", Duration::from_secs(30))
        .or_fail("the child never took the lock");

    let err = RunLock::acquire(&paths.public).expect_err("a second engine must be refused");
    assert!(
        err.to_string().contains("already driving run"),
        "got: {err}"
    );
    assert!(is_running(&paths.public), "and status agrees it is live");

    // `F_GETLK` names the holder, so the refusal can say who instead of
    // leaving the operator to find it. Asserted here rather than against a
    // second `acquire` in this process, because that one is refused by
    // `claims`, which knows this pid without asking the OS anything — it
    // would pass whatever the lock did.
    #[cfg(unix)]
    assert!(
        err.to_string()
            .contains(&format!("pid {}", producer.child().id())),
        "the refusal should name the process actually holding it: {err}"
    );

    drop(producer);
}

#[cfg(unix)]
#[test]
fn a_holder_never_opens_its_own_lock_file() {
    // `fcntl`'s sharpest edge: closing *any* descriptor for a file releases
    // every lock this process holds on it. So a holder that does what
    // `is_running` does — open the lock file, look, drop it — hands the run
    // away silently, and the next `acquire` anywhere succeeds against a
    // live engine.
    //
    // `is_running` answers from `claims` before it would open anything,
    // which is what makes that unreachable. This test is here because the
    // rule is invisible in the code that depends on it.
    let tree = scratch("selfclose");
    let root = tree.path();
    let paths = paths_in(root, "RUN1");
    paths.create().expect("create");
    let _held = RunLock::acquire(&paths.public).expect("acquire");

    // The call a holder is most likely to make.
    assert!(is_running(&paths.public));

    // If that had gone to the file, the lock would be gone by now — ask
    // from a process that has no claim of its own to answer from.
    let pid = unsafe { libc::fork() };
    if pid == 0 {
        // Every way out of the child is `_exit`. An unwind here would run the
        // drops of the parent's stack that the fork copied, `tree`'s guard
        // among them, and that guard would delete the parent's live tree.
        let code = match File::open(lock_file(&paths.public)) {
            Ok(file) => i32::from(matches!(imp::holder(&file), Holder::Nobody)),
            Err(_) => 2,
        };
        unsafe { libc::_exit(code) };
    }
    let mut status = 0;
    unsafe { libc::waitpid(pid, &mut status, 0) };
    let code = libc::WEXITSTATUS(status);
    assert_ne!(code, 2, "the child could not open the lock file to ask");
    assert_eq!(code, 0, "the holder released its own lock by looking at it");
}

// =======================================================================
// Classification
// =======================================================================

/// One directory shape, its construction, and the class the packet gives
/// it. The expected value is transcribed from the packet's own rule and
/// never computed by the function under test.
struct DirShape {
    name: &'static str,
    build: fn(&Path),
    expected: RunDirClass,
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent");
    }
    fs::write(path, bytes).expect("write");
}

/// A marker that **names the private half sitting beside it**.
///
/// `any_marker_bytes` records `/nowhere/runs/01SHAPE`, which is what let
/// `PR5-RUNDIR-005` and `PR5-RUNDIR-006` survive the thirteen-shape grid: a
/// classifier that *follows the locator* looked in `/nowhere`, found
/// nothing, fell through to the first-line probe and answered `Husk` for
/// the wrong reason. The grid proved the classifier ignores a private half
/// sitting beside it; it never proved the classifier ignores the private
/// half the marker actually names — and "`Committed` by a valid
/// newline-terminated first-line `run_started`, else `Husk`" is a claim
/// about every private half, named or not.
fn marker_bytes_locating(private: &Path) -> Vec<u8> {
    serde_json::to_vec(&CreatingMarker {
        run_id: "01SHAPE".to_owned(),
        repo_key: "0123456789abcdef".to_owned(),
        private_dir: private.to_string_lossy().into_owned(),
        incarnation: "01INC".to_owned(),
        pid: 4242,
        runner_policy_sha256: "sha256:00".to_owned(),
    })
    .expect("marker json")
}

/// An owner record with every field populated, so a classifier that parses
/// what it finds is caught as surely as one that only stats it.
fn plausible_owner_bytes() -> Vec<u8> {
    serde_json::to_vec(&OwnerRecord {
        run_id: "01SHAPE".to_owned(),
        repo_key: "0123456789abcdef".to_owned(),
        public_dir: "/nowhere/public".to_owned(),
        incarnation: "01INC".to_owned(),
        runner: crate::runner::policy::host_policy(),
    })
    .expect("owner json")
}

/// A marker whose fields do not matter to the classifier, which is the
/// point: `startup_census` classifies "whether or not a marker is present".
fn any_marker_bytes() -> Vec<u8> {
    serde_json::to_vec(&CreatingMarker {
        run_id: "01SHAPE".to_owned(),
        repo_key: "0123456789abcdef".to_owned(),
        private_dir: "/nowhere/runs/01SHAPE".to_owned(),
        incarnation: "01INC".to_owned(),
        pid: 4242,
        runner_policy_sha256: "sha256:00".to_owned(),
    })
    .expect("marker json")
}

/// The publication prefixes P0–P8, as `classify_run_dir`'s proof test
/// names them.
///
/// The contract's list — "bare, staged-marker, marker-only, marker+lock,
/// marker+private (with and without owner record; with and without commit
/// record), log-without-committed-first-line, torn-first-line,
/// committed-with-marker, malformed-marker, and committed" — reads as a
/// crossing on the `marker+private` entry, so the maximal reading is
/// thirteen shapes and the collapsed one is ten. This table carries the
/// maximal reading plus the shapes `startup_census` names that the
/// contract's phrase does not spell out separately, because covering
/// thirteen covers twelve whichever way the sentence is read.
fn shapes() -> Vec<DirShape> {
    vec![
        DirShape {
            name: "bare",
            build: |public| fs::create_dir_all(public).expect("bare"),
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "staged-marker",
            build: |public| write(&public.join(MARKER_STAGED), &any_marker_bytes()),
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "marker-only",
            build: |public| write(&public.join(MARKER), &any_marker_bytes()),
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "marker+lock",
            build: |public| {
                write(&public.join(MARKER), &any_marker_bytes());
                write(&lock_file(public), b"");
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "marker+private-with-owner-record",
            build: |public| {
                write(&public.join(MARKER), &any_marker_bytes());
                write(&public.join("private/owner.json"), b"{}");
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "marker+private-without-owner-record",
            build: |public| {
                write(&public.join(MARKER), &any_marker_bytes());
                fs::create_dir_all(public.join("private")).expect("private");
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "marker+private-with-commit-record",
            build: |public| {
                write(&public.join(MARKER), &any_marker_bytes());
                write(&public.join("private/owner.json"), b"{}");
                write(&public.join("private/committed.json"), b"{}");
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "marker+private-without-commit-record",
            build: |public| {
                write(&public.join(MARKER), &any_marker_bytes());
                write(&public.join("private/owner.json"), b"{}");
                write(&public.join(PLAN), b"{}");
            },
            expected: RunDirClass::Husk,
        },
        // The two shapes the grid was missing: the marker names the
        // private half that is really there. A classifier that follows the
        // locator answers `Committed` for both, and only these two shapes
        // can tell it from one that does not.
        DirShape {
            name: "marker-bound-private-with-owner-record",
            build: |public| {
                let private = public.join("private");
                write(&private.join(OWNER_RECORD), &plausible_owner_bytes());
                write(&public.join(MARKER), &marker_bytes_locating(&private));
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "marker-bound-private-with-commit-record",
            build: |public| {
                let private = public.join("private");
                write(&private.join(OWNER_RECORD), &plausible_owner_bytes());
                write(
                    &private.join(COMMIT_RECORD),
                    b"{\"run_started_sha256\":\"sha256:00\"}",
                );
                write(&public.join(MARKER), &marker_bytes_locating(&private));
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "log-without-committed-first-line",
            build: |public| {
                write(
                    &public.join(EVENT_LOG),
                    b"{\"ts\":\"t\",\"event\":\"attempt_started\",\"data\":{}}\n",
                );
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "torn-first-line",
            build: |public| {
                // The newline is the commit marker, so a first line
                // without one is not an event and never was.
                let torn = committed_line("01TORN", 3);
                write(&public.join(EVENT_LOG), &torn.as_bytes()[..torn.len() - 8]);
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            // The shape above truncates the JSON as well as the newline, so
            // it refuses on the parse and stays green if the *terminator*
            // requirement is dropped — measured: a `first_committed_line`
            // that treats end-of-file as end-of-line survived the whole
            // grid. This shape isolates the terminator: a complete, valid,
            // parseable `run_started` whose only defect is that it was
            // never terminated. `startup_census` says "first
            // **newline-terminated** line", and the newline is the only
            // evidence that the writer finished writing it.
            name: "complete-first-line-with-no-newline",
            build: |public| {
                write(
                    &public.join(EVENT_LOG),
                    committed_line("01SHAPE", 3).as_bytes(),
                );
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "malformed-marker",
            build: |public| {
                write(&public.join(MARKER), b"{ not json");
                write(&public.join(PLAN), b"{}");
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "committed",
            build: |public| {
                write(
                    &public.join(EVENT_LOG),
                    format!("{}\n", committed_line("01SHAPE", 3)).as_bytes(),
                );
            },
            expected: RunDirClass::Committed,
        },
        DirShape {
            name: "committed-with-marker",
            build: |public| {
                write(
                    &public.join(EVENT_LOG),
                    format!("{}\n", committed_line("01SHAPE", 3)).as_bytes(),
                );
                write(&public.join(MARKER), &any_marker_bytes());
            },
            expected: RunDirClass::Committed,
        },
        // Beyond the contract's list, from `startup_census`'s own
        // enumeration and from the rule's own edges.
        DirShape {
            name: "committed-with-staged-marker",
            build: |public| {
                write(
                    &public.join(EVENT_LOG),
                    format!("{}\n", committed_line("01SHAPE", 3)).as_bytes(),
                );
                write(&public.join(MARKER_STAGED), &any_marker_bytes());
            },
            expected: RunDirClass::Committed,
        },
        DirShape {
            name: "empty-log",
            build: |public| write(&public.join(EVENT_LOG), b""),
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "blank-first-line-then-run-started",
            build: |public| {
                write(
                    &public.join(EVENT_LOG),
                    format!("\n{}\n", committed_line("01SHAPE", 3)).as_bytes(),
                );
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "first-line-is-not-json",
            build: |public| write(&public.join(EVENT_LOG), b"not json at all\n"),
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "first-line-has-no-schema-to-select-by",
            build: |public| {
                write(
                    &public.join(EVENT_LOG),
                    b"{\"event\":\"run_started\",\"data\":{\"run_id\":\"01SHAPE\"}}\n",
                );
            },
            expected: RunDirClass::Husk,
        },
        DirShape {
            name: "committed-first-line-with-a-torn-tail",
            build: |public| {
                // A torn *tail* is truncated by the next open and was
                // never an event; it says nothing about the first line.
                write(
                    &public.join(EVENT_LOG),
                    format!(
                        "{}\n{{\"ts\":\"t\",\"event\":\"attempt_star",
                        committed_line("01SHAPE", 3)
                    )
                    .as_bytes(),
                );
            },
            expected: RunDirClass::Committed,
        },
        DirShape {
            name: "committed-schema-4",
            build: |public| {
                write(
                    &public.join(EVENT_LOG),
                    format!("{}\n", committed_line("01SHAPE", 4)).as_bytes(),
                );
            },
            expected: RunDirClass::Committed,
        },
    ]
}

#[test]
fn every_publication_prefix_classifies_as_the_packet_names_it() {
    let tree = scratch("shapes");
    let root = tree.path();
    let mut committed = 0usize;
    let mut husks = 0usize;
    let mut indeterminate = 0usize;
    for shape in shapes() {
        let public = root.join(shape.name);
        fs::create_dir_all(&public).expect("shape dir");
        (shape.build)(&public);
        let actual = classify_run_dir(&public);
        assert_eq!(
            actual, shape.expected,
            "shape `{}` classified {actual:?}",
            shape.name
        );
        match actual {
            RunDirClass::Committed => committed += 1,
            RunDirClass::Husk => husks += 1,
            RunDirClass::Indeterminate => indeterminate += 1,
        }
    }
    // Distinct-value counts rather than prose: a grid that had drifted to
    // one class would still pass every assertion above.
    assert_eq!(committed, 5, "committed shapes");
    assert_eq!(husks, 18, "husk shapes");
    // Every shape here is an ordinary regular file read with no signal
    // arranged, so every read delivers bytes or ends. This is the count that
    // says `RunDirClass::Indeterminate` did not leak into ordinary
    // classification when it was added (`SWEEP-CLASSIFY-001`), and it counts
    // what the probe *answered* rather than what the shape declared -- the
    // arms above moved from `shape.expected` to `actual` for exactly that
    // reason, since counting the table would report the table.
    assert_eq!(
        indeterminate, 0,
        "no ordinary publication prefix is unclassifiable"
    );
    // The two marker-bound shapes are the ones a locator-following
    // classifier gets wrong, so their presence is asserted rather than
    // left to the count above.
    let names: Vec<&str> = shapes().iter().map(|shape| shape.name).collect();
    for bound in [
        "marker-bound-private-with-owner-record",
        "marker-bound-private-with-commit-record",
    ] {
        assert!(names.contains(&bound), "the grid lost `{bound}`");
    }
    assert!(
        committed + husks >= 13,
        "the contract's list reads as thirteen shapes at its widest"
    );
}

/// A symlinked `events.jsonl` is a `Husk` **whatever it points at**, and the
/// guard that makes it one is `symlink_metadata` rather than `metadata`.
///
/// That difference is the whole of what narrows the check-to-open race to a swap
/// of a directory entry the census owns, and nothing measured it: the other test
/// that plants a link points it at `/dev/zero`, which `metadata` refuses too
/// because a character device is not a regular file, so both spellings pass it.
/// This link points at a **valid committed log**, which is the one target the
/// two spellings disagree about -- following it answers `Committed` and refusing
/// it answers `Husk`.
///
/// Unix only: a symbolic *file* link on Windows needs a privilege the guest does
/// not grant an ordinary test process, and the suite's other link is gated the
/// same way.
#[cfg(unix)]
#[test]
fn a_symlinked_event_log_is_a_husk_however_valid_its_target() {
    let tree = scratch("symlinked-log");
    let root = tree.path();
    let bytes = format!("{}\n", committed_line("01LINK", 3));

    // The premise, stated rather than assumed: these exact bytes under this
    // exact name are a committed run when the name is the file.
    let direct = root.join("direct");
    write(&direct.join(EVENT_LOG), bytes.as_bytes());
    assert_eq!(
        classify_run_dir(&direct),
        RunDirClass::Committed,
        "the target's own bytes are a committed run, or this measures nothing"
    );

    let target = root.join("a-real-log.jsonl");
    write(&target, bytes.as_bytes());
    let public = root.join("linked");
    fs::create_dir_all(&public).expect("public");
    std::os::unix::fs::symlink(&target, public.join(EVENT_LOG)).expect("symlink");
    assert!(
        fs::symlink_metadata(public.join(EVENT_LOG))
            .expect("stat the link")
            .file_type()
            .is_symlink(),
        "the planted entry must really be a symlink"
    );
    assert_eq!(
        classify_run_dir(&public),
        RunDirClass::Husk,
        "a symlinked events.jsonl is a husk whatever it points at"
    );
}

#[test]
fn a_missing_directory_and_a_missing_log_are_both_husks() {
    let tree = scratch("absent");
    let root = tree.path();
    assert_eq!(classify_run_dir(&root.join("nothing")), RunDirClass::Husk);
    let bare = root.join("bare");
    fs::create_dir_all(&bare).expect("bare");
    assert_eq!(classify_run_dir(&bare), RunDirClass::Husk);
}

/// Where [`endless_log_classification_helper`] is pointed.
const ENDLESS_LOG_DIR: &str = "UPSTROKE_ENDLESS_LOG_DIR";

/// Set when the helper may also *open* the log itself and measure
/// [`first_line`]'s bound over it — true of a device, false of a fifo.
const ENDLESS_LOG_PROBE: &str = "UPSTROKE_ENDLESS_LOG_PROBE";

/// The child half of
/// [`a_run_directory_whose_log_never_ends_is_still_classified`].
///
/// A subprocess rather than a thread, and the reason is the failure mode
/// rather than the success one: a probe that does not terminate cannot be
/// stopped from inside the process it is running in, and the mutation this
/// guards against (an unconditional `read_to_end`) also grows memory
/// without bound while it fails to return. A child can be killed at a
/// deadline; a thread would take the whole suite, and the machine, with it.
#[test]
#[ignore = "subprocess helper"]
fn endless_log_classification_helper() {
    let Ok(dir) = std::env::var(ENDLESS_LOG_DIR) else {
        return;
    };
    assert_eq!(
        classify_run_dir(Path::new(&dir)),
        RunDirClass::Husk,
        "a log with no end holds no newline-terminated run_started"
    );
    // The second axis, and it is only measurable where the source can be
    // opened at all. `classify_run_dir` answering `Husk` is satisfied by a
    // guard that refuses the *name* and by a bound that reads the *bytes*,
    // so on its own it cannot say which one answered — and once
    // `first_committed_line` refuses to open a non-regular file, the
    // endless-device witness would silently stop reaching the bound it was
    // built for (`PR5-RD-001`). Here the child holds the guard's verdict
    // constant and varies the handle: it opens the device itself and asserts
    // the bounded read *also* terminates on it.
    if std::env::var_os(ENDLESS_LOG_PROBE).is_some() {
        let mut device = File::open(Path::new(&dir).join(EVENT_LOG)).expect("the log opens");
        assert_eq!(
            first_line(&mut device),
            Observed::Absent,
            "the bounded read must terminate on the device too, not only the guard"
        );
    }
    std::process::exit(0);
}

/// Run [`endless_log_classification_helper`] against `public` in a child,
/// and fail with `never_returned` if it has not answered within 20 seconds.
///
/// A subprocess, not a thread, for the reason the helper's own comment
/// gives: a probe that does not terminate cannot be stopped from inside its
/// own process, and both shapes this drives — an unbounded `read_to_end`
/// and a blocked `open(2)` — are exactly that.
///
/// Unix-gated because both callers are: `/dev/zero` and `mkfifo` are the two
/// ways to get hold of a non-terminating source without privilege and
/// neither exists on Windows, so on the Windows legs this would be dead
/// code — and their `-D warnings` says so, which is how this gate was found.
#[cfg(unix)]
fn classification_must_answer(public: &Path, probe: bool, never_returned: &str) {
    let helper = format!(
        "{}::endless_log_classification_helper",
        module_path!()
            .split_once("::")
            .expect("this module is not the crate root")
            .1
    );
    let mut command =
        std::process::Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args([helper.as_str(), "--ignored", "--exact"])
        .env(ENDLESS_LOG_DIR, public)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if probe {
        command.env(ENDLESS_LOG_PROBE, "1");
    }
    let mut child = command.spawn().expect("spawn the classification helper");

    let deadline = Instant::now() + Duration::from_secs(20);
    let outcome = loop {
        match child.try_wait().expect("wait on the helper") {
            Some(status) => break Some(status),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let status = outcome.unwrap_or_else(|| panic!("{never_returned}"));
    assert!(
        status.success(),
        "the helper reached a verdict but it was the wrong one, or it died: {status:?}"
    );
}

/// A public run directory whose `events.jsonl` is a **fifo with no writer**
/// is classified, and classified promptly (`PR5-CONF-001`).
///
/// The sibling below plants an endless *device*, whose `open` returns and
/// whose `read` never ends; this plants a source whose `open` itself never
/// returns, which no bound on the read can defend against because the bound
/// is taken by `fstat` on a handle that is never produced. `startup_census`
/// requires every entry to classify before a write command proceeds and the
/// command holds the physical worktree lock across the census, so the
/// consequence is the same one `PR5-RD-001` was repaired for: a lock held
/// for ever by a process that will never make progress.
///
/// The two axes this crosses are the *file type* and the *syscall that
/// meets it*. Held constant: the directory shape, which is a perfectly
/// ordinary public run directory — the only thing that varies from a
/// `Committed` one is the type of the `events.jsonl` entry.
///
/// Unix only, because a fifo is where a blocking `open` can be got hold of
/// without privilege; `mkfifo` has no Windows counterpart at all.
#[cfg(unix)]
#[test]
fn a_run_directory_whose_log_blocks_on_open_is_still_classified() {
    use std::os::unix::fs::FileTypeExt as _;

    let tree = scratch("fifo");
    let root = tree.path();
    let public = root.join("run");
    fs::create_dir_all(&public).expect("public");
    let log = public.join(EVENT_LOG);
    let name = std::ffi::CString::new(log.as_os_str().as_encoded_bytes())
        .expect("a scratch path holds no interior NUL");
    // SAFETY: `name` is a live NUL-terminated path in a directory this test
    // just created; `mkfifo` borrows it for the duration of the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(
        made,
        0,
        "could not plant the fifo: {}",
        std::io::Error::last_os_error()
    );
    assert!(
        fs::symlink_metadata(&log)
            .expect("stat the fifo")
            .file_type()
            .is_fifo(),
        "the planted entry must really be a fifo, or nothing here is measured"
    );
    // The premise, stated rather than assumed: `stat` answers about this
    // entry immediately, so a guard that consults the type before opening
    // can terminate — and that is the only reason one is possible.
    assert_eq!(
        fs::symlink_metadata(&log).expect("stat the fifo").len(),
        0,
        "a fifo declares no length"
    );

    classification_must_answer(
        &public,
        false,
        "classify_run_dir did not return within 20s for an events.jsonl that is a \
             writer-less fifo. `File::open` blocks in the kernel before any bound on the \
             read applies, the startup census would never classify this entry, and the \
             write command would hold the worktree lock for ever (PR5-CONF-001)",
    );
}

/// A public run directory whose `events.jsonl` is a real endless device is
/// classified, and classified *quickly* (`PR5-RD-001`).
///
/// `startup_census` requires **every** run-directory entry to be classified
/// before a write command proceeds, and the write command holds the physical
/// worktree lock while it does that. An entry that never classifies is
/// therefore not a slow census: it is a lock held for ever by a process that
/// will never make progress, and no later command in that worktree can run.
/// (The packet's two answers are `Committed` and `Husk`; the probe also has
/// `RunDirClass::Indeterminate` for a read it could not finish, and this
/// device is not that shape -- it delivers bytes and never ends, so the
/// bound that stops it here is the file's own declared length.)
///
/// Unix only because `/dev/zero` is where a source with no end can be got
/// hold of without privilege. The platform-free half of the same claim —
/// that the probe spends a finite budget and stops — is
/// `the_first_line_probe_spends_its_budget_and_stops`, which runs on the
/// Windows legs too.
///
/// **The child probes the device as well as the directory**, and that is not
/// decoration (`PR5-CONF-001`). Once `first_committed_line` refuses to open
/// anything that is not a regular file, this planted symlink is answered by
/// the *guard*, so the classification alone would no longer reach the bound
/// this test exists for — a green `Husk` would mean the name was refused and
/// say nothing about the read. The child therefore holds the class constant
/// and varies the handle: it asserts `Husk`, then opens the real device and
/// asserts the bounded read terminates on it too. Both assertions run inside
/// the same 20-second deadline, so either one failing to *return* fails
/// here rather than hanging the suite.
#[cfg(unix)]
#[test]
fn a_run_directory_whose_log_never_ends_is_still_classified() {
    let tree = scratch("endless");
    let root = tree.path();
    let public = root.join("run");
    fs::create_dir_all(&public).expect("public");
    assert!(
        Path::new("/dev/zero").exists(),
        "this host has no endless device, so nothing here is measured"
    );
    std::os::unix::fs::symlink("/dev/zero", public.join(EVENT_LOG)).expect("symlink");
    // The device is what the probe will actually meet: a handle that opens,
    // declares no length, and never reaches end of file.
    let device = File::open(public.join(EVENT_LOG)).expect("the log opens");
    assert_eq!(
        device.metadata().expect("stat").len(),
        0,
        "a character device declares no length, which is the probe's budget"
    );
    drop(device);

    classification_must_answer(
        &public,
        true,
        "classify_run_dir or first_line did not return within 20s for an events.jsonl \
             that never ends. The startup census would never classify this entry and the \
             write command would hold the worktree lock for ever (PR5-RD-001)",
    );
}

// =======================================================================
// Readers by commitment
// =======================================================================

/// A repository holding one committed run, one husk older than it and one
/// husk newer than it — so a reader that returned husks would be caught
/// whichever end of the sort it went wrong at.
///
/// The guard comes back with the path because it owns the root the path is
/// under: dropping it here would reclaim the tree before the caller's first
/// assertion. The caller binds it to `_tree` for its own scope.
fn repo_with_a_committed_run_between_two_husks(tag: &str) -> (ScratchTree, PathBuf) {
    let tree = scratch(tag);
    let repo = tree.path().join("repo");
    fs::create_dir_all(runs_root(&repo).join("01AAAHUSK")).expect("older husk");
    write(
        &public_dir(&repo, "01AAAHUSK").join(PLAN),
        b"{\"tasks\":[]}",
    );
    commit_run(&repo, "01BBBRUN");
    fs::create_dir_all(runs_root(&repo).join("01ZZZHUSK")).expect("newer husk");
    write(
        &public_dir(&repo, "01ZZZHUSK").join(MARKER),
        &any_marker_bytes(),
    );
    (tree, repo)
}

/// Every reader **in this module**, crossed with every husk **shape** —
/// the second axis, and the one this fixture used to be too narrow on.
///
/// `startup_census` names five readers — `list_runs`, `latest_run`,
/// `resolve_run_id`, `find_question`, `status` — and four of them live
/// here. The fifth is the `status` command, which reaches run directories
/// through `resolve_run_id` and `husk_report`, and its husk behaviour is
/// pinned in its own module by
/// `status_asked_for_a_husk_id_names_which_husk_it_is`.
///
/// Four readers against two shapes caught any reader that simply stopped
/// filtering: `find_question` scanning `run_dir_names`, and `latest_run`
/// taking the newest directory, both die here. What it could not see was a
/// shape it did not build. Its husks are a markerless directory carrying
/// content and one with a **well-formed** marker, and
/// `a_committed_run_is_never_excluded_because_of_a_marker` uses well-formed
/// markers too — so a filter that admitted exactly the *malformed-marker*
/// husk changed no measured answer, and the readers' behaviour over that
/// shape was unpinned in both directions. Measured surviving the whole
/// suite on Linux and on the Windows guest.
///
/// `01ZZZMALFORMED` is therefore built to win every reader it could: it
/// sorts lexically last, so `latest_run` would take it, and it carries the
/// question id being searched for, so `find_question` would return it.
#[test]
fn every_reader_returns_committed_directories_only() {
    let (_tree, repo) = repo_with_a_committed_run_between_two_husks("readers");
    // The third shape: a marker that is present and unparseable. Not a
    // fifth reader — the four this module owns are all here already, and
    // the fifth, `status`, is pinned in `status.rs` — a third *shape*.
    let malformed = public_dir(&repo, "01ZZZMALFORMED");
    fs::create_dir_all(&malformed).expect("malformed-marker husk");
    write(&malformed.join(MARKER), b"{ not json at all");
    for husk in ["01AAAHUSK", "01ZZZHUSK", "01ZZZMALFORMED"] {
        let questions = public_dir(&repo, husk).join("questions");
        fs::create_dir_all(&questions).expect("questions");
        fs::write(questions.join("q-HUSK.json"), "{}").expect("question");
    }
    let questions = public_dir(&repo, "01BBBRUN").join("questions");
    fs::create_dir_all(&questions).expect("questions");
    fs::write(questions.join("q-REAL.json"), "{}").expect("question");

    assert_eq!(list_runs(&repo), ["01BBBRUN"], "list_runs");
    assert_eq!(latest_run(&repo).as_deref(), Some("01BBBRUN"), "latest_run");
    assert_eq!(
        resolve_run_id(&repo, "01BBBRUN").expect("the committed run resolves"),
        "01BBBRUN"
    );
    for husk in ["01AAAHUSK", "01ZZZHUSK", "01ZZZMALFORMED"] {
        let error = resolve_run_id(&repo, husk).expect_err("a husk is not a run");
        assert!(
            error.to_string().contains("never recorded a committed"),
            "resolve_run_id must say why: {error}"
        );
    }
    assert_eq!(
        find_question(&repo, "q-REAL")
            .expect("the committed run's question")
            .run_id,
        "01BBBRUN"
    );
    let error = find_question(&repo, "q-HUSK").expect_err("a husk's question is not findable");
    assert!(error.to_string().contains("no question"), "{error}");

    // And the husks are still there: a reader observes, it never reclaims.
    assert_eq!(
        list_husks(&repo),
        ["01AAAHUSK", "01ZZZHUSK", "01ZZZMALFORMED"]
    );
    assert_eq!(run_dir_names(&repo).len(), 4);
}

#[test]
fn a_committed_run_is_never_excluded_because_of_a_marker() {
    // The other half of the behaviour change, and the half a plausible
    // suite forgets: `run_creation` says readers "never return a directory
    // without a committed run_started **and never hide one because of a
    // marker**". Both marker shapes, and with a newer husk present so the
    // committed run has to win `latest_run` on its merits.
    let tree = scratch("markedcommitted");
    let repo = tree.path().join("repo");
    commit_run(&repo, "01AAAMARKED");
    commit_run(&repo, "01BBBSTAGED");
    write(
        &public_dir(&repo, "01AAAMARKED").join(MARKER),
        &any_marker_bytes(),
    );
    write(
        &public_dir(&repo, "01BBBSTAGED").join(MARKER_STAGED),
        &any_marker_bytes(),
    );
    fs::create_dir_all(runs_root(&repo).join("01ZZZHUSK")).expect("newer husk");

    assert_eq!(list_runs(&repo), ["01AAAMARKED", "01BBBSTAGED"]);
    assert_eq!(
        latest_run(&repo).as_deref(),
        Some("01BBBSTAGED"),
        "a committed-but-marked run is the latest run, and a husk newer \
             than it does not become one"
    );
    for id in ["01AAAMARKED", "01BBBSTAGED"] {
        assert_eq!(resolve_run_id(&repo, id).expect("resolves"), id);
        assert_eq!(
            classify_run_dir(&public_dir(&repo, id)),
            RunDirClass::Committed
        );
    }
}

// =======================================================================
// The private half's ownership
// =======================================================================

const BOUND_RUN: &str = "01BOUNDHUSK000000000000000";
const BOUND_INCARNATION: &str = "01INCARNATION00000000000000";

/// A husk at P3b–P5: the marker published, the private half created, the
/// owner record published, and no commit record. The one shape the proof
/// is supposed to accept.
struct BoundHusk {
    /// The guard over the root [`BoundHusk::new`] acquired, kept for the
    /// husk's whole life so the tree is reclaimed when the husk drops --
    /// on a panicking assertion as much as on a normal return. `None` when
    /// the caller supplied a root it guards itself ([`BoundHusk::at`]).
    _tree: Option<ScratchTree>,
    root: PathBuf,
    repo: PathBuf,
    private_root: PathBuf,
    repo_key: RepoKey,
    /// Where the private half's bytes are written.
    private: PathBuf,
    marker: CreatingMarker,
    owner: OwnerRecord,
    /// A locator-observation fault a case arms for this husk's locator,
    /// dropped (and so removed) with the husk.
    _fault: Option<super::LocatorMetadataFault>,
}

impl BoundHusk {
    fn new(tag: &str) -> Self {
        let tree = scratch(tag);
        let mut husk = Self::at(tree.path().to_path_buf());
        husk._tree = Some(tree);
        husk
    }

    /// The same husk, under a root the caller already owns.
    ///
    /// Extracted from [`Self::new`] so that a fixture can be built inside
    /// an acquired `scratch_tree` root rather than beside one: the
    /// committed-record witness needs both — a husk the ownership proof
    /// refuses, and a root the scratch token authorises reclaiming.
    fn at(root: PathBuf) -> Self {
        let repo = root.join("repo");
        let private_root = root.join("private");
        let public = public_dir(&repo, BOUND_RUN);
        fs::create_dir_all(&public).expect("public");
        fs::create_dir_all(private_root.join("runs")).expect("runs root");
        let private = fs::canonicalize(private_root.join("runs"))
            .expect("canonical runs root")
            .join(BOUND_RUN);
        let repo_key = RepoKey::v1(&root.join("git-dir"));
        let policy = crate::runner::policy::host_policy();
        let marker = CreatingMarker {
            run_id: BOUND_RUN.to_owned(),
            repo_key: repo_key.as_str().to_owned(),
            private_dir: private.to_string_lossy().into_owned(),
            incarnation: BOUND_INCARNATION.to_owned(),
            pid: std::process::id(),
            runner_policy_sha256: runner_policy_sha256(&policy),
        };
        let owner = OwnerRecord {
            run_id: BOUND_RUN.to_owned(),
            repo_key: repo_key.as_str().to_owned(),
            public_dir: fs::canonicalize(&public)
                .expect("canonical public")
                .to_string_lossy()
                .into_owned(),
            incarnation: BOUND_INCARNATION.to_owned(),
            runner: policy,
        };
        Self {
            // `at` is handed a root the caller guards; `new` puts its own
            // guard in immediately after this returns.
            _tree: None,
            root,
            repo,
            private_root,
            repo_key,
            private,
            marker,
            owner,
            _fault: None,
        }
    }

    fn public(&self) -> PathBuf {
        public_dir(&self.repo, BOUND_RUN)
    }

    /// Publish both halves through the funnels, in the packet's order.
    fn publish(&self) {
        let hooks = &mut NoHooks;
        let public = self.public();
        create_public_dir(&public, hooks).expect("P0");
        stage_marker(&public, &self.marker, hooks).expect("P1a");
        publish_marker(&public, hooks).expect("P1b");
        create_private_dir(&self.private, hooks).expect("P3");
        stage_owner_record(&self.private, &self.owner, hooks).expect("P3a");
        publish_owner_record(&self.private, hooks).expect("P3b");
    }

    fn prove(&self) -> PrivateHalfOwnership {
        prove_private_half_ownership(&self.public(), &self.repo_key, &self.private_root)
    }
}

/// Every file below `root`, by relative path, so "byte-identical
/// afterwards" is an assertion rather than a hope.
fn snapshot_tree(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(bytes) = fs::read(&path) {
                out.insert(
                    path.strip_prefix(root).unwrap_or(&path).to_path_buf(),
                    bytes,
                );
            }
        }
    }
    out
}

/// A directory link: a POSIX symlink, or on Windows a **junction**.
///
/// `mklink /J` rather than `/D` because a junction needs no privilege and
/// is exactly the reparse point `expected_failures_refusals[0]` names
/// beside a symlink. A refusal that only fired on POSIX symlinks would
/// pass every Linux test and refuse nothing on the platform the word
/// "junction" is about.
fn link_dir(link: &Path, target: &Path) {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).expect("symlink");
    }
    #[cfg(windows)]
    {
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .expect("mklink runs");
        assert!(
            output.status.success(),
            "creating a junction must succeed; an unmakeable junction is a \
                 failure of this test, never a skip: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert!(
        fs::symlink_metadata(link).is_ok(),
        "the link must exist afterwards"
    );
}

/// What a case expects the proof to answer.
#[derive(Debug, PartialEq, Eq)]
enum Expect {
    Proven,
    Nothing(UnboundShape),
    /// The kind, and — when the owner record is what disagreed — the field.
    Retained(&'static str, Option<OwnerField>),
}

struct ProofCase {
    name: &'static str,
    /// Applied to the records before publication.
    before: fn(&mut BoundHusk),
    /// Applied to the bytes on disk after publication.
    after: fn(&BoundHusk),
    expect: Expect,
}

fn nothing_after(_: &BoundHusk) {}

/// One case per conjunct, because every conjunct is separately droppable
/// and a suite testing the happy path plus one negative passes with any
/// single one removed.
fn proof_cases() -> Vec<ProofCase> {
    vec![
        ProofCase {
            name: "a bound husk without a commit record yields a token",
            before: nothing,
            after: nothing_after,
            expect: Expect::Proven,
        },
        ProofCase {
            name: "malformed marker",
            before: nothing,
            after: |husk| write(&husk.public().join(MARKER), b"{ not json at all"),
            expect: Expect::Retained("marker-unparseable", None),
        },
        ProofCase {
            name: "forged marker naming a foreign run",
            before: |husk| husk.marker.run_id = "01FOREIGNRUN00000000000000".to_owned(),
            after: nothing_after,
            expect: Expect::Retained("marker-run-id-mismatch", None),
        },
        ProofCase {
            name: "copied husk from another repository",
            before: |husk| {
                husk.marker.repo_key = RepoKey::v1(&husk.root.join("another-git-dir"))
                    .as_str()
                    .to_owned();
            },
            after: nothing_after,
            expect: Expect::Retained("marker-repo-key-mismatch", None),
        },
        ProofCase {
            name: "locator outside the authorized private root",
            before: |husk| {
                let foreign = husk.root.join("foreign-root").join("runs");
                fs::create_dir_all(&foreign).expect("foreign root");
                husk.private = fs::canonicalize(&foreign)
                    .expect("canonical foreign root")
                    .join(BOUND_RUN);
                husk.marker.private_dir = husk.private.to_string_lossy().into_owned();
            },
            after: nothing_after,
            expect: Expect::Retained("locator-outside-authorized-root", None),
        },
        ProofCase {
            name: "locator through a reparse point",
            before: |husk| {
                let real = husk.private_root.join("elsewhere");
                fs::create_dir_all(&real).expect("real private half");
                let link = husk.private_root.join("runs").join(BOUND_RUN);
                link_dir(&link, &real);
                // The marker records the *link*, which is what a census
                // has to follow and what the chain check has to refuse.
                husk.private = link.clone();
                husk.marker.private_dir = link.to_string_lossy().into_owned();
            },
            after: nothing_after,
            expect: Expect::Retained("locator-through-reparse-point", None),
        },
        ProofCase {
            // `PR12-INV9-UNREADABLE-PRIVATE-LOCATOR`: only a confirmed
            // `NotFound` is a target that does not exist. A stat the
            // filesystem refuses, here `EACCES` through the test build's
            // fault for exactly this locator, is a private half whose
            // existence is unknown, retained with its locator -- beside the
            // NotFound case below, which is still nothing bound.
            name: "a locator whose metadata the filesystem will not give",
            before: |husk| {
                husk._fault = Some(super::LocatorMetadataFault::arm(
                    &husk.private,
                    std::io::ErrorKind::PermissionDenied,
                ));
            },
            after: nothing_after,
            expect: Expect::Retained("locator-unreadable", None),
        },
        ProofCase {
            name: "private target without an owner record",
            before: nothing,
            after: |husk| {
                fs::remove_file(husk.private.join(OWNER_RECORD)).expect("remove owner record");
            },
            expect: Expect::Retained("owner-record-missing", None),
        },
        ProofCase {
            name: "owner record that cannot be read",
            before: nothing,
            after: |husk| write(&husk.private.join(OWNER_RECORD), b"{ not json"),
            expect: Expect::Retained("owner-record-unparseable", None),
        },
        ProofCase {
            name: "owner record disagreeing on run id",
            before: |husk| husk.owner.run_id = "01OTHERRUN0000000000000000".to_owned(),
            after: nothing_after,
            expect: Expect::Retained("owner-record-disagrees", Some(OwnerField::RunId)),
        },
        ProofCase {
            name: "owner record disagreeing on repo key",
            before: |husk| {
                husk.owner.repo_key = RepoKey::v1(&husk.root.join("third-git-dir"))
                    .as_str()
                    .to_owned();
            },
            after: nothing_after,
            expect: Expect::Retained("owner-record-disagrees", Some(OwnerField::RepoKey)),
        },
        ProofCase {
            name: "owner record disagreeing on public path",
            before: |husk| {
                husk.owner.public_dir = husk
                    .root
                    .join("some-other-run-directory")
                    .to_string_lossy()
                    .into_owned();
            },
            after: nothing_after,
            expect: Expect::Retained("owner-record-disagrees", Some(OwnerField::PublicDir)),
        },
        ProofCase {
            name: "owner record disagreeing on incarnation",
            before: |husk| husk.owner.incarnation = "01ANOTHERINCARNATION000000".to_owned(),
            after: nothing_after,
            expect: Expect::Retained("owner-record-disagrees", Some(OwnerField::Incarnation)),
        },
        ProofCase {
            name: "owner record naming another runner boundary",
            before: |husk| husk.owner.runner = another_policy(),
            after: nothing_after,
            expect: Expect::Retained("owner-record-disagrees", Some(OwnerField::RunnerDigest)),
        },
        ProofCase {
            name: "marker-less husk carrying run-scoped content",
            before: nothing,
            after: |husk| {
                fs::remove_file(husk.public().join(MARKER)).expect("remove marker");
                write(&lock_file(&husk.public()), b"");
            },
            expect: Expect::Retained("markerless-with-content", None),
        },
        ProofCase {
            // `SWEEP-CLASSIFY-009`: a listing that fails is not a bare
            // directory. A file where the directory was is the failure every
            // platform gives the same way, as root too -- `ENOTDIR` on Unix,
            // `ERROR_DIRECTORY` on Windows, neither `NotFound`. The
            // permission-bit shape the finding is about is
            // `a_public_directory_that_cannot_be_listed_is_retained`.
            name: "public directory the filesystem will not list",
            before: nothing,
            after: |husk| {
                fs::remove_dir_all(husk.public()).expect("remove the public directory");
                write(&husk.public(), b"a file where the public directory was");
            },
            expect: Expect::Retained("public-dir-unreadable", None),
        },
        ProofCase {
            name: "private half carrying a commit record",
            before: nothing,
            after: |husk| write(&husk.private.join(COMMIT_RECORD), b"{}"),
            expect: Expect::Retained("possibly-committed", None),
        },
        ProofCase {
            name: "bare public directory",
            before: nothing,
            after: |husk| {
                fs::remove_file(husk.public().join(MARKER)).expect("remove marker");
            },
            expect: Expect::Nothing(UnboundShape::Bare),
        },
        ProofCase {
            name: "staged marker only",
            before: nothing,
            after: |husk| {
                fs::rename(
                    husk.public().join(MARKER),
                    husk.public().join(MARKER_STAGED),
                )
                .expect("unpublish the marker");
            },
            expect: Expect::Nothing(UnboundShape::StagedMarkerOnly),
        },
        ProofCase {
            name: "marker whose recorded target is gone",
            before: nothing,
            after: |husk| {
                fs::remove_dir_all(&husk.private).expect("remove the private half");
            },
            expect: Expect::Nothing(UnboundShape::TargetAbsent),
        },
    ]
}

/// A second host policy, distinguishable from `host_policy()` by its
/// canonical bytes and therefore by its digest.
fn another_policy() -> RunnerPolicy {
    let mut policy = crate::runner::policy::host_policy();
    policy.credential_volumes = Some(std::collections::BTreeMap::from([(
        "claude-code".to_owned(),
        "upstroke-creds".to_owned(),
    )]));
    policy
}

/// Conjunct 5 binds the locator to **this run's basename**, not merely to
/// the authorized `runs` directory (`PR5-RUNDIR-022`).
///
/// `scope` is "locator chain without reparse points canonicalizing to
/// `<authorized private root>/runs/<basename>`" — an equality. The grid's
/// own conjunct-5 case points the locator at a *foreign root*, which a
/// `starts_with` prefix test rejects exactly as an equality does, so the
/// conjunct was proven to reject another root and never asked the question
/// the sentence is about. These are the two shapes a prefix test admits: a
/// **sibling** run's private half, and a path **nested** inside this run's
/// own. The first is the one that matters — under it a proof for run A
/// authorizes deleting run B's private half, and
/// `tests_acceptance.seam_tests[3]` says "no census can bind another run's
/// private half to a husk".
///
/// A separate test rather than two more `proof_cases` entries: that grid
/// asserts one *distinct* `RetainReason` per case, so two more cases
/// refusing for the same reason would fail it, and the property it is
/// asserting — every conjunct separately covered — is worth keeping.
#[test]
fn a_locator_beside_or_below_this_runs_private_half_cannot_authorize_deletion() {
    type Build = fn(&mut BoundHusk) -> PathBuf;
    let cases: Vec<(&str, Build)> = vec![
        (
            "a sibling run under the authorized runs directory",
            |husk| {
                let sibling = husk
                    .private_root
                    .join("runs")
                    .join("01SIBLINGRUN0000000000000");
                fs::create_dir_all(&sibling).expect("the sibling private half");
                write(&sibling.join("evidence"), b"another run's private half");
                fs::canonicalize(&sibling).expect("canonical sibling")
            },
        ),
        ("a path nested below this run's private half", |husk| {
            let nested = husk
                .private_root
                .join("runs")
                .join(BOUND_RUN)
                .join("transcripts");
            fs::create_dir_all(&nested).expect("the nested directory");
            fs::canonicalize(&nested).expect("canonical nested")
        }),
    ];
    for (index, (name, build)) in cases.into_iter().enumerate() {
        let mut husk = BoundHusk::new(&format!("locator-prefix{index}"));
        let target = build(&mut husk);
        husk.private = target.clone();
        husk.marker.private_dir = target.to_string_lossy().into_owned();
        husk.publish();
        let before = snapshot_tree(&target);

        match husk.prove() {
            PrivateHalfOwnership::Retained(reason) => assert_eq!(
                reason.kind(),
                "locator-outside-authorized-root",
                "{name}: {reason}"
            ),
            other => panic!(
                "{name}: a locator that is not <authorized>/runs/<basename> handed out \
                     {other:?}"
            ),
        }
        assert_eq!(
            snapshot_tree(&target),
            before,
            "{name}: and the refusal touched nothing"
        );
    }
}

/// `owner.json` **absent** and `committed.json` **present**: the fourth
/// cell of two axes the grid covers only one at a time.
///
/// The grid has both singles — "private target without an owner record"
/// answers `owner-record-missing`, "private half carrying a commit record"
/// answers `possibly-committed` — and neither is the crossing. Measured:
/// an arm answering `Proven` for exactly this cell survived the whole
/// suite, and `Proven` here is a `PrivateHalfProof`, the deletion token and
/// the only key to `remove_private_husk`, handed out for a half that may
/// have crossed P5b.
///
/// **Standalone rather than a `ProofCase` row, and it has to be.** The grid
/// asserts that no two cases produce the same `RetainReason` ("two cases
/// produced the same reason, so one conjunct is untested"), and this cell
/// answers `owner-record-missing`, which the single-axis case already
/// claims — so the crossing cannot be written as a row at all. The grid's
/// own shape is part of why the crossing was missing.
///
/// The conjunct **order** is what decides which reason comes out: the owner
/// check precedes the commit check, so this cell reports the missing record
/// rather than the possible commit. Both are safe — neither yields a token
/// — but they are different things to tell an operator, and nothing else
/// pins which one it is.
#[test]
fn probe_a_commit_record_without_an_owner_record_yields_no_token() {
    let husk = BoundHusk::new("probe-commit-no-owner");
    husk.publish();
    fs::remove_file(husk.private.join(OWNER_RECORD)).expect("remove the owner record");
    write(&husk.private.join(COMMIT_RECORD), b"{}");
    let before = snapshot_tree(&husk.private);

    match husk.prove() {
        PrivateHalfOwnership::Retained(reason) => {
            assert_eq!(reason.kind(), "owner-record-missing");
        }
        other => {
            panic!("a private half that may have crossed P5b must never be proven: {other:?}")
        }
    }
    assert_eq!(
        snapshot_tree(&husk.private),
        before,
        "the private half is byte-identical after the proof"
    );
}

/// `owner.json.tmp` present and `owner.json` absent — what an interrupted
/// P3b leaves — is not a record, and yields no token.
///
/// Neither axis alone can see the difference. `PR5-RUNDIR-045`'s fixture
/// leaves the staging file where the published record is also present, and
/// `PR5-RUNDIR-024`'s has neither file, so a proof that fell back from
/// `owner.json` to `owner.json.tmp` changed no measured answer: an
/// interrupted publication read as a completed one, and a record that was
/// never durable became proof of ownership. That fallback survived the
/// whole suite.
///
/// The fixture is built by **unpublishing** — renaming the published record
/// back to its staging name — so the half on disk is exactly the state P3a
/// leaves and P3b has not yet finished. Both halves are compared byte for
/// byte afterwards, the staging file included, so an implementation that
/// consumed or tidied it up cannot pass either.
#[test]
fn probe_an_owner_staging_file_is_not_an_owner_record() {
    let husk = BoundHusk::new("probe-owner-staged-only");
    husk.publish();
    fs::rename(
        husk.private.join(OWNER_RECORD),
        husk.private.join(OWNER_RECORD_STAGED),
    )
    .expect("unpublish the owner record");
    let before_private = snapshot_tree(&husk.private);
    let before_public = snapshot_tree(&husk.public());

    match husk.prove() {
        PrivateHalfOwnership::Retained(reason) => {
            assert_eq!(reason.kind(), "owner-record-missing");
        }
        other => panic!("an interrupted publication is not a proof of ownership: {other:?}"),
    }
    assert!(
        husk.private.join(OWNER_RECORD_STAGED).is_file(),
        "the staging file is still where the interruption left it"
    );
    assert_eq!(
        snapshot_tree(&husk.private),
        before_private,
        "the private half is byte-identical after the proof"
    );
    assert_eq!(
        snapshot_tree(&husk.public()),
        before_public,
        "and so is the public half"
    );
}

/// The marker really is removed **last**, observed by interrupting the
/// removal (`PR5-RUNDIR-065`).
///
/// `startup_census`: "the public directory is removed with the marker last
/// (`RunDir.RemovePublicHusk`), **so a kill mid-census leaves a husk the
/// next census completes**". The clause after the comma is the whole point
/// of the ordering, and the test above cannot see it — its `After` hook
/// runs once the directory is already gone, so both observations are the
/// same under either order. Its own comment says what would work ("a kill
/// before the marker's own unlink must leave the marker there") and it does
/// not do it.
///
/// The interruption is a **real** failed removal rather than an injection,
/// because there is no injectable coordinate inside the loop and inventing
/// one would mean a new point in a frozen enum. `zz-blocked` sorts after
/// `plan.json`, so the loop provably got partway: an earlier entry is gone
/// and a later one failed.
///
/// Unix only. The fixture needs a removal that fails, and file permissions
/// are how one is built without privilege; a process running as root would
/// defeat them, which is why the precondition is asserted rather than
/// assumed — this fails loudly there rather than passing vacuously.
#[cfg(unix)]
#[test]
fn a_public_husk_removal_that_fails_partway_leaves_the_marker_that_locates_it() {
    use std::os::unix::fs::PermissionsExt as _;

    let husk = BoundHusk::new("publiclast-interrupted");
    husk.publish();
    let public = husk.public();
    write(&public.join(PLAN), b"{}");
    let blocked = public.join("zz-blocked");
    write(
        &blocked.join("inside.txt"),
        b"content the removal cannot reach",
    );
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o500)).expect("seal it");
    assert!(
        fs::remove_dir_all(&blocked).is_err(),
        "this fixture needs a removal that fails, and here one does not — a process with              the privilege to ignore the permission bits cannot measure this"
    );
    assert!(public.join(MARKER).is_file(), "the husk has its marker");

    let error = remove_public_husk(&public, &mut NoHooks)
        .expect_err("the removal cannot finish, so it returns the failure");

    assert!(
        public.join(MARKER).is_file(),
        "the marker survived the failure and still locates this husk for the next              census: {error}"
    );
    assert!(
        !public.join(PLAN).exists(),
        "and the loop really got partway — an earlier entry was removed"
    );
    assert!(
        public.exists(),
        "the public directory itself is still there"
    );

    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o700)).expect("unseal");
    // And once the obstruction is gone the same call finishes the job,
    // which is what "the next census completes" means.
    remove_public_husk(&public, &mut NoHooks).expect("the next census completes it");
    assert!(!public.exists(), "including the marker and the directory");
}

/// A public half whose only content is a regular file named `.creating.tmp`
/// is **removed**, not retained.
///
/// The shape and the removal are each exercised and never composed. The
/// grid's "staged marker only" case asserts `NothingBound(StagedMarkerOnly)`
/// and stops at the classification; every fixture that reaches
/// `remove_public_husk` drives a husk carrying a **published** marker plus
/// other content. So a removal that skipped the staging file the way it
/// skips the published marker left the directory non-empty and its final
/// `remove_dir` failing, with nothing in the suite to observe it — measured
/// surviving on Linux and on the Windows guest.
///
/// `startup_census` (i) reclaims "a bare directory or one holding only a
/// staged `.creating.tmp`", and the census reaching it is the whole
/// obligation: retained-as-markerless-content is the outcome this shape
/// must never get.
///
/// The retry half **reconstructs** the state an interrupted first pass
/// leaves — the other content gone, the staging file and the directory
/// still there — rather than interrupting a real one. Building a genuine
/// mid-loop failure needs a removal that fails, which is a permission
/// fixture and therefore Unix-only
/// (`a_public_husk_removal_that_fails_partway_leaves_the_marker_that_locates_it`
/// is exactly that and is `#[cfg(unix)]`). What convergence needs is that
/// the *state* is reached and finished, and this reaches it on both
/// platforms.
#[test]
fn probe_a_staged_marker_only_public_husk_is_removed() {
    let tree = scratch("probe-stagedonly");
    let root = tree.path();

    let public = root.join("runs").join("01STAGEDONLY");
    fs::create_dir_all(&public).expect("public directory");
    write(&public.join(MARKER_STAGED), b"{}");
    remove_public_husk(&public, &mut NoHooks).expect("the census removes a staged-marker husk");
    assert!(
        !public.exists(),
        "the public directory itself is gone, staging file and all"
    );

    // And it converges across an interrupted first pass.
    let retried = root.join("runs").join("01RETRY");
    fs::create_dir_all(&retried).expect("public directory");
    write(&retried.join(MARKER_STAGED), b"{}");
    write(&retried.join(PLAN), b"{}");
    fs::remove_file(retried.join(PLAN)).expect("the interrupted pass got this far");
    remove_public_husk(&retried, &mut NoHooks).expect("the retry converges");
    assert!(!retried.exists(), "the next census finishes the job");
}

/// A marker-less husk whose one entry is named `.creating.tmp` and is not a
/// regular file, built from a published husk with its marker removed: `plant`
/// puts that entry at the path it is given.
fn husk_with_staged_name(tag: &str, plant: impl FnOnce(&BoundHusk, &Path)) -> BoundHusk {
    let husk = BoundHusk::new(tag);
    husk.publish();
    let public = husk.public();
    fs::remove_file(public.join(MARKER)).expect("remove marker");
    plant(&husk, &public.join(MARKER_STAGED));
    assert_eq!(
        read_dir_names(&public).expect("the public directory lists"),
        vec![OsString::from(MARKER_STAGED)],
        "the husk's one entry has the staged marker's name"
    );
    husk
}

/// A directory named `.creating.tmp` is content, not the staged marker
/// (`PR369-STAGED-NAME-NOT-A-FILE`), and is retained with what it holds.
///
/// `StagedMarkerOnly` was removed by `remove_file`, which a directory refuses
/// (`EISDIR` on Linux); it is now unlinked only while it is a regular file,
/// and the `remove_dir` that follows refuses the husk while the directory is
/// still in it. Either way, on every census, so a proof that answered it from
/// the name alone planned a removal that could never succeed while `status`
/// said the next write command would reclaim the husk. The base swept such a
/// directory whole instead, deleting content no listing showed. The answer is
/// neither: a marker-less husk carrying content.
///
/// A separate test rather than a `proof_cases` entry, for the reason
/// `a_locator_beside_or_below_this_runs_private_half_cannot_authorize_deletion`
/// gives: that grid asserts one distinct `RetainReason` per case, and its
/// "marker-less husk carrying run-scoped content" case already answers
/// `markerless-with-content`, so a second such case fails it (measured).
#[test]
fn a_directory_named_like_the_staged_marker_is_retained_as_content() {
    type Fill = fn(&Path);
    let cases: Vec<(&str, Fill)> = vec![
        ("an empty directory", |_| {}),
        ("a populated directory", |staged| {
            write(
                &staged.join(EVENT_LOG),
                b"content no listing of the husk shows",
            );
            write(
                &staged.join("nested").join("inside.txt"),
                b"and deeper still",
            );
        }),
    ];
    for (index, (name, fill)) in cases.into_iter().enumerate() {
        let husk = husk_with_staged_name(&format!("staged-name-dir{index}"), |_, staged| {
            fs::create_dir(staged).expect("a directory named like the staged marker");
            fill(staged);
        });
        let staged = husk.public().join(MARKER_STAGED);
        let listed = read_dir_names(&staged).expect("the directory lists");
        let before = snapshot_tree(&staged);

        match husk.prove() {
            PrivateHalfOwnership::Retained(reason) => {
                assert_eq!(reason.kind(), "markerless-with-content", "{name}: {reason}");
            }
            other => panic!(
                "{name}: a directory named `{MARKER_STAGED}` is content, not the staged \
                     marker: {other:?}"
            ),
        }
        assert!(staged.is_dir(), "{name}: the directory is left in place");
        assert_eq!(
            read_dir_names(&staged).expect("the directory still lists"),
            listed,
            "{name}: with every entry it held"
        );
        assert_eq!(
            snapshot_tree(&staged),
            before,
            "{name}: and every byte of them"
        );
    }
}

/// A husk on disk in `shape`, built through the creation funnels and checked
/// against the ownership proof, so the fixture is the shape the proof plans
/// for and not merely one that looks like it.
///
/// `Bare` is P0 and `StagedMarkerOnly` is P1a, with no private half. The
/// `TargetAbsent` husk carries a plan beside its marker, so its removal has
/// content to list and remove before the marker.
fn unbound_husk(tag: &str, shape: UnboundShape) -> BoundHusk {
    let husk = BoundHusk::new(tag);
    let public = husk.public();
    match shape {
        UnboundShape::Bare => create_public_dir(&public, &mut NoHooks).expect("P0"),
        UnboundShape::StagedMarkerOnly => {
            create_public_dir(&public, &mut NoHooks).expect("P0");
            stage_marker(&public, &husk.marker, &mut NoHooks).expect("P1a");
        }
        UnboundShape::TargetAbsent => {
            husk.publish();
            fs::remove_dir_all(&husk.private).expect("remove the private half");
            write(&public.join(PLAN), b"{}");
        }
    }
    match husk.prove() {
        PrivateHalfOwnership::NothingBound(proved) => {
            assert_eq!(proved, shape, "the fixture is the shape it is built as");
        }
        other => panic!("{shape:?}: the fixture must bind nothing private: {other:?}"),
    }
    husk
}

/// A `StagedMarkerOnly` plan applied after the staged marker was replaced by
/// a link of the same name leaves the link, what it reaches and the directory
/// (`PR369-STAGED-REPLACEMENT-DELETED`).
///
/// The proof planned the shape while `.creating.tmp` was a regular file; the
/// removal used to unlink that name unconditionally, so whatever stood there
/// when it ran went, the directory was empty, and `remove_dir` removed it too.
/// The reviewer's replacement was a live Unix socket; a directory link is the
/// same "not a regular file" on every platform and has no `sun_path` length
/// limit. Measured: with the unlink made unconditional again, this fails on
/// Linux.
#[test]
fn a_staged_marker_replaced_by_a_link_is_left_in_place() {
    let husk = unbound_husk("staged-replaced-link", UnboundShape::StagedMarkerOnly);
    let public = husk.public();
    let staged = public.join(MARKER_STAGED);
    let target = husk.root.join("reached-by-the-replacement");
    let reached: &[u8] = b"content the replacement reaches";
    write(&target.join("inside.txt"), reached);
    fs::remove_file(&staged).expect("the planned staged marker goes");
    link_dir(&staged, &target);
    let before = snapshot_tree(&target);

    let error = remove_unbound_husk(&public, UnboundShape::StagedMarkerOnly, &mut NoHooks)
        .expect_err("a staged name that is no longer a regular file is not removed");

    match &error {
        UpstrokeError::Io { path, .. } => assert_eq!(
            path, &public,
            "the error names the directory remove_dir refused"
        ),
        other => panic!("a refused remove_dir is an Io error: {other:?}"),
    }
    assert!(
        fs::symlink_metadata(&staged).is_ok(),
        "the link is left in place"
    );
    assert_eq!(
        fs::read(staged.join("inside.txt")).expect("the link still reaches its target"),
        reached,
        "through it, the bytes it reached"
    );
    assert_eq!(
        snapshot_tree(&target),
        before,
        "and what it reaches is untouched"
    );
    assert!(public.is_dir(), "so is the public directory");
    match husk.prove() {
        PrivateHalfOwnership::Retained(reason) => {
            assert_eq!(reason.kind(), "markerless-with-content", "{reason}");
        }
        other => panic!("the next census retains the link as content: {other:?}"),
    }
}

// =======================================================================
// The funnel
// =======================================================================

/// Records what the funnels reached, and answers with whatever was armed.
#[derive(Debug, Default)]
struct Observer {
    reached: Vec<(String, HookPhase)>,
    armed: Vec<(EffectSiteId, HookPhase, Injection)>,
}

impl Observer {
    fn arm(&mut self, site: EffectSiteId, phase: HookPhase, injection: Injection) {
        self.armed.push((site, phase, injection));
    }

    fn sites(&self) -> Vec<String> {
        let mut sites: Vec<String> = self.reached.iter().map(|(site, _)| site.clone()).collect();
        sites.sort_unstable();
        sites.dedup();
        sites
    }

    fn phases_of(&self, site: EffectSiteId) -> Vec<HookPhase> {
        let name = site.to_string();
        let mut phases: Vec<HookPhase> = self
            .reached
            .iter()
            .filter(|(seen, _)| *seen == name)
            .map(|(_, phase)| *phase)
            .collect();
        phases.dedup();
        phases
    }
}

impl RunDirHooks for Observer {
    fn hook(&mut self, site: EffectSiteId, phase: HookPhase) -> Injection {
        self.reached.push((site.to_string(), phase));
        self.armed
            .iter()
            .find(|(armed, at, _)| *armed == site && *at == phase)
            .map_or(Injection::Proceed, |(_, _, injection)| *injection)
    }
}

fn commit_record_of(husk: &BoundHusk) -> CommitRecord {
    CommitRecord {
        run_id: BOUND_RUN.to_owned(),
        repo_key: husk.repo_key.as_str().to_owned(),
        public_dir: husk.owner.public_dir.clone(),
        incarnation: BOUND_INCARNATION.to_owned(),
        run_started_sha256: run_started_sha256(committed_line(BOUND_RUN, 4).as_bytes()),
    }
}

/// The staged report carries the existing report's mode **from its
/// creation**, not from a `chmod` after its bytes are written (the round-5
/// regression lens, P2): a staged report created at the umask's mode and
/// narrowed afterwards is readable by whoever opens it in between, and a
/// death in between leaves it so. The ledger's `Staged` entry is taken
/// before the first byte and carries the mode the file had then, so the
/// window is an observable rather than a reading of the source order. Two
/// modes: the lens's `0600`, which this box's umask of `077` gives every
/// fresh file anyway, so on its own it is a witness under `umask 022` only;
/// and `0400`, narrower than any umask's default, which is one under either.
#[cfg(unix)]
#[test]
fn a_private_report_is_staged_at_its_mode_before_any_byte_is_written() {
    use std::os::unix::fs::PermissionsExt as _;
    let tree = scratch("report-staged-mode");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"run_id": "01MODE", "outcome": "parked"});
    let path = public.join(REPORT);
    write_report(&public, &private, &payload, &mut NoHooks).expect("the first report");
    for mode in [0o600, 0o400] {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("make it private");
        let mut hooks = HarnessHooks::default().recording_durability();
        let ledger = hooks.ledger();
        write_report(&public, &private, &payload, &mut hooks).expect("the report, written again");
        let staged: Vec<_> = ledger
            .records()
            .into_iter()
            .filter(|record| {
                record.step == DurableStep::Staged && is_staged_report(&record.path, &public)
            })
            .collect();
        assert_eq!(
            staged.len(),
            1,
            "{mode:o}: the staged file was recorded once, at its creation"
        );
        assert_eq!(
            (staged[0].mode, staged[0].len),
            (Some(mode), 0),
            "{mode:o}: at the existing report's mode before any byte reached it — a file \
             created at the umask's mode and narrowed after the write is readable in between"
        );
        assert_eq!(
            fs::metadata(&path)
                .expect("the published report")
                .permissions()
                .mode()
                & 0o777,
            mode,
            "{mode:o}: and published at that mode"
        );
        assert!(
            report_staging_leftovers(&public, &private)
                .expect("listed")
                .is_empty(),
            "{mode:o}: the staged file was renamed onto its name"
        );
    }
}

#[test]
fn every_site_this_module_owns_is_reached_through_a_funnel_in_both_phases() {
    // Enumerated from `RunDirSite::ALL`, `AnswerSite::ALL` and
    // `LockSite::ALL` rather than from a list of what this file happens to
    // call, so a site the frozen inventory declares and no funnel names
    // fails here rather than being quietly absent from `effect_sites.json`.
    let husk = BoundHusk::new("sitecoverage");
    let mut hooks = Observer::default();
    let public = husk.public();

    create_public_dir(&public, &mut hooks).expect("P0");
    stage_marker(&public, &husk.marker, &mut hooks).expect("P1a");
    publish_marker(&public, &mut hooks).expect("P1b");
    create_private_dir(&husk.private, &mut hooks).expect("P3");
    stage_owner_record(&husk.private, &husk.owner, &mut hooks).expect("P3a");
    publish_owner_record(&husk.private, &mut hooks).expect("P3b");
    write_plan(&public, b"{\"tasks\":[]}", &mut hooks).expect("P5");
    let barriers_before = util::barriers_on_this_thread();
    write_report(
        &public,
        &husk.private,
        &serde_json::json!({"outcome": "parked"}),
        &mut hooks,
    )
    .expect("report");
    let barriers_after = util::barriers_on_this_thread();
    // Two publications, not one: the staging record's (its file synced, the
    // private directory synced) and then the report's own (the staged file
    // synced, the run directory synced). A report written in place with no
    // barrier of its own leaves the record's one of each, which is why the
    // count is held to two — under a single barrier the record's publication
    // alone satisfied this assertion and `report-write-unsynced` survived
    // (PR10's round 10).
    assert!(
        barriers_after.file >= barriers_before.file + 2
            && barriers_after.directory >= barriers_before.directory + 2,
        "the report write is a durable publication twice over — the staging record's file synced \
         and its private directory synced, then the report's staged file synced and the run \
         directory synced — and the barriers this thread entered say so, two of each at least: \
         {barriers_before:?} -> {barriers_after:?}"
    );
    assert!(
        report_staging_leftovers(&public, &husk.private)
            .expect("listed")
            .is_empty()
            && public.join(REPORT).is_file(),
        "the staged report was renamed onto its name"
    );
    let questions = public.join("questions");
    fs::create_dir_all(&questions).expect("questions");
    write_question_payload(&questions, "q-1", &serde_json::json!({}), &mut hooks)
        .expect("question payload");
    let answers = public.join("answers");
    fs::create_dir_all(&answers).expect("answers");
    let staged =
        stage_answer(&answers, "q-1", &serde_json::json!({}), &mut hooks).expect("stage answer");
    assert_eq!(
        publish_answer(staged, &mut hooks).expect("publish answer"),
        crate::interaction::AnswerPublication::Published
    );
    ingest_answer(&answers, "q-1", &mut hooks).expect("ingest answer");

    // The commit record goes to a private half of its own, so publishing
    // it does not make the husk below unprovable.
    let committed_half = husk
        .root
        .join("private")
        .join("runs")
        .join("01COMMITTEDHALF");
    create_private_dir(&committed_half, &mut hooks).expect("second private half");
    stage_commit_record(&committed_half, &commit_record_of(&husk), &mut hooks).expect("P5a");
    publish_commit_record(&committed_half, &mut hooks).expect("P5b");

    let git_dir = husk.root.join("git-dir");
    fs::create_dir_all(&git_dir).expect("git dir");
    let lease = WorktreeLock::acquire_in_hooked(&husk.repo, &git_dir, &mut hooks)
        .expect("the worktree lease");
    let run_lock = RunLock::acquire_hooked(&public, &mut hooks).expect("the run lock");
    run_lock.release(&mut hooks);
    drop(lease);

    remove_marker(&public, &mut hooks).expect("P7");
    // The marker is gone, so re-publish it for the proof, then spend the
    // token on the half it names.
    stage_marker(&public, &husk.marker, &mut hooks).expect("re-stage");
    publish_marker(&public, &mut hooks).expect("re-publish");
    let PrivateHalfOwnership::Proven(token) = husk.prove() else {
        panic!("the bound husk proves");
    };
    remove_private_husk(token, &mut hooks).expect("private half");
    remove_public_husk(&public, &mut hooks).expect("public half");

    assert_eq!(
        hooks.sites(),
        sites_this_module_owns(),
        "every declared site, and no site this module does not own"
    );
    for name in sites_this_module_owns() {
        let site: EffectSiteId = name.clone().try_into().expect("a declared site");
        assert_eq!(
            hooks.phases_of(site).first(),
            Some(&HookPhase::Before),
            "`{name}` must hook Before its primitive"
        );
        assert!(
            hooks.phases_of(site).contains(&HookPhase::After),
            "`{name}` must hook After it"
        );
    }
}

#[test]
fn the_post_error_stat_helper_stats_rather_than_reading_the_error() {
    // The two cases `run_creation` separates — "a P5b error after which
    // the record is absent" and "a P5b error after which the record is
    // present" — return the *same* error value, because the error-return
    // mode returns `Err` after performing the primitive. A helper that
    // inferred absence from an error would delete a private half that had
    // already crossed the deletion boundary.
    let husk = BoundHusk::new("posterror");
    husk.publish();
    let record = commit_record_of(&husk);
    let site = EffectSiteId::RunDir(RunDirSite::PublishCommitRecord);

    // (1) the rename happened, then the funnel returned Err.
    stage_commit_record(&husk.private, &record, &mut NoHooks).expect("stage");
    let mut after = Observer::default();
    after.arm(site, HookPhase::After, Injection::Error);
    let error = publish_commit_record(&husk.private, &mut after).expect_err("injected");
    assert!(
        error.to_string().contains("RunDir.PublishCommitRecord"),
        "the error names the point reached: {error}"
    );
    assert!(
        husk.private.join(COMMIT_RECORD).is_file(),
        "the record is there"
    );
    assert_eq!(
        commit_record_after_error(&husk.private),
        CommitRecordPresence::Present
    );
    assert!(
        !commit_record_after_error(&husk.private).permits_deletion(),
        "from the moment committed.json exists the creator deletes nothing"
    );
    // And the census agrees with the creator about the same bytes.
    assert!(matches!(
        husk.prove(),
        PrivateHalfOwnership::Retained(RetainReason::PossiblyCommitted)
    ));

    // (2) the same error, returned before the rename.
    fs::remove_file(husk.private.join(COMMIT_RECORD)).expect("reset");
    stage_commit_record(&husk.private, &record, &mut NoHooks).expect("stage again");
    let mut before = Observer::default();
    before.arm(site, HookPhase::Before, Injection::Error);
    publish_commit_record(&husk.private, &mut before).expect_err("injected");
    assert_eq!(
        commit_record_after_error(&husk.private),
        CommitRecordPresence::Absent
    );
    assert!(
        commit_record_after_error(&husk.private).permits_deletion(),
        "the creator knows the run never committed and may remove both halves"
    );
    assert!(
        husk.private.join(COMMIT_RECORD_STAGED).is_file(),
        "committed.json.tmp leaves with the private half"
    );
    assert!(
        matches!(husk.prove(), PrivateHalfOwnership::Proven(_)),
        "a staged-only commit record is not a commit record"
    );

    // (3) an unreadable answer is not "absent".
    assert!(!CommitRecordPresence::Unknown("io".to_owned()).permits_deletion());
}

/// The child of [`a_kill_between_stage_and_rename_leaves_only_the_tmp`]:
/// stages one record and dies at the publication site's `Before` phase.
#[test]
#[ignore = "spawned as a subprocess by a_kill_between_stage_and_rename_leaves_only_the_tmp"]
fn publication_kill_child() {
    let dir = PathBuf::from(std::env::var("UPSTROKE_TEST_KILL_DIR").expect("dir"));
    let which = std::env::var("UPSTROKE_TEST_KILL_SITE").expect("site");
    fs::create_dir_all(&dir).expect("dir");
    let policy = crate::runner::policy::host_policy();
    let mut hooks = Observer::default();
    let (site, publish): (RunDirSite, fn(&Path, &mut dyn RunDirHooks) -> _) = match which.as_str() {
        "marker" => {
            let marker = CreatingMarker {
                run_id: "01KILL".to_owned(),
                repo_key: "0123456789abcdef".to_owned(),
                private_dir: dir.to_string_lossy().into_owned(),
                incarnation: "01INC".to_owned(),
                pid: std::process::id(),
                runner_policy_sha256: runner_policy_sha256(&policy),
            };
            stage_marker(&dir, &marker, &mut hooks).expect("stage marker");
            (RunDirSite::PublishMarker, publish_marker)
        }
        "owner" => {
            let owner = OwnerRecord {
                run_id: "01KILL".to_owned(),
                repo_key: "0123456789abcdef".to_owned(),
                public_dir: dir.to_string_lossy().into_owned(),
                incarnation: "01INC".to_owned(),
                runner: policy,
            };
            stage_owner_record(&dir, &owner, &mut hooks).expect("stage owner");
            (RunDirSite::PublishOwnerRecord, publish_owner_record)
        }
        "commit" => {
            let record = CommitRecord {
                run_id: "01KILL".to_owned(),
                repo_key: "0123456789abcdef".to_owned(),
                public_dir: dir.to_string_lossy().into_owned(),
                incarnation: "01INC".to_owned(),
                run_started_sha256: "sha256:00".to_owned(),
            };
            stage_commit_record(&dir, &record, &mut hooks).expect("stage commit");
            (RunDirSite::StageCommitRecord, publish_commit_record)
        }
        other => panic!("unknown site `{other}`"),
    };
    let site = match which.as_str() {
        "commit" => RunDirSite::PublishCommitRecord,
        _ => site,
    };
    hooks.arm(
        EffectSiteId::RunDir(site),
        HookPhase::Before,
        Injection::Kill,
    );
    let _ = publish(&dir, &mut hooks);
    unreachable!("the kill must have taken this process");
}

#[test]
fn a_kill_between_stage_and_rename_leaves_only_the_tmp() {
    // A real process death, not an early return: the claim is what a
    // coordinator that runs *no* cleanup leaves on disk, and the funnel's
    // kill aborts rather than unwinding for exactly that reason.
    let tree = scratch("killpublish");
    let root = tree.path();
    for (which, staged, published) in [
        ("marker", MARKER_STAGED, MARKER),
        ("owner", OWNER_RECORD_STAGED, OWNER_RECORD),
        ("commit", COMMIT_RECORD_STAGED, COMMIT_RECORD),
    ] {
        let dir = root.join(which);
        let status = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "rundir::tests::publication_kill_child",
                "--ignored",
                "--nocapture",
            ])
            .env("UPSTROKE_TEST_KILL_DIR", &dir)
            .env("UPSTROKE_TEST_KILL_SITE", which)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("spawn the publishing child");
        assert!(!status.success(), "`{which}`: the child must have died");
        assert!(
            dir.join(staged).is_file(),
            "`{which}`: the staged file survives the kill"
        );
        assert!(
            !dir.join(published).exists(),
            "`{which}`: nothing was published"
        );
    }
}

/// Publication re-points the *name*; it never writes through it.
///
/// The kill test above cannot see this. It kills at `Before`, where neither
/// a rename nor a copy has done anything yet, so it stays green against a
/// `publish` rewritten as copy-then-delete — measured, and the reason this
/// test exists. Copy-then-delete is not atomic: it truncates the
/// destination and then fills it, so a death inside it leaves a *partial*
/// published record where `T-RUNSTART` requires either the old one or the
/// new one. `RunDirSite::sub_effects()` is empty for every site in the
/// frozen inventory, so there is no coordinate to place a fault at inside
/// the primitive, and the discriminator has to be an observable the two
/// implementations differ on *after* a successful publication.
///
/// A hard link is that observable, on both platforms. Point a second name
/// at the destination before publishing: `fs::rename` replaces the
/// directory entry and leaves the linked file's bytes alone, while
/// `fs::copy` opens that same file through the link and overwrites it. So
/// the sentinel's bytes answer "rename or copy?" directly, with no reliance
/// on `st_ino` — which Windows does not expose on stable Rust
/// (`MetadataExt::file_index` is behind `windows_by_handle`).
#[test]
fn publication_replaces_the_name_rather_than_writing_through_it() {
    let tree = scratch("publishrename");
    let root = tree.path();
    for (which, staged_name, published_name) in [
        ("marker", MARKER_STAGED, MARKER),
        ("owner", OWNER_RECORD_STAGED, OWNER_RECORD),
        ("commit", COMMIT_RECORD_STAGED, COMMIT_RECORD),
    ] {
        let dir = root.join(which);
        fs::create_dir_all(&dir).expect("dir");

        // The bytes that must survive: an unrelated file that happens to
        // share an inode with the publication's destination.
        let sentinel = dir.join("sentinel");
        let sentinel_bytes = b"the linked file is not the publication's business";
        fs::write(&sentinel, sentinel_bytes).expect("sentinel");
        fs::hard_link(&sentinel, dir.join(published_name)).expect("hard link");

        let staged_bytes = b"{\"published\":true}";
        fs::write(dir.join(staged_name), staged_bytes).expect("staged");
        publish(
            &dir.join(staged_name),
            &dir.join(published_name),
            &DurabilityLedger::off(),
        )
        .expect("publish");

        assert_eq!(
            fs::read(dir.join(published_name)).expect("published"),
            staged_bytes,
            "`{which}`: the published name carries the staged bytes"
        );
        assert!(
            !dir.join(staged_name).exists(),
            "`{which}`: the staged name is gone"
        );
        assert_eq!(
            fs::read(&sentinel).expect("sentinel after"),
            sentinel_bytes,
            "`{which}`: publication wrote *through* the destination name \
                 instead of replacing it, so it is a copy rather than a rename \
                 and a death inside it can leave a partial record"
        );
    }
}

// =======================================================================
// R28: a surviving reaper's shared cleanup hold
// =======================================================================

/// A reaper that outlives its coordinator: takes the shared cleanup hold
/// and keeps it until it is killed.
#[cfg(unix)]
#[test]
#[ignore = "spawned as a subprocess by a_surviving_reaper_hold_refuses_the_next_coordinator_until_released"]
fn cleanup_hold_child() {
    use std::os::fd::AsRawFd as _;
    let public = PathBuf::from(std::env::var("UPSTROKE_TEST_CLEANUP_DIR").expect("run dir"));
    let path = cleanup_lock_file(&public);
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .expect("open the cleanup lock");
    // SHARED, which is what R28 is: "a surviving Unix cleanup reaper's
    // **shared** cleanup.lock hold (one per reaper)".
    assert_eq!(
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) },
        0,
        "the reaper takes its shared hold"
    );
    println!("held");
    std::io::Write::flush(&mut std::io::stdout()).expect("flush");
    std::thread::sleep(Duration::from_secs(30));
}

#[cfg(unix)]
#[test]
fn a_surviving_reaper_hold_refuses_the_next_coordinator_until_released() {
    // `PR4-R28-NEXT-COORDINATOR-UNWITNESSED`: two withheld mutations
    // survived the whole suite because no test started a coordinator while
    // a surviving reaper actually held R28. `PR4-WIN-073` turns the
    // would-block branch into continuation; `PR4-WIN-074` replaces the
    // immediate refusal with a loop that waits for the hold and then
    // continues. Both are killed here, and by different assertions.
    //
    // The run is a **husk** on purpose. The run whose reaper is still
    // settling groups is the one that died before its log committed, and
    // `list_runs` no longer returns it — so a lease that scanned the
    // readers' view would leave exactly this hold unobserved.
    let tree = scratch("r28witness");
    let root = tree.path();
    let repo = root.join("repo");
    let git_dir = root.join("git-dir");
    fs::create_dir_all(&git_dir).expect("git dir");
    let husk_id = "01REAPERHUSK00000000000000";
    let husk = public_dir(&repo, husk_id);
    fs::create_dir_all(&husk).expect("husk");
    assert_eq!(classify_run_dir(&husk), RunDirClass::Husk);
    assert!(
        list_runs(&repo).is_empty(),
        "the reader does not return it, which is the point"
    );

    // Adopted, so the child is terminated, reaped and its reader joined
    // when this scope ends however it ends -- including a panicking
    // assertion between here and the teardown below.
    let mut producer = readiness::Producer::adopt(
        std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "rundir::tests::cleanup_hold_child",
                "--ignored",
                "--nocapture",
            ])
            .env("UPSTROKE_TEST_CLEANUP_DIR", &husk)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("spawn the surviving reaper"),
    );
    // Producer-aware and effectively bounded, at the bound this test
    // already used; see `two_run_ids_cannot_drive_one_worktree_concurrently`
    // for what the loop this replaces could not do.
    producer
        .await_line("held", Duration::from_secs(30))
        .or_fail("the reaper never took its hold");

    assert!(
        observe_cleanup_hold(&husk, &mut NoHooks),
        "R28 is held by a live reaper"
    );

    let started = Instant::now();
    let error = WorktreeLock::acquire_in(&repo, &git_dir)
        .expect_err("a coordinator must not overlap a live reaper");
    let waited = started.elapsed();
    assert!(
        error
            .to_string()
            .contains("still has a process of its own alive"),
        "{error}"
    );
    assert!(
        error.to_string().contains(husk_id),
        "names the run: {error}"
    );
    // Kills the polling-loop mutation: a lease that waited for the hold
    // to release would only have returned after it was gone.
    assert!(
        observe_cleanup_hold(&husk, &mut NoHooks),
        "the refusal returned while the hold was still held"
    );
    assert!(
        waited < Duration::from_secs(5),
        "refused at once rather than waiting the reaper out: {waited:?}"
    );

    // The other observation point: the exclusive probe at run-lock
    // acquisition, which `resource_accounting` names beside the first.
    let error = RunLock::acquire(&husk).expect_err("the exclusive side is refused");
    assert!(error.to_string().contains("already driving run"), "{error}");

    drop(producer);

    // Released with the reaper, by the OS, without anybody resetting it.
    assert!(
        !observe_cleanup_hold(&husk, &mut NoHooks),
        "the hold is gone"
    );
    let lease = WorktreeLock::acquire_in(&repo, &git_dir).expect("and now the lease is free");
    drop(lease);
    let run = RunLock::acquire(&husk).expect("and so is the run lock");
    drop(run);
}

// =======================================================================
// R28, held by a ref write's Git child
// =======================================================================

/// The child a ref write spawns, standing in for `git update-ref`: it does
/// nothing but hold the inherited lease until its stdin closes.
#[cfg(unix)]
#[test]
#[ignore = "spawned as a subprocess by a_ref_writers_child_holds_the_cleanup_lease_until_it_exits"]
fn inherited_hold_child() {
    let mut sink = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut sink);
}

/// `hold_cleanup_lease_for_child`: the lease is the child's, not this
/// process's. Held before the spawn by the descriptor this process keeps,
/// held by the child alone once that descriptor is closed, and released by
/// the kernel at the child's exit with nobody resetting anything -- the fact
/// `WorkspaceManager::reclaim_own_ref_lock` rests on for "no writer of this
/// run is alive".
#[cfg(unix)]
#[test]
fn a_ref_writers_child_holds_the_cleanup_lease_until_it_exits() {
    let tree = scratch("childlease");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000000");
    fs::create_dir_all(&public).expect("the run's public directory");
    assert!(
        !observe_cleanup_hold(&public, &mut NoHooks),
        "nothing holds a lease that does not exist yet"
    );

    let mut command = std::process::Command::new(std::env::current_exe().expect("test binary"));
    command
        .args([
            "--exact",
            "rundir::tests::inherited_hold_child",
            "--ignored",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let hold = hold_cleanup_lease_for_child(&mut command, &public)
        .expect("take the shared hold")
        .expect("Unix hands the child a hold");
    assert!(
        observe_cleanup_hold(&public, &mut NoHooks),
        "held by this process's descriptor before the spawn"
    );

    let mut child = command.spawn().expect("spawn the child");
    // This process's copy is gone; the child's inherited descriptor is the
    // only reference left to the open file description the lock lives on.
    drop(hold);
    assert!(
        observe_cleanup_hold(&public, &mut NoHooks),
        "the child alone keeps the lease"
    );

    // EOF on the child's stdin ends it.
    drop(child.stdin.take());
    let status = child.wait().expect("reap the child");
    assert!(status.success(), "the child exited cleanly: {status:?}");
    assert!(
        !observe_cleanup_hold(&public, &mut NoHooks),
        "released by the kernel at the child's exit"
    );
}

/// The pre-spawn half without a spawn: the descriptor returned is a live
/// shared hold, and dropping it releases the lease. A caller whose spawn
/// fails therefore leaves nothing held.
///
/// The release is this process's own, and it is proved as its own by
/// identity: before the drop the hold's descriptor is the one descriptor
/// this process has open on the lease file, and after it there is none --
/// read through `descriptors_open_on`, which compares what each descriptor
/// is open on and never asks whether the hold's number is still open,
/// because that number is the next one any thread of this process opens.
/// The lease reading free is then observed until it does or
/// `LEASE_RELEASE_BOUND` runs out, because under a whole parallel suite a
/// `fork` another thread makes while the hold is open carries a copy of it
/// to that child's `exec`, and one observation made right after the drop
/// can land inside that window and read the copy
/// (`a_copy_of_the_lease_a_sibling_fork_carries_outlives_this_processs_own_descriptor`,
/// which constructs it). A lease still held at the end of the bound fails
/// this test with the bound and the observations in the message
/// (`a_copy_that_outlasts_the_bound_still_fails_the_release_observation`).
#[cfg(unix)]
#[test]
fn a_hold_whose_command_never_spawns_is_released_with_the_descriptor() {
    use std::os::fd::AsRawFd as _;

    let tree = scratch("childlease-unspawned");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000001");
    fs::create_dir_all(&public).expect("the run's public directory");
    let mut command = std::process::Command::new("git");
    let hold = hold_cleanup_lease_for_child(&mut command, &public)
        .expect("take the shared hold")
        .expect("Unix hands the child a hold");
    assert!(observe_cleanup_hold(&public, &mut NoHooks), "held");
    let lease = cleanup_lock_file(&public);
    let descriptor = hold.as_raw_fd();
    assert_eq!(
        descriptors_open_on(&lease),
        vec![descriptor],
        "before the drop, the hold's descriptor is the one this process has open on the lease"
    );
    drop(hold);
    assert!(
        descriptors_open_on(&lease).is_empty(),
        "this process holds no descriptor on the lease once the hold is dropped"
    );
    if let Err(held) = lease_released_within(&public, LEASE_RELEASE_BOUND, &mut |_| {}) {
        panic!("released with the descriptor: {held}");
    }
}

/// Why the release above is proved by identity and not by number. A
/// descriptor number is free the instant its file is closed and is the next
/// number any thread of this process opens, so under a parallel suite the
/// hold's number can name an unrelated file before anything reads it.
/// Constructed here in this thread's own hands, with no window for another
/// thread to take part: `dup2` closes the hold's descriptor and installs a
/// copy of `/dev/null` under the same number in one call, which is what a
/// drop followed by another thread's open leaves behind. The lease reads
/// free -- within the bound the release test observes under, because a
/// sibling's fork made while the hold was open carries a copy into its
/// `exec` window here too -- this process has no descriptor open on it, and
/// the number is open: exactly the reading a check by number would mistake
/// for the lease still held.
#[cfg(unix)]
#[test]
fn a_lease_descriptors_number_reused_by_an_unrelated_file_is_not_read_as_the_lease_still_open() {
    use std::os::fd::AsRawFd as _;

    let tree = scratch("childlease-number-reused");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000006");
    fs::create_dir_all(&public).expect("the run's public directory");
    let mut command = std::process::Command::new("git");
    let hold = hold_cleanup_lease_for_child(&mut command, &public)
        .expect("take the shared hold")
        .expect("Unix hands the child a hold");
    let lease = cleanup_lock_file(&public);
    let descriptor = hold.as_raw_fd();
    assert_eq!(
        descriptors_open_on(&lease),
        vec![descriptor],
        "the hold's descriptor is the one open on the lease"
    );
    let unrelated = File::open("/dev/null").expect("an unrelated file");
    // SAFETY: `dup2` takes two descriptors by value: it closes `descriptor`,
    // which `hold` owns and this thread alone uses, and makes it a copy of
    // `unrelated` in the same call, so no other thread's descriptor can be
    // the one it replaces. `hold` goes on owning the number and closes the
    // copy when it drops.
    assert_eq!(
        unsafe { libc::dup2(unrelated.as_raw_fd(), descriptor) },
        descriptor,
        "the hold's number now names /dev/null: {}",
        std::io::Error::last_os_error()
    );
    if let Err(held) = lease_released_within(&public, LEASE_RELEASE_BOUND, &mut |_| {}) {
        panic!("the lease reads free once the dup2 has closed its only descriptor here: {held}");
    }
    assert!(
        descriptors_open_on(&lease).is_empty(),
        "and this process has no descriptor open on it, whatever its old number names now"
    );
    // SAFETY: `fcntl` with `F_GETFD` reads one flag of this process's own
    // descriptor table and touches no memory.
    assert_ne!(
        unsafe { libc::fcntl(descriptor, libc::F_GETFD) },
        -1,
        "the number is open, for /dev/null: a check by number would read the lease as still \
         held here"
    );
    drop(hold);
    drop(unrelated);
}

/// Why the lookup is a raw `fstat` through the number, a call with no
/// precondition, and not a `File` made from it. A number listed by `/dev/fd`
/// is another thread's to close at any moment after the listing, and a
/// `File` made from a number that is no longer open is a broken contract
/// whatever its `fstat` then answers; the raw call owns nothing and answers
/// `EBADF` for such a number, which the scan reads as nothing open there and
/// nothing else. Constructed with the closing in the observation's hands:
/// another thread owns a file, the scan reaches its number, and only then is
/// that file closed and the close acknowledged; the lookup of that number
/// finds nothing there, and the scan goes on to report this thread's own
/// descriptor on the target and nothing else.
#[cfg(unix)]
#[test]
fn a_descriptor_closed_between_the_listing_and_its_lookup_is_skipped_by_the_identity_scan() {
    use std::os::fd::AsRawFd as _;
    use std::sync::mpsc;

    let tree = scratch("descriptor-scan-closed-in-window");
    let root = tree.path();
    let target = root.join("target");
    let held = File::create(&target).expect("the target, held open by this thread");
    let (number_sender, number_receiver) = mpsc::channel();
    let (close_sender, close_receiver) = mpsc::channel::<()>();
    let (closed_sender, closed_receiver) = mpsc::channel();
    let owner = std::thread::spawn(move || {
        let unrelated = File::open("/dev/null").expect("a file another thread owns");
        number_sender
            .send(unrelated.as_raw_fd())
            .expect("the scanning thread waits for the number");
        if close_receiver.recv().is_ok() {
            drop(unrelated);
            closed_sender
                .send(())
                .expect("the scanning thread waits for the acknowledgement");
        }
    });
    let unrelated_number = number_receiver.recv().expect("the owner opened its file");
    let mut closed_in_window = false;
    let open = descriptors_open_on_observing(&target, &mut |listed| {
        if listed == unrelated_number && !closed_in_window {
            close_sender
                .send(())
                .expect("the owner waits to close its file");
            closed_receiver
                .recv()
                .expect("the owner closed its file and said so");
            closed_in_window = true;
        }
    });
    drop(close_sender);
    owner.join().expect("the owner thread ends");
    assert!(
        closed_in_window,
        "the listing reached the owner's number {unrelated_number} while its file was open"
    );
    assert_eq!(
        open,
        vec![held.as_raw_fd()],
        "the scan reports this thread's descriptor on the target and nothing for the number \
         closed between its listing and its lookup"
    );
    drop(held);
}

/// Why the observation above is bounded. A copy of this process's descriptor
/// carried by a sibling's fork keeps the lease after the descriptor itself is
/// closed: the fork is `ParkedFork::holding`, a child of this process parked
/// with that one descriptor and its socket, whose report comes from inside
/// that window, so it is known alive and holding. The single observation the
/// test above used to make reads held. The bounded one is then made with the
/// release in its own hands: its first observation reads the copy held and,
/// from inside that observation, releases the fork; a later observation
/// reads free. Held, released, free is therefore an order the observation
/// acknowledged, not one a clock was trusted to produce, and a legal
/// schedule that delays either side changes nothing: the release waits for
/// the observation, however long the observation takes to arrive, and a
/// second sibling's copy in its own window after the release costs
/// observations that are reported, not asserted.
#[cfg(unix)]
#[test]
fn a_copy_of_the_lease_a_sibling_fork_carries_outlives_this_processs_own_descriptor() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    let tree = scratch("childlease-sibling-copy");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000003");
    fs::create_dir_all(&public).expect("the run's public directory");
    let mut command = std::process::Command::new("git");
    let hold = hold_cleanup_lease_for_child(&mut command, &public)
        .expect("take the shared hold")
        .expect("Unix hands the child a hold");
    let lease = cleanup_lock_file(&public);
    let descriptor = hold.as_raw_fd();
    let parked = ParkedFork::holding(descriptor);
    let holder = parked.pid();
    assert!(parked.is_alive(), "the parked fork {holder} is alive");
    let [lease_number, _] = parked.kept();
    assert_eq!(lease_number, descriptor, "and it kept the lease copy");
    drop(hold);
    assert!(
        descriptors_open_on(&lease).is_empty(),
        "this process holds no descriptor on the lease once the hold is dropped"
    );
    assert!(
        observe_cleanup_hold(&public, &mut NoHooks),
        "one observation right after the drop reads the lease held: the copy in fork {holder}'s \
         window"
    );

    let mut parked = Some(parked);
    let mut released = None;
    let observed = lease_released_within(&public, LEASE_RELEASE_BOUND, &mut |observation| {
        if let Some(parked) = parked.take() {
            released = Some((observation, parked.release()));
        }
    });
    let (released_at, status) = released
        .expect("the bounded observation read the copy held, and only then released the fork");
    let (waited, observations) = observed.expect("the lease reads free once the fork is released");
    assert_eq!(
        released_at, 1,
        "the first observation read the copy held, so the release came after it"
    );
    assert!(
        observations > released_at,
        "and the observation that read free came after the one that released the fork: \
         {observations} observations over {waited:?}"
    );
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
}

/// The bound is a bound: a copy that outlasts it fails the observation with
/// the bound and the count in the message, and the observation never turns a
/// missing release into success. The count is reported, not bounded below:
/// how many observations fit inside the bound is the scheduler's to decide,
/// and no test may assert it.
#[cfg(unix)]
#[test]
fn a_copy_that_outlasts_the_bound_still_fails_the_release_observation() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    let tree = scratch("childlease-past-bound");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000005");
    fs::create_dir_all(&public).expect("the run's public directory");
    let mut command = std::process::Command::new("git");
    let hold = hold_cleanup_lease_for_child(&mut command, &public)
        .expect("take the shared hold")
        .expect("Unix hands the child a hold");
    let lease = cleanup_lock_file(&public);
    let descriptor = hold.as_raw_fd();
    let parked = ParkedFork::holding(descriptor);
    let holder = parked.pid();
    drop(hold);
    assert!(
        descriptors_open_on(&lease).is_empty(),
        "this process holds no descriptor on the lease once the hold is dropped"
    );

    let held = lease_released_within(&public, Duration::from_millis(300), &mut |_| {})
        .expect_err("a copy alive past the bound is reported, not waited into success");
    assert!(
        held.waited >= held.bound,
        "the observation ran its whole bound: {held}"
    );
    assert!(
        held.to_string()
            .contains("still held after the full 300ms bound"),
        "{held}"
    );
    assert!(
        parked.is_alive() && observe_cleanup_hold(&public, &mut NoHooks),
        "the holder {holder} is alive and holding after the report"
    );
    let status = parked.release();
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
    lease_released_within(&public, LEASE_RELEASE_BOUND, &mut |_| {})
        .expect("and the lease reads free once the fork has exited");
}

/// A sentinel socket pair: the end a fork inherits and keeps or sweeps, and
/// this process's observer end, whose 50 ms read timeout is set here, while
/// both ends are open, and never at an observation. On macOS a socket whose
/// peer is gone accepts no option -- `setsockopt` answers `EINVAL` once every
/// copy of the other end has closed, which the native run of `1a1734cf` hit
/// at the observation that follows a keeper's release -- where Linux accepts
/// it, so a timeout set at the observation reads as sound on Linux and is
/// not.
#[cfg(unix)]
fn sentinel_pair() -> (
    std::os::unix::net::UnixStream,
    std::os::unix::net::UnixStream,
) {
    let (sentinel, observer) =
        std::os::unix::net::UnixStream::pair().expect("a sentinel socket pair");
    observer
        .set_read_timeout(Some(Duration::from_millis(50)))
        .expect("bound each read of the sentinel while its peer is open");
    (sentinel, observer)
}

/// What the parked fork holds, and what it does not: the lease copy and its
/// socket, and not a sentinel this process had open at the fork, nor another
/// run's lease. The sentinel is one end of a socket pair. With this process's
/// copy of that end closed, a read on the other end answers EOF only when
/// nobody holds a copy, so EOF is the proof that no copy survives -- in the
/// fork under test and in every other process alike, which is the point:
/// under a whole parallel suite a sibling's fork made while the end was open
/// carries a copy into its own window, exactly as it does the lease, and a
/// single read made right after the drop can land inside that window and
/// read the sibling's copy. So the read is observed within the bound the
/// lease observations use, and the test constructs the sibling itself: a
/// second parked fork told to keep only the sentinel, released from inside
/// the first read that found a copy open, so that held, released, EOF is an
/// order the observation acknowledged (the shape of
/// `a_copy_of_the_lease_a_sibling_fork_carries_outlives_this_processs_own_descriptor`),
/// while the fork under test is proved on its own account: on Linux its
/// descriptor table, read from `/proc`, is exactly stdio, the socket and the
/// lease, the lease entry naming `cleanup.lock`, and a read that has not
/// answered EOF at the end of the bound says whether that fork holds a copy.
/// The control is a parked fork told to keep a second sentinel: the read
/// cannot answer EOF while that child lives -- on Linux its table shows the
/// copy -- and answers it within the bound once the child is released; and
/// another run's lease, open across that control's fork and this process's
/// copy then dropped, reads free within the bound while the control lives,
/// because the control closed its copy -- where a raw `fork` that closed
/// nothing would hold every descriptor of every concurrent test for as long
/// as it slept.
#[cfg(unix)]
#[test]
fn a_parked_fork_holds_the_lease_copy_and_its_socket_and_nothing_else() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    let tree = scratch("childlease-sentinel");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000004");
    fs::create_dir_all(&public).expect("the run's public directory");
    let (sentinel, mut observer) = sentinel_pair();
    let sentinel_number = sentinel.as_raw_fd();
    let identity = sentinel_identity(sentinel_number);
    let sibling = ParkedFork::holding(sentinel_number);
    let sibling_pid = sibling.pid();

    let parked = ParkedFork::holding_the_lease_of(&public);
    let holder = parked.pid();
    let [lease_number, socket_number] = parked.kept();
    assert!(
        parked.is_alive() && observe_cleanup_hold(&public, &mut NoHooks),
        "the parked fork {holder} holds the lease"
    );
    assert!(
        sentinel_number != lease_number && sentinel_number != socket_number,
        "the sentinel {sentinel_number} is neither kept descriptor"
    );
    #[cfg(target_os = "linux")]
    assert_the_forks_table_is_stdio_the_lease_and_its_socket(
        holder,
        lease_number,
        socket_number,
        "the fork under test",
    );
    drop(sentinel);
    let mut sibling = Some(sibling);
    let mut released = None;
    let observed = sentinel_closed_within(&mut observer, LEASE_RELEASE_BOUND, &mut |read| {
        if let Some(sibling) = sibling.take() {
            released = Some((read, sibling.release()));
        }
    });
    let (released_at, sibling_status) = released
        .expect("the first read found the sibling's copy open, and only then released the sibling");
    assert_eq!(
        released_at, 1,
        "the sibling {sibling_pid} kept its copy until the first read had seen it"
    );
    assert!(
        sibling_status.success(),
        "the released sibling exited cleanly: {sibling_status:?}"
    );
    match observed {
        Ok((waited, reads)) => assert!(
            reads > released_at,
            "the read that answered EOF came after the one that released the sibling: {reads} \
             reads over {waited:?}"
        ),
        Err(held) => panic!(
            "with this process's copy of the sentinel closed and the sibling released, the read \
             answers EOF, so no copy of it survives in fork {holder}: {held}; {}",
            sentinel_attribution(holder, &identity)
        ),
    }
    let status = parked.release();
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );

    let (sentinel, mut observer) = sentinel_pair();
    let identity = sentinel_identity(sentinel.as_raw_fd());
    let unrelated_public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000007");
    fs::create_dir_all(&unrelated_public).expect("another run's public directory");
    let mut unrelated_command = std::process::Command::new("git");
    let unrelated_hold = hold_cleanup_lease_for_child(&mut unrelated_command, &unrelated_public)
        .expect("take the other run's hold")
        .expect("Unix hands the child a hold");
    let keeper = ParkedFork::holding(sentinel.as_raw_fd());
    let keeper_pid = keeper.pid();
    drop(unrelated_hold);
    match lease_released_within(&unrelated_public, LEASE_RELEASE_BOUND, &mut |_| {}) {
        Ok((waited, observations)) => assert!(
            keeper.is_alive(),
            "the control {keeper_pid} is still parked when the other run's lease reads free \
             ({observations} observations over {waited:?}), so the copy that cleared was a \
             sibling's window and not the control's, which closed its own before it reported"
        ),
        Err(held) => panic!(
            "the other run's lease, open across the control's fork, reads free once this \
             process's copy is dropped, because the control {keeper_pid} closed its copy: {held}"
        ),
    }
    drop(sentinel);
    let held = sentinel_closed_within(&mut observer, Duration::from_millis(150), &mut |_| {})
        .expect_err(
            "a parked fork that kept the sentinel holds a copy of it, so the read cannot answer \
             EOF while that child lives",
        );
    assert!(
        held.waited >= held.bound && keeper.is_alive(),
        "the control {keeper_pid} lived through the whole bound: {held}"
    );
    #[cfg(target_os = "linux")]
    {
        let attribution = sentinel_attribution(keeper_pid, &identity);
        assert!(
            attribution.contains("holds a copy of the sentinel"),
            "and its table says so, which is the reading a report of the fork under test would \
             give: {attribution}"
        );
    }
    let status = keeper.release();
    assert!(
        status.success(),
        "the released control exited cleanly: {status:?}"
    );
    if let Err(held) = sentinel_closed_within(&mut observer, LEASE_RELEASE_BOUND, &mut |_| {}) {
        panic!(
            "and answers EOF once that fork has exited: {held}; {}",
            sentinel_attribution(keeper_pid, &identity)
        );
    }
}

/// The lease observation the recovery suite's lease-copy waits make
/// (`workspace_manager::fixture::observe_cleanup_lease`) tells apart what
/// `observe_cleanup_hold` folds together: a lease a fork's copy holds, and an
/// inspection that failed, both of which production reads held, fail-closed.
/// A wait that trusted production's answer retried an inspection error until
/// it passed (I5-1, the follow-up B record's §9.22). Each state is constructed
/// and read by both: no lease file, a parked fork's copy, that copy released,
/// the lease file at mode `000`, and its mode put back by a wait's
/// acknowledgement. Evaluated on the Unix legs, where the lease exists and a
/// mode bit binds a non-root user.
#[cfg(unix)]
#[test]
fn the_lease_waits_observation_tells_a_failed_inspection_from_a_held_lease() {
    use crate::workspace_manager::fixture::{
        ParkedFork, a_wait_read_the_lease_held, observe_cleanup_lease, unreadable_until_read_held,
    };

    let tree = scratch("lease-told-apart");
    let public = public_dir(&tree.path().join("repo"), "01CHILDLEASE00000000000000C");
    fs::create_dir_all(&public).expect("the run's public directory");
    let observed = || {
        (
            observe_cleanup_lease(&public).map_err(|error| error.kind()),
            observe_cleanup_hold(&public, &mut NoHooks),
        )
    };
    assert_eq!(
        observed(),
        (Ok(false), false),
        "no lease file: free to both"
    );

    let parked = ParkedFork::holding_the_lease_of(&public);
    assert_eq!(
        observed(),
        (Ok(true), true),
        "the copy the parked fork {} keeps: held to both",
        parked.pid()
    );
    let status = parked.release();
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
    assert_eq!(observed(), (Ok(false), false), "released: free to both");

    let unreadable = unreadable_until_read_held(&public.join("cleanup.lock"));
    assert_eq!(
        observed(),
        (Err(std::io::ErrorKind::PermissionDenied), true),
        "an inspection that failed is the error here, where production reads it held"
    );
    assert!(
        unreadable.never_read_held(),
        "observing acknowledged nothing: only a wait's acknowledgement puts the mode back"
    );
    a_wait_read_the_lease_held();
    assert!(
        !unreadable.never_read_held(),
        "a wait's acknowledgement of a held reading put the mode back"
    );
    assert_eq!(
        observed(),
        (Ok(false), false),
        "and the lease reads free to both again"
    );
}

/// Whether `pid` is no child of this process any more, asked without
/// collecting anything: `waitid` with `WNOWAIT` answers `ECHILD`, so it has
/// been collected. A child still there, running or ended, is left exactly as
/// it was: this reads and never reaps, so an assertion made with it cannot
/// act on a number whose owner may already have let it go. It answered with
/// `waitpid`, which collected an ended child as a side effect of asking,
/// after which a test could signal the number it had just freed
/// (`PR320-R6-MAIN-002`).
#[cfg(unix)]
fn is_reaped(pid: libc::pid_t) -> bool {
    // SAFETY: `zeroed` is a valid `siginfo_t`. `waitid` writes one
    // `siginfo_t` through the pointer, which lives for the call, and takes
    // the id and the flags by value; `WNOWAIT` leaves whatever it reports
    // uncollected.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let answered = unsafe {
        libc::waitid(
            libc::P_PID,
            libc::id_t::try_from(pid).expect("a pid names a process, so it fits an id"),
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    answered == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
}

/// Collect `pid`, a child of this process its owner left uncollected, within
/// `bound`, `waitpid` with `WNOHANG` every 5 ms: its status, or `None` for a
/// child not collected by the end of the bound. For a test that collects a
/// child its owner could not, from a thread no policy binds; never `waitpid`
/// without `WNOHANG`, which would hold the test for as long as the kernel
/// took. Each rest is one `nanosleep` capped at what is left of the bound
/// ([`rest_within`]), as every wait of this module's is.
#[cfg(target_os = "linux")]
fn collect_child_within(pid: libc::pid_t, bound: Duration) -> Option<std::process::ExitStatus> {
    use std::os::unix::process::ExitStatusExt as _;

    let started = Instant::now();
    loop {
        let mut status = 0;
        // SAFETY: `waitpid` writes one int through `status`, which lives for
        // the call, and takes the pid and the flags by value.
        let answered = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if answered == pid {
            return Some(std::process::ExitStatus::from_raw(status));
        }
        assert_eq!(
            answered,
            0,
            "waitpid({pid}, WNOHANG): {}",
            std::io::Error::last_os_error()
        );
        if started.elapsed() >= bound {
            return None;
        }
        rest_within(
            Duration::from_millis(5),
            bound.saturating_sub(started.elapsed()),
        );
    }
}

/// Stop the parked child `pid` and observe that it stopped, so that it
/// cannot read its release: `SIGSTOP`, then `waitpid` with `WUNTRACED`,
/// which reports the stop and collects nothing.
#[cfg(unix)]
fn stop_parked_child(pid: libc::pid_t) {
    // SAFETY: `kill` takes a pid and a signal by value; the pid is a parked
    // child this test owns.
    assert_eq!(
        unsafe { libc::kill(pid, libc::SIGSTOP) },
        0,
        "stop the parked child {pid}: {}",
        std::io::Error::last_os_error()
    );
    let mut status = 0;
    // SAFETY: as `is_reaped`; `WUNTRACED` reports the stop and collects
    // nothing.
    assert_eq!(
        unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) },
        pid,
        "observe the stop of {pid}: {}",
        std::io::Error::last_os_error()
    );
    assert!(
        libc::WIFSTOPPED(status),
        "the child {pid} is stopped: {status:#x}"
    );
}

/// Cutting a lifeline whose other end every holder has already closed is a
/// cut, whatever the platform answers, as long as the presence end had
/// answered EOF first: Linux shuts the end down, and macOS answers
/// `ENOTCONN` (os error 57), which says no process held the other end any
/// more, so no warden was left to wake. A real socket pair, its other end
/// closed, then the cut the lifeline makes: accepted on both. The same
/// not-connected answer while the presence end was still held is two
/// answers that disagree, and is a cut not made; any other answer is a cut
/// not made. Before, macOS's answer was noted as a lifeline that could not
/// be cut, although the wrapper's group kill had already ended the scenario
/// and its warden, and the five tests that hold a lifeline on every Unix
/// failed on native macOS (CI run 36018639391 at `980301ff`). Every Unix;
/// native macOS gives the `ENOTCONN` its run.
#[cfg(unix)]
#[test]
fn cutting_a_lifeline_whose_other_end_every_holder_has_closed_is_a_cut() {
    let not_connected = || std::io::Error::from(std::io::ErrorKind::NotConnected);
    let (cut, other) = std::os::unix::net::UnixStream::pair().expect("a socket pair");
    drop(other);
    let answered = cut_answered(cut.shutdown(std::net::Shutdown::Write), true);
    assert!(
        matches!(answered, Ok(Cut::Made | Cut::NothingHeldIt(_))),
        "a cut whose other end nothing holds, the presence end closed, is a cut: {answered:?}"
    );
    assert_eq!(
        cut_answered(Err(not_connected()), true),
        Ok(Cut::NothingHeldIt(not_connected().to_string())),
        "not connected, the presence end closed, is a lifeline no process held any more"
    );
    let disagreeing = cut_answered(Err(not_connected()), false);
    assert!(
        disagreeing
            .as_ref()
            .is_err_and(|why| why.contains("the two answers disagree")),
        "not connected while the presence end was still held is a cut not made: {disagreeing:?}"
    );
    for presence_closed in [true, false] {
        assert!(
            cut_answered(
                Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe)),
                presence_closed
            )
            .is_err(),
            "any other answer is a cut not made, the presence end closed or not"
        );
        assert_eq!(
            cut_answered(Ok(()), presence_closed),
            Ok(Cut::Made),
            "a shutdown made is a cut"
        );
    }
}

/// Install `program` as this thread's seccomp policy, the way
/// `agent::proc`'s termination tests install theirs: `PR_SET_NO_NEW_PRIVS`,
/// then `PR_SET_SECCOMP` in filter mode. A policy is the thread's and every
/// process it forks, and it cannot be removed; libtest runs each test on a
/// thread of its own, so it ends with the test.
#[cfg(target_os = "linux")]
fn install_seccomp_policy(program: &mut [libc::sock_filter]) {
    const NONE: libc::c_long = 0;
    const NO_NEW_PRIVS: libc::c_long = 1;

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
}

/// A control that a policy is in force: `close_range` with a first
/// descriptor above its last is `EINVAL` from the kernel, so the errno it
/// answers here is only ever the policy's.
#[cfg(target_os = "linux")]
fn assert_close_range_answers(errno: libc::c_int) {
    // SAFETY: a raw syscall over a numeric range the kernel refuses as
    // empty; it closes nothing.
    let answered = unsafe { libc::syscall(libc::SYS_close_range, 3_u32, 2_u32, 0_u32) };
    let error = std::io::Error::last_os_error();
    assert!(
        answered == -1 && error.raw_os_error() == Some(errno),
        "close_range answers {}: {answered} / {error}",
        std::io::Error::from_raw_os_error(errno)
    );
}

/// A refusal installed on an owner's thread before the owner meets it: each
/// refusal binds that thread alone and is asked the calls it must now refuse
/// (alongside any allowed controls) via [`Refusal::in_force`], so a
/// regression built on these enters the denial it is about, and one not in
/// force fails the regression rather than passing it. Each is a seccomp
/// policy of the thread and of every process it forks.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug)]
enum Refusal {
    /// `kill` answers `EPERM`: the OS refuses every signal the thread sends.
    Kill,
    /// A write to descriptor 2 answers this errno; other writes are made.
    StderrWrites(libc::c_int),
    /// An `openat` (and on `x86_64`, `open`) without `O_DIRECTORY` answers
    /// `EINTR`; directories open.
    NondirectoryOpens,
    /// `clock_nanosleep` and `nanosleep` both answer `EINTR`: every rest the
    /// thread takes is refused, before it has rested at all.
    Rests,
    /// `sendto` answers `EINTR`: a write to a Unix socket is refused.
    Sends,
}

#[cfg(target_os = "linux")]
impl Refusal {
    /// Install this refusal on this thread.
    fn install(self) {
        match self {
            Self::Kill => refuse_syscall_on_this_thread(libc::SYS_kill, libc::EPERM),
            Self::StderrWrites(errno) => refuse_stderr_writes_on_this_thread(errno),
            Self::NondirectoryOpens => refuse_nondirectory_opens_on_this_thread(libc::EINTR),
            Self::Rests => refuse_sleep_syscalls_on_this_thread(libc::EINTR),
            Self::Sends => refuse_syscall_on_this_thread(libc::SYS_sendto, libc::EINTR),
        }
    }

    /// The calls this refusal must now answer, made on this thread: `Ok` when
    /// every refused call answered the refusal and any allowed control
    /// succeeded, and what it answered otherwise. Nothing here panics or
    /// prints: a thread whose stderr is refused has no channel for either.
    fn in_force(self) -> Result<(), String> {
        use std::io::Write as _;
        use std::os::fd::FromRawFd as _;

        match self {
            Self::Kill => {
                // SAFETY: signal 0 delivers nothing; the call only asks
                // whether this process may be signalled.
                let answered = unsafe { libc::kill(libc::getpid(), 0) };
                refused_with(answered == -1, libc::EPERM, "kill(getpid(), 0)")
            }
            Self::StderrWrites(errno) => {
                // SAFETY: a write of no bytes reads nothing from the buffer;
                // descriptor 2 is this process's standard error.
                let answered = unsafe { libc::write(libc::STDERR_FILENO, b"".as_ptr().cast(), 0) };
                refused_with(answered == -1, errno, "write(2, \"\", 0)")
            }
            Self::NondirectoryOpens => {
                // SAFETY: `open` reads the NUL-terminated name, a literal, and
                // takes the flags by value; nothing is created.
                let answered = unsafe {
                    libc::open(
                        c"/proc/self/stat".as_ptr(),
                        libc::O_RDONLY | libc::O_CLOEXEC,
                    )
                };
                let error = std::io::Error::last_os_error();
                if answered >= 0 {
                    // SAFETY: opened just now by this call and owned by
                    // nothing else; the `File` closes it on its drop.
                    drop(unsafe { File::from_raw_fd(answered) });
                    return Err(String::from(
                        "open(/proc/self/stat) was made: the refusal is not in force",
                    ));
                }
                if error.raw_os_error() != Some(libc::EINTR) {
                    return Err(format!(
                        "open(/proc/self/stat) answered {error}, not the refusal"
                    ));
                }
                fs::read_dir("/proc")
                    .map(drop)
                    .map_err(|error| format!("the listing's own open was refused too: {error}"))?;
                #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
                {
                    // SAFETY: `SYS_open` reads the NUL-terminated literal name
                    // and takes the flags and mode by value; nothing is created
                    // without `O_CREAT`.
                    let raw = unsafe {
                        libc::syscall(
                            libc::SYS_open,
                            c"/proc/self/stat".as_ptr(),
                            libc::c_long::from(libc::O_RDONLY | libc::O_CLOEXEC),
                            0_u32,
                        )
                    };
                    let error = std::io::Error::last_os_error();
                    if raw >= 0 {
                        if let Ok(fd) = libc::c_int::try_from(raw) {
                            // SAFETY: `fd` was opened just now by this call and
                            // is owned by nothing else.
                            let _ = unsafe { libc::close(fd) };
                        }
                        return Err(String::from(
                            "syscall(SYS_open, /proc/self/stat) was made: the refusal is not in \
                             force",
                        ));
                    }
                    if raw != -1 || error.raw_os_error() != Some(libc::EINTR) {
                        return Err(format!(
                            "syscall(SYS_open, /proc/self/stat) answered {raw} / {error}, not the \
                             refusal"
                        ));
                    }

                    // SAFETY: `SYS_open` reads the NUL-terminated literal
                    // directory path and takes the flags and mode by value;
                    // nothing is created without `O_CREAT`.
                    let dir = unsafe {
                        libc::syscall(
                            libc::SYS_open,
                            c"/proc".as_ptr(),
                            libc::c_long::from(
                                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                            ),
                            0_u32,
                        )
                    };
                    let error = std::io::Error::last_os_error();
                    if dir < 0 {
                        return Err(format!(
                            "syscall(SYS_open, /proc, O_DIRECTORY) was refused too: {error}"
                        ));
                    }
                    let fd = libc::c_int::try_from(dir).map_err(|error| {
                        format!(
                            "syscall(SYS_open, /proc, O_DIRECTORY) returned non-fd {dir}: {error}"
                        )
                    })?;
                    // SAFETY: `fd` was opened just now by this call and is
                    // owned by nothing else.
                    if unsafe { libc::close(fd) } != 0 {
                        let error = std::io::Error::last_os_error();
                        return Err(format!(
                            "closing directory fd from syscall(SYS_open, /proc): {error}"
                        ));
                    }
                }
                Ok(())
            }
            Self::Rests => {
                let request = libc::timespec {
                    tv_sec: 0,
                    tv_nsec: 1,
                };
                // SAFETY: `nanosleep` reads the one `timespec`, which lives
                // for the call; the remainder pointer is null.
                let answered = unsafe { libc::nanosleep(&request, std::ptr::null_mut()) };
                refused_with(answered == -1, libc::EINTR, "nanosleep")?;
                // SAFETY: `SYS_nanosleep` reads the one `timespec`, which lives
                // for the call; the remainder pointer is null.
                let raw = unsafe {
                    libc::syscall(
                        libc::SYS_nanosleep,
                        std::ptr::from_ref(&request),
                        std::ptr::null_mut::<libc::timespec>(),
                    )
                };
                refused_with(raw == -1, libc::EINTR, "syscall(SYS_nanosleep)")
            }
            Self::Sends => {
                let (mut sender, _receiver) = std::os::unix::net::UnixStream::pair()
                    .map_err(|error| format!("a socket pair for the send: {error}"))?;
                match sender.write(&[1]) {
                    Err(error) if error.raw_os_error() == Some(libc::EINTR) => Ok(()),
                    other => Err(format!(
                        "a send on a Unix socket answered {other:?}, not the refusal"
                    )),
                }
            }
        }
    }
}

/// `Refusal::NondirectoryOpens` refuses both `openat` and (on `x86_64`) direct
/// `SYS_open` without `O_DIRECTORY`, while allowing directory opens through
/// both paths. Runs on a dedicated thread so the seccomp filter dies with that
/// thread.
#[cfg(target_os = "linux")]
#[test]
fn nondirectory_open_refusal_enforces_openat_and_direct_open_controls() {
    let outcome = std::thread::spawn(|| -> Result<(), String> {
        // Pre-policy controls: non-directory opens succeed before the filter
        // is installed, proving the post-policy `EINTR` comes from seccomp.
        // SAFETY: `open` reads the NUL-terminated literal name and takes the
        // flags by value; nothing is created.
        let pre_open = unsafe {
            libc::open(
                c"/proc/self/stat".as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC,
            )
        };
        if pre_open < 0 {
            return Err(format!(
                "pre-policy open(/proc/self/stat) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: `pre_open` was opened just now by this call and is owned by
        // nothing else.
        if unsafe { libc::close(pre_open) } != 0 {
            return Err(format!(
                "closing pre-policy open(/proc/self/stat): {}",
                std::io::Error::last_os_error()
            ));
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            // SAFETY: `SYS_open` reads the NUL-terminated literal name and
            // takes the flags and mode by value; nothing is created.
            let pre_raw = unsafe {
                libc::syscall(
                    libc::SYS_open,
                    c"/proc/self/stat".as_ptr(),
                    libc::c_long::from(libc::O_RDONLY | libc::O_CLOEXEC),
                    0_u32,
                )
            };
            if pre_raw < 0 {
                return Err(format!(
                    "pre-policy syscall(SYS_open, /proc/self/stat) failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let fd = libc::c_int::try_from(pre_raw).map_err(|error| {
                format!("pre-policy SYS_open returned non-fd {pre_raw}: {error}")
            })?;
            // SAFETY: `fd` was opened just now by this call and is owned by
            // nothing else.
            if unsafe { libc::close(fd) } != 0 {
                return Err(format!(
                    "closing pre-policy SYS_open fd: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }

        // Install the policy and run `Refusal::NondirectoryOpens::in_force`,
        // which exercises `libc::open`, `fs::read_dir`, and on `x86_64` both
        // direct `SYS_open` negative and positive controls.
        refuse_on_this_thread(&[Refusal::NondirectoryOpens])?;

        // Verify `open_once` sees `EINTR`, directory `open` still succeeds,
        // and unrelated syscalls remain allowed.
        match open_once(Path::new("/proc/self/stat")) {
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            other => {
                return Err(format!(
                    "open_once(/proc/self/stat) under refusal answered {other:?}, not EINTR"
                ));
            }
        }
        // SAFETY: `open` reads the NUL-terminated literal directory name and
        // takes the flags by value; nothing is created.
        let dir_fd = unsafe {
            libc::open(
                c"/proc".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if dir_fd < 0 {
            return Err(format!(
                "directory open(/proc, O_DIRECTORY) was refused: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: `dir_fd` was opened just now by this call and is owned by
        // nothing else.
        if unsafe { libc::close(dir_fd) } != 0 {
            return Err(format!(
                "closing directory open(/proc): {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: `getpid` takes no arguments and touches no memory.
        if unsafe { libc::getpid() } <= 0 {
            return Err(String::from("unrelated syscall getpid failed under filter"));
        }
        Ok(())
    })
    .join()
    .expect("the seccomp open-refusal probe thread ends");
    assert_eq!(outcome, Ok(()));
}

/// Both `Refusal::Rests` and
/// `workspace_manager::fixture::refuse_rests_on_this_thread` refuse
/// `libc::nanosleep` (via `clock_nanosleep` on glibc or `nanosleep` on musl)
/// and direct `SYS_nanosleep` with `EINTR`, while leaving unrelated syscalls
/// allowed. Each policy runs on a dedicated thread so the filter dies with
/// that thread.
#[cfg(target_os = "linux")]
#[test]
fn rest_refusal_enforces_both_clock_nanosleep_and_direct_nanosleep_probes() {
    type RestRefusalInstaller = fn() -> Result<(), String>;

    let installers: [(&str, RestRefusalInstaller); 2] = [
        ("rundir Refusal::Rests", || {
            refuse_on_this_thread(&[Refusal::Rests])
        }),
        (
            "workspace_manager::fixture::refuse_rests_on_this_thread",
            crate::workspace_manager::fixture::refuse_rests_on_this_thread,
        ),
    ];
    for (label, install) in installers {
        let outcome = std::thread::spawn(move || -> Result<(), String> {
            let request = libc::timespec {
                tv_sec: 0,
                tv_nsec: 1,
            };
            // Pre-policy controls: both libc `nanosleep` and direct
            // `SYS_nanosleep` succeed before the filter is installed.
            let mut pre_libc_ok = false;
            for _ in 0..3 {
                // SAFETY: `nanosleep` reads `request`, which lives for the
                // call; the remainder pointer is null.
                if unsafe { libc::nanosleep(&request, std::ptr::null_mut()) } == 0 {
                    pre_libc_ok = true;
                    break;
                }
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::EINTR) {
                    return Err(format!("pre-policy libc::nanosleep failed: {error}"));
                }
            }
            if !pre_libc_ok {
                return Err(String::from(
                    "pre-policy libc::nanosleep was interrupted three times",
                ));
            }
            let mut pre_raw_ok = false;
            for _ in 0..3 {
                // SAFETY: `SYS_nanosleep` reads `request`, which lives for
                // the call; the remainder pointer is null.
                if unsafe {
                    libc::syscall(
                        libc::SYS_nanosleep,
                        std::ptr::from_ref(&request),
                        std::ptr::null_mut::<libc::timespec>(),
                    )
                } == 0
                {
                    pre_raw_ok = true;
                    break;
                }
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::EINTR) {
                    return Err(format!("pre-policy SYS_nanosleep failed: {error}"));
                }
            }
            if !pre_raw_ok {
                return Err(String::from(
                    "pre-policy SYS_nanosleep was interrupted three times",
                ));
            }

            install()?;

            // SAFETY: `nanosleep` reads `request`, which lives for the call;
            // the remainder pointer is null.
            let answered = unsafe { libc::nanosleep(&request, std::ptr::null_mut()) };
            refused_with(answered == -1, libc::EINTR, "post-policy nanosleep")?;
            // SAFETY: `SYS_nanosleep` reads `request`, which lives for the
            // call; the remainder pointer is null.
            let raw = unsafe {
                libc::syscall(
                    libc::SYS_nanosleep,
                    std::ptr::from_ref(&request),
                    std::ptr::null_mut::<libc::timespec>(),
                )
            };
            refused_with(raw == -1, libc::EINTR, "post-policy syscall(SYS_nanosleep)")?;
            // SAFETY: `getpid` takes no arguments and touches no memory.
            if unsafe { libc::getpid() } <= 0 {
                return Err(String::from("unrelated syscall getpid failed under filter"));
            }
            Ok(())
        })
        .join()
        .unwrap_or_else(|_| panic!("{label}: the seccomp rest-refusal probe thread panicked"));
        assert_eq!(outcome, Ok(()), "{label}");
    }
}

/// `workspace_manager::fixture::refuse_thread_creation_on_this_thread` refuses
/// both `SYS_clone3` (glibc) and `SYS_clone` (musl) probes as well as
/// `std::thread::Builder::spawn` with `EAGAIN`, while rejecting both raw
/// probes with kernel `EINVAL` (not `EAGAIN`) and allowing thread creation
/// before installation, and leaving unrelated syscalls allowed afterwards.
/// Runs on a dedicated thread so the seccomp filter dies with that thread.
#[cfg(target_os = "linux")]
#[test]
fn thread_creation_refusal_enforces_both_clone3_and_clone_probes() {
    let outcome = std::thread::spawn(|| -> Result<(), String> {
        // Pre-policy negative controls: without the filter, the kernel rejects
        // both invalid probes with `EINVAL` (not `EAGAIN`), and spawning a real
        // thread succeeds.
        // SAFETY: `clone3` with a null `clone_args` pointer and size 0 never
        // dereferences memory and never spawns anything; without seccomp the
        // kernel rejects it with `EINVAL`.
        let pre_clone3 =
            unsafe { libc::syscall(libc::SYS_clone3, std::ptr::null::<libc::c_void>(), 0_usize) };
        let pre_clone3_error = std::io::Error::last_os_error();
        if pre_clone3 != -1 || pre_clone3_error.raw_os_error() != Some(libc::EINVAL) {
            return Err(format!(
                "pre-policy SYS_clone3 probe answered {pre_clone3} ({pre_clone3_error}), not EINVAL"
            ));
        }
        let pre_clone = crate::workspace_manager::fixture::probe_invalid_clone_syscall();
        let pre_clone_error = std::io::Error::last_os_error();
        if pre_clone != -1 || pre_clone_error.raw_os_error() != Some(libc::EINVAL) {
            return Err(format!(
                "pre-policy SYS_clone probe answered {pre_clone} ({pre_clone_error}), not EINVAL"
            ));
        }
        let pre_handle = std::thread::Builder::new()
            .spawn(|| 42_u8)
            .map_err(|error| format!("pre-policy thread spawn failed: {error}"))?;
        let pre_joined = pre_handle
            .join()
            .map_err(|_| String::from("pre-policy spawned thread panicked"))?;
        if pre_joined != 42_u8 {
            return Err(format!(
                "pre-policy spawned thread returned {pre_joined}, expected 42"
            ));
        }

        crate::workspace_manager::fixture::refuse_thread_creation_on_this_thread(libc::EAGAIN);

        // Post-policy controls: both direct probes and `std::thread::Builder`
        // fail with `EAGAIN`, while unrelated syscalls stay allowed.
        // SAFETY: `clone3` with a null `clone_args` pointer and size 0 never
        // dereferences memory and never spawns anything; under the filter,
        // seccomp intercepts `SYS_clone3` and answers `EAGAIN`.
        let post_clone3 =
            unsafe { libc::syscall(libc::SYS_clone3, std::ptr::null::<libc::c_void>(), 0_usize) };
        refused_with(post_clone3 == -1, libc::EAGAIN, "post-policy SYS_clone3")?;
        let post_clone = crate::workspace_manager::fixture::probe_invalid_clone_syscall();
        refused_with(post_clone == -1, libc::EAGAIN, "post-policy SYS_clone")?;
        match std::thread::Builder::new().spawn(|| ()) {
            Err(error) if error.raw_os_error() == Some(libc::EAGAIN) => {}
            Err(error) => {
                return Err(format!(
                    "post-policy thread spawn answered {error}, not EAGAIN"
                ));
            }
            Ok(handle) => {
                let joined = handle.join();
                return Err(format!(
                    "post-policy thread spawn succeeded ({joined:?}): the refusal is not in force"
                ));
            }
        }
        // SAFETY: `getpid` takes no arguments and touches no memory.
        if unsafe { libc::getpid() } <= 0 {
            return Err(String::from("unrelated syscall getpid failed under filter"));
        }
        Ok(())
    })
    .join()
    .expect("the seccomp thread-creation-refusal probe thread ends");
    assert_eq!(outcome, Ok(()));
}

/// The sentinel proof under a named condition: with this process's copy of
/// a socket end closed, the read on the other end answers EOF within the
/// bound, so the parked fork holds no copy of it, and its `/proc` table is
/// exactly stdio, the lease and its socket; the fork holds the lease, and is
/// released. Linux only, as its two callers are: the conditions are seccomp
/// policies, and a Unix-wide helper with Linux-only callers is dead code on
/// macOS, where `-D warnings` makes that a failed build.
#[cfg(target_os = "linux")]
fn assert_a_parked_fork_isolates_a_sentinel(tag: &str, under: &str) {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    let tree = scratch(tag);
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000008");
    fs::create_dir_all(&public).expect("the run's public directory");
    let (sentinel, mut observer) = sentinel_pair();
    let identity = sentinel_identity(sentinel.as_raw_fd());
    let parked = ParkedFork::holding_the_lease_of(&public);
    let holder = parked.pid();
    let [lease_number, socket_number] = parked.kept();
    assert!(
        parked.is_alive() && observe_cleanup_hold(&public, &mut NoHooks),
        "{under}: the parked fork {holder} holds the lease"
    );
    assert_the_forks_table_is_stdio_the_lease_and_its_socket(
        holder,
        lease_number,
        socket_number,
        under,
    );
    drop(sentinel);
    if let Err(held) = sentinel_closed_within(&mut observer, LEASE_RELEASE_BOUND, &mut |_| {}) {
        panic!(
            "{under}: with this process's copy of the sentinel closed the read answers EOF, so no \
             copy of it survives in fork {holder}: {held}; {}",
            sentinel_attribution(holder, &identity)
        );
    }
    let status = parked.release();
    assert!(
        status.success(),
        "{under}: the released fork exited cleanly: {status:?}"
    );
}

/// A scenario's lifeline, the test's two ends of it (`PR320-R6-REG-002`,
/// `PR320-R6-MAIN-002`). The scenario process is handed the other two as its
/// stdin and its stdout ([`ScenarioEnds`]), and every process it makes
/// inherits them, except its warden.
///
/// **Presence.** Every process of the scenario holds a copy of the other end
/// of `presence` as its stdin, the processes it forks and spawns keeping
/// it, so `presence` answers EOF exactly when every one of them has exited
/// ([`sentinel_closed_within`]): the kernel's answer, which no process
/// number enters. The wardens hold none, so the answer is about the
/// scenario's own processes and never about the wardens that end them.
///
/// **Cut.** The group's warden, started by every scenario that leads its own
/// group ([`arm_this_groups_warden`]), holds the other end of `cut` as its
/// stdin and blocks on it; shutting `cut` down for writing -- or this
/// process's death, which closes it -- is EOF there, and the warden ends its
/// own process group with `kill(0, SIGKILL)`: the one group id the kernel
/// keeps for a live member, so no number is signalled that could have been
/// handed out again, stopped members are ended with the rest, and a wrapper
/// blocked on the scenario is released.
///
/// So a test owns the end of what it started however the wrapper under test
/// behaves: it observes, cuts, observes again, and asserts only then
/// ([`Lifeline::account`]). What escapes it is named there.
#[cfg(unix)]
struct Lifeline {
    presence: std::os::unix::net::UnixStream,
    cut: std::os::unix::net::UnixStream,
}

/// A scenario process's ends of a [`Lifeline`]: its stdin, the presence
/// end, and its stdout, the end its wardens read the cut on.
#[cfg(unix)]
struct ScenarioEnds {
    presence: std::process::Stdio,
    cut: std::process::Stdio,
}

/// How a scenario process is handed its lifeline.
#[cfg(unix)]
enum ScenarioLifeline {
    /// A lifeline the caller holds ([`lifeline`]): the scenario's stdin and
    /// stdout are its ends, and the scenario is told the harness's group.
    Held(ScenarioEnds),
    /// The lifeline this process was handed, passed on unchanged -- its stdin
    /// and stdout, and the harness's group in its environment -- when it has
    /// one; when it has none, as in a test that runs a scenario owner in the
    /// harness itself, the scenario's stdin and stdout are `/dev/null` and no
    /// warden is started. Linux, as every scenario that runs a scenario of
    /// its own is.
    #[cfg(target_os = "linux")]
    PassedOn,
}

/// A new lifeline: the test's ends and the scenario's.
#[cfg(unix)]
fn lifeline() -> (Lifeline, ScenarioLifeline) {
    use std::os::fd::OwnedFd;

    let (presence_given, presence) = sentinel_pair();
    let (cut, cut_given) =
        std::os::unix::net::UnixStream::pair().expect("a socket pair for a lifeline's cut");
    (
        Lifeline { presence, cut },
        ScenarioLifeline::Held(ScenarioEnds {
            presence: std::process::Stdio::from(OwnedFd::from(presence_given)),
            cut: std::process::Stdio::from(OwnedFd::from(cut_given)),
        }),
    )
}

#[cfg(unix)]
impl Lifeline {
    /// Account for a scenario the wrapper has returned from, before anything
    /// about it is asserted: observe whether every process of the scenario
    /// has exited ([`LEFTOVER_BOUND`]), then cut, then observe the same
    /// within [`LEASE_RELEASE_BOUND`], then observe each of `groups` -- the
    /// scenario's own and any it named as a leader of its own -- to have no
    /// process running, without signalling it
    /// ([`group_observed_empty_within`]). Every observation is bounded and
    /// made one attempt at a time. The first finding is the state the
    /// wrapper left, kept for the test's own assertions; the rest are this
    /// test's cleanup of it, which ran whatever the wrapper did.
    ///
    /// The presence end's EOF says every holder has closed it, not that a
    /// group is empty: a process that closed or replaced its stdin, or left
    /// its group, escapes it, and the group observations cover the first.
    /// None of the scenarios here does either: every process they make keeps
    /// the stdin it inherits -- the children they spawn inherit it, a parked
    /// fork keeps stdio, and a scenario owner inside a scenario passes the
    /// lifeline on -- and none leaves its group but a scenario leader, which
    /// leads a group of its own with a warden of its own; a warden holds the
    /// cut end, never the presence end.
    fn account(&mut self, groups: &[libc::pid_t]) -> Leftovers {
        let when_the_wrapper_returned =
            sentinel_closed_within(&mut self.presence, LEFTOVER_BOUND, &mut |_| {});
        let shutdown_answer = self.cut.shutdown(std::net::Shutdown::Write);
        Self::account_after_cut(
            when_the_wrapper_returned,
            shutdown_answer,
            &mut self.presence,
            groups,
        )
    }

    fn account_after_cut(
        when_the_wrapper_returned: Result<(Duration, u32), SentinelHeldPastBound>,
        shutdown_answer: std::io::Result<()>,
        presence: &mut impl std::io::Read,
        groups: &[libc::pid_t],
    ) -> Leftovers {
        // Even a late EOF proves the presence peer had closed before shutdown.
        let presence_closed = match when_the_wrapper_returned {
            Ok(_) => true,
            Err(held) => held.eof_late,
        };
        let cut = cut_answered(shutdown_answer, presence_closed);
        let after_the_cut = sentinel_closed_within(presence, LEASE_RELEASE_BOUND, &mut |_| {});
        let groups = groups
            .iter()
            .map(|&group| {
                (
                    group,
                    group_observed_empty_within(group, SCENARIO_GROUP_BOUND),
                )
            })
            .collect();
        Leftovers {
            when_the_wrapper_returned,
            cut,
            after_the_cut,
            groups,
        }
    }
}

/// The scenario process and every process it forks, owned from the spawn.
/// The spawn puts it in a process group of its own, so a kill of the group
/// reaches what it forked -- a parked fork it left stopped, which cannot read
/// the EOF that would otherwise end it; its stderr is a pipe read without
/// blocking, a bounded turn at a time, so what it wrote so far is always in
/// hand and nothing is ever joined or retried; once the process has ended,
/// or run past its bound, its group is killed while the id is still its own,
/// the leader collected, the group observed until no member is left and the
/// pipe drained, each step within [`SCENARIO_GROUP_BOUND`] and each step's
/// failure -- a kill the OS refused, a leader not collected, a member or a
/// pipe copy that outlived the bound -- noted and never read as done; and
/// dropping this value with the process uncollected kills the group and
/// collects the process within the same bound, never panicking and never
/// waiting past it, so an unwinding caller leaves no child of this process
/// behind and no descendant of the scenario stopped or parked, and says on
/// stderr whatever of that it could not do, each state as it is. The kill
/// always precedes the collection: a collected pid is a number the kernel
/// may hand out again, and a group id with it. Every step is one attempt
/// whatever the kernel answers: every rest between two turns one
/// `nanosleep` a signal or a policy may cut short and nothing makes again
/// (`rest_within`, `PR320-R5-MAIN-006`), every open of the group's
/// observation one `open` (`open_once`, `PR320-R5-MAIN-002`), and the drop's
/// report said through `say_on_stderr`, which neither retries a refused
/// write nor panics on a failed one (`PR320-R5-MAIN-001`,
/// `PR320-R5-REG-001`, `PR320-R5-REG-002`).
#[cfg(unix)]
struct ScenarioChild {
    child: std::process::Child,
    stderr: std::process::ChildStderr,
    text: Vec<u8>,
    eof: bool,
    notes: String,
    collected: Option<std::process::ExitStatus>,
}

#[cfg(unix)]
impl ScenarioChild {
    /// Spawn the test binary on `parked_fork_isolation_kill_child` with
    /// `scenario` named, in a group of its own, its stdin and stdout the
    /// ends of the lifeline it is handed ([`ScenarioLifeline`]), its stderr
    /// piped and made non-blocking once the process is owned.
    fn spawn(scenario: &str, lifeline: ScenarioLifeline) -> Self {
        use std::os::fd::AsRawFd as _;
        use std::os::unix::process::CommandExt as _;

        let exe = std::env::current_exe().expect("test binary");
        let mut command = std::process::Command::new(exe);
        command
            .args([
                "--exact",
                "rundir::tests::parked_fork_isolation_kill_child",
                "--ignored",
                "--nocapture",
            ])
            .env("UPSTROKE_TEST_PARKED_FORK_SCENARIO", scenario)
            .stderr(std::process::Stdio::piped())
            .process_group(0);
        match lifeline {
            ScenarioLifeline::Held(ends) => {
                // SAFETY: `getpgrp` takes nothing and cannot fail.
                let harness = unsafe { libc::getpgrp() };
                command
                    .stdin(ends.presence)
                    .stdout(ends.cut)
                    .env(SCENARIO_HARNESS_GROUP, harness.to_string());
            }
            #[cfg(target_os = "linux")]
            ScenarioLifeline::PassedOn if std::env::var_os(SCENARIO_HARNESS_GROUP).is_some() => {
                command
                    .stdin(std::process::Stdio::inherit())
                    .stdout(std::process::Stdio::inherit());
            }
            #[cfg(target_os = "linux")]
            ScenarioLifeline::PassedOn => {
                command
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null());
            }
        }
        let mut child = command.spawn().expect("spawn the scenario child");
        let stderr = child.stderr.take().expect("the child's stderr is piped");
        let owned = Self {
            child,
            stderr,
            text: Vec::new(),
            eof: false,
            notes: String::new(),
            collected: None,
        };
        // SAFETY: `fcntl` with `F_GETFL` reads the flags of this process's
        // own descriptor, the pipe's read end, and touches no memory. Made
        // once the process is owned, so a failure here unwinds through the
        // owner's drop.
        let flags = unsafe { libc::fcntl(owned.stderr.as_raw_fd(), libc::F_GETFL) };
        assert_ne!(
            flags,
            -1,
            "read the pipe's flags: {}",
            std::io::Error::last_os_error()
        );
        // SAFETY: `fcntl` with `F_SETFL` sets those flags and touches no
        // memory; the descriptor is this value's own.
        let set = unsafe {
            libc::fcntl(
                owned.stderr.as_raw_fd(),
                libc::F_SETFL,
                flags | libc::O_NONBLOCK,
            )
        };
        assert_ne!(
            set,
            -1,
            "make the pipe non-blocking: {}",
            std::io::Error::last_os_error()
        );
        owned
    }

    /// The scenario process's pid, which is also its group's id.
    fn pid(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.child.id()).expect("a pid fits its type")
    }

    /// One turn of the stderr drain ([`drain_turn`]), the text kept and a
    /// failed read noted: `true` once the pipe has answered EOF or failed.
    /// Never retries: the caller's loop, and its deadline, decide whether
    /// another turn is made.
    fn drain(&mut self) -> bool {
        if self.eof {
            return true;
        }
        match drain_turn(&mut self.stderr, &mut self.text) {
            DrainTurn::Eof => self.eof = true,
            DrainTurn::Failed(error) => {
                self.note(&format!("the scenario's stderr could not be read: {error}"));
                self.eof = true;
            }
            DrainTurn::Drained | DrainTurn::Interrupted | DrainTurn::Budget => {}
        }
        self.eof
    }

    /// Drain until the pipe answers EOF or `bound` runs out: whether it did.
    fn drain_until_eof(&mut self, bound: Duration) -> bool {
        let deadline = Instant::now() + bound;
        loop {
            if self.drain() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            rest_within(
                Duration::from_millis(10),
                deadline.saturating_duration_since(Instant::now()),
            );
        }
    }

    /// [`Self::drain_until_eof`], noting a pipe still open at the end of the
    /// bound: every process of the group is dead by then, so a copy still
    /// open is held outside it, which nothing here owns.
    fn drain_until_eof_or_note(&mut self, bound: Duration) {
        if !self.drain_until_eof(bound) {
            self.note(&format!(
                "the scenario's stderr did not answer EOF within {bound:?} of the group's kill: a \
                 process outside the group holds a copy"
            ));
        }
    }

    /// Whether the scenario process has ended, asked without collecting it
    /// (`waitid` with `WNOWAIT`), so that the answer leaves its pid, and its
    /// group's id, reserved for the kill that may follow.
    fn has_ended(&self) -> bool {
        // SAFETY: `zeroed` is a valid `siginfo_t`, and a zero `si_pid` after
        // the call is `WNOHANG`'s "nothing yet". `waitid` writes one
        // `siginfo_t` through the pointer, which lives for the call, and
        // takes the id and the flags by value; the pid is this value's own
        // child, uncollected.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let asked = unsafe {
            libc::waitid(
                libc::P_PID,
                libc::id_t::try_from(self.child.id()).expect("a pid fits an id"),
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        assert_eq!(
            asked,
            0,
            "waitid(P_PID, {}, WEXITED | WNOHANG | WNOWAIT): {}",
            self.child.id(),
            std::io::Error::last_os_error()
        );
        // SAFETY: `si_pid` reads the union field a child report fills, and
        // the zeroing above makes it readable when nothing was reported.
        unsafe { info.si_pid() != 0 }
    }

    /// `SIGKILL` to the group, before any collection: `true` when the group
    /// is now dead or was already empty (`ESRCH`); a refusal by the OS is
    /// noted and answered `false`, and nothing here reads it as a kill.
    fn kill_group(&mut self) -> bool {
        match crate::workspace_manager::fixture::kill_process_group(&mut self.child) {
            Ok(()) => {
                self.note("the scenario's process group was killed");
                true
            }
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => {
                self.note("the scenario's process group was already empty");
                true
            }
            Err(error) => {
                self.note(&format!(
                    "the scenario's process group could not be killed: {error}"
                ));
                false
            }
        }
    }

    /// Collect the scenario process within `bound`, `try_wait` every 5 ms:
    /// its status, or `None` for a process still there at the end of the
    /// bound or one that could not be polled, either noted with the pid.
    /// Never `Child::wait`, which would hold the owner for as long as the
    /// process lives, a kill the OS refused included (`PR320-R3-MAIN-002`).
    fn collect_within(&mut self, bound: Duration) -> Option<std::process::ExitStatus> {
        if let Some(status) = self.collected {
            return Some(status);
        }
        let deadline = Instant::now() + bound;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    self.collected = Some(status);
                    return Some(status);
                }
                Ok(None) => {}
                Err(error) => {
                    self.note(&format!(
                        "the scenario process {} could not be polled: {error}",
                        self.pid()
                    ));
                    return None;
                }
            }
            if Instant::now() >= deadline {
                self.note(&format!(
                    "the scenario process {} was not collected within {bound:?}",
                    self.pid()
                ));
                return None;
            }
            rest_within(
                Duration::from_millis(5),
                deadline.saturating_duration_since(Instant::now()),
            );
        }
    }

    /// End the scenario's group and account for it, the process having ended
    /// (`ended`) or run past its bound: the group is killed while the
    /// leader's id is still its own, the leader is collected, the group is
    /// observed until no member of it is left ([`group_ended`]) and the
    /// stderr is drained to EOF, each within [`SCENARIO_GROUP_BOUND`], and
    /// whatever a step could not do is noted. The status is the scenario's
    /// own, for a process that ended; a process killed at its bound has
    /// none, whatever its collection read. A kill the OS refused leaves a
    /// leader that has not ended uncollected and the pipe undrained, and
    /// says so, rather than waiting on either: the status is then `None` and
    /// the notes name the refusal and the pid. The pipe's EOF is never what
    /// says the group is empty: it says every copy of the pipe is closed,
    /// which a member that redirected or closed its stderr leaves true while
    /// it lives (`PR320-R3-MAIN-001`).
    fn end(&mut self, ended: bool) -> Option<std::process::ExitStatus> {
        let killed = self.kill_group();
        let status = if killed || ended {
            self.collect_within(SCENARIO_GROUP_BOUND).filter(|_| ended)
        } else {
            self.note(&format!(
                "the scenario process {} is left uncollected: alive, in a group that could not \
                 be killed",
                self.pid()
            ));
            None
        };
        if killed {
            self.await_group_end_or_note(SCENARIO_GROUP_BOUND);
            self.drain_until_eof_or_note(SCENARIO_GROUP_BOUND);
        } else {
            self.drain();
            if !self.eof {
                self.note("the scenario's stderr is left open: its holders could not be killed");
            }
        }
        status
    }

    /// Observe the scenario's group, killed a moment ago, every 10 ms until
    /// no member of it is left or `bound` runs out, and note which: whether
    /// it was found empty. A group that could not be observed is noted as
    /// not accounted for, never as empty. [`Self::await_group_end_or_note_by`]
    /// with the wall clock.
    fn await_group_end_or_note(&mut self, bound: Duration) -> bool {
        self.await_group_end_or_note_by(bound, &mut || Instant::now())
    }

    /// [`Self::await_group_end_or_note`] with `now` as the clock: one
    /// absolute deadline, `bound` from the first reading, that every pass
    /// over the group answers to as well as this loop ([`group_seen_by`]).
    /// Only a pass that completed before the deadline can say the group is
    /// empty: a pass whose steps all succeed but together outlast it answers
    /// that it was not finished, which is noted as the group not accounted
    /// for and never read as empty, and the loop ends there -- the deadline
    /// having passed, there is no second pass to make. A pass cut short after
    /// one that found a member running notes that member as still running at
    /// the last pass that finished, not only the unfinished pass: the rest
    /// before it, capped at the deadline, may leave it no step to take
    /// (`a_scenario_owners_group_observation_that_found_a_member_running_says_so_when_a_later_pass_meets_its_deadline`).
    /// Before
    /// `PR320-R6-MAIN-001` the pass took no deadline and an empty answer
    /// returned before the loop looked at its own, so a pass of successful
    /// steps held the owner 646 ms against a 100 ms bound and its drop 3.2 s
    /// against 2 s. The clock is a parameter so that the permanent regression
    /// drives it over the real `/proc`
    /// (`a_scenario_owners_group_observation_whose_steps_all_succeed_but_outlast_its_deadline_is_not_read_as_empty`).
    fn await_group_end_or_note_by(
        &mut self,
        bound: Duration,
        now: &mut dyn FnMut() -> Instant,
    ) -> bool {
        let started = now();
        let deadline = started + bound;
        let mut found_running = false;
        loop {
            match group_seen_by(self.pid(), deadline, now) {
                Ok(GroupSeen::Ended) => {
                    self.note(&format!(
                        "the scenario's group was empty {:?} after the kill",
                        now().saturating_duration_since(started)
                    ));
                    return true;
                }
                Ok(GroupSeen::MemberRunning) => found_running = true,
                Ok(GroupSeen::Unfinished { listed }) => {
                    let seen = if found_running {
                        "a member of it was still running at the last pass that finished, and the \
                         next met the deadline"
                    } else {
                        "the observation met its deadline"
                    };
                    self.note(&format!(
                        "the scenario's group was not observed to its end within {bound:?}: \
                         {seen} after {listed} entries; its members are not accounted for"
                    ));
                    return false;
                }
                Err(error) => {
                    self.note(&format!(
                        "the scenario's group could not be observed: {error}; its members are \
                         not accounted for"
                    ));
                    return false;
                }
            }
            let reading = now();
            if reading >= deadline {
                self.note(&format!(
                    "a member of the scenario's group was still running {bound:?} after the kill"
                ));
                return false;
            }
            rest_within(
                Duration::from_millis(10),
                deadline.saturating_duration_since(reading),
            );
        }
    }

    fn note(&mut self, note: &str) {
        self.notes.push_str("\n[");
        self.notes.push_str(note);
        self.notes.push(']');
    }

    /// The stderr read so far and the notes, as text.
    fn text(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.text).into_owned();
        text.push_str(&self.notes);
        text
    }
}

#[cfg(unix)]
impl Drop for ScenarioChild {
    fn drop(&mut self) {
        // Best effort by nature, as `ParkedFork`'s drop is: a caller that is
        // unwinding has nothing to answer to, and a panic here would abort
        // it. A process already collected has had its group killed, or the
        // kill refused and noted, before the collection (`end`); one not yet
        // collected is killed with its group, before the collection,
        // collected within the bound and its group observed until no member
        // is left -- or, after a kill the OS refused, polled once and left.
        // Whichever of those steps could not be done is said on stderr, the
        // one channel a drop has, each state as it is: a refused kill is a
        // refusal whether or not the leader could be collected, and a
        // collected leader is not the group ended (`PR320-R4-MAIN-003`,
        // `PR320-R4-REG-003`). Said through `say_on_stderr`, not a print
        // macro: the macro retries an interrupted write forever and panics on
        // a failed one, and a panic here while the caller unwinds is an abort
        // (`PR320-R5-MAIN-001`, `PR320-R5-REG-001`, `PR320-R5-REG-002`).
        if self.collected.is_some() {
            return;
        }
        let killed = self.kill_group();
        let bound = if killed {
            SCENARIO_GROUP_BOUND
        } else {
            Duration::ZERO
        };
        let status = self.collect_within(bound);
        let group_ended = killed && self.await_group_end_or_note(SCENARIO_GROUP_BOUND);
        if killed && status.is_some() && group_ended {
            return;
        }
        say_on_stderr(&format!(
            "[the scenario process {} was dropped by its owner with its cleanup incomplete: the \
             group {}; the process {}; the group {}:{}]\n",
            self.pid(),
            if killed {
                "was killed"
            } else {
                "could not be killed"
            },
            match status {
                Some(status) => format!("was collected ({status})"),
                None => String::from("is left uncollected"),
            },
            if !killed {
                "is not accounted for"
            } else if group_ended {
                "was empty"
            } else {
                "was not observed empty within the bound"
            },
            self.notes
        ));
    }
}

/// One pass over the group `pgid`, its leader collected already, answering
/// to the absolute `deadline` as `now` reads it. On Linux, [`group_seen_in`]
/// over the real `/proc` listing and each listed process's `stat`
/// ([`proc_stat_of`]): no process whose group is `pgid` in a state other
/// than dead-and-uncollected (`Z`), which is ended for every purpose here,
/// since a zombie holds no descriptor and runs nothing, and a subreaper up
/// the tree may keep the group's zombies until it collects them. Every step
/// of the pass is one attempt, never retried: the listing's `opendir` and
/// each `readdir`, each `stat`'s open ([`open_once`] -- `File::open` makes an
/// interrupted open again inside itself, forever when every open is
/// interrupted, `PR320-R5-MAIN-002`) and its one `read`; and the steps
/// together answer to the caller's deadline, not only the pass between two
/// of its turns (`PR320-R6-MAIN-001`).
///
/// # Errors
///
/// The listing could not be made, or a `/proc` entry could not be listed,
/// opened or read for a reason other than its process having gone, an
/// interruption included: the observation failed, and the caller says so
/// rather than reading the group as empty.
#[cfg(target_os = "linux")]
fn group_seen_by(
    pgid: libc::pid_t,
    deadline: Instant,
    now: &mut dyn FnMut() -> Instant,
) -> std::io::Result<GroupSeen> {
    let listing = fs::read_dir("/proc")?;
    group_seen_in(
        pgid,
        &mut listing.map(|entry| entry.map(|entry| entry.file_name())),
        &mut proc_stat_of,
        deadline,
        now,
    )
}

/// Open `path` read-only, once: one `open(2)`, whatever it answers, and the
/// descriptor owned by the `File` it returns. `File::open` makes an
/// interrupted open again inside itself, so an observation whose opens a
/// policy or a signal keeps interrupting never came back to the bound its
/// caller keeps (`PR320-R5-MAIN-002`); this answers the interruption.
///
/// # Errors
///
/// What the open answered, an interruption included, as it was; a path
/// holding a NUL byte is `InvalidInput`, and no open is made.
#[cfg(target_os = "linux")]
fn open_once(path: &Path) -> std::io::Result<File> {
    use std::os::fd::FromRawFd as _;
    use std::os::unix::ffi::OsStrExt as _;

    let name = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
    // SAFETY: `open` reads the NUL-terminated name, which lives for the call,
    // and takes the flags by value; it creates nothing without `O_CREAT`.
    let descriptor = unsafe { libc::open(name.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if descriptor < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `descriptor` was opened just now by this call and is owned by
    // nothing else; the `File` takes it and closes it once, on its drop.
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

/// [`group_seen_by`] on the Unixes without `/proc`: `kill` with signal 0 to
/// the group, which delivers nothing and answers `ESRCH` once no process of
/// the group exists; a group the caller may not signal (`EPERM`) exists.
/// Orphans there go to `launchd`, which collects them, so a killed member
/// does not linger as a zombie of the group. The pass is that one call, and
/// its answer, returned after `deadline`, is not accepted either.
///
/// # Errors
///
/// Any other answer than `0`, `ESRCH` or `EPERM`.
#[cfg(all(unix, not(target_os = "linux")))]
fn group_seen_by(
    pgid: libc::pid_t,
    deadline: Instant,
    now: &mut dyn FnMut() -> Instant,
) -> std::io::Result<GroupSeen> {
    // SAFETY: signal 0 delivers nothing; the call only asks whether a
    // process of the group exists, and hands over no memory.
    let answered = unsafe { libc::kill(-pgid, 0) };
    let error = std::io::Error::last_os_error();
    if now() >= deadline {
        return Ok(GroupSeen::Unfinished { listed: 0 });
    }
    if answered == 0 {
        return Ok(GroupSeen::MemberRunning);
    }
    match error.raw_os_error() {
        Some(libc::ESRCH) => Ok(GroupSeen::Ended),
        Some(libc::EPERM) => Ok(GroupSeen::MemberRunning),
        _ => Err(error),
    }
}

/// The same deadline on a real socket with the constructor's own tick: a
/// peer writing one report byte every sixty milliseconds against a two
/// hundred millisecond deadline is timed out with the bytes that had
/// arrived, never accepted at the 540 ms the nine take; the peer is joined
/// before any assertion. How late the timeout is found is the box's, not the
/// read's, and is bounded here only by twenty times the deadline.
#[cfg(unix)]
#[test]
fn a_report_arriving_slower_than_its_deadline_on_a_real_socket_is_timed_out_with_what_arrived() {
    use crate::workspace_manager::fixture::{READY_TICK, REPORT_LEN, read_report_within};

    let (mut reader, mut writer) =
        std::os::unix::net::UnixStream::pair().expect("a socket pair for the report");
    reader
        .set_read_timeout(Some(READY_TICK))
        .expect("the constructor's tick, set while both ends are open");
    let sending = std::thread::spawn(move || {
        for byte in 1..=REPORT_LEN {
            std::thread::sleep(Duration::from_millis(60));
            if writer.write_all(&[byte as u8]).is_err() {
                break;
            }
        }
    });
    let bound = Duration::from_millis(200);
    let started = Instant::now();
    let answer = read_report_within(&mut reader, started + bound);
    let took = started.elapsed();
    drop(reader);
    sending
        .join()
        .expect("the sending thread ends once its peer is gone");
    let error =
        answer.expect_err("nine bytes sixty milliseconds apart do not arrive within two hundred");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "{error}");
    assert!(
        took >= bound && took < bound * 20,
        "the deadline was kept, once: {took:?} against {bound:?}"
    );
    let arrived: usize = error
        .to_string()
        .split(" of 9 bytes read")
        .next()
        .and_then(|head| head.rsplit(' ').next())
        .and_then(|count| count.parse().ok())
        .expect("the error says how many bytes arrived");
    assert!(
        arrived < REPORT_LEN,
        "fewer than the nine had arrived: {arrived}, {error}"
    );
}

/// A warden's word that a read begun within the deadline completes only
/// after it is refused, on a real socket with the warden's own 100 ms read
/// tick: the word is written twenty milliseconds after a twenty millisecond
/// deadline, and the read waiting for it returns with it late
/// (`PR320-R7-MAIN-001`, `PR320-R7-REG-001`). Before, the reader accepted
/// the word the read had completed and looked at the deadline only before
/// the next read, and this took the late word for the warden armed. A
/// reader held off the processor past the deadline before its first read
/// is refused for silence instead, which is a refusal all the same. The
/// writer is joined before any assertion.
#[cfg(unix)]
#[test]
fn a_warden_word_completed_after_the_deadline_on_a_real_socket_is_refused() {
    use std::io::Write as _;

    let (mut words, mut said) =
        std::os::unix::net::UnixStream::pair().expect("a socket pair for the warden's word");
    words
        .set_read_timeout(Some(Duration::from_millis(100)))
        .expect("the warden's read tick, set while both ends are open");
    let started = Instant::now();
    let deadline = started + Duration::from_millis(20);
    let saying = std::thread::spawn(move || {
        let late = deadline + Duration::from_millis(20);
        while Instant::now() < late {
            std::thread::sleep(late.saturating_duration_since(Instant::now()));
        }
        said.write_all(b"warden armed 123\n")
    });
    let answer = read_the_wardens_word_within(&mut words, deadline);
    let took = started.elapsed();
    saying
        .join()
        .expect("the saying thread ends")
        .expect("the word was written");
    let refusal = match answer {
        Ok(word) => panic!(
            "a word complete only after the deadline is refused, not taken for the warden \
             armed: {word:?} after {took:?} against 20ms"
        ),
        Err(refusal) => refusal,
    };
    assert!(
        refusal == "the warden's word was complete only after its deadline: warden armed 123"
            || refusal.starts_with("the warden said nothing within"),
        "refused as late, or for silence when the reader came to its first read only after \
         the deadline: {refusal}"
    );
}

/// The same word written before the wait, behind the lines libtest writes
/// first, is accepted within its deadline: the refusal above is the word's
/// lateness, not the reader's.
#[cfg(unix)]
#[test]
fn a_warden_word_completed_within_the_deadline_on_a_real_socket_is_accepted() {
    use std::io::Write as _;

    let (mut words, mut said) =
        std::os::unix::net::UnixStream::pair().expect("a socket pair for the warden's word");
    words
        .set_read_timeout(Some(Duration::from_millis(100)))
        .expect("the warden's read tick, set while both ends are open");
    said.write_all(b"running 1 test\nwarden armed 123\n")
        .expect("the word is written");
    let word = read_the_wardens_word_within(&mut words, Instant::now() + Duration::from_secs(5))
        .expect("a word complete within the deadline is accepted");
    assert_eq!(word, "warden armed 123");
}

/// A lookup that fails on a listed descriptor fails the identity scan with
/// the number and the error, in place of a scan that reads absence through
/// it: a failed metadata read is neither an absent descriptor nor a present
/// one (`PR320-R3-MAIN-006`, `PR320-R3-REG-001`). The lookup's own answer
/// for a number not open, `Ok(None)`, is what the scan skips.
#[cfg(unix)]
#[test]
fn a_lookup_that_fails_on_a_listed_descriptor_fails_the_identity_scan_instead_of_reading_absence() {
    use std::os::fd::AsRawFd as _;

    let tree = scratch("descriptor-scan-lookup-fails");
    let root = tree.path();
    let target = root.join("target");
    let held = File::create(&target).expect("the target, held open by this thread");
    let number = held.as_raw_fd();
    assert_eq!(
        descriptors_open_on(&target),
        vec![number],
        "the real lookup reports the held descriptor"
    );
    let failing = |listed: libc::c_int| {
        if listed == number {
            Err(std::io::Error::from_raw_os_error(libc::EIO))
        } else {
            identity_of_the_descriptor(listed)
        }
    };
    let payload =
        std::panic::catch_unwind(|| descriptors_open_on_with(&target, &mut |_| {}, &failing))
            .expect_err("a lookup that failed fails the scan rather than answering through it");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .expect("the panic carries a message");
    assert!(
        message.contains(&format!(
            "the identity of descriptor {number} could not be read"
        )) && message.contains("os error 5"),
        "the scan names the descriptor and the error: {message}"
    );
    let absent = |listed: libc::c_int| {
        if listed == number {
            Ok(None)
        } else {
            identity_of_the_descriptor(listed)
        }
    };
    assert!(
        descriptors_open_on_with(&target, &mut |_| {}, &absent).is_empty(),
        "a number the lookup answers as not open is skipped, which is the closed-in-window case"
    );
    drop(held);
}

/// The reading of a failed identity call is driven at the call itself, not
/// above it: through `identity_answered_by`, the real `fstat` on the held
/// number answers the target's identity, the real `fstat` on a number that
/// is never open (-1) answers absence, `EBADF`, and a call that fails with
/// any other errno -- a `waitpid` on this process's own pid, of which no
/// process is the child, so `ECHILD`, an errno the kernel set -- answers the
/// error and never absence. The shape the fourth reviews restored as a
/// mutation, every failed call answered as absence, fails here, where the
/// scan's own test above, driving the scan's three readings through an
/// injected lookup, could not see it (`PR320-R4-MAIN-004`,
/// `PR320-R4-REG-004`). No policy on `fstat` is needed and none is named:
/// the errno is real, and the reading is the one the real call's answer
/// goes through.
#[cfg(unix)]
#[test]
fn a_failed_identity_call_is_read_at_the_call_ebadf_as_absence_and_any_other_errno_as_the_error() {
    use std::os::fd::AsRawFd as _;

    let tree = scratch("descriptor-identity-call-fails");
    let root = tree.path();
    let target = root.join("target");
    let held = File::create(&target).expect("the target, held open by this thread");
    let number = held.as_raw_fd();
    let expected = identity_at(&target).expect("the target's identity");
    let real = |number: libc::c_int, identity: *mut libc::stat| {
        // SAFETY: `fstat` takes the number by value and writes one `stat`
        // through the pointer, which the seam keeps alive for the call.
        unsafe { libc::fstat(number, identity) }
    };
    // SAFETY: the call is `fstat` itself, which keeps the seam's contract.
    let identity = unsafe { identity_answered_by(number, real) }
        .expect("the real fstat on a held number answers")
        .expect("with an identity");
    assert!(
        identity.st_dev == expected.st_dev && identity.st_ino == expected.st_ino,
        "the identity is the target's"
    );
    // SAFETY: as above; -1 is open in no process, so the call answers EBADF.
    assert!(
        unsafe { identity_answered_by(-1, real) }
            .expect("a number that is not open is answered")
            .is_none(),
        "and the answer is absence"
    );
    let own = libc::pid_t::try_from(std::process::id()).expect("a pid fits its type");
    let mut calls = 0_u32;
    // SAFETY: the call writes nothing through the pointer and answers -1:
    // `waitpid` writes one int through `status`, which lives for the call,
    // and this process is no child of itself, so it answers -1 with ECHILD.
    // The closure is inside this block, so the call is made under it.
    let error = unsafe {
        identity_answered_by(number, |_, _| {
            calls += 1;
            let mut status = 0;
            libc::waitpid(own, &mut status, libc::WNOHANG)
        })
    }
    .expect_err("a call that failed otherwise than by EBADF is the error, never absence");
    assert_eq!(calls, 1, "the call was made once");
    assert_eq!(
        error.raw_os_error(),
        Some(libc::ECHILD),
        "the error is the call's own: {error}"
    );
    drop(held);
}

/// The child half of the isolation witnesses that change state the whole
/// process shares -- its soft descriptor limit, and a policy on `close`
/// itself -- which no test may do in the suite's shared process, and of the
/// scenario wrapper's own witnesses, which leave a process behind or never
/// end. Re-invoked as a subprocess with the scenario named in
/// `UPSTROKE_TEST_PARKED_FORK_SCENARIO`; a witness exits 0 when its
/// assertions hold, and its stderr carries the reason when they do not.
#[cfg(unix)]
#[test]
#[ignore = "spawned as a subprocess by the parked-fork isolation witnesses"]
fn parked_fork_isolation_kill_child() {
    let scenario =
        std::env::var("UPSTROKE_TEST_PARKED_FORK_SCENARIO").expect("the parent names the scenario");
    if scenario == WARDEN {
        end_the_group_when_the_lifeline_is_cut();
    }
    let _warden = arm_this_groups_warden();
    match scenario.as_str() {
        "exit-23-leaving-a-silent-member-in-the-group" => {
            exit_leaving_a_silent_member_in_the_group();
        }
        #[cfg(target_os = "linux")]
        "drop-a-parked-fork-whose-kill-is-refused" => drop_a_parked_fork_whose_kill_is_refused(),
        #[cfg(target_os = "linux")]
        "drop-a-scenario-owner-whose-group-kill-is-refused-after-its-leader-exited" => {
            drop_a_scenario_owner_whose_group_kill_is_refused_after_its_leader_exited();
        }
        #[cfg(target_os = "linux")]
        "a-close-denied-with-ebadf" => {
            a_close_the_policy_refuses_fails_the_setup_after_the_child_is_reaped(libc::EBADF);
        }
        "a-descriptor-above-a-lowered-soft-limit" => {
            a_descriptor_above_a_lowered_soft_limit_is_closed();
        }
        #[cfg(target_os = "linux")]
        "a-close-that-fails" => {
            a_close_the_policy_refuses_fails_the_setup_after_the_child_is_reaped(libc::EIO);
        }
        #[cfg(target_os = "linux")]
        "a-close-denied-with-eintr" => {
            a_close_the_policy_refuses_fails_the_setup_after_the_child_is_reaped(libc::EINTR);
        }
        "park-a-stopped-fork-and-never-end" => park_a_stopped_fork_and_never_end(),
        "exit-23-leaving-a-child-holding-stderr" => exit_leaving_a_child_holding_stderr(),
        "hold-stderr-and-never-end" => loop {
            std::thread::sleep(Duration::from_secs(1));
        },
        "exit-0-after-200ms" => {
            std::thread::sleep(Duration::from_millis(200));
            std::process::exit(0)
        }
        #[cfg(target_os = "linux")]
        "release-a-parked-fork-whose-every-observation-is-interrupted" => {
            release_a_parked_fork_whose_every_observation_is_interrupted();
        }
        #[cfg(target_os = "linux")]
        "drop-a-stopped-parked-fork-whose-every-observation-is-interrupted" => {
            drop_a_stopped_parked_fork_whose_every_observation_is_interrupted();
        }
        #[cfg(target_os = "linux")]
        "observe-a-parked-fork-whose-every-observation-is-interrupted" => {
            observe_a_parked_fork_whose_every_observation_is_interrupted();
        }
        #[cfg(target_os = "linux")]
        "fail-at-the-bound-holding-a-stopped-child-on-a-worker-that-never-answers" => {
            fail_at_the_bound_holding_a_stopped_child_on_a_worker_that_never_answers();
        }
        #[cfg(target_os = "linux")]
        "drop-a-parked-fork-whose-kill-and-stderr-writes-are-refused" => {
            drop_a_parked_fork_whose_kill_and_stderr_writes_are_refused();
        }
        #[cfg(target_os = "linux")]
        "drop-parked-forks-whose-kill-is-refused-and-stderr-answers-eio" => {
            drop_parked_forks_whose_kill_is_refused_and_stderr_answers_eio();
        }
        #[cfg(target_os = "linux")]
        "drop-a-scenario-owner-whose-kill-and-stderr-writes-are-refused" => {
            drop_a_scenario_owner_whose_kill_and_stderr_writes_are_refused();
        }
        #[cfg(target_os = "linux")]
        "drop-a-scenario-owner-whose-kill-is-refused-and-stderr-answers-eio" => {
            drop_a_scenario_owner_whose_kill_is_refused_and_stderr_answers_eio();
        }
        #[cfg(target_os = "linux")]
        "unwind-through-a-scenario-owner-whose-kill-is-refused-and-stderr-answers-eio" => {
            unwind_through_a_scenario_owner_whose_kill_is_refused_and_stderr_answers_eio();
        }
        #[cfg(target_os = "linux")]
        "drop-a-scenario-owner-whose-group-observation-opens-are-interrupted" => {
            drop_a_scenario_owner_whose_group_observation_opens_are_interrupted();
        }
        #[cfg(target_os = "linux")]
        "drop-a-stopped-parked-fork-whose-every-rest-is-refused" => {
            drop_a_stopped_parked_fork_whose_every_rest_is_refused();
        }
        #[cfg(target_os = "linux")]
        "run-a-scenario-wrapper-whose-every-rest-is-refused" => {
            run_a_scenario_wrapper_whose_every_rest_is_refused();
        }
        #[cfg(target_os = "linux")]
        "drop-a-stopped-parked-fork-whose-release-send-is-interrupted" => {
            drop_a_stopped_parked_fork_whose_release_send_is_interrupted();
        }
        #[cfg(target_os = "linux")]
        "release-a-stopped-parked-fork-whose-release-send-is-interrupted" => {
            release_a_stopped_parked_fork_whose_release_send_is_interrupted();
        }
        #[cfg(target_os = "linux")]
        "run-a-wrapper-whose-group-kill-the-os-refuses" => {
            run_a_wrapper_whose_group_kill_the_os_refuses();
        }
        "release-a-stopped-parked-fork-that-never-reads-its-release" => {
            release_a_stopped_parked_fork_that_never_reads_its_release();
        }
        "drop-a-stopped-parked-fork" => drop_a_stopped_parked_fork(),
        #[cfg(target_os = "linux")]
        "a-lease-wait-whose-every-rest-is-refused" => a_lease_wait_whose_every_rest_is_refused(),
        #[cfg(target_os = "linux")]
        "a-readiness-wait-whose-every-rest-is-refused" => {
            a_readiness_wait_whose_every_rest_is_refused();
        }
        #[cfg(target_os = "linux")]
        "a-warden-refuses-to-arm-outside-its-scenarios-own-group" => {
            a_warden_refuses_to_arm_outside_its_scenarios_own_group();
        }
        #[cfg(target_os = "linux")]
        "ask-a-warden-to-arm-in-a-group-its-parent-does-not-lead" => {
            ask_a_warden_to_arm_where_it_must_not("1", "is not led by its parent");
        }
        #[cfg(target_os = "linux")]
        "ask-a-warden-to-arm-in-the-harnesss-group" => {
            // SAFETY: `getpgrp` takes nothing and cannot fail.
            let own = unsafe { libc::getpgrp() };
            ask_a_warden_to_arm_where_it_must_not(&own.to_string(), "is the test harness's");
        }
        other => panic!("no such scenario: {other}"),
    }
}

/// The warden of this scenario's process group, when this process leads
/// its own group and was handed a lifeline ([`Lifeline`]): started before
/// the scenario runs, so that no policy the scenario installs binds it, and
/// armed before this returns, so that whatever the scenario makes is ended
/// with the group when the caller cuts the lifeline or dies. `None` for a
/// process that leads no group of its own -- a member of a group whose leader
/// has the warden -- or that was handed no lifeline.
///
/// # Panics
///
/// When the warden could not be started, refused to arm, or said nothing
/// within [`WARDEN_BOUND`]: a scenario whose group has no warden is not run.
#[cfg(unix)]
fn arm_this_groups_warden() -> Option<std::process::Child> {
    let harness = std::env::var(SCENARIO_HARNESS_GROUP).ok()?;
    // SAFETY: `getpgrp` and `getpid` take nothing and cannot fail.
    if unsafe { libc::getpgrp() } != unsafe { libc::getpid() } {
        return None;
    }
    Some(
        spawn_a_warden(&harness)
            .unwrap_or_else(|refusal| panic!("this scenario's group has no warden: {refusal}")),
    )
}

/// Start a warden in this process's group, its stdin a copy of this
/// process's stdout -- the lifeline's cut end, for a scenario handed one --
/// and `harness` the group it must never arm in, and wait for its word
/// within [`WARDEN_BOUND`] ([`read_the_wardens_word_within`]): the warden,
/// armed, or why not.
///
/// # Errors
///
/// The warden could not be started, refused to arm -- it has then exited,
/// having signalled nothing, and is collected here -- or said nothing within
/// the bound, and is then killed and collected: it is this process's child,
/// uncollected, so its number is still its own.
#[cfg(unix)]
fn spawn_a_warden(harness: &str) -> Result<std::process::Child, String> {
    use std::os::fd::{AsFd as _, OwnedFd};

    let cut = std::io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|error| {
            format!("this process's stdout could not be copied for a warden: {error}")
        })?;
    let (said, mut words) = std::os::unix::net::UnixStream::pair()
        .map_err(|error| format!("a socket pair for the warden's word: {error}"))?;
    words
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(|error| format!("bound each read of the warden's word: {error}"))?;
    let exe = std::env::current_exe().map_err(|error| format!("this test binary: {error}"))?;
    let mut warden = std::process::Command::new(exe)
        .args([
            "--exact",
            "rundir::tests::parked_fork_isolation_kill_child",
            "--ignored",
            "--nocapture",
        ])
        .env("UPSTROKE_TEST_PARKED_FORK_SCENARIO", WARDEN)
        .env(SCENARIO_HARNESS_GROUP, harness)
        .stdin(std::process::Stdio::from(cut))
        .stdout(std::process::Stdio::from(OwnedFd::from(said)))
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("a warden could not be started: {error}"))?;
    let word = read_the_wardens_word_within(&mut words, Instant::now() + WARDEN_BOUND);
    match word {
        Ok(word) if word.starts_with("warden armed ") => Ok(warden),
        Ok(refusal) => {
            let status = try_collect_within(&mut warden, SCENARIO_GROUP_BOUND);
            Err(format!("{refusal} (the warden exited: {status:?})"))
        }
        Err(silence) => {
            let killed = warden.kill();
            let status = try_collect_within(&mut warden, SCENARIO_GROUP_BOUND);
            Err(format!(
                "{silence} (the warden was killed: {killed:?}; collected: {status:?})"
            ))
        }
    }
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
fn read_the_wardens_word_within(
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
        if Instant::now() >= deadline {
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

/// Whether a warden may arm, and the group it would end: only its parent's
/// own group -- the group its parent leads, which is the scenario's, a
/// scenario leading a group of its own -- and never the group of the test
/// harness named in its environment. `Err` with why not.
#[cfg(unix)]
fn the_warden_may_arm() -> Result<libc::pid_t, String> {
    let harness = std::env::var(SCENARIO_HARNESS_GROUP)
        .map_err(|_| String::from("no harness group was named"))?
        .parse::<libc::pid_t>()
        .map_err(|error| format!("the harness group named is not a group: {error}"))?;
    // SAFETY: `getpgrp` and `getppid` take nothing and cannot fail.
    let (group, parent) = unsafe { (libc::getpgrp(), libc::getppid()) };
    if group != parent {
        return Err(format!(
            "its group {group} is not led by its parent {parent}, so it is no scenario's own"
        ));
    }
    if group == harness {
        return Err(format!("its group {group} is the test harness's"));
    }
    Ok(group)
}

/// A scenario group's warden ([`arm_this_groups_warden`]), in a process of
/// its own: it arms only in its parent's own group and never the harness's
/// ([`the_warden_may_arm`]), says which on stdout, and, refused, exits
/// having signalled nothing. Armed, it blocks on its stdin -- the lifeline's
/// cut end, a copy of the scenario's stdout -- until that answers EOF or
/// anything but data, and then ends its own process group with `SIGKILL`,
/// itself with it: `kill(0, ...)`, the group its arming verified, which the
/// kernel keeps for as long as this process is a member of it, so the signal
/// reaches the scenario's processes and nothing that was handed their
/// numbers after them. A read that fails ends the group too: a lifeline that
/// cannot be read no longer tells the warden anything.
#[cfg(unix)]
fn end_the_group_when_the_lifeline_is_cut() -> ! {
    use std::io::Write as _;

    let verdict = the_warden_may_arm();
    let word = match &verdict {
        Ok(group) => format!("warden armed {group}\n"),
        Err(refusal) => format!("warden refused: {refusal}\n"),
    };
    let mut stdout = std::io::stdout();
    let said = stdout
        .write_all(word.as_bytes())
        .and_then(|()| stdout.flush());
    if verdict.is_err() || said.is_err() {
        std::process::exit(3);
    }
    let mut stdin = std::io::stdin();
    let mut buffer = [0_u8; 64];
    while matches!(stdin.read(&mut buffer), Ok(read) if read > 0) {}
    // SAFETY: `kill` takes a pid and a signal by value; 0 names this
    // process's own group, which its arming verified is its parent's and not
    // the harness's, and which it has not left.
    unsafe { libc::kill(0, libc::SIGKILL) };
    std::process::exit(4)
}

/// A scenario that never ends, in a process of its own, with two processes
/// of its own behind it: a fork parked and then stopped, so that it can read
/// neither its release nor an EOF, and a child that runs on holding the
/// scenario's stderr ([`spawn_a_child_holding_stderr`]); each pid written to
/// stderr for the parent to read. The scenario then waits to be killed. Both
/// kinds, because the kernel ends a stopped member of a process group its
/// leader's death orphans (`SIGHUP`, then `SIGCONT`), so the stopped fork
/// alone would not tell a kill of the group from a kill of the scenario
/// process; the running child is ended by nothing but a kill that reaches
/// the group.
#[cfg(unix)]
fn park_a_stopped_fork_and_never_end() -> ! {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let parked = ParkedFork::holding(anchor.as_raw_fd());
    stop_parked_child(parked.pid());
    eprintln!("descendant={}", parked.pid());
    let mut child = spawn_a_child_holding_stderr();
    eprintln!("descendant={}", child.id());
    loop {
        std::thread::sleep(Duration::from_secs(1));
        child
            .try_wait()
            .expect("poll the child holding stderr, which lives until the group is killed");
    }
}

/// This test binary on the `hold-stderr-and-never-end` scenario, its stderr
/// inherited from the scenario process, in that process's group: a process
/// that holds the scenario's stderr for as long as it lives, and lives until
/// it is killed. Its stdin is inherited too -- the scenario's lifeline, when
/// it was handed one ([`Lifeline`]) -- so the caller's reading of whether
/// every process of the scenario has exited counts it.
#[cfg(unix)]
fn spawn_a_child_holding_stderr() -> std::process::Child {
    let exe = std::env::current_exe().expect("test binary");
    std::process::Command::new(exe)
        .args([
            "--exact",
            "rundir::tests::parked_fork_isolation_kill_child",
            "--ignored",
            "--nocapture",
        ])
        .env(
            "UPSTROKE_TEST_PARKED_FORK_SCENARIO",
            "hold-stderr-and-never-end",
        )
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("spawn the child that holds stderr")
}

/// A scenario whose process exits abnormally -- 23, its own cleanup never
/// run -- leaving behind a member of its group that holds nothing of the
/// scenario's: the same child as [`spawn_a_child_holding_stderr`] with its
/// stderr sent to `/dev/null`, so that the scenario's pipe answers EOF the
/// moment the scenario exits while the member runs on. The pid is written
/// to stderr for the parent to read. The shape under test is a group whose
/// emptiness the pipe cannot speak for. The member keeps the scenario's
/// stdin, its lifeline when it was handed one: the lifeline is the caller's,
/// not the scenario's, and it is how the caller reads the member's end.
#[cfg(unix)]
fn exit_leaving_a_silent_member_in_the_group() -> ! {
    let exe = std::env::current_exe().expect("test binary");
    let child = std::process::Command::new(exe)
        .args([
            "--exact",
            "rundir::tests::parked_fork_isolation_kill_child",
            "--ignored",
            "--nocapture",
        ])
        .env(
            "UPSTROKE_TEST_PARKED_FORK_SCENARIO",
            "hold-stderr-and-never-end",
        )
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn the silent member of the group");
    eprintln!("descendant={}", child.id());
    std::process::exit(23)
}

/// A scenario, in a process of its own, that drops a parked fork whose kill
/// the OS refuses: the fork is made and acknowledged, its child stopped so
/// that no release can end it, a policy answering `EPERM` to `kill` is
/// installed on this thread, and the owner is dropped with a reap bound of
/// 100 ms. The drop's own line on stderr is what the parent reads; after it
/// this writes the child's state from `/proc`, and the parent's kill of the
/// group ends the child. The pid is written first, `descendant=`, for the
/// parent to end whatever this could not.
#[cfg(target_os = "linux")]
fn drop_a_parked_fork_whose_kill_is_refused() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(Duration::from_millis(100));
    let pid = parked.pid();
    stop_parked_child(pid);
    eprintln!("descendant={pid}");
    refuse_syscall_on_this_thread(libc::SYS_kill, libc::EPERM);
    let started = Instant::now();
    drop(parked);
    eprintln!(
        "dropped after {:?}; left={}",
        started.elapsed(),
        state_by_proc(pid)
    );
}

/// A scenario, in a process of its own, that drops a scenario owner whose
/// group kill the OS refuses after its leader exited: the owner spawns the
/// silent-member scenario, waits for its leader's natural exit -- peeked,
/// not collected -- writes the owner's text so far, which carries the
/// member's pid as `descendant=`, and the leader's pid as `leader=`,
/// installs a policy answering `EPERM` to `kill` on this thread, and drops
/// the owner: the leader is collectible and the group is not killable. The
/// drop's own line is what the parent reads; after it this writes the
/// member's state from `/proc`. The member is in the leader's group, not
/// this process's, and holds the lifeline the owner passed on: the parent
/// ends it by cutting that lifeline, which the leader's group's own warden
/// reads, never by its pid.
#[cfg(target_os = "linux")]
fn drop_a_scenario_owner_whose_group_kill_is_refused_after_its_leader_exited() {
    let mut owned = ScenarioChild::spawn(
        "exit-23-leaving-a-silent-member-in-the-group",
        ScenarioLifeline::PassedOn,
    );
    let leader = owned.pid();
    let deadline = Instant::now() + SCENARIO_BOUND;
    while !owned.has_ended() {
        assert!(
            Instant::now() < deadline,
            "the silent-member scenario exits by itself"
        );
        owned.drain();
        rest_within(
            Duration::from_millis(10),
            deadline.saturating_duration_since(Instant::now()),
        );
    }
    owned.drain();
    let text = owned.text();
    let member = descendants_named_in(&text, 1)
        .first()
        .copied()
        .expect("the leader named its member");
    eprintln!("{}", text.trim_end());
    eprintln!("leader={leader}");
    refuse_syscall_on_this_thread(libc::SYS_kill, libc::EPERM);
    let started = Instant::now();
    drop(owned);
    eprintln!(
        "dropped after {:?}; left={}",
        started.elapsed(),
        state_by_proc(member)
    );
}

/// The body of
/// `parked_fork_faults::a_release_whose_every_observation_is_interrupted_ends_at_its_bounds_and_says_the_child_is_uncollected`,
/// in a process of its own
/// (`release-a-parked-fork-whose-every-observation-is-interrupted`): its
/// assertions are that test's, and a failed one fails this process, which the
/// test reads.
#[cfg(target_os = "linux")]
fn release_a_parked_fork_whose_every_observation_is_interrupted() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(100);
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (answered, releasing) = on_a_thread_within(BOUND * 60, move || {
        let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
        let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
        pid_sender
            .send(parked.pid())
            .expect("the test waits for the pid");
        refuse_syscall_on_this_thread(libc::SYS_wait4, libc::EINTR);
        let started = Instant::now();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parked.release()));
        (
            unwound.map_err(|payload| {
                payload
                    .downcast_ref::<String>()
                    .cloned()
                    .unwrap_or_default()
            }),
            started.elapsed(),
        )
    });
    let pid = pid_receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the fork was made and said which pid");
    // The answer is checked before the join: a thread spinning under a policy
    // that is its own for good cannot be unblocked, so a bound that ran out is
    // this scenario's failure, and the thread is left to end with this
    // process. The child does not end with it by itself -- a stopped child
    // cannot read the EOF its parent's death gives it -- and it is the
    // wrapper's kill of this process's group, made once this process has
    // exited and before its collection, that ends it (`PR320-R5-MAIN-004`,
    // `PR320-R5-REG-004`).
    let (released, took) = answered.expect(
        "the release returned within sixty times its reap bound; a release that makes an \
         interrupted observation again inside itself is the defect this test holds",
    );
    releasing.join().expect("the releasing thread ends");
    let message =
        released.expect_err("a release that could not observe its child is a panic, not a status");
    assert!(
        message.contains(&format!(
            "release the parked child {pid}: the parked child {pid} was sent SIGKILL at the end \
             of {BOUND:?} and not collected within another {BOUND:?}; unobserved, the last \
             observation answering: "
        )) && message.contains("(os error 4)"),
        "the panic names the pid, the signal sent, the second bound and the interruption: \
         {message}"
    );
    assert!(
        took >= BOUND * 2 && took < BOUND * 60,
        "the release spent the reap bound, then the reap bound again after the kill, and \
         returned: {took:?}"
    );
    let status = collect_child_within(pid, Duration::from_secs(5))
        .expect("the child is this test's to collect once its owner gave up");
    assert_eq!(
        status.code(),
        Some(0),
        "the child read its release and ended by itself, unseen by its owner: {status:?}"
    );
    assert!(is_reaped(pid), "and is collected now");
}

/// The body of
/// `parked_fork_faults::dropping_a_parked_fork_whose_every_observation_is_interrupted_returns_within_its_bounds`,
/// in a process of its own
/// (`drop-a-stopped-parked-fork-whose-every-observation-is-interrupted`): its
/// assertions are that test's, and a failed one fails this process, which the
/// test reads.
#[cfg(target_os = "linux")]
fn drop_a_stopped_parked_fork_whose_every_observation_is_interrupted() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::process::ExitStatusExt as _;

    const BOUND: Duration = Duration::from_millis(100);
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (dropped, dropping) = on_a_thread_within(BOUND * 60, move || {
        let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
        let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
        stop_parked_child(parked.pid());
        pid_sender
            .send(parked.pid())
            .expect("the test waits for the pid");
        refuse_syscall_on_this_thread(libc::SYS_wait4, libc::EINTR);
        let started = Instant::now();
        drop(parked);
        started.elapsed()
    });
    let pid = pid_receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the fork was made and said which pid");
    // The answer is checked before the join: a thread spinning under a policy
    // that is its own for good cannot be unblocked, so a bound that ran out is
    // this scenario's failure, and the thread is left to end with this
    // process. The child does not end with it by itself -- a stopped child
    // cannot read the EOF its parent's death gives it -- and it is the
    // wrapper's kill of this process's group, made once this process has
    // exited and before its collection, that ends it (`PR320-R5-MAIN-004`,
    // `PR320-R5-REG-004`).
    let took = dropped.expect(
        "the drop returned within sixty times its reap bound; a drop that makes an interrupted \
         observation again inside itself is the defect this test holds",
    );
    dropping.join().expect("the dropping thread ends");
    assert!(
        took >= BOUND * 2 && took < BOUND * 60,
        "the drop spent the reap bound, then the reap bound again after the kill, and returned: \
         {took:?}"
    );
    let status = collect_child_within(pid, Duration::from_secs(5))
        .expect("the killed child is this test's to collect once its owner gave up");
    assert_eq!(
        status.signal(),
        Some(libc::SIGKILL),
        "the child was killed at the end of the reap bound: {status:?}"
    );
    assert!(is_reaped(pid), "and is collected now");
}

/// The body of
/// `parked_fork_faults::a_liveness_observation_interrupted_for_the_whole_bound_fails_instead_of_answering`,
/// in a process of its own
/// (`observe-a-parked-fork-whose-every-observation-is-interrupted`): its
/// assertions are that test's, and a failed one fails this process, which the
/// test reads.
#[cfg(target_os = "linux")]
fn observe_a_parked_fork_whose_every_observation_is_interrupted() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(100);
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (answered, observing) = on_a_thread_within(BOUND * 60, move || {
        let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
        let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
        pid_sender
            .send(parked.pid())
            .expect("the test waits for the pid");
        refuse_syscall_on_this_thread(libc::SYS_wait4, libc::EINTR);
        let started = Instant::now();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parked.is_alive()));
        let took = started.elapsed();
        drop(parked);
        (
            unwound.map_err(|payload| {
                payload
                    .downcast_ref::<String>()
                    .cloned()
                    .unwrap_or_default()
            }),
            took,
        )
    });
    let pid = pid_receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the fork was made and said which pid");
    // The answer is checked before the join: a thread spinning under a policy
    // that is its own for good cannot be unblocked, so a bound that ran out is
    // this scenario's failure, and the thread is left to end with this
    // process. The child does not end with it by itself -- a stopped child
    // cannot read the EOF its parent's death gives it -- and it is the
    // wrapper's kill of this process's group, made once this process has
    // exited and before its collection, that ends it (`PR320-R5-MAIN-004`,
    // `PR320-R5-REG-004`).
    let (answer, took) = answered.expect(
        "the observation returned within sixty times its reap bound; one that makes an \
         interrupted observation again forever is the defect this test holds",
    );
    observing.join().expect("the observing thread ends");
    let message = answer
        .expect_err("an observation interrupted for the whole bound is a failure, not an answer");
    assert!(
        message.contains(&format!(
            "waitpid({pid}, WNOHANG) was interrupted at every observation for {BOUND:?}"
        )) && message.contains("(os error 4)"),
        "the panic names the pid, the bound and the interruption: {message}"
    );
    assert!(
        took >= BOUND && took < BOUND * 60,
        "the observation spent its bound and no more: {took:?}"
    );
    let status = collect_child_within(pid, Duration::from_secs(5))
        .expect("the child is this test's to collect once its owner gave up");
    assert_eq!(
        status.code(),
        Some(0),
        "the child read the release the drop wrote and ended by itself: {status:?}"
    );
    assert!(is_reaped(pid), "and is collected now");
}

/// In a process of its own: a parked fork, stopped and acknowledged, handed
/// to a worker that holds it and never answers -- as the owner's worker
/// under a first-bad mutation spins, its policy the worker's for good -- and
/// waited for within a second. The scenario fails at that bound, exactly as
/// the interruption regressions fail on their failing path, and exits with
/// the worker still holding the owner and the owner the stopped child:
/// nothing in this process releases, kills or collects it. That is left to
/// the wrapper's kill of this process's group
/// (`parked_fork_faults::a_scenario_whose_owner_never_answers_fails_at_its_bound_and_its_stopped_child_ends_with_the_group`).
/// The pid is written first, `descendant=`.
#[cfg(target_os = "linux")]
fn fail_at_the_bound_holding_a_stopped_child_on_a_worker_that_never_answers() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let parked = ParkedFork::holding(anchor.as_raw_fd());
    stop_parked_child(parked.pid());
    eprintln!("descendant={}", parked.pid());
    let (never_sent, never) = std::sync::mpsc::channel::<()>();
    // Forgotten, so that no unwinding of this thread can end the worker's
    // wait: the worker holds the owner for as long as this process lives.
    std::mem::forget(never_sent);
    let (answered, _holding) = on_a_thread_within(Duration::from_secs(1), move || {
        let _held = parked;
        if never.recv().is_ok() {
            // Nothing is ever sent.
        }
    });
    answered.expect(
        "the worker answered within its bound; one that never answers is the failing path this \
         scenario stands for",
    );
}

/// In a process of its own: a parked fork, stopped and acknowledged, dropped
/// with a reap bound of 100 ms on a thread whose kill and writes to stderr a
/// policy refuses (`EPERM`, `EINTR`), each refusal seen in force first. The
/// drop's time is written after it, with the child's state from `/proc`: a
/// refused kill leaves the child stopped, and the wrapper's kill of this
/// process's group ends it. The pid is written first, `descendant=`.
#[cfg(target_os = "linux")]
fn drop_a_parked_fork_whose_kill_and_stderr_writes_are_refused() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(100);
    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
    let pid = parked.pid();
    stop_parked_child(pid);
    eprintln!("descendant={pid}");
    let took = drop_under(
        parked,
        &[Refusal::Kill, Refusal::StderrWrites(libc::EINTR)],
        BOUND * 60,
    );
    assert!(
        took >= BOUND && took < BOUND * 60,
        "the drop spent the reap bound, met the refused kill and its refused line, and \
         returned: {took:?}"
    );
    eprintln!("dropped after {took:?}; left={}", state_by_proc(pid));
}

/// In a process of its own: two parked forks, stopped and acknowledged, each
/// under a policy that refuses its kill (`EPERM`) and answers `EIO` to every
/// write to stderr, each refusal seen in force first; the first dropped
/// plainly, the second dropped by the unwinding of a failure its thread
/// raised with it in scope, the unwinding caught. The pids are written
/// first, `descendant=`; both children are left stopped and the wrapper's
/// kill of this process's group ends them.
#[cfg(target_os = "linux")]
fn drop_parked_forks_whose_kill_is_refused_and_stderr_answers_eio() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(100);
    let anchor = File::open("/dev/null").expect("a descriptor for the forks to keep");
    let dropped = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
    let unwound = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
    let (first, second) = (dropped.pid(), unwound.pid());
    stop_parked_child(first);
    stop_parked_child(second);
    eprintln!("descendant={first}");
    eprintln!("descendant={second}");
    let took = drop_under(
        dropped,
        &[Refusal::Kill, Refusal::StderrWrites(libc::EIO)],
        BOUND * 60,
    );
    assert!(
        took >= BOUND && took < BOUND * 60,
        "the drop spent the reap bound, met the refused kill and the failed line, and \
         returned: {took:?}"
    );
    let caught = unwind_through_under(
        unwound,
        &[Refusal::Kill, Refusal::StderrWrites(libc::EIO)],
        BOUND * 60,
    );
    assert!(
        caught,
        "the unwinding reached the caller's catch: the drop it ran did not panic"
    );
    eprintln!(
        "dropped after {took:?}; unwound and caught; left={} {}",
        state_by_proc(first),
        state_by_proc(second)
    );
}

/// A scenario owner whose leader has exited by itself, 23, leaving a silent
/// member in its group, and the leader's pid: the owner holds the leader
/// uncollected, peeked and not waited for. The leader is written to stderr
/// as `leader=`, the member as `descendant=`. With `end_the_member` the
/// member is killed first, by this thread, through the leader's group -- the
/// leader uncollected, so the id is still that group's -- and the group seen
/// with nothing running, read from `/proc` without a signal while the leader
/// still holds its id ([`group_observed_empty_within`]), so that a drop whose
/// own kill a policy refuses leaves nothing running, whatever becomes of the
/// drop: the drop's kill is refused whatever the group holds, which is the
/// state under test. Before, the member was seen ended by its number and
/// killed by it again if not, a number nothing kept reserved
/// (`PR320-R6-MAIN-002`). The scenario owner is handed the
/// lifeline this process was handed, when it was handed one, so its group
/// has a warden of its own.
#[cfg(target_os = "linux")]
fn an_owner_whose_leader_exited(end_the_member: bool) -> (ScenarioChild, libc::pid_t) {
    let mut owned = ScenarioChild::spawn(
        "exit-23-leaving-a-silent-member-in-the-group",
        ScenarioLifeline::PassedOn,
    );
    let leader = owned.pid();
    let deadline = Instant::now() + SCENARIO_BOUND;
    while !owned.has_ended() {
        assert!(
            Instant::now() < deadline,
            "the silent-member scenario exits by itself"
        );
        owned.drain();
        rest_within(
            Duration::from_millis(10),
            deadline.saturating_duration_since(Instant::now()),
        );
    }
    owned.drain();
    let member = descendants_named_in(&owned.text(), 1)
        .first()
        .copied()
        .expect("the leader named its member");
    eprintln!("leader={leader}");
    eprintln!("descendant={member}");
    if end_the_member {
        // SAFETY: `kill` takes a pid and a signal by value; the negative pid
        // is the group of the leader this owner holds uncollected, so the id
        // is still that group's.
        assert_eq!(
            unsafe { libc::kill(-leader, libc::SIGKILL) },
            0,
            "kill the leader's group {leader}: {}",
            std::io::Error::last_os_error()
        );
        let ended = group_observed_empty_within(leader, Duration::from_secs(5));
        assert!(
            ended.is_ok(),
            "the member {member} of the leader's group, killed by this scenario, has ended: \
             {ended:?}"
        );
    }
    (owned, leader)
}

/// In a process of its own: a scenario owner whose leader exited 23, dropped
/// on a thread whose kill and writes to stderr a policy refuses (`EPERM`,
/// `EINTR`), each refusal seen in force first. The drop's time is written
/// after it.
#[cfg(target_os = "linux")]
fn drop_a_scenario_owner_whose_kill_and_stderr_writes_are_refused() {
    let (owned, leader) = an_owner_whose_leader_exited(true);
    let took = drop_under(
        owned,
        &[Refusal::Kill, Refusal::StderrWrites(libc::EINTR)],
        SCENARIO_GROUP_BOUND * 3,
    );
    assert!(
        is_reaped(leader),
        "the drop collected the leader although its kill was refused"
    );
    eprintln!("dropped the owner of {leader} after {took:?}");
}

/// In a process of its own: a scenario owner whose leader exited 23, dropped
/// on a thread that a policy refuses its kill (`EPERM`) and answers `EIO` to
/// every write to stderr, each refusal seen in force first. The drop's time
/// is written after it.
#[cfg(target_os = "linux")]
fn drop_a_scenario_owner_whose_kill_is_refused_and_stderr_answers_eio() {
    let (owned, leader) = an_owner_whose_leader_exited(true);
    let took = drop_under(
        owned,
        &[Refusal::Kill, Refusal::StderrWrites(libc::EIO)],
        SCENARIO_GROUP_BOUND * 3,
    );
    assert!(
        is_reaped(leader),
        "the drop collected the leader although its kill was refused"
    );
    eprintln!("dropped the owner of {leader} after {took:?}");
}

/// In a process of its own: a scenario owner whose leader exited 23, its
/// drop run by the unwinding of a failure raised with it in scope, on a
/// thread that a policy refuses its kill (`EPERM`) and answers `EIO` to
/// every write to stderr, each refusal seen in force first; the unwinding is
/// caught. What happened is written after it.
#[cfg(target_os = "linux")]
fn unwind_through_a_scenario_owner_whose_kill_is_refused_and_stderr_answers_eio() {
    let (owned, leader) = an_owner_whose_leader_exited(true);
    let caught = unwind_through_under(
        owned,
        &[Refusal::Kill, Refusal::StderrWrites(libc::EIO)],
        SCENARIO_GROUP_BOUND * 3,
    );
    assert!(
        caught,
        "the unwinding reached the caller's catch: the drop it ran did not panic"
    );
    assert!(
        is_reaped(leader),
        "the drop the unwinding ran collected the leader although its kill was refused"
    );
    eprintln!("unwound through the owner of {leader} and caught it");
}

/// In a process of its own: a scenario owner whose leader exited 23 with its
/// member alive, dropped on a thread whose opens of anything but a directory
/// a policy answers `EINTR`, the refusal seen in force first. The drop's own
/// kill is made; its observation of the group lists `/proc` and meets the
/// refusal at the first process it opens. The drop's time is written after
/// it; the drop's own line, on stderr, says what it could observe.
#[cfg(target_os = "linux")]
fn drop_a_scenario_owner_whose_group_observation_opens_are_interrupted() {
    let (owned, leader) = an_owner_whose_leader_exited(false);
    let took = drop_under(
        owned,
        &[Refusal::NondirectoryOpens],
        SCENARIO_GROUP_BOUND * 3,
    );
    assert!(
        is_reaped(leader),
        "the drop killed the group and collected the leader before it observed the group"
    );
    eprintln!("dropped the owner of {leader} after {took:?}");
}

/// In a process of its own: a parked fork, stopped and acknowledged, dropped
/// with a reap bound of 100 ms on a thread whose every rest a policy refuses
/// (`clock_nanosleep` and `nanosleep` both answering `EINTR`), the refusal
/// seen in force first. The drop spends its bound, kills the child and
/// collects it. The pid is written first, `descendant=`.
#[cfg(target_os = "linux")]
fn drop_a_stopped_parked_fork_whose_every_rest_is_refused() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(100);
    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
    let pid = parked.pid();
    stop_parked_child(pid);
    eprintln!("descendant={pid}");
    let took = drop_under(parked, &[Refusal::Rests], BOUND * 60);
    assert!(
        took >= BOUND && took < BOUND * 60,
        "the drop spent the reap bound with every rest refused, then killed the child: {took:?}"
    );
    assert!(
        is_reaped(pid),
        "the drop killed the stopped child and collected it, its rests refused"
    );
    eprintln!("dropped after {took:?}; the child collected");
}

/// In a process of its own: the scenario wrapper run on a thread of its own,
/// its every rest refused by a policy installed the moment it owns its
/// scenario -- so the scenario, `exit-0-after-200ms`, is not the policy's --
/// with a bound of 100 ms: the scenario outlives the bound, so the wrapper's
/// loop meets refused rests from its first turn to its bound, and then kills
/// the group and ends it. A wrapper that made a refused rest again inside
/// itself would never come back to its bound; the scenario then ends by
/// itself at 200 ms, and this fails at its own bound.
#[cfg(target_os = "linux")]
fn run_a_scenario_wrapper_whose_every_rest_is_refused() {
    let (answered, running) = on_a_thread_within(SCENARIO_GROUP_BOUND * 3, || {
        let mut in_force = Err(String::from("the wrapper never owned its scenario"));
        let started = Instant::now();
        let answer = run_parked_fork_scenario_within(
            "exit-0-after-200ms",
            Duration::from_millis(100),
            ScenarioLifeline::PassedOn,
            |_| {
                in_force = refuse_on_this_thread(&[Refusal::Rests]);
            },
        );
        in_force.map(|()| (answer, started.elapsed()))
    });
    let ((status, text), took) = settled_within(answered, SCENARIO_GROUP_BOUND * 3, "the wrapper");
    running.join().expect("the wrapper's thread ends");
    assert!(
        status.is_none(),
        "a scenario killed at the bound has no status: {status:?}\n{text}"
    );
    assert!(
        text.contains("the scenario did not end within 100ms")
            && text.contains("the scenario's process group was killed")
            && text.contains("the scenario's group was empty"),
        "the wrapper ended the scenario at its bound with every rest refused: {text}"
    );
    eprintln!("the wrapper ended its scenario after {took:?}, its rests refused");
}

/// The body of
/// `scenario_harness::a_group_kill_the_os_refuses_leaves_the_wrapper_bounded_and_the_refusal_in_its_text`,
/// in a process of its own (`run-a-wrapper-whose-group-kill-the-os-refuses`):
/// the wrapper runs `hold-stderr-and-never-end`, handed on the lifeline this
/// process was handed, on a thread whose `kill` a policy answers `EPERM` from
/// the moment the wrapper owns the scenario, with a bound of 250 ms. The
/// answer is checked before the join: a wrapper that waited on the process it
/// could not kill, or made its refused kill again, never answers, and its
/// thread is left to end with this process, the scenario it holds and that
/// scenario's warden ended by the lifeline the test then cuts. A wrapper that
/// answered left the scenario process uncollected, and it is this process's
/// to end: its uncollected child -- found so without collecting anything,
/// this process's only children being its own group's warden and this one,
/// spawned after it -- so the group's id is still the scenario's, and its
/// group is killed and the process collected, before the assertions.
#[cfg(target_os = "linux")]
fn run_a_wrapper_whose_group_kill_the_os_refuses() {
    let (pid_sender, pid_receiver) = std::sync::mpsc::channel();
    let (answered, running) = on_a_thread_within(Duration::from_secs(30), move || {
        let started = Instant::now();
        let answer = run_parked_fork_scenario_within(
            "hold-stderr-and-never-end",
            Duration::from_millis(250),
            ScenarioLifeline::PassedOn,
            |pid| {
                pid_sender
                    .send(pid)
                    .expect("the scenario waits for the pid");
                refuse_syscall_on_this_thread(libc::SYS_kill, libc::EPERM);
            },
        );
        (answer, started.elapsed())
    });
    let scenario_pid = pid_receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the wrapper owned the scenario process and said which");
    let ((status, text), took) = answered.expect(
        "the wrapper returned within its caller's bound although its kill was refused; a wrapper \
         that waits on a process it could not kill is the defect this holds",
    );
    running.join().expect("the wrapper's thread ends");
    let left_uncollected = !is_reaped(scenario_pid);
    let collected = if left_uncollected {
        // SAFETY: `kill` takes a pid and a signal by value; the negative pid
        // is the group of this process's own child, which `is_reaped` found
        // uncollected without collecting it and nothing here collects before
        // this, so the id is still that group's.
        let killed = unsafe { libc::kill(-scenario_pid, libc::SIGKILL) };
        assert_eq!(
            killed,
            0,
            "kill the scenario's group {scenario_pid}: {}",
            std::io::Error::last_os_error()
        );
        collect_child_within(scenario_pid, SCENARIO_GROUP_BOUND)
    } else {
        None
    };
    assert!(
        left_uncollected,
        "the wrapper whose kill was refused left the scenario process {scenario_pid} to its \
         caller, uncollected: {text}"
    );
    assert!(
        collected.is_some(),
        "the scenario process was this process's to collect once its group was killed: {text}"
    );
    assert!(
        status.is_none(),
        "a scenario whose group could not be killed has no status: {status:?}\n{text}"
    );
    assert!(
        took < Duration::from_secs(5),
        "and the wrapper returned within its own bounds: {took:?}\n{text}"
    );
    assert!(
        text.contains("the scenario did not end within 250ms")
            && text.contains("the scenario's process group could not be killed")
            && text.contains("is left uncollected"),
        "the wrapper says what it could not do: {text}"
    );
    eprintln!(
        "the refused kill left the scenario process uncollected; this scenario ended its group \
         and collected it: {collected:?}"
    );
}

/// The body of
/// `parked_fork_faults::a_parked_child_that_never_reads_its_release_is_killed_and_reaped_within_the_bound`,
/// in a process of its own
/// (`release-a-stopped-parked-fork-that-never-reads-its-release`): the
/// release runs on a thread of its own and its answer is checked before the
/// join, so a release that blocked past every bound fails this scenario at
/// thirty times its reap bound, the thread left to end with this process and
/// the stopped child with this process's group. It was continued with
/// `SIGCONT` by its number, which the release might already have collected
/// (`PR320-R6-MAIN-002`).
#[cfg(unix)]
fn release_a_stopped_parked_fork_that_never_reads_its_release() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::process::ExitStatusExt as _;

    const BOUND: Duration = Duration::from_secs(1);
    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
    let pid = parked.pid();
    stop_parked_child(pid);
    assert!(parked.is_alive(), "a stopped child has not ended");
    let (released, releasing) = on_a_thread_within(BOUND * 30, move || {
        let started = Instant::now();
        (parked.release(), started.elapsed())
    });
    let (status, took) = released.expect(
        "the release returned within thirty times its reap bound; a release that blocks past its \
         bound is the defect this test holds",
    );
    releasing.join().expect("the releasing thread ends");
    assert_eq!(
        status.signal(),
        Some(libc::SIGKILL),
        "the child was killed at the end of the reap bound: {status:?}"
    );
    assert!(
        took >= BOUND,
        "the reap bound was waited out before the kill: {took:?}"
    );
    assert!(is_reaped(pid), "and the killed child {pid} was collected");
    eprintln!("released after {took:?}: {status}");
}

/// The body of
/// `parked_fork_faults::dropping_a_parked_fork_reaps_its_child_even_when_the_child_is_stopped`,
/// in a process of its own (`drop-a-stopped-parked-fork`): as
/// [`release_a_stopped_parked_fork_that_never_reads_its_release`], for the
/// drop.
#[cfg(unix)]
fn drop_a_stopped_parked_fork() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(500);
    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
    let pid = parked.pid();
    stop_parked_child(pid);
    let (dropped, dropping) = on_a_thread_within(BOUND * 30, move || {
        let started = Instant::now();
        drop(parked);
        started.elapsed()
    });
    let took = dropped.expect(
        "the drop returned within thirty times its reap bound; a drop that blocks past its bound \
         is the defect this test holds",
    );
    dropping.join().expect("the dropping thread ends");
    assert!(
        took >= BOUND,
        "the reap bound was waited out before the kill: {took:?}"
    );
    assert!(
        is_reaped(pid),
        "the drop killed the stopped child {pid} at the end of its reap bound and collected it"
    );
    eprintln!("dropped after {took:?}; the child collected");
}

/// The body of
/// `parked_fork_faults::a_lease_wait_whose_every_rest_is_refused_returns_at_its_bound`, in a
/// process of its own (`a-lease-wait-whose-every-rest-is-refused`): a parked
/// fork holds a run's cleanup lease, and a thread whose every rest a policy
/// refuses -- the refusal seen in force first -- waits for the lease's release
/// with a bound of 100 ms. The answer is checked before the join: a wait
/// that made a refused rest again inside itself never answers, and its
/// thread is left to end with this process.
#[cfg(target_os = "linux")]
fn a_lease_wait_whose_every_rest_is_refused() {
    use crate::workspace_manager::fixture::ParkedFork;

    const BOUND: Duration = Duration::from_millis(100);
    let tree = scratch("lease-wait-rests-refused");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01LEASEWAITRESTS0000000000");
    fs::create_dir_all(&public).expect("the run's public directory");
    let parked = ParkedFork::holding_the_lease_of(&public);
    let holder = parked.pid();
    assert!(
        parked.is_alive() && observe_cleanup_hold(&public, &mut NoHooks),
        "the parked fork {holder} holds the run's cleanup lease"
    );
    let observed = public.clone();
    let (answered, waiting) = on_a_thread_within(BOUND * 60, move || {
        refuse_on_this_thread(&[Refusal::Rests])?;
        let started = Instant::now();
        let held = lease_released_within(&observed, BOUND, &mut |_| {});
        Ok::<_, String>((held, started.elapsed()))
    });
    let (held, took) = settled_within(answered, BOUND * 60, "the lease wait");
    waiting.join().expect("the waiting thread ends");
    let held = held.expect_err("a lease held for the whole bound is reported held past it");
    assert!(
        held.waited >= BOUND && took < BOUND * 60,
        "the wait spent its bound and came back to it with every rest refused: {took:?}, {held}"
    );
    assert!(
        parked.is_alive() && observe_cleanup_hold(&public, &mut NoHooks),
        "the holder {holder} outlived the wait"
    );
    let status = parked.release();
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
    eprintln!("the lease wait returned after {took:?} with every rest refused: {held}");
}

/// The body of
/// `parked_fork_faults::a_readiness_wait_whose_every_rest_is_refused_times_out_at_its_bound`,
/// in a process of its own (`a-readiness-wait-whose-every-rest-is-refused`):
/// a producer that never publishes -- this test binary on
/// `hold-stderr-and-never-end`, in this scenario's group -- and a thread whose
/// every rest a policy refuses, the refusal seen in force first, waiting for
/// its signal with a bound of 100 ms. The answer is checked before the join:
/// a wait that made a refused rest again inside itself never answers. The
/// producer is this process's own child, uncollected by the wait, which only
/// polls it, and is killed and collected here.
#[cfg(target_os = "linux")]
fn a_readiness_wait_whose_every_rest_is_refused() {
    const BOUND: Duration = Duration::from_millis(100);
    let tree = scratch("readiness-rests-refused");
    let root = tree.path();
    let signal = root.join("never-published");
    let producer = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "rundir::tests::parked_fork_isolation_kill_child",
            "--ignored",
            "--nocapture",
        ])
        .env(
            "UPSTROKE_TEST_PARKED_FORK_SCENARIO",
            "hold-stderr-and-never-end",
        )
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn a producer that never publishes");
    let (answered, waiting) = on_a_thread_within(BOUND * 60, move || {
        let mut producer = producer;
        refuse_on_this_thread(&[Refusal::Rests])?;
        let started = Instant::now();
        let waited = readiness::await_signal(&signal, &mut producer, BOUND);
        Ok::<_, String>((waited, started.elapsed(), producer))
    });
    let (waited, took, mut producer) = settled_within(answered, BOUND * 60, "the readiness wait");
    waiting.join().expect("the waiting thread ends");
    let killed = producer.kill();
    let collected = try_collect_within(&mut producer, SCENARIO_GROUP_BOUND);
    assert!(
        matches!(waited, readiness::Waited::TimedOut(bound) if bound == BOUND),
        "a producer that never publishes times the wait out: {waited:?}"
    );
    assert!(
        took >= BOUND && took < BOUND * 60,
        "the wait spent its bound and came back to it with every rest refused: {took:?}"
    );
    assert!(
        killed.is_ok() && collected.is_some(),
        "the producer, this process's child, was killed and collected: {killed:?}, {collected:?}"
    );
    eprintln!("the readiness wait timed out after {took:?} with every rest refused");
}

/// The body of
/// `parked_fork_faults::a_warden_refuses_to_arm_outside_its_scenarios_own_group_and_signals_nothing`,
/// in a process of its own
/// (`a-warden-refuses-to-arm-outside-its-scenarios-own-group`): a warden is
/// asked to arm in two groups it must refuse, each a group of this
/// scenario's own making, so that a warden that armed there anyway could end
/// nothing but that group. First a group led by a keeper -- a child of this
/// process that runs until it is killed -- which a helper joins without
/// leading it: the warden the helper asks for has a parent that does not
/// lead its group. Then a helper leading a group of its own that names that
/// group as the harness's: the warden's group is the one it must never arm
/// in. Each helper exits 0 only when its warden refused for that reason; the
/// keeper is observed still running after the first -- nothing was signalled
/// -- and its group, its leader uncollected, is then this process's to end.
#[cfg(target_os = "linux")]
fn a_warden_refuses_to_arm_outside_its_scenarios_own_group() {
    use std::os::unix::process::CommandExt as _;

    let helper = |scenario: &str| {
        let mut command = std::process::Command::new(std::env::current_exe().expect("test binary"));
        command
            .args([
                "--exact",
                "rundir::tests::parked_fork_isolation_kill_child",
                "--ignored",
                "--nocapture",
            ])
            .env("UPSTROKE_TEST_PARKED_FORK_SCENARIO", scenario)
            .env_remove(SCENARIO_HARNESS_GROUP)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        command
    };
    let mut keeper = helper("hold-stderr-and-never-end")
        .process_group(0)
        .spawn()
        .expect("spawn the keeper that leads a group of this scenario's making");
    let group = libc::pid_t::try_from(keeper.id()).expect("a pid fits its type");
    let mut joined = helper("ask-a-warden-to-arm-in-a-group-its-parent-does-not-lead")
        .process_group(group)
        .spawn()
        .expect("spawn the helper that joins the keeper's group");
    let joined_status = try_collect_within(&mut joined, WARDEN_BOUND);
    let keeper_running = the_process_is_running(group);
    // SAFETY: `kill` takes a pid and a signal by value; the negative pid is
    // the group the keeper leads, this process's own child, which nothing
    // has collected -- it is collected just below, through its `Child` -- so
    // the id is still that group's.
    let killed = unsafe { libc::kill(-group, libc::SIGKILL) };
    let keeper_status = try_collect_within(&mut keeper, SCENARIO_GROUP_BOUND);
    let mut leading = helper("ask-a-warden-to-arm-in-the-harnesss-group")
        .process_group(0)
        .spawn()
        .expect("spawn the helper that leads a group it names the harness's");
    let leading_status = try_collect_within(&mut leading, WARDEN_BOUND);
    assert!(
        joined_status.is_some_and(|status| status.success()),
        "the warden asked for in a group its parent does not lead refused, and said why: \
         {joined_status:?}"
    );
    assert!(
        keeper_running,
        "and it signalled nothing: the keeper of that group ran on after the refusal"
    );
    assert!(
        killed == 0 && keeper_status.is_some(),
        "the keeper's group was this scenario's to end and was ended: {killed}, {keeper_status:?}"
    );
    assert!(
        leading_status.is_some_and(|status| status.success()),
        "the warden asked for in the harness's group refused, said why, and its parent ran on to \
         say so: {leading_status:?}"
    );
    eprintln!("the warden refused both groups and signalled nothing");
}

/// A helper of [`a_warden_refuses_to_arm_outside_its_scenarios_own_group`],
/// in a process of its own: ask for a warden with `harness` named as the
/// harness's group, and exit 0 only when it refused saying `expected`.
#[cfg(target_os = "linux")]
fn ask_a_warden_to_arm_where_it_must_not(harness: &str, expected: &str) {
    let refusal = spawn_a_warden(harness)
        .map(drop)
        .expect_err("a warden outside a scenario's own group refuses to arm");
    assert!(
        refusal.contains(expected),
        "the warden refused for the reason it was given: {refusal}"
    );
}

/// Whether `pid`, a child of this process, has not ended, asked without
/// collecting it: `waitid` with `WNOWAIT` reports no ended child.
#[cfg(target_os = "linux")]
fn the_process_is_running(pid: libc::pid_t) -> bool {
    // SAFETY: as `is_reaped`.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let answered = unsafe {
        libc::waitid(
            libc::P_PID,
            libc::id_t::try_from(pid).expect("a pid names a process, so it fits an id"),
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    // SAFETY: `si_pid` reads the union field a child report fills, and the
    // zeroing above makes it readable when nothing was reported.
    answered == 0 && unsafe { info.si_pid() } == 0
}

/// In a process of its own: a parked fork, stopped and acknowledged, dropped
/// with a reap bound of 100 ms on a thread whose sends a policy answers
/// `EINTR`, the refusal seen in force first: the release byte is not
/// written, the child cannot read the EOF that would release it instead, and
/// the drop kills it at the end of the bound and collects it. The drop's own
/// line, on stderr, says both. The pid is written first, `descendant=`.
#[cfg(target_os = "linux")]
fn drop_a_stopped_parked_fork_whose_release_send_is_interrupted() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(100);
    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
    let pid = parked.pid();
    stop_parked_child(pid);
    eprintln!("descendant={pid}");
    let took = drop_under(parked, &[Refusal::Sends], BOUND * 60);
    assert!(
        took >= BOUND && took < BOUND * 60,
        "the drop spent the reap bound, then killed the child: {took:?}"
    );
    assert!(
        is_reaped(pid),
        "the drop killed the child its release could not reach and collected it"
    );
    eprintln!("dropped after {took:?}; the child collected");
}

/// In a process of its own: a parked fork, stopped and acknowledged, released
/// with a reap bound of 100 ms on a thread whose sends a policy answers
/// `EINTR`, the refusal seen in force first: the release panics, saying the
/// release could not be written and that the child was killed and collected,
/// with its status -- not that it was left uncollected. The pid is written
/// first, `descendant=`.
#[cfg(target_os = "linux")]
fn release_a_stopped_parked_fork_whose_release_send_is_interrupted() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    const BOUND: Duration = Duration::from_millis(100);
    let anchor = File::open("/dev/null").expect("a descriptor for the fork to keep");
    let parked = ParkedFork::holding(anchor.as_raw_fd()).reap_bound(BOUND);
    let pid = parked.pid();
    stop_parked_child(pid);
    eprintln!("descendant={pid}");
    let (answered, releasing) = on_a_thread_within(BOUND * 60, move || {
        refuse_on_this_thread(&[Refusal::Sends])?;
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parked.release()));
        Ok::<_, String>(unwound.map_err(|payload| {
            payload
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default()
        }))
    });
    let released = settled_within(answered, BOUND * 60, "the release");
    releasing.join().expect("the releasing thread ends");
    let message = released.expect_err(
        "a release whose child had to be killed after its release could not be written is a \
         panic, not a status",
    );
    assert!(
        message.contains(&format!(
            "release the parked child {pid}: its release could not be written: Interrupted \
             system call (os error 4); it was killed at the end of {BOUND:?} and collected: \
             signal: 9 (SIGKILL)"
        )),
        "the panic says the release failed and the child was killed and collected, with its \
         status: {message}"
    );
    assert!(is_reaped(pid), "and the child is collected");
    eprintln!("released: {message}");
}

/// A scenario whose process exits abnormally -- 23, its own cleanup never
/// run -- leaving behind a child that holds its stderr and runs on
/// ([`spawn_a_child_holding_stderr`]), its pid written to stderr for the
/// parent to read. A running child, not a stopped fork, because a stopped
/// member of a process group that its leader's exit orphans is sent `SIGHUP`
/// by the kernel and ends on its own; a child that runs on holding the pipe
/// is ended by nothing but the wrapper. The child is abandoned on purpose:
/// a scenario that exits without collecting what it spawned is the shape
/// under test.
#[cfg(unix)]
fn exit_leaving_a_child_holding_stderr() -> ! {
    let child = spawn_a_child_holding_stderr();
    eprintln!("descendant={}", child.id());
    std::process::exit(23)
}

/// In a process of its own: a sentinel copied to descriptor 128 by `dup2`,
/// then the soft descriptor limit lowered to 64, so that the sentinel sits
/// above what `sysconf(_SC_OPEN_MAX)` reports; on Linux `close_range` is
/// refused as well, so that the sweep by number, whose ceiling is in
/// question, is what runs there too. The parked fork's sweep closes the
/// sentinel: the read answers EOF within the bound.
#[cfg(unix)]
fn a_descriptor_above_a_lowered_soft_limit_is_closed() {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::{AsRawFd as _, FromRawFd as _};

    const HIGH: libc::c_int = 128;
    let tree = scratch("childlease-high-descriptor");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000009");
    fs::create_dir_all(&public).expect("the run's public directory");
    let (sentinel, mut observer) = sentinel_pair();
    let mut limits = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which
    // lives for the call.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limits) },
        0,
        "read RLIMIT_NOFILE: {}",
        std::io::Error::last_os_error()
    );
    assert!(
        limits.rlim_cur > 128,
        "this witness places its sentinel at descriptor {HIGH}, which needs a soft limit above \
         it; the soft limit is {}",
        limits.rlim_cur
    );
    // SAFETY: `dup2` takes two descriptors by value; this process is the
    // witness's own and fresh, with nothing open at `HIGH`.
    assert_eq!(
        unsafe { libc::dup2(sentinel.as_raw_fd(), HIGH) },
        HIGH,
        "copy the sentinel to descriptor {HIGH}: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `HIGH` is the copy `dup2` just made and nothing else owns; the
    // stream owns it from here and closes it when dropped.
    let high = unsafe { std::os::unix::net::UnixStream::from_raw_fd(HIGH) };
    drop(sentinel);
    let lowered = libc::rlimit {
        rlim_cur: 64,
        rlim_max: limits.rlim_max,
    };
    // SAFETY: `setrlimit` reads one `rlimit` through the pointer, which
    // lives for the call; the limit lowered is this witness process's own.
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lowered) },
        0,
        "lower the soft descriptor limit to 64: {}",
        std::io::Error::last_os_error()
    );
    let mut now = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: as above.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut now) },
        0,
        "read RLIMIT_NOFILE back: {}",
        std::io::Error::last_os_error()
    );
    assert_eq!(
        now.rlim_cur, 64,
        "the soft limit is below the sentinel's number while the sentinel stays open"
    );
    #[cfg(target_os = "linux")]
    {
        refuse_syscall_on_this_thread(libc::SYS_close_range, libc::ENOSYS);
        assert_close_range_answers(libc::ENOSYS);
    }
    let parked = ParkedFork::holding_the_lease_of(&public);
    let holder = parked.pid();
    drop(high);
    if let Err(held) = sentinel_closed_within(&mut observer, LEASE_RELEASE_BOUND, &mut |_| {}) {
        panic!(
            "the sentinel at descriptor {HIGH}, above the lowered soft limit of 64, was closed by \
             fork {holder}'s sweep: {held}"
        );
    }
    let status = parked.release();
    assert!(
        status.success(),
        "the released fork exited cleanly: {status:?}"
    );
}

/// `workspace_manager::fixture::close_descriptor_for_sweep` preserves a
/// seccomp-injected `EINTR` on the refused descriptor (leaving it open),
/// closes an unrelated descriptor cleanly (proved race-free via peer EOF),
/// and reports `EBADF` for an invalid descriptor (`-1`). Runs the seccomp
/// policy on a dedicated thread so the main thread closes the sentinel
/// cleanly afterwards.
#[cfg(target_os = "linux")]
#[test]
fn close_descriptor_for_sweep_preserves_eintr_and_closes_unrelated_descriptors() {
    use std::os::fd::{AsRawFd as _, IntoRawFd as _};

    let (sentinel, _observer) =
        std::os::unix::net::UnixStream::pair().expect("sentinel socket pair");
    let sentinel_fd = sentinel.as_raw_fd();

    let outcome = std::thread::spawn(move || -> Result<(), String> {
        refuse_closing_on_this_thread(sentinel_fd, libc::EINTR);

        // Refused-descriptor control: raw `SYS_close` preserves `EINTR` and
        // leaves the sentinel open.
        // SAFETY: this dedicated thread's seccomp filter intercepts
        // `SYS_close` for `sentinel_fd` and answers `EINTR` before the kernel
        // closes it; `sentinel` stays live and owned on the main thread until
        // after this thread is joined.
        let refused =
            unsafe { crate::workspace_manager::fixture::close_descriptor_for_sweep(sentinel_fd) };
        if refused != libc::EINTR {
            return Err(format!(
                "close_descriptor_for_sweep({sentinel_fd}) answered {refused}, expected EINTR ({})",
                libc::EINTR
            ));
        }
        // SAFETY: `fcntl(F_GETFD)` reads flags of an open descriptor without
        // mutating state or touching memory; `sentinel_fd` stays open on the
        // main thread until after this thread is joined.
        if unsafe { libc::fcntl(sentinel_fd, libc::F_GETFD) } == -1 {
            return Err(format!(
                "refused descriptor {sentinel_fd} did not remain open: {}",
                std::io::Error::last_os_error()
            ));
        }

        // Unrelated-descriptor positive control (race-free): closing `other`
        // returns 0 and the kernel delivers EOF to `peer` regardless of any
        // concurrent fd-number reuse on other threads.
        let (other, mut peer) = std::os::unix::net::UnixStream::pair()
            .map_err(|error| format!("unrelated socket pair: {error}"))?;
        peer.set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|error| format!("bound peer EOF read: {error}"))?;
        // SAFETY: `into_raw_fd` transfers sole ownership of the fresh socket
        // descriptor out of `UnixStream`, so this call closes it once with no
        // double-close and no race with other holders.
        let closed = unsafe {
            crate::workspace_manager::fixture::close_descriptor_for_sweep(other.into_raw_fd())
        };
        if closed != 0 {
            return Err(format!(
                "close_descriptor_for_sweep on unrelated descriptor answered {closed}, expected 0"
            ));
        }
        match peer.read(&mut [0_u8; 1]) {
            Ok(0) => {}
            other => {
                return Err(format!(
                    "peer.read after closing unrelated descriptor answered {other:?}, expected \
                     Ok(0)"
                ));
            }
        }

        // Invalid-descriptor negative control (race-free): `-1` is never open.
        // SAFETY: `-1` is never a valid open descriptor in any process, so raw
        // `SYS_close` cannot close an owned descriptor and answers `EBADF`.
        let invalid = unsafe { crate::workspace_manager::fixture::close_descriptor_for_sweep(-1) };
        if invalid != libc::EBADF {
            return Err(format!(
                "close_descriptor_for_sweep(-1) answered {invalid}, expected EBADF ({})",
                libc::EBADF
            ));
        }

        Ok(())
    })
    .join()
    .expect("the seccomp close-refusal probe thread ends");
    assert_eq!(outcome, Ok(()));
    // SAFETY: `fcntl(F_GETFD)` reads flags of an open descriptor without
    // mutating state or touching memory; `sentinel` is still live and owned
    // here until `drop(sentinel)` below.
    assert_ne!(
        unsafe { libc::fcntl(sentinel_fd, libc::F_GETFD) },
        -1,
        "sentinel descriptor {sentinel_fd} remained open after the dedicated thread exited: {}",
        std::io::Error::last_os_error()
    );
    drop(sentinel);
}

/// A `close_range` that answers success without closing -- a policy's
/// answer, `SECCOMP_RET_ERRNO` carrying 0 -- is found out by the reading of
/// the numbers the parent listed at the fork: the constructor fails naming
/// the first listed descriptor still open and that its close answered
/// success, after the child has been collected. The policy is this thread's
/// and its forks', and this thread makes no `close_range` of its own, so no
/// fresh process is needed.
#[cfg(target_os = "linux")]
#[test]
fn a_range_close_that_answers_success_without_closing_is_found_out_before_the_child_is_announced() {
    use crate::workspace_manager::fixture::ParkedFork;

    let tree = scratch("childlease-range-close-lies");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE00000000000000B");
    fs::create_dir_all(&public).expect("the run's public directory");
    let (_sentinel, _observer) = sentinel_pair();
    refuse_syscall_on_this_thread(libc::SYS_close_range, 0);
    // SAFETY: a raw syscall over a numeric range the kernel refuses as
    // empty (`EINVAL`), so an answer of 0 is the policy's alone; it closes
    // nothing.
    assert_eq!(
        unsafe { libc::syscall(libc::SYS_close_range, 3_u32, 2_u32, 0_u32) },
        0,
        "the policy answers success to close_range: {}",
        std::io::Error::last_os_error()
    );
    let unwound = std::panic::catch_unwind(|| ParkedFork::holding_the_lease_of(&public));
    let payload = unwound
        .err()
        .expect("a range close that closed nothing fails the constructor");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
        })
        .expect("the panic carries a message");
    assert!(
        message.contains("could not close inherited descriptor")
            && message.contains("the close answered success and the descriptor read open after it"),
        "the constructor names a descriptor left open and the success its close answered: {message}"
    );
    let pid: libc::pid_t = message
        .strip_prefix("the parked child ")
        .and_then(|rest| rest.split(' ').next())
        .and_then(|pid| pid.parse().ok())
        .expect("the message names the child's pid");
    assert!(
        is_reaped(pid),
        "the child {pid} was collected before the constructor failed"
    );
}

/// In a process of its own: a policy that answers `errno` to the `close` of
/// one descriptor, the sentinel's, and `ENOSYS` to `close_range` so that the
/// sweep reaches it. The parked fork's constructor fails, naming the
/// descriptor and the error, and the child it forked has been collected
/// before it fails: no child is announced that could not be isolated, and
/// none is left behind. `EIO` is a close that failed; `EINTR` is the answer
/// a policy gives without making the close, which the sweep verifies rather
/// than trusts.
#[cfg(target_os = "linux")]
fn a_close_the_policy_refuses_fails_the_setup_after_the_child_is_reaped(errno: libc::c_int) {
    use crate::workspace_manager::fixture::ParkedFork;
    use std::os::fd::AsRawFd as _;

    let tree = scratch("childlease-close-fails");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE00000000000000A");
    fs::create_dir_all(&public).expect("the run's public directory");
    let (sentinel, _observer) =
        std::os::unix::net::UnixStream::pair().expect("a sentinel socket pair");
    let number = sentinel.as_raw_fd();
    refuse_closing_on_this_thread(number, errno);
    assert_close_range_answers(libc::ENOSYS);
    let unwound = std::panic::catch_unwind(|| ParkedFork::holding_the_lease_of(&public));
    let payload = unwound
        .err()
        .expect("a sweep that could not close the sentinel fails the constructor");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
        })
        .expect("the panic carries a message");
    let expected = format!(
        "could not close inherited descriptor {number}: {}",
        std::io::Error::from_raw_os_error(errno)
    );
    assert!(
        message.contains(&expected),
        "the constructor names the descriptor and the error: {message}"
    );
    let pid: libc::pid_t = message
        .strip_prefix("the parked child ")
        .and_then(|rest| rest.split(' ').next())
        .and_then(|pid| pid.parse().ok())
        .expect("the message names the child's pid");
    assert!(
        is_reaped(pid),
        "the child {pid} was collected before the constructor failed"
    );
    // The policy refuses this thread's own close of the sentinel too, so
    // the stream is forgotten rather than dropped into an error a drop
    // cannot report; the process ends with the scenario.
    std::mem::forget(sentinel);
}

/// A run directory that does not exist is an error, not a silent write with
/// no lease: every ref write a coordinator makes happens inside a run whose
/// directory `RunLock::acquire` already created the lease file in.
#[cfg(unix)]
#[test]
fn a_hold_over_an_absent_run_directory_is_an_io_error_naming_the_lease() {
    let tree = scratch("childlease-absent");
    let root = tree.path();
    let public = public_dir(&root.join("repo"), "01CHILDLEASE000000000000002");
    let mut command = std::process::Command::new("git");
    let error = hold_cleanup_lease_for_child(&mut command, &public)
        .expect_err("no directory, no lease, no silent success");
    assert!(
        matches!(&error, UpstrokeError::Io { path, .. } if *path == cleanup_lock_file(&public)),
        "{error}"
    );
}

// =======================================================================
// The test build's scratch trees
// =======================================================================

/// Witness 4 — a reclaim removes the token root and nothing outside it.
///
/// The removal is recursive and it is aimed by the token, so what has to be
/// shown is the *extent*: everything under the root goes, and every byte
/// beside it stays. Both halves are asserted against a snapshot of the
/// whole parent tree rather than against a handful of named paths, so a
/// reclaim that reached one directory too far fails here rather than
/// somewhere downstream.
#[test]
fn a_reclaim_removes_the_token_root_and_nothing_outside_it() {
    let parent = scratch_tree::acquire(&std::env::temp_dir(), "extent").expect("the parent tree");

    // Outside the root under test, at two depths: a sibling directory with
    // content, and a file directly beside the root.
    let sibling = parent.path().join("sibling");
    fs::create_dir(&sibling).expect("sibling");
    fs::write(sibling.join("keep.txt"), b"outside the root").expect("sibling content");
    fs::write(parent.path().join("beside.txt"), b"beside the root").expect("parent content");

    let tree = scratch_tree::acquire(parent.path(), "target").expect("the tree under test");
    let root = tree.path().to_path_buf();
    let name = PathBuf::from(root.file_name().expect("the root has a name"));
    let deep = root.join("a").join("b").join("c");
    fs::create_dir_all(&deep).expect("nested directories");
    fs::write(deep.join("inside.txt"), b"inside the root").expect("nested content");
    fs::write(root.join("inside.txt"), b"inside the root").expect("root content");

    let before = snapshot_tree(parent.path());
    let expected: std::collections::BTreeMap<PathBuf, Vec<u8>> = before
        .iter()
        .filter(|(path, _)| !path.starts_with(&name))
        .map(|(path, bytes)| (path.clone(), bytes.clone()))
        .collect();
    assert!(
        expected.len() < before.len(),
        "the token root held no files, so this witness would pass on a reclaim that \
             removed nothing"
    );
    assert!(
        !expected.is_empty(),
        "nothing was outside the root to preserve"
    );

    scratch_tree::remove_scratch_tree(tree.disarm()).expect("the tree is reclaimed");

    assert!(
        scratch_tree::proves_absent(&root),
        "the token root is gone, proved rather than assumed"
    );
    assert_eq!(
        snapshot_tree(parent.path()),
        expected,
        "the reclaim removed something outside its token root, or left something inside it"
    );
}

// =======================================================================
// The refusal that is a build failure
// =======================================================================

/// Compiles `source` against this crate's rlib, found under whichever build layout produced
/// this test binary by [`crate::effects::tests::crate_under_test`].
fn compile_against_this_crate(tag: &str, source: &str) -> (bool, Vec<String>, String) {
    let tree = scratch(&format!("compile-{tag}"));
    let dir = tree.path();
    let file = dir.join("fixture.rs");
    fs::write(&file, source).expect("fixture source");
    let built = crate::effects::tests::crate_under_test();
    let out = std::process::Command::new("rustc")
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--emit",
            "metadata",
        ])
        .args(built.rustc_args())
        .args(["--error-format", "json"])
        .arg("--out-dir")
        .arg(dir)
        .arg(&file)
        .output()
        .expect("rustc runs; a missing rustc is a failure of this test, never a skip");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let mut codes = Vec::new();
    for line in stderr.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if value["level"] != "error" {
            continue;
        }
        if let Some(code) = value["code"]["code"].as_str() {
            codes.push(code.to_owned());
        }
    }
    (out.status.success(), codes, stderr)
}

// =======================================================================
// The repository key
// =======================================================================

#[test]
fn the_repo_key_is_the_construction_the_packet_states() {
    // `workspace_candidates.execution_root`: "repo_key v1 =
    // hex16(sha256('upstroke-repo-key-v1' NUL canonical common git dir
    // bytes))". The expected value is computed from that sentence here,
    // and for a fixed path it is a literal computed outside this program
    // entirely — a function may not be its own oracle.
    let tree = scratch("repokey");
    let dir = tree.path().join("git-dir");
    fs::create_dir_all(&dir).expect("git dir");
    let canonical = fs::canonicalize(&dir).expect("canonical");
    let mut bytes = b"upstroke-repo-key-v1".to_vec();
    bytes.push(0);
    bytes.extend_from_slice(canonical.as_os_str().as_encoded_bytes());
    let expected: String = format!("{:x}", Sha256::digest(&bytes))
        .chars()
        .take(16)
        .collect();
    assert_eq!(RepoKey::v1(&canonical).as_str(), expected);
    assert_eq!(expected.len(), 16, "hex16 is sixteen hex characters");

    #[cfg(unix)]
    assert_eq!(
        RepoKey::v1(Path::new("/srv/repo/.git")).as_str(),
        "e43114efb48428eb",
        "sha256(b'upstroke-repo-key-v1\\x00/srv/repo/.git')[:16], computed elsewhere"
    );

    // Distinguishing, which is the whole job: two repositories, two keys.
    assert_ne!(
        RepoKey::v1(Path::new("/srv/a/.git")),
        RepoKey::v1(Path::new("/srv/b/.git"))
    );
}

fn git(cwd: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?} failed in {}", cwd.display());
}

#[test]
fn every_worktree_of_one_repository_has_one_repo_key() {
    // A run created in the main checkout and a census run from a linked
    // worktree must not call each other foreign, so the key is taken over
    // the **common** git dir. A linked worktree's own git dir is
    // `<common>/worktrees/<name>`, and this proves the derivation against
    // a real one rather than against the rule that produced it.
    let tree = scratch("worktreekey");
    let root = tree.path();
    let main = root.join("main");
    fs::create_dir_all(&main).expect("main");
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["config", "user.email", "t@example.invalid"]);
    git(&main, &["config", "user.name", "t"]);
    fs::write(main.join("f"), "x").expect("file");
    git(&main, &["add", "f"]);
    git(&main, &["commit", "-q", "-m", "one"]);
    let linked = root.join("linked");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            linked.to_str().expect("utf-8"),
        ],
    );

    let main_git_dir = Workspace::open(&main)
        .expect("main workspace")
        .worktree_git_dir()
        .expect("main git dir");
    let linked_git_dir = Workspace::open(&linked)
        .expect("linked workspace")
        .worktree_git_dir()
        .expect("linked git dir");
    assert_ne!(
        main_git_dir, linked_git_dir,
        "the two worktrees really do have different git dirs, so the \
             common-dir derivation is doing work"
    );
    assert!(
        linked_git_dir.parent().and_then(Path::file_name)
            == Some(std::ffi::OsStr::new("worktrees")),
        "the layout this derivation reads: {}",
        linked_git_dir.display()
    );
    assert_eq!(
        RepoKey::for_repo(&main).expect("main key"),
        RepoKey::for_repo(&linked).expect("linked key"),
        "one repository, one key"
    );
}

// =======================================================================
// The wire the marker and the records are read back off
// =======================================================================

#[test]
fn what_the_funnels_write_is_what_the_packet_says_they_write() {
    // The other direction: the bytes on disk, compared against the
    // independently written payloads above rather than against whatever
    // this build happens to serialize.
    let tree = scratch("wire");
    let root = tree.path();
    let dir = root.join("half");
    fs::create_dir_all(&dir).expect("dir");
    let marker: CreatingMarker =
        serde_json::from_value(marker_json()).expect("the packet's marker");
    stage_marker(&dir, &marker, &mut NoHooks).expect("stage");
    publish_marker(&dir, &mut NoHooks).expect("publish");
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join(MARKER)).expect("read")).expect("json");
    assert_eq!(written, marker_json());

    let owner: OwnerRecord = serde_json::from_value(owner_json()).expect("the packet's owner");
    stage_owner_record(&dir, &owner, &mut NoHooks).expect("stage");
    publish_owner_record(&dir, &mut NoHooks).expect("publish");
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join(OWNER_RECORD)).expect("read")).expect("json");
    assert_eq!(written, owner_json());

    let record: CommitRecord =
        serde_json::from_value(commit_json()).expect("the packet's commit record");
    stage_commit_record(&dir, &record, &mut NoHooks).expect("stage");
    publish_commit_record(&dir, &mut NoHooks).expect("publish");
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join(COMMIT_RECORD)).expect("read")).expect("json");
    assert_eq!(written, commit_json());
}

/// The file-size limit the child of
/// [`a_failed_staging_write_removes_its_staged_file`] stages under, below the
/// staged answer's size, so every staging write fails part-way.
#[cfg(unix)]
const STAGING_WRITE_LIMIT: libc::rlim_t = 16;

/// The child of [`a_failed_staging_write_removes_its_staged_file`]: ignores
/// `SIGXFSZ`, lowers `RLIMIT_FSIZE` below the staged answer's size, and stages
/// one answer three times into the answers directory the parent names. Each
/// staging write fails with `EFBIG`, and each call must say so as an I/O error.
#[cfg(unix)]
#[test]
#[ignore = "spawned as a subprocess by a_failed_staging_write_removes_its_staged_file"]
fn failed_staging_write_child() {
    let answers =
        PathBuf::from(std::env::var_os("UPSTROKE_TEST_ANSWERS_DIR").expect("answers dir"));
    let answer = serde_json::json!({"text": "an answer longer than the file-size limit"});
    let size = serde_json::to_string_pretty(&answer)
        .expect("serializable")
        .len()
        + 1;
    assert!(
        libc::rlim_t::try_from(size).expect("a size") > STAGING_WRITE_LIMIT,
        "the staged answer ({size} bytes) must exceed the limit"
    );

    // SAFETY: `signal` takes a signal number and a disposition by value;
    // `SIG_IGN` installs no handler, so nothing runs on the signal.
    let ignored = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    assert_ne!(
        ignored,
        libc::SIG_ERR,
        "ignoring SIGXFSZ: {}",
        std::io::Error::last_os_error()
    );
    let lowered = libc::rlimit {
        rlim_cur: STAGING_WRITE_LIMIT,
        rlim_max: STAGING_WRITE_LIMIT,
    };
    // SAFETY: `setrlimit` reads one `rlimit` through the pointer and
    // `lowered` is live for the call.
    let narrowed = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &lowered) };
    assert_eq!(
        narrowed,
        0,
        "narrowing RLIMIT_FSIZE to {STAGING_WRITE_LIMIT}: {}",
        std::io::Error::last_os_error()
    );

    for attempt in 1..=3 {
        match stage_answer(&answers, "q-1", &answer, &mut NoHooks) {
            Err(UpstrokeError::Io { .. }) => {}
            other => panic!("attempt {attempt}: the staging write must fail as I/O: {other:?}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn a_failed_staging_write_removes_its_staged_file() {
    let tree = scratch("failed-staging-write");
    let answers = tree.path().join("answers");
    create_dir(&answers).expect("answers");

    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "rundir::tests::failed_staging_write_child",
            "--ignored",
            "--nocapture",
        ])
        .env("UPSTROKE_TEST_ANSWERS_DIR", &answers)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("spawn the staging child");
    assert!(
        output.status.success(),
        "the child's three staging calls each returned an I/O error: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let partials: Vec<String> = fs::read_dir(&answers)
        .expect("list answers")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.ends_with(".partial"))
        .collect();
    assert!(
        partials.is_empty(),
        "a failed staging write removes the staged file it created: {partials:?}"
    );
}

/// Restores a sealed directory's permissions when dropped, so the scratch tree
/// can be reclaimed whether the test passes or an assertion fails. Bound after
/// the tree, so it drops first.
#[cfg(unix)]
struct UnsealOnDrop {
    dir: PathBuf,
    permissions: fs::Permissions,
}

#[cfg(unix)]
impl Drop for UnsealOnDrop {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.dir, self.permissions.clone());
    }
}

/// Stage `answer` in `root/staging`, a directory of its own, to be published
/// as `answers/<qid>.json`, then seal `root/staging` read-only so its entries
/// cannot be removed. Returns the staged answer, its bytes, and the guard that
/// unseals the directory; `None` when this process removes entries of a
/// read-only directory anyway (root, or `CAP_DAC_OVERRIDE`), which a scratch
/// probe in the sealed directory finds out before any assertion is made.
#[cfg(unix)]
fn stage_where_the_staged_name_cannot_be_removed(
    root: &Path,
    answers: &Path,
    answer: &serde_json::Value,
) -> Option<(StagedAnswer, Vec<u8>, UnsealOnDrop)> {
    use std::os::unix::fs::PermissionsExt as _;

    let staging = root.join("staging");
    create_dir(&staging).expect("the staging directory");
    let StagedAnswer { staged, .. } =
        stage_answer(&staging, "q-1", answer, &mut NoHooks).expect("stage");
    let staged_bytes = fs::read(&staged).expect("the staged answer");
    let probe = staging.join("probe");
    fs::write(&probe, b"probe\n").expect("the removal probe");

    let permissions = fs::metadata(&staging)
        .expect("the staging directory's metadata")
        .permissions();
    let unseal = UnsealOnDrop {
        dir: staging.clone(),
        permissions: permissions.clone(),
    };
    fs::set_permissions(&staging, fs::Permissions::from_mode(0o555))
        .expect("seal the staging directory");
    match fs::remove_file(&probe) {
        Err(refused) if refused.kind() == io::ErrorKind::PermissionDenied => {}
        Err(other) => panic!(
            "removing {} failed, but not with a permission error: {other}",
            probe.display()
        ),
        // This process ignores permission bits, as root does: no removal in
        // the sealed directory is refused, so the shape under test cannot be
        // built here. The guard unseals as it drops.
        Ok(()) => return None,
    }
    Some((
        StagedAnswer {
            staged,
            published: answers.join("q-1.json"),
        },
        staged_bytes,
        unseal,
    ))
}

/// A refused answer is still refused when its staged name cannot be removed
/// (`PR385-CLEANUP-MASKS-PUBLICATION`).
///
/// `<qid>.json` already exists, so the link fails with `AlreadyExists` and the
/// outcome is decided: `AlreadyAnswered`, with `<qid>.json` untouched. The
/// removal of the staged name fails afterwards, and must not turn the refusal
/// into an I/O error.
#[cfg(unix)]
#[test]
fn a_refused_answer_is_still_refused_when_its_staged_name_cannot_be_removed() {
    use crate::interaction::AnswerPublication;

    let tree = scratch("answer-refuse-sealed-stage");
    let answers = tree.path().join("answers");
    create_dir(&answers).expect("answers");
    let kept = b"{\n  \"text\": \"answered first\"\n}\n";
    fs::write(answers.join("q-1.json"), kept).expect("the answer published first");
    // Unsealed on drop, before the tree is reclaimed.
    let Some((staged, staged_bytes, _unseal)) = stage_where_the_staged_name_cannot_be_removed(
        tree.path(),
        &answers,
        &serde_json::json!({"text": "refused"}),
    ) else {
        return;
    };
    assert_ne!(
        staged_bytes,
        kept.to_vec(),
        "the two answers must be told apart by their bytes"
    );
    let residue = staged.path().to_path_buf();

    let outcome = publish_answer(staged, &mut NoHooks);
    assert!(
        matches!(outcome, Ok(AnswerPublication::AlreadyAnswered)),
        "the link was refused, so the answer is already answered whatever the cleanup did: \
         {outcome:?}"
    );
    assert_eq!(
        fs::read(answers.join("q-1.json")).expect("the kept answer"),
        kept.to_vec(),
        "<qid>.json keeps the bytes published first"
    );
    assert!(
        residue.is_file(),
        "the staged name that could not be removed stays as `.partial` residue"
    );
}

/// Whatever an operator left at the old fixed staging name `report.json.tmp`
/// — a hard link to a note outside the run directory, a symbolic link, a
/// directory — is left exactly as found, and the report is published beside
/// it: since PR10's round 9 the report is staged inside a directory the
/// write makes for itself (under a name unique to the write and recorded in
/// the private half since round 10, `REPORT_STAGING_PREFIX`; a fixed
/// directory in round 9; a name unique to the write in round 8), so no name
/// that is somebody else's is ever opened, truncated, written through or
/// removed (the round-6 regression lens, P2-1, whose alias round 6 refused
/// by link count; the round-8 one, P2, whose single-link draft round 6
/// removed as the writer's own).
#[test]
fn report_staging_leaves_whatever_is_at_the_old_fixed_name_as_found() {
    let tree = scratch("report-stage-old-name");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public directory");
    let private = root.join("private");
    create_dir(&private).expect("private directory");
    let note = root.join("operator-note.txt");
    fs::write(&note, b"keep me\n").expect("operator note");
    let old_name = public.join("report.json.tmp");
    let payload = serde_json::json!({"outcome": "parked"});

    fs::hard_link(&note, &old_name).expect("an alias at the old fixed name");
    write_report(&public, &private, &payload, &mut NoHooks)
        .expect("the report is published beside it");
    assert_eq!(
        fs::read(&note).expect("operator note"),
        b"keep me\n".to_vec(),
        "the operator's file is byte-identical: nothing staged through the alias"
    );
    assert!(
        old_name.is_file() && public.join(REPORT).is_file(),
        "the alias stands and the report was published"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        assert_eq!(
            fs::metadata(&old_name).expect("the alias").nlink(),
            2,
            "still one of the operator's two names"
        );
    }
    fs::remove_file(&old_name).expect("the operator's alias removed for the next case");

    create_dir(&old_name).expect("a directory at the old fixed name");
    write_report(&public, &private, &payload, &mut NoHooks)
        .expect("the report is published beside it");
    assert!(old_name.is_dir(), "the directory stands");
    fs::remove_dir(&old_name).expect("removed for the next case");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&note, &old_name).expect("a symlink at the old fixed name");
        write_report(&public, &private, &payload, &mut NoHooks)
            .expect("the report is published beside it");
        assert!(
            fs::symlink_metadata(&old_name)
                .expect("the link")
                .file_type()
                .is_symlink(),
            "the link stands, unfollowed"
        );
        assert_eq!(
            fs::read(&note).expect("operator note"),
            b"keep me\n".to_vec()
        );
    }
    assert!(
        report_staging_leftovers(&public, &private)
            .expect("listed")
            .is_empty(),
        "and nothing of the report's own protocol is left staged"
    );
}

/// The round-8 and round-9 regression lenses' recipe: a single-link draft an
/// operator left under a schema-3 run survives the next report write byte for
/// byte, whatever its name — at the old fixed name `report.json.tmp`, which
/// round 6's `clear_stale_staging` read as the writer's own and unlinked; at
/// `report.json.ZZZZZZZZZZZZZZZZZZZZZZZZZZ.tmp`, a name the ULID producer
/// cannot emit and round 8's recogniser accepted and removed; and at a name
/// the producer could have emitted, which no recogniser can tell from the
/// writer's own. Nothing at any name beside the report is this writer's to
/// reason about (`standards/08`: cleanup removes only what the operation can
/// prove it owns, never inferred from a shared filename): the write stages
/// inside a directory it makes for itself and touches nothing else.
#[test]
fn legacy_report_preserves_unowned_staging_name() {
    let tree = scratch("report-unowned-staging-name");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"outcome": "parked"});
    for name in [
        "report.json.tmp",
        "report.json.ZZZZZZZZZZZZZZZZZZZZZZZZZZ.tmp",
        "report.json.01M191Y2PSP8400DBF5QSFFJT3.tmp",
    ] {
        let draft = public.join(name);
        fs::write(&draft, b"operator draft\n").expect("an operator draft at the name");
        write_report(&public, &private, &payload, &mut NoHooks)
            .expect("the report is published beside the draft");
        assert_eq!(
            fs::read(&draft).expect("the operator's draft is still there"),
            b"operator draft\n".to_vec(),
            "an operator's file at `{name}` is not this writer's to remove"
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                &fs::read(public.join(REPORT)).expect("report")
            )
            .expect("json"),
            payload,
            "{name}: and the report was published"
        );
    }
}

/// The round-10 regression and record lenses' recipe: what an operator left
/// under a schema-3 run directory in the report's staging shape survives the
/// next report write byte for byte, whether it is a whole `.report-staging/`
/// (round 9's fixed name, which round 9 removed by its name and type before
/// the write's own exclusive creation — proof of ownership of the
/// replacement, and of nothing that was deleted) or a directory wearing this
/// round's shape, `.report-staging-<ulid>`, that no record of this run's
/// names. Neither is opened, removed or adopted: the write records its own
/// fresh name in the private half, makes its own directory, publishes
/// beside them, and hands the passed-over shapes back by name
/// (`standards/08`: cleanup removes only what the operation can prove it
/// owns, and the proof here is the record, never the name).
#[test]
fn legacy_report_preserves_unowned_staging_directory() {
    let tree = scratch("report-unowned-staging-directory");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"outcome": "parked"});

    let fixed = public.join(".report-staging");
    create_dir(&fixed).expect("an operator's directory at round 9's fixed name");
    let fixed_note = fixed.join("operator-note.txt");
    fs::write(&fixed_note, b"operator draft\n").expect("the operator's note inside it");
    let shaped = public.join("report-staging-shaped");
    let shaped = shaped.with_file_name(".report-staging-01M191Y2PSP8400DBF5QSFFJT3");
    create_dir(&shaped).expect("a directory of this round's shape, with no record naming it");
    let shaped_note = shaped.join(REPORT);
    fs::write(&shaped_note, b"{\"operator\":").expect("whatever it holds");
    assert_eq!(
        unrecorded_report_staging(&public, &private).expect("listed"),
        vec![shaped.clone()],
        "the shaped directory is listed as unrecorded; the fixed-name directory is not of this \
         round's shape at all"
    );

    let passed_over = write_report(&public, &private, &payload, &mut NoHooks)
        .expect("the report is published beside both");
    assert_eq!(
        passed_over,
        vec![shaped.clone()],
        "the write names the shaped directory it passed over, and removes nothing it did not \
         record"
    );
    assert_eq!(
        fs::read(&fixed_note).expect("the operator's note is still there"),
        b"operator draft\n".to_vec(),
        "a directory at round 9's fixed name is not this writer's to remove"
    );
    assert_eq!(
        fs::read(&shaped_note).expect("the shaped directory's file is still there"),
        b"{\"operator\":".to_vec(),
        "a directory of this round's shape that no record names is not this writer's to remove"
    );
    assert!(
        fixed.is_dir() && shaped.is_dir(),
        "both directories stand, as found"
    );
    assert!(
        report_staging_leftovers(&public, &private)
            .expect("listed")
            .is_empty(),
        "nothing of the protocol's own is left: the write's record and directory went with the \
         rename"
    );
    assert_eq!(
        unrecorded_report_staging(&public, &private).expect("listed"),
        vec![shaped.clone()],
        "and the shaped directory is still there to be passed over next time"
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(public.join(REPORT)).expect("report")
        )
        .expect("json"),
        payload,
        "and the report was published"
    );

    #[cfg(unix)]
    {
        let note = root.join("operator-note.txt");
        fs::write(&note, b"keep me\n").expect("operator note");
        let link = public.join(".report-staging-01M191Y2PSP8400DBF5QSFFJT4");
        std::os::unix::fs::symlink(&note, &link).expect("a link wearing the shape");
        let passed_over = write_report(&public, &private, &payload, &mut NoHooks)
            .expect("the report is published beside it");
        assert_eq!(
            passed_over,
            vec![shaped.clone(), link.clone()],
            "a link wearing the shape is passed over by name too, never followed"
        );
        assert!(
            fs::symlink_metadata(&link)
                .expect("the link")
                .file_type()
                .is_symlink()
                && fs::read(&note).expect("operator note") == b"keep me\n".to_vec(),
            "the link and what it names are as found"
        );
    }
}

/// What a report writer that died between its stage and its rename leaves —
/// the record of its staging directory's name in the private half, the
/// directory under the public run directory, and the half-written report
/// inside — is reclaimed by the next write **by the record**: the directory
/// the record names is removed as the run's own tree, then the record, before
/// that write makes its own, under the run lock every writer holds. The
/// leftover is planted through the writer's own record-then-create helper
/// (`plant_report_staging_of_a_dead_writer`), never by hand — a directory
/// planted by hand carries no record and is not the protocol's, which is the
/// contrast the second half of this test draws: a hand-planted directory of
/// the same shape survives the same write byte for byte. A record whose
/// directory is already gone is removed on its own; something that is not a
/// directory standing at a recorded name is left as found and the record
/// removed. Until PR10's round 10 the fixture made the directory by hand at a
/// fixed name and the writer removed whatever directory stood there (the
/// round-10 fix-check and crash lenses, P2).
#[test]
fn a_dead_writers_staged_report_is_reclaimed_by_the_next_write() {
    let tree = scratch("report-dead-writer");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"outcome": "parked"});

    let leftover = plant_report_staging_of_a_dead_writer(&public, &private);
    let staging = leftover
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    let record = report_staging_record(&private);
    assert_eq!(
        report_staging_leftovers(&public, &private).expect("listed"),
        vec![record.clone(), staging.clone(), leftover.clone()],
        "the dead writer's record, the directory it names, and what the directory holds"
    );
    assert_eq!(
        recorded_report_staging(&public, &private).expect("read"),
        Some(staging.clone()),
        "the record names the directory the helper made"
    );
    let by_hand = public.join(".report-staging-01M191Y2PSP8400DBF5QSFFJT3");
    create_dir(&by_hand).expect("a directory of the same shape, planted by hand: no record");
    let by_hand_file = by_hand.join(REPORT);
    fs::write(&by_hand_file, b"{\"operator\":").expect("whatever it holds");
    assert_eq!(
        unrecorded_report_staging(&public, &private).expect("listed"),
        vec![by_hand.clone()],
        "the hand-planted directory is the unrecorded one; the recorded one is not listed here"
    );

    let passed_over =
        write_report(&public, &private, &payload, &mut NoHooks).expect("the report is published");
    assert!(
        !leftover.exists() && !staging.exists() && !record.exists(),
        "the dead writer's directory is reclaimed as the run's own tree, by its record, and the \
         record with it; this write's own record and directory are gone with the rename"
    );
    assert_eq!(
        passed_over,
        vec![by_hand.clone()],
        "the hand-planted directory is passed over by name"
    );
    assert_eq!(
        fs::read(&by_hand_file).expect("the hand-planted directory's file is still there"),
        b"{\"operator\":".to_vec(),
        "a directory no record names survives the write byte for byte"
    );
    assert!(
        report_staging_leftovers(&public, &private)
            .expect("listed")
            .is_empty(),
        "nothing of the protocol is left staged"
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(public.join(REPORT)).expect("report")
        )
        .expect("json"),
        payload,
        "and the published report is the payload, not the stale bytes"
    );
    fs::remove_dir_all(&by_hand).expect("the hand-planted directory removed for the next case");

    // A record whose directory is already gone: removed on its own.
    let leftover = plant_report_staging_of_a_dead_writer(&public, &private);
    let staging = leftover
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    fs::remove_dir_all(&staging).expect("the recorded directory gone before the next write");
    assert_eq!(
        report_staging_leftovers(&public, &private).expect("listed"),
        vec![record.clone()],
        "the record alone is what the protocol left"
    );
    let passed_over =
        write_report(&public, &private, &payload, &mut NoHooks).expect("the report is published");
    assert!(
        passed_over.is_empty() && !record.exists(),
        "a record naming a directory that is gone is removed on its own, and nothing is passed over"
    );

    // Something that is not a directory standing at a recorded name: not
    // what this writer made, left as found, the record removed, and named.
    let leftover = plant_report_staging_of_a_dead_writer(&public, &private);
    let staging = leftover
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    fs::remove_dir_all(&staging).expect("the recorded directory gone");
    fs::write(&staging, b"an operator's file at the recorded name\n").expect("a file at the name");
    let passed_over = write_report(&public, &private, &payload, &mut NoHooks)
        .expect("the report is published beside it");
    assert_eq!(
        (
            passed_over,
            fs::read(&staging).expect("the file stands"),
            record.exists()
        ),
        (
            vec![staging.clone()],
            b"an operator's file at the recorded name\n".to_vec(),
            false
        ),
        "the file is left as found and named, and the record that named the directory is gone"
    );
    fs::remove_file(&staging).expect("removed for the next case");

    write_report(&public, &private, &payload, &mut NoHooks)
        .expect("with nothing left, the write publishes");
    assert!(
        report_staging_leftovers(&public, &private)
            .expect("listed")
            .is_empty()
            && unrecorded_report_staging(&public, &private)
                .expect("listed")
                .is_empty()
            && public.join(REPORT).is_file()
    );
}

/// `PR10-RECLAIM-RECORD-DROPPED-BEFORE-DURABLE-DELETION`, the round-11 crash
/// lens's recipe, committed from the witness Gate 5 ran at `caf6bed0`, where it
/// failed: a dead writer left directory A and the record naming it; the next
/// write reclaims A, publishes the record of its own directory B in the private
/// half, makes B and dies at the staged file's barrier, before the publication's
/// barrier on the public directory; then a power loss undoes every change to the
/// public directory that no barrier made durable, while B's record, synced in
/// the private half, survives; then the retry. Until the fix the reclaim removed
/// A's record before any barrier on the public directory, so the loss restored A
/// with the record naming it already replaced, and the retry passed A over as
/// unrecorded for good. What the loss undoes is read off the faulted write's
/// own ledger rather than assumed. A's deletion survives only if a
/// `SyncedDirectory` record of the public directory carries A observed absent,
/// which is a barrier that held after the deletion (`sync_dir_observing`). B,
/// whose creation no later barrier made durable, is discarded. The gate's copy
/// restored A unconditionally, which after the fix models a loss undoing a
/// synced deletion and fails there as it failed before (the Gate 5 report's
/// review, round 2). This test's first model took any `SyncedDirectory` of the
/// public directory as proof, which a barrier moved ahead of the deletion writes
/// just the same. It passed under that mutation, the weakness that review's
/// round 3 found in the gate's corrected witness.
#[test]
fn a_reclaimed_report_stage_remains_reclaimable_after_power_loss() {
    let tree = scratch("report-power-loss-reclaim");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"outcome": "parked"});

    let leftover_a = plant_report_staging_of_a_dead_writer(&public, &private);
    let staging_a = leftover_a
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    let record = report_staging_record(&private);
    let a_bytes = fs::read(&leftover_a).expect("A's staged file");
    assert_eq!(
        recorded_report_staging(&public, &private).expect("read"),
        Some(staging_a.clone()),
        "premise: the record names A"
    );

    let mut hooks = HarnessHooks::default().recording_durability();
    let ledger = hooks.ledger();
    let fault = util::fail_file_barriers_within(&public);
    write_report(&public, &private, &payload, &mut hooks)
        .expect_err("the staged report's file barrier is refused");
    drop(fault);
    let staging_b = recorded_report_staging(&public, &private)
        .expect("read")
        .expect("record(B) was published before the fault");
    assert_ne!(staging_b, staging_a, "B is a fresh name");
    assert!(
        !staging_a.exists(),
        "A was removed before record(B) was published"
    );

    let records = ledger.records();
    let a_deletion_durable = records.iter().any(|entry| {
        entry.step == DurableStep::SyncedDirectory
            && entry.path == public
            && entry
                .entry
                .as_ref()
                .is_some_and(|seen| seen.path == staging_a && !seen.present)
    });
    let b_created = records
        .iter()
        .position(|entry| entry.step == DurableStep::DirectoryCreated && entry.path == staging_b)
        .expect("B's creation is recorded");
    assert!(
        records
            .iter()
            .skip(b_created)
            .all(|entry| !(entry.step == DurableStep::SyncedDirectory && entry.path == public)),
        "premise: no barrier of the public directory followed B's creation: {:?}",
        ledger.steps()
    );
    if !a_deletion_durable {
        fs::create_dir(&staging_a).expect("A restored");
        fs::write(&leftover_a, &a_bytes).expect("A's file restored");
    }
    if staging_b.exists() {
        fs::remove_dir_all(&staging_b).expect("B discarded");
    }
    assert!(record.is_file(), "record(B) survives in the private half");

    let passed_over =
        write_report(&public, &private, &payload, &mut NoHooks).expect("the retry publishes");
    assert!(
        !staging_a.exists(),
        "the old directory A, restored by the loss, is reclaimed by the retry"
    );
    assert!(
        passed_over.is_empty(),
        "nothing of the run's own making is passed over"
    );
}

/// The record outlives the public deletion it names when the public
/// directory's barrier is refused (`util::fail_barriers_at`), on each arm of the
/// reclaim and on the publication.
///
/// - A reclaim that removed a dead writer's directory A stops at its barrier
///   with the record still naming A.
/// - So does the next write, which finds A already gone and still takes the
///   barrier before the record goes, since an absent name is not proof that its
///   deletion reached one (#289's fix-check lens, round 1: with the barrier
///   inside the directory-present arm alone, the first attempt stopped and the
///   second dropped the record).
/// - So does a reclaim that finds something other than a directory at the
///   recorded name, which it leaves as found.
/// - A publication that renamed its report up and removed its emptied
///   directory B stops at its barrier with the record still naming B.
/// - The fresh branch of terminal finalization (`sync_report_dir`), the
///   reclaim's other caller, stops the same way on the directory it removed, on
///   the name found gone and on a file at the name. The Gate 5 report's review,
///   round 4, moved the reclaim's barrier after `begin_report_staging` in
///   `write_report` alone. That left this caller retiring the record before any
///   barrier, and no test that drives this caller failed.
///
/// Every deletion a loss undoes is therefore still recorded, and with the
/// barrier holding the next write reclaims by that record. Until the fix the
/// reclaim removed the record before any barrier and the publication before its
/// own, so a refused barrier left no record at all
/// (`PR10-RECLAIM-RECORD-DROPPED-BEFORE-DURABLE-DELETION`). The order removal,
/// barrier, record is what this holds: each of these fails here — the record
/// removed ahead of the barrier, the barrier's error discarded, the barrier
/// taken ahead of the removal, or the barrier confined to one arm.
#[test]
fn a_refused_public_barrier_leaves_the_record_of_the_staging_directory_it_removed() {
    let tree = scratch("report-refused-public-barrier");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"outcome": "parked"});
    let record = report_staging_record(&private);

    let leftover_a = plant_report_staging_of_a_dead_writer(&public, &private);
    let staging_a = leftover_a
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    let a_bytes = fs::read(&leftover_a).expect("A's staged file");
    {
        let _fault = util::fail_barriers_at(&public);
        for attempt in [
            "the reclaim that removed A",
            "the next write, which finds A already gone",
        ] {
            let error = write_report(&public, &private, &payload, &mut NoHooks)
                .expect_err("the reclaim's barrier is refused");
            assert!(
                error.to_string().contains("injected barrier fault"),
                "{attempt}: the failure is the barrier's, by name: {error}"
            );
            assert_eq!(
                (
                    staging_a.exists(),
                    recorded_report_staging(&public, &private).expect("read"),
                    public.join(REPORT).exists()
                ),
                (false, Some(staging_a.clone()), false),
                "{attempt}: stopped at the barrier with the record still naming A, before any \
                 directory of its own or any report"
            );
        }
    }
    fs::create_dir(&staging_a).expect("a loss undoes A's unsynced deletion");
    fs::write(&leftover_a, &a_bytes).expect("and restores its file");
    let passed_over = write_report(&public, &private, &payload, &mut NoHooks)
        .expect("with the barrier holding, published");
    assert!(
        passed_over.is_empty() && !staging_a.exists() && !record.exists(),
        "A is reclaimed by the record that outlived its deletion, and nothing is passed over"
    );

    {
        let _fault = util::fail_barriers_at(&public);
        let error = write_report(&public, &private, &payload, &mut NoHooks)
            .expect_err("the publication's barrier is refused");
        assert!(
            error.to_string().contains("injected barrier fault"),
            "the failure is the barrier's, by name: {error}"
        );
    }
    let staging_b = recorded_report_staging(&public, &private)
        .expect("read")
        .expect("the record still names the publication's own staging directory");
    assert!(
        !staging_b.exists() && public.join(REPORT).is_file(),
        "which the publication emptied by the rename and removed before its refused barrier"
    );
    let passed_over = write_report(&public, &private, &payload, &mut NoHooks)
        .expect("with the barrier holding, published");
    assert!(
        passed_over.is_empty()
            && !record.exists()
            && report_staging_leftovers(&public, &private)
                .expect("listed")
                .is_empty(),
        "the record of the removed directory is reclaimed, and nothing is passed over"
    );

    let leftover_d = plant_report_staging_of_a_dead_writer(&public, &private);
    let staging_d = leftover_d
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    {
        let _fault = util::fail_barriers_at(&public);
        for attempt in [
            "the fresh branch's reclaim that removed D",
            "the fresh branch again, which finds D already gone",
        ] {
            let error = sync_report_dir(&public, &private, &mut NoHooks)
                .expect_err("the fresh branch's reclaim barrier is refused");
            assert!(
                error.to_string().contains("injected barrier fault"),
                "{attempt}: the failure is the barrier's, by name: {error}"
            );
            assert_eq!(
                (
                    staging_d.exists(),
                    recorded_report_staging(&public, &private).expect("read")
                ),
                (false, Some(staging_d.clone())),
                "{attempt}: stopped at the barrier with the record still naming D"
            );
        }
    }
    let passed_over = sync_report_dir(&public, &private, &mut NoHooks)
        .expect("with the barrier holding, the fresh branch reclaims");
    assert!(
        passed_over.is_empty() && !record.exists(),
        "the fresh branch reclaims by the record that outlived D's deletion, and passes nothing over"
    );

    let leftover_e = plant_report_staging_of_a_dead_writer(&public, &private);
    let staging_e = leftover_e
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    fs::remove_dir_all(&staging_e).expect("the recorded directory gone");
    fs::write(&staging_e, b"an operator's file at the recorded name\n")
        .expect("a file at the recorded name");
    {
        let _fault = util::fail_barriers_at(&public);
        let error = sync_report_dir(&public, &private, &mut NoHooks)
            .expect_err("the fresh branch's barrier ahead of the record's removal is refused");
        assert!(
            error.to_string().contains("injected barrier fault"),
            "the failure is the barrier's, by name: {error}"
        );
    }
    assert_eq!(
        (
            recorded_report_staging(&public, &private).expect("read"),
            fs::read(&staging_e).expect("the file stands")
        ),
        (
            Some(staging_e.clone()),
            b"an operator's file at the recorded name\n".to_vec()
        ),
        "on the fresh branch too, with something other than a directory at the recorded name, the \
         record still names it after the refused barrier, and the file is as found"
    );
    let passed_over = sync_report_dir(&public, &private, &mut NoHooks)
        .expect("with the barrier holding, the fresh branch reclaims");
    assert_eq!(
        (passed_over, record.exists()),
        (vec![staging_e.clone()], false),
        "the fresh branch retires the record once the barrier holds, and passes the file over by name"
    );
    fs::remove_file(&staging_e).expect("removed for the next case");

    let leftover_c = plant_report_staging_of_a_dead_writer(&public, &private);
    let staging_c = leftover_c
        .parent()
        .expect("the staged file is inside the staging directory")
        .to_path_buf();
    fs::remove_dir_all(&staging_c).expect("the recorded directory gone");
    fs::write(&staging_c, b"an operator's file at the recorded name\n")
        .expect("a file at the recorded name");
    {
        let _fault = util::fail_barriers_at(&public);
        let error = write_report(&public, &private, &payload, &mut NoHooks)
            .expect_err("the barrier ahead of the record's removal is refused");
        assert!(
            error.to_string().contains("injected barrier fault"),
            "the failure is the barrier's, by name: {error}"
        );
    }
    assert_eq!(
        (
            recorded_report_staging(&public, &private).expect("read"),
            fs::read(&staging_c).expect("the file stands")
        ),
        (
            Some(staging_c.clone()),
            b"an operator's file at the recorded name\n".to_vec()
        ),
        "with something other than a directory at the recorded name, the record still names it \
         after the refused barrier, and the file is as found"
    );
    let passed_over = write_report(&public, &private, &payload, &mut NoHooks)
        .expect("with the barrier holding, published");
    assert_eq!(
        (passed_over, record.exists()),
        (vec![staging_c.clone()], false),
        "the record goes once the barrier holds, and the file at its name is passed over by name"
    );
}

/// The moved payload writers keep the **legacy byte shape**
/// (`PR5-RUNDIR-058`).
///
/// `production_effect`: "shared primitives move behind funnels
/// behavior-neutrally". Every consumer of these three parses the JSON back,
/// so indentation and the final newline were unobserved and switching
/// `report.json` and a question payload from the moved pretty writer to a
/// compact `serde_json::to_vec` changed nothing any test could see. The
/// expected bytes are written out here rather than produced by calling the
/// writer, so this is a golden file rather than a round trip — a round trip
/// is satisfied by any serializer at all.
#[test]
fn the_payload_writers_keep_their_exact_legacy_bytes() {
    let tree = scratch("golden-bytes");
    let root = tree.path();
    let public = root.join("public");
    let questions = public.join("questions");
    create_dir(&questions).expect("questions");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"kind": "choice", "options": ["a", "b"]});
    let expected = "{\n  \"kind\": \"choice\",\n  \"options\": [\n    \"a\",\n    \"b\"\n  ]\n}\n";

    write_report(&public, &private, &payload, &mut NoHooks).expect("report");
    assert_eq!(
        fs::read_to_string(public.join("report.json")).expect("report.json"),
        expected,
        "report.json is pretty-printed with two-space indentation and ends in a newline"
    );
    // The v0.1 coordinator publishes through this writer (`drain_and_report`,
    // schema 3), and until PR10's round 3 it was a plain `fs::write`, which
    // keeps the mode of the file it truncates. The staged publication creates
    // a fresh file at the umask default, so a report an operator had made
    // private was reopened as `0644` on the next write (the round-4
    // regression lens, P2-1): the existing report's permissions are copied
    // onto the staged file before it is synced and renamed.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let path = public.join("report.json");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("make it private");
        write_report(&public, &private, &payload, &mut NoHooks).expect("report again");
        assert_eq!(
            fs::metadata(&path)
                .expect("report metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "a rewritten report keeps the mode the existing one had, as `fs::write` did"
        );
        assert_eq!(
            fs::read_to_string(&path).expect("report.json"),
            expected,
            "with the same bytes"
        );
    }

    write_question_payload(&questions, "q-1", &payload, &mut NoHooks).expect("question");
    assert_eq!(
        fs::read_to_string(questions.join("q-1.json")).expect("q-1.json"),
        expected,
        "and a question payload is written the same way"
    );

    // The plan is a byte pass-through — it is handed bytes that are already
    // serialized and normalized — so its golden property is that nothing
    // touches them at all, trailing newline included.
    let normalized = b"{\"tasks\":[]}";
    write_plan(&public, normalized, &mut NoHooks).expect("plan");
    assert_eq!(
        fs::read(public.join(PLAN)).expect("plan.json"),
        normalized,
        "the plan's exact bytes reach disk unaltered"
    );
}

/// The report's group survives its rewrite, as it did under `fs::write`.
///
/// A schema-3 run parks; the operator gives `report.json` a group and the
/// mode `0640` so that group can read it; the run resumes and the report is
/// written again. Until PR10's round 7 the staged publication replaced it
/// with a file in the writer's primary group (the round-7 regression lens,
/// P2): the group the operator chose lost the report and the writer's group
/// gained it. The group is read back with `MetadataExt::gid` before and
/// after, and the mode with it. The group is a supplementary group of this
/// process — a user in two groups is what the case needs, so where the
/// process has no second group the test says so and stops; on CI's runners
/// and on the build box the user has several. The `EPERM` arm — a group the
/// process is not in — cannot be set up without privilege and is reasoned in
/// `keep_group`'s doc, not driven here. What this observes, and no more:
/// the `Staged` ledger entry's mode at the file's creation (`0600`, the
/// group bits withheld); the `GroupGiven` entry's two modes, read by `fstat`
/// on the descriptor in the statement immediately before the `fchown` and in
/// the statement immediately after it, both without group bits — so a
/// widening anywhere before the first read is in the first, a widening
/// between the two is in the second, and the recipe "a `chmod` to the full
/// mode immediately before the `fchown`" has no line to land on that the
/// record does not show (the round-8 fix-check lens, P1: until round 8 the
/// test read the creation and the publication and nothing between; the
/// round-9 one, P1: round 8's record was a `stat` of the path in the
/// statement before the `fchown`, and a `chmod` inserted after the record
/// and before the syscall passed it) — and the published file's group and
/// mode. What the two reads bracket is the syscall itself; nothing a program
/// observes reaches inside it, and no other instant is claimed.
#[cfg(unix)]
#[test]
fn rewriting_report_preserves_its_group() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let tree = scratch("report-group");
    let root = tree.path();
    let public = root.join("public");
    create_dir(&public).expect("public");
    let private = root.join("private");
    create_dir(&private).expect("private");
    let payload = serde_json::json!({"run_id": "01GROUP", "outcome": "parked"});
    let path = public.join(REPORT);
    write_report(&public, &private, &payload, &mut NoHooks).expect("the first report");
    let primary = fs::metadata(&path).expect("report metadata").gid();

    // SAFETY: `getgroups` with a null list and a count of zero answers how
    // many supplementary groups the process has and writes nothing; the
    // second call is handed a buffer of exactly that many entries, which it
    // fills up to the count it returns.
    let count = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
    assert!(count >= 0, "getgroups answers the group count");
    let mut groups = vec![0 as libc::gid_t; usize::try_from(count).expect("a small count")];
    let filled = unsafe { libc::getgroups(count, groups.as_mut_ptr()) };
    assert!(filled >= 0, "getgroups fills the list");
    groups.truncate(usize::try_from(filled).expect("a small count"));
    let Some(other) = groups.iter().copied().find(|gid| *gid != primary) else {
        println!(
            "skipped: this process belongs to no group but {primary}, and the case needs a \
             second one ({groups:?})"
        );
        return;
    };

    std::os::unix::fs::chown(&path, None, Some(other)).expect("give the report the other group");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("group-readable");
    let before = fs::metadata(&path).expect("report metadata");
    assert_eq!(
        before.gid(),
        other,
        "premise: the report belongs to the other group"
    );

    let mut hooks = HarnessHooks::default().recording_durability();
    let ledger = hooks.ledger();
    write_report(&public, &private, &payload, &mut hooks).expect("the report, written again");
    let after = fs::metadata(&path).expect("report metadata");
    assert_eq!(
        after.gid(),
        before.gid(),
        "a rewritten report keeps the group the existing one had, as `fs::write` did"
    );
    assert_eq!(
        after.permissions().mode() & 0o777,
        0o640,
        "and the mode that lets that group read it"
    );
    let staged: Vec<_> = ledger
        .records()
        .into_iter()
        .filter(|record| {
            record.step == DurableStep::Staged && is_staged_report(&record.path, &public)
        })
        .collect();
    assert_eq!(
        staged.iter().map(|record| record.mode).collect::<Vec<_>>(),
        vec![Some(0o600)],
        "the staged file was created without the group bits"
    );
    let given: Vec<_> = ledger
        .records()
        .into_iter()
        .filter(|record| record.step == DurableStep::GroupGiven)
        .collect();
    assert_eq!(
        given
            .iter()
            .map(|record| record.path.as_path())
            .collect::<Vec<_>>(),
        vec![staged[0].path.as_path()],
        "the group was given once, at the staged file"
    );
    assert_eq!(
        given[0].mode.map(|mode| mode & 0o070),
        Some(0),
        "at the instant before the `fchown`, read by `fstat` on the descriptor in the statement \
         before it, the file carried no group bits: {:o}",
        given[0].mode.unwrap_or(0)
    );
    assert_eq!(
        given[0].mode_after.map(|mode| mode & 0o070),
        Some(0),
        "and at the instant after it, read the same way in the statement after it, still none — \
         a widening between the two reads is a widening the record shows: {:o}",
        given[0].mode_after.unwrap_or(0)
    );
    assert_eq!(
        ledger
            .records_for(&staged[0].path)
            .into_iter()
            .map(|record| record.step)
            .collect::<Vec<_>>(),
        vec![
            DurableStep::Staged,
            DurableStep::GroupGiven,
            DurableStep::SyncedFile
        ],
        "created without the group bits, given its group, then synced — the group bits arrive \
         with `settle_mode`, between the second and the third"
    );
    assert!(
        report_staging_leftovers(&public, &private)
            .expect("listed")
            .is_empty(),
        "the staged file was renamed onto its name"
    );
}

// =======================================================================
// What `status` says about a husk id
// =======================================================================

#[test]
fn a_husk_id_reports_as_one_of_the_three_things_it_can_be() {
    // `startup_census`: status "asked explicitly for a husk id, reports an
    // unstarted husk that the next write command reclaims, a retained husk
    // with its reason and locator, or a possibly committed run whose
    // public log has no valid committed first line".
    let unstarted = BoundHusk::new("statusunstarted");
    fs::create_dir_all(unstarted.public()).expect("public");
    let report = husk_report(
        &unstarted.repo,
        BOUND_RUN,
        &unstarted.repo_key,
        &unstarted.private_root,
    );
    assert!(
        matches!(report.disposition, HuskDisposition::Unstarted(_)),
        "{:?}",
        report.disposition
    );
    assert!(report.disposition.describe().contains("unstarted"));
    assert!(report.locator.is_none(), "a bare husk records no locator");

    let retained = BoundHusk::new("statusretained");
    retained.publish();
    write(&retained.private.join(OWNER_RECORD), b"{ not json");
    let report = husk_report(
        &retained.repo,
        BOUND_RUN,
        &retained.repo_key,
        &retained.private_root,
    );
    assert!(report.disposition.describe().starts_with("a retained husk"));
    assert_eq!(report.locator.as_deref(), Some(retained.private.as_path()));

    let committed = BoundHusk::new("statuspossibly");
    committed.publish();
    write(&committed.private.join(COMMIT_RECORD), b"{}");
    let report = husk_report(
        &committed.repo,
        BOUND_RUN,
        &committed.repo_key,
        &committed.private_root,
    );
    assert!(
        report.disposition.describe().contains("possibly committed"),
        "{}",
        report.disposition.describe()
    );
    assert!(
        report.disposition.describe().contains("nothing is deleted"),
        "and says so"
    );

    // The three sentences are three sentences.
    let mut said: Vec<String> = [&unstarted, &retained, &committed]
        .iter()
        .map(|husk| {
            husk_report(&husk.repo, BOUND_RUN, &husk.repo_key, &husk.private_root)
                .disposition
                .describe()
        })
        .collect();
    said.sort();
    said.dedup();
    assert_eq!(said.len(), 3, "each of the three reads differently");
}

#[test]
fn an_ambiguous_husk_prefix_is_not_reported_as_one_husk() {
    let tree = scratch("ambiguoushusk");
    let repo = tree.path().join("repo");
    for husk in ["01HUSKA", "01HUSKB"] {
        fs::create_dir_all(runs_root(&repo).join(husk)).expect("husk");
    }
    let error = resolve_run_id(&repo, "01HUSK").expect_err("no committed run");
    assert!(
        !error.to_string().contains("never recorded a committed"),
        "two husks match, so naming one of them would be a guess: {error}"
    );
}

// =======================================================================
// A public husk's entries, by the names the directory holds
// =======================================================================

/// A public husk holding an entry whose name is not valid UTF-8 is reclaimed
/// whole: `remove_public_husk` returns `Ok` and the directory is gone
/// (`SWEEP-NAMES-005`).
///
/// `read_dir_names` handed the removal each name through `to_string_lossy`, so
/// `a\xffb` came back as `a\u{FFFD}b`, `public.join` named a path that does not
/// exist, and the removal stopped on its `NotFound` with the husk still
/// standing. With that conversion restored, this test fails on exactly that
/// error.
///
/// Linux only, because the name is spelt as bytes (`OsStrExt::from_bytes`) and
/// the filesystems this project builds and tests on there accept it. A
/// filesystem that holds only UTF-8 names refuses to create the entry, as APFS
/// does with `EILSEQ` under macOS's temporary directory, and no husk on it can
/// hold the name this defect needs. A refusal therefore fails the test with a
/// diagnostic saying so, rather than letting it pass having asserted nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_public_husk_holding_a_name_that_is_not_utf8_is_reclaimed() {
    use std::os::unix::ffi::OsStrExt as _;

    let tree = scratch("husknotutf8");
    let public = tree.path().join("01HUSKNOTUTF8");
    fs::create_dir_all(&public).expect("the public husk");
    fs::write(public.join(MARKER), b"{}").expect("the husk's marker");
    let name = std::ffi::OsStr::from_bytes(b"a\xffb");
    assert!(
        name.to_str().is_none(),
        "the witness's entry name is not valid UTF-8"
    );
    if let Err(refused) = fs::write(public.join(name), b"run-scoped content") {
        panic!(
            "the filesystem under {} refused an entry whose name is not valid UTF-8 \
             ({refused}); this test needs one that accepts such names",
            public.display()
        );
    }

    remove_public_husk(&public, &mut NoHooks)
        .expect("a husk holding a name that is not valid UTF-8 is reclaimed");
    assert!(
        matches!(
            fs::symlink_metadata(&public),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        ),
        "the public husk is gone: {}",
        public.display()
    );
}

/// A public directory that cannot be listed is **retained**, never answered
/// as a bare husk with nothing bound (`SWEEP-CLASSIFY-009`).
///
/// The finding's husk: a committed run's public directory holding
/// `events.jsonl` and no marker, whose listing fails. `read_dir_names`
/// answered every failure with an empty list, `unbound_shape` read that as
/// `NothingBound(Bare)` -- the answer that authorises `remove_public_husk`,
/// which lists the directory again and, once the failure has passed, deletes
/// the event log. Here the failure is the directory's read permission removed,
/// so listing it is refused with `PermissionDenied`, and the proof has to
/// answer `public-dir-unreadable`. With the fold restored, this test fails on
/// exactly that `NothingBound(Bare)`. The removal is then asked too, and has to
/// return the listing's failure with the event log still in place.
///
/// Linux only, as the neighbouring non-UTF-8 test is: a mode bit is how an
/// unlistable directory is built without privilege. A process that ignores
/// mode bits, as root does, lists the directory anyway; the test checks for
/// that before asking the proof and fails with a diagnostic, rather than
/// passing having shown nothing. The permission is given back by a guard
/// declared after the scratch tree, so it drops first, on a panic as on a
/// normal return, and the tree can be reclaimed.
#[cfg(target_os = "linux")]
#[test]
fn a_public_directory_that_cannot_be_listed_is_retained() {
    use std::os::unix::fs::PermissionsExt as _;

    /// Gives `path` back the permissions it had. A failed restore is left to
    /// surface where it matters: the scratch tree's reclaim, which needs the
    /// permission back, then fails and reports it.
    struct Restore {
        path: PathBuf,
        permissions: fs::Permissions,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.path, self.permissions.clone());
        }
    }

    let tree = scratch("unlistablehusk");
    let public = public_dir(&tree.path().join("repo"), "01UNLISTABLEHUSK0000000000");
    fs::create_dir_all(&public).expect("the public directory");
    write(&public.join(EVENT_LOG), b"a committed run's event log");
    assert!(!public.join(MARKER).exists(), "the husk has no marker");

    let permissions = fs::metadata(&public)
        .expect("the public directory's permissions")
        .permissions();
    let _restore = Restore {
        path: public.clone(),
        permissions: permissions.clone(),
    };
    fs::set_permissions(
        &public,
        fs::Permissions::from_mode(permissions.mode() & !0o444),
    )
    .expect("remove the public directory's read permission");
    match fs::read_dir(&public) {
        Err(refused) if refused.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(other) => panic!(
            "listing {} failed, but not with a permission error: {other}",
            public.display()
        ),
        Ok(_) => panic!(
            "{} still lists with its read permission removed: this process ignores \
             permission bits, as root does, so this test cannot show anything; run it as an \
             unprivileged user",
            public.display()
        ),
    }

    match prove_private_half_ownership(
        &public,
        &RepoKey::v1(&tree.path().join("git-dir")),
        &tree.path().join("private"),
    ) {
        PrivateHalfOwnership::Retained(reason) => assert_eq!(
            reason.kind(),
            "public-dir-unreadable",
            "a listing refused for permission is retained as unreadable: {reason}"
        ),
        PrivateHalfOwnership::NothingBound(shape) => panic!(
            "a public directory that could not be listed answered NothingBound({shape:?}); only \
             a retained answer keeps the census from reclaiming it, events.jsonl and all"
        ),
        PrivateHalfOwnership::Proven(proof) => panic!(
            "a public directory that could not be listed answered Proven({proof:?}); only a \
             retained answer keeps the census from reclaiming it, events.jsonl and all"
        ),
    }

    let error = remove_public_husk(&public, &mut NoHooks)
        .expect_err("a removal that cannot list the directory reports it");
    assert!(
        matches!(
            &error,
            UpstrokeError::Io { path, source }
                if path == &public && source.kind() == std::io::ErrorKind::PermissionDenied
        ),
        "the removal returns the listing's own failure, for the public path: {error}"
    );
    assert!(
        public.join(EVENT_LOG).is_file(),
        "and it removed nothing: the event log is still there"
    );
}

/// A real directory whose listing fails **after it opened** is retained, and
/// the retained answer's `detail` is the filesystem's own error, without the
/// directory's path (`SWEEP-CLASSIFY-009`).
///
/// The finding's husk again: `events.jsonl` and no marker. The listing fault
/// fails the read after the first entry, through the `read_dir_names` that
/// both the proof and the removal list with. The test above hands
/// `collect_entry_names` a built iterator, so it passes with the fault dropped
/// at the real listing; this one does not. A `.flatten()` that drops the
/// failed entry answers `Retained(MarkerlessWithContent)` here and lets the
/// removal delete the event log; a failure folded into an empty list answers
/// `NothingBound(Bare)`. And a `detail` taken from the crate error's text,
/// `failed to read <path>: …`, names the directory twice in the report. The
/// fault is disarmed by its guard, on a panic as on a normal return.
#[test]
fn a_listing_that_fails_after_it_opened_retains_the_public_directory() {
    let tree = scratch("midlistinghusk");
    let public = public_dir(&tree.path().join("repo"), "01MIDLISTINGHUSK0000000000");
    fs::create_dir_all(&public).expect("the public directory");
    write(&public.join(EVENT_LOG), b"a committed run's event log");
    assert!(!public.join(MARKER).exists(), "the husk has no marker");
    let _fault = listing_fault::ListingFault::arm(&public, std::io::ErrorKind::Other);

    match prove_private_half_ownership(
        &public,
        &RepoKey::v1(&tree.path().join("git-dir")),
        &tree.path().join("private"),
    ) {
        PrivateHalfOwnership::Retained(RetainReason::PublicDirUnreadable { detail }) => {
            assert!(
                !detail.contains(&*public.to_string_lossy()),
                "the detail is the filesystem's own error, without the directory's path: {detail}"
            );
            assert_eq!(
                detail,
                listing_fault::FAILURE,
                "the detail is the listing's own failure, as the filesystem gave it"
            );
        }
        PrivateHalfOwnership::Retained(reason) => panic!(
            "a public directory whose listing failed after it opened was retained as {}, not \
             public-dir-unreadable: {reason}",
            reason.kind()
        ),
        PrivateHalfOwnership::NothingBound(shape) => panic!(
            "a public directory whose listing failed after it opened answered \
             NothingBound({shape:?}); only a retained answer keeps the census from reclaiming \
             it, events.jsonl and all"
        ),
        PrivateHalfOwnership::Proven(proof) => panic!(
            "a public directory whose listing failed after it opened answered Proven({proof:?}); \
             only a retained answer keeps the census from reclaiming it, events.jsonl and all"
        ),
    }

    let error = remove_public_husk(&public, &mut NoHooks)
        .expect_err("a removal whose listing fails after it opened reports it");
    assert!(
        matches!(
            &error,
            UpstrokeError::Io { path, source }
                if path == &public && source.kind() == std::io::ErrorKind::Other
        ),
        "the removal returns the listing's own failure, for the public path: {error}"
    );
    assert!(
        public.join(EVENT_LOG).is_file(),
        "and it removed nothing: the event log is still there"
    );
}
