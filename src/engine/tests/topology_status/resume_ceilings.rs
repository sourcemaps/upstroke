#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::*;
#[cfg(unix)]
use super::common_dir_resume::retain_execution_root;

pub(super) fn a_budget_stopped_schema_4_resume_recreates_its_pruned_execution_root_where_it_recorded_it()
 {
    let (_tree, repo) = temp_engine_repo("topology-pruned-root");
    seed(&repo, ONE_ATTEMPT_PLAN, Some(ONE_ATTEMPT_ROUTING));
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let mut opts = topology_options(&repo);
    opts.budget_usd = Some(0.015);
    let stopped = run_with(&opts, &source).expect("the run ends");
    assert_eq!(
        stopped.outcome(),
        RunOutcome::BudgetExceeded,
        "{stopped:#?}"
    );
    until_released(&repo, &stopped.run_id);
    let recorded = recorded_execution_root(&repo, &stopped.run_id);
    assert!(
        fs::symlink_metadata(&recorded).is_err(),
        "the premise: finalization pruned the stopped run's emptied root"
    );
    let namespaces = execution_namespaces(&repo);

    let mut resume = resume_options(&repo, &stopped.run_id);
    resume.private_root = None;
    resume.budget_usd = Some(1.0);
    let resumed = resume_with(&resume, &source).expect("a budget-stopped run resumes");
    until_released(&repo, &stopped.run_id);
    assert!(
        resumed.warnings.iter().any(|warning| warning.contains(
            "the execution root was pruned when the run last ended and has been recreated"
        )),
        "the resume recreated the pruned root: {:?}",
        resumed.warnings
    );
    assert_eq!(
        execution_namespaces(&repo),
        namespaces,
        "the resume made no other namespace"
    );
}

/// The `[[gates]]` table of a gate that fails once: while the task's output
/// exists and `marker` does not, it creates `marker` and fails. The command
/// names `marker` inside single quotes, each single quote in it written as
/// `'\''`, and `toml::Value::String` renders the command into the TOML, so a
/// quote in a scratch directory's path breaks neither the shell nor the TOML.
#[cfg(unix)]
fn fails_once_gate(marker: &Path) -> String {
    let Some(path) = marker.to_str() else {
        panic!("the gate's marker path is not UTF-8: {}", marker.display());
    };
    let quoted = path.replace('\'', r"'\''");
    let cmd = toml::Value::String(format!(
        "if [ -e agent-output.txt ] && [ ! -e '{quoted}' ]; then : > '{quoted}'; exit 1; fi"
    ));
    format!("[[gates]]\nname = \"fails-once\"\ncmd = {cmd}\n")
}

/// A resume takes its run ceiling from its own `--budget`, or else from
/// `[budgets] run_usd`, and the log does not record a ceiling a command line
/// gave. So on a run stopped at its task ceiling, the plain command drops a run
/// ceiling an earlier command line gave (A raised the config's 0.005 to 1.0, B
/// lowered its 1.0 to 0.015). The operator raises `[budgets] task_usd`, the key
/// the report names, and follows the command the dry run prints: giving
/// `--budget` again, as the note says, keeps the ceiling; the command alone
/// does not.
#[cfg(unix)]
pub(super) fn a_task_ceiling_stop_notes_how_to_keep_an_earlier_command_lines_run_ceiling() {
    let note = "note: a run ceiling given on an earlier command line \
                and a config given to an earlier resume are not kept by this resume; \
                to keep them, give them again on this command";
    let scenario = |name: &str, whole: bool| {
        let raised = name.starts_with('A');
        let (configured, given) = if raised { (0.005, 1.0) } else { (1.0, 0.015) };
        let (tree, repo) = temp_engine_repo("topology-run-override");
        let failed_once = tree.path().join("gate-failed-once");
        let gate = fails_once_gate(&failed_once);
        let config = |run_usd: f64, task_usd: f64| {
            format!(
                "[routing]\nimplement = {{ chain = [\"small\"], attempts_per = 2 }}\n\n\
                 [budgets]\nrun_usd = {run_usd:?}\ntask_usd = {task_usd:?}\n\n{gate}"
            )
        };
        seed(
            &repo,
            "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n\
             Make it.\n\n## Implement the gadget\n\
             <!-- upstroke: id=t2 kind=implement depends=t1 -->\nMake it fit.\n",
            Some(config(configured, 0.01).as_str()),
        );
        let stub = std::sync::Arc::new(TopologyStub::new(TOPOLOGY_STUB_EDIT, 0));
        let source = SharedTopologyStubs(stub);
        let mut start = topology_options(&repo);
        start.budget_usd = (!raised).then_some(given);
        let mut stopped = run_with(&start, &source).expect("the run ends");
        let id = stopped.run_id.clone();
        until_released(&repo, &id);
        if raised {
            let rendered = stopped.render();
            assert_eq!(
                stopped.budget_stop.as_ref().map(|stop| stop.budget),
                Some(crate::events::BudgetKind::Run),
                "{name}: the config's run ceiling stops the run first:\n{rendered}"
            );
            let run_note = RunReport::budget_stop_resume_note(Some(crate::events::BudgetKind::Run))
                .expect("a run-ceiling stop is given the config reminder note");
            let budgeted =
                format!("continue with:\n    upstroke resume {id} --budget <usd>\n{run_note}\n");
            assert!(
                rendered.contains(&budgeted),
                "{name}: a run-ceiling stop names --budget and the config reminder note:\n{rendered}"
            );
            let mut raise = resume_options(&repo, &id);
            raise.private_root = None;
            raise.budget_usd = Some(given);
            stopped = resume_with(&raise, &source).expect("the resume ends");
            until_released(&repo, &id);
        }
        let rendered = stopped.render();
        assert_eq!(
            stopped.budget_stop.as_ref().map(|stop| stop.budget),
            Some(crate::events::BudgetKind::Task),
            "{name}: the run stops at the task ceiling:\n{rendered}"
        );
        let stop_line = rendered
            .lines()
            .find(|line| line.starts_with("run stopped at its budget:"))
            .unwrap_or_else(|| panic!("{name}: the report has no stop line:\n{rendered}"));
        assert!(
            stop_line.contains("[budgets] task_usd"),
            "{name}: the stop line names the task ceiling: {stop_line}"
        );
        let continued = format!("continue with:\n    upstroke resume {id}\n{note}\n");
        assert!(
            rendered.contains(&continued),
            "{name}: the plain command, then the note:\n{rendered}"
        );
        let advice = rendered
            .lines()
            .skip_while(|line| !line.ends_with("continue with:"))
            .take(3);
        for line in advice {
            assert!(
                !line.contains("--budget"),
                "{name}: no --budget in the report's advice: {line}"
            );
        }
        let edits = tree.path().join("amend edits");
        fs_create_dir(&edits).expect("the edit file's directory");
        let edit = edits.join("revised widget.md");
        let text = "## Revised widget\n<!-- upstroke: id=t1 -->\nRevised text.\n";
        fs_write(&edit, text).expect("the edit file");
        let dry = crate::amend::dry_run(&repo, &id, &edit)
            .expect("the dry run answers")
            .render();
        let mut lines = dry.lines();
        let checked = lines
            .find(|line| line.starts_with("not checked:"))
            .unwrap_or_else(|| panic!("{name}: the dry run is not checked:\n{dry}"));
        let noted = lines
            .next()
            .unwrap_or_else(|| panic!("{name}: no line follows `not checked:`:\n{dry}"));
        assert_eq!(
            noted, note,
            "{name}: the note follows the `not checked:` line:\n{dry}"
        );
        for line in [checked, noted] {
            assert!(
                !line.contains("--budget"),
                "{name}: no --budget in the dry run's advice: {line}"
            );
        }
        fs_write(repo.join("upstroke.toml"), config(configured, 1.0))
            .expect("the raised task ceiling");
        let command = checked
            .split_once("before it dispatches anything: ")
            .map(|(_, command)| command)
            .unwrap_or_else(|| panic!("{name}: the dry run prints no command:\n{dry}"));
        let words: Vec<&str> = command.split_whitespace().collect();
        let [program, verb, named, rest @ ..] = words.as_slice() else {
            panic!("{name}: the printed command names a program, a verb and a run: {command}");
        };
        assert_eq!(
            [*program, *verb, *named],
            ["upstroke", "resume", id.as_str()],
            "{name}: the printed command resumes this run: {command}"
        );
        let mut follow = resume_options(&repo, &id);
        follow.private_root = None;
        let mut amended = false;
        for pair in rest.chunks(2) {
            match pair {
                ["--amend", "<file>"] => {
                    let offer = crate::amend::offer(&follow.repo_root, &follow.run_id, &edit)
                        .expect("the offer composes");
                    let applied = offer.apply_to(
                        "The widget's task is revised after its task ceiling stopped the run."
                            .to_owned(),
                        &mut follow,
                    );
                    assert!(
                        matches!(applied, Ok(true)),
                        "{name}: the offer applies: {applied:?}"
                    );
                    amended = true;
                }
                other => panic!("{name}: a word not followed: {other:?} in {command}"),
            }
        }
        assert!(amended, "{name}: the command names --amend: {command}");
        if whole {
            follow.budget_usd = Some(given);
        }
        let followed = resume_with(&follow, &source).expect("the followed resume ends");
        until_released(&repo, &id);
        let ended = followed.budget_stop.as_ref();
        let ended = ended.map(|stop| (stop.budget, stop.limit_usd));
        (followed.outcome(), ended, committed(&followed, "t2"))
    };
    let run_stop = |limit_usd: f64| Some((crate::events::BudgetKind::Run, limit_usd));
    assert_eq!(
        scenario("A, advice followed whole", true),
        (RunOutcome::Complete, None, true),
        "A, advice followed whole: the run completes and t2 is committed"
    );
    assert_eq!(
        scenario("B, advice followed whole", true),
        (RunOutcome::BudgetExceeded, run_stop(0.015), false),
        "B, advice followed whole: the 0.015 run ceiling stops the run and t2 is not committed"
    );
    assert_eq!(
        scenario("A, the printed command alone", false),
        (RunOutcome::BudgetExceeded, run_stop(0.005), false),
        "A, the printed command alone: the config's 0.005 run ceiling stops the run again"
    );
    assert_eq!(
        scenario("B, the printed command alone", false),
        (RunOutcome::Complete, None, true),
        "B, the printed command alone: the run completes, past the 0.015 the operator chose"
    );
}

/// A schema-4 run records the config it was started with, and a plain resume
/// reads that one; a config given to an earlier resume with `--config` is not
/// recorded, so the plain command a task-ceiling stop is given drops it. In
/// case 1 that config raised the run ceiling; in case 2 it was given with
/// `--budget`. The operator raises `[budgets] task_usd` in that config alone:
/// giving the earlier flags again, as the note says, keeps them; the command
/// alone does not.
#[cfg(unix)]
pub(super) fn a_config_given_to_an_earlier_resume_is_kept_by_giving_it_again() {
    let note = "note: a run ceiling given on an earlier command line \
                and a config given to an earlier resume are not kept by this resume; \
                to keep them, give them again on this command";
    let case = |name: &str, ceilings: Option<(f64, f64)>, followed: bool| {
        let (tree, repo) = temp_engine_repo("topology-resume-config");
        let gate = fails_once_gate(&tree.path().join("gate-failed-once"));
        let config = |run_usd: f64, task_usd: f64| {
            format!(
                "[routing]\nimplement = {{ chain = [\"small\"], attempts_per = 2 }}\n\n\
                 [budgets]\nrun_usd = {run_usd:?}\ntask_usd = {task_usd:?}\n\n{gate}"
            )
        };
        let (run_usd, task_usd) = if ceilings.is_some() {
            (1.0, 1.0)
        } else {
            (0.005, 0.01)
        };
        seed(
            &repo,
            "## Implement the widget\n<!-- upstroke: id=t1 kind=implement depends= -->\n\
             Make it.\n\n## Implement the gadget\n\
             <!-- upstroke: id=t2 kind=implement depends=t1 -->\nMake it fit.\n",
            Some(config(run_usd, task_usd).as_str()),
        );
        let stub = std::sync::Arc::new(TopologyStub::new(TOPOLOGY_STUB_EDIT, 0));
        let source = SharedTopologyStubs(stub);
        let mut start = topology_options(&repo);
        start.budget_usd = ceilings.map(|(run, _)| run);
        let first = run_with(&start, &source).expect("the run ends");
        let id = first.run_id.clone();
        until_released(&repo, &id);
        assert_eq!(
            first.budget_stop.as_ref().map(|stop| stop.budget),
            Some(crate::events::BudgetKind::Run),
            "{name}: the run ceiling stops the run first:\n{}",
            first.render()
        );
        let second = tree.path().join("resume.toml");
        fs_write(&second, config(1.0, 0.01)).expect("the second config");
        let resumed = ceilings.map(|(_, resume)| resume);
        let mut earlier = resume_options(&repo, &id);
        earlier.private_root = None;
        earlier.config_path = Some(second.clone());
        earlier.budget_usd = resumed;
        let stopped = resume_with(&earlier, &source).expect("the earlier resume ends");
        until_released(&repo, &id);
        let rendered = stopped.render();
        assert_eq!(
            stopped.budget_stop.as_ref().map(|stop| stop.budget),
            Some(crate::events::BudgetKind::Task),
            "{name}: the earlier resume stops at the task ceiling:\n{rendered}"
        );
        let stop_line = rendered
            .lines()
            .find(|line| line.starts_with("run stopped at its budget:"))
            .unwrap_or_else(|| panic!("{name}: the report has no stop line:\n{rendered}"));
        assert!(
            stop_line.contains("[budgets] task_usd"),
            "{name}: the stop line names the task ceiling: {stop_line}"
        );
        let continued = format!("continue with:\n    upstroke resume {id}\n{note}\n");
        assert!(
            rendered.contains(&continued),
            "{name}: the plain command, then the note:\n{rendered}"
        );
        fs_write(&second, config(1.0, 1.0)).expect("the raised task ceiling");
        let command = rendered
            .lines()
            .skip_while(|line| !line.ends_with("continue with:"))
            .nth(1)
            .unwrap_or_else(|| panic!("{name}: no line follows `continue with:`"));
        let words: Vec<&str> = command.split_whitespace().collect();
        assert_eq!(
            words,
            ["upstroke", "resume", id.as_str()],
            "{name}: the printed command is this run's plain resume: {command}"
        );
        let mut follow = resume_options(&repo, &id);
        follow.private_root = None;
        if followed {
            follow.config_path = Some(second);
            follow.budget_usd = resumed;
        }
        let ended = resume_with(&follow, &source).expect("the last resume ends");
        until_released(&repo, &id);
        let stop = ended.budget_stop.as_ref();
        let stop = stop.map(|stop| (stop.budget, stop.limit_usd));
        (ended.outcome(), stop, committed(&ended, "t2"))
    };
    let run_stop = |limit_usd: f64| Some((crate::events::BudgetKind::Run, limit_usd));
    let ceilings = Some((0.005, 0.015));
    assert_eq!(
        case("case 1, followed", None, true),
        (RunOutcome::Complete, None, true),
        "case 1, followed: --config again; the run completes and t2 is committed"
    );
    assert_eq!(
        case("case 2, followed", ceilings, true),
        (RunOutcome::BudgetExceeded, run_stop(0.015), false),
        "case 2, followed: --config and --budget again; a run stop at 0.015, t2 not committed"
    );
    assert_eq!(
        case("case 1, alone", None, false),
        (RunOutcome::BudgetExceeded, run_stop(0.005), false),
        "case 1, alone: the recorded config's 0.005 run ceiling stops the run, t2 not committed"
    );
    assert_eq!(
        case("case 2, alone", ceilings, false),
        (RunOutcome::Complete, None, true),
        "case 2, alone: the run completes past the 0.015 the operator chose, t2 committed"
    );
}

#[cfg(unix)]
const OPEN_UMASK: &str = "UPSTROKE_OPEN_UMASK_CHILD";

/// Runs the ignored test `child` under umask 002, which leaves a new folder open to the user's
/// group and readable by everyone. A umask belongs to the whole process, so a shell sets it and
/// then becomes the child.
#[cfg(unix)]
fn passes_under_an_open_umask(child: &str) {
    let tree = temp_engine_scratch("open-umask-child");
    let (stdout, stderr) = (tree.path().join("stdout"), tree.path().join("stderr"));
    let mut shell = TestCommand::new("/bin/sh");
    shell
        .args(["-c", "umask 002 && exec \"$0\" \"$@\" < /dev/null"])
        .arg(std::env::current_exe().expect("this test binary"))
        .arg(format!("engine::tests::topology_status::{child}"))
        .args(["--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(OPEN_UMASK, "1")
        .stdout(fs_create_file(&stdout).expect("the child's stdout file"))
        .stderr(fs_create_file(&stderr).expect("the child's stderr file"));
    let status = RecordedShellScope::start(shell.0).wait(Duration::from_secs(300));
    let said = fs::read_to_string(&stdout).unwrap_or_default();
    assert!(
        status.is_some_and(|status| status.success()) && said.contains("1 passed"),
        "{child} under umask 002: {status:?}\nstdout:\n{said}\nstderr:\n{}",
        fs::read_to_string(&stderr).unwrap_or_default()
    );
}

#[cfg(unix)]
fn mode_of(path: &Path) -> String {
    use std::os::unix::fs::PermissionsExt as _;
    let found = fs::symlink_metadata(path).unwrap_or_else(|error| {
        panic!("the mode of {}: {error}", path.display());
    });
    format!("{:03o}", found.permissions().mode() & 0o777)
}

#[cfg(unix)]
fn set_mode_of(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    fs_set_permissions(path, fs::Permissions::from_mode(mode)).expect("the folder's mode");
}

/// Agents whose worker also writes the path and the `ls` line of its execution root, the folder two
/// above its checkout, to `seen`. The engine removes the root when a run stops, so its mode can be
/// read only while a worker runs.
#[cfg(unix)]
fn agents_that_look_at_their_root(seen: &Path, questions: usize) -> SharedTopologyStubs {
    let Some(path) = seen.to_str() else {
        panic!("the worker's file is not UTF-8: {}", seen.display());
    };
    let quoted = path.replace('\'', r"'\''");
    let script =
        format!("{TOPOLOGY_STUB_EDIT} && cd ../.. && {{ pwd -P && ls -ld .; }} > '{quoted}'");
    SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(&script, questions)))
}

#[cfg(unix)]
fn assert_the_worker_saw_a_closed_root(seen: &Path, root: &Path) {
    let said = fs::read_to_string(seen).expect("what the worker wrote");
    let (place, line) = said.split_once('\n').expect("a path, then its line");
    assert_eq!(
        Path::new(place).file_name(),
        root.file_name(),
        "the premise: the worker looked at {}",
        root.display()
    );
    assert!(
        line.starts_with("drwx------"),
        "the execution root while a worker runs: {line}"
    );
}

#[cfg(unix)]
fn assert_the_umask_is_open(tree: &ScratchTree) {
    let made = tree.path().join("made-under-this-umask");
    fs_create_dir(&made).expect("a folder nobody closes");
    assert_eq!(mode_of(&made), "775", "the premise: umask 002 is in force");
}

#[cfg(unix)]
pub(super) fn a_run_closes_its_two_private_folders_to_other_users_whatever_the_umask() {
    passes_under_an_open_umask("closed_folders_of_a_run_child");
}

#[cfg(unix)]
pub(super) fn closed_folders_of_a_run_child() {
    if std::env::var_os(OPEN_UMASK).is_none() {
        return;
    }
    let (tree, repo) = temp_engine_repo("topology-open-umask-run");
    assert_the_umask_is_open(&tree);
    let seen = tree.path().join("seen-by-the-worker");
    let source = agents_that_look_at_their_root(&seen, 1);
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);

    let private = private_dir_of(&repo, &parked.run_id);
    let root = recorded_execution_root(&repo, &parked.run_id);
    assert_eq!(mode_of(&private), "700", "the run's private half");
    assert_the_worker_saw_a_closed_root(&seen, &root);
    for above in [private.parent(), root.parent()] {
        let above = above.expect("a folder above");
        assert_eq!(mode_of(above), "775", "{}", above.display());
    }
}

#[cfg(unix)]
pub(super) fn a_resume_that_makes_its_execution_root_again_closes_it_whatever_the_umask() {
    passes_under_an_open_umask("closed_root_of_a_resume_child");
}

#[cfg(unix)]
pub(super) fn closed_root_of_a_resume_child() {
    if std::env::var_os(OPEN_UMASK).is_none() {
        return;
    }
    let (tree, repo) = temp_engine_repo("topology-open-umask-resume");
    assert_the_umask_is_open(&tree);
    seed(&repo, ONE_ATTEMPT_PLAN, Some(ONE_ATTEMPT_ROUTING));
    let mut opts = topology_options(&repo);
    opts.budget_usd = Some(0.015);
    let first = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        0,
    )));
    let stopped = run_with(&opts, &first).expect("the run ends");
    assert_eq!(
        stopped.outcome(),
        RunOutcome::BudgetExceeded,
        "{stopped:#?}"
    );
    until_released(&repo, &stopped.run_id);
    let root = recorded_execution_root(&repo, &stopped.run_id);
    assert!(
        fs::symlink_metadata(&root).is_err(),
        "the premise: finalization pruned the stopped run's emptied root"
    );

    let mut resume = resume_options(&repo, &stopped.run_id);
    resume.private_root = None;
    resume.budget_usd = Some(1.0);
    let seen = tree.path().join("seen-by-the-worker");
    let source = agents_that_look_at_their_root(&seen, 1);
    let parked = resume_with(&resume, &source).expect("the resume parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &stopped.run_id);
    assert_the_worker_saw_a_closed_root(&seen, &root);
}

/// No umask is needed here: each mode is set by hand, so closing the folder would change it.
#[cfg(unix)]
pub(super) fn a_private_folder_that_is_already_there_keeps_its_mode() {
    let (_tree, repo) = temp_engine_repo("topology-kept-modes");
    let source = SharedTopologyStubs(std::sync::Arc::new(TopologyStub::new(
        TOPOLOGY_STUB_EDIT,
        1,
    )));
    let parked = run_with(&topology_options(&repo), &source).expect("the run parks");
    assert_eq!(parked.outcome(), RunOutcome::Parked, "{parked:#?}");
    until_released(&repo, &parked.run_id);
    let private = private_dir_of(&repo, &parked.run_id);
    let root = recorded_execution_root(&repo, &parked.run_id);
    retain_execution_root(&repo, &parked.run_id);
    let runs = private.parent().expect("the folder of all runs");
    let kept = [(runs, 0o750), (private.as_path(), 0o755), (&root, 0o755)];
    let modes = || kept.map(|(folder, _)| mode_of(folder));
    for (folder, mode) in kept {
        set_mode_of(folder, mode);
    }

    rundir::create_private_dir(&private, &mut rundir::NoHooks).expect("a folder that is there");
    retain_execution_root(&repo, &parked.run_id);
    assert_eq!(modes(), ["750", "755", "755"], "both creates left them");

    let next = runs.join("another-run");
    rundir::create_private_dir(&next, &mut rundir::NoHooks).expect("another run's folder");
    assert_eq!(mode_of(&next), "700", "the folder this call made");
    assert_eq!(modes(), ["750", "755", "755"], "and only that one");

    let mut resume = resume_options(&repo, &parked.run_id);
    resume.private_root = None;
    let resumed = resume_with(&resume, &source).expect("the parked run resumes");
    assert_eq!(resumed.run_id, parked.run_id);
    until_released(&repo, &parked.run_id);
    assert_eq!(
        [mode_of(runs), mode_of(&private)],
        ["750", "755"],
        "after the resume"
    );
}
