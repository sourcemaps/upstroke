use std::path::{Path, PathBuf};

use crate::engine::topology::prelock;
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
        // The full id. `resume_harness` looked it up once; a second look could lead to another run.
        let run_id = wanted_run_id.to_owned();
        let public_dir = rundir::public_dir(repo_root, &run_id);
        let log = public_dir.join(rundir::EVENT_LOG);
        let bytes = crate::util::read_file_bounded(&log).map_err(|source| UpstrokeError::Io {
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
        let first_line = bytes.get(..end).unwrap_or_default().to_vec();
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

        // Built from the checked parts, not taken as it is written: with an ending such as `/` or
        // `/.` a look at the folder would follow a link that stands in its place.
        let private_root = authorized_root(Path::new(&started.private_dir), &run_id)?;
        let private_dir = private_root.join("runs").join(&run_id);

        if let Some(given) = explicit_private_root {
            // The recorded root is compared by its components and never resolved. The log lies in
            // the checkout, so others can have chosen that path, and a link on it can lead to the
            // given root now and elsewhere later. Only the given root's links are resolved.
            let is_given =
                private_root == given || prelock::is_resolved_form_of(&private_root, given)?;
            if !is_given {
                return Err(Self::refuse_another_root(&run_id, &private_root, given));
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

    /// The refusal of a resume that was given another private root than the one its run
    /// recorded. The caller must hold no lock and must not have created or changed anything yet,
    /// because the message says so.
    pub(crate) fn refuse_another_root(
        run_id: &str,
        recorded: &Path,
        given: &Path,
    ) -> UpstrokeError {
        UpstrokeError::Refused {
            message: format!(
                "run `{run_id}` records its private folder under `{}`, and the private root given \
                 is `{}`. A run goes on only in the folder it recorded. That path is compared as \
                 it is written, and no link on it is followed. No lock is held, and nothing was \
                 created or changed.",
                recorded.display(),
                given.display()
            ),
        }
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
             run cannot prove is its own, so no lock is held and nothing was created or changed.",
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
