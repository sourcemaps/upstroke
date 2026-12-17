#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::super::{
    DEFAULT_MAX_MERGE_REPAIRS, DEFAULT_MAX_PARALLEL, EngineLimits, EngineSettings, Keys,
    OnTaskFailure, Path, RawEngine, ShellKind, UpstrokeError, Warnings, bounded_name,
    toml_error_message,
};
use super::config_error;

const ENGINE_KEYS: &str = "`shell`, `on_task_failure`, `max_parallel`, `max_merge_repairs`, \
                           `max_per_agent`, `max_per_pool`";

pub(in crate::config) fn parse_engine(
    raw: Option<toml::Value>,
    repo_path: &Path,
    limits: EngineLimits,
    warnings: &mut Warnings<'_>,
) -> Result<EngineSettings, UpstrokeError> {
    let Some(value) = raw else {
        return Ok(EngineSettings {
            shell: ShellKind::native(),
            on_task_failure: OnTaskFailure::Halt,
            max_parallel: DEFAULT_MAX_PARALLEL,
            max_merge_repairs: DEFAULT_MAX_MERGE_REPAIRS,
            max_per_agent: DEFAULT_MAX_PARALLEL,
            max_per_pool: DEFAULT_MAX_PARALLEL,
            explicit_max_per_agent: None,
            explicit_max_per_pool: None,
        });
    };
    let engine: RawEngine = value.try_into().map_err(|e| {
        let e = toml_error_message(&e, None);
        config_error(
            repo_path,
            format!(
                "[engine]: {e} (expected a table with optional `shell` and `on_task_failure` \
                 strings, and optional `max_parallel`, `max_merge_repairs`, `max_per_agent`, \
                 and `max_per_pool` whole numbers of at least 1)"
            ),
        )
    })?;
    if !engine.unknown.is_empty() {
        let keys: Vec<String> = engine
            .unknown
            .keys()
            .map(String::as_str)
            .map(bounded_name)
            .collect();
        return Err(config_error(
            repo_path,
            format!(
                "unknown key `{}` in [engine] (accepted: {ENGINE_KEYS})",
                keys.join("`, `")
            ),
        ));
    }

    let shell = match engine.shell {
        None => ShellKind::native(),
        Some(requested) => ShellKind::parse(&requested).unwrap_or_else(|| {
            warnings.warn(
                format!(
                    "unknown [engine] shell `{requested}` in {} (using the platform default; known: \
                     cmd, sh, bash, powershell, pwsh)",
                    repo_path.display()
                ),
                format_args!("unknown [engine] shell `{requested}` in "),
                Keys::None,
            );
            ShellKind::native()
        }),
    };

    let on_task_failure = match engine.on_task_failure {
        None => OnTaskFailure::Halt,
        Some(requested) => OnTaskFailure::parse(&requested).ok_or_else(|| {
            config_error(
                repo_path,
                format!(
                    "[engine] on_task_failure `{requested}` is not recognized (expected `halt` or \
                     `continue`)"
                ),
            )
        })?,
    };

    let limit = |key: &str, configured: Option<u32>, default: u32| -> Result<u32, UpstrokeError> {
        match configured {
            Some(0) => Err(config_error(
                repo_path,
                format!(
                    "[engine] `{key} = 0` is not a limit — omit it for the default of {default}, \
                     or give it a whole number of at least 1"
                ),
            )),
            Some(value) => Ok(value),
            None => Ok(default),
        }
    };
    let configured_parallel = limit("max_parallel", engine.max_parallel, DEFAULT_MAX_PARALLEL)?;

    let max_parallel = match (limits, configured_parallel > DEFAULT_MAX_PARALLEL) {
        (_, false) | (EngineLimits::Topology | EngineLimits::TopologyResume, true) => {
            configured_parallel
        }
        (EngineLimits::Fresh, true) => {
            return Err(config_error(
                repo_path,
                format!(
                    "[engine] `max_parallel = {configured_parallel}` is refused: the schema-1..3 \
                     engine runs one attempt at a time, so the run would cost and take what one \
                     worker costs and takes while the config claims {configured_parallel} — set \
                     `max_parallel = {DEFAULT_MAX_PARALLEL}` or omit it; a schema-4 run accepts it"
                ),
            ));
        }
        (
            EngineLimits::SequentialResumeWithRecordedGates | EngineLimits::SequentialResume,
            true,
        ) => {
            warnings.warn(
                format!(
                    "[engine] `max_parallel = {configured_parallel}` in {} is parsed but not acted on \
                     by this resume: this run was recorded by an engine that runs one attempt at a \
                     time, and a run keeps the execution shape it started with, so it continues at \
                     `max_parallel = {DEFAULT_MAX_PARALLEL}`. A new run created with this value runs \
                     its tasks in parallel.",
                    repo_path.display()
                ),
                format_args!("[engine] `max_parallel = {configured_parallel}` in "),
                Keys::None,
            );
            DEFAULT_MAX_PARALLEL
        }
    };
    let max_merge_repairs = limit(
        "max_merge_repairs",
        engine.max_merge_repairs,
        DEFAULT_MAX_MERGE_REPAIRS,
    )?;

    let max_per_agent = limit("max_per_agent", engine.max_per_agent, configured_parallel)?;
    let max_per_pool = limit("max_per_pool", engine.max_per_pool, configured_parallel)?;

    // A schema-4 run acts on all three: the merge-repair ceiling is recorded
    // in `run_started` and the slot limits bound the parallel scheduler. Only
    // the sequential engine leaves them inert.
    let acts_on_topology_limits = matches!(
        limits,
        EngineLimits::Topology | EngineLimits::TopologyResume
    );
    for (key, configured, default) in [
        (
            "max_merge_repairs",
            max_merge_repairs,
            DEFAULT_MAX_MERGE_REPAIRS,
        ),
        ("max_per_agent", max_per_agent, configured_parallel),
        ("max_per_pool", max_per_pool, configured_parallel),
    ] {
        if configured != default && !acts_on_topology_limits {
            warnings.warn(
                format!(
                    "[engine] `{key} = {configured}` in {} is parsed but not acted on by this engine, \
                     which runs one attempt and merges one candidate at a time (default {default})",
                    repo_path.display()
                ),
                format_args!("[engine] `{key} = {configured}` in "),
                Keys::None,
            );
        }
    }
    Ok(EngineSettings {
        shell,
        on_task_failure,
        max_parallel,
        max_merge_repairs,
        max_per_agent,
        max_per_pool,
        explicit_max_per_agent: engine.max_per_agent,
        explicit_max_per_pool: engine.max_per_pool,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{parse_engine, path, refused, section};
    use super::{DEFAULT_MAX_PARALLEL, ENGINE_KEYS, EngineLimits, OnTaskFailure};

    #[test]
    fn an_unknown_engine_key_is_refused_and_named_on_every_reading() {
        for limits in [
            EngineLimits::Fresh,
            EngineLimits::SequentialResumeWithRecordedGates,
            EngineLimits::SequentialResume,
        ] {
            let mut warnings = Vec::new();
            let message = refused(
                parse_engine(
                    Some(section("on_task_failur = \"continue\"\nmax_paralel = 4\n")),
                    path(),
                    limits,
                    &mut warnings,
                ),
                "an unknown [engine] key",
            );
            assert!(
                message.contains("`on_task_failur`"),
                "{limits:?}: {message}"
            );
            assert!(message.contains("`max_paralel`"), "{limits:?}: {message}");
            assert!(message.contains(ENGINE_KEYS), "{limits:?}: {message}");
            assert!(warnings.is_empty(), "{limits:?}: {warnings:?}");
        }

        for limits in [
            EngineLimits::Fresh,
            EngineLimits::SequentialResumeWithRecordedGates,
            EngineLimits::SequentialResume,
        ] {
            let mut warnings = Vec::new();
            let settings = parse_engine(
                Some(section("on_task_failure = \"continue\"\n")),
                path(),
                limits,
                &mut warnings,
            )
            .expect("the accepted key loads");
            assert_eq!(
                settings.on_task_failure,
                OnTaskFailure::Continue,
                "{limits:?}"
            );
            assert!(warnings.is_empty(), "{limits:?}: {warnings:?}");
        }
    }

    #[test]
    fn a_sequential_resume_announces_only_the_ceilings_the_file_wrote() {
        let mut warnings = Vec::new();
        let settings = parse_engine(
            Some(section("max_parallel = 3\n")),
            path(),
            EngineLimits::SequentialResume,
            &mut warnings,
        )
        .expect("a legacy run stays reachable");
        assert_eq!(settings.max_parallel, DEFAULT_MAX_PARALLEL);
        assert_eq!(settings.max_per_agent, 3);
        assert_eq!(settings.max_per_pool, 3);
        assert_eq!(
            warnings.len(),
            1,
            "one key was written, so one key is announced: {warnings:?}"
        );
        assert!(
            warnings
                .first()
                .is_some_and(|warning| warning.contains("`max_parallel = 3`")),
            "{warnings:?}"
        );

        let mut warnings = Vec::new();
        parse_engine(
            Some(section(
                "max_parallel = 3\nmax_per_agent = 2\nmax_per_pool = 3\n",
            )),
            path(),
            EngineLimits::SequentialResume,
            &mut warnings,
        )
        .expect("a legacy run stays reachable");
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("`max_per_agent = 2`")),
            "{warnings:?}"
        );
        assert!(
            !warnings
                .iter()
                .any(|warning| warning.contains("max_per_pool")),
            "written at its default, `max_per_pool` changes nothing: {warnings:?}"
        );
    }
}
