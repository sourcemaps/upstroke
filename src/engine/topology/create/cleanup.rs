//! What a stopped schema-4 run creation left behind, and the one deletion
//! boundary (`stat_after_error`).

use std::path::PathBuf;

use crate::error::UpstrokeError;
use crate::events::log::BarrierStep;
use crate::rundir::{
    CommitRecordPresence, PrivateHalfOwnership, RetainReason, UnboundShape,
    commit_record_after_error, prove_private_half_ownership, remove_private_husk,
    remove_public_husk, remove_unbound_husk,
};

use super::super::seams::TopologyHooks;
use super::root::{RootSettled, UnpublishedRoot, settle_unpublished_root};
use super::{Aborted, Prefix, RootClaim};

/// What the creator left on disk, and what it tells the operator.
///
/// The trichotomy T-RUNSTART's `resume_action` names, plus the append-error
/// protocol's three answers. Every variant that does not say "removed" deletes
/// neither half of the run directory.
#[derive(Debug)]
pub enum Disposition {
    /// `RunDir.CreatePublicDir` itself failed: no run directory came to exist.
    NothingCreated,
    /// Nothing private was bound, so the public half alone was reclaimed.
    PublicHalfRemoved(UnboundShape),
    /// The ownership proof held and no commit record existed: the private half
    /// through the proof-token funnel, then the public directory with the marker
    /// last.
    BothHalvesRemoved { private: PathBuf },
    /// The ownership proof held and `RunDir.RemovePrivateHusk` returned an
    /// error, so **the public half was deliberately left where it is**.
    ///
    /// Distinct from [`Self::Retained`] because nothing about it was observed:
    /// the owner record is present (the proof that minted the spent token read
    /// it), the retention is a consequence of a failed removal rather than of an
    /// unprovable shape, and a removal was attempted.
    PrivateHalfRemovalFailed {
        /// The private half the spent token named.
        private: PathBuf,
        /// The public husk, marker and all, still on disk.
        public: PathBuf,
        /// The removal error, as the operator sees it.
        detail: String,
    },
    /// Retained and reported, neither half deleted. P3a is this, and so is
    /// every unprovable shape. An execution root this creator claimed was
    /// settled first, so it may be gone.
    Retained {
        reason: RetainReason,
        locator: PathBuf,
    },
    /// `committed.json` exists, or the filesystem would not say: retained,
    /// possibly committed, nothing deleted.
    PossiblyCommitted {
        locator: PathBuf,
        /// Set when the stat could not answer at all.
        undecidable: Option<String>,
    },
    /// The append-error protocol's proven prefix contains the committed first
    /// line: the run exists and is resumable. Also what a P7 or P8 failure
    /// reports.
    Committed {
        /// Whether `.creating` is still on disk.
        ///
        /// True at P5b and at P6, where nothing has removed it yet. **False at
        /// P7**, which is the step that removes it — so a P8 failure has no
        /// stale marker for a resume to repair, and the sentence must not
        /// promise one.
        stale_marker: bool,
    },
    /// The proven prefix does not contain it: a retained, possibly committed
    /// husk that the deferred prune removes.
    RetainedPossiblyCommittedHusk { locator: PathBuf },
    /// The execution root this creator claimed at P3c could not be settled, so
    /// nothing was deleted: the public run directory stays with whatever marker
    /// is in it, and so does the private half with its owner record when the
    /// proof found one. The marker locates the root, through the run it names;
    /// the husk's proof authenticates the run's two halves, not who made the
    /// root — that was this creator's exclusive claim, which ends with this
    /// process.
    ExecutionRootRetained {
        /// The root: still on disk, or a path whose state cannot be read.
        root: PathBuf,
        /// The public run directory, kept.
        public: PathBuf,
        /// The private half, kept with the public one; `None` when no private
        /// half was bound to the public directory any more
        /// ([`PrivateHalfOwnership::NothingBound`]).
        locator: Option<PathBuf>,
        /// Why the root could not be settled.
        detail: String,
    },
    /// The barrier's sync failed, the reread was unstable, or the replay
    /// refused: undetermined and retained, nothing deleted.
    Undetermined {
        step: Option<BarrierStep>,
        detail: String,
    },
}

impl Disposition {
    /// Whether a reclaim this creator drove **completed**: the private half went
    /// through the proof-token funnel, or nothing private was bound and the
    /// public half alone was reclaimed.
    ///
    /// **Alethic**, and [`Self::PrivateHalfRemovalFailed`] answers `false` for
    /// that reason. It used to answer `true`, which gave it the identical pair
    /// of answers to [`Self::PublicHalfRemoved`] — `(true, false)` — for the
    /// opposite tree: on that arm the public half is gone and nothing private
    /// ever existed, on this one the public half is **deliberately still on
    /// disk** and the private half is in a state nobody observed. A caller
    /// reading both concluded "the public half went", which is exactly wrong.
    ///
    /// Mixing an epistemic reading into one of two sibling predicates is what
    /// made the arms indistinguishable, so both siblings are alethic and
    /// [`Self::may_have_removed_the_private_half`] carries what this arm
    /// actually knows.
    #[must_use]
    pub const fn removed_anything(&self) -> bool {
        matches!(
            self,
            Self::PublicHalfRemoved(_) | Self::BothHalvesRemoved { .. }
        )
    }

    /// Whether the private half is **known** to have been removed.
    ///
    /// [`Self::PrivateHalfRemovalFailed`] answers `false`: a failed removal's
    /// outcome is not decided by its error, so nothing here may claim the half
    /// is gone.
    #[must_use]
    pub const fn removed_the_private_half(&self) -> bool {
        matches!(self, Self::BothHalvesRemoved { .. })
    }

    /// Whether the private half **may** have been removed, in whole or in part.
    ///
    /// The epistemic sibling of [`Self::removed_the_private_half`], and the one
    /// question [`Self::PrivateHalfRemovalFailed`] can answer `true` to.
    /// `remove_dir_all` is not atomic and its error is the same value whether it
    /// removed nothing, every child, or the whole tree and then failed on the
    /// way out — so "is the private half gone" and "is there residue nobody
    /// observed" are two questions, and this is the second one. No arm that left
    /// the tree untouched answers `true` here, which is what separates this arm
    /// from [`Self::Retained`] and [`Self::PossiblyCommitted`].
    #[must_use]
    pub const fn may_have_removed_the_private_half(&self) -> bool {
        matches!(
            self,
            Self::BothHalvesRemoved { .. } | Self::PrivateHalfRemovalFailed { .. }
        )
    }

    /// The operator-facing sentence.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::NothingCreated => "no run directory was created".to_owned(),
            Self::PublicHalfRemoved(shape) => format!(
                "the public run directory was reclaimed ({}); no private half existed by ordering",
                match shape {
                    UnboundShape::Bare => "bare",
                    UnboundShape::StagedMarkerOnly => "only a staged marker",
                    UnboundShape::TargetAbsent => "its recorded private half was never created",
                }
            ),
            Self::BothHalvesRemoved { private } => format!(
                "both halves were reclaimed by the creating process, which held both locks and \
                 knew the run never committed: the private half at {} through the proof-token \
                 funnel, then the public directory with the marker last",
                private.display()
            ),
            Self::PrivateHalfRemovalFailed {
                private,
                public,
                detail,
            } => format!(
                "the private half at {} could not be removed ({detail}), so the public directory \
                 at {} was left in place with its marker: `.creating` is that private half's only \
                 locator, and removing it would orphan a directory no census, no `status` and no \
                 deferred `upstroke runs prune` could ever reach again. A removal that returns an \
                 error decides nothing, so the next census finishes whichever of three shapes is \
                 there: it reclaims the pair if the private half is still whole, the public husk \
                 alone if the private half is gone, and — if the removal emptied the private \
                 directory without removing the directory itself — it reports the pair as \
                 retained and deletes neither half",
                private.display(),
                public.display()
            ),
            Self::Retained { reason, locator } => format!(
                "both halves are retained and reported, and neither half was deleted: {reason}. The \
                 private half is at {}; the deferred `upstroke runs prune` is the only path that \
                 removes it",
                locator.display()
            ),
            Self::PossiblyCommitted {
                locator,
                undecidable,
            } => match undecidable {
                Some(detail) => format!(
                    "the private commit record at {} could not be stat-ed ({detail}), so this run \
                     is treated as possibly committed and nothing was deleted",
                    locator.display()
                ),
                None => format!(
                    "the private commit record at {} exists, so this run may have committed and \
                     nothing was deleted",
                    locator.display()
                ),
            },
            Self::Committed { stale_marker: true } => {
                "the run exists and is resumable; its stale marker is repaired by the resume"
                    .to_owned()
            }
            Self::Committed {
                stale_marker: false,
            } => "the run exists and is resumable; P7 already removed its `.creating`, so a \
                  resume has nothing there to repair. Its integration ref is what P8 did not \
                  establish, and the resume creates the integration ref zero-old at the recorded \
                  base — the same `ensure_integration_ref` P8 calls, so a ref already sitting at \
                  that base is adopted rather than created a second time"
                .to_owned(),
            Self::RetainedPossiblyCommittedHusk { locator } => format!(
                "the proven prefix has no committed first line, so this is a retained, possibly \
                 committed husk with its private half at {}; nothing was deleted",
                locator.display()
            ),
            Self::ExecutionRootRetained {
                root,
                public,
                locator,
                detail,
            } => {
                let kept = match locator {
                    Some(private) => format!(
                        "the public run directory at {} with its `.creating` marker and the \
                         private half at {} with its owner record are kept. The marker is what \
                         locates that root, through the run it names, and the two records \
                         authenticate the run, not who made the root: that was this run's \
                         exclusive claim",
                        public.display(),
                        private.display()
                    ),
                    None => format!(
                        "the public run directory at {} is kept with whatever marker is still in \
                         it. No private half was bound to it any more, so nothing authenticates \
                         the run, and only this run's exclusive claim, which ends with it, made \
                         the root its own",
                        public.display()
                    ),
                };
                format!(
                    "the execution root {} this run claimed could not be settled ({detail}), so \
                     nothing was deleted: {kept}. A census reports the husk and deletes no \
                     execution root; the deferred `upstroke runs prune` is the only path that \
                     removes a retained husk",
                    root.display()
                )
            }
            Self::Undetermined { step, detail } => format!(
                "the outcome is undetermined and the run is retained as possibly committed{}: \
                 {detail}. Nothing was deleted; the next write command establishes the barrier \
                 before acting",
                step.map_or_else(String::new, |step| format!(" at {step}"))
            ),
        }
    }
}

/// A creation that stopped, with everything the operator needs.
#[derive(Debug)]
pub struct Refused {
    /// The last prefix that completed.
    pub reached: Prefix,
    /// What is on disk now.
    ///
    /// Boxed, with [`Self::error`], so `Result<Started, Refused>` stays small:
    /// the `Ok` arm is what a run returns and the `Err` arm is cold, and
    /// `clippy::result_large_err` is right that the cold arm should not widen
    /// every frame of the hot one.
    pub disposition: Box<Disposition>,
    /// Why the sequence stopped.
    pub error: Box<UpstrokeError>,
    /// The run id, so the report names it even when the directory is gone.
    pub run_id: String,
}

impl Refused {
    /// The one error the write command ends with.
    #[must_use]
    pub fn into_error(self) -> UpstrokeError {
        UpstrokeError::Refused {
            message: format!(
                "creating run `{}` stopped at {}: {}. {}",
                self.run_id,
                self.reached.name(),
                self.error,
                self.disposition.describe()
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// The one cleanup call
// ---------------------------------------------------------------------------

/// The creator's cleanup: stat fail-closed, prove, and spend the token, **in one
/// call**.
///
/// `run_creation`'s deletion boundary, in the order it states it:
///
/// > creator cleanup on a returned error obeys the one deletion boundary: while
/// > `<private>/committed.json` does not exist … the creating process, which
/// > knows the run never committed and holds both locks, removes the probe
/// > containers, the private half, and the public directory (best-effort …);
/// > from the moment `committed.json` exists … the creator deletes nothing.
///
/// **One function, on purpose.** Stat-ing in one place and proving in another
/// removes a *minting* path but not the stale-*use* sequence: a
/// `CommitRecordPresence::Absent` computed before P5b can still be held in a
/// local across it and spent afterwards. Here the stat, the proof and the spend
/// are three consecutive statements of one call, so no value crosses the
/// boundary and there is nothing to hold stale. The name carries the obligation
/// rather than a comment at the call site.
///
/// **The proof is the existing one.** Every conjunct of
/// [`prove_private_half_ownership`] passes for the creator at P3b–P5: it wrote
/// the marker and the owner record itself, statements apart, with the same run
/// id, repo key, canonical paths, incarnation and runner digest. There is one
/// exception: a repository whose canonical path is not Unicode, or holds
/// U+FFFD. The owner record holds that path as text with U+FFFD, the proof
/// refuses every such text and answers `Retained`, and the creator keeps and
/// reports both halves — and still settles the execution root it claimed,
/// which is its own by its exclusive claim and never by the proof. So the
/// creator needs no second `PrivateHalfProof` constructor — and adding one
/// would cost the field privacy that makes the token unforgeable.
///
/// **The probe containers are not removed here.** `crash_reconstruction` gives
/// them to step (a) of the next write command's census, which reclaims by the
/// private-root label under the incarnation-aware liveness rule and reports each
/// reclaimed container's boundary from its intent. A creator that killed them
/// here would be a second reclaim authority for the same rows, and would have to
/// re-derive the boundary the census already reports.
pub(super) fn stat_after_error<R: UnpublishedRoot + ?Sized>(
    aborted: &mut Aborted,
    root: &R,
    hooks: &mut dyn TopologyHooks,
) -> Disposition {
    if aborted.reached == Prefix::Nothing {
        return Disposition::NothingCreated;
    }
    let private = aborted.paths.private.clone();
    let public = aborted.paths.public.clone();

    // The run lock goes back **through its funnel**, and it goes back before
    // anything else: `run.lock` lives inside the public directory, and on
    // Windows an open handle without `FILE_SHARE_DELETE` refuses that unlink
    // outright. Ahead of the stat rather than after the proof, so that every
    // path out of this function has named `Lock.Release` — the two possibly
    // committed ones included. They are the paths the rationale is *about*: the
    // creating process is ending either way, and a husk whose lock is still
    // held is one the next census **skips** rather than reports, and these are
    // the answers that end in a reported husk.
    if let Some(lock) = aborted.lock.take() {
        lock.release(hooks.rundir());
    }

    // (1) The stat, fail-closed. `Unknown` is not an answer, and it is treated
    // as `Present`, because the cost of being wrong is asymmetric: a retained
    // husk is reported until an operator prunes it, and a deleted committed run
    // is gone.
    match commit_record_after_error(&private) {
        CommitRecordPresence::Present => {
            return Disposition::PossiblyCommitted {
                locator: private,
                undecidable: None,
            };
        }
        CommitRecordPresence::Unknown(detail) => {
            return Disposition::PossiblyCommitted {
                locator: private,
                undecidable: Some(detail),
            };
        }
        CommitRecordPresence::Absent => {}
    }

    // (2) The proof.
    let proof = prove_private_half_ownership(&public, &aborted.repo_key, &aborted.private_root);

    // (3) The spend, in the census's own order: the private half through the
    // token funnel, then the public directory **with the marker last**, so a
    // kill inside the removal leaves a husk the next census completes.
    match proof {
        PrivateHalfOwnership::Proven(token) => {
            // **The execution root goes first, or nothing goes.** A root this
            // creator claimed at P3c is its own by that exclusive claim, and is
            // found afterwards only through the marker that names its run, so
            // it is settled while the marker and the owner record are still
            // here. One it cannot settle keeps them: the token is dropped
            // unspent and the husk is reported and kept.
            if aborted.root == RootClaim::Owned {
                if let RootSettled::Kept(detail) = settle_unpublished_root(root, hooks.effects()) {
                    return Disposition::ExecutionRootRetained {
                        root: root.path().to_path_buf(),
                        public,
                        locator: Some(private),
                        detail,
                    };
                }
            }
            let target = token.target().to_path_buf();
            // **The public half goes only if the private one went.**
            // `remove_public_husk` deletes `<public>` including `.creating`, and
            // that marker is the private half's only locator: the sole
            // production `read_dir` over a runs root is `rundir::run_dir_names`
            // over `<repo>/.upstroke/runs`, nothing enumerates `<R>/runs`, and a
            // private half no marker names is one no census, no `status` and no
            // deferred prune can ever reach again. So a failed private removal
            // returns here rather than falling through — and every shape it can
            // leave is one a later pass can still act on. `remove_dir_all` has
            // three outcomes behind one error value, not two: nothing removed,
            // so the next census proves the pair and reclaims both; everything
            // removed and the error raised on the way out, so the marker names
            // an absent target and the next census reclaims the public husk
            // alone (`TargetAbsent`); and every child removed but not the
            // directory — an unwritable parent, or on Windows a handle on the
            // directory — so the target exists with no `owner.json` in it and
            // the next census **retains the pair and reports it**
            // (`OwnerRecordMissing`), which is the deferred prune's shape rather
            // than a reclaim. Nothing is orphaned in any of the three.
            if let Err(error) = remove_private_husk(token, hooks.rundir()) {
                return Disposition::PrivateHalfRemovalFailed {
                    private: target,
                    public,
                    detail: error.to_string(),
                };
            }
            // Best-effort, as today: a public removal that failed leaves a husk
            // whose marker names an absent target, which the next census
            // reclaims public-only, and it is not a second error to report over
            // the one that stopped the run.
            let _ = remove_public_husk(&public, hooks.rundir());
            Disposition::BothHalvesRemoved { private: target }
        }
        PrivateHalfOwnership::NothingBound(shape) => {
            // No private half is bound any more, but a root this creator
            // claimed at P3c is its own by that claim, never by the husk's
            // proof: it is settled first, as in the proven arm, and one it
            // cannot settle keeps the public directory and whatever marker
            // still names the run.
            if aborted.root == RootClaim::Owned {
                if let RootSettled::Kept(detail) = settle_unpublished_root(root, hooks.effects()) {
                    return Disposition::ExecutionRootRetained {
                        root: root.path().to_path_buf(),
                        public,
                        locator: None,
                        detail,
                    };
                }
            }
            // **Removed by the shape the proof answered**, not by what a fresh
            // listing finds, as the census's `apply` does: for `Bare` and
            // `StagedMarkerOnly` this is one `remove_dir` (after unlinking the
            // staged marker, only while it is still a regular file), which
            // refuses a directory that gained an entry after the proof, so
            // that entry and the directory stay for the next census to
            // classify again. `TargetAbsent` still lists and empties the
            // directory with the marker last.
            //
            // Best-effort, as in the proven arm: every failure leaves a husk
            // the next census classifies and reclaims or reports on its own,
            // and it is not a second error to report over the one that stopped
            // the run.
            let _ = remove_unbound_husk(&public, shape, hooks.rundir());
            Disposition::PublicHalfRemoved(shape)
        }
        // **P3a, and every other unprovable shape: neither half is removed.**
        // Not the private half, which is unprovable, and not the public half
        // either — the marker inside it is the private half's only locator, so
        // removing it would orphan a directory no census, no `status` and no
        // deferred prune could ever reach again.
        //
        // **The root is still settled first, as in the other two arms.** A
        // root this creator claimed at P3c is its own by that exclusive claim,
        // never by the husk's proof, so a proof that cannot authenticate the
        // husk says nothing about the root; and the commit record was found
        // absent a few statements earlier, so the run never committed and the
        // root is no run's. A husk the creator cannot prove — one whose
        // canonical public path is not Unicode, or holds U+FFFD — would
        // otherwise leave the root on disk with no message naming it. One it
        // cannot settle is named, with both halves kept. The one exception is
        // `PossiblyCommitted`: the run may have committed, the root is then the
        // run's, and nothing is touched.
        PrivateHalfOwnership::Retained(reason) => {
            if aborted.root == RootClaim::Owned
                && !matches!(reason, RetainReason::PossiblyCommitted)
            {
                if let RootSettled::Kept(detail) = settle_unpublished_root(root, hooks.effects()) {
                    return Disposition::ExecutionRootRetained {
                        root: root.path().to_path_buf(),
                        public,
                        locator: Some(private),
                        detail,
                    };
                }
            }
            Disposition::Retained {
                reason,
                locator: private,
            }
        }
    }
}
