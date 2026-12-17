#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::{
    AskBefore, DEFAULT_WAIT_ON_BLOCK, Duration, InteractionMode, InteractionSettings, Path,
    RawInteraction, UpstrokeError, toml_error_message,
};
use super::config_error;

pub(in crate::config) fn parse_interaction(
    raw: Option<toml::Value>,
    repo_path: &Path,
) -> Result<InteractionSettings, UpstrokeError> {
    let default_notify = || vec!["cli".to_owned()];
    let Some(value) = raw else {
        return Ok(InteractionSettings {
            mode: InteractionMode::default(),
            notify: default_notify(),
            wait_on_block: DEFAULT_WAIT_ON_BLOCK,
            ask_before: AskBefore::default(),
        });
    };
    let interaction: RawInteraction = value.try_into().map_err(|e| {
        let e = toml_error_message(&e, None);
        config_error(
            repo_path,
            format!(
                "[interaction]: {e} (expected optional `mode`, `notify` list, \
                 `wait_on_block_secs`, and `ask_before` table)"
            ),
        )
    })?;

    let ask_before = match interaction.ask_before {
        None => AskBefore::default(),
        Some(value) => value.try_into().map_err(|e| {
            let e = toml_error_message(&e, None);
            config_error(
                repo_path,
                format!(
                    "[interaction] ask_before: {e} (accepted: {})",
                    AskBefore::ACCEPTED.join(", ")
                ),
            )
        })?,
    };
    if let Some(threshold) = ask_before.frontier_escalation_over_usd {
        if !threshold.is_finite() || threshold < 0.0 {
            return Err(config_error(
                repo_path,
                format!(
                    "[interaction] ask_before `frontier_escalation_over_usd = {threshold}` is not a \
                     spend threshold — omit the key to never ask, or give it a number of dollars"
                ),
            ));
        }
    }
    let mode = match interaction.mode {
        None => InteractionMode::default(),
        Some(requested) => InteractionMode::parse(&requested).ok_or_else(|| {
            config_error(
                repo_path,
                format!(
                    "[interaction] mode `{requested}` is not recognized (expected `never`, \
                     `on_block`, or `on_milestone`)"
                ),
            )
        })?,
    };
    Ok(InteractionSettings {
        mode,

        notify: interaction.notify.unwrap_or_else(default_notify),
        wait_on_block: interaction
            .wait_on_block_secs
            .map_or(DEFAULT_WAIT_ON_BLOCK, Duration::from_secs),
        ask_before,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{path, refused, section};
    use super::{InteractionMode, parse_interaction};

    #[test]
    fn an_unknown_interaction_key_is_refused_and_named() {
        for (typo, body) in [
            ("mod", "mod = \"never\"\n"),
            ("notfiy", "notfiy = [\"cli\"]\n"),
            ("wait_on_block_sec", "wait_on_block_sec = 0\n"),
            (
                "ask_befor",
                "ask_befor = { frontier_escalation_over_usd = 5.0 }\n",
            ),
        ] {
            let message = refused(parse_interaction(Some(section(body)), path()), typo);
            assert!(message.contains("[interaction]"), "`{typo}`: {message}");
            assert!(
                message.contains(&format!("`{typo}`")),
                "`{typo}`: the message must name the key: {message}"
            );
            assert!(
                message.contains("`mode`") && message.contains("`ask_before`"),
                "`{typo}`: the message must name what is accepted: {message}"
            );
        }

        let settings = parse_interaction(
            Some(section(
                "mode = \"never\"\nnotify = [\"cli\"]\nwait_on_block_secs = 0\n\
                 ask_before = { frontier_escalation_over_usd = 5.0 }\n",
            )),
            path(),
        )
        .expect("the accepted keys load");
        assert_eq!(settings.mode, InteractionMode::Never);
        assert_eq!(settings.ask_before.frontier_escalation_over_usd, Some(5.0));
    }

    #[test]
    fn an_ask_before_threshold_that_is_not_a_spend_is_refused() {
        for value in ["-1.0", "-inf", "inf", "nan"] {
            let message = refused(
                parse_interaction(
                    Some(section(&format!(
                        "ask_before = {{ frontier_escalation_over_usd = {value} }}\n"
                    ))),
                    path(),
                ),
                value,
            );
            assert!(
                message.contains("not a spend threshold"),
                "`{value}`: {message}"
            );
            assert!(
                message.contains("frontier_escalation_over_usd"),
                "`{value}`: {message}"
            );
        }

        for (value, expected) in [("0.0", 0.0), ("5.0", 5.0), ("12", 12.0)] {
            let settings = parse_interaction(
                Some(section(&format!(
                    "ask_before = {{ frontier_escalation_over_usd = {value} }}\n"
                ))),
                path(),
            )
            .expect("a finite non-negative threshold loads");
            assert_eq!(
                settings.ask_before.frontier_escalation_over_usd,
                Some(expected),
                "`{value}`"
            );
        }
    }
}
