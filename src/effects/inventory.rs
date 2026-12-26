#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeSet;

pub const CLIPPY_TOML: &str = "clippy.toml";

pub const ALLOWLIST_TOML: &str = "effects/allowlist.toml";

pub const WRAPPERS_TOML: &str = "effects/wrappers.toml";

pub const EFFECT_SITES_JSON: &str = "effect_sites.json";

pub const RESIDUE_CLASSES_JSON: &str = "effects/residue-classes.json";

pub const RESIDUE_HISTOGRAM_JSON: &str = "effects/residue-histogram.json";
pub const RESIDUE_SYNTHETIC_JSON: &str = "effects/residue-synthetic.json";
pub const SEQUENTIAL_RESIDUE_HISTOGRAM_JSON: &str = "residue-histogram-sequential.json";

pub const FUNNEL_MODULES_JSON: &str = "effects/funnel-modules.json";

pub const REGENERATE: &str = "UPSTROKE_REGENERATE_EFFECT_ARTIFACTS";

pub const TOPOLOGY_MODULES: &[&str] = &[
    "src/topology/",
    "src/runner/",
    "src/workspace_manager.rs",
    "src/workspace_manager/",
    "src/engine/topology.rs",
    "src/engine/topology/",
];

#[must_use]
pub fn legacy_growth<'a>(frozen: &[&str], current: &[&'a str]) -> Vec<&'a str> {
    let frozen: BTreeSet<&str> = frozen.iter().copied().collect();
    current
        .iter()
        .copied()
        .filter(|path| !frozen.contains(path))
        .collect()
}

#[must_use]
pub fn topology_modules_among<'a>(paths: &[&'a str]) -> Vec<&'a str> {
    paths
        .iter()
        .copied()
        .filter(|path| {
            TOPOLOGY_MODULES
                .iter()
                .any(|banned| path.starts_with(banned) || *path == *banned)
        })
        .collect()
}

pub const CLASSIFIED_MODULES: &[&str] = &[
    "src/workspace_manager.rs",
    "src/workspace_manager/conflicts.rs",
    "src/workspace_manager/containment.rs",
    "src/workspace_manager/env.rs",
    "src/workspace_manager/hooks.rs",
    "src/workspace_manager/inspect.rs",
    "src/workspace_manager/intents.rs",
    "src/workspace_manager/manifest.rs",
    "src/workspace_manager/naming.rs",
    "src/workspace_manager/object.rs",
    "src/workspace_manager/objects.rs",
    "src/workspace_manager/parsers.rs",
    "src/workspace_manager/primitives.rs",
    "src/workspace_manager/refs.rs",
    "src/workspace_manager/refusal.rs",
    "src/workspace_manager/registration.rs",
    "src/workspace_manager/registry.rs",
    "src/workspace_manager/residue.rs",
    "src/workspace_manager/revalidation.rs",
    "src/workspace_manager/root.rs",
    "src/workspace_manager/snapshot_ref.rs",
    "src/workspace_manager/worktree.rs",
    "src/workspace_manager/worktree_ops.rs",
    "src/rundir.rs",
    "src/rundir/answers.rs",
    "src/rundir/classify.rs",
    "src/rundir/cleanup.rs",
    "src/rundir/discovery.rs",
    "src/rundir/hooks.rs",
    "src/rundir/husks.rs",
    "src/rundir/locks.rs",
    "src/rundir/names.rs",
    "src/rundir/ownership.rs",
    "src/rundir/publication.rs",
    "src/rundir/records.rs",
    "src/rundir/report.rs",
    "src/rundir/retention.rs",
    "src/interaction.rs",
    "src/util.rs",
    "src/events/log.rs",
    "src/runner/host.rs",
    "src/runner/host/environment.rs",
    "src/runner/host/naming.rs",
    "src/runner/host/probe.rs",
    "src/runner/invocation.rs",
    "src/runner/container.rs",
    "src/runner/container/client.rs",
    "src/runner/container/codec.rs",
    "src/runner/container/diagnostics.rs",
    "src/runner/container/hooks.rs",
    "src/runner/container/intent_store.rs",
    "src/runner/container/lifecycle.rs",
    "src/runner/container/ops.rs",
    "src/runner/container/view.rs",
    "src/engine/coordinator.rs",
    "src/engine/resume.rs",
    "src/engine/attempt.rs",
    "src/engine/preflight.rs",
    "src/workspace.rs",
    "src/gates.rs",
    "src/review.rs",
    "src/agent/proc.rs",
    "src/agent/proc/ambient.rs",
    "src/agent/proc/drain.rs",
    "src/agent/proc/input.rs",
    "src/agent/proc/pipe_io.rs",
    "src/agent/proc/worker.rs",
    "src/agent/proc/hooks.rs",
    "src/agent/bin.rs",
    "src/agent/claude.rs",
    "src/agent/codex.rs",
    "src/agent/copilot.rs",
    "src/capacity.rs",
    "src/export.rs",
    "src/main.rs",
    "src/answer.rs",
    "src/config.rs",
    "src/connect.rs",
    "src/route.rs",
    "src/status.rs",
    "src/validate.rs",
    "src/events/mod.rs",
    "src/events/log/premove.rs",
    "src/tracker.rs",
    "src/capacity_serve.rs",
    "src/capacity_serve/win_pipe.rs",
];

#[cfg(test)]
pub(super) mod domain {
    use std::path::PathBuf;

    use super::super::module_scan::domain::scan_module_declarations;

    pub(crate) fn production_calls(code: &str, name: &str, form: Call) -> usize {
        let needle = format!("{name}(");
        code.match_indices(&needle)
            .filter(|(at, _)| {
                code[..*at]
                    .chars()
                    .next_back()
                    .is_none_or(|before| !before.is_alphanumeric() && before != '_')
            })
            .filter(|(at, _)| !code[..*at].trim_end().ends_with("fn"))
            .filter(|(at, _)| {
                let dotted = code[..*at].trim_end().ends_with('.');
                match form {
                    Call::Free => !dotted,
                    Call::Method => dotted,
                }
            })
            .count()
    }

    #[derive(Clone, Copy)]
    pub(crate) enum Call {
        Free,
        Method,
    }

    pub(crate) fn whole_file_test_modules(
        source_root: &std::path::Path,
        files: &[PathBuf],
        floor: usize,
    ) -> std::collections::BTreeSet<PathBuf> {
        let declarations = declared_whole_file_test_modules(source_root, files);
        assert!(
            declarations.len() >= floor,
            "only {} test-only `mod …;` declarations were derived and the floor is {floor}; \
             the derivation is finding nothing",
            declarations.len()
        );
        let mut modules = std::collections::BTreeSet::new();
        let mut edges: Vec<(PathBuf, PathBuf)> = Vec::new();
        for declaration in &declarations {
            let resolved = sole_present(&declaration.candidates, &|path| path.is_file())
                .unwrap_or_else(|present| {
                    panic!(
                        "`{}` declares `mod {};` under {} and {present} of {:?} exist. A skip \
                         path naming no file is a skip that has stopped meaning anything",
                        declaration.declared_in.display(),
                        declaration.name,
                        declaration.render_guard(),
                        declaration.candidates
                    )
                })
                .clone();
            assert!(
                modules.insert(resolved.clone()),
                "two declarations resolve to `{}`; one of them is deriving a skip for a file it \
                 does not declare",
                resolved.display()
            );
            edges.push((declaration.declared_in.clone(), resolved));
        }
        assert!(
            declaration_cycle(&edges).is_none(),
            "the module declarations are cyclic, so no file's guard can be trusted: {:?}",
            declaration_cycle(&edges)
        );
        assert!(
            modules
                .iter()
                .any(|path| path.file_stem().is_none_or(|stem| stem != "tests")),
            "every module derived here is called `tests.rs`, which is exactly what the file-name \
             rule this replaces also finds. The derivation has degraded to the rule it exists to \
             be better than: {modules:?}"
        );
        modules
    }

    pub(crate) fn declaration_cycle(edges: &[(PathBuf, PathBuf)]) -> Option<Vec<PathBuf>> {
        use std::collections::{BTreeMap, BTreeSet};

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Colour {
            White,
            Grey,
            Black,
        }

        let mut adjacency: BTreeMap<&PathBuf, Vec<&PathBuf>> = BTreeMap::new();
        let mut nodes: BTreeSet<&PathBuf> = BTreeSet::new();
        for (from, to) in edges {
            adjacency.entry(from).or_default().push(to);
            nodes.insert(from);
            nodes.insert(to);
        }

        let mut colour: BTreeMap<&PathBuf, Colour> =
            nodes.iter().map(|node| (*node, Colour::White)).collect();
        for start in &nodes {
            if colour.get(start) != Some(&Colour::White) {
                continue;
            }
            colour.insert(start, Colour::Grey);
            let mut stack: Vec<(&PathBuf, usize)> = vec![(start, 0)];
            while let Some((node, taken)) = stack.pop() {
                let outgoing: &[&PathBuf] = adjacency
                    .get(node)
                    .map_or(&[][..], |edges| edges.as_slice());
                let Some(next) = outgoing.get(taken).copied() else {
                    colour.insert(node, Colour::Black);
                    continue;
                };
                stack.push((node, taken + 1));
                match colour.get(next) {
                    Some(Colour::Grey) => {
                        let path: Vec<&PathBuf> = stack.iter().map(|(at, _)| *at).collect();
                        let from = path.iter().position(|at| *at == next).unwrap_or(0);
                        let mut cycle: Vec<PathBuf> =
                            path[from..].iter().map(|at| (*at).clone()).collect();
                        cycle.push(next.clone());
                        return Some(cycle);
                    }
                    Some(Colour::Black) => {}
                    _ => {
                        colour.insert(next, Colour::Grey);
                        stack.push((next, 0));
                    }
                }
            }
        }
        None
    }

    pub(crate) fn sole_present<'a>(
        candidates: &'a [PathBuf; 2],
        exists: &dyn Fn(&std::path::Path) -> bool,
    ) -> Result<&'a PathBuf, usize> {
        let present: Vec<&PathBuf> = candidates
            .iter()
            .filter(|candidate| exists(candidate))
            .collect();
        match present.as_slice() {
            [only] => Ok(only),
            other => Err(other.len()),
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum CandidateRefusal {
        OutsideThePackage {
            declared_in: PathBuf,
            package_dir: PathBuf,
        },
    }

    impl std::fmt::Display for CandidateRefusal {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::OutsideThePackage {
                    declared_in,
                    package_dir,
                } => write!(
                    f,
                    "`{}` is not inside `{}`, so the target inventory read for that package \
                     does not say whether it is a crate root",
                    declared_in.display(),
                    package_dir.display()
                ),
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum InventoryRefusal {
        NotRun {
            manifest: PathBuf,
            why: String,
        },
        Failed {
            manifest: PathBuf,
            status: String,
            stderr: String,
        },
        Unreadable {
            manifest: PathBuf,
            why: String,
        },
        NoPackage {
            manifest: PathBuf,
        },
        NoTargets {
            manifest: PathBuf,
        },
    }

    impl std::fmt::Display for InventoryRefusal {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::NotRun { manifest, why } => write!(
                    f,
                    "`cargo metadata` for `{}` could not be started ({why}), so the crate roots \
                     are unknown and this census will not guess them from file names",
                    manifest.display()
                ),
                Self::Failed {
                    manifest,
                    status,
                    stderr,
                } => write!(
                    f,
                    "`cargo metadata` for `{}` exited {status}: {stderr}",
                    manifest.display()
                ),
                Self::Unreadable { manifest, why } => write!(
                    f,
                    "`cargo metadata` for `{}` did not answer with the document this reads \
                     ({why})",
                    manifest.display()
                ),
                Self::NoPackage { manifest } => write!(
                    f,
                    "`cargo metadata` named no package whose manifest is `{}`",
                    manifest.display()
                ),
                Self::NoTargets { manifest } => write!(
                    f,
                    "the package at `{}` declares no target, so it has no crate root",
                    manifest.display()
                ),
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct CrateRoots {
        package_dir: PathBuf,
        roots: std::collections::BTreeSet<PathBuf>,
    }

    impl CrateRoots {
        pub(crate) fn from_metadata_json(
            json: &str,
            manifest: &std::path::Path,
        ) -> Result<Self, InventoryRefusal> {
            let refuse = |why: &str| InventoryRefusal::Unreadable {
                manifest: manifest.to_path_buf(),
                why: why.to_owned(),
            };
            let document: serde_json::Value =
                serde_json::from_str(json).map_err(|error| refuse(&error.to_string()))?;
            let packages = document
                .get("packages")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| refuse("no `packages` array"))?;
            let package = packages
                .iter()
                .find(|package| {
                    package
                        .get("manifest_path")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|path| std::path::Path::new(path) == manifest)
                })
                .ok_or_else(|| InventoryRefusal::NoPackage {
                    manifest: manifest.to_path_buf(),
                })?;
            let targets = package
                .get("targets")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| refuse("the package has no `targets` array"))?;
            let mut roots = std::collections::BTreeSet::new();
            for target in targets {
                let source = target
                    .get("src_path")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| refuse("a target carries no `src_path`"))?;
                roots.insert(PathBuf::from(source));
            }
            if roots.is_empty() {
                return Err(InventoryRefusal::NoTargets {
                    manifest: manifest.to_path_buf(),
                });
            }
            Ok(Self {
                package_dir: manifest
                    .parent()
                    .ok_or_else(|| refuse("the manifest path has no directory"))?
                    .to_path_buf(),
                roots,
            })
        }

        pub(crate) fn package_dir(&self) -> &std::path::Path {
            &self.package_dir
        }

        pub(crate) fn roots(&self) -> impl Iterator<Item = &std::path::Path> {
            self.roots.iter().map(PathBuf::as_path)
        }

        pub(crate) fn is_root(&self, path: &std::path::Path) -> bool {
            self.roots.contains(path)
        }

        pub(crate) fn is_root_relative(&self, relative: &str) -> bool {
            let mut candidate = self.package_dir.clone();
            for part in relative.split('/') {
                candidate.push(part);
            }
            self.is_root(&candidate)
        }
    }

    pub(crate) fn module_directory(
        roots: &CrateRoots,
        declared_in: &std::path::Path,
    ) -> Result<PathBuf, CandidateRefusal> {
        let parent = declared_in
            .parent()
            .expect("a source file has a directory")
            .to_path_buf();
        let stem = declared_in.file_stem().expect("a source file has a name");
        if roots.is_root(declared_in) {
            return Ok(parent);
        }
        if !declared_in.starts_with(roots.package_dir()) {
            return Err(CandidateRefusal::OutsideThePackage {
                declared_in: declared_in.to_path_buf(),
                package_dir: roots.package_dir().to_path_buf(),
            });
        }
        if stem == "mod" {
            return Ok(parent);
        }
        Ok(parent.join(stem))
    }

    pub(crate) fn candidates_for(
        roots: &CrateRoots,
        declared_in: &std::path::Path,
        inline_path: &[String],
        name: &str,
    ) -> Result<[PathBuf; 2], CandidateRefusal> {
        let mut dir = module_directory(roots, declared_in)?;
        for enclosing in inline_path {
            dir.push(enclosing);
        }
        Ok([
            dir.join(format!("{name}.rs")),
            dir.join(name).join("mod.rs"),
        ])
    }

    pub(crate) fn contained_in(base: &std::path::Path, candidate: &std::path::Path) -> bool {
        let Ok(rest) = candidate.strip_prefix(base) else {
            return false;
        };
        rest.components().count() > 0
            && rest
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct TestModuleDeclaration {
        pub(crate) declared_in: PathBuf,
        pub(crate) name: String,
        pub(crate) inline_path: Vec<String>,
        pub(crate) guard: String,
        pub(crate) candidates: [PathBuf; 2],
    }

    impl TestModuleDeclaration {
        fn render_guard(&self) -> String {
            if self.inline_path.is_empty() {
                format!("`cfg({})`", self.guard)
            } else {
                format!(
                    "`cfg({})` through `{}`",
                    self.guard,
                    self.inline_path.join("::")
                )
            }
        }
    }

    pub(crate) fn declared_whole_file_test_modules(
        source_root: &std::path::Path,
        files: &[PathBuf],
    ) -> Vec<TestModuleDeclaration> {
        let roots = crate::effects::tests::crate_roots();
        assert!(
            roots.roots().any(|root| root.starts_with(source_root)),
            "no target of the package at `{}` lives under `{}`, so its inventory does not \
             describe the tree this census was handed: {:?}",
            roots.package_dir().display(),
            source_root.display(),
            roots.roots().collect::<Vec<_>>()
        );
        let mut found = Vec::new();
        for path in files {
            let source = std::fs::read_to_string(path).expect("read source");
            let declarations = scan_module_declarations(&source)
                .unwrap_or_else(|refusal| panic!("{}: {refusal}", path.display()));
            let parent = path.parent().expect("a source file has a directory");
            for declaration in declarations {
                if !declaration.test_only {
                    continue;
                }
                let candidates =
                    candidates_for(roots, path, &declaration.inline_path, &declaration.name)
                        .unwrap_or_else(|refusal| panic!("{refusal}"));
                for candidate in &candidates {
                    assert!(
                        contained_in(parent, candidate),
                        "`{}` declares `mod {};` and the candidate `{}` leaves `{}`",
                        path.display(),
                        declaration.name,
                        candidate.display(),
                        parent.display()
                    );
                }
                found.push(TestModuleDeclaration {
                    declared_in: path.clone(),
                    name: declaration.name,
                    inline_path: declaration.inline_path,
                    guard: declaration.guard,
                    candidates,
                });
            }
        }
        found
    }
}
