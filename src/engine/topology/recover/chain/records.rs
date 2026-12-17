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
        let disagreement = |field: &str, recorded: &str, expected: &str| UpstrokeError::Refused {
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
