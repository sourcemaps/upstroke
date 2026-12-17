use std::path::{Path, PathBuf};

use crate::rundir::{RepoKey, RetainReason, RunDirClass, UnboundShape};
use crate::runner::container::GitView;
use crate::runner::container::census::CensusComplete;
use crate::runner::container::runtime::{ContainerRuntime, OwnerLiveness};

pub struct CensusInputs<'a> {
    pub repo_root: &'a Path,
    pub repo_key: &'a RepoKey,
    pub authorized_root: &'a Path,
    pub incarnation: &'a str,
    pub runtime: &'a dyn ContainerRuntime,
    pub liveness: &'a dyn OwnerLiveness,
    pub view: &'a dyn GitView,
}

impl std::fmt::Debug for CensusInputs<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CensusInputs")
            .field("repo_root", &self.repo_root)
            .field("repo_key", &self.repo_key)
            .field("authorized_root", &self.authorized_root)
            .field("incarnation", &self.incarnation)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailedStep {
    PublicHalf,
    PrivateHalf,
    PublicHalfAfterPrivate,
    StaleMarker,
}

impl FailedStep {
    pub const ALL: &'static [Self] = &[
        Self::PublicHalf,
        Self::PrivateHalf,
        Self::PublicHalfAfterPrivate,
        Self::StaleMarker,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::PublicHalf => "public-half",
            Self::PrivateHalf => "private-half",
            Self::PublicHalfAfterPrivate => "public-half-after-private",
            Self::StaleMarker => "stale-marker",
        }
    }

    #[must_use]
    pub const fn what_failed(self) -> &'static str {
        match self {
            Self::PublicHalf => {
                "the public half could not be reclaimed; no private half existed by ordering, so \
                 nothing private is at risk"
            }
            Self::PrivateHalf => {
                "the private half could not be removed, so the public directory was left in place \
                 with its marker — `.creating` is that private half's only locator, and removing \
                 it would orphan a directory no census, no `status` and no deferred \
                 `upstroke runs prune` could ever reach again"
            }
            Self::PublicHalfAfterPrivate => {
                "the private half went through the proof-token funnel and the public directory \
                 could not be removed after it, so a husk whose marker names an absent target is \
                 left, which the next census reclaims public-only"
            }
            Self::StaleMarker => {
                "the stale `.creating` marker could not be removed; the run itself is untouched \
                 and the marker is residue the next census repairs"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunDirOutcome {
    ReclaimedPublicOnly(UnboundShape),
    ReclaimedBothHalves,
    Retained(RetainReason),
    RepairedStaleMarker,
    Committed,
    Skipped,
    Unreclaimable {
        step: FailedStep,
        detail: String,
    },
    RootRetained {
        root: Option<PathBuf>,
        detail: String,
    },
}

impl RunDirOutcome {
    pub const KINDS: &'static [&'static str] = &[
        "reclaimed-public-only",
        "reclaimed-both-halves",
        "retained",
        "repaired-stale-marker",
        "committed",
        "skipped",
        "unreclaimable",
        "root-retained",
    ];

    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::ReclaimedPublicOnly(_) => "reclaimed-public-only",
            Self::ReclaimedBothHalves => "reclaimed-both-halves",
            Self::Retained(_) => "retained",
            Self::RepairedStaleMarker => "repaired-stale-marker",
            Self::Committed => "committed",
            Self::Skipped => "skipped",
            Self::Unreclaimable { .. } => "unreclaimable",
            Self::RootRetained { .. } => "root-retained",
        }
    }

    #[must_use]
    pub const fn reclaimed_anything(&self) -> bool {
        matches!(
            self,
            Self::ReclaimedPublicOnly(_)
                | Self::ReclaimedBothHalves
                | Self::Unreclaimable {
                    step: FailedStep::PublicHalfAfterPrivate,
                    ..
                }
        )
    }

    #[must_use]
    pub const fn deleted_a_private_half(&self) -> bool {
        matches!(
            self,
            Self::ReclaimedBothHalves
                | Self::Unreclaimable {
                    step: FailedStep::PublicHalfAfterPrivate,
                    ..
                }
        )
    }

    #[must_use]
    pub const fn may_have_deleted_a_private_half(&self) -> bool {
        matches!(
            self,
            Self::ReclaimedBothHalves
                | Self::Unreclaimable {
                    step: FailedStep::PrivateHalf | FailedStep::PublicHalfAfterPrivate,
                    ..
                }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunDirEntry {
    pub run_id: String,
    pub public: PathBuf,
    pub locator: Option<PathBuf>,
    pub class: RunDirClass,
    pub outcome: RunDirOutcome,
}

impl RunDirEntry {
    #[must_use]
    pub const fn retain_reason(&self) -> Option<&RetainReason> {
        match &self.outcome {
            RunDirOutcome::Retained(reason) => Some(reason),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_possibly_committed(&self) -> bool {
        matches!(
            self.outcome,
            RunDirOutcome::Retained(RetainReason::PossiblyCommitted)
        )
    }

    #[must_use]
    pub fn describe(&self) -> String {
        let what = match &self.outcome {
            RunDirOutcome::ReclaimedPublicOnly(shape) => format!(
                "reclaimed the public half alone ({})",
                match shape {
                    UnboundShape::Bare => "a bare directory",
                    UnboundShape::StagedMarkerOnly => "only a staged marker",
                    UnboundShape::TargetAbsent => "its recorded private half is gone",
                }
            ),
            RunDirOutcome::ReclaimedBothHalves => {
                "reclaimed the private half under the ownership proof, then the public \
                 directory with the marker last"
                    .to_owned()
            }
            RunDirOutcome::Retained(reason) => {
                format!("retained, nothing deleted: {reason}")
            }
            RunDirOutcome::RepairedStaleMarker => {
                "a committed run: removed its stale `.creating` marker".to_owned()
            }
            RunDirOutcome::Committed => "a committed run: nothing to do".to_owned(),
            RunDirOutcome::Skipped => {
                "skipped: its `run.lock` is held by a live process".to_owned()
            }
            RunDirOutcome::Unreclaimable { step, detail } => format!(
                "retained with the error recorded, and the census carried on: {} ({detail})",
                step.what_failed()
            ),
            RunDirOutcome::RootRetained { root, detail } => format!(
                "retained, nothing deleted: {} ({detail}). A census deletes no execution root, \
                 because a husk's proof authenticates its two halves and not who made a directory \
                 at its root's path, so the husk stays as that root's locator",
                root.as_ref().map_or_else(
                    || "where this run's execution root would be cannot be told".to_owned(),
                    |root| format!(
                        "this run's execution-root path {} is occupied",
                        root.display()
                    )
                )
            ),
        };
        match &self.locator {
            Some(locator) => format!(
                "{} at {}: {what} (private locator {})",
                self.run_id,
                self.public.display(),
                locator.display()
            ),
            None => format!("{} at {}: {what}", self.run_id, self.public.display()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunDirCensusReport {
    pub(super) entries: Vec<RunDirEntry>,
}

impl RunDirCensusReport {
    #[must_use]
    pub fn entries(&self) -> &[RunDirEntry] {
        &self.entries
    }

    #[must_use]
    pub fn of(&self, run_id: &str) -> Option<&RunDirEntry> {
        self.entries.iter().find(|entry| entry.run_id == run_id)
    }

    #[must_use]
    pub fn reclaimed(&self) -> Vec<&RunDirEntry> {
        self.with(|outcome| outcome.reclaimed_anything())
    }

    #[must_use]
    pub fn repaired(&self) -> Vec<&RunDirEntry> {
        self.with(|outcome| matches!(outcome, RunDirOutcome::RepairedStaleMarker))
    }

    #[must_use]
    pub fn retained(&self) -> Vec<&RunDirEntry> {
        self.with(|outcome| matches!(outcome, RunDirOutcome::Retained(_)))
    }

    #[must_use]
    pub fn possibly_committed(&self) -> Vec<&RunDirEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.is_possibly_committed())
            .collect()
    }

    #[must_use]
    pub fn skipped(&self) -> Vec<&RunDirEntry> {
        self.with(|outcome| matches!(outcome, RunDirOutcome::Skipped))
    }

    #[must_use]
    pub fn unreclaimable(&self) -> Vec<&RunDirEntry> {
        self.with(|outcome| matches!(outcome, RunDirOutcome::Unreclaimable { .. }))
    }

    fn with(&self, keep: impl Fn(&RunDirOutcome) -> bool) -> Vec<&RunDirEntry> {
        self.entries
            .iter()
            .filter(|entry| keep(&entry.outcome))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupCensus {
    pub(super) containers: CensusComplete,
    pub(super) run_dirs: RunDirCensusReport,
}

impl StartupCensus {
    #[must_use]
    pub const fn containers(&self) -> &CensusComplete {
        &self.containers
    }

    #[must_use]
    pub const fn run_dirs(&self) -> &RunDirCensusReport {
        &self.run_dirs
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn into_parts(self) -> (CensusComplete, RunDirCensusReport) {
        (self.containers, self.run_dirs)
    }
}
