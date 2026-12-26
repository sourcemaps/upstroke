#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{Scratch, readiness, readiness_producer};

#[test]
fn a_live_but_silent_producer_ends_the_wait_at_the_bound() {
    const BOUND: Duration = Duration::from_millis(250);
    let scratch = Scratch::new("silent");
    let signal = scratch.join("signal");

    let mut producer = readiness_producer("silent", Some(&signal), Stdio::null());
    let started = crate::util::test_ambient::instant_now();
    let waited = readiness::await_signal(&signal, producer.child(), BOUND);
    let elapsed = started.elapsed();
    match waited {
        readiness::Waited::TimedOut(reported) => assert_eq!(reported, BOUND),
        other => panic!("a live silent producer must time the wait out, not give {other:?}"),
    }
    assert!(
        elapsed >= BOUND,
        "the wait ended before its own bound: {elapsed:?}"
    );
    assert!(
        producer.alive(),
        "the producer must still be running: a wait that only ever ends once its producer \
         has died is not bounding the live-silent case at all"
    );
    drop(producer);

    let mut producer = readiness_producer("silent", None, Stdio::piped());
    let started = crate::util::test_ambient::instant_now();
    let waited = producer.await_line("held", BOUND);
    let elapsed = started.elapsed();
    match waited {
        readiness::Waited::TimedOut(reported) => assert_eq!(reported, BOUND),
        other => panic!("a live silent producer must time the wait out, not give {other:?}"),
    }
    assert!(
        elapsed >= BOUND,
        "the wait ended before its own bound: {elapsed:?}"
    );
    assert!(
        producer.alive(),
        "the producer is still holding the pipe open, which is the case a deadline checked \
         after `read_line` returns can never reach"
    );
}

#[test]
fn a_flooding_producer_is_stopped_by_the_output_allowance() {
    const GENEROUS: Duration = Duration::from_secs(30);
    let mut producer = readiness_producer("noise", None, Stdio::piped());
    let started = crate::util::test_ambient::instant_now();
    let waited = producer.await_line("held", GENEROUS);
    let elapsed = started.elapsed();
    match waited {
        readiness::Waited::Torn(why) => assert!(
            why.contains("output allowance"),
            "the allowance must be what it names: {why}"
        ),
        other => {
            panic!("a flooding producer must be stopped by the output allowance, not by {other:?}")
        }
    }
    assert!(
        elapsed < GENEROUS,
        "the allowance ended the wait, not the deadline: {elapsed:?}"
    );
}

#[test]
fn a_dead_producer_ends_the_wait_without_spending_the_bound() {
    const BOUND: Duration = Duration::from_secs(300);
    let scratch = Scratch::new("dead");
    let signal = scratch.join("signal");

    let mut producer = readiness_producer("dead", Some(&signal), Stdio::null());
    let started = crate::util::test_ambient::instant_now();
    let waited = readiness::await_signal(&signal, producer.child(), BOUND);
    let elapsed = started.elapsed();
    match waited {
        readiness::Waited::ProducerGone(why) => assert!(
            why.contains("without publishing"),
            "the report must name the death, not the clock: {why}"
        ),
        other => panic!("a producer that exited without publishing is not {other:?}"),
    }
    assert!(
        elapsed < BOUND,
        "the wait spent its whole bound: {elapsed:?}"
    );
    drop(producer);

    let mut producer = readiness_producer("dead", None, Stdio::piped());
    let started = crate::util::test_ambient::instant_now();
    let waited = producer.await_line("held", BOUND);
    let elapsed = started.elapsed();
    match waited {
        readiness::Waited::ProducerGone(why) => assert!(
            why.contains("closed its channel"),
            "a closed channel is the pipe's own fast path: {why}"
        ),
        other => panic!("a producer that closed its channel is not {other:?}"),
    }
    assert!(
        elapsed < BOUND,
        "the wait spent its whole bound: {elapsed:?}"
    );
}

#[test]
fn the_bound_is_the_callers_and_it_does_not_time_a_healthy_producer() {
    let scratch = Scratch::new("deadline");

    let silent = scratch.join("never");
    let mut producer = readiness_producer("silent", Some(&silent), Stdio::null());
    const BOUND: Duration = Duration::from_millis(120);
    let started = crate::util::test_ambient::instant_now();
    match readiness::await_signal(&silent, producer.child(), BOUND) {
        readiness::Waited::TimedOut(reported) => assert_eq!(reported, BOUND),
        other => panic!("a silent producer must time the wait out, not give {other:?}"),
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed >= BOUND,
        "ended before its own bound: {elapsed:?} < {BOUND:?}"
    );

    const STEP: Duration = Duration::from_millis(60);
    let mut readings_per_bound = Vec::new();
    for bound in [Duration::from_millis(120), Duration::from_millis(480)] {
        let origin = crate::util::test_ambient::instant_now();
        let readings = std::cell::Cell::new(0_u32);
        let mut clock = || {
            let reading = origin + STEP * readings.get();
            readings.set(readings.get() + 1);
            reading
        };
        match readiness::await_signal_by(&silent, producer.child(), bound, &mut clock) {
            readiness::Waited::TimedOut(reported) => assert_eq!(reported, bound),
            other => panic!("a silent producer must time the wait out, not give {other:?}"),
        }
        readings_per_bound.push(readings.get());
    }
    assert_eq!(
        readings_per_bound,
        [3, 9],
        "the wait ends at the first reading of its clock past the bound it was given -- one \
         reading for the deadline, then one per poll -- so a bound of 120 ms ends at the third \
         reading of a clock that advances {STEP:?} a reading, and one of 480 ms at the ninth; a \
         bound of the wait's own would end both at the same reading: {readings_per_bound:?}"
    );
    drop(producer);

    const GENEROUS: Duration = Duration::from_secs(30);
    let signal = scratch.join("eventually");
    let mut producer = readiness_producer("signal-after", Some(&signal), Stdio::null());
    let started = crate::util::test_ambient::instant_now();
    let waited = readiness::await_signal(&signal, producer.child(), GENEROUS);
    let elapsed = started.elapsed();
    assert_eq!(
        waited.or_fail("the slow producer published and was still refused"),
        ["published"]
    );
    assert!(
        elapsed < GENEROUS,
        "the wait returned when the signal landed, not at its bound: {elapsed:?}"
    );
    drop(producer);

    let mut producer = readiness_producer("line-after", None, Stdio::piped());
    let started = crate::util::test_ambient::instant_now();
    let waited = producer.await_line("held", GENEROUS);
    let elapsed = started.elapsed();
    assert_eq!(
        waited.or_fail("the slow producer framed its line and was still refused"),
        ["held"]
    );
    assert!(
        elapsed < GENEROUS,
        "the wait returned when the line landed, not at its bound: {elapsed:?}"
    );
}

pub(super) struct Observation {
    pub(super) existed: bool,
    pub(super) content: Option<String>,
}

struct Handshake {
    reached: mpsc::Sender<()>,
    resume: mpsc::Receiver<()>,
}

impl Handshake {
    fn hand_over(&self) {
        self.reached.send(()).expect("hand the observer its turn");
        self.resume.recv().expect("wait for the turn back");
    }
}

thread_local! {
    static HANDSHAKE: std::cell::RefCell<Option<Handshake>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn handshake() {
    HANDSHAKE.with(|slot| {
        slot.borrow()
            .as_ref()
            .expect("a producer runs inside an arranged instant")
            .hand_over();
    });
}

pub(super) fn at_the_uncommitted_instant(
    signal: &Path,
    payload: &str,
    produce: fn(&Path, &str),
) -> Observation {
    let (reached_tx, reached_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let producing = signal.to_path_buf();
    let content = payload.to_owned();
    let producer = thread::spawn(move || {
        HANDSHAKE.with(|slot| {
            *slot.borrow_mut() = Some(Handshake {
                reached: reached_tx,
                resume: resume_rx,
            });
        });
        produce(&producing, &content);
    });

    reached_rx
        .recv()
        .expect("the producer reaches its uncommitted instant");
    let observation = Observation {
        existed: signal.exists(),
        content: std::fs::read_to_string(signal).ok(),
    };
    resume_tx.send(()).expect("give the producer its turn back");
    producer.join().expect("the producer thread");
    observation
}

pub(super) fn staging_residue(dir: &Path) -> usize {
    staging_names(dir).len()
}

#[test]
fn concurrent_publications_do_not_share_a_staging_name() {
    const PUBLISHERS: usize = 8;
    let scratch = Scratch::new("staging");
    let signal = scratch.join("contended");
    let all_staged = std::sync::Barrier::new(PUBLISHERS);

    let seen: Vec<Vec<String>> = thread::scope(|scope| {
        let handles: Vec<_> = (0..PUBLISHERS)
            .map(|which| {
                let signal = &signal;
                let root: &Path = &scratch;
                let all_staged = &all_staged;
                scope.spawn(move || {
                    let mut staged_now = Vec::new();
                    let mut seam = || {
                        all_staged.wait();
                        staged_now = staging_names(root);
                        all_staged.wait();
                    };
                    readiness::publish_between(signal, &[&format!("publisher-{which}")], &mut seam)
                        .expect("publish");
                    staged_now
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("a publisher"))
            .collect()
    });

    for (which, staged_now) in seen.iter().enumerate() {
        assert_eq!(
            staged_now.len(),
            PUBLISHERS,
            "publisher {which} saw {} staged record(s) where all {PUBLISHERS} were staged: \
             {staged_now:?}",
            staged_now.len()
        );
    }
    let distinct: std::collections::BTreeSet<&str> =
        seen.iter().flatten().map(String::as_str).collect();
    assert_eq!(
        distinct.len(),
        PUBLISHERS,
        "{PUBLISHERS} concurrent publications must hold {PUBLISHERS} staging names, not \
         {}: a shared name is one file two publishers are writing: {distinct:?}",
        distinct.len()
    );
    assert_eq!(
        staging_residue(&scratch),
        0,
        "and every publication spent its own stage"
    );
    let published = readiness::read_published(&signal).expect("a whole record survives");
    let [only] = published.as_slice() else {
        panic!("the contended signal carries one field, not {published:?}")
    };
    assert!(
        (0..PUBLISHERS).any(|which| only == &format!("publisher-{which}")),
        "the surviving record is not one anybody published: {only}"
    );
}

fn staging_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("the scratch directory")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".publishing"))
        .collect()
}
