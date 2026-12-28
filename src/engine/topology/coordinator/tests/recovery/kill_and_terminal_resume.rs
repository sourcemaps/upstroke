#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

struct ArmsOnDecline {
    inner: crate::engine::topology::seams::HarnessTopologyHooks,
    harness: std::sync::Arc<std::sync::Mutex<crate::topology::effects::HookHarness>>,
    point: crate::topology::effects::SubEffectPoint,
    declined: bool,
    armed: bool,
}

impl TopologyHooks for ArmsOnDecline {
    fn effects(&mut self) -> &mut dyn crate::workspace_manager::EffectHooks {
        self.inner.effects()
    }

    fn rundir(&mut self) -> &mut dyn crate::rundir::RunDirHooks {
        self.inner.rundir()
    }

    fn events(&mut self) -> &mut dyn crate::events::log::EventHooks {
        self.inner.events()
    }

    fn container(&mut self) -> &mut dyn crate::runner::container::ContainerHooks {
        self.inner.container()
    }

    fn spawn(&mut self) -> &mut dyn crate::agent::proc::SpawnHooks {
        self.inner.spawn()
    }

    fn folded(&mut self, fold: &TopologyFold, events: &[TopologyEvent]) {
        self.inner.folded(fold, events);
        let Some(last) = events.last() else {
            return;
        };
        if last.body.kind() == "question_answered" {
            self.declined = true;
        }
        if !self.armed
            && self.declined
            && matches!(&last.body, TopologyEventBody::MergeVerificationCharged { data }
                if data.sequence == SequenceId(1))
        {
            self.armed = true;
            self.harness
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .arm(
                    crate::topology::effects::EffectSiteId::Event(
                        crate::topology::effects::EventSite::Append,
                    ),
                    self.point,
                    crate::topology::effects::InjectionMode::ErrorReturn,
                )
                .expect("the Event append supports an error return at the point");
        }
    }
}

pub(super) fn run_a_failed_append_of_the_cancelled_verifications_terminal_resumes_from_the_surviving_prefix()
 {
    use crate::topology::effects::SubEffectPoint;
    let tasks = [
        WideTask::independent("alpha"),
        WideTask::independent("beta"),
    ];
    for (shape, point, present) in [
        ("sync", SubEffectPoint::Synced, true),
        ("partial-write", SubEffectPoint::Written, false),
    ] {
        let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut wide = Wide::durable(
            &format!("coordinator-cancelled-terminal-error-{shape}"),
            &tasks,
            3,
            WidePlans::default(),
            holding(&tasks, &[]),
        );
        wide.env.answers = std::sync::Arc::new(DecliningOnceArmed(std::sync::Arc::clone(&armed)));
        let run_id = wide.run.fold().started().expect("started").run_id.clone();
        let pin = crate::engine::topology::integrate::prepared_pin_ref(&run_id, SequenceId(1));
        let runner = std::sync::Arc::clone(&wide.env.runner);
        let review = SequenceIdentities::new(SequenceId(1)).review_pass(0, 0);
        let mut scheduler = cancelling(&runner, sibling_parked_on, move |view| {
            // The decline comes once the review has run: only a review that ran is charged.
            let ran = view.invoking.contains(&review);
            armed.fetch_or(ran, std::sync::atomic::Ordering::SeqCst);
            released(view, |invocation| {
                matches!(invocation, InvocationId::Sequence { .. })
            })
        });
        let mut hooks = ArmsOnDecline {
            inner: wide.env.hooks(),
            harness: std::sync::Arc::clone(&wide.env.harness),
            point,
            declined: false,
            armed: false,
        };
        let pipelines = wide.env.pipelines();
        let result = wide.run.run_concurrently(
            &wide.env.seams(),
            &pipelines,
            &mut hooks,
            Some(&mut scheduler),
        );
        drop(scheduler);
        assert!(
            hooks.armed,
            "{shape}: the verification's `merge_verification_charged` was folded after the \
             decline, so the fault was armed on the next append, the cancelled verification's \
             terminal"
        );
        let error = result.expect_err("the terminal's append error ends the command");
        let text = error.to_string();
        assert!(
            text.contains("merge_verification_interrupted")
                && text.contains("was entered and returned"),
            "{shape}: the protocol's report names the cancelled verification's terminal: {text}"
        );
        assert!(
            text.contains(if present {
                "the proven prefix contains the line"
            } else {
                "the proven prefix does not contain the line"
            }),
            "{shape}: {text}"
        );
        let kinds = kinds_of_log(&wide);
        assert_eq!(
            kinds.last(),
            Some(if present {
                &"merge_verification_interrupted"
            } else {
                &"merge_verification_charged"
            }),
            "{shape}: the surviving prefix is the one the report names: {kinds:?}"
        );
        let carried = wide.env.durable_events().len();
        let (_, mut resumed) = wide
            .resume(
                "inc-2",
                RecordingRunner::new().answering(wide_responder(&tasks, &[])),
                crate::engine::topology::select::Ceiling::unlimited(),
            )
            .unwrap_or_else(|error| panic!("{shape}: the next process resumes: {error}"));
        let events = resumed.env.durable_events();
        let kinds = kinds_of(&events);
        let resumed_at = position(&kinds, "run_resumed", 0);
        let appended: Vec<&str> = kinds.get(carried..resumed_at).unwrap_or_default().to_vec();
        assert_eq!(
            appended.contains(&"merge_verification_interrupted"),
            !present,
            "{shape}: recovery appends the terminal only when the surviving prefix lacks it: \
             {kinds:?}"
        );
        assert_eq!(
            resumed
                .env
                .fixture
                .manager
                .direct_ref_target(pin.as_str())
                .expect("the pin is readable"),
            None,
            "{shape}: the prepared pin is gone after the resume"
        );
        let progress = drive(&mut resumed, None)
            .unwrap_or_else(|error| panic!("{shape}: the resumed run completes: {error}"));
        assert_eq!(outcome_of(&progress), RunOutcome::Complete, "{shape}");
        let events = resumed.env.durable_events();
        assert_eq!(
            terminals_of(&events, SequenceId(1)),
            vec!["merge_verification_interrupted"],
            "{shape}: one terminal for sequence 1: {:?}",
            kinds_of(&events)
        );
        recorded_before_its_terminal(
            &events,
            position(&kinds_of(&events), "question_answered", 0),
            SequenceId(1),
            if present {
                LINEAGE_CANCELLED
            } else {
                RECOVERY_CANCELLED
            },
        );
        replay_equals_live(&resumed);
    }
}

fn the_decline_kill_resumes_into_the_interrupted_terminal(
    handoff: &std::path::Path,
    temporary: &std::path::Path,
) {
    let mut environment = vec![("UPSTROKE_TEST_KILL_DIR", handoff.as_os_str())];
    environment.extend(crate::engine::topology::scaffold::child_temporary_of(
        temporary,
    ));
    let status = crate::workspace_manager::fixture::run_kill_child_within(
        "engine::topology::coordinator::tests::cancelled_verification_kill_child",
        &environment,
        crate::engine::topology::scaffold::KILL_CHILD_BOUND,
    )
    .expect("the kill child ended in time");
    assert!(
        crate::workspace_manager::fixture::died_by_abort(&status),
        "the child died at the decline's synced append: {status:?}"
    );
    let env = crate::engine::topology::scaffold::WideEnv::adopted(
        the_handed_off_kill_root(handoff),
        &three(),
        3,
        WidePlans::default(),
    );
    let kinds = kinds_of(&env.durable_events());
    assert_eq!(
        kinds.last(),
        Some(&"question_answered"),
        "the child died with the decline synced and nothing after it: {kinds:?}"
    );
    let (_, resumed) = env
        .resume(
            "inc-2",
            RecordingRunner::new().answering(wide_responder(&three(), &[])),
            crate::engine::topology::select::Ceiling::unlimited(),
        )
        .expect("the next process resumes the killed run");
    let resumed_kinds = kinds_of_log(&resumed);
    assert!(resumed_kinds.contains(&"run_resumed"), "{resumed_kinds:?}");
    let carried = kinds.len();
    let events = resumed.env.durable_events();
    let resumed_at = position(&resumed_kinds, "run_resumed", 0);
    let terminal = cancelled_terminal_after(&events, carried, SequenceId(1), RECOVERY_CANCELLED);
    assert!(terminal < resumed_at, "{resumed_kinds:?}");
    let mut resumed = resumed;
    let progress = drive(&mut resumed, None).expect("the resumed run completes");
    assert_eq!(outcome_of(&progress), RunOutcome::Complete);
    let events = resumed.env.durable_events();
    assert_eq!(
        terminals_of(&events, SequenceId(1)),
        vec!["merge_verification_interrupted"],
        "{:?}",
        kinds_of(&events)
    );
    assert_eq!(count(&events, "task_merged"), 2);
    replay_equals_live(&resumed);
}

pub(super) fn run_a_kill_at_the_declines_synced_append_resumes_into_the_interrupted_terminal() {
    let handoff = crate::engine::topology::scaffold::kill_dir("coordinator-cancelled-kill");
    let temporary = crate::engine::topology::scaffold::kill_dir("tmp");
    the_decline_kill_resumes_into_the_interrupted_terminal(handoff.path(), temporary.path());
}

#[cfg(target_os = "linux")]
pub(super) fn run_a_kill_at_the_declines_synced_append_resumes_through_a_non_utf8_handoff_directory()
 {
    let tree = crate::workspace_manager::fixture::scratch("coordinator-kill-handoff");
    let handoff = tree.path().join(a_name_no_string_can_spell());
    crate::workspace_manager::fixture::create_dir(&handoff);
    assert!(
        handoff.to_str().is_none(),
        "the handoff directory's name is one no string can spell: {}",
        handoff.display()
    );
    let temporary = crate::engine::topology::scaffold::kill_dir("tmp");
    the_decline_kill_resumes_into_the_interrupted_terminal(&handoff, temporary.path());
}

pub(super) fn run_the_kill_handoff_hands_the_parent_back_a_root_no_string_can_spell() {
    let handoff = crate::workspace_manager::fixture::scratch("coordinator-kill-root");
    let root = handoff.path().join(a_name_no_string_can_spell());
    assert!(
        root.to_str().is_none(),
        "the root's name is one no string can spell: {}",
        root.display()
    );
    hand_the_kill_root_off(handoff.path(), &root);
    assert_eq!(
        the_handed_off_kill_root(handoff.path()).as_os_str(),
        root.as_os_str(),
        "the parent reads back the child's root, byte for byte"
    );
}

#[cfg(unix)]
fn the_handed_off_kill_root(handoff: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::ffi::OsStringExt as _;
    std::path::PathBuf::from(std::ffi::OsString::from_vec(
        std::fs::read(handoff.join(KILL_HANDOFF)).expect("the child left its fixture root"),
    ))
}

#[cfg(windows)]
fn the_handed_off_kill_root(handoff: &std::path::Path) -> std::path::PathBuf {
    use std::os::windows::ffi::OsStringExt as _;
    let bytes = std::fs::read(handoff.join(KILL_HANDOFF)).expect("the child left its fixture root");
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|pair| match *pair {
            [low, high] => u16::from_le_bytes([low, high]),
            _ => panic!(
                "the handoff holds whole UTF-16 code units, and it is {} bytes",
                bytes.len()
            ),
        })
        .collect();
    std::path::PathBuf::from(std::ffi::OsString::from_wide(&units))
}

#[cfg(unix)]
fn a_name_no_string_can_spell() -> std::ffi::OsString {
    use std::os::unix::ffi::OsStrExt as _;
    std::ffi::OsStr::from_bytes(b"unspellable-\xff").to_os_string()
}

#[cfg(windows)]
fn a_name_no_string_can_spell() -> std::ffi::OsString {
    use std::os::windows::ffi::OsStringExt as _;
    let mut units: Vec<u16> = "unspellable-".encode_utf16().collect();
    units.push(0xD800);
    std::ffi::OsString::from_wide(&units)
}
