#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::kept_pin_capture::*;
use super::super::*;

fn latin1_output(root: &Path) -> std::io::Result<()> {
    write_into(root, "latin1.txt", b"caf\xe9 au lait\n")
}

pub(super) fn an_undecodable_diff_keeps_the_output_pinned() {
    let (_tree, repo) = rd1_repo("rd2-n1a");
    let run = bounded_run(
        "the run whose diff is not UTF-8",
        &repo,
        None,
        shaping(latin1_output),
    );
    let Err(UpstrokeError::WithWarnings(warned)) = &run else {
        panic!("the capture's own refusal, with the kept note: {run:?}");
    };
    assert!(
        warned
            .warnings
            .iter()
            .any(|warning| warning.contains("is kept in this checkout and pinned at")),
        "{run:?}"
    );
    assert_eq!(
        file_bytes(&repo, "latin1.txt"),
        Some(b"caf\xe9 au lait\n".to_vec()),
        "the checkout keeps the file"
    );
    let kept = kept_pins(&repo);
    let [(_, commit)] = kept.as_slice() else {
        panic!("one kept pin: {kept:?}");
    };
    assert_eq!(
        blob_at(&repo, commit, "latin1.txt"),
        Some(b"caf\xe9 au lait\n".to_vec()),
        "the pin holds it"
    );
}

#[derive(Default)]
struct FailTheLegacyAppendNumbered<const N: u32> {
    entered: u32,
}

impl<const N: u32> crate::events::log::EventHooks for FailTheLegacyAppendNumbered<N> {
    fn point(
        &mut self,
        site: EventSite,
        point: crate::topology::effects::SubEffectPoint,
        mode: crate::topology::effects::InjectionMode,
    ) -> crate::topology::effects::Injection {
        use crate::topology::effects::{Injection, InjectionMode, SubEffectPoint};
        if site != EventSite::LegacyAppend
            || point != SubEffectPoint::Written
            || mode != InjectionMode::ErrorReturn
        {
            return Injection::Proceed;
        }
        self.entered += 1;
        if self.entered == N {
            Injection::Error
        } else {
            Injection::Proceed
        }
    }
}

const PASSING_SETTLEMENT_APPEND: u32 = 4;

fn fail_the_passing_settlement() -> Box<dyn crate::events::log::EventHooks> {
    Box::<FailTheLegacyAppendNumbered<PASSING_SETTLEMENT_APPEND>>::default()
}

pub(super) fn a_reviewed_candidate_whose_settlement_is_not_appended_is_kept() {
    let (_tree, repo) = rd1_repo("rd2-n2c");
    let mut opts = options(&repo);
    opts.config_path = Some(repo.join("upstroke.toml"));
    opts.log_hooks = Some(fail_the_passing_settlement);
    let run = bounded("the run whose settlement fails", move || {
        run_with(&opts, &fake(Effect::EditFile))
    });
    let Err(UpstrokeError::WithWarnings(warned)) = &run else {
        panic!("the append's own error, with the kept note: {run:?}");
    };
    assert!(
        warned.error.to_string().contains("Event.LegacyAppend"),
        "{run:?}"
    );
    let run_id = rundir::latest_run(&repo).expect("the run");
    let log = fs::read_to_string(paths_of(&repo, &run_id).events()).expect("the log");
    let last = log.lines().last().expect("a line");
    assert!(
        last.contains("\"attempt_finished\"") && !last.ends_with('}'),
        "the failed append was the attempt's settlement, cut short: {last}"
    );
    let orphan = super::coordinator::prepared_pin_ref(&run_id, 0, 1);
    assert!(
        pin_target(&repo, &orphan).is_some(),
        "the prepared pin was written"
    );
    let pin = kept_pin_of(&repo, 1);
    let commit = pin_target(&repo, &pin).expect("the kept pin");
    assert!(
        status_of(&repo).contains("agent-output.txt"),
        "the checkout keeps the candidate"
    );
    let resumed = bounded_resume("the resume", &repo, fake(Effect::EditFile)).expect("the resume");
    assert!(
        warning_with(&resumed, "removed orphan prepared commit pin").is_some(),
        "{:?}",
        resumed.warnings
    );
    assert_eq!(pin_target(&repo, &orphan), None, "the orphan is removed");
    assert_eq!(pin_target(&repo, &pin), Some(commit), "the kept pin is not");
    assert!(
        kept_pin_warning(&resumed).is_some_and(|w| w.contains(&pin)),
        "and is named: {:?}",
        resumed.warnings
    );
}

struct UnparsedWorker {
    inner: FakeAdapter,
}

impl AgentAdapter for UnparsedWorker {
    fn id(&self) -> &'static str {
        self.inner.id()
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        self.inner.probe(runner)
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        if run.profile.permissions != PermissionMode::ReadOnly {
            paid_output(&run.workspace).map_err(after_capture_failed)?;
        }
        self.inner.build(run)
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        if out.stdout.contains(REVIEW_MARKER) {
            return self.inner.parse(out);
        }
        Err(UpstrokeError::Agent {
            message: "the worker's output could not be parsed".to_owned(),
        })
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

pub(super) fn an_error_after_the_worker_wrote_and_before_its_capture_keeps_the_output_pinned() {
    let (_tree, repo) = rd1_repo("rd2-n1d");
    let run = bounded_run(
        "the run whose worker's output cannot be parsed",
        &repo,
        None,
        OneAdapter {
            adapter: UnparsedWorker {
                inner: FakeAdapter::new(vec![Effect::NoEdit], vec![ReviewBehavior::Pass]),
            },
        },
    );
    let Err(UpstrokeError::WithWarnings(warned)) = &run else {
        panic!("the parse's own error, with the kept note: {run:?}");
    };
    assert!(
        warned.error.to_string().contains("could not be parsed"),
        "{run:?}"
    );
    assert!(
        warned
            .warnings
            .iter()
            .any(|warning| warning.contains("is kept in this checkout and pinned at")),
        "{run:?}"
    );
    assert_eq!(
        file_bytes(&repo, "agent-output.txt"),
        Some(b"paid output\n".to_vec()),
        "the checkout keeps the output"
    );
    let commit = pin_target(&repo, &kept_pin_of(&repo, 1)).expect("the kept pin");
    assert_eq!(
        blob_at(&repo, &commit, "agent-output.txt"),
        Some(b"paid output\n".to_vec()),
        "and the pin holds it"
    );
}

pub(super) fn an_earlier_attempts_retained_output_is_kept_when_the_next_worker_cannot_start() {
    let (_tree, repo) = temp_engine_repo("rd2-n1e");
    seed(
        &repo,
        "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n",
        Some("[routing]\nimplement = { chain = [\"small\"], attempts_per = 2 }\n"),
    );
    let run = bounded_run(
        "the same-session retry whose worker cannot start",
        &repo,
        None,
        source(
            vec![Effect::EditFile, Effect::SpawnError],
            vec![ReviewBehavior::Fail],
        ),
    );
    let Err(UpstrokeError::WithWarnings(warned)) = &run else {
        panic!("the spawn's own error, with the kept note: {run:?}");
    };
    assert!(
        warned
            .warnings
            .iter()
            .any(|warning| warning
                .contains("attempt 2 of `t1` is kept in this checkout and pinned at")),
        "{run:?}"
    );
    let commit = pin_target(&repo, &kept_pin_of(&repo, 2)).expect("attempt 2's kept pin");
    assert_eq!(
        blob_at(&repo, &commit, "agent-output.txt"),
        Some(b"edited: 0\n".to_vec()),
        "it holds the output attempt 1 left for the retry"
    );
}
