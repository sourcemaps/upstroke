#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use super::super::*;
use crate::agent::{AdapterSource, AgentAdapter};
use crate::config::{RunnerMount, RunnerSelection};
use crate::rundir::scratch_tree::ScratchTree;
use crate::runner::container::FakeRuntime;
use crate::runner::container::runtime::ContainerTrace;

pub(super) const REFERENCE: &str = "upstroke/ci:3.2";
pub(super) const IMAGE_ID: &str =
    "sha256:1111111111111111111111111111111111111111111111111111111111111111";
pub(super) const OTHER_ID: &str =
    "sha256:2222222222222222222222222222222222222222222222222222222222222222";
pub(super) const MANIFEST: &str =
    "sha256:3333333333333333333333333333333333333333333333333333333333333333";
pub(super) const CLAUDE_VOLUME: &str = "upstroke-creds-claude-code";
pub(super) const CODEX_VOLUME: &str = "upstroke-creds-codex";

pub(super) fn volumes() -> BTreeMap<String, String> {
    let mut volumes = BTreeMap::new();
    volumes.insert("claude-code".to_owned(), CLAUDE_VOLUME.to_owned());
    volumes.insert("codex".to_owned(), CODEX_VOLUME.to_owned());
    volumes
}

pub(super) fn selection() -> RunnerSelection {
    RunnerSelection {
        kind: RunnerKind::Container,
        image: Some(REFERENCE.to_owned()),
        credential_volumes: volumes(),
        mounts: Vec::new(),
        from_config: true,
    }
}

pub(super) fn ready_runtime() -> (FakeRuntime, ContainerTrace) {
    let trace = ContainerTrace::recording();
    let runtime = FakeRuntime::new(trace.clone());
    runtime.add_image(IMAGE_ID, Some(MANIFEST));
    runtime.tag(REFERENCE, IMAGE_ID);
    runtime.add_volume(CLAUDE_VOLUME);
    runtime.add_volume(CODEX_VOLUME);
    (runtime, trace)
}

pub(super) fn recorded() -> RunnerPolicy {
    RunnerPolicy {
        kind: RunnerKind::Container,
        policy: RunnerContract::ContainerV1,
        image: Some(ImageIdentity {
            reference: REFERENCE.to_owned(),
            id: IMAGE_ID.to_owned(),
            digest: Some(MANIFEST.to_owned()),
        }),
        credential_volumes: Some(volumes()),
        mounts: Vec::new(),
    }
}

pub(super) struct RecordingPreflight {
    trace: ContainerTrace,
    calls: Mutex<Vec<(RunnerPolicy, Vec<String>)>>,
    refuse: Option<String>,
}

impl RecordingPreflight {
    pub(super) fn accepting(trace: ContainerTrace) -> Self {
        Self {
            trace,
            calls: Mutex::new(Vec::new()),
            refuse: None,
        }
    }

    pub(super) fn refusing(trace: ContainerTrace, message: &str) -> Self {
        Self {
            trace,
            calls: Mutex::new(Vec::new()),
            refuse: Some(message.to_owned()),
        }
    }

    pub(super) fn calls(&self) -> Vec<(RunnerPolicy, Vec<String>)> {
        self.calls.lock().expect("preflight log").clone()
    }

    pub(super) fn spawns(&self) -> usize {
        self.calls().len()
    }
}

impl RunnerPreflight for RecordingPreflight {
    fn certify(&self, policy: &RunnerPolicy) -> Result<(), UpstrokeError> {
        self.calls
            .lock()
            .expect("preflight log")
            .push((policy.clone(), self.trace.rendered()));
        match &self.refuse {
            None => Ok(()),
            Some(message) => Err(UpstrokeError::Refused {
                message: message.clone(),
            }),
        }
    }
}

#[cfg(any(unix, windows))]
pub(super) fn configured(source: &Path, target: &str, read_only: bool) -> RunnerMount {
    RunnerMount {
        source: source.to_path_buf(),
        target: target.to_owned(),
        read_only,
    }
}

#[cfg(any(unix, windows))]
pub(super) fn mounted_selection(mounts: Vec<RunnerMount>) -> RunnerSelection {
    RunnerSelection {
        mounts,
        ..selection()
    }
}

#[cfg(unix)]
pub(super) fn identity_of(path: &Path) -> MountSourceIdentity {
    use std::os::unix::fs::MetadataExt as _;
    let metadata = std::fs::symlink_metadata(path).expect("the source exists");
    MountSourceIdentity::Unix {
        kind: if metadata.is_dir() {
            crate::topology::events::MountSourceKind::Directory
        } else {
            crate::topology::events::MountSourceKind::File
        },
        device: metadata.dev(),
        inode: metadata.ino(),
    }
}

#[cfg(any(unix, windows))]
pub(super) const REFUSED_TARGETS: [(&str, &str); 15] = [
    ("data", "not an absolute path"),
    ("/", "the container's root"),
    ("/data/", "normal form"),
    ("/data//x", "normal form"),
    ("/./data", "normal form"),
    ("/data/../etc", "normal form"),
    ("/cache/../upstroke/settings", "normal form"),
    ("/upstroke", "reserves"),
    ("/upstroke/cache", "reserves"),
    ("/upstroke/settings", "reserves"),
    ("/tmp", "reserves"),
    ("/tmp/cache", "reserves"),
    ("/data,readonly=false", "contains `,`"),
    (" /data", "whitespace"),
    ("", "is empty"),
];

#[cfg(any(unix, windows))]
pub(super) const NESTED_TARGETS: [(&str, &str, &str); 3] = [
    ("a repeated target", "/data", "/data"),
    ("a nested target", "/data", "/data/inner"),
    ("an enclosing target", "/srv/data/inner", "/srv/data"),
];

#[derive(Debug, Clone, Default)]
pub(super) struct SharedLog(std::sync::Arc<Mutex<Vec<String>>>);

impl SharedLog {
    pub(super) fn push(&self, entry: &str) {
        self.0.lock().expect("log").push(entry.to_owned());
    }

    pub(super) fn entries(&self) -> Vec<String> {
        self.0.lock().expect("log").clone()
    }
}

#[derive(Default)]
pub(super) struct RecordingAdapters {
    asked: Mutex<Vec<String>>,
}

impl RecordingAdapters {
    pub(super) fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("adapter log").clone()
    }
}

impl AdapterSource for RecordingAdapters {
    fn get(&self, id: &str) -> Option<&dyn AgentAdapter> {
        self.asked.lock().expect("adapter log").push(id.to_owned());
        None
    }
}

/// A scratch tree for one test, guarded by the token that authorises its
/// deletion.
///
/// The helper here built `temp_dir()/upstroke-resolve-<tag>-<pid>-<thread>` and pre-cleaned it with a
/// discarded `remove_dir_all` before it had any claim on the name, then
/// returned a root nothing reclaimed (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`,
/// `PR7-SCRATCH-FIXTURE-LEAK`). A thread id distinguishes two fixtures inside
/// one process and nothing else: a second process, or a second run of this one
/// under a pid Windows recycled, reaches the same name. `acquire` refuses an
/// occupied root rather than emptying it, keys on a ULID no recycled pid can
/// supply, and reclaims on drop.
///
/// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at the
/// end of that statement and deletes the fixture.
pub(super) fn scratch(tag: &str) -> ScratchTree {
    let parent = std::env::temp_dir();
    match crate::rundir::scratch_tree::acquire(&parent, tag) {
        Ok(tree) => tree,
        Err(refusal) => panic!(
            "a scratch tree for `{tag}` under {}: {refusal:?}",
            parent.display()
        ),
    }
}
