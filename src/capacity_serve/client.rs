//! Pure client seam, reply correlation rules, and local Protocol v1 CLI
//! request builders for `upstroke capacity serve` (DESIGN.md §13, §18, §27).
//!
//! Performs no I/O, reads no clock or environment, and spawns no processes.
//! Every transport or correlation failure surfaces as [`Unreached`] and is
//! never converted into a handler [`Deny`] or [`protocol::CloseDeny`]. Workers obtain a
//! [`CapacityPermit`] solely through [`correlate_answer`] / [`acquire`], whose
//! single private constructor lives in this module.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::capacity::protocol::{
    self, Answer, Binding, Candidate, Candidates, Close, CloseAnswer, Deny, Grant, Name, Outcome,
    Refusal, Request, Time, Token, TokenCount, TokenUsage, UsdMicros, Wait,
};
use crate::capacity::usage::unix_from_rfc3339;
use crate::error::UpstrokeError;
use crate::util::terminal::one_line;

/// Exact set of five protocol reader refusal codes that may appear on an
/// [`Answer::Deny`] with `work: None` (DESIGN.md §27).
const PROTOCOL_READER_REFUSAL_REASONS: [&str; 5] = [
    "line-too-long",
    "unreadable",
    "unsupported-version",
    "unknown-type",
    "malformed",
];

/// Failure to obtain a correlated Protocol v1 answer from the capacity handler
/// (DESIGN.md §27).
///
/// `Unreached` is distinct from a handler `deny` decision and is never
/// converted into [`Answer::Deny`] or [`CloseAnswer::Deny`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Unreached {
    /// The target socket path failed validation before connecting.
    #[error("invalid capacity handler socket path: {reason}")]
    InvalidSocketPath { reason: String },
    /// No capacity handler was listening at the target socket path.
    #[error("capacity handler is not running at {}", .socket.display())]
    NotRunning { socket: PathBuf },
    /// The socket or its enclosing directory failed local ownership or mode checks.
    #[error("refusing insecure capacity handler socket: {reason}")]
    InsecureSocket { reason: String },
    /// Peer credential verification rejected the connected handler process.
    #[error("capacity handler peer authentication failed: {reason}")]
    PeerAuthFailed { reason: String },
    /// The rendered protocol line exceeded [`protocol::MAX_LINE_BYTES`].
    #[error(
        "encoded capacity protocol request exceeds {} bytes",
        protocol::MAX_LINE_BYTES
    )]
    RequestTooLong,
    /// The connect, write, or read deadline elapsed before a complete reply arrived.
    #[error("capacity handler exchange timed out")]
    TimedOut,
    /// The handler closed the connection without sending any reply bytes.
    #[error("capacity handler closed the connection without sending a reply")]
    NoReply,
    /// The handler closed the connection after sending a partial line without LF.
    #[error("capacity handler sent a truncated or unterminated reply")]
    TruncatedReply,
    /// The reply line was rejected by the Protocol v1 reader.
    #[error("capacity handler reply was refused by the protocol reader: {0}")]
    ProtocolRefused(#[source] Refusal),
    /// A syntactically valid reply did not correlate with the sent request or close.
    #[error("capacity handler reply did not correlate with the request: {reason}")]
    Uncorrelated { reason: String },
    /// An underlying socket I/O error prevented completing the exchange.
    #[error("capacity handler I/O error: {reason}")]
    Io { reason: String },
    /// The current platform does not support the local capacity handler transport.
    #[error("capacity handler local socket client is supported on Unix only")]
    UnsupportedPlatform,
}

/// One-method-per-exchange client seam over Protocol v1 messages (DESIGN.md §27).
pub trait CapacityClient: Send + Sync {
    /// Sends `request` and reads one Protocol v1 [`Answer`].
    ///
    /// # Errors
    ///
    /// Returns [`Unreached`] if the handler could not be reached, closed without
    /// a complete reply, or returned a line the protocol reader refused.
    fn ask(&self, request: &Request) -> Result<Answer, Unreached>;

    /// Sends `close` and reads one Protocol v1 [`CloseAnswer`].
    ///
    /// # Errors
    ///
    /// Returns [`Unreached`] if the handler could not be reached, closed without
    /// a complete reply, or returned a line the protocol reader refused.
    fn close(&self, close: &Close) -> Result<CloseAnswer, Unreached>;
}

/// Function-backed [`CapacityClient`] adapter allowing pure code to receive an
/// injected `ask`/`close` transport without adding new effect boundaries.
pub struct FnClient<FA, FC> {
    ask: FA,
    close: FC,
}

impl<FA, FC> fmt::Debug for FnClient<FA, FC> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FnClient").finish_non_exhaustive()
    }
}

impl<FA, FC> FnClient<FA, FC>
where
    FA: Fn(&Request) -> Result<Answer, Unreached> + Send + Sync,
    FC: Fn(&Close) -> Result<CloseAnswer, Unreached> + Send + Sync,
{
    /// Builds a [`FnClient`] from `ask` and `close` callables.
    #[must_use]
    pub fn new(ask: FA, close: FC) -> Self {
        Self { ask, close }
    }
}

impl<FA, FC> CapacityClient for FnClient<FA, FC>
where
    FA: Fn(&Request) -> Result<Answer, Unreached> + Send + Sync,
    FC: Fn(&Close) -> Result<CloseAnswer, Unreached> + Send + Sync,
{
    fn ask(&self, request: &Request) -> Result<Answer, Unreached> {
        (self.ask)(request)
    }

    fn close(&self, close: &Close) -> Result<CloseAnswer, Unreached> {
        (self.close)(close)
    }
}

/// Correlated grant token authorizing a single worker execution (DESIGN.md §27).
///
/// Its only constructor is private to this module so callers can obtain a
/// `CapacityPermit` solely by correlating a [`Grant`] against its [`Request`]
/// through [`correlate_answer`] or [`acquire`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapacityPermit {
    request: Request,
    candidate: Candidate,
    grant: Grant,
}

impl CapacityPermit {
    fn new(request: Request, candidate: Candidate, grant: Grant) -> Self {
        Self {
            request,
            candidate,
            grant,
        }
    }

    /// Returns the original [`Request`] this permit answers.
    #[must_use]
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// Returns the correlated [`Grant`] issued by the capacity handler.
    #[must_use]
    pub fn grant(&self) -> &Grant {
        &self.grant
    }

    /// Returns the offered [`Candidate`] matching [`Grant::agent`].
    #[must_use]
    pub fn chosen_candidate(&self) -> &Candidate {
        &self.candidate
    }

    /// Returns the granted agent adapter token.
    #[must_use]
    pub fn agent(&self) -> &Token {
        &self.grant.agent
    }

    /// Returns the granted pool and profile binding, or `None` on an unbound grant.
    #[must_use]
    pub fn binding(&self) -> Option<&Binding> {
        self.grant.binding.as_ref()
    }
}

/// Correlated outcome of asking the capacity handler for a [`Request`].
#[expect(
    clippy::large_enum_variant,
    reason = "Granted is the hot-path variant carrying an owned CapacityPermit by value (DESIGN.md §27)"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermitOutcome {
    /// The handler granted one of the offered candidates.
    Granted(CapacityPermit),
    /// The handler deferred the request until a later time.
    Wait(Wait),
    /// The handler denied the request.
    Deny(Deny),
}

/// Verifies that `answer` correlates with `request` and mints a
/// [`CapacityPermit`] on a correlated [`Answer::Grant`].
///
/// # Errors
///
/// Returns [`Unreached::Uncorrelated`] if:
/// - a [`Grant`] names a different `work` token or an `agent` not offered in
///   `request.candidates()`,
/// - a [`Wait`] names a different `work` token, or
/// - a [`Deny`] names a different `work` token, or omits `work` with a reason
///   other than the five protocol reader refusal codes.
pub fn correlate_answer(request: &Request, answer: Answer) -> Result<PermitOutcome, Unreached> {
    match answer {
        Answer::Grant(grant) => {
            if grant.work != *request.work() {
                return Err(Unreached::Uncorrelated {
                    reason: format!(
                        "grant work `{}` does not match requested work `{}`",
                        grant.work.as_str(),
                        request.work().as_str(),
                    ),
                });
            }
            let Some(candidate) = request
                .candidates()
                .iter()
                .find(|candidate| candidate.agent == grant.agent)
            else {
                return Err(Unreached::Uncorrelated {
                    reason: format!(
                        "grant agent `{}` was not offered in candidates for work `{}`",
                        grant.agent.as_str(),
                        request.work().as_str(),
                    ),
                });
            };
            // Clone the borrowed `request` and matched `candidate` into an owned
            // permit snapshot so the permit outlives the request borrow across
            // execution layers.
            Ok(PermitOutcome::Granted(CapacityPermit::new(
                request.clone(),
                candidate.clone(),
                grant,
            )))
        }
        Answer::Wait(wait) => {
            if wait.work != *request.work() {
                return Err(Unreached::Uncorrelated {
                    reason: format!(
                        "wait work `{}` does not match requested work `{}`",
                        wait.work.as_str(),
                        request.work().as_str(),
                    ),
                });
            }
            Ok(PermitOutcome::Wait(wait))
        }
        Answer::Deny(deny) => match deny.work.as_ref() {
            Some(work) if work == request.work() => Ok(PermitOutcome::Deny(deny)),
            Some(other) => Err(Unreached::Uncorrelated {
                reason: format!(
                    "deny work `{}` does not match requested work `{}`",
                    other.as_str(),
                    request.work().as_str(),
                ),
            }),
            None => {
                if PROTOCOL_READER_REFUSAL_REASONS.contains(&deny.reason.as_str()) {
                    Ok(PermitOutcome::Deny(deny))
                } else {
                    Err(Unreached::Uncorrelated {
                        reason: format!(
                            "deny with null work carried non-reader reason `{}` for work `{}`",
                            deny.reason.as_str(),
                            request.work().as_str(),
                        ),
                    })
                }
            }
        },
    }
}

/// Verifies that `answer` correlates with `close`.
///
/// Any valid parsed [`CloseAnswer::Deny`] carries no `work` or `grant` field in
/// Protocol v1 and is therefore always accepted as `Ok(CloseAnswer::Deny(_))`.
///
/// # Errors
///
/// Returns [`Unreached::Uncorrelated`] if a [`CloseAnswer::Closed`] names a
/// different `grant` token than `close.grant()`.
pub fn correlate_close_answer(
    close: &Close,
    answer: CloseAnswer,
) -> Result<CloseAnswer, Unreached> {
    match answer {
        CloseAnswer::Closed(closed) => {
            if closed.grant != *close.grant() {
                return Err(Unreached::Uncorrelated {
                    reason: format!(
                        "closed grant `{}` does not match requested close grant `{}`",
                        closed.grant.as_str(),
                        close.grant().as_str(),
                    ),
                });
            }
            Ok(CloseAnswer::Closed(closed))
        }
        CloseAnswer::Deny(deny) => Ok(CloseAnswer::Deny(deny)),
    }
}

/// Sends `request` through `client` and validates reply correlation.
///
/// # Errors
///
/// Propagates any [`Unreached`] transport or protocol failure from `client`, or
/// returns [`Unreached::Uncorrelated`] if the answer does not correlate with
/// `request`.
pub fn acquire(client: &dyn CapacityClient, request: &Request) -> Result<PermitOutcome, Unreached> {
    let answer = client.ask(request)?;
    correlate_answer(request, answer)
}

/// Sends `close` through `client` and validates reply correlation.
///
/// # Errors
///
/// Propagates any [`Unreached`] transport or protocol failure from `client`, or
/// returns [`Unreached::Uncorrelated`] if a `closed` answer names a different
/// grant than `close`.
pub fn settle(client: &dyn CapacityClient, close: &Close) -> Result<CloseAnswer, Unreached> {
    let answer = client.close(close)?;
    correlate_close_answer(close, answer)
}

/// Resolves the capacity handler socket path in precedence order: explicit
/// `socket`, then `dir.join(SOCKET_FILE_NAME)`, then `default_socket()`.
///
/// # Errors
///
/// Propagates any error returned by `default_socket` when both `socket` and
/// `dir` are `None`.
pub fn resolve_socket_path(
    socket: Option<&Path>,
    dir: Option<&Path>,
    default_socket: impl FnOnce() -> Result<PathBuf, UpstrokeError>,
) -> Result<PathBuf, UpstrokeError> {
    if let Some(socket) = socket {
        return Ok(socket.to_path_buf());
    }
    if let Some(dir) = dir {
        return Ok(dir.join(super::SOCKET_FILE_NAME));
    }
    default_socket()
}

/// One ordered CLI candidate specification from `--candidate` or
/// `--candidate-sha256`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrderedCandidateSpec {
    /// `<AGENT>:<MODEL>` where `<MODEL>` is converted with [`Name::of`].
    Named(String),
    /// `<AGENT>:<SHA256>` where `<SHA256>` is validated with [`Name::from_sha256`].
    Sha256(String),
}

/// Merges `(argv_index, value)` pairs from `--candidate` and
/// `--candidate-sha256` into their original caller-specified order.
#[must_use]
pub fn merge_ordered_candidate_specs(
    named: impl IntoIterator<Item = (usize, String)>,
    sha256: impl IntoIterator<Item = (usize, String)>,
) -> Vec<OrderedCandidateSpec> {
    let mut indexed: Vec<(usize, OrderedCandidateSpec)> = named
        .into_iter()
        .map(|(index, raw)| (index, OrderedCandidateSpec::Named(raw)))
        .chain(
            sha256
                .into_iter()
                .map(|(index, raw)| (index, OrderedCandidateSpec::Sha256(raw))),
        )
        .collect();
    indexed.sort_by_key(|(index, _)| *index);
    indexed.into_iter().map(|(_, spec)| spec).collect()
}

/// Parses one `<AGENT>:<MODEL>` or `<AGENT>:<SHA256>` candidate spec using a
/// first-colon split, preserving arbitrary colons inside `<MODEL>`.
///
/// Because [`Token::new`] allows `:` in agent tokens, callers needing a custom
/// `<AGENT>` containing `:` should use the single-candidate `--agent` plus
/// `--model`/`--model-sha256` flags instead.
///
/// # Errors
///
/// Returns [`UpstrokeError::Refused`] if `raw` contains no `:`, the agent part
/// is not a valid Protocol v1 [`Token`], or `is_sha256` is true and the model
/// part is not 64 lowercase hexadecimal digits.
pub fn parse_candidate_spec(raw: &str, is_sha256: bool) -> Result<Candidate, UpstrokeError> {
    let flag = if is_sha256 {
        "--candidate-sha256"
    } else {
        "--candidate"
    };
    let expected = if is_sha256 {
        "<AGENT>:<SHA256>"
    } else {
        "<AGENT>:<MODEL>"
    };
    let Some((raw_agent, raw_model)) = raw.split_once(':') else {
        return Err(UpstrokeError::Refused {
            message: format!(
                "invalid {flag} `{}`: expected `{expected}` separated by `:`",
                one_line(raw.to_owned()),
            ),
        });
    };
    let agent = parse_token("candidate agent", raw_agent)?;
    let model = if is_sha256 {
        parse_sha256("candidate model", raw_model)?
    } else {
        Name::of(raw_model)
    };
    Ok(Candidate { agent, model })
}

/// Unvalidated CLI inputs for constructing a Protocol v1 [`Request`] locally.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AskRequestInput {
    /// Work identifier token (`--work`).
    pub work: String,
    /// Work class token (`--class`).
    pub class: String,
    /// Single-candidate agent escape hatch (`--agent`).
    pub agent: Option<String>,
    /// Single-candidate model text (`--model`).
    pub model: Option<String>,
    /// Single-candidate model SHA-256 hex digest (`--model-sha256`).
    pub model_sha256: Option<String>,
    /// Ordered multi-candidate specifications (`--candidate` / `--candidate-sha256`).
    pub candidates: Vec<OrderedCandidateSpec>,
    /// Optional grant-local cost forecast hint in whole micro-dollars (`--expected-usd-micros`).
    pub expected_usd_micros: Option<u64>,
    /// Optional session text to resume (`--session`).
    pub session: Option<String>,
    /// Optional session SHA-256 hex digest to resume (`--session-sha256`).
    pub session_sha256: Option<String>,
}

/// Validates CLI inputs locally and builds a Protocol v1 [`Request`].
///
/// # Errors
///
/// Returns [`UpstrokeError::Refused`] if any token, candidate list, digest,
/// cost bound, or cross-member invariant (`1..=16` unique-agent candidates,
/// single candidate when resuming a session) fails validation.
pub fn build_ask_request(input: AskRequestInput) -> Result<Request, UpstrokeError> {
    let work = parse_token("--work", &input.work)?;
    let class = parse_token("--class", &input.class)?;

    let has_single = input.agent.is_some() || input.model.is_some() || input.model_sha256.is_some();
    let has_multi = !input.candidates.is_empty();

    let raw_candidates = match (has_single, has_multi) {
        (true, true) => {
            return Err(UpstrokeError::Refused {
                message: "cannot combine --agent/--model/--model-sha256 with \
                          --candidate/--candidate-sha256"
                    .to_owned(),
            });
        }
        (false, false) => {
            return Err(UpstrokeError::Refused {
                message: "at least one candidate is required: pass --candidate/--candidate-sha256 \
                          or --agent with --model/--model-sha256"
                    .to_owned(),
            });
        }
        (true, false) => {
            let Some(raw_agent) = input.agent.as_deref() else {
                return Err(UpstrokeError::Refused {
                    message: "--model and --model-sha256 require --agent".to_owned(),
                });
            };
            let agent = parse_token("--agent", raw_agent)?;
            let model = match (input.model.as_deref(), input.model_sha256.as_deref()) {
                (Some(text), None) => Name::of(text),
                (None, Some(digest)) => parse_sha256("--model-sha256", digest)?,
                (Some(_), Some(_)) => {
                    return Err(UpstrokeError::Refused {
                        message: "cannot specify both --model and --model-sha256".to_owned(),
                    });
                }
                (None, None) => {
                    return Err(UpstrokeError::Refused {
                        message: "--agent requires either --model or --model-sha256".to_owned(),
                    });
                }
            };
            vec![Candidate { agent, model }]
        }
        (false, true) => {
            let mut parsed = Vec::with_capacity(input.candidates.len());
            for spec in &input.candidates {
                let candidate = match spec {
                    OrderedCandidateSpec::Named(raw) => parse_candidate_spec(raw, false)?,
                    OrderedCandidateSpec::Sha256(raw) => parse_candidate_spec(raw, true)?,
                };
                parsed.push(candidate);
            }
            parsed
        }
    };

    if raw_candidates.len() > protocol::MAX_CANDIDATES {
        return Err(UpstrokeError::Refused {
            message: format!(
                "too many candidates ({}); Protocol v1 allows at most {}",
                raw_candidates.len(),
                protocol::MAX_CANDIDATES,
            ),
        });
    }
    let candidates = Candidates::new(raw_candidates).ok_or_else(|| UpstrokeError::Refused {
        message: format!(
            "invalid candidates: Protocol v1 requires 1 to {} candidates with unique agent tokens",
            protocol::MAX_CANDIDATES,
        ),
    })?;

    let expected = parse_optional_usd_micros("--expected-usd-micros", input.expected_usd_micros)?;
    let session = parse_optional_name(
        "--session",
        "--session-sha256",
        input.session.as_deref(),
        input.session_sha256.as_deref(),
    )?;

    Request::new(work, class, candidates, expected, session).ok_or_else(|| UpstrokeError::Refused {
        message: "resuming a session (--session or --session-sha256) requires exactly one \
                  candidate"
            .to_owned(),
    })
}

/// Parses a CLI `--resets-at` value as either non-empty all-ASCII-digit Unix
/// epoch seconds or an RFC 3339 timestamp within Protocol v1's range
/// (`1970-01-01T00:00:00Z..=9999-12-31T23:59:59Z`).
///
/// # Errors
///
/// Returns [`UpstrokeError::Refused`] for empty, negative, floating-point,
/// whitespace-padded, malformed, or out-of-range inputs.
pub fn parse_resets_at(raw: &str) -> Result<Time, UpstrokeError> {
    if !raw.is_empty() && raw.bytes().all(|byte| byte.is_ascii_digit()) {
        let secs = raw.parse::<u64>().map_err(|_| UpstrokeError::Refused {
            message: format!(
                "invalid --resets-at `{}`: Unix epoch seconds out of range (expected \
                 1970-01-01T00:00:00Z..=9999-12-31T23:59:59Z)",
                one_line(raw.to_owned()),
            ),
        })?;
        return Time::from_unix(secs).ok_or_else(|| UpstrokeError::Refused {
            message: format!(
                "invalid --resets-at `{}`: timestamp exceeds 9999-12-31T23:59:59Z",
                one_line(raw.to_owned()),
            ),
        });
    }
    unix_from_rfc3339(raw)
        .and_then(Time::from_unix)
        .ok_or_else(|| UpstrokeError::Refused {
            message: format!(
                "invalid --resets-at `{}`: expected Unix epoch seconds or RFC 3339 timestamp \
                 between 1970-01-01T00:00:00Z and 9999-12-31T23:59:59Z",
                one_line(raw.to_owned()),
            ),
        })
}

/// Unvalidated CLI inputs for constructing a Protocol v1 [`Close`] message locally.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloseRequestInput {
    /// Grant identifier token being closed (`--grant`).
    pub grant: String,
    /// Outcome word: `held`, `not-held`, `limited`, `not-started`, or `unknown` (`--outcome`).
    pub outcome: String,
    /// Optional grant-local cost in whole micro-dollars (`--cost-usd-micros`).
    pub cost_usd_micros: Option<u64>,
    /// Optional grant-local input token count (`--input-tokens`).
    pub tokens_input: Option<u64>,
    /// Optional grant-local output token count (`--output-tokens`).
    pub tokens_output: Option<u64>,
    /// Optional grant-local cache-creation input token count (`--cache-creation-input-tokens`).
    pub tokens_cache_creation_input: Option<u64>,
    /// Optional grant-local cache-read input token count (`--cache-read-input-tokens`).
    pub tokens_cache_read_input: Option<u64>,
    /// Optional informational reasoning subset of output tokens (`--reasoning-output-tokens`).
    pub tokens_reasoning_output: Option<u64>,
    /// Optional resulting session text (`--session`).
    pub session: Option<String>,
    /// Optional resulting session SHA-256 hex digest (`--session-sha256`).
    pub session_sha256: Option<String>,
    /// Optional pool reset timestamp, valid only with `limited` (`--resets-at`).
    pub resets_at: Option<String>,
}

/// Validates CLI inputs locally and builds a Protocol v1 [`Close`].
///
/// Explicitly refuses `--resets-at` on any non-`limited` outcome (`held`,
/// `not-held`, `not-started`, `unknown`) before any socket is opened.
///
/// # Errors
///
/// Returns [`UpstrokeError::Refused`] if `grant`, `outcome`, `cost_usd_micros`,
/// token counts, `session`/`session_sha256`, `resets_at`, or cross-member rules
/// (`reasoning_output <= output`, no `resets_at` on non-`limited` outcomes, no
/// `session` on `not-started`) fail validation.
pub fn build_close_request(input: CloseRequestInput) -> Result<Close, UpstrokeError> {
    let grant = parse_token("--grant", &input.grant)?;

    let outcome = match input.outcome.as_str() {
        "limited" => {
            let resets_at = match input.resets_at.as_deref() {
                Some(raw) => Some(parse_resets_at(raw)?),
                None => None,
            };
            Outcome::Limited { resets_at }
        }
        "held" | "not-held" | "not-started" | "unknown" => {
            if input.resets_at.is_some() {
                return Err(UpstrokeError::Refused {
                    message: format!(
                        "--resets-at is allowed only when --outcome is `limited` (got `{}`)",
                        input.outcome,
                    ),
                });
            }
            match input.outcome.as_str() {
                "held" => Outcome::Held,
                "not-held" => Outcome::NotHeld,
                "not-started" => Outcome::NotStarted,
                _ => Outcome::Unknown,
            }
        }
        _ => {
            return Err(UpstrokeError::Refused {
                message: format!(
                    "invalid --outcome `{}`: expected one of `held`, `not-held`, `limited`, \
                     `not-started`, `unknown`",
                    one_line(input.outcome),
                ),
            });
        }
    };

    let cost = parse_optional_usd_micros("--cost-usd-micros", input.cost_usd_micros)?;

    let tokens_input = parse_optional_token_count("--input-tokens", input.tokens_input)?;
    let tokens_output = parse_optional_token_count("--output-tokens", input.tokens_output)?;
    let tokens_cache_creation_input = parse_optional_token_count(
        "--cache-creation-input-tokens",
        input.tokens_cache_creation_input,
    )?;
    let tokens_cache_read_input =
        parse_optional_token_count("--cache-read-input-tokens", input.tokens_cache_read_input)?;
    let tokens_reasoning_output =
        parse_optional_token_count("--reasoning-output-tokens", input.tokens_reasoning_output)?;

    let tokens = if tokens_input.is_none()
        && tokens_output.is_none()
        && tokens_cache_creation_input.is_none()
        && tokens_cache_read_input.is_none()
        && tokens_reasoning_output.is_none()
    {
        None
    } else {
        Some(
            TokenUsage::new(
                tokens_input,
                tokens_output,
                tokens_cache_creation_input,
                tokens_cache_read_input,
                tokens_reasoning_output,
            )
            .ok_or_else(|| UpstrokeError::Refused {
                message: "--reasoning-output-tokens must not exceed --output-tokens".to_owned(),
            })?,
        )
    };

    let session = parse_optional_name(
        "--session",
        "--session-sha256",
        input.session.as_deref(),
        input.session_sha256.as_deref(),
    )?;

    Close::new(grant, outcome, cost, tokens, session).ok_or_else(|| UpstrokeError::Refused {
        message: "--session and --session-sha256 are not allowed when --outcome is `not-started`"
            .to_owned(),
    })
}

fn parse_token(label: &str, raw: &str) -> Result<Token, UpstrokeError> {
    Token::new(raw).ok_or_else(|| UpstrokeError::Refused {
        message: format!(
            "invalid {label} `{}`: expected a Protocol v1 token (1 to {} ASCII bytes, leading \
             alphanumeric, remaining alphanumeric or `._:/@+-`)",
            one_line(raw.to_owned()),
            protocol::MAX_TOKEN_BYTES,
        ),
    })
}

fn parse_sha256(label: &str, raw: &str) -> Result<Name, UpstrokeError> {
    Name::from_sha256(raw).ok_or_else(|| UpstrokeError::Refused {
        message: format!(
            "invalid {label} `{}`: expected exactly 64 lowercase hexadecimal digits",
            one_line(raw.to_owned()),
        ),
    })
}

fn parse_optional_name(
    text_flag: &str,
    sha_flag: &str,
    text: Option<&str>,
    sha256: Option<&str>,
) -> Result<Option<Name>, UpstrokeError> {
    match (text, sha256) {
        (None, None) => Ok(None),
        (Some(value), None) => Ok(Some(Name::of(value))),
        (None, Some(digest)) => parse_sha256(sha_flag, digest).map(Some),
        (Some(_), Some(_)) => Err(UpstrokeError::Refused {
            message: format!("cannot specify both {text_flag} and {sha_flag}"),
        }),
    }
}

fn parse_optional_usd_micros(
    flag: &str,
    value: Option<u64>,
) -> Result<Option<UsdMicros>, UpstrokeError> {
    match value {
        None => Ok(None),
        Some(micros) => UsdMicros::new(micros)
            .map(Some)
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "invalid {flag} `{micros}`: exceeds maximum {} micro-dollars",
                    protocol::MAX_USD_MICROS,
                ),
            }),
    }
}

fn parse_optional_token_count(
    flag: &str,
    value: Option<u64>,
) -> Result<Option<TokenCount>, UpstrokeError> {
    match value {
        None => Ok(None),
        Some(count) => TokenCount::new(count)
            .map(Some)
            .ok_or_else(|| UpstrokeError::Refused {
                message: format!(
                    "invalid {flag} `{count}`: exceeds maximum {} tokens",
                    protocol::MAX_TOKENS,
                ),
            }),
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;
    use crate::capacity::protocol::{
        CloseDeny, Closed, Profile, parse_close, parse_close_answer, parse_request,
    };

    impl CapacityPermit {
        /// Consumes the permit and returns its underlying [`Grant`].
        #[must_use]
        pub(crate) fn into_grant(self) -> Grant {
            self.grant
        }
    }

    fn tok(text: &str) -> Token {
        Token::new(text).expect("valid test token")
    }

    fn ts(unix: u64) -> Time {
        Time::from_unix(unix).expect("valid test timestamp")
    }

    fn sample_request() -> Request {
        let candidates = Candidates::new(vec![
            Candidate {
                agent: tok("claude-code"),
                model: Name::of("claude-opus-5-5"),
            },
            Candidate {
                agent: tok("codex"),
                model: Name::of("gpt-5-codex"),
            },
        ])
        .expect("valid sample candidates");
        Request::new(
            tok("run-01:task-1"),
            tok("implement"),
            candidates,
            UsdMicros::new(2_500_000),
            None,
        )
        .expect("valid sample request")
    }

    fn sample_close() -> Close {
        Close::new(tok("g-0001"), Outcome::Held, None, None, None).expect("valid sample close")
    }

    fn assert_send_sync<T: Send + Sync>(_: &T) {}

    #[test]
    fn fn_client_delegates_and_never_turns_unreached_into_deny() {
        let request = sample_request();
        let close = sample_close();
        let at = ts(1_796_704_200);
        let until = ts(1_796_720_400);

        let ok_client = FnClient::new(
            |req| {
                Ok(Answer::Wait(Wait {
                    work: req.work().clone(),
                    until,
                    reason: tok("pools-busy"),
                    at,
                    as_of: None,
                }))
            },
            |req| {
                Ok(CloseAnswer::Closed(Closed {
                    grant: req.grant().clone(),
                    at,
                }))
            },
        );
        assert_send_sync(&ok_client);
        assert!(format!("{ok_client:?}").contains("FnClient"));

        let wait_out = acquire(&ok_client, &request).expect("delegated wait succeeds");
        assert!(matches!(wait_out, PermitOutcome::Wait(ref w) if w.work == *request.work()));

        let closed_out = settle(&ok_client, &close).expect("delegated close succeeds");
        assert!(matches!(closed_out, CloseAnswer::Closed(ref c) if c.grant == *close.grant()));

        let all_unreached = [
            Unreached::InvalidSocketPath {
                reason: "contains NUL".to_owned(),
            },
            Unreached::NotRunning {
                socket: PathBuf::from("/tmp/serve.sock"),
            },
            Unreached::InsecureSocket {
                reason: "mode 0666".to_owned(),
            },
            Unreached::PeerAuthFailed {
                reason: "uid mismatch".to_owned(),
            },
            Unreached::RequestTooLong,
            Unreached::TimedOut,
            Unreached::NoReply,
            Unreached::TruncatedReply,
            Unreached::ProtocolRefused(Refusal::UnsupportedVersion { found: 2 }),
            Unreached::Uncorrelated {
                reason: "work mismatch".to_owned(),
            },
            Unreached::Io {
                reason: "broken pipe".to_owned(),
            },
            Unreached::UnsupportedPlatform,
        ];

        for expected in all_unreached {
            let rendered = expected.to_string();
            assert!(
                !rendered.is_empty(),
                "{expected:?} display must not be empty"
            );
            assert!(
                !rendered.ends_with('.'),
                "{expected:?} display must not end with a period: {rendered}"
            );
            if matches!(expected, Unreached::ProtocolRefused(_)) {
                assert!(
                    expected.source().is_some(),
                    "ProtocolRefused must preserve Refusal as error source"
                );
            }

            let ask_err = expected.clone();
            let close_err = expected.clone();
            let failing = FnClient::new(
                move |_| Err(ask_err.clone()),
                move |_| Err(close_err.clone()),
            );

            assert_eq!(
                acquire(&failing, &request),
                Err(expected.clone()),
                "acquire must never convert {expected:?} into Deny"
            );
            assert_eq!(
                settle(&failing, &close),
                Err(expected),
                "settle must never convert Unreached into CloseAnswer::Deny"
            );
        }
    }

    #[test]
    fn acquire_mints_permit_only_for_correlated_grant_and_row7_fake_client_proves_binding() {
        let request = sample_request();
        let at = ts(1_796_704_200);
        let as_of = Some(ts(1_796_703_900));
        let expected_binding = Binding {
            pool: Name::of("codex-pool-z"),
            profile: Some(Profile::new("/profiles/codex-z").expect("valid profile")),
        };
        let expected_grant = Grant {
            work: request.work().clone(),
            grant: tok("g-row7-9999"),
            agent: tok("codex"),
            binding: Some(expected_binding.clone()),
            at,
            as_of,
        };

        let row7_grant = expected_grant.clone();
        let fake_row7 = FnClient::new(
            move |_| Ok(Answer::Grant(row7_grant.clone())),
            |_| Err(Unreached::NoReply),
        );

        let outcome = acquire(&fake_row7, &request).expect("correlated second-candidate grant");
        let PermitOutcome::Granted(permit) = outcome else {
            panic!("expected PermitOutcome::Granted, got {outcome:?}");
        };
        assert_eq!(permit.request(), &request);
        assert_eq!(permit.grant(), &expected_grant);
        assert_eq!(permit.agent(), &tok("codex"));
        assert_eq!(
            permit.chosen_candidate(),
            &Candidate {
                agent: tok("codex"),
                model: Name::of("gpt-5-codex"),
            }
        );
        assert_eq!(permit.binding(), Some(&expected_binding));
        assert_eq!(permit.into_grant(), expected_grant);

        // Unbound grant still yields a valid permit bound to the granted candidate.
        let unbound_grant = Grant {
            work: request.work().clone(),
            grant: tok("g-row7-unbound"),
            agent: tok("claude-code"),
            binding: None,
            at,
            as_of: None,
        };
        let unbound_for_closure = unbound_grant.clone();
        let unbound_client = FnClient::new(
            move |_| Ok(Answer::Grant(unbound_for_closure.clone())),
            |_| Err(Unreached::NoReply),
        );
        let PermitOutcome::Granted(unbound_permit) =
            acquire(&unbound_client, &request).expect("correlated unbound grant")
        else {
            panic!("expected unbound Granted");
        };
        assert_eq!(unbound_permit.agent(), &tok("claude-code"));
        assert_eq!(unbound_permit.binding(), None);
        assert_eq!(
            unbound_permit.chosen_candidate().model,
            Name::of("claude-opus-5-5")
        );
        assert_eq!(unbound_permit.into_grant(), unbound_grant);

        // Uncorrelated grants (wrong work or unoffered agent) never mint a permit.
        let wrong_agent_client = FnClient::new(
            move |_| {
                Ok(Answer::Grant(Grant {
                    work: tok("run-01:task-1"),
                    grant: tok("g-bad-1"),
                    agent: tok("antigravity"),
                    binding: None,
                    at,
                    as_of: None,
                }))
            },
            |_| Err(Unreached::NoReply),
        );
        assert!(matches!(
            acquire(&wrong_agent_client, &request),
            Err(Unreached::Uncorrelated { .. })
        ));

        let wrong_work_client = FnClient::new(
            move |_| {
                Ok(Answer::Grant(Grant {
                    work: tok("run-01:other-task"),
                    grant: tok("g-bad-2"),
                    agent: tok("claude-code"),
                    binding: None,
                    at,
                    as_of: None,
                }))
            },
            |_| Err(Unreached::NoReply),
        );
        assert!(matches!(
            acquire(&wrong_work_client, &request),
            Err(Unreached::Uncorrelated { .. })
        ));
    }

    #[test]
    fn correlate_answer_enforces_work_agent_and_five_code_null_work_deny_allowlist() {
        let request = sample_request();
        let at = ts(1_796_704_200);
        let until = ts(1_796_720_400);

        // Grant: matching work and offered agent succeeds; mismatched work or unoffered agent fails.
        let good_grant = Answer::Grant(Grant {
            work: tok("run-01:task-1"),
            grant: tok("g-0001"),
            agent: tok("claude-code"),
            binding: None,
            at,
            as_of: None,
        });
        assert!(matches!(
            correlate_answer(&request, good_grant),
            Ok(PermitOutcome::Granted(_))
        ));

        let bad_grant_work = Answer::Grant(Grant {
            work: tok("run-01:other"),
            grant: tok("g-0001"),
            agent: tok("claude-code"),
            binding: None,
            at,
            as_of: None,
        });
        assert!(matches!(
            correlate_answer(&request, bad_grant_work),
            Err(Unreached::Uncorrelated { .. })
        ));

        let bad_grant_agent = Answer::Grant(Grant {
            work: tok("run-01:task-1"),
            grant: tok("g-0001"),
            agent: tok("copilot"),
            binding: None,
            at,
            as_of: None,
        });
        assert!(matches!(
            correlate_answer(&request, bad_grant_agent),
            Err(Unreached::Uncorrelated { .. })
        ));

        // Wait: matching work succeeds; mismatched work fails.
        let good_wait = Answer::Wait(Wait {
            work: tok("run-01:task-1"),
            until,
            reason: tok("pools-busy"),
            at,
            as_of: None,
        });
        assert!(matches!(
            correlate_answer(&request, good_wait),
            Ok(PermitOutcome::Wait(_))
        ));

        let bad_wait = Answer::Wait(Wait {
            work: tok("run-01:other"),
            until,
            reason: tok("pools-busy"),
            at,
            as_of: None,
        });
        assert!(matches!(
            correlate_answer(&request, bad_wait),
            Err(Unreached::Uncorrelated { .. })
        ));

        // Deny with matching work succeeds for any valid reason token.
        for reason in [
            "work-open",
            "grants-full",
            "session-pool-gone",
            "session-agent-mismatch",
            "budget-spent:night",
        ] {
            let deny = Deny {
                work: Some(tok("run-01:task-1")),
                reason: tok(reason),
                at,
                as_of: None,
            };
            assert_eq!(
                correlate_answer(&request, Answer::Deny(deny.clone())),
                Ok(PermitOutcome::Deny(deny)),
                "deny with matching work and reason `{reason}` must correlate"
            );
        }

        // Deny with mismatched Some(work) always fails, even with a reader refusal reason.
        for reason in ["work-open", "malformed"] {
            let deny = Deny {
                work: Some(tok("run-01:other")),
                reason: tok(reason),
                at,
                as_of: None,
            };
            assert!(
                matches!(
                    correlate_answer(&request, Answer::Deny(deny)),
                    Err(Unreached::Uncorrelated { .. })
                ),
                "deny with mismatched work and reason `{reason}` must be rejected"
            );
        }

        // Deny with work: None is accepted ONLY for the exact 5 protocol reader refusal codes.
        for reason in [
            "line-too-long",
            "unreadable",
            "unsupported-version",
            "unknown-type",
            "malformed",
        ] {
            let deny = Deny {
                work: None,
                reason: tok(reason),
                at,
                as_of: None,
            };
            assert_eq!(
                correlate_answer(&request, Answer::Deny(deny.clone())),
                Ok(PermitOutcome::Deny(deny)),
                "null-work deny with protocol reader refusal `{reason}` must be accepted"
            );
        }

        for reason in [
            "unknown-grant",
            "work-open",
            "pools-busy",
            "closed-otherwise",
            "grants-full",
            "session-pool-gone",
            "session-agent-mismatch",
            "session-pool-busy",
            "custom-deny",
        ] {
            let deny = Deny {
                work: None,
                reason: tok(reason),
                at,
                as_of: None,
            };
            assert!(
                matches!(
                    correlate_answer(&request, Answer::Deny(deny)),
                    Err(Unreached::Uncorrelated { .. })
                ),
                "null-work deny with non-reader reason `{reason}` must be rejected"
            );
        }
    }

    #[test]
    fn correlate_close_answer_rejects_mismatched_grant_and_accepts_close_deny() {
        let close = sample_close();
        let at = ts(1_796_706_600);

        let matching_closed = CloseAnswer::Closed(Closed {
            grant: tok("g-0001"),
            at,
        });
        assert_eq!(
            correlate_close_answer(&close, matching_closed.clone()),
            Ok(matching_closed)
        );

        let mismatched_closed = CloseAnswer::Closed(Closed {
            grant: tok("g-9999"),
            at,
        });
        assert!(matches!(
            correlate_close_answer(&close, mismatched_closed),
            Err(Unreached::Uncorrelated { .. })
        ));

        // SPEC-15: CloseDeny carries no work/grant correlation field, so EVERY valid
        // parsed CloseAnswer::Deny(_) must be accepted and never rejected as Uncorrelated.
        for reason in [
            "unknown-grant",
            "closed-otherwise",
            "malformed",
            "line-too-long",
            "custom-handler:deny",
        ] {
            for as_of in [None, Some(ts(1_796_706_000))] {
                let deny = CloseAnswer::Deny(CloseDeny {
                    reason: tok(reason),
                    at,
                    as_of,
                });
                let parsed = parse_close_answer(deny.render().as_bytes())
                    .expect("rendered CloseAnswer::Deny parses");
                assert_eq!(
                    correlate_close_answer(&close, parsed.clone()),
                    Ok(deny.clone()),
                    "valid CloseAnswer::Deny({reason}) must always correlate"
                );

                let for_client = parsed;
                let client =
                    FnClient::new(|_| Err(Unreached::NoReply), move |_| Ok(for_client.clone()));
                assert_eq!(settle(&client, &close), Ok(deny));
            }
        }
    }

    #[test]
    fn resolve_socket_path_prefers_explicit_socket_then_dir_then_default() {
        let explicit_socket = Path::new("/run/custom/cap.sock");
        let explicit_dir = Path::new("/var/lib/upstroke/serve");
        let default_fail = || {
            Err(UpstrokeError::Refused {
                message: "default_socket must not be invoked when overridden".to_owned(),
            })
        };

        assert_eq!(
            resolve_socket_path(Some(explicit_socket), Some(explicit_dir), default_fail)
                .expect("explicit socket wins over dir and default"),
            explicit_socket
        );
        assert_eq!(
            resolve_socket_path(Some(explicit_socket), None, default_fail)
                .expect("explicit socket wins over default"),
            explicit_socket
        );
        assert_eq!(
            resolve_socket_path(None, Some(explicit_dir), default_fail)
                .expect("explicit dir joins SOCKET_FILE_NAME"),
            explicit_dir.join(super::super::SOCKET_FILE_NAME)
        );
        assert_eq!(
            resolve_socket_path(None, None, || Ok(PathBuf::from("/home/u/serve.sock")))
                .expect("default callback used when both overrides are None"),
            Path::new("/home/u/serve.sock")
        );
        assert!(
            resolve_socket_path(None, None, || Err(UpstrokeError::Refused {
                message: "HOME unset".to_owned(),
            }))
            .is_err()
        );
    }

    #[test]
    fn candidate_parsing_preserves_colons_in_models_merges_order_and_validates_request_locally() {
        let digest_a = Name::of("gpt-5:2026:high").sha256();
        let digest_b = Name::of("claude-opus:v5:max").sha256();

        // First-colon split preserves arbitrary colons inside <MODEL> with zero escaping.
        let colon_model = parse_candidate_spec("ollama:qwen2.5:32b:instruct", false)
            .expect("model with multiple colons parses");
        assert_eq!(colon_model.agent, tok("ollama"));
        assert_eq!(colon_model.model, Name::of("qwen2.5:32b:instruct"));

        // Long model text (> 1024 bytes) automatically converts to its SHA-256 form via Name::of.
        let long_model = "m".repeat(protocol::MAX_NAME_TEXT_BYTES + 17);
        let hashed_candidate = parse_candidate_spec(&format!("claude:{long_model}"), false)
            .expect("overlong model hashes via Name::of");
        assert_eq!(hashed_candidate.model.text(), None);
        assert_eq!(
            hashed_candidate.model.sha256(),
            Name::of(&long_model).sha256()
        );

        let sha_candidate = parse_candidate_spec(&format!("codex:{digest_a}"), true)
            .expect("valid sha256 candidate parses");
        assert_eq!(sha_candidate.agent, tok("codex"));
        assert_eq!(
            sha_candidate.model,
            Name::from_sha256(&digest_a).expect("valid digest")
        );

        // Malformed candidate specs fail locally.
        for (raw, is_sha256) in [
            ("claude", false),
            (":model", false),
            ("-bad:model", false),
            ("bad agent:model", false),
            ("codex:not-hex", true),
            (&format!("codex:{}", digest_a.to_uppercase()), true),
            ("codex:", true),
        ] {
            assert!(
                parse_candidate_spec(raw, is_sha256).is_err(),
                "expected candidate spec `{raw}` (sha256={is_sha256}) to fail"
            );
        }

        // Order merging preserves exact CLI argv interleaving of --candidate and --candidate-sha256.
        let merged = merge_ordered_candidate_specs(
            [
                (2, "claude-code:claude-opus:5-5".to_owned()),
                (8, "antigravity:gemini:2.5:pro".to_owned()),
            ],
            [(5, format!("codex:{digest_a}"))],
        );
        assert_eq!(
            merged,
            vec![
                OrderedCandidateSpec::Named("claude-code:claude-opus:5-5".to_owned()),
                OrderedCandidateSpec::Sha256(format!("codex:{digest_a}")),
                OrderedCandidateSpec::Named("antigravity:gemini:2.5:pro".to_owned()),
            ]
        );

        let multi_req = build_ask_request(AskRequestInput {
            work: "run-01:step-1".to_owned(),
            class: "implement/rust".to_owned(),
            candidates: merged,
            expected_usd_micros: Some(protocol::MAX_USD_MICROS),
            ..AskRequestInput::default()
        })
        .expect("valid multi-candidate request");
        let ordered_agents: Vec<&str> = multi_req
            .candidates()
            .iter()
            .map(|c| c.agent.as_str())
            .collect();
        assert_eq!(ordered_agents, ["claude-code", "codex", "antigravity"]);
        assert_eq!(
            parse_request(multi_req.render().as_bytes()),
            Ok(multi_req),
            "built request must round-trip through Protocol v1 parser"
        );

        // SPEC-14 escape hatch: custom agent containing `:` works via --agent + --model / --model-sha256.
        let colon_agent_req = build_ask_request(AskRequestInput {
            work: "run-01:step-2".to_owned(),
            class: "review".to_owned(),
            agent: Some("custom:agent:v1".to_owned()),
            model: Some("vendor:model:2026".to_owned()),
            expected_usd_micros: Some(0),
            session: Some("sess-resume-1".to_owned()),
            ..AskRequestInput::default()
        })
        .expect("single-candidate escape hatch permits colons in both agent and model");
        assert_eq!(
            colon_agent_req.candidates().first().agent,
            tok("custom:agent:v1")
        );
        assert_eq!(
            colon_agent_req.candidates().first().model,
            Name::of("vendor:model:2026")
        );
        assert_eq!(colon_agent_req.session(), Some(&Name::of("sess-resume-1")));
        assert_eq!(
            parse_request(colon_agent_req.render().as_bytes()),
            Ok(colon_agent_req)
        );

        let sha_single_req = build_ask_request(AskRequestInput {
            work: "run-01:step-3".to_owned(),
            class: "review".to_owned(),
            agent: Some("custom:agent:v2".to_owned()),
            model_sha256: Some(digest_b.clone()),
            session_sha256: Some(digest_a.clone()),
            ..AskRequestInput::default()
        })
        .expect("single-candidate sha256 request with session_sha256");
        assert_eq!(
            sha_single_req.session(),
            Some(&Name::from_sha256(&digest_a).expect("digest"))
        );

        // Exactly 16 unique candidates is accepted; 17 is refused locally.
        let sixteen: Vec<OrderedCandidateSpec> = (0..protocol::MAX_CANDIDATES)
            .map(|i| OrderedCandidateSpec::Named(format!("agent-{i}:model-{i}")))
            .collect();
        let req_16 = build_ask_request(AskRequestInput {
            work: "run-01:wide".to_owned(),
            class: "build".to_owned(),
            candidates: sixteen.clone(),
            ..AskRequestInput::default()
        })
        .expect("16 distinct candidates accepted");
        assert_eq!(req_16.candidates().len(), protocol::MAX_CANDIDATES);

        let mut seventeen = sixteen;
        seventeen.push(OrderedCandidateSpec::Named("agent-16:model-16".to_owned()));
        assert!(
            build_ask_request(AskRequestInput {
                work: "run-01:too-wide".to_owned(),
                class: "build".to_owned(),
                candidates: seventeen,
                ..AskRequestInput::default()
            })
            .is_err(),
            "17 candidates must be refused locally"
        );

        // Local refusals: bad tokens, missing/mixed candidates, duplicates, bounds, session with >1.
        let invalid_cases = [
            // Invalid work token
            AskRequestInput {
                work: "-bad".to_owned(),
                class: "build".to_owned(),
                agent: Some("claude".to_owned()),
                model: Some("opus".to_owned()),
                ..AskRequestInput::default()
            },
            // Invalid class token
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "bad class".to_owned(),
                agent: Some("claude".to_owned()),
                model: Some("opus".to_owned()),
                ..AskRequestInput::default()
            },
            // No candidates at all
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                ..AskRequestInput::default()
            },
            // Mixed single and multi candidates
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                agent: Some("claude".to_owned()),
                model: Some("opus".to_owned()),
                candidates: vec![OrderedCandidateSpec::Named("codex:gpt-5".to_owned())],
                ..AskRequestInput::default()
            },
            // --agent without model
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                agent: Some("claude".to_owned()),
                ..AskRequestInput::default()
            },
            // --model without --agent
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                model: Some("opus".to_owned()),
                ..AskRequestInput::default()
            },
            // Both --model and --model-sha256
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                agent: Some("claude".to_owned()),
                model: Some("opus".to_owned()),
                model_sha256: Some(digest_b),
                ..AskRequestInput::default()
            },
            // Duplicate agent in multi-candidates
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                candidates: vec![
                    OrderedCandidateSpec::Named("claude:opus".to_owned()),
                    OrderedCandidateSpec::Named("claude:sonnet".to_owned()),
                ],
                ..AskRequestInput::default()
            },
            // Cost exceeds MAX_USD_MICROS
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                agent: Some("claude".to_owned()),
                model: Some("opus".to_owned()),
                expected_usd_micros: Some(protocol::MAX_USD_MICROS + 1),
                ..AskRequestInput::default()
            },
            // Both session and session_sha256
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                agent: Some("claude".to_owned()),
                model: Some("opus".to_owned()),
                session: Some("s-1".to_owned()),
                session_sha256: Some(digest_a.clone()),
                ..AskRequestInput::default()
            },
            // Invalid session_sha256
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                agent: Some("claude".to_owned()),
                model: Some("opus".to_owned()),
                session_sha256: Some("xyz".to_owned()),
                ..AskRequestInput::default()
            },
            // Session with multiple candidates (Request::new invariant)
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                candidates: vec![
                    OrderedCandidateSpec::Named("claude:opus".to_owned()),
                    OrderedCandidateSpec::Named("codex:gpt-5".to_owned()),
                ],
                session: Some("sess-1".to_owned()),
                ..AskRequestInput::default()
            },
            // Session SHA-256 with multiple candidates
            AskRequestInput {
                work: "w-1".to_owned(),
                class: "build".to_owned(),
                candidates: vec![
                    OrderedCandidateSpec::Named("claude:opus".to_owned()),
                    OrderedCandidateSpec::Named("codex:gpt-5".to_owned()),
                ],
                session_sha256: Some(digest_a),
                ..AskRequestInput::default()
            },
        ];

        for (index, case) in invalid_cases.into_iter().enumerate() {
            assert!(
                build_ask_request(case).is_err(),
                "invalid ask input case {index} must be refused locally"
            );
        }
    }

    #[test]
    fn close_builder_validates_tokens_reasoning_subset_not_started_session_and_resets_at_formats() {
        // parse_resets_at accepts valid Unix seconds and RFC 3339 timestamps.
        assert_eq!(parse_resets_at("0").expect("epoch zero"), ts(0));
        assert_eq!(
            parse_resets_at("1796720400").expect("unix seconds"),
            ts(1_796_720_400)
        );
        assert_eq!(
            parse_resets_at("253402300799").expect("9999-12-31T23:59:59Z unix"),
            ts(253_402_300_799)
        );
        assert_eq!(
            parse_resets_at("1970-01-01T00:00:00Z").expect("epoch rfc3339"),
            ts(0)
        );
        assert_eq!(
            parse_resets_at("2026-12-08T09:00:00Z").expect("utc rfc3339"),
            ts(1_796_720_400)
        );
        assert_eq!(
            parse_resets_at("2026-12-08T09:00:00.500Z").expect("fractional rfc3339"),
            ts(1_796_720_400)
        );
        assert_eq!(
            parse_resets_at("2026-12-08T11:00:00+02:00").expect("offset rfc3339"),
            ts(1_796_720_400)
        );
        assert_eq!(
            parse_resets_at("2026-12-08t09:00:00z").expect("lowercase rfc3339"),
            ts(1_796_720_400)
        );
        assert_eq!(
            parse_resets_at("9999-12-31T23:59:59Z").expect("max rfc3339"),
            ts(253_402_300_799)
        );

        // parse_resets_at rejects empty, negative, signed, float, padded, invalid, or out-of-range.
        for bad in [
            "",
            "-1",
            "-0",
            "+100",
            "1796720400.5",
            "1e9",
            " 1796720400",
            "1796720400 ",
            " 2026-12-08T09:00:00Z",
            "2026-12-08T09:00:00Z ",
            "253402300800",
            "99999999999999999999999999",
            "1969-12-31T23:59:59Z",
            "1970-01-01T00:00:00+01:00",
            "9999-12-31T23:59:59-01:00",
            "10000-01-01T00:00:00Z",
            "2016-12-31T23:59:60Z",
            "2026-02-30T00:00:00Z",
            "not-a-time",
        ] {
            assert!(
                parse_resets_at(bad).is_err(),
                "resets_at `{bad}` must be rejected"
            );
        }

        // Valid limited close with all 5 token counts, cost, session, and Unix resets_at.
        let full_limited = build_close_request(CloseRequestInput {
            grant: "g-0001".to_owned(),
            outcome: "limited".to_owned(),
            cost_usd_micros: Some(2_193_900),
            tokens_input: Some(42_000),
            tokens_output: Some(8_500),
            tokens_cache_creation_input: Some(12_000),
            tokens_cache_read_input: Some(310_000),
            tokens_reasoning_output: Some(8_500),
            session: Some("sess-1".to_owned()),
            session_sha256: None,
            resets_at: Some("1796720400".to_owned()),
        })
        .expect("valid full limited close");
        assert_eq!(
            full_limited.outcome(),
            Outcome::Limited {
                resets_at: Some(ts(1_796_720_400)),
            }
        );
        assert_eq!(full_limited.cost(), UsdMicros::new(2_193_900));
        assert!(full_limited.tokens().is_some());
        assert_eq!(
            parse_close(full_limited.render().as_bytes()),
            Ok(full_limited)
        );

        // Valid limited close with RFC 3339 resets_at and without resets_at.
        let rfc_limited = build_close_request(CloseRequestInput {
            grant: "g-0002".to_owned(),
            outcome: "limited".to_owned(),
            resets_at: Some("2026-12-08T11:00:00+02:00".to_owned()),
            ..CloseRequestInput::default()
        })
        .expect("limited close with RFC 3339 resets_at");
        assert_eq!(
            rfc_limited.outcome(),
            Outcome::Limited {
                resets_at: Some(ts(1_796_720_400)),
            }
        );

        let no_reset_limited = build_close_request(CloseRequestInput {
            grant: "g-0003".to_owned(),
            outcome: "limited".to_owned(),
            ..CloseRequestInput::default()
        })
        .expect("limited close without resets_at");
        assert_eq!(
            no_reset_limited.outcome(),
            Outcome::Limited { resets_at: None }
        );
        assert_eq!(no_reset_limited.tokens(), None);

        // Reasoning tokens alone (output omitted) is valid per Protocol v1.
        let reasoning_only = build_close_request(CloseRequestInput {
            grant: "g-0004".to_owned(),
            outcome: "held".to_owned(),
            tokens_reasoning_output: Some(500),
            ..CloseRequestInput::default()
        })
        .expect("reasoning_output alone without output is valid");
        assert_eq!(
            reasoning_only
                .tokens()
                .and_then(TokenUsage::reasoning_output)
                .map(TokenCount::get),
            Some(500)
        );

        // Reasoning tokens exceeding output tokens is rejected locally.
        assert!(
            build_close_request(CloseRequestInput {
                grant: "g-0005".to_owned(),
                outcome: "held".to_owned(),
                tokens_output: Some(100),
                tokens_reasoning_output: Some(101),
                ..CloseRequestInput::default()
            })
            .is_err(),
            "reasoning_output > output must be rejected"
        );

        // Token counts exceeding MAX_TOKENS are rejected for every one of the 5 fields.
        let over_tokens = protocol::MAX_TOKENS + 1;
        let over_token_cases = [
            CloseRequestInput {
                grant: "g-0006".to_owned(),
                outcome: "held".to_owned(),
                tokens_input: Some(over_tokens),
                ..CloseRequestInput::default()
            },
            CloseRequestInput {
                grant: "g-0006".to_owned(),
                outcome: "held".to_owned(),
                tokens_output: Some(over_tokens),
                ..CloseRequestInput::default()
            },
            CloseRequestInput {
                grant: "g-0006".to_owned(),
                outcome: "held".to_owned(),
                tokens_cache_creation_input: Some(over_tokens),
                ..CloseRequestInput::default()
            },
            CloseRequestInput {
                grant: "g-0006".to_owned(),
                outcome: "held".to_owned(),
                tokens_cache_read_input: Some(over_tokens),
                ..CloseRequestInput::default()
            },
            CloseRequestInput {
                grant: "g-0006".to_owned(),
                outcome: "held".to_owned(),
                tokens_reasoning_output: Some(over_tokens),
                ..CloseRequestInput::default()
            },
        ];
        for (index, case) in over_token_cases.into_iter().enumerate() {
            assert!(
                build_close_request(case).is_err(),
                "token field {index} exceeding MAX_TOKENS must be rejected"
            );
        }

        // SPEC-6: --resets-at MUST be refused locally on all 4 non-limited outcomes.
        for non_limited in ["held", "not-held", "not-started", "unknown"] {
            for raw_reset in ["2026-12-08T09:00:00Z", "1796720400", ""] {
                let err = build_close_request(CloseRequestInput {
                    grant: "g-0007".to_owned(),
                    outcome: non_limited.to_owned(),
                    resets_at: Some(raw_reset.to_owned()),
                    ..CloseRequestInput::default()
                })
                .expect_err("resets_at on non-limited outcome must fail locally");
                assert!(
                    err.to_string().contains("--resets-at"),
                    "error for `{non_limited}` with resets_at `{raw_reset}` should name --resets-at: {err}"
                );
            }

            // Without resets_at, each non-limited outcome succeeds.
            let ok = build_close_request(CloseRequestInput {
                grant: "g-0007".to_owned(),
                outcome: non_limited.to_owned(),
                ..CloseRequestInput::default()
            })
            .expect("non-limited outcome without resets_at succeeds");
            assert_eq!(parse_close(ok.render().as_bytes()), Ok(ok));
        }

        // Outcome::NotStarted refuses both --session and --session-sha256 locally.
        let digest = Name::of("sess-not-started").sha256();
        assert!(
            build_close_request(CloseRequestInput {
                grant: "g-0008".to_owned(),
                outcome: "not-started".to_owned(),
                session: Some("sess-not-started".to_owned()),
                ..CloseRequestInput::default()
            })
            .is_err(),
            "not-started must reject --session"
        );
        assert!(
            build_close_request(CloseRequestInput {
                grant: "g-0008".to_owned(),
                outcome: "not-started".to_owned(),
                session_sha256: Some(digest.clone()),
                ..CloseRequestInput::default()
            })
            .is_err(),
            "not-started must reject --session-sha256"
        );

        // Other local close refusals: bad grant, bad outcome spelling, over-max cost, both sessions.
        for bad_outcome in ["", "Held", "HELD", "not_held", "limited "] {
            assert!(
                build_close_request(CloseRequestInput {
                    grant: "g-0009".to_owned(),
                    outcome: bad_outcome.to_owned(),
                    ..CloseRequestInput::default()
                })
                .is_err(),
                "outcome `{bad_outcome}` must be rejected"
            );
        }
        assert!(
            build_close_request(CloseRequestInput {
                grant: "-bad-grant".to_owned(),
                outcome: "held".to_owned(),
                ..CloseRequestInput::default()
            })
            .is_err()
        );
        assert!(
            build_close_request(CloseRequestInput {
                grant: "g-0009".to_owned(),
                outcome: "held".to_owned(),
                cost_usd_micros: Some(protocol::MAX_USD_MICROS + 1),
                ..CloseRequestInput::default()
            })
            .is_err()
        );
        assert!(
            build_close_request(CloseRequestInput {
                grant: "g-0009".to_owned(),
                outcome: "held".to_owned(),
                session: Some("s-1".to_owned()),
                session_sha256: Some(digest),
                ..CloseRequestInput::default()
            })
            .is_err()
        );
    }
}
