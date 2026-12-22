#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::*;

#[test]
fn a_usage_provider_is_spelled_exactly_and_every_accepted_spelling_parses() {
    assert_eq!(UsageProvider::ALL.len(), UsageProvider::ACCEPTED.len());
    for (provider, spelling) in UsageProvider::ALL.into_iter().zip(UsageProvider::ACCEPTED) {
        assert_eq!(provider.to_string(), spelling);
        assert_eq!(UsageProvider::parse(spelling), Some(provider));
    }
    for near in [
        "Anthropic-Cost",
        " openai-cost",
        "openai-cost ",
        "openai_cost",
        "",
    ] {
        assert_eq!(UsageProvider::parse(near), None, "{near:?}");
    }
    assert!(!UsageProvider::AnthropicCost.needs_account());
    assert!(!UsageProvider::OpenaiCost.needs_account());
    assert!(UsageProvider::GithubAiCredits.needs_account());
    assert!(UsageProvider::GithubPremiumRequests.needs_account());
}

#[test]
fn usage_keys_become_a_source_or_a_defect_that_says_which_key() {
    assert_eq!(UsageSource::from_keys(None, None, None), Ok(None));
    assert_eq!(
        UsageSource::from_keys(
            Some("github-ai-credits"),
            Some("GH_TOKEN"),
            Some("octo-cat")
        ),
        Ok(Some(UsageSource {
            provider: UsageProvider::GithubAiCredits,
            token_env: Some("GH_TOKEN".to_owned()),
            account: Some("octo-cat".to_owned()),
        }))
    );
    assert_eq!(
        UsageSource::from_keys(None, Some("KEY"), Some("octo")),
        Err(UsageKeyDefect::NoProvider {
            stray: vec!["usage_token_env", "usage_account"],
        })
    );
    assert_eq!(
        UsageSource::from_keys(Some("claude-subscription"), None, None),
        Err(UsageKeyDefect::UnknownProvider {
            written: "claude-subscription".to_owned(),
        })
    );
    assert_eq!(
        UsageSource::from_keys(Some("openai-cost"), Some("sk-admin-LEAK"), None),
        Err(UsageKeyDefect::TokenEnvNotAName)
    );
    assert!(
        !UsageKeyDefect::TokenEnvNotAName
            .to_string()
            .contains("LEAK"),
        "the refusal carries no field to repeat a pasted key from"
    );
    assert_eq!(
        UsageSource::from_keys(Some("github-ai-credits"), Some("KEY"), Some("octo/cat")),
        Err(UsageKeyDefect::AccountNotAName)
    );
}

#[test]
fn a_token_env_with_a_credentials_shape_is_refused_and_never_repeated() {
    use UsageKeyDefect::{TokenEnvLooksLikeACredential, TokenEnvNotAName};

    for (prefix, refusal) in [
        ("github_pat_", TokenEnvLooksLikeACredential),
        ("ghp_", TokenEnvLooksLikeACredential),
        ("gho_", TokenEnvLooksLikeACredential),
        ("ghu_", TokenEnvLooksLikeACredential),
        ("ghs_", TokenEnvLooksLikeACredential),
        ("ghr_", TokenEnvLooksLikeACredential),
        ("sk-", TokenEnvNotAName),
        ("sk-ant-", TokenEnvNotAName),
        ("xoxb-", TokenEnvNotAName),
    ] {
        let value = format!("{prefix}EXAMPLE_0nly");
        assert!(
            looks_like_a_credential(&value),
            "a value starting `{prefix}` has a credential's shape"
        );
        let defect = match UsageSource::from_keys(Some("openai-cost"), Some(&value), None) {
            Ok(_) => panic!("a value starting `{prefix}` was taken for a variable's name"),
            Err(defect) => defect,
        };
        assert_eq!(defect, refusal, "a value starting `{prefix}`");
        let message = defect.to_string();
        assert!(
            !message.contains(&value),
            "the refusal of a value starting `{prefix}` repeats it"
        );
        assert!(
            message.starts_with("`usage_token_env` must be the NAME of an environment variable"),
            "{message}"
        );
    }

    let over_long = "K".repeat(65);
    assert!(
        names_an_environment_variable(&over_long),
        "by its characters alone a 65-character value is a name"
    );
    assert!(looks_like_a_credential(&over_long));
    let defect = match UsageSource::from_keys(Some("openai-cost"), Some(&over_long), None) {
        Ok(_) => panic!("a 65-character value was taken for a variable's name"),
        Err(defect) => defect,
    };
    assert_eq!(defect, TokenEnvLooksLikeACredential);
    assert!(
        !defect.to_string().contains(&over_long),
        "the refusal of a 65-character value repeats it"
    );

    let longest = "K".repeat(64);
    for ordinary in [
        "GITHUB_TOKEN",
        "ANTHROPIC_ADMIN_KEY",
        "GHP_TOKEN",
        longest.as_str(),
    ] {
        assert!(!looks_like_a_credential(ordinary), "{ordinary}");
        assert_eq!(
            UsageSource::from_keys(Some("openai-cost"), Some(ordinary), None),
            Ok(Some(UsageSource {
                provider: UsageProvider::OpenaiCost,
                token_env: Some(ordinary.to_owned()),
                account: None,
            })),
            "{ordinary}"
        );
    }
}

#[test]
fn a_source_says_what_it_still_lacks_for_a_refresh() {
    let source = |provider, token_env: Option<&str>, account: Option<&str>| UsageSource {
        provider,
        token_env: token_env.map(str::to_owned),
        account: account.map(str::to_owned),
    };
    assert!(
        source(UsageProvider::OpenaiCost, Some("KEY"), None)
            .gaps()
            .is_empty()
    );
    assert!(
        source(UsageProvider::GithubAiCredits, Some("KEY"), Some("octo"))
            .gaps()
            .is_empty()
    );
    let no_credential = source(UsageProvider::OpenaiCost, None, None).gaps();
    assert_eq!(no_credential.len(), 1);
    assert!(
        no_credential[0].contains("no `usage_token_env`"),
        "{no_credential:?}"
    );
    let nothing = source(UsageProvider::GithubPremiumRequests, None, None).gaps();
    assert_eq!(nothing.len(), 2, "{nothing:?}");
    assert!(nothing[1].contains("no `usage_account`"), "{nothing:?}");
    let extra = source(UsageProvider::AnthropicCost, Some("KEY"), Some("acme")).gaps();
    assert_eq!(extra.len(), 1);
    assert!(extra[0].contains("does not read (ignored)"), "{extra:?}");
}

#[test]
fn a_variable_name_and_an_account_name_are_narrow_character_classes() {
    for name in ["KEY", "_k", "ANTHROPIC_ADMIN_KEY_2", "a"] {
        assert!(names_an_environment_variable(name), "{name}");
    }
    let long = "K".repeat(MAX_USAGE_KEY_CHARS + 1);
    for not in [
        "",
        "2KEY",
        "MY-KEY",
        "MY KEY",
        "KEY=1",
        "sk-ant-x",
        "ключ",
        long.as_str(),
    ] {
        assert!(!names_an_environment_variable(not), "{not:?}");
    }
    assert!(names_an_environment_variable(
        &"K".repeat(MAX_USAGE_KEY_CHARS)
    ));

    for name in ["octo-cat", "octo_cat.1", "0x", "A"] {
        assert!(names_an_account(name), "{name}");
    }
    for not in [
        "",
        ".hidden",
        "-flag",
        "a/b",
        "a b",
        "a?b",
        "a#b",
        "a%2Fb",
        "a\nb",
        "é",
        long.as_str(),
    ] {
        assert!(!names_an_account(not), "{not:?}");
    }
}

#[test]
fn a_pool_says_which_provider_answers_for_it() {
    assert!(
        api_pool(100.0)
            .describe()
            .contains(" usage=anthropic-cost "),
        "{}",
        api_pool(100.0).describe()
    );
    assert!(!pool("claude-max").describe().contains("usage="));
}
