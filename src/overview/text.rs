//! The snapshot as text for a person to read.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;

use super::{
    Allowance, AllowanceGap, Covers, Doing, Grants, GrantsGap, Left, LeftOut, LeftOutReason, Login,
    Percent, Places, Pool, Pools, Queue, QueueGap, Route, Run, RunState, Running, Runs, Snapshot,
    Source, Startable, Step, Task, Timestamp, UnknownReason, WaitReason, Waiting, Window,
    WindowPeriod,
};
use crate::util::terminal::TerminalLines;

const SCOPE: &str = concat!(
    "This repository's runs and this machine's pools. ",
    "Nothing was started and no allowance was set aside.",
);

const NAMES_SHOWN: &str =
    "Names are shown: pool names, task ids and titles can identify an account.";

const NO_RUNS_FOLDER: &str = concat!(
    "No runs found here. Upstroke looks in the current directory only, ",
    "so run this where the run was started.",
);

const READ_HEADING: &str = "ALLOWANCE LEFT, at most, after each pool's reserve";

const MARGIN: &str =
    "Figures that don't come from a saved windows file also leave out the pool's safety margin.";

const EXHAUSTED: &str = "Exhaustion recorded. Current allowance unknown.";

const NO_USABLE_REPORT: &str = "no usable provider report. `upstroke capacity` says why";

const RUN_ORDER: &str = concat!(
    "In each run's own order, not a recommendation. ",
    "Each could start on its own; together they may not all fit.",
);

const OWN_NEXT_STEPS: &str = "It starts its own next steps.";

const NO_COMMAND: &str = "This version can't print the command that continues it.";

const MERGE_READY: &str = "its attempt passed and it is first in line";

const RETRY_READY: &str = "its last attempt may be tried again";

const STILL_STOP: &str =
    "A budget, a spending approval or a used-up pool can still stop any of these.";

const OLDER_RUNS: &str = " from an older version of Upstroke, which the overview doesn't read.";

const UNREADABLE_RUNS: &str = " that couldn't be read. `upstroke status <id>` says why.";

const MINUTE: u64 = 60;

const HOUR: u64 = 60 * MINUTE;

const DAY: u64 = 24 * HOUR;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    CouldStart,
    Running,
    Waiting,
}

pub(super) fn render(snapshot: &Snapshot) -> String {
    let mut lines = TerminalLines::default();
    let taken = utc_time(snapshot.taken_at);
    lines.push(format_args!("Upstroke overview, taken {taken}"));
    lines.push(format_args!("{SCOPE}"));
    if snapshot.names_shown {
        lines.push(format_args!("{NAMES_SHOWN}"));
    }
    lines.push(format_args!(""));
    runs_section(&mut lines, snapshot);
    lines.push(format_args!(""));
    allowance_section(&mut lines, snapshot);
    lines.push(format_args!(""));
    not_shown_section(&mut lines, snapshot);
    closing_line(&mut lines, &snapshot.queue);
    lines.into_string()
}

fn runs_section(lines: &mut TerminalLines, snapshot: &Snapshot) {
    match &snapshot.queue {
        Queue::NotAvailable { reason } => {
            lines.push(format_args!("RUNS"));
            lines.push(format_args!("  {}", queue_gap(reason)));
        }
        Queue::Read(runs) => read_runs_sections(lines, runs, snapshot),
    }
}

fn read_runs_sections(lines: &mut TerminalLines, runs: &Runs, snapshot: &Snapshot) {
    let taken_at = snapshot.taken_at;
    could_start_section(lines, runs, snapshot);
    if runs.runs.is_empty() {
        return;
    }
    lines.push(format_args!(""));
    running_section(lines, &runs.runs, taken_at);
    lines.push(format_args!(""));
    waiting_section(lines, &runs.runs, taken_at);
}

fn could_start_section(lines: &mut TerminalLines, runs: &Runs, snapshot: &Snapshot) {
    let (taken_at, pools) = (snapshot.taken_at, read_pools(&snapshot.allowance));
    lines.push(format_args!("COULD START NOW"));
    let listed = listed_in(&runs.runs, Section::CouldStart);
    if runs.runs.is_empty() {
        lines.push(format_args!("  No unfinished runs."));
    } else if listed.is_empty() {
        lines.push(format_args!("  Nothing could start now."));
    } else {
        lines.push(format_args!("  {RUN_ORDER}"));
    }
    short_list_line(lines, runs.unreadable_runs.len());
    for run in listed {
        run_heading(lines, run, Section::CouldStart, taken_at);
        for startable in &run.could_start {
            startable_line(lines, startable, pools);
        }
    }
}

fn running_section(lines: &mut TerminalLines, runs: &[Run], taken_at: Timestamp) {
    lines.push(format_args!("RUNNING"));
    let listed = listed_in(runs, Section::Running);
    if listed.is_empty() {
        lines.push(format_args!("  No task is running."));
    }
    for run in listed {
        run_heading(lines, run, Section::Running, taken_at);
        for running in &run.running {
            running_line(lines, running, taken_at);
        }
    }
}

fn waiting_section(lines: &mut TerminalLines, runs: &[Run], taken_at: Timestamp) {
    lines.push(format_args!("WAITING"));
    let listed = listed_in(runs, Section::Waiting);
    if listed.is_empty() {
        lines.push(format_args!("  No task is waiting."));
    }
    for run in listed {
        run_heading(lines, run, Section::Waiting, taken_at);
        for waiting in &run.waiting {
            waiting_line(lines, waiting, &run.places);
        }
    }
}

fn closing_line(lines: &mut TerminalLines, queue: &Queue) {
    let listed = match queue {
        Queue::Read(runs) => !runs.runs.is_empty(),
        Queue::NotAvailable { .. } => false,
    };
    if listed {
        lines.push(format_args!(""));
        lines.push(format_args!("{STILL_STOP}"));
    }
}

fn short_list_line(lines: &mut TerminalLines, unreadable: usize) {
    if unreadable > 0 {
        let count = counted(unreadable, "run", "runs");
        lines.push(format_args!(
            "  This list may be short: {count} couldn't be read."
        ));
    }
}

fn run_heading(lines: &mut TerminalLines, run: &Run, section: Section, taken_at: Timestamp) {
    if first_section(run) == section {
        state_line(lines, run, taken_at);
        counts_line(lines, run);
        next_step_line(lines, run);
    } else {
        let name = run_name(run);
        lines.push(format_args!("  {name}"));
    }
}

fn state_line(lines: &mut TerminalLines, run: &Run, taken_at: Timestamp) {
    let name = run_name(run);
    let state = state_words(run.state);
    let last = last_event(run.last_event_at, taken_at);
    lines.push(format_args!("  {name}: {state}{last}"));
}

fn counts_line(lines: &mut TerminalLines, run: &Run) {
    let tasks = counted(run.tasks.total, "task", "tasks");
    let (merged, failed) = (run.tasks.merged, run.tasks.failed);
    let in_use = run.places.in_use;
    let places = counted(run.places.limit, "place", "places");
    lines.push(format_args!(
        "    {tasks}: {merged} merged, {failed} failed. {in_use} of {places} in use."
    ));
}

fn next_step_line(lines: &mut TerminalLines, run: &Run) {
    let step = next_step(run);
    lines.push(format_args!("    {step}"));
}

fn startable_line(lines: &mut TerminalLines, startable: &Startable, pools: &[Pool]) {
    let task = task_label(&startable.task);
    let (step, agent) = match &startable.step {
        Step::Merge => (format!("merge {task}: {MERGE_READY}"), None),
        Step::Retry { route } => {
            let agent = route.agent;
            let route = route_words(*route);
            (format!("retry {task}: {RETRY_READY}; {route}"), agent)
        }
        Step::Start { needs, route } => {
            let agent = route.agent;
            let needs = needs_words(needs);
            let route = route_words(*route);
            (format!("start {task}: {needs}; {route}"), agent)
        }
    };
    lines.push(format_args!("    {step}"));
    if let Some(left) = agent.and_then(|agent| left_for_agent(agent, pools)) {
        lines.push(format_args!("      {left}"));
    }
}

fn left_for_agent(agent: &str, pools: &[Pool]) -> Option<String> {
    let shown: Vec<String> = pools
        .iter()
        .filter(|pool| pool.agent == Some(agent))
        .map(short_left)
        .collect();
    (!shown.is_empty()).then(|| shown.join("; "))
}

fn short_left(pool: &Pool) -> String {
    let number = numbered(pool.agent, pool.number);
    let state = match pool.left {
        Left::AtMost { percent } => share_left(percent),
        Left::UsedUp => "used up".to_owned(),
        Left::NoLimit => "no limit".to_owned(),
        Left::Unknown { .. } => "unknown".to_owned(),
    };
    format!("{number}: {state}")
}

fn running_line(lines: &mut TerminalLines, running: &Running, taken_at: Timestamp) {
    let task = task_label(&running.task);
    let since = started(running.since, taken_at);
    let doing = match running.doing {
        Doing::Attempt { route } => {
            let route = route_words(route);
            format!("attempt {since}; {route}")
        }
        Doing::Merge => format!("merge {since}"),
    };
    lines.push(format_args!("    {task}: {doing}"));
}

fn waiting_line(lines: &mut TerminalLines, waiting: &Waiting, places: &Places) {
    let task = task_label(&waiting.task);
    let reasons: Vec<String> = waiting
        .reasons
        .iter()
        .map(|reason| reason_words(reason, places))
        .collect();
    if reasons.is_empty() {
        lines.push(format_args!("    {task}"));
    } else {
        let reasons = reasons.join("; ");
        lines.push(format_args!("    {task}: {reasons}"));
    }
}

fn reason_words(reason: &WaitReason, places: &Places) -> String {
    match reason {
        WaitReason::NeedsTask { tasks } => {
            let tasks = task_numbers(tasks);
            format!("needs {tasks}, not merged yet")
        }
        WaitReason::Blocked { tasks } => {
            let tasks = task_numbers(tasks);
            format!("can't run: it needs {tasks}, which failed")
        }
        WaitReason::NeedsAnswer { question } => match question {
            Some(id) => format!("needs your answer: upstroke answer {id}"),
            None => "needs your answer".to_owned(),
        },
        WaitReason::AnswerNotRead { .. } => "answered; the run hasn't read it yet".to_owned(),
        WaitReason::NeedsRepair { tasks } => {
            let are = by_count(tasks, "is", "are");
            let tasks = task_numbers(tasks);
            format!("{tasks} {are} repairing it")
        }
        WaitReason::BackingOff => "waits a while before trying again".to_owned(),
        WaitReason::BehindRepair { tasks } => {
            let repair = by_count(tasks, "repair", "repairs");
            let holds = by_count(tasks, "holds", "hold");
            let tasks = task_numbers(tasks);
            format!("done; the {repair} of {tasks} {holds} the same files")
        }
        WaitReason::WaitingToMerge => "done; another merge goes first".to_owned(),
        WaitReason::Interrupted => {
            "was under way when the run stopped; a resume settles it".to_owned()
        }
        WaitReason::FilesInUse => "another task holds files it may change".to_owned(),
        WaitReason::NoFreePlace => {
            let (in_use, limit) = (places.in_use, places.limit);
            format!("no free place: {in_use} of {limit} in use")
        }
        WaitReason::RunAtBudget => "the run stopped at its budget".to_owned(),
        WaitReason::RunHalted { tasks } => {
            let tasks = task_numbers(tasks);
            format!("the run halted at {tasks}")
        }
        WaitReason::Unknown => "this version can't say why".to_owned(),
    }
}

fn by_count<'a>(tasks: &[u32], one: &'a str, many: &'a str) -> &'a str {
    if tasks.len() > 1 { many } else { one }
}

fn listed_in(runs: &[Run], section: Section) -> Vec<&Run> {
    runs.iter().filter(|run| lists(section, run)).collect()
}

fn lists(section: Section, run: &Run) -> bool {
    match section {
        Section::CouldStart => !run.could_start.is_empty(),
        Section::Running => !run.running.is_empty(),
        // A run with nothing to start, under way or waiting would otherwise be listed nowhere.
        Section::Waiting => !run.waiting.is_empty() || first_section(run) == Section::Waiting,
    }
}

fn first_section(run: &Run) -> Section {
    if !run.could_start.is_empty() {
        Section::CouldStart
    } else if !run.running.is_empty() {
        Section::Running
    } else {
        Section::Waiting
    }
}

fn run_name(run: &Run) -> String {
    match &run.run {
        Some(id) => format!("run {id}"),
        None => "run with an unusual id".to_owned(),
    }
}

fn state_words(state: RunState) -> &'static str {
    match state {
        RunState::Running => "running",
        RunState::WaitingForAnswers => "waiting for answers",
        RunState::AtRunBudget => "stopped at the run's budget",
        RunState::AtTaskBudget => "stopped at a task's budget",
        RunState::Stopped => "stopped",
    }
}

fn last_event(at: Option<Timestamp>, taken_at: Timestamp) -> String {
    match at {
        Some(at) => format!(", last event {}", age(taken_at, at)),
        None => String::new(),
    }
}

fn next_step(run: &Run) -> String {
    let Some(lead) = continue_lead(run) else {
        return OWN_NEXT_STEPS.to_owned();
    };
    match &run.next_command {
        Some(command) => format!("{lead}: {command}"),
        None => NO_COMMAND.to_owned(),
    }
}

fn continue_lead(run: &Run) -> Option<&'static str> {
    match run.state {
        RunState::Running => None,
        RunState::WaitingForAnswers if run.could_start.is_empty() => {
            Some("Answer its questions, then continue the run")
        }
        RunState::AtRunBudget => Some("Continue the run with a higher budget"),
        RunState::AtTaskBudget => Some("Raise task_usd under [budgets], then continue the run"),
        RunState::WaitingForAnswers | RunState::Stopped => {
            Some("Nothing here starts until you continue the run")
        }
    }
}

fn started(since: Option<Timestamp>, taken_at: Timestamp) -> String {
    match since {
        Some(at) => format!("started {}", age(taken_at, at)),
        None => "under way".to_owned(),
    }
}

fn task_label(task: &Task) -> String {
    let mut inside = task.kind.to_string();
    for name in [&task.id, &task.title].into_iter().flatten() {
        inside.push_str(", ");
        inside.push_str(&quoted(name));
    }
    let label = format!("task {} ({inside})", task.number);
    match task.repair_of {
        Some(original) => format!("{label}, repair of task {original}"),
        None => label,
    }
}

fn route_words(route: Route) -> String {
    let agent = route.agent.unwrap_or("another agent");
    let model = route.model.unwrap_or("a model this version doesn't know");
    match route.effort {
        Some(effort) => format!("{agent}, {model}, {effort} effort"),
        None => format!("{agent}, {model}"),
    }
}

fn needs_words(needs: &[u32]) -> String {
    match needs {
        [] => "it needs no other task".to_owned(),
        [_] => format!("{} is merged", task_numbers(needs)),
        [_, _, ..] => format!("{} are merged", task_numbers(needs)),
    }
}

fn task_numbers(numbers: &[u32]) -> String {
    match numbers {
        [] => "no task".to_owned(),
        [only] => format!("task {only}"),
        [rest @ .., last] => {
            let rest: Vec<String> = rest.iter().map(u32::to_string).collect();
            format!("tasks {} and {last}", rest.join(", "))
        }
    }
}

fn allowance_section(lines: &mut TerminalLines, snapshot: &Snapshot) {
    match &snapshot.allowance {
        Allowance::NotAvailable { reason } => {
            lines.push(format_args!("ALLOWANCE LEFT"));
            lines.push(format_args!("  {}", allowance_gap(reason)));
        }
        Allowance::Read(pools) => pools_section(lines, pools, snapshot.taken_at),
    }
}

fn pools_section(lines: &mut TerminalLines, pools: &Pools, taken_at: Timestamp) {
    lines.push(format_args!("{READ_HEADING}"));
    if pools.pools.is_empty() {
        lines.push(format_args!("  No pools are set up."));
    } else if leaves_out_the_margin(&pools.pools) {
        lines.push(format_args!("  {MARGIN}"));
    }
    for pool in &pools.pools {
        pool_lines(lines, pool, taken_at);
    }
    if let Some(file) = &pools.windows_file {
        lines.push(format_args!("  {}", login_sentence(file.login)));
    }
}

fn pool_lines(lines: &mut TerminalLines, pool: &Pool, taken_at: Timestamp) {
    let label = pool_label(pool);
    let state = pool_state(pool, taken_at);
    lines.push(format_args!("  {label}: {state}"));
    for reading in &pool.windows {
        let window = window_line(reading, taken_at);
        lines.push(format_args!("    {window}"));
    }
    for reading in &pool.left_out {
        let left_out = left_out_line(reading);
        lines.push(format_args!("    {left_out}"));
    }
}

fn not_shown_section(lines: &mut TerminalLines, snapshot: &Snapshot) {
    lines.push(format_args!("NOT SHOWN"));
    runs_not_shown(lines, &snapshot.queue);
    match &snapshot.grants {
        Grants::NotAvailable { reason } => {
            lines.push(format_args!("  Capacity grants: {}", grants_gap(reason)));
        }
    }
    let entries = unmatched_entries(&snapshot.allowance);
    if entries > 0 {
        let noun = counted(entries, "entry", "entries");
        let verb = if entries == 1 { "matches" } else { "match" };
        lines.push(format_args!(
            "  {noun} in the saved windows file {verb} no pool set up here."
        ));
    }
    let warnings = snapshot.hidden_warnings;
    if warnings > 0 {
        let noun = counted(warnings, "warning", "warnings");
        let pronoun = if warnings == 1 { "it" } else { "them" };
        lines.push(format_args!(
            "  {noun} about your settings and usage records. `upstroke capacity` prints {pronoun}."
        ));
    }
    if !snapshot.names_shown {
        lines.push(format_args!(
            "  Pool names, task ids and titles: add --names."
        ));
    }
}

fn runs_not_shown(lines: &mut TerminalLines, queue: &Queue) {
    let runs = match queue {
        Queue::Read(runs) => runs,
        Queue::NotAvailable { .. } => return,
    };
    let counts = [
        (runs.finished_runs, "finished run", "finished runs", "."),
        (runs.older_format_runs, "run", "runs", OLDER_RUNS),
        (runs.unreadable_runs.len(), "run", "runs", UNREADABLE_RUNS),
        (
            runs.folders_without_a_run,
            "folder",
            "folders",
            " without a run.",
        ),
    ];
    for (count, one, many, rest) in counts {
        if count > 0 {
            let noun = counted(count, one, many);
            lines.push(format_args!("  {noun}{rest}"));
        }
    }
}

fn queue_gap(reason: &QueueGap) -> &'static str {
    match reason {
        QueueGap::NoRunsFolder => NO_RUNS_FOLDER,
        QueueGap::RunsFolderUnreadable => "Not shown: the runs folder can't be read.",
        QueueGap::NotReadByThisVersion => "Not shown: this version doesn't read runs yet.",
    }
}

fn allowance_gap(reason: &AllowanceGap) -> &'static str {
    match reason {
        AllowanceGap::SettingsRefused => {
            "Not shown: the settings can't be used. `upstroke capacity` says why."
        }
    }
}

fn grants_gap(reason: &GrantsGap) -> &'static str {
    match reason {
        GrantsGap::NoRunAsksYet => "no run asks the capacity handler yet.",
    }
}

fn login_sentence(login: Login) -> &'static str {
    match login {
        Login::AssumedSame => {
            "The saved windows file is assumed to come from the same logins as these pools."
        }
    }
}

fn read_pools(allowance: &Allowance) -> &[Pool] {
    match allowance {
        Allowance::Read(pools) => &pools.pools,
        Allowance::NotAvailable { .. } => &[],
    }
}

fn unmatched_entries(allowance: &Allowance) -> usize {
    let windows_file = match allowance {
        Allowance::Read(pools) => pools.windows_file.as_ref(),
        Allowance::NotAvailable { .. } => None,
    };
    windows_file.map_or(0, |file| file.unmatched_pools)
}

fn leaves_out_the_margin(pools: &[Pool]) -> bool {
    pools.iter().any(|pool| from_an_estimate(pool.source))
}

fn from_an_estimate(source: Option<Source>) -> bool {
    match source {
        Some(Source::ProviderReport | Source::OwnSpend) => true,
        Some(Source::WindowsFile | Source::RunLog) | None => false,
    }
}

fn pool_label(pool: &Pool) -> String {
    let number = numbered(pool.agent, pool.number);
    let label = match &pool.name {
        Some(name) => format!("{number} {}", quoted(name)),
        None => number,
    };
    match pool.same_account_as {
        Some(first) => {
            let first = numbered(pool.agent, first);
            format!("{label} (same account as {first})")
        }
        None => label,
    }
}

fn numbered(agent: Option<&str>, number: usize) -> String {
    match agent {
        Some(agent) => format!("{agent} pool {number}"),
        None => format!("another agent, pool {number}"),
    }
}

fn quoted(value: &str) -> String {
    let mut out = String::from("\"");
    // `escape_debug` would also write an apostrophe as a code, though between double quotes it
    // needs none, so the pieces between apostrophes are escaped one by one.
    for (index, piece) in value.split('\'').enumerate() {
        if index > 0 {
            out.push('\'');
        }
        out.extend(piece.escape_debug());
    }
    out.push('"');
    out
}

fn pool_state(pool: &Pool, taken_at: Timestamp) -> String {
    match pool.left {
        Left::AtMost { percent } => {
            let share = share_left(percent);
            let from = origin(pool, taken_at);
            let until = resets(pool.resets_at);
            format!("{share}{from}{until}")
        }
        Left::UsedUp => match pool.resets_at {
            Some(reset) => format!("used up until {}", utc_time(reset)),
            None => "used up".to_owned(),
        },
        Left::NoLimit => "no limit".to_owned(),
        Left::Unknown { reason } => unknown_state(reason, pool.resets_at),
    }
}

fn share_left(percent: Percent) -> String {
    match percent.get() {
        0 => "under 1% left".to_owned(),
        share => format!("at most {share}% left"),
    }
}

fn origin(pool: &Pool, taken_at: Timestamp) -> String {
    let (measured, received) = (pool.measured_at, pool.received_at);
    match pool.source {
        Some(Source::WindowsFile) => measurement("measured", measured, received, taken_at),
        Some(Source::ProviderReport) => measurement("reported", measured, received, taken_at),
        Some(Source::OwnSpend) => ", from this month's recorded spend".to_owned(),
        Some(Source::RunLog) | None => String::new(),
    }
}

fn measurement(
    verb: &str,
    measured_at: Option<Timestamp>,
    received_at: Option<Timestamp>,
    taken_at: Timestamp,
) -> String {
    if let Some(measured) = measured_at {
        return format!(", {verb} {}", age(taken_at, measured));
    }
    match received_at {
        Some(received) => {
            let received = age(taken_at, received);
            format!(", received {received}, measurement age unknown")
        }
        None => ", measurement age unknown".to_owned(),
    }
}

fn resets(resets_at: Option<Timestamp>) -> String {
    match resets_at {
        Some(reset) => format!(", resets {}", utc_time(reset)),
        None => String::new(),
    }
}

fn unknown_state(reason: UnknownReason, resets_at: Option<Timestamp>) -> String {
    let words = match reason {
        UnknownReason::LimitWithoutReset => return exhausted(None),
        UnknownReason::LimitResetPassed => return exhausted(resets_at),
        UnknownReason::AgentNotKnown => "this version can't use its agent",
        UnknownReason::OnlyModelsMeasured => "only some of its models were measured",
        UnknownReason::NoUsableReport => NO_USABLE_REPORT,
        UnknownReason::NotMeasured => "nothing has measured it",
        UnknownReason::LeftOut(why) => left_out_words(why),
    };
    format!("unknown: {words}")
}

fn exhausted(resets_at: Option<Timestamp>) -> String {
    let sentence = match resets_at {
        Some(reset) => format!("Its recorded reset was {}.", utc_time(reset)),
        None => "No usable reset time was recorded.".to_owned(),
    };
    format!("{EXHAUSTED} {sentence}")
}

fn left_out_words(reason: LeftOutReason) -> &'static str {
    match reason {
        LeftOutReason::PoolNotRead => "the saved windows file has no reading for it",
        LeftOutReason::WindowNotRead => "the saved windows file couldn't read it",
        LeftOutReason::ReadingFromTheFuture => "its reading is dated in the future",
        LeftOutReason::ReadingTooOld => "its reading is more than 15 minutes old",
        LeftOutReason::WindowResetPassed => "its window has reset since the reading",
        LeftOutReason::ReadingNotUsable => "its reading can't be used",
    }
}

fn window_line(reading: &Window, taken_at: Timestamp) -> String {
    let place = window_name(reading.window, reading.covers);
    let used = reading.used_percent.get();
    let received = Some(reading.received_at);
    let from = measurement("measured", reading.measured_at, received, taken_at);
    let until = match reading.resets_at {
        Some(reset) => format!(", resets {}", utc_time(reset)),
        None => ", no reset time given".to_owned(),
    };
    format!("{place}: {used}% used{from}{until}")
}

fn left_out_line(reading: &LeftOut) -> String {
    let words = left_out_words(reading.reason);
    match reading.window.zip(reading.covers) {
        Some((period, covers)) => {
            let place = window_name(period, covers);
            format!("{place} left out: {words}")
        }
        None => format!("left out: {words}"),
    }
}

fn window_name(period: WindowPeriod, covers: Covers) -> String {
    let length = period_words(period);
    let models = covers_words(covers);
    format!("{length} window ({models})")
}

fn period_words(period: WindowPeriod) -> &'static str {
    match period {
        WindowPeriod::FiveHour => "five-hour",
        WindowPeriod::Week => "week",
    }
}

fn covers_words(covers: Covers) -> &'static str {
    match covers {
        Covers::Account => "whole account",
        Covers::GeminiModels => "Gemini models",
        Covers::OpusModels => "Opus models",
        Covers::SonnetModels => "Sonnet models",
        Covers::HaikuModels => "Haiku models",
        Covers::FableModels => "Fable models",
        Covers::ThirdPartyModels => "third-party models",
    }
}

fn age(taken_at: Timestamp, at: Timestamp) -> String {
    let Some(seconds) = taken_at.unix().checked_sub(at.unix()) else {
        return "at a time ahead of this clock".to_owned();
    };
    if seconds < MINUTE {
        "under a minute ago".to_owned()
    } else if seconds < HOUR {
        format!("{} min ago", seconds / MINUTE)
    } else if seconds < DAY {
        format!("{} h ago", seconds / HOUR)
    } else {
        format!("{} ago", counted(seconds / DAY, "day", "days"))
    }
}

fn counted<N: fmt::Display + PartialEq + From<u8>>(count: N, one: &str, many: &str) -> String {
    let noun = if count == N::from(1) { one } else { many };
    format!("{count} {noun}")
}

fn utc_time(at: Timestamp) -> String {
    let text = at.to_string();
    text.replacen('T', " ", 1).replacen('Z', " UTC", 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capacity::PoolKind;
    use crate::ir::{Effort, TaskKind};
    use crate::overview::{Id, TaskCounts, WindowsFile};

    const TAKEN: u64 = 1_797_948_191;

    const LATER_RESET: u64 = 1_798_189_200;

    const SOON_RESET: u64 = 1_797_958_800;

    const PASSED_RESET: u64 = 1_797_411_600;

    const MISSING_HALVES: [&str; 13] = [
        "Upstroke overview, taken 2026-12-22 14:03:11 UTC",
        concat!(
            "This repository's runs and this machine's pools. ",
            "Nothing was started and no allowance was set aside.",
        ),
        "",
        "RUNS",
        "  Not shown: this version doesn't read runs yet.",
        "",
        "ALLOWANCE LEFT",
        "  Not shown: the settings can't be used. `upstroke capacity` says why.",
        "",
        "NOT SHOWN",
        "  Capacity grants: no run asks the capacity handler yet.",
        "  2 warnings about your settings and usage records. `upstroke capacity` prints them.",
        "  Pool names, task ids and titles: add --names.",
    ];

    const ALLOWANCE_MISSING: &str =
        "ALLOWANCE LEFT\n  Not shown: the settings can't be used. `upstroke capacity` says why.\n";

    const EVERY_FORM: [&str; 13] = [
        "ALLOWANCE LEFT, at most, after each pool's reserve",
        concat!(
            "  Figures that don't come from a saved windows file ",
            "also leave out the pool's safety margin.",
        ),
        concat!(
            "  claude-code pool 1: at most 62% left, measured 2 min ago, ",
            "resets 2026-12-25 09:00:00 UTC",
        ),
        "  claude-code pool 2: used up until 2026-12-22 17:00:00 UTC",
        concat!(
            "  claude-code pool 3 (same account as claude-code pool 2): ",
            "used up until 2026-12-22 17:00:00 UTC",
        ),
        "  codex pool 1: at most 40% left, received 2 min ago, measurement age unknown",
        "  codex pool 2: under 1% left, from this month's recorded spend",
        "  codex pool 3: at most 12% left, reported 3 h ago",
        concat!(
            "  codex pool 4: Exhaustion recorded. Current allowance unknown. ",
            "Its recorded reset was 2026-12-16 09:00:00 UTC.",
        ),
        concat!(
            "  codex pool 5: Exhaustion recorded. Current allowance unknown. ",
            "No usable reset time was recorded.",
        ),
        "  copilot pool 1: no limit",
        "  copilot pool 2: unknown: the saved windows file has no reading for it",
        "  another agent, pool 1: unknown: this version can't use its agent",
    ];

    const NAMES_LINE: &str =
        "Names are shown: pool names, task ids and titles can identify an account.";

    const WINDOW_FORMS: [&str; 6] = [
        "ALLOWANCE LEFT, at most, after each pool's reserve",
        concat!(
            "  claude-code pool 1 \"work\": at most 62% left, measured 2 min ago, ",
            "resets 2026-12-25 09:00:00 UTC",
        ),
        concat!(
            "    week window (whole account): 18% used, measured 2 min ago, ",
            "resets 2026-12-25 09:00:00 UTC",
        ),
        concat!(
            "    week window (Opus models): 40% used, received 2 min ago, ",
            "measurement age unknown, no reset time given",
        ),
        "    five-hour window (whole account) left out: its window has reset since the reading",
        "  The saved windows file is assumed to come from the same logins as these pools.",
    ];

    const RUNS_MISSING: &str = "RUNS\n  Not shown: this version doesn't read runs yet.\n";

    const STILL_STOP_LINE: &str =
        "A budget, a spending approval or a used-up pool can still stop any of these.";

    const IN_RUN_ORDER: &str = concat!(
        "  In each run's own order, not a recommendation. ",
        "Each could start on its own; together they may not all fit.",
    );

    const STOPPED_RUN: &str = "01KXB3M9Q2T7V5W8Y1Z4C6D0EF";

    const RUNNING_RUN: &str = "01KXC7N4R8S2V6W0Y3Z5A9B1DG";

    const ASTRA: Route = Route {
        agent: Some("codex"),
        model: Some("gpt-6.2-astra"),
        effort: Some(Effort::High),
    };

    const SONNET: Route = Route {
        agent: Some("claude-code"),
        model: Some("claude-sonnet-5-5"),
        effort: Some(Effort::Medium),
    };

    const NOBODY: Route = Route {
        agent: None,
        model: None,
        effort: None,
    };

    const UNKNOWN_MODEL: Route = Route {
        agent: Some("codex"),
        model: None,
        effort: Some(Effort::High),
    };

    const EXAMPLE: [&str; 19] = [
        "COULD START NOW",
        IN_RUN_ORDER,
        "  run 01KXB3M9Q2T7V5W8Y1Z4C6D0EF: stopped, last event 12 min ago",
        "    6 tasks: 2 merged, 0 failed. 0 of 2 places in use.",
        concat!(
            "    Nothing here starts until you continue the run: ",
            "upstroke resume 01KXB3M9Q2T7V5W8Y1Z4C6D0EF",
        ),
        "    merge task 2 (fix): its attempt passed and it is first in line",
        concat!(
            "    retry task 3 (docs): its last attempt may be tried again; ",
            "codex, gpt-6.2-astra, high effort",
        ),
        concat!(
            "    start task 4 (test): tasks 1 and 6 are merged; ",
            "claude-code, claude-sonnet-5-5, medium effort",
        ),
        "",
        "RUNNING",
        "  run 01KXC7N4R8S2V6W0Y3Z5A9B1DG: running, last event 1 min ago",
        "    3 tasks: 1 merged, 0 failed. 2 of 2 places in use.",
        "    It starts its own next steps.",
        "    task 2 (implement): attempt started 12 min ago; codex, gpt-6.2-astra, high effort",
        "    task 3 (test): merge started 4 min ago",
        "",
        "WAITING",
        "  run 01KXB3M9Q2T7V5W8Y1Z4C6D0EF",
        "    task 5 (docs): this version can't say why",
    ];

    fn missing_halves(queue: QueueGap, names_shown: bool, hidden_warnings: usize) -> Snapshot {
        Snapshot {
            schema: crate::overview::SCHEMA,
            upstroke_version: "0.1.0",
            taken_at: Timestamp::from_unix(TAKEN),
            names_shown,
            queue: Queue::NotAvailable { reason: queue },
            allowance: Allowance::NotAvailable {
                reason: AllowanceGap::SettingsRefused,
            },
            grants: Grants::NotAvailable {
                reason: GrantsGap::NoRunAsksYet,
            },
            hidden_warnings,
        }
    }

    fn joined(lines: &[&str]) -> String {
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    fn with_pools(pools: Vec<Pool>) -> Snapshot {
        let mut snapshot = missing_halves(QueueGap::NotReadByThisVersion, false, 2);
        snapshot.allowance = Allowance::Read(Pools {
            pools,
            windows_file: None,
        });
        snapshot
    }

    fn named_with_file(pools: Vec<Pool>, unmatched_pools: usize) -> Snapshot {
        let mut snapshot = missing_halves(QueueGap::NotReadByThisVersion, true, 2);
        let windows_file = WindowsFile {
            login: Login::AssumedSame,
            unmatched_pools,
        };
        snapshot.allowance = Allowance::Read(Pools {
            pools,
            windows_file: Some(windows_file),
        });
        snapshot
    }

    fn with_allowance(section: &[&str]) -> String {
        let missing = joined(&MISSING_HALVES);
        assert!(missing.contains(ALLOWANCE_MISSING), "{missing}");
        missing.replacen(ALLOWANCE_MISSING, &joined(section), 1)
    }

    fn pool(agent: Option<&'static str>, number: usize, left: Left) -> Pool {
        Pool {
            agent,
            number,
            name: None,
            kind: PoolKind::SubscriptionWindow,
            same_account_as: None,
            reserve_percent: Percent::rounded_up(1_000),
            safety_margin_percent: Percent::rounded_up(1_500),
            left,
            resets_at: None,
            source: None,
            measured_at: None,
            received_at: None,
            windows: Vec::new(),
            left_out: Vec::new(),
        }
    }

    fn at_most(basis_points: u32) -> Left {
        Left::AtMost {
            percent: Percent::rounded_down(basis_points),
        }
    }

    fn unknown(reason: UnknownReason) -> Left {
        Left::Unknown { reason }
    }

    fn ago(seconds: u64) -> Timestamp {
        Timestamp::from_unix(TAKEN - seconds)
    }

    fn with_queue(runs: Vec<Run>, unreadable_runs: Vec<Option<Id>>) -> Snapshot {
        let mut snapshot = missing_halves(QueueGap::NotReadByThisVersion, false, 2);
        snapshot.queue = Queue::Read(Runs {
            runs,
            finished_runs: 0,
            older_format_runs: 0,
            unreadable_runs,
            folders_without_a_run: 0,
        });
        snapshot
    }

    fn with_runs(sections: &[&str], listed: bool) -> String {
        let missing = joined(&MISSING_HALVES);
        assert!(missing.contains(RUNS_MISSING), "{missing}");
        let read = missing.replacen(RUNS_MISSING, &joined(sections), 1);
        if listed {
            format!("{read}\n{STILL_STOP_LINE}\n")
        } else {
            read
        }
    }

    fn not_shown_first(text: &str, line: &str) -> String {
        text.replacen("NOT SHOWN\n", &format!("NOT SHOWN\n{line}\n"), 1)
    }

    fn with_counts(counts: [usize; 4]) -> Snapshot {
        let [finished, older, unreadable, folders] = counts;
        let mut snapshot = missing_halves(QueueGap::NotReadByThisVersion, false, 2);
        snapshot.queue = Queue::Read(Runs {
            runs: Vec::new(),
            finished_runs: finished,
            older_format_runs: older,
            unreadable_runs: vec![None; unreadable],
            folders_without_a_run: folders,
        });
        snapshot
    }

    fn unfinished(id: &str, state: RunState, last_event: u64) -> Run {
        Run {
            run: Id::run(id),
            state,
            last_event_at: Some(ago(last_event)),
            places: places(0, 2),
            tasks: counts(6, 2, 0),
            next_command: Some(format!("upstroke resume {id}")),
            could_start: Vec::new(),
            running: Vec::new(),
            waiting: Vec::new(),
        }
    }

    fn places(in_use: u32, limit: u32) -> Places {
        Places { limit, in_use }
    }

    fn counts(total: u32, merged: u32, failed: u32) -> TaskCounts {
        TaskCounts {
            total,
            merged,
            failed,
        }
    }

    fn task(number: u32, kind: TaskKind) -> Task {
        Task {
            number,
            repair_of: None,
            kind,
            id: None,
            title: None,
        }
    }

    fn merge(number: u32, kind: TaskKind) -> Startable {
        Startable {
            task: task(number, kind),
            step: Step::Merge,
        }
    }

    fn waiting(number: u32, kind: TaskKind) -> Waiting {
        Waiting {
            task: task(number, kind),
            reasons: vec![WaitReason::Unknown],
        }
    }

    fn example_stopped() -> Run {
        let retry = Startable {
            task: task(3, TaskKind::Docs),
            step: Step::Retry { route: ASTRA },
        };
        let start = Startable {
            task: task(4, TaskKind::Test),
            step: Step::Start {
                needs: vec![1, 6],
                route: SONNET,
            },
        };
        Run {
            could_start: vec![merge(2, TaskKind::Fix), retry, start],
            waiting: vec![waiting(5, TaskKind::Docs)],
            ..unfinished(STOPPED_RUN, RunState::Stopped, 12 * MINUTE + 30)
        }
    }

    fn example_running() -> Run {
        let attempt = Running {
            task: task(2, TaskKind::Implement),
            doing: Doing::Attempt { route: ASTRA },
            since: Some(ago(12 * MINUTE)),
        };
        let merging = Running {
            task: task(3, TaskKind::Test),
            doing: Doing::Merge,
            since: Some(ago(4 * MINUTE + 59)),
        };
        Run {
            places: places(2, 2),
            tasks: counts(3, 1, 0),
            next_command: None,
            running: vec![attempt, merging],
            ..unfinished(RUNNING_RUN, RunState::Running, MINUTE + 5)
        }
    }

    #[test]
    fn both_halves_missing_and_two_hidden_warnings_read_exactly_as_the_format_says() {
        let snapshot = missing_halves(QueueGap::NotReadByThisVersion, false, 2);
        assert_eq!(snapshot.to_text(), joined(&MISSING_HALVES));
    }

    #[test]
    fn each_other_reason_for_missing_runs_takes_the_place_of_the_runs_line() {
        let not_read = "  Not shown: this version doesn't read runs yet.";
        let no_folder = concat!(
            "  No runs found here. Upstroke looks in the current directory only, ",
            "so run this where the run was started.",
        );
        let unreadable = "  Not shown: the runs folder can't be read.";
        let reasons = [
            (QueueGap::NoRunsFolder, no_folder),
            (QueueGap::RunsFolderUnreadable, unreadable),
        ];
        for (reason, line) in reasons {
            let expected = joined(&MISSING_HALVES).replace(not_read, line);
            assert_eq!(missing_halves(reason, false, 2).to_text(), expected);
        }
    }

    #[test]
    fn with_names_shown_the_third_line_says_so_and_not_shown_leaves_out_the_names_line() {
        let names = "Names are shown: pool names, task ids and titles can identify an account.";
        let mut expected = MISSING_HALVES.to_vec();
        expected.retain(|line| !line.ends_with("add --names."));
        expected.insert(2, names);
        let text = missing_halves(QueueGap::NotReadByThisVersion, true, 2).to_text();
        assert_eq!(text, joined(&expected));
    }

    #[test]
    fn one_hidden_warning_is_counted_in_the_singular_and_none_leaves_the_line_out() {
        let one = missing_halves(QueueGap::NotReadByThisVersion, false, 1).to_text();
        let singular = joined(&MISSING_HALVES)
            .replace("2 warnings", "1 warning")
            .replace("prints them", "prints it");
        assert_eq!(one, singular);
        let none = missing_halves(QueueGap::NotReadByThisVersion, false, 0).to_text();
        let mut expected = MISSING_HALVES.to_vec();
        expected.retain(|line| !line.contains("warning"));
        assert_eq!(none, joined(&expected));
    }

    #[test]
    fn no_text_with_a_missing_half_says_that_nothing_could_start() {
        let reasons = [
            QueueGap::NoRunsFolder,
            QueueGap::RunsFolderUnreadable,
            QueueGap::NotReadByThisVersion,
        ];
        for reason in reasons {
            for names_shown in [false, true] {
                for hidden_warnings in 0..3 {
                    let snapshot = missing_halves(reason.clone(), names_shown, hidden_warnings);
                    let text = snapshot.to_text().to_lowercase();
                    assert!(!text.contains("could start"), "{text}");
                    assert!(!text.contains("no unfinished run"), "{text}");
                }
            }
        }
    }

    #[test]
    fn every_form_of_a_pool_line_reads_exactly_as_the_format_says() {
        let claude = Some("claude-code");
        let codex = Some("codex");
        let copilot = Some("copilot");
        let measured = Pool {
            resets_at: Some(Timestamp::from_unix(LATER_RESET)),
            source: Some(Source::WindowsFile),
            measured_at: Some(ago(120)),
            received_at: Some(ago(60)),
            ..pool(claude, 1, at_most(6_245))
        };
        let used_up = Pool {
            resets_at: Some(Timestamp::from_unix(SOON_RESET)),
            source: Some(Source::RunLog),
            ..pool(claude, 2, Left::UsedUp)
        };
        let same_account = Pool {
            number: 3,
            same_account_as: Some(2),
            ..used_up.clone()
        };
        let received = Pool {
            source: Some(Source::WindowsFile),
            received_at: Some(ago(120)),
            ..pool(codex, 1, at_most(4_000))
        };
        let spend = Pool {
            kind: PoolKind::Credits,
            source: Some(Source::OwnSpend),
            measured_at: Some(ago(0)),
            ..pool(codex, 2, at_most(99))
        };
        let reported = Pool {
            source: Some(Source::ProviderReport),
            measured_at: Some(ago(3 * HOUR + 125)),
            received_at: Some(ago(3 * HOUR + 125)),
            ..pool(codex, 3, at_most(1_250))
        };
        let reset_passed = Pool {
            resets_at: Some(Timestamp::from_unix(PASSED_RESET)),
            source: Some(Source::RunLog),
            ..pool(codex, 4, unknown(UnknownReason::LimitResetPassed))
        };
        let no_reset = Pool {
            source: Some(Source::RunLog),
            ..pool(codex, 5, unknown(UnknownReason::LimitWithoutReset))
        };
        let unmetered = Pool {
            kind: PoolKind::Unmetered,
            ..pool(copilot, 1, Left::NoLimit)
        };
        let not_read = unknown(UnknownReason::LeftOut(LeftOutReason::PoolNotRead));
        let pools = vec![
            measured,
            used_up,
            same_account,
            received,
            spend,
            reported,
            reset_passed,
            no_reset,
            unmetered,
            pool(copilot, 2, not_read),
            pool(None, 1, unknown(UnknownReason::AgentNotKnown)),
        ];
        assert_eq!(with_pools(pools).to_text(), with_allowance(&EVERY_FORM));
    }

    #[test]
    fn with_no_pools_set_up_the_allowance_section_says_so() {
        let section = [
            "ALLOWANCE LEFT, at most, after each pool's reserve",
            "  No pools are set up.",
        ];
        assert_eq!(with_pools(Vec::new()).to_text(), with_allowance(&section));
    }

    #[test]
    fn an_age_is_rounded_down_to_its_largest_unit_and_a_later_time_is_ahead_of_this_clock() {
        let taken = Timestamp::from_unix(TAKEN);
        let ages = [
            (0, "under a minute ago"),
            (59, "under a minute ago"),
            (60, "1 min ago"),
            (3_599, "59 min ago"),
            (3_600, "1 h ago"),
            (86_399, "23 h ago"),
            (86_400, "1 day ago"),
            (172_800, "2 days ago"),
        ];
        for (seconds, words) in ages {
            assert_eq!(age(taken, ago(seconds)), words, "{seconds} seconds");
        }
        let ahead = Timestamp::from_unix(TAKEN + 1);
        assert_eq!(age(taken, ahead), "at a time ahead of this clock");
    }

    #[test]
    fn a_named_pool_with_windows_and_a_saved_file_reads_exactly_as_the_format_says() {
        let later = Some(Timestamp::from_unix(LATER_RESET));
        let account = Window {
            window: WindowPeriod::Week,
            covers: Covers::Account,
            used_percent: Percent::rounded_up(1_800),
            resets_at: later,
            measured_at: Some(ago(120)),
            received_at: ago(60),
        };
        let opus = Window {
            window: WindowPeriod::Week,
            covers: Covers::OpusModels,
            used_percent: Percent::rounded_up(4_000),
            resets_at: None,
            measured_at: None,
            received_at: ago(120),
        };
        let reset_passed = LeftOut {
            window: Some(WindowPeriod::FiveHour),
            covers: Some(Covers::Account),
            reason: LeftOutReason::WindowResetPassed,
        };
        let work = Pool {
            name: Some("work".to_owned()),
            reserve_percent: Percent::rounded_up(2_000),
            resets_at: later,
            source: Some(Source::WindowsFile),
            measured_at: Some(ago(120)),
            received_at: Some(ago(60)),
            windows: vec![account, opus],
            left_out: vec![reset_passed],
            ..pool(Some("claude-code"), 1, at_most(6_200))
        };
        let mut whole = MISSING_HALVES.to_vec();
        whole.retain(|line| !line.ends_with("add --names."));
        whole.insert(2, NAMES_LINE);
        let names_shown = joined(&whole);
        assert!(names_shown.contains(ALLOWANCE_MISSING), "{names_shown}");
        let section = joined(&WINDOW_FORMS);
        let expected = names_shown.replacen(ALLOWANCE_MISSING, &section, 1);
        assert_eq!(named_with_file(vec![work], 0).to_text(), expected);
    }

    #[test]
    fn each_model_family_is_named_and_a_left_out_reading_with_no_window_says_only_why() {
        let families = [
            (Covers::Account, "whole account"),
            (Covers::GeminiModels, "Gemini models"),
            (Covers::OpusModels, "Opus models"),
            (Covers::SonnetModels, "Sonnet models"),
            (Covers::HaikuModels, "Haiku models"),
            (Covers::FableModels, "Fable models"),
            (Covers::ThirdPartyModels, "third-party models"),
        ];
        for (covers, words) in families {
            let left_out = LeftOut {
                window: Some(WindowPeriod::Week),
                covers: Some(covers),
                reason: LeftOutReason::ReadingNotUsable,
            };
            let expected = format!("week window ({words}) left out: its reading can't be used");
            assert_eq!(left_out_line(&left_out), expected);
        }
        let no_window = LeftOut {
            window: None,
            covers: None,
            reason: LeftOutReason::PoolNotRead,
        };
        let unread = Pool {
            left_out: vec![no_window],
            ..pool(Some("codex"), 1, unknown(UnknownReason::NotMeasured))
        };
        let text = with_pools(vec![unread]).to_text();
        let lines = [
            "  codex pool 1: unknown: nothing has measured it",
            "    left out: the saved windows file has no reading for it",
        ];
        assert!(text.contains(&joined(&lines)), "{text}");
    }

    #[test]
    fn no_control_invisible_separator_quote_or_backslash_in_a_name_reaches_the_text_raw() {
        let name = "a\u{1b}b\u{7}c\nd\u{202e}e\u{200b}f\u{2028}g\"h\\i";
        let codes = r#""a\u{1b}b\u{7}c\nd\u{202e}e\u{200b}f\u{2028}g\"h\\i""#;
        assert_eq!(quoted(name), codes);
        let named = Pool {
            name: Some(name.to_owned()),
            ..pool(Some("codex"), 1, Left::NoLimit)
        };
        let plain = Pool {
            name: Some("plain".to_owned()),
            ..named.clone()
        };
        let text = named_with_file(vec![named], 0).to_text();
        let line = format!("  codex pool 1 {codes}: no limit");
        assert!(text.lines().any(|each| each == line), "{text}");
        for raw in ['\u{1b}', '\u{7}', '\u{202e}', '\u{200b}', '\u{2028}'] {
            assert!(!text.contains(raw), "{raw:?} reached {text:?}");
        }
        let plain_text = named_with_file(vec![plain], 0).to_text();
        assert_eq!(text.lines().count(), plain_text.lines().count());
    }

    #[test]
    fn apostrophes_accents_and_curly_quotes_in_a_name_stand_unchanged_between_its_quotes() {
        let name = "na\u{ef}ve \u{2013} caf\u{e9}\u{2019}s \u{201c}x\u{201d} isn't";
        assert_eq!(quoted(name), format!("\"{name}\""));
        assert_eq!(quoted("'twas'"), "\"'twas'\"");
        let named = Pool {
            name: Some(name.to_owned()),
            ..pool(Some("codex"), 1, Left::NoLimit)
        };
        let text = named_with_file(vec![named], 0).to_text();
        let line = format!("  codex pool 1 \"{name}\": no limit\n");
        assert!(text.contains(&line), "{text}");
    }

    #[test]
    fn entries_of_the_saved_file_that_match_no_pool_are_counted_under_not_shown() {
        let grants = "  Capacity grants: no run asks the capacity handler yet.\n";
        let none = named_with_file(Vec::new(), 0).to_text();
        assert!(none.contains(grants), "{none}");
        assert!(!none.contains("no pool set up here"), "{none}");
        let one = "  1 entry in the saved windows file matches no pool set up here.";
        let two = "  2 entries in the saved windows file match no pool set up here.";
        for (unmatched, line) in [(1, one), (2, two)] {
            let expected = none.replacen(grants, &format!("{grants}{line}\n"), 1);
            let text = named_with_file(Vec::new(), unmatched).to_text();
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn runs_that_were_read_fill_three_sections_exactly_as_the_format_says() {
        let snapshot = with_queue(vec![example_stopped(), example_running()], Vec::new());
        assert_eq!(snapshot.to_text(), with_runs(&EXAMPLE, true));
    }

    #[test]
    fn with_no_unfinished_runs_the_first_section_alone_says_so_and_nothing_closes_the_text() {
        let text = with_queue(Vec::new(), Vec::new()).to_text();
        let section = ["COULD START NOW", "  No unfinished runs."];
        assert_eq!(text, with_runs(&section, false));
    }

    #[test]
    fn a_run_with_nothing_that_could_start_shows_its_state_where_it_first_appears() {
        let asking = Run {
            places: places(0, 3),
            tasks: counts(4, 1, 1),
            waiting: vec![waiting(4, TaskKind::Test)],
            ..unfinished(STOPPED_RUN, RunState::WaitingForAnswers, 2 * HOUR)
        };
        let text = with_queue(vec![example_running(), asking], Vec::new()).to_text();
        let sections = [
            "COULD START NOW",
            "  Nothing could start now.",
            "",
            "RUNNING",
            "  run 01KXC7N4R8S2V6W0Y3Z5A9B1DG: running, last event 1 min ago",
            "    3 tasks: 1 merged, 0 failed. 2 of 2 places in use.",
            "    It starts its own next steps.",
            "    task 2 (implement): attempt started 12 min ago; codex, gpt-6.2-astra, high effort",
            "    task 3 (test): merge started 4 min ago",
            "",
            "WAITING",
            "  run 01KXB3M9Q2T7V5W8Y1Z4C6D0EF: waiting for answers, last event 2 h ago",
            "    4 tasks: 1 merged, 1 failed. 0 of 3 places in use.",
            concat!(
                "    Answer its questions, then continue the run: ",
                "upstroke resume 01KXB3M9Q2T7V5W8Y1Z4C6D0EF",
            ),
            "    task 4 (test): this version can't say why",
        ];
        assert_eq!(text, with_runs(&sections, true));
    }

    #[test]
    fn each_state_has_its_own_words_and_its_own_next_step() {
        let command = format!("upstroke resume {STOPPED_RUN}");
        let with_command = |lead: &str| format!("{lead}: {command}");
        let continued = with_command("Nothing here starts until you continue the run");
        let cases = [
            (
                RunState::Running,
                false,
                "running",
                "It starts its own next steps.".to_owned(),
            ),
            (
                RunState::WaitingForAnswers,
                false,
                "waiting for answers",
                with_command("Answer its questions, then continue the run"),
            ),
            (
                RunState::WaitingForAnswers,
                true,
                "waiting for answers",
                continued.clone(),
            ),
            (
                RunState::AtRunBudget,
                false,
                "stopped at the run's budget",
                with_command("Continue the run with a higher budget"),
            ),
            (
                RunState::AtTaskBudget,
                false,
                "stopped at a task's budget",
                with_command("Raise task_usd under [budgets], then continue the run"),
            ),
            (RunState::Stopped, false, "stopped", continued),
        ];
        for (state, could_start, words, step) in cases {
            let mut run = unfinished(STOPPED_RUN, state, 12 * MINUTE);
            if could_start {
                run.could_start = vec![merge(2, TaskKind::Fix)];
            }
            assert_eq!(state_words(state), words);
            assert_eq!(next_step(&run), step, "{words}");
        }
        let without = Run {
            next_command: None,
            ..unfinished(STOPPED_RUN, RunState::AtRunBudget, 12 * MINUTE)
        };
        let no_command = "This version can't print the command that continues it.";
        assert_eq!(next_step(&without), no_command);
    }

    #[test]
    fn runs_that_couldnt_be_read_make_the_first_section_say_the_list_may_be_short() {
        let none_listed = with_queue(Vec::new(), vec![Id::run(STOPPED_RUN), None]).to_text();
        let two = "  This list may be short: 2 runs couldn't be read.";
        let section = ["COULD START NOW", "  No unfinished runs.", two];
        let counted_two = "  2 runs that couldn't be read. `upstroke status <id>` says why.";
        let none_expected = not_shown_first(&with_runs(&section, false), counted_two);
        assert_eq!(none_listed, none_expected);
        let runs = vec![example_stopped(), example_running()];
        let one_listed = with_queue(runs, vec![None]).to_text();
        let mut expected = EXAMPLE.to_vec();
        expected.insert(2, "  This list may be short: 1 run couldn't be read.");
        let counted_one = "  1 run that couldn't be read. `upstroke status <id>` says why.";
        let one_expected = not_shown_first(&with_runs(&expected, true), counted_one);
        assert_eq!(one_listed, one_expected);
    }

    #[test]
    fn an_unusual_id_an_unknown_agent_or_model_and_a_missing_effort_read_in_words() {
        let retry = Startable {
            task: task(3, TaskKind::Docs),
            step: Step::Retry { route: NOBODY },
        };
        let start = Startable {
            task: task(2, TaskKind::Test),
            step: Step::Start {
                needs: vec![1],
                route: UNKNOWN_MODEL,
            },
        };
        let run = Run {
            run: None,
            places: places(0, 1),
            tasks: counts(3, 1, 0),
            next_command: None,
            could_start: vec![retry, start],
            ..unfinished(STOPPED_RUN, RunState::Stopped, 3 * HOUR)
        };
        let section = [
            "COULD START NOW",
            IN_RUN_ORDER,
            "  run with an unusual id: stopped, last event 3 h ago",
            "    3 tasks: 1 merged, 0 failed. 0 of 1 place in use.",
            "    This version can't print the command that continues it.",
            concat!(
                "    retry task 3 (docs): its last attempt may be tried again; ",
                "another agent, a model this version doesn't know",
            ),
            concat!(
                "    start task 2 (test): task 1 is merged; ",
                "codex, a model this version doesn't know, high effort",
            ),
            "",
            "RUNNING",
            "  No task is running.",
            "",
            "WAITING",
            "  No task is waiting.",
        ];
        let text = with_queue(vec![run], Vec::new()).to_text();
        assert_eq!(text, with_runs(&section, true));
    }

    #[test]
    fn a_repair_names_the_task_it_repairs_and_a_task_id_and_title_stand_quoted_after_the_kind() {
        let mut repair = merge(11, TaskKind::Fix);
        repair.task.repair_of = Some(2);
        let mut named = waiting(4, TaskKind::Test);
        named.task.id = Some("t-json".to_owned());
        named.task.title = Some("Write the JSON".to_owned());
        let mut titled = waiting(7, TaskKind::Docs);
        titled.task.title = Some("Fix the \"x\" parser's\nend".to_owned());
        let run = Run {
            could_start: vec![repair],
            waiting: vec![named, titled],
            ..unfinished(STOPPED_RUN, RunState::Stopped, 12 * MINUTE)
        };
        let text = with_queue(vec![run], Vec::new()).to_text();
        let lines = [
            concat!(
                "    merge task 11 (fix), repair of task 2: ",
                "its attempt passed and it is first in line",
            ),
            r#"    task 4 (test, "t-json", "Write the JSON"): this version can't say why"#,
            r#"    task 7 (docs, "Fix the \"x\" parser's\nend"): this version can't say why"#,
        ];
        for line in lines {
            assert!(text.lines().any(|each| each == line), "{line:?} in {text}");
        }
    }

    #[test]
    fn task_numbers_are_joined_with_commas_and_a_last_and() {
        assert_eq!(task_numbers(&[2]), "task 2");
        assert_eq!(task_numbers(&[4, 5]), "tasks 4 and 5");
        assert_eq!(task_numbers(&[4, 5, 7]), "tasks 4, 5 and 7");
        assert_eq!(needs_words(&[1]), "task 1 is merged");
        assert_eq!(needs_words(&[4, 5, 7]), "tasks 4, 5 and 7 are merged");
        assert_eq!(needs_words(&[]), "it needs no other task");
    }

    #[test]
    fn each_of_the_fourteen_reasons_a_task_waits_reads_as_its_own_words_on_the_tasks_line() {
        let asked = format!("q-{STOPPED_RUN}");
        let answer = format!("needs your answer: upstroke answer {asked}");
        let question = Id::question(&asked);
        let table: [(WaitReason, &str); 15] = [
            (
                WaitReason::NeedsTask { tasks: vec![2] },
                "needs task 2, not merged yet",
            ),
            (
                WaitReason::Blocked { tasks: vec![8] },
                "can't run: it needs task 8, which failed",
            ),
            (WaitReason::NeedsAnswer { question }, answer.as_str()),
            (
                WaitReason::NeedsAnswer { question: None },
                "needs your answer",
            ),
            (
                WaitReason::AnswerNotRead { question: None },
                "answered; the run hasn't read it yet",
            ),
            (
                WaitReason::NeedsRepair { tasks: vec![11] },
                "task 11 is repairing it",
            ),
            (WaitReason::BackingOff, "waits a while before trying again"),
            (
                WaitReason::BehindRepair { tasks: vec![2] },
                "done; the repair of task 2 holds the same files",
            ),
            (WaitReason::WaitingToMerge, "done; another merge goes first"),
            (
                WaitReason::Interrupted,
                "was under way when the run stopped; a resume settles it",
            ),
            (
                WaitReason::FilesInUse,
                "another task holds files it may change",
            ),
            (WaitReason::NoFreePlace, "no free place: 2 of 2 in use"),
            (WaitReason::RunAtBudget, "the run stopped at its budget"),
            (
                WaitReason::RunHalted { tasks: vec![9] },
                "the run halted at task 9",
            ),
            (WaitReason::Unknown, "this version can't say why"),
        ];
        for (reason, words) in table {
            let mut waits = waiting(5, TaskKind::Docs);
            waits.reasons = vec![reason];
            let run = Run {
                places: places(2, 2),
                waiting: vec![waits],
                ..unfinished(STOPPED_RUN, RunState::Stopped, 12 * MINUTE)
            };
            let text = with_queue(vec![run], Vec::new()).to_text();
            let line = format!("    task 5 (docs): {words}");
            assert!(text.lines().any(|each| each == line), "{line:?} in {text}");
        }
    }

    #[test]
    fn two_reasons_share_one_line_and_a_task_with_no_reason_shows_its_label_alone() {
        let mut both = waiting(5, TaskKind::Docs);
        both.reasons = vec![
            WaitReason::NeedsTask { tasks: vec![2, 3] },
            WaitReason::FilesInUse,
        ];
        let mut none = waiting(6, TaskKind::Test);
        none.reasons.clear();
        let run = Run {
            waiting: vec![both, none],
            ..unfinished(STOPPED_RUN, RunState::Stopped, 12 * MINUTE)
        };
        let text = with_queue(vec![run], Vec::new()).to_text();
        let lines = [
            "WAITING",
            "  run 01KXB3M9Q2T7V5W8Y1Z4C6D0EF: stopped, last event 12 min ago",
            "    6 tasks: 2 merged, 0 failed. 0 of 2 places in use.",
            concat!(
                "    Nothing here starts until you continue the run: ",
                "upstroke resume 01KXB3M9Q2T7V5W8Y1Z4C6D0EF",
            ),
            concat!(
                "    task 5 (docs): needs tasks 2 and 3, not merged yet; ",
                "another task holds files it may change",
            ),
            "    task 6 (test)",
        ];
        assert!(text.contains(&joined(&lines)), "{text}");
    }

    #[test]
    fn not_shown_starts_with_each_count_of_runs_that_isnt_0_in_the_singular_or_the_plural() {
        let rows = [
            ("1 finished run.", "2 finished runs."),
            (
                "1 run from an older version of Upstroke, which the overview doesn't read.",
                "2 runs from an older version of Upstroke, which the overview doesn't read.",
            ),
            (
                "1 run that couldn't be read. `upstroke status <id>` says why.",
                "2 runs that couldn't be read. `upstroke status <id>` says why.",
            ),
            ("1 folder without a run.", "2 folders without a run."),
        ];
        for (row, (one, two)) in rows.into_iter().enumerate() {
            for (count, line) in [(0, None), (1, Some(one)), (2, Some(two))] {
                let mut counts = [0; 4];
                counts[row] = count;
                let text = with_counts(counts).to_text();
                let expected = match line {
                    Some(line) => format!("NOT SHOWN\n  {line}\n  Capacity grants: "),
                    None => "NOT SHOWN\n  Capacity grants: ".to_owned(),
                };
                assert!(text.contains(&expected), "{expected:?} in {text}");
            }
        }
        let all = with_counts([12, 3, 2, 1]).to_text();
        let lines = [
            "NOT SHOWN",
            "  12 finished runs.",
            "  3 runs from an older version of Upstroke, which the overview doesn't read.",
            "  2 runs that couldn't be read. `upstroke status <id>` says why.",
            "  1 folder without a run.",
            "  Capacity grants: no run asks the capacity handler yet.",
        ];
        assert!(all.contains(&joined(&lines)), "{all}");
    }

    #[test]
    fn under_a_start_or_a_retry_one_line_gives_what_is_left_in_that_agents_pools() {
        let retry = concat!(
            "    retry task 3 (docs): its last attempt may be tried again; ",
            "codex, gpt-6.2-astra, high effort",
        );
        let start = concat!(
            "    start task 4 (test): tasks 1 and 6 are merged; ",
            "claude-code, claude-sonnet-5-5, medium effort",
        );
        let claude = "      claude-code pool 1: at most 62% left; claude-code pool 2: unknown";
        let codex = "      codex pool 1: used up; codex pool 2: no limit";
        let claude_code = Some("claude-code");
        let claude_pools = vec![
            pool(claude_code, 1, at_most(6_245)),
            pool(claude_code, 2, unknown(UnknownReason::NotMeasured)),
        ];
        let mut every_pool = claude_pools.clone();
        every_pool.push(pool(Some("codex"), 1, Left::UsedUp));
        every_pool.push(pool(Some("codex"), 2, Left::NoLimit));
        let cases = [
            (Some(every_pool), vec![retry, codex, start, claude]),
            (Some(claude_pools), vec![retry, start, claude]),
            (None, vec![retry, start, "", "RUNNING"]),
        ];
        for (pools, lines) in cases {
            let mut snapshot = with_queue(vec![example_stopped()], Vec::new());
            if let Some(pools) = pools {
                snapshot.allowance = Allowance::Read(Pools {
                    pools,
                    windows_file: None,
                });
            }
            let text = snapshot.to_text();
            assert!(text.contains(&joined(&lines)), "{text}");
        }
    }

    #[test]
    fn each_of_the_twelve_reasons_a_pool_is_unknown_has_its_own_sentence_and_no_percent() {
        let own = [
            UnknownReason::LimitWithoutReset,
            UnknownReason::LimitResetPassed,
            UnknownReason::AgentNotKnown,
            UnknownReason::OnlyModelsMeasured,
            UnknownReason::NoUsableReport,
            UnknownReason::NotMeasured,
        ];
        let left_out = [
            LeftOutReason::PoolNotRead,
            LeftOutReason::WindowNotRead,
            LeftOutReason::ReadingFromTheFuture,
            LeftOutReason::ReadingTooOld,
            LeftOutReason::WindowResetPassed,
            LeftOutReason::ReadingNotUsable,
        ];
        let reasons = own.into_iter().chain(left_out.map(UnknownReason::LeftOut));
        let pools: Vec<Pool> = reasons
            .zip(1..)
            .map(|(reason, number)| Pool {
                resets_at: Some(Timestamp::from_unix(PASSED_RESET)),
                ..pool(Some("codex"), number, unknown(reason))
            })
            .collect();
        assert_eq!(pools.len(), 12);
        let text = with_pools(pools).to_text();
        let mut sentences: Vec<&str> = Vec::new();
        for number in 1..=12 {
            let prefix = format!("  codex pool {number}: ");
            let sentence = text
                .lines()
                .find_map(|line| line.strip_prefix(prefix.as_str()))
                .expect("each pool has its own line");
            assert!(!sentence.contains('%'), "{sentence}");
            assert!(!sentences.contains(&sentence), "{sentence:?} twice");
            sentences.push(sentence);
        }
    }

    #[test]
    fn both_missing_halves_say_what_is_missing_and_nothing_says_no_task_could_start() {
        let allowance = "  Not shown: the settings can't be used. `upstroke capacity` says why.";
        let no_folder = concat!(
            "  No runs found here. Upstroke looks in the current directory only, ",
            "so run this where the run was started.",
        );
        let gaps = [
            (QueueGap::NoRunsFolder, no_folder),
            (
                QueueGap::RunsFolderUnreadable,
                "  Not shown: the runs folder can't be read.",
            ),
            (
                QueueGap::NotReadByThisVersion,
                "  Not shown: this version doesn't read runs yet.",
            ),
        ];
        for (reason, runs_line) in gaps {
            for names_shown in [false, true] {
                let text = missing_halves(reason.clone(), names_shown, 2).to_text();
                let said = format!("RUNS\n{runs_line}\n\nALLOWANCE LEFT\n{allowance}\n");
                assert!(text.contains(&said), "{text}");
                let stated = text
                    .lines()
                    .filter(|line| *line == runs_line || *line == allowance)
                    .count();
                assert_eq!(stated, 2, "{text}");
                let lower = text.to_lowercase();
                for claim in ["could start", "no unfinished run", "no task is"] {
                    assert!(!lower.contains(claim), "{claim:?} in {text}");
                }
            }
        }
    }

    #[test]
    fn a_time_one_second_ahead_reads_as_ahead_of_this_clock_and_no_age_is_negative() {
        let ahead = Timestamp::from_unix(TAKEN + 1);
        let soon = Some(Timestamp::from_unix(SOON_RESET));
        let merging = Running {
            task: task(3, TaskKind::Test),
            doing: Doing::Merge,
            since: Some(ahead),
        };
        let run = Run {
            last_event_at: Some(ahead),
            running: vec![merging],
            ..unfinished(RUNNING_RUN, RunState::Running, 0)
        };
        let reading = Window {
            window: WindowPeriod::FiveHour,
            covers: Covers::Account,
            used_percent: Percent::rounded_up(1_000),
            resets_at: soon,
            measured_at: Some(ahead),
            received_at: ahead,
        };
        let measured = Pool {
            resets_at: soon,
            source: Some(Source::WindowsFile),
            measured_at: Some(ahead),
            received_at: Some(ahead),
            windows: vec![reading],
            ..pool(Some("claude-code"), 1, at_most(6_245))
        };
        let received = Pool {
            source: Some(Source::ProviderReport),
            received_at: Some(ahead),
            ..pool(Some("codex"), 1, at_most(1_250))
        };
        let mut snapshot = with_queue(vec![run], Vec::new());
        snapshot.allowance = Allowance::Read(Pools {
            pools: vec![measured, received],
            windows_file: None,
        });
        let text = snapshot.to_text();
        let lines = [
            "  run 01KXC7N4R8S2V6W0Y3Z5A9B1DG: running, last event at a time ahead of this clock",
            "    task 3 (test): merge started at a time ahead of this clock",
            concat!(
                "  claude-code pool 1: at most 62% left, ",
                "measured at a time ahead of this clock, resets 2026-12-22 17:00:00 UTC",
            ),
            concat!(
                "    five-hour window (whole account): 10% used, ",
                "measured at a time ahead of this clock, resets 2026-12-22 17:00:00 UTC",
            ),
            concat!(
                "  codex pool 1: at most 12% left, ",
                "received at a time ahead of this clock, measurement age unknown",
            ),
        ];
        for line in lines {
            assert!(text.lines().any(|each| each == line), "{line:?} in {text}");
        }
        for line in text.lines() {
            let padded: Vec<char> = format!(" {line}").chars().collect();
            let negative = padded.windows(3).any(|three| match three {
                [before, '-', after] => !before.is_ascii_digit() && after.is_ascii_digit(),
                _ => false,
            });
            assert!(!negative, "{line}");
        }
    }

    #[test]
    fn task_ids_and_titles_reach_the_text_only_as_codes_and_add_no_line() {
        let id = "t-\u{1b}\u{7}\nx";
        let title = "a\u{202e}b\u{200b}c\u{2028}d\ne";
        let run = named_tasks(id, title);
        let text = with_queue(vec![run], Vec::new()).to_text();
        let plain_run = named_tasks("t-plain", "Plain");
        let plain = with_queue(vec![plain_run], Vec::new()).to_text();
        for raw in ['\u{1b}', '\u{7}', '\u{202e}', '\u{200b}', '\u{2028}'] {
            assert!(!text.contains(raw), "{raw:?} reached {text:?}");
        }
        let names = r#"(docs, "t-\u{1b}\u{7}\nx", "a\u{202e}b\u{200b}c\u{2028}d\ne")"#;
        let waiting = format!("    task 5 {names}: this version can't say why");
        assert!(text.lines().any(|line| line == waiting), "{text}");
        assert_eq!(text.matches(r#""t-\u{1b}\u{7}\nx""#).count(), 3, "{text}");
        let title_codes = r#""a\u{202e}b\u{200b}c\u{2028}d\ne""#;
        assert_eq!(text.matches(title_codes).count(), 3, "{text}");
        assert_eq!(text.lines().count(), plain.lines().count());
    }

    fn named_tasks(id: &str, title: &str) -> Run {
        let named = |number, kind| Task {
            id: Some(id.to_owned()),
            title: Some(title.to_owned()),
            ..task(number, kind)
        };
        let start = Startable {
            task: named(2, TaskKind::Fix),
            step: Step::Merge,
        };
        let merging = Running {
            task: named(3, TaskKind::Test),
            doing: Doing::Merge,
            since: None,
        };
        let waits = Waiting {
            task: named(5, TaskKind::Docs),
            reasons: vec![WaitReason::Unknown],
        };
        Run {
            could_start: vec![start],
            running: vec![merging],
            waiting: vec![waits],
            ..unfinished(STOPPED_RUN, RunState::Stopped, 12 * MINUTE)
        }
    }
}
