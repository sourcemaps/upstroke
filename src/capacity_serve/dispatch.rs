//! Pure ledger step dispatch, torn-tail log replay preparation, and serve
//! exit-outcome resolution for `upstroke capacity serve` (DESIGN.md §13, §27).

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::path::{Path, PathBuf};

use super::log_codec;
use crate::capacity::handler::{Ledger, Listed, Record};
use crate::capacity::protocol::Time;
use crate::error::UpstrokeError;
use crate::util::terminal::one_line;

pub(super) struct TornTail {
    pub(super) keep_bytes: usize,
    pub(super) discarded_bytes: usize,
}

pub(super) fn split_torn_tail(bytes: &[u8]) -> (&[u8], Option<TornTail>) {
    if !bytes.is_empty() && bytes.last() != Some(&b'\n') {
        let keep = bytes
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |index| index + 1);
        let discarded = bytes.len().saturating_sub(keep);
        (
            bytes.get(..keep).unwrap_or_default(),
            Some(TornTail {
                keep_bytes: keep,
                discarded_bytes: discarded,
            }),
        )
    } else {
        (bytes, None)
    }
}

pub(super) fn keep_bytes_u64(log_path: &Path, keep: usize) -> Result<u64, UpstrokeError> {
    u64::try_from(keep).map_err(|_| UpstrokeError::EventLog {
        path: log_path.to_path_buf(),
        message: "capacity serve log length overflows u64".to_owned(),
    })
}

pub(super) fn replay_complete_prefix(
    log_path: &Path,
    complete_prefix: &[u8],
) -> Result<Ledger, UpstrokeError> {
    let records =
        log_codec::decode_log_lines(complete_prefix).map_err(|error| UpstrokeError::EventLog {
            path: log_path.to_path_buf(),
            message: format!("corrupt capacity serve log: {error}"),
        })?;
    Ledger::replay(&records).map_err(|error| UpstrokeError::EventLog {
        path: log_path.to_path_buf(),
        message: format!("capacity serve log replay refused: {error}"),
    })
}

pub(super) fn format_torn_tail_warning(log_path: &Path, discarded: usize) -> String {
    one_line(format!(
        "truncated torn trailing line ({discarded} byte(s)) from capacity serve log {}",
        log_path.display(),
    ))
}

pub(super) enum StepError {
    ClockOutOfRange,
    ApplyRefused,
    Persist(UpstrokeError),
}

impl StepError {
    pub(super) fn into_upstroke_error(self, log_path: &Path) -> UpstrokeError {
        match self {
            Self::ClockOutOfRange => UpstrokeError::Refused {
                message: "system clock is outside the capacity protocol representable range \
                          (1970-01-01T00:00:00Z..=9999-12-31T23:59:59Z)"
                    .to_owned(),
            },
            Self::ApplyRefused => UpstrokeError::EventLog {
                path: log_path.to_path_buf(),
                message: "capacity serve ledger refused to apply its own decision".to_owned(),
            },
            Self::Persist(err) => err,
        }
    }
}

pub(super) fn step_ledger(
    line: &[u8],
    unix_now: u64,
    pools: &[Listed],
    ledger: &mut Ledger,
    persist: impl FnOnce(&Record) -> Result<(), UpstrokeError>,
) -> Result<String, StepError> {
    let Some(now) = Time::from_unix(unix_now) else {
        return Err(StepError::ClockOutOfRange);
    };
    let record = ledger.decide(line, now, pools);
    if ledger.apply(&record).is_err() {
        return Err(StepError::ApplyRefused);
    }
    persist(&record).map_err(StepError::Persist)?;
    Ok(record.line())
}

pub(super) fn finalize_serve_outcome(
    log_path: PathBuf,
    fatal_error: Option<UpstrokeError>,
    poll_error: Option<UpstrokeError>,
    worker_panicked: bool,
) -> Result<(), UpstrokeError> {
    if let Some(err) = fatal_error {
        return Err(err);
    }
    if let Some(err) = poll_error {
        return Err(err);
    }
    if worker_panicked {
        return Err(UpstrokeError::EventLog {
            path: log_path,
            message: "a capacity serve connection worker panicked".to_owned(),
        });
    }
    Ok(())
}
