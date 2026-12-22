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
// Grant-local BurnEvidence & 19-model nano-dollar pricing table
// ---------------------------------------------------------------------------

/// Grant-local API-equivalent burn evidence derived from a protocol [`Close`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BurnEvidence {
    /// Complete grant-local burn in micro-dollars.
    Complete(u64),
    /// Verified lower bound on grant-local burn in micro-dollars (partial tokens, or
    /// cache writes kept for an unknown time).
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
    /// Prompt cache-creation input token rate in nano-dollars per token: the one-hour
    /// rate where writes are priced by how long they are kept.
    pub cache_write_nano: u64,
    /// Lowest listed cache-creation rate in nano-dollars per token: the five-minute
    /// rate where writes are priced by how long they are kept, else `cache_write_nano`.
    pub cache_write_min_nano: u64,
    /// Prompt cache-read input token rate in nano-dollars per token.
    pub cache_read_nano: u64,
    /// Output token rate in nano-dollars per token (covers any reasoning subset).
    pub output_nano: u64,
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

/// Static nano-dollar/token pricing table covering all 19 catalogued models.
pub const MODEL_RATES: [ModelRates; 19] = [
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
    rates("gpt-5.6-sol", 2_500, 2_500, 250, 15_000),
    rates("gpt-6-astra", 2_500, 2_500, 250, 15_000),
    rates("gpt-6.2-sol", 2_500, 2_500, 250, 15_000),
    rates("gpt-6.2-astra", 2_500, 2_500, 250, 15_000),
    // Google family
    rates("gemini-3.1-pro", 2_000, 2_000, 200, 12_000),
    rates("gemini-4-hydrogen", 500, 500, 50, 3_000),
    rates("gemini-4-carbon", 1_500, 1_500, 150, 10_000),
    rates("gemini-4-neon", 3_000, 3_000, 300, 18_000),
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
/// integer arithmetic, returning the uncapped `floor(total_nano / 1_000)` in
/// micro-dollars.
///
/// `reasoning_output` is an informational subset of `output` (design §27) and
/// is never added. `None` means a rate above [`MAX_RATE_NANO_PER_TOKEN`] or
/// `u128` overflow.
pub(crate) fn price_tokens_u128(tokens: &TokenUsage, rates: ModelRates) -> Option<u128> {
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
    let n_out = u128::from(tokens.output().map_or(0, TokenCount::get));

    let in_nano = n_in.checked_mul(u128::from(rates.input_nano))?;
    let cw_nano = n_cw.checked_mul(u128::from(rates.cache_write_nano))?;
    let cr_nano = n_cr.checked_mul(u128::from(rates.cache_read_nano))?;
    let out_nano = n_out.checked_mul(u128::from(rates.output_nano))?;

    let total_nano = in_nano
        .checked_add(cw_nano)?
        .checked_add(cr_nano)?
        .checked_add(out_nano)?;
    total_nano.checked_div(NANO_PER_MICRO)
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

/// Prices `tokens` as `price_tokens_u128` does, but with every cache write at the
/// model's lowest listed rate.
///
/// Protocol version 1 does not report how long a write was kept, so the counts alone
/// prove no more than this price.
pub(crate) fn min_price_tokens_u128(tokens: &TokenUsage, rates: ModelRates) -> Option<u128> {
    let lowest = ModelRates {
        cache_write_nano: rates.cache_write_min_nano,
        ..rates
    };
    price_tokens_u128(tokens, lowest)
}

/// Derives grant-local [`BurnEvidence`] for a protocol [`Close`].
///
/// With exact-model rates, `p` is the [`price_tokens`] price and `min` the same price
/// with cache writes at [`ModelRates::cache_write_min_nano`], because a close does not
/// say how long a write was kept.
///
/// - [`Outcome::NotStarted`] always returns [`BurnEvidence::NotStarted`].
/// - `claude-code` with both `cost` and `tokens` and [`RateQuality::ExactModel`]
///   cross-checks the reported cost: complete tokens yield `Complete(cost.min(p))`;
///   partial tokens yield `Complete(cost)` only when `cost >= min`, else `Unknown`.
/// - Any adapter with `Some(cost)` and `tokens == None` (or without exact-model
///   cross-check) yields `Complete(cost)`.
/// - Any adapter with `cost == None` and `Some(tokens)` yields `Unknown` under
///   [`RateQuality::TierFallback`] or overflow, `Complete(p)` when
///   [`tokens_complete`] and `p == min`, and `LowerBound(min)` otherwise.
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
                match price_tokens(&t, model_rates) {
                    Some(p) => BurnEvidence::Complete(c.min(p)),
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
                // Equal prices mean that no write's retention could change the amount.
                if tokens_complete(agent, &t) && price_tokens(&t, model_rates) == Some(min) {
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
/// broader capacity: `6` (Antigravity 3P) < `11` (Antigravity Gemini) < `20`
/// (Codex) < `25` (Copilot) < `40` (Claude Code) < `u32::MAX` (unknown).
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
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::capacity::protocol::Token;

    const POOLED_NOW: u64 = 10_000;
    const OPUS: &str = "claude-opus-5-5";
    const SONNET: &str = "claude-sonnet-5";
    const WEEK_ALL: BucketScope = BucketScope::All;
    const OPUS_CAP: BucketScope = BucketScope::Model(ModelScope::Opus);
    const SONNET_CAP: BucketScope = BucketScope::Model(ModelScope::Sonnet);

    fn pooled_snapshot(pools: Vec<PoolWindows>) -> WindowsSnapshot {
        capture_at(POOLED_NOW, pools)
            .windows
            .expect("captured windows")
    }

    fn pooled_report(pools: &[PoolSpec], rows: Vec<PoolWindows>) -> PooledReport {
        let windows = pooled_snapshot(rows);
        build_pooled_report(
            pools,
            &windows,
            None,
            &pools_fingerprint_sha256(pools),
            POOLED_NOW,
        )
    }

    fn model_row<'a>(report: &'a PooledReport, model: &str) -> &'a PooledModel {
        report
            .models
            .iter()
            .find(|row| row.model == model)
            .expect("model row")
    }

    fn window_report(pool: &PoolSpec, time: u64, short_bp: u32, week_bp: u32) -> PoolWindows {
        poll_reply(
            pool,
            time,
            &[
                (BucketPeriod::FiveHour, WEEK_ALL, short_bp),
                (BucketPeriod::Week, WEEK_ALL, week_bp),
            ],
        )
    }

    fn dated_pool(name: &str, agent: &str, allowance: u64, spent: u64) -> PoolSpec {
        PoolSpec {
            agent: agent.into(),
            kind: PoolKind::Credits,
            reserve_bp: 0,
            monthly_allowance_micros: Some(allowance),
            monthly_spent_micros: Some(spent),
            ..test_pool(name, None)
        }
    }

    fn test_amounts(capacity: u64, used: u32, reserve: u32) -> CapacityAmounts {
        CapacityAmounts::window(capacity, used, reserve).expect("valid capacity inputs")
    }

    fn whole_budget(amounts: CapacityAmounts) -> PooledBudget {
        compute_pooled_budget([(amounts, WindowQuantum::WholePercent)]).expect("positive capacity")
    }

    #[test]
    fn prop_13_pooled_percentage_eight_properties_over_10000_trials() {
        let mut rng = SplitMix64::new(0x13_2026_1218);
        for _ in 0..10_000 {
            let capacity = [rng.gen_range_u64(1, 200_000), rng.gen_range_u64(1, 200_000)];
            let used = [
                u32::try_from(rng.gen_range_u64(0, 10_000)).expect("used bp"),
                u32::try_from(rng.gen_range_u64(0, 10_000)).expect("used bp"),
            ];
            let reserve = u32::try_from(rng.gen_range_u64(0, 10_000)).expect("reserve bp");
            let first = test_amounts(capacity[0], used[0], reserve).limiting(test_amounts(
                capacity[1],
                used[1],
                reserve,
            ));
            let second = test_amounts(capacity[1], used[0], reserve);
            let pool = |a, b| {
                compute_pooled_budget([
                    (a, WindowQuantum::WholePercent),
                    (b, WindowQuantum::WholePercent),
                ])
                .expect("positive pooled capacity")
            };
            let result = pool(first, second);

            assert!(result.open_bp <= result.left_bp && result.left_bp <= BP_SCALE);
            assert_eq!(result.used_bp + result.left_bp, BP_SCALE);
            assert_eq!(result.open_bp + result.held_bp, result.left_bp);
            assert_eq!(result, pool(second, first), "permutation symmetry");
            assert_eq!(
                whole_budget(test_amounts(capacity[0], used[0], reserve)).used_bp,
                used[0],
                "one meter preserves the vendor used basis points",
            );
            let drained = pool(
                first,
                test_amounts(capacity[1], (used[0] + 1).min(BP_SCALE), reserve),
            );
            assert!(drained.left_bp <= result.left_bp && drained.open_bp <= result.open_bp);
            let reserved = pool(first, test_amounts(capacity[1], used[0], reserve + 1));
            assert_eq!(reserved.left_bp, result.left_bp);
            assert!(reserved.open_bp <= result.open_bp);

            let [a, b] = capacity;
            let [p, q] = used.map(|used| u64::from(BP_SCALE - used));
            let reserve = u64::from(reserve);
            let weight = a.min(b) + b;
            let left = (a * p).min(b * q) + b * p;
            let open = (a * p.saturating_sub(reserve)).min(b * q.saturating_sub(reserve))
                + b * p.saturating_sub(reserve);
            assert_eq!(
                (u64::from(result.left_bp), u64::from(result.open_bp)),
                (left / weight, open / weight)
            );
            assert_eq!(result.sub_bp_left, (1..weight).contains(&left));
            assert_eq!(result.sub_bp_open, (1..weight).contains(&open));
        }

        // Fable Example 4. Pool the whole-capacity weights and their remaining
        // amounts before displaying a basis-point quotient.
        let result = compute_pooled_budget([
            (
                test_amounts(451_000_000, 3_500, 2_000),
                WindowQuantum::WholePercent,
            ),
            (
                test_amounts(549_000_000, 4_500, 2_000),
                WindowQuantum::WholePercent,
            ),
        ])
        .expect("Fable budget");
        assert_eq!(
            (result.left_bp, result.open_bp, result.held_bp),
            (5_951, 3_951, 2_000)
        );
        assert_eq!(
            render_budget(whole_budget(test_amounts(100, 4_600, 2_000))),
            "46% used (54% left: 34% open to upstroke, 20% held back)",
        );
        assert_eq!(
            render_budget(whole_budget(test_amounts(100, 9_950, 0))),
            ">99% used (<1% left: <1% open to upstroke, 0% held back)",
        );
        assert_eq!(
            render_budget(whole_budget(test_amounts(100, BP_SCALE, 0))),
            "100% used (0% left)"
        );

        let vendor =
            compute_pooled_budget([(test_amounts(100, 2_212, 2_000), WindowQuantum::Hundredth)])
                .expect("one hundredth-precision account");
        assert_eq!(
            render_budget(vendor),
            "22.12% used (77.88% left: 57.88% open to upstroke, 20.00% held back)"
        );

        let dated = dated_pool("monthly", "copilot", 20_000, 19_999);
        let report = pooled_report(&[dated], vec![]);
        let exact = model_row(&report, "gpt-5-mini")
            .standing
            .budget
            .expect("dated budget");
        assert_eq!(
            (exact.left_bp, exact.open_bp, exact.remaining_scaled),
            (0, 0, 10_000)
        );
        assert!(exact.sub_bp_left && exact.sub_bp_open);
        let rendered = render_pooled_summary(&report, false);
        assert!(
            rendered.contains(">99% used (<1% left: <1% open to upstroke, 0% held back)"),
            "{rendered}"
        );
        let extreme = ExactBudget {
            allowance: u64::MAX,
            spent: u64::MAX - 1,
        };
        assert!(whole_budget(extreme.amounts(0).expect("full-width allowance")).sub_bp_open);
    }

    #[test]
    fn render_budget_reconciles_whole_percent_split_and_preserves_sub_percent_markers() {
        for (used, reserve, expected) in [
            (
                5_500,
                50,
                "55% used (45% left: 45% open to upstroke, <1% held back)",
            ),
            (
                5_500,
                4_450,
                "55% used (45% left: <1% open to upstroke, 45% held back)",
            ),
            (
                5_500,
                1_050,
                "55% used (45% left: 34% open to upstroke, 11% held back)",
            ),
            (
                9_850,
                75,
                "99% used (1% left: <1% open to upstroke, <1% held back)",
            ),
            (
                9_950,
                50,
                ">99% used (<1% left: 0% open to upstroke, <1% held back)",
            ),
        ] {
            assert_eq!(
                render_budget(whole_budget(test_amounts(100, used, reserve))),
                expected
            );
        }
    }

    #[test]
    fn request_pool_unmetered_payg_and_stale_slots_excluded_from_percent_with_coverage_disclosure()
    {
        let live = test_pool("live", None);
        let live_reply = window_report(&live, POOLED_NOW, 0, 4_600);
        let mut pools = vec![live];
        let mut replies = vec![live_reply];
        for (name, kind) in [
            ("request", PoolKind::RequestPool),
            ("unmetered", PoolKind::Unmetered),
            ("payg", PoolKind::ApiKey),
        ] {
            let pool = PoolSpec {
                kind,
                ..test_pool(name, Some(name))
            };
            // A vendor-shaped reply still cannot turn these into subscriptions.
            replies.push(window_report(&pool, POOLED_NOW, 0, 0));
            pools.push(pool);
        }
        for (name, class) in [
            ("stale", CoverageClass::Stale),
            ("missing", CoverageClass::Missing),
            ("expired", CoverageClass::Expired),
            ("unreadable-week", CoverageClass::Unreadable),
            ("unreadable-model-windows", CoverageClass::Unreadable),
            ("unreadable-model-cap", CoverageClass::Unreadable),
        ] {
            let pool = test_pool(name, Some(name));
            let mut reply = window_report(&pool, POOLED_NOW, 0, 0);
            let weekly = reply.windows.last_mut().expect("weekly reading");
            match name {
                "stale" => reply.as_of = Some(POOLED_NOW - WINDOW_FRESH_MAX_AGE_SECS - 1),
                "missing" => reply.windows.retain(|row| row.period != BucketPeriod::Week),
                "expired" => weekly.resets_at = Some(POOLED_NOW),
                "unreadable-week" => {
                    weekly.state = WindowState::Unreadable;
                    weekly.used_bp = None;
                    weekly.resets_at = None;
                }
                "unreadable-model-windows" => {
                    reply.model_windows = Some(ModelWindowsStatus::Unreadable)
                }
                "unreadable-model-cap" => {
                    reply.model_windows = Some(ModelWindowsStatus::Truncated);
                    reply.windows.push(WindowObservation {
                        period: BucketPeriod::Week,
                        scope: OPUS_CAP,
                        state: WindowState::Unreadable,
                        used_bp: None,
                        resets_at: None,
                    });
                }
                _ => panic!("unexpected case {name}"),
            }
            // The individual fixture has no other account to hide a false positive.
            let excluded = pooled_report(std::slice::from_ref(&pool), vec![reply.clone()]);
            let mut expected = CoverageSummary::default();
            expected.record(class);
            assert_eq!(excluded.coverage, expected, "{name}");
            assert!(!excluded.has_live_windows, "{name}");
            assert!(excluded.coupling.is_empty(), "{name}");
            assert!(
                excluded
                    .models
                    .iter()
                    .all(|row| row.standing.budget.is_none()),
                "{name}"
            );
            pools.push(pool);
            replies.push(reply);
        }
        let report = pooled_report(&pools, replies);
        assert!(report.has_live_windows);
        assert_eq!(
            report.coverage,
            CoverageSummary {
                subscription_windows: 1,
                request_pool: 1,
                unmetered: 1,
                payg: 1,
                missing: 1,
                stale: 1,
                expired: 1,
                unreadable: 3,
                ..CoverageSummary::default()
            }
        );
        assert_eq!(
            model_row(&report, OPUS)
                .standing
                .budget
                .expect("live budget")
                .left_bp,
            5_400
        );
        let rendered = render_pooled_summary(&report, false);
        assert!(rendered.contains("excluded 1 request pool, 1 unmetered, 1 undated PAYG, 1 missing, 1 stale, 1 expired, 3 unreadable"));

        for (profile, wrong_account) in [
            (None, AccountKind::Profile),
            (Some("work"), AccountKind::Default),
        ] {
            let pool = test_pool("account-kind", profile);
            let mut reply = window_report(&pool, POOLED_NOW, 0, 0);
            reply.account = Some(wrong_account);
            let mismatch = pooled_report(&[pool], vec![reply]);
            assert!(!mismatch.has_live_windows);
            assert_eq!(mismatch.coverage.missing, 1);
        }
        let pool = test_pool("fingerprint", None);
        let mut windows = pooled_snapshot(vec![window_report(&pool, POOLED_NOW, 0, 0)]);
        windows.pools_sha256 = Some("0".repeat(64));
        let fingerprint = pools_fingerprint_sha256(std::slice::from_ref(&pool));
        assert!(find_pool_snapshot(&windows, &pool, &fingerprint).is_none());
        let mismatch = build_pooled_report(&[pool], &windows, None, &fingerprint, POOLED_NOW);
        assert!(!mismatch.has_live_windows && mismatch.coupling.is_empty());
        assert_eq!(mismatch.coverage.missing, 1);

        let uncatalogued = PoolSpec {
            kind: PoolKind::ApiKey,
            ..dated_pool("external billing", "uncatalogued", 100, 50)
        };
        let exact = pooled_report(&[uncatalogued], vec![]);
        assert!(exact.models.is_empty());
        assert!(!exact.has_live_windows && exact.coupling.is_empty());
        assert_eq!(
            exact.coverage,
            CoverageSummary {
                exact: 1,
                ..CoverageSummary::default()
            }
        );
        assert!(render_pooled_summary(&exact, false).contains("1 exact monthly"));
    }

    #[test]
    fn model_windows_truncated_allows_present_model_and_fails_closed_for_omitted_model() {
        let pool = test_pool("claude", None);
        let mut reply = poll_reply(
            &pool,
            POOLED_NOW,
            &[
                (BucketPeriod::FiveHour, WEEK_ALL, 500),
                (BucketPeriod::Week, WEEK_ALL, 1_000),
                (BucketPeriod::Week, OPUS_CAP, 2_500),
            ],
        );
        reply.model_windows = Some(ModelWindowsStatus::Truncated);
        let report = pooled_report(std::slice::from_ref(&pool), vec![reply.clone()]);
        assert!(report.has_live_windows);
        assert_eq!(
            model_row(&report, OPUS)
                .standing
                .budget
                .expect("present cap")
                .left_bp,
            7_500
        );
        let sonnet = model_row(&report, SONNET);
        assert!(sonnet.standing.budget.is_none());
        assert_eq!(sonnet.standing.coverage.missing, 1);
        assert!(report.coupling.iter().all(|item| matches!(
            item,
            CouplingDisclosure::Shared { models, .. } if !models.contains(&SONNET)
        )));

        reply.windows.retain(|window| window.scope != OPUS_CAP);
        for (status, eligible) in [
            (Some(ModelWindowsStatus::Truncated), false),
            (None, false),
            (Some(ModelWindowsStatus::Read), true),
            (Some(ModelWindowsStatus::Absent), true),
        ] {
            reply.model_windows = status;
            let report = pooled_report(std::slice::from_ref(&pool), vec![reply.clone()]);
            assert_eq!(report.has_live_windows, eligible, "{status:?}");
            assert_eq!(
                model_row(&report, OPUS).standing.budget.is_some(),
                eligible,
                "{status:?}"
            );
            assert_eq!(
                model_row(&report, SONNET).standing.budget.is_some(),
                eligible,
                "{status:?}"
            );
        }
    }

    #[test]
    fn future_dated_alias_does_not_shadow_fresh_alias_in_pooled_report() {
        let fresh = test_pool("fresh", None);
        let future = PoolSpec {
            reserve_bp: 2_000,
            ..test_pool("future", None)
        };
        let fresh_reply = window_report(&fresh, POOLED_NOW - 10, 0, 4_600);
        let mut future_reply = window_report(&future, POOLED_NOW, BP_SCALE, BP_SCALE);
        future_reply.as_of = Some(POOLED_NOW + CLOCK_AHEAD_MAX_SECS + 1);
        let report = pooled_report(&[future, fresh], vec![future_reply, fresh_reply]);
        assert_eq!(report.coverage.subscription_windows, 1);
        for model in [OPUS, SONNET] {
            let standing = model_row(&report, model).standing;
            let budget = standing.budget.expect("eligible fresh alias");
            assert_eq!(
                (budget.used_bp, budget.open_bp, budget.held_bp),
                (4_600, 3_400, 2_000)
            );
            assert_eq!(
                standing.burst,
                BurstReadiness {
                    ready_accounts: 1,
                    total_accounts: 1,
                    next: None
                }
            );
        }

        let small = dated_pool("small", "copilot", 100, 50);
        let large = PoolSpec {
            reserve_bp: 2_000,
            ..dated_pool("large", "copilot", 200, 100)
        };
        let metered = pooled_report(&[small, large], vec![]);
        assert_eq!(metered.coverage.exact, 1);
        let budget = model_row(&metered, "gpt-5-mini")
            .standing
            .budget
            .expect("deduplicated metered slot");
        assert_eq!(
            (budget.left_bp, budget.open_bp, budget.held_bp),
            (5_000, 3_000, 2_000)
        );
    }

    #[test]
    fn five_hour_alias_is_independent_of_sibling_eligibility() {
        let opus = test_pool("opus", None);
        let sibling = PoolSpec {
            reserve_bp: 2_000,
            ..test_pool("sibling", None)
        };
        let five_reset = POOLED_NOW + 300;
        let weekly_reset = POOLED_NOW + 1_200;
        let mut older = poll_reply(
            &opus,
            POOLED_NOW - 100,
            &[
                (BucketPeriod::FiveHour, WEEK_ALL, 500),
                (BucketPeriod::Week, WEEK_ALL, 4_600),
                (BucketPeriod::Week, OPUS_CAP, 1_000),
            ],
        );
        older.model_windows = Some(ModelWindowsStatus::Truncated);
        for (keep_fable, five_used, week_used, left_bp, open_bp, ready_accounts, next) in [
            (true, BP_SCALE, 4_600, 9_000, 6_800, 0, Some(five_reset)),
            (false, 0, 4_000, 9_000, 7_000, 1, None),
            (false, 0, 8_100, 3_800, 0, 0, Some(weekly_reset)),
        ] {
            let mut rows = vec![
                (BucketPeriod::FiveHour, WEEK_ALL, five_used),
                (BucketPeriod::Week, WEEK_ALL, week_used),
                (BucketPeriod::Week, SONNET_CAP, 1_000),
            ];
            if keep_fable {
                rows.push((
                    BucketPeriod::Week,
                    BucketScope::Model(ModelScope::Fable),
                    1_000,
                ));
            }
            let mut newer = poll_reply(&sibling, POOLED_NOW, &rows);
            newer.model_windows = Some(ModelWindowsStatus::Truncated);
            for window in &mut newer.windows {
                window.resets_at = Some(if window.period == BucketPeriod::FiveHour {
                    five_reset
                } else {
                    weekly_reset
                });
            }
            let pools = [opus.clone(), sibling.clone()];
            let before = pooled_report(&pools, vec![older.clone(), newer.clone()]);
            newer.windows.retain(|window| window.scope != SONNET_CAP);
            let after = pooled_report(&pools, vec![older.clone(), newer]);
            assert!(model_row(&before, SONNET).standing.budget.is_some());
            assert!(model_row(&after, SONNET).standing.budget.is_none());
            let standing = model_row(&before, OPUS).standing;
            assert_eq!(standing, model_row(&after, OPUS).standing);
            let budget = standing
                .budget
                .expect("older alias has the eligible Opus cap");
            assert_eq!(
                (budget.left_bp, budget.open_bp, budget.held_bp),
                (left_bp, open_bp, left_bp - open_bp),
                "weekly meter at {week_used} bp used",
            );
            assert_eq!(
                standing.burst,
                BurstReadiness {
                    ready_accounts,
                    total_accounts: 1,
                    next
                }
            );
            if next == Some(weekly_reset) {
                let summary = render_pooled_summary(&after, false);
                assert!(
                    summary.contains("burst 0 of 1 ready, next 03:06Z"),
                    "{summary}"
                );
            }
        }
    }

    #[test]
    fn model_cap_from_alias_with_expired_week_all_cannot_block_a_live_route() {
        let older = test_pool("older", None);
        let expired = PoolSpec {
            reserve_bp: 2_000,
            ..test_pool("expired", None)
        };
        let windows = |pool, time, opus| {
            poll_reply(
                pool,
                time,
                &[
                    (BucketPeriod::FiveHour, WEEK_ALL, 0),
                    (BucketPeriod::Week, WEEK_ALL, 2_000),
                    (BucketPeriod::Week, OPUS_CAP, opus),
                ],
            )
        };
        let eligible = windows(&older, POOLED_NOW - 30, 1_000);
        let mut newer = windows(&expired, POOLED_NOW, BP_SCALE);
        let weekly = newer
            .windows
            .iter_mut()
            .find(|window| window.period == BucketPeriod::Week && window.scope == WEEK_ALL)
            .expect("weekly account meter");
        weekly.resets_at = Some(POOLED_NOW);
        let report = pooled_report(&[older, expired], vec![eligible, newer]);
        let standing = model_row(&report, OPUS).standing;
        let budget = standing.budget.expect("older alias remains eligible");
        assert_eq!((budget.left_bp, budget.open_bp), (9_000, 7_000));
        assert_eq!(
            standing.burst,
            BurstReadiness {
                ready_accounts: 1,
                total_accounts: 1,
                next: None
            }
        );
    }

    fn brute_force_joint(scopes: &QuotaScopes, amount: impl Fn(CapacityAmounts) -> u128) -> u128 {
        let mut best = 0;
        for a in 0..=6 {
            for b in 0..=6 {
                for c in 0..=6 {
                    if scopes.iter().all(|(models, &cap)| {
                        [("A", a), ("B", b), ("C", c)]
                            .into_iter()
                            .filter(|(model, _)| models.contains(model))
                            .map(|(_, work)| work)
                            .sum::<u128>()
                            <= amount(cap)
                    }) {
                        best = best.max(a + b + c);
                    }
                }
            }
        }
        best
    }

    fn coupling_fixture(scopes: impl IntoIterator<Item = ModelSet>) -> CouplingAccount {
        let scopes = scopes
            .into_iter()
            .map(|models| (models, test_amounts(100, 2_212, 0)))
            .collect();
        CouplingAccount {
            scopes,
            hundredth_models: ModelSet::new(),
        }
    }

    #[test]
    fn prop_14_laminar_shared_coupling_matches_brute_force_and_rejects_crossing_scopes() {
        let mut rng = SplitMix64::new(0x14_2026_1218);
        let all: ModelSet = ["A", "B", "C"].into();
        let ab: ModelSet = ["A", "B"].into();
        let bc: ModelSet = ["B", "C"].into();
        for trial in 0..1_000 {
            let mut scopes = QuotaScopes::new();
            let root = trial % 2 == 0;
            for members in [&["A"][..], &["B"], &["C"], &["A", "B"], &["A", "B", "C"]] {
                let keep = match members.len() {
                    1 if !root => true,
                    3 => root,
                    _ => rng.gen_range_u64(0, 1) == 1,
                };
                if keep {
                    let weight = rng.gen_range_u64(0, 6);
                    let remaining = rng.gen_range_u64(0, weight);
                    let open = rng.gen_range_u64(0, remaining);
                    scopes.insert(
                        members.iter().copied().collect(),
                        CapacityAmounts {
                            weight: u128::from(weight),
                            remaining_scaled: u128::from(remaining),
                            open_scaled: u128::from(open),
                        },
                    );
                }
            }
            let joint = laminar_joint(&scopes, &all).expect("small laminar family");
            assert_eq!(joint.weight, brute_force_joint(&scopes, |cap| cap.weight));
            assert_eq!(
                joint.remaining_scaled,
                brute_force_joint(&scopes, |cap| cap.remaining_scaled)
            );
            assert_eq!(
                joint.open_scaled,
                brute_force_joint(&scopes, |cap| cap.open_scaled)
            );
        }

        for accounts in [
            vec![coupling_fixture([ab.clone(), bc.clone()])],
            vec![coupling_fixture([ab]), coupling_fixture([bc])],
        ] {
            let crossing = coupling_disclosures(&accounts, &[]);
            assert_eq!(
                crossing,
                vec![CouplingDisclosure::NonLaminar {
                    models: vec!["A", "B", "C"]
                }]
            );
            let report = PooledReport {
                has_live_windows: true,
                coverage: CoverageSummary::default(),
                models: vec![],
                coupling: crossing,
                note: None,
                verbose_pools: vec![],
            };
            let rendered = render_pooled_summary(&report, false);
            assert!(
                rendered.contains("shared: A, B, C draw on overlapping quotas"),
                "{rendered}"
            );
            assert!(!rendered.contains('%'), "{rendered}");
        }

        let account_a = test_pool("haiku and fable", None);
        let account_b = test_pool("fable and sonnet", Some("profile"));
        let fable = BucketScope::Model(ModelScope::Fable);
        let haiku = BucketScope::Model(ModelScope::Haiku);
        let replies = [(&account_a, haiku), (&account_b, SONNET_CAP)]
            .into_iter()
            .map(|(pool, other)| {
                let mut reply = poll_reply(
                    pool,
                    POOLED_NOW,
                    &[
                        (BucketPeriod::Week, WEEK_ALL, 500),
                        (BucketPeriod::Week, fable, 500),
                        (BucketPeriod::Week, other, 500),
                    ],
                );
                reply.model_windows = Some(ModelWindowsStatus::Truncated);
                reply
            })
            .collect();
        let report = pooled_report(&[account_a, account_b], replies);
        assert_eq!(
            report.coupling,
            vec![CouplingDisclosure::NonLaminar {
                models: vec![
                    "claude-fable-5-2",
                    "claude-haiku-4-5",
                    "claude-sonnet-4-5",
                    SONNET
                ]
            }],
        );
        let rendered = render_pooled_summary(&report, false);
        let shared = rendered
            .lines()
            .find(|line| line.starts_with("shared: "))
            .expect("cross-slot disclosure");
        assert!(!shared.contains('%'), "{rendered}");

        let google = PoolSpec {
            agent: "antigravity".into(),
            ..test_pool("google", None)
        };
        let reply = poll_reply(
            &google,
            POOLED_NOW,
            &[
                (BucketPeriod::FiveHour, BucketScope::Gemini, 0),
                (BucketPeriod::Week, BucketScope::Gemini, 2_212),
            ],
        );
        let report = pooled_report(&[google], vec![reply]);
        let gemini = model_row(&report, "gemini-4-neon")
            .standing
            .budget
            .expect("Gemini quota");
        assert_eq!(gemini.left_bp, 7_788);
        let [CouplingDisclosure::Shared { joint, .. }] = report.coupling.as_slice() else {
            panic!("expected a single shared Gemini quota");
        };
        assert_eq!(joint.left_bp, gemini.left_bp);
        assert_eq!(joint.quantum, WindowQuantum::Hundredth);
        for verbose in [false, true] {
            let rendered = render_pooled_summary(&report, verbose);
            assert!(
                rendered.contains("gemini-4-neon: 22.12% used (77.88% left"),
                "{rendered}"
            );
            assert!(
                rendered.contains("77.88% left in all, not 77.88% each"),
                "{rendered}"
            );
        }
    }

    #[test]
    fn burst_readiness_and_xhigh_max_strata_appear_only_when_routes_differ() {
        let held = PoolSpec {
            reserve_bp: BP_SCALE,
            ..test_pool("reserved", None)
        };
        let held_reply = window_report(&held, POOLED_NOW, 0, 0);
        assert!(
            held_reply
                .windows
                .iter()
                .all(|row| row.resets_at.is_some_and(|reset| reset > POOLED_NOW))
        );
        let report = pooled_report(&[held], vec![held_reply]);
        let standing = model_row(&report, OPUS).standing;
        assert_eq!(
            standing.burst,
            BurstReadiness {
                ready_accounts: 0,
                total_accounts: 1,
                next: None
            }
        );
        assert_eq!(
            standing.budget.expect("fully reserved live quota").open_bp,
            0
        );
        let rendered = render_pooled_summary(&report, false);
        assert!(rendered.contains("burst 0 of 1 ready"), "{rendered}");
        assert!(!rendered.contains("next "), "{rendered}");

        let claude = test_pool("claude", None);
        let google = PoolSpec {
            agent: "antigravity".into(),
            ..test_pool("google", None)
        };
        let codex = PoolSpec {
            agent: "codex".into(),
            ..test_pool("codex", None)
        };
        let third_party = BucketScope::Model(ModelScope::ThirdParty);
        let replies = vec![
            window_report(&claude, POOLED_NOW, 0, 2_000),
            window_report(&codex, POOLED_NOW, 0, 3_000),
            poll_reply(
                &google,
                POOLED_NOW,
                &[
                    (BucketPeriod::FiveHour, BucketScope::Gemini, 0),
                    (BucketPeriod::Week, BucketScope::Gemini, 4_000),
                    (BucketPeriod::FiveHour, third_party, 0),
                    (BucketPeriod::Week, third_party, 5_000),
                ],
            ),
        ];
        let report = pooled_report(&[claude, codex, google], replies);
        let opus = model_row(&report, OPUS);
        assert_eq!(opus.standing.burst.total_accounts, 2);
        let [(Effort::XHigh, xhigh), (Effort::Max, max)] = opus.strata.as_slice() else {
            panic!("Opus has two restricted strata");
        };
        for restricted in [xhigh, max] {
            assert_eq!(restricted.burst.total_accounts, 1);
            assert_eq!(
                restricted
                    .budget
                    .expect("catalogued Claude Code route")
                    .left_bp,
                8_000
            );
        }
        let neon = model_row(&report, "gemini-4-neon");
        assert_eq!(neon.standing.burst.total_accounts, 1);
        let [(Effort::Max, max)] = neon.strata.as_slice() else {
            panic!("Neon supports XHigh but not Max");
        };
        assert!(max.budget.is_none());
        let sol = model_row(&report, "gpt-6.2-sol");
        assert!(sol.strata.is_empty());
        assert!(sol.standing.budget.is_some());
        let rendered = render_pooled_summary(&report, false);
        assert!(rendered.contains("  xhigh: 20% used"), "{rendered}");
        assert!(
            rendered.contains("  max: no compatible capacity reading"),
            "{rendered}"
        );
        for effort in [Effort::XHigh, Effort::Max] {
            assert!(route_supports_stratum("claude-code", OPUS, effort));
            assert!(route_supports_stratum("codex", "gpt-6.2-sol", effort));
            assert!(route_supports_stratum("copilot", "gpt-5-mini", effort));
            assert!(!route_supports_stratum("antigravity", OPUS, effort));
        }
        assert!(route_supports_stratum(
            "antigravity",
            "gemini-4-neon",
            Effort::XHigh
        ));
        assert!(!route_supports_stratum(
            "antigravity",
            "gemini-4-neon",
            Effort::Max
        ));

        // A base row can have compatible capacity before its route is known
        // to the catalog. Only catalogued routes qualify for these strata.
        let new_codex = PoolSpec {
            agent: "codex".into(),
            ..test_pool("unlisted model", None)
        };
        let external = dated_pool("unlisted agent", "external", 100, 25);
        for (pool, model) in [(new_codex, "new-codex-model"), (external, "gpt-6.2-sol")] {
            let windows = pooled_snapshot(vec![window_report(&pool, POOLED_NOW, 0, 2_000)]);
            let fingerprint = pools_fingerprint_sha256(std::slice::from_ref(&pool));
            let snapshot = find_pool_snapshot(&windows, &pool, &fingerprint);
            let aliases = AccountAliases {
                reserve_bp: pool.reserve_bp,
                aliases: vec![PoolAlias::classify(&pool, snapshot, POOLED_NOW)],
            };
            let slot = pool.account_slot();
            let projected = project_slot(&slot, &aliases, [model], None, POOLED_NOW);
            let row = pooled_model(model, &[projected]);
            assert!(row.standing.budget.is_some());
            assert_eq!(
                row.strata
                    .iter()
                    .map(|(effort, _)| *effort)
                    .collect::<Vec<_>>(),
                [Effort::XHigh, Effort::Max]
            );
            assert!(
                row.strata
                    .iter()
                    .all(|(_, standing)| standing.budget.is_none())
            );
        }
    }

    #[test]
    fn pooled_loader_checks_identity_generations_and_bounded_snapshot_fallbacks() {
        use crate::workspace_manager::fixture::write_file;

        let directory =
            crate::rundir::scratch_tree::acquire(&std::env::temp_dir(), "pooled-loader")
                .expect("unique report directory");
        let path = directory.path();
        let windows_path = path.join(WINDOWS_SNAPSHOT_FILE);
        let calibration_path = path.join(CALIBRATION_FILE);
        let default = PoolSpec {
            agent: "codex".into(),
            reserve_bp: 0,
            ..test_pool("codex", None)
        };
        let profile = PoolSpec {
            agent: "codex".into(),
            reserve_bp: 0,
            ..test_pool("codex alt", Some("alt"))
        };
        let mut windows = pooled_snapshot(vec![
            window_report(&default, POOLED_NOW, 0, 1_000),
            window_report(&profile, POOLED_NOW, 0, 9_000),
        ]);
        let mut bucket = test_calibration_bucket("codex", POOLED_NOW - 1);
        bucket.key.period = BucketPeriod::Week;
        bucket
            .sampler
            .readings
            .push_back(test_history_reading(POOLED_NOW - 1, BP_SCALE));
        bucket.sampler.samples.push_back(make_sample(
            POOLED_NOW - 201,
            POOLED_NOW - 1,
            1_000,
            90_000_000,
            90_000_000,
            90_000_000,
            false,
        ));
        bucket.published_weight_micros = Some(MIN_CAPACITY_MICROS);
        let pools = [default, profile];
        let mut history = CalibrationDocument::new(&pools);
        history.buckets.push(bucket);
        history.snapshot_gen = Some(8);
        windows.snapshot_gen = Some(9);
        windows.pools_sha256 = Some(history.pools_fingerprint_sha256.clone());
        let windows_bytes = encode_persisted_windows_json(&windows).expect("current windows");
        let load = |warnings: &mut Vec<String>| {
            load_pooled_report(Some(path), &pools, POOLED_NOW, warnings)
        };
        let left_bp = |report: &PooledReport| {
            model_row(report, "gpt-6.2-sol")
                .standing
                .budget
                .expect("Codex capacity")
                .left_bp
        };
        let mut warnings = Vec::new();
        assert!(load_pooled_report(None, &pools, POOLED_NOW, &mut warnings).is_none());
        assert!(load(&mut warnings).is_none());
        write_file(&windows_path, &windows_bytes);
        assert!(
            load(&mut warnings).is_none(),
            "absent calibration allows legacy fallback"
        );
        assert!(warnings.is_empty());

        write_file(
            &calibration_path,
            &encode_calibration_json(&history).expect("valid calibrated weight"),
        );
        let report =
            load(&mut warnings).expect("mismatched generations still use matching samples");
        assert!(warnings.is_empty());
        assert!(
            left_bp(&report) > 5_000,
            "current windows must use the calibrated whole capacity"
        );
        assert!(!render_pooled_summary(&report, false).contains("generations differ"));
        assert!(render_pooled_summary(&report, true).contains("generations differ"));

        history.pools_fingerprint_sha256 = "0".repeat(64);
        write_file(
            &calibration_path,
            &encode_calibration_json(&history).expect("other configuration"),
        );
        let priors = load(&mut warnings).expect("foreign history falls back to priors");
        assert!(warnings.is_empty());
        assert_eq!(left_bp(&priors), 5_000);
        assert!(render_pooled_summary(&priors, true).contains("pool fingerprint differ"));

        let oversized = vec![b' '; MAX_SNAPSHOT_BYTES + 1];
        let mut invalid_history = history;
        invalid_history.calc_version += 1;
        let unsupported_history =
            compact_json(&invalid_history).expect("unsupported history fixture");
        for (bytes, reason) in [
            (b"secret calibration payload".as_slice(), "invalid snapshot"),
            (oversized.as_slice(), "exceeds the byte limit"),
            (
                unsupported_history.as_slice(),
                "unsupported snapshot version",
            ),
        ] {
            write_file(&calibration_path, bytes);
            let mut warnings = Vec::new();
            let report = load(&mut warnings).expect("eligible windows with priors");
            assert_eq!(left_bp(&report), 5_000);
            let [warning] = warnings.as_slice() else {
                panic!("one sanitized calibration warning");
            };
            assert!(warning.contains(CALIBRATION_FILE) && warning.contains(reason));
            assert!(!warning.contains("secret"));
        }
        write_file(
            &calibration_path,
            &encode_calibration_json(&CalibrationDocument::new(&pools)).expect("priors document"),
        );

        let mut at_limit = windows_bytes;
        at_limit.resize(MAX_SNAPSHOT_BYTES, b' ');
        write_file(&windows_path, &at_limit);
        assert_eq!(
            left_bp(&load(&mut warnings).expect("exact byte limit")),
            5_000
        );
        assert!(warnings.is_empty());
        windows.pools_sha256 = Some("0".repeat(64));
        let foreign_windows = encode_persisted_windows_json(&windows).expect("foreign snapshot");
        windows.schema += 1;
        let unsupported_windows = compact_json(&windows).expect("unsupported windows fixture");
        for (bytes, reason) in [
            (b"secret windows payload".as_slice(), "invalid snapshot"),
            (oversized.as_slice(), "exceeds the byte limit"),
            (
                unsupported_windows.as_slice(),
                "unsupported snapshot version",
            ),
            (foreign_windows.as_slice(), "pool fingerprint differs"),
        ] {
            write_file(&windows_path, bytes);
            let mut warnings = Vec::new();
            assert!(load(&mut warnings).is_none(), "{reason}");
            let [warning] = warnings.as_slice() else {
                panic!("one sanitized windows warning");
            };
            assert!(warning.contains(WINDOWS_SNAPSHOT_FILE) && warning.contains(reason));
            assert!(!warning.contains("secret"));
        }
    }

    const CLI_WINDOWS: &str = r#"{"schema":1,"asked_at":"2026-12-17T00:00:00Z","pools":[{
        "pool":"claude","agent":"claude-code","account":"default","state":"read","reason":null,
        "received_at":"2026-12-17T00:00:01Z","as_of":null,"age_seconds":null,"model_windows":"read",
        "windows":[{"window":"five_hour","model":null,"state":"read","used_percent":12.004999999999999999,
        "resets_at":null},{"window":"week","model":"unknown","state":"read","used_percent":1.25,"resets_at":null}]}]}"#;

    #[test]
    fn prop_22_strict_codecs_reject_arrays_duplicates_bad_versions_and_enforce_lru_1mib_bound() {
        strict_window_codec_cases();
        strict_calibration_codec_cases();
        calibration_lru_size_boundaries();
        poll_filters_aliases_and_keeps_only_accepted_readings();
        poll_t3_pairs_are_unsaturated_and_nonoverlapping();
        poll_standings_keep_readings_of_evicted_buckets();
    }

    fn strict_window_codec_cases() {
        let snapshot = decode_cli_windows_json(CLI_WINDOWS.as_bytes()).expect("valid CLI reply");
        assert_eq!(
            snapshot.pools[0].windows.len(),
            1,
            "validated unknown model is skipped"
        );
        assert_eq!(snapshot.pools[0].windows[0].used_bp, Some(1_200));
        let escaped_key = CLI_WINDOWS.replace("\"used_percent\"", r#""used_percen\u0074""#);
        assert_eq!(
            decode_cli_windows_json(escaped_key.as_bytes()),
            Ok(snapshot.clone())
        );
        let persisted = encode_persisted_windows_json(&snapshot).expect("valid snapshot");
        assert_eq!(
            decode_persisted_windows_json(&persisted),
            Ok(snapshot.clone())
        );
        for (text, bp) in [
            ("0", Some(0)),
            ("0.0049999", Some(0)),
            ("0.005", Some(1)),
            ("1.505", Some(151)),
            ("99.995", Some(BP_SCALE)),
            ("100.000", Some(BP_SCALE)),
            ("100.0001", None),
            ("101", None),
            ("-0", None),
            (".1", None),
            ("1.", None),
            ("1e0", None),
            ("1E0", None),
            ("+1", None),
            (" 1", None),
            ("1.2.3", None),
        ] {
            assert_eq!(parse_percent_to_bp(text), bp, "{text}");
        }
        let array = r#"[1,"2026-12-17T00:00:00Z",[]]"#;
        for text in [
            array.to_owned(),
            CLI_WINDOWS.replace("\"schema\":1", "\"schema\":2"),
            CLI_WINDOWS.replace("\"schema\":1", "\"schema\":1,\"schema\":1"),
            CLI_WINDOWS.replace("\"schema\":1", "\"schema\":1,\"extra\":null"),
            CLI_WINDOWS.replace("\"age_seconds\":null,", ""),
            CLI_WINDOWS.replace("\"pool\":\"claude\"", "\"pool\":\"\""),
            CLI_WINDOWS.replace("\"agent\":\"claude-code\"", "\"agent\":\"\""),
            CLI_WINDOWS.replace("\"model\":\"unknown\",\"state\":\"read\"", "\"model\":\"unknown\",\"state\":\"bad\""),
            CLI_WINDOWS.replace("\"model\":\"unknown\",\"state\":\"read\"", "\"model\":\"unknown\",\"state\":\"absent\""),
            CLI_WINDOWS.replace("1.25", "null"),
            CLI_WINDOWS.replace("1.25", "-0"),
            CLI_WINDOWS.replace("1.25", "1e0"),
            CLI_WINDOWS.replace("1.25", "01"),
            CLI_WINDOWS.replace("1.25", "101"),
            CLI_WINDOWS.replace("1.25", "\"1.25\""),
            CLI_WINDOWS.replace("1.25,\"resets_at\":null", "1.25,\"resets_at\":\"bad-date\""),
            CLI_WINDOWS.replace("1.25", r#"1.25,"used_percen\u0074":1"#),
            CLI_WINDOWS.replace(
                r#"{"window":"week","model":"unknown","state":"read","used_percent":1.25,"resets_at":null}"#,
                r#"["week","unknown","read",1,null]"#,
            ),
            CLI_WINDOWS.replace("\"window\":\"week\",\"model\":\"unknown\"", "\"window\":\"five_hour\",\"model\":null"),
        ] {
            assert!(decode_cli_windows_json(text.as_bytes()).is_err(), "{text}");
        }
        let mut duplicate = snapshot.clone();
        let windows = &mut duplicate.pools[0].windows;
        windows.push(windows[0].clone());
        assert_eq!(
            encode_persisted_windows_json(&duplicate),
            Err(SnapshotDefect::Malformed)
        );
        assert_eq!(
            decode_persisted_windows_json(&compact_json(&duplicate).expect("serialize fixture")),
            Err(SnapshotDefect::Malformed)
        );
        let text = std::str::from_utf8(&persisted).expect("serialized UTF-8");
        for text in [
            "[1,0,[]]".to_owned(),
            text.replace("\"schema\":1", "\"schema\":8"),
            text.replace("\"schema\":1", "\"schema\":1,\"schema\":1"),
            text.replace("\"resets_at\":null", "\"resets_at\":null,\"extra\":0"),
            text.replace(",\"resets_at\":null", ""),
            text.replace("\"used_bp\":1200", "\"used_bp\":1200,\"used_bp\":1200"),
            text.replace(r#"{"period":"five_hour","scope":"all","state":"read","used_bp":1200,"resets_at":null}"#,
                r#"["five_hour","all","read",1200,null]"#),
        ] {
            assert!(decode_persisted_windows_json(text.as_bytes()).is_err(), "{text}");
        }
        let mut exact = persisted;
        exact.resize(MAX_SNAPSHOT_BYTES, b' ');
        assert_eq!(decode_persisted_windows_json(&exact), Ok(snapshot));
        assert_eq!(
            decode_cli_windows_json(CLI_WINDOWS.as_bytes()),
            decode_cli_windows_json(&{
                let mut bytes = CLI_WINDOWS.as_bytes().to_vec();
                bytes.resize(MAX_SNAPSHOT_BYTES, b' ');
                bytes
            })
        );
        exact.push(b' ');
        assert_eq!(
            decode_persisted_windows_json(&exact),
            Err(SnapshotDefect::TooLarge)
        );
        assert_eq!(
            decode_cli_windows_json(&exact),
            Err(SnapshotDefect::TooLarge)
        );
    }

    fn test_calibration_bucket(agent: &str, touched: u64) -> CalibrationBucket {
        CalibrationBucket {
            key: BucketKey {
                slot: AccountSlot::default_for_agent(agent),
                period: BucketPeriod::FiveHour,
                scope: BucketScope::All,
            },
            last_touched_at: touched,
            sampler: BucketSampler::new(),
            shadow: ShadowTelemetry::new(),
            published_weight_micros: None,
        }
    }

    fn test_history_reading(obs_time: u64, used_bp: u32) -> BucketReading {
        BucketReading {
            obs_time,
            received_at: obs_time,
            as_of_present: false,
            used_bp,
            resets_at: Some(50_000),
            epoch: 0,
        }
    }

    fn test_ratio(from: u64, to: u64) -> RatioPair {
        RatioPair {
            from,
            to,
            moved_5h_bp: 2_000,
            moved_week_bp: 100,
            ratio_millis: 20_000,
        }
    }

    fn assert_bad_calibration(document: &CalibrationDocument, defect: SnapshotDefect) {
        assert_eq!(encode_calibration_json(document), Err(defect));
        let forced = compact_json(document).expect("serialize unchecked history for decoder");
        assert_eq!(decode_calibration_json(&forced), Err(defect));
    }

    fn strict_calibration_codec_cases() {
        let mut valid = CalibrationDocument::default();
        let mut bucket = test_calibration_bucket("claude-code", 400);
        let anchor = test_history_reading(300, 4_000);
        bucket.sampler.anchor = Some(anchor);
        bucket.sampler.readings = [anchor, test_history_reading(400, 4_100)].into();
        valid.buckets.push(bucket);
        valid.ratio_pairs.push(AccountRatioPairs {
            slot: AccountSlot::default_for_agent("claude-code"),
            pairs: [test_ratio(100, 200), test_ratio(200, 250)].into(),
        });
        let bytes = encode_calibration_json(&valid).expect("valid calibration history");
        assert_eq!(decode_calibration_json(&bytes), Ok(valid.clone()));
        let text = std::str::from_utf8(&bytes).expect("serialized UTF-8");
        for bad in [
            format!(r#"[1,1,"{}",[],[],0]"#, valid.pools_fingerprint_sha256),
            text.replace("\"omitted_buckets\":0", "\"omitted_buckets\":0,\"omitted_buckets\":0"),
            text.replace(",\"published_weight_micros\":null", ""),
            text.replace("\"account_key_sha256\":null", "\"account_key_sha256\":null,\"extra\":0"),
            text.replace("\"slot\":{\"agent\":\"claude-code\",\"account_key_sha256\":null}", "\"slot\":[\"claude-code\",null]"),
            text.replace(r#"{"from":100,"to":200,"moved_5h_bp":2000,"moved_week_bp":100,"ratio_millis":20000}"#,
                "[100,200,2000,100,20000]"),
            text.replace("\"anchor\":{", "\"anchor\":{\"used_bp\":4000,"),
            text.replace("\"used_bp\":4100,\"resets_at\":50000", "\"used_bp\":4100"),
        ] {
            assert!(decode_calibration_json(bad.as_bytes()).is_err(), "{bad}");
        }

        let mut bad = valid.clone();
        bad.schema = 2;
        assert_bad_calibration(&bad, SnapshotDefect::UnsupportedSchema { found: 2 });
        bad.schema = SNAPSHOT_SCHEMA;
        bad.calc_version = 2;
        assert_bad_calibration(&bad, SnapshotDefect::UnsupportedCalculation { found: 2 });

        let mut bad = valid.clone();
        bad.buckets[0].sampler.readings[1].used_bp = 1_000;
        assert_bad_calibration(&bad, SnapshotDefect::Malformed);
        // Check the reading-ring invariant independently of anchor validation.
        bad.buckets[0].sampler.anchor = None;
        assert_bad_calibration(&bad, SnapshotDefect::Malformed);

        let mut bad = valid.clone();
        bad.ratio_pairs[0].pairs[1].from = 150;
        assert_bad_calibration(&bad, SnapshotDefect::Malformed);
        bad.ratio_pairs[0].pairs[1].from = 200;
        bad.ratio_pairs[0].pairs[1].ratio_millis = 19_999;
        assert_bad_calibration(&bad, SnapshotDefect::Malformed);
        let mut bad = valid.clone();
        bad.ratio_pairs.push(valid.ratio_pairs[0].clone());
        assert_bad_calibration(&bad, SnapshotDefect::Malformed);
        let mut bad = valid.clone();
        bad.buckets.push(valid.buckets[0].clone());
        assert_bad_calibration(&bad, SnapshotDefect::Malformed);
        bad.buckets.pop();
        bad.buckets[0].key.period = BucketPeriod::Month;
        bad.buckets[0].key.scope = BucketScope::Budget;
        assert_bad_calibration(&bad, SnapshotDefect::Malformed);

        let mut bad = valid.clone();
        for i in 1..MAX_CALIBRATION_ACCOUNTS {
            bad.ratio_pairs.push(AccountRatioPairs {
                slot: AccountSlot::default_for_agent(&format!("extra-{i}")),
                pairs: [test_ratio(100, 200)].into(),
            });
        }
        let encoded = encode_calibration_json(&bad).expect("64 accounts fit");
        assert_eq!(
            decode_calibration_json(&encoded)
                .expect("read 64 accounts")
                .ratio_pairs
                .len(),
            MAX_CALIBRATION_ACCOUNTS
        );
        bad.buckets.push(test_calibration_bucket("codex", 400));
        assert_bad_calibration(&bad, SnapshotDefect::TooManyAccounts);

        let mut a = test_pool("a", None);
        let b = test_pool("b", Some("/profile"));
        let first = pools_fingerprint_sha256(&[a.clone(), b.clone()]);
        assert!(is_sha256(&first));
        assert_eq!(pools_fingerprint_sha256(&[b.clone(), a.clone()]), first);
        a.monthly_spent_micros = Some(0);
        assert_ne!(pools_fingerprint_sha256(&[a, b]), first);
        let mut left = test_pool("a", None);
        left.agent = "bc".to_owned();
        let mut right = test_pool("ab", None);
        right.agent = "c".to_owned();
        assert_ne!(
            pools_fingerprint_sha256(&[left]),
            pools_fingerprint_sha256(&[right])
        );
    }

    fn calibration_lru_size_boundaries() {
        let mut crowded = CalibrationDocument::default();
        for i in 0..52_u64 {
            for (period, scope) in five_test_window_keys() {
                let mut bucket = test_calibration_bucket(
                    if i % 2 == 0 { "claude-code" } else { "codex" },
                    i % 3,
                );
                bucket.key.slot.account_key_sha256 = Some(format!("{i:064x}"));
                bucket.key.period = period;
                bucket.key.scope = scope;
                crowded.buckets.push(bucket);
            }
        }
        assert_eq!(
            decode_calibration_json(&compact_json(&crowded).expect("unchecked JSON")),
            Err(SnapshotDefect::TooManyBuckets)
        );
        let encoded = encode_calibration_json(&crowded).expect("writer evicts to 256 buckets");
        crowded.buckets.reverse();
        assert_eq!(encode_calibration_json(&crowded), Ok(encoded.clone()));
        let retained = decode_calibration_json(&encoded).expect("bounded history");
        assert_eq!(retained.buckets.len(), MAX_CALIBRATION_BUCKETS);
        assert_eq!(retained.omitted_buckets, 4);
        assert!(retained.buckets.windows(2).all(|pair| {
            pair[0].last_touched_at > pair[1].last_touched_at
                || (pair[0].last_touched_at == pair[1].last_touched_at && pair[0].key < pair[1].key)
        }));
        assert_eq!(retained.buckets[0].last_touched_at, 2);
        assert!(
            crowded
                .buckets
                .iter()
                .filter(|bucket| !retained.buckets.contains(bucket))
                .all(|bucket| {
                    let coldest = retained
                        .buckets
                        .last()
                        .expect("at least one retained bucket");
                    bucket.last_touched_at < coldest.last_touched_at
                        || (bucket.last_touched_at == coldest.last_touched_at
                            && bucket.key > coldest.key)
                })
        );

        let mut exact = CalibrationDocument {
            omitted_buckets: 1,
            ..CalibrationDocument::default()
        };
        exact.buckets.push(test_calibration_bucket("hot", 20));
        pad_calibration_to_exact_byte_limit(&mut exact);
        let mut over = exact.clone();
        over.omitted_buckets = 0;
        let cold = test_calibration_bucket("cold", 10);
        let cold_len = compact_json(&cold).expect("serialize cold bucket").len();
        over.buckets.insert(0, cold);
        assert_eq!(
            compact_json(&over).expect("oversize JSON").len(),
            MAX_SNAPSHOT_BYTES + cold_len + 1
        );
        let bounded =
            encode_calibration_json(&over).expect("evict exactly one bucket including its comma");
        assert_eq!(bounded.len(), MAX_SNAPSHOT_BYTES);
        assert_eq!(decode_calibration_json(&bounded), Ok(exact));

        for anchor_in_ring in [true, false] {
            let mut exact = CalibrationDocument::default();
            let mut bucket = test_calibration_bucket("hot", 400);
            let anchor = BucketReading {
                epoch: 7,
                ..test_history_reading(300, 4_000)
            };
            bucket.sampler.anchor = Some(anchor);
            if anchor_in_ring {
                bucket.sampler.readings.push_back(anchor);
            }
            exact.buckets.push(bucket);
            pad_calibration_to_exact_byte_limit(&mut exact);
            let mut over = exact.clone();
            over.buckets[0].sampler.readings.push_back(BucketReading {
                epoch: anchor.epoch,
                ..test_history_reading(400, 4_100)
            });
            let unbounded = compact_json(&over).expect("oversize reading history");
            assert_eq!(
                decode_calibration_json(&unbounded),
                Err(SnapshotDefect::TooLarge)
            );
            let bounded =
                encode_calibration_json(&over).expect("trim the newest non-anchor reading");
            assert_eq!(bounded.len(), MAX_SNAPSHOT_BYTES);
            let mut restored = decode_calibration_json(&bounded).expect("trimmed sampler is valid");
            assert_eq!(restored, exact);

            let bucket = &mut restored.buckets[0];
            bucket.sampler.ingest_reading(
                &bucket.key,
                ReadingInput {
                    obs_time: 500,
                    received_at: 500,
                    as_of_present: false,
                    used_bp: 4_200,
                    resets_at: anchor.resets_at,
                },
                &LedgerView::default(),
                500,
            );
            assert_eq!(
                bucket.sampler.readings.back().map(|r| r.epoch),
                Some(anchor.epoch)
            );
        }
    }

    fn pad_calibration_to_exact_byte_limit(document: &mut CalibrationDocument) {
        let len = compact_json(document)
            .expect("measure compact fixture")
            .len();
        let agent = &mut document.buckets[0].key.slot.agent;
        // Include escaped and multibyte data in the exact byte measurement.
        agent.push_str("é\n");
        agent.push_str(&"x".repeat(MAX_SNAPSHOT_BYTES - len - "é\\n".len()));
        assert_eq!(
            compact_json(document).expect("exact-size fixture").len(),
            MAX_SNAPSHOT_BYTES
        );
    }

    fn test_pool(name: &str, profile: Option<&str>) -> PoolSpec {
        PoolSpec {
            name: name.to_owned(),
            agent: "claude-code".to_owned(),
            kind: PoolKind::SubscriptionWindow,
            profile: profile.map(str::to_owned),
            reserve_bp: 1_000,
            monthly_allowance_micros: None,
            monthly_spent_micros: None,
            usable: true,
            held: false,
        }
    }

    fn capture_at(now: u64, pools: Vec<PoolWindows>) -> PollCapture {
        PollCapture {
            windows: Some(WindowsSnapshot {
                schema: SNAPSHOT_SCHEMA,
                asked_at: now,
                pools_sha256: None,
                snapshot_gen: None,
                pools,
            }),
        }
    }

    fn poll_reply(
        pool: &PoolSpec,
        obs: u64,
        windows: &[(BucketPeriod, BucketScope, u32)],
    ) -> PoolWindows {
        PoolWindows {
            pool: pool.name.clone(),
            agent: pool.agent.clone(),
            account: Some(pool.account_kind()),
            state: PoolWindowsState::Read,
            reason: None,
            received_at: Some(obs),
            as_of: Some(obs),
            model_windows: Some(ModelWindowsStatus::Read),
            windows: windows
                .iter()
                .map(|&(period, scope, used_bp)| WindowObservation {
                    period,
                    scope,
                    state: WindowState::Read,
                    used_bp: Some(used_bp),
                    resets_at: Some(50_000),
                })
                .collect(),
        }
    }

    #[test]
    fn metered_standings_use_exact_sub_dollar_allowances_for_every_adapter() {
        let allowance = 300_000;
        let now = 2_000;
        for (agent, model, breadth) in [
            ("claude-code", "claude-opus-5-5", 40),
            ("codex", "gpt-6-astra", 20),
            ("copilot", "claude-opus-5", 25),
            ("antigravity", "gemini-4-neon", 11),
        ] {
            for kind in [PoolKind::Credits, PoolKind::ApiKey] {
                let pools = [PoolSpec {
                    agent: agent.to_owned(),
                    kind,
                    monthly_allowance_micros: Some(allowance),
                    monthly_spent_micros: Some(100_000),
                    ..test_pool("budget", None)
                }];
                let outcome = Calibrator::new().ingest_poll(
                    &PollCapture::default(),
                    &LedgerView::default(),
                    &pools,
                    now,
                );
                let [standing] = outcome.standings.as_slice() else {
                    panic!("expected one standing for {agent} {kind}");
                };
                let [budget] = standing.buckets.as_slice() else {
                    panic!("expected one bucket for {agent} {kind}");
                };
                assert_eq!(
                    (budget.period, budget.scope),
                    (BucketPeriod::Month, BucketScope::Budget)
                );
                assert_eq!(budget.estimate.status, CalibrationStatus::Exact);
                assert_eq!(budget.estimate.size_micros, Some(allowance));
                assert_eq!(budget.estimate.lower_micros, Some(allowance));
                assert_eq!(budget.estimate.upper_micros, Some(allowance));
                assert_eq!(budget.estimate.recent_yield_micros, Some(allowance));
                assert_eq!(budget.estimate.route_capacity_micros, allowance);
                assert_eq!(budget.published_weight_micros, allowance);
                assert_eq!(
                    budget.reading,
                    Some(StandingReadingSpec {
                        obs_time: now,
                        received_at: now,
                        as_of_present: false,
                        used_bp: 3_334,
                        resets_at: None,
                    }),
                );
            }
            assert_eq!(capability_breadth(agent, &Name::of(model)), breadth);
        }
        assert_eq!(
            BucketEstimate::exact(u64::MAX).route_capacity_micros,
            MAX_CAPACITY_MICROS
        );
        assert_eq!(
            compute_frontier(
                &[],
                WindowQuantum::WholePercent,
                allowance,
                BucketPeriod::FiveHour,
                now
            )
            .route_capacity_micros,
            MIN_CAPACITY_MICROS
        );
    }

    #[test]
    fn monthly_standings_require_both_a_metered_kind_and_an_allowance() {
        let pool = |name, kind, monthly_allowance_micros| PoolSpec {
            agent: "codex".to_owned(),
            kind,
            monthly_allowance_micros,
            monthly_spent_micros: Some(100_000),
            ..test_pool(name, None)
        };
        let pools = [
            pool("subscription", PoolKind::SubscriptionWindow, Some(300_000)),
            pool("requests", PoolKind::RequestPool, Some(300_000)),
            pool("unmetered", PoolKind::Unmetered, Some(300_000)),
            pool("credits-payg", PoolKind::Credits, None),
            pool("api-payg", PoolKind::ApiKey, None),
        ];
        let outcome = Calibrator::new().ingest_poll(
            &PollCapture::default(),
            &LedgerView::default(),
            &pools,
            2_000,
        );
        let (subscription, others) = outcome
            .standings
            .split_first()
            .expect("subscription standing");
        assert_eq!(
            subscription
                .buckets
                .iter()
                .map(|b| (b.period, b.scope))
                .collect::<Vec<_>>(),
            [
                (BucketPeriod::FiveHour, BucketScope::All),
                (BucketPeriod::Week, BucketScope::All)
            ]
        );
        for standing in others {
            assert!(
                standing.buckets.is_empty(),
                "{} has no budget",
                standing.pool.name
            );
        }
    }

    fn bound_open_grant(pool: &PoolSpec, model: &str, seq: u64, grant_at: u64) -> OpenGrantView {
        OpenGrantView {
            seq,
            agent: pool.agent.to_owned(),
            pool_sha256: Some(Name::of(&pool.name).sha256()),
            model: Name::of(model),
            grant_at,
            expected_micros: None,
        }
    }

    fn complete_grant(open: OpenGrantView, closed_at: u64, burn: u64) -> ClosedGrantView {
        ClosedGrantView {
            seq: open.seq,
            agent: open.agent,
            pool_sha256: open.pool_sha256,
            model: open.model,
            grant_at: open.grant_at,
            closed_at,
            expected_micros: open.expected_micros,
            evidence: BurnEvidence::Complete(burn),
            outcome: Outcome::Held,
        }
    }

    #[test]
    fn budget_burn_counts_eligible_bindings_once_across_same_slot_aliases() {
        for (agent, model) in [
            ("claude-code", "claude-opus-5-5"),
            ("codex", "gpt-6-astra"),
            ("copilot", "claude-opus-5"),
        ] {
            let pool = |name, kind, monthly_allowance_micros| PoolSpec {
                agent: agent.to_owned(),
                kind,
                monthly_allowance_micros,
                ..test_pool(name, Some("/shared-profile"))
            };
            let pools = [
                pool("subscription", PoolKind::SubscriptionWindow, Some(500_000)),
                pool("payg", PoolKind::ApiKey, None),
                pool("credits", PoolKind::Credits, Some(500_000)),
                pool("api-key", PoolKind::ApiKey, Some(750_000)),
            ];
            let [subscription, payg, credits, api_key] = &pools;
            let key = BucketKey {
                slot: credits.account_slot(),
                period: BucketPeriod::Month,
                scope: BucketScope::Budget,
            };
            assert!(pools.iter().all(|pool| pool.account_slot() == key.slot));
            let open = |pool, seq, at| bound_open_grant(pool, model, seq, at);
            let ledger = LedgerView {
                grants_given: 8,
                last_closed_seq: 8,
                open: vec![
                    open(subscription, 1, 1_100),
                    open(payg, 2, 1_130),
                    open(credits, 3, 1_200),
                    open(api_key, 4, 1_220),
                ],
                closed: vec![
                    complete_grant(open(subscription, 5, 1_250), 1_500, 60_000),
                    complete_grant(open(payg, 6, 1_270), 1_500, 70_000),
                    complete_grant(open(credits, 7, 1_300), 1_500, 123_000),
                    complete_grant(open(api_key, 8, 1_320), 1_700, 82_000),
                ],
            };
            let slots = grant_slots(&pools);
            let resolver = GrantResolver::Configured(&slots);
            assert_eq!(
                live_open_horizon_resolved(&key, &ledger, 2_000, resolver),
                Some(1_200)
            );
            assert_eq!(
                interval_burn_for_pools(&key, 1_000, 2_000, &ledger, 2_000, &pools),
                Some(IntervalBurn {
                    lo_micros: 205_000,
                    mid_micros: 205_000,
                    hi_micros: 205_000,
                    censored: false,
                }),
                "{agent} budget draws",
            );
        }
    }

    #[test]
    fn removed_binding_cannot_draw_from_a_matching_profile_digest() {
        let retired = PoolSpec {
            kind: PoolKind::Credits,
            monthly_allowance_micros: Some(500_000),
            ..test_pool("retired-budget", None)
        };
        let pools = [
            test_pool("subscription", Some(&retired.name)),
            PoolSpec {
                kind: PoolKind::ApiKey,
                monthly_allowance_micros: Some(750_000),
                ..test_pool("current-budget", Some(&retired.name))
            },
        ];
        let [subscription, budget] = &pools;
        let slot = subscription.account_slot();
        assert_eq!(slot, budget.account_slot());
        let open = |pool, seq, at| bound_open_grant(pool, "claude-opus-5-5", seq, at);
        let removed_open = open(&retired, 1, 1_100);
        assert_eq!(removed_open.pool_sha256, slot.account_key_sha256);
        let ledger = LedgerView {
            grants_given: 4,
            last_closed_seq: 4,
            open: vec![removed_open],
            closed: vec![
                complete_grant(open(&retired, 2, 1_200), 1_400, 180_000),
                complete_grant(open(subscription, 3, 1_300), 1_700, 100_000),
                complete_grant(open(budget, 4, 1_350), 1_650, 50_000),
            ],
        };

        let poll = |at, used_bp| {
            let windows = [(
                BucketPeriod::Week,
                BucketScope::Model(ModelScope::Opus),
                used_bp,
            )];
            capture_at(at, vec![poll_reply(subscription, at, &windows)])
        };
        let mut calibrator = Calibrator::new();
        calibrator.ingest_poll(&poll(1_000, 1_000), &ledger, &pools, 1_000);
        let outcome = calibrator.ingest_poll(&poll(2_000, 2_000), &ledger, &pools, 2_000);
        let [bucket] = outcome.calibration.buckets.as_slice() else {
            panic!("expected the sampled Opus subscription window");
        };
        assert_eq!(
            bucket.sampler.samples_vec(),
            [CalibrationSample {
                from: 1_000,
                to: 2_000,
                moved_bp: 1_000,
                lo_micros: 100_000,
                mid_micros: 100_000,
                hi_micros: 100_000,
                censored: false,
                calc_version: CALC_VERSION,
            }],
        );

        let key = BucketKey {
            slot,
            period: BucketPeriod::Month,
            scope: BucketScope::Budget,
        };
        let slots = grant_slots(&pools);
        let resolver = GrantResolver::Configured(&slots);
        assert_eq!(
            live_open_horizon_resolved(&key, &ledger, 2_000, resolver),
            None
        );
        assert_eq!(
            interval_burn_for_pools(&key, 1_000, 2_000, &ledger, 2_000, &pools),
            Some(IntervalBurn {
                lo_micros: 50_000,
                mid_micros: 50_000,
                hi_micros: 50_000,
                censored: false,
            }),
        );
    }

    fn poll_filters_aliases_and_keeps_only_accepted_readings() {
        let now = 1_000;
        let pools = [
            test_pool("fresh", None),
            test_pool("alias", None),
            test_pool("other", Some("/other")),
        ];
        let unknown = test_pool("unconfigured", None);
        let keys = |used| [(BucketPeriod::FiveHour, BucketScope::All, used)];
        let reply = poll_reply(&pools[0], now - 10, &keys(4_000));
        let mut future = poll_reply(&pools[1], now + 301, &keys(8_000));
        future.received_at = Some(now);
        let unknown = poll_reply(&unknown, now, &keys(9_000));
        let mut wrong_account = poll_reply(&pools[2], now, &keys(7_000));
        wrong_account.account = Some(AccountKind::Default);
        let capture = capture_at(
            now,
            vec![future.clone(), unknown, reply.clone(), wrong_account],
        );
        let ledger = LedgerView::default();
        let mut calibrator = Calibrator::new();
        let outcome = calibrator.ingest_poll(&capture, &ledger, &pools, now);
        assert_eq!(outcome.calibration.buckets.len(), 1);
        assert_eq!(outcome.calibration.buckets[0].last_touched_at, now);
        assert_eq!(
            outcome.standings[0].buckets[0].reading.map(|r| r.used_bp),
            Some(4_000)
        );
        assert_eq!(outcome.standings[1].buckets, outcome.standings[0].buckets);
        assert_eq!(outcome.standings[2].buckets[0].reading, None);
        assert_ne!(outcome.standings[2].slot, outcome.standings[0].slot);

        // The rejected alias also loses when received_at makes its date valid
        // against receipt but still too far ahead of the poll time.
        future.received_at = Some(now + 1);
        let reversed = capture_at(now, vec![reply, future]);
        let replay = Calibrator::new().ingest_poll(&reversed, &ledger, &pools, now);
        assert_eq!(replay.standings, outcome.standings);

        let next = now + 20;
        let mut receipt_only = poll_reply(&pools[0], now - 10, &keys(6_000));
        receipt_only.received_at = Some(next);
        let repeat =
            calibrator.ingest_poll(&capture_at(next, vec![receipt_only]), &ledger, &pools, next);
        assert_eq!(repeat.standings, outcome.standings);
        assert_eq!(repeat.calibration, outcome.calibration);

        // A newer reading reaches the sampler, but its falling meter would
        // overflow the persisted epoch. Neither reading nor LRU touch advances.
        let mut restored = outcome.calibration;
        let sampler = &mut restored.buckets[0].sampler;
        sampler.readings[0].epoch = u64::MAX;
        sampler.anchor = sampler.readings.back().copied();
        let mut calibrator =
            Calibrator::from_document(restored.clone()).expect("valid maximal epoch");
        let newer = poll_reply(&pools[0], next, &keys(1_000));
        let rejected =
            calibrator.ingest_poll(&capture_at(next, vec![newer]), &ledger, &pools, next);
        assert_eq!(rejected.calibration, restored);
        assert_eq!(
            rejected.standings[0].buckets[0].reading.map(|r| r.used_bp),
            Some(4_000)
        );
    }

    fn poll_t3_pairs_are_unsaturated_and_nonoverlapping() {
        let pool = test_pool("one", None);
        let pools = std::slice::from_ref(&pool);
        let ledger = LedgerView::default();
        let reply = |at, five, week| {
            capture_at(
                at,
                vec![poll_reply(
                    &pool,
                    at,
                    &[
                        (BucketPeriod::FiveHour, BucketScope::All, five),
                        (BucketPeriod::Week, BucketScope::All, week),
                    ],
                )],
            )
        };
        let mut calibrator = Calibrator::new();
        calibrator.ingest_poll(&reply(100, 3_000, 9_000), &ledger, pools, 100);
        let saturated = calibrator.ingest_poll(&reply(200, 4_000, BP_SCALE), &ledger, pools, 200);
        assert!(saturated.calibration.ratio_pairs.is_empty());
        assert_eq!(
            saturated.standings[0].buckets[1].reading.map(|r| r.used_bp),
            Some(BP_SCALE)
        );

        let mut calibrator = Calibrator::new();
        calibrator.ingest_poll(&reply(150, 2_000, 1_000), &ledger, pools, 150);
        let control = calibrator.ingest_poll(&reply(250, 4_000, 1_100), &ledger, pools, 250);
        assert_eq!(
            control.calibration.ratio_pairs[0].pairs,
            [test_ratio(150, 250)]
        );
        let mut old = CalibrationDocument::new(pools);
        old.ratio_pairs.push(AccountRatioPairs {
            slot: pool.account_slot(),
            pairs: [test_ratio(100, 200)].into(),
        });
        let mut calibrator = Calibrator::from_document(old).expect("valid previous pair");
        calibrator.ingest_poll(&reply(150, 2_000, 1_000), &ledger, pools, 150);
        let overlap = calibrator.ingest_poll(&reply(250, 4_000, 1_100), &ledger, pools, 250);
        assert_eq!(
            overlap.calibration.ratio_pairs[0].pairs,
            [test_ratio(100, 200)]
        );
        let disjoint = calibrator.ingest_poll(&reply(350, 6_000, 1_200), &ledger, pools, 350);
        assert_eq!(
            disjoint.calibration.ratio_pairs[0].pairs,
            [test_ratio(100, 200), test_ratio(250, 350)]
        );
        let abutting = calibrator.ingest_poll(&reply(450, 8_000, 1_300), &ledger, pools, 450);
        assert_eq!(
            abutting.calibration.ratio_pairs[0].pairs.back(),
            Some(&test_ratio(350, 450))
        );
    }

    fn five_test_window_keys() -> [(BucketPeriod, BucketScope); 5] {
        [
            (BucketPeriod::FiveHour, BucketScope::All),
            (BucketPeriod::Week, BucketScope::All),
            (BucketPeriod::Week, BucketScope::Model(ModelScope::Opus)),
            (BucketPeriod::Week, BucketScope::Model(ModelScope::Sonnet)),
            (BucketPeriod::Week, BucketScope::Model(ModelScope::Fable)),
        ]
    }

    fn poll_standings_keep_readings_of_evicted_buckets() {
        let pools: Vec<_> = (0..52)
            .map(|i| test_pool(&format!("p-{i}"), Some(&format!("/profile-{i}"))))
            .collect();
        let replies: Vec<_> = pools
            .iter()
            .zip(100..)
            .map(|(pool, used_bp)| {
                let windows =
                    five_test_window_keys().map(|(period, scope)| (period, scope, used_bp));
                poll_reply(pool, 1_000, &windows)
            })
            .collect();
        let outcome = Calibrator::new().ingest_poll(
            &capture_at(1_000, replies),
            &LedgerView::default(),
            &pools,
            1_000,
        );
        assert_eq!(outcome.calibration.buckets.len(), MAX_CALIBRATION_BUCKETS);
        assert_eq!(outcome.calibration.omitted_buckets, 4);
        assert_eq!(outcome.standings.len(), pools.len());
        for ((pool, standing), used_bp) in pools.iter().zip(&outcome.standings).zip(100..) {
            assert_eq!(&standing.pool, pool);
            assert_eq!(standing.buckets.len(), 5);
            for bucket in &standing.buckets {
                assert_eq!(
                    bucket.reading.map(|r| r.used_bp),
                    Some(used_bp),
                    "{} {:?} {:?}",
                    pool.name,
                    bucket.period,
                    bucket.scope
                );
            }
        }
        let encoded =
            encode_calibration_json(&outcome.calibration).expect("persist bounded poll state");
        assert_eq!(decode_calibration_json(&encoded), Ok(outcome.calibration));
    }

    #[test]
    fn prop_23_production_code_contains_no_floats_clocks_or_tracker_identifier() {
        use crate::effects::production_code;

        for (name, source) in [
            ("calibrate.rs", include_str!("calibrate.rs")),
            ("handler.rs", include_str!("handler.rs")),
        ] {
            let production = production_code(source);
            assert!(
                production.contains("pub fn"),
                "{name} production scan has no functions"
            );
            assert_eq!(forbidden_capacity_token(&production), None, "{name}");
        }
        for (source, token) in [
            ("let x = 1.0f64;", "1.0f64"),
            ("let x = 2.5_f32;", "2.5_f32"),
            ("let x = 1.5;", "1.5"),
            ("let x = 1e5;", "1e5"),
            ("let x = 1.0e-3;", "1.0e-3"),
            ("let x = 1.;", "1."),
            ("let x = 1f32;", "1f32"),
            ("take!(tag . 1.5);", "1.5"),
            ("take!(tag . 1e5);", "1e5"),
            ("take!(tag\u{85}.\u{85}1.5);", "1.5"),
            ("take!(tag\u{85}.\u{85}1e5);", "1e5"),
            ("let x = id\u{85}as\u{85}f64;", "f64"),
            ("let x: f32;", "f32"),
            ("use crate::tracker;", "tracker"),
            ("let x = SystemTime::now();", "SystemTime"),
            ("let x = Instant::now();", "Instant"),
            ("let x = unix_seconds_now();", "unix_seconds_now"),
            ("let x = 0..1.5;", "1.5"),
            ("let x = 0..1e5;", "1e5"),
        ] {
            assert_eq!(
                forbidden_capacity_token(&production_code(source)),
                Some(token),
                "{source}"
            );
        }
        let integers = r##"
            // tracker f64 1.5
            const MSG: &str = r#"Instant and 1e5"#;
            fn keep() {
                let x = tuple.0;
                let y = tuple.0.1;
                let z = tuple . 0;
                let integer = 12_u64 + 0x1e5 + 0x1f64 + 0b11 + 0o12;
                let range = 0..1;
                let inclusive = 0..=10;
                let _ = integer.max(1_u64);
                let _ = 1.max(2);
                let _ = my_tracker + f64_count;
            }
            #[cfg(test)]
            mod tests { fn ignored() { let x = 1.5; } }
        "##;
        assert_eq!(forbidden_capacity_token(&production_code(integers)), None);
    }

    fn forbidden_capacity_token(code: &str) -> Option<&str> {
        let mut rest = code;
        while let Some(first) = rest.chars().next() {
            let len = if first.is_ascii_digit() {
                let prefix = code.get(..code.len() - rest.len())?;
                let joint_field = prefix
                    .strip_suffix('.')
                    .and_then(|owner| owner.chars().next_back())
                    .is_some_and(|c| capacity_ident_part(c) || matches!(c, ')' | ']' | '}'));
                let (len, is_float) = capacity_number_token(rest, joint_field);
                if is_float {
                    return rest.get(..len);
                }
                len
            } else if capacity_ident_part(first) {
                let len = rest.find(|c| !capacity_ident_part(c)).unwrap_or(rest.len());
                let token = rest.get(..len)?;
                if matches!(
                    token,
                    "f32" | "f64" | "SystemTime" | "Instant" | "unix_seconds_now" | "tracker"
                ) {
                    return Some(token);
                }
                len
            } else {
                first.len_utf8()
            };
            rest = rest.get(len..)?;
        }
        None
    }

    fn capacity_ident_part(c: char) -> bool {
        c == '_'
            || c.is_ascii_alphanumeric()
            || (!c.is_ascii() && !crate::effects::is_rustc_whitespace(c))
    }

    fn capacity_number_token(source: &str, joint_field: bool) -> (usize, bool) {
        let ident_end = |text: &str| text.find(|c| !capacity_ident_part(c)).unwrap_or(text.len());
        if ["0x", "0o", "0b"]
            .into_iter()
            .any(|prefix| source.starts_with(prefix))
        {
            return (ident_end(source), false);
        }
        let decimal_end = |text: &str| {
            text.find(|c: char| !c.is_ascii_digit() && c != '_')
                .unwrap_or(text.len())
        };
        let whole = decimal_end(source);
        let mut tail = source.get(whole..).unwrap_or_default();
        let mut fraction = None;
        if let Some(after_dot) = tail.strip_prefix('.').filter(|after| {
            // Rust excludes ranges, method calls and field names from trailing-dot literals.
            !after
                .starts_with(|c: char| c == '.' || (!c.is_ascii_digit() && capacity_ident_part(c)))
        }) {
            let end = decimal_end(after_dot);
            fraction = after_dot.get(..end);
            tail = after_dot.get(end..).unwrap_or_default();
        }
        let mut has_exponent = false;
        if let Some(after_e) = tail.strip_prefix(['e', 'E']) {
            let digits = after_e.strip_prefix(['+', '-']).unwrap_or(after_e);
            let end = decimal_end(digits);
            if digits
                .get(..end)
                .is_some_and(|text| text.bytes().any(|b| b.is_ascii_digit()))
            {
                has_exponent = true;
                tail = digits.get(end..).unwrap_or_default();
            }
        }
        let suffix_len = ident_end(tail);
        let suffix = tail.get(..suffix_len).unwrap_or_default();
        let float_suffix = matches!(suffix, "f32" | "f64");
        // Contiguous tuple projections such as t.0.1 are ambiguous at the
        // decimal point. A separate dot in a token tree, or an exponent or
        // suffix, leaves the following numeric token visible to this guard.
        if joint_field
            && !has_exponent
            && suffix.is_empty()
            && fraction
                .is_some_and(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
            && source
                .get(..whole)
                .is_some_and(|text| text.bytes().all(|b| b.is_ascii_digit()))
        {
            return (whole, false);
        }
        (
            source.len() - tail.len() + suffix_len,
            fraction.is_some() || has_exponent || float_suffix,
        )
    }

    /// Deterministic SplitMix64 PRNG (zero external RNG dependencies).
    struct SplitMix64 {
        state: u64,
    }

    impl SplitMix64 {
        const fn new(seed: u64) -> Self {
            Self { state: seed }
        }

        fn next_u64(&mut self) -> u64 {
            self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn gen_range_u64(&mut self, lo: u64, hi_inclusive: u64) -> u64 {
            assert!(lo <= hi_inclusive, "invalid range {lo}..={hi_inclusive}");
            let span = hi_inclusive - lo;
            if span == u64::MAX {
                return self.next_u64();
            }
            lo + (self.next_u64() % (span + 1))
        }
    }

    #[derive(Clone, Copy)]
    enum QuantMode {
        Floor,
        Round,
        Ceil,
    }

    fn quantize_bp(burn_micros: u128, capacity_micros: u64, delta: u32, mode: QuantMode) -> u32 {
        let cap = u128::from(capacity_micros);
        let d = u128::from(delta);
        let num = burn_micros.saturating_mul(u128::from(BP_SCALE));
        let den = cap.saturating_mul(d);
        let steps = match mode {
            QuantMode::Floor => num / den,
            QuantMode::Ceil => {
                let q = num / den;
                let r = num % den;
                if r > 0 { q + 1 } else { q }
            }
            QuantMode::Round => (num.saturating_mul(2).saturating_add(den)) / (den * 2),
        };
        let bp = steps.saturating_mul(d).min(u128::from(BP_SCALE));
        u32::try_from(bp).expect("bp clamped to BP_SCALE fits in u32")
    }

    fn settled_grant_burn(burn: u64, s: u64, e: u64, lag: u64, at: u64) -> u64 {
        let start = s.saturating_add(lag);
        let end = e.saturating_add(lag);
        if at <= start {
            0
        } else if at >= end {
            burn
        } else {
            let elapsed = u128::from(at - start);
            let dur = u128::from(end - start);
            let q = (u128::from(burn) * elapsed) / dur;
            u64::try_from(q).expect("settled fraction fits in u64")
        }
    }

    fn tok(text: &str) -> Token {
        Token::new(text).expect("valid test token")
    }

    fn tc(n: u64) -> Option<TokenCount> {
        Some(TokenCount::new(n).expect("valid token count"))
    }

    fn digest_of(model: &str) -> Name {
        Name::from_sha256(&Name::of(model).sha256()).expect("valid sha256 digest")
    }

    fn close_msg(outcome: Outcome, cost: Option<u64>, tokens: Option<TokenUsage>) -> Close {
        Close::new(
            tok("g-0001"),
            outcome,
            cost.map(|c| UsdMicros::new(c).expect("valid cost")),
            tokens,
            None,
        )
        .expect("valid close")
    }

    fn bucket_key(
        agent: &str,
        account_key: Option<&str>,
        period: BucketPeriod,
        scope: BucketScope,
    ) -> BucketKey {
        BucketKey {
            slot: AccountSlot {
                agent: agent.to_owned(),
                account_key_sha256: account_key.map(str::to_owned),
            },
            period,
            scope,
        }
    }

    fn make_sample(
        from: u64,
        to: u64,
        moved_bp: u32,
        lo_micros: u64,
        mid_micros: u64,
        hi_micros: u64,
        censored: bool,
    ) -> CalibrationSample {
        CalibrationSample {
            from,
            to,
            moved_bp,
            lo_micros,
            mid_micros,
            hi_micros,
            censored,
            calc_version: CALC_VERSION,
        }
    }

    #[test]
    fn prop_01_burn_evidence_e2_fixtures_disjoint_pricing_and_evidence_classes() {
        // E1 exact pricing for claude-opus-5-5: (4_000, 8_000, 200, 20_000)
        // in=100k ($0.40), cw=50k ($0.40), cr=500k ($0.10), out=20k ($0.40) => $1.30 = 1_300_000
        let opus_5_5 = Name::of("claude-opus-5-5");
        let opus_rates =
            lookup_model_rates("claude-code", &opus_5_5).expect("claude-opus-5-5 exact rates");
        assert_eq!(
            (
                opus_rates.input_nano,
                opus_rates.cache_write_nano,
                opus_rates.cache_read_nano,
                opus_rates.output_nano,
            ),
            (4_000, 8_000, 200, 20_000)
        );
        let full_tokens = TokenUsage::new(tc(100_000), tc(20_000), tc(50_000), tc(500_000), None)
            .expect("valid tokens");
        let with_reasoning =
            TokenUsage::new(tc(100_000), tc(20_000), tc(50_000), tc(500_000), tc(15_000))
                .expect("valid tokens with reasoning");
        assert_eq!(price_tokens(&full_tokens, opus_rates), Some(1_300_000));
        assert_eq!(
            price_tokens(&with_reasoning, opus_rates),
            Some(1_300_000),
            "reasoning_output is a subset of output and must never be added"
        );

        // E1 exact pricing for claude-fable-5-2: (8_000, 16_000, 200, 40_000)
        // in=100k ($0.80), cw=50k ($0.80), cr=500k ($0.10), out=20k ($0.80) => $2.50 = 2_500_000
        let fable = Name::of("claude-fable-5-2");
        let fable_rates =
            lookup_model_rates("claude-code", &fable).expect("claude-fable-5-2 exact rates");
        assert_eq!(price_tokens(&full_tokens, fable_rates), Some(2_500_000));

        // Outcome::NotStarted always maps to NotStarted even with cost and tokens present.
        let not_started = close_msg(Outcome::NotStarted, Some(1_300_000), Some(full_tokens));
        assert_eq!(
            burn_evidence("claude-code", &opus_5_5, &not_started),
            BurnEvidence::NotStarted
        );

        // claude-code with Some(c) + Some(t) + ExactModel:
        // complete tokens -> Complete(c.min(p))
        let over_reported = close_msg(Outcome::Held, Some(1_800_000), Some(full_tokens));
        assert_eq!(
            burn_evidence("claude-code", &opus_5_5, &over_reported),
            BurnEvidence::Complete(1_300_000)
        );
        let under_reported = close_msg(Outcome::Held, Some(1_100_000), Some(full_tokens));
        assert_eq!(
            burn_evidence("claude-code", &opus_5_5, &under_reported),
            BurnEvidence::Complete(1_100_000)
        );

        // Partial tokens for claude-code (missing cache_creation_input): p = 900_000.
        let partial_no_cw = TokenUsage::new(tc(100_000), tc(20_000), None, tc(500_000), None)
            .expect("partial tokens");
        assert!(!tokens_complete("claude-code", &partial_no_cw));
        assert!(tokens_complete("antigravity", &partial_no_cw));
        assert_eq!(
            burn_evidence(
                "claude-code",
                &opus_5_5,
                &close_msg(Outcome::Held, Some(1_000_000), Some(partial_no_cw))
            ),
            BurnEvidence::Complete(1_000_000),
            "c >= p accepts reported cost for partial tokens"
        );
        assert_eq!(
            burn_evidence(
                "claude-code",
                &opus_5_5,
                &close_msg(Outcome::Held, Some(899_999), Some(partial_no_cw))
            ),
            BurnEvidence::Unknown,
            "c < p contradicts partial token lower bound"
        );

        // Any adapter with Some(c) and tokens == None -> Complete(c), even for unknown model.
        let unknown_model = Name::of("unlisted-future-model");
        for agent in ["claude-code", "codex", "antigravity", "copilot"] {
            assert_eq!(
                burn_evidence(
                    agent,
                    &unknown_model,
                    &close_msg(Outcome::Held, Some(750_000), None)
                ),
                BurnEvidence::Complete(750_000)
            );
        }

        // cost == None and Some(t):
        // TierFallback -> Unknown
        assert_eq!(
            burn_evidence(
                "codex",
                &unknown_model,
                &close_msg(Outcome::Held, None, Some(full_tokens))
            ),
            BurnEvidence::Unknown
        );
        // antigravity complete (without cache_creation_input) -> Complete(p), effort-suffixed!
        let agy_opus_high = Name::of("claude-opus-5-5-high");
        assert_eq!(
            burn_evidence(
                "antigravity",
                &agy_opus_high,
                &close_msg(Outcome::Held, None, Some(partial_no_cw))
            ),
            BurnEvidence::Complete(900_000)
        );
        // antigravity missing cache_read_input -> LowerBound(p)
        let agy_partial =
            TokenUsage::new(tc(100_000), tc(20_000), None, None, None).expect("agy partial");
        assert!(!tokens_complete("antigravity", &agy_partial));
        assert_eq!(
            burn_evidence(
                "antigravity",
                &agy_opus_high,
                &close_msg(Outcome::Held, None, Some(agy_partial))
            ),
            BurnEvidence::LowerBound(800_000)
        );
        // codex missing cache_creation_input -> LowerBound(p)
        let codex_model = Name::of("gpt-6-astra");
        assert_eq!(
            burn_evidence(
                "codex",
                &codex_model,
                &close_msg(Outcome::Held, None, Some(partial_no_cw))
            ),
            BurnEvidence::LowerBound(675_000)
        );
        // Both None -> Unknown
        assert_eq!(
            burn_evidence("codex", &codex_model, &close_msg(Outcome::Held, None, None)),
            BurnEvidence::Unknown
        );
    }

    #[test]
    fn pricing_table_covers_every_catalogued_model_by_text_and_sha256() {
        assert_eq!(MODEL_RATES.len(), 19);
        let mut seen = BTreeSet::new();
        for entry in MODEL_RATES {
            assert!(seen.insert(entry.model), "duplicate model {}", entry.model);
            assert!(entry.input_nano <= MAX_RATE_NANO_PER_TOKEN);
            assert!(entry.cache_write_nano <= MAX_RATE_NANO_PER_TOKEN);
            assert!(entry.cache_read_nano <= MAX_RATE_NANO_PER_TOKEN);
            assert!(entry.output_nano <= MAX_RATE_NANO_PER_TOKEN);
        }

        let catalog_models: BTreeSet<&str> = CATALOG.iter().map(|e| e.model).collect();
        assert_eq!(seen, catalog_models, "MODEL_RATES must match CATALOG 1:1");

        for entry in CATALOG {
            let text_name = Name::of(entry.model);
            let digest_name = Name::from_sha256(&text_name.sha256()).expect("valid sha256");
            let from_text = lookup_model_rates(entry.agent, &text_name)
                .expect("catalogued model priced by text");
            let from_digest = lookup_model_rates(entry.agent, &digest_name)
                .expect("catalogued model priced by sha256");
            assert_eq!(from_text, from_digest);
            assert_eq!(from_text.model, entry.model);
            assert_eq!(
                rate_quality(entry.agent, &text_name),
                RateQuality::ExactModel
            );
            assert_eq!(
                rate_quality(entry.agent, &digest_name),
                RateQuality::ExactModel
            );

            if entry.agent == "antigravity" {
                for effort in Effort::ALL {
                    let suffixed = format!("{}-{effort}", entry.model);
                    let s_text = Name::of(&suffixed);
                    let s_digest = Name::from_sha256(&s_text.sha256()).expect("valid sha256");
                    assert_eq!(
                        lookup_model_rates("antigravity", &s_text),
                        Some(from_text),
                        "antigravity text {suffixed}"
                    );
                    assert_eq!(
                        lookup_model_rates("antigravity", &s_digest),
                        Some(from_text),
                        "antigravity sha256 {suffixed}"
                    );
                }
            }
        }

        // Effort suffix stripping is Antigravity-only.
        let non_agy_suffixed = Name::of("claude-opus-5-5-high");
        let non_agy_digest =
            Name::from_sha256(&non_agy_suffixed.sha256()).expect("valid sha256 digest");
        assert_eq!(lookup_model_rates("claude-code", &non_agy_suffixed), None);
        assert_eq!(lookup_model_rates("claude-code", &non_agy_digest), None);
        assert_eq!(
            rate_quality("claude-code", &non_agy_suffixed),
            RateQuality::TierFallback
        );
    }

    #[test]
    fn opus_5_6_is_priced_at_its_exact_list_rates() {
        assert_eq!(
            lookup_model_rates("claude-code", &Name::of("claude-opus-5-6")),
            Some(anthropic_rates(
                "claude-opus-5-6",
                4_000,
                5_000,
                8_000,
                200,
                20_000
            ))
        );
    }

    #[test]
    fn every_claude_model_is_priced_at_its_list_rates() {
        let priced: Vec<_> = MODEL_RATES
            .iter()
            .filter(|row| row.model.starts_with("claude-"))
            .map(|row| {
                (
                    row.model,
                    row.input_nano,
                    row.cache_write_min_nano,
                    row.cache_write_nano,
                    row.cache_read_nano,
                    row.output_nano,
                )
            })
            .collect();
        // Input, five-minute cache write, one-hour cache write, cache read and output.
        assert_eq!(
            priced,
            [
                ("claude-opus-5-5", 4_000, 5_000, 8_000, 200, 20_000),
                ("claude-fable-5-2", 8_000, 10_000, 16_000, 200, 40_000),
                ("claude-opus-5-6", 4_000, 5_000, 8_000, 200, 20_000),
                ("claude-opus-5", 5_000, 6_250, 10_000, 500, 25_000),
                ("claude-opus-4-8", 5_000, 6_250, 10_000, 500, 25_000),
                ("claude-sonnet-5-5", 2_000, 2_500, 4_000, 100, 10_000),
                ("claude-sonnet-5", 2_000, 2_500, 4_000, 200, 10_000),
                ("claude-sonnet-4-5", 3_000, 3_750, 6_000, 300, 15_000),
                ("claude-haiku-4-5", 1_000, 1_250, 2_000, 100, 5_000),
            ]
        );
    }

    #[test]
    fn only_claude_models_have_two_cache_write_rates() {
        for row in MODEL_RATES {
            assert_eq!(
                row.cache_write_min_nano != row.cache_write_nano,
                row.model.starts_with("claude-"),
                "{}",
                row.model
            );
        }
    }

    #[test]
    fn cache_writes_kept_for_an_unknown_time_prove_only_the_five_minute_price() {
        use BurnEvidence::{Complete, LowerBound, Unknown};

        let usage = |input, output, cache_write, cache_read| {
            TokenUsage::new(input, output, cache_write, cache_read, None)
                .expect("valid token usage")
        };
        // The writes are worth $0.50 if kept for five minutes and $0.80 for an hour.
        let complete = usage(tc(1_000), tc(1_000), tc(100_000), tc(0));
        let writes = |count| usage(None, None, tc(count), None);
        let no_writes = usage(tc(1_000), tc(1_000), tc(0), tc(0));
        for (cost, tokens, expected) in [
            (None, complete, LowerBound(524_000)),
            (None, writes(100_000), LowerBound(500_000)),
            (None, no_writes, Complete(24_000)),
            (Some(524_000), complete, Complete(524_000)),
            (Some(824_000), complete, Complete(824_000)),
            (Some(524_000), writes(100_000), Complete(524_000)),
            (Some(500_000), writes(100_000), Complete(500_000)),
            (Some(499_999), writes(100_000), Unknown),
            // Only the one-hour price is over the cap, then both prices are.
            (None, writes(150_000_000_000), LowerBound(750_000_000_000)),
            (None, writes(1_000_000_000_000), Unknown),
        ] {
            let close = close_msg(Outcome::Held, cost, Some(tokens));
            assert_eq!(
                burn_evidence("claude-code", &Name::of("claude-opus-5-6"), &close),
                expected,
                "cost {cost:?}, {tokens:?}"
            );
        }
    }

    #[test]
    fn a_sonnet_close_is_checked_against_the_list_price_of_its_input() {
        // Worth $0.20 at $2 per million tokens.
        let input =
            TokenUsage::new(tc(100_000), None, None, None, None).expect("valid input tokens");
        for model in ["claude-sonnet-5-5", "claude-sonnet-5"] {
            for (cost, expected) in [
                (None, BurnEvidence::LowerBound(200_000)),
                (Some(250_000), BurnEvidence::Complete(250_000)),
            ] {
                let close = close_msg(Outcome::Held, cost, Some(input));
                assert_eq!(
                    burn_evidence("claude-code", &Name::of(model), &close),
                    expected,
                    "{model} with cost {cost:?}"
                );
            }
        }
    }

    #[test]
    fn an_antigravity_digest_prices_and_draws_like_its_text() {
        for entry in MODEL_RATES {
            let (text, digest) = (Name::of(entry.model), digest_of(entry.model));
            assert_eq!(
                lookup_model_rates("antigravity", &digest),
                Some(entry),
                "{}",
                entry.model
            );
            assert_eq!(
                buckets_for_model("antigravity", &digest),
                buckets_for_model("antigravity", &text),
                "{}",
                entry.model
            );
        }
    }

    #[test]
    fn an_antigravity_digest_of_an_unlisted_model_has_unknown_breadth() {
        let breadth = |model| capability_breadth("antigravity", &digest_of(model));
        assert_eq!(breadth("claude-opus-5-6"), u32::MAX);
        assert_eq!(breadth("claude-opus-5-5"), 6);
        // An effort suffix still resolves to its model.
        assert_eq!(breadth("gemini-4-neon-xhigh"), 11);
        for entry in MODEL_RATES {
            let listed = CATALOG
                .iter()
                .any(|row| row.agent == "antigravity" && row.model == entry.model);
            let text = capability_breadth("antigravity", &Name::of(entry.model));
            let expected = if listed { text } else { u32::MAX };
            assert_eq!(breadth(entry.model), expected, "{}", entry.model);
        }
    }

    #[test]
    fn a_claude_code_digest_of_an_unlisted_model_draws_the_same_buckets_as_its_text() {
        let model = "claude-sonnet-5-5";
        assert_eq!(lookup("claude-code", model), None);
        for name in [Name::of(model), digest_of(model)] {
            assert_eq!(
                buckets_for_model("claude-code", &name),
                [
                    (BucketPeriod::FiveHour, BucketScope::All),
                    (BucketPeriod::Week, BucketScope::All),
                    (BucketPeriod::Week, BucketScope::Model(ModelScope::Sonnet)),
                ],
                "{name:?}"
            );
        }
    }

    #[test]
    fn checked_u128_overflow_and_max_derived_price_boundaries_never_panic_or_truncate() {
        // Exact MAX_GRANT_BURN_MICROS boundary: 1_000_000_000_000 tokens * 1_000 nano / 1_000 = 10^12
        let exact_rates = rates("boundary-exact", 1_000, 0, 0, 0);
        let max_in = TokenUsage::new(tc(1_000_000_000_000), None, None, None, None)
            .expect("MAX_TOKENS is valid");
        assert_eq!(
            price_tokens(&max_in, exact_rates),
            Some(MAX_GRANT_BURN_MICROS)
        );

        // One micro-dollar past MAX_GRANT_BURN_MICROS -> None
        let over_by_one =
            TokenUsage::new(tc(1_000_000_000_000), tc(1), None, None, None).expect("valid tokens");
        let over_rates = rates("boundary-over", 1_000, 0, 0, 1_000);
        assert_eq!(price_tokens(&over_by_one, over_rates), None);

        // Max tokens on all 4 fields at MAX_RATE_NANO_PER_TOKEN -> None (never wraps/panics)
        let huge_tokens = TokenUsage::new(
            tc(1_000_000_000_000),
            tc(1_000_000_000_000),
            tc(1_000_000_000_000),
            tc(1_000_000_000_000),
            None,
        )
        .expect("valid huge tokens");
        let max_rates = rates(
            "max-rates",
            MAX_RATE_NANO_PER_TOKEN,
            MAX_RATE_NANO_PER_TOKEN,
            MAX_RATE_NANO_PER_TOKEN,
            MAX_RATE_NANO_PER_TOKEN,
        );
        assert_eq!(price_tokens(&huge_tokens, max_rates), None);

        // Rate above MAX_RATE_NANO_PER_TOKEN -> None
        let bad_rate = rates("bad", MAX_RATE_NANO_PER_TOKEN + 1, 0, 0, 0);
        let one_tok = TokenUsage::new(tc(1), None, None, None, None).expect("1 token");
        assert_eq!(price_tokens(&one_tok, bad_rate), None);
        assert_eq!(
            price_tokens(&one_tok, rates("max-u64", u64::MAX, 0, 0, 0)),
            None
        );

        // claude-code with cost + overflowing tokens -> Unknown
        let opus_5_5 = Name::of("claude-opus-5-5");
        assert_eq!(
            burn_evidence(
                "claude-code",
                &opus_5_5,
                &close_msg(Outcome::Held, Some(100_000), Some(huge_tokens))
            ),
            BurnEvidence::Unknown
        );

        // interval_burn overflow across grants -> returns None instead of panicking or wrapping
        let key = bucket_key(
            "claude-code",
            None,
            BucketPeriod::FiveHour,
            BucketScope::All,
        );
        let overflow_ledger = LedgerView {
            grants_given: 2,
            last_closed_seq: 2,
            open: Vec::new(),
            closed: vec![
                ClosedGrantView {
                    seq: 1,
                    agent: "claude-code".to_owned(),
                    pool_sha256: None,
                    model: opus_5_5.clone(),
                    grant_at: 100,
                    closed_at: 200,
                    expected_micros: None,
                    evidence: BurnEvidence::Complete(u64::MAX),
                    outcome: Outcome::Held,
                },
                ClosedGrantView {
                    seq: 2,
                    agent: "claude-code".to_owned(),
                    pool_sha256: None,
                    model: opus_5_5,
                    grant_at: 250,
                    closed_at: 350,
                    expected_micros: None,
                    evidence: BurnEvidence::Complete(1),
                    outcome: Outcome::Held,
                },
            ],
        };
        assert_eq!(interval_burn(&key, 0, 1_000, &overflow_ledger, 1_000), None);

        // Extreme compute_frontier samples & timestamps never panic or exceed MAX_CAPACITY_MICROS
        let extreme_samples = [
            make_sample(
                0,
                1_000,
                800,
                MAX_GRANT_BURN_MICROS,
                MAX_GRANT_BURN_MICROS,
                MAX_GRANT_BURN_MICROS,
                false,
            ),
            make_sample(
                1_000,
                2_000,
                800,
                MAX_GRANT_BURN_MICROS,
                MAX_GRANT_BURN_MICROS,
                MAX_GRANT_BURN_MICROS,
                false,
            ),
            make_sample(
                2_000,
                3_000,
                800,
                MAX_GRANT_BURN_MICROS,
                MAX_GRANT_BURN_MICROS,
                MAX_GRANT_BURN_MICROS,
                false,
            ),
        ];
        let est = compute_frontier(
            &extreme_samples,
            WindowQuantum::WholePercent,
            MAX_CAPACITY_MICROS,
            BucketPeriod::FiveHour,
            3_000,
        );
        assert_eq!(est.size_micros, Some(MAX_CAPACITY_MICROS));
        assert_eq!(est.lower_micros, Some(MAX_CAPACITY_MICROS));
        assert_eq!(est.upper_micros, Some(MAX_CAPACITY_MICROS));
        assert!(est.route_capacity_micros <= MAX_CAPACITY_MICROS);

        // Extreme stability gate & weekly prior scaling never overflow
        assert_eq!(maybe_republish_weight(Some(u64::MAX), u64::MAX), None);
        assert_eq!(maybe_republish_weight(Some(u64::MAX), 0), Some(0));
        let (wk_prior, _) = weekly_prior_micros(
            "claude-code",
            BucketScope::All,
            Some(&est),
            &[RatioPair {
                from: 0,
                to: 1_000,
                moved_5h_bp: 1_000,
                moved_week_bp: 10,
                ratio_millis: MAX_RATIO_MILLIS,
            }],
            3_000,
        );
        assert_eq!(wk_prior, MAX_CAPACITY_MICROS);
    }

    #[test]
    fn quantizer_min_movement_and_bucket_scope_mapping_match_spec() {
        assert_eq!(WindowQuantum::WholePercent.step_bp(), 100);
        assert_eq!(WindowQuantum::WholePercent.min_movement_bp(), 800);
        assert_eq!(WindowQuantum::Hundredth.step_bp(), 1);
        assert_eq!(WindowQuantum::Hundredth.min_movement_bp(), 50);

        assert_eq!(
            WindowQuantum::for_agent("antigravity"),
            WindowQuantum::Hundredth
        );
        assert_eq!(
            WindowQuantum::for_agent("claude-code"),
            WindowQuantum::WholePercent
        );
        assert_eq!(
            WindowQuantum::for_agent("codex"),
            WindowQuantum::WholePercent
        );
        assert_eq!(
            WindowQuantum::for_agent("copilot"),
            WindowQuantum::WholePercent
        );
        assert_eq!(
            WindowQuantum::for_agent("unknown"),
            WindowQuantum::WholePercent
        );

        assert_eq!(
            buckets_for_model("claude-code", &Name::of("claude-opus-5-5")),
            vec![
                (BucketPeriod::FiveHour, BucketScope::All),
                (BucketPeriod::Week, BucketScope::All),
                (BucketPeriod::Week, BucketScope::Model(ModelScope::Opus)),
            ]
        );
        assert_eq!(
            buckets_for_model("claude-code", &Name::of("claude-sonnet-5")),
            vec![
                (BucketPeriod::FiveHour, BucketScope::All),
                (BucketPeriod::Week, BucketScope::All),
                (BucketPeriod::Week, BucketScope::Model(ModelScope::Sonnet)),
            ]
        );
        assert_eq!(
            buckets_for_model("claude-code", &Name::of("claude-haiku-4-5")),
            vec![
                (BucketPeriod::FiveHour, BucketScope::All),
                (BucketPeriod::Week, BucketScope::All),
                (BucketPeriod::Week, BucketScope::Model(ModelScope::Haiku)),
            ]
        );
        assert_eq!(
            buckets_for_model("claude-code", &Name::of("claude-fable-5-2")),
            vec![
                (BucketPeriod::FiveHour, BucketScope::All),
                (BucketPeriod::Week, BucketScope::All),
                (BucketPeriod::Week, BucketScope::Model(ModelScope::Fable)),
            ]
        );
        assert_eq!(
            buckets_for_model("claude-code", &Name::of("custom-claude")),
            vec![
                (BucketPeriod::FiveHour, BucketScope::All),
                (BucketPeriod::Week, BucketScope::All),
            ]
        );
        assert_eq!(
            buckets_for_model("codex", &Name::of("gpt-6-astra")),
            vec![
                (BucketPeriod::FiveHour, BucketScope::All),
                (BucketPeriod::Week, BucketScope::All),
            ]
        );

        let gem_digest =
            Name::from_sha256(&Name::of("gemini-4-neon-xhigh").sha256()).expect("valid sha256");
        assert_eq!(
            buckets_for_model("antigravity", &Name::of("gemini-4-neon-xhigh")),
            vec![
                (BucketPeriod::FiveHour, BucketScope::Gemini),
                (BucketPeriod::Week, BucketScope::Gemini),
            ]
        );
        assert_eq!(
            buckets_for_model("antigravity", &gem_digest),
            vec![
                (BucketPeriod::FiveHour, BucketScope::Gemini),
                (BucketPeriod::Week, BucketScope::Gemini),
            ]
        );

        let tp_digest =
            Name::from_sha256(&Name::of("claude-opus-5-5-high").sha256()).expect("valid sha256");
        assert_eq!(
            buckets_for_model("antigravity", &Name::of("claude-opus-5-5-high")),
            vec![
                (
                    BucketPeriod::FiveHour,
                    BucketScope::Model(ModelScope::ThirdParty)
                ),
                (
                    BucketPeriod::Week,
                    BucketScope::Model(ModelScope::ThirdParty)
                ),
            ]
        );
        assert_eq!(
            buckets_for_model("antigravity", &tp_digest),
            vec![
                (
                    BucketPeriod::FiveHour,
                    BucketScope::Model(ModelScope::ThirdParty)
                ),
                (
                    BucketPeriod::Week,
                    BucketScope::Model(ModelScope::ThirdParty)
                ),
            ]
        );
        assert!(buckets_for_model("antigravity", &Name::of("unknown-model")).is_empty());
        assert_eq!(
            buckets_for_model("copilot", &Name::of("gpt-5-mini")),
            vec![(BucketPeriod::Month, BucketScope::Budget)]
        );
        assert!(buckets_for_model("other-agent", &Name::of("claude-opus-5-5")).is_empty());
    }

    #[test]
    fn prop_02_lower_bound_holds_over_10000_trials() {
        let mut rng = SplitMix64::new(0x0002_CAFE_BEEF_1000);
        let mut emitted_trials = 0_u64;

        for _ in 0..10_000 {
            let cap = rng.gen_range_u64(5_000_000, 500_000_000);
            let is_agy = rng.next_u64() % 2 == 0;
            let (agent, model_slug, scope) = if is_agy {
                ("antigravity", "gemini-4-neon", BucketScope::Gemini)
            } else {
                ("claude-code", "claude-opus-5-5", BucketScope::All)
            };
            let quantum = WindowQuantum::for_agent(agent);
            let mode = match rng.next_u64() % 3 {
                0 => QuantMode::Floor,
                1 => QuantMode::Round,
                _ => QuantMode::Ceil,
            };

            let key = bucket_key(agent, None, BucketPeriod::FiveHour, scope);
            let model = Name::of(model_slug);
            let resets_at = Some(50_000);
            let mut grants: Vec<(u64, u64, u64, u64, BurnEvidence)> = Vec::new();
            let mut ledger = LedgerView::default();

            let mut t = 1_000_u64;
            let n_grants = rng.gen_range_u64(3, 8);
            for seq in 1..=n_grants {
                let dur = rng.gen_range_u64(10, 250);
                let s = t;
                let e = s + dur;
                let true_burn = rng.gen_range_u64(cap / 20, cap / 6);
                let lag = rng.gen_range_u64(0, SETTLE_LAG_SECS);
                let ev = match rng.next_u64() % 10 {
                    0 => BurnEvidence::Unknown,
                    1 => BurnEvidence::LowerBound(true_burn / 2),
                    _ => BurnEvidence::Complete(true_burn),
                };
                grants.push((s, e, true_burn, lag, ev));
                ledger.closed.push(ClosedGrantView {
                    seq,
                    agent: agent.to_owned(),
                    pool_sha256: None,
                    model: model.clone(),
                    grant_at: s,
                    closed_at: e,
                    expected_micros: None,
                    evidence: ev,
                    outcome: Outcome::Held,
                });
                t = e + rng.gen_range_u64(20, 400);
            }

            // Arbitrary non-negative outside draw events.
            let mut outside: Vec<(u64, u64)> = Vec::new();
            for _ in 0..rng.gen_range_u64(0, 4) {
                let at = rng.gen_range_u64(800, t + 400);
                let amt = rng.gen_range_u64(0, cap / 4);
                outside.push((at, amt));
            }

            let meter_at = |at: u64| -> u32 {
                let mut total = 0_u128;
                for &(s, e, b, lag, _) in &grants {
                    total += u128::from(settled_grant_burn(b, s, e, lag, at));
                }
                for &(at_o, amt) in &outside {
                    if at >= at_o {
                        total += u128::from(amt);
                    }
                }
                quantize_bp(total, cap, quantum.step_bp(), mode)
            };

            let mut sampler = BucketSampler::new();
            let reading_times = [900, 1_500, 2_500, 3_500, t + 400];
            let mut last_t = 0_u64;
            for &rt in &reading_times {
                if rt <= last_t {
                    continue;
                }
                last_t = rt;
                let bp = meter_at(rt);
                sampler.ingest_reading(
                    &key,
                    ReadingInput {
                        obs_time: rt,
                        received_at: rt,
                        as_of_present: !is_agy,
                        used_bp: bp,
                        resets_at,
                    },
                    &ledger,
                    rt,
                );
            }

            let samples = sampler.samples_vec();
            if !samples.is_empty() {
                emitted_trials += 1;
                let est = compute_frontier(
                    &samples,
                    quantum,
                    shipped_prior_micros(agent, BucketPeriod::FiveHour, scope),
                    BucketPeriod::FiveHour,
                    last_t,
                );
                let l = est.lower_micros.expect("lower bound present with samples");
                assert!(
                    l <= cap,
                    "lower bound violated: l={l} > cap={cap} (agent={agent}, samples={samples:?})"
                );
            }
        }
        assert!(
            emitted_trials > 5_000,
            "expected non-vacuous emission rate, got {emitted_trials}/10000"
        );
    }

    #[test]
    fn prop_03_upper_bound_holds_without_outside_draw_over_10000_trials() {
        let mut rng = SplitMix64::new(0x0003_DEAD_BEEF_2000);
        let mut upper_trials = 0_u64;

        for _ in 0..10_000 {
            let cap = rng.gen_range_u64(5_000_000, 500_000_000);
            let is_agy = rng.next_u64() % 2 == 0;
            let (agent, model_slug, scope) = if is_agy {
                (
                    "antigravity",
                    "claude-opus-5-5",
                    BucketScope::Model(ModelScope::ThirdParty),
                )
            } else {
                ("codex", "gpt-6-astra", BucketScope::All)
            };
            let quantum = WindowQuantum::for_agent(agent);
            let mode = match rng.next_u64() % 3 {
                0 => QuantMode::Floor,
                1 => QuantMode::Round,
                _ => QuantMode::Ceil,
            };

            let key = bucket_key(agent, None, BucketPeriod::FiveHour, scope);
            let model = Name::of(model_slug);
            let mut grants: Vec<(u64, u64, u64, u64)> = Vec::new();
            let mut ledger = LedgerView::default();
            let mut sampler = BucketSampler::new();

            let mut seq = 0_u64;
            let mut t = 1_000_u64;
            let resets_at = Some(100_000);

            sampler.ingest_reading(
                &key,
                ReadingInput {
                    obs_time: t,
                    received_at: t,
                    as_of_present: false,
                    used_bp: 0,
                    resets_at,
                },
                &ledger,
                t,
            );

            // Emit 3 clean intervals with zero outside draw and arbitrary settle lags.
            for _ in 0..3 {
                let interval_start = t + 20;
                let mut cursor = interval_start;
                let sub_grants = rng.gen_range_u64(1, 3);
                for _ in 0..sub_grants {
                    seq += 1;
                    let dur = rng.gen_range_u64(10, 120);
                    let s = cursor;
                    let e = s + dur;
                    // Target 12%..20% total per interval so 3 intervals stay well below 100%.
                    let burn = rng.gen_range_u64(cap / 14, cap / 9) / sub_grants;
                    let burn = burn.max(1);
                    let lag = rng.gen_range_u64(0, SETTLE_LAG_SECS);
                    grants.push((s, e, burn, lag));
                    ledger.closed.push(ClosedGrantView {
                        seq,
                        agent: agent.to_owned(),
                        pool_sha256: None,
                        model: model.clone(),
                        grant_at: s,
                        closed_at: e,
                        expected_micros: None,
                        evidence: BurnEvidence::Complete(burn),
                        outcome: Outcome::Held,
                    });
                    cursor = e + 10;
                }
                t = cursor + SETTLE_LAG_SECS + 50;
                let mut total = 0_u128;
                for &(s, e, b, lag) in &grants {
                    total += u128::from(settled_grant_burn(b, s, e, lag, t));
                }
                let bp = quantize_bp(total, cap, quantum.step_bp(), mode);
                sampler.ingest_reading(
                    &key,
                    ReadingInput {
                        obs_time: t,
                        received_at: t,
                        as_of_present: false,
                        used_bp: bp,
                        resets_at,
                    },
                    &ledger,
                    t,
                );
            }

            let samples = sampler.samples_vec();
            let est = compute_frontier(
                &samples,
                quantum,
                shipped_prior_micros(agent, BucketPeriod::FiveHour, scope),
                BucketPeriod::FiveHour,
                t,
            );
            if let Some(h) = est.upper_micros {
                upper_trials += 1;
                let l = est.lower_micros.expect("lower present with upper");
                assert!(l <= cap, "l={l} > cap={cap}");
                assert!(
                    cap <= h,
                    "upper bound violated without outside draw: cap={cap} > h={h} (samples={samples:?})"
                );
                assert!(!est.inconsistent_bounds);
            }
        }
        assert!(
            upper_trials > 8_000,
            "expected > 8000 upper-bounded trials, got {upper_trials}"
        );
    }

    #[test]
    fn prop_04_saturated_reading_never_anchors_or_closes_interval() {
        let key = bucket_key(
            "claude-code",
            None,
            BucketPeriod::FiveHour,
            BucketScope::All,
        );
        let model = Name::of("claude-opus-5-5");
        let mut ledger = LedgerView::default();
        let mut sampler = BucketSampler::new();

        // Saturated reading as first observation -> never anchors.
        let out = sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_000,
                received_at: 1_000,
                as_of_present: true,
                used_bp: BP_SCALE,
                resets_at: Some(19_000),
            },
            &ledger,
            1_000,
        );
        assert!(out.is_empty());
        assert_eq!(sampler.anchor, None);

        // Out-of-range reading (> 10_000) is dropped completely.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_100,
                received_at: 1_100,
                as_of_present: true,
                used_bp: BP_SCALE + 1,
                resets_at: Some(19_000),
            },
            &ledger,
            1_100,
        );
        assert_eq!(sampler.readings.len(), 1);

        // New epoch with unsaturated 20% anchors properly.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 20_000,
                received_at: 20_000,
                as_of_present: true,
                used_bp: 2_000,
                resets_at: Some(38_000),
            },
            &ledger,
            20_000,
        );
        assert_eq!(sampler.anchor.map(|a| a.used_bp), Some(2_000));

        // Large settled burn, then saturated 100% reading -> NEVER closes interval or moves anchor!
        ledger.closed.push(ClosedGrantView {
            seq: 1,
            agent: "claude-code".to_owned(),
            pool_sha256: None,
            model: model.clone(),
            grant_at: 20_100,
            closed_at: 20_400,
            expected_micros: None,
            evidence: BurnEvidence::Complete(50_000_000),
            outcome: Outcome::Held,
        });
        let emitted = sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 21_000,
                received_at: 21_000,
                as_of_present: true,
                used_bp: BP_SCALE,
                resets_at: Some(38_000),
            },
            &ledger,
            21_000,
        );
        assert!(
            emitted.is_empty(),
            "saturated reading must never close an interval"
        );
        assert_eq!(
            sampler.anchor.map(|a| a.obs_time),
            Some(20_000),
            "saturated reading must never replace anchor"
        );

        // Next epoch starts saturated -> old anchor cleared, new anchor stays None.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 40_000,
                received_at: 40_000,
                as_of_present: true,
                used_bp: BP_SCALE,
                resets_at: Some(58_000),
            },
            &ledger,
            40_000,
        );
        assert_eq!(sampler.anchor, None);

        // Subsequent reset to 5% anchors cleanly and emits on next unsaturated 25% reading.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 60_000,
                received_at: 60_000,
                as_of_present: true,
                used_bp: 500,
                resets_at: Some(78_000),
            },
            &ledger,
            60_000,
        );
        assert_eq!(sampler.anchor.map(|a| a.used_bp), Some(500));
        ledger.closed.push(ClosedGrantView {
            seq: 2,
            agent: "claude-code".to_owned(),
            pool_sha256: None,
            model,
            grant_at: 60_100,
            closed_at: 60_400,
            expected_micros: None,
            evidence: BurnEvidence::Complete(10_000_000),
            outcome: Outcome::Held,
        });
        let emitted = sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 61_000,
                received_at: 61_000,
                as_of_present: true,
                used_bp: 2_500,
                resets_at: Some(78_000),
            },
            &ledger,
            61_000,
        );
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted.first().map(|s| s.moved_bp), Some(2_000));
    }

    #[test]
    fn prop_05_contamination_characterization_and_partial_identification() {
        let key = bucket_key(
            "claude-code",
            None,
            BucketPeriod::FiveHour,
            BucketScope::All,
        );
        let model = Name::of("claude-opus-5-5");

        // 1. Pure outside draw (`lo == 0 && hi == 0 && moved_bp >= 2 * Δp_min`):
        // never emits, advances anchor to R2 so subsequent clean interval calibrates cleanly.
        let mut ledger = LedgerView::default();
        let mut sampler = BucketSampler::new();
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_000,
                received_at: 1_000,
                as_of_present: true,
                used_bp: 1_000,
                resets_at: Some(19_000),
            },
            &ledger,
            1_000,
        );
        // Outside draw moves meter +20% (>= 2 * 800 = 1600 bp) with zero upstroke grants.
        let out = sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 2_000,
                received_at: 2_000,
                as_of_present: true,
                used_bp: 3_000,
                resets_at: Some(19_000),
            },
            &ledger,
            2_000,
        );
        assert!(out.is_empty(), "lo == 0 must never emit");
        assert_eq!(
            sampler.anchor.map(|a| a.obs_time),
            Some(2_000),
            "anchor advances past unattributed outside draw >= 2 * Δp_min"
        );
        // Clean $20 burn on true $100 cap moves meter +20% (30% -> 50%).
        ledger.closed.push(ClosedGrantView {
            seq: 1,
            agent: "claude-code".to_owned(),
            pool_sha256: None,
            model: model.clone(),
            grant_at: 2_100,
            closed_at: 2_400,
            expected_micros: None,
            evidence: BurnEvidence::Complete(20_000_000),
            outcome: Outcome::Held,
        });
        let emitted = sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 3_000,
                received_at: 3_000,
                as_of_present: true,
                used_bp: 5_000,
                resets_at: Some(19_000),
            },
            &ledger,
            3_000,
        );
        assert_eq!(emitted.len(), 1);
        assert_eq!(
            emitted.first().map(|s| (s.moved_bp, s.lo_micros)),
            Some((2_000, 20_000_000))
        );

        // 2. Partial identification under constant 50% outside draw (true C = $100, apparent = $50):
        let const_contaminated = [
            make_sample(0, 1_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false),
            make_sample(
                1_000, 2_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
            ),
            make_sample(
                2_000, 3_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
            ),
        ];
        let est_const = compute_frontier(
            &const_contaminated,
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            3_000,
        );
        assert_eq!(est_const.status, CalibrationStatus::Consistent);
        assert_eq!(est_const.size_micros, Some(50_000_000));
        assert!(est_const.lower_micros.expect("l") <= 100_000_000);

        // 3. Censored samples (unknown/lower-bound grant) supply L only, never H or Y.
        let censored_only = [
            make_sample(0, 1_000, 2_000, 18_000_000, 18_000_000, 18_000_000, true),
            make_sample(
                1_000, 2_000, 2_000, 19_000_000, 19_000_000, 19_000_000, true,
            ),
        ];
        let est_cens = compute_frontier(
            &censored_only,
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            2_000,
        );
        assert_eq!(est_cens.status, CalibrationStatus::Estimating);
        assert!(est_cens.lower_micros.is_some());
        assert_eq!(est_cens.upper_micros, None);
        assert_eq!(est_cens.recent_yield_micros, None);
        assert!(est_cens.size_micros.expect("size") >= est_cens.lower_micros.expect("l"));

        // 4. Heavy contamination in 2 samples beside 3 clean samples triggers inconsistent_bounds
        //    and drops upper while preserving valid L <= true C = $100.
        let mixed = [
            make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
            make_sample(
                1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
            make_sample(
                2_000, 3_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
            make_sample(
                3_000, 4_000, 4_000, 10_000_000, 10_000_000, 10_000_000, false,
            ),
            make_sample(
                4_000, 5_000, 4_000, 10_000_000, 10_000_000, 10_000_000, false,
            ),
        ];
        let est_mixed = compute_frontier(
            &mixed,
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            5_000,
        );
        assert!(est_mixed.inconsistent_bounds);
        assert_eq!(est_mixed.status, CalibrationStatus::Estimating);
        assert_eq!(est_mixed.upper_micros, None);
        assert!(est_mixed.lower_micros.expect("l") <= 100_000_000);
    }

    #[test]
    fn prop_06_bounded_outlier_influence_and_th13_inverted_bounds_torture() {
        let clean = vec![
            make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
            make_sample(
                1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
            make_sample(
                2_000, 3_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
            make_sample(
                3_000, 4_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
        ];
        let base = compute_frontier(
            &clean,
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            5_000,
        );
        assert_eq!(base.status, CalibrationStatus::Consistent);
        assert_eq!(base.size_micros, Some(100_000_000));

        // 1 extreme high outlier has zero effect on L, H, and size.
        let mut with_high = clean.clone();
        with_high.push(make_sample(
            4_000,
            5_000,
            1_000,
            50_000_000_000,
            50_000_000_000,
            50_000_000_000,
            false,
        ));
        let est_high = compute_frontier(
            &with_high,
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            5_000,
        );
        assert_eq!(est_high.status, CalibrationStatus::Consistent);
        assert_eq!(est_high.size_micros, base.size_micros);
        assert_eq!(est_high.lower_micros, base.lower_micros);
        assert_eq!(est_high.upper_micros, base.upper_micros);

        // 1 extreme low outlier has zero effect on L, H, and size.
        let mut with_low = clean.clone();
        with_low.push(make_sample(
            4_000, 5_000, 5_000, 1_000_000, 1_000_000, 1_000_000, false,
        ));
        let est_low = compute_frontier(
            &with_low,
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            5_000,
        );
        assert_eq!(est_low.status, CalibrationStatus::Consistent);
        assert_eq!(est_low.size_micros, base.size_micros);
        assert_eq!(est_low.lower_micros, base.lower_micros);
        assert_eq!(est_low.upper_micros, base.upper_micros);

        // Both 1 high and 1 low outlier simultaneously -> still exact baseline!
        let mut with_both = with_high;
        with_both.push(make_sample(
            5_000, 6_000, 5_000, 1_000_000, 1_000_000, 1_000_000, false,
        ));
        let est_both = compute_frontier(
            &with_both,
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            6_000,
        );
        assert_eq!(est_both.status, CalibrationStatus::Consistent);
        assert_eq!(est_both.size_micros, base.size_micros);

        // TH-13 inverted bounds torture: 500 randomized adversarial trials, zero panics.
        let mut rng = SplitMix64::new(0x0006_7413_BEEF_CAFE);
        let mut inverted_seen = 0_u32;
        for _ in 0..500 {
            let count = usize::try_from(rng.gen_range_u64(0, 12)).expect("small count");
            let quantum = if rng.next_u64() % 2 == 0 {
                WindowQuantum::WholePercent
            } else {
                WindowQuantum::Hundredth
            };
            let prior = rng.gen_range_u64(MIN_CAPACITY_MICROS, MAX_CAPACITY_MICROS);
            let period = match rng.next_u64() % 3 {
                0 => BucketPeriod::FiveHour,
                1 => BucketPeriod::Week,
                _ => BucketPeriod::Month,
            };
            let mut samples = Vec::with_capacity(count);
            for i in 0..count {
                let from = u64::try_from(i).expect("idx") * 1_000;
                let to = from + rng.gen_range_u64(1, 900);
                let moved_bp = u32::try_from(
                    rng.gen_range_u64(u64::from(quantum.min_movement_bp()), u64::from(BP_SCALE)),
                )
                .expect("moved_bp");
                let lo = rng.gen_range_u64(1_000, 200_000_000);
                let hi = lo.saturating_add(rng.gen_range_u64(0, lo / 3));
                let mid = rng.gen_range_u64(lo, hi);
                let censored = rng.next_u64() % 5 == 0;
                samples.push(make_sample(from, to, moved_bp, lo, mid, hi, censored));
            }
            let est = compute_frontier(&samples, quantum, prior, period, 20_000);
            assert!(est.route_capacity_micros >= MIN_CAPACITY_MICROS);
            assert!(est.route_capacity_micros <= MAX_CAPACITY_MICROS);
            if est.inconsistent_bounds {
                inverted_seen += 1;
                let l = est.lower_micros.expect("l present on inversion");
                assert_eq!(est.status, CalibrationStatus::Estimating);
                assert_eq!(est.upper_micros, None);
                assert_eq!(est.size_micros, Some(l.max(prior)));
            } else if let (Some(l), Some(h)) = (est.lower_micros, est.upper_micros) {
                assert!(l <= h);
                let size = est.size_micros.expect("size present");
                assert!((l..=h).contains(&size));
            }
        }
        assert!(
            inverted_seen > 50,
            "torture suite must hit inverted TH-13 paths, got {inverted_seen}"
        );
    }

    #[test]
    fn prop_07_08_continuous_load_and_six_hour_per_account_cap() {
        // --- Part 1 (prop_07): Continuous overlapping load with zero quiescent moments ---
        let key_a = bucket_key(
            "claude-code",
            Some("acct-a"),
            BucketPeriod::FiveHour,
            BucketScope::All,
        );
        let key_b = bucket_key(
            "claude-code",
            Some("acct-b"),
            BucketPeriod::FiveHour,
            BucketScope::All,
        );
        let model = Name::of("claude-opus-5-5");
        let true_cap = 100_000_000_u64; // $100
        let resets_at = Some(50_000);

        let mut ledger = LedgerView::default();
        let mut sampler_a = BucketSampler::new();
        let mut cumulative_burn = 0_u64;

        // Initial idle reading at t = 0.
        sampler_a.ingest_reading(
            &key_a,
            ReadingInput {
                obs_time: 0,
                received_at: 0,
                as_of_present: true,
                used_bp: 0,
                resets_at: None,
            },
            &ledger,
            0,
        );

        // Overlapping grants: grant k runs [k*1000 + 100, k*1000 + 500],
        // while grant k+1 ALREADY opens at k*1000 + 450 before grant k closes!
        // Readings arrive at t = 1_000, 2_000, 3_000, 4_000 (while next grant is open).
        // Never once is ledger.open empty after t = 100!
        ledger.open.push(OpenGrantView {
            seq: 1,
            agent: "claude-code".to_owned(),
            pool_sha256: Some("acct-a".to_owned()),
            model: model.clone(),
            grant_at: 100,
            expected_micros: Some(15_000_000),
        });

        for k in 0_u64..4 {
            let base = k * 1_000;
            // Open next grant BEFORE closing current grant so ledger.open is never empty.
            let next_seq = k + 2;
            let next_start = base + 1_100;
            let overlap_open = OpenGrantView {
                seq: next_seq * 10,
                agent: "claude-code".to_owned(),
                pool_sha256: Some("acct-a".to_owned()),
                model: model.clone(),
                grant_at: next_start,
                expected_micros: Some(15_000_000),
            };
            ledger.open.push(overlap_open);

            let burn = 15_000_000_u64; // $15 => 15% of $100
            cumulative_burn += burn;

            // Reading at base + 1_000 arrives while cur_open (grant_at = base + 100) is still open:
            // horizon blocks immediate emission, buffering the reading.
            let read_at = base + 1_000;
            let bp = quantize_bp(
                u128::from(cumulative_burn),
                true_cap,
                WindowQuantum::WholePercent.step_bp(),
                QuantMode::Floor,
            );
            let deferred = sampler_a.ingest_reading(
                &key_a,
                ReadingInput {
                    obs_time: read_at,
                    received_at: read_at,
                    as_of_present: true,
                    used_bp: bp,
                    resets_at,
                },
                &ledger,
                read_at,
            );
            assert!(
                deferred.is_empty(),
                "reading must stay buffered while earlier grant is open"
            );

            // Close cur_open while overlap_open remains open (continuous load: never quiescent).
            let cur_open = ledger.open.remove(0);
            assert!(!ledger.open.is_empty(), "continuous load: never quiescent");
            ledger.closed.push(ClosedGrantView {
                seq: cur_open.seq,
                agent: cur_open.agent,
                pool_sha256: cur_open.pool_sha256,
                model: cur_open.model,
                grant_at: cur_open.grant_at,
                closed_at: base + 500,
                expected_micros: cur_open.expected_micros,
                evidence: BurnEvidence::Complete(burn),
                outcome: Outcome::Held,
            });

            // Now horizon advances to next_start (base + 1_100) > read_at, harvesting the buffered reading!
            let harvested = sampler_a.harvest_samples(&key_a, &ledger, next_start + 50);
            assert_eq!(harvested.len(), 1);
        }

        let samples_a = sampler_a.samples_vec();
        assert!(
            samples_a.len() >= 3,
            "continuous-load sampler must emit >= 3 samples without quiescence, got {}",
            samples_a.len()
        );
        let est_a = compute_frontier(
            &samples_a,
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            5_000,
        );
        assert_eq!(est_a.status, CalibrationStatus::Consistent);
        assert_eq!(est_a.size_micros, Some(true_cap));

        // --- Part 2 (prop_08): 6-hour per-account cap & cross-account isolation ---
        let mut cap_ledger = LedgerView::default();
        // Wedged open grant on Account A starting at t = 1_000, never closes.
        cap_ledger.open.push(OpenGrantView {
            seq: 1,
            agent: "claude-code".to_owned(),
            pool_sha256: Some("acct-a".to_owned()),
            model: model.clone(),
            grant_at: 1_000,
            expected_micros: Some(5_000_000),
        });
        // Closed grant on Account A at [1_100, 1_400] for $15.
        cap_ledger.closed.push(ClosedGrantView {
            seq: 2,
            agent: "claude-code".to_owned(),
            pool_sha256: Some("acct-a".to_owned()),
            model: model.clone(),
            grant_at: 1_100,
            closed_at: 1_400,
            expected_micros: None,
            evidence: BurnEvidence::Complete(15_000_000),
            outcome: Outcome::Held,
        });
        // Closed grant on Account B at [1_100, 1_400] for $15.
        cap_ledger.closed.push(ClosedGrantView {
            seq: 3,
            agent: "claude-code".to_owned(),
            pool_sha256: Some("acct-b".to_owned()),
            model: model.clone(),
            grant_at: 1_100,
            closed_at: 1_400,
            expected_micros: None,
            evidence: BurnEvidence::Complete(15_000_000),
            outcome: Outcome::Held,
        });

        let mut samp_a = BucketSampler::new();
        let mut samp_b = BucketSampler::new();
        for (samp, k) in [(&mut samp_a, &key_a), (&mut samp_b, &key_b)] {
            samp.ingest_reading(
                k,
                ReadingInput {
                    obs_time: 500,
                    received_at: 500,
                    as_of_present: true,
                    used_bp: 0,
                    resets_at: None,
                },
                &cap_ledger,
                500,
            );
            samp.ingest_reading(
                k,
                ReadingInput {
                    obs_time: 2_000,
                    received_at: 2_000,
                    as_of_present: true,
                    used_bp: 1_500,
                    resets_at: Some(19_000),
                },
                &cap_ledger,
                2_000,
            );
        }

        // Before 6h cap (now = 1_000 + 21_599):
        // Account A is blocked; Account B is completely unblocked and uncensored!
        let before_cap = 1_000 + OPEN_GRANT_CAP_SECS - 1;
        assert_eq!(
            live_open_horizon(&key_a, &cap_ledger, before_cap),
            Some(1_000)
        );
        assert_eq!(live_open_horizon(&key_b, &cap_ledger, before_cap), None);
        assert!(
            samp_a
                .harvest_samples(&key_a, &cap_ledger, before_cap)
                .is_empty()
        );
        assert_eq!(samp_b.samples.len(), 1);
        assert_eq!(samp_b.samples.front().map(|s| s.censored), Some(false));

        // At 6h cap (now = 1_000 + 21_600):
        // Ledger::open is untouched; Account A unblocks and marks the overlapping interval censored!
        let at_cap = 1_000 + OPEN_GRANT_CAP_SECS;
        assert_eq!(live_open_horizon(&key_a, &cap_ledger, at_cap), None);
        let unblocked = samp_a.harvest_samples(&key_a, &cap_ledger, at_cap);
        assert_eq!(
            cap_ledger.open.len(),
            1,
            "LedgerView::open is never mutated"
        );
        assert_eq!(unblocked.len(), 1);
        assert_eq!(
            unblocked.first().map(|s| s.censored),
            Some(true),
            "interval overlapping timed-out open must be censored"
        );

        // After cap_end + SETTLE_LAG_SECS, Account A recovers and emits uncensored samples again!
        let after_cap = at_cap + SETTLE_LAG_SECS + 100;
        samp_a.ingest_reading(
            &key_a,
            ReadingInput {
                obs_time: after_cap,
                received_at: after_cap,
                as_of_present: true,
                used_bp: 0,
                resets_at: None,
            },
            &cap_ledger,
            after_cap,
        );
        cap_ledger.closed.push(ClosedGrantView {
            seq: 4,
            agent: "claude-code".to_owned(),
            pool_sha256: Some("acct-a".to_owned()),
            model,
            grant_at: after_cap + 100,
            closed_at: after_cap + 400,
            expected_micros: None,
            evidence: BurnEvidence::Complete(15_000_000),
            outcome: Outcome::Held,
        });
        let recovered = samp_a.ingest_reading(
            &key_a,
            ReadingInput {
                obs_time: after_cap + 1_000,
                received_at: after_cap + 1_000,
                as_of_present: true,
                used_bp: 1_500,
                resets_at: Some(after_cap + 18_100),
            },
            &cap_ledger,
            after_cap + 1_000,
        );
        assert_eq!(recovered.len(), 1);
        assert_eq!(
            recovered.first().map(|s| s.censored),
            Some(false),
            "intervals strictly after timed-out cap span + settle lag are uncensored"
        );
    }

    #[test]
    fn prop_09_11_yield_adapts_within_two_samples_on_cuts_and_upgrades() {
        let prior = 40_000_000_u64;
        // 0 uncensored -> Y = None, route_capacity = (prior / 2).max(MIN_CAPACITY_MICROS)
        let est0 = compute_frontier(
            &[],
            WindowQuantum::WholePercent,
            prior,
            BucketPeriod::FiveHour,
            10_000,
        );
        assert_eq!(est0.recent_yield_micros, None);
        assert_eq!(est0.route_capacity_micros, 20_000_000);

        // 1 uncensored -> Y = m[0]
        let s1 = [make_sample(
            0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        )];
        let est1 = compute_frontier(
            &s1,
            WindowQuantum::WholePercent,
            prior,
            BucketPeriod::FiveHour,
            2_000,
        );
        assert_eq!(est1.recent_yield_micros, Some(100_000_000));

        // 2 uncensored -> Y = min(m[0], m[1])
        let s2 = [
            make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
            make_sample(
                1_000, 2_000, 2_000, 14_000_000, 14_000_000, 14_000_000, false,
            ),
        ];
        let est2 = compute_frontier(
            &s2,
            WindowQuantum::WholePercent,
            prior,
            BucketPeriod::FiveHour,
            3_000,
        );
        assert_eq!(est2.recent_yield_micros, Some(70_000_000));

        // Cut scenario ($100 -> $50): adapts within 2 samples!
        let mut cut_samples = vec![
            make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
            make_sample(
                1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
            make_sample(
                2_000, 3_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
        ];
        let pre_cut = compute_frontier(
            &cut_samples,
            WindowQuantum::WholePercent,
            prior,
            BucketPeriod::FiveHour,
            4_000,
        );
        assert_eq!(pre_cut.recent_yield_micros, Some(100_000_000));
        assert_eq!(pre_cut.route_capacity_micros, 100_000_000);

        // 1st post-cut sample ($50): median3(100, 100, 50) = 100 (resists single glitch)
        cut_samples.push(make_sample(
            3_000, 4_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ));
        let cut1 = compute_frontier(
            &cut_samples,
            WindowQuantum::WholePercent,
            prior,
            BucketPeriod::FiveHour,
            5_000,
        );
        assert_eq!(cut1.recent_yield_micros, Some(100_000_000));

        // 2nd post-cut sample ($50): median3(100, 50, 50) = 50 -> adapted within 2 samples!
        cut_samples.push(make_sample(
            4_000, 5_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ));
        let cut2_5h = compute_frontier(
            &cut_samples,
            WindowQuantum::WholePercent,
            prior,
            BucketPeriod::FiveHour,
            6_000,
        );
        let cut2_wk = compute_frontier(
            &cut_samples,
            WindowQuantum::WholePercent,
            prior,
            BucketPeriod::Week,
            6_000,
        );
        assert_eq!(cut2_5h.recent_yield_micros, Some(50_000_000));
        assert_eq!(cut2_5h.route_capacity_micros, 50_000_000);
        assert_eq!(
            cut2_wk.route_capacity_micros,
            cut2_wk.lower_micros.expect("l").min(50_000_000)
        );

        // Upgrade scenario ($50 -> $100): adapts within 2 samples!
        let mut up_samples = vec![
            make_sample(0, 1_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false),
            make_sample(
                1_000, 2_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
            ),
            make_sample(
                2_000, 3_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
            ),
        ];
        up_samples.push(make_sample(
            3_000, 4_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ));
        let up1 = compute_frontier(
            &up_samples,
            WindowQuantum::WholePercent,
            prior,
            BucketPeriod::FiveHour,
            5_000,
        );
        assert_eq!(up1.recent_yield_micros, Some(50_000_000));

        up_samples.push(make_sample(
            4_000, 5_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ));
        let up2 = compute_frontier(
            &up_samples,
            WindowQuantum::WholePercent,
            prior,
            BucketPeriod::FiveHour,
            6_000,
        );
        assert_eq!(up2.recent_yield_micros, Some(100_000_000));
        assert_eq!(up2.route_capacity_micros, 100_000_000);
    }

    #[test]
    fn prop_10_shadow_cut_detector_24h_span_restoration_and_zero_admission_mutation() {
        let quantum = WindowQuantum::WholePercent;
        let prior = 40_000_000_u64;
        let mut shadow = ShadowTelemetry::new();

        // Pre-cut baseline at $100 (l_full ≈ $95.2M).
        let mut samples = vec![
            make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
            make_sample(
                1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
            make_sample(
                2_000, 3_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
        ];

        // 2 post-cut samples over > 24h -> still < 3 samples, no detection.
        samples.push(make_sample(
            10_000, 11_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ));
        samples.push(make_sample(
            99_000, 100_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ));
        let est_2 = compute_frontier(&samples, quantum, prior, BucketPeriod::FiveHour, 101_000);
        let est_2_before = est_2;
        shadow.observe(&samples, quantum, &est_2, 101_000);
        assert_eq!(est_2, est_2_before);
        assert_eq!(shadow.candidate_cut, None);

        // 3 post-cut samples spanning < 24h (86_399s) -> no detection.
        let short_samples = vec![
            make_sample(0, 1_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false),
            make_sample(
                1_000, 2_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
            ),
            make_sample(
                10_000, 11_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
            ),
            make_sample(
                50_000, 51_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
            ),
            make_sample(
                96_000,
                11_000 + SHADOW_CUT_MIN_SPAN_SECS - 1,
                2_000,
                10_000_000,
                10_000_000,
                10_000_000,
                false,
            ),
        ];
        let est_short = compute_frontier(
            &short_samples,
            quantum,
            prior,
            BucketPeriod::FiveHour,
            100_000,
        );
        shadow.observe(&short_samples, quantum, &est_short, 100_000);
        assert_eq!(
            shadow.candidate_cut, None,
            "< 24h span must not detect a cut"
        );

        // 3rd post-cut sample crossing 24h span -> CandidateCut detected!
        samples.push(make_sample(
            101_000, 102_000, 2_000, 10_000_000, 10_000_000, 10_000_000, false,
        ));
        let est_cut = compute_frontier(&samples, quantum, prior, BucketPeriod::FiveHour, 103_000);
        let est_cut_snapshot = est_cut;
        shadow.observe(&samples, quantum, &est_cut, 103_000);
        assert_eq!(
            est_cut, est_cut_snapshot,
            "shadow telemetry never mutates BucketEstimate"
        );
        let cut = shadow
            .candidate_cut
            .as_ref()
            .expect("candidate cut detected");
        assert_eq!(cut.sample_count, 3);
        assert_eq!(cut.clean_streak, 0);
        assert_eq!(shadow.cut_detections, 1);
        assert!(
            u128::from(cut.h_run_micros) * AGREEMENT_NUM
                < u128::from(cut.l_full_micros) * AGREEMENT_DEN
        );

        // Idempotent re-observation does not double-count detections.
        shadow.observe(&samples, quantum, &est_cut, 103_000);
        assert_eq!(shadow.cut_detections, 1);

        // 1 clean sample -> cut stays active with clean_streak == 1.
        samples.push(make_sample(
            105_000, 106_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ));
        let est_r1 = compute_frontier(&samples, quantum, prior, BucketPeriod::FiveHour, 107_000);
        shadow.observe(&samples, quantum, &est_r1, 107_000);
        assert_eq!(
            shadow.candidate_cut.as_ref().map(|c| c.clean_streak),
            Some(1),
            "1 clean sample must not restore yet"
        );
        assert_eq!(shadow.cut_restorations, 0);

        // 2nd consecutive clean sample -> restores candidate_cut to None!
        samples.push(make_sample(
            108_000, 109_000, 2_000, 20_000_000, 20_000_000, 20_000_000, false,
        ));
        let est_r2 = compute_frontier(&samples, quantum, prior, BucketPeriod::FiveHour, 110_000);
        shadow.observe(&samples, quantum, &est_r2, 110_000);
        assert_eq!(shadow.candidate_cut, None, "2 clean samples restore");
        assert_eq!(shadow.cut_restorations, 1);

        // Shadow error ring is bounded to MAX_SHADOW_ERRORS.
        for i in 0..25_u64 {
            shadow.record_error(1_000 + i, 50_000_000, 45_000_000 + i);
        }
        assert_eq!(shadow.errors.len(), MAX_SHADOW_ERRORS);
        assert_eq!(shadow.errors.front().map(|e| e.at), Some(1_009));
        assert_eq!(shadow.errors.back().map(|e| e.at), Some(1_024));
    }

    #[test]
    fn prop_12_epoch_jitter_falling_meter_and_clock_regression_hardening() {
        let key = bucket_key(
            "claude-code",
            None,
            BucketPeriod::FiveHour,
            BucketScope::All,
        );
        let model = Name::of("claude-opus-5-5");
        let mut ledger = LedgerView::default();
        let mut sampler = BucketSampler::new();

        // Clean idle start (0%, resets_at = None) -> epoch 0.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_000,
                received_at: 1_000,
                as_of_present: true,
                used_bp: 0,
                resets_at: None,
            },
            &ledger,
            1_000,
        );
        assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(0));

        // obs_new <= obs_prev (equal and regressed) are dropped.
        for bad_obs in [1_000, 999, 0] {
            sampler.ingest_reading(
                &key,
                ReadingInput {
                    obs_time: bad_obs,
                    received_at: 1_100,
                    as_of_present: true,
                    used_bp: 500,
                    resets_at: Some(19_000),
                },
                &ledger,
                1_100,
            );
        }
        assert_eq!(sampler.readings.len(), 1);

        // as_of dated > CLOCK_AHEAD_MAX_SECS ahead of received_at is dropped; exact 300s accepted.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_501,
                received_at: 1_200,
                as_of_present: true,
                used_bp: 500,
                resets_at: Some(19_000),
            },
            &ledger,
            1_200,
        );
        assert_eq!(sampler.readings.len(), 1);

        // Clean idle -> active transition keeps epoch 0!
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_500,
                received_at: 1_200,
                as_of_present: true,
                used_bp: 1_000,
                resets_at: Some(19_000),
            },
            &ledger,
            1_200,
        );
        assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(0));

        // Reset jitter <= 120s keeps epoch 0.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_600,
                received_at: 1_600,
                as_of_present: true,
                used_bp: 1_200,
                resets_at: Some(19_120),
            },
            &ledger,
            1_600,
        );
        assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(0));

        // Reset jitter == 121s starts epoch 1.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_700,
                received_at: 1_700,
                as_of_present: true,
                used_bp: 1_400,
                resets_at: Some(19_241),
            },
            &ledger,
            1_700,
        );
        assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(1));

        // Falling meter ALWAYS starts a new epoch even with identical resets_at.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_800,
                received_at: 1_800,
                as_of_present: true,
                used_bp: 1_300,
                resets_at: Some(19_241),
            },
            &ledger,
            1_800,
        );
        assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(2));

        // Disappearing resets_at starts a new epoch.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 1_900,
                received_at: 1_900,
                as_of_present: true,
                used_bp: 1_300,
                resets_at: None,
            },
            &ledger,
            1_900,
        );
        assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(3));

        // Non-idle (used_bp > 0, resets_at = None) -> Some(r) is NOT a clean idle transition.
        sampler.ingest_reading(
            &key,
            ReadingInput {
                obs_time: 2_000,
                received_at: 2_000,
                as_of_present: true,
                used_bp: 1_500,
                resets_at: Some(20_000),
            },
            &ledger,
            2_000,
        );
        assert_eq!(sampler.readings.back().map(|r| r.epoch), Some(4));

        // Zero-duration and reversed-clock grants in interval_burn never divide by zero or panic.
        ledger.closed.push(ClosedGrantView {
            seq: 1,
            agent: "claude-code".to_owned(),
            pool_sha256: None,
            model: model.clone(),
            grant_at: 1_200,
            closed_at: 1_200, // zero duration inside [1_000, 1_700]
            expected_micros: None,
            evidence: BurnEvidence::Complete(4_000_000),
            outcome: Outcome::Held,
        });
        ledger.closed.push(ClosedGrantView {
            seq: 2,
            agent: "claude-code".to_owned(),
            pool_sha256: None,
            model: model.clone(),
            grant_at: 1_850,
            closed_at: 1_850, // zero duration in (t2 - Λ, t2]
            expected_micros: None,
            evidence: BurnEvidence::Complete(2_000_000),
            outcome: Outcome::Held,
        });
        ledger.closed.push(ClosedGrantView {
            seq: 3,
            agent: "claude-code".to_owned(),
            pool_sha256: None,
            model,
            grant_at: 1_500,
            closed_at: 1_300, // reversed clock (closed_at < grant_at)
            expected_micros: None,
            evidence: BurnEvidence::Complete(1_000_000),
            outcome: Outcome::Held,
        });
        let burn = interval_burn(&key, 1_000, 2_000, &ledger, 2_000).expect("valid interval burn");
        assert_eq!(burn.lo_micros, 4_000_000, "reversed clock never adds to lo");
        assert_eq!(burn.mid_micros, 7_000_000);
        assert_eq!(burn.hi_micros, 7_000_000);
        assert!(burn.lo_micros <= burn.mid_micros && burn.mid_micros <= burn.hi_micros);
    }

    #[test]
    fn shipped_priors_t3_ratio_chain_and_five_percent_stability_gate() {
        // Shipped priors stay in domain bounds and obey 8x 5h-to-week ratio.
        for (agent, scope) in [
            ("claude-code", BucketScope::All),
            ("codex", BucketScope::All),
            ("antigravity", BucketScope::Gemini),
            ("antigravity", BucketScope::Model(ModelScope::ThirdParty)),
        ] {
            let p5 = shipped_prior_micros(agent, BucketPeriod::FiveHour, scope);
            let pw = shipped_prior_micros(agent, BucketPeriod::Week, scope);
            assert!((MIN_CAPACITY_MICROS..=MAX_CAPACITY_MICROS).contains(&p5));
            assert!((MIN_CAPACITY_MICROS..=MAX_CAPACITY_MICROS).contains(&pw));
            assert_eq!(pw, p5 * DEFAULT_WEEK_TO_5H_RATIO_MILLIS / 1_000);
        }

        // T3 aligned ratio pairs: validation, capping at 12, and outlier-resistant median.
        let mut pairs = VecDeque::new();
        assert_eq!(
            record_ratio_pair(&mut pairs, 0, 1_000, 700, 100, WindowQuantum::WholePercent),
            None,
            "5h movement below Δp_min rejected"
        );
        assert_eq!(
            record_ratio_pair(&mut pairs, 0, 1_000, 800, 900, WindowQuantum::WholePercent),
            None,
            "ratio < MIN_RATIO_MILLIS rejected"
        );
        assert_eq!(
            record_ratio_pair(&mut pairs, 0, 1_000, 10_000, 1, WindowQuantum::Hundredth),
            None,
            "ratio > MAX_RATIO_MILLIS rejected"
        );

        for i in 0..15_u64 {
            let from = i * 1_000;
            let to = from + 500;
            // Alternating 10x and 10x with one extreme 50x pair early (evicted) and one retained.
            let (m5, mw) = if i == 14 { (5_000, 100) } else { (2_000, 200) };
            let rec = record_ratio_pair(&mut pairs, from, to, m5, mw, WindowQuantum::WholePercent);
            assert!(rec.is_some());
        }
        assert_eq!(pairs.len(), MAX_RATIO_PAIRS_PER_ACCOUNT);
        let pairs_slice: Vec<RatioPair> = pairs.iter().copied().collect();
        assert_eq!(
            effective_ratio_millis(&pairs_slice, 20_000),
            Some(10_000),
            "median resists single 50x outlier"
        );

        // 4-step weekly C0 chain:
        let est_5h_prior = compute_frontier(
            &[],
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            20_000,
        );
        let est_5h_measured = compute_frontier(
            &[
                make_sample(0, 1_000, 2_000, 12_000_000, 12_000_000, 12_000_000, false),
                make_sample(
                    1_000, 2_000, 2_000, 12_000_000, 12_000_000, 12_000_000, false,
                ),
                make_sample(
                    2_000, 3_000, 2_000, 12_000_000, 12_000_000, 12_000_000, false,
                ),
            ],
            WindowQuantum::WholePercent,
            40_000_000,
            BucketPeriod::FiveHour,
            20_000,
        );
        assert_eq!(est_5h_measured.size_micros, Some(60_000_000));

        // Step 1: measured 5h ($60) * measured T3 ratio (10x) = $600
        assert_eq!(
            weekly_prior_micros(
                "claude-code",
                BucketScope::All,
                Some(&est_5h_measured),
                &pairs_slice,
                20_000
            ),
            (600_000_000, WeeklyPriorStep::Measured5hAndMeasuredRatio)
        );
        // Step 2: measured 5h ($60) * default 8x = $480
        assert_eq!(
            weekly_prior_micros(
                "claude-code",
                BucketScope::All,
                Some(&est_5h_measured),
                &[],
                20_000
            ),
            (480_000_000, WeeklyPriorStep::Measured5hAndDefaultRatio)
        );
        // Step 3: shipped 5h ($40) * measured T3 ratio (10x) = $400
        assert_eq!(
            weekly_prior_micros(
                "claude-code",
                BucketScope::All,
                Some(&est_5h_prior),
                &pairs_slice,
                20_000
            ),
            (400_000_000, WeeklyPriorStep::Shipped5hAndMeasuredRatio)
        );
        // Step 4: shipped weekly prior ($320)
        assert_eq!(
            weekly_prior_micros("claude-code", BucketScope::All, None, &[], 20_000),
            (320_000_000, WeeklyPriorStep::ShippedWeeklyPrior)
        );

        // > 5% integer stability gate
        assert_eq!(maybe_republish_weight(None, 100_000_000), Some(100_000_000));
        assert_eq!(maybe_republish_weight(Some(100_000_000), 105_000_000), None);
        assert_eq!(
            maybe_republish_weight(Some(100_000_000), 105_000_001),
            Some(105_000_001)
        );
        assert_eq!(maybe_republish_weight(Some(100_000_000), 95_000_000), None);
        assert_eq!(
            maybe_republish_weight(Some(100_000_000), 94_999_999),
            Some(94_999_999)
        );
        assert_eq!(maybe_republish_weight(Some(0), 0), None);
        assert_eq!(maybe_republish_weight(Some(0), 1), Some(1));
    }

    #[test]
    fn capability_breadth_ranks_narrower_hosted_3p_below_full_claude() {
        let agy_3p = capability_breadth("antigravity", &Name::of("claude-opus-5-5"));
        let agy_3p_high = capability_breadth("antigravity", &Name::of("claude-opus-5-5-high"));
        let agy_3p_digest = capability_breadth(
            "antigravity",
            &Name::from_sha256(&Name::of("claude-sonnet-5-5").sha256()).expect("sha256"),
        );
        let agy_gem = capability_breadth("antigravity", &Name::of("gemini-4-neon"));
        let agy_gem_xhigh = capability_breadth("antigravity", &Name::of("gemini-4-neon-xhigh"));
        let codex = capability_breadth("codex", &Name::of("gpt-6-astra"));
        let copilot = capability_breadth("copilot", &Name::of("claude-opus-5"));
        let claude = capability_breadth("claude-code", &Name::of("claude-opus-5-5"));
        let unknown_agent = capability_breadth("unknown-agent", &Name::of("claude-opus-5-5"));
        let unknown_agy = capability_breadth("antigravity", &Name::of("unknown-model"));

        assert_eq!(agy_3p, 6);
        assert_eq!(agy_3p_high, 6);
        assert_eq!(agy_3p_digest, 6);
        assert_eq!(agy_gem, 11);
        assert_eq!(agy_gem_xhigh, 11);
        assert_eq!(codex, 20);
        assert_eq!(copilot, 25);
        assert_eq!(claude, 40);
        assert_eq!(unknown_agent, u32::MAX);
        assert_eq!(unknown_agy, u32::MAX);

        assert!(agy_3p < agy_gem);
        assert!(agy_gem < codex);
        assert!(codex < copilot);
        assert!(copilot < claude);
        assert!(claude < unknown_agent);
    }
}
