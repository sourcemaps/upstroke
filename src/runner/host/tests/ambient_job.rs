#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[cfg(unix)]
#[test]
fn the_ambient_job_step_does_nothing_on_unix_and_records_nothing() {
    let harness = Arc::new(Mutex::new(HookHarness::new()));
    let runner = HostRunner::new().with_hooks(Box::new(HarnessHooks::new(Arc::clone(&harness))));
    runner
        .start_write_command()
        .expect("Unix containment is the reaper, not a job object");
    let harness = harness.lock().expect("harness");
    for mode in [InjectionMode::Kill, InjectionMode::ErrorReturn] {
        assert!(
            !harness.reached_point(SPAWN_SITE, SubEffectPoint::AmbientJobJoined, mode),
            "a Unix host recorded a Windows containment point as executed"
        );
    }
}

#[test]
fn a_containment_proof_exists_only_where_containment_was_established() {
    let before = containment_establishments();
    let _first = contain_write_command(&mut NoHooks).expect("containment establishes on this host");
    assert_eq!(
        containment_establishments(),
        before + 1,
        "the step ran and the count did not move"
    );
    let _second =
        contain_write_command(&mut NoHooks).expect("the second establishment is the first");
    assert_eq!(
        containment_establishments(),
        before + 2,
        "each establishment is counted, so a census can say which call established"
    );
    #[cfg(windows)]
    assert!(
        proc::ambient_job_established(),
        "establishing twice left the process outside its ambient job"
    );

    #[cfg(windows)]
    {
        let refusing = HostRunner::new().with_hooks(Box::new(RefuseAmbientJoin::default()));
        let mark = containment_establishments();
        refusing
            .start_write_command()
            .expect_err("the observer refuses the join");
        assert_eq!(
            containment_establishments(),
            mark,
            "a refused establishment produced a containment proof"
        );
    }
}

#[cfg(windows)]
#[derive(Debug, Default)]
struct RefuseAmbientJoin {
    children: Vec<u32>,
    points: Vec<SubEffectPoint>,
}

#[cfg(windows)]
impl proc::SpawnHooks for RefuseAmbientJoin {
    fn point(&mut self, point: SubEffectPoint) -> crate::topology::effects::Injection {
        self.points.push(point);
        if point == SubEffectPoint::AmbientJobJoined {
            crate::topology::effects::Injection::Error
        } else {
            crate::topology::effects::Injection::Proceed
        }
    }

    fn child_created(&mut self, pid: u32) {
        self.children.push(pid);
    }
}

#[cfg(windows)]
#[test]
fn windows_ambient_job_unavailable_refuses_before_effects() {
    use std::sync::mpsc;

    #[derive(Debug)]
    struct Reporting {
        inner: RefuseAmbientJoin,
        tx: mpsc::Sender<(Vec<u32>, Vec<SubEffectPoint>)>,
    }
    impl proc::SpawnHooks for Reporting {
        fn point(&mut self, point: SubEffectPoint) -> crate::topology::effects::Injection {
            let answer = self.inner.point(point);
            let _ = self
                .tx
                .send((self.inner.children.clone(), self.inner.points.clone()));
            answer
        }
        fn child_created(&mut self, pid: u32) {
            self.inner.child_created(pid);
            let _ = self
                .tx
                .send((self.inner.children.clone(), self.inner.points.clone()));
        }
    }

    let (tx, rx) = mpsc::channel();
    let runner = HostRunner::new().with_hooks(Box::new(Reporting {
        inner: RefuseAmbientJoin::default(),
        tx,
    }));
    let established_before = containment_establishments();
    let error = runner
        .start_write_command()
        .expect_err("a write command whose ambient job cannot be established must refuse");
    let message = error.to_string();
    assert!(
        message.contains("ambient"),
        "the refusal must diagnose the ambient job: {message}"
    );
    assert!(
        message.contains("INV-18"),
        "the refusal must say which invariant it enforces: {message}"
    );
    assert!(
        message.contains("No process was spawned"),
        "the refusal must say the run performed no effect: {message}"
    );

    let (children, points) = rx.try_iter().last().expect("the hook was consulted");
    assert!(
        children.is_empty(),
        "a refused write command created a process: {children:?}"
    );
    assert_eq!(
        points,
        vec![SubEffectPoint::AmbientJobJoined],
        "the refusal reached a containment step past the ambient join"
    );
    assert_eq!(
        containment_establishments(),
        established_before,
        "a simulated join failure minted a containment proof"
    );
}

#[cfg(windows)]
#[test]
fn the_production_containment_mint_propagates_a_join_refusal_and_mints_nothing() {
    let mut refusing = RefuseAmbientJoin::default();
    let before = containment_establishments();
    let error = contain_write_command(&mut refusing)
        .expect_err("a write command whose ambient job cannot be established must refuse");

    let message = error.to_string();
    for fragment in ["ambient", "INV-18", "No process was spawned"] {
        assert!(
            message.contains(fragment),
            "the refusal must say `{fragment}`: {message}"
        );
    }
    assert_eq!(
        refusing.points,
        vec![SubEffectPoint::AmbientJobJoined],
        "the refusal reached a containment step past the ambient join"
    );
    assert!(
        refusing.children.is_empty(),
        "a refused write command created a process: {:?}",
        refusing.children
    );
    assert_eq!(
        containment_establishments(),
        before,
        "a refused join minted a containment proof"
    );

    let _proof = contain_write_command(&mut NoHooks).expect("the real join succeeds on this host");
    assert_eq!(
        containment_establishments(),
        before + 1,
        "the step ran and minted nothing"
    );

    let mut refusing = RefuseAmbientJoin::default();
    let mark = containment_establishments();
    let error =
        start_write_command(&mut refusing).expect_err("the CLI's containment step must refuse too");
    assert!(
        error.to_string().contains("INV-18"),
        "the CLI's refusal must say which invariant it enforces: {error}"
    );
    assert_eq!(
        containment_establishments(),
        mark,
        "the unit-returning entry point swallowed the refusal and established containment"
    );
    assert!(
        refusing.children.is_empty(),
        "a refused dispatch created a process: {:?}",
        refusing.children
    );
}

#[cfg(windows)]
fn wait_until_gone(pid: u32, created: u64) -> bool {
    let deadline = crate::util::test_ambient::instant_now() + Duration::from_secs(10);
    while crate::util::test_ambient::instant_now() < deadline {
        if !proc::process_alive(pid, created) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    !proc::process_alive(pid, created)
}

#[cfg(windows)]
#[test]
fn windows_ambient_job_terminates_suspended_stub_after_coordinator_death() {
    let (pid, created, member) = one_crash_cycle("ambient-stub");
    assert_ne!(created, 0, "the stub's creation time was not readable");
    assert!(
        member,
        "INV-18: the child must be an ambient-job member at creation"
    );
    assert!(
        wait_until_gone(pid, created),
        "a suspended stub (pid {pid}, created {created}) outlived its coordinator"
    );
}

#[cfg(windows)]
#[test]
fn windows_repeated_crashes_leave_no_stub() {
    let mut identities = Vec::new();
    for cycle in 0..3 {
        let (pid, created, member) = one_crash_cycle(&format!("ambient-repeat-{cycle}"));
        assert!(member, "cycle {cycle}: the stub was not an ambient member");
        identities.push((pid, created));
    }
    assert_eq!(identities.len(), 3, "three cycles");
    for (cycle, (pid, created)) in identities.into_iter().enumerate() {
        assert!(
            wait_until_gone(pid, created),
            "cycle {cycle}: stub (pid {pid}, created {created}) survived"
        );
    }
}
