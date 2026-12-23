//! Integer Path B capacity calibration and the pooled capacity view.
//!
//! Sampling, estimation and projection take all timestamps explicitly. The
//! report loader only reads persisted snapshots.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::marker::PhantomData;
use std::path::Path;

use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::PoolKind;
use super::protocol::{Close, Name, Outcome, TokenCount, TokenUsage, UsdMicros};
use super::usage::unix_from_rfc3339;
use crate::catalog::{CATALOG, canonical_model, lookup};
use crate::ir::Effort;
use crate::topology::events::strict::required;

// ---------------------------------------------------------------------------
// Domain constants & checked bounds
// ---------------------------------------------------------------------------

/// Persisted calibration snapshot schema version.
pub const SNAPSHOT_SCHEMA: u32 = 1;
/// Calculation version stamped on every emitted [`CalibrationSample`].
pub const CALC_VERSION: u32 = 1;
/// Maximum serialized calibration snapshot payload size (1 MiB).
pub const MAX_SNAPSHOT_BYTES: usize = 1_048_576;
/// Maximum number of calibration buckets retained in a snapshot.
pub const MAX_CALIBRATION_BUCKETS: usize = 256;
/// Maximum number of distinct calibration accounts retained in a snapshot.
pub const MAX_CALIBRATION_ACCOUNTS: usize = 64;
/// Maximum number of recent window readings buffered per bucket.
pub const MAX_READINGS_PER_BUCKET: usize = 128;
/// Maximum number of recent calibration samples retained per bucket.
pub const MAX_SAMPLES_PER_BUCKET: usize = 20;
/// Maximum number of aligned 5-hour/weekly ratio pairs retained per account.
pub const MAX_RATIO_PAIRS_PER_ACCOUNT: usize = 12;
/// Maximum number of forecast residuals retained in [`ShadowTelemetry`].
pub const MAX_SHADOW_ERRORS: usize = 16;

/// Full-window percentage scale in basis points (`100.00% = 10_000 bp`).
pub const BP_SCALE: u32 = 10_000;
/// Basis-point step for whole-percent window meters (`1% = 100 bp`).
pub const QUANTUM_WHOLE_PERCENT_BP: u32 = 100;
/// Basis-point step for hundredth-of-a-percent window meters (`0.01% = 1 bp`).
pub const QUANTUM_HUNDREDTH_BP: u32 = 1;
/// Minimum basis-point movement floor (`0.50% = 50 bp`) across all quantizers.
pub const MIN_MOVEMENT_FLOOR_BP: u32 = 50;

/// Maximum provider usage-meter settlement lag in seconds (`Λ = 5 min`).
pub const SETTLE_LAG_SECS: u64 = 300;
/// Maximum tolerated `resets_at` jitter within one window epoch (`2 min`).
pub const RESET_JITTER_SECS: u64 = 120;
/// Per-account cap on how long an open grant holds back resolved sampling (`6 h`).
pub const OPEN_GRANT_CAP_SECS: u64 = 21_600;
/// Maximum age of an active calibration sample (`14 days`).
pub const SAMPLE_MAX_AGE_SECS: u64 = 1_209_600;
/// Maximum age of a fresh window reading (`15 min`).
pub const WINDOW_FRESH_MAX_AGE_SECS: u64 = 900;
/// Maximum tolerated clock lead for `as_of` relative to receipt time (`5 min`).
pub const CLOCK_AHEAD_MAX_SECS: u64 = 300;
/// Minimum span of a sustained low-yield run before shadow cut detection (`24 h`).
pub const SHADOW_CUT_MIN_SPAN_SECS: u64 = 86_400;
/// Prompt-cache warmth horizon for Claude Code accounts (`1 h`).
pub const CACHE_WARM_CLAUDE_SECS: u64 = 3_600;
/// Prompt-cache warmth horizon for non-Claude accounts (`5 min`).
pub const CACHE_WARM_OTHER_SECS: u64 = 300;

/// Upper bound on any per-token rate in nano-dollars (`$1,000 / Mtok`).
pub const MAX_RATE_NANO_PER_TOKEN: u64 = 1_000_000;
/// Upper bound on any single grant's derived burn in micro-dollars (`$1,000,000`).
pub const MAX_GRANT_BURN_MICROS: u64 = 1_000_000_000_000;
/// Lower bound on subscription routing capacity in micro-dollars (`$1.00`).
pub const MIN_CAPACITY_MICROS: u64 = 1_000_000;
/// Upper bound on any bucket capacity estimate in micro-dollars (`$1,000,000`).
pub const MAX_CAPACITY_MICROS: u64 = 1_000_000_000_000;
/// Default expected work need in micro-dollars (`$2.00`) when no forecast is given.
pub const DEFAULT_NEED_MICROS: u64 = 2_000_000;

/// Minimum accepted weekly-to-5-hour capacity ratio in milli-units (`1.0x`).
pub const MIN_RATIO_MILLIS: u64 = 1_000;
/// Maximum accepted weekly-to-5-hour capacity ratio in milli-units (`100.0x`).
pub const MAX_RATIO_MILLIS: u64 = 100_000;
/// Default weekly-to-5-hour capacity ratio in milli-units (`8.0x`).
pub const DEFAULT_WEEK_TO_5H_RATIO_MILLIS: u64 = 8_000;

/// Integer numerator for the `1.15x` frontier agreement tolerance (`115 / 100`).
pub const AGREEMENT_NUM: u128 = 115;
/// Integer denominator for the `1.15x` frontier agreement tolerance (`115 / 100`).
pub const AGREEMENT_DEN: u128 = 100;
/// Integer multiplier on `lo` for the `4 * lo >= 3 * hi` boundary tightness gate.
pub const BOUNDARY_LO_NUM: u128 = 4;
/// Integer multiplier on `hi` for the `4 * lo >= 3 * hi` boundary tightness gate.
pub const BOUNDARY_HI_NUM: u128 = 3;
/// Integer numerator for the `> 5%` weight republish stability gate (`5 / 100`).
pub const STABILITY_PCT_NUM: u128 = 5;
/// Integer denominator for the `> 5%` weight republish stability gate (`5 / 100`).
pub const STABILITY_PCT_DEN: u128 = 100;

const NANO_PER_MICRO: u128 = 1_000;
const RATIO_MILLIS_SCALE: u128 = 1_000;

// ---------------------------------------------------------------------------
// Grant-local BurnEvidence & nano-dollar pricing table
// ---------------------------------------------------------------------------

/// Grant-local API-equivalent burn evidence derived from a protocol [`Close`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BurnEvidence {
    /// Complete grant-local burn in micro-dollars.
    Complete(u64),
    /// Verified lower bound on grant-local burn in micro-dollars (partial tokens, cache
    /// writes kept for an unknown time, or enough input for one request at a higher price).
    LowerBound(u64),
    /// Burn could not be established reliably.
    Unknown,
    /// Work never started; conveys zero burn and does not censor intervals.
    NotStarted,
}

/// Precision class of rate lookup for a model name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateQuality {
    /// Exact catalogued model rates from [`MODEL_RATES`].
    ExactModel,
    /// Model is absent from [`MODEL_RATES`]; never used to price tokens for calibration.
    TierFallback,
}

/// Per-token API-equivalent pricing in nano-dollars (`$1 / Mtok = 1_000` nano/token).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelRates {
    /// Canonical catalog model slug.
    pub model: &'static str,
    /// Uncached input token rate in nano-dollars per token.
    pub input_nano: u64,
    /// Prompt cache-creation input token rate in nano-dollars per token: the rate
    /// for the longest listed time where writes are priced by how long they are kept.
    pub cache_write_nano: u64,
    /// Lowest listed cache-creation rate in nano-dollars per token: the rate for the
    /// shortest listed time where writes are priced by how long they are kept, else
    /// `cache_write_nano`.
    pub cache_write_min_nano: u64,
    /// Prompt cache-read input token rate in nano-dollars per token.
    pub cache_read_nano: u64,
    /// Output token rate in nano-dollars per token (covers any reasoning subset).
    pub output_nano: u64,
    /// Most input tokens, cached ones included, that one request may hold at these
    /// rates. `None` where no higher price is listed for longer requests.
    pub short_request_max: Option<u64>,
}

const fn rates(
    model: &'static str,
    input_nano: u64,
    cache_write_nano: u64,
    cache_read_nano: u64,
    output_nano: u64,
) -> ModelRates {
    ModelRates {
        model,
        input_nano,
        cache_write_nano,
        cache_write_min_nano: cache_write_nano,
        cache_read_nano,
        output_nano,
        short_request_max: None,
    }
}

const fn anthropic_rates(
    model: &'static str,
    input_nano: u64,
    cache_write_5m_nano: u64,
    cache_write_1h_nano: u64,
    cache_read_nano: u64,
    output_nano: u64,
) -> ModelRates {
    ModelRates {
        cache_write_min_nano: cache_write_5m_nano,
        ..rates(
            model,
            input_nano,
            cache_write_1h_nano,
            cache_read_nano,
            output_nano,
        )
    }
}

/// Most input tokens in one Codex request at OpenAI's short-context list rates.
const CODEX_SHORT_REQUEST_MAX: u64 = 272_000;

const fn codex_rates(
    model: &'static str,
    input_nano: u64,
    cache_write_30m_nano: u64,
    cache_write_12h_nano: u64,
    cache_read_nano: u64,
    output_nano: u64,
) -> ModelRates {
    ModelRates {
        cache_write_min_nano: cache_write_30m_nano,
        short_request_max: Some(CODEX_SHORT_REQUEST_MAX),
        ..rates(
            model,
            input_nano,
            cache_write_12h_nano,
            cache_read_nano,
            output_nano,
        )
    }
}

/// Returns the Standard list rates for one request longer than
/// [`ModelRates::short_request_max`], given the `short` rates listed up to it.
///
/// Every [`MODEL_RATES`] row with a `short_request_max` lists exactly these multiples for
/// a longer request: twice each input and cache rate, and one and a half times the output
/// rate.
const fn long_request_rates(short: ModelRates) -> ModelRates {
    ModelRates {
        input_nano: short.input_nano.saturating_mul(2),
        cache_write_nano: short.cache_write_nano.saturating_mul(2),
        cache_write_min_nano: short.cache_write_min_nano.saturating_mul(2),
        cache_read_nano: short.cache_read_nano.saturating_mul(2),
        output_nano: short.output_nano.saturating_mul(3) / 2,
        ..short
    }
}

/// API-equivalent nano-dollar rates for each distinct catalogued model.
pub const MODEL_RATES: [ModelRates; 20] = [
    // Anthropic family: input, five-minute write, one-hour write, cache read, output
    anthropic_rates("claude-opus-5-5", 4_000, 5_000, 8_000, 200, 20_000),
    anthropic_rates("claude-fable-5-2", 8_000, 10_000, 16_000, 200, 40_000),
    anthropic_rates("claude-opus-5-6", 4_000, 5_000, 8_000, 200, 20_000),
    anthropic_rates("claude-opus-5", 5_000, 6_250, 10_000, 500, 25_000),
    anthropic_rates("claude-opus-4-8", 5_000, 6_250, 10_000, 500, 25_000),
    anthropic_rates("claude-sonnet-5-5", 2_000, 2_500, 4_000, 100, 10_000),
    anthropic_rates("claude-sonnet-5", 2_000, 2_500, 4_000, 200, 10_000),
    anthropic_rates("claude-sonnet-4-5", 3_000, 3_750, 6_000, 300, 15_000),
    anthropic_rates("claude-haiku-4-5", 1_000, 1_250, 2_000, 100, 5_000),
    // OpenAI family
    rates("gpt-5-mini", 250, 250, 25, 2_000),
    rates("gpt-5.3-codex", 1_750, 1_750, 175, 14_000),
    // Codex: input, 30-minute write, 12-hour write, cache read, output
    codex_rates("gpt-5.6-sol", 5_000, 6_250, 12_500, 500, 30_000),
    codex_rates("gpt-6-astra", 10_000, 12_500, 25_000, 1_000, 50_000),
    codex_rates("gpt-6.2-sol", 2_000, 2_500, 5_000, 100, 10_000),
    codex_rates("gpt-6.2-astra", 8_000, 10_000, 20_000, 400, 40_000),
    codex_rates("gpt-6.3-astra", 8_000, 10_000, 20_000, 400, 40_000),
    // Google family
    ModelRates {
        short_request_max: Some(200_000),
        ..rates("gemini-3.1-pro", 2_000, 2_000, 200, 12_000)
    },
    rates("gemini-4-hydrogen", 1_500, 1_500, 75, 7_500),
    rates("gemini-4-carbon", 4_000, 4_000, 200, 20_000),
    rates("gemini-4-neon", 3_000, 3_000, 150, 15_000),
];

/// Resolves exact [`ModelRates`] for `(agent, model)`, matching both plaintext
/// names and SHA-256 digests (`Name::from_sha256`), including Antigravity
/// effort-suffixed slugs (stripped via [`crate::catalog::canonical_model`]).
#[must_use]
pub fn lookup_model_rates(agent: &str, model: &Name) -> Option<ModelRates> {
    if let Some(text) = model.text() {
        let canonical = canonical_model(agent, text);
        return MODEL_RATES
            .iter()
            .copied()
            .find(|entry| entry.model == canonical);
    }
    if let Some(found) = MODEL_RATES
        .iter()
        .copied()
        .find(|entry| model.names(entry.model))
    {
        return Some(found);
    }
    if agent == "antigravity" {
        for entry in MODEL_RATES {
            if lookup("antigravity", entry.model).is_none() {
                continue;
            }
            for effort in Effort::ALL {
                let suffixed = format!("{}-{effort}", entry.model);
                if model.names(&suffixed) {
                    return Some(entry);
                }
            }
        }
    }
    None
}

/// Returns [`RateQuality::ExactModel`] when `(agent, model)` matches an entry
/// in [`MODEL_RATES`], or [`RateQuality::TierFallback`] otherwise.
#[must_use]
pub fn rate_quality(agent: &str, model: &Name) -> RateQuality {
    match lookup_model_rates(agent, model) {
        Some(_) => RateQuality::ExactModel,
        None => RateQuality::TierFallback,
    }
}

/// Reports whether `tokens` carries every primary field required for a complete
/// grant-local token price under `agent`.
///
/// `antigravity` does not emit `cache_creation_input`, so it requires `input`,
/// `output`, and `cache_read_input`; all other adapters require all four
/// disjoint primary fields.
#[must_use]
pub fn tokens_complete(agent: &str, tokens: &TokenUsage) -> bool {
    let base = tokens.input().is_some()
        && tokens.output().is_some()
        && tokens.cache_read_input().is_some();
    if agent == "antigravity" {
        base
    } else {
        base && tokens.cache_creation_input().is_some()
    }
}

/// Prices disjoint grant-local token counts at `rates` in checked `u128`
/// integer arithmetic, returning the exact total in nano-dollars.
///
/// `reasoning_output` is a subset of `output` (design §27) and is never added to
/// it. When `output` is missing, `reasoning_output` is priced as output, because
/// the total cannot be less. `None` means a rate above
/// [`MAX_RATE_NANO_PER_TOKEN`] or `u128` overflow.
fn price_tokens_nano(tokens: &TokenUsage, rates: ModelRates) -> Option<u128> {
    if rates.input_nano > MAX_RATE_NANO_PER_TOKEN
        || rates.cache_write_nano > MAX_RATE_NANO_PER_TOKEN
        || rates.cache_read_nano > MAX_RATE_NANO_PER_TOKEN
        || rates.output_nano > MAX_RATE_NANO_PER_TOKEN
    {
        return None;
    }
    let n_in = u128::from(tokens.input().map_or(0, TokenCount::get));
    let n_cw = u128::from(tokens.cache_creation_input().map_or(0, TokenCount::get));
    let n_cr = u128::from(tokens.cache_read_input().map_or(0, TokenCount::get));
    let output = tokens.output().or(tokens.reasoning_output());
    let n_out = u128::from(output.map_or(0, TokenCount::get));

    let in_nano = n_in.checked_mul(u128::from(rates.input_nano))?;
    let cw_nano = n_cw.checked_mul(u128::from(rates.cache_write_nano))?;
    let cr_nano = n_cr.checked_mul(u128::from(rates.cache_read_nano))?;
    let out_nano = n_out.checked_mul(u128::from(rates.output_nano))?;

    in_nano
        .checked_add(cw_nano)?
        .checked_add(cr_nano)?
        .checked_add(out_nano)
}

/// Prices `tokens` as `price_tokens_nano` does, in uncapped micro-dollars rounded down.
pub(crate) fn price_tokens_u128(tokens: &TokenUsage, rates: ModelRates) -> Option<u128> {
    price_tokens_nano(tokens, rates)?.checked_div(NANO_PER_MICRO)
}

/// Prices disjoint grant-local token counts at `rates` in micro-dollars, as
/// `price_tokens_u128` does, narrowed to `u64`.
///
/// Returns `None` if `price_tokens_u128` does or the derived micro-dollar price
/// exceeds [`MAX_GRANT_BURN_MICROS`].
#[must_use]
pub fn price_tokens(tokens: &TokenUsage, rates: ModelRates) -> Option<u64> {
    let micros = price_tokens_u128(tokens, rates)?;
    narrow_u64_bounded(micros, MAX_GRANT_BURN_MICROS)
}

/// Returns `rates` with every cache write at the model's lowest listed rate.
const fn lowest_rates(rates: ModelRates) -> ModelRates {
    ModelRates {
        cache_write_nano: rates.cache_write_min_nano,
        ..rates
    }
}

/// Prices `tokens` as `price_tokens_u128` does, but with every cache write at the
/// model's lowest listed rate.
///
/// Protocol version 1 does not report how long a write was kept, so the counts alone
/// prove no more than this price.
fn min_price_tokens_u128(tokens: &TokenUsage, rates: ModelRates) -> Option<u128> {
    price_tokens_u128(tokens, lowest_rates(rates))
}

/// Prices `tokens` as `min_price_tokens_u128` does, but rounds a fraction of a
/// micro-dollar up, so a sum of these prices is never below the sum of the exact ones.
pub(crate) fn min_draw_tokens_u128(tokens: &TokenUsage, rates: ModelRates) -> Option<u128> {
    Some(price_tokens_nano(tokens, lowest_rates(rates))?.div_ceil(NANO_PER_MICRO))
}

/// Returns the highest Standard list price that complete `tokens` can have, in
/// nano-dollars.
///
/// Every cache write is at the model's highest listed rate. Once the counts may hold a
/// request over [`ModelRates::short_request_max`], every token is at its long-request
/// rate. `None` means what it does for `price_tokens_nano`.
fn max_price_tokens_nano(tokens: &TokenUsage, rates: ModelRates) -> Option<u128> {
    let rates = if may_hold_a_long_request(tokens, rates) {
        long_request_rates(rates)
    } else {
        rates
    };
    price_tokens_nano(tokens, rates)
}

/// Prices `tokens` as `max_price_tokens_nano` does, in micro-dollars. A fraction rounds
/// up, so a sum of these prices is never below what the tokens cost.
pub(crate) fn max_price_tokens_u128(tokens: &TokenUsage, rates: ModelRates) -> Option<u128> {
    Some(max_price_tokens_nano(tokens, rates)?.div_ceil(NANO_PER_MICRO))
}

/// Reports whether the input, cache writes and cache reads in `tokens` add up to more
/// than [`ModelRates::short_request_max`]. A close gives totals, not single requests, so
/// one request may then have been charged a higher price than `rates`.
fn may_hold_a_long_request(tokens: &TokenUsage, rates: ModelRates) -> bool {
    let input: u128 = [
        tokens.input(),
        tokens.cache_creation_input(),
        tokens.cache_read_input(),
    ]
    .into_iter()
    .flatten()
    .map(|count| u128::from(count.get()))
    .sum();
    rates
        .short_request_max
        .is_some_and(|max| input > u128::from(max))
}

/// Derives grant-local [`BurnEvidence`] for a protocol [`Close`].
///
/// With exact-model rates, `p` is the [`price_tokens`] price and `min` the same price
/// with cache writes at [`ModelRates::cache_write_min_nano`], because a close does not
/// say how long a write was kept. `max` is the highest price the counts can have, at
/// long-request rates where they may apply. `p`, `min` and `max` all round down to a
/// micro-dollar.
///
/// - [`Outcome::NotStarted`] always returns [`BurnEvidence::NotStarted`].
/// - `claude-code` with both `cost` and `tokens` and [`RateQuality::ExactModel`]
///   cross-checks the reported cost: complete tokens yield `Complete(cost.min(max))`, or
///   `Unknown` if `min` is over [`MAX_GRANT_BURN_MICROS`];
///   partial tokens yield `Complete(cost)` only when `cost >= min`, else `Unknown`.
/// - Any adapter with `Some(cost)` and `tokens == None` (or without exact-model
///   cross-check) yields `Complete(cost)`.
/// - Any adapter with `cost == None` and `Some(tokens)` yields `Unknown` under
///   [`RateQuality::TierFallback`] or overflow, `Complete(p)` when
///   [`tokens_complete`], `p` and `min` are equal before rounding and the input, cache
///   writes and cache reads add up to at most [`ModelRates::short_request_max`], if set,
///   else `LowerBound(min)`.
/// - Absence of both yields `Unknown`.
#[must_use]
pub fn burn_evidence(agent: &str, model: &Name, close: &Close) -> BurnEvidence {
    burn_evidence_and_rates(agent, model, close).0
}

/// Returns [`burn_evidence`] with the exact rates it looked up, for a caller that
/// needs both. Without tokens the rates are `None`, even for a known model.
pub(crate) fn burn_evidence_and_rates(
    agent: &str,
    model: &Name,
    close: &Close,
) -> (BurnEvidence, Option<ModelRates>) {
    if close.outcome() == Outcome::NotStarted {
        return (BurnEvidence::NotStarted, None);
    }
    // A lookup by digest hashes candidate names one by one, so skip it without tokens.
    let rates = close
        .tokens()
        .and_then(|_| lookup_model_rates(agent, model));
    (evidence_at_rates(agent, rates, close), rates)
}

fn evidence_at_rates(agent: &str, exact_rates: Option<ModelRates>, close: &Close) -> BurnEvidence {
    let cost = close
        .cost()
        .map(UsdMicros::get)
        .filter(|&c| c <= MAX_GRANT_BURN_MICROS);
    let tokens = close.tokens();

    match (cost, tokens) {
        (Some(c), Some(t)) if agent == "claude-code" => match exact_rates {
            Some(model_rates) if tokens_complete(agent, &t) => {
                // Only the lowest price can contradict a cost within the limit.
                let max_nano = min_price_tokens_u128(&t, model_rates)
                    .filter(|&min| min <= u128::from(MAX_GRANT_BURN_MICROS))
                    .and_then(|_| max_price_tokens_nano(&t, model_rates));
                match max_nano {
                    Some(nano) => BurnEvidence::Complete(
                        narrow_u64_bounded(nano / NANO_PER_MICRO, c).unwrap_or(c),
                    ),
                    None => BurnEvidence::Unknown,
                }
            }
            Some(model_rates) => match min_price_tokens_u128(&t, model_rates) {
                Some(min) if u128::from(c) >= min => BurnEvidence::Complete(c),
                _ => BurnEvidence::Unknown,
            },
            None => BurnEvidence::Complete(c),
        },
        (Some(c), _) => BurnEvidence::Complete(c),
        (None, Some(t)) => match exact_rates {
            None => BurnEvidence::Unknown,
            Some(model_rates) => {
                let Some(min) = min_price_tokens_u128(&t, model_rates)
                    .and_then(|micros| narrow_u64_bounded(micros, MAX_GRANT_BURN_MICROS))
                else {
                    return BurnEvidence::Unknown;
                };
                // Equal exact prices mean that no write's retention could change the amount.
                if tokens_complete(agent, &t)
                    && price_tokens_nano(&t, model_rates)
                        == price_tokens_nano(&t, lowest_rates(model_rates))
                    && !may_hold_a_long_request(&t, model_rates)
                {
                    BurnEvidence::Complete(min)
                } else {
                    BurnEvidence::LowerBound(min)
                }
            }
        },
        (None, None) => BurnEvidence::Unknown,
    }
}

// ---------------------------------------------------------------------------
// Account slots, bucket keys, quantizer, & capability breadth
// ---------------------------------------------------------------------------

/// Pool inputs for calibration and capacity projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolSpec {
    pub name: String,
    pub agent: String,
    pub kind: PoolKind,
    pub profile: Option<String>,
    pub reserve_bp: u32,
    pub monthly_allowance_micros: Option<u64>,
    pub monthly_spent_micros: Option<u64>,
    pub usable: bool,
    /// An exhaustion signal on this alias closes its slot in the pooled report.
    pub held: bool,
}

/// Whether a window was read under the agent default or a named profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Default,
    Profile,
}

impl PoolSpec {
    /// Account kind expected from a reading for this pool.
    #[must_use]
    pub fn account_kind(&self) -> AccountKind {
        if self.profile.is_some() {
            AccountKind::Profile
        } else {
            AccountKind::Default
        }
    }

    /// Account identity shared by configured aliases with the same agent and profile.
    #[must_use]
    pub fn account_slot(&self) -> AccountSlot {
        AccountSlot {
            agent: self.agent.clone(),
            account_key_sha256: self
                .profile
                .as_deref()
                .map(|profile| Name::of(profile).sha256()),
        }
    }
}

/// Hashes pool identity, reserve, monthly allowance, spend, and usability in canonical order.
///
/// Strings have big-endian `u64` byte lengths and optional values carry a
/// presence byte, so adjacent fields and absent values have distinct encodings.
#[must_use]
pub fn pools_fingerprint_sha256(pools: &[PoolSpec]) -> String {
    let mut entries: Vec<_> = pools
        .iter()
        .map(|pool| {
            (
                &pool.name,
                &pool.agent,
                pool.kind.to_string(),
                pool.profile.as_deref(),
                pool.reserve_bp,
                pool.monthly_allowance_micros,
                pool.monthly_spent_micros,
                pool.usable,
            )
        })
        .collect();
    entries.sort_unstable();
    let mut digest = Sha256::new();
    for (name, agent, kind, profile, reserve, allowance, spent, usable) in entries {
        for field in [name.as_str(), agent, &kind] {
            hash_pool_text(&mut digest, field);
        }
        digest.update([u8::from(profile.is_some())]);
        if let Some(profile) = profile {
            hash_pool_text(&mut digest, profile);
        }
        digest.update(reserve.to_be_bytes());
        for value in [allowance, spent] {
            digest.update([u8::from(value.is_some())]);
            if let Some(value) = value {
                digest.update(value.to_be_bytes());
            }
        }
        digest.update([u8::from(usable)]);
    }
    format!("{:x}", digest.finalize())
}

fn hash_pool_text(digest: &mut Sha256, text: &str) {
    // Rust targets have at most 64-bit pointer widths.
    let len = u64::try_from(text.len()).unwrap_or(u64::MAX);
    digest.update(len.to_be_bytes());
    digest.update(text.as_bytes());
}

/// Identifies one billing/subscription account for an agent adapter.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountSlot {
    /// Agent adapter id (e.g. `"claude-code"`, `"codex"`, `"antigravity"`).
    pub agent: String,
    /// Optional SHA-256 hex digest distinguishing non-default account profiles.
    #[serde(deserialize_with = "required")]
    pub account_key_sha256: Option<String>,
}

impl AccountSlot {
    /// The account used by an unprofiled grant for this agent.
    #[must_use]
    pub fn default_for_agent(agent: &str) -> Self {
        Self {
            agent: agent.to_owned(),
            account_key_sha256: None,
        }
    }
}

/// Reset cadence of a quota bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BucketPeriod {
    /// Five-hour rolling/session window.
    FiveHour,
    /// Seven-day weekly window.
    Week,
    /// Monthly allowance/budget window.
    Month,
}

/// Model-group sub-scope inside a subscription account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelScope {
    /// Anthropic Opus models.
    Opus,
    /// Anthropic Sonnet models.
    Sonnet,
    /// Anthropic Haiku models.
    Haiku,
    /// Anthropic Fable models.
    Fable,
    /// Hosted third-party models (such as Antigravity's Claude/GPT group).
    ThirdParty,
}

/// Usage scope measured by a quota bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BucketScope {
    /// Account-wide shared quota across all models of the agent.
    All,
    /// Model-group quota bucket.
    Model(ModelScope),
    /// Antigravity first-party Gemini quota bucket.
    Gemini,
    /// Monthly metered budget / allowance pool.
    Budget,
}

/// Full identity of a calibrated quota bucket.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BucketKey {
    /// Account slot owning this bucket.
    #[serde(deserialize_with = "object_field")]
    pub slot: AccountSlot,
    /// Reset period of the bucket.
    pub period: BucketPeriod,
    /// Model/usage scope covered by the bucket.
    pub scope: BucketScope,
}

/// Quantization granularity of a provider's reported usage percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowQuantum {
    /// Whole percentage points (`δ = 100 bp`, `Δp_min = 800 bp`).
    WholePercent,
    /// Hundredths of a percent (`δ = 1 bp`, `Δp_min = 50 bp`).
    Hundredth,
}

impl WindowQuantum {
    /// Quantizer step `δ` in basis points (`100` for whole percent, `1` for hundredth).
    #[must_use]
    pub const fn step_bp(self) -> u32 {
        match self {
            Self::WholePercent => QUANTUM_WHOLE_PERCENT_BP,
            Self::Hundredth => QUANTUM_HUNDREDTH_BP,
        }
    }

    /// Minimum meter movement `Δp_min = max(8 * δ, 50 bp)` required to emit a
    /// calibration sample (`800` for whole percent, `50` for hundredth).
    #[must_use]
    pub const fn min_movement_bp(self) -> u32 {
        let eight_steps = match self.step_bp().checked_mul(8) {
            Some(v) => v,
            None => u32::MAX,
        };
        if eight_steps > MIN_MOVEMENT_FLOOR_BP {
            eight_steps
        } else {
            MIN_MOVEMENT_FLOOR_BP
        }
    }

    /// Returns the window meter quantizer used by `agent`.
    #[must_use]
    pub fn for_agent(agent: &str) -> Self {
        match agent {
            "antigravity" => Self::Hundredth,
            _ => Self::WholePercent,
        }
    }
}

fn resolved_model_slug<'a>(agent: &str, model: &'a Name) -> Option<&'a str> {
    if let Some(text) = model.text() {
        return Some(canonical_model(agent, text));
    }
    lookup_model_rates(agent, model).map(|rates| rates.model)
}

fn claude_model_scope(slug: &str) -> Option<ModelScope> {
    if slug.starts_with("claude-opus") {
        Some(ModelScope::Opus)
    } else if slug.starts_with("claude-sonnet") {
        Some(ModelScope::Sonnet)
    } else if slug.starts_with("claude-haiku") {
        Some(ModelScope::Haiku)
    } else if slug.starts_with("claude-fable") {
        Some(ModelScope::Fable)
    } else {
        None
    }
}

/// Returns the `(BucketPeriod, BucketScope)` buckets drawn by running
/// `(agent, model)`.
///
/// - `claude-code`: `(FiveHour, All)`, `(Week, All)`, plus optional
///   `(Week, Model(Opus | Sonnet | Haiku | Fable))`.
/// - `codex`: `(FiveHour, All)`, `(Week, All)`.
/// - `antigravity`: `gemini-*` -> `(FiveHour, Gemini)` & `(Week, Gemini)`;
///   `claude-*` -> `(FiveHour, Model(ThirdParty))` & `(Week, Model(ThirdParty))`.
/// - `copilot`: `(Month, Budget)`.
/// - Unknown agent or unmapped Antigravity model: empty.
#[must_use]
pub fn buckets_for_model(agent: &str, model: &Name) -> Vec<(BucketPeriod, BucketScope)> {
    match agent {
        "claude-code" => {
            let mut buckets = vec![
                (BucketPeriod::FiveHour, BucketScope::All),
                (BucketPeriod::Week, BucketScope::All),
            ];
            if let Some(scope) = resolved_model_slug(agent, model).and_then(claude_model_scope) {
                buckets.push((BucketPeriod::Week, BucketScope::Model(scope)));
            }
            buckets
        }
        "codex" => vec![
            (BucketPeriod::FiveHour, BucketScope::All),
            (BucketPeriod::Week, BucketScope::All),
        ],
        "antigravity" => match resolved_model_slug(agent, model) {
            Some(slug) if slug.starts_with("gemini-") => vec![
                (BucketPeriod::FiveHour, BucketScope::Gemini),
                (BucketPeriod::Week, BucketScope::Gemini),
            ],
            Some(slug) if slug.starts_with("claude-") => vec![
                (
                    BucketPeriod::FiveHour,
                    BucketScope::Model(ModelScope::ThirdParty),
                ),
                (
                    BucketPeriod::Week,
                    BucketScope::Model(ModelScope::ThirdParty),
                ),
            ],
            _ => Vec::new(),
        },
        "copilot" => vec![(BucketPeriod::Month, BucketScope::Budget)],
        _ => Vec::new(),
    }
}

fn supported_effort_count(agent: &str, model: &str) -> u32 {
    if agent == "antigravity" {
        match model {
            "gemini-4-neon" | "gemini-4-hydrogen" => 4,
            "gemini-4-carbon" | "claude-opus-5-5" | "claude-sonnet-5-5" => 3,
            _ => 0,
        }
    } else {
        u32::try_from(Effort::ALL.len()).unwrap_or(0)
    }
}

/// Counts catalogued `(model, effort)` pairs sharing the bucket group drawn by
/// `(agent, model)`.
///
/// Narrower buckets rank lower so tie-breaking spends narrower capacity before
/// broader capacity: `6` (Antigravity 3P) < `11` (Antigravity Gemini) < `25`
/// (Codex and Copilot) < `40` (Claude Code) < `u32::MAX` (unknown).
#[must_use]
pub fn capability_breadth(agent: &str, model: &Name) -> u32 {
    let target_buckets = if agent == "antigravity" && model.text().is_none() {
        // A digest may name a priced model that Antigravity does not list. Its spend
        // still draws on the shared window, but its breadth is unknown.
        match lookup_model_rates(agent, model) {
            Some(rates) if lookup(agent, rates.model).is_some() => {
                buckets_for_model(agent, &Name::of(rates.model))
            }
            _ => return u32::MAX,
        }
    } else {
        buckets_for_model(agent, model)
    };
    let Some(&(primary_period, primary_scope)) = target_buckets.first() else {
        return u32::MAX;
    };
    let mut total = 0_u32;
    for entry in CATALOG {
        if entry.agent != agent {
            continue;
        }
        let entry_buckets = buckets_for_model(entry.agent, &Name::of(entry.model));
        if entry_buckets.contains(&(primary_period, primary_scope)) {
            let count = supported_effort_count(entry.agent, entry.model);
            total = match total.checked_add(count) {
                Some(sum) => sum,
                None => return u32::MAX,
            };
        }
    }
    if total == 0 { u32::MAX } else { total }
}

// ---------------------------------------------------------------------------
// LedgerView & continuous-load per-account sampler
// ---------------------------------------------------------------------------

/// Owned read-only projection of an open grant from the capacity ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenGrantView {
    /// Monotonic grant sequence number.
    pub seq: u64,
    /// Granted agent adapter id.
    pub agent: String,
    /// SHA-256 hex digest of the bound pool name, or `None` when unbound.
    pub pool_sha256: Option<String>,
    /// Model chosen for the granted candidate.
    pub model: Name,
    /// Grant timestamp in Unix seconds.
    pub grant_at: u64,
    /// Optional forecast hint in micro-dollars.
    pub expected_micros: Option<u64>,
}

/// Owned read-only projection of a closed grant from the capacity ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedGrantView {
    /// Monotonic grant sequence number.
    pub seq: u64,
    /// Granted agent adapter id.
    pub agent: String,
    /// SHA-256 hex digest of the bound pool name, or `None` when unbound.
    pub pool_sha256: Option<String>,
    /// Model chosen for the granted candidate.
    pub model: Name,
    /// Grant timestamp in Unix seconds.
    pub grant_at: u64,
    /// Close timestamp in Unix seconds.
    pub closed_at: u64,
    /// Optional forecast hint in micro-dollars.
    pub expected_micros: Option<u64>,
    /// Grant-local burn evidence computed from the close message.
    pub evidence: BurnEvidence,
    /// Reported close outcome.
    pub outcome: Outcome,
}

/// Owned snapshot of ledger grant state passed read-only into the calibrator.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LedgerView {
    /// Total number of grants issued by the ledger.
    pub grants_given: u64,
    /// Highest sequence number among closed grants observed.
    pub last_closed_seq: u64,
    /// Currently open grants.
    pub open: Vec<OpenGrantView>,
    /// Retained closed grants.
    pub closed: Vec<ClosedGrantView>,
}

/// Unassigned window meter observation fed into [`BucketSampler::ingest_reading`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingInput {
    /// Observation timestamp (`as_of` if present, else `received_at`) in Unix seconds.
    pub obs_time: u64,
    /// Local receipt timestamp in Unix seconds.
    pub received_at: u64,
    /// Whether the provider reading carried an authoritative `as_of` timestamp.
    pub as_of_present: bool,
    /// Reported percentage used in basis points (`0..=BP_SCALE`).
    pub used_bp: u32,
    /// Reported window reset timestamp in Unix seconds, if present.
    pub resets_at: Option<u64>,
}

/// Epoch-tagged window meter reading retained in a bucket's reading buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BucketReading {
    /// Observation timestamp (`as_of` if present, else `received_at`) in Unix seconds.
    pub obs_time: u64,
    /// Local receipt timestamp in Unix seconds.
    pub received_at: u64,
    /// Whether the provider reading carried an authoritative `as_of` timestamp.
    pub as_of_present: bool,
    /// Reported percentage used in basis points (`0..=BP_SCALE`).
    pub used_bp: u32,
    /// Reported window reset timestamp in Unix seconds, if present.
    #[serde(deserialize_with = "required")]
    pub resets_at: Option<u64>,
    /// Monotonic reset-epoch counter assigned by the sampler.
    pub epoch: u64,
}

/// One emitted calibration interval sample pairing meter movement with burn bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationSample {
    /// Anchor reading observation time in Unix seconds.
    pub from: u64,
    /// Closing reading observation time in Unix seconds.
    pub to: u64,
    /// Positive meter movement `R2.used_bp - R1.used_bp` in basis points.
    pub moved_bp: u32,
    /// Lower bound on our grant burn guaranteed settled into `[from, to]`, in micro-dollars.
    pub lo_micros: u64,
    /// Overlap-proportioned midpoint burn estimate in micro-dollars.
    pub mid_micros: u64,
    /// Upper bound on our grant burn that could have settled into `[from, to]`, in micro-dollars.
    pub hi_micros: u64,
    /// `true` when incomplete/unknown evidence or a timed-out open grant overlapped the interval.
    pub censored: bool,
    /// Calculation version ([`CALC_VERSION`]) that produced this sample.
    pub calc_version: u32,
}

/// Burn attribution computed for an interval `[from, to]` against a [`LedgerView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntervalBurn {
    /// Guaranteed settled burn (`[from, to - Λ]`) in micro-dollars.
    pub lo_micros: u64,
    /// Overlap-proportioned midpoint burn in micro-dollars.
    pub mid_micros: u64,
    /// Maximum potentially settled burn (`[from - Λ, to]`) in micro-dollars.
    pub hi_micros: u64,
    /// Whether any overlapping grant had unknown/lower-bound evidence or was a timed-out open.
    pub censored: bool,
}

fn default_slot_for_grant(agent: &str, pool_sha256: Option<&str>) -> AccountSlot {
    AccountSlot {
        agent: agent.to_owned(),
        account_key_sha256: pool_sha256.map(str::to_owned),
    }
}

struct BoundGrantPool<'a> {
    pool: &'a PoolSpec,
    slot: AccountSlot,
}

type GrantSlots<'a> = BTreeMap<&'a str, BTreeMap<String, BoundGrantPool<'a>>>;
type SlotResolver<'a> = dyn Fn(&str, Option<&str>) -> AccountSlot + 'a;

#[derive(Clone, Copy)]
enum GrantResolver<'a> {
    SlotOnly(&'a SlotResolver<'a>),
    Configured(&'a GrantSlots<'a>),
}

fn grant_matches_bucket(
    key: &BucketKey,
    agent: &str,
    pool_sha256: Option<&str>,
    model: &Name,
    resolver: GrantResolver<'_>,
) -> bool {
    if agent != key.slot.agent {
        return false;
    }
    let bucket = (key.period, key.scope);
    let draws_subscription = || {
        is_subscription_bucket(key.period, key.scope)
            && buckets_for_model(agent, model).contains(&bucket)
    };
    match (resolver, pool_sha256) {
        (GrantResolver::SlotOnly(slot_of), _) => {
            slot_of(agent, pool_sha256) == key.slot && draws_subscription()
        }
        (GrantResolver::Configured(_), None) => {
            key.slot.account_key_sha256.is_none() && draws_subscription()
        }
        (GrantResolver::Configured(slots), Some(digest)) => {
            // A binding names a pool. Its digest may also be the account key
            // of a different pool, so resolve the binding before using a slot.
            let Some(bound) = slots
                .get(agent)
                .and_then(|by_digest| by_digest.get(digest))
                .filter(|bound| bound.slot == key.slot)
            else {
                return false;
            };
            match bound.pool.kind {
                PoolKind::SubscriptionWindow => draws_subscription(),
                _ => {
                    bucket == (BucketPeriod::Month, BucketScope::Budget)
                        && monthly_budget_allowance(bound.pool).is_some()
                }
            }
        }
    }
}

fn open_grant_timed_out(grant_at: u64, now: u64) -> bool {
    now.checked_sub(grant_at)
        .is_some_and(|age| age >= OPEN_GRANT_CAP_SECS)
}

/// Returns the earliest `grant_at` among live open grants matching a
/// subscription window `key`, or `None` when no live grant holds it back.
///
/// Any open grant with `now - grant_at >= OPEN_GRANT_CAP_SECS` is treated as
/// timed out for sampling purposes without mutating `ledger.open`.
#[must_use]
pub fn live_open_horizon(key: &BucketKey, ledger: &LedgerView, now: u64) -> Option<u64> {
    live_open_horizon_with(key, ledger, now, default_slot_for_grant)
}

/// Variant of [`live_open_horizon`] with a custom slot resolver for subscription windows.
#[must_use]
pub fn live_open_horizon_with<F>(
    key: &BucketKey,
    ledger: &LedgerView,
    now: u64,
    slot_of: F,
) -> Option<u64>
where
    F: Fn(&str, Option<&str>) -> AccountSlot,
{
    live_open_horizon_resolved(key, ledger, now, GrantResolver::SlotOnly(&slot_of))
}

fn live_open_horizon_resolved(
    key: &BucketKey,
    ledger: &LedgerView,
    now: u64,
    resolver: GrantResolver<'_>,
) -> Option<u64> {
    let mut earliest: Option<u64> = None;
    for open in &ledger.open {
        if !grant_matches_bucket(
            key,
            &open.agent,
            open.pool_sha256.as_deref(),
            &open.model,
            resolver,
        ) {
            continue;
        }
        if open_grant_timed_out(open.grant_at, now) {
            continue;
        }
        earliest = Some(match earliest {
            Some(best) => best.min(open.grant_at),
            None => open.grant_at,
        });
    }
    earliest
}

/// Computes `(lo, mid, hi, censored)` grant burn attribution for subscription
/// window `key` over `[from, to]` against `ledger` at `now`.
///
/// - Grants wholly inside `[from, to - Λ]` (non-reversed clocks) contribute
///   100% of their known burn to `lo`, `mid`, and `hi`.
/// - Grants overlapping `[from - Λ, to]` contribute 100% to `hi` and an
///   overlap-proportioned share against `[from, to]` to `mid` (guarded against
///   zero duration and reversed clocks).
/// - `BurnEvidence::Unknown`, `BurnEvidence::LowerBound`, and timed-out open
///   grants whose capped span `[grant_at, grant_at + OPEN_GRANT_CAP_SECS]`
///   overlaps `[from - Λ, to]` set `censored = true`.
/// - Returns `None` if `to <= from` or if summing micro-dollars overflows `u64`.
#[must_use]
pub fn interval_burn(
    key: &BucketKey,
    from: u64,
    to: u64,
    ledger: &LedgerView,
    now: u64,
) -> Option<IntervalBurn> {
    interval_burn_with(key, from, to, ledger, now, default_slot_for_grant)
}

/// Variant of [`interval_burn`] with a custom slot resolver for subscription windows.
#[must_use]
pub fn interval_burn_with<F>(
    key: &BucketKey,
    from: u64,
    to: u64,
    ledger: &LedgerView,
    now: u64,
    slot_of: F,
) -> Option<IntervalBurn>
where
    F: Fn(&str, Option<&str>) -> AccountSlot,
{
    interval_burn_resolved(
        key,
        from,
        to,
        ledger,
        now,
        GrantResolver::SlotOnly(&slot_of),
    )
}

/// Computes interval burn for `key` using bindings resolved against `pools`.
/// Each eligible grant contributes once to its account slot and bucket.
/// Uses the settlement and overflow rules of [`interval_burn`].
#[must_use]
pub fn interval_burn_for_pools(
    key: &BucketKey,
    from: u64,
    to: u64,
    ledger: &LedgerView,
    now: u64,
    pools: &[PoolSpec],
) -> Option<IntervalBurn> {
    let slots = grant_slots(pools);
    interval_burn_resolved(
        key,
        from,
        to,
        ledger,
        now,
        GrantResolver::Configured(&slots),
    )
}

fn interval_burn_resolved(
    key: &BucketKey,
    from: u64,
    to: u64,
    ledger: &LedgerView,
    now: u64,
    resolver: GrantResolver<'_>,
) -> Option<IntervalBurn> {
    if to <= from {
        return None;
    }
    let hi_start = from.saturating_sub(SETTLE_LAG_SECS);
    let lo_end = to.checked_sub(SETTLE_LAG_SECS);

    let mut lo_total = 0_u64;
    let mut mid_total = 0_u64;
    let mut hi_total = 0_u64;
    let mut censored = false;

    for closed in &ledger.closed {
        if !grant_matches_bucket(
            key,
            &closed.agent,
            closed.pool_sha256.as_deref(),
            &closed.model,
            resolver,
        ) {
            continue;
        }
        let reversed = closed.closed_at < closed.grant_at;
        let (s, e) = if reversed {
            (closed.closed_at, closed.grant_at)
        } else {
            (closed.grant_at, closed.closed_at)
        };
        if e < hi_start || s > to {
            continue;
        }

        let (burn_opt, grant_censors) = match closed.evidence {
            BurnEvidence::NotStarted => continue,
            BurnEvidence::Complete(b) => (Some(b), false),
            BurnEvidence::LowerBound(b) => (Some(b), true),
            BurnEvidence::Unknown => (None, true),
        };
        if grant_censors {
            censored = true;
        }
        let Some(burn) = burn_opt else {
            continue;
        };

        hi_total = hi_total.checked_add(burn)?;

        let wholly_settled =
            !reversed && lo_end.is_some_and(|end_bound| s >= from && e <= end_bound);
        if wholly_settled {
            lo_total = lo_total.checked_add(burn)?;
            mid_total = mid_total.checked_add(burn)?;
        } else {
            let mid_share = overlap_mid_share(burn, s, e, from, to)?;
            mid_total = mid_total.checked_add(mid_share)?;
        }
    }

    for open in &ledger.open {
        if !grant_matches_bucket(
            key,
            &open.agent,
            open.pool_sha256.as_deref(),
            &open.model,
            resolver,
        ) {
            continue;
        }
        if !open_grant_timed_out(open.grant_at, now) {
            continue;
        }
        let cap_end = open.grant_at.saturating_add(OPEN_GRANT_CAP_SECS);
        if open.grant_at <= to && cap_end >= hi_start {
            censored = true;
        }
    }

    Some(IntervalBurn {
        lo_micros: lo_total,
        mid_micros: mid_total,
        hi_micros: hi_total,
        censored,
    })
}

fn overlap_mid_share(burn: u64, s: u64, e: u64, from: u64, to: u64) -> Option<u64> {
    if s == e {
        return Some(if s >= from && s <= to { burn } else { 0 });
    }
    let ov_start = s.max(from);
    let ov_end = e.min(to);
    if ov_end <= ov_start {
        return Some(0);
    }
    let ov = u128::from(ov_end.checked_sub(ov_start)?);
    let dur = u128::from(e.checked_sub(s)?);
    let num = u128::from(burn).checked_mul(ov)?;
    let share = num.checked_div(dur)?;
    u64::try_from(share).ok()
}

fn has_boundary_activity(
    key: &BucketKey,
    at: u64,
    ledger: &LedgerView,
    now: u64,
    resolver: GrantResolver<'_>,
) -> bool {
    let start = at.saturating_sub(SETTLE_LAG_SECS);
    for closed in &ledger.closed {
        if closed.evidence == BurnEvidence::NotStarted {
            continue;
        }
        if !grant_matches_bucket(
            key,
            &closed.agent,
            closed.pool_sha256.as_deref(),
            &closed.model,
            resolver,
        ) {
            continue;
        }
        let (s, e) = if closed.closed_at < closed.grant_at {
            (closed.closed_at, closed.grant_at)
        } else {
            (closed.grant_at, closed.closed_at)
        };
        if e >= start && s <= at {
            return true;
        }
    }
    for open in &ledger.open {
        if !grant_matches_bucket(
            key,
            &open.agent,
            open.pool_sha256.as_deref(),
            &open.model,
            resolver,
        ) {
            continue;
        }
        let cap_end = if open_grant_timed_out(open.grant_at, now) {
            open.grant_at.saturating_add(OPEN_GRANT_CAP_SECS)
        } else {
            now.max(at)
        };
        if open.grant_at <= at && cap_end >= start {
            return true;
        }
    }
    false
}

/// Determines whether a new reading (`obs_new > prev.obs_time`) belongs to the
/// same window reset epoch as `prev`.
///
/// - A falling meter (`new_used_bp < prev.used_bp`) always starts a new epoch.
/// - Matching `resets_at` within [`RESET_JITTER_SECS`] keeps the epoch.
/// - A clean idle transition (`prev.used_bp == 0 && prev.resets_at.is_none()`)
///   keeps the epoch.
#[must_use]
pub fn same_epoch(prev: &BucketReading, new_used_bp: u32, new_resets_at: Option<u64>) -> bool {
    if new_used_bp < prev.used_bp {
        return false;
    }
    match (prev.resets_at, new_resets_at) {
        (Some(rp), Some(rn)) => rp.abs_diff(rn) <= RESET_JITTER_SECS,
        (None, Some(_)) | (None, None) => prev.used_bp == 0,
        (Some(_), None) => false,
    }
}

/// Per-bucket continuous-load sampler state: bounded reading ring, current
/// interval anchor, and bounded calibration sample ring.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BucketSampler {
    /// Bounded buffer of accepted readings (at most [`MAX_READINGS_PER_BUCKET`]).
    #[serde(deserialize_with = "object_list")]
    pub readings: VecDeque<BucketReading>,
    /// Current unsaturated interval anchor, or `None` if no valid anchor exists.
    #[serde(deserialize_with = "optional_object")]
    pub anchor: Option<BucketReading>,
    /// Bounded buffer of emitted samples (at most [`MAX_SAMPLES_PER_BUCKET`]).
    #[serde(deserialize_with = "object_list")]
    pub samples: VecDeque<CalibrationSample>,
}

impl BucketSampler {
    /// Creates an empty per-bucket sampler.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the retained samples as a contiguous vector in chronological order.
    #[must_use]
    pub fn samples_vec(&self) -> Vec<CalibrationSample> {
        self.samples.iter().copied().collect()
    }

    fn last_reading(&self) -> Option<&BucketReading> {
        // Persistence can trim the whole ring when a detached anchor survives.
        self.readings.back().or(self.anchor.as_ref())
    }

    /// Ingests one reading for `key`, enforces epoch continuity and saturated
    /// exclusion, and harvests any newly resolved [`CalibrationSample`]s.
    pub fn ingest_reading(
        &mut self,
        key: &BucketKey,
        input: ReadingInput,
        ledger: &LedgerView,
        now: u64,
    ) -> Vec<CalibrationSample> {
        self.ingest_reading_with(key, input, ledger, now, default_slot_for_grant)
    }

    /// Variant of [`Self::ingest_reading`] with a custom slot resolver for subscription windows.
    pub fn ingest_reading_with<F>(
        &mut self,
        key: &BucketKey,
        input: ReadingInput,
        ledger: &LedgerView,
        now: u64,
        slot_of: F,
    ) -> Vec<CalibrationSample>
    where
        F: Fn(&str, Option<&str>) -> AccountSlot,
    {
        self.ingest_reading_resolved(key, input, ledger, now, GrantResolver::SlotOnly(&slot_of))
    }

    fn ingest_reading_resolved(
        &mut self,
        key: &BucketKey,
        input: ReadingInput,
        ledger: &LedgerView,
        now: u64,
        resolver: GrantResolver<'_>,
    ) -> Vec<CalibrationSample> {
        if input.used_bp > BP_SCALE {
            return Vec::new();
        }
        if input.as_of_present
            && input.obs_time > input.received_at.saturating_add(CLOCK_AHEAD_MAX_SECS)
        {
            return Vec::new();
        }
        let previous = self.last_reading();
        if let Some(prev) = previous {
            if input.obs_time <= prev.obs_time {
                return Vec::new();
            }
        }

        let (epoch, epoch_changed) = match previous {
            None => (0_u64, true),
            Some(prev) => {
                if same_epoch(prev, input.used_bp, input.resets_at) {
                    (prev.epoch, false)
                } else {
                    let Some(next_epoch) = prev.epoch.checked_add(1) else {
                        return Vec::new();
                    };
                    (next_epoch, true)
                }
            }
        };

        let mut emitted = Vec::new();
        if epoch_changed && self.anchor.is_some() {
            emitted.extend(self.harvest_samples_resolved(key, ledger, now, resolver));
        }

        let reading = BucketReading {
            obs_time: input.obs_time,
            received_at: input.received_at,
            as_of_present: input.as_of_present,
            used_bp: input.used_bp,
            resets_at: input.resets_at,
            epoch,
        };
        self.readings.push_back(reading);
        while self.readings.len() > MAX_READINGS_PER_BUCKET {
            self.readings.pop_front();
        }

        if epoch_changed || self.anchor.is_none() {
            self.anchor = if reading.used_bp < BP_SCALE {
                Some(reading)
            } else {
                None
            };
        }

        emitted.extend(self.harvest_samples_resolved(key, ledger, now, resolver));
        emitted
    }

    /// Scans buffered readings in the current anchor epoch up to the resolved
    /// horizon and emits any samples passing the strict boundary gate.
    pub fn harvest_samples(
        &mut self,
        key: &BucketKey,
        ledger: &LedgerView,
        now: u64,
    ) -> Vec<CalibrationSample> {
        self.harvest_samples_with(key, ledger, now, default_slot_for_grant)
    }

    /// Variant of [`Self::harvest_samples`] with a custom slot resolver for subscription windows.
    pub fn harvest_samples_with<F>(
        &mut self,
        key: &BucketKey,
        ledger: &LedgerView,
        now: u64,
        slot_of: F,
    ) -> Vec<CalibrationSample>
    where
        F: Fn(&str, Option<&str>) -> AccountSlot,
    {
        self.harvest_samples_resolved(key, ledger, now, GrantResolver::SlotOnly(&slot_of))
    }

    fn harvest_samples_resolved(
        &mut self,
        key: &BucketKey,
        ledger: &LedgerView,
        now: u64,
        resolver: GrantResolver<'_>,
    ) -> Vec<CalibrationSample> {
        let Some(mut anchor) = self.anchor else {
            return Vec::new();
        };
        let quantum = WindowQuantum::for_agent(&key.slot.agent);
        let delta_p_min = quantum.min_movement_bp();
        let two_delta_p_min = delta_p_min.saturating_mul(2);
        let horizon = live_open_horizon_resolved(key, ledger, now, resolver);

        let candidates: Vec<BucketReading> = self
            .readings
            .iter()
            .copied()
            .filter(|r| {
                r.epoch == anchor.epoch
                    && r.obs_time > anchor.obs_time
                    && r.used_bp < BP_SCALE
                    && horizon.is_none_or(|h| r.obs_time < h)
            })
            .collect();

        let mut emitted = Vec::new();
        for r2 in candidates {
            if r2.obs_time <= anchor.obs_time {
                continue;
            }
            let Some(moved_bp) = r2.used_bp.checked_sub(anchor.used_bp) else {
                continue;
            };

            if anchor.used_bp == 0
                && anchor.resets_at.is_none()
                && r2.used_bp == 0
                && r2.resets_at.is_none()
                && !has_boundary_activity(key, r2.obs_time, ledger, now, resolver)
            {
                anchor = r2;
                self.anchor = Some(r2);
                continue;
            }

            let Some(burn) =
                interval_burn_resolved(key, anchor.obs_time, r2.obs_time, ledger, now, resolver)
            else {
                continue;
            };

            if burn.lo_micros == 0 {
                if burn.hi_micros == 0 && moved_bp >= two_delta_p_min {
                    anchor = r2;
                    self.anchor = Some(r2);
                }
                continue;
            }

            let tight = match (
                u128::from(burn.lo_micros).checked_mul(BOUNDARY_LO_NUM),
                u128::from(burn.hi_micros).checked_mul(BOUNDARY_HI_NUM),
            ) {
                (Some(lhs), Some(rhs)) => lhs >= rhs,
                _ => false,
            };

            if moved_bp >= delta_p_min && tight {
                let sample = CalibrationSample {
                    from: anchor.obs_time,
                    to: r2.obs_time,
                    moved_bp,
                    lo_micros: burn.lo_micros,
                    mid_micros: burn.mid_micros,
                    hi_micros: burn.hi_micros,
                    censored: burn.censored,
                    calc_version: CALC_VERSION,
                };
                self.samples.push_back(sample);
                while self.samples.len() > MAX_SAMPLES_PER_BUCKET {
                    self.samples.pop_front();
                }
                emitted.push(sample);
                anchor = r2;
                self.anchor = Some(r2);
            }
        }
        emitted
    }
}

// ---------------------------------------------------------------------------
// Total frontier, recent yield Y, priors, T3 ratio chain, stability, shadow
// ---------------------------------------------------------------------------

/// Calibration maturity state of a [`BucketEstimate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationStatus {
    /// No active samples; resting on prior.
    Prior,
    /// Active samples exist, but bounds are still forming or inconsistent.
    Estimating,
    /// Frontier bounds agree with `>= 3` samples and `>= 3 * Δp_min` movement.
    Consistent,
    /// Exact configured allowance rather than sampled capacity.
    Exact,
    /// Capacity cannot be estimated.
    Unknown,
}

/// Calibrated capacity frontier and routing capacity for one bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BucketEstimate {
    /// Maturity status of this estimate.
    pub status: CalibrationStatus,
    /// Point estimate of bucket capacity in micro-dollars, when defined.
    pub size_micros: Option<u64>,
    /// Robust lower frontier `L` in micro-dollars, when `>= 1` active sample exists.
    pub lower_micros: Option<u64>,
    /// Robust upper frontier `H` in micro-dollars, when `>= 2` uncensored samples
    /// exist and bounds are consistent (`L <= H`).
    pub upper_micros: Option<u64>,
    /// Recent yield `Y` in micro-dollars from the newest `<= 3` uncensored samples.
    pub recent_yield_micros: Option<u64>,
    /// Capacity used for routing. The floor applies to subscription estimates.
    pub route_capacity_micros: u64,
    /// Count of valid active samples considered.
    pub active_samples: u32,
    /// Count of uncensored active samples considered.
    pub uncensored_samples: u32,
    /// Count of uncensored active samples in the agreeing set `K`.
    pub agreeing_samples: u32,
    /// `true` when `raw_H < L` (`TH-13` inverted bounds).
    pub inconsistent_bounds: bool,
}

impl BucketEstimate {
    /// Constructs an exact-allowance bucket estimate (e.g. configured monthly budget).
    #[must_use]
    pub fn exact(allowance_micros: u64) -> Self {
        let clamped = allowance_micros.min(MAX_CAPACITY_MICROS);
        Self {
            status: CalibrationStatus::Exact,
            size_micros: Some(clamped),
            lower_micros: Some(clamped),
            upper_micros: Some(clamped),
            recent_yield_micros: Some(clamped),
            route_capacity_micros: clamped,
            active_samples: 0,
            uncensored_samples: 0,
            agreeing_samples: 0,
            inconsistent_bounds: false,
        }
    }

    /// Constructs an unknown bucket estimate with floor routing capacity.
    #[must_use]
    pub fn unknown() -> Self {
        Self {
            status: CalibrationStatus::Unknown,
            size_micros: None,
            lower_micros: None,
            upper_micros: None,
            recent_yield_micros: None,
            route_capacity_micros: MIN_CAPACITY_MICROS,
            active_samples: 0,
            uncensored_samples: 0,
            agreeing_samples: 0,
            inconsistent_bounds: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct EvaluatedSample {
    index: usize,
    to: u64,
    moved_bp: u32,
    mid_micros: u64,
    l_i: u64,
    m_i: u64,
    u_i: Option<u64>,
}

fn evaluate_active_samples(
    samples: &[CalibrationSample],
    quantum: WindowQuantum,
    now: u64,
) -> Vec<EvaluatedSample> {
    let delta = quantum.step_bp();
    let max_to = now.saturating_add(CLOCK_AHEAD_MAX_SECS);
    let mut evaluated = Vec::new();

    for (index, sample) in samples.iter().enumerate() {
        if sample.calc_version != CALC_VERSION {
            continue;
        }
        if sample.to <= sample.from || sample.to > max_to {
            continue;
        }
        if now
            .checked_sub(sample.to)
            .is_some_and(|age| age > SAMPLE_MAX_AGE_SECS)
        {
            continue;
        }
        if sample.moved_bp <= delta || sample.moved_bp > BP_SCALE {
            continue;
        }
        if sample.lo_micros == 0
            || sample.lo_micros > sample.mid_micros
            || sample.mid_micros > sample.hi_micros
        {
            continue;
        }

        let Some(den_l) = u128::from(sample.moved_bp).checked_add(u128::from(delta)) else {
            continue;
        };
        let Some(num_l) = u128::from(sample.lo_micros).checked_mul(u128::from(BP_SCALE)) else {
            continue;
        };
        let Some(l_raw) = num_l.checked_div(den_l) else {
            continue;
        };
        let l_i = clamp_u128_to_max(l_raw, MAX_CAPACITY_MICROS);

        let Some(num_m) = u128::from(sample.mid_micros).checked_mul(u128::from(BP_SCALE)) else {
            continue;
        };
        let Some(m_raw) = num_m.checked_div(u128::from(sample.moved_bp)) else {
            continue;
        };
        let m_i = clamp_u128_to_max(m_raw, MAX_CAPACITY_MICROS);

        let u_i = if sample.censored {
            None
        } else {
            let Some(den_u) = u128::from(sample.moved_bp).checked_sub(u128::from(delta)) else {
                continue;
            };
            let Some(num_u) = u128::from(sample.hi_micros).checked_mul(u128::from(BP_SCALE)) else {
                continue;
            };
            let Some(u_raw) = div_ceil_u128(num_u, den_u) else {
                continue;
            };
            Some(clamp_u128_to_max(u_raw, MAX_CAPACITY_MICROS))
        };

        evaluated.push(EvaluatedSample {
            index,
            to: sample.to,
            moved_bp: sample.moved_bp,
            mid_micros: sample.mid_micros,
            l_i,
            m_i,
            u_i,
        });
    }
    evaluated
}

fn route_capacity_for_period(
    period: BucketPeriod,
    prior_micros: u64,
    lower: Option<u64>,
    recent_yield: Option<u64>,
) -> u64 {
    let half_prior = prior_micros.checked_div(2).unwrap_or(0);
    let raw = match period {
        BucketPeriod::FiveHour => recent_yield.unwrap_or(half_prior),
        BucketPeriod::Week | BucketPeriod::Month => match (lower, recent_yield) {
            (Some(l), Some(y)) => l.min(y),
            (Some(l), None) => l,
            (None, Some(y)) => y,
            (None, None) => half_prior,
        },
    };
    raw.clamp(MIN_CAPACITY_MICROS, MAX_CAPACITY_MICROS)
}

/// Computes the total, `TH-13`-safe calibration frontier and recent yield `Y`
/// from `samples` at `now`.
///
/// Never panics on empty, censored, stale, extreme, or inverted (`raw_H < L`)
/// inputs.
#[must_use]
pub fn compute_frontier(
    samples: &[CalibrationSample],
    quantum: WindowQuantum,
    prior_micros: u64,
    period: BucketPeriod,
    now: u64,
) -> BucketEstimate {
    let prior = prior_micros.min(MAX_CAPACITY_MICROS);
    let active = evaluate_active_samples(samples, quantum, now);
    if active.is_empty() {
        return BucketEstimate {
            status: CalibrationStatus::Prior,
            size_micros: Some(prior),
            lower_micros: None,
            upper_micros: None,
            recent_yield_micros: None,
            route_capacity_micros: route_capacity_for_period(period, prior, None, None),
            active_samples: 0,
            uncensored_samples: 0,
            agreeing_samples: 0,
            inconsistent_bounds: false,
        };
    }

    let mut sorted_l: Vec<u64> = active.iter().map(|s| s.l_i).collect();
    sorted_l.sort_unstable();
    let l = if sorted_l.len() >= 2 {
        sorted_l
            .len()
            .checked_sub(2)
            .and_then(|idx| sorted_l.get(idx).copied())
            .unwrap_or(0)
    } else {
        sorted_l.first().copied().unwrap_or(0)
    };

    let mut uncensored: Vec<EvaluatedSample> =
        active.iter().copied().filter(|s| s.u_i.is_some()).collect();
    let mut sorted_u: Vec<u64> = uncensored.iter().filter_map(|s| s.u_i).collect();
    sorted_u.sort_unstable();
    let raw_h = sorted_u.get(1).copied();

    uncensored.sort_by_key(|s| (s.to, s.index));
    let recent_yield = compute_recent_yield(&uncensored);

    let active_count = u32::try_from(active.len()).unwrap_or(u32::MAX);
    let uncensored_count = u32::try_from(uncensored.len()).unwrap_or(u32::MAX);
    let v0 = u128::from(quantum.min_movement_bp());

    match raw_h {
        None => {
            let (mid_sum, v_sum) = sum_mid_and_v(&uncensored);
            let shrunk = shrunk_estimate(mid_sum, v_sum, prior, v0);
            let size = shrunk.max(l);
            BucketEstimate {
                status: CalibrationStatus::Estimating,
                size_micros: Some(size),
                lower_micros: Some(l),
                upper_micros: None,
                recent_yield_micros: recent_yield,
                route_capacity_micros: route_capacity_for_period(
                    period,
                    prior,
                    Some(l),
                    recent_yield,
                ),
                active_samples: active_count,
                uncensored_samples: uncensored_count,
                agreeing_samples: 0,
                inconsistent_bounds: false,
            }
        }
        Some(h) if h < l => BucketEstimate {
            status: CalibrationStatus::Estimating,
            size_micros: Some(l.max(prior)),
            lower_micros: Some(l),
            upper_micros: None,
            recent_yield_micros: recent_yield,
            route_capacity_micros: route_capacity_for_period(period, prior, Some(l), recent_yield),
            active_samples: active_count,
            uncensored_samples: uncensored_count,
            agreeing_samples: 0,
            inconsistent_bounds: true,
        },
        Some(h) => {
            let l_rhs = u128::from(l).checked_mul(AGREEMENT_DEN);
            let agreeing: Vec<EvaluatedSample> = uncensored
                .iter()
                .copied()
                .filter(|s| {
                    let Some(u_val) = s.u_i else {
                        return false;
                    };
                    let u_lhs = u128::from(u_val).checked_mul(AGREEMENT_NUM);
                    let agrees_lower = match (u_lhs, l_rhs) {
                        (Some(lhs), Some(rhs)) => lhs >= rhs,
                        _ => false,
                    };
                    agrees_lower && s.l_i <= h
                })
                .collect();

            let agreeing_count = u32::try_from(agreeing.len()).unwrap_or(u32::MAX);
            let (mid_k, v_k) = sum_mid_and_v(&agreeing);
            let min_v_k = v0.saturating_mul(3);

            let (status, size) = if agreeing.is_empty() || v_k == 0 {
                (CalibrationStatus::Estimating, prior.clamp(l, h))
            } else if agreeing.len() < 3 || v_k < min_v_k {
                let shrunk = shrunk_estimate(mid_k, v_k, prior, v0);
                (CalibrationStatus::Estimating, shrunk.clamp(l, h))
            } else {
                let raw_r = ratio_estimate(mid_k, v_k).unwrap_or(prior);
                (CalibrationStatus::Consistent, raw_r.clamp(l, h))
            };

            BucketEstimate {
                status,
                size_micros: Some(size),
                lower_micros: Some(l),
                upper_micros: Some(h),
                recent_yield_micros: recent_yield,
                route_capacity_micros: route_capacity_for_period(
                    period,
                    prior,
                    Some(l),
                    recent_yield,
                ),
                active_samples: active_count,
                uncensored_samples: uncensored_count,
                agreeing_samples: agreeing_count,
                inconsistent_bounds: false,
            }
        }
    }
}

fn compute_recent_yield(chronological_uncensored: &[EvaluatedSample]) -> Option<u64> {
    let take = chronological_uncensored.len().min(3);
    let start = chronological_uncensored.len().checked_sub(take)?;
    let tail = chronological_uncensored.get(start..)?;
    match tail {
        [] => None,
        [a] => Some(a.m_i),
        [a, b] => Some(a.m_i.min(b.m_i)),
        [a, b, c] => Some(median3(a.m_i, b.m_i, c.m_i)),
        _ => None,
    }
}

fn sum_mid_and_v(items: &[EvaluatedSample]) -> (u128, u128) {
    let mut mid_sum = 0_u128;
    let mut v_sum = 0_u128;
    for item in items {
        mid_sum = mid_sum.saturating_add(u128::from(item.mid_micros));
        v_sum = v_sum.saturating_add(u128::from(item.moved_bp));
    }
    (mid_sum, v_sum)
}

fn shrunk_estimate(mid_sum: u128, v_sum: u128, prior_micros: u64, v0: u128) -> u64 {
    let Some(num_samples) = mid_sum.checked_mul(u128::from(BP_SCALE)) else {
        return MAX_CAPACITY_MICROS;
    };
    let Some(num_prior) = u128::from(prior_micros).checked_mul(v0) else {
        return MAX_CAPACITY_MICROS;
    };
    let Some(num) = num_samples.checked_add(num_prior) else {
        return MAX_CAPACITY_MICROS;
    };
    let Some(den) = v_sum.checked_add(v0) else {
        return prior_micros.min(MAX_CAPACITY_MICROS);
    };
    match num.checked_div(den) {
        Some(q) => clamp_u128_to_max(q, MAX_CAPACITY_MICROS),
        None => prior_micros.min(MAX_CAPACITY_MICROS),
    }
}

fn ratio_estimate(mid_k: u128, v_k: u128) -> Option<u64> {
    let num = mid_k.checked_mul(u128::from(BP_SCALE))?;
    let q = num.checked_div(v_k)?;
    Some(clamp_u128_to_max(q, MAX_CAPACITY_MICROS))
}

/// Conservative shipped capacity prior in micro-dollars for `(agent, period, scope)`.
///
/// Weekly priors for scopes that also carry a 5-hour window equal `8x` their
/// 5-hour prior ([`DEFAULT_WEEK_TO_5H_RATIO_MILLIS`]).
#[must_use]
pub fn shipped_prior_micros(agent: &str, period: BucketPeriod, scope: BucketScope) -> u64 {
    match (agent, period, scope) {
        ("claude-code", BucketPeriod::FiveHour, BucketScope::All) => 40_000_000,
        ("claude-code", BucketPeriod::Week, BucketScope::All) => 320_000_000,
        ("claude-code", BucketPeriod::Week, BucketScope::Model(ModelScope::Opus)) => 160_000_000,
        ("claude-code", BucketPeriod::Week, BucketScope::Model(ModelScope::Fable)) => 160_000_000,
        ("claude-code", BucketPeriod::Week, BucketScope::Model(ModelScope::Sonnet)) => 240_000_000,
        ("claude-code", BucketPeriod::Week, BucketScope::Model(ModelScope::Haiku)) => 200_000_000,
        ("codex", BucketPeriod::FiveHour, BucketScope::All) => 30_000_000,
        ("codex", BucketPeriod::Week, BucketScope::All) => 240_000_000,
        ("antigravity", BucketPeriod::FiveHour, BucketScope::Gemini) => 25_000_000,
        ("antigravity", BucketPeriod::Week, BucketScope::Gemini) => 200_000_000,
        ("antigravity", BucketPeriod::FiveHour, BucketScope::Model(ModelScope::ThirdParty)) => {
            15_000_000
        }
        ("antigravity", BucketPeriod::Week, BucketScope::Model(ModelScope::ThirdParty)) => {
            120_000_000
        }
        ("copilot", BucketPeriod::Month, BucketScope::Budget) => 40_000_000,
        (_, BucketPeriod::FiveHour, _) => 20_000_000,
        (_, BucketPeriod::Week, _) => 160_000_000,
        (_, BucketPeriod::Month, _) => 40_000_000,
    }
}

/// One aligned `T3` movement pair observing both the 5-hour and weekly meters
/// over the same interval `[from, to]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatioPair {
    /// Interval start in Unix seconds.
    pub from: u64,
    /// Interval end in Unix seconds.
    pub to: u64,
    /// Observed 5-hour movement in basis points.
    pub moved_5h_bp: u32,
    /// Observed weekly movement in basis points.
    pub moved_week_bp: u32,
    /// Derived weekly-to-5-hour ratio in milli-units (`MIN_RATIO_MILLIS..=MAX_RATIO_MILLIS`).
    pub ratio_millis: u64,
}

/// Validates and records an aligned `(5h, week)` movement pair into `pairs`,
/// capping retention at [`MAX_RATIO_PAIRS_PER_ACCOUNT`].
///
/// Returns `None` if `to <= from`, movements fail the quantizer minimums or
/// exceed [`BP_SCALE`], or the derived ratio lies outside
/// `MIN_RATIO_MILLIS..=MAX_RATIO_MILLIS`.
pub fn record_ratio_pair(
    pairs: &mut VecDeque<RatioPair>,
    from: u64,
    to: u64,
    moved_5h_bp: u32,
    moved_week_bp: u32,
    quantum: WindowQuantum,
) -> Option<RatioPair> {
    if pairs.back().is_some_and(|previous| from < previous.to) {
        return None;
    }
    let pair = checked_ratio_pair(from, to, moved_5h_bp, moved_week_bp, quantum)?;
    pairs.push_back(pair);
    while pairs.len() > MAX_RATIO_PAIRS_PER_ACCOUNT {
        pairs.pop_front();
    }
    Some(pair)
}

fn checked_ratio_pair(
    from: u64,
    to: u64,
    moved_5h_bp: u32,
    moved_week_bp: u32,
    quantum: WindowQuantum,
) -> Option<RatioPair> {
    if to <= from {
        return None;
    }
    if moved_5h_bp < quantum.min_movement_bp() || moved_5h_bp > BP_SCALE {
        return None;
    }
    if moved_week_bp < quantum.step_bp() || moved_week_bp > BP_SCALE {
        return None;
    }
    let ratio_u128 = u128::from(moved_5h_bp)
        .checked_mul(RATIO_MILLIS_SCALE)?
        .checked_div(u128::from(moved_week_bp))?;
    let ratio_millis = u64::try_from(ratio_u128).ok()?;
    if !(MIN_RATIO_MILLIS..=MAX_RATIO_MILLIS).contains(&ratio_millis) {
        return None;
    }
    Some(RatioPair {
        from,
        to,
        moved_5h_bp,
        moved_week_bp,
        ratio_millis,
    })
}

/// Computes the median active `T3` weekly-to-5-hour ratio in milli-units from
/// `pairs` at `now`, returning `None` when no valid unexpired pair exists.
#[must_use]
pub fn effective_ratio_millis(pairs: &[RatioPair], now: u64) -> Option<u64> {
    let max_to = now.saturating_add(CLOCK_AHEAD_MAX_SECS);
    let mut valid: Vec<u64> = pairs
        .iter()
        .filter(|pair| {
            pair.to > pair.from
                && pair.to <= max_to
                && !now
                    .checked_sub(pair.to)
                    .is_some_and(|age| age > SAMPLE_MAX_AGE_SECS)
                && (MIN_RATIO_MILLIS..=MAX_RATIO_MILLIS).contains(&pair.ratio_millis)
        })
        .map(|pair| pair.ratio_millis)
        .collect();
    if valid.is_empty() {
        return None;
    }
    valid.sort_unstable();
    let mid = valid.len().checked_div(2)?;
    if valid.len().checked_rem(2) == Some(1) {
        valid.get(mid).copied()
    } else {
        let lo = valid.get(mid.checked_sub(1)?).copied()?;
        let hi = valid.get(mid).copied()?;
        let sum = u128::from(lo).checked_add(u128::from(hi))?;
        let avg = sum.checked_div(2)?;
        u64::try_from(avg).ok()
    }
}

/// Which rung of the 4-step weekly prior `C0` chain supplied the prior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeeklyPriorStep {
    /// Step 1: account's calibrated 5-hour capacity times account's measured `T3` ratio.
    Measured5hAndMeasuredRatio,
    /// Step 2: account's calibrated 5-hour capacity times [`DEFAULT_WEEK_TO_5H_RATIO_MILLIS`].
    Measured5hAndDefaultRatio,
    /// Step 3: shipped 5-hour prior times account's measured `T3` ratio.
    Shipped5hAndMeasuredRatio,
    /// Step 4: shipped weekly prior ([`shipped_prior_micros`]).
    ShippedWeeklyPrior,
}

fn scale_capacity_by_ratio(base_5h_micros: u64, ratio_millis: u64) -> u64 {
    let scaled = u128::from(base_5h_micros)
        .checked_mul(u128::from(ratio_millis))
        .and_then(|num| num.checked_div(RATIO_MILLIS_SCALE));
    match scaled {
        Some(val) => clamp_u128_to_max(val, MAX_CAPACITY_MICROS).max(MIN_CAPACITY_MICROS),
        None => MAX_CAPACITY_MICROS,
    }
}

/// Evaluates the 4-step weekly `C0` prior chain for `(agent, scope)`.
///
/// 1. Measured 5-hour estimate × measured `T3` ratio.
/// 2. Measured 5-hour estimate × [`DEFAULT_WEEK_TO_5H_RATIO_MILLIS`].
/// 3. Shipped 5-hour prior × measured `T3` ratio.
/// 4. [`shipped_prior_micros`] for [`BucketPeriod::Week`].
#[must_use]
pub fn weekly_prior_micros(
    agent: &str,
    scope: BucketScope,
    five_hour_est: Option<&BucketEstimate>,
    ratio_pairs: &[RatioPair],
    now: u64,
) -> (u64, WeeklyPriorStep) {
    let measured_5h = five_hour_est.and_then(|est| {
        matches!(
            est.status,
            CalibrationStatus::Consistent
                | CalibrationStatus::Estimating
                | CalibrationStatus::Exact
        )
        .then_some(est.size_micros)
        .flatten()
    });
    let measured_ratio = effective_ratio_millis(ratio_pairs, now);

    match (measured_5h, measured_ratio) {
        (Some(c5h), Some(ratio)) => (
            scale_capacity_by_ratio(c5h, ratio),
            WeeklyPriorStep::Measured5hAndMeasuredRatio,
        ),
        (Some(c5h), None) => (
            scale_capacity_by_ratio(c5h, DEFAULT_WEEK_TO_5H_RATIO_MILLIS),
            WeeklyPriorStep::Measured5hAndDefaultRatio,
        ),
        (None, Some(ratio)) => {
            let base_5h = shipped_prior_micros(agent, BucketPeriod::FiveHour, scope);
            (
                scale_capacity_by_ratio(base_5h, ratio),
                WeeklyPriorStep::Shipped5hAndMeasuredRatio,
            )
        }
        (None, None) => (
            shipped_prior_micros(agent, BucketPeriod::Week, scope),
            WeeklyPriorStep::ShippedWeeklyPrior,
        ),
    }
}

/// Integer `> 5%` stability gate for republishing a routing weight.
///
/// Returns `Some(candidate)` when `published` is `None` or when
/// `|candidate - old| * 100 > old * 5`; returns `None` otherwise so minor
/// fluctuations do not churn published weights.
#[must_use]
pub fn maybe_republish_weight(published: Option<u64>, candidate: u64) -> Option<u64> {
    let Some(old) = published else {
        return Some(candidate);
    };
    if old == 0 {
        return (candidate > 0).then_some(candidate);
    }
    let diff = candidate.abs_diff(old);
    let lhs = u128::from(diff).checked_mul(STABILITY_PCT_DEN)?;
    let rhs = u128::from(old).checked_mul(STABILITY_PCT_NUM)?;
    (lhs > rhs).then_some(candidate)
}

/// Read-only candidate capacity-cut observation recorded in [`ShadowTelemetry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateCut {
    /// Timestamp (`to`) of the first low sample in the candidate cut run.
    pub started_at: u64,
    /// Timestamp (`to`) of the latest sample in the candidate cut run.
    pub latest_at: u64,
    /// Number of uncensored samples in the candidate cut run.
    pub sample_count: u32,
    /// Run upper frontier `h_run` in micro-dollars.
    pub h_run_micros: u64,
    /// Full-window lower frontier `l_full` in micro-dollars at observation time.
    pub l_full_micros: u64,
    /// Trailing count of consecutive clean samples (`0` or `1`; `2` restores).
    pub clean_streak: u32,
}

/// Forecast residual recorded by [`ShadowTelemetry::record_error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowError {
    /// Timestamp of the observation in Unix seconds.
    pub at: u64,
    /// Predicted burn or capacity in micro-dollars.
    pub predicted_micros: u64,
    /// Observed burn or capacity in micro-dollars.
    pub actual_micros: u64,
}

/// Read-only shadow cut detector and bounded residual log.
///
/// [`Self::observe`] borrows [`BucketEstimate`] immutably and never mutates
/// calibration bounds, admission, or routing weights.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowTelemetry {
    /// Active sustained candidate capacity cut, if one is currently flagged.
    #[serde(deserialize_with = "optional_object")]
    pub candidate_cut: Option<CandidateCut>,
    /// Cumulative number of distinct candidate cuts flagged.
    pub cut_detections: u64,
    /// Cumulative number of candidate cuts restored after 2 clean samples.
    pub cut_restorations: u64,
    /// Bounded ring of recent forecast residuals (at most [`MAX_SHADOW_ERRORS`]).
    #[serde(deserialize_with = "object_list")]
    pub errors: VecDeque<ShadowError>,
}

impl ShadowTelemetry {
    /// Creates an empty shadow telemetry record.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a shadow forecast residual, keeping at most [`MAX_SHADOW_ERRORS`].
    pub fn record_error(&mut self, at: u64, predicted_micros: u64, actual_micros: u64) {
        self.errors.push_back(ShadowError {
            at,
            predicted_micros,
            actual_micros,
        });
        while self.errors.len() > MAX_SHADOW_ERRORS {
            self.errors.pop_front();
        }
    }

    /// Updates read-only shadow cut detection from `samples` and an immutable
    /// `estimate` at `now`.
    ///
    /// A candidate cut is flagged when a trailing run of `>= 3` uncensored
    /// active samples spans at least [`SHADOW_CUT_MIN_SPAN_SECS`] (`24 h`) with
    /// `h_run * 115 < l_full * 100`. Once flagged, two consecutive clean
    /// uncensored samples (`u_i * 115 >= l_full * 100`) restore
    /// `candidate_cut` to `None`.
    pub fn observe(
        &mut self,
        samples: &[CalibrationSample],
        quantum: WindowQuantum,
        estimate: &BucketEstimate,
        now: u64,
    ) {
        let Some(l_full) = estimate.lower_micros else {
            return;
        };
        let active = evaluate_active_samples(samples, quantum, now);
        let mut uncensored: Vec<EvaluatedSample> =
            active.into_iter().filter(|s| s.u_i.is_some()).collect();
        uncensored.sort_by_key(|s| (s.to, s.index));

        let is_low = |s: &EvaluatedSample| -> bool {
            let Some(u_val) = s.u_i else {
                return false;
            };
            match (
                u128::from(u_val).checked_mul(AGREEMENT_NUM),
                u128::from(l_full).checked_mul(AGREEMENT_DEN),
            ) {
                (Some(lhs), Some(rhs)) => lhs < rhs,
                _ => false,
            }
        };

        let trailing_clean = uncensored.iter().rev().take_while(|s| !is_low(s)).count();

        if let Some(existing) = &mut self.candidate_cut {
            if trailing_clean >= 2 {
                self.candidate_cut = None;
                self.cut_restorations = self.cut_restorations.saturating_add(1);
                return;
            }
            existing.clean_streak = u32::try_from(trailing_clean).unwrap_or(u32::MAX);
            existing.l_full_micros = l_full;
            if let Some(run) = trailing_cut_run(&uncensored, is_low) {
                if let Some((h_run, first_to, last_to, count)) = evaluate_cut_run(run, l_full) {
                    existing.started_at = first_to;
                    existing.latest_at = last_to;
                    existing.sample_count = count;
                    existing.h_run_micros = h_run;
                }
            }
            return;
        }

        if trailing_clean > 0 {
            return;
        }
        let Some(run) = trailing_cut_run(&uncensored, is_low) else {
            return;
        };
        let Some((h_run, first_to, last_to, count)) = evaluate_cut_run(run, l_full) else {
            return;
        };
        let Some(span) = last_to.checked_sub(first_to) else {
            return;
        };
        if count >= 3 && span >= SHADOW_CUT_MIN_SPAN_SECS {
            self.candidate_cut = Some(CandidateCut {
                started_at: first_to,
                latest_at: last_to,
                sample_count: count,
                h_run_micros: h_run,
                l_full_micros: l_full,
                clean_streak: 0,
            });
            self.cut_detections = self.cut_detections.saturating_add(1);
        }
    }
}

fn trailing_cut_run<F>(uncensored: &[EvaluatedSample], is_low: F) -> Option<&[EvaluatedSample]>
where
    F: Fn(&EvaluatedSample) -> bool,
{
    if uncensored.is_empty() {
        return None;
    }
    let mut boundary = 0_usize;
    let mut consecutive_clean = 0_usize;
    for (idx, sample) in uncensored.iter().enumerate() {
        if is_low(sample) {
            consecutive_clean = 0;
        } else {
            consecutive_clean = consecutive_clean.saturating_add(1);
            if consecutive_clean >= 2 {
                boundary = idx.saturating_add(1);
            }
        }
    }
    let tail = uncensored.get(boundary..)?;
    let first_low = tail.iter().position(&is_low)?;
    let last_low = tail.iter().rposition(&is_low)?;
    tail.get(first_low..=last_low)
}

fn evaluate_cut_run(run: &[EvaluatedSample], l_full: u64) -> Option<(u64, u64, u64, u32)> {
    if run.len() < 3 {
        return None;
    }
    let first = run.first()?;
    let last = run.last()?;
    let mut sorted_u: Vec<u64> = run.iter().filter_map(|s| s.u_i).collect();
    sorted_u.sort_unstable();
    let h_run = sorted_u.get(1).copied()?;
    let lhs = u128::from(h_run).checked_mul(AGREEMENT_NUM)?;
    let rhs = u128::from(l_full).checked_mul(AGREEMENT_DEN)?;
    if lhs >= rhs {
        return None;
    }
    let count = u32::try_from(run.len()).ok()?;
    Some((h_run, first.to, last.to, count))
}

// ---------------------------------------------------------------------------
// Checked integer helpers
// ---------------------------------------------------------------------------

fn narrow_u64_bounded(val: u128, max: u64) -> Option<u64> {
    let narrow = u64::try_from(val).ok()?;
    (narrow <= max).then_some(narrow)
}

fn clamp_u128_to_max(val: u128, max: u64) -> u64 {
    let capped = val.min(u128::from(max));
    u64::try_from(capped).unwrap_or(max)
}

fn div_ceil_u128(num: u128, den: u128) -> Option<u128> {
    let q = num.checked_div(den)?;
    let r = num.checked_rem(den)?;
    if r > 0 { q.checked_add(1) } else { Some(q) }
}

fn median3(a: u64, b: u64, c: u64) -> u64 {
    let mut vals = [a, b, c];
    vals.sort_unstable();
    let [_, mid, _] = vals;
    mid
}

// ---------------------------------------------------------------------------
// Window and calibration snapshot codecs
// ---------------------------------------------------------------------------

/// A refusal to read or write a complete, supported snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SnapshotDefect {
    #[error("snapshot exceeds the byte limit")]
    TooLarge,
    #[error("snapshot has invalid JSON, fields or history")]
    Malformed,
    #[error("snapshot schema {found} is unsupported")]
    UnsupportedSchema { found: u32 },
    #[error("calculation version {found} is unsupported")]
    UnsupportedCalculation { found: u32 },
    #[error("calibration has too many buckets")]
    TooManyBuckets,
    #[error("calibration has too many accounts")]
    TooManyAccounts,
}

// Derived structs reject duplicate and unknown fields. Force the map entry
// point at every struct boundary to also refuse positional arrays.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_map(ObjectVisitor::<T>(PhantomData))
            .map(Self)
    }
}

struct ObjectVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
    type Value = T;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::deserialize(MapAccessDeserializer::new(map))
    }
}

fn object_field<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Object::deserialize(deserializer).map(|Object(value)| value)
}

fn optional_object<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<Object<T>>::deserialize(deserializer).map(|value| value.map(|Object(value)| value))
}

fn object_list<'de, D, T, C>(deserializer: D) -> Result<C, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
    C: FromIterator<T>,
{
    Vec::<Object<T>>::deserialize(deserializer)
        .map(|objects| objects.into_iter().map(|Object(value)| value).collect())
}

/// Status of the model-scoped part of an account's reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelWindowsStatus {
    Read,
    Absent,
    Truncated,
    Unreadable,
}

/// Status of the attempt to read one pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PoolWindowsState {
    Read,
    Unavailable,
    NotAsked,
}

/// Status of a single quota meter in a pool reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowState {
    Read,
    Absent,
    Unreadable,
}

/// Neutral output of one pool poll. Timestamps are in Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowsSnapshot {
    pub schema: u32,
    pub asked_at: u64,
    /// Configuration fingerprint, when stamped by the snapshot writer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pools_sha256: Option<String>,
    /// Generation of the poll that published this snapshot, when stamped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_gen: Option<u64>,
    #[serde(deserialize_with = "object_list")]
    pub pools: Vec<PoolWindows>,
}

/// Per-pool reply retained even when the pool or some windows could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoolWindows {
    pub pool: String,
    pub agent: String,
    #[serde(deserialize_with = "required")]
    pub account: Option<AccountKind>,
    pub state: PoolWindowsState,
    #[serde(deserialize_with = "required")]
    pub reason: Option<String>,
    #[serde(deserialize_with = "required")]
    pub received_at: Option<u64>,
    #[serde(deserialize_with = "required")]
    pub as_of: Option<u64>,
    #[serde(deserialize_with = "required")]
    pub model_windows: Option<ModelWindowsStatus>,
    #[serde(deserialize_with = "object_list")]
    pub windows: Vec<WindowObservation>,
}

/// One recognized quota window, with a reading in basis points when read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowObservation {
    pub period: BucketPeriod,
    pub scope: BucketScope,
    pub state: WindowState,
    #[serde(deserialize_with = "required")]
    pub used_bp: Option<u32>,
    #[serde(deserialize_with = "required")]
    pub resets_at: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CliWindows {
    schema: u32,
    asked_at: String,
    #[serde(deserialize_with = "object_list")]
    pools: Vec<CliPoolWindows>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CliPoolWindows {
    pool: String,
    agent: String,
    #[serde(deserialize_with = "required")]
    account: Option<AccountKind>,
    state: PoolWindowsState,
    #[serde(deserialize_with = "required")]
    reason: Option<String>,
    #[serde(deserialize_with = "required")]
    received_at: Option<String>,
    #[serde(deserialize_with = "required")]
    as_of: Option<String>,
    #[serde(deserialize_with = "required")]
    age_seconds: Option<u64>,
    #[serde(deserialize_with = "required")]
    model_windows: Option<ModelWindowsStatus>,
    #[serde(deserialize_with = "object_list")]
    windows: Vec<CliWindow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CliWindow {
    window: BucketPeriod,
    #[serde(deserialize_with = "required")]
    model: Option<CliModel>,
    state: WindowState,
    // The JSON numeric lexeme has already been converted to integer basis points.
    #[serde(deserialize_with = "required")]
    used_percent: Option<u32>,
    #[serde(deserialize_with = "required")]
    resets_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum CliModel {
    Opus,
    Sonnet,
    Haiku,
    Fable,
    ThirdParty,
    Unknown,
}

/// Converts a decimal percentage in `0..=100` to basis points, rounding half-up.
#[must_use]
pub fn parse_percent_to_bp(text: &str) -> Option<u32> {
    let (whole, fraction) = match text.split_once('.') {
        Some((_, "")) => return None,
        Some(parts) => parts,
        None => (text, ""),
    };
    if whole.is_empty() {
        return None;
    }
    let whole = whole.bytes().try_fold(0_u32, |value, byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        // The previous fold step established value <= 100.
        let next = value * 10 + u32::from(byte - b'0');
        (next <= 100).then_some(next)
    })?;
    if !fraction
        .bytes()
        .all(|b| b.is_ascii_digit() && (whole < 100 || b == b'0'))
    {
        return None;
    }
    let mut digits = fraction.bytes().map(|byte| u32::from(byte - b'0'));
    let tenths = digits.next().unwrap_or(0);
    let hundredths = digits.next().unwrap_or(0);
    let round_up = digits.next().is_some_and(|digit| digit >= 5);
    Some(whole * 100 + tenths * 10 + hundredths + u32::from(round_up))
}

/// Decodes the CLI's decimal percentages and RFC 3339 times to integer values.
///
/// # Errors
/// Refuses oversized input and unsupported or inconsistent replies.
pub fn decode_cli_windows_json(bytes: &[u8]) -> Result<WindowsSnapshot, SnapshotDefect> {
    check_snapshot_size(bytes.len())?;
    let text = std::str::from_utf8(bytes).map_err(|_| SnapshotDefect::Malformed)?;
    let normalized = normalize_cli_percentages(text)?;
    let raw: CliWindows = read_snapshot_object(normalized.as_bytes())?;
    check_snapshot_schema(raw.schema)?;
    let snapshot = WindowsSnapshot {
        schema: raw.schema,
        asked_at: unix_from_rfc3339(&raw.asked_at).ok_or(SnapshotDefect::Malformed)?,
        pools_sha256: None,
        snapshot_gen: None,
        pools: raw
            .pools
            .into_iter()
            .map(CliPoolWindows::checked)
            .collect::<Result<_, _>>()?,
    };
    validate_windows_snapshot(&snapshot)?;
    Ok(snapshot)
}

// Serde JSON's numeric visitor loses the decimal lexeme. Change only numeric
// used_percent values before typed deserialization, preserving all object keys
// and other syntax for the strict reader. Recognize escaped keys as well.
fn normalize_cli_percentages(mut rest: &str) -> Result<String, SnapshotDefect> {
    let mut normalized = String::with_capacity(rest.len());
    while let Some(open) = rest.find('"') {
        let string = rest.get(open..).ok_or(SnapshotDefect::Malformed)?;
        let mut reader = serde_json::Deserializer::from_str(string).into_iter::<String>();
        let key = reader
            .next()
            .ok_or(SnapshotDefect::Malformed)?
            .map_err(|_| SnapshotDefect::Malformed)?;
        let (prefix, tail) = rest
            .split_at_checked(open + reader.byte_offset())
            .ok_or(SnapshotDefect::Malformed)?;
        normalized.push_str(prefix);
        rest = tail;

        if key != "used_percent" {
            continue;
        }
        let Some(value) = rest.trim_start_matches(json_space).strip_prefix(':') else {
            continue;
        };
        let value = value.trim_start_matches(json_space);
        if !value.starts_with(|c: char| c == '-' || c.is_ascii_digit()) {
            continue;
        }
        let end = value
            .find(|c| json_space(c) || matches!(c, ',' | ']' | '}'))
            .unwrap_or(value.len());
        let (number, after) = value
            .split_at_checked(end)
            .ok_or(SnapshotDefect::Malformed)?;
        if number
            .strip_prefix('0')
            .is_some_and(|tail| tail.starts_with(|c: char| c.is_ascii_digit()))
        {
            return Err(SnapshotDefect::Malformed);
        }
        let bp = parse_percent_to_bp(number).ok_or(SnapshotDefect::Malformed)?;
        let punctuation = rest
            .get(..rest.len() - value.len())
            .ok_or(SnapshotDefect::Malformed)?;
        normalized.push_str(punctuation);
        normalized.push_str(&bp.to_string());
        rest = after;
    }
    normalized.push_str(rest);
    Ok(normalized)
}

fn json_space(character: char) -> bool {
    matches!(character, ' ' | '\n' | '\r' | '\t')
}

fn optional_cli_time(text: Option<&str>) -> Result<Option<u64>, SnapshotDefect> {
    text.map(|text| unix_from_rfc3339(text).ok_or(SnapshotDefect::Malformed))
        .transpose()
}

impl CliPoolWindows {
    fn checked(self) -> Result<PoolWindows, SnapshotDefect> {
        let received_at = optional_cli_time(self.received_at.as_deref())?;
        let as_of = optional_cli_time(self.as_of.as_deref())?;
        if self.age_seconds
            != received_at
                .zip(as_of)
                .map(|(received, as_of)| received.saturating_sub(as_of))
        {
            return Err(SnapshotDefect::Malformed);
        }
        let mut windows = Vec::new();
        for row in self.windows {
            let resets_at = optional_cli_time(row.resets_at.as_deref())?;
            if row.window == BucketPeriod::Month
                || !valid_window_value(row.state, row.used_percent, resets_at)
            {
                return Err(SnapshotDefect::Malformed);
            }
            if row.model.is_some() && !listed_models(self.model_windows) {
                return Err(SnapshotDefect::Malformed);
            }
            let scope = match row.model {
                None => primary_scope(&self.agent),
                Some(CliModel::Opus) => BucketScope::Model(ModelScope::Opus),
                Some(CliModel::Sonnet) => BucketScope::Model(ModelScope::Sonnet),
                Some(CliModel::Haiku) => BucketScope::Model(ModelScope::Haiku),
                Some(CliModel::Fable) => BucketScope::Model(ModelScope::Fable),
                Some(CliModel::ThirdParty) => BucketScope::Model(ModelScope::ThirdParty),
                Some(CliModel::Unknown) => continue,
            };
            windows.push(WindowObservation {
                period: row.window,
                scope,
                state: row.state,
                used_bp: row.used_percent,
                resets_at,
            });
        }
        Ok(PoolWindows {
            pool: self.pool,
            agent: self.agent,
            account: self.account,
            state: self.state,
            reason: self.reason,
            received_at,
            as_of,
            model_windows: self.model_windows,
            windows,
        })
    }
}

fn primary_scope(agent: &str) -> BucketScope {
    if agent == "antigravity" {
        BucketScope::Gemini
    } else {
        BucketScope::All
    }
}

fn is_subscription_bucket(period: BucketPeriod, scope: BucketScope) -> bool {
    period != BucketPeriod::Month && scope != BucketScope::Budget
}

fn listed_models(status: Option<ModelWindowsStatus>) -> bool {
    matches!(
        status,
        Some(ModelWindowsStatus::Read | ModelWindowsStatus::Truncated)
    )
}

fn valid_window_value(state: WindowState, used_bp: Option<u32>, resets_at: Option<u64>) -> bool {
    match state {
        WindowState::Read => used_bp.is_some_and(|used| used <= BP_SCALE),
        WindowState::Absent | WindowState::Unreadable => used_bp.is_none() && resets_at.is_none(),
    }
}

fn validate_windows_snapshot(snapshot: &WindowsSnapshot) -> Result<(), SnapshotDefect> {
    check_snapshot_schema(snapshot.schema)?;
    if snapshot
        .pools_sha256
        .as_deref()
        .is_some_and(|sha| !is_sha256(sha))
    {
        return Err(SnapshotDefect::Malformed);
    }
    let mut pools = BTreeSet::new();
    for pool in &snapshot.pools {
        if pool.pool.is_empty() || pool.agent.is_empty() || !pools.insert((&pool.pool, &pool.agent))
        {
            return Err(SnapshotDefect::Malformed);
        }
        match pool.state {
            PoolWindowsState::Read => {
                if pool.account.is_none()
                    || pool.reason.is_some()
                    || pool.received_at.is_none()
                    || pool.model_windows.is_none()
                {
                    return Err(SnapshotDefect::Malformed);
                }
            }
            PoolWindowsState::Unavailable | PoolWindowsState::NotAsked => {
                if pool.reason.as_deref().is_none_or(str::is_empty)
                    || pool.received_at.is_some()
                    || pool.as_of.is_some()
                    || pool.model_windows.is_some()
                    || !pool.windows.is_empty()
                {
                    return Err(SnapshotDefect::Malformed);
                }
            }
        }
        let mut keys = BTreeSet::new();
        for window in &pool.windows {
            if !keys.insert((window.period, window.scope))
                || !is_subscription_bucket(window.period, window.scope)
                || !valid_window_value(window.state, window.used_bp, window.resets_at)
                || (matches!(window.scope, BucketScope::Model(_))
                    && !listed_models(pool.model_windows))
            {
                return Err(SnapshotDefect::Malformed);
            }
        }
    }
    Ok(())
}

/// Decodes and validates a persisted integer window snapshot.
///
/// # Errors
/// Refuses oversized input and unsupported or inconsistent snapshots.
pub fn decode_persisted_windows_json(bytes: &[u8]) -> Result<WindowsSnapshot, SnapshotDefect> {
    check_snapshot_size(bytes.len())?;
    let snapshot = read_snapshot_object(bytes)?;
    validate_windows_snapshot(&snapshot)?;
    Ok(snapshot)
}

/// Encodes a complete integer window snapshot as compact JSON.
///
/// # Errors
/// Refuses invalid snapshots and output exceeding [`MAX_SNAPSHOT_BYTES`].
pub fn encode_persisted_windows_json(
    snapshot: &WindowsSnapshot,
) -> Result<Vec<u8>, SnapshotDefect> {
    validate_windows_snapshot(snapshot)?;
    let encoded = compact_json(snapshot)?;
    check_snapshot_size(encoded.len())?;
    Ok(encoded)
}

fn check_snapshot_size(len: usize) -> Result<(), SnapshotDefect> {
    if len > MAX_SNAPSHOT_BYTES {
        return Err(SnapshotDefect::TooLarge);
    }
    Ok(())
}

fn check_snapshot_schema(schema: u32) -> Result<(), SnapshotDefect> {
    if schema != SNAPSHOT_SCHEMA {
        return Err(SnapshotDefect::UnsupportedSchema { found: schema });
    }
    Ok(())
}

fn read_snapshot_object<'de, T: Deserialize<'de>>(bytes: &'de [u8]) -> Result<T, SnapshotDefect> {
    serde_json::from_slice::<Object<T>>(bytes)
        .map(|Object(object)| object)
        .map_err(|_| SnapshotDefect::Malformed)
}

fn compact_json(value: &impl Serialize) -> Result<Vec<u8>, SnapshotDefect> {
    serde_json::to_vec(value).map_err(|_| SnapshotDefect::Malformed)
}

/// Restartable sampler state for one configured pool set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationDocument {
    pub schema: u32,
    pub calc_version: u32,
    pub pools_fingerprint_sha256: String,
    /// Generation of the poll that published this history, when stamped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_gen: Option<u64>,
    #[serde(deserialize_with = "object_list")]
    pub buckets: Vec<CalibrationBucket>,
    #[serde(deserialize_with = "object_list")]
    pub ratio_pairs: Vec<AccountRatioPairs>,
    /// Cumulative count of bucket histories omitted by the persistence limits.
    pub omitted_buckets: u64,
}

impl Default for CalibrationDocument {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl CalibrationDocument {
    /// Starts a document for `pools` without any calibration history.
    #[must_use]
    pub fn new(pools: &[PoolSpec]) -> Self {
        Self {
            schema: SNAPSHOT_SCHEMA,
            calc_version: CALC_VERSION,
            pools_fingerprint_sha256: pools_fingerprint_sha256(pools),
            snapshot_gen: None,
            buckets: Vec::new(),
            ratio_pairs: Vec::new(),
            omitted_buckets: 0,
        }
    }
}

/// All persisted state of a single subscription window sampler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationBucket {
    #[serde(deserialize_with = "object_field")]
    pub key: BucketKey,
    pub last_touched_at: u64,
    #[serde(deserialize_with = "object_field")]
    pub sampler: BucketSampler,
    #[serde(deserialize_with = "object_field")]
    pub shadow: ShadowTelemetry,
    #[serde(deserialize_with = "required")]
    pub published_weight_micros: Option<u64>,
}

/// Retained aligned ratio measurements for an account's primary windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountRatioPairs {
    #[serde(deserialize_with = "object_field")]
    pub slot: AccountSlot,
    #[serde(deserialize_with = "object_list")]
    pub pairs: VecDeque<RatioPair>,
}

/// Decodes one complete persisted calibration document.
///
/// # Errors
/// Refuses oversized input, unsupported versions and inconsistent or over-limit history.
pub fn decode_calibration_json(bytes: &[u8]) -> Result<CalibrationDocument, SnapshotDefect> {
    check_snapshot_size(bytes.len())?;
    let document = read_snapshot_object(bytes)?;
    validate_calibration_document(&document)?;
    if document.buckets.len() > MAX_CALIBRATION_BUCKETS {
        return Err(SnapshotDefect::TooManyBuckets);
    }
    Ok(document)
}

/// Encodes validated history with deterministic LRU retention. If the bucket
/// limit alone is insufficient, trims non-anchor readings before evicting more buckets.
///
/// # Errors
/// Refuses invalid history or a document that still exceeds the byte limit after eviction.
pub fn encode_calibration_json(document: &CalibrationDocument) -> Result<Vec<u8>, SnapshotDefect> {
    validate_calibration_document(document)?;
    // The writer trims its own snapshot. Live sampling keeps its full history.
    let mut retained = document.clone();
    order_buckets(&mut retained.buckets);
    cap_bucket_count(&mut retained);
    retained
        .ratio_pairs
        .sort_unstable_by(|a, b| a.slot.cmp(&b.slot));
    let encoded = compact_json(&retained)?;
    if encoded.len() <= MAX_SNAPSHOT_BYTES {
        return Ok(encoded);
    }
    let mut len = encoded.len();
    for bucket in retained.buckets.iter_mut().rev() {
        trim_non_anchor_readings(&mut bucket.sampler, &mut len)?;
        if len <= MAX_SNAPSHOT_BYTES {
            break;
        }
    }
    while len > MAX_SNAPSHOT_BYTES {
        let bucket = retained.buckets.pop().ok_or(SnapshotDefect::TooLarge)?;
        let comma = usize::from(!retained.buckets.is_empty());
        len -= compact_json(&bucket)?.len() + comma;
        let old_digits = retained.omitted_buckets.to_string().len();
        retained.omitted_buckets = retained.omitted_buckets.saturating_add(1);
        len += retained.omitted_buckets.to_string().len() - old_digits;
    }
    let encoded = compact_json(&retained)?;
    check_snapshot_size(encoded.len())?;
    Ok(encoded)
}

fn order_buckets(buckets: &mut [CalibrationBucket]) {
    buckets.sort_unstable_by(|a, b| {
        (Reverse(a.last_touched_at), &a.key).cmp(&(Reverse(b.last_touched_at), &b.key))
    });
}

fn cap_bucket_count(document: &mut CalibrationDocument) {
    let omitted = document
        .buckets
        .len()
        .saturating_sub(MAX_CALIBRATION_BUCKETS);
    document.buckets.truncate(MAX_CALIBRATION_BUCKETS);
    document.omitted_buckets = document
        .omitted_buckets
        .saturating_add(u64::try_from(omitted).unwrap_or(u64::MAX));
}

fn trim_non_anchor_readings(
    sampler: &mut BucketSampler,
    len: &mut usize,
) -> Result<(), SnapshotDefect> {
    // Samples need an observation at or after their last endpoint. A surviving
    // anchor provides that bound even after it has rolled out of the ring.
    let keep_last = sampler.anchor.is_none() && !sampler.samples.is_empty();
    let mut index = 0;
    while *len > MAX_SNAPSHOT_BYTES {
        let Some(reading) = sampler.readings.get(index) else {
            break;
        };
        if Some(*reading) == sampler.anchor {
            index += 1;
            continue;
        }
        if keep_last && sampler.readings.len() == 1 {
            break;
        }
        // Compact arrays lose one separator whenever another element remains.
        let comma = usize::from(sampler.readings.len() > 1);
        let bytes = compact_json(reading)?.len() + comma;
        sampler.readings.remove(index);
        *len -= bytes;
    }
    Ok(())
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_slot(slot: &AccountSlot) -> bool {
    !slot.agent.is_empty() && slot.account_key_sha256.as_deref().is_none_or(is_sha256)
}

fn validate_calibration_document(document: &CalibrationDocument) -> Result<(), SnapshotDefect> {
    check_snapshot_schema(document.schema)?;
    if document.calc_version != CALC_VERSION {
        return Err(SnapshotDefect::UnsupportedCalculation {
            found: document.calc_version,
        });
    }
    if !is_sha256(&document.pools_fingerprint_sha256) {
        return Err(SnapshotDefect::Malformed);
    }
    let mut keys = BTreeSet::new();
    let mut accounts = BTreeSet::new();
    for bucket in &document.buckets {
        if !keys.insert(&bucket.key)
            || !valid_slot(&bucket.key.slot)
            || !is_subscription_bucket(bucket.key.period, bucket.key.scope)
            || !valid_sampler(
                &bucket.sampler,
                WindowQuantum::for_agent(&bucket.key.slot.agent),
            )
            || !valid_shadow(&bucket.shadow)
            || bucket.published_weight_micros.is_some_and(|weight| {
                !(MIN_CAPACITY_MICROS..=MAX_CAPACITY_MICROS).contains(&weight)
            })
        {
            return Err(SnapshotDefect::Malformed);
        }
        accounts.insert(&bucket.key.slot);
    }
    let mut ratio_accounts = BTreeSet::new();
    for entry in &document.ratio_pairs {
        if !ratio_accounts.insert(&entry.slot)
            || !valid_slot(&entry.slot)
            || !valid_ratio_history(entry)
        {
            return Err(SnapshotDefect::Malformed);
        }
        accounts.insert(&entry.slot);
    }
    if accounts.len() > MAX_CALIBRATION_ACCOUNTS {
        return Err(SnapshotDefect::TooManyAccounts);
    }
    Ok(())
}

fn valid_ratio_history(entry: &AccountRatioPairs) -> bool {
    if entry.pairs.len() > MAX_RATIO_PAIRS_PER_ACCOUNT {
        return false;
    }
    let quantum = WindowQuantum::for_agent(&entry.slot.agent);
    let mut previous_end = 0;
    for pair in &entry.pairs {
        if pair.from < previous_end
            || checked_ratio_pair(
                pair.from,
                pair.to,
                pair.moved_5h_bp,
                pair.moved_week_bp,
                quantum,
            ) != Some(*pair)
        {
            return false;
        }
        previous_end = pair.to;
    }
    true
}

fn valid_persisted_reading(reading: &BucketReading) -> bool {
    reading.used_bp <= BP_SCALE
        && reading
            .resets_at
            .is_none_or(|reset| reset > reading.obs_time)
        && if reading.as_of_present {
            reading.obs_time <= reading.received_at.saturating_add(CLOCK_AHEAD_MAX_SECS)
        } else {
            reading.obs_time == reading.received_at
        }
}

fn readings_in_order(earlier: &BucketReading, later: &BucketReading) -> bool {
    earlier.obs_time < later.obs_time
        && earlier.epoch <= later.epoch
        && (earlier.epoch < later.epoch || earlier.used_bp <= later.used_bp)
}

fn valid_sampler(sampler: &BucketSampler, quantum: WindowQuantum) -> bool {
    if sampler.readings.len() > MAX_READINGS_PER_BUCKET
        || sampler.samples.len() > MAX_SAMPLES_PER_BUCKET
    {
        return false;
    }
    let mut previous = None;
    for reading in &sampler.readings {
        if !valid_persisted_reading(reading)
            || previous.is_some_and(|prev| !readings_in_order(prev, reading))
        {
            return false;
        }
        previous = Some(reading);
    }
    if let Some(anchor) = &sampler.anchor {
        if !valid_persisted_reading(anchor)
            || anchor.used_bp >= BP_SCALE
            || previous
                .is_some_and(|last| anchor.epoch != last.epoch || anchor.obs_time > last.obs_time)
            || sampler
                .readings
                .iter()
                .any(|reading| match reading.obs_time.cmp(&anchor.obs_time) {
                    std::cmp::Ordering::Less => !readings_in_order(reading, anchor),
                    std::cmp::Ordering::Equal => reading != anchor,
                    std::cmp::Ordering::Greater => !readings_in_order(anchor, reading),
                })
        {
            return false;
        }
    }
    let through = sampler
        .anchor
        .as_ref()
        .or(previous)
        .map_or(0, |reading| reading.obs_time);
    let mut previous_end = 0;
    for sample in &sampler.samples {
        if sample.calc_version != CALC_VERSION
            || sample.from < previous_end
            || sample.to <= sample.from
            || sample.to > through
            || !(quantum.min_movement_bp()..BP_SCALE).contains(&sample.moved_bp)
            || sample.lo_micros == 0
            || sample.lo_micros > sample.mid_micros
            || sample.mid_micros > sample.hi_micros
            || u128::from(sample.lo_micros) * BOUNDARY_LO_NUM
                < u128::from(sample.hi_micros) * BOUNDARY_HI_NUM
        {
            return false;
        }
        previous_end = sample.to;
    }
    true
}

fn valid_shadow(shadow: &ShadowTelemetry) -> bool {
    shadow.errors.len() <= MAX_SHADOW_ERRORS
        && shadow.cut_restorations <= shadow.cut_detections
        && shadow.candidate_cut.as_ref().is_none_or(|cut| {
            cut.started_at <= cut.latest_at
                && cut.sample_count > 0
                && cut.clean_streak < 2
                && cut.h_run_micros <= MAX_CAPACITY_MICROS
                && cut.l_full_micros <= MAX_CAPACITY_MICROS
        })
}

// ---------------------------------------------------------------------------
// Poll ingestion and pool standings
// ---------------------------------------------------------------------------

/// A completed poll, with its snapshot when the poll delivered a valid reply.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollCapture {
    pub windows: Option<WindowsSnapshot>,
}

/// One configured pool and its current quota and budget standings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolStandingSpec {
    pub pool: PoolSpec,
    pub slot: AccountSlot,
    pub buckets: Vec<BucketStandingSpec>,
}

/// Current estimate and decision inputs for one bucket of a pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BucketStandingSpec {
    pub period: BucketPeriod,
    pub scope: BucketScope,
    pub reading: Option<StandingReadingSpec>,
    pub estimate: BucketEstimate,
    pub published_weight_micros: u64,
}

/// Fresh accepted reading projected without the sampler's internal epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StandingReadingSpec {
    pub obs_time: u64,
    pub received_at: u64,
    pub as_of_present: bool,
    pub used_bp: u32,
    pub resets_at: Option<u64>,
}

impl From<BucketReading> for StandingReadingSpec {
    fn from(reading: BucketReading) -> Self {
        Self {
            obs_time: reading.obs_time,
            received_at: reading.received_at,
            as_of_present: reading.as_of_present,
            used_bp: reading.used_bp,
            resets_at: reading.resets_at,
        }
    }
}

/// Read-only transitions emitted by the shadow cut detector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShadowTransition {
    CutDetected { key: BucketKey, cut: CandidateCut },
    CutRestored { key: BucketKey },
}

/// Result of folding a poll into calibration history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollOutcome {
    pub calibration: CalibrationDocument,
    /// One standing per configured pool, in configuration order.
    pub standings: Vec<PoolStandingSpec>,
    pub shadow_transitions: Vec<ShadowTransition>,
}

/// Pure poll state. Fresh accepted readings can outlive eviction of their calibration history.
#[derive(Debug, Default)]
pub struct Calibrator {
    document: CalibrationDocument,
    latest_readings: BTreeMap<BucketKey, BucketReading>,
}

impl Calibrator {
    /// Starts with empty calibration and no current observations.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Restores calibration history and its most recent retained readings.
    ///
    /// # Errors
    /// Refuses unsupported or inconsistent history and over-limit bucket counts.
    pub fn from_document(document: CalibrationDocument) -> Result<Self, SnapshotDefect> {
        validate_calibration_document(&document)?;
        if document.buckets.len() > MAX_CALIBRATION_BUCKETS {
            return Err(SnapshotDefect::TooManyBuckets);
        }
        let latest_readings = document
            .buckets
            .iter()
            .filter_map(|bucket| {
                // The latest-observation table owns keys independently of the LRU.
                Some((bucket.key.clone(), *bucket.sampler.last_reading()?))
            })
            .collect();
        Ok(Self {
            document,
            latest_readings,
        })
    }

    /// Applies current readings and ledger evidence at the supplied time. A
    /// changed pool fingerprint starts new history for that configuration.
    pub fn ingest_poll(
        &mut self,
        capture: &PollCapture,
        ledger: &LedgerView,
        pools: &[PoolSpec],
        now: u64,
    ) -> PollOutcome {
        let fingerprint = pools_fingerprint_sha256(pools);
        if self.document.pools_fingerprint_sha256 != fingerprint {
            self.document = CalibrationDocument {
                pools_fingerprint_sha256: fingerprint,
                ..CalibrationDocument::default()
            };
            self.latest_readings.clear();
        }
        let slots = grant_slots(pools);
        let resolver = GrantResolver::Configured(&slots);
        // Move sampler state into an index for this fold. The index owns a key
        // independently of the persisted key carried by each bucket.
        let mut buckets: BTreeMap<_, _> = std::mem::take(&mut self.document.buckets)
            .into_iter()
            .map(|bucket| (bucket.key.clone(), bucket))
            .collect();
        let mut ratios: BTreeMap<_, _> = std::mem::take(&mut self.document.ratio_pairs)
            .into_iter()
            .map(|entry| (entry.slot, entry.pairs))
            .collect();
        let accepted = self.ingest_readings(
            poll_readings(capture, pools, now),
            ledger,
            now,
            resolver,
            &mut buckets,
        );
        update_poll_ratios(&accepted, &buckets, &mut ratios);
        for (key, bucket) in &mut buckets {
            if !accepted.contains(key) {
                bucket
                    .sampler
                    .harvest_samples_resolved(key, ledger, now, resolver);
            }
        }

        // Both existing and just-accepted observations are projected before LRU pruning.
        self.latest_readings
            .retain(|_, reading| fresh_window(reading.obs_time, reading.resets_at, now));
        let (by_slot, shadow_transitions) =
            window_standings(&mut buckets, &ratios, &self.latest_readings, now);
        let standings = pools
            .iter()
            .map(|pool| pool_standing(pool, &by_slot, now))
            .collect();

        self.document.buckets = buckets.into_values().collect();
        self.document.ratio_pairs = ratios
            .into_iter()
            .map(|(slot, pairs)| AccountRatioPairs { slot, pairs })
            .collect();
        cap_poll_history(&mut self.document);
        PollOutcome {
            // The outcome owns the snapshot for the persistence caller.
            calibration: self.document.clone(),
            standings,
            shadow_transitions,
        }
    }

    fn ingest_readings(
        &mut self,
        readings: BTreeMap<BucketKey, ReadingInput>,
        ledger: &LedgerView,
        now: u64,
        resolver: GrantResolver<'_>,
        buckets: &mut BTreeMap<BucketKey, CalibrationBucket>,
    ) -> BTreeSet<BucketKey> {
        let mut accepted = BTreeSet::new();
        for (key, input) in readings {
            if self
                .latest_readings
                .get(&key)
                .is_some_and(|latest| input.obs_time <= latest.obs_time)
            {
                continue;
            }
            // The index, persisted bucket, and latest-reading table own their keys.
            let bucket = buckets
                .entry(key.clone())
                .or_insert_with(|| CalibrationBucket {
                    key: key.clone(),
                    last_touched_at: 0,
                    sampler: BucketSampler::new(),
                    shadow: ShadowTelemetry::new(),
                    published_weight_micros: None,
                });
            let previous = bucket
                .sampler
                .last_reading()
                .map(|reading| reading.obs_time);
            bucket
                .sampler
                .ingest_reading_resolved(&key, input, ledger, now, resolver);
            if let Some(reading) = bucket
                .sampler
                .last_reading()
                .filter(|r| Some(r.obs_time) != previous)
            {
                bucket.last_touched_at = bucket.last_touched_at.max(now);
                self.latest_readings.insert(key.clone(), *reading);
                accepted.insert(key);
            }
        }
        accepted
    }
}

fn grant_slots(pools: &[PoolSpec]) -> GrantSlots<'_> {
    let mut slots = GrantSlots::new();
    for pool in pools {
        slots.entry(pool.agent.as_str()).or_default().insert(
            Name::of(&pool.name).sha256(),
            BoundGrantPool {
                pool,
                slot: pool.account_slot(),
            },
        );
    }
    slots
}

fn fresh_window(obs_time: u64, resets_at: Option<u64>, now: u64) -> bool {
    now.saturating_sub(obs_time) <= WINDOW_FRESH_MAX_AGE_SECS
        && obs_time <= now.saturating_add(CLOCK_AHEAD_MAX_SECS)
        && resets_at.is_none_or(|reset| reset > now.max(obs_time))
}

fn poll_readings(
    capture: &PollCapture,
    pools: &[PoolSpec],
    now: u64,
) -> BTreeMap<BucketKey, ReadingInput> {
    let mut readings = BTreeMap::new();
    let Some(snapshot) = capture
        .windows
        .as_ref()
        .filter(|snapshot| snapshot.schema == SNAPSHOT_SCHEMA)
    else {
        return readings;
    };
    let configured: BTreeMap<_, _> = pools
        .iter()
        .map(|pool| ((pool.name.as_str(), pool.agent.as_str()), pool))
        .collect();
    for pool in &snapshot.pools {
        let Some(spec) = configured.get(&(pool.pool.as_str(), pool.agent.as_str())) else {
            continue;
        };
        if spec.kind != PoolKind::SubscriptionWindow
            || pool.state != PoolWindowsState::Read
            || pool.account != Some(spec.account_kind())
        {
            continue;
        }
        let Some(received_at) = pool.received_at else {
            continue;
        };
        let obs_time = pool.as_of.unwrap_or(received_at);
        if obs_time > received_at.saturating_add(CLOCK_AHEAD_MAX_SECS) {
            continue;
        }
        let slot = spec.account_slot();
        for window in &pool.windows {
            if window.state != WindowState::Read
                || !is_subscription_bucket(window.period, window.scope)
                || !fresh_window(obs_time, window.resets_at, now)
            {
                continue;
            }
            let Some(used_bp) = window.used_bp.filter(|used| *used <= BP_SCALE) else {
                continue;
            };
            let input = ReadingInput {
                obs_time,
                received_at,
                as_of_present: pool.as_of.is_some(),
                used_bp,
                resets_at: window.resets_at,
            };
            let key = BucketKey {
                slot: slot.clone(),
                period: window.period,
                scope: window.scope,
            };
            // Only eligible readings reach this comparison. Break ties in favor
            // of higher reported usage after observation and receipt time.
            let best = readings.entry(key).or_insert(input);
            if reading_rank(input) > reading_rank(*best) {
                *best = input;
            }
        }
    }
    readings
}

fn reading_rank(input: ReadingInput) -> (u64, u64, u32, Option<u64>, bool) {
    (
        input.obs_time,
        input.received_at,
        input.used_bp,
        input.resets_at,
        input.as_of_present,
    )
}

fn update_poll_ratios(
    accepted: &BTreeSet<BucketKey>,
    buckets: &BTreeMap<BucketKey, CalibrationBucket>,
    ratios: &mut BTreeMap<AccountSlot, VecDeque<RatioPair>>,
) {
    let slots: BTreeSet<_> = accepted
        .iter()
        .filter(|key| key.scope == primary_scope(&key.slot.agent))
        .map(|key| &key.slot)
        .collect();
    for slot in slots {
        let mut key = BucketKey {
            slot: slot.clone(),
            period: BucketPeriod::FiveHour,
            scope: primary_scope(&slot.agent),
        };
        let Some(five) = buckets.get(&key) else {
            continue;
        };
        key.period = BucketPeriod::Week;
        let Some(week) = buckets.get(&key) else {
            continue;
        };
        let pairs = ratios.entry(key.slot).or_default();
        record_aligned_ratio(
            pairs,
            &five.sampler.readings,
            &week.sampler.readings,
            WindowQuantum::for_agent(&slot.agent),
        );
    }
    ratios.retain(|_, pairs| !pairs.is_empty());
}

fn record_aligned_ratio(
    pairs: &mut VecDeque<RatioPair>,
    five: &VecDeque<BucketReading>,
    week: &VecDeque<BucketReading>,
    quantum: WindowQuantum,
) {
    let (Some(f2), Some(w2)) = (five.back(), week.back()) else {
        return;
    };
    if f2.obs_time != w2.obs_time || f2.used_bp >= BP_SCALE || w2.used_bp >= BP_SCALE {
        return;
    }
    let after = pairs.back().map_or(0, |pair| pair.to);
    let mut weekly = week.iter().peekable();
    for f1 in five
        .iter()
        .filter(|f| f.epoch == f2.epoch && f.obs_time >= after && f.obs_time < f2.obs_time)
    {
        while weekly.peek().is_some_and(|w| w.obs_time < f1.obs_time) {
            weekly.next();
        }
        let Some(w1) = weekly
            .peek()
            .filter(|w| w.obs_time == f1.obs_time && w.epoch == w2.epoch)
        else {
            continue;
        };
        let (Some(moved_5h), Some(moved_week)) = (
            f2.used_bp.checked_sub(f1.used_bp),
            w2.used_bp.checked_sub(w1.used_bp),
        ) else {
            continue;
        };
        if record_ratio_pair(
            pairs,
            f1.obs_time,
            f2.obs_time,
            moved_5h,
            moved_week,
            quantum,
        )
        .is_some()
        {
            break;
        }
    }
}

type AccountStandings =
    BTreeMap<AccountSlot, BTreeMap<(BucketPeriod, BucketScope), BucketStandingSpec>>;

fn window_standings(
    buckets: &mut BTreeMap<BucketKey, CalibrationBucket>,
    ratios: &BTreeMap<AccountSlot, VecDeque<RatioPair>>,
    latest: &BTreeMap<BucketKey, BucketReading>,
    now: u64,
) -> (AccountStandings, Vec<ShadowTransition>) {
    let mut by_slot = AccountStandings::new();
    let mut transitions = Vec::new();
    // Bucket keys order FiveHour before Week, so weekly estimates see the
    // already-computed 5-hour estimate for the same scope.
    for (key, bucket) in buckets {
        let standings = by_slot.entry(key.slot.clone()).or_default();
        let prior = if key.period == BucketPeriod::Week {
            let five = standings
                .get(&(BucketPeriod::FiveHour, key.scope))
                .map(|standing| &standing.estimate);
            let pairs: Vec<_> = ratios
                .get(&key.slot)
                .into_iter()
                .flatten()
                .copied()
                .collect();
            weekly_prior_micros(&key.slot.agent, key.scope, five, &pairs, now).0
        } else {
            shipped_prior_micros(&key.slot.agent, key.period, key.scope)
        };
        let quantum = WindowQuantum::for_agent(&key.slot.agent);
        let samples = bucket.sampler.samples.make_contiguous();
        let estimate = compute_frontier(samples, quantum, prior, key.period, now);
        if let Some(weight) = maybe_republish_weight(
            bucket.published_weight_micros,
            estimate.route_capacity_micros,
        ) {
            bucket.published_weight_micros = Some(weight);
        }
        let had_cut = bucket.shadow.candidate_cut.is_some();
        bucket.shadow.observe(samples, quantum, &estimate, now);
        match (had_cut, &bucket.shadow.candidate_cut) {
            (false, Some(cut)) => transitions.push(ShadowTransition::CutDetected {
                key: key.clone(),
                cut: cut.clone(),
            }),
            (true, None) => transitions.push(ShadowTransition::CutRestored { key: key.clone() }),
            _ => {}
        }
        standings.insert(
            (key.period, key.scope),
            BucketStandingSpec {
                period: key.period,
                scope: key.scope,
                reading: None,
                estimate,
                published_weight_micros: bucket
                    .published_weight_micros
                    .unwrap_or(estimate.route_capacity_micros),
            },
        );
    }
    for (key, reading) in latest {
        by_slot
            .entry(key.slot.clone())
            .or_default()
            .entry((key.period, key.scope))
            .or_insert_with(|| prior_standing(&key.slot.agent, key.period, key.scope, now))
            .reading = Some((*reading).into());
    }
    (by_slot, transitions)
}

fn prior_standing(
    agent: &str,
    period: BucketPeriod,
    scope: BucketScope,
    now: u64,
) -> BucketStandingSpec {
    let estimate = compute_frontier(
        &[],
        WindowQuantum::for_agent(agent),
        shipped_prior_micros(agent, period, scope),
        period,
        now,
    );
    BucketStandingSpec {
        period,
        scope,
        reading: None,
        estimate,
        published_weight_micros: estimate.route_capacity_micros,
    }
}

fn monthly_budget_allowance(pool: &PoolSpec) -> Option<u64> {
    match pool.kind {
        PoolKind::Credits | PoolKind::ApiKey => pool.monthly_allowance_micros,
        _ => None,
    }
}

fn pool_standing(pool: &PoolSpec, by_slot: &AccountStandings, now: u64) -> PoolStandingSpec {
    let slot = pool.account_slot();
    let mut buckets = Vec::new();
    if pool.kind == PoolKind::SubscriptionWindow {
        if let Some(standings) = by_slot.get(&slot) {
            buckets.extend(standings.values().copied());
        }
        let scope = primary_scope(&pool.agent);
        for period in [BucketPeriod::FiveHour, BucketPeriod::Week] {
            if !buckets
                .iter()
                .any(|bucket| bucket.period == period && bucket.scope == scope)
            {
                buckets.push(prior_standing(&pool.agent, period, scope, now));
            }
        }
        buckets.sort_unstable_by_key(|bucket| (bucket.period, bucket.scope));
    }
    if let Some(allowance) = monthly_budget_allowance(pool) {
        let estimate = BucketEstimate::exact(allowance);
        let reading = pool.monthly_spent_micros.map(|spent| StandingReadingSpec {
            obs_time: now,
            received_at: now,
            as_of_present: false,
            used_bp: budget_used_bp(spent, allowance),
            resets_at: None,
        });
        buckets.push(BucketStandingSpec {
            period: BucketPeriod::Month,
            scope: BucketScope::Budget,
            reading,
            estimate,
            published_weight_micros: estimate.route_capacity_micros,
        });
    }
    // The projected standing is owned by the caller independently of the configuration.
    PoolStandingSpec {
        pool: pool.clone(),
        slot,
        buckets,
    }
}

fn budget_used_bp(spent: u64, allowance: u64) -> u32 {
    if spent >= allowance {
        return BP_SCALE;
    }
    let numerator = u128::from(spent) * u128::from(BP_SCALE);
    div_ceil_u128(numerator, u128::from(allowance))
        .and_then(|bp| u32::try_from(bp).ok())
        .unwrap_or(BP_SCALE)
}

fn cap_poll_history(document: &mut CalibrationDocument) {
    order_buckets(&mut document.buckets);
    let before = document.buckets.len();
    // The persistence account limit keeps the accounts of the hottest buckets
    // first. The set owns identities while bucket and ratio state are pruned.
    let mut slots = BTreeSet::new();
    document
        .buckets
        .retain(|bucket| retain_slot(&mut slots, &bucket.key.slot));
    document
        .ratio_pairs
        .retain(|entry| retain_slot(&mut slots, &entry.slot));
    let omitted = u64::try_from(before - document.buckets.len()).unwrap_or(u64::MAX);
    document.omitted_buckets = document.omitted_buckets.saturating_add(omitted);
    cap_bucket_count(document);
}

fn retain_slot(slots: &mut BTreeSet<AccountSlot>, slot: &AccountSlot) -> bool {
    if slots.contains(slot) {
        return true;
    }
    if slots.len() == MAX_CALIBRATION_ACCOUNTS {
        return false;
    }
    slots.insert(slot.clone());
    true
}

// ---------------------------------------------------------------------------
// Pooled capacity projection
// ---------------------------------------------------------------------------

/// Representation of the configured accounts in the pooled percentage, by distinct slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoverageSummary {
    pub subscription_windows: usize,
    pub exact: usize,
    pub request_pool: usize,
    pub unmetered: usize,
    pub payg: usize,
    pub missing: usize,
    pub stale: usize,
    pub expired: usize,
    pub unreadable: usize,
    pub unusable: usize,
}

// For aliases with no eligible reading, prefer a diagnosed defect to absence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CoverageClass {
    Missing,
    Unmetered,
    RequestPool,
    Payg,
    Unusable,
    Stale,
    Expired,
    Unreadable,
    Exact,
    Subscription,
}

impl CoverageSummary {
    fn record(&mut self, class: CoverageClass) {
        let count = match class {
            CoverageClass::Subscription => &mut self.subscription_windows,
            CoverageClass::Exact => &mut self.exact,
            CoverageClass::RequestPool => &mut self.request_pool,
            CoverageClass::Unmetered => &mut self.unmetered,
            CoverageClass::Payg => &mut self.payg,
            CoverageClass::Missing => &mut self.missing,
            CoverageClass::Stale => &mut self.stale,
            CoverageClass::Expired => &mut self.expired,
            CoverageClass::Unreadable => &mut self.unreadable,
            CoverageClass::Unusable => &mut self.unusable,
        };
        *count = count.saturating_add(1);
    }
}

/// A pooled share of whole capacity, including any fractional basis point at zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PooledBudget {
    pub used_bp: u32,
    pub left_bp: u32,
    pub open_bp: u32,
    pub held_bp: u32,
    pub sub_bp_left: bool,
    pub sub_bp_open: bool,
    sub_bp_held: bool,
    quantum: WindowQuantum,
    remaining_scaled: u128,
}

/// Immediate subscription access and the earliest known reset that could open an account.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BurstReadiness {
    pub ready_accounts: usize,
    pub total_accounts: usize,
    pub next: Option<u64>,
}

/// Capacity and short-window readiness for a model or effort stratum.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PooledStanding {
    pub budget: Option<PooledBudget>,
    pub burst: BurstReadiness,
    pub coverage: CoverageSummary,
}

/// The model's base row and any effort levels with a different set of accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PooledModel {
    pub model: &'static str,
    pub standing: PooledStanding,
    pub strata: Vec<(Effort, PooledStanding)>,
}

/// The consequence of quota meters that cover more than one model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CouplingDisclosure {
    Shared {
        models: Vec<&'static str>,
        joint: PooledBudget,
    },
    NonLaminar {
        models: Vec<&'static str>,
    },
}

/// Whole-capacity model rows and machine-wide coverage of configured accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PooledReport {
    /// At least one catalogued model has an eligible subscription window.
    pub has_live_windows: bool,
    pub coverage: CoverageSummary,
    pub models: Vec<PooledModel>,
    pub coupling: Vec<CouplingDisclosure>,
    note: Option<&'static str>,
    verbose_pools: Vec<String>,
}

/// Remaining and open capacity stay scaled by BP_SCALE until the final division.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct CapacityAmounts {
    weight: u128,
    remaining_scaled: u128,
    open_scaled: u128,
}

impl CapacityAmounts {
    fn window(capacity: u64, used_bp: u32, reserve_bp: u32) -> Option<Self> {
        let weight = u128::from(capacity);
        let left_bp = BP_SCALE.checked_sub(used_bp)?;
        Some(Self {
            weight,
            remaining_scaled: weight.checked_mul(u128::from(left_bp))?,
            open_scaled: weight.checked_mul(u128::from(left_bp.saturating_sub(reserve_bp)))?,
        })
    }

    fn limiting(self, cap: Self) -> Self {
        Self {
            weight: self.weight.min(cap.weight),
            remaining_scaled: self.remaining_scaled.min(cap.remaining_scaled),
            open_scaled: self.open_scaled.min(cap.open_scaled),
        }
    }

    fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            weight: self.weight.checked_add(other.weight)?,
            remaining_scaled: self.remaining_scaled.checked_add(other.remaining_scaled)?,
            open_scaled: self.open_scaled.checked_add(other.open_scaled)?,
        })
    }
}

fn compute_pooled_budget(
    accounts: impl IntoIterator<Item = (CapacityAmounts, WindowQuantum)>,
) -> Option<PooledBudget> {
    let mut total = CapacityAmounts::default();
    let mut quantum = WindowQuantum::WholePercent;
    for (amounts, account_quantum) in accounts {
        if amounts.weight != 0 {
            quantum = if total.weight == 0 {
                account_quantum
            } else {
                WindowQuantum::WholePercent
            };
        }
        total = total.checked_add(amounts)?;
    }
    let left_bp = u32::try_from(total.remaining_scaled.checked_div(total.weight)?).ok()?;
    let open_bp = u32::try_from(total.open_scaled.checked_div(total.weight)?).ok()?;
    let held_bp = left_bp.checked_sub(open_bp)?;
    Some(PooledBudget {
        used_bp: BP_SCALE.checked_sub(left_bp)?,
        left_bp,
        open_bp,
        held_bp,
        sub_bp_left: left_bp == 0 && total.remaining_scaled != 0,
        sub_bp_open: open_bp == 0 && total.open_scaled != 0,
        sub_bp_held: held_bp == 0 && total.remaining_scaled > total.open_scaled,
        quantum,
        remaining_scaled: total.remaining_scaled,
    })
}

#[derive(Debug, Clone, Copy)]
struct ExactBudget {
    allowance: u64,
    spent: u64,
}

impl ExactBudget {
    fn amounts(self, reserve_bp: u32) -> Option<CapacityAmounts> {
        let remaining_micros = self.allowance.saturating_sub(self.spent);
        let weight = u128::from(self.allowance);
        let remaining_scaled = u128::from(remaining_micros).checked_mul(u128::from(BP_SCALE))?;
        let reserve_scaled = weight.checked_mul(u128::from(reserve_bp))?;
        Some(CapacityAmounts {
            weight,
            remaining_scaled,
            open_scaled: remaining_scaled.saturating_sub(reserve_scaled),
        })
    }

    fn more_conservative_than(self, other: Self) -> bool {
        // Cross products of 64-bit amounts fit in u128. Keep each pair intact
        // and prefer a smaller allowance when the remaining fractions agree.
        let left = u128::from(self.allowance.saturating_sub(self.spent))
            * u128::from(other.allowance.max(1));
        let right = u128::from(other.allowance.saturating_sub(other.spent))
            * u128::from(self.allowance.max(1));
        (left, self.allowance) < (right, other.allowance)
    }
}

/// Snapshot identity is checked before any account or alias is matched.
fn snapshot_matches_pools(snapshot: &WindowsSnapshot, current_pools_sha256: &str) -> bool {
    snapshot.schema == SNAPSHOT_SCHEMA
        && snapshot
            .pools_sha256
            .as_deref()
            .is_none_or(|sha| sha == current_pools_sha256)
}

fn find_pool_snapshot<'a>(
    snapshot: &'a WindowsSnapshot,
    pool: &PoolSpec,
    current_pools_sha256: &str,
) -> Option<&'a PoolWindows> {
    if !snapshot_matches_pools(snapshot, current_pools_sha256) {
        return None;
    }
    snapshot.pools.iter().find(|candidate| {
        candidate.pool == pool.name
            && candidate.agent == pool.agent
            && candidate.account == Some(pool.account_kind())
    })
}

#[derive(Clone, Copy)]
struct WindowAlias<'a> {
    snapshot: &'a PoolWindows,
    obs_time: u64,
    received_at: u64,
}

impl<'a> WindowAlias<'a> {
    fn checked(snapshot: Option<&'a PoolWindows>, now: u64) -> Result<Self, CoverageClass> {
        let snapshot = snapshot.ok_or(CoverageClass::Missing)?;
        match snapshot.state {
            PoolWindowsState::NotAsked => return Err(CoverageClass::Missing),
            PoolWindowsState::Unavailable => return Err(CoverageClass::Unreadable),
            PoolWindowsState::Read => {}
        }
        if snapshot.model_windows == Some(ModelWindowsStatus::Unreadable) {
            return Err(CoverageClass::Unreadable);
        }
        let received_at = snapshot.received_at.ok_or(CoverageClass::Missing)?;
        let obs_time = snapshot.as_of.unwrap_or(received_at);
        if now.saturating_sub(obs_time) > WINDOW_FRESH_MAX_AGE_SECS
            || obs_time > now.saturating_add(CLOCK_AHEAD_MAX_SECS)
        {
            return Err(CoverageClass::Stale);
        }
        Ok(Self {
            snapshot,
            obs_time,
            received_at,
        })
    }

    fn reading(self, window: &WindowObservation, now: u64) -> Result<ReadingInput, CoverageClass> {
        match window.state {
            WindowState::Absent => return Err(CoverageClass::Missing),
            WindowState::Unreadable => return Err(CoverageClass::Unreadable),
            WindowState::Read => {}
        }
        if window.resets_at.is_some_and(|reset| reset <= now) {
            return Err(CoverageClass::Expired);
        }
        let used_bp = window
            .used_bp
            .filter(|&used| used <= BP_SCALE)
            .ok_or(CoverageClass::Unreadable)?;
        Ok(ReadingInput {
            obs_time: self.obs_time,
            received_at: self.received_at,
            as_of_present: self.snapshot.as_of.is_some(),
            used_bp,
            resets_at: window.resets_at,
        })
    }

    fn weekly(self, scope: BucketScope) -> Option<&'a WindowObservation> {
        self.snapshot
            .windows
            .iter()
            .find(|window| window.period == BucketPeriod::Week && window.scope == scope)
    }
}

enum PoolAlias<'a> {
    Window(WindowAlias<'a>),
    Exact(ExactBudget),
    Excluded(CoverageClass),
}

impl<'a> PoolAlias<'a> {
    fn classify(pool: &PoolSpec, snapshot: Option<&'a PoolWindows>, now: u64) -> Self {
        match pool.kind {
            PoolKind::RequestPool => Self::Excluded(CoverageClass::RequestPool),
            PoolKind::Unmetered => Self::Excluded(CoverageClass::Unmetered),
            PoolKind::Credits | PoolKind::ApiKey if pool.monthly_allowance_micros.is_none() => {
                Self::Excluded(CoverageClass::Payg)
            }
            _ if !pool.usable => Self::Excluded(CoverageClass::Unusable),
            PoolKind::Credits | PoolKind::ApiKey => {
                match pool.monthly_allowance_micros.zip(pool.monthly_spent_micros) {
                    Some((allowance, spent)) => Self::Exact(ExactBudget { allowance, spent }),
                    None => Self::Excluded(CoverageClass::Missing),
                }
            }
            PoolKind::SubscriptionWindow => match WindowAlias::checked(snapshot, now) {
                Ok(alias) => Self::Window(alias),
                Err(class) => Self::Excluded(class),
            },
        }
    }
}

#[derive(Default)]
struct AccountAliases<'a> {
    reserve_bp: u32,
    aliases: Vec<PoolAlias<'a>>,
}

type ScopedReading = (BucketScope, ReadingInput);
type WindowReadings = BTreeMap<(BucketPeriod, BucketScope), ReadingInput>;

#[derive(Clone, Copy)]
enum AccountEvaluation {
    Subscription {
        primary: ScopedReading,
        model_cap: Option<ScopedReading>,
    },
    Exact(ExactBudget),
    Excluded(CoverageClass),
}

impl AccountEvaluation {
    fn coverage(self) -> CoverageClass {
        match self {
            Self::Subscription { .. } => CoverageClass::Subscription,
            Self::Exact(_) => CoverageClass::Exact,
            Self::Excluded(class) => class,
        }
    }

    fn preferred_to(self, other: Self) -> bool {
        match (self, other) {
            (
                Self::Subscription { primary, model_cap },
                Self::Subscription {
                    primary: previous,
                    model_cap: previous_cap,
                },
            ) => {
                (
                    reading_rank(primary.1),
                    model_cap.map(|(_, cap)| reading_rank(cap)),
                ) > (
                    reading_rank(previous.1),
                    previous_cap.map(|(_, cap)| reading_rank(cap)),
                )
            }
            (Self::Exact(budget), Self::Exact(previous)) => budget.more_conservative_than(previous),
            _ => self.coverage() > other.coverage(),
        }
    }
}

fn eligible_weekly_windows(
    alias: WindowAlias<'_>,
    primary: Option<BucketScope>,
    model_scope: Option<BucketScope>,
    now: u64,
) -> Result<AccountEvaluation, CoverageClass> {
    let scope = primary.ok_or(CoverageClass::Missing)?;
    let weekly = alias.weekly(scope).ok_or(CoverageClass::Missing)?;
    let primary = (scope, alias.reading(weekly, now)?);
    let model_cap = if let Some(scope) = model_scope {
        match alias.weekly(scope) {
            Some(window) => Some((scope, alias.reading(window, now)?)),
            None if matches!(
                alias.snapshot.model_windows,
                Some(ModelWindowsStatus::Read | ModelWindowsStatus::Absent)
            ) =>
            {
                None
            }
            None => return Err(CoverageClass::Missing),
        }
    } else {
        None
    };
    Ok(AccountEvaluation::Subscription { primary, model_cap })
}

fn evaluate_account_for_model(
    aliases: &AccountAliases<'_>,
    agent: &str,
    model: Option<&str>,
    now: u64,
) -> AccountEvaluation {
    let buckets = model.map_or_else(Vec::new, |model| buckets_for_model(agent, &Name::of(model)));
    let mut weekly = buckets
        .into_iter()
        .filter_map(|(period, scope)| (period == BucketPeriod::Week).then_some(scope));
    let primary = weekly.next();
    let model_scope = weekly.next();
    let mut best = AccountEvaluation::Excluded(CoverageClass::Missing);
    for alias in &aliases.aliases {
        let candidate = match *alias {
            PoolAlias::Window(window) => eligible_weekly_windows(window, primary, model_scope, now)
                .unwrap_or_else(AccountEvaluation::Excluded),
            PoolAlias::Exact(budget) => AccountEvaluation::Exact(budget),
            PoolAlias::Excluded(class) => AccountEvaluation::Excluded(class),
        };
        if candidate.preferred_to(best) {
            best = candidate;
        }
    }
    best
}

fn shared_window_readings(aliases: &AccountAliases<'_>, agent: &str, now: u64) -> WindowReadings {
    let mut readings = WindowReadings::new();
    for alias in &aliases.aliases {
        let PoolAlias::Window(alias) = alias else {
            continue;
        };
        for window in &alias.snapshot.windows {
            let shared_scope = window.scope == primary_scope(agent)
                || (agent == "antigravity"
                    && window.scope == BucketScope::Model(ModelScope::ThirdParty));
            if !shared_scope
                || !matches!(window.period, BucketPeriod::FiveHour | BucketPeriod::Week)
            {
                continue;
            }
            if let Ok(reading) = alias.reading(window, now) {
                let best = readings
                    .entry((window.period, window.scope))
                    .or_insert(reading);
                if reading_rank(reading) > reading_rank(*best) {
                    *best = reading;
                }
            }
        }
    }
    readings
}

fn pooled_estimate(
    history: Option<&CalibrationDocument>,
    slot: &AccountSlot,
    period: BucketPeriod,
    scope: BucketScope,
    prior: u64,
    now: u64,
) -> BucketEstimate {
    let samples: Vec<_> = history
        .and_then(|document| {
            document.buckets.iter().find(|bucket| {
                bucket.key.slot == *slot && bucket.key.period == period && bucket.key.scope == scope
            })
        })
        .into_iter()
        .flat_map(|bucket| bucket.sampler.samples.iter().copied())
        .collect();
    compute_frontier(
        &samples,
        WindowQuantum::for_agent(&slot.agent),
        prior,
        period,
        now,
    )
}

fn weekly_capacity(
    slot: &AccountSlot,
    scope: BucketScope,
    history: Option<&CalibrationDocument>,
    now: u64,
) -> u64 {
    let five_hour = pooled_estimate(
        history,
        slot,
        BucketPeriod::FiveHour,
        scope,
        shipped_prior_micros(&slot.agent, BucketPeriod::FiveHour, scope),
        now,
    );
    let ratios: Vec<_> = history
        .and_then(|document| {
            document
                .ratio_pairs
                .iter()
                .find(|entry| entry.slot == *slot)
        })
        .into_iter()
        .flat_map(|entry| entry.pairs.iter().copied())
        .collect();
    let (prior, _) = weekly_prior_micros(&slot.agent, scope, Some(&five_hour), &ratios, now);
    let estimate = pooled_estimate(history, slot, BucketPeriod::Week, scope, prior, now);
    estimate.size_micros.unwrap_or(prior)
}

struct SlotProjection<'a> {
    agent: &'a str,
    reserve_bp: u32,
    coverage: CoverageClass,
    models: BTreeMap<&'static str, AccountEvaluation>,
    shared_windows: WindowReadings,
    weekly_capacity: BTreeMap<BucketScope, u64>,
}

fn project_slot<'a>(
    slot: &'a AccountSlot,
    aliases: &AccountAliases<'_>,
    models: impl IntoIterator<Item = &'static str>,
    history: Option<&CalibrationDocument>,
    now: u64,
) -> SlotProjection<'a> {
    // Resolve shared meters before looking at which models any alias can serve.
    let shared_windows = shared_window_readings(aliases, &slot.agent, now);
    let mut capacities = BTreeMap::new();
    let models: BTreeMap<_, _> = models
        .into_iter()
        .map(|model| {
            let mut evaluation = evaluate_account_for_model(aliases, &slot.agent, Some(model), now);
            if let AccountEvaluation::Subscription { primary, model_cap } = &mut evaluation {
                let Some(&shared) = shared_windows.get(&(BucketPeriod::Week, primary.0)) else {
                    return (model, AccountEvaluation::Excluded(CoverageClass::Missing));
                };
                primary.1 = shared;
                // The selected cap came from an alias eligible for this model.
                for (scope, _) in std::iter::once(*primary).chain(*model_cap) {
                    capacities
                        .entry(scope)
                        .or_insert_with(|| weekly_capacity(slot, scope, history, now));
                }
            }
            (model, evaluation)
        })
        .collect();
    let coverage = models
        .values()
        .map(|evaluation| evaluation.coverage())
        .max()
        .unwrap_or_else(|| evaluate_account_for_model(aliases, &slot.agent, None, now).coverage());
    SlotProjection {
        agent: &slot.agent,
        reserve_bp: aliases.reserve_bp,
        coverage,
        models,
        shared_windows,
        weekly_capacity: capacities,
    }
}

type WeightedMeter = (BucketScope, CapacityAmounts);

enum AccountBurst {
    Ready,
    Blocked(Option<u64>),
}

impl SlotProjection<'_> {
    fn window_amounts(&self, (scope, reading): ScopedReading) -> Option<WeightedMeter> {
        let capacity = *self.weekly_capacity.get(&scope)?;
        Some((
            scope,
            CapacityAmounts::window(capacity, reading.used_bp, self.reserve_bp)?,
        ))
    }

    fn meters_for_model(
        &self,
        evaluation: AccountEvaluation,
    ) -> Option<(WeightedMeter, Option<WeightedMeter>)> {
        match evaluation {
            AccountEvaluation::Subscription { primary, model_cap } => {
                let cap = match model_cap {
                    Some(cap) => Some(self.window_amounts(cap)?),
                    None => None,
                };
                Some((self.window_amounts(primary)?, cap))
            }
            AccountEvaluation::Exact(budget) => Some((
                (BucketScope::Budget, budget.amounts(self.reserve_bp)?),
                None,
            )),
            AccountEvaluation::Excluded(_) => None,
        }
    }

    fn amounts_for_model(
        &self,
        evaluation: AccountEvaluation,
    ) -> Option<(CapacityAmounts, WindowQuantum)> {
        let ((_, primary), cap) = self.meters_for_model(evaluation)?;
        let amounts = cap.map_or(primary, |(_, cap)| primary.limiting(cap));
        let quantum = match evaluation {
            AccountEvaluation::Subscription { .. } => WindowQuantum::for_agent(self.agent),
            _ => WindowQuantum::WholePercent,
        };
        Some((amounts, quantum))
    }

    fn account_burst(&self, evaluation: AccountEvaluation) -> Option<AccountBurst> {
        let AccountEvaluation::Subscription { primary, model_cap } = evaluation else {
            return None;
        };
        if self.reserve_bp >= BP_SCALE {
            return Some(AccountBurst::Blocked(None));
        }
        let Some(&five_hour) = self
            .shared_windows
            .get(&(BucketPeriod::FiveHour, primary.0))
        else {
            return Some(AccountBurst::Blocked(None));
        };
        let mut next = None;
        for (_, reading) in std::iter::once((primary.0, five_hour))
            .chain(std::iter::once(primary))
            .chain(model_cap)
        {
            if BP_SCALE.saturating_sub(reading.used_bp) <= self.reserve_bp {
                let Some(reset) = reading.resets_at else {
                    return Some(AccountBurst::Blocked(None));
                };
                next = next.max(Some(reset));
            }
        }
        Some(match next {
            Some(reset) => AccountBurst::Blocked(Some(reset)),
            None => AccountBurst::Ready,
        })
    }
}

fn route_supports_stratum(agent: &str, model: &str, effort: Effort) -> bool {
    match agent {
        "antigravity" => crate::agent::antigravity::validate_effort(model, Some(effort)).is_ok(),
        "claude-code" | "codex" | "copilot" => lookup(agent, model).is_some(),
        _ => false,
    }
}

fn pooled_standing(accounts: &[(&SlotProjection<'_>, AccountEvaluation)]) -> PooledStanding {
    let mut standing = PooledStanding {
        budget: compute_pooled_budget(
            accounts
                .iter()
                .filter_map(|(slot, evaluation)| slot.amounts_for_model(*evaluation)),
        ),
        ..PooledStanding::default()
    };
    for &(slot, evaluation) in accounts {
        standing.coverage.record(evaluation.coverage());
        if let Some(burst) = slot.account_burst(evaluation) {
            standing.burst.total_accounts += 1;
            match burst {
                AccountBurst::Ready => standing.burst.ready_accounts += 1,
                AccountBurst::Blocked(Some(reset)) => {
                    standing.burst.next =
                        Some(standing.burst.next.map_or(reset, |next| next.min(reset)));
                }
                AccountBurst::Blocked(None) => {}
            }
        }
    }
    standing
}

fn pooled_model(model: &'static str, slots: &[SlotProjection<'_>]) -> PooledModel {
    let accounts: Vec<_> = slots
        .iter()
        .filter_map(|slot| Some((slot, *slot.models.get(model)?)))
        .collect();
    let strata = [Effort::XHigh, Effort::Max]
        .into_iter()
        .filter_map(|effort| {
            let mut differs = false;
            let supported: Vec<_> = accounts
                .iter()
                .copied()
                .filter(|(slot, evaluation)| {
                    let supported = route_supports_stratum(slot.agent, model, effort);
                    differs |= !supported && !matches!(evaluation, AccountEvaluation::Excluded(_));
                    supported
                })
                .collect();
            differs.then(|| (effort, pooled_standing(&supported)))
        })
        .collect();
    PooledModel {
        model,
        standing: pooled_standing(&accounts),
        strata,
    }
}

type ModelSet = BTreeSet<&'static str>;
type QuotaScopes = BTreeMap<ModelSet, CapacityAmounts>;

struct CouplingAccount {
    scopes: QuotaScopes,
    hundredth_models: ModelSet,
}

fn coupling_account(slot: &SlotProjection<'_>) -> Option<CouplingAccount> {
    let mut meters = BTreeMap::<_, (ModelSet, _)>::new();
    let mut hundredth_models = ModelSet::new();
    for (&model, &evaluation) in &slot.models {
        let Some((primary, model_cap)) = slot.meters_for_model(evaluation) else {
            continue;
        };
        if matches!(evaluation, AccountEvaluation::Subscription { .. })
            && WindowQuantum::for_agent(slot.agent) == WindowQuantum::Hundredth
        {
            hundredth_models.insert(model);
        }
        for (meter, amounts) in std::iter::once(primary).chain(model_cap) {
            let (models, cap) = meters
                .entry(meter)
                .or_insert_with(|| (ModelSet::new(), amounts));
            models.insert(model);
            *cap = cap.limiting(amounts);
        }
    }
    let mut scopes = QuotaScopes::new();
    for (models, amounts) in meters.into_values() {
        let cap = scopes.entry(models).or_insert(amounts);
        *cap = cap.limiting(amounts);
    }
    (!scopes.is_empty()).then_some(CouplingAccount {
        scopes,
        hundredth_models,
    })
}

fn laminar_joint(scopes: &QuotaScopes, models: &ModelSet) -> Option<CapacityAmounts> {
    let mut scopes: Vec<_> = scopes
        .iter()
        .filter(|(scope, _)| scope.is_subset(models))
        .collect();
    scopes.sort_unstable_by_key(|(scope, _)| scope.len());
    let mut roots: Vec<(&ModelSet, CapacityAmounts)> = Vec::new();
    for (scope, &cap) in scopes {
        let mut children = CapacityAmounts::default();
        let mut covered = 0_usize;
        let mut disjoint = Vec::new();
        for (child, capacity) in roots {
            if child.is_subset(scope) {
                children = children.checked_add(capacity)?;
                covered = covered.checked_add(child.len())?;
            } else {
                disjoint.push((child, capacity));
            }
        }
        // A model outside the children can use any capacity left by them.
        // With complete child coverage their sum also bounds the parent.
        let capacity = if covered == scope.len() {
            cap.limiting(children)
        } else {
            cap
        };
        disjoint.push((scope, capacity));
        roots = disjoint;
    }
    roots
        .into_iter()
        .try_fold(CapacityAmounts::default(), |sum, (_, capacity)| {
            sum.checked_add(capacity)
        })
}

fn coupling_disclosures(
    accounts: &[CouplingAccount],
    rows: &[PooledModel],
) -> Vec<CouplingDisclosure> {
    let unique: BTreeSet<_> = accounts
        .iter()
        .flat_map(|account| account.scopes.keys())
        .collect();
    let scopes: Vec<_> = unique.into_iter().collect();
    let mut crossing = ModelSet::new();
    // Validate the entire family before evaluating any joint amount.
    for (index, &left) in scopes.iter().enumerate() {
        for &right in scopes.iter().skip(index + 1) {
            if !left.is_disjoint(right) && !left.is_subset(right) && !right.is_subset(left) {
                crossing.extend(left.union(right).copied());
            }
        }
    }
    if !crossing.is_empty() {
        return vec![CouplingDisclosure::NonLaminar {
            models: crossing.into_iter().collect(),
        }];
    }

    scopes
        .iter()
        .filter(|scope| {
            scope.len() > 1
                && !scopes
                    .iter()
                    .any(|other| other.len() > scope.len() && scope.is_subset(other))
        })
        .filter_map(|models| {
            let amounts: Option<Vec<_>> = accounts
                .iter()
                .map(|account| {
                    let quantum = if account.hundredth_models.is_disjoint(models) {
                        WindowQuantum::WholePercent
                    } else {
                        WindowQuantum::Hundredth
                    };
                    Some((laminar_joint(&account.scopes, models)?, quantum))
                })
                .collect();
            let joint = compute_pooled_budget(amounts?)?;
            let independent = rows
                .iter()
                .filter(|row| models.contains(row.model))
                .filter_map(|row| row.standing.budget)
                .try_fold(0_u128, |sum, budget| {
                    sum.checked_add(budget.remaining_scaled)
                })?;
            (joint.remaining_scaled < independent).then(|| CouplingDisclosure::Shared {
                models: models.iter().copied().collect(),
                joint,
            })
        })
        .collect()
}

fn build_pooled_report(
    pools: &[PoolSpec],
    windows: &WindowsSnapshot,
    calibration: Option<&CalibrationDocument>,
    current_pools_sha256: &str,
    now: u64,
) -> PooledReport {
    let history = calibration.filter(|doc| doc.pools_fingerprint_sha256 == current_pools_sha256);
    let note = calibration.and_then(|doc| {
        match (history.is_some(), windows.snapshot_gen == doc.snapshot_gen) {
            (true, true) => None,
            (true, false) => Some("snapshot generations differ; using current windows with matching calibration history"),
            (false, true) => Some("calibration pool fingerprint differs; using capacity priors"),
            (false, false) => Some("snapshot generations and calibration pool fingerprint differ; using capacity priors"),
        }
    });

    let mut accounts = BTreeMap::<_, AccountAliases<'_>>::new();
    let mut verbose_pools = Vec::new();
    for pool in pools {
        let aliases = accounts.entry(pool.account_slot()).or_default();
        // A full reserve closes both open headroom and burst readiness for every alias.
        let reserve_bp = if pool.held { BP_SCALE } else { pool.reserve_bp };
        aliases.reserve_bp = aliases.reserve_bp.max(reserve_bp);
        let snapshot = find_pool_snapshot(windows, pool, current_pools_sha256);
        if let Some(snapshot) = snapshot {
            verbose_pools.push(render_pool_windows(snapshot));
        }
        aliases
            .aliases
            .push(PoolAlias::classify(pool, snapshot, now));
    }
    let slots: Vec<_> = accounts
        .iter()
        .map(|(slot, aliases)| {
            let models = CATALOG
                .iter()
                .filter(|row| row.agent == slot.agent)
                .map(|row| row.model);
            project_slot(slot, aliases, models, history, now)
        })
        .collect();
    let mut coverage = CoverageSummary::default();
    for slot in &slots {
        coverage.record(slot.coverage);
    }
    let model_names: ModelSet = slots
        .iter()
        .flat_map(|slot| slot.models.keys().copied())
        .collect();
    let models: Vec<_> = model_names
        .into_iter()
        .map(|model| pooled_model(model, &slots))
        .collect();
    let coupling_accounts: Vec<_> = slots.iter().filter_map(coupling_account).collect();
    let coupling = coupling_disclosures(&coupling_accounts, &models);
    PooledReport {
        has_live_windows: coverage.subscription_windows != 0,
        coverage,
        models,
        coupling,
        note,
        verbose_pools,
    }
}

const WINDOWS_SNAPSHOT_FILE: &str = "windows-latest.json";
const CALIBRATION_FILE: &str = "calibration.json";

fn read_report_snapshot<T>(
    directory: &Path,
    filename: &str,
    decode: fn(&[u8]) -> Result<T, SnapshotDefect>,
) -> Result<Option<T>, &'static str> {
    let path = directory.join(filename);
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("could not stat snapshot"),
    };
    if !metadata.is_file() {
        return Err("snapshot must be a regular file");
    }
    if usize::try_from(metadata.len()).map_or(true, |length| length > MAX_SNAPSHOT_BYTES) {
        return Err("snapshot exceeds the byte limit");
    }
    let bytes = match crate::util::read_file_bounded(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("could not read snapshot"),
    };
    // The codecs also check the byte limit after the bounded read.
    decode(&bytes).map(Some).map_err(|defect| match defect {
        SnapshotDefect::TooLarge => "snapshot exceeds the byte limit",
        SnapshotDefect::UnsupportedSchema { .. }
        | SnapshotDefect::UnsupportedCalculation { .. } => "unsupported snapshot version",
        SnapshotDefect::Malformed
        | SnapshotDefect::TooManyBuckets
        | SnapshotDefect::TooManyAccounts => "invalid snapshot",
    })
}

/// Loads the pooled capacity view from the serve directory. An absent file
/// allows legacy fallback. Invalid windows also fall back, while unreadable
/// calibration history leaves eligible windows weighted by shipped priors.
pub fn load_pooled_report(
    serve_dir: Option<&Path>,
    pools: &[PoolSpec],
    now_unix: u64,
    warnings: &mut Vec<String>,
) -> Option<PooledReport> {
    let directory = serve_dir?;
    let windows = match read_report_snapshot(
        directory,
        WINDOWS_SNAPSHOT_FILE,
        decode_persisted_windows_json,
    ) {
        Ok(windows) => windows?,
        Err(reason) => {
            warnings.push(format!("{WINDOWS_SNAPSHOT_FILE}: {reason}"));
            return None;
        }
    };
    let fingerprint = pools_fingerprint_sha256(pools);
    if !snapshot_matches_pools(&windows, &fingerprint) {
        warnings.push(format!("{WINDOWS_SNAPSHOT_FILE}: pool fingerprint differs"));
        return None;
    }
    let calibration =
        match read_report_snapshot(directory, CALIBRATION_FILE, decode_calibration_json) {
            Ok(calibration) => Some(calibration?),
            Err(reason) => {
                warnings.push(format!(
                    "{CALIBRATION_FILE}: {reason}; using capacity priors"
                ));
                None
            }
        };
    Some(build_pooled_report(
        pools,
        &windows,
        calibration.as_ref(),
        &fingerprint,
        now_unix,
    ))
}

fn render_hundredth_share(bp: u32, sub_bp: bool) -> String {
    if sub_bp {
        "<0.01%".into()
    } else {
        format!(
            "{}.{:02}%",
            bp / QUANTUM_WHOLE_PERCENT_BP,
            bp % QUANTUM_WHOLE_PERCENT_BP
        )
    }
}

fn render_whole_share(bp: u32, sub_bp: bool, rounded_pct: u32) -> String {
    if bp == 0 && !sub_bp {
        "0%".into()
    } else if bp < QUANTUM_WHOLE_PERCENT_BP {
        "<1%".into()
    } else {
        format!("{rounded_pct}%")
    }
}

fn render_left(budget: PooledBudget) -> String {
    if budget.left_bp >= QUANTUM_WHOLE_PERCENT_BP
        && budget.quantum == WindowQuantum::Hundredth
        && budget.left_bp % QUANTUM_WHOLE_PERCENT_BP != 0
    {
        render_hundredth_share(budget.left_bp, budget.sub_bp_left)
    } else {
        render_whole_share(
            budget.left_bp,
            budget.sub_bp_left,
            budget.left_bp / QUANTUM_WHOLE_PERCENT_BP,
        )
    }
}

fn render_budget(budget: PooledBudget) -> String {
    let step = QUANTUM_WHOLE_PERCENT_BP;
    if budget.left_bp == 0 && !budget.sub_bp_left {
        return "100% used (0% left)".into();
    }
    let (used, open, held) = if budget.left_bp >= step
        && budget.quantum == WindowQuantum::Hundredth
        && budget.left_bp % step != 0
    {
        (
            render_hundredth_share(budget.used_bp, false),
            render_hundredth_share(budget.open_bp, budget.sub_bp_open),
            render_hundredth_share(budget.held_bp, budget.sub_bp_held),
        )
    } else {
        let left_pct = budget.left_bp / step;
        let mut open_pct = budget.open_bp / step;
        let mut held_pct = budget.held_bp / step;
        if open_pct + held_pct < left_pct {
            // Assign the remainder to a numeric share. Favor the larger
            // fraction when both qualify, with ties going to held capacity.
            if open_pct > 0 && (held_pct == 0 || budget.open_bp % step > budget.held_bp % step) {
                open_pct += 1;
            } else if held_pct > 0 {
                held_pct += 1;
            }
        }
        let used = if budget.left_bp < step {
            ">99%".into()
        } else {
            format!("{}%", (BP_SCALE / step).saturating_sub(left_pct))
        };
        (
            used,
            render_whole_share(budget.open_bp, budget.sub_bp_open, open_pct),
            render_whole_share(budget.held_bp, budget.sub_bp_held, held_pct),
        )
    };
    let left = render_left(budget);
    format!("{used} used ({left} left: {open} open to upstroke, {held} held back)")
}

fn render_standing(standing: &PooledStanding) -> String {
    let mut result = standing
        .budget
        .map_or_else(|| "no compatible capacity reading".into(), render_budget);
    let BurstReadiness {
        ready_accounts,
        total_accounts,
        next,
    } = standing.burst;
    if total_accounts > 0 {
        result.push_str(&format!(
            " | burst {ready_accounts} of {total_accounts} ready"
        ));
        if let Some(reset) = next {
            let hours = (reset / 3_600) % 24;
            let minutes = (reset / 60) % 60;
            result.push_str(&format!(", next {hours:02}:{minutes:02}Z"));
        }
    }
    result
}

fn render_coverage(coverage: CoverageSummary) -> String {
    let covered = format!(
        "coverage: {} live subscription, {} exact monthly",
        coverage.subscription_windows, coverage.exact,
    );
    let excluded: Vec<_> = [
        (coverage.request_pool, "request pool"),
        (coverage.unmetered, "unmetered"),
        (coverage.payg, "undated PAYG"),
        (coverage.missing, "missing"),
        (coverage.stale, "stale"),
        (coverage.expired, "expired"),
        (coverage.unreadable, "unreadable"),
        (coverage.unusable, "unusable"),
    ]
    .into_iter()
    .filter(|&(count, _)| count != 0)
    .map(|(count, label)| format!("{count} {label}"))
    .collect();
    if excluded.is_empty() {
        covered
    } else {
        format!("{covered} | excluded {}", excluded.join(", "))
    }
}

fn render_pool_windows(pool: &PoolWindows) -> String {
    let readings: Vec<_> = pool
        .windows
        .iter()
        .map(|window| {
            let period = match window.period {
                BucketPeriod::FiveHour => "five-hour",
                BucketPeriod::Week => "weekly",
                BucketPeriod::Month => "monthly",
            };
            let scope = match window.scope {
                BucketScope::All => "all",
                BucketScope::Model(ModelScope::Opus) => "opus",
                BucketScope::Model(ModelScope::Sonnet) => "sonnet",
                BucketScope::Model(ModelScope::Haiku) => "haiku",
                BucketScope::Model(ModelScope::Fable) => "fable",
                BucketScope::Model(ModelScope::ThirdParty) => "third-party",
                BucketScope::Gemini => "gemini",
                BucketScope::Budget => "budget",
            };
            let reading = match (window.state, window.used_bp) {
                (WindowState::Read, Some(bp)) => {
                    let share = if bp % QUANTUM_WHOLE_PERCENT_BP == 0 {
                        format!("{}%", bp / QUANTUM_WHOLE_PERCENT_BP)
                    } else {
                        render_hundredth_share(bp, false)
                    };
                    format!("{share} used")
                }
                (WindowState::Absent, _) => "missing".to_owned(),
                (WindowState::Unreadable | WindowState::Read, _) => "unreadable".to_owned(),
            };
            format!("{period} ({scope}) {reading}")
        })
        .collect();
    let detail = if readings.is_empty() {
        match pool.state {
            PoolWindowsState::Read => "no windows",
            PoolWindowsState::Unavailable => "unavailable",
            PoolWindowsState::NotAsked => "not asked",
        }
        .to_owned()
    } else {
        readings.join(", ")
    };
    format!("  {} windows: {detail}", pool.pool.escape_debug())
}

/// Renders the model rows, burst readiness, capability strata and quota disclosures.
/// Verbose output also includes snapshot window readings and calibration diagnostics.
#[must_use]
pub fn render_pooled_summary(report: &PooledReport, verbose: bool) -> String {
    let mut lines = vec![render_coverage(report.coverage)];
    for model in &report.models {
        if model.standing.budget.is_some() {
            lines.push(format!(
                "{}: {}",
                model.model,
                render_standing(&model.standing)
            ));
            for (effort, standing) in &model.strata {
                lines.push(format!("  {effort}: {}", render_standing(standing)));
            }
        }
    }
    for disclosure in &report.coupling {
        match disclosure {
            CouplingDisclosure::Shared { models, joint } => {
                let individual: Vec<_> = report
                    .models
                    .iter()
                    .filter(|row| models.contains(&row.model))
                    .filter_map(|row| row.standing.budget)
                    .map(render_left)
                    .collect();
                let each = match individual.as_slice() {
                    [first, rest @ ..] if rest.iter().all(|share| share == first) => {
                        format!("{first} each")
                    }
                    _ => individual.join(" + "),
                };
                lines.push(format!(
                    "shared: {} draw on the same quota: {} left in all, not {each}",
                    models.join(", "),
                    render_left(*joint),
                ));
            }
            CouplingDisclosure::NonLaminar { models } => lines.push(format!(
                "shared: {} draw on overlapping quotas; no joint percentage",
                models.join(", "),
            )),
        }
    }
    let mut summary = lines.join("\n");
    if verbose {
        for detail in report
            .note
            .into_iter()
            .chain(report.verbose_pools.iter().map(String::as_str))
        {
            summary.push('\n');
            summary.push_str(detail);
        }
    }
    summary
}

// ---------------------------------------------------------------------------
// Seeded property & unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
