#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use crate::events::{AttemptRecord, Event, PoolExhausted, ReviewPassOutcome, ReviewRecord};
use crate::ladder::{AttemptFailure, FailureKind, FailureOrigin};
use crate::topology::events::TopologyEvent;
use crate::util::terminal::TerminalLines;

pub mod calibrate;
pub mod evidence;
pub mod handler;
pub mod machine;
pub mod protocol;
pub mod usage;

pub use self::machine::{Gathered, Scope};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolKind {
    SubscriptionWindow,
    Credits,
    RequestPool,
    ApiKey,
    Unmetered,
}

impl PoolKind {
    pub const ACCEPTED: [&'static str; 5] = [
        "subscription-window",
        "credits",
        "request-pool",
        "api-key",
        "unmetered",
    ];

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "subscription-window" => Some(Self::SubscriptionWindow),
            "credits" => Some(Self::Credits),
            "request-pool" => Some(Self::RequestPool),
            "api-key" => Some(Self::ApiKey),
            "unmetered" => Some(Self::Unmetered),
            _ => None,
        }
    }
}

impl fmt::Display for PoolKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SubscriptionWindow => "subscription-window",
            Self::Credits => "credits",
            Self::RequestPool => "request-pool",
            Self::ApiKey => "api-key",
            Self::Unmetered => "unmetered",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    ProviderEndpoint,
    LocalLogs,
    SelfMetered,
    Signals,
}

impl Source {
    pub const ACCEPTED: [&'static str; 4] = ["signals", "self", "local-logs", "provider-endpoint"];

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "signals" => Some(Self::Signals),
            "self" => Some(Self::SelfMetered),
            "local-logs" => Some(Self::LocalLogs),
            "provider-endpoint" => Some(Self::ProviderEndpoint),
            _ => None,
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Signals => "signals",
            Self::SelfMetered => "self",
            Self::LocalLogs => "local-logs",
            Self::ProviderEndpoint => "provider-endpoint",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Allowance {
    Auto,
    Units(f64),
}

impl fmt::Display for Allowance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Units(units) => write!(f, "{units}"),
        }
    }
}

pub const DEFAULT_SAFETY_MARGIN: f64 = 0.15;
pub const DEFAULT_RESERVE: f64 = 0.20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageProvider {
    AnthropicCost,
    OpenaiCost,
    GithubAiCredits,
    GithubPremiumRequests,
}

impl UsageProvider {
    pub const ALL: [Self; 4] = [
        Self::AnthropicCost,
        Self::OpenaiCost,
        Self::GithubAiCredits,
        Self::GithubPremiumRequests,
    ];

    pub const ACCEPTED: [&'static str; 4] = [
        "anthropic-cost",
        "openai-cost",
        "github-ai-credits",
        "github-premium-requests",
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.to_string() == s)
    }

    pub const fn needs_account(self) -> bool {
        match self {
            Self::AnthropicCost | Self::OpenaiCost => false,
            Self::GithubAiCredits | Self::GithubPremiumRequests => true,
        }
    }
}

impl fmt::Display for UsageProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AnthropicCost => "anthropic-cost",
            Self::OpenaiCost => "openai-cost",
            Self::GithubAiCredits => "github-ai-credits",
            Self::GithubPremiumRequests => "github-premium-requests",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSource {
    pub provider: UsageProvider,
    pub token_env: Option<String>,
    pub account: Option<String>,
}

pub const MAX_USAGE_KEY_CHARS: usize = 128;

pub const MAX_TOKEN_ENV_CHARS: usize = 64;

const CREDENTIAL_PREFIXES: [&str; 9] = [
    "github_pat_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "sk-",
    "sk-ant-",
    "xoxb-",
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UsageKeyDefect {
    #[error(
        "sets `{}` and no `usage_provider`, so nothing would ever be asked with it — name the \
         provider (one of: {}), or remove the key",
        .stray.join("` and `"),
        UsageProvider::ACCEPTED.join(", ")
    )]
    NoProvider { stray: Vec<&'static str> },
    #[error(
        "`usage_provider = \"{written}\"` is not recognized (accepted: {})",
        UsageProvider::ACCEPTED.join(", ")
    )]
    UnknownProvider { written: String },
    #[error(
        "`usage_token_env` must be the NAME of an environment variable that holds the \
         credential — letters, digits and underscores, not starting with a digit, at most \
         {MAX_TOKEN_ENV_CHARS} characters. What is written there is not a name, and it is not \
         repeated here in case it is the credential itself; a credential never belongs in this \
         file"
    )]
    TokenEnvNotAName,
    #[error(
        "`usage_token_env` must be the NAME of an environment variable that holds the \
         credential, and what is written there has the shape of a credential instead: it starts \
         with a prefix providers give their tokens (`{}`) or is longer than \
         {MAX_TOKEN_ENV_CHARS} characters. It is not repeated here; a credential never belongs \
         in this file — put it in an environment variable and write that variable's name",
        CREDENTIAL_PREFIXES.join("`, `")
    )]
    TokenEnvLooksLikeACredential,
    #[error(
        "`usage_account` must be an account name as the provider writes it — letters, digits, \
         `.`, `_` and `-`, not starting with `.` or `-`, at most {MAX_USAGE_KEY_CHARS} \
         characters — because it is placed in the request's address"
    )]
    AccountNotAName,
}

impl UsageSource {
    pub fn from_keys(
        provider: Option<&str>,
        token_env: Option<&str>,
        account: Option<&str>,
    ) -> Result<Option<Self>, UsageKeyDefect> {
        let Some(written) = provider else {
            let stray: Vec<&'static str> = [
                ("usage_token_env", token_env.is_some()),
                ("usage_account", account.is_some()),
            ]
            .into_iter()
            .filter_map(|(key, present)| present.then_some(key))
            .collect();
            return if stray.is_empty() {
                Ok(None)
            } else {
                Err(UsageKeyDefect::NoProvider { stray })
            };
        };
        let provider =
            UsageProvider::parse(written).ok_or_else(|| UsageKeyDefect::UnknownProvider {
                written: written.to_owned(),
            })?;
        if token_env.is_some_and(|name| !names_an_environment_variable(name)) {
            return Err(UsageKeyDefect::TokenEnvNotAName);
        }
        if token_env.is_some_and(looks_like_a_credential) {
            return Err(UsageKeyDefect::TokenEnvLooksLikeACredential);
        }
        if account.is_some_and(|name| !names_an_account(name)) {
            return Err(UsageKeyDefect::AccountNotAName);
        }
        Ok(Some(Self {
            provider,
            token_env: token_env.map(str::to_owned),
            account: account.map(str::to_owned),
        }))
    }

    pub fn gaps(&self) -> Vec<String> {
        let provider = self.provider;
        let mut gaps = Vec::new();
        if self.token_env.is_none() {
            gaps.push(format!(
                "names `usage_provider = \"{provider}\"` and no `usage_token_env`, so `upstroke \
                 capacity --refresh` has no credential to ask it with and will skip this pool"
            ));
        }
        match (&self.account, provider.needs_account()) {
            (None, true) => gaps.push(format!(
                "names `usage_provider = \"{provider}\"`, which reports per account, and no \
                 `usage_account`, so `upstroke capacity --refresh` will skip this pool"
            )),
            (Some(_), false) => gaps.push(format!(
                "sets `usage_account`, which `usage_provider = \"{provider}\"` does not read \
                 (ignored)"
            )),
            (Some(_), true) | (None, false) => {}
        }
        gaps
    }
}

pub fn names_an_environment_variable(text: &str) -> bool {
    let mut characters = text.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
        && text.len() <= MAX_USAGE_KEY_CHARS
}

fn looks_like_a_credential(text: &str) -> bool {
    CREDENTIAL_PREFIXES
        .into_iter()
        .any(|prefix| text.starts_with(prefix))
        || text.chars().count() > MAX_TOKEN_ENV_CHARS
}

pub fn names_an_account(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_USAGE_KEY_CHARS
        && text.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
        && !text.starts_with(['.', '-'])
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pool {
    pub name: String,
    pub kind: PoolKind,
    pub agent: String,
    pub window: Option<Duration>,
    pub weekly: bool,
    pub sources: Vec<Source>,
    pub safety_margin: f64,
    pub reserve: f64,
    pub monthly_allowance: Allowance,
    pub endpoint: Option<String>,
    pub profile: Option<String>,
    pub usage: Option<UsageSource>,
    pub usable: bool,
}

impl Pool {
    pub fn discovered(name: &str, kind: PoolKind, agent: &str, sources: Vec<Source>) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            agent: agent.to_owned(),
            window: (kind == PoolKind::SubscriptionWindow).then(|| Duration::from_secs(5 * 3600)),
            weekly: kind == PoolKind::SubscriptionWindow,
            sources,
            safety_margin: DEFAULT_SAFETY_MARGIN,
            reserve: DEFAULT_RESERVE,
            monthly_allowance: Allowance::Auto,
            endpoint: None,
            profile: None,
            usage: None,
            usable: true,
        }
    }

    pub fn describe(&self) -> String {
        let mut line = format!("{} [{}] agent={}", self.name, self.kind, self.agent);
        if let Some(window) = self.window {
            line.push_str(&format!(" window={}", render_duration(window)));
        }
        if self.weekly {
            line.push_str(" +weekly");
        }
        if let Some(profile) = &self.profile {
            line.push_str(&format!(" profile={profile}"));
        }
        if let Some(endpoint) = &self.endpoint {
            line.push_str(&format!(" endpoint={endpoint}"));
        }
        if let Some(usage) = &self.usage {
            line.push_str(&format!(" usage={}", usage.provider));
        }
        line.push_str(&format!(
            " margin={:.2} reserve={:.2}",
            self.safety_margin, self.reserve
        ));
        if !self.usable {
            line.push_str(" (no adapter in this build)");
        }
        line
    }
}

pub fn pool_for<'a>(agent: &str, pools: &'a [Pool]) -> Option<&'a Pool> {
    pools.iter().find(|pool| pool.agent == agent)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spend {
    pub usd: Option<f64>,
    pub attempts: u32,
    pub unpriced: u32,
}

impl Spend {
    fn add(&mut self, cost: Option<f64>) {
        self.attempts = self.attempts.saturating_add(1);
        match cost {
            Some(cost) => self.usd = Some(self.usd.unwrap_or(0.0) + cost),
            None => self.unpriced = self.unpriced.saturating_add(1),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Observations {
    pub exhausted: BTreeMap<String, Option<String>>,
    pub self_spend: BTreeMap<String, Spend>,
}

impl Observations {
    pub fn is_empty(&self) -> bool {
        self.exhausted.is_empty() && self.self_spend.is_empty()
    }
}

pub fn observe(events: &[Event]) -> Observations {
    evidence::fold(&evidence::of_legacy(events), 0)
}

pub fn observe_topology(events: &[TopologyEvent]) -> Observations {
    evidence::fold(&evidence::of_topology(events), 0)
}

pub(crate) fn exhausted_pools_of(events: &[TopologyEvent]) -> BTreeMap<String, Option<String>> {
    evidence::exhausted(&evidence::of_topology(events))
}

pub(crate) fn limited_pool(record: &AttemptRecord) -> Option<&String> {
    let failure = record.failure.as_ref()?;
    if failure.kind != FailureKind::RateLimited {
        return None;
    }
    match failure.origin {
        FailureOrigin::Worker => record.pool.as_ref(),
        FailureOrigin::Reviewer => record
            .reviews
            .last()
            .and_then(|review| review.pool.as_ref()),
    }
}

pub(crate) fn retire_served_pools(
    exhausted: &mut BTreeMap<String, Option<String>>,
    record: &AttemptRecord,
) {
    for pool in served_pools(record) {
        exhausted.remove(pool);
    }
}

fn served_pools(record: &AttemptRecord) -> Vec<&String> {
    let worker_served = record.failure.as_ref().is_none_or(|failure| {
        failure.kind != FailureKind::Interrupted
            && !(failure.kind == FailureKind::RateLimited
                && failure.origin == crate::ladder::FailureOrigin::Worker)
    });
    let worker = record.pool.as_ref().filter(|_| worker_served);
    let reviewers = record
        .reviews
        .iter()
        .filter(|review| review.outcome != ReviewPassOutcome::Unavailable)
        .filter_map(|review| review.pool.as_ref());
    worker.into_iter().chain(reviewers).collect()
}

pub(crate) fn pool_exhausted_to_record(
    failure: &AttemptFailure,
    record: &AttemptRecord,
    agent: &str,
    recorded: &BTreeMap<String, Option<String>>,
    now_unix: u64,
) -> Option<PoolExhausted> {
    if failure.kind != FailureKind::RateLimited {
        return None;
    }
    let (pool, agent) = match failure.origin {
        FailureOrigin::Worker => (record.pool.as_ref(), agent),
        FailureOrigin::Reviewer => {
            let review = record.reviews.last()?;
            (review.pool.as_ref(), review.agent.as_str())
        }
    };
    let pool = pool?;
    let reset_at = if agent == crate::agent::claude::ADAPTER_ID {
        failure
            .limit_message()
            .into_iter()
            .chain(std::iter::once(failure.reason.as_str()))
            .find(|text| crate::agent::names_a_quota_limit(text))
            .and_then(|text| crate::agent::reset_at_from_limit_message(text, now_unix))
    } else {
        None
    };
    let already_recorded = recorded
        .get(pool)
        .is_some_and(|known| reset_at.is_none() || *known == reset_at);
    if already_recorded {
        return None;
    }
    Some(PoolExhausted {
        pool: pool.clone(),
        agent: agent.to_owned(),
        reset_at,
        detail: crate::util::head(&failure.reason, 400),
    })
}

pub fn drain_of<'a>(
    records: impl IntoIterator<Item = &'a AttemptRecord>,
) -> BTreeMap<String, Spend> {
    let mut drain = BTreeMap::new();
    for record in records {
        accumulate(&mut drain, record);
    }
    drain
}

fn accumulate(drain: &mut BTreeMap<String, Spend>, record: &AttemptRecord) {
    for (pool, cost) in draws_of(record) {
        drain.entry(pool.clone()).or_default().add(cost);
    }
}

fn draws_of(record: &AttemptRecord) -> impl Iterator<Item = (&String, Option<f64>)> {
    record
        .pool
        .as_ref()
        .map(|pool| (pool, record.cost_usd))
        .into_iter()
        .chain(review_draws(&record.reviews))
}

fn review_draws(reviews: &[ReviewRecord]) -> impl Iterator<Item = (&String, Option<f64>)> {
    reviews
        .iter()
        .filter_map(|review| review.pool.as_ref().map(|pool| (pool, review.cost_usd)))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Remaining {
    Unknown,
    Exhausted,
    AtMost(f64),
    Unmetered,
}

impl fmt::Display for Remaining {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown => f.write_str("unknown"),
            Self::Exhausted => f.write_str("exhausted"),
            Self::AtMost(bound) => write!(f, "≤{:.0}%", bound * 100.0),
            Self::Unmetered => f.write_str("unmetered"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    Unknown,
    Assumed,
    Reported,
    SelfMetered,
    Signal,
}

impl fmt::Display for Confidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "unknown",
            Self::Assumed => "assumed",
            Self::Reported => "provider-reported",
            Self::SelfMetered => "self-metered",
            Self::Signal => "signal",
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reported {
    pub remaining: f64,
    pub window: String,
    pub resets_at: Option<String>,
    pub fetched_at: String,
    pub provider: UsageProvider,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Basis {
    #[default]
    Run,
    Repository,
    Machine,
}

impl Basis {
    fn drew(self) -> &'static str {
        match self {
            Self::Run => "this run drew",
            Self::Repository => "this repository's runs drew, this month,",
            Self::Machine => "upstroke on this machine drew, this month,",
        }
    }

    fn unseen(self) -> &'static str {
        match self {
            Self::Run => {
                "this counts only what upstroke spawned in this run, so earlier runs, other \
                 repositories, and your own interactive sessions have all drawn against the same \
                 allowance unseen"
            }
            Self::Repository => {
                "this counts only what upstroke spawned in this repository this calendar month \
                 (UTC), so other repositories, other machines, and your own interactive sessions \
                 have all drawn against the same allowance unseen"
            }
            Self::Machine => {
                "this counts only what upstroke spawned on this machine this calendar month \
                 (UTC), so other machines and your own interactive sessions have drawn against \
                 the same allowance unseen"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoolEstimate {
    pub pool: String,
    pub agent: String,
    pub kind: PoolKind,
    pub profile: Option<String>,
    pub remaining: Remaining,
    pub confidence: Confidence,
    pub reset_at: Option<String>,
    pub self_spend: Option<Spend>,
    pub basis: Basis,
    pub notes: Vec<String>,
}

impl PoolEstimate {
    pub fn describe(&self) -> String {
        let mut line = format!("{}: {} [{}]", self.pool, self.remaining, self.confidence);
        if let Some(reset) = &self.reset_at {
            line.push_str(&format!(" resets {reset}"));
        }
        if let Some(spend) = &self.self_spend {
            let unpriced = if spend.unpriced > 0 { "?" } else { "" };
            let drew = self.basis.drew();
            match spend.usd {
                Some(usd) => line.push_str(&format!(
                    " — {drew} ${usd:.4}{unpriced} over {} attempt(s)",
                    spend.attempts
                )),
                None => line.push_str(&format!(
                    " — {drew} {} attempt(s), none of which reported spend",
                    spend.attempts
                )),
            }
        }
        line
    }
}

pub fn estimate(pools: &[Pool], obs: &Observations) -> Vec<PoolEstimate> {
    pools
        .iter()
        .map(|pool| estimate_one(pool, obs, None, &[], Basis::Run))
        .collect()
}

pub fn estimate_gathered(pools: &[Pool], gathered: &Gathered) -> Vec<PoolEstimate> {
    pools
        .iter()
        .map(|pool| {
            estimate_one(
                pool,
                &gathered.observations,
                gathered.reported.get(&pool.name),
                gathered
                    .report_notes
                    .get(&pool.name)
                    .map_or(&[], Vec::as_slice),
                gathered.basis,
            )
        })
        .collect()
}

fn estimate_one(
    pool: &Pool,
    obs: &Observations,
    reported: Option<&Reported>,
    report_notes: &[String],
    basis: Basis,
) -> PoolEstimate {
    let mut notes = Vec::new();
    let self_spend = obs.self_spend.get(&pool.name).cloned();

    let mut remaining = Remaining::Unknown;
    let mut confidence = Confidence::Unknown;
    let mut reset_at = None;
    let mut take = |candidate: Remaining, rank: Confidence| {
        if rank > confidence {
            remaining = candidate;
            confidence = rank;
            true
        } else {
            false
        }
    };

    if let Some(reset) = obs.exhausted.get(&pool.name) {
        take(Remaining::Exhausted, Confidence::Signal);
        reset_at = reset.clone();
        if reset.is_none() {
            notes.push(
                "the rate-limit signal carried no reset time, so when it comes back is unknown"
                    .to_owned(),
            );
        }
    }

    if pool.kind == PoolKind::Unmetered {
        take(Remaining::Unmetered, Confidence::Assumed);
    }

    if let (Some(spend), Allowance::Units(allowance)) = (&self_spend, pool.monthly_allowance) {
        if allowance > 0.0 {
            if let Some(usd) = spend.usd {
                let raw = 1.0 - (usd / allowance);
                if take(
                    Remaining::AtMost(effective_remaining(raw, pool)),
                    Confidence::SelfMetered,
                ) {
                    notes.push(format!("a ceiling, not a measurement: {}", basis.unseen()));
                    if spend.unpriced > 0 {
                        notes.push(format!(
                            "{} attempt(s) on this pool reported no spend, or only part of it, so \
                             even the draw behind that ceiling is a floor (§13)",
                            spend.unpriced
                        ));
                    }
                }
            }
        }
    }

    if let Some(report) = reported {
        let bound = effective_remaining(report.remaining, pool);
        let said = format!(
            "`{}` reported its {} window at {}",
            report.provider, report.window, report.fetched_at
        );
        match remaining {
            Remaining::Exhausted => notes.push(format!(
                "{said}; a rate-limit signal outranks a provider report, so the signal stands \
                 (§13)"
            )),
            Remaining::Unmetered => {}
            Remaining::AtMost(held) if held <= bound => notes.push(format!(
                "{said} at ≤{:.0}%, which is not below the self-metered ceiling; a provider \
                 report only ever lowers an estimate, so the self-metered ceiling stands (§13)",
                bound * 100.0
            )),
            Remaining::AtMost(_) | Remaining::Unknown => {
                remaining = Remaining::AtMost(bound);
                confidence = Confidence::Reported;
                reset_at = report.resets_at.clone();
                notes.push(format!(
                    "{said}; a ceiling, not a measurement: whatever has drawn on the pool since \
                     then has only lowered it, and a provider endpoint can change or fail \
                     without notice (§13)"
                ));
            }
        }
    }
    notes.extend(report_notes.iter().cloned());

    if confidence == Confidence::Unknown {
        notes.push(
            "nothing has measured this pool, so what is left is unknown — not full (§13)"
                .to_owned(),
        );
    }

    let unread: Vec<String> = pool
        .sources
        .iter()
        .filter(|source| match source {
            Source::Signals | Source::SelfMetered => false,
            Source::LocalLogs => true,
            Source::ProviderEndpoint => pool.usage.is_none(),
        })
        .map(ToString::to_string)
        .collect();
    if !unread.is_empty() {
        notes.push(format!(
            "source(s) {} are parsed but not read, so usage they would see — including your own \
             interactive sessions — is not in this figure{}",
            unread.join(", "),
            if pool.usage.is_none() && pool.sources.contains(&Source::ProviderEndpoint) {
                "; `provider-endpoint` is read once the pool names a `usage_provider` (§17)"
            } else {
                ""
            }
        ));
    }
    if !pool.usable {
        notes.push(format!(
            "no adapter for agent `{}` in this build, so this engine can never draw from it",
            pool.agent
        ));
    }

    PoolEstimate {
        pool: pool.name.clone(),
        agent: pool.agent.clone(),
        kind: pool.kind,
        profile: pool.profile.clone(),
        remaining,
        confidence,
        reset_at,
        self_spend,
        basis,
        notes,
    }
}

pub fn effective_remaining(raw: f64, pool: &Pool) -> f64 {
    if !raw.is_finite() {
        return 0.0;
    }
    let discounted = raw.clamp(0.0, 1.0) * (1.0 - pool.safety_margin) - pool.reserve;
    discounted.clamp(0.0, 1.0)
}

pub fn parse_duration(raw: &str) -> Option<Duration> {
    let text = raw.trim();
    let (digits, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let value: u64 = digits.trim().parse().ok()?;
    let seconds = match unit {
        "s" | "S" => 1,
        "m" | "M" => 60,
        "h" | "H" => 3600,
        "d" | "D" => 86_400,
        _ => return None,
    };
    Some(Duration::from_secs(value.checked_mul(seconds)?))
}

pub fn render_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    for (unit, size) in [("d", 86_400u64), ("h", 3600), ("m", 60)] {
        if seconds >= size && seconds % size == 0 {
            return format!("{}{unit}", seconds / size);
        }
    }
    format!("{seconds}s")
}

pub fn strategy_preview(mode: &str, estimates: &[PoolEstimate]) -> Vec<String> {
    let exhausted: Vec<&str> = estimates
        .iter()
        .filter(|e| e.remaining == Remaining::Exhausted)
        .map(|e| e.pool.as_str())
        .collect();
    let measured = estimates
        .iter()
        .any(|e| e.confidence >= Confidence::Reported);

    let mut lines = Vec::new();
    lines.push(match mode {
        "value-max" => "value-max: prepaid capacity that expires unused has zero marginal cost, \
                        so surplus near a reset would bias default tiers UP (spend-down), bounded \
                        by each task's min/max and the pool reserve"
            .to_owned(),
        "deadline" => "deadline: wall-clock first — throughput within capacity, spilling to API \
                       dollars where a $/hour ceiling justified it"
            .to_owned(),
        _ => "conserve: route down aggressively, escalate only on failure, and defer \
              frontier-hungry tasks toward a window reset when a pool is projected to run dry"
            .to_owned(),
    });
    if !exhausted.is_empty() {
        lines.push(format!(
            "exhausted now: {} — under a capacity-driven binder these would demote or defer \
             (§13); today a rate limit only defers the task that hit it, except that a schema-4 \
             run runs a worker's task again at once on another candidate pool of the same agent \
             it does not hold exhausted (§19)",
            exhausted.join(", ")
        ));
    }
    if !measured {
        lines.push(
            "no pool has a measured estimate yet, so every strategy above would be working from \
             the same absence of evidence"
                .to_owned(),
        );
    }
    lines.push(
        "v0.1 ships the capacity engine read-only (§13): none of the above changes what binds — \
         the binder still picks from the catalog and your pins."
            .to_owned(),
    );
    lines
}

#[derive(Debug, Clone, Default)]
pub struct CapacityOptions {
    pub config_path: Option<std::path::PathBuf>,
    pub pools_path: Option<std::path::PathBuf>,
    pub repo_root: std::path::PathBuf,
    pub scope: Option<Scope>,
    pub now_unix: Option<u64>,
}

#[derive(Debug)]
pub struct CapacityReport {
    pub pools: Vec<Pool>,
    pub estimates: Vec<PoolEstimate>,
    pub agents: Vec<AgentStatus>,
    pub strategy: String,
    pub scope: Scope,
    pub gathered: Gathered,
    pub warnings: Vec<String>,
    pub verbose: bool,
    pub pooled: Option<calibrate::PooledReport>,
}

#[derive(Debug)]
pub struct AgentStatus {
    pub agent: String,
    pub auth: String,
    pub version: Option<String>,
    pub notes: Vec<String>,
}

pub fn report(
    opts: &CapacityOptions,
    adapters: &dyn crate::agent::AdapterSource,
) -> Result<CapacityReport, crate::error::UpstrokeError> {
    let mut warnings = Vec::new();
    let config = crate::config::load_for_report(
        opts.config_path.as_deref(),
        &opts.repo_root,
        opts.pools_path.as_deref(),
        &mut warnings,
    )?;

    let scope = opts.scope.unwrap_or(config.capacity_scope);
    let now_unix = opts.now_unix.unwrap_or_else(crate::util::unix_seconds_now);
    let gathered = machine::gather(
        &machine::GatherOptions {
            scope,
            repo_root: &opts.repo_root,
            machine_dir: config.machine_dir.as_deref(),
            pools: &config.pools,
            now_unix,
        },
        &mut warnings,
    );

    let mut agents: Vec<AgentStatus> = Vec::new();
    for pool in &config.pools {
        if agents.iter().any(|a| a.agent == pool.agent) {
            continue;
        }
        let Some(adapter) = adapters.get(&pool.agent) else {
            agents.push(AgentStatus {
                agent: pool.agent.clone(),
                auth: "no adapter in this build".to_owned(),
                version: None,
                notes: Vec::new(),
            });
            continue;
        };
        let runner = crate::runner::host::HostRunner::new();
        match adapter.probe(&runner).and_then(|caps| {
            adapter
                .discover(&runner, &caps)
                .map(move |discovery| (caps.version, discovery))
        }) {
            Ok((version, discovery)) => {
                let missing = crate::catalog::missing_from(&pool.agent, &discovery.models);
                if !missing.is_empty() {
                    let consequence = if pool.agent == crate::agent::codex::ADAPTER_ID {
                        crate::agent::codex::UNLISTED_MODELS_ARE_REFUSED
                    } else {
                        "Pins and cross-family review may bind to a `--model` value this CLI \
                         rejects — upgrade upstroke or pin a model it lists."
                    };
                    warnings.push(format!(
                        "{} does not advertise catalogued model(s): {}. {consequence}",
                        pool.agent,
                        missing.join(", ")
                    ));
                }
                agents.push(AgentStatus {
                    agent: pool.agent.clone(),
                    auth: discovery.auth.to_string(),
                    version: Some(version),
                    notes: discovery.notes,
                });
            }
            Err(error) => agents.push(AgentStatus {
                agent: pool.agent.clone(),
                auth: format!("could not probe: {error}"),
                version: None,
                notes: Vec::new(),
            }),
        }
    }

    let estimates = estimate_gathered(&config.pools, &gathered);
    let pool_specs: Vec<calibrate::PoolSpec> = config
        .pools
        .iter()
        .zip(&estimates)
        .map(|(pool, estimate)| {
            let held = estimate.remaining == Remaining::Exhausted;
            let reserve_bp = if pool.reserve.is_finite() {
                // Clamping before scaling bounds the rounded integer by BP_SCALE.
                (pool.reserve.clamp(0.0, 1.0) * f64::from(calibrate::BP_SCALE)).round() as u32
            } else {
                calibrate::BP_SCALE
            };
            let (monthly_allowance_micros, monthly_spent_micros) =
                match (pool.kind, pool.monthly_allowance) {
                    (PoolKind::Credits | PoolKind::ApiKey, Allowance::Units(units)) => {
                        let allowance =
                            protocol::UsdMicros::from_usd(units).map(protocol::UsdMicros::get);
                        let spent = allowance.and_then(|cap| {
                            if held {
                                return Some(cap);
                            }
                            let self_usd = estimate
                                .self_spend
                                .as_ref()
                                .and_then(|spend| spend.usd)
                                .filter(|usd| usd.is_finite() && *usd >= 0.0);
                            let reported_usd = gathered
                                .reported
                                .get(&pool.name)
                                .map(|report| units * (1.0 - report.remaining))
                                .filter(|usd| usd.is_finite() && *usd >= 0.0);
                            let spend = match (self_usd, reported_usd) {
                                (Some(local), Some(reported)) => Some(local.max(reported)),
                                (Some(usd), None) | (None, Some(usd)) => Some(usd),
                                (None, None) => None,
                            };
                            spend
                                .and_then(|usd| protocol::UsdMicros::from_usd(usd.min(units)))
                                .map(protocol::UsdMicros::get)
                        });
                        (allowance, spent)
                    }
                    (PoolKind::Credits | PoolKind::ApiKey, Allowance::Auto)
                    | (
                        PoolKind::SubscriptionWindow | PoolKind::RequestPool | PoolKind::Unmetered,
                        _,
                    ) => (None, None),
                };
            calibrate::PoolSpec {
                // The fingerprint input owns its names independently of the report.
                name: pool.name.clone(),
                agent: pool.agent.clone(),
                kind: pool.kind,
                profile: pool.profile.clone(),
                reserve_bp,
                monthly_allowance_micros,
                monthly_spent_micros,
                usable: pool.usable,
                held,
            }
        })
        .collect();
    let serve_dir = config
        .machine_dir
        .as_deref()
        .map(|d| d.join("capacity").join("serve"));
    let pooled =
        calibrate::load_pooled_report(serve_dir.as_deref(), &pool_specs, now_unix, &mut warnings);
    Ok(CapacityReport {
        pools: config.pools,
        estimates,
        agents,
        strategy: config.strategy.mode,
        scope,
        gathered,
        warnings,
        verbose: false,
        pooled,
    })
}

impl CapacityReport {
    pub fn render(&self) -> String {
        let mut out = TerminalLines::default();
        for warning in &self.warnings {
            out.push(format_args!("warning: {warning}"));
        }
        let pooled = self.pooled.as_ref().filter(|p| p.has_live_windows);
        if self.pools.is_empty() && pooled.is_none() {
            out.push(format_args!(
                "no pools connected. Run `upstroke connect` to discover the agent CLIs on this \
                 machine and write ~/.upstroke/pools.toml."
            ));
            return out.into_string();
        }
        for status in &self.agents {
            out.push(format_args!(
                "{} {}: {}",
                status.agent,
                status.version.as_deref().unwrap_or("(version unknown)"),
                status.auth
            ));
            for note in &status.notes {
                out.push(format_args!("  {note}"));
            }
        }
        out.push(format_args!(""));
        if let Some(pooled) = pooled {
            for line in calibrate::render_pooled_summary(pooled, self.verbose).lines() {
                out.push(format_args!("{line}"));
            }
            if self.verbose {
                out.push(format_args!(""));
            }
        }
        if pooled.is_none() || self.verbose {
            for (pool, estimate) in self.pools.iter().zip(&self.estimates) {
                out.push(format_args!("{}", pool.describe()));
                out.push(format_args!("  {}", estimate.describe()));
                for note in &estimate.notes {
                    out.push(format_args!("  - {note}"));
                }
            }
        }
        out.push(format_args!(""));
        out.push(format_args!(
            "scope: {} — {}",
            self.scope,
            self.gathered.describe()
        ));
        out.push(format_args!("strategy: {}", self.strategy));
        for line in strategy_preview(&self.strategy, &self.estimates) {
            out.push(format_args!("  {line}"));
        }
        out.into_string()
    }
}

#[cfg(test)]
pub(crate) mod tests;
