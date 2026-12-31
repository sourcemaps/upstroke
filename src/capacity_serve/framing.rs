//! Pure bounded line framing, carry-over buffering, and timeout deadline
//! computation for `upstroke capacity serve` connections (DESIGN.md §27).

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::capacity::protocol;

pub(super) const MAX_FRAME_BYTES: usize = protocol::MAX_LINE_BYTES + 1;

pub(super) const DEFAULT_READ_LINE_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) const DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) const DEFAULT_IDLE_POLL_SLICE: Duration = Duration::from_millis(200);

pub(super) enum LineRead {
    Line(Vec<u8>),
    Overlong(Vec<u8>),
    CloseSilently,
}

enum ConsumeState {
    NeedMore,
    Complete,
    Overlong,
}

#[derive(Clone, Copy)]
pub(super) struct ReadTimeouts {
    pub(super) line: Duration,
    pub(super) idle_poll_slice: Duration,
}

fn consume_into_line(src: &[u8], buf: &mut Vec<u8>, leftover: &mut Vec<u8>) -> ConsumeState {
    let remaining = MAX_FRAME_BYTES.saturating_sub(buf.len());
    if remaining == 0 {
        return ConsumeState::Overlong;
    }
    let take_max = src.len().min(remaining);
    let window = src.get(..take_max).unwrap_or_default();
    if let Some(lf_pos) = window.iter().position(|&byte| byte == b'\n') {
        let upto_lf = window.get(..=lf_pos).unwrap_or_default();
        buf.extend_from_slice(upto_lf);
        if let Some(rest) = src.get(lf_pos + 1..) {
            leftover.extend_from_slice(rest);
        }
        return ConsumeState::Complete;
    }
    buf.extend_from_slice(window);
    if buf.len() >= MAX_FRAME_BYTES {
        return ConsumeState::Overlong;
    }
    ConsumeState::NeedMore
}

pub(super) fn read_bounded_line_with<S>(
    source: &mut S,
    mut set_read_timeout: impl FnMut(&mut S, Duration) -> std::io::Result<()>,
    mut read_chunk: impl FnMut(&mut S, &mut [u8]) -> std::io::Result<usize>,
    pending: &mut Vec<u8>,
    shutting_down: &AtomicBool,
    timeouts: ReadTimeouts,
) -> LineRead {
    let mut buf = Vec::new();
    if !pending.is_empty() {
        let carried = std::mem::take(pending);
        match consume_into_line(&carried, &mut buf, pending) {
            ConsumeState::Complete => {
                buf.pop();
                return LineRead::Line(buf);
            }
            ConsumeState::Overlong => return LineRead::Overlong(buf),
            ConsumeState::NeedMore => {}
        }
    }

    let mut deadline = if buf.is_empty() {
        None
    } else {
        Some(crate::capacity_serve::monotonic_now() + timeouts.line)
    };
    let mut chunk = [0_u8; 8_192];
    let mut applied_timeout: Option<Duration> = None;

    loop {
        let desired_timeout = match deadline {
            None => {
                if shutting_down.load(Ordering::Acquire) {
                    return LineRead::CloseSilently;
                }
                timeouts.idle_poll_slice
            }
            Some(end) => {
                let now = crate::capacity_serve::monotonic_now();
                if now >= end {
                    return LineRead::CloseSilently;
                }
                let remaining = end.saturating_duration_since(now);
                remaining
                    .min(timeouts.idle_poll_slice)
                    .max(Duration::from_millis(1))
            }
        };
        if applied_timeout != Some(desired_timeout) {
            if set_read_timeout(source, desired_timeout).is_err() {
                return LineRead::CloseSilently;
            }
            applied_timeout = Some(desired_timeout);
        }

        match read_chunk(source, &mut chunk) {
            Ok(0) => {
                // Clean EOF (`buf.is_empty()`) or EOF without LF (`buf.len() <= MAX_LINE_BYTES`):
                // close silently, log nothing, send nothing (DESIGN.md §27).
                return LineRead::CloseSilently;
            }
            Ok(n) => {
                if deadline.is_none() {
                    deadline = Some(crate::capacity_serve::monotonic_now() + timeouts.line);
                }
                let received = chunk.get(..n).unwrap_or_default();
                match consume_into_line(received, &mut buf, pending) {
                    ConsumeState::Complete => {
                        buf.pop();
                        return LineRead::Line(buf);
                    }
                    ConsumeState::Overlong => return LineRead::Overlong(buf),
                    ConsumeState::NeedMore => {
                        if deadline.is_some_and(|end| crate::capacity_serve::monotonic_now() >= end)
                        {
                            return LineRead::CloseSilently;
                        }
                    }
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                if deadline.is_some_and(|end| crate::capacity_serve::monotonic_now() >= end) {
                    return LineRead::CloseSilently;
                }
                if shutting_down.load(Ordering::Acquire) {
                    return LineRead::CloseSilently;
                }
            }
            Err(_) => return LineRead::CloseSilently,
        }
    }
}
