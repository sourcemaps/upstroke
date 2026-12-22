#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::Path;

use crate::error::UpstrokeError;
use crate::{events, rundir};

pub(super) fn begin_snapshot(
    public: &Path,
    run_id: &str,
    path: &Path,
) -> Result<Vec<u8>, UpstrokeError> {
    begin_snapshot_with(
        run_id,
        || rundir::is_running(public),
        || events::read_bytes(path),
    )
}

pub(super) fn begin_snapshot_with(
    run_id: &str,
    mut is_running: impl FnMut() -> bool,
    mut read: impl FnMut() -> Result<Vec<u8>, UpstrokeError>,
) -> Result<Vec<u8>, UpstrokeError> {
    if is_running() {
        return Err(live_refusal(run_id));
    }
    let text = read()?;
    if is_running() {
        return Err(live_refusal(run_id));
    }
    Ok(text)
}

pub(super) fn finish_snapshot(
    public: &Path,
    run_id: &str,
    path: &Path,
    original: &[u8],
) -> Result<(), UpstrokeError> {
    finish_snapshot_with(
        run_id,
        original,
        || rundir::is_running(public),
        || events::read_bytes(path),
    )
}

pub(super) fn finish_snapshot_with(
    run_id: &str,
    original: &[u8],
    mut is_running: impl FnMut() -> bool,
    mut read: impl FnMut() -> Result<Vec<u8>, UpstrokeError>,
) -> Result<(), UpstrokeError> {
    let current = read()?;
    if is_running() {
        return Err(live_refusal(run_id));
    }
    if current != original {
        return Err(UpstrokeError::Refused {
            message: format!(
                "run `{run_id}` changed while its decision snapshot was being read; retry once the run is settled"
            ),
        });
    }
    Ok(())
}

fn live_refusal(run_id: &str) -> UpstrokeError {
    UpstrokeError::Refused {
        message: format!(
            "run `{run_id}` is live and its decision dataset is still moving; wait for it to finish or stop it before exporting"
        ),
    }
}
