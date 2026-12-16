pub use barrier::BarrierHeld;
pub use censused::{CensusSeams, ResumeCensused};
pub use certified::PreflightCertified;
pub use locks::LocksHeld;
pub use rebuilt::RunnerRebuilt;
pub use records::RecordsVerified;
pub use root::RootDerived;

pub mod root {
    use std::path::{Path, PathBuf};

    use crate::error::UpstrokeError;
    use crate::rundir;
    use crate::topology::events::{RunStarted4, TopologyEvent, TopologyEventBody};
    use crate::topology::schema::{
        MAX_READABLE_SCHEMA, ReaderSelection, probe_header, select_for_schema,
    };

    #[derive(Debug)]
    pub struct RootDerived {
        run_id: String,
        public_dir: PathBuf,
        private_root: PathBuf,
        private_dir: PathBuf,
        #[allow(dead_code)]
        reader: ReaderSelection,
        first_line: Vec<u8>,
        started: Box<RunStarted4>,
    }

    impl RootDerived {
        #[allow(dead_code)]
        pub fn derive(
            repo_root: &Path,
            wanted_run_id: &str,
            explicit_private_root: Option<&Path>,
        ) -> Result<Self, UpstrokeError> {
            Self::derive_with(
                repo_root,
                wanted_run_id,
                explicit_private_root,
                MAX_READABLE_SCHEMA,
            )
        }

        pub(crate) fn derive_with(
            repo_root: &Path,
            wanted_run_id: &str,
            explicit_private_root: Option<&Path>,
            ceiling: u32,
        ) -> Result<Self, UpstrokeError> {
            let run_id = rundir::resolve_run_id(repo_root, wanted_run_id)?;
            let public_dir = rundir::public_dir(repo_root, &run_id);
            let log = public_dir.join(rundir::EVENT_LOG);
            let bytes =
                crate::util::read_file_bounded(&log).map_err(|source| UpstrokeError::Io {
                    path: log.clone(),
                    source,
                })?;

            let header = probe_header(&bytes).map_err(|refusal| UpstrokeError::Refused {
                message: format!("{} ({})", refusal, log.display()),
            })?;
            let reader = select_for_schema(header.schema, ceiling).map_err(|refusal| {
                UpstrokeError::Refused {
                    message: format!("{} ({})", refusal, log.display()),
                }
            })?;
            if reader != ReaderSelection::Topology {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "run `{run_id}` is written in schema {}, which the legacy sequential \
                         engine drives; `selection` is \"schemas 1-3 always run the legacy \
                         engine; schema 4 always runs TopologyRun\", and this is the topology \
                         recovery order.",
                        header.schema
                    ),
                });
            }

            let end = bytes.iter().position(|byte| *byte == b'\n').unwrap_or(0);
            let first_line = bytes[..end].to_vec();
            let event: TopologyEvent =
                serde_json::from_slice(&first_line).map_err(|error| UpstrokeError::Refused {
                    message: format!(
                        "the committed first line of {} is not a topology event ({error})",
                        log.display()
                    ),
                })?;
            let TopologyEventBody::RunStarted { data: started } = event.body else {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "the committed first line of {} is not a `run_started`",
                        log.display()
                    ),
                });
            };

            let private_dir = PathBuf::from(&started.private_dir);
            let private_root = authorized_root(&private_dir, &run_id)?;

            if let Some(explicit) = explicit_private_root {
                let explicit = normalize(explicit);
                if explicit != normalize(&private_root) {
                    return Err(UpstrokeError::Refused {
                        message: format!(
                            "run `{run_id}` records its private half under `{}`, and \
                             `--private-root {}` names another root. A run always resumes \
                             under the root it recorded — today's default is not authority — \
                             so nothing was locked and nothing was touched.",
                            private_root.display(),
                            explicit.display()
                        ),
                    });
                }
            }

            Ok(Self {
                run_id,
                public_dir,
                private_root,
                private_dir,
                reader,
                first_line,
                started,
            })
        }

        #[must_use]
        pub fn run_id(&self) -> &str {
            &self.run_id
        }

        #[must_use]
        pub fn public_dir(&self) -> &Path {
            &self.public_dir
        }

        #[must_use]
        pub fn private_root(&self) -> &Path {
            &self.private_root
        }

        #[must_use]
        pub fn private_dir(&self) -> &Path {
            &self.private_dir
        }

        #[must_use]
        #[allow(dead_code)]
        pub fn reader(&self) -> ReaderSelection {
            self.reader
        }

        #[must_use]
        pub fn first_line(&self) -> &[u8] {
            &self.first_line
        }

        #[must_use]
        pub fn started(&self) -> &RunStarted4 {
            &self.started
        }

        #[must_use]
        pub fn log_path(&self) -> PathBuf {
            self.public_dir.join(rundir::EVENT_LOG)
        }
    }

    fn authorized_root(private_dir: &Path, run_id: &str) -> Result<PathBuf, UpstrokeError> {
        let malformed = || UpstrokeError::Refused {
            message: format!(
                "run `{run_id}` records its private half at `{}`, which is not of the shape \
                 `<root>/runs/{run_id}`. A locator of any other shape names a directory this \
                 run cannot prove is its own, so nothing was locked and nothing was touched.",
                private_dir.display()
            ),
        };
        if private_dir
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
        {
            return Err(malformed());
        }
        let mut components = private_dir.components().rev();
        let last = components.next().ok_or_else(malformed)?;
        let penultimate = components.next().ok_or_else(malformed)?;
        if last.as_os_str() != std::ffi::OsStr::new(run_id) {
            return Err(malformed());
        }
        if penultimate.as_os_str() != std::ffi::OsStr::new("runs") {
            return Err(malformed());
        }
        let root: PathBuf = components.rev().collect();
        if root.as_os_str().is_empty() {
            return Err(malformed());
        }
        Ok(root)
    }

    fn normalize(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }
}

pub mod locks {
    use std::path::Path;

    use super::root::RootDerived;
    use crate::error::UpstrokeError;
    use crate::rundir::{RunDirHooks, RunLock, WorktreeLock};

    // This witness owns the worktree lease and run lock for recovery's sole writer.
    // `take` acquires the worktree lease before the run lock. The funnels arbitrate
    // ownership through atomic claims and OS locks, refusing competing owners or
    // surviving cleanup holds. If run-lock acquisition fails, the local worktree
    // guard drops. Later failures and command exit drop both guards; process death
    // releases the OS locks. Keep `_run` before `_worktree`: declaration-order drop
    // releases the run lock first, reversing acquisition.
    #[derive(Debug)]
    pub struct LocksHeld {
        root: RootDerived,
        _run: RunLock,
        _worktree: WorktreeLock,
    }

    impl LocksHeld {
        pub fn take(
            root: RootDerived,
            repo_root: &Path,
            worktree_git_dir: &Path,
            hooks: &mut dyn RunDirHooks,
        ) -> Result<Self, UpstrokeError> {
            let worktree = WorktreeLock::acquire_in_hooked(repo_root, worktree_git_dir, hooks)?;
            let run = RunLock::acquire_hooked(root.public_dir(), hooks)?;
            Ok(Self {
                root,
                _run: run,
                _worktree: worktree,
            })
        }

        #[must_use]
        pub fn root(&self) -> &RootDerived {
            &self.root
        }

        #[must_use]
        pub fn cleanup_scope(&self) -> crate::rundir::CleanupScope {
            self._run.enter_cleanup_scope()
        }

        #[must_use]
        pub fn into_guards(self) -> (RunLock, WorktreeLock, RootDerived) {
            // Transfer live guards without unlocking. The recipient keeps both for
            // the command and must release the run lock before the worktree lease.
            (self._run, self._worktree, self.root)
        }
    }
}

pub mod records {
    use std::path::Path;

    use super::locks::LocksHeld;
    use crate::error::UpstrokeError;
    use crate::rundir::{self, CommitRecord, OwnerRecord, RepoKey};

    #[derive(Debug)]
    pub struct RecordsVerified {
        locks: LocksHeld,
        #[allow(dead_code)]
        owner: OwnerRecord,
        commit: CommitRecord,
    }

    impl RecordsVerified {
        pub fn verify(locks: LocksHeld, repo_key: &RepoKey) -> Result<Self, UpstrokeError> {
            let root = locks.root();
            let run_id = root.run_id().to_owned();
            let private = root.private_dir().to_path_buf();
            let started = root.started();

            if !private.is_dir() {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "run `{run_id}` records its private half at `{}` and nothing is \
                         there. A missing schema-4 private half is not recreated: the \
                         owner record, the commit record and every intent under it are the \
                         only evidence of what this run owns, and inventing an empty one \
                         would authorize deletions against a boundary nobody wrote.",
                        private.display()
                    ),
                });
            }

            let owner: OwnerRecord = read_record(&private.join(rundir::OWNER_RECORD), &run_id)?;
            let disagreement =
                |field: &str, recorded: &str, expected: &str| UpstrokeError::Refused {
                    message: format!(
                        "the owner record at `{}` records {field} `{recorded}`, and this run \
                         is `{expected}`. A private half that is not provably this run's is \
                         never written into.",
                        private.display()
                    ),
                };
            if owner.run_id != run_id {
                return Err(disagreement("run id", &owner.run_id, &run_id));
            }
            if owner.repo_key != repo_key.as_str() {
                return Err(disagreement("repo key", &owner.repo_key, repo_key.as_str()));
            }
            let public = canonical_display(root.public_dir());
            if owner.public_dir != public {
                return Err(disagreement("public directory", &owner.public_dir, &public));
            }
            if owner.incarnation != started.incarnation.0 {
                return Err(disagreement(
                    "incarnation",
                    &owner.incarnation,
                    &started.incarnation.0,
                ));
            }
            if let Some(field) = started.runner.difference(&owner.runner) {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "the owner record at `{}` records a different runner from \
                         `run_started(4).runner`: the {field} differs. A run's confinement \
                         boundary and image are fixed for its life, and the two records that \
                         carry them must agree before anything is rebuilt from either.",
                        private.display()
                    ),
                });
            }

            let commit: CommitRecord = read_record(&private.join(rundir::COMMIT_RECORD), &run_id)?;
            if !rundir::is_run_started_sha256(&commit.run_started_sha256) {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "the commit record at `{}` is malformed: its `run_started_sha256` \
                         is `{}`, which is not a `sha256:` digest. A record whose digest is \
                         not a digest proves nothing about the committed first line, so \
                         nothing derived from it is acted on.",
                        private.display(),
                        commit.run_started_sha256
                    ),
                });
            }
            let digest = rundir::run_started_sha256(root.first_line());
            if commit.run_started_sha256 != digest {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "the commit record at `{}` says the committed first line digests \
                         `{}`, and the line in the log digests `{digest}`. One of the two \
                         moved after the run committed, so nothing derived from either is \
                         acted on.",
                        private.display(),
                        commit.run_started_sha256
                    ),
                });
            }

            Ok(Self {
                locks,
                owner,
                commit,
            })
        }

        #[must_use]
        pub fn locks(&self) -> &LocksHeld {
            &self.locks
        }

        #[must_use]
        pub fn into_locks(self) -> LocksHeld {
            self.locks
        }

        #[must_use]
        #[allow(dead_code)]
        pub fn owner(&self) -> &OwnerRecord {
            &self.owner
        }

        #[must_use]
        pub fn commit(&self) -> &CommitRecord {
            &self.commit
        }
    }

    fn read_record<T: serde::de::DeserializeOwned>(
        path: &Path,
        run_id: &str,
    ) -> Result<T, UpstrokeError> {
        let text = std::fs::read_to_string(path).map_err(|source| {
            if source.kind() == std::io::ErrorKind::NotFound {
                return UpstrokeError::Refused {
                    message: format!(
                        "run `{run_id}`'s private half has no `{}`. Without it this process \
                         cannot prove the half is this run's, and an unprovable private half \
                         is never written into.",
                        path.display()
                    ),
                };
            }
            UpstrokeError::Io {
                path: path.to_path_buf(),
                source,
            }
        })?;
        serde_json::from_str(&text).map_err(|error| UpstrokeError::Refused {
            message: format!(
                "run `{run_id}`'s record at `{}` is not the record this build understands \
                 ({error}); a record this build cannot read is a record it must not act on.",
                path.display()
            ),
        })
    }

    fn canonical_display(path: &Path) -> String {
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .display()
            .to_string()
    }
}

pub mod barrier {
    use super::records::RecordsVerified;
    use crate::error::UpstrokeError;
    use crate::events::log::StablePrefix;
    use crate::runner::container::census::{
        PrefixBytes, PrefixReplay, PrefixReread, PrefixSync, StablePrefixBarrier,
    };
    use crate::topology::fold::TopologyFold;

    #[derive(Debug)]
    pub struct BarrierHeld {
        records: RecordsVerified,
        log: crate::events::log::EventLog,
        #[allow(dead_code)]
        bytes: Vec<u8>,
        events: Vec<crate::topology::events::TopologyEvent>,
        fold: TopologyFold,
        barrier: StablePrefixBarrier,
    }

    impl BarrierHeld {
        pub fn from(records: RecordsVerified, prefix: StablePrefix) -> Result<Self, UpstrokeError> {
            let (log, bytes, events, fold) = prefix.into_log_and_fold();
            let measured = PrefixBytes::of(&bytes);
            let barrier = StablePrefixBarrier::establish(
                PrefixSync {
                    synced_len: measured.len,
                },
                &PrefixReread {
                    first: measured.clone(),
                    second: measured.clone(),
                },
                &PrefixReplay { replayed: measured },
            )?;
            Ok(Self {
                events,
                records,
                log,
                bytes,
                fold,
                barrier,
            })
        }

        #[must_use]
        pub fn records(&self) -> &RecordsVerified {
            &self.records
        }

        #[must_use]
        pub fn into_log_fold_and_records(
            self,
        ) -> (crate::events::log::EventLog, TopologyFold, RecordsVerified) {
            (self.log, self.fold, self.records)
        }

        #[must_use]
        pub fn fold(&self) -> &TopologyFold {
            &self.fold
        }

        #[must_use]
        pub fn events(&self) -> &[crate::topology::events::TopologyEvent] {
            &self.events
        }

        #[must_use]
        #[allow(dead_code)]
        pub fn bytes(&self) -> &[u8] {
            &self.bytes
        }

        #[must_use]
        pub fn stable_prefix_barrier(&self) -> StablePrefixBarrier {
            self.barrier.clone()
        }

        pub(in crate::engine::topology::recover) fn writer(
            &mut self,
        ) -> (
            &mut crate::events::log::EventLog,
            &mut TopologyFold,
            &mut Vec<crate::topology::events::TopologyEvent>,
        ) {
            (&mut self.log, &mut self.fold, &mut self.events)
        }
    }
}

pub mod censused {
    use std::path::Path;

    use super::barrier::BarrierHeld;
    use crate::error::UpstrokeError;
    use crate::rundir::RepoKey;
    use crate::runner::container::GitView;
    use crate::runner::container::census::{
        Census, CensusComplete, CensusReport, CensusStart, run_startup_census,
    };
    use crate::runner::container::runtime::{ContainerRuntime, OwnerLiveness};
    use crate::topology::events::IncarnationId;

    use crate::engine::topology::seams::TopologyHooks;
    use crate::engine::topology::startup::{CensusInputs, RunDirCensusReport, census_run_dirs};

    pub struct CensusSeams<'a> {
        pub incarnation: &'a IncarnationId,
        pub repo_root: &'a Path,
        pub repo_key: &'a RepoKey,
        pub runtime: &'a dyn ContainerRuntime,
        pub liveness: &'a dyn OwnerLiveness,
        pub view: &'a dyn GitView,
    }

    #[derive(Debug)]
    pub struct ResumeCensused {
        barrier: BarrierHeld,
        containers: CensusComplete,
        run_dirs: RunDirCensusReport,
    }

    impl ResumeCensused {
        pub fn census(
            barrier: BarrierHeld,
            seams: &CensusSeams<'_>,
            hooks: &mut dyn TopologyHooks,
        ) -> Result<Self, UpstrokeError> {
            let CensusSeams {
                incarnation,
                repo_root,
                repo_key,
                runtime,
                liveness,
                view,
            } = seams;
            let run_id = barrier.records().locks().root().run_id().to_owned();
            let private_root = barrier
                .records()
                .locks()
                .root()
                .private_root()
                .to_path_buf();

            let inputs = CensusInputs {
                repo_root,
                repo_key,
                authorized_root: &private_root,
                incarnation: incarnation.0.as_str(),
                runtime: *runtime,
                liveness: *liveness,
                view: *view,
            };

            let start = CensusStart::Resume {
                run_id: run_id.clone(),
                incarnation: incarnation.0.clone(),
                barrier: barrier.stable_prefix_barrier(),
            };
            let containers = run_startup_census(
                hooks.container(),
                &Census {
                    private_root: inputs.authorized_root,
                    start: &start,
                    runtime: inputs.runtime,
                    liveness: inputs.liveness,
                    view: inputs.view,
                },
            )?;

            let run_dirs = census_run_dirs(hooks.rundir(), &inputs, Some(&run_id))?;

            Ok(Self {
                barrier,
                containers,
                run_dirs,
            })
        }

        #[must_use]
        pub fn barrier(&self) -> &BarrierHeld {
            &self.barrier
        }

        #[must_use]
        pub fn into_barrier(self) -> BarrierHeld {
            self.barrier
        }

        pub(in crate::engine::topology::recover) fn barrier_mut(&mut self) -> &mut BarrierHeld {
            &mut self.barrier
        }

        #[must_use]
        pub fn containers(&self) -> &CensusReport {
            self.containers.report()
        }

        #[must_use]
        pub const fn run_dirs(&self) -> &RunDirCensusReport {
            &self.run_dirs
        }
    }
}

pub mod rebuilt {
    use super::censused::ResumeCensused;
    use crate::config::RunnerSelection;
    use crate::error::UpstrokeError;
    use crate::runner::container::resolve::{InspectionRefusal, rebuild_by_inspection};
    use crate::runner::container::runtime::ContainerRuntime;
    use crate::topology::events::{RunnerKind, RunnerPolicy};

    #[derive(Debug)]
    pub struct RunnerRebuilt {
        censused: ResumeCensused,
        policy: RunnerPolicy,
        warnings: Vec<String>,
    }

    impl RunnerRebuilt {
        pub fn rebuild(
            censused: ResumeCensused,
            today: &RunnerSelection,
            runtime: Option<&dyn ContainerRuntime>,
        ) -> Result<Self, UpstrokeError> {
            let record = censused
                .barrier()
                .records()
                .locks()
                .root()
                .started()
                .runner
                .clone();
            let mut warnings = Vec::new();
            let policy = match record.kind {
                RunnerKind::Container => {
                    let runtime = runtime.ok_or(UpstrokeError::Refused {
                        message: InspectionRefusal::RuntimeUnavailable {
                            operation: crate::runner::container::runtime::RuntimeOp::Probe,
                            detail: "this process was given no container runtime to inspect"
                                .to_owned(),
                        }
                        .to_string(),
                    })?;
                    rebuild_by_inspection(runtime, &record, today, &mut warnings)?
                }
                RunnerKind::Host => {
                    if today.kind != RunnerKind::Host {
                        warnings.push(format!(
                            "[runner] in the config selects the `{:?}` runner and this run \
                             recorded the host runner. A run keeps the boundary and image it \
                             started with, so the recorded runner is rebuilt and the \
                             configured one is ignored.",
                            today.kind
                        ));
                    }
                    record.clone()
                }
            };
            Ok(Self {
                censused,
                policy,
                warnings,
            })
        }

        #[must_use]
        pub fn censused(&self) -> &ResumeCensused {
            &self.censused
        }

        #[must_use]
        pub fn into_censused(self) -> ResumeCensused {
            self.censused
        }

        pub(in crate::engine::topology::recover) fn censused_mut(&mut self) -> &mut ResumeCensused {
            &mut self.censused
        }

        #[must_use]
        pub fn policy(&self) -> &RunnerPolicy {
            &self.policy
        }

        #[must_use]
        pub fn warnings(&self) -> &[String] {
            &self.warnings
        }
    }
}

pub mod certified {
    use super::rebuilt::RunnerRebuilt;
    use crate::error::UpstrokeError;
    use crate::runner::container::resolve::RunnerPreflight;

    #[derive(Debug)]
    pub struct PreflightCertified {
        rebuilt: RunnerRebuilt,
        agents: Vec<String>,
    }

    impl PreflightCertified {
        pub fn certify(
            rebuilt: RunnerRebuilt,
            preflight: &dyn RunnerPreflight,
        ) -> Result<Self, UpstrokeError> {
            preflight.certify(rebuilt.policy())?;
            let agents = rebuilt
                .censused()
                .barrier()
                .records()
                .locks()
                .root()
                .started()
                .probed_agents
                .clone();
            Ok(Self { rebuilt, agents })
        }

        #[must_use]
        pub fn rebuilt(&self) -> &RunnerRebuilt {
            &self.rebuilt
        }

        #[must_use]
        pub fn into_rebuilt(self) -> RunnerRebuilt {
            self.rebuilt
        }

        pub(in crate::engine::topology::recover) fn rebuilt_mut(&mut self) -> &mut RunnerRebuilt {
            &mut self.rebuilt
        }

        #[must_use]
        pub fn probed_agents(&self) -> &[String] {
            &self.agents
        }
    }
}
