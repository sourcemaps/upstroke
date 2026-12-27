#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

pub(super) const CONTAINER_ACCEPTANCE_DIR_TARGET: &str = "/upstroke-acceptance/dir";
pub(super) const CONTAINER_ACCEPTANCE_FILE_TARGET: &str = "/upstroke-acceptance/file.txt";
pub(super) const CONTAINER_ACCEPTANCE_FILE_TEXT: &str = "upstroke-acceptance-configured-file-v1";
pub(super) const CONTAINER_ACCEPTANCE_PROBE: &str = "UPSTROKE-ACCEPTANCE-PROBE";
pub(super) const CONTAINER_ACCEPTANCE_WORKER: &str = "UPSTROKE-ACCEPTANCE-WORKER";
pub(super) const CONTAINER_ACCEPTANCE_REVIEW: &str = "UPSTROKE-ACCEPTANCE-REVIEW";
pub(super) const CONTAINER_ACCEPTANCE_REVIEW_WRITE: &str = ".upstroke-acceptance-review-write";

fn container_acceptance_write_attempt(path: &str) -> String {
    format!("$(if ( : > {path} ) 2>/dev/null; then echo allowed; else echo refused; fi)")
}

/// The agent probe, in the probe container's scratch directory.
fn container_acceptance_probe_script() -> String {
    format!(
        "echo \"{CONTAINER_ACCEPTANCE_PROBE} uid=$(id -u) gid=$(id -g) system=$(uname -s) \
         release=$(uname -r) machine=$(uname -m) root_write={root} dir_write={dir} \
         file=$(cat {CONTAINER_ACCEPTANCE_FILE_TARGET})\"",
        root = container_acceptance_write_attempt("/upstroke-acceptance-probe-write"),
        dir = container_acceptance_write_attempt(&format!(
            "{CONTAINER_ACCEPTANCE_DIR_TARGET}/probe-write"
        )),
    )
}

/// The worker: the topology stub's edit, then what the container sees of the
/// checkout, the configured file and the role's Git view.
fn container_acceptance_worker_script() -> String {
    format!(
        "{TOPOLOGY_STUB_EDIT} && if [ -f .git ]; then g=$(sed -n 's/^gitdir: //p' .git); \
         else g=.git; fi && echo \"{CONTAINER_ACCEPTANCE_WORKER} uid=$(id -u) gid=$(id -g) \
         readme=$(cat README.md) file=$(cat {CONTAINER_ACCEPTANCE_FILE_TARGET}) \
         head=$(cat \"$g/HEAD\") alternates=$(cat \"$g/objects/info/alternates\")\" \
         && echo worker >> {CONTAINER_ACCEPTANCE_DIR_TARGET}/workers.txt"
    )
}

/// The reviewer: a write to its checkout and to the configured directory, each
/// expected refused, then the stub's passing verdict.
fn container_acceptance_review_script() -> String {
    format!(
        "echo \"{CONTAINER_ACCEPTANCE_REVIEW} workspace_write={workspace} dir_write={dir} \
         file=$(cat {CONTAINER_ACCEPTANCE_FILE_TARGET}) uid=$(id -u) gid=$(id -g)\" \
         && echo {TOPOLOGY_STUB_REVIEW}",
        workspace = container_acceptance_write_attempt(CONTAINER_ACCEPTANCE_REVIEW_WRITE),
        dir = container_acceptance_write_attempt(&format!(
            "{CONTAINER_ACCEPTANCE_DIR_TARGET}/review-write"
        )),
    )
}

/// The one `[[gates]]` command, run by the run's recorded shell in the container.
fn container_acceptance_gate_script() -> String {
    format!(
        "grep -q \"edited by the topology stub\" agent-output.txt \
         && echo gate >> {CONTAINER_ACCEPTANCE_DIR_TARGET}/gates.txt"
    )
}

fn container_acceptance_config(image: &str, directory: &Path, file: &Path) -> String {
    let literal = |text: &str| {
        assert!(
            !text.contains(['\'', '\n', '\r']),
            "`{text}` cannot be written as a TOML literal string"
        );
        format!("'{text}'")
    };
    let spelled = |path: &Path| {
        path.to_str()
            .expect("a fixture path this record can spell in TOML")
            .to_owned()
    };
    format!(
        "[engine]\nshell = \"sh\"\n\n[runner]\nkind = \"container\"\nimage = {image}\nmounts = [\n  \
         {{ source = {directory}, target = \"{CONTAINER_ACCEPTANCE_DIR_TARGET}\", read_only = false }},\n  \
         {{ source = {file}, target = \"{CONTAINER_ACCEPTANCE_FILE_TARGET}\", read_only = true }},\n]\n\n\
         [[gates]]\nname = \"acceptance\"\ncmd = {gate}\n",
        image = literal(image),
        directory = literal(&spelled(directory)),
        file = literal(&spelled(file)),
        gate = literal(&container_acceptance_gate_script()),
    )
}

/// The configured mounts' sources, beside the repository in its guarded tree,
/// and the run's config committed with the plan.
pub(super) struct ContainerAcceptanceFixture {
    pub(super) image: String,
    pub(super) directory: PathBuf,
    pub(super) file: PathBuf,
}

pub(super) fn container_acceptance_fixture(
    tree: &Path,
    repo: &Path,
    image: &str,
) -> ContainerAcceptanceFixture {
    let mounts = tree.join("mounts");
    fs_create_dir(&mounts).expect("the configured mounts' parent, inside the guarded tree");
    let directory = mounts.join("configured-dir");
    fs_create_dir(&directory).expect("the configured directory mount's source");
    let file = mounts.join("configured-file.txt");
    fs_write(&file, format!("{CONTAINER_ACCEPTANCE_FILE_TEXT}\n"))
        .expect("the configured file mount's source");
    let plan = fs::read_to_string(repo.join("plan.md")).expect("the plan temp_engine_repo seeded");
    seed(
        repo,
        &plan,
        Some(&container_acceptance_config(image, &directory, &file)),
    );
    ContainerAcceptanceFixture {
        image: image.to_owned(),
        directory,
        file,
    }
}

/// The topology stub's parse and question counter, with every command spelled
/// for the Linux image's `sh` (never the native shell), noting at each adapter
/// probe whether the owner record was published and keeping every output it saw.
pub(super) struct ContainerWitness {
    stub: TopologyStub,
    private_root: PathBuf,
    pub(super) owner_at_probe: Mutex<Vec<bool>>,
    pub(super) outputs: Mutex<Vec<serde_json::Value>>,
}

impl ContainerWitness {
    pub(super) fn new(questions: usize, private_root: PathBuf) -> Self {
        Self {
            stub: TopologyStub::new(&container_acceptance_worker_script(), questions),
            private_root,
            owner_at_probe: Mutex::new(Vec::new()),
            outputs: Mutex::new(Vec::new()),
        }
    }

    fn witness(&self, kind: &str, out: &ProcessOutput) -> Result<(), UpstrokeError> {
        self.outputs
            .lock()
            .map_err(|_| UpstrokeError::Agent {
                message: "container witness lock poisoned".to_owned(),
            })?
            .push(serde_json::json!({
                "kind": kind,
                "code": out.code,
                "timed_out": out.timed_out,
                "output_limited": out.output_limited,
                "stdout": out.stdout,
                "stderr": out.stderr,
            }));
        Ok(())
    }
}

impl AgentAdapter for ContainerWitness {
    fn id(&self) -> &'static str {
        TOPOLOGY_STUB
    }

    fn probe(&self, runner: &dyn crate::runner::Runner) -> Result<Caps, UpstrokeError> {
        let published = fs::read_dir(self.private_root.join("runs")).is_ok_and(|runs| {
            runs.flatten()
                .any(|run| run.path().join("owner.json").is_file())
        });
        self.owner_at_probe
            .lock()
            .map_err(|_| UpstrokeError::Agent {
                message: "container witness lock poisoned".to_owned(),
            })?
            .push(published);
        let request = crate::agent::probe_request(
            TOPOLOGY_STUB,
            crate::gates::ShellKind::Sh.spec(&container_acceptance_probe_script()),
            0,
            Duration::from_secs(60),
        )?;
        let output = runner.run_blocking(&request)?;
        self.witness("probe", &output)?;
        if output.code != Some(0) {
            return Err(UpstrokeError::Agent {
                message: format!(
                    "the container stub's probe exited {:?}: {}",
                    output.code, output.stderr
                ),
            });
        }
        Ok(Caps {
            version: "0.0.0-container-stub".to_owned(),
            json_output: true,
            session_resume: false,
            cost_reporting: true,
            read_only_mode: true,
            acp: false,
            model_list: false,
            models: None,
        })
    }

    fn build(&self, run: &TaskRun) -> Result<CommandSpec, UpstrokeError> {
        let script = if run.profile.permissions == PermissionMode::ReadOnly {
            container_acceptance_review_script()
        } else {
            container_acceptance_worker_script()
        };
        Ok(crate::gates::ShellKind::Sh.spec(&script))
    }

    fn parse(&self, out: &ProcessOutput) -> Result<Outcome, UpstrokeError> {
        let kind = if out.stdout.contains(CONTAINER_ACCEPTANCE_REVIEW) {
            "review"
        } else {
            "worker"
        };
        self.witness(kind, out)?;
        self.stub.parse(out)
    }
}

/// [`ContainerWitness`] behind a source that can be shared, as production's is.
pub(super) struct SharedContainerWitness(pub(super) std::sync::Arc<ContainerWitness>);

impl AdapterSource for SharedContainerWitness {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        (id == TOPOLOGY_STUB).then_some(&*self.0 as &dyn AgentAdapter)
    }

    fn shared(&self) -> Option<std::sync::Arc<dyn AdapterSource + Send + Sync>> {
        Some(std::sync::Arc::new(Self(std::sync::Arc::clone(&self.0))))
    }
}
