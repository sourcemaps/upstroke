use std::path::Path;

use crate::error::UpstrokeError;
use crate::events::log::{establish_stable_prefix, first_line_digest};
use crate::rundir::remove_marker;
use crate::topology::fold::FrozenInputs;

use super::super::seams::TopologyHooks;
use super::seams::IntegrationRefs;
use super::steps::{MarkerRemoved, RunStartedDurable, Started};
use super::{Disposition, Prefix, Refused};

/// The append-error protocol's three answers.
///
/// `coordinator_integration.append_error_protocol`: reopen through
/// `Event.OpenLog` (torn-tail normalization), establish the stable-prefix
/// barrier — the surviving prefix successfully synced, reread stable, and
/// checked-replayed from those same bytes — and end reporting the run as
/// committed, as a retained possibly committed husk, or as undetermined.
///
/// The commit record's digest is compared **here** rather than handed to
/// `establish_stable_prefix` as its `committed_first_line_sha256` argument: that
/// argument makes an absent first line a *barrier failure*, and an absent first
/// line is one of the three answers this protocol has to be able to give.
pub(super) fn append_error_protocol(
    events: &Path,
    private: &Path,
    expected: &str,
    inputs: FrozenInputs,
    warnings: &mut Vec<String>,
    hooks: &mut dyn TopologyHooks,
) -> Disposition {
    let prefix = match establish_stable_prefix(events, inputs, None, warnings, hooks.events()) {
        Ok(prefix) => prefix,
        Err(barrier) => {
            return Disposition::Undetermined {
                step: Some(barrier.step),
                detail: barrier.to_string(),
            };
        }
    };
    match first_line_digest(prefix.bytes()) {
        // P7 has not run, so `.creating` is still there for the resume to
        // repair.
        Some(actual) if actual == expected => Disposition::Committed { stale_marker: true },
        None => Disposition::RetainedPossiblyCommittedHusk {
            locator: private.to_path_buf(),
        },
        Some(actual) => Disposition::Undetermined {
            step: None,
            detail: format!(
                "the proven prefix's committed first line digests {actual}, and the private \
                 commit record says {expected}: this log's first line is not the one this process \
                 was appending"
            ),
        },
    }
}

/// P7 — `RunDir.RemoveMarker`, once `run_started` is durable.
pub(super) fn p7_remove_marker(
    p6: RunStartedDurable,
    hooks: &mut dyn TopologyHooks,
) -> Result<MarkerRemoved, Refused> {
    let public = p6.facts().paths().public.clone();
    let run_id = p6.facts().checked().run_id().to_owned();
    if let Err(error) = remove_marker(&public, hooks.rundir()) {
        // The run exists. Nothing is deleted, and the stale marker is repaired
        // by the next census with the lock free, or by the owner on resume.
        return Err(Refused {
            reached: Prefix::P6,
            // P7 is the step that just failed, so the marker it was removing is
            // still on disk.
            disposition: Box::new(Disposition::Committed { stale_marker: true }),
            error: Box::new(error),
            run_id,
        });
    }
    Ok(MarkerRemoved::new(p6))
}

/// P8 — `Ref.CreateIntegration`, zero-old, at the recorded base.
///
/// `resume_action`: "P7/P8: create the ref zero-old at the recorded base if
/// absent; if present == base continue (**no spend repeats**)". A ref at any
/// other SHA, a symbolic ref, and a ref checked out in some worktree all refuse
/// — and refuse *after* `run_started`, because O15 puts the ref after the event
/// and a run that exists is not un-created by a ref that cannot be published.
pub(super) fn p8_create_integration_ref(
    p7: MarkerRemoved,
    hooks: &mut dyn TopologyHooks,
    refs: &dyn IntegrationRefs,
) -> Result<Started, Refused> {
    let refname = p7.record().integration_ref.0.clone();
    let base = p7.record().base_sha.0.clone();
    match ensure_integration_ref(refs, hooks.effects(), &refname, &base) {
        Ok(()) => Ok(Started::new(p7)),
        Err(error) => Err(Refused {
            reached: Prefix::P7,
            // P7 returned, so the marker is **gone**: this is the one committed
            // disposition with nothing stale left for a resume to repair.
            disposition: Box::new(Disposition::Committed {
                stale_marker: false,
            }),
            error: Box::new(error),
            run_id: p7.facts().checked().run_id().to_owned(),
        }),
    }
}

/// The integration ref at `base`, created if absent and adopted if already
/// there — the body of P8 **and** of the P7/P8 recovery step.
///
/// One function because `resume_action` gives both the same sentence, and two
/// implementations of "if present == base continue" are two places for a run
/// that was killed between P6 and P8 to be treated differently from one that
/// was not.
///
/// **Both callers exist.** P8 is one; the other is
/// [`super::super::recover::ensure_recorded_integration_ref`], which is the P7/P8
/// recovery step and supplies `run_started(4).integration_ref` and
/// `run_started(4).base_sha` from the authenticated record. So the sentence
/// above is a claim about a step a resume performs, and
/// [`Disposition::Committed`]'s report promises exactly that action —
/// `create::tests::the_p8_report_promises_exactly_the_resume_action_the_resume_performs`
/// keeps the two in correspondence in both directions.
///
/// # Errors
///
/// [`UpstrokeError::Refused`] when `base` is not a full hexadecimal object id
/// or is the null id (`workspace_manager::Refusal::MalformedObjectId`,
/// `NullNew`), checked here before anything is read so that a ref already at
/// the null id is not adopted as "already there"; when the ref is symbolic,
/// checked out, or at any SHA other than `base`; a Git error from the creation.
pub fn ensure_integration_ref(
    refs: &dyn IntegrationRefs,
    hooks: &mut dyn crate::workspace_manager::EffectHooks,
    refname: &str,
    base: &str,
) -> Result<(), UpstrokeError> {
    crate::workspace_manager::refuse_new(refname, base)?;
    refs.assert_publishable(refname)?;
    match refs.direct_target(refname)? {
        None => refs.create_zero_old(hooks, refname, base),
        // Already there, at the recorded base: continue. Creating it again
        // would fail zero-old, and re-pointing it would repeat a spend.
        Some(at) if at == base => Ok(()),
        Some(at) => Err(UpstrokeError::Refused {
            message: format!(
                "the integration ref `{refname}` is at {at} and this run records its base as \
                 {base}. A ref that already names another commit belongs to something else; it is \
                 never moved to make room for a run"
            ),
        }),
    }
}
