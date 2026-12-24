#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use super::interpret::interpret;
use super::layers;
use super::parse;
use super::raw::RawRepoConfig;
use super::read::{
    read_machine_settings, read_pools, read_repo_config, settings_table, toml_error_message,
};
use super::types::{CapturedConfig, Config, EngineLimits, FileSnapshot};
use super::{note_comparison, note_whole_keys, snapshot_file};
use crate::capacity::Pool;
use crate::error::UpstrokeError;
use crate::util;

pub(in crate::config) fn load_for_report(
    repo_config: Option<&Path>,
    discover_in: &Path,
    pools_file: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    let captured = CapturedConfig::capture(repo_config, discover_in, pools_file);
    let has_adapter = |agent: &str| crate::agent::by_id(agent).is_some();
    let mut full_warnings = Vec::new();
    let refusal = match load_captured_with(
        &captured,
        &has_adapter,
        EngineLimits::Topology,
        &mut full_warnings,
    ) {
        Ok(config) => {
            warnings.append(&mut full_warnings);
            return Ok(config);
        }
        Err(refusal) => refusal,
    };
    let repo_path = captured.repo.path();
    let machine_path = captured
        .machine
        .as_ref()
        .filter(|machine| matches!(machine.content, Ok(Some(_))))
        .map(FileSnapshot::path);
    let files = match machine_path {
        Some(machine_path) => format!(
            "the settings in {} and the machine-level settings in {}",
            repo_path.display(),
            machine_path.display()
        ),
        None => format!("the settings in {}", repo_path.display()),
    };
    let mut narrowed_warnings = Vec::new();
    match load_captured_with(
        &captured.narrowed_to_report(),
        &has_adapter,
        EngineLimits::Topology,
        &mut narrowed_warnings,
    ) {
        Ok(config) => {
            warnings.push(format!(
                "{refusal} — `upstroke capacity` reads only `[routing.strategy]` and \
                 `[capacity]` from {files} (with the pools file), so it reports from those; \
                 a run created now would refuse the file"
            ));
            warnings.append(&mut narrowed_warnings);
            Ok(config)
        }
        Err(_) => Err(refusal),
    }
}

pub(in crate::config) fn load_pools_from_location(
    location: Option<(PathBuf, bool)>,
    warnings: &mut Vec<String>,
) -> Result<Vec<Pool>, UpstrokeError> {
    let snapshot = location.map(|(path, required)| snapshot_file(&path, required));
    let has_adapter = |agent: &str| crate::agent::by_id(agent).is_some();
    read_pools(snapshot.as_ref(), &has_adapter, warnings)
}

pub(in crate::config) fn load_captured_with(
    captured: &CapturedConfig,
    has_adapter: &dyn Fn(&str) -> bool,
    limits: EngineLimits,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    let (raw, repo_path) = read_repo_config(&captured.repo)?;
    let machine = match &captured.machine {
        Some(snapshot) => read_machine_settings(snapshot)?,
        None => None,
    };
    let mut config = match machine {
        None => interpret(raw, repo_path, limits, &mut Warnings::Alone(warnings))?,
        Some(machine) => {
            let mut machine_warnings = Vec::new();
            let machine_runner = interpret(
                machine.raw,
                machine.path.clone(),
                limits,
                &mut Warnings::Layered(&mut machine_warnings),
            )?
            .runner;
            let repo_table = settings_table(&captured.repo)?;
            let supplied = layers::supplied(&machine.table, &repo_table);
            let merged = layers::merge(machine.table, repo_table);
            let layered = |error: UpstrokeError| layers::beneath(error, &machine.path);
            let raw: RawRepoConfig = merged
                .try_into()
                .map_err(|error: toml::de::Error| UpstrokeError::Config {
                    path: repo_path.clone(),
                    message: toml_error_message(&error, None),
                })
                .map_err(layered)?;
            let mut merged_alone = Vec::new();
            let mut merged_warnings = Vec::new();
            let mut merged_sink = if machine_warnings.is_empty() {
                Warnings::Alone(&mut merged_alone)
            } else {
                Warnings::Layered(&mut merged_warnings)
            };
            let mut config =
                interpret(raw, repo_path.clone(), limits, &mut merged_sink).map_err(layered)?;
            // A resume runs with the runner its run recorded, so only a new run is checked.
            if matches!(limits, EngineLimits::Fresh | EngineLimits::Topology) {
                layers::refuse_widened_container(
                    &machine_runner,
                    &config.runner,
                    &machine.path,
                    &repo_path,
                )?;
            }
            if !supplied.is_empty() {
                warnings.push(format!(
                    "machine-level settings from {} apply beneath {}: {}",
                    machine.path.display(),
                    repo_path.display(),
                    supplied.join(", ")
                ));
                config.machine_settings = Some(machine.path.clone());
            }
            if !machine_warnings.is_empty() && !merged_warnings.is_empty() {
                note_comparison();
                note_whole_keys(&machine_warnings, &merged_warnings);
                let machine_file = machine.path.display().to_string();
                let repo_file = repo_path.display().to_string();
                merged_warnings.retain(|merged| {
                    !machine_warnings
                        .iter()
                        .any(|shown| restates(shown, &machine_file, merged, &repo_file))
                });
            }
            warnings.extend(machine_warnings.into_iter().map(|warning| warning.text));
            warnings.extend(merged_alone);
            warnings.extend(merged_warnings.into_iter().map(|warning| warning.text));
            config
        }
    };
    config.pools = read_pools(captured.pools.as_ref(), has_adapter, warnings)?;
    config.machine_dir = captured.machine_dir();
    Ok(config)
}

pub(in crate::config) enum Warnings<'a> {
    Alone(&'a mut Vec<String>),
    Layered(&'a mut Vec<Shown>),
}

pub(in crate::config) struct Shown {
    text: String,
    file_at: Option<usize>,
    pub(in crate::config) keys: Keys,
}

pub(in crate::config) enum Keys {
    None,
    Kind(String),
    Gate(BTreeMap<String, toml::Value>),
}

impl Warnings<'_> {
    pub(in crate::config) fn warn(
        &mut self,
        text: String,
        before_file: fmt::Arguments<'_>,
        keys: Keys,
    ) {
        match self {
            Warnings::Alone(warnings) => warnings.push(text),
            Warnings::Layered(warnings) => {
                let mut before = parse::Measured(0);
                let file_at = fmt::write(&mut before, before_file).ok().map(|()| before.0);
                warnings.push(Shown {
                    text,
                    file_at,
                    keys,
                });
            }
        }
    }
}

impl Keys {
    pub(in crate::config) fn names(&self) -> impl Iterator<Item = &str> {
        let (kind, gate) = match self {
            Keys::None => (None, None),
            Keys::Kind(key) => (Some(key.as_str()), None),
            Keys::Gate(keys) => (None, Some(keys.keys())),
        };
        kind.into_iter()
            .chain(gate.into_iter().flatten().map(String::as_str))
    }
}

#[inline]
fn restates(machine: &Shown, machine_file: &str, merged: &Shown, repo_file: &str) -> bool {
    let (Some(at), Some(merged_at)) = (machine.file_at, merged.file_at) else {
        return false;
    };
    let after = at.saturating_add(machine_file.len());
    let merged_after = merged_at.saturating_add(repo_file.len());
    machine.keys.names().next() == merged.keys.names().next()
        && machine.text.get(..at) == merged.text.get(..merged_at)
        && machine.text.get(after..) == merged.text.get(merged_after..)
        && machine.keys.names().eq(merged.keys.names())
        && machine.text.get(at..after) == Some(machine_file)
        && merged.text.get(merged_at..merged_after) == Some(repo_file)
}

pub(in crate::config) fn repo_config_location(
    repo_config: Option<&Path>,
    discover_in: &Path,
) -> (PathBuf, bool) {
    match repo_config {
        Some(p) => (p.to_path_buf(), true),
        None => (discover_in.join("upstroke.toml"), false),
    }
}

pub(in crate::config) fn pools_location(pools_file: Option<&Path>) -> Option<(PathBuf, bool)> {
    match pools_file {
        Some(p) => Some((p.to_path_buf(), true)),
        None => discovered_pools_path().map(|p| (p, false)),
    }
}

pub(in crate::config) fn discovered_pools_path() -> Option<PathBuf> {
    Some(util::user_upstroke_dir()?.join("pools.toml"))
}

impl CapturedConfig {
    fn machine_dir(&self) -> Option<PathBuf> {
        self.pools
            .as_ref()
            .and_then(|pools| pools.path().parent())
            .map(Path::to_path_buf)
    }

    fn narrowed_to_report(self) -> Self {
        Self {
            repo: narrowed_to_report(self.repo),
            machine: self.machine.map(narrowed_to_report),
            pools: self.pools,
        }
    }
}

fn narrowed_to_report(snapshot: FileSnapshot) -> FileSnapshot {
    let Ok(Some(bytes)) = &snapshot.content else {
        return snapshot;
    };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return snapshot;
    };
    let Ok(mut table) = text.parse::<toml::Table>() else {
        return snapshot;
    };
    let mut narrowed = toml::Table::new();
    if let Some(capacity) = table.remove("capacity") {
        narrowed.insert("capacity".to_owned(), capacity);
    }
    match table.remove("routing") {
        Some(toml::Value::Table(mut routing)) => {
            if let Some(strategy) = routing.remove("strategy") {
                let mut kept = toml::Table::new();
                kept.insert("strategy".to_owned(), strategy);
                narrowed.insert("routing".to_owned(), toml::Value::Table(kept));
            }
        }
        Some(malformed) => {
            narrowed.insert("routing".to_owned(), malformed);
        }
        None => {}
    }
    match toml::to_string(&narrowed) {
        Ok(serialised) => FileSnapshot {
            path: snapshot.path,
            required: snapshot.required,
            content: Ok(Some(serialised.into_bytes())),
        },
        Err(_) => snapshot,
    }
}
