#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

mod engine;
mod gates;
mod interaction;
mod runner;

pub(super) use self::engine::parse_engine;
pub(super) use self::gates::parse_gates;
pub(super) use self::interaction::parse_interaction;
pub(super) use self::runner::{read_runner, refuse_legacy_container_selection};

use super::{Budgets, Effort, Path, UpstrokeError, bounded_name, check_budget, toml_error_message};

fn config_error(repo_path: &Path, message: String) -> UpstrokeError {
    UpstrokeError::Config {
        path: repo_path.to_path_buf(),
        message,
    }
}

pub(super) struct Measured(pub(super) usize);

impl std::fmt::Write for Measured {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0 = self.0.checked_add(text.len()).ok_or(std::fmt::Error)?;
        Ok(())
    }
}

pub(super) fn parse_role_effort(
    raw: Option<&str>,
    role: &str,
    repo_path: &Path,
) -> Result<Option<Effort>, UpstrokeError> {
    let Some(raw) = raw else { return Ok(None) };
    Effort::parse(raw).map(Some).ok_or_else(|| {
        config_error(
            repo_path,
            format!(
                "[routing.effort] `{role} = \"{raw}\"` is not recognized (accepted: {})",
                Effort::KNOWN
            ),
        )
    })
}

pub(super) fn parse_budgets(
    raw: Option<toml::Value>,
    repo_path: &Path,
) -> Result<Budgets, UpstrokeError> {
    let Some(value) = raw else {
        return Ok(Budgets::default());
    };
    let budgets: Budgets = value.try_into().map_err(|e| {
        let e = toml_error_message(&e, None);
        config_error(
            repo_path,
            format!(
                "[budgets]: {e} (expected optional `run_usd` and `task_usd` numbers, in \
                 api-equivalent dollars)"
            ),
        )
    })?;
    for (name, limit) in [("run_usd", budgets.run_usd), ("task_usd", budgets.task_usd)] {
        let Some(limit) = limit else { continue };
        check_budget(name, limit)
            .map_err(|message| config_error(repo_path, format!("[budgets] {message}")))?;
    }
    Ok(budgets)
}

#[derive(Debug, serde::Deserialize)]
struct RawCapacity {
    scope: Option<String>,

    #[serde(flatten)]
    unknown: std::collections::BTreeMap<String, toml::Value>,
}

pub(super) fn parse_capacity(
    raw: Option<toml::Value>,
    repo_path: &Path,
) -> Result<crate::capacity::Scope, UpstrokeError> {
    use crate::capacity::Scope;

    let Some(value) = raw else {
        return Ok(Scope::default());
    };
    let capacity: RawCapacity = value.try_into().map_err(|e| {
        let e = toml_error_message(&e, None);
        config_error(
            repo_path,
            format!(
                "[capacity]: {e} (expected a table with an optional `scope` string, one of: {})",
                Scope::ACCEPTED.join(", ")
            ),
        )
    })?;
    if !capacity.unknown.is_empty() {
        let keys: Vec<String> = capacity
            .unknown
            .keys()
            .map(String::as_str)
            .map(bounded_name)
            .collect();
        return Err(config_error(
            repo_path,
            format!(
                "unknown key `{}` in [capacity] (accepted: `scope`)",
                keys.join("`, `")
            ),
        ));
    }
    match capacity.scope {
        None => Ok(Scope::default()),
        Some(text) => Scope::parse(&text).ok_or_else(|| {
            config_error(
                repo_path,
                format!(
                    "[capacity] `scope = \"{text}\"` is not recognized (accepted: {})",
                    Scope::ACCEPTED.join(", ")
                ),
            )
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{EngineLimits, EngineSettings, GateConfig, Warnings};
    use super::{Path, UpstrokeError, parse_budgets, parse_capacity, read_runner};

    pub(super) fn parse_gates(
        raw: Option<toml::Value>,
        repo_path: &Path,
        limits: EngineLimits,
        warnings: &mut Vec<String>,
    ) -> Result<Option<Vec<GateConfig>>, UpstrokeError> {
        super::parse_gates(raw, repo_path, limits, &mut Warnings::Alone(warnings))
    }

    pub(super) fn parse_engine(
        raw: Option<toml::Value>,
        repo_path: &Path,
        limits: EngineLimits,
        warnings: &mut Vec<String>,
    ) -> Result<EngineSettings, UpstrokeError> {
        super::parse_engine(raw, repo_path, limits, &mut Warnings::Alone(warnings))
    }

    pub(super) fn section(body: &str) -> toml::Value {
        toml::from_str(body).expect("the fixture is valid TOML")
    }

    pub(super) fn refused<T>(result: Result<T, UpstrokeError>, what: &str) -> String {
        match result {
            Err(UpstrokeError::Config { message, .. }) => message,
            Err(other) => panic!("{what}: refused as {other:?}, not as a config error"),
            Ok(_) => panic!("{what}: accepted"),
        }
    }

    pub(super) fn path() -> &'static Path {
        Path::new("upstroke.toml")
    }

    #[test]
    fn a_budget_that_is_not_finite_is_refused() {
        for body in [
            "run_usd = nan",
            "run_usd = inf",
            "task_usd = -inf",
            "task_usd = nan",
        ] {
            let message = refused(
                parse_budgets(Some(section(&format!("{body}\n"))), path()),
                body,
            );
            assert!(message.contains("[budgets]"), "`{body}`: {message}");
            assert!(
                message.contains("not a spendable ceiling"),
                "`{body}`: {message}"
            );
        }
        let budgets = parse_budgets(Some(section("run_usd = 15\ntask_usd = 4.5\n")), path())
            .expect("finite positive ceilings load");
        assert_eq!(budgets.run_usd, Some(15.0));
        assert_eq!(budgets.task_usd, Some(4.5));
    }

    #[test]
    fn a_budgets_key_holding_a_backtick_is_redacted() {
        let key = format!("{}`{}", "a".repeat(32), "b".repeat(32));
        let message = refused(
            parse_budgets(Some(section(&format!("\"{key}\" = 1\n"))), path()),
            "a 65-character budgets key holding a backtick",
        );
        assert!(
            message
                == "[budgets]: unknown field `<redacted: 65 characters>`, expected `run_usd` or \
                    `task_usd` (expected optional `run_usd` and `task_usd` numbers, in \
                    api-equivalent dollars)",
            "the key is measured whole and named only by its length"
        );
    }

    #[test]
    fn an_unknown_key_past_sixty_four_characters_is_redacted_in_every_section() {
        let pasted = format!("github_pat_{}", "Z".repeat(54));
        let redacted = "`<redacted: 65 characters>`";
        let line = format!("{pasted} = 1\n");
        let host = format!("kind = \"host\"\n{line}");
        let gate = "[[gates]]\nname = \"check\"\n";
        let no_cmd = format!("{gate}{line}");
        let with_cmd = format!("{gate}cmd = \"cargo check\"\n{line}");

        let runner = refused(read_runner(Some(section(&host)), path()), "[runner]");
        let capacity = refused(parse_capacity(Some(section(&line)), path()), "[capacity]");
        let mut warnings = Vec::new();
        let missing = refused(
            parse_gates(
                section(&no_cmd).get("gates").cloned(),
                path(),
                EngineLimits::Fresh,
                &mut warnings,
            ),
            "[[gates]] without `cmd`",
        );
        let unknown = refused(
            parse_gates(
                section(&with_cmd).get("gates").cloned(),
                path(),
                EngineLimits::Fresh,
                &mut warnings,
            ),
            "[[gates]] with `cmd`",
        );
        let mut compared = Vec::new();
        let resumed = parse_gates(
            section(&with_cmd).get("gates").cloned(),
            path(),
            EngineLimits::SequentialResumeWithRecordedGates,
            &mut compared,
        );
        assert!(
            resumed.is_ok(),
            "[[gates]] on a resume that compares: the key must be announced, not refused"
        );
        assert!(
            compared.len() == 1,
            "[[gates]] on a resume that compares: the key must be announced once"
        );
        let warned = compared.concat();
        let engine = refused(
            parse_engine(
                Some(section(&line)),
                path(),
                EngineLimits::Fresh,
                &mut warnings,
            ),
            "[engine]",
        );

        for (reading, said) in [
            ("[runner]", &runner),
            ("[capacity]", &capacity),
            ("[[gates]] without `cmd`", &missing),
            ("[[gates]] with `cmd`", &unknown),
            ("[[gates]] on a resume that compares", &warned),
            ("[engine]", &engine),
        ] {
            assert!(
                said.contains(redacted),
                "{reading}: a key past 64 characters must be redacted to its length"
            );
            assert!(
                !said.contains(&pasted),
                "{reading}: a key past 64 characters must not be repeated"
            );
        }

        let whole = format!("github_pat_{}", "Z".repeat(53));
        let at_bound = format!("kind = \"host\"\n{whole} = 1\n");
        let kept = refused(read_runner(Some(section(&at_bound)), path()), "[runner]");
        assert!(
            kept.contains(&format!("`{whole}`")),
            "[runner]: a key of 64 characters must be named whole"
        );
    }
}
