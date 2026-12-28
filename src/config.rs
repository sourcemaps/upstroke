// LEGACY-EFFECT: this module is in the **frozen legacy section** of
// `effects/allowlist.toml`, which carries its justification and the condition

#![allow(clippy::disallowed_methods)]

mod interpret;
mod layers;
mod load;
mod parse;
mod raw;
mod read;
mod types;

pub use self::types::{
    AskBefore, Budgets, CapturedConfig, CompiledOverride, Config, DEFAULT_ATTEMPTS_PER,
    DEFAULT_GATE_TIMEOUT, DEFAULT_MAX_MERGE_REPAIRS, DEFAULT_MAX_PARALLEL,
    DEFAULT_REVIEW_PASS_TIMEOUT, DEFAULT_WAIT_ON_BLOCK, EngineLimits, FileSnapshot, GateConfig,
    KindChain, LAST_SEQUENTIAL_SCHEMA, MACHINE_SETTINGS, OnTaskFailure, Pin, RunnerMount,
    RunnerSelection, SecondOpinion, Strategy, StrategyMode,
};

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use self::load::{
    Keys, Shown, Warnings, load_pools_from_location, pools_location, repo_config_location,
};
use self::raw::{RawEngine, RawGate, RawInteraction, RawPool, RawPools, RawRepoConfig, RawRunner};
use self::read::{bounded_name, toml_error_message};
use self::types::{EngineSettings, InteractionSettings, RUNNER_KEYS};
use crate::capacity::{self, Allowance, Pool, PoolKind, Source};
use crate::error::UpstrokeError;
use crate::gates::ShellKind;
use crate::interaction::InteractionMode;
use crate::ir::{Effort, ResolvedEffortPolicy, TaskKind, Tier};
use crate::topology::events::RunnerKind;

impl Budgets {
    pub fn any(self) -> bool {
        self.run_usd.is_some() || self.task_usd.is_some()
    }
}

pub fn check_budget(name: &str, limit: f64) -> Result<(), String> {
    if !limit.is_finite() || limit <= 0.0 {
        return Err(format!(
            "`{name} = {limit}` is not a spendable ceiling — omit it for unlimited, or give it a \
             positive number of dollars"
        ));
    }
    Ok(())
}

impl EngineLimits {
    #[must_use]
    pub fn for_resume(effective_schema: u32, gates_recorded: bool) -> Self {
        if effective_schema > LAST_SEQUENTIAL_SCHEMA {
            Self::TopologyResume
        } else if gates_recorded {
            Self::SequentialResumeWithRecordedGates
        } else {
            Self::SequentialResume
        }
    }
}

impl RunnerSelection {
    #[must_use]
    pub fn host_default() -> Self {
        Self {
            kind: RunnerKind::Host,
            image: None,
            credential_volumes: BTreeMap::new(),
            mounts: Vec::new(),
            from_config: false,
        }
    }
}

impl Config {
    pub fn chain_for(&self, kind: TaskKind) -> KindChain {
        self.chains
            .get(&kind)
            .cloned()
            .unwrap_or_else(|| KindChain {
                chain: default_chain(kind),
                attempts_per: DEFAULT_ATTEMPTS_PER,
                from_config: false,
            })
    }

    pub fn effort_for(&self, tier: Tier) -> Effort {
        self.pins
            .iter()
            .find(|pin| pin.tier == tier)
            .and_then(|pin| pin.effort)
            .unwrap_or_else(|| Effort::for_tier(tier))
    }

    pub fn implementation_effort(&self, tier: Tier) -> Effort {
        self.implementation_effort_override
            .unwrap_or_else(|| self.effort_for(tier))
    }

    pub fn review_effort(&self) -> Effort {
        self.review_effort_override
            .unwrap_or_else(|| self.effort_for(self.review_tier.unwrap_or(Tier::Frontier)))
    }

    pub fn resolved_effort_policy(&self) -> ResolvedEffortPolicy {
        ResolvedEffortPolicy {
            small: self.implementation_effort(Tier::Small),
            mid: self.implementation_effort(Tier::Mid),
            frontier: self.implementation_effort(Tier::Frontier),
            review: self.review_effort(),
        }
    }
}

pub fn default_chain(kind: TaskKind) -> Vec<Tier> {
    match kind {
        TaskKind::Design => vec![Tier::Frontier],
        TaskKind::Implement | TaskKind::Refactor => vec![Tier::Mid, Tier::Frontier],
        TaskKind::Fix | TaskKind::Test => vec![Tier::Small, Tier::Mid, Tier::Frontier],
        TaskKind::Docs | TaskKind::Chore => vec![Tier::Small, Tier::Mid],
    }
}

pub fn load(
    repo_config: Option<&Path>,
    discover_in: &Path,
    pools_file: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    load_limits(
        repo_config,
        discover_in,
        pools_file,
        EngineLimits::Topology,
        warnings,
    )
}

pub fn load_for_report(
    repo_config: Option<&Path>,
    discover_in: &Path,
    pools_file: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    self::load::load_for_report(repo_config, discover_in, pools_file, warnings)
}

pub fn load_limits(
    repo_config: Option<&Path>,
    discover_in: &Path,
    pools_file: Option<&Path>,
    limits: EngineLimits,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    load_with(
        repo_config,
        discover_in,
        pools_file,
        &|agent| crate::agent::by_id(agent).is_some(),
        limits,
        warnings,
    )
}

/// Loads pool definitions from `pools_file` (or the default `~/.upstroke/pools.toml`
/// when `None`), preserving exact file order without reading `./upstroke.toml` or
/// machine-level `upstroke.toml`.
///
/// Returns an empty list when `pools_file` is `None` and the default pools file (or
/// user home directory) does not exist.
///
/// # Errors
///
/// Returns [`UpstrokeError::Config`] or [`UpstrokeError::Io`] when an explicit
/// `pools_file` is missing, unreadable, or malformed, or when the default pools file
/// exists and cannot be read or parsed.
pub fn load_pools(
    pools_file: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<Vec<Pool>, UpstrokeError> {
    load_pools_from_location(pools_location(pools_file), warnings)
}

pub fn load_with(
    repo_config: Option<&Path>,
    discover_in: &Path,
    pools_file: Option<&Path>,
    has_adapter: &dyn Fn(&str) -> bool,
    limits: EngineLimits,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    load_captured_with(
        &CapturedConfig::capture(repo_config, discover_in, pools_file),
        has_adapter,
        limits,
        warnings,
    )
}

pub fn load_captured(
    captured: &CapturedConfig,
    limits: EngineLimits,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    load_captured_with(
        captured,
        &|agent| crate::agent::by_id(agent).is_some(),
        limits,
        warnings,
    )
}

pub fn load_captured_with(
    captured: &CapturedConfig,
    has_adapter: &dyn Fn(&str) -> bool,
    limits: EngineLimits,
    warnings: &mut Vec<String>,
) -> Result<Config, UpstrokeError> {
    self::load::load_captured_with(captured, has_adapter, limits, warnings)
}

impl FileSnapshot {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn text(&self) -> Result<Option<String>, UpstrokeError> {
        let io_error = |source| UpstrokeError::Io {
            path: self.path.clone(),
            source,
        };
        match &self.content {
            Ok(None) => Ok(None),
            Ok(Some(bytes)) => String::from_utf8(bytes.clone()).map(Some).map_err(|_| {
                io_error(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "stream did not contain valid UTF-8",
                ))
            }),
            Err((kind, message)) => Err(io_error(io::Error::new(*kind, message.clone()))),
        }
    }
}

#[must_use]
pub fn snapshot_file(path: &Path, required: bool) -> FileSnapshot {
    let content = match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err((error.kind(), error.to_string())),
    };
    FileSnapshot {
        path: path.to_path_buf(),
        required,
        content,
    }
}

impl CapturedConfig {
    #[must_use]
    pub fn capture(
        repo_config: Option<&Path>,
        discover_in: &Path,
        pools_file: Option<&Path>,
    ) -> Self {
        let (repo_path, repo_required) = repo_config_location(repo_config, discover_in);
        let pools = pools_location(pools_file);
        let machine = pools
            .as_ref()
            .and_then(|(pools_path, _)| pools_path.parent())
            .map(|machine_dir| machine_dir.join(MACHINE_SETTINGS))
            .filter(|machine_path| !layers::same_file(machine_path, &repo_path))
            .map(|machine_path| snapshot_file(&machine_path, false));
        Self {
            repo: snapshot_file(&repo_path, repo_required),
            machine,
            pools: pools.map(|(path, required)| snapshot_file(&path, required)),
        }
    }

    pub fn files(&self) -> impl Iterator<Item = &FileSnapshot> {
        std::iter::once(&self.repo)
            .chain(self.machine.as_ref())
            .chain(self.pools.as_ref())
    }
}

#[cfg(not(test))]
#[inline]
fn note_interpretation() {}

#[cfg(not(test))]
#[inline]
fn note_whole_keys(_machine: &[Shown], _merged: &[Shown]) {}

#[cfg(not(test))]
#[inline]
fn note_comparison() {}

#[cfg(test)]
mod interpretations {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<usize> = const { Cell::new(0) };
        static WHOLE_TEXTS: Cell<usize> = const { Cell::new(0) };
        static COMPARISONS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn note() {
        COUNT.with(|count| count.set(count.get() + 1));
    }

    pub(super) fn note_whole_key() {
        WHOLE_TEXTS.with(|count| count.set(count.get() + 1));
    }

    pub(super) fn note_comparison() {
        COMPARISONS.with(|count| count.set(count.get() + 1));
    }

    pub(super) fn counted(load: impl FnOnce()) -> usize {
        COUNT.with(|count| count.set(0));
        load();
        COUNT.with(Cell::get)
    }

    pub(super) fn comparison_work(load: impl FnOnce()) -> (usize, usize) {
        WHOLE_TEXTS.with(|count| count.set(0));
        COMPARISONS.with(|count| count.set(0));
        load();
        (WHOLE_TEXTS.with(Cell::get), COMPARISONS.with(Cell::get))
    }
}

#[cfg(test)]
#[inline]
fn note_interpretation() {
    interpretations::note();
}

#[cfg(test)]
#[inline]
fn note_whole_keys(machine: &[Shown], merged: &[Shown]) {
    machine
        .iter()
        .chain(merged)
        .flat_map(|warning| warning.keys.names())
        .for_each(|_| interpretations::note_whole_key());
}

#[cfg(test)]
#[inline]
fn note_comparison() {
    interpretations::note_comparison();
}

#[cfg(test)]
use self::load::discovered_pools_path;
#[cfg(test)]
use self::parse::{read_runner, refuse_legacy_container_selection};
#[cfg(test)]
use crate::catalog;

#[cfg(test)]
mod tests {
    use super::*;

    use std::env;

    use std::sync::OnceLock;

    /// The scratch trees these tests share, guarded for the life of the
    /// process.
    ///
    /// Each of the three roots below was
    /// `temp_dir()/upstroke-<what>-<pid>`, created and never removed
    /// (`PR7-SCRATCH-FIXTURE-LEAK`). They are process-wide because every
    /// test here reads them, so nothing narrower can own them; a `static`'s
    /// `Drop` is one of the two this suite genuinely never runs, and one
    /// tree per process is what that costs.
    fn tree(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
        let parent = env::temp_dir();
        match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        }
    }

    /// A guarded tree and a path inside it, held together so the tree
    /// outlives every reader.
    struct Shared {
        _tree: crate::rundir::scratch_tree::ScratchTree,
        path: PathBuf,
    }

    fn scratch(name: &str, content: &str) -> PathBuf {
        static SHARED: OnceLock<Shared> = OnceLock::new();
        let dir = &SHARED
            .get_or_init(|| {
                let tree = tree("config-tests");
                let path = tree.path().to_path_buf();
                Shared { _tree: tree, path }
            })
            .path;
        let path = dir.join(name);
        fs::write(&path, content).expect("write scratch file");
        path
    }

    fn missing() -> PathBuf {
        static SHARED: OnceLock<Shared> = OnceLock::new();
        SHARED
            .get_or_init(|| {
                let tree = tree("config-nopools");
                let path = tree.path().join("pools.toml");
                fs::write(
                    &path,
                    "# no pools
",
                )
                .expect("empty pools file");
                Shared { _tree: tree, path }
            })
            .path
            .clone()
    }

    fn hermetic() -> PathBuf {
        static SHARED: OnceLock<Shared> = OnceLock::new();
        SHARED
            .get_or_init(|| {
                let tree = tree("config-hermetic");
                let path = tree.path().to_path_buf();
                Shared { _tree: tree, path }
            })
            .path
            .clone()
    }

    #[test]
    fn discovery_uses_the_given_root_not_cwd() {
        let root = scratch("discovery-root.toml", "unused = true\n")
            .parent()
            .expect("parent")
            .to_path_buf();
        let repo_root = root.join("discovery-repo");
        fs::create_dir_all(&repo_root).expect("repo root");
        fs::write(
            repo_root.join("upstroke.toml"),
            "[[gates]]\nname = \"only-here\"\ncmd = \"git --version\"\n",
        )
        .expect("write config");
        let mut warnings = Vec::new();
        let cfg = load(None, &repo_root, Some(&missing()), &mut warnings).expect("discover");
        let gates = cfg.gates.expect("gates found via repo root");
        assert_eq!(gates[0].name, "only-here");
    }

    #[test]
    fn a_load_validates_the_captured_bytes_and_not_a_second_read_of_the_file() {
        let refusing = "[engine]\nmax_parallel = 3\n";
        let accepted = "[engine]\nmax_merge_repairs = 4\n";
        let path = scratch("abarefusing.toml", refusing);
        let captured = CapturedConfig::capture(Some(&path), &hermetic(), Some(&missing()));

        fs::write(&path, accepted).expect("B, for the length of the validation");
        let mut warnings = Vec::new();
        let error = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
            .expect_err("the captured bytes are the ones that had to be validated");
        assert!(
            error.to_string().contains("max_parallel = 3"),
            "the transient file was validated in place of the captured one: {error}"
        );

        fs::write(&path, refusing).expect("A restored");
        assert_eq!(
            CapturedConfig::capture(Some(&path), &hermetic(), Some(&missing())),
            captured,
            "the excursion is invisible to the confirmation, which is why the \
             validation is what had to see it"
        );

        let path = scratch("abaaccepted.toml", accepted);
        let captured = CapturedConfig::capture(Some(&path), &hermetic(), Some(&missing()));
        fs::write(&path, refusing).expect("B, for the length of the validation");
        let cfg = load_captured(&captured, EngineLimits::Fresh, &mut warnings)
            .expect("the captured config is loadable, whatever the file says now");
        assert_eq!(cfg.max_merge_repairs, 4, "and it is the captured one");
        fs::write(&path, accepted).expect("A restored");
        assert_eq!(
            CapturedConfig::capture(Some(&path), &hermetic(), Some(&missing())),
            captured
        );
    }

    #[test]
    fn a_capture_covers_the_pools_file_as_well_as_the_repo_config() {
        let repo = scratch("capturedpools-config.toml", "[engine]\nshell = \"bash\"\n");
        let pools = scratch(
            "capturedpools-pools.toml",
            "[pools.one]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n",
        );
        let captured = CapturedConfig::capture(Some(&repo), &hermetic(), Some(&pools));
        let machine = pools
            .parent()
            .expect("the pools file is in a directory")
            .join(MACHINE_SETTINGS);
        assert_eq!(
            captured.files().map(FileSnapshot::path).collect::<Vec<_>>(),
            vec![repo.as_path(), machine.as_path(), pools.as_path()],
            "the machine-level settings file beside the pools file is captured too, present or \
             not, so a run confirms it has not changed either"
        );

        fs::write(
            &pools,
            "[pools.two]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n",
        )
        .expect("the transient pools file");
        let mut warnings = Vec::new();
        let cfg = load_captured(&captured, EngineLimits::Fresh, &mut warnings).expect("load");
        assert_eq!(
            cfg.pools
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            vec!["one"],
            "the pools that were captured are the pools that were parsed"
        );
    }

    struct Layers {
        _tree: crate::rundir::scratch_tree::ScratchTree,
        repo: PathBuf,
        machine_dir: PathBuf,
    }

    impl Layers {
        fn new(tag: &str, machine: Option<&str>, repo: Option<&str>) -> Self {
            let tree = tree(tag);
            let repo_dir = tree.path().join("repo");
            let machine_dir = tree.path().join("machine");
            for dir in [&repo_dir, &machine_dir] {
                fs::create_dir_all(dir).expect("a layer directory");
            }
            fs::write(machine_dir.join("pools.toml"), "# no pools\n").expect("the pools file");
            if let Some(text) = machine {
                fs::write(machine_dir.join(MACHINE_SETTINGS), text).expect("machine settings");
            }
            if let Some(text) = repo {
                fs::write(repo_dir.join("upstroke.toml"), text).expect("repo settings");
            }
            Self {
                _tree: tree,
                repo: repo_dir,
                machine_dir,
            }
        }

        fn machine_file(&self) -> PathBuf {
            self.machine_dir.join(MACHINE_SETTINGS)
        }

        fn repo_file(&self) -> PathBuf {
            self.repo.join("upstroke.toml")
        }

        fn load(&self, warnings: &mut Vec<String>) -> Result<Config, UpstrokeError> {
            load(
                None,
                &self.repo,
                Some(&self.machine_dir.join("pools.toml")),
                warnings,
            )
        }
    }

    fn interpretations_of(layers: &Layers, warnings: &mut Vec<String>) -> usize {
        interpretations::counted(|| {
            layers.load(warnings).expect("both layers load");
        })
    }

    fn comparison_work_of(
        layers: &Layers,
        limits: EngineLimits,
        warnings: &mut Vec<String>,
    ) -> (usize, usize) {
        interpretations::comparison_work(|| {
            load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                warnings,
            )
            .expect("the settings load");
        })
    }

    #[test]
    fn a_warning_whose_words_after_its_file_differ_is_kept() {
        let layers = Layers::new(
            "s11-words-after-file",
            Some("[engine]\nmax_per_pool = 9\n"),
            Some("[engine]\nmax_parallel = 2\n"),
        );
        let mut warnings = Vec::new();
        comparison_work_of(&layers, EngineLimits::SequentialResume, &mut warnings);
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("max_per_pool = 9") && w.ends_with("(default 2)")),
            "the merge's warning differs from the machine file's only after the file, so it is kept: {warnings:?}"
        );
    }

    #[test]
    fn a_machine_key_holding_the_machine_files_path_is_warned_about_once() {
        let layers = Layers::new("s11-machine-path-key", Some(""), Some(""));
        let machine_file = layers.machine_file().display().to_string();
        let mut routing = toml::Table::new();
        routing.insert(machine_file.clone(), toml::Value::Integer(1));
        let mut settings = toml::Table::new();
        settings.insert("routing".to_owned(), toml::Value::Table(routing));
        fs::write(layers.machine_file(), settings.to_string()).expect("machine settings");
        let mut warnings = Vec::new();
        layers.load(&mut warnings).expect("both layers load");
        let kinds: Vec<&String> = warnings
            .iter()
            .filter(|w| w.starts_with("unknown routing kind "))
            .collect();
        assert_eq!(
            kinds.len(),
            1,
            "the machine file's kind is warned about once: {warnings:?}"
        );
        assert!(
            kinds
                .iter()
                .all(|w| w.ends_with(&format!(" in {machine_file} (ignored)"))),
            "and against the machine file: {warnings:?}"
        );
    }

    #[test]
    fn a_machine_value_holding_the_machine_files_path_is_warned_about_once() {
        let layers = Layers::new("s11-machine-path-value", Some(""), Some(""));
        let machine_file = layers.machine_file().display().to_string();
        let shell = toml::Value::String(machine_file.clone()).to_string();
        fs::write(
            layers.machine_file(),
            format!("[engine]\nshell = {shell}\n"),
        )
        .expect("machine settings");
        let mut warnings = Vec::new();
        layers.load(&mut warnings).expect("both layers load");
        let about = format!("unknown [engine] shell `{machine_file}` in {machine_file} ");
        assert_eq!(
            warnings
                .iter()
                .filter(|w| w.starts_with("unknown [engine] shell "))
                .count(),
            1,
            "the machine file's shell is warned about once: {warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.starts_with(&about)),
            "and against the machine file: {warnings:?}"
        );
    }

    #[test]
    fn a_repository_value_holding_its_own_path_keeps_its_warning() {
        let layers = Layers::new("s11-own-path-value", Some(""), Some(""));
        let machine_file = layers.machine_file().display().to_string();
        let repo_file = layers.repo_file().display().to_string();
        let machine_shell = toml::Value::String(format!("x{machine_file}")).to_string();
        let repo_shell = toml::Value::String(format!("x{repo_file}")).to_string();
        fs::write(
            layers.machine_file(),
            format!("[engine]\nshell = {machine_shell}\n"),
        )
        .expect("machine settings");
        fs::write(
            layers.repo_file(),
            format!("[engine]\nshell = {repo_shell}\n"),
        )
        .expect("repo settings");
        let mut warnings = Vec::new();
        layers.load(&mut warnings).expect("both layers load");
        for file in [&machine_file, &repo_file] {
            let about = format!("unknown [engine] shell `x{file}` in {file} ");
            assert_eq!(
                warnings.iter().filter(|w| w.starts_with(&about)).count(),
                1,
                "each file's own shell is warned about once: {warnings:?}"
            );
        }
    }

    #[test]
    fn a_gate_keys_value_is_not_compared() {
        let gate = |value: u8| format!("[[gates]]\nname = 'check'\ncmd = 'noop'\ntypo = {value}\n");
        let layers = Layers::new("s11-gate-key-value", Some(&gate(1)), Some(&gate(2)));
        let machine_file = layers.machine_file().display().to_string();
        for limits in [
            EngineLimits::TopologyResume,
            EngineLimits::SequentialResumeWithRecordedGates,
        ] {
            let mut warnings = Vec::new();
            load_with(
                None,
                &layers.repo,
                Some(&layers.machine_dir.join("pools.toml")),
                &|_| true,
                limits,
                &mut warnings,
            )
            .expect("recorded gates allow unknown keys");
            let given: Vec<&String> = warnings
                .iter()
                .filter(|w| w.contains("unknown key"))
                .collect();
            assert_eq!(
                given.len(),
                1,
                "the entry's unknown key is warned about once: {warnings:?}"
            );
            assert!(
                given.iter().all(|w| w.contains(&machine_file)),
                "and against the machine file: {warnings:?}"
            );
        }
    }

    #[test]
    fn a_pools_file_in_the_repository_root_makes_one_layer_not_two() {
        let tree = tree("config-layers-same-file");
        let repo = tree.path().to_path_buf();
        fs::write(repo.join("upstroke.toml"), "[engine]\nmax_parallel = 2\n").expect("settings");
        fs::write(repo.join("pools.toml"), "# no pools\n").expect("pools");
        let captured = CapturedConfig::capture(None, &repo, Some(&repo.join("pools.toml")));
        assert_eq!(
            captured.machine, None,
            "the settings file beside this pools file is the repository's own"
        );
        let mut warnings = Vec::new();
        let cfg = load_captured(&captured, EngineLimits::Topology, &mut warnings).expect("load");
        assert_eq!(cfg.max_parallel, 2);
        assert_eq!(cfg.machine_settings, None);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    fn pool_from(body: &str, warnings: &mut Vec<String>) -> Result<Pool, UpstrokeError> {
        let tree = tree("config-usage-keys");
        let pools = tree.path().join("pools.toml");
        fs::write(&pools, body).expect("the pools file");
        load(None, tree.path(), Some(&pools), warnings).map(|mut cfg| {
            assert_eq!(cfg.pools.len(), 1, "one pool in the fixture");
            cfg.pools.remove(0)
        })
    }

    #[test]
    fn load_pools_reads_only_pools_file_in_order_and_ignores_repo_config() {
        let root = tree("config-load-pools");
        let dir = root.path();

        // Plant an invalid upstroke.toml beside pools.toml; load_pools must ignore
        // both repository ./upstroke.toml and machine-level upstroke.toml.
        fs::write(dir.join("upstroke.toml"), "this is = [not valid toml\n")
            .expect("invalid sibling upstroke.toml");

        let pools_path = dir.join("pools.toml");
        fs::write(
            &pools_path,
            "\
[pools.zeta]
kind = \"subscription-window\"
agent = \"claude-code\"
profile = \"/profiles/zeta\"

[pools.alpha]
kind = \"credits\"
agent = \"copilot\"

[pools.mid]
kind = \"api-key\"
agent = \"unknown-agent\"
",
        )
        .expect("pools file");

        let mut warnings = Vec::new();
        let pools = load_pools(Some(&pools_path), &mut warnings).expect("load_pools succeeds");
        let names: Vec<&str> = pools.iter().map(|pool| pool.name.as_str()).collect();
        assert_eq!(
            names,
            ["zeta", "alpha", "mid"],
            "pools must stay in exact pools.toml entry order"
        );
        assert_eq!(pools[0].profile.as_deref(), Some("/profiles/zeta"));
        assert!(pools[0].usable);
        assert!(pools[1].usable);
        assert!(!pools[2].usable, "unknown agent marks pool unusable");

        // Missing explicit --pools fails closed.
        let missing_explicit = dir.join("missing-pools.toml");
        let mut missing_warnings = Vec::new();
        let err = load_pools(Some(&missing_explicit), &mut missing_warnings)
            .expect_err("missing explicit --pools must fail closed");
        assert!(
            matches!(err, UpstrokeError::Config { .. })
                && err.to_string().contains("pools file not found"),
            "unexpected error for missing explicit --pools: {err}"
        );

        // Malformed explicit --pools fails closed.
        let malformed_path = dir.join("malformed-pools.toml");
        fs::write(&malformed_path, "[pools.bad\n").expect("malformed pools file");
        let mut bad_warnings = Vec::new();
        let bad = load_pools(Some(&malformed_path), &mut bad_warnings)
            .expect_err("malformed explicit --pools must fail closed");
        assert!(
            matches!(bad, UpstrokeError::Config { .. }),
            "unexpected error for malformed pools: {bad}"
        );

        // Default location is optional: missing default file or missing home returns empty.
        assert!(
            pools_location(None).is_none_or(|(_, required)| !required),
            "default pools location must be optional"
        );
        let mut absent_default_warnings = Vec::new();
        let absent_default = load_pools_from_location(
            Some((dir.join("absent-default-pools.toml"), false)),
            &mut absent_default_warnings,
        )
        .expect("missing default pools.toml must return empty");
        assert!(absent_default.is_empty());
        assert!(absent_default_warnings.is_empty());

        let mut no_home_warnings = Vec::new();
        let no_home = load_pools_from_location(None, &mut no_home_warnings)
            .expect("absent home directory must return empty");
        assert!(no_home.is_empty());
        assert!(no_home_warnings.is_empty());

        if discovered_pools_path().is_none_or(|path| !path.exists()) {
            let mut default_warnings = Vec::new();
            let default_pools =
                load_pools(None, &mut default_warnings).expect("missing default pools returns ok");
            assert!(default_pools.is_empty());
        }
    }

    const API_POOL: &str = "[pools.api]\nkind = \"api-key\"\nagent = \"claude-code\"\n";

    mod engine_and_runner;
    mod layers;
    mod pools_and_gates;
    mod routing;
}
