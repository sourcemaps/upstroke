// LEGACY-EFFECT: this module is in the frozen legacy section of
// `effects/allowlist.toml`, which carries its justification.
#![allow(clippy::disallowed_methods)]

mod checks;
pub(crate) mod graph;
mod render;

use std::fs;
use std::path::{Path, PathBuf};

use crate::agent;
use crate::capacity;
use crate::config::{self, Config};
use crate::error::UpstrokeError;
use crate::gates::{self, ShellGate};
use crate::ir::Plan;
use crate::plan::{self, Parsed};
use crate::review;
use crate::route::ResolvedChain;

#[derive(Debug, Clone)]
pub struct ValidateOptions {
    pub plan_path: PathBuf,
    pub config_path: Option<PathBuf>,
    pub config_root: PathBuf,
    pub pools_path: Option<PathBuf>,
    pub engine_limits: config::EngineLimits,
}

#[derive(Debug)]
pub struct Row {
    pub id: String,
    pub kind: String,
    pub deps: String,
    pub chain: String,
}

#[derive(Debug)]
pub struct Report {
    pub plan: Plan,
    pub rows: Vec<Row>,
    pub warnings: Vec<String>,
    pub strategy: String,
    pub capacity: String,
    pub review: String,
    pub effort: String,
    pub gates: Vec<String>,
    pub gates_from_config: bool,
}

#[derive(Debug)]
pub struct Analysis {
    pub plan: Plan,
    pub config: Config,
    pub chains: Vec<ResolvedChain>,
    pub gates: Vec<ShellGate>,
    pub gates_from_config: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedInputs {
    plan: config::FileSnapshot,
    config: config::CapturedConfig,
    gate_inputs: Vec<config::FileSnapshot>,
}

const GATE_DERIVATION_INPUTS: &[&str] = &["Cargo.toml", "go.mod", "package.json"];

impl CapturedInputs {
    #[must_use]
    pub fn capture(opts: &ValidateOptions) -> Self {
        Self {
            plan: config::snapshot_file(&opts.plan_path, true),
            config: config::CapturedConfig::capture(
                opts.config_path.as_deref(),
                &opts.config_root,
                opts.pools_path.as_deref(),
            ),
            gate_inputs: GATE_DERIVATION_INPUTS
                .iter()
                .map(|name| config::snapshot_file(&opts.config_root.join(name), false))
                .collect(),
        }
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        std::iter::once(&self.plan)
            .chain(self.config.files())
            .chain(&self.gate_inputs)
            .map(|file| file.path().to_path_buf())
            .collect()
    }
}

/// Snapshots the plan and configuration files `opts` names, then analyzes them with
/// `analyze_captured`.
///
/// # Errors
///
/// Fails as `analyze_captured` does. Taking the snapshots cannot fail: a read error is kept in
/// the snapshot and reported when the analysis reads it.
pub fn analyze(opts: &ValidateOptions) -> Result<Analysis, UpstrokeError> {
    analyze_captured(&CapturedInputs::capture(opts), opts)
}

/// Analyzes captured inputs into the parsed plan, the loaded configuration, each task's routing
/// chain and the gates.
///
/// Along the way it checks the task graph and the pins. On a fresh run (`EngineLimits::Fresh` or
/// `EngineLimits::Topology`) it also checks the Antigravity worker efforts, and for
/// `EngineLimits::Topology` that no task with an output artifact can reach an Antigravity worker.
/// A resume skips both checks: it keeps the bindings and efforts its run recorded, which today's
/// configuration may no longer match, and the adapter still checks each command it builds. Gates
/// come from the configuration when it defines them, else `gates::derive` finds them under
/// `opts.config_root`.
/// Every warning gathered on the way is returned in the result.
///
/// # Errors
///
/// - `UpstrokeError::Io` when the plan file was absent, could not be read, or is not UTF-8.
/// - `UpstrokeError::Parse` when no plan adapter recognizes the plan or it yields no tasks.
/// - The configuration's own error when it does not load (see `config::load_captured`).
/// - `UpstrokeError::Validation` for a duplicate task id, a dependency on an unknown id, or a
///   dependency cycle.
/// - `UpstrokeError::Config`, naming the repository configuration path, when a pin names an
///   agent with no adapter in this build.
/// - `UpstrokeError::Refused` when, on a fresh run, an Antigravity model in a task's routing
///   chain does not support the implementation effort of its tier, or, for
///   `EngineLimits::Topology`, stands in the chain of a task that writes an output artifact.
///
/// A parse refusal, and every error after the plan parses, carries the warnings gathered so far
/// as `UpstrokeError::WithWarnings` when there are any.
pub fn analyze_captured(
    captured: &CapturedInputs,
    opts: &ValidateOptions,
) -> Result<Analysis, UpstrokeError> {
    let raw = captured.plan.text()?.ok_or_else(|| UpstrokeError::Io {
        path: captured.plan.path().to_path_buf(),
        source: std::io::Error::new(std::io::ErrorKind::NotFound, "plan not found"),
    })?;
    let Parsed {
        plan,
        warnings: mut all_warnings,
    } = plan::detect(&raw)?.parse_with_warnings(&raw)?;
    let config =
        match config::load_captured(&captured.config, opts.engine_limits, &mut all_warnings) {
            Ok(config) => config,
            Err(error) => return Err(error.with_warnings(all_warnings)),
        };
    let chains = match checks::validate_and_resolve(&plan, &config, opts, &mut all_warnings) {
        Ok(chains) => chains,
        Err(error) => return Err(error.with_warnings(all_warnings)),
    };
    let gates_from_config = config.gates.is_some();
    let gates = match &config.gates {
        Some(configured) => configured
            .iter()
            .map(|g| ShellGate {
                name: g.name.clone(),
                cmd: g.cmd.clone(),
                timeout: g.timeout,
                shell: config.shell,
            })
            .collect(),
        None => gates::derive(&opts.config_root, config.shell),
    };
    Ok(Analysis {
        plan,
        config,
        chains,
        gates,
        gates_from_config,
        warnings: all_warnings,
    })
}

pub fn builtin_adapter(agent: &str) -> bool {
    agent::by_id(agent).is_some()
}

/// Validates the plan and configuration `opts` names and builds its `Report`.
///
/// The report holds a row per task, from its routing chain and any second opinion, plus the
/// strategy, capacity, review and effort echoes and the gate names. Reviews are planned by
/// `review::plan_for` over the built-in adapters. Gate resolution is previewed into the warnings,
/// and pool capacity is gathered only when pools are configured; neither can fail the call.
///
/// # Errors
///
/// Fails as `analyze` does, or with the `UpstrokeError::Refused` that `review::plan_for` returns,
/// which then carries the warnings gathered so far as `UpstrokeError::WithWarnings` when there
/// are any.
pub fn run(opts: &ValidateOptions) -> Result<Report, UpstrokeError> {
    let analysis = analyze(opts)?;
    let mut warnings = analysis.warnings;
    gates::preview_resolution(&analysis.gates, &opts.config_root, &mut warnings);
    let reviews = match review::plan_for(
        &analysis.plan,
        &analysis.chains,
        &analysis.config,
        builtin_adapter,
        &mut warnings,
    ) {
        Ok(reviews) => reviews,
        Err(error) => return Err(error.with_warnings(warnings)),
    };
    let rows = analysis
        .plan
        .tasks
        .iter()
        .zip(analysis.chains)
        .enumerate()
        .map(|(index, (task, chain))| {
            let second = reviews.second_opinion.get(index).and_then(Option::as_ref);
            render::to_row(task, chain, second)
        })
        .collect();
    let gathered = gathered_capacity(&opts.config_root, &analysis.config, &mut warnings);
    Ok(Report {
        rows,
        warnings,
        strategy: render::strategy_echo(&analysis.config),
        capacity: render::capacity_echo(&analysis.config, &gathered),
        review: render::review_echo(&reviews, analysis.config.review_cross_family),
        effort: render::effort_echo(&analysis.config),
        gates: analysis.gates.into_iter().map(|gate| gate.name).collect(),
        gates_from_config: analysis.gates_from_config,
        plan: analysis.plan,
    })
}

fn gathered_capacity(
    repo_root: &Path,
    config: &Config,
    warnings: &mut Vec<String>,
) -> capacity::Gathered {
    if config.pools.is_empty() {
        return capacity::Gathered::default();
    }
    capacity::machine::gather(
        &capacity::machine::GatherOptions {
            scope: config.capacity_scope,
            repo_root,
            machine_dir: config.machine_dir.as_deref(),
            pools: &config.pools,
            now_unix: crate::util::unix_seconds_now(),
        },
        warnings,
    )
}

impl Report {
    pub fn render(&self) -> String {
        render::report(self)
    }

    /// Writes the normalized plan as pretty JSON to `path`, over a file that is there.
    ///
    /// A link at `path` is refused and stays as it is, because a repository can commit one and the
    /// write would replace what it leads to. A link put there between the look and the write is not
    /// noticed.
    ///
    /// # Errors
    ///
    /// - `UpstrokeError::Parse` when the plan cannot be made into JSON.
    /// - `UpstrokeError::Refused` when `path` is a link.
    /// - `UpstrokeError::Filesystem` when the look at `path` fails for any reason but a missing
    ///   file.
    /// - `UpstrokeError::Io` when the write fails.
    pub fn write_normalized_json(&self, path: &Path) -> Result<(), UpstrokeError> {
        let json = serde_json::to_string_pretty(&self.plan).map_err(|e| UpstrokeError::Parse {
            message: format!("serializing normalized plan: {e}"),
        })?;
        match fs::symlink_metadata(path) {
            Ok(found) if found.is_symlink() => {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "`{}` is a link, and upstroke never writes the normalized plan through a \
                         link, because that would replace what it leads to. Remove the link, then \
                         run the command again. Nothing was written.",
                        path.display()
                    ),
                });
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(UpstrokeError::Filesystem {
                    operation: "look at",
                    path: path.to_path_buf(),
                    source,
                });
            }
        }
        fs::write(path, json + "\n").map_err(|source| UpstrokeError::Io {
            path: path.to_path_buf(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::checks::check_pin_adapters;
    use super::*;
    use crate::route;
    use crate::rundir::scratch_tree::{ScratchTree, acquire};
    use std::env;
    use std::io;
    use std::ops::{Deref, DerefMut};

    #[derive(Debug)]
    struct ForeignRoot(PathBuf);

    impl ForeignRoot {
        fn acquire(root: &Path) -> io::Result<Self> {
            fs::create_dir(root)?;
            Ok(Self(root.to_path_buf()))
        }
    }

    impl Drop for ForeignRoot {
        fn drop(&mut self) {
            let reclaimed = fs::remove_dir_all(&self.0);
            assert!(
                reclaimed.is_ok() || std::thread::panicking(),
                "the stand-in root {} was not reclaimed: {reclaimed:?}",
                self.0.display()
            );
        }
    }

    struct Fixture {
        opts: ValidateOptions,
        _scratch: ScratchTree,
    }

    impl Deref for Fixture {
        type Target = ValidateOptions;

        fn deref(&self) -> &ValidateOptions {
            &self.opts
        }
    }

    impl DerefMut for Fixture {
        fn deref_mut(&mut self) -> &mut ValidateOptions {
            &mut self.opts
        }
    }

    fn opts(plan: &str) -> Fixture {
        let scratch = scratch_root("hermetic");
        let config_root = scratch.path().join("config");
        fs::create_dir(&config_root).expect("the hermetic config root");
        let pools = scratch.path().join("pools.toml");
        fs::write(&pools, "# no pools\n").expect("empty pools file");
        Fixture {
            opts: ValidateOptions {
                plan_path: PathBuf::from(plan),
                config_path: None,
                config_root,
                engine_limits: config::EngineLimits::Topology,
                pools_path: Some(pools),
            },
            _scratch: scratch,
        }
    }

    fn scratch_root(tag: &str) -> ScratchTree {
        acquire(&env::temp_dir(), &format!("validate-{tag}")).unwrap_or_else(|refusal| {
            panic!(
                "acquire the scratch root {}: {refusal:?}",
                refusal.root().display()
            )
        })
    }

    fn opts_in(root: &Path, plan: &str) -> Fixture {
        let mut fixture = opts(plan);
        fixture.config_root = root.to_path_buf();
        fixture
    }

    #[test]
    fn a_stand_in_root_is_acquired_exclusively_and_a_refusal_deletes_nothing() {
        let parent = scratch_root("standin");

        let occupied = parent.path().join("another-holders-root");
        fs::create_dir(&occupied).expect("the other holder's root");
        let held = occupied.join("another-holders-file");
        fs::write(&held, "not this fixture's work").expect("the other holder's file");

        let refusal = ForeignRoot::acquire(&occupied)
            .expect_err("an occupied name must be refused rather than adopted");
        assert_eq!(
            refusal.kind(),
            io::ErrorKind::AlreadyExists,
            "acquiring the occupied {}: {refusal:?}",
            occupied.display()
        );
        assert!(
            held.is_file(),
            "the refused acquisition deleted {}",
            held.display()
        );

        #[cfg(unix)]
        {
            let target = parent.path().join("another-holders-target");
            fs::create_dir(&target).expect("the other holder's target directory");
            let through_the_link = target.join("foreign-sentinel");
            fs::write(&through_the_link, "the target's own work").expect("the target's file");
            let link = parent.path().join("another-holders-link");
            std::os::unix::fs::symlink(&target, &link).expect("the other holder's symlink");

            let refusal = ForeignRoot::acquire(&link)
                .expect_err("a symlink occupant must be refused rather than followed");
            assert_eq!(
                refusal.kind(),
                io::ErrorKind::AlreadyExists,
                "acquiring the symlinked {}: {refusal:?}",
                link.display()
            );
            assert_eq!(
                fs::read_to_string(&through_the_link).expect("the target's file"),
                "the target's own work",
                "the refused acquisition wrote through {}",
                link.display()
            );
            assert!(
                link.is_symlink(),
                "{} stopped being a symlink",
                link.display()
            );

            let never_created = parent.path().join("a-target-that-does-not-exist");
            let dangling = parent.path().join("another-holders-dangling-link");
            std::os::unix::fs::symlink(&never_created, &dangling)
                .expect("the other holder's dangling symlink");

            let refusal =
                ForeignRoot::acquire(&dangling).expect_err("a dangling symlink is an occupant too");
            assert_eq!(
                refusal.kind(),
                io::ErrorKind::AlreadyExists,
                "acquiring the dangling {}: {refusal:?}",
                dangling.display()
            );
            assert!(
                !never_created.exists(),
                "the refused acquisition resolved {} and created {}",
                dangling.display(),
                never_created.display()
            );
            assert!(
                dangling.is_symlink(),
                "{} stopped being a symlink",
                dangling.display()
            );
        }

        let absent_parent = parent.path().join("no-such-parent");
        let under_absent_parent = absent_parent.join("root");
        let refusal = ForeignRoot::acquire(&under_absent_parent)
            .expect_err("a missing parent must be refused rather than created");
        assert_eq!(
            refusal.kind(),
            io::ErrorKind::NotFound,
            "acquiring {} under a missing parent: {refusal:?}",
            under_absent_parent.display()
        );
        assert!(
            !absent_parent.exists(),
            "the refused acquisition created {}",
            absent_parent.display()
        );
    }

    #[test]
    fn a_scratch_root_is_distinct_per_call_and_leaves_a_strangers_directory_alone() {
        let tag = format!("foreignsentinel-{}", crate::ulid::ulid());

        let stranger_root =
            env::temp_dir().join(format!("upstroke-validate-{tag}-{}", std::process::id()));
        let stranger = ForeignRoot::acquire(&stranger_root).unwrap_or_else(|source| {
            panic!("stand a stranger at {}: {source}", stranger_root.display())
        });
        let sentinel = stranger.0.join("foreign-sentinel");
        fs::write(&sentinel, "another process's work").expect("the stranger's file");

        let scratch = scratch_root(&tag);
        let second = scratch_root(&tag);

        assert!(
            sentinel.is_file(),
            "the scratch helper deleted {}, a path it does not own",
            sentinel.display()
        );
        assert_ne!(
            scratch.path(),
            second.path(),
            "two calls with one tag in one process shared a scratch root"
        );

        let reclaimed = scratch.path().to_path_buf();
        drop(scratch);
        assert!(
            !reclaimed.exists(),
            "{} outlived its guard",
            reclaimed.display()
        );
    }

    #[test]
    fn every_fixture_owns_its_hermetic_root_and_pools_file() {
        let first = opts("fixtures/sample-plan.md");
        let second = opts("fixtures/sample-plan.md");

        assert_ne!(
            first.config_root, second.config_root,
            "two fixtures shared one hermetic config root"
        );
        assert_ne!(
            first.pools_path, second.pools_path,
            "two fixtures shared one pools file"
        );

        let root = first.config_root.clone();
        let pools = first.pools_path.clone().expect("the fixture pools file");
        assert!(root.is_dir(), "{} was not created", root.display());
        assert!(pools.is_file(), "{} was not written", pools.display());

        drop(first);
        assert!(!root.exists(), "{} outlived its fixture", root.display());
        assert!(!pools.exists(), "{} outlived its fixture", pools.display());
    }

    #[test]
    fn annotation_pass2_literal_quote_marker_does_not_create_a_duplicate_id() {
        use crate::plan::PlanAdapter;

        let parsed = plan::markdown::MarkdownPlanAdapter
            .parse_with_warnings(
                "## First\n<!-- upstroke: id=a -->\n\n## Second\n<!-- upstroke: >id=a -->\n",
            )
            .expect("an unknown annotation key must still parse");
        let mut warnings = parsed.warnings;
        let result = graph::check_graph(&parsed.plan, &mut warnings);
        assert!(result.is_ok(), "graph: {result:?}; warnings: {warnings:?}");
        assert_eq!(parsed.plan.tasks[1].id.as_str(), "second");
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("unknown annotation attribute `>id`")),
            "warnings: {warnings:?}"
        );
    }

    #[test]
    fn annotation_pass2_lone_cr_quote_keeps_the_frontier_routing_floor() {
        use crate::plan::PlanAdapter;

        let parsed = plan::markdown::MarkdownPlanAdapter
            .parse_with_warnings(
                "## Fix bug\r> Context <!-- upstroke: id=a\r>min=frontier --> more.\r",
            )
            .expect("a plan with lone CR line endings must parse");
        let options = opts("fixtures/bare-plan.md");
        let config = config::load(
            None,
            &options.config_root,
            options.pools_path.as_deref(),
            &mut Vec::new(),
        )
        .expect("the isolated default config must load");
        let chain = route::resolve(&parsed.plan.tasks[0], &config);
        assert_eq!(
            chain.rungs.first().map(|rung| rung.tier),
            Some(crate::ir::Tier::Frontier),
            "warnings: {:?}",
            parsed.warnings
        );
        assert_eq!(
            parsed.plan.tasks[0].min_tier,
            Some(crate::ir::Tier::Frontier)
        );
        assert!(
            parsed.warnings.is_empty(),
            "warnings: {:?}",
            parsed.warnings
        );
    }

    #[test]
    fn analyze_accepts_lf_crlf_and_lone_cr_plans_through_the_production_detect_path() {
        let root = scratch_root("lonecr");
        let mut rendered: Vec<(&str, String)> = Vec::new();
        for (endings, newline) in [("lf", "\n"), ("crlf", "\r\n"), ("cr", "\r")] {
            let path = root.path().join(format!("plan-{endings}.md"));
            let raw = [
                "Preamble",
                "## Fix bug",
                "<!-- upstroke: id=a min=frontier -->",
                "Body line.",
                "",
            ]
            .join(newline);
            fs::write(&path, &raw).expect("the plan fixture");
            let analysis = analyze(&opts_in(root.path(), path.to_str().expect("utf-8 path")))
                .unwrap_or_else(|error| panic!("{endings} {raw:?}: {error}"));
            assert!(
                analysis.warnings.is_empty(),
                "{endings}: {:?}",
                analysis.warnings
            );
            assert_eq!(analysis.plan.tasks.len(), 1, "{endings}");
            assert_eq!(analysis.plan.tasks[0].id.as_str(), "a", "{endings}");
            assert_eq!(analysis.plan.tasks[0].body, "Body line.", "{endings}");
            assert_eq!(
                analysis.plan.tasks[0].min_tier,
                Some(crate::ir::Tier::Frontier),
                "{endings}"
            );
            rendered.push((endings, format!("{:?}", analysis.plan.tasks)));
        }
        let (first_endings, first) = &rendered[0];
        for (endings, tasks) in &rendered[1..] {
            assert_eq!(
                tasks, first,
                "{endings} must analyze as {first_endings} does"
            );
        }
    }

    #[test]
    fn annotation_pass2_graph_refusal_preserves_the_unknown_attribute_warning() {
        let error = analyze(&opts("fixtures/annotation-invalid-plan.md"))
            .expect_err("the duplicate task IDs must refuse validation");
        let rendered = error.to_string();
        assert!(rendered.contains("duplicate task id `a`"), "{rendered}");
        assert!(
            rendered.contains("unknown annotation attribute `wibble`"),
            "the refusal must retain the gathered warning: {rendered}"
        );
    }

    #[test]
    fn annotation_warnings_survive_config_refusal_without_changing_a_clean_error_variant() {
        for (plan, warned) in [
            ("fixtures/annotation-invalid-plan.md", true),
            ("fixtures/bare-plan.md", false),
        ] {
            let mut options = opts(plan);
            options.config_path = Some(PathBuf::from("fixtures/annotation-invalid-plan.md"));
            let error = analyze(&options).expect_err("Markdown is not a TOML config");
            if warned {
                let UpstrokeError::WithWarnings(bundle) = &error else {
                    panic!("the parser warning must accompany the config refusal");
                };
                assert!(matches!(
                    bundle.error.as_ref(),
                    UpstrokeError::Config { .. }
                ));
                assert_eq!(
                    error
                        .to_string()
                        .matches("unknown annotation attribute `wibble`")
                        .count(),
                    1
                );
            } else {
                assert!(matches!(error, UpstrokeError::Config { .. }));
            }
        }
    }

    #[test]
    fn annotation_warnings_reach_successful_previews_and_review_planning_refusals_once() {
        let mut options = opts("fixtures/annotation-warning-plan.md");
        let rendered = run(&options)
            .expect("an unknown attribute does not refuse a valid plan")
            .render();
        assert_eq!(
            rendered
                .matches("unknown annotation attribute `wibble`")
                .count(),
            1
        );
        options.config_path = Some(PathBuf::from("fixtures/annotation-review-conflict.toml"));
        let error =
            run(&options).expect_err("disabled review conflicts with a demanded second opinion");
        let UpstrokeError::WithWarnings(bundle) = &error else {
            panic!("the annotation warning must accompany the review-planning refusal");
        };
        assert!(matches!(
            bundle.error.as_ref(),
            UpstrokeError::Refused { .. }
        ));
        let rendered = error.to_string();
        assert!(rendered.contains("turns review off"), "{rendered}");
        assert_eq!(
            rendered
                .matches("unknown annotation attribute `wibble`")
                .count(),
            1
        );
    }

    #[test]
    fn the_captured_set_names_every_file_an_analysis_reads() {
        let root = scratch_root("capturedset");
        let plan = root.path().join("plan.md");
        fs::write(&plan, "## One\n<!-- upstroke: id=t1 depends= -->\n").expect("plan");
        let mut options = opts_in(root.path(), plan.to_str().expect("utf-8 path"));
        options.config_path = Some(root.path().join("upstroke.toml"));

        let captured = CapturedInputs::capture(&options);
        let pools = options.pools_path.clone().expect("the fixture pools file");
        let machine_settings = pools
            .parent()
            .expect("the fixture pools file has a directory")
            .join(config::MACHINE_SETTINGS);
        let mut expected = vec![plan, root.path().join("upstroke.toml")];
        expected.push(machine_settings);
        expected.push(pools);
        expected.extend(
            GATE_DERIVATION_INPUTS
                .iter()
                .map(|name| root.path().join(name)),
        );
        assert_eq!(captured.paths(), expected);
    }

    #[test]
    fn an_analysis_is_parsed_out_of_the_captured_plan_not_a_second_read_of_it() {
        let root = scratch_root("capturedplan");
        let plan = root.path().join("plan.md");
        fs::write(&plan, "## One\n<!-- upstroke: id=t1 depends= -->\n").expect("captured plan");
        let options = opts_in(root.path(), plan.to_str().expect("utf-8 path"));
        let captured = CapturedInputs::capture(&options);

        fs::write(
            &plan,
            "## One\n<!-- upstroke: id=t1 depends= -->\n\
             ## Two\n<!-- upstroke: id=t2 depends=t1 -->\n",
        )
        .expect("the transient plan");
        let analysis = analyze_captured(&captured, &options).expect("the captured plan analyses");
        assert_eq!(
            analysis
                .plan
                .tasks
                .iter()
                .map(|t| t.id.as_str().to_owned())
                .collect::<Vec<_>>(),
            vec!["t1"],
            "the transient plan was parsed in place of the captured one"
        );

        fs::write(&plan, "## One\n<!-- upstroke: id=t1 depends= -->\n").expect("restored");
        assert_eq!(
            CapturedInputs::capture(&options),
            captured,
            "and the excursion leaves no trace for a confirmation to find"
        );
    }

    #[test]
    fn a_gate_derivation_input_is_part_of_the_captured_set() {
        let root = scratch_root("capturedgates");
        let plan = root.path().join("plan.md");
        fs::write(&plan, "## One\n<!-- upstroke: id=t1 depends= -->\n").expect("plan");
        let options = opts_in(root.path(), plan.to_str().expect("utf-8 path"));

        let bare = CapturedInputs::capture(&options);
        let analysis = analyze_captured(&bare, &options).expect("analysis");
        assert!(
            analysis.gates.is_empty(),
            "a repo of no recognised shape derives no gates: {:?}",
            analysis.gates
        );

        fs::write(root.path().join("Cargo.toml"), "[package]\nname = \"x\"\n")
            .expect("a rust repo now");
        let shaped = CapturedInputs::capture(&options);
        assert_ne!(shaped, bare, "the capture must see the worktree change");
        let analysis = analyze_captured(&shaped, &options).expect("analysis");
        assert_eq!(
            analysis
                .gates
                .iter()
                .map(|g| g.name.clone())
                .collect::<Vec<_>>(),
            vec!["check".to_owned(), "test".to_owned()],
            "and the change is one the derivation acts on"
        );
    }

    #[test]
    fn a_pin_without_an_adapter_fails_validate_not_just_run() {
        let pins = vec![config::Pin {
            tier: crate::ir::Tier::Frontier,
            agent: "aider".to_owned(),
            model: "qwen-3-coder".to_owned(),
            effort: None,
        }];
        let err = check_pin_adapters(&pins, builtin_adapter, Path::new("upstroke.toml"))
            .expect_err("preview must not promise a binding run would refuse");
        let message = err.to_string();
        assert!(message.contains("no adapter"), "got: {message}");
        assert!(
            message.contains("claude-code") && message.contains("copilot"),
            "lists what is available: {message}"
        );

        let pins = vec![config::Pin {
            tier: crate::ir::Tier::Frontier,
            agent: "copilot".to_owned(),
            model: "gpt-5.3-codex".to_owned(),
            effort: None,
        }];
        assert!(
            check_pin_adapters(&pins, builtin_adapter, Path::new("upstroke.toml")).is_ok(),
            "copilot gained an adapter in step 9"
        );
    }

    #[test]
    fn the_preview_shows_who_reviews_without_promising_a_binary_it_cannot_probe() {
        let root = scratch_root("review");
        let plan = root.path().join("plan.md");
        fs::write(
            &plan,
            "## Rotate the signing key\n\
             <!-- upstroke: id=rotate kind=implement depends= paths=src/auth/** -->\n\n\
             ## Note it down\n<!-- upstroke: id=note kind=docs depends=rotate -->\n",
        )
        .expect("plan");
        let cfg = root.path().join("upstroke.toml");
        fs::write(
            &cfg,
            "[[routing.overrides]]\npaths = [\"src/auth/**\"]\nsecond_opinion = \
             \"different-vendor\"\n",
        )
        .expect("config");
        let mut o = opts("unused");
        o.plan_path = plan;
        o.config_path = Some(cfg);
        let rendered = run(&o).expect("validate").render();

        assert!(
            rendered.contains("review: claude-code/claude-opus-5"),
            "{rendered}"
        );
        assert!(rendered.contains("if installed"), "{rendered}");
        assert!(
            rendered.contains("would be reviewed by codex/gpt-6-astra instead, if installed"),
            "{rendered}"
        );
        assert!(
            rendered.contains("1 task(s) also require a second opinion"),
            "{rendered}"
        );
        let rotate = rendered
            .lines()
            .find(|l| l.starts_with("rotate"))
            .expect("row");
        assert!(
            rotate.contains("[second opinion: codex/gpt-6-astra]"),
            "{rotate}"
        );
        let note = rendered
            .lines()
            .find(|l| l.starts_with("note"))
            .expect("row");
        assert!(!note.contains("second opinion"), "{note}");
    }

    fn opus_5_5_preview(tag: &str, review: &str) -> String {
        opus_5_5_preview_with(tag, review, "", "")
    }

    fn opus_5_5_preview_with(tag: &str, review: &str, annotation: &str, tail: &str) -> String {
        let root = scratch_root(tag);
        let plan = root.path().join("plan.md");
        fs::write(
            &plan,
            format!(
                "## Encode the cursor\n<!-- upstroke: id=encode kind=implement depends={annotation} \
                 -->\n"
            ),
        )
        .expect("plan");
        let cfg = root.path().join("upstroke.toml");
        fs::write(
            &cfg,
            format!(
                "[routing]\nimplement = {{ chain = [\"frontier\"] }}\n{review}\n\n\
                 [routing.effort]\nimplementation = \"max\"\nreview = \"max\"\n\n\
                 [[pins]]\ntier = \"frontier\"\nagent = \"claude-code\"\n\
                 model = \"claude-opus-5-5\"\n{tail}"
            ),
        )
        .expect("config");
        let mut o = opts("unused");
        o.plan_path = plan;
        o.config_path = Some(cfg);
        run(&o).expect("validate").render()
    }

    fn review_line(rendered: &str) -> &str {
        rendered
            .lines()
            .find(|l| l.starts_with("review:"))
            .expect("review line")
    }

    #[test]
    fn the_preview_binds_an_explicit_opus_5_5_worker_to_an_astra_6_reviewer_at_max() {
        let rendered = opus_5_5_preview("opus55-astra6", "review = { tier = \"frontier\" }");

        let encode = rendered
            .lines()
            .find(|l| l.starts_with("encode"))
            .expect("row");
        assert!(
            encode.contains("frontier(default)=claude-code/claude-opus-5-5(pin)"),
            "{encode}"
        );
        assert!(!encode.contains("second opinion"), "{encode}");
        assert_eq!(
            review_line(&rendered),
            "review: claude-code/claude-opus-5-5 (5400s independent timeout per pass) (tasks its \
             own model implements, through any CLI, would be reviewed by codex/gpt-6-astra \
             instead, if installed)"
        );
        let effort = rendered
            .lines()
            .find(|l| l.starts_with("effort:"))
            .expect("effort line");
        assert_eq!(effort, "effort: implementation=max, review=max");
        assert!(!rendered.contains("also the reviewer"), "{rendered}");
    }

    #[test]
    fn the_preview_says_cross_family_false_turned_the_alternative_off() {
        let rendered = opus_5_5_preview(
            "opus55-xfamily-off",
            "review = { tier = \"frontier\", cross_family = false }",
        );

        assert_eq!(
            review_line(&rendered),
            "review: claude-code/claude-opus-5-5 (5400s independent timeout per pass) (the \
             alternative reviewer for tasks its own model implemented is turned off by [routing] \
             review = { cross_family = false }, so it reviews those tasks itself)"
        );
        assert!(!rendered.contains("cross-family review"), "{rendered}");
        assert!(
            !rendered.contains("no cross-family reviewer exists"),
            "{rendered}"
        );
        assert!(!rendered.contains("gpt-6-astra"), "{rendered}");
    }

    #[test]
    fn the_preview_says_cross_family_false_leaves_a_demanded_second_opinion_running() {
        let rendered = opus_5_5_preview_with(
            "opus55-xfamily-off-second-opinion",
            "review = { tier = \"frontier\", cross_family = false }",
            " paths=src/cursor/**",
            "\n[[routing.overrides]]\npaths = [\"src/cursor/**\"]\nsecond_opinion = \
             \"different-vendor\"\n",
        );

        let encode = rendered
            .lines()
            .find(|l| l.starts_with("encode"))
            .expect("row");
        assert!(
            encode.contains("[second opinion: codex/gpt-6-astra]"),
            "{encode}"
        );
        let review = review_line(&rendered);
        assert_eq!(
            review,
            "review: claude-code/claude-opus-5-5 (5400s independent timeout per pass) (the \
             cross-family alternative is turned off by [routing] review = { cross_family = false \
             }; the explicit second opinions [[routing.overrides]] ask for are not — they still \
             run on codex/gpt-6-astra and still need it installed); 1 task(s) also require a \
             second opinion, which pre-flight refuses to start without"
        );
        assert!(
            !review.contains("cross-family review is turned off"),
            "{review}"
        );
        assert!(!review.contains("instead, if installed"), "{review}");
    }

    #[test]
    fn the_preview_of_the_opus_5_5_profile_is_unchanged_with_the_switch_unset() {
        let unset = opus_5_5_preview("opus55-xfamily-unset", "review = { tier = \"frontier\" }");
        let on = opus_5_5_preview(
            "opus55-xfamily-on",
            "review = { tier = \"frontier\", cross_family = true }",
        );

        assert_eq!(on, unset, "cross_family = true must preview as unset does");
        assert_eq!(
            review_line(&unset),
            "review: claude-code/claude-opus-5-5 (5400s independent timeout per pass) (tasks its \
             own model implements, through any CLI, would be reviewed by codex/gpt-6-astra \
             instead, if installed)"
        );
        assert!(!unset.contains("turned off"), "{unset}");
        assert!(!unset.contains("cross_family"), "{unset}");
    }

    #[test]
    fn the_preview_states_any_cli_alternative_for_cross_cli_same_model_workers() {
        let options = opts_with(
            WIDGET_PLAN,
            "[routing]\nimplement = { chain = [\"mid\"] }\n\n\
             [[pins]]\ntier = \"mid\"\nagent = \"copilot\"\nmodel = \"claude-opus-5\"\n",
        );

        let analysis = analyze(&options).expect("analyze");
        let [chain] = analysis.chains.as_slice() else {
            panic!("expected one resolved chain: {:?}", analysis.chains);
        };
        let [rung] = chain.rungs.as_slice() else {
            panic!("expected one rung: {:?}", chain.rungs);
        };
        let worker = &rung.binding;
        assert_eq!(worker.agent, "copilot");
        assert_eq!(worker.model, "claude-opus-5");

        let mut plan_warnings = Vec::new();
        let reviews = review::plan_for(
            &analysis.plan,
            &analysis.chains,
            &analysis.config,
            builtin_adapter,
            &mut plan_warnings,
        )
        .expect("plan reviews");
        assert!(plan_warnings.is_empty(), "warnings: {plan_warnings:?}");

        let passes = review::passes_for(
            review::ReviewBindings::of_plan(&reviews, 0),
            &review::PassBinding::new(&worker.agent, &worker.model),
        );
        let [pass] = passes.as_slice() else {
            panic!("expected one review pass: {passes:?}");
        };
        assert_eq!(pass.lens, review::Lens::Acceptance);
        assert_eq!(
            pass.binding,
            review::PassBinding::new("codex", "gpt-6-astra")
        );

        let report = run(&options).expect("validate");
        assert!(
            report.warnings.is_empty(),
            "warnings: {:?}",
            report.warnings
        );
        let rendered = report.render();
        let widget = rendered
            .lines()
            .find(|line| line.starts_with("widget"))
            .expect("widget row");
        assert!(widget.contains("copilot/claude-opus-5(pin)"), "{widget}");
        assert_eq!(
            review_line(&rendered),
            "review: claude-code/claude-opus-5 (5400s independent timeout per pass) (tasks its own \
             model implements, through any CLI, would be reviewed by codex/gpt-6-astra instead, \
             if installed)"
        );
    }

    #[test]
    fn the_review_echo_keeps_no_alternative_in_this_build_apart_from_the_switch() {
        let plan = review::ReviewPlan {
            enabled: Some(true),
            primary: Some(review::PassBinding::new("claude-code", "claude-opus-5-5")),
            ..review::ReviewPlan::default()
        };

        let absent = render::review_echo(&plan, true);
        assert!(
            absent.ends_with(" (no cross-family reviewer exists in this build)"),
            "{absent}"
        );
        assert!(!absent.contains("turned off"), "{absent}");

        let turned_off = " (the alternative reviewer for tasks its own model implemented is \
                          turned off by [routing] review = { cross_family = false }, so it \
                          reviews those tasks itself)";
        let off = render::review_echo(&plan, false);
        assert!(off.ends_with(turned_off), "{off}");
        assert!(!off.contains("cross-family review"), "{off}");
        assert!(!off.contains("no cross-family reviewer exists"), "{off}");
    }

    #[test]
    fn the_review_echo_names_each_demanded_second_opinion_once_with_the_switch_off() {
        let astra = review::PassBinding::new("codex", "gpt-6-astra");
        let plan = review::ReviewPlan {
            enabled: Some(true),
            pass_timeout_secs: Some(5400),
            primary: Some(review::PassBinding::new("claude-code", "claude-opus-5-5")),
            second_opinion: vec![
                Some(astra.clone()),
                None,
                Some(astra),
                Some(review::PassBinding::new("copilot", "gpt-5.3-codex")),
            ],
            ..review::ReviewPlan::default()
        };

        let off = render::review_echo(&plan, false);
        assert!(
            off.contains(
                "they still run on codex/gpt-6-astra, copilot/gpt-5.3-codex and still need them \
                 installed); 3 task(s) also require a second opinion"
            ),
            "{off}"
        );
        assert!(!off.contains("cross-family review is turned off"), "{off}");
    }

    #[test]
    fn the_preview_echoes_resolved_role_tier_pin_and_disabled_review_effort() {
        let root = scratch_root("effort");
        let cases = [
            (
                "defaults",
                "",
                "effort: implementation=by tier (small=low, mid=medium, frontier=high), review=high",
            ),
            (
                "pin-fallback",
                "[routing]\nreview = { tier = \"small\" }\n\n\
                 [[pins]]\ntier = \"small\"\nagent = \"claude-code\"\n\
                 model = \"claude-haiku-4-5\"\neffort = \"max\"\n",
                "effort: implementation=by tier (small=max, mid=medium, frontier=high), review=max",
            ),
            (
                "other-role-values",
                "[routing.effort]\nimplementation = \"low\"\nreview = \"xhigh\"\n",
                "effort: implementation=low, review=xhigh",
            ),
            (
                "configured-role-values",
                "[routing.effort]\nimplementation = \"xhigh\"\nreview = \"max\"\n",
                "effort: implementation=xhigh, review=max",
            ),
            (
                "review-disabled",
                "[routing]\nreview = { enabled = false }\n",
                "effort: implementation=by tier (small=low, mid=medium, frontier=high), review=disabled",
            ),
        ];

        for (name, config, expected) in cases {
            let cfg = root.path().join(format!("{name}.toml"));
            fs::write(&cfg, config).expect("config");
            let mut o = opts("fixtures/sample-plan.md");
            o.config_path = Some(cfg);
            let rendered = run(&o).expect("validate").render();
            let actual = rendered
                .lines()
                .find(|line| line.starts_with("effort:"))
                .expect("effort line");
            assert_eq!(actual, expected, "case {name}:\n{rendered}");
        }
    }

    const WIDGET_PLAN: &str =
        "## Implement a widget\n<!-- upstroke: id=widget kind=implement depends= -->\n";

    fn opts_with(plan: &str, config: &str) -> Fixture {
        let mut fixture = opts("unused");
        let plan_path = fixture.config_root.join("plan.md");
        fs::write(&plan_path, plan).expect("plan");
        fs::write(fixture.config_root.join("upstroke.toml"), config).expect("config");
        fixture.plan_path = plan_path;
        fixture
    }

    fn antigravity_config(routing: &str, carbon: &str, neon: &str) -> String {
        format!(
            "{routing}\n\
             [[pins]]\ntier = \"mid\"\nagent = \"antigravity\"\nmodel = \"gemini-4-carbon\"\n\
             {carbon}\n\
             [[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\nmodel = \"gemini-4-neon\"\n\
             {neon}\n"
        )
    }

    fn refused<T: std::fmt::Debug>(outcome: Result<T, UpstrokeError>) -> String {
        match outcome {
            Err(UpstrokeError::Refused { message }) => message,
            other => panic!("not refused: {other:?}"),
        }
    }

    fn assert_names(message: &str, parts: &[&str]) {
        for part in parts {
            assert!(message.contains(part), "must name {part}: {message}");
        }
    }

    #[test]
    fn an_unsupported_antigravity_review_effort_is_refused_before_its_workers_can_run() {
        let options = opts_with(
            WIDGET_PLAN,
            &antigravity_config(
                "[routing]\nimplement = { chain = [\"mid\"], attempts_per = 1 }\n\
                 review = { tier = \"frontier\", cross_family = false }\n\n\
                 [routing.effort]\nreview = \"max\"\n",
                "",
                "effort = \"xhigh\"",
            ),
        );
        let analysis = analyze(&options).expect("the worker's own effort is supported");
        assert_eq!(analysis.chains[0].rungs[0].binding.model, "gemini-4-carbon");
        assert_names(
            &refused(run(&options)),
            &[
                "`primary` review role",
                "`gemini-4-neon`",
                "effort `max`",
                "`[routing.effort]`",
                "`[[pins]]`",
            ],
        );
    }

    #[test]
    fn an_unsupported_antigravity_worker_effort_is_refused_naming_its_task_and_tier() {
        for (tier, level, names) in [
            (
                "frontier",
                "max",
                [
                    "task `widget` cannot run at tier `frontier`",
                    "`gemini-4-neon`",
                    "effort `max`",
                    "supported levels: low, medium, high, xhigh.",
                ],
            ),
            (
                "mid",
                "xhigh",
                [
                    "task `widget` cannot run at tier `mid`",
                    "`gemini-4-carbon`",
                    "effort `xhigh`",
                    "supported levels: low, medium, high.",
                ],
            ),
        ] {
            let routing = format!(
                "[routing]\nimplement = {{ chain = [\"{tier}\"] }}\n\n\
                 [routing.effort]\nimplementation = \"{level}\"\n"
            );
            let options = opts_with(WIDGET_PLAN, &antigravity_config(&routing, "", ""));
            let captured = CapturedInputs::capture(&options);
            assert_names(&refused(analyze_captured(&captured, &options)), &names);
            assert_names(&refused(run(&options)), &names);
        }
    }

    #[test]
    fn a_later_task_is_refused_at_a_later_rung_and_keeps_the_plans_warnings() {
        let options = opts_with(
            "## Note it down\n<!-- upstroke: id=note kind=docs depends= -->\n\n\
             ## Implement a widget\n\
             <!-- upstroke: id=widget kind=implement depends= wibble=x -->\n",
            &antigravity_config("", "", "effort = \"max\""),
        );
        let error = analyze(&options).expect_err("gemini-4-neon does not support `max`");
        let UpstrokeError::WithWarnings(bundle) = &error else {
            panic!("the plan's warning must accompany the refusal: {error:?}");
        };
        assert!(matches!(
            bundle.error.as_ref(),
            UpstrokeError::Refused { .. }
        ));
        assert_names(
            &bundle.error.to_string(),
            &[
                "task `widget` cannot run at tier `frontier`",
                "effort `max`",
            ],
        );
        assert_names(
            &bundle.warnings.join("\n"),
            &["unknown annotation attribute `wibble`"],
        );
    }

    #[test]
    fn only_a_fresh_run_is_refused_for_an_unsupported_antigravity_worker_effort() {
        let mut options = opts_with(
            WIDGET_PLAN,
            "[routing]\nimplement = { chain = [\"small\"] }\n\n\
             [[pins]]\ntier = \"small\"\nagent = \"antigravity\"\n\
             model = \"gemini-4-hydrogen\"\neffort = \"max\"\n",
        );
        let captured = CapturedInputs::capture(&options);

        for limits in [config::EngineLimits::Fresh, config::EngineLimits::Topology] {
            options.engine_limits = limits;
            assert_names(
                &refused(analyze_captured(&captured, &options)),
                &[
                    "task `widget` cannot run at tier `small`",
                    "`gemini-4-hydrogen`",
                    "effort `max`",
                    "supported levels: low, medium, high, xhigh.",
                ],
            );
        }

        for limits in [
            config::EngineLimits::SequentialResume,
            config::EngineLimits::SequentialResumeWithRecordedGates,
            config::EngineLimits::TopologyResume,
        ] {
            options.engine_limits = limits;
            let analysis = analyze_captured(&captured, &options)
                .unwrap_or_else(|error| panic!("{limits:?} re-checked today's pin: {error}"));
            assert_eq!(
                analysis.chains[0].rungs[0].binding.model, "gemini-4-hydrogen",
                "{limits:?}"
            );
        }
    }

    const ANTIGRAVITY_FRONTIER: &str = "[[pins]]\ntier = \"frontier\"\nagent = \"antigravity\"\n\
                                        model = \"gemini-4-neon\"\n";

    #[test]
    fn a_task_that_writes_an_artifact_is_refused_when_an_antigravity_worker_could_get_it() {
        let declared = "## Note it down\n<!-- upstroke: id=note kind=docs depends= -->\n\n\
                        ## Implement a widget\n\
                        <!-- upstroke: id=widget kind=implement depends= out=widget-notes -->\n";
        let undeclared = "## Implement a widget\n\
                          <!-- upstroke: id=widget kind=implement depends= -->\n\n\
                          ## Design the gadget\n\
                          <!-- upstroke: id=gadget kind=design depends= -->\n";
        for (plan, task, artifact, rung) in [
            (declared, "widget", "`widget-notes`", 1),
            (undeclared, "gadget", "`conventions-brief`", 0),
        ] {
            let mut options = opts_with(
                plan,
                &format!(
                    "[routing]\nimplement = {{ chain = [\"mid\", \"frontier\"] }}\n\n\
                     {ANTIGRAVITY_FRONTIER}"
                ),
            );
            let captured = CapturedInputs::capture(&options);
            assert_names(
                &refused(analyze_captured(&captured, &options)),
                &[
                    &format!("task `{task}` cannot run at tier `frontier`"),
                    artifact,
                    "Pin another agent for that tier (`[[pins]]`)",
                    "remove `out=`",
                ],
            );

            options.engine_limits = config::EngineLimits::TopologyResume;
            let resumed = analyze_captured(&captured, &options)
                .unwrap_or_else(|error| panic!("a resume re-checked today's pin: {error}"));
            let agents: Vec<&str> = resumed
                .chains
                .iter()
                .zip(&resumed.plan.tasks)
                .filter(|(_, entry)| entry.id.as_str() == task)
                .flat_map(|(chain, _)| &chain.rungs)
                .map(|rung| rung.binding.agent.as_str())
                .collect();
            assert_eq!(
                agents.iter().position(|agent| *agent == "antigravity"),
                Some(rung),
                "the premise, which rung of `{task}` has Antigravity: {agents:?}"
            );
        }
    }

    #[test]
    fn a_plan_whose_artifacts_no_antigravity_worker_writes_passes_validation() {
        let read_only = "## Design the gadget\n\
                         <!-- upstroke: id=gadget kind=design depends= out=gadget-notes -->\n\n\
                         ## Note it down\n\
                         <!-- upstroke: id=note kind=docs depends=gadget needs=gadget-notes -->\n";
        let not_a_design = "## Design the gadget\n\
                            <!-- upstroke: id=gadget kind=implement depends= -->\n";
        for (plan, tier) in [(read_only, "mid"), (not_a_design, "frontier")] {
            let config = ANTIGRAVITY_FRONTIER.replace("frontier", tier);
            let analysis = analyze(&opts_with(plan, &config))
                .unwrap_or_else(|error| panic!("{plan}: {error}"));
            assert!(
                analysis
                    .chains
                    .iter()
                    .flat_map(|chain| &chain.rungs)
                    .any(|rung| rung.binding.agent == "antigravity"),
                "the premise, an Antigravity worker can get a task: {plan}"
            );
        }
    }

    #[test]
    fn supported_antigravity_worker_and_review_efforts_pass_validation() {
        for (routing, carbon, neon) in [
            ("", "", ""),
            ("", "effort = \"high\"", "effort = \"xhigh\""),
            (
                "[routing.effort]\nimplementation = \"high\"\nreview = \"xhigh\"\n",
                "",
                "",
            ),
        ] {
            let config = antigravity_config(routing, carbon, neon);
            let report = run(&opts_with(WIDGET_PLAN, &config))
                .unwrap_or_else(|error| panic!("{error}\n{config}"));
            assert_names(
                &report.rows[0].chain,
                &[
                    "mid(default)=antigravity/gemini-4-carbon(pin)",
                    "frontier(default)=antigravity/gemini-4-neon(pin)",
                ],
            );
            assert_names(&report.review, &["review: antigravity/gemini-4-neon"]);
        }
    }

    #[test]
    fn the_capacity_block_estimates_without_probing_and_never_reads_unknown_as_full() {
        let dir = scratch_root("pools");
        let pools = dir.path().join("pools.toml");
        fs::write(
            &pools,
            "[pools.claude-max]\nkind = \"subscription-window\"\nagent = \
             \"claude-code\"\nwindow = \"5h\"\nweekly = true\nsources = [\"signals\", \"self\", \
             \"local-logs\"]\nprofile = \"personal\"\n",
        )
        .expect("pools");
        let mut o = opts("fixtures/sample-plan.md");
        o.pools_path = Some(pools);
        let rendered = run(&o).expect("validates").render();

        assert!(rendered.contains("claude-max"), "rendered:\n{rendered}");
        assert!(!rendered.contains("capacity: not connected"));
        assert!(rendered.contains("window=5h"), "rendered:\n{rendered}");
        assert!(
            rendered.contains("profile=personal"),
            "rendered:\n{rendered}"
        );
        assert!(
            rendered.contains("claude-max: unknown [unknown]"),
            "rendered:\n{rendered}"
        );
        assert!(rendered.contains("not full"), "rendered:\n{rendered}");
        assert!(
            rendered.contains("local-logs") && rendered.contains("parsed but not read"),
            "rendered:\n{rendered}"
        );
        assert!(rendered.contains("never probes"), "rendered:\n{rendered}");
        assert!(rendered.contains("read-only"), "rendered:\n{rendered}");
        assert!(
            rendered.contains("scope: machine — no run on this machine yet"),
            "the preview folds the machine unless the settings say otherwise:\n{rendered}"
        );

        fs::write(
            o.config_root.join("upstroke.toml"),
            "[capacity]\nscope = \"repo\"\n",
        )
        .expect("the repository's settings");
        let rendered = run(&o).expect("validates").render();
        assert!(
            rendered.contains("scope: repo — no run in this repository yet"),
            "a repository that asks for its own runs alone is told that is what it got:\n{rendered}"
        );
        assert!(
            rendered.contains("claude-max: unknown [unknown]") && rendered.contains("not full"),
            "and the narrower scope reads an unmeasured pool no more generously:\n{rendered}"
        );
    }

    fn claude_max_pools_file(dir: &Path) -> PathBuf {
        let pools = dir.join("pools.toml");
        fs::write(
            &pools,
            "[pools.claude-max]\nkind = \"subscription-window\"\nagent = \
             \"claude-code\"\nwindow = \"5h\"\nsources = [\"signals\", \"self\"]\n",
        )
        .expect("pools");
        pools
    }

    #[test]
    fn the_capacity_block_shows_the_pool_a_schema_4_run_signalled_as_exhausted() {
        const RUN: &str = "01VALIDATESCHEMA4000000001";
        const RESET: &str = "2026-11-11T05:30:00Z";
        let dir = scratch_root("schema4signal");
        let mut o = opts("fixtures/sample-plan.md");
        o.pools_path = Some(claude_max_pools_file(dir.path()));
        let _run =
            capacity::tests::schema_4_run_signalling(&o.config_root, RUN, "claude-max", RESET);

        let report = run(&o).expect("validates");
        let rendered = report.render();

        assert!(
            rendered.contains(&format!("claude-max: exhausted [signal] resets {RESET}")),
            "rendered:\n{rendered}"
        );
        assert!(
            rendered.contains(
                "scope: machine — signals and self-metered draw are folded from 1 run across 1 \
                 repository on this machine"
            ),
            "rendered:\n{rendered}"
        );
        assert!(
            !rendered.contains("no run on this machine yet"),
            "rendered:\n{rendered}"
        );
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.contains(RUN) || warning.contains("could not be")),
            "warnings: {:?}",
            report.warnings
        );
    }

    #[test]
    fn the_capacity_block_says_a_run_it_could_not_read_could_not_be_read() {
        const RUN: &str = "01VALIDATEUNREAD0000000001";
        let dir = scratch_root("unreadrun");
        let mut o = opts("fixtures/sample-plan.md");
        o.pools_path = Some(claude_max_pools_file(dir.path()));
        capacity::tests::legacy_run_with_a_line_that_is_not_json(&o.config_root, RUN);

        let report = run(&o).expect("an unreadable run beside the plan does not refuse a preview");
        let rendered = report.render();

        assert!(
            rendered.contains(
                "scope: machine — the 1 run found on this machine could not be read, so no \
                 rate-limit signal and no self-metered draw is shown; a warning names it"
            ),
            "rendered:\n{rendered}"
        );
        assert!(
            !rendered.contains("no run on this machine yet"),
            "rendered:\n{rendered}"
        );
        assert!(
            rendered.contains("claude-max: unknown [unknown]"),
            "rendered:\n{rendered}"
        );
        let naming_the_run: Vec<&String> = report
            .warnings
            .iter()
            .filter(|warning| warning.contains(&format!("run {RUN}")))
            .collect();
        let [warning] = naming_the_run.as_slice() else {
            panic!("one warning names the run: {:?}", report.warnings);
        };
        assert!(
            warning.contains("line 2 is not a valid event")
                && warning.contains("nothing from it is shown"),
            "{warning}"
        );
        assert!(!warning.contains("signals alone"), "{warning}");
    }

    #[test]
    fn the_validate_report_keeps_each_text_on_its_line_and_shows_its_controls() {
        const RUN: &str = "01VALIDATETEXT000000000001";
        const POOL: &str = "hall\nok: 9 tasks, no cycles\u{1b}[5m";
        let dir = scratch_root("text-lines");
        let pools = dir.path().join("pools.toml");
        fs::write(
            &pools,
            "[pools.\"hall\\nok: 9 tasks, no cycles\\u001b[5m\"]\nkind = \"subscription-window\"\n\
             agent = \"gone\\nok: 9 tasks, no cycles\\u001b[6m\"\nsources = [\"signals\"]\n",
        )
        .expect("pools");
        let mut o = opts_with(
            "## Build\n<!-- upstroke: id=build\u{1b}[2J depends= needs=api\u{1b}[3J \
             paths=src/\u{1b}c -->\n\n\
             ## Ship\n<!-- upstroke: id=ship depends=build\u{1b}[2J out=api\u{1b}[3J -->\n",
            "[[gates]]\nname = \"fmt\\nok: 9 tasks, no cycles\\u001b[8m\"\ncmd = \"true\"\n\n\
             [routing.strategy]\nmode = \"other\\nok: 9 tasks, no cycles\\u001b[1A\"\n",
        );
        o.pools_path = Some(pools);
        let _run = capacity::tests::schema_4_run_signalling(
            &o.config_root,
            RUN,
            POOL,
            "5:30am\nok: 9 tasks, no cycles\u{1b}[2J",
        );

        let mut report = run(&o).expect("validates");
        assert_eq!(report.plan.tasks[0].id.to_string(), "build\u{1b}[2J");
        report.review.push('\u{7}');
        report.effort.push('\u{7}');
        let rendered = report.render();
        let capacity: &str = &report.capacity;
        assert!(
            rendered.contains(&format!("\n{capacity}\nok: ")),
            "{capacity:?}\n{rendered}"
        );

        let stray: Vec<char> = rendered
            .chars()
            .filter(|c| c.is_control() && *c != '\n')
            .collect();
        assert_eq!(stray, Vec::<char>::new(), "{rendered:?}");
        let lines: Vec<&str> = rendered.lines().collect();
        let verdicts: Vec<&&str> = lines
            .iter()
            .filter(|line| line.starts_with("ok: "))
            .collect();
        assert_eq!(verdicts, [&"ok: 2 tasks, no cycles"], "{rendered}");

        let shown = r"build\u{1b}[2J";
        let rule = "-".repeat(shown.len());
        assert!(lines[1].starts_with(&format!("{rule}  -")), "{rendered}");
        assert!(
            lines[1].ends_with(&format!("-  {rule}  -----")),
            "{rendered}"
        );
        assert!(lines[2].starts_with(&format!("{shown}  ")), "{rendered}");
        assert!(lines[2].contains(r" [paths: src/\u{1b}c]"), "{rendered}");
        assert!(lines[3].contains(&format!("  {shown}  ")), "{rendered}");
        for start in [
            r"  - task `build\u{1b}[2J` needs artifact `api\u{1b}[3J` produced by `ship` but",
            r"  - unknown routing strategy mode `other ok: 9 tasks, no cycles\u{1b}[1A` in ",
            r"gates: fmt ok: 9 tasks, no cycles\u{1b}[8m [from config]",
            r"strategy: other ok: 9 tasks, no cycles\u{1b}[1A [from config",
            r"  hall ok: 9 tasks, no cycles\u{1b}[5m [subscription-window] agent=gone ok: 9 tasks",
            r"    hall ok: 9 tasks, no cycles\u{1b}[5m: exhausted [signal] resets 5:30am ok: 9 tasks",
            r"    - no adapter for agent `gone ok: 9 tasks, no cycles\u{1b}[6m` in this build",
            r"  exhausted now: hall ok: 9 tasks, no cycles\u{1b}[5m — ",
        ] {
            assert!(
                lines.iter().any(|line| line.starts_with(start)),
                "{start}\n{rendered}"
            );
        }
    }

    #[test]
    fn derived_gates_appear_in_the_preview() {
        let root = scratch_root("gates");
        fs::write(root.path().join("Cargo.toml"), "[package]\nname='x'\n").expect("marker");
        let mut o = opts("fixtures/sample-plan.md");
        o.config_root = root.path().to_path_buf();
        let report = run(&o).expect("validates");
        let rendered = report.render();
        assert!(
            rendered.contains("gates: check, test [derived]"),
            "rendered:\n{rendered}"
        );

        let report = run(&opts("fixtures/sample-plan.md")).expect("validates");
        assert!(report.render().contains("gates: none"));
    }

    #[test]
    fn sample_plan_renders_expected_table() {
        let report = run(&opts("fixtures/sample-plan.md")).expect("sample plan validates");
        let rendered = report.render();

        assert!(rendered.contains("api-design"));
        assert!(
            rendered.contains("frontier(annotation)"),
            "rendered:\n{rendered}"
        );
        assert!(
            rendered.contains("mid(annotation)"),
            "min clip shows as annotation source"
        );
        assert!(rendered.contains("min=mid clipped the chain start"));
        assert!(rendered.contains("paths: src/api/**"));
        assert!(rendered.contains("small(default)=claude-code/claude-haiku-4-5(preview)"));
        assert!(rendered.contains("capacity: not connected"));
        assert!(rendered.contains("ok: 4 tasks, no cycles"));
    }

    #[test]
    fn bare_plan_validates_via_heuristics() {
        let report = run(&opts("fixtures/bare-plan.md")).expect("bare plan validates");
        let rendered = report.render();
        assert!(rendered.contains("ok: 5 tasks, no cycles"));
        assert!(rendered.contains("design-the-search-index-schema"));
    }

    #[test]
    fn cyclic_plan_fails_naming_the_cycle() {
        let err = run(&opts("fixtures/cyclic-plan.md")).expect_err("cycle must fail");
        let message = err.to_string();
        assert!(message.contains("dependency cycle"), "got: {message}");
        assert!(message.contains("a -> c -> b -> a"), "got: {message}");
    }

    #[test]
    fn unknown_depends_fails_clearly() {
        let dir = scratch_root("unknowndep");
        let plan = dir.path().join("unknown-dep.md");
        fs::write(&plan, "## One\n<!-- upstroke: id=one depends=ghost -->\n").expect("write plan");
        let mut o = opts("x");
        o.plan_path = plan;
        let err = run(&o).expect_err("unknown dep must fail");
        let message = err.to_string();
        assert!(message.contains("unknown id `ghost`"), "got: {message}");
    }

    #[test]
    fn duplicate_ids_fail() {
        let dir = scratch_root("dup");
        let plan = dir.path().join("dup.md");
        fs::write(
            &plan,
            "## One\n<!-- upstroke: id=same -->\n\n## Two\n<!-- upstroke: id=same depends= -->\n",
        )
        .expect("write plan");
        let mut o = opts("x");
        o.plan_path = plan;
        let err = run(&o).expect_err("duplicate ids must fail");
        assert!(err.to_string().contains("duplicate task id `same`"));
    }

    #[test]
    fn steps_plan_validates_via_ordered_list_fallback() {
        let report = run(&opts("fixtures/steps-plan.md")).expect("steps plan validates");
        let rendered = report.render();
        assert!(rendered.contains("ok: 4 tasks, no cycles"));
        assert!(rendered.contains("design-the-limiter-interface-and-storage-schema"));
    }

    #[test]
    fn artifact_needed_from_a_non_dependency_warns() {
        let dir = scratch_root("wiring");
        let plan = dir.path().join("wiring.md");
        fs::write(
            &plan,
            "## Design\n<!-- upstroke: id=d out=contract depends= -->\n\n\
             ## Build\n<!-- upstroke: id=b needs=contract depends= -->\n",
        )
        .expect("write plan");
        let mut o = opts("x");
        o.plan_path = plan;
        let report = run(&o).expect("wiring problems warn, not fail");
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("`b` needs artifact `contract` produced by `d`")),
            "warnings: {:?}",
            report.warnings
        );

        let clean = run(&opts("fixtures/sample-plan.md")).expect("sample validates");
        assert!(clean.warnings.is_empty(), "warnings: {:?}", clean.warnings);
    }

    #[test]
    fn unrecognized_plan_format_names_available_adapters() {
        let dir = scratch_root("sniff");
        let plan = dir.path().join("plan.json");
        fs::write(&plan, "{\"tasks\": []}\n").expect("write file");
        let mut o = opts("x");
        o.plan_path = plan;
        let err = run(&o).expect_err("json must not sniff as markdown");
        assert!(err.to_string().contains("no plan adapter recognizes"));
    }

    #[cfg(unix)]
    #[test]
    fn emit_json_refuses_a_link_and_leaves_its_target_alone() {
        let report = run(&opts("fixtures/sample-plan.md")).expect("sample plan validates");
        let dir = scratch_root("emitlink");
        let checkout = dir.path().join("checkout");
        fs::create_dir(&checkout).expect("the checkout");
        let outside = dir.path().join("outside");
        fs::write(&outside, "the user's own text\n").expect("the file outside the checkout");
        let json_path = checkout.join("plan.normalized.json");
        let target = Path::new("../outside");
        std::os::unix::fs::symlink(target, &json_path).expect("the link to the file outside");

        let refusal = report
            .write_normalized_json(&json_path)
            .expect_err("a link at the plan's name must be refused");

        assert!(
            matches!(refusal, UpstrokeError::Refused { .. }),
            "got: {refusal:?}"
        );
        let message = refusal.to_string();
        assert!(
            message.contains(&json_path.display().to_string()),
            "got: {message}"
        );
        assert!(message.contains("is a link"), "got: {message}");
        assert_eq!(
            fs::read(&outside).expect("read the file outside"),
            b"the user's own text\n"
        );
        assert_eq!(
            fs::read_link(&json_path).expect("the name is still a link"),
            target
        );
    }

    #[cfg(unix)]
    #[test]
    fn emit_json_refuses_a_dangling_link_and_creates_nothing() {
        let report = run(&opts("fixtures/sample-plan.md")).expect("sample plan validates");
        let dir = scratch_root("emitdangling");
        let checkout = dir.path().join("checkout");
        fs::create_dir(&checkout).expect("the checkout");
        let missing = dir.path().join("missing");
        let json_path = checkout.join("plan.normalized.json");
        let target = Path::new("../missing");
        std::os::unix::fs::symlink(target, &json_path).expect("the dangling link");

        let refusal = report
            .write_normalized_json(&json_path)
            .expect_err("a dangling link at the plan's name must be refused");

        assert!(
            matches!(refusal, UpstrokeError::Refused { .. }),
            "got: {refusal:?}"
        );
        let absent = fs::symlink_metadata(&missing)
            .expect_err("the refused write made a file where the link leads");
        assert_eq!(absent.kind(), io::ErrorKind::NotFound, "got: {absent:?}");
        assert_eq!(
            fs::read_link(&json_path).expect("the name is still a link"),
            target
        );
    }

    #[cfg(unix)]
    #[test]
    fn emit_json_returns_a_failed_look_at_the_name() {
        let report = run(&opts("fixtures/sample-plan.md")).expect("sample plan validates");
        let dir = scratch_root("emitlook");
        let checkout = dir.path().join("checkout");
        fs::write(&checkout, "not a folder\n").expect("the plain file in the checkout's place");
        let json_path = checkout.join("plan.normalized.json");

        let failure = report
            .write_normalized_json(&json_path)
            .expect_err("a name inside a plain file cannot be looked at");

        assert!(
            matches!(&failure, UpstrokeError::Filesystem { path, .. } if *path == json_path),
            "got: {failure:?}"
        );
        assert_eq!(
            fs::read(&checkout).expect("read the plain file"),
            b"not a folder\n"
        );
    }

    #[test]
    fn emit_json_replaces_an_existing_plan_whole() {
        let report = run(&opts("fixtures/sample-plan.md")).expect("sample plan validates");
        let dir = scratch_root("emitreplace");
        let checkout = dir.path().join("checkout");
        fs::create_dir(&checkout).expect("the checkout");
        let json_path = checkout.join("plan.normalized.json");
        let older = "an older plan\n".repeat(4096);
        fs::write(&json_path, &older).expect("the older plan");

        report
            .write_normalized_json(&json_path)
            .expect("write json over the older plan");

        let text = fs::read_to_string(&json_path).expect("read back");
        assert!(
            text.len() < older.len(),
            "the older text must be the longer one: {} against {}",
            older.len(),
            text.len()
        );
        let plan: Plan = serde_json::from_str(&text).expect("the whole text is the plan");
        assert_eq!(plan.tasks.len(), 4);
    }

    #[test]
    fn emit_json_round_trips_through_the_ir() {
        let report = run(&opts("fixtures/sample-plan.md")).expect("sample plan validates");
        let dir = scratch_root("emit");
        let json_path = dir.path().join("plan.normalized.json");
        report
            .write_normalized_json(&json_path)
            .expect("write json");

        let text = fs::read_to_string(&json_path).expect("read back");
        let plan: Plan = serde_json::from_str(&text).expect("json matches the IR");
        assert_eq!(plan.tasks.len(), 4);
        assert_eq!(plan.source.adapter, "markdown");
        assert_eq!(plan.tasks[2].min_tier, Some(crate::ir::Tier::Mid));
    }
}
