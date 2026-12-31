// Allowlist placement: the funnel section of `effects/allowlist.toml`, which
// carries this module's review clause. `effect_site_inventory.mechanism` (2).
#![allow(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::UpstrokeError;

pub mod terminal;
mod thread_barriers;

use self::thread_barriers::THREAD_BARRIERS;

pub fn tail(text: &str, max: usize) -> String {
    let trimmed = text.trim();
    if trimmed.len() <= max {
        return trimmed.to_owned();
    }
    let start = trimmed.len() - max;
    let start = (start..trimmed.len())
        .find(|i| trimmed.is_char_boundary(*i))
        .unwrap_or(trimmed.len());
    format!("…{}", &trimmed[start..])
}

pub fn head(text: &str, max: usize) -> String {
    let trimmed = text.trim();
    if trimmed.len() <= max {
        return trimmed.to_owned();
    }
    let end = (0..=max)
        .rev()
        .find(|i| trimmed.is_char_boundary(*i))
        .unwrap_or(0);
    format!("{}…", &trimmed[..end])
}

pub fn fence_for(payload: &str) -> String {
    let mut longest = 0usize;
    let mut current = 0usize;
    for ch in payload.chars() {
        if ch == '`' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    "`".repeat(longest.max(2) + 1)
}

pub fn filename_component(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    out.truncate(64);
    if out.trim_matches(['.', '-']).is_empty() {
        return "x".to_owned();
    }
    out
}

pub fn executable_extensions() -> Vec<String> {
    if !cfg!(windows) {
        return vec![String::new()];
    }
    let mut exts = vec![String::new()];
    match std::env::var("PATHEXT") {
        Ok(pathext) if !pathext.trim().is_empty() => {
            exts.extend(
                pathext
                    .split(';')
                    .map(|e| e.trim().to_ascii_lowercase())
                    .filter(|e| e.starts_with('.')),
            );
        }
        _ => exts.extend([".exe", ".cmd", ".bat", ".com"].map(str::to_owned)),
    }
    exts
}

pub fn probe_extensions(base: &Path) -> Option<PathBuf> {
    for ext in executable_extensions() {
        let candidate = if ext.is_empty() {
            base.to_path_buf()
        } else {
            let mut with_ext = base.as_os_str().to_owned();
            with_ext.push(&ext);
            PathBuf::from(with_ext)
        };
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The operator's `.upstroke` folder, in the home folder that HOME names, on
/// Windows USERPROFILE. The other of the two is asked only when that one isn't
/// set, because the programs upstroke starts get both as they are: with another
/// home than theirs, a relative HOME would lead only them into the checkout.
///
/// `None` when the variable that decides holds no absolute path. An empty or
/// relative value would name a folder inside the current directory.
pub fn user_upstroke_dir() -> Option<PathBuf> {
    let [first, other] = if cfg!(windows) {
        ["USERPROFILE", "HOME"]
    } else {
        ["HOME", "USERPROFILE"]
    };
    let home = PathBuf::from(std::env::var_os(first).or_else(|| std::env::var_os(other))?);
    home.is_absolute().then(|| home.join(".upstroke"))
}

pub(crate) fn claude_oauth_token_env(key: &str) -> Option<std::ffi::OsString> {
    (key == "CLAUDE_CODE_OAUTH_TOKEN")
        .then(|| std::env::var_os(key))
        .flatten()
}

pub(crate) fn host_process_environment() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    std::env::vars_os().collect()
}

pub fn find_program(name: &str) -> Option<PathBuf> {
    let candidate = Path::new(name);
    if candidate.is_absolute() {
        return probe_extensions(candidate);
    }
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if let Some(found) = probe_extensions(&dir.join(name)) {
            return Some(found);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DurableStep {
    Wrote,
    Flushed,
    SyncedData,
    Truncated,
    Staged,
    DirectoryCreated,
    GroupGiven,
    SyncedFile,
    Renamed,
    SyncedDirectory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryObserved {
    pub path: PathBuf,
    pub present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableRecord {
    pub step: DurableStep,
    pub path: PathBuf,
    pub len: u64,
    pub mode: Option<u32>,
    pub mode_after: Option<u32>,
    pub entry: Option<EntryObserved>,
}

#[derive(Debug, Clone, Default)]
pub struct DurabilityLedger(Option<std::sync::Arc<std::sync::Mutex<Vec<DurableRecord>>>>);

impl DurabilityLedger {
    #[must_use]
    pub fn off() -> Self {
        Self(None)
    }

    #[must_use]
    pub fn recording() -> Self {
        Self(Some(std::sync::Arc::new(std::sync::Mutex::new(Vec::new()))))
    }

    #[must_use]
    pub fn is_recording(&self) -> bool {
        self.0.is_some()
    }

    pub fn record(&self, step: DurableStep, path: &Path, len: u64) {
        if !self.is_recording() {
            return;
        }
        self.push(DurableRecord {
            step,
            path: path.to_path_buf(),
            len,
            mode: permission_bits(path),
            mode_after: None,
            entry: None,
        });
    }

    pub fn record_transition(
        &self,
        step: DurableStep,
        path: &Path,
        mode: Option<u32>,
        mode_after: Option<u32>,
    ) {
        if !self.is_recording() {
            return;
        }
        self.push(DurableRecord {
            step,
            path: path.to_path_buf(),
            len: 0,
            mode,
            mode_after,
            entry: None,
        });
    }

    pub fn record_entry(&self, step: DurableStep, path: &Path, entry: EntryObserved) {
        if !self.is_recording() {
            return;
        }
        self.push(DurableRecord {
            step,
            path: path.to_path_buf(),
            len: 0,
            mode: permission_bits(path),
            mode_after: None,
            entry: Some(entry),
        });
    }

    fn push(&self, record: DurableRecord) {
        if let Some(log) = &self.0 {
            log.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(record);
        }
    }

    #[must_use]
    pub fn records(&self) -> Vec<DurableRecord> {
        self.0.as_ref().map_or_else(Vec::new, |log| {
            log.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        })
    }

    #[must_use]
    pub fn records_for(&self, path: &Path) -> Vec<DurableRecord> {
        self.records()
            .into_iter()
            .filter(|record| record.path == path)
            .collect()
    }

    #[must_use]
    pub fn steps(&self) -> Vec<DurableStep> {
        self.records()
            .into_iter()
            .map(|record| record.step)
            .collect()
    }

    pub fn clear(&self) {
        if let Some(log) = &self.0 {
            log.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
        }
    }
}

#[cfg(unix)]
fn permission_bits(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path)
        .ok()
        .map(|metadata| metadata.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn permission_bits(_path: &Path) -> Option<u32> {
    None
}

pub fn read_file_bounded(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let bound = file.metadata()?.len();
    let mut bytes = Vec::new();
    file.by_ref().take(bound).read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn write_text(path: &Path, content: &str) -> Result<(), UpstrokeError> {
    std::fs::write(path, content).map_err(|source| UpstrokeError::Io {
        path: path.to_path_buf(),
        source,
    })
}

static BARRIERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn barriers_performed() -> u64 {
    BARRIERS.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BarrierCounts {
    pub file: u64,
    pub directory: u64,
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn barriers_on_this_thread() -> BarrierCounts {
    THREAD_BARRIERS.with(std::cell::Cell::get)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BarrierHalf {
    File,
    Directory,
}

fn count_barrier(half: BarrierHalf) {
    BARRIERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    THREAD_BARRIERS.with(|counts| {
        let mut current = counts.get();
        match half {
            BarrierHalf::File => current.file += 1,
            BarrierHalf::Directory => current.directory += 1,
        }
        counts.set(current);
    });
}

pub(crate) fn fsync_file(file: &std::fs::File) -> std::io::Result<()> {
    count_barrier(BarrierHalf::File);
    file.sync_all()
}

pub(crate) fn fsync_file_at(file: &std::fs::File, path: &Path) -> std::io::Result<()> {
    if let Some(fault) = injected_barrier_fault(path, BarrierHalf::File) {
        count_barrier(BarrierHalf::File);
        return Err(fault);
    }
    fsync_file(file)
}

/// Process-wide test-only durability-barrier fault registry keyed by path.
/// Guarded by a mutex for rare test arm/disarm writes; `ARMED_BARRIER_FAULT_COUNT`
/// is the atomic fast path so production barrier reads avoid locking when zero.
static ARMED_BARRIER_FAULTS: std::sync::Mutex<Vec<(PathBuf, FaultScope)>> =
    std::sync::Mutex::new(Vec::new());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FaultScope {
    Exactly,
    FilesWithin,
}

static ARMED_BARRIER_FAULT_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg_attr(not(test), allow(dead_code))]
#[must_use = "the fault is armed only while the guard is held"]
pub(crate) struct BarrierFault {
    path: PathBuf,
    scope: FaultScope,
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fail_barriers_at(path: &Path) -> BarrierFault {
    arm_barrier_fault(path, FaultScope::Exactly)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fail_file_barriers_within(dir: &Path) -> BarrierFault {
    arm_barrier_fault(dir, FaultScope::FilesWithin)
}

fn arm_barrier_fault(path: &Path, scope: FaultScope) -> BarrierFault {
    ARMED_BARRIER_FAULTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((path.to_path_buf(), scope));
    ARMED_BARRIER_FAULT_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    BarrierFault {
        path: path.to_path_buf(),
        scope,
    }
}

impl Drop for BarrierFault {
    fn drop(&mut self) {
        let mut armed = ARMED_BARRIER_FAULTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(index) = armed
            .iter()
            .position(|(armed, scope)| *armed == self.path && *scope == self.scope)
        {
            armed.remove(index);
            ARMED_BARRIER_FAULT_COUNT.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

fn injected_barrier_fault(path: &Path, half: BarrierHalf) -> Option<std::io::Error> {
    if ARMED_BARRIER_FAULT_COUNT.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return None;
    }
    let armed = ARMED_BARRIER_FAULTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let resolved = std::fs::canonicalize(path).ok();
    armed
        .iter()
        .any(|(armed, scope)| match scope {
            FaultScope::Exactly => {
                armed == path
                    || (resolved.is_some() && std::fs::canonicalize(armed).ok() == resolved)
            }
            FaultScope::FilesWithin => {
                half == BarrierHalf::File
                    && (path.starts_with(armed)
                        || (resolved.is_some()
                            && std::fs::canonicalize(armed).ok().is_some_and(|armed| {
                                resolved
                                    .as_ref()
                                    .is_some_and(|resolved| resolved.starts_with(armed))
                            })))
            }
        })
        .then(|| {
            std::io::Error::other(format!(
                "injected barrier fault at {}: the durability barrier was refused",
                path.display()
            ))
        })
}

pub(crate) fn fsync_dir(dir: &Path) -> std::io::Result<()> {
    count_barrier(BarrierHalf::Directory);
    if let Some(fault) = injected_barrier_fault(dir, BarrierHalf::Directory) {
        return Err(fault);
    }
    #[cfg(unix)]
    {
        std::fs::File::open(dir)?.sync_all()
    }
    #[cfg(windows)]
    {
        windows_fsync_dir(dir, WINDOWS_DIRECTORY_ACCESS)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = dir;
        Ok(())
    }
}

#[cfg(windows)]
const WINDOWS_DIRECTORY_ACCESS: u32 =
    windows_sys::Win32::Foundation::GENERIC_READ | windows_sys::Win32::Foundation::GENERIC_WRITE;

#[cfg(windows)]
fn windows_fsync_dir(dir: &Path, access: u32) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;

    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FlushFileBuffers, OPEN_EXISTING,
    };

    let mut wide: Vec<u16> = dir.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a directory path with an interior NUL cannot be opened",
        ));
    }
    wide.push(0);

    // Shared for read, write and delete: this handle exists for one flush and
    // must not be able to stop a concurrent command from using the directory.
    // SAFETY: `wide` is a live NUL-terminated UTF-16 path that outlives the
    // call, and the two pointer arguments are the documented "no security
    // attributes" and "no template" nulls.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `handle` is a live directory handle this function owns.
    let flushed = unsafe { FlushFileBuffers(handle) };
    let outcome = if flushed == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    };
    // SAFETY: same handle, closed exactly once, and not used afterwards.
    let _ = unsafe { CloseHandle(handle) };
    outcome
}

pub fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), UpstrokeError> {
    let json = serde_json::to_string_pretty(value).map_err(|e| UpstrokeError::Parse {
        message: format!("serializing {}: {e}", path.display()),
    })?;
    write_text(path, &(json + "\n"))
}

pub mod duration_millis {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Duration, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_u64(u64::try_from(value.as_millis()).unwrap_or(u64::MAX))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Duration, D::Error> {
        Ok(Duration::from_millis(u64::deserialize(input)?))
    }
}

pub fn rfc3339_utc_now() -> String {
    rfc3339_utc(unix_seconds_now())
}

pub(crate) fn unix_seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

pub(crate) fn rfc3339_utc(unix_seconds: u64) -> String {
    let days = i64::try_from(unix_seconds / 86_400).unwrap_or(0);
    let second_of_day = unix_seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        second_of_day / 3600,
        (second_of_day % 3600) / 60,
        second_of_day % 60
    )
}

pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    (year + i64::from(month <= 2), month, day)
}

pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        (Ok(_), Err(_)) | (Err(_), Ok(_)) => false,
        (Err(left_error), Err(right_error)) => panic!(
            "neither `{}` ({left_error}) nor `{}` ({right_error}) resolves, so no comparison \
             of the two says anything",
            left.display(),
            right.display()
        ),
    }
}

#[cfg(test)]
pub(crate) mod test_ambient {
    use std::ffi::{OsStr, OsString};
    use std::time::{Instant, SystemTime};

    pub(crate) fn instant_now() -> Instant {
        Instant::now()
    }

    pub(crate) fn system_time_now() -> SystemTime {
        SystemTime::now()
    }

    pub(crate) fn env_var(key: &str) -> Result<String, std::env::VarError> {
        std::env::var(key)
    }

    pub(crate) fn env_var_os(key: impl AsRef<OsStr>) -> Option<OsString> {
        std::env::var_os(key)
    }

    pub(crate) fn env_vars_os() -> Vec<(OsString, OsString)> {
        std::env::vars_os().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_truncates_on_char_boundaries() {
        assert_eq!(tail("  short  ", 400), "short");
        let long = "a".repeat(500);
        let cut = tail(&long, 400);
        assert!(cut.starts_with('…') && cut.len() < 500);
        let multi = "é".repeat(300);
        let cut = tail(&multi, 401);
        assert!(cut.chars().all(|c| c == 'é' || c == '…'));
    }

    #[test]
    fn tail_never_slices_mid_char_for_tiny_limits() {
        assert_eq!(tail("é", 1), "…");
        assert_eq!(tail("aé", 1), "…");
    }

    #[test]
    fn filename_component_neutralizes_hostile_names() {
        assert_eq!(filename_component("lint:fast"), "lint-fast");
        assert_eq!(filename_component("unit/fast"), "unit-fast");
        assert_eq!(filename_component("a\\b"), "a-b");
        assert_eq!(filename_component(".."), "x");
        assert_eq!(filename_component("check"), "check");
        assert!(filename_component(&"x".repeat(200)).len() <= 64);
    }

    #[test]
    fn find_program_resolves_real_tools_and_misses_fake_ones() {
        assert!(find_program("git").is_some(), "git is on PATH in this repo");
        assert!(find_program("upstroke-definitely-not-real-xyz").is_none());
    }

    #[test]
    fn timestamps_are_rfc3339_utc() {
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_utc(1_000_000_000), "2001-09-09T01:46:40Z");
        assert_eq!(rfc3339_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(rfc3339_utc(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(rfc3339_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339_utc(86_399), "1970-01-01T23:59:59Z");
        assert_eq!(rfc3339_utc(86_400), "1970-01-02T00:00:00Z");
    }

    #[test]
    fn timestamps_sort_chronologically_as_strings() {
        let mut stamps = [
            rfc3339_utc(1_700_000_000),
            rfc3339_utc(0),
            rfc3339_utc(951_782_400),
        ];
        stamps.sort();
        assert_eq!(
            stamps,
            [
                rfc3339_utc(0),
                rfc3339_utc(951_782_400),
                rfc3339_utc(1_700_000_000)
            ]
        );
        assert_eq!(rfc3339_utc_now().len(), "1970-01-01T00:00:00Z".len());
    }

    #[test]
    fn days_from_civil_gives_known_day_counts() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(days_from_civil(1970, 1, 2), 1);
        assert_eq!(days_from_civil(2000, 1, 1), 10_957);
        assert_eq!(days_from_civil(2000, 2, 29), 11_016);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(2024, 2, 29), 19_782);
        assert_eq!(days_from_civil(2026, 1, 1), 20_454);
        assert_eq!(days_from_civil(2026, 11, 11), 20_768);
        assert_eq!(days_from_civil(1900, 1, 1), -25_567);
        assert_eq!(days_from_civil(1900, 2, 28), -25_509);
        assert_eq!(days_from_civil(1900, 3, 1), -25_508);
        assert_eq!(days_from_civil(2100, 1, 1), 47_482);
        assert_eq!(days_from_civil(2100, 3, 1), 47_541);
    }

    #[test]
    fn days_from_civil_inverts_civil_from_days_across_leap_years_and_centuries() {
        for days in -100_000..=100_000 {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(
                days_from_civil(year, month, day),
                days,
                "{year}-{month}-{day}"
            );
        }
        for (year, month, day) in [
            (1600, 2, 29),
            (1700, 2, 28),
            (1700, 3, 1),
            (1900, 2, 28),
            (1900, 3, 1),
            (1999, 12, 31),
            (2000, 2, 29),
            (2000, 12, 31),
            (2024, 2, 29),
            (2100, 2, 28),
            (2100, 3, 1),
            (2400, 2, 29),
        ] {
            assert_eq!(
                civil_from_days(days_from_civil(year, month, day)),
                (year, month, day)
            );
        }
    }

    #[test]
    fn a_day_the_month_does_not_have_fails_the_round_trip() {
        for (year, month, day, lands_on) in [
            (1900, 2, 29, (1900, 3, 1)),
            (2100, 2, 29, (2100, 3, 1)),
            (2027, 2, 29, (2027, 3, 1)),
            (2026, 11, 31, (2026, 12, 1)),
            (2026, 4, 31, (2026, 5, 1)),
            (2026, 11, 0, (2026, 10, 31)),
        ] {
            assert_eq!(
                civil_from_days(days_from_civil(year, month, day)),
                lands_on,
                "{year}-{month}-{day}"
            );
        }
    }

    /// A scratch tree for one test, guarded by the token that authorises its
    /// deletion.
    ///
    /// Each of these fixtures built `temp_dir()/upstroke-util-<what>-<pid>`,
    /// pre-cleaned it with a discarded `remove_dir_all` before it had any
    /// claim on the name (`PR64-CLEANUP-003-SCRATCH-PRECLEAN`) and, on the
    /// runs that matter -- the failing ones, where the teardown below the
    /// assertions never runs -- left the root behind
    /// (`PR7-SCRATCH-FIXTURE-LEAK`). `acquire` refuses an occupied root
    /// rather than emptying it, keys on a ULID no recycled pid can supply,
    /// and reclaims on drop however the test ends.
    ///
    /// **Bind the guard to a live local**: `let _ = scratch("x")` drops it at
    /// the end of that statement and deletes the fixture.
    fn scratch(tag: &str) -> crate::rundir::scratch_tree::ScratchTree {
        let parent = std::env::temp_dir();
        match crate::rundir::scratch_tree::acquire(&parent, tag) {
            Ok(tree) => tree,
            Err(refusal) => panic!(
                "a scratch tree for `{tag}` under {}: {refusal:?}",
                parent.display()
            ),
        }
    }

    /// The four places in a row's scratch tree: the name, the folder below the
    /// tree, and the `run_usd` that the place's machine-level settings set.
    #[cfg(unix)]
    const HOME_RULE_PLACES: [(&str, &str, f64); 4] = [
        ("checkout", "checkout", 1.5),
        ("sub", "checkout/sub", 2.5),
        ("first", "first", 3.5),
        ("second", "second", 4.5),
    ];

    /// The rows: the name, HOME, USERPROFILE, and the home that is expected.
    /// `first` and `second` stand for the absolute paths of those two homes, and
    /// every other value is set as it is written here.
    #[cfg(unix)]
    const HOME_RULE_ROWS: [(&str, &str, &str, Option<&str>); 6] = [
        ("empty, empty", "", "", None),
        ("relative, empty", "sub", "", None),
        ("relative, relative", ".", "sub", None),
        ("empty, first", "", "first", None),
        ("relative, first", "sub", "first", None),
        ("first, second", "first", "second", Some("first")),
    ];

    /// The variables [`home_rule_child`] is told its row's name, its checkout and
    /// the home that is expected by. Without all three it does nothing. The last
    /// one is empty when no home is expected.
    #[cfg(unix)]
    const HOME_RULE_ROW: &str = "UPSTROKE_TEST_HOME_RULE_ROW";
    #[cfg(unix)]
    const HOME_RULE_CHECKOUT: &str = "UPSTROKE_TEST_HOME_RULE_CHECKOUT";
    #[cfg(unix)]
    const HOME_RULE_EXPECTED: &str = "UPSTROKE_TEST_HOME_RULE_EXPECTED";

    /// The line [`home_rule_child`] prints last, so that a child which did
    /// nothing cannot pass for one that held its row.
    #[cfg(unix)]
    fn home_rule_line(row: &str) -> String {
        format!("home_rule_child held the row `{row}`")
    }

    /// Every row is run, and those that failed are reported together.
    #[cfg(unix)]
    #[test]
    fn a_home_that_is_not_an_absolute_path_is_no_home() {
        use std::ffi::OsStr;

        let mut failures = Vec::new();
        for (row, home, profile, expected) in HOME_RULE_ROWS {
            let scratch = scratch("util-home-rule");
            let tree = scratch.path();
            let mut files = Vec::new();
            for (place, folder, run_usd) in HOME_RULE_PLACES {
                let state = tree.join(folder).join(".upstroke");
                std::fs::create_dir_all(&state).expect("a place's `.upstroke` folder");
                let pools = format!(
                    "[pools.{place}]\nkind = \"subscription-window\"\nagent = \"claude-code\"\n"
                );
                let settings = format!("[budgets]\nrun_usd = {run_usd}\n");
                for (name, text, connect_writes) in [
                    ("pools.toml", pools, expected == Some(place)),
                    (crate::config::MACHINE_SETTINGS, settings, false),
                ] {
                    let path = state.join(name);
                    std::fs::write(&path, &text).expect("a place's file");
                    files.push((path, text, connect_writes));
                }
            }

            let value = |written: &str| match written {
                "first" | "second" => tree.join(written),
                _ => PathBuf::from(written),
            };
            let child = crate::agent::proc::test_support::run_test_isolated(
                "util::tests::home_rule_child",
                &[
                    ("HOME", value(home).as_os_str()),
                    ("USERPROFILE", value(profile).as_os_str()),
                    (HOME_RULE_ROW, OsStr::new(row)),
                    (HOME_RULE_CHECKOUT, tree.join("checkout").as_os_str()),
                    (HOME_RULE_EXPECTED, OsStr::new(expected.unwrap_or(""))),
                ],
                std::time::Duration::from_secs(60),
            );

            if !(child.status.is_some_and(|status| status.success())
                && child.stdout.contains("1 passed")
                && child.stderr.contains(&home_rule_line(row)))
            {
                failures.push(format!("`{row}`: the child did not hold its row: {child}"));
            }
            for (path, text, connect_writes) in files {
                let bytes = std::fs::read(&path)
                    .unwrap_or_else(|error| panic!("`{row}`: {}: {error}", path.display()));
                if (bytes != text.as_bytes()) != connect_writes {
                    failures.push(format!(
                        "`{row}`: {} {}",
                        path.display(),
                        if connect_writes {
                            "is the home's pools file, and `connect` did not write it"
                        } else {
                            "is not the home's pools file, and it changed"
                        }
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The child of the test above: in its row's checkout, what the callers of
    /// [`user_upstroke_dir`] do, and the function itself last, so that a failure
    /// shows what a wrong home leads to.
    #[cfg(unix)]
    #[test]
    #[ignore = "subprocess helper"]
    fn home_rule_child() {
        use crate::config::{self, CapturedConfig, MACHINE_SETTINGS};
        use crate::connect::{self, ConnectOptions, Wrote};

        let (Ok(row), Some(checkout), Ok(expected)) = (
            std::env::var(HOME_RULE_ROW),
            std::env::var_os(HOME_RULE_CHECKOUT).map(PathBuf::from),
            std::env::var(HOME_RULE_EXPECTED),
        ) else {
            return;
        };
        let tree = checkout.parent().expect("the row's scratch tree");
        let home = HOME_RULE_PLACES
            .into_iter()
            .find(|(place, ..)| *place == expected);
        let state = home.map(|(_, folder, _)| tree.join(folder).join(".upstroke"));
        std::env::set_current_dir(&checkout).expect("the checkout is the working folder");

        let captured = CapturedConfig::capture(None, &checkout, None);
        let mut read: Vec<PathBuf> = captured
            .files()
            .map(|file| file.path().to_path_buf())
            .collect();
        let mut files = vec![checkout.join("upstroke.toml")];
        if let Some(state) = &state {
            files.extend([state.join(MACHINE_SETTINGS), state.join("pools.toml")]);
        }
        read.sort();
        files.sort();
        assert_eq!(
            read, files,
            "`{row}`: the checkout's own settings file and the home's two files are read, and \
             no others"
        );

        let config = config::load(None, &checkout, None, &mut Vec::new())
            .unwrap_or_else(|error| panic!("`{row}`: the settings do not load: {error}"));
        assert_eq!(
            (
                config.machine_settings,
                config.machine_dir,
                config.budgets.run_usd
            ),
            (
                state.as_ref().map(|state| state.join(MACHINE_SETTINGS)),
                state.clone(),
                home.map(|(_, _, run_usd)| run_usd)
            ),
            "`{row}`: the machine-level settings are the home's, or there are none"
        );
        let pools: Vec<&str> = config.pools.iter().map(|pool| pool.name.as_str()).collect();
        assert_eq!(
            pools,
            Vec::from_iter(home.map(|(place, ..)| place)),
            "`{row}`: the pools are the home's one pool, or there are none"
        );

        let root = crate::rundir::default_private_root();
        assert!(
            root.is_absolute() && !root.starts_with(&checkout),
            "`{row}`: the private root {} is relative or in the checkout",
            root.display()
        );
        assert_eq!(
            root,
            state
                .clone()
                .unwrap_or_else(|| std::env::temp_dir().join("upstroke")),
            "`{row}`: the private root is the home's, or the one for temporary files"
        );

        let options = ConnectOptions {
            pools_path: None,
            force: true,
        };
        let connected =
            connect::run_with(&options, &crate::agent::BuiltinAdapters, std::iter::empty());
        match (connected, &state) {
            (Ok(report), Some(state)) => assert_eq!(
                (report.path, report.outcome),
                (state.join("pools.toml"), Wrote::Written),
                "`{row}`: `connect` writes the home's pools file"
            ),
            (Err(UpstrokeError::Refused { message }), None) => assert!(
                message.contains("cannot find a home directory"),
                "`{row}`: `connect` is refused for another reason: {message}"
            ),
            (answer, _) => panic!("`{row}`: `connect` answered {answer:?}"),
        }

        assert_eq!(user_upstroke_dir(), state, "`{row}`: the function itself");
        crate::workspace_manager::fixture::say(&home_rule_line(&row));
    }

    #[test]
    fn probe_extensions_never_resolves_a_bare_relative_name() {
        let tree = scratch("util-path");
        let dir = tree.path();
        std::fs::write(dir.join("bait.txt"), "").expect("bait");
        assert!(
            probe_extensions(&dir.join("bait.txt")).is_some(),
            "probe finds real paths"
        );
        assert!(find_program("bait.txt").is_none());
    }

    #[test]
    fn same_path_compares_directories_rather_than_spellings() {
        let tree = scratch("util-same");
        let root = tree.path();
        let inner = root.join("inner");
        std::fs::create_dir_all(&inner).expect("scratch directories");

        let detour = inner.join("..").join("inner").join(".");
        assert_ne!(detour, inner, "the fixture must differ as a string");
        assert!(same_path(&detour, &inner), "…and agree as a directory");

        assert!(!same_path(root, &inner), "a parent is not its child");
        assert!(
            !same_path(&root.join("absent"), root),
            "a path that does not resolve is not one that does"
        );
    }

    #[test]
    #[should_panic(expected = "so no comparison of the two says anything")]
    fn same_path_refuses_to_answer_when_neither_side_resolves() {
        let root =
            std::env::temp_dir().join(format!("upstroke-util-absent-{}", std::process::id()));
        let _ = same_path(&root.join("a"), &root.join("b"));
    }

    #[test]
    fn the_directory_barrier_runs_on_this_platform() {
        let tree = scratch("util-fsync");
        let root = tree.path();

        let staged = root.join("record.tmp");
        std::fs::write(&staged, b"{}\n").expect("stage");
        fsync_dir(root).expect("the barrier must run on this platform after a create");
        std::fs::rename(&staged, root.join("record")).expect("publish");
        fsync_dir(root).expect("the barrier must run on this platform after a rename");

        let absent = fsync_dir(&root.join("absent"));
        assert!(
            absent.is_err(),
            "the barrier reported success for a directory that does not exist"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_directory_barrier_needs_exactly_the_access_it_asks_for() {
        let tree = scratch("util-mask");
        let root = tree.path();
        std::fs::write(root.join("record"), b"{}\n").expect("a changed directory");

        windows_fsync_dir(root, WINDOWS_DIRECTORY_ACCESS)
            .expect("the production mask must flush a directory");

        let read_only = windows_fsync_dir(root, windows_sys::Win32::Foundation::GENERIC_READ);
        let refusal = read_only
            .expect_err("a read-only handle must not be able to flush; the mask is over-asking");
        assert_eq!(
            refusal.raw_os_error(),
            Some(5),
            "the refusal must be ERROR_ACCESS_DENIED, which is what makes the write \
             right load-bearing rather than incidental: {refusal:?}"
        );
    }
}
