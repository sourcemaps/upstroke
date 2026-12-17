#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::{
    EngineLimits, Path, RUNNER_KEYS, RawRunner, RunnerKind, RunnerMount, RunnerSelection,
    UpstrokeError, bounded_name, toml_error_message,
};
use super::config_error;

pub(in crate::config) fn read_runner(
    raw: Option<toml::Value>,
    repo_path: &Path,
) -> Result<RunnerSelection, UpstrokeError> {
    let Some(value) = raw else {
        return Ok(RunnerSelection::host_default());
    };
    let runner: RawRunner = value.try_into().map_err(|e| {
        let e = toml_error_message(&e, None);
        config_error(
            repo_path,
            format!(
                "[runner]: {e} (expected a table with optional {RUNNER_KEYS}, where `kind` is \
                 `host` or `container`, `image` is an image reference, `credential_volumes` \
                 maps an agent id to a volume name, and `mounts` is a list of \
                 `{{ source, target, read_only }}` tables)"
            ),
        )
    })?;

    if !runner.unknown.is_empty() {
        let keys: Vec<String> = runner
            .unknown
            .keys()
            .map(String::as_str)
            .map(bounded_name)
            .collect();
        return Err(config_error(
            repo_path,
            format!(
                "unknown key `{}` in [runner] (accepted: {RUNNER_KEYS})",
                keys.join("`, `")
            ),
        ));
    }

    let kind = match runner.kind.as_deref() {
        None => RunnerKind::Host,
        Some("host") => RunnerKind::Host,
        Some("container") => RunnerKind::Container,
        Some(other) => {
            return Err(config_error(
                repo_path,
                format!(
                    "[runner] `kind = \"{other}\"` is not recognized (expected `host` or \
                     `container`)"
                ),
            ));
        }
    };
    if kind == RunnerKind::Host {
        let stray: Vec<&str> = [
            ("image", runner.image.is_some()),
            ("credential_volumes", runner.credential_volumes.is_some()),
            ("mounts", runner.mounts.is_some()),
        ]
        .into_iter()
        .filter_map(|(key, present)| present.then_some(key))
        .collect();
        if !stray.is_empty() {
            let selected = match runner.kind {
                Some(_) => format!("`kind = \"host\"` with `{}`", stray.join("`, `")),
                None => format!(
                    "selects the host runner when `kind` is absent, and with `{}` it asks for a \
                     container's",
                    stray.join("`, `")
                ),
            };
            return Err(config_error(
                repo_path,
                format!(
                    "[runner] {selected}: the host runner has no image, no credential volumes and \
                     no mounts to give — remove the keys, or set `kind = \"container\"` to use \
                     them"
                ),
            ));
        }
    }
    let image = match runner.image {
        Some(image) if image.trim().is_empty() => {
            return Err(config_error(
                repo_path,
                "[runner] `image` is empty; give the image reference the runtime already holds \
                 (nothing is pulled), or remove the key"
                    .to_owned(),
            ));
        }
        other => other,
    };
    if kind == RunnerKind::Container && image.is_none() {
        return Err(config_error(
            repo_path,
            "[runner] `kind = \"container\"` without `image`: nothing names what would execute \
             (INV-23 records the image reference, the runtime's immutable id, and its manifest \
             digest when reported)"
                .to_owned(),
        ));
    }

    let credential_volumes = runner.credential_volumes.unwrap_or_default();
    for (agent, volume) in &credential_volumes {
        if agent.trim().is_empty() || volume.trim().is_empty() {
            return Err(config_error(
                repo_path,
                format!(
                    "[runner] credential_volumes entry `{}` = `{volume}`: both the agent id \
                     and the volume name must be non-empty",
                    bounded_name(agent)
                ),
            ));
        }
    }
    let mut mounts = Vec::new();

    for mount in runner.mounts.unwrap_or_default() {
        if mount.target.trim().is_empty() {
            return Err(config_error(
                repo_path,
                "[runner] a mount has an empty `target`; give the path the boundary sees it at"
                    .to_owned(),
            ));
        }
        if mount.source.as_os_str().is_empty() {
            return Err(config_error(
                repo_path,
                format!(
                    "[runner] the mount at `{}` has an empty `source`",
                    mount.target
                ),
            ));
        }
        mounts.push(RunnerMount {
            source: mount.source,
            target: mount.target,

            read_only: mount.read_only.unwrap_or(true),
        });
    }
    Ok(RunnerSelection {
        kind,
        image,
        credential_volumes,
        mounts,
        from_config: true,
    })
}

pub(in crate::config) fn refuse_legacy_container_selection(
    selection: &RunnerSelection,
    repo_path: &Path,
    limits: EngineLimits,
) -> Result<(), UpstrokeError> {
    if selection.kind != RunnerKind::Container {
        return Ok(());
    }
    let reading = match limits {
        EngineLimits::Topology | EngineLimits::TopologyResume => return Ok(()),
        EngineLimits::Fresh => "this run is being created by the schema-1..3 engine",
        EngineLimits::SequentialResumeWithRecordedGates | EngineLimits::SequentialResume => {
            "this run was recorded by the schema-1..3 engine and keeps the boundary it started \
             with"
        }
    };
    Err(config_error(
        repo_path,
        format!(
            "[runner] `kind = \"container\"` is refused: {reading}, and that engine's pre-flight \
             probes run before any run identity or lock exists, so a container it started could \
             have no owner run, no `run.lock` and no recorded runner identity — which is exactly \
             what makes an orphaned container unreclaimable. Set `kind = \"host\"` or remove the \
             key; the container runner is selectable only by schema-4 runs."
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{path, refused, section};
    use super::{RUNNER_KEYS, RunnerKind, read_runner};

    #[test]
    fn a_host_refusal_quotes_the_kind_only_when_the_file_wrote_one() {
        let written = refused(
            read_runner(
                Some(section("kind = \"host\"\nimage = \"upstroke/ci:3.2\"\n")),
                path(),
            ),
            "host with an image",
        );
        assert!(
            written.contains("[runner] `kind = \"host\"` with `image`"),
            "{written}"
        );

        let absent = refused(
            read_runner(Some(section("image = \"upstroke/ci:3.2\"\n")), path()),
            "an image with no kind",
        );
        assert!(
            !absent.contains("kind = \"host\""),
            "the file wrote no `kind`, so the refusal must not quote one: {absent}"
        );
        assert!(
            absent.contains("`kind` is absent") && absent.contains("with `image`"),
            "{absent}"
        );
    }

    #[test]
    fn every_unknown_runner_key_is_named() {
        let message = refused(
            read_runner(
                Some(section(
                    "knid = \"container\"\nimag = \"upstroke/ci:3.2\"\n",
                )),
                path(),
            ),
            "two unknown keys",
        );
        assert!(message.contains("`knid`"), "{message}");
        assert!(
            message.contains("`imag`"),
            "the second unknown key must be named too: {message}"
        );
        assert!(message.contains(RUNNER_KEYS), "{message}");
    }

    #[test]
    fn the_runner_kind_words_are_the_wire_spelling() {
        for (word, expected) in [
            ("host", RunnerKind::Host),
            ("container", RunnerKind::Container),
        ] {
            let body = match expected {
                RunnerKind::Host => format!("kind = \"{word}\"\n"),
                RunnerKind::Container => format!("kind = \"{word}\"\nimage = \"i\"\n"),
            };
            let selection = read_runner(Some(section(&body)), path()).expect("the word parses");
            assert_eq!(selection.kind, expected, "`{word}`");
            let wire: RunnerKind = toml::Value::String(word.to_owned())
                .try_into()
                .expect("the type spells the same word");
            assert_eq!(wire, expected, "`{word}` on the wire");
        }

        for word in ["Host", "CONTAINER", "container "] {
            let message = refused(
                read_runner(
                    Some(section(&format!("kind = \"{word}\"\nimage = \"i\"\n"))),
                    path(),
                ),
                word,
            );
            assert!(
                message.contains(&format!("`kind = \"{word}\"`")),
                "{message}"
            );
            let wire: Result<RunnerKind, _> = toml::Value::String(word.to_owned()).try_into();
            assert!(
                wire.is_err(),
                "`{word}`: the wire accepts what this reader refuses"
            );
        }
    }

    #[test]
    fn a_credential_volumes_key_past_sixty_four_characters_is_redacted() {
        let runner = |agent: &str| {
            format!(
                "kind = \"container\"\nimage = \"example.invalid/agent:1\"\n\
                 [credential_volumes]\n\"{agent}\" = \"\"\n"
            )
        };
        let pasted = format!("github_pat_{}", "Z".repeat(54));
        let said = refused(
            read_runner(Some(section(&runner(&pasted))), path()),
            "[runner.credential_volumes]",
        );
        assert!(
            said.contains("`<redacted: 65 characters>`"),
            "an agent id past 64 characters must be redacted to its length"
        );
        assert!(
            !said.contains(&pasted),
            "an agent id past 64 characters must not be repeated"
        );

        let whole = format!("github_pat_{}", "Z".repeat(53));
        let kept = refused(
            read_runner(Some(section(&runner(&whole))), path()),
            "[runner.credential_volumes]",
        );
        assert!(
            kept.contains(&format!("`{whole}`")),
            "an agent id of 64 characters must be named whole"
        );
    }
}
