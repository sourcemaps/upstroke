#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use crate::capacity;
use crate::config::Config;
use crate::ir::Task;
use crate::review::{PassBinding, ReviewPlan};
use crate::route::ResolvedChain;
use crate::util::terminal::{TerminalLines, one_line};

use super::{Report, Row};

pub(super) fn review_echo(plan: &ReviewPlan, cross_family: bool) -> String {
    let Some(primary) = &plan.primary else {
        return "review: disabled ([routing] review = { enabled = false })".to_owned();
    };
    #[expect(
        clippy::expect_used,
        reason = "resolve() sets a timeout on every plan it returns"
    )]
    let mut line = format!(
        "review: {} ({}s independent timeout per pass)",
        primary.describe(),
        plan.pass_timeout_secs
            .expect("freshly resolved review plans always record their timeout")
    );
    let demanded = plan.second_opinion.iter().flatten().count();
    match &plan.alternative {
        Some(alt) => line.push_str(&format!(
            " (tasks its own model implements, through any CLI, would be reviewed by {} instead, \
             if installed)",
            alt.describe()
        )),
        None if !cross_family && demanded > 0 => {
            let mut agents: Vec<String> = Vec::new();
            for binding in plan.second_opinion.iter().flatten() {
                let described = binding.describe();
                if !agents.contains(&described) {
                    agents.push(described);
                }
            }
            line.push_str(&format!(
                " (the cross-family alternative is turned off by [routing] review = {{ \
                 cross_family = false }}; the explicit second opinions [[routing.overrides]] ask \
                 for are not — they still run on {} and still need {} installed)",
                agents.join(", "),
                if agents.len() == 1 { "it" } else { "them" }
            ));
        }
        None if !cross_family => line.push_str(
            " (the alternative reviewer for tasks its own model implemented is turned off by \
             [routing] review = { cross_family = false }, so it reviews those tasks itself)",
        ),
        None => line.push_str(" (no cross-family reviewer exists in this build)"),
    }
    if demanded > 0 {
        line.push_str(&format!(
            "; {demanded} task(s) also require a second opinion, which pre-flight refuses to \
             start without"
        ));
    }
    line
}

pub(super) fn capacity_echo(cfg: &Config, gathered: &capacity::Gathered) -> String {
    if cfg.pools.is_empty() {
        return "capacity: not connected — run `upstroke connect` to write ~/.upstroke/pools.toml"
            .to_owned();
    }
    let estimates = capacity::estimate_gathered(&cfg.pools, gathered);
    let mut lines = vec![format!("capacity: {} pool(s) connected", cfg.pools.len())];
    for (pool, estimate) in cfg.pools.iter().zip(&estimates) {
        lines.push(format!("  {}", pool.describe()));
        lines.push(format!("    {}", estimate.describe()));
        for note in &estimate.notes {
            lines.push(format!("    - {note}"));
        }
    }
    lines.push(format!(
        "  scope: {} — {}",
        cfg.capacity_scope,
        gathered.describe()
    ));
    for line in capacity::strategy_preview(&cfg.strategy.mode, &estimates) {
        lines.push(format!("  {line}"));
    }
    lines.push(
        "  this preview reads files only and never probes (§18) — `upstroke capacity` asks the \
         installed CLIs as well, and `upstroke capacity --refresh` the providers"
            .to_owned(),
    );
    lines
        .into_iter()
        .map(one_line)
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn to_row(
    task: &Task,
    resolved: ResolvedChain,
    second_opinion: Option<&PassBinding>,
) -> Row {
    let deps = if task.depends_on.is_empty() {
        "-".to_owned()
    } else {
        task.depends_on
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut chain = resolved
        .rungs
        .iter()
        .map(|rung| {
            let binding_tag = if rung.binding.pinned {
                "pin"
            } else {
                "preview"
            };
            format!(
                "{}({})={}/{}({binding_tag})",
                rung.tier, rung.source, rung.binding.agent, rung.binding.model
            )
        })
        .collect::<Vec<_>>()
        .join(" -> ");
    for note in &resolved.notes {
        chain.push_str(&format!(" [{note}]"));
    }
    if let Some(binding) = second_opinion {
        chain.push_str(&format!(" [second opinion: {}]", binding.describe()));
    }
    // `report` measures these cells, so they hold the text as it is shown.
    Row {
        id: one_line(task.id.to_string()),
        kind: task.kind.to_string(),
        deps: one_line(deps),
        chain,
    }
}

pub(super) fn strategy_echo(cfg: &Config) -> String {
    let mut line = format!("strategy: {}", cfg.strategy.mode);
    if let Some(threshold) = cfg.strategy.spend_down_after {
        line.push_str(&format!(" (spend_down_after={threshold})"));
    }
    line.push_str(if cfg.strategy.from_config {
        " [from config; parsed, not acted on]"
    } else {
        " [derived default]"
    });
    line
}

pub(super) fn effort_echo(cfg: &Config) -> String {
    let policy = cfg.resolved_effort_policy();
    let resolved = [policy.small, policy.mid, policy.frontier];
    let implementation = if resolved.iter().all(|effort| *effort == resolved[0]) {
        resolved[0].to_string()
    } else {
        format!(
            "by tier (small={}, mid={}, frontier={})",
            resolved[0], resolved[1], resolved[2]
        )
    };
    let review = if cfg.review_enabled {
        policy.review.to_string()
    } else {
        "disabled".to_owned()
    };
    format!("effort: implementation={implementation}, review={review}")
}

pub(super) fn budgets_echo(
    configured: crate::config::Budgets,
    cli_run_budget: Option<f64>,
) -> String {
    let effective_run = cli_run_budget.or(configured.run_usd);
    match (effective_run, configured.task_usd) {
        (None, None) => "budgets: no budget caps (unlimited spend)".to_owned(),
        (Some(run), Some(task)) => {
            let source = if cli_run_budget.is_some() {
                "from --budget"
            } else {
                "from config"
            };
            format!("budgets: run_usd=${run:.2} [{source}], task_usd=${task:.2} [from config]")
        }
        (Some(run), None) => {
            let source = if cli_run_budget.is_some() {
                "from --budget"
            } else {
                "from config"
            };
            format!("budgets: run_usd=${run:.2} [{source}], task_usd=none (no task ceiling)")
        }
        (None, Some(task)) => {
            format!("budgets: run_usd=none (no run ceiling), task_usd=${task:.2} [from config]")
        }
    }
}

pub(super) fn report(report: &Report) -> String {
    let id_width = column_width("id", report.rows.iter().map(|r| r.id.as_str()));
    let kind_width = column_width("kind", report.rows.iter().map(|r| r.kind.as_str()));
    let deps_width = column_width("deps", report.rows.iter().map(|r| r.deps.as_str()));

    let mut out = TerminalLines::default();
    out.push(format_args!(
        "{:<id_width$}  {:<kind_width$}  {:<deps_width$}  chain",
        "id", "kind", "deps"
    ));
    out.push(format_args!(
        "{:-<id_width$}  {:-<kind_width$}  {:-<deps_width$}  -----",
        "", "", ""
    ));
    for row in &report.rows {
        out.push(format_args!(
            "{:<id_width$}  {:<kind_width$}  {:<deps_width$}  {}",
            row.id, row.kind, row.deps, row.chain
        ));
    }
    out.push(format_args!(""));
    if !report.warnings.is_empty() {
        out.push(format_args!("warnings:"));
        for warning in &report.warnings {
            out.push(format_args!("  - {warning}"));
        }
    }
    if report.gates.is_empty() {
        out.push(format_args!("gates: none"));
    } else {
        out.push(format_args!(
            "gates: {} [{}]",
            report.gates.join(", "),
            if report.gates_from_config {
                "from config"
            } else {
                "derived"
            }
        ));
    }
    out.push(format_args!("{}", report.review));
    out.push(format_args!("{}", report.effort));
    out.push(format_args!("{}", report.budgets));
    out.push(format_args!("{}", report.strategy));
    for line in report.capacity.lines() {
        out.push(format_args!("{line}"));
    }
    out.push(format_args!(
        "ok: {} tasks, no cycles",
        report.plan.tasks.len()
    ));
    out.into_string()
}

fn column_width<'a>(header: &str, values: impl Iterator<Item = &'a str>) -> usize {
    values.map(str::len).fold(header.len(), usize::max)
}
