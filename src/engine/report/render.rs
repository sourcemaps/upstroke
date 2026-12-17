use std::fmt::Write as _;

use crate::events;
use crate::interaction::QuestionRecord;
use crate::util;

use super::{RunOutcome, RunReport, TaskRunStatus};

impl RunReport {
    fn switched_the_checkout(&self) -> bool {
        !self.questions_in_log
    }

    pub(crate) fn budget_resume_command(run_id: &str) -> Option<String> {
        util::terminal::resume_command(run_id, " --budget <usd>")
    }

    pub(crate) fn budget_stop_resume_command(
        run_id: &str,
        stopped_at: Option<events::BudgetKind>,
    ) -> Option<String> {
        match stopped_at {
            Some(events::BudgetKind::Run) => Self::budget_resume_command(run_id),
            Some(events::BudgetKind::Task) | None => util::terminal::resume_command(run_id, ""),
        }
    }

    pub(crate) fn budget_stop_resume_note(
        stopped_at: Option<events::BudgetKind>,
    ) -> Option<&'static str> {
        match stopped_at {
            Some(events::BudgetKind::Run) => Some(
                "note: a config given to an earlier resume is not kept by this resume; \
                 to keep it, give `--config` again on this command",
            ),
            Some(events::BudgetKind::Task) | None => Some(
                "note: a run ceiling given on an earlier command line \
                 and a config given to an earlier resume are not kept by this resume; \
                 to keep them, give them again on this command",
            ),
        }
    }

    pub fn render(&self) -> String {
        let mut out = util::terminal::TerminalLines::default();
        out.push(format_args!(
            "run: {}",
            util::terminal::display_run_id(&self.run_id)
        ));
        if self.switched_the_checkout() {
            out.push(format_args!(
                "branch: {} (return with: git switch -)",
                self.branch
            ));
        } else {
            out.push(format_args!("branch: {}", self.branch));
        }
        if self.gates.is_empty() {
            out.push(format_args!("gates: none"));
        } else {
            out.push(format_args!(
                "gates: {} [{}]",
                self.gates.join(", "),
                if self.gates_from_config {
                    "from config"
                } else {
                    "derived"
                }
            ));
        }
        for warning in &self.warnings {
            out.push(format_args!("warning: {warning}"));
        }
        for task in &self.tasks {
            match &task.status {
                TaskRunStatus::Committed { sha } => {
                    let partial = if task.review_cost_incomplete { "?" } else { "" };
                    let review = match (task.review_models.as_slice(), task.review_cost_usd) {
                        ([], _) if task.review_cost_incomplete => " + review $?".to_owned(),
                        ([], _) => String::new(),
                        (models, Some(cost)) => {
                            format!(" + review {} ${cost:.4}{partial}", models.join(", "))
                        }
                        (models, None) => format!(" + review {} $?", models.join(", ")),
                    };
                    let worker = match task.cost_usd {
                        Some(cost) => format!("${cost:.4}"),
                        None => "$?".to_owned(),
                    };
                    out.push(format_args!(
                        "  {}: committed {sha} — {} [{}] ({:.1}s, {} {worker}{review})",
                        task.id,
                        task.title,
                        task.trail(),
                        task.duration.as_secs_f64(),
                        task.model,
                    ));
                }
                TaskRunStatus::Failed { reason, .. } => {
                    out.push(format_args!(
                        "  {}: FAILED [{}] — {reason}",
                        task.id,
                        task.trail()
                    ));
                }
                TaskRunStatus::Parked { question, reason } => {
                    out.push(format_args!(
                        "  {}: PARKED on {question} [{}] — {reason}",
                        task.id,
                        task.trail()
                    ));
                }
                TaskRunStatus::Blocked { by } => {
                    out.push(format_args!("  {}: blocked by `{by}`", task.id));
                }
                TaskRunStatus::Skipped => {
                    let ending = if self.interrupted {
                        "run interrupted"
                    } else {
                        "run halted"
                    };
                    out.push(format_args!("  {}: skipped ({ending})", task.id));
                }
                TaskRunStatus::Running {
                    attempt,
                    tier,
                    model,
                } => {
                    out.push(format_args!(
                        "  {}: running now — attempt {attempt} on {tier} ({model})",
                        task.id
                    ));
                }
                TaskRunStatus::Queued => {
                    out.push(format_args!("  {}: queued", task.id));
                }
                TaskRunStatus::Unknown => {
                    out.push(format_args!(
                        "  {}: status not recognised by this version of upstroke",
                        task.id
                    ));
                }
            }
        }
        let open: Vec<&QuestionRecord> = self.questions.iter().filter(|q| q.is_open()).collect();
        if !open.is_empty() {
            out.push(format_args!("open questions ({}):", open.len()));
            for record in open {
                out.push(format_args!(
                    "  {} [{}] — {}",
                    record.question.id,
                    record.question.kind,
                    util::head(
                        record
                            .question
                            .context
                            .lines()
                            .next()
                            .unwrap_or("(no context)"),
                        120
                    )
                ));
            }
            if self.questions_in_log {
                out.push(format_args!(
                    "  each is in the run's log: `upstroke answer <question id>` shows and \
                     answers it"
                ));
            } else {
                let payloads = std::path::Path::new(".upstroke")
                    .join("runs")
                    .join(&self.run_id)
                    .join("questions")
                    .display()
                    .to_string();
                out.push(format_args!(
                    "  payloads: {}",
                    util::terminal::display_run_id(&payloads)
                ));
            }
        }
        self.push_amendments(&mut out);
        out.push(format_args!(
            "total: ${:.4}{} (api-equivalent)",
            self.total_cost_usd,
            if self.total_is_floor() { "?" } else { "" }
        ));
        if self.running {
            out.push(format_args!(
                "run in progress: {} task(s) committed so far on {}",
                self.committed_count(),
                self.branch
            ));
            return out.into_string();
        }
        if self.interrupted {
            out.push(format_args!(
                "run interrupted: {} task(s) committed so far on {}",
                self.committed_count(),
                self.branch
            ));
            return out.into_string();
        }
        match self.outcome() {
            RunOutcome::Halted => {
                out.push(format_args!(
                    "run halted at `{}`; completed tasks are committed on {}",
                    self.halted_at.as_deref().unwrap_or("?"),
                    self.branch
                ));
            }
            RunOutcome::BudgetExceeded => {
                let stopped = self.budget_stop.as_ref().map_or_else(
                    || "run stopped at a budget it did not record".to_owned(),
                    |stop| {
                        format!(
                            "run stopped at its budget: [budgets] {} = ${:.4}, reported spend \
                             ${:.4}",
                            stop.budget, stop.limit_usd, stop.spent_usd
                        )
                    },
                );
                let kind = self.budget_stop.as_ref().map(|stop| stop.budget);
                match Self::budget_stop_resume_command(&self.run_id, kind) {
                    Some(command) => {
                        out.push(format_args!(
                            "{stopped}. Committed tasks are on {}; raise the ceiling and continue \
                             with:",
                            self.branch
                        ));
                        out.push(format_args!("    {command}"));
                        if let Some(note) = Self::budget_stop_resume_note(kind) {
                            out.push(format_args!("{note}"));
                        }
                    }
                    None => {
                        out.push(format_args!(
                            "{stopped}. Committed tasks are on {}; raise the ceiling before \
                             resuming.",
                            self.branch
                        ));
                        let refusal = if self.questions_in_log {
                            util::terminal::schema_4_non_shell_safe_resume_note(&self.run_id)
                        } else {
                            util::terminal::non_shell_safe_resume_note(&self.run_id)
                        };
                        out.push(format_args!("{refusal}"));
                    }
                }
            }
            RunOutcome::Parked => {
                out.push(format_args!(
                    "run ended with {} task(s) parked on unanswered questions: {}",
                    self.parked_tasks().len(),
                    self.parked_tasks().join(", ")
                ));
            }
            RunOutcome::Complete => {
                let committed = self.committed_count();
                out.push(format_args!(
                    "run complete: {committed} task(s) committed on {}",
                    self.branch
                ));
            }
        }
        out.into_string()
    }

    pub fn render_ledger(&self) -> String {
        let mut out = util::terminal::TerminalLines::default();
        let money = |value: Option<f64>| match value {
            Some(amount) => format!("${amount:.4}"),
            None => "—".to_owned(),
        };
        let partial = |rendered: String, incomplete: bool| {
            if incomplete && rendered != "—" {
                format!("{rendered}?")
            } else {
                rendered
            }
        };
        let rows: Vec<[String; 6]> = self
            .tasks
            .iter()
            .map(|task| {
                [
                    task.id.clone(),
                    task.attempts.len().to_string(),
                    if task.trail().is_empty() {
                        "—".to_owned()
                    } else {
                        task.trail()
                    },
                    partial(money(task.cost_usd), task.cost_incomplete()),
                    partial(money(task.review_cost_usd), task.review_cost_incomplete),
                    partial(
                        money(task.total_cost_usd()),
                        task.cost_incomplete() || task.review_cost_incomplete,
                    ),
                ]
                .map(util::terminal::one_line)
            })
            .collect();
        let headers = ["task", "attempts", "trail", "worker", "review", "total"];
        let mut widths = headers.map(|header| header.chars().count());
        for row in &rows {
            for (width, cell) in widths.iter_mut().zip(row) {
                *width = (*width).max(cell.chars().count());
            }
        }
        let line = |cells: &[String; 6]| {
            let mut rendered = String::from("  ");
            for (index, (cell, width)) in cells.iter().zip(widths).enumerate() {
                let pad = width.saturating_sub(cell.chars().count());
                let _ = write!(rendered, "{cell}{:pad$}", "", pad = pad);
                if index + 1 < cells.len() {
                    rendered.push_str("  ");
                }
            }
            rendered.trim_end().to_owned()
        };

        out.push(format_args!("ledger:"));
        out.push(format_args!("{}", line(&headers.map(str::to_owned))));
        for row in &rows {
            out.push(format_args!("{}", line(row)));
        }
        out.push(format_args!(
            "  total ${:.4}{} (api-equivalent; subscription spend is notional — §13)",
            self.total_cost_usd,
            if self.total_is_floor() { "?" } else { "" }
        ));
        if self.total_is_floor() {
            out.push(format_args!(
                "  `?` marks a figure missing an attempt or a review pass whose route reports no \
                 spend, or one the engine was killed inside — a floor, not a total (§13)"
            ));
        }
        if self.pool_drain.is_empty() {
            out.push(format_args!(
                "  per-pool drain: no pool is connected for the agents this run used — run \
                 `upstroke connect`"
            ));
        } else {
            out.push(format_args!("  per-pool drain:"));
            for row in &self.pool_drain {
                let spend = match row.cost_usd {
                    Some(cost) if row.unpriced > 0 => format!("${cost:.4}?"),
                    Some(cost) => format!("${cost:.4}"),
                    None => "— (this route reports no spend)".to_owned(),
                };
                out.push(format_args!(
                    "    {}: {} attempt(s), {spend}",
                    row.pool, row.attempts
                ));
            }
        }
        if let Some(stop) = &self.budget_stop {
            out.push(format_args!(
                "  stopped by [budgets] {} = ${:.4} before `{}` (§13)",
                stop.budget, stop.limit_usd, stop.task
            ));
        }
        out.into_string()
    }

    #[must_use]
    pub fn render_amendments(&self) -> String {
        let mut out = util::terminal::TerminalLines::default();
        self.push_amendments(&mut out);
        out.into_string()
    }

    fn push_amendments(&self, out: &mut util::terminal::TerminalLines) {
        if self.amendments.is_empty() {
            return;
        }
        out.push(format_args!("amendments ({}):", self.amendments.len()));
        for row in &self.amendments {
            out.push(format_args!("  {row}"));
        }
    }
}
