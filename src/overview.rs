//! A read-only snapshot of a repository's runs and a machine's usage pools.
//!
//! Taking a snapshot starts no work and sets no allowance aside; it only reports.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use std::fmt;

use serde::{Serialize, Serializer};

use crate::capacity::PoolKind;
use crate::capacity::calibrate::BP_SCALE;
use crate::util::rfc3339_utc;

mod text;

/// The version of the snapshot's JSON shape.
pub const SCHEMA: u32 = 1;

const PER_PERCENT: u32 = BP_SCALE / 100;

const RUN_ID_LENGTH: usize = 26;

const CROCKFORD: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A moment in whole seconds since the Unix epoch, shown and serialized as RFC 3339 UTC text.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Timestamp(u64);

impl Timestamp {
    /// The moment `seconds` after the Unix epoch.
    pub fn from_unix(seconds: u64) -> Self {
        Self(seconds)
    }

    /// The whole seconds since the Unix epoch.
    pub fn unix(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&rfc3339_utc(self.0))
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// A whole percent from 0 to 100, serialized as a number.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct Percent(u8);

impl Percent {
    /// The share of `basis_points` out of 10,000 that is left, rounded down so that it never
    /// flatters; anything above 10,000 counts as everything.
    pub fn rounded_down(basis_points: u32) -> Self {
        Self::whole(basis_points.min(BP_SCALE) / PER_PERCENT)
    }

    /// The share of `basis_points` out of 10,000 that is used or kept back, rounded up so that it
    /// never flatters; anything above 10,000 counts as everything.
    pub fn rounded_up(basis_points: u32) -> Self {
        Self::whole(basis_points.min(BP_SCALE).div_ceil(PER_PERCENT))
    }

    /// The percent, from 0 to 100.
    pub fn get(self) -> u8 {
        self.0
    }

    fn whole(percent: u32) -> Self {
        Self(u8::try_from(percent).unwrap_or(100))
    }
}

/// A run or question id in the exact shape Upstroke makes, serialized as text.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct Id(String);

impl Id {
    /// A run id: 26 characters of upper-case Crockford base32 whose first is `0` to `7`. Any other
    /// text is `None`, because an id in another shape could hold private words.
    pub fn run(text: &str) -> Option<Self> {
        is_run_id(text).then(|| Self(text.to_owned()))
    }

    /// A question id: `q-` followed by a run id. Any other text is `None`.
    pub fn question(text: &str) -> Option<Self> {
        let run = text.strip_prefix("q-")?;
        is_run_id(run).then(|| Self(text.to_owned()))
    }
}

impl fmt::Display for Id {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

fn is_run_id(text: &str) -> bool {
    // A ULID's 26 characters carry 130 bits for its 128, so the first is at most 7.
    text.len() == RUN_ID_LENGTH
        && matches!(text.chars().next(), Some('0'..='7'))
        && text.chars().all(|digit| CROCKFORD.contains(digit))
}

/// One read-only view of a repository's runs and a machine's usage pools.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Snapshot {
    /// The version of this shape, [`SCHEMA`].
    pub schema: u32,
    /// The version of Upstroke that took the snapshot.
    pub upstroke_version: &'static str,
    /// When the snapshot was taken.
    pub taken_at: Timestamp,
    /// Whether names that can identify an account are shown.
    pub names_shown: bool,
    /// The repository's runs.
    pub queue: Queue,
    /// What is left of the machine's usage allowance.
    pub allowance: Allowance,
    /// The capacity grants that runs hold.
    pub grants: Grants,
    /// How many warnings about settings and usage records were left out, because their text can
    /// hold names and paths.
    pub hidden_warnings: usize,
}

impl Snapshot {
    /// The snapshot as pretty-printed JSON with no trailing newline. Every character outside
    /// ASCII, and U+007F, is written as its `\u` escape, so no console encoding can damage it.
    ///
    /// # Errors
    ///
    /// Returns the serializer's error if the snapshot can't be written as JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self).map(|json| ascii_only(&json))
    }

    /// The snapshot as text for a person to read, with a line feed after every line. It is drawn
    /// from the snapshot alone, and no value in it can add a line or a control character.
    pub fn to_text(&self) -> String {
        text::render(self)
    }
}

/// The repository's runs: it either holds them or says why it doesn't.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Queue {
    /// The runs aren't shown, for the reason given.
    NotAvailable {
        /// Why the runs aren't shown.
        reason: QueueGap,
    },
}

/// Why the repository's runs aren't shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum QueueGap {
    /// There is no runs folder here.
    NoRunsFolder,
    /// The runs folder can't be read.
    RunsFolderUnreadable,
    /// This version doesn't read runs yet.
    NotReadByThisVersion,
}

/// The machine's usage allowance: it either holds what is left or says why it doesn't.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Allowance {
    /// The allowance isn't shown, for the reason given.
    NotAvailable {
        /// Why the allowance isn't shown.
        reason: AllowanceGap,
    },
    /// What is left in each of the machine's pools.
    Read(Pools),
}

/// Why the machine's usage allowance isn't shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum AllowanceGap {
    /// The settings can't be used.
    SettingsRefused,
}

/// The capacity grants that runs hold, or why they aren't shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Grants {
    /// The grants aren't shown, for the reason given.
    NotAvailable {
        /// Why the grants aren't shown.
        reason: GrantsGap,
    },
}

/// Why the capacity grants aren't shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum GrantsGap {
    /// No run asks the capacity handler for a grant yet.
    NoRunAsksYet,
}

/// What is left in each of the machine's pools.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Pools {
    /// One entry per pool set up on this machine.
    pub pools: Vec<Pool>,
    /// What a saved windows document gave, `None` when none was named.
    pub windows_file: Option<WindowsFile>,
}

/// What a saved windows document gave, when one was named.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct WindowsFile {
    /// Which logins the document is taken to come from.
    pub login: Login,
    /// How many of the document's entries match no pool set up here.
    pub unmatched_pools: usize,
}

/// Nothing in the document says which login it came from, so the snapshot says what was assumed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Login {
    /// The document is taken to come from the same logins as the pools set up here.
    AssumedSame,
}

/// What is left in one pool, and the readings behind that figure.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Pool {
    /// The agent, when this version knows it.
    pub agent: Option<&'static str>,
    /// The pool's number among those of the same agent, from 1.
    pub number: usize,
    /// The pool's name, only when names are shown.
    pub name: Option<String>,
    /// How the pool is metered, written as the word its settings use.
    #[serde(serialize_with = "kind_text")]
    pub kind: PoolKind,
    /// The number of the first pool of the same agent that draws on the same account.
    pub same_account_as: Option<usize>,
    /// The share of the pool kept back as its reserve, rounded up.
    pub reserve_percent: Percent,
    /// The pool's safety margin, as a share rounded up.
    pub safety_margin_percent: Percent,
    /// What is left in the pool.
    pub left: Left,
    /// When the limit behind `left` resets, when that is known.
    pub resets_at: Option<Timestamp>,
    /// What `left` was drawn from, when anything was.
    pub source: Option<Source>,
    /// When the figure was measured. It is never filled in from the time it was received, so it
    /// is `None` when no time of measurement is known.
    pub measured_at: Option<Timestamp>,
    /// When the figure reached this machine, when that is known.
    pub received_at: Option<Timestamp>,
    /// The readings of the saved windows document that count for this pool.
    pub windows: Vec<Window>,
    /// The readings of the saved windows document that don't count for this pool.
    pub left_out: Vec<LeftOut>,
}

/// What is left in a pool.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Left {
    /// An upper bound on the share left after the pool's reserve, rounded down. 0 means under 1%.
    AtMost {
        /// The share left, from 0 to 100.
        percent: Percent,
    },
    /// The pool is used up until its limit resets.
    UsedUp,
    /// The pool has no limit.
    NoLimit,
    /// What is left isn't known, for the reason given. No unknown is shown as 0 or 100.
    Unknown {
        /// Why what is left isn't known.
        reason: UnknownReason,
    },
}

/// Where a pool's figure comes from.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Source {
    /// A reading in the saved windows document.
    WindowsFile,
    /// A usage report the provider gave.
    ProviderReport,
    /// The spend this machine recorded.
    OwnSpend,
    /// A limit recorded in a run's log.
    RunLog,
}

/// Why what is left in a pool isn't known.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum UnknownReason {
    /// A limit was recorded, and no reset time recorded with it can be read.
    LimitWithoutReset,
    /// A limit was recorded and its reset has passed, but nothing has shown what is left since.
    LimitResetPassed,
    /// This version can't use the pool's agent.
    AgentNotKnown,
    /// Only some of the account's models were measured.
    OnlyModelsMeasured,
    /// The pool names a usage provider, and no stored report gives a figure.
    NoUsableReport,
    /// Nothing has measured the pool.
    NotMeasured,
    /// A reading of the saved windows document doesn't count, for the reason given. It is
    /// written as that reason's word alone.
    #[serde(untagged)]
    LeftOut(LeftOutReason),
}

/// One reading of a usage window in the saved windows document.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Window {
    /// How long the window lasts.
    pub window: WindowPeriod,
    /// What use the window counts.
    pub covers: Covers,
    /// The share of the window used, rounded up.
    pub used_percent: Percent,
    /// When the window resets, when the document says.
    pub resets_at: Option<Timestamp>,
    /// When the reading was measured, `None` when the document doesn't say.
    pub measured_at: Option<Timestamp>,
    /// When the reading was received.
    pub received_at: Timestamp,
}

/// How long a usage window lasts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum WindowPeriod {
    /// Five hours.
    FiveHour,
    /// A week.
    Week,
}

/// What use a usage window counts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Covers {
    /// Everything the account uses.
    Account,
    /// Gemini models only.
    GeminiModels,
    /// Opus models only.
    OpusModels,
    /// Sonnet models only.
    SonnetModels,
    /// Haiku models only.
    HaikuModels,
    /// Fable models only.
    FableModels,
    /// Third-party models only.
    ThirdPartyModels,
}

/// A reading in the saved document that doesn't count. `window` and `covers` are both missing
/// when the document has no reading for the pool at all.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct LeftOut {
    /// How long the window lasts, when there is a window.
    pub window: Option<WindowPeriod>,
    /// What use the window counts, when there is a window.
    pub covers: Option<Covers>,
    /// Why the reading doesn't count.
    pub reason: LeftOutReason,
}

/// Why a reading in the saved windows document doesn't count.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum LeftOutReason {
    /// The document's entry for the pool wasn't read.
    PoolNotRead,
    /// The document marks the window as unreadable.
    WindowNotRead,
    /// The reading is dated too far ahead of this clock.
    ReadingFromTheFuture,
    /// The reading is too old to count.
    ReadingTooOld,
    /// The window has reset since the reading.
    WindowResetPassed,
    /// The reading can't be used for another reason.
    ReadingNotUsable,
}

fn ascii_only(json: &str) -> String {
    let mut escaped = String::with_capacity(json.len());
    for character in json.chars() {
        // U+007F is ASCII, but it is a control character that a console can act on.
        if character.is_ascii() && character != '\u{7f}' {
            escaped.push(character);
        } else {
            let mut units = [0_u16; 2];
            for unit in character.encode_utf16(&mut units).iter() {
                escaped.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    escaped
}

fn kind_text<S: Serializer>(kind: &PoolKind, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN_REASONS: [(UnknownReason, &str); 6] = [
        (UnknownReason::LimitWithoutReset, "limit-without-reset"),
        (UnknownReason::LimitResetPassed, "limit-reset-passed"),
        (UnknownReason::AgentNotKnown, "agent-not-known"),
        (UnknownReason::OnlyModelsMeasured, "only-models-measured"),
        (UnknownReason::NoUsableReport, "no-usable-report"),
        (UnknownReason::NotMeasured, "not-measured"),
    ];

    const LEFT_OUT_REASONS: [(LeftOutReason, &str); 6] = [
        (LeftOutReason::PoolNotRead, "pool-not-read"),
        (LeftOutReason::WindowNotRead, "window-not-read"),
        (
            LeftOutReason::ReadingFromTheFuture,
            "reading-from-the-future",
        ),
        (LeftOutReason::ReadingTooOld, "reading-too-old"),
        (LeftOutReason::WindowResetPassed, "window-reset-passed"),
        (LeftOutReason::ReadingNotUsable, "reading-not-usable"),
    ];

    const RUN: &str = "01JFZ3Q8K4M2N6P7R9S0T1V2W3";
    const HEAD: &str = "01JFZ3Q8K4M2N6P7R9S0T1V2W";
    const TAIL: &str = "1JFZ3Q8K4M2N6P7R9S0T1V2W3";

    #[test]
    fn a_share_left_rounds_down_and_a_share_used_rounds_up() {
        assert_eq!(Percent::rounded_down(6_245).get(), 62);
        assert_eq!(Percent::rounded_down(99).get(), 0);
        assert_eq!(Percent::rounded_up(310).get(), 4);
        assert_eq!(Percent::rounded_up(0).get(), 0);
        for above in [10_001, u32::MAX] {
            assert_eq!(Percent::rounded_down(above).get(), 100);
            assert_eq!(Percent::rounded_up(above).get(), 100);
        }
    }

    #[test]
    fn ids_in_the_shape_upstroke_makes_are_accepted_as_written() {
        for first in '0'..='7' {
            let text = format!("{first}{TAIL}");
            assert_eq!(Id::run(&text).map(|id| id.to_string()), Some(text));
        }
        for last in CROCKFORD.chars() {
            let text = format!("{HEAD}{last}");
            assert_eq!(Id::run(&text).map(|id| id.to_string()), Some(text));
        }
        let question = format!("q-{RUN}");
        let accepted = Id::question(&question).map(|id| id.to_string());
        assert_eq!(accepted, Some(question));
    }

    #[test]
    fn an_id_in_any_other_shape_is_refused() {
        let mut refused = vec![
            RUN.to_lowercase(),
            HEAD.to_owned(),
            format!("{RUN}0"),
            String::new(),
            format!("q-{RUN}"),
        ];
        for first in ['8', '9', 'A', 'Z'] {
            refused.push(format!("{first}{TAIL}"));
        }
        for excluded in ['I', 'L', 'O', 'U'] {
            refused.push(format!("{HEAD}{excluded}"));
        }
        for text in &refused {
            assert!(Id::run(text).is_none(), "{text:?}");
            let question = format!("q-{text}");
            assert!(Id::question(&question).is_none(), "{question:?}");
        }
        for text in [RUN.to_owned(), format!("Q-{RUN}"), format!("q{RUN}")] {
            assert!(Id::question(&text).is_none(), "{text:?}");
        }
    }

    #[test]
    fn a_snapshot_whose_halves_are_both_missing_serializes_to_exactly_this_json() {
        let snapshot = Snapshot {
            schema: SCHEMA,
            upstroke_version: "0.1.0",
            taken_at: Timestamp::from_unix(1_797_948_191),
            names_shown: false,
            queue: Queue::NotAvailable {
                reason: QueueGap::NotReadByThisVersion,
            },
            allowance: Allowance::NotAvailable {
                reason: AllowanceGap::SettingsRefused,
            },
            grants: Grants::NotAvailable {
                reason: GrantsGap::NoRunAsksYet,
            },
            hidden_warnings: 2,
        };
        let expected = [
            "{",
            "  \"schema\": 1,",
            "  \"upstroke_version\": \"0.1.0\",",
            "  \"taken_at\": \"2026-12-22T14:03:11Z\",",
            "  \"names_shown\": false,",
            "  \"queue\": {",
            "    \"state\": \"not-available\",",
            "    \"reason\": \"not-read-by-this-version\"",
            "  },",
            "  \"allowance\": {",
            "    \"state\": \"not-available\",",
            "    \"reason\": \"settings-refused\"",
            "  },",
            "  \"grants\": {",
            "    \"state\": \"not-available\",",
            "    \"reason\": \"no-run-asks-yet\"",
            "  },",
            "  \"hidden_warnings\": 2",
            "}",
        ]
        .join("\n");
        let json = snapshot.to_json().expect("the snapshot serializes");
        assert_eq!(json, expected);
    }

    #[test]
    fn characters_outside_ascii_and_delete_are_escaped_and_the_string_parses_back_unchanged() {
        let text = "caf\u{e9} \u{202e}x\u{7f}y \u{1f600}";
        let serialized = serde_json::to_string(text).expect("a string serializes");
        let escaped = ascii_only(&serialized);
        assert_eq!(escaped, r#""caf\u00e9 \u202ex\u007fy \ud83d\ude00""#);
        let parsed: String = serde_json::from_str(&escaped).expect("it parses");
        assert_eq!(parsed, text);
    }

    #[test]
    fn each_of_the_twelve_reasons_a_pool_is_unknown_is_written_as_its_exact_word() {
        let wrapped = LEFT_OUT_REASONS.map(|(why, word)| (UnknownReason::LeftOut(why), word));
        for (reason, word) in OWN_REASONS.into_iter().chain(wrapped) {
            let left = Left::Unknown { reason };
            let json = serde_json::to_value(left).expect("a pool's state serializes");
            let expected = serde_json::json!({"state": "unknown", "reason": word});
            assert_eq!(json, expected);
        }
    }

    #[test]
    fn a_subscription_window_pool_serializes_to_exactly_this_json_value() {
        let measured = Timestamp::from_unix(1_797_948_071);
        let received = Timestamp::from_unix(1_797_948_131);
        let resets = Timestamp::from_unix(1_798_189_200);
        let account = Window {
            window: WindowPeriod::Week,
            covers: Covers::Account,
            used_percent: Percent::rounded_up(2_755),
            resets_at: Some(resets),
            measured_at: Some(measured),
            received_at: received,
        };
        let opus = Window {
            window: WindowPeriod::Week,
            covers: Covers::OpusModels,
            used_percent: Percent::rounded_up(4_000),
            resets_at: None,
            measured_at: None,
            received_at: received,
        };
        let reset_passed = LeftOut {
            window: Some(WindowPeriod::FiveHour),
            covers: Some(Covers::Account),
            reason: LeftOutReason::WindowResetPassed,
        };
        let too_old = LeftOut {
            window: Some(WindowPeriod::Week),
            covers: Some(Covers::SonnetModels),
            reason: LeftOutReason::ReadingTooOld,
        };
        let pool = Pool {
            agent: Some("claude-code"),
            number: 2,
            name: Some("work".to_owned()),
            kind: PoolKind::SubscriptionWindow,
            same_account_as: Some(1),
            reserve_percent: Percent::rounded_up(1_000),
            safety_margin_percent: Percent::rounded_up(1_500),
            left: Left::AtMost {
                percent: Percent::rounded_down(6_245),
            },
            resets_at: Some(resets),
            source: Some(Source::WindowsFile),
            measured_at: Some(measured),
            received_at: Some(received),
            windows: vec![account, opus],
            left_out: vec![reset_passed, too_old],
        };
        let expected = serde_json::json!({
            "agent": "claude-code",
            "number": 2,
            "name": "work",
            "kind": "subscription-window",
            "same_account_as": 1,
            "reserve_percent": 10,
            "safety_margin_percent": 15,
            "left": {"state": "at-most", "percent": 62},
            "resets_at": "2026-12-25T09:00:00Z",
            "source": "windows-file",
            "measured_at": "2026-12-22T14:01:11Z",
            "received_at": "2026-12-22T14:02:11Z",
            "windows": [
                {
                    "window": "week",
                    "covers": "account",
                    "used_percent": 28,
                    "resets_at": "2026-12-25T09:00:00Z",
                    "measured_at": "2026-12-22T14:01:11Z",
                    "received_at": "2026-12-22T14:02:11Z"
                },
                {
                    "window": "week",
                    "covers": "opus-models",
                    "used_percent": 40,
                    "resets_at": null,
                    "measured_at": null,
                    "received_at": "2026-12-22T14:02:11Z"
                }
            ],
            "left_out": [
                {"window": "five-hour", "covers": "account", "reason": "window-reset-passed"},
                {"window": "week", "covers": "sonnet-models", "reason": "reading-too-old"}
            ]
        });
        let json = serde_json::to_value(&pool).expect("a pool serializes");
        assert_eq!(json, expected);
    }

    #[test]
    fn an_allowance_that_was_read_is_tagged_read_beside_its_pools_and_windows_file() {
        let allowance = Allowance::Read(Pools {
            pools: Vec::new(),
            windows_file: None,
        });
        let json = serde_json::to_value(&allowance).expect("an allowance serializes");
        let expected = serde_json::json!({"state": "read", "pools": [], "windows_file": null});
        assert_eq!(json, expected);
    }
}
