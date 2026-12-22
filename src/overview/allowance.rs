//! The allowance half of a snapshot: the pools set up on this machine.

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::{Allowance, AllowanceGap, Left, Options, Percent, Pool, Pools, UnknownReason};
use crate::capacity::calibrate::{AccountSlot, BP_SCALE, PoolSpec};

/// The allowance half of the snapshot, and how many warnings it leaves out.
pub(super) fn read(options: &Options) -> (Allowance, usize) {
    let mut warnings = Vec::new();
    let loaded = crate::config::load_for_report(
        None,
        &options.repo_root,
        options.pools_path.as_deref(),
        &mut warnings,
    );
    // Only the count is kept, because a refusal's text and a warning's can name paths and pools.
    let hidden = warnings.len();
    let Ok(config) = loaded else {
        let refused = Allowance::NotAvailable {
            reason: AllowanceGap::SettingsRefused,
        };
        return (refused, hidden);
    };
    let pools = Pools {
        pools: shown(&config.pools, options.names),
        windows_file: None,
    };
    (Allowance::Read(pools), hidden)
}

fn shown(configured: &[crate::capacity::Pool], names: bool) -> Vec<Pool> {
    let mut pools: Vec<Pool> = Vec::with_capacity(configured.len());
    let mut accounts: Vec<AccountSlot> = Vec::with_capacity(configured.len());
    for pool in configured {
        let spec = pool_spec(pool);
        let agent = crate::agent::by_id(&pool.agent).map(|adapter| adapter.id());
        let account = spec.account_slot();
        let number = 1 + pools.iter().filter(|other| other.agent == agent).count();
        let same_account_as = pools
            .iter()
            .zip(&accounts)
            .find(|(other, slot)| other.agent == agent && **slot == account)
            .map(|(first, _)| first.number);
        pools.push(Pool {
            agent,
            number,
            name: names.then(|| pool.name.clone()),
            kind: pool.kind,
            same_account_as,
            reserve_percent: Percent::rounded_up(spec.reserve_bp),
            safety_margin_percent: Percent::rounded_up(basis_points(pool.safety_margin)),
            left: Left::Unknown {
                reason: UnknownReason::NotMeasured,
            },
            resets_at: None,
            source: None,
            measured_at: None,
            received_at: None,
            windows: Vec::new(),
            left_out: Vec::new(),
        });
        accounts.push(account);
    }
    pools
}

fn pool_spec(pool: &crate::capacity::Pool) -> PoolSpec {
    PoolSpec {
        name: pool.name.clone(),
        agent: pool.agent.clone(),
        kind: pool.kind,
        profile: pool.profile.clone(),
        reserve_bp: basis_points(pool.reserve),
        monthly_allowance_micros: None,
        monthly_spent_micros: None,
        usable: pool.usable,
        held: false,
    }
}

fn basis_points(share: f64) -> u32 {
    if share.is_finite() {
        // Clamping before scaling bounds the rounded value by BP_SCALE, so the cast loses nothing.
        (share.clamp(0.0, 1.0) * f64::from(BP_SCALE)).round() as u32
    } else {
        BP_SCALE
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::capacity::PoolKind;
    use crate::overview::{Grants, GrantsGap, Queue, QueueGap, Snapshot, Timestamp, take_at};
    use crate::workspace_manager::fixture::{scratch, write_file};

    const NOW: u64 = 1_797_948_191;

    const WINDOW: &str = "subscription-window";

    const WORK: &str = "profile = \"work\"\n";

    const TWO_AGENTS_NAMES: [&str; 7] = [
        "home",
        "team",
        "office",
        "office-alias",
        "solo",
        "home-alias",
        "team-alias",
    ];

    const ALIAS_LINES: [&str; 2] = [
        "  claude-code pool 3 (same account as claude-code pool 2): unknown",
        "  codex pool 3 (same account as codex pool 1): unknown",
    ];

    #[test]
    fn a_pools_file_with_no_pools_is_read_as_none_and_the_text_says_none_are_set_up() {
        let tree = scratch("overview-no-pools");
        let snapshot = taken(&options_with(tree.path(), ""));
        assert_eq!(snapshot, expected(read_of(Vec::new()), 0, false));
        let text = snapshot.to_text();
        assert!(text.contains("\n  No pools are set up.\n"), "{text}");
    }

    #[test]
    fn a_bad_capacity_table_in_the_repository_settings_refuses_the_pools_and_keeps_the_rest() {
        let tree = scratch("overview-bad-capacity");
        let root = tree.path();
        let settings = root.join("upstroke.toml");
        write_file(&settings, b"[capacity]\nscope = \"galaxy\"\n");
        let pools = table("home", "claude-code", WINDOW, "");
        let snapshot = taken(&options_with(root, &pools));
        let refused = Allowance::NotAvailable {
            reason: AllowanceGap::SettingsRefused,
        };
        assert_eq!(snapshot, expected(refused, 0, false));
        let (json, text) = forms(&snapshot);
        let gap = "\n  Not shown: the settings can't be used.";
        assert!(text.contains(gap), "{text}");
        assert!(json.contains("\"settings-refused\""), "{json}");
        for form in [json, text] {
            assert!(!form.contains("galaxy"), "{form}");
        }
    }

    #[test]
    fn each_agent_numbers_its_pools_and_an_alias_names_the_first_pool_on_its_account() {
        let tree = scratch("overview-aliases");
        let snapshot = taken(&two_agents(tree.path()));
        assert_eq!(snapshot, expected(read_of(two_agents_pools()), 0, false));
        let text = snapshot.to_text();
        for line in ALIAS_LINES {
            assert!(text.contains(line), "{line} in {text}");
        }
    }

    #[test]
    fn with_names_asked_for_each_pool_also_carries_its_configured_name() {
        let tree = scratch("overview-pool-names");
        let options = Options {
            names: true,
            ..two_agents(tree.path())
        };
        let snapshot = taken(&options);
        let pools: Vec<Pool> = two_agents_pools()
            .into_iter()
            .zip(TWO_AGENTS_NAMES)
            .map(|(pool, name)| with_name(name, pool))
            .collect();
        assert_eq!(snapshot, expected(read_of(pools), 0, true));
        let text = snapshot.to_text();
        let line = "  claude-code pool 3 \"office-alias\" (same account as claude-code pool 2)";
        assert!(text.contains(line), "{text}");
    }

    #[test]
    fn pools_whose_agent_this_version_does_not_know_have_no_agent_and_share_one_count() {
        let tree = scratch("overview-unknown-agent");
        let pools = [
            table("local", "aider", "unmetered", ""),
            table("home", "claude-code", WINDOW, ""),
            table("spare", "wibble", "credits", ""),
            table("local-alias", "aider", "unmetered", ""),
        ]
        .concat();
        let options = options_with(tree.path(), &pools);
        let snapshot = taken(&options);
        let (unmetered, claude) = (PoolKind::Unmetered, Some("claude-code"));
        let read = read_of(vec![
            unmeasured(None, 1, unmetered),
            unmeasured(claude, 1, PoolKind::SubscriptionWindow),
            unmeasured(None, 2, PoolKind::Credits),
            alias(1, unmeasured(None, 3, unmetered)),
        ]);
        assert_eq!(snapshot, expected(read, 3, false));
        let names_shown = Options {
            names: true,
            ..options
        };
        let (json, text) = forms(&snapshot);
        let line = "\n  another agent, pool 2: unknown: nothing has measured it\n";
        assert!(text.contains(line), "{text}");
        let (named_json, named_text) = forms(&taken(&names_shown));
        for form in [json, text, named_json, named_text] {
            for word in ["aider", "wibble"] {
                assert!(!form.contains(word), "{word} in {form}");
            }
        }
    }

    #[test]
    fn a_reserve_and_a_safety_margin_are_rounded_up_and_a_share_that_is_not_finite_is_whole() {
        let tree = scratch("overview-shares");
        let pools = [
            table("plain", "codex", WINDOW, ""),
            table("odd", "codex", WINDOW, &shares("0.101", "0.149")),
            table("float", "codex", WINDOW, &shares("0.07", "0.0001")),
            table("ends", "codex", WINDOW, &shares("0.0", "1.0")),
        ]
        .concat();
        let options = options_with(tree.path(), &pools);
        let snapshot = taken(&options);
        let percents: Vec<(u8, u8)> = pools_of(&snapshot).iter().map(shares_of).collect();
        assert_eq!(percents, [(20, 15), (11, 15), (7, 1), (0, 100)]);

        let mut warnings = Vec::new();
        let pools_path = options.pools_path.as_deref();
        let loaded = crate::config::load_for_report(None, tree.path(), pools_path, &mut warnings);
        let mut configured = loaded.expect("the pools file loads").pools;
        let odd = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::NAN];
        for (pool, share) in configured.iter_mut().zip(odd) {
            pool.reserve = share;
            pool.safety_margin = share;
        }
        let whole: Vec<(u8, u8)> = shown(&configured, false).iter().map(shares_of).collect();
        assert_eq!(whole, [(100, 100); 4]);
    }

    #[test]
    fn a_warning_is_counted_and_its_text_is_in_neither_form() {
        let tree = scratch("overview-warning");
        let pools = table("quiet", "codex", WINDOW, "wombatmarker = 1\n");
        let snapshot = taken(&options_with(tree.path(), &pools));
        let codex = unmeasured(Some("codex"), 1, PoolKind::SubscriptionWindow);
        assert_eq!(snapshot, expected(read_of(vec![codex]), 1, false));
        let (json, text) = forms(&snapshot);
        let counted = "\n  1 warning about your settings and usage records.";
        assert!(text.contains(counted), "{text}");
        let folder = tree.path().display().to_string();
        for form in [json, text] {
            for word in ["wombatmarker", "quiet", "pools.toml", folder.as_str()] {
                assert!(!form.contains(word), "{word} in {form}");
            }
        }
    }

    fn table(name: &str, agent: &str, kind: &str, more: &str) -> String {
        format!("[pools.{name}]\nkind = \"{kind}\"\nagent = \"{agent}\"\n{more}")
    }

    fn shares(reserve: &str, margin: &str) -> String {
        format!("reserve = {reserve}\nsafety_margin = {margin}\n")
    }

    fn options_with(root: &Path, pools: &str) -> Options {
        let pools_path = root.join("machine").join("pools.toml");
        write_file(&pools_path, pools.as_bytes());
        Options {
            repo_root: root.to_path_buf(),
            pools_path: Some(pools_path),
            names: false,
        }
    }

    fn two_agents(root: &Path) -> Options {
        let pools = [
            table("home", "claude-code", WINDOW, ""),
            table("team", "codex", WINDOW, WORK),
            table("office", "claude-code", WINDOW, WORK),
            table("office-alias", "claude-code", WINDOW, WORK),
            table("solo", "codex", WINDOW, ""),
            table("home-alias", "claude-code", WINDOW, ""),
            table("team-alias", "codex", WINDOW, WORK),
        ]
        .concat();
        options_with(root, &pools)
    }

    fn two_agents_pools() -> Vec<Pool> {
        let (claude, codex) = (Some("claude-code"), Some("codex"));
        let window = PoolKind::SubscriptionWindow;
        vec![
            unmeasured(claude, 1, window),
            unmeasured(codex, 1, window),
            unmeasured(claude, 2, window),
            alias(2, unmeasured(claude, 3, window)),
            unmeasured(codex, 2, window),
            alias(1, unmeasured(claude, 4, window)),
            alias(1, unmeasured(codex, 3, window)),
        ]
    }

    fn taken(options: &Options) -> Snapshot {
        take_at(options, || NOW)
    }

    fn forms(snapshot: &Snapshot) -> (String, String) {
        let json = snapshot.to_json().expect("the snapshot serializes");
        (json, snapshot.to_text())
    }

    fn expected(allowance: Allowance, hidden_warnings: usize, names_shown: bool) -> Snapshot {
        Snapshot {
            schema: crate::overview::SCHEMA,
            upstroke_version: env!("CARGO_PKG_VERSION"),
            taken_at: Timestamp::from_unix(NOW),
            names_shown,
            queue: Queue::NotAvailable {
                reason: QueueGap::NotReadByThisVersion,
            },
            allowance,
            grants: Grants::NotAvailable {
                reason: GrantsGap::NoRunAsksYet,
            },
            hidden_warnings,
        }
    }

    fn read_of(pools: Vec<Pool>) -> Allowance {
        Allowance::Read(Pools {
            pools,
            windows_file: None,
        })
    }

    fn pools_of(snapshot: &Snapshot) -> &[Pool] {
        match &snapshot.allowance {
            Allowance::Read(pools) => &pools.pools,
            Allowance::NotAvailable { reason } => panic!("no pools were read: {reason:?}"),
        }
    }

    fn unmeasured(agent: Option<&'static str>, number: usize, kind: PoolKind) -> Pool {
        Pool {
            agent,
            number,
            name: None,
            kind,
            same_account_as: None,
            reserve_percent: Percent::rounded_up(2_000),
            safety_margin_percent: Percent::rounded_up(1_500),
            left: Left::Unknown {
                reason: UnknownReason::NotMeasured,
            },
            resets_at: None,
            source: None,
            measured_at: None,
            received_at: None,
            windows: Vec::new(),
            left_out: Vec::new(),
        }
    }

    fn alias(first: usize, pool: Pool) -> Pool {
        Pool {
            same_account_as: Some(first),
            ..pool
        }
    }

    fn with_name(name: &str, pool: Pool) -> Pool {
        Pool {
            name: Some(name.to_owned()),
            ..pool
        }
    }

    fn shares_of(pool: &Pool) -> (u8, u8) {
        (pool.reserve_percent.get(), pool.safety_margin_percent.get())
    }
}
