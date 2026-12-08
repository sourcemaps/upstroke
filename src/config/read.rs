//! Extended notes: `docs/internals/config/read.md`

#![forbid(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]

use super::{
    Allowance, FileSnapshot, Path, PathBuf, Pool, PoolKind, RawPool, RawPools, RawRepoConfig,
    Source, UpstrokeError, capacity,
};
use crate::capacity::UsageSource;

pub(super) fn read_repo_config(
    snapshot: &FileSnapshot,
) -> Result<(RawRepoConfig, PathBuf), UpstrokeError> {
    let path = snapshot.path().to_path_buf();
    let Some(text) = snapshot.text()? else {
        if snapshot.required {
            return Err(UpstrokeError::Config {
                path,
                message: "file not found".to_owned(),
            });
        }
        return Ok((RawRepoConfig::default(), path));
    };
    match toml::from_str(&text) {
        Ok(raw) => Ok((raw, path)),
        Err(e) => Err(UpstrokeError::Config {
            path,
            message: toml_error_message(&e, Some(&text)),
        }),
    }
}

pub(super) struct MachineSettings {
    pub(super) raw: RawRepoConfig,
    pub(super) table: toml::Table,
    pub(super) path: PathBuf,
}

pub(super) fn read_machine_settings(
    snapshot: &FileSnapshot,
) -> Result<Option<MachineSettings>, UpstrokeError> {
    let path = snapshot.path().to_path_buf();
    let Some(text) = snapshot.text()? else {
        return Ok(None);
    };
    let refused = |error: toml::de::Error| {
        let error = toml_error_message(&error, Some(&text));
        UpstrokeError::Config {
            path: path.clone(),
            message: format!(
                "{error} (this is the machine-level settings file, read for every repository on \
                 this machine)"
            ),
        }
    };
    let raw: RawRepoConfig = toml::from_str(&text).map_err(refused)?;
    let table: toml::Table = toml::from_str(&text).map_err(refused)?;
    Ok(Some(MachineSettings { raw, table, path }))
}

pub(super) fn settings_table(snapshot: &FileSnapshot) -> Result<toml::Table, UpstrokeError> {
    let Some(text) = snapshot.text()? else {
        return Ok(toml::Table::new());
    };
    toml::from_str(&text).map_err(|error: toml::de::Error| UpstrokeError::Config {
        path: snapshot.path().to_path_buf(),
        message: toml_error_message(&error, Some(&text)),
    })
}

pub(super) fn read_pools(
    pools: Option<&FileSnapshot>,
    has_adapter: &dyn Fn(&str) -> bool,
    warnings: &mut Vec<String>,
) -> Result<Vec<Pool>, UpstrokeError> {
    let Some(snapshot) = pools else {
        return Ok(Vec::new());
    };
    let path = snapshot.path().to_path_buf();
    let Some(text) = snapshot.text()? else {
        if snapshot.required {
            return Err(UpstrokeError::Config {
                path,
                message: "pools file not found".to_owned(),
            });
        }
        return Ok(Vec::new());
    };
    let raw: RawPools = match toml::from_str(&text) {
        Ok(raw) => raw,
        Err(e) => {
            return Err(UpstrokeError::Config {
                path,
                message: toml_error_message(&e, Some(&text)),
            });
        }
    };
    let mut entries: Vec<(String, toml::Spanned<toml::Value>)> =
        raw.pools.unwrap_or_default().into_iter().collect();
    entries.sort_by_key(|(_, spanned)| spanned.span().start);
    let mut pools = Vec::new();
    for (name, spanned) in entries {
        pools.push(parse_pool(
            &name,
            spanned.into_inner(),
            &path,
            has_adapter,
            warnings,
        )?);
    }
    Ok(pools)
}

fn parse_pool(
    name: &str,
    value: toml::Value,
    path: &Path,
    has_adapter: &dyn Fn(&str) -> bool,
    warnings: &mut Vec<String>,
) -> Result<Pool, UpstrokeError> {
    let config_error = |message: String| UpstrokeError::Config {
        path: path.to_path_buf(),
        message,
    };
    if name.trim().is_empty() {
        return Err(config_error(
            "a pool needs a non-empty name — `[pools.<name>]` is what attempts are attributed to"
                .to_owned(),
        ));
    }
    let shown = bounded_name(name);
    let raw: RawPool = value.try_into().map_err(|e| {
        let e = toml_error_message(&e, None);
        config_error(format!(
            "[pools.{shown}]: {e} (expected `kind` and `agent` strings, with optional `window`, \
             `weekly`, `sources`, `safety_margin`, `reserve`, `monthly_allowance`, `endpoint`, \
             `profile`, `usage_provider`, `usage_token_env`, and `usage_account`)"
        ))
    })?;

    let kind_text = raw.kind.ok_or_else(|| {
        config_error(format!(
            "[pools.{shown}] has no `kind` — one of: {}",
            PoolKind::ACCEPTED.join(", ")
        ))
    })?;
    let kind = PoolKind::parse(&kind_text).ok_or_else(|| {
        config_error(format!(
            "[pools.{shown}] `kind = \"{kind_text}\"` is not recognized (accepted: {})",
            PoolKind::ACCEPTED.join(", ")
        ))
    })?;
    let agent = raw
        .agent
        .ok_or_else(|| config_error(format!("[pools.{shown}] has no `agent`")))?;

    let window = match raw.window {
        None => None,
        Some(text) => Some(capacity::parse_duration(&text).ok_or_else(|| {
            config_error(format!(
                "[pools.{shown}] `window = \"{text}\"` is not a duration — write a number and one \
                 of s, m, h, d (for example \"5h\")"
            ))
        })?),
    };

    let mut sources = Vec::new();
    for entry in raw.sources.unwrap_or_default() {
        let source = Source::parse(&entry).ok_or_else(|| {
            config_error(format!(
                "[pools.{shown}] `sources` entry `{entry}` is not recognized (accepted: {})",
                Source::ACCEPTED.join(", ")
            ))
        })?;
        if !sources.contains(&source) {
            sources.push(source);
        }
    }

    let fraction = |field: &str, value: Option<f64>, default: f64| -> Result<f64, UpstrokeError> {
        let Some(value) = value else {
            return Ok(default);
        };
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err(config_error(format!(
                "[pools.{shown}] `{field} = {value}` is out of range — it is a fraction of the \
                 pool between 0.0 and 1.0"
            )));
        }
        Ok(value)
    };
    let safety_margin = fraction(
        "safety_margin",
        raw.safety_margin,
        capacity::DEFAULT_SAFETY_MARGIN,
    )?;
    let reserve = fraction("reserve", raw.reserve, capacity::DEFAULT_RESERVE)?;

    let monthly_allowance = match raw.monthly_allowance {
        None => Allowance::Auto,
        Some(toml::Value::String(text)) if text.trim().eq_ignore_ascii_case("auto") => {
            Allowance::Auto
        }
        Some(toml::Value::Integer(units)) => {
            if !converts_exactly(units) {
                return Err(config_error(format!(
                    "[pools.{shown}] `monthly_allowance = {units}` cannot be held as written — an \
                     allowance is a 64-bit float, which carries {} significant bits, and this \
                     integer needs more; write a value that converts without change",
                    f64::MANTISSA_DIGITS
                )));
            }
            Allowance::Units(units as f64)
        }
        Some(toml::Value::Float(units)) => Allowance::Units(units),
        Some(other) => {
            return Err(config_error(format!(
                "[pools.{shown}] `monthly_allowance` must be a number of units or the string \
                 \"auto\", found a {}",
                other.type_str()
            )));
        }
    };
    if let Allowance::Units(units) = monthly_allowance {
        if !units.is_finite() || units <= 0.0 {
            return Err(config_error(format!(
                "[pools.{shown}] `monthly_allowance = {units}` is not an allowance — write \"auto\" if \
                 you do not know its size"
            )));
        }
    }

    for key in raw.unknown.keys() {
        warnings.push(format!(
            "unknown key `{}` in [pools.{shown}] in {} (ignored)",
            bounded_name(key),
            path.display()
        ));
    }

    let usage = UsageSource::from_keys(
        raw.usage_provider.as_deref(),
        raw.usage_token_env.as_deref(),
        raw.usage_account.as_deref(),
    )
    .map_err(|defect| config_error(format!("[pools.{shown}] {defect}")))?;
    if let Some(usage) = &usage {
        for gap in usage.gaps() {
            warnings.push(format!("[pools.{shown}] {gap}"));
        }
        if !sources.contains(&Source::ProviderEndpoint) {
            sources.push(Source::ProviderEndpoint);
        }
    }

    let usable = has_adapter(&agent);
    if !usable {
        warnings.push(format!(
            "[pools.{shown}] names agent `{agent}`, which has no adapter in this build — the pool \
             is listed but this engine can never draw from it"
        ));
    }

    Ok(Pool {
        name: name.to_owned(),
        kind,
        agent,
        window,
        weekly: raw.weekly.unwrap_or(false),
        sources,
        safety_margin,
        reserve,
        monthly_allowance,
        endpoint: raw.endpoint,
        profile: raw.profile,
        usage,
        usable,
    })
}

fn converts_exactly(units: i64) -> bool {
    let magnitude = units.unsigned_abs();
    magnitude == 0
        || u64::BITS - magnitude.leading_zeros() - magnitude.trailing_zeros()
            <= f64::MANTISSA_DIGITS
}

pub(super) fn toml_error_message(error: &toml::de::Error, text: Option<&str>) -> String {
    let at = match (error.span(), text) {
        (Some(span), Some(text)) => Some((text, span.start)),
        (Some(_), None) | (None, _) => None,
    };
    let message = redacted(error.message(), at);
    match at {
        Some((text, start)) => {
            let (line, column) = position(text, start);
            format!("line {line}, column {column}: {message}")
        }
        None => message,
    }
}

fn position(text: &str, offset: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for (at, character) in text.char_indices() {
        if at >= offset {
            break;
        }
        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

const LONGEST_QUOTED_VALUE: usize = 16;

const LONGEST_QUOTED_NAME: usize = 64;

const NAME_FOLLOWS: [&str; 2] = ["missing field ", "duplicate field "];

fn redacted(message: &str, at: Option<(&str, usize)>) -> String {
    subject_refusal(message)
        .or_else(|| duplicate_key_refusal(message, at))
        .unwrap_or_else(|| redact_quoted(message))
}

fn subject_refusal(message: &str) -> Option<String> {
    let (header, after) = match message.strip_prefix("invalid table header\n") {
        Some(after) => ("invalid table header\n", after),
        None => ("", message),
    };
    let (lead, longest, suffix, last) = if header.is_empty() && after.starts_with("unknown field `")
    {
        (
            "unknown field `",
            LONGEST_QUOTED_NAME,
            Some("`, there are no fields"),
            "`, expected ",
        )
    } else if header.is_empty() && after.starts_with("unknown variant `") {
        (
            "unknown variant `",
            LONGEST_QUOTED_VALUE,
            Some("`, there are no variants"),
            "`, expected ",
        )
    } else if after.starts_with("dotted key `") {
        (
            "dotted key `",
            LONGEST_QUOTED_NAME,
            None,
            "` attempted to extend non-table type (",
        )
    } else {
        return None;
    };
    let rest = after.strip_prefix(lead)?;
    let (subject, tail) = suffix
        .and_then(|suffix| Some((rest.strip_suffix(suffix)?, suffix.to_owned())))
        .or_else(|| {
            rest.rsplit_once(last)
                .map(|(subject, after)| (subject, format!("{last}{after}")))
        })
        .or_else(|| {
            rest.strip_suffix('`')
                .map(|subject| (subject, "`".to_owned()))
        })
        .unwrap_or((rest, String::new()));
    Some(format!("{header}{lead}{}{tail}", bounded(subject, longest)))
}

fn duplicate_key_refusal(message: &str, at: Option<(&str, usize)>) -> Option<String> {
    let (header, rest) = match message.strip_prefix("invalid table header\n") {
        Some(rest) => ("invalid table header\n", rest),
        None => ("", message),
    };
    let rest = rest.strip_prefix("duplicate key `")?;
    let longest = if header.is_empty() {
        LONGEST_QUOTED_NAME
    } else {
        LONGEST_QUOTED_VALUE
    };
    if let Some(key) = rest.strip_suffix("` in document root") {
        return Some(format!(
            "{header}duplicate key `{}` in document root",
            bounded(key, longest)
        ));
    }
    let (run, closer) = match rest.strip_suffix('`') {
        Some(run) => (run, "`"),
        None => (rest, ""),
    };
    let named = match duplicate_key_reading(run, !header.is_empty(), at) {
        Some((key, None)) => bounded(key, longest),
        Some((key, Some(table))) => format!(
            "{}` in table `{}",
            bounded(key, longest),
            bounded(table, LONGEST_QUOTED_VALUE)
        ),
        None => format!("<redacted: {} characters>", run.chars().count()),
    };
    Some(format!("{header}duplicate key `{named}{closer}"))
}

fn duplicate_key_reading<'a>(
    run: &'a str,
    header: bool,
    at: Option<(&str, usize)>,
) -> Option<(&'a str, Option<&'a str>)> {
    if !run.contains('`') {
        return Some((run, None));
    }
    let (text, start) = at?;
    if header {
        let mut keys = spelled_keys(text.get(start..)?.lines().next()?, false)?;
        let last = keys.pop()?;
        let key = run.strip_suffix(&format!("` in table `{}", keys.join(".")))?;
        let table = run.strip_prefix(key)?.strip_prefix("` in table `")?;
        return (spelled_keys(&format!("{key}= 0"), true)? == [last]).then_some((key, Some(table)));
    }
    if text.get(..start)?.ends_with('{') {
        return Some((run, None));
    }
    let keys = key_at(text, start)?;
    let split = keys.last().and_then(|last| {
        let table = run
            .strip_prefix(last.as_str())?
            .strip_prefix("` in table `")?;
        Some((run.get(..last.len())?, Some(table)))
    });
    let whole = keys.iter().any(|key| key == run).then_some((run, None));
    match (split, whole) {
        (Some(reading), None) | (None, Some(reading)) => Some(reading),
        (Some(_), Some(_)) | (None, None) => None,
    }
}

const LONGEST_KEY_SPELLING: usize = 1024;

fn spelled_keys(written: &str, assigned: bool) -> Option<Vec<String>> {
    let mut table: toml::Table = toml::from_str(written).ok()?;
    let mut keys = Vec::new();
    loop {
        if table.len() != 1 {
            return None;
        }
        let (key, value) = table.into_iter().next()?;
        keys.push(key);
        match value {
            toml::Value::Table(inner) if !inner.is_empty() => table = inner,
            toml::Value::Integer(0) if assigned => return Some(keys),
            toml::Value::Table(_) | toml::Value::Array(_) if !assigned => return Some(keys),
            _ => return None,
        }
    }
}

fn key_at(text: &str, start: usize) -> Option<Vec<String>> {
    let line = key_line(text, start)?;
    line.match_indices('=')
        .take_while(|(end, _)| *end <= LONGEST_KEY_SPELLING)
        .find_map(|(end, _)| spelled_keys(&format!("{}= 0", line.get(..end)?), true))
}

fn key_line(text: &str, start: usize) -> Option<&str> {
    let end = text
        .len()
        .min(start.saturating_add(LONGEST_KEY_SPELLING).saturating_add(1));
    (0..4)
        .find_map(|short| text.get(start..end.checked_sub(short)?))?
        .lines()
        .next()
}

fn redact_quoted(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut plain = String::new();
    let mut characters = message.chars();
    while let Some(character) = characters.next() {
        if !matches!(character, '"' | '\'' | '`') {
            plain.push(character);
            continue;
        }
        let quote = character;
        let mut quoted = String::new();
        let mut closed = false;
        while let Some(inner) = characters.next() {
            if inner == quote {
                closed = true;
                break;
            }
            quoted.push(inner);
            if quote == '"' && inner == '\\' {
                if let Some(escaped) = characters.next() {
                    quoted.push(escaped);
                }
            }
        }
        let longest = slot(quote, &plain);
        out.push_str(&plain);
        plain.clear();
        out.push(quote);
        out.push_str(&bounded(&quoted, longest));
        if closed {
            out.push(quote);
        }
    }
    out.push_str(&plain);
    out
}

fn slot(quote: char, plain: &str) -> usize {
    if quote == '`' && NAME_FOLLOWS.iter().any(|lead| plain.ends_with(lead)) {
        LONGEST_QUOTED_NAME
    } else {
        LONGEST_QUOTED_VALUE
    }
}

fn bounded(run: &str, longest: usize) -> String {
    let count = run.chars().count();
    if count > longest {
        format!("<redacted: {count} characters>")
    } else {
        run.to_owned()
    }
}

pub(super) fn bounded_name(name: &str) -> String {
    bounded(name, LONGEST_QUOTED_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool_value(body: &str) -> toml::Value {
        toml::from_str(body).expect("valid pool body")
    }

    fn any_adapter(_: &str) -> bool {
        true
    }

    fn absent(tag: &str, required: bool) -> FileSnapshot {
        FileSnapshot {
            path: PathBuf::from(format!("absent-{tag}.toml")),
            required,
            content: Ok(None),
        }
    }

    fn holding(name: &str, text: &str) -> FileSnapshot {
        FileSnapshot {
            path: PathBuf::from(name),
            required: true,
            content: Ok(Some(text.as_bytes().to_vec())),
        }
    }

    fn refusal_of_repo_file(text: &str) -> String {
        match read_repo_config(&holding("upstroke.toml", text)) {
            Err(UpstrokeError::Config { message, .. }) => message,
            Err(_) => panic!("the refusal is a configuration error"),
            Ok(_) => panic!("the file is refused"),
        }
    }

    fn refusal_of_pools_file(text: &str) -> String {
        let mut warnings = Vec::new();
        match read_pools(
            Some(&holding("pools.toml", text)),
            &any_adapter,
            &mut warnings,
        ) {
            Err(UpstrokeError::Config { message, .. }) => message,
            Err(_) => panic!("the refusal is a configuration error"),
            Ok(_) => panic!("the file is refused"),
        }
    }

    #[test]
    fn read_repo_config_of_a_required_absent_file_is_an_error() {
        let snapshot = absent("required", true);
        let err = read_repo_config(&snapshot).expect_err("a required file that is absent errors");
        assert!(matches!(err, UpstrokeError::Config { .. }));
        assert!(err.to_string().contains("file not found"));
    }

    #[test]
    fn read_repo_config_of_an_optional_absent_file_is_the_default() {
        let snapshot = absent("optional", false);
        let (raw, returned_path) = read_repo_config(&snapshot).expect("absent optional defaults");
        assert_eq!(returned_path.as_path(), snapshot.path());
        assert!(raw.routing.is_none());
        assert!(raw.pins.is_none());
    }

    #[test]
    fn a_blank_pool_name_is_refused() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let err = parse_pool(
            "   ",
            pool_value("kind = \"credits\"\nagent = \"claude-code\"\n"),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect_err("a blank name is refused");
        assert!(err.to_string().contains("non-empty name"));
    }

    #[test]
    fn an_unrecognized_kind_is_refused_naming_the_accepted_set() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let err = parse_pool(
            "p",
            pool_value("kind = \"subscription\"\nagent = \"claude-code\"\n"),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect_err("an unrecognized kind is refused");
        assert!(err.to_string().contains("subscription"));
    }

    #[test]
    fn a_missing_agent_is_refused() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let err = parse_pool(
            "p",
            pool_value("kind = \"credits\"\n"),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect_err("a pool with no agent is refused");
        assert!(err.to_string().contains("no `agent`"));
    }

    #[test]
    fn an_unparseable_window_is_refused() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let err = parse_pool(
            "p",
            pool_value(
                "kind = \"subscription-window\"\nagent = \"claude-code\"\nwindow = \"soon\"\n",
            ),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect_err("an unparseable window is refused");
        assert!(err.to_string().contains("soon"));
    }

    #[test]
    fn safety_margin_outside_zero_to_one_is_refused() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let err = parse_pool(
            "p",
            pool_value("kind = \"credits\"\nagent = \"claude-code\"\nsafety_margin = 1.5\n"),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect_err("an out-of-range safety_margin is refused");
        assert!(err.to_string().contains("safety_margin"));
    }

    #[test]
    fn reserve_outside_zero_to_one_is_refused() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let err = parse_pool(
            "p",
            pool_value("kind = \"credits\"\nagent = \"claude-code\"\nreserve = -0.1\n"),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect_err("a negative reserve is refused");
        assert!(err.to_string().contains("reserve"));
    }

    #[test]
    fn monthly_allowance_accepts_auto_case_and_whitespace_insensitively() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let pool = parse_pool(
            "p",
            pool_value(
                "kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = \" AUTO \"\n",
            ),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect("auto, any case and padding, is accepted");
        assert_eq!(pool.monthly_allowance, Allowance::Auto);
    }

    #[test]
    fn monthly_allowance_accepts_an_integer_as_units() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let pool = parse_pool(
            "p",
            pool_value("kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = 300\n"),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect("an integer allowance is accepted");
        assert_eq!(pool.monthly_allowance, Allowance::Units(300.0));
    }

    #[test]
    fn monthly_allowance_accepts_a_float_as_units() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let pool = parse_pool(
            "p",
            pool_value("kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = 12.5\n"),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect("a float allowance is accepted");
        assert_eq!(pool.monthly_allowance, Allowance::Units(12.5));
    }

    #[test]
    fn an_integer_allowance_that_converts_exactly_is_accepted_unchanged() {
        let path = Path::new("pools.toml");
        for (written, expected) in [
            ("9007199254740992", 9_007_199_254_740_992.0),
            ("9007199254740994", 9_007_199_254_740_994.0),
            ("10000000000000000", 10_000_000_000_000_000.0),
        ] {
            let mut warnings = Vec::new();
            let pool = parse_pool(
                "p",
                pool_value(&format!(
                    "kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = {written}\n"
                )),
                path,
                &any_adapter,
                &mut warnings,
            )
            .expect("an integer that converts exactly is an allowance");
            assert_eq!(
                pool.monthly_allowance,
                Allowance::Units(expected),
                "{written} survives the cast as the number that was written"
            );
        }
    }

    #[test]
    fn an_integer_allowance_the_cast_would_change_is_refused() {
        let path = Path::new("pools.toml");
        for units in [9_007_199_254_740_993_i64, i64::MAX] {
            let mut warnings = Vec::new();
            let err = parse_pool(
                "p",
                pool_value(&format!(
                    "kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = {units}\n"
                )),
                path,
                &any_adapter,
                &mut warnings,
            )
            .expect_err("an allowance past the exactly-representable range is refused");
            assert!(err.to_string().contains("monthly_allowance"), "got: {err}");
        }
    }

    #[test]
    fn monthly_allowance_rejects_zero_and_negative_and_non_finite() {
        let path = Path::new("pools.toml");
        for body in [
            "kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = 0\n",
            "kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = -5\n",
            "kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = nan\n",
            "kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = inf\n",
        ] {
            let mut warnings = Vec::new();
            let err = parse_pool("p", pool_value(body), path, &any_adapter, &mut warnings)
                .expect_err(&format!("{body} is not a usable allowance"));
            assert!(err.to_string().contains("monthly_allowance"), "got: {err}");
        }
    }

    #[test]
    fn monthly_allowance_of_the_wrong_shape_names_the_type_it_saw() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let err = parse_pool(
            "p",
            pool_value("kind = \"credits\"\nagent = \"claude-code\"\nmonthly_allowance = true\n"),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect_err("a boolean allowance is refused");
        assert!(err.to_string().contains("monthly_allowance"));
    }

    #[test]
    fn duplicate_sources_entries_are_deduplicated_in_file_order() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let pool = parse_pool(
            "p",
            pool_value(
                "kind = \"credits\"\nagent = \"claude-code\"\nsources = [\"signals\", \"signals\"]\n",
            ),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect("duplicate sources parse");
        assert_eq!(pool.sources.len(), 1);
    }

    #[test]
    fn an_agent_with_no_adapter_warns_and_the_pool_stays_but_unusable() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let pool = parse_pool(
            "p",
            pool_value("kind = \"credits\"\nagent = \"nonexistent\"\n"),
            path,
            &|_: &str| false,
            &mut warnings,
        )
        .expect("a pool for an unknown adapter is still a pool");
        assert!(!pool.usable);
        assert!(warnings.iter().any(|w| w.contains("nonexistent")));
    }

    #[test]
    fn an_unknown_key_warns_by_name_and_does_not_fail_the_pool() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let pool = parse_pool(
            "p",
            pool_value("kind = \"credits\"\nagent = \"claude-code\"\nfrobnicate = true\n"),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect("an unknown key degrades to a warning, not a refusal");
        assert!(pool.usable);
        assert!(warnings.iter().any(|w| w.contains("frobnicate")));
    }

    #[test]
    fn an_unknown_pool_key_is_named_to_sixty_four_characters_and_redacted_past_them() {
        let path = Path::new("pools.toml");
        let mut warnings = Vec::new();
        let named = format!("github_pat_{}", "Z".repeat(53));
        let pasted = format!("github_pat_{}", "Z".repeat(54));
        parse_pool(
            "p",
            pool_value(&format!(
                "kind = \"credits\"\nagent = \"claude-code\"\n{named} = 1\n{pasted} = 1\n"
            )),
            path,
            &any_adapter,
            &mut warnings,
        )
        .expect("an unknown key is a warning, not a refusal");
        assert!(warnings.len() == 2, "each unknown key must warn once");
        assert!(
            warnings[0] == format!("unknown key `{named}` in [pools.p] in pools.toml (ignored)"),
            "a key of 64 characters must be named in full"
        );
        assert!(
            warnings[1]
                == "unknown key `<redacted: 65 characters>` in [pools.p] in pools.toml (ignored)",
            "a key past 64 characters must be redacted to its length"
        );
        assert!(
            !warnings.iter().any(|warning| warning.contains(&pasted)),
            "a key past 64 characters must not be repeated"
        );
    }

    #[test]
    fn unquoted_pasted_token_is_not_echoed_by_configuration_error() {
        use crate::config::{CapturedConfig, EngineLimits, load_captured};

        let token = format!("github_pat_{}", "Z".repeat(82));
        let pasted = format!("usage_token_env = {token}\n");
        for (file, captured, at) in [
            (
                "pools.toml",
                CapturedConfig {
                    repo: absent("witness", false),
                    machine: None,
                    pools: Some(holding(
                        "pools.toml",
                        &format!("[pools.p]\nkind = \"credits\"\n{pasted}"),
                    )),
                },
                "line 3, column 19: ",
            ),
            (
                "upstroke.toml",
                CapturedConfig {
                    repo: holding("upstroke.toml", &format!("[engine]\n{pasted}")),
                    machine: None,
                    pools: None,
                },
                "line 2, column 19: ",
            ),
        ] {
            let mut warnings = Vec::new();
            let loaded = load_captured(&captured, EngineLimits::Topology, &mut warnings);
            let Err(refused) = loaded else {
                panic!("{file}: a value that is not TOML is refused");
            };
            assert!(
                !refused.to_string().contains(&token),
                "{file}: the refusal must not repeat the pasted token"
            );
            let UpstrokeError::Config { path, message } = &refused else {
                panic!("{file}: the refusal is a configuration error");
            };
            assert_eq!(path, Path::new(file), "the refusal names the file");
            assert!(
                message.starts_with(at),
                "{file}: the refusal names the line and the column, {at:?}"
            );
            assert!(
                message.contains("invalid string"),
                "{file}: the refusal still says what is wrong"
            );
        }
    }

    #[test]
    fn a_long_quoted_value_in_a_type_error_is_redacted_and_a_short_one_is_kept() {
        for (written, said) in [
            ("abcdefghijklmnop", "\"abcdefghijklmnop\""),
            ("abcdefghijklmnopq", "\"<redacted: 17 characters>\""),
        ] {
            assert_eq!(
                refusal_of_repo_file(&format!("pins = \"{written}\"\n")),
                format!("line 1, column 8: invalid type: string {said}, expected a sequence")
            );
            let mut warnings = Vec::new();
            let refused = parse_pool(
                "p",
                pool_value(&format!(
                    "kind = \"credits\"\nagent = \"claude-code\"\nreserve = \"{written}\"\n"
                )),
                Path::new("pools.toml"),
                &any_adapter,
                &mut warnings,
            )
            .expect_err("a string where a fraction belongs is refused");
            let expected = format!("[pools.p]: invalid type: string {said}, expected f64 (");
            assert!(
                refused.to_string().contains(&expected),
                "{expected:?}: {refused}"
            );
        }

        let token = format!("ghp_{}", "Z".repeat(36));
        let mut warnings = Vec::new();
        let Err(refused) = parse_pool(
            "p",
            pool_value(&format!(
                "kind = \"credits\"\nagent = \"claude-code\"\nreserve = \"{token}\"\n"
            )),
            Path::new("pools.toml"),
            &any_adapter,
            &mut warnings,
        ) else {
            panic!("a string where a fraction belongs is refused");
        };
        let refused = refused.to_string();
        assert!(
            !refused.contains(&token),
            "the refusal must not repeat a pasted token"
        );
        assert!(
            refused.contains("invalid type: string \"<redacted: 40 characters>\", expected f64"),
            "the refusal still says what is wrong"
        );
    }

    #[test]
    fn a_seventeen_character_unknown_key_is_named() {
        for key in ["interaction_modes".to_owned(), "k".repeat(64)] {
            let message = refusal_of_repo_file(&format!("{key} = 1\n"));
            assert!(
                message.starts_with(&format!("line 1, column 1: unknown field `{key}`, ")),
                "{message}"
            );
            assert!(
                message.contains("`interaction`") && message.contains("`capacity`"),
                "the refusal lists the accepted sections: {message}"
            );
        }
    }

    #[test]
    fn a_sixty_five_character_unknown_key_is_redacted() {
        let key = format!("github_pat_{}", "Z".repeat(54));
        let message = refusal_of_repo_file(&format!("{key} = 1\n"));
        assert!(
            !message.contains(&key),
            "a pasted credential used as a key must not be repeated"
        );
        assert!(
            message.starts_with(
                "line 1, column 1: unknown field `<redacted: 65 characters>`, expected one of "
            ),
            "the refusal still says what is wrong and where"
        );
        assert!(
            message.contains("`interaction`") && message.contains("`capacity`"),
            "the refusal still lists the accepted sections"
        );
    }

    #[test]
    fn an_ordinary_syntax_error_says_what_is_wrong_and_where() {
        let message = refusal_of_repo_file("[engine]\nmax_parallel = 2\n[gates\n");
        assert!(message.starts_with("line 3, column 7: "), "{message}");
        assert!(message.contains("table header"), "{message}");
        assert!(
            !message.contains("[gates"),
            "the refusal never repeats the file: {message}"
        );
    }

    #[test]
    fn a_machine_level_file_error_keeps_its_suffix() {
        let snapshot = holding(
            "machine/upstroke.toml",
            "[engine]\nmax_parallel = 2\n[gates\n",
        );
        let Err(refused) = read_machine_settings(&snapshot) else {
            panic!("a machine-level file that is not TOML is refused");
        };
        let UpstrokeError::Config { path, message } = &refused else {
            panic!("a configuration error: {refused}");
        };
        assert_eq!(path, snapshot.path());
        assert!(message.starts_with("line 3, column 7: "), "{message}");
        assert!(message.contains("table header"), "{message}");
        assert!(
            message.ends_with(
                " (this is the machine-level settings file, read for every repository on this \
                 machine)"
            ),
            "{message}"
        );
    }

    #[test]
    fn a_quoted_run_is_measured_by_where_it_stands() {
        for (message, expected) in [
            (
                "invalid type: string \"ab\\\"cdefghijklmnopqr\", expected u64",
                "invalid type: string \"<redacted: 20 characters>\", expected u64",
            ),
            (
                "invalid value: integer `-1`, expected u64",
                "invalid value: integer `-1`, expected u64",
            ),
            (
                "missing field `frontier_escalation_over_usd`",
                "missing field `frontier_escalation_over_usd`",
            ),
            (
                "invalid type: string \"wait_on_block_secs\", expected `wait_on_block_secs`",
                "invalid type: string \"<redacted: 18 characters>\", expected \
                 `<redacted: 18 characters>`",
            ),
            (
                "invalid string\nexpected `\"`, `'`",
                "invalid string\nexpected `\"`, `'`",
            ),
            ("expected '`'", "expected '`'"),
            (
                "unexpected `abcdefghijklmnopqrst",
                "unexpected `<redacted: 20 characters>",
            ),
        ] {
            assert_eq!(redact_quoted(message), expected, "{message:?}");
        }
    }

    #[test]
    fn a_subject_ends_at_its_last_tail() {
        let past = format!("{}`, expected `{}", "a".repeat(40), "b".repeat(30));
        let field = format!("unknown field `{past}`, expected `run_usd` or `task_usd`");
        let no_fields = format!("unknown field `{past}`, there are no fields");
        let variant = format!(
            "unknown variant `{}`{}`, expected `small` or `mid`",
            "a".repeat(16),
            "b".repeat(16)
        );
        let dotted = format!(
            "dotted key `{}`{}` attempted to extend non-table type (integer)",
            "a".repeat(32),
            "b".repeat(32)
        );
        let variant_whole = format!(
            "unknown variant `{}`, expected one of `small`, `mid`, `frontier`",
            "a".repeat(16)
        );
        let dotted_tail = format!(
            "dotted key `{}` attempted to extend non-table type ({}` attempted to extend non-table \
             type (integer)",
            "a".repeat(40),
            "b".repeat(10)
        );
        for (row, (message, expected)) in [
            (
                "unknown variant `abcdefghijklmnopq`, expected one of `small`, `mid`, `frontier`",
                "unknown variant `<redacted: 17 characters>`, expected one of `small`, `mid`, \
                 `frontier`",
            ),
            (
                "unknown field `frontier_escalation`, expected `frontier_escalation_over_usd`",
                "unknown field `frontier_escalation`, expected `frontier_escalation_over_usd`",
            ),
            (
                "unknown field `notify_channels`, expected `notify` or `wait_on_block_secs`",
                "unknown field `notify_channels`, expected `notify` or `wait_on_block_secs`",
            ),
            (
                "dotted key `routing.strategy.mode` attempted to extend non-table type (string)",
                "dotted key `routing.strategy.mode` attempted to extend non-table type (string)",
            ),
            (
                field.as_str(),
                "unknown field `<redacted: 83 characters>`, expected `run_usd` or `task_usd`",
            ),
            (
                no_fields.as_str(),
                "unknown field `<redacted: 83 characters>`, there are no fields",
            ),
            (
                variant.as_str(),
                "unknown variant `<redacted: 33 characters>`, expected `small` or `mid`",
            ),
            (
                dotted.as_str(),
                "dotted key `<redacted: 65 characters>` attempted to extend non-table type \
                 (integer)",
            ),
            (
                "invalid table header\ndotted key `pools` attempted to extend non-table type \
                 (inline table)",
                "invalid table header\ndotted key `pools` attempted to extend non-table type \
                 (inline table)",
            ),
            (variant_whole.as_str(), variant_whole.as_str()),
            (
                dotted_tail.as_str(),
                "dotted key `<redacted: 88 characters>` attempted to extend non-table type \
                 (integer)",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                subject_refusal(message).as_deref() == Some(expected),
                "row {row}: the subject ends at its last tail and is measured whole"
            );
        }
    }

    #[test]
    fn each_shape_reaches_its_rule() {
        let key = format!("{}`{}", "a".repeat(32), "b".repeat(32));
        let variant = format!("{}`{}", "a".repeat(16), "b".repeat(16));
        let root = format!("duplicate key `a`b`{}` in document root", "c".repeat(48));
        for (row, (message, expected)) in [
            (
                format!("unknown field `{key}`, expected `run_usd` or `task_usd`"),
                "unknown field `<redacted: 65 characters>`, expected `run_usd` or `task_usd`"
                    .to_owned(),
            ),
            (
                format!("unknown variant `{variant}`, expected `small` or `mid`"),
                "unknown variant `<redacted: 33 characters>`, expected `small` or `mid`".to_owned(),
            ),
            (
                format!("dotted key `{key}` attempted to extend non-table type (integer)"),
                "dotted key `<redacted: 65 characters>` attempted to extend non-table type (integer)"
                    .to_owned(),
            ),
            (root.clone(), root),
            (
                format!("duplicate key `{key}` in document root"),
                "duplicate key `<redacted: 65 characters>` in document root".to_owned(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                redacted(&message, None) == expected,
                "row {row}: the message reaches the rule for its shape"
            );
        }
    }

    #[test]
    fn a_long_key_holding_a_backtick_is_redacted_in_a_live_refusal() {
        let key = format!("{}`{}", "a".repeat(32), "b".repeat(32));
        let refused = refusal_of_repo_file(&format!("\"{key}\" = 1\n"));
        assert!(
            refused == refusal_of_repo_file(&format!("{} = 1\n", "k".repeat(65))),
            "an unknown key holding a backtick reads as any unknown key of its length"
        );
        assert!(
            refused.starts_with(
                "line 1, column 1: unknown field `<redacted: 65 characters>`, expected one of `"
            ),
            "the unknown key is named by its length"
        );
        assert!(
            refusal_of_pools_file(&format!(
                "[pools.p]\nkind = \"credits\"\n\"{key}\" = 1\n\"{key}\" = 2\n"
            )) == "line 4, column 1: duplicate key `<redacted: 65 characters>` in table `pools.p`",
            "a repeated pool key holding a backtick is named by its length"
        );
    }

    #[test]
    fn an_ordinary_duplicate_key_reads_as_before() {
        for (row, (refused, expected)) in [
            (
                refusal_of_pools_file("[pools.p]\nkind = \"credits\"\nkind = \"credits\"\n"),
                "line 3, column 1: duplicate key `kind` in table `pools.p`",
            ),
            (
                refusal_of_repo_file(
                    "[interaction.ask_before]\nfrontier_escalation = 1\nfrontier_escalation = 2\n",
                ),
                "line 3, column 1: duplicate key `frontier_escalation` in table \
                 `<redacted: 22 characters>`",
            ),
            (
                refusal_of_repo_file("pins = []\npins = []\n"),
                "line 2, column 1: duplicate key `pins` in document root",
            ),
            (
                refusal_of_repo_file("[engine]\n[engine]\n"),
                "line 2, column 1: invalid table header\nduplicate key `engine` in document root",
            ),
            (
                refusal_of_repo_file("[routing]\na = [{b = 1, b = 2}]\n"),
                "line 2, column 7: duplicate key `b`",
            ),
            (
                refusal_of_repo_file("[routing]\na.b = 1\na.b = 2\n"),
                "line 3, column 1: duplicate key `b` in table `routing`",
            ),
            (
                refusal_of_repo_file("routing = { a.b = 1, a.b = 2 }\n"),
                "line 1, column 12: duplicate key `b`",
            ),
            (
                refusal_of_repo_file("[routing]\na = 1\na.b = 2\n"),
                "line 3, column 1: dotted key `a` attempted to extend non-table type (integer)",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                refused == expected,
                "row {row}: the refusal reads as before"
            );
        }
    }

    #[test]
    fn a_duplicate_key_is_matched_to_the_file() {
        let separator = "` in table `";
        let f1b = format!("{}{separator}{}", "e".repeat(60), "f".repeat(16));
        let a1 = format!("{}` in table ", "i".repeat(60));
        let a1i = format!("{}` in table ", "j".repeat(60));
        let first = "e".repeat(60);
        let closer = format!("x` in table {}", "s".repeat(70));
        let split = format!("{}{separator}{}", "c".repeat(40), "d".repeat(16));
        let pool = "g".repeat(24);
        let equals = "=".repeat(65);
        for (row, (refused, expected)) in [
            (
                refusal_of_repo_file(&format!("routing = {{\"{f1b}\" = 1, \"{f1b}\" = 2}}\n")),
                "line 1, column 12: duplicate key `<redacted: 88 characters>`",
            ),
            (
                refusal_of_pools_file(&format!("[pools.p]\n\"{a1}\" = 1\n\"{a1}\" = 2\n")),
                "line 3, column 1: duplicate key `<redacted: 71 characters>` in table `pools.p`",
            ),
            (
                refusal_of_repo_file(&format!("routing = {{\"{a1i}\" = 1, \"{a1i}\" = 2}}\n")),
                "line 1, column 12: duplicate key `<redacted: 71 characters>`",
            ),
            (
                refusal_of_repo_file(&format!(
                    "routing = {{\"{first}\" = 1, \"{f1b}\" = 1, \"{f1b}\" = 2}}\n"
                )),
                "line 1, column 12: duplicate key `<redacted: 88 characters>`",
            ),
            (
                refusal_of_pools_file(&format!(
                    "[pools.\"{closer}\"]\nkind = \"credits\"\nkind = \"credits\"\n"
                )),
                "line 3, column 1: duplicate key `kind` in table `<redacted: 88 characters>`",
            ),
            (
                refusal_of_pools_file(&format!(
                    "[pools.\"{split}\"]\nkind = \"credits\"\nkind = \"credits\"\n"
                )),
                "line 3, column 1: duplicate key `kind` in table `<redacted: 74 characters>`",
            ),
            (
                refusal_of_pools_file("[pools.\"q` in table `r\"]\nk = 1\nk = 2\n"),
                "line 3, column 1: duplicate key `k` in table `<redacted: 20 characters>`",
            ),
            (
                refusal_of_pools_file("[pools.\"a`b`cc\"]\n[pools.\"a`b`cc\"]\n"),
                "line 2, column 1: invalid table header\nduplicate key `\"a`b`cc\"` in table `pools`",
            ),
            (
                refusal_of_pools_file("[pools.\"x` in table `y\"]\n[pools.\"x` in table `y\"]\n"),
                "line 2, column 1: invalid table header\nduplicate key `\"x` in table `y\"` in table \
                 `pools`",
            ),
            (
                refusal_of_pools_file("[pools.p]\n\"x=y`z\" = 1\n\"x=y`z\" = 2\n"),
                "line 3, column 1: duplicate key `x=y`z` in table `pools.p`",
            ),
            (
                refusal_of_pools_file(&format!("[pools.p]\r\n\"{a1}\" = 1\r\n\"{a1}\" = 2\r\n")),
                "line 3, column 1: duplicate key `<redacted: 71 characters>` in table `pools.p`",
            ),
            (
                refusal_of_pools_file(&format!("[pools.{pool}]\r\n[pools.{pool}]\r\n")),
                "line 2, column 1: invalid table header\nduplicate key `<redacted: 24 characters>` \
                 in table `pools`",
            ),
            (
                refusal_of_repo_file(&format!("[t]\n\"{equals}\".k = 1\n\"{equals}\".k = 2\n")),
                "line 3, column 1: duplicate key `k` in table `t`",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                refused == expected,
                "row {row}: the key is matched to the file and each name measured whole"
            );
        }
    }

    #[test]
    fn a_repeated_header_names_its_table_to_sixteen_characters() {
        for (name, said) in [
            ("h".repeat(16), "h".repeat(16)),
            ("h".repeat(17), "<redacted: 17 characters>".to_owned()),
            ("g".repeat(24), "<redacted: 24 characters>".to_owned()),
            (
                format!("\"{} \"", "a".repeat(13)),
                format!("\"{} \"", "a".repeat(13)),
            ),
        ] {
            assert!(
                refusal_of_pools_file(&format!("[pools.{name}]\n[pools.{name}]\n"))
                    == format!(
                        "line 2, column 1: invalid table header\nduplicate key `{said}` in table \
                         `pools`"
                    ),
                "a repeated header names its table to sixteen characters"
            );
        }
        assert!(
            refusal_of_repo_file(&format!("[\"{0} \"]\n[\"{0} \"]\n", "a".repeat(15)))
                == "line 2, column 1: invalid table header\nduplicate key `<redacted: 18 characters>` \
                    in document root",
            "a repeated header's name is counted as the message shows it"
        );
    }

    #[test]
    fn a_run_that_fits_no_reading_or_two_is_withheld() {
        assert!(
            refusal_of_repo_file("[t]\n\"k` in table `t\".k = 1\n\"k` in table `t\".k = 2\n")
                == "line 3, column 1: duplicate key `<redacted: 14 characters>`",
            "a run two readings fit is withheld"
        );
        assert!(
            redacted(
                "invalid table header\nduplicate key `zz` in table `pools`",
                Some(("[pools.p]\n[pools.p]\n", 10))
            ) == "invalid table header\nduplicate key `<redacted: 19 characters>`",
            "a header message whose key is not the file's is withheld"
        );
        let private = "\"$__toml_private_datetime\" = \"2000-01-01\" # =";
        let u = "u".repeat(28);
        let outer = format!("\"$__toml_private_datetime` in table `{u}\"");
        let long = "a".repeat(1100);
        for (row, (refused, count)) in [
            (
                refusal_of_repo_file(&format!("[t]\npart.{private}\npart.{private}\n")),
                37,
            ),
            (
                refusal_of_repo_file(&format!("[{u}]\n{outer}.{private}\n{outer}.{private}\n")),
                64,
            ),
            (
                refusal_of_repo_file(&format!("[t]\n{long}.k = 1\n{long}.k = 2\n")),
                14,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                refused
                    == format!("line 3, column 1: duplicate key `<redacted: {count} characters>`"),
                "row {row}: a key the reader cannot confirm is withheld whole"
            );
        }
        for (message, count) in [
            (
                format!("duplicate key `a`b`{}` in table `d`", "c".repeat(48)),
                65,
            ),
            (
                format!(
                    "duplicate key `\"a`b`{}\"` in table `pools`",
                    "c".repeat(20)
                ),
                43,
            ),
            (
                "duplicate key `x` in table ` in table `pools.p`".to_owned(),
                31,
            ),
        ] {
            assert!(
                redacted(&message, None)
                    == format!("duplicate key `<redacted: {count} characters>`"),
                "a run with no file to read is withheld whole"
            );
        }
    }

    #[test]
    fn a_name_is_counted_in_characters() {
        let named = "\u{e9}".repeat(64);
        let long = "\u{e9}".repeat(65);
        assert!(
            bounded_name(&named) == named,
            "64 characters of two bytes each are named"
        );
        assert!(
            bounded_name(&long) == "<redacted: 65 characters>",
            "65 characters are redacted to their count"
        );
        assert!(
            refusal_of_pools_file(&format!("[pools.p]\n\"{named}\" = 1\n\"{named}\" = 2\n"))
                == format!("line 3, column 1: duplicate key `{named}` in table `pools.p`"),
            "a repeated key of 64 characters is named"
        );
        assert!(
            refusal_of_pools_file(&format!("[pools.p]\n\"{long}\" = 1\n\"{long}\" = 2\n"))
                == "line 3, column 1: duplicate key `<redacted: 65 characters>` in table `pools.p`",
            "a repeated key of 65 characters is redacted to its count"
        );
    }

    #[test]
    fn an_unknown_variant_in_a_file_is_held_to_sixteen_characters() {
        let pin = |tier: &str| refusal_of_repo_file(&format!("[[pins]]\ntier = \"{tier}\"\n"));
        let list = "expected one of `small`, `mid`, `frontier`";
        for (row, (tier, named)) in [
            ("abcdefghijklmnop", "abcdefghijklmnop"),
            ("abcdefg`ijklmnop", "abcdefg`ijklmnop"),
            ("abcdefghijklmnopq", "<redacted: 17 characters>"),
            (
                "aaaaaaaaaaaaaaaa`bbbbbbbbbbbbbbbb",
                "<redacted: 33 characters>",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                pin(tier) == format!("line 2, column 8: unknown variant `{named}`, {list}"),
                "row {row}: the variant a pin's tier names is held to 16 characters"
            );
        }
    }

    #[test]
    fn a_withheld_run_is_counted_in_characters() {
        let far = " ".repeat(1100);
        assert!(
            refusal_of_repo_file(&format!("[\"\u{e9}\"]\nk = 1\nk{far}= 2\n"))
                == "line 3, column 1: duplicate key `<redacted: 14 characters>`",
            "a run of 14 characters and 15 bytes is withheld by its characters"
        );
    }

    #[test]
    fn the_key_lookup_takes_at_most_1025_bytes_of_its_line() {
        let long = format!("k{}= 2\n", " ".repeat(1 << 20));
        assert!(
            key_line(&long, 0).map(str::len) == Some(1025),
            "a line longer than 1,025 bytes is cut at 1,025"
        );
        let split = format!("k{}\u{e9} = 2\n", " ".repeat(1023));
        assert!(
            key_line(&split, 0).map(str::len) == Some(1024),
            "a character the cut would split is left out whole"
        );
        assert!(
            key_line("[t]\nk = 1\r\nk = 2\n", 4) == Some("k = 1"),
            "a shorter line ends at its line ending"
        );
        assert!(
            key_line("k = 1", 6).is_none() && key_line("\u{e9} = 1", 1).is_none(),
            "a start past the end or inside a character gives no line"
        );
    }

    #[test]
    fn a_line_is_cut_before_its_ending_is_found() {
        let crlf = format!("k{}\r\n= 2\n", " ".repeat(1023));
        assert!(
            key_line(&crlf, 0) == crlf.get(..1025),
            "a line ending the cut splits keeps its carriage return"
        );
    }

    #[test]
    fn an_equals_sign_1024_bytes_along_is_read_and_one_further_is_not() {
        let at = " ".repeat(1023);
        assert!(
            refusal_of_repo_file(&format!("[t]\nk = 1\nk{at}= 2\n"))
                == "line 3, column 1: duplicate key `k` in table `t`",
            "an `=` 1,024 bytes past the error's start is read"
        );
        let past = " ".repeat(1024);
        assert!(
            refusal_of_repo_file(&format!("[t]\nk = 1\nk{past}= 2\n"))
                == "line 3, column 1: duplicate key `<redacted: 14 characters>`",
            "an `=` 1,025 bytes past it is not"
        );
    }

    #[test]
    fn an_array_header_that_repeats_a_table_is_read_from_its_first_byte() {
        assert!(
            refusal_of_pools_file("[pools.dev]\n[[pools.dev]]\n")
                == "line 2, column 1: invalid table header\nduplicate key `dev` in table `pools`",
            "an array header that repeats a table names it at its first byte"
        );
    }

    #[test]
    fn an_indented_repeated_key_is_read_from_where_the_error_starts() {
        let indent = " ".repeat(1025);
        assert!(
            refusal_of_repo_file(&format!("[t]\nk = 1\n{indent}k = 2\n"))
                == "line 3, column 1026: duplicate key `k` in table `t`",
            "an indented repeated key is read from where the error starts"
        );
    }

    fn reading_of_pools_file(text: &str) -> (Option<String>, Vec<String>) {
        let mut warnings = Vec::new();
        let adapter = |agent: &str| agent != "nonexistent";
        let refusal = match read_pools(Some(&holding("pools.toml", text)), &adapter, &mut warnings)
        {
            Ok(_) => None,
            Err(UpstrokeError::Config { message, .. }) => Some(message),
            Err(_) => panic!("a refusal is a configuration error"),
        };
        (refusal, warnings)
    }

    #[test]
    fn every_message_about_a_pool_names_one_past_sixty_four_characters_by_its_length() {
        let long = "p".repeat(70);
        let run = "p".repeat(65);
        let shown = "[pools.<redacted: 70 characters>]";
        let base = "kind = \"credits\"\nagent = \"claude-code\"\n";
        for (row, body) in [
            format!("{base}reserve = \"x\"\n"),
            "agent = \"claude-code\"\n".to_owned(),
            "kind = \"zzz\"\nagent = \"claude-code\"\n".to_owned(),
            "kind = \"credits\"\n".to_owned(),
            "kind = \"subscription-window\"\nagent = \"claude-code\"\nwindow = \"abc\"\n"
                .to_owned(),
            format!("{base}sources = [\"zzz\"]\n"),
            format!("{base}safety_margin = 1.5\n"),
            format!("{base}monthly_allowance = 9007199254740993\n"),
            format!("{base}monthly_allowance = true\n"),
            format!("{base}monthly_allowance = -1\n"),
            format!("{base}usage_token_env = \"X\"\n"),
            format!("{base}colour = 1\n"),
            "kind = \"api-key\"\nagent = \"claude-code\"\nusage_provider = \"anthropic-cost\"\n"
                .to_owned(),
            "kind = \"credits\"\nagent = \"nonexistent\"\n".to_owned(),
        ]
        .into_iter()
        .enumerate()
        {
            let row = row + 1;
            let (short_refusal, short_warnings) =
                reading_of_pools_file(&format!("[pools.p]\n{body}"));
            let (long_refusal, long_warnings) =
                reading_of_pools_file(&format!("[pools.{long}]\n{body}"));
            if row <= 11 {
                assert!(
                    short_refusal
                        .as_deref()
                        .is_some_and(|text| text.contains("[pools.p]")),
                    "row {row}: the short reading's refusal names the pool"
                );
            } else {
                assert!(
                    short_refusal.is_none()
                        && short_warnings.iter().any(|text| text.contains("[pools.p]")),
                    "row {row}: the short reading loads, and a warning names the pool"
                );
            }
            assert!(
                long_refusal == short_refusal.map(|text| text.replace("[pools.p]", shown)),
                "row {row}: the long reading's refusal is the short one's, the name by its length"
            );
            assert!(
                long_warnings
                    == short_warnings
                        .iter()
                        .map(|text| text.replace("[pools.p]", shown))
                        .collect::<Vec<_>>(),
                "row {row}: the long reading's warnings are the short one's, the name by its length"
            );
            assert!(
                !long_refusal
                    .iter()
                    .chain(&long_warnings)
                    .any(|text| text.contains(&run)),
                "row {row}: nothing in the long reading holds a run of 65 `p`"
            );
        }

        assert!(
            refusal_of_pools_file(&format!("[pools.{long}]\nkind = \"credits\"\n"))
                == format!("{shown} has no `agent`"),
            "a3: a pool with no `agent` is named by its length"
        );
        assert!(
            refusal_of_pools_file(&format!("[pools.{long}]\n{base}reserve = \"x\"\n")).starts_with(
                &format!("{shown}: invalid type: string \"x\", expected f64 (")
            ),
            "a3t: a field of the wrong type is refused naming the pool by its length"
        );
    }

    #[test]
    fn a_pool_name_is_named_whole_to_sixty_four_characters_and_the_pool_keeps_it() {
        let no_agent =
            |key: &str| refusal_of_pools_file(&format!("[pools.{key}]\nkind = \"credits\"\n"));
        let wide = "\u{e9}".repeat(64);
        let face = "\u{1f600}".repeat(64);
        for (row, (key, name)) in [
            ("s".repeat(17), "s".repeat(17)),
            (
                "personal-max-workstation".to_owned(),
                "personal-max-workstation".to_owned(),
            ),
            ("q".repeat(64), "q".repeat(64)),
            (format!("\"{wide}\""), wide),
            (format!("\"{face}\""), face),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                no_agent(&key) == format!("[pools.{name}] has no `agent`"),
                "row {row}: a name of 64 characters or fewer is named whole"
            );
        }

        let spaced = format!("{} ", "q".repeat(64));
        for (row, key) in [
            "r".repeat(65),
            format!("\"{}\"", "\u{e9}".repeat(65)),
            format!("\"{spaced}\""),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                no_agent(&key) == "[pools.<redacted: 65 characters>] has no `agent`",
                "row {row}: a name of 65 characters is named by its length"
            );
        }

        let long = "p".repeat(70);
        let body = "kind = \"credits\"\nagent = \"claude-code\"\n";
        assert!(
            refusal_of_pools_file(&format!(
                "[pools.first]\n{body}\n[pools.{long}]\nkind = \"credits\"\n"
            )) == "[pools.<redacted: 70 characters>] has no `agent`",
            "the second of two pools is named by its length"
        );

        let mut warnings = Vec::new();
        let Ok(pools) = read_pools(
            Some(&holding("pools.toml", &format!("[pools.{long}]\n{body}"))),
            &any_adapter,
            &mut warnings,
        ) else {
            panic!("a pool named in 70 characters loads");
        };
        assert!(
            matches!(pools.as_slice(), [pool] if pool.name == long) && warnings.is_empty(),
            "the pool keeps its 70-character name, with no warning"
        );
    }
}
