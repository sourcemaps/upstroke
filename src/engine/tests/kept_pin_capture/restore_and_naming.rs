#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::capture_hooks::{
    plant_a_torn_registration_in, replace_the_captured_tree_and_tear_after_capture,
    replace_the_new_blob_and_tear_after_capture,
};
use super::pin_helpers::{follow_the_pick, one_gated_task, refusal_options, resume_the_run};
use super::*;

fn restore_at_the_parent_under(tag: &str, after_capture: super::options::AfterCandidateCapture) {
    let (_tree, repo) = shaped_repo(tag);
    let run = run_with(&refusal_options(&repo, after_capture), &shaped_worker());
    registry_refusal_text(&run, tag);
    let (_, _, tree) = captured(&repo);
    let kept = kept_pins(&repo);
    let [(pin, _)] = kept.as_slice() else {
        panic!("{tag}: one kept pin: {kept:?}");
    };
    assert_eq!(
        tree_of(&repo, pin),
        tree,
        "{tag}: the pin holds the captured tree"
    );

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report =
        resume_the_run(&repo, &run_id, &fake(Effect::NoEdit)).expect("the resume after the repair");
    assert!(
        !repo.join("new.txt").exists(),
        "{tag}: the resume discarded the checkout's copy"
    );
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    let command = follow_the_restore(&repo, warning, pin);
    assert_eq!(
        differences_from_the_pin(&repo, pin),
        Vec::<String>::new(),
        "{tag}: `{command}` restores the pin as the repository records it"
    );
}

pub(super) fn run_the_kept_pin_restore_writes_the_recorded_blob_under_a_blob_replacement() {
    restore_at_the_parent_under("kept-blob", replace_the_new_blob_and_tear_after_capture);
}

pub(super) fn run_the_kept_pin_restore_writes_the_recorded_tree_under_a_tree_replacement() {
    restore_at_the_parent_under(
        "kept-tree",
        replace_the_captured_tree_and_tear_after_capture,
    );
}

fn pick_on_a_later_head_under(
    tag: &str,
    after_capture: super::options::AfterCandidateCapture,
    graft: bool,
) {
    let (_tree, repo) = shaped_repo(tag);
    let run = run_with(&refusal_options(&repo, after_capture), &shaped_worker());
    registry_refusal_text(&run, tag);
    let kept = kept_pins(&repo);
    let [(pin, commit)] = kept.as_slice() else {
        panic!("{tag}: one kept pin: {kept:?}");
    };

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the repair");
    assert!(committed(&report, "t1"), "{tag}: {report:?}");
    if graft {
        let root = git_in(&repo, &["rev-list", "--max-parents=0", "HEAD"])
            .trim()
            .to_owned();
        git_in(&repo, &["replace", "--graft", commit, &root]);
    }
    let warning = kept_pin_warning(&report).expect("the resume names the kept pin");
    let command = follow_the_pick(&repo, warning, pin);
    let mut staged: Vec<String> = recorded(&repo, &["diff", "--cached", "--name-status", "HEAD"])
        .lines()
        .map(str::to_owned)
        .collect();
    staged.sort_unstable();
    assert_eq!(
        staged,
        ["A\tnew.txt", "D\tdeleted.txt", "M\ttracked.txt"],
        "{tag}: `{command}` stages exactly the kept change"
    );
    for path in ["tracked.txt", "new.txt"] {
        assert_eq!(
            fs::read_to_string(repo.join(path)).expect("a picked file"),
            recorded(&repo, &["cat-file", "blob", &format!("{commit}:{path}")]),
            "{tag}: {path} holds what the pin records"
        );
    }
    assert!(
        !repo.join("deleted.txt").exists(),
        "{tag}: the deletion applies"
    );
    assert_eq!(
        fs::read_to_string(repo.join("agent-output.txt")).expect("the later commit's file"),
        recorded(&repo, &["cat-file", "blob", "HEAD:agent-output.txt"]),
        "{tag}: the later commit's file stays"
    );
}

pub(super) fn run_the_kept_pin_pick_applies_the_recorded_change_under_a_tree_replacement() {
    pick_on_a_later_head_under(
        "pick-tree",
        replace_the_captured_tree_and_tear_after_capture,
        false,
    );
}

pub(super) fn run_the_kept_pin_pick_takes_the_recorded_parent_under_a_graft() {
    pick_on_a_later_head_under("pick-graft", tear_after_capture, true);
}

struct TearingWorker {
    inner: FakeAdapter,
}

impl AgentAdapter for TearingWorker {
    fn id(&self) -> &'static str {
        self.inner.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.inner.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if run.profile.permissions != PermissionMode::ReadOnly {
            plant_a_torn_registration_in(&run.workspace).map_err(after_capture_failed)?;
        }
        self.inner.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        self.inner.parse(out)
    }

    fn materialize_permissions(
        &self,
        profile: &WorkerProfile,
        gate_cmds: &[String],
        dir: &Path,
        stem: &str,
    ) -> Result<Option<PathBuf>, UpstrokeError> {
        self.inner
            .materialize_permissions(profile, gate_cmds, dir, stem)
    }
}

pub(super) fn run_every_kept_pin_is_named_after_a_second_refusal_on_the_next_resume() {
    let (_tree, repo) = temp_engine_repo("kept-twice");
    one_gated_task(&repo);
    let first = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    registry_refusal_text(&first, "the first refusal");
    assert_eq!(kept_pins(&repo).len(), 1);

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let tearing = OneAdapter {
        adapter: TearingWorker {
            inner: FakeAdapter::new(vec![Effect::EditFile], vec![ReviewBehavior::Pass]),
        },
    };
    let second = resume_the_run(&repo, &run_id, &tearing);
    registry_refusal_text(&second, "the resumed attempt's own refusal");
    let both = kept_pins(&repo);
    assert_eq!(
        both.len(),
        2,
        "each refused attempt keeps its own pin: {both:?}"
    );

    repair_the_torn_registration(&repo);
    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the second repair");
    assert!(committed(&report, "t1"), "{report:?}");
    let warning = kept_pin_warning(&report).expect("the resume names the kept pins");
    for (pin, _) in &both {
        assert!(
            warning.contains(pin.as_str()),
            "every surviving pin is named; {pin} is not: {warning}"
        );
    }
    assert_eq!(kept_pins(&repo), both, "no resume removes a kept pin");
}

fn named_after_a_failed_resume(tag: &str, retire: bool) {
    let (_tree, repo) = temp_engine_repo(tag);
    one_gated_task(&repo);
    let run = run_with(
        &refusal_options(&repo, tear_after_capture),
        &fake(Effect::EditFile),
    );
    registry_refusal_text(&run, tag);
    let kept = kept_pins(&repo);
    let [(pin, _)] = kept.as_slice() else {
        panic!("{tag}: one kept pin: {kept:?}");
    };

    repair_the_torn_registration(&repo);
    let run_id = rundir::latest_run(&repo).expect("the run started");
    let failed = resume_the_run(&repo, &run_id, &fake(Effect::SpawnError));
    assert!(
        failed.is_err(),
        "{tag}: the resume fails after settling the interrupted attempt"
    );
    let mut warnings = Vec::new();
    let events = events::read_all(
        &rundir::public_dir(&repo, &run_id).join("events.jsonl"),
        &mut warnings,
    )
    .expect("the run's log");
    let mut state = RunState::new(vec!["t1".to_owned()]);
    for event in &events {
        state.apply(event);
    }
    assert!(
        state
            .interrupted_attempts()
            .iter()
            .all(|interrupted| interrupted.flight.attempt != 1),
        "{tag}: attempt 1 is no longer in flight after the failed resume"
    );
    if retire {
        git_in(&repo, &["update-ref", "-d", pin]);
    }

    let report = resume_the_run(&repo, &run_id, &fake(Effect::EditFile))
        .expect("the resume after the failed one");
    let named = report
        .warnings
        .iter()
        .any(|warning| warning.contains(pin.as_str()));
    if retire {
        assert_eq!(kept_pins(&repo), Vec::<(String, String)>::new());
        assert!(
            !named,
            "{tag}: a removed pin is named no more: {:?}",
            report.warnings
        );
    } else {
        assert_eq!(
            kept_pins(&repo),
            kept,
            "{tag}: the pin survives both resumes"
        );
        assert!(
            named,
            "{tag}: the pin is named again: {:?}",
            report.warnings
        );
    }
}

pub(super) fn run_a_kept_pin_is_named_after_a_resume_that_failed() {
    named_after_a_failed_resume("kept-failed", false);
}

pub(super) fn run_a_removed_kept_pin_is_named_no_more() {
    named_after_a_failed_resume("kept-retired", true);
}
