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
        .filter(|agent| !agent.trim().is_empty())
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
mod tests;
