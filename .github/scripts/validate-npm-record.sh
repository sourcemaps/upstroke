#!/usr/bin/env bash
# validate-npm-record.sh: fail-closed post-publish npm registry readback
# validator for all 6 upstroke npm packages (5 platform + 1 main).
#
# Usage:
#   bash .github/scripts/validate-npm-record.sh \
#     --version <semver> \
#     --manifest <path/to/manifest.json> \
#     [--retries <n>] \
#     [--retry-delay <sec>] \
#     [--npm-bin <path>] \
#     [--registry <url>]
#
# Exit codes:
#   0  all 6 packages verified on the npm registry
#   1  verification failure, manifest error, or missing runtime prerequisite
#   2  invalid CLI arguments
set -euo pipefail
export PATH="${PATH:+$PATH:}/usr/bin:/bin"

script_path="${BASH_SOURCE[0]:-$0}"
case "$script_path" in
  */*)
    script_parent="${script_path%/*}"
    if ! script_dir="$(cd -- "${script_parent:-/}" && pwd)"; then
      printf 'validate-npm-record: failed to resolve script directory from %s\n' "$script_path" >&2
      exit 1
    fi
    ;;
  *)
    script_dir="$(pwd)"
    ;;
esac

release_assets_script="$script_dir/release-assets.sh"
if [[ ! -f "$release_assets_script" ]]; then
  printf 'validate-npm-record: missing helper script: %s\n' "$release_assets_script" >&2
  exit 1
fi
# shellcheck source=.github/scripts/release-assets.sh
source "$release_assets_script"

if ! declare -F release_run_python3 >/dev/null 2>&1; then
  printf 'validate-npm-record: helper %s did not define release_run_python3\n' "$release_assets_script" >&2
  exit 1
fi

py_args=("-")
if [[ $# -gt 0 ]]; then
  py_args+=("$@")
fi

release_run_python3 "${py_args[@]}" <<'PY'
import base64
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

EXPECTED_PLATFORM_OS_CPU = {
    "@upstroke/cli-linux-x64": ("linux", "x64"),
    "@upstroke/cli-linux-arm64": ("linux", "arm64"),
    "@upstroke/cli-darwin-arm64": ("darwin", "arm64"),
    "@upstroke/cli-darwin-x64": ("darwin", "x64"),
    "@upstroke/cli-win32-x64": ("win32", "x64"),
}
EXPECTED_PLATFORM_PACKAGES = tuple(EXPECTED_PLATFORM_OS_CPU.keys())
EXPECTED_PLATFORM_SET = frozenset(EXPECTED_PLATFORM_PACKAGES)
EXPECTED_MAIN_PACKAGE = "upstroke"
EXPECTED_REPOSITORY_URL = "git+https://github.com/sourcemaps/upstroke.git"
DEFAULT_REGISTRY = "https://registry.npmjs.org/"
DEFAULT_RETRIES = 1
DEFAULT_RETRY_DELAY = 5.0
NPM_VIEW_TIMEOUT_SECONDS = 60

STRIPPED_ENV_VARS = (
    "NODE_AUTH_TOKEN",
    "npm_config_userconfig",
    "NPM_CONFIG_USERCONFIG",
    "npm_config_registry",
    "NPM_CONFIG_REGISTRY",
)
STRIPPED_ENV_VARS_LOWER = frozenset(name.lower() for name in STRIPPED_ENV_VARS)

KNOWN_FLAGS = frozenset(
    (
        "--version",
        "--manifest",
        "--retries",
        "--retry-delay",
        "--npm-bin",
        "--registry",
    )
)

_CORE_RE = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
_PRERELEASE_ID_RE = r"(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
SEMVER_RE = re.compile(
    rf"\A{_CORE_RE}(?:-(?:{_PRERELEASE_ID_RE}(?:\.{_PRERELEASE_ID_RE})*))?\Z",
    re.ASCII,
)
CORE_SEMVER_RE = re.compile(rf"\A{_CORE_RE}\Z", re.ASCII)
POSITIVE_INT_RE = re.compile(r"\A[0-9]+\Z", re.ASCII)
BASE64_RE = re.compile(r"\A[A-Za-z0-9+/]+={0,2}\Z", re.ASCII)

TRANSIENT_ERROR_CODE_RE = re.compile(
    r"\A(?:E404|E429|E5[0-9]{2}|ETIMEDOUT|ECONNRESET|ECONNREFUSED|ENOTFOUND|EAI_AGAIN|EFETCH)\Z",
    re.ASCII | re.IGNORECASE,
)
NON_RETRYABLE_ERROR_CODE_RE = re.compile(
    r"\AE4(?:00|01|02|03|05|06|07|09|10|11|12|13|14|15|16|17|21|22|26|51)\Z",
    re.ASCII | re.IGNORECASE,
)
TRANSIENT_TEXT_RE = re.compile(
    r"(?:\b(?:E404|E429|E50[0-4]|E5[0-9]{2}|ETIMEDOUT|ECONNRESET|ECONNREFUSED|ENOTFOUND|EAI_AGAIN|EFETCH)\b"
    r"|fetch\s+failed|\bnetwork\b)",
    re.ASCII | re.IGNORECASE,
)
TRANSIENT_HTTP_STATUS_RE = re.compile(
    r"(?<![0-9A-Za-z])(?<![0-9]\.)(?:404|429|500|502|503|504)(?![0-9A-Za-z])(?!\.[0-9])",
    re.ASCII,
)

USAGE = (
    "usage: validate-npm-record.sh --version <semver> --manifest <path> "
    "[--retries <n>] [--retry-delay <sec>] [--npm-bin <path>] [--registry <url>]"
)


class CliError(Exception):
    """Raised when CLI arguments are missing, unknown, duplicated, or malformed."""


class ValidationError(Exception):
    """Raised when manifest or registry verification fails."""


def _reject_json_constant(token):
    raise ValueError(f"unsupported JSON constant: {token!r}")


def parse_cli_args(argv):
    opts = {}
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--":
            raise CliError("unexpected '--' or positional arguments")
        if arg.startswith("--"):
            if "=" in arg:
                flag, value = arg.split("=", 1)
                if flag not in KNOWN_FLAGS:
                    raise CliError(f"unknown option: {flag}")
                if flag in opts:
                    raise CliError(f"duplicate option: {flag}")
                opts[flag] = value
                i += 1
            else:
                flag = arg
                if flag not in KNOWN_FLAGS:
                    raise CliError(f"unknown option: {flag}")
                if flag in opts:
                    raise CliError(f"duplicate option: {flag}")
                if i + 1 >= len(argv):
                    raise CliError(f"option {flag} requires a value")
                value = argv[i + 1]
                if value in KNOWN_FLAGS:
                    raise CliError(f"option {flag} requires a value (got option {value})")
                opts[flag] = value
                i += 2
        elif arg.startswith("-"):
            raise CliError(f"unknown option: {arg}")
        else:
            raise CliError(f"unexpected positional argument: {arg!r}")

    if "--version" not in opts:
        raise CliError("missing required option: --version")
    version = opts["--version"]
    if SEMVER_RE.fullmatch(version) is None:
        raise CliError(
            f"invalid --version {version!r}: expected strict SemVer 2.0.0 "
            "X.Y.Z or X.Y.Z-<prerelease> without leading 'v', '+build', whitespace, or control chars"
        )

    if "--manifest" not in opts:
        raise CliError("missing required option: --manifest")
    manifest_path = opts["--manifest"]
    if not manifest_path or "\x00" in manifest_path:
        raise CliError("--manifest must be a non-empty file path")
    try:
        is_reg = os.path.isfile(manifest_path)
    except (OSError, ValueError) as exc:
        raise CliError(f"invalid --manifest path {manifest_path!r}: {exc}") from exc
    if not is_reg:
        raise CliError(f"--manifest is not an existing regular file: {manifest_path!r}")

    if "--retries" in opts:
        retries_raw = opts["--retries"]
        if POSITIVE_INT_RE.fullmatch(retries_raw) is None:
            raise CliError(
                f"invalid --retries {retries_raw!r}: expected positive integer >= 1"
            )
        retries = int(retries_raw)
        if retries < 1:
            raise CliError(
                f"invalid --retries {retries_raw!r}: expected positive integer >= 1"
            )
    else:
        retries = DEFAULT_RETRIES

    if "--retry-delay" in opts:
        delay_raw = opts["--retry-delay"]
        if (
            not delay_raw
            or delay_raw != delay_raw.strip()
            or "_" in delay_raw
            or delay_raw.startswith("-")
        ):
            raise CliError(
                f"invalid --retry-delay {delay_raw!r}: expected finite non-negative number >= 0"
            )
        try:
            retry_delay = float(delay_raw)
        except ValueError as exc:
            raise CliError(
                f"invalid --retry-delay {delay_raw!r}: expected finite non-negative number >= 0"
            ) from exc
        if not math.isfinite(retry_delay) or retry_delay < 0.0:
            raise CliError(
                f"invalid --retry-delay {delay_raw!r}: expected finite non-negative number >= 0"
            )
    else:
        retry_delay = DEFAULT_RETRY_DELAY

    if "--npm-bin" in opts:
        npm_bin = opts["--npm-bin"]
    else:
        env_npm_bin = os.environ.get("UPSTROKE_NPM_BIN")
        npm_bin = env_npm_bin if env_npm_bin else "npm"
    if not npm_bin or not npm_bin.strip() or "\x00" in npm_bin:
        raise CliError("--npm-bin must be non-empty")

    if "--registry" in opts:
        registry = opts["--registry"]
    else:
        registry = DEFAULT_REGISTRY
    if not (registry.startswith("https://") or registry.startswith("http://")):
        raise CliError(
            f"invalid --registry {registry!r}: must start with 'https://' or 'http://'"
        )
    registry_rest = registry.split("://", 1)[1]
    if (
        not registry_rest
        or registry_rest.startswith("/")
        or any(c.isspace() or ord(c) < 0x20 or ord(c) == 0x7F for c in registry)
    ):
        raise CliError(f"invalid --registry URL: {registry!r}")

    return {
        "version": version,
        "manifest": manifest_path,
        "retries": retries,
        "retry_delay": retry_delay,
        "npm_bin": npm_bin,
        "registry": registry,
    }


def validate_integrity(integrity, context):
    if not isinstance(integrity, str) or not integrity.startswith("sha512-"):
        raise ValidationError(
            f"{context}: integrity must be a non-empty 'sha512-<base64>' string"
        )
    suffix = integrity[len("sha512-") :]
    if not suffix or BASE64_RE.fullmatch(suffix) is None:
        raise ValidationError(
            f"{context}: integrity base64 suffix is empty or malformed"
        )
    try:
        decoded = base64.b64decode(suffix, validate=True)
    except ValueError as exc:
        raise ValidationError(
            f"{context}: integrity base64 suffix failed strict decode: {exc}"
        ) from exc
    if len(decoded) != 64:
        raise ValidationError(
            f"{context}: integrity sha512 decoded to {len(decoded)} bytes, expected 64"
        )
    return integrity


def load_and_validate_manifest(manifest_path, version):
    try:
        with open(manifest_path, "r", encoding="utf-8") as fh:
            raw_text = fh.read()
    except (OSError, UnicodeDecodeError) as exc:
        raise ValidationError(
            f"failed to read manifest {manifest_path!r} as UTF-8: {exc}"
        ) from exc

    try:
        manifest = json.loads(raw_text, parse_constant=_reject_json_constant)
    except ValueError as exc:
        raise ValidationError(
            f"failed to parse manifest {manifest_path!r} as JSON: {exc}"
        ) from exc

    if not isinstance(manifest, dict):
        raise ValidationError(
            f"manifest {manifest_path!r} root must be a JSON object, got {type(manifest).__name__}"
        )

    manifest_version = manifest.get("version")
    if not isinstance(manifest_version, str) or manifest_version != version:
        raise ValidationError(
            f"manifest version mismatch: expected {version!r}, got {manifest_version!r}"
        )

    packages = manifest.get("packages")
    if not isinstance(packages, list) or len(packages) != 6:
        got_desc = (
            f"list of length {len(packages)}"
            if isinstance(packages, list)
            else type(packages).__name__
        )
        raise ValidationError(
            f"manifest 'packages' must be a list of length 6, got {got_desc}"
        )

    seen_platform_names = set()
    for idx, entry in enumerate(packages[:5]):
        ctx = f"manifest packages[{idx}]"
        if not isinstance(entry, dict):
            raise ValidationError(f"{ctx} must be a JSON object")
        role = entry.get("role")
        if role != "platform":
            raise ValidationError(
                f"{ctx} must have role 'platform', got {role!r}"
            )
        name = entry.get("name")
        if not isinstance(name, str) or not name:
            raise ValidationError(f"{ctx} must have a non-empty string 'name'")
        if name in seen_platform_names:
            raise ValidationError(f"{ctx} duplicates platform package {name!r}")
        if name not in EXPECTED_PLATFORM_SET:
            raise ValidationError(f"{ctx} has unexpected platform package {name!r}")
        expected_os, expected_cpu = EXPECTED_PLATFORM_OS_CPU[name]
        entry_os = entry.get("os")
        if entry_os is not None and entry_os != expected_os:
            raise ValidationError(
                f"{ctx} ({name}): os mismatch: expected {expected_os!r}, got {entry_os!r}"
            )
        entry_cpu = entry.get("cpu")
        if entry_cpu is not None and entry_cpu != expected_cpu:
            raise ValidationError(
                f"{ctx} ({name}): cpu mismatch: expected {expected_cpu!r}, got {entry_cpu!r}"
            )
        seen_platform_names.add(name)

    if seen_platform_names != EXPECTED_PLATFORM_SET:
        missing = sorted(EXPECTED_PLATFORM_SET - seen_platform_names)
        extras = sorted(seen_platform_names - EXPECTED_PLATFORM_SET)
        raise ValidationError(
            f"manifest platform packages mismatch: missing={missing!r}, unexpected={extras!r}"
        )

    main_entry = packages[5]
    if not isinstance(main_entry, dict):
        raise ValidationError("manifest packages[5] must be a JSON object")
    if main_entry.get("role") != "main":
        raise ValidationError(
            f"manifest packages[5] must have role 'main', got {main_entry.get('role')!r}"
        )
    if main_entry.get("name") != EXPECTED_MAIN_PACKAGE:
        raise ValidationError(
            f"manifest packages[5] must have name {EXPECTED_MAIN_PACKAGE!r}, "
            f"got {main_entry.get('name')!r}"
        )

    for idx, entry in enumerate(packages):
        pkg_name = entry["name"]
        ctx = f"manifest packages[{idx}] ({pkg_name})"
        entry_version = entry.get("version")
        if not isinstance(entry_version, str) or entry_version != version:
            raise ValidationError(
                f"{ctx}: version mismatch: expected {version!r}, got {entry_version!r}"
            )
        validate_integrity(entry.get("integrity"), ctx)

    return packages


def build_clean_child_env():
    return {
        k: v
        for k, v in os.environ.items()
        if k not in STRIPPED_ENV_VARS and k.lower() not in STRIPPED_ENV_VARS_LOWER
    }


def is_retryable_failure(stdout, stderr, pkg_spec, version, registry):
    if stdout and stdout.strip():
        try:
            parsed = json.loads(stdout, parse_constant=_reject_json_constant)
        except ValueError:
            parsed = None
        if isinstance(parsed, dict):
            err_obj = parsed.get("error")
            if isinstance(err_obj, dict):
                code = err_obj.get("code")
                if isinstance(code, str):
                    code_stripped = code.strip()
                    if TRANSIENT_ERROR_CODE_RE.fullmatch(code_stripped):
                        return True
                    if NON_RETRYABLE_ERROR_CODE_RE.fullmatch(code_stripped):
                        return False

    combined = f"{stderr or ''}\n{stdout or ''}"
    if TRANSIENT_TEXT_RE.search(combined):
        return True

    scrubbed = combined
    for needle in (pkg_spec, registry, version):
        if needle:
            scrubbed = scrubbed.replace(needle, " ")
    if TRANSIENT_HTTP_STATUS_RE.search(scrubbed):
        return True

    return False


def _summarize_output(stdout, stderr):
    parts = []
    err_clean = (stderr or "").strip()
    out_clean = (stdout or "").strip()
    if err_clean:
        parts.append(f"stderr={err_clean[:400]!r}")
    if out_clean:
        parts.append(f"stdout={out_clean[:400]!r}")
    return ", ".join(parts) if parts else "no output"


def _is_bare_command(cmd, *, platform=None):
    effective_platform = sys.platform if platform is None else platform
    if os.sep in cmd:
        return False
    if os.altsep is not None and os.altsep in cmd:
        return False
    if os.path.splitdrive(cmd)[0]:
        return False
    if effective_platform == "win32":
        if "\\" in cmd or "/" in cmd:
            return False
        if len(cmd) >= 2 and cmd[1] == ":" and cmd[0].isalpha():
            return False
    return True


def resolve_npm_bin(npm_bin, child_env, *, platform=None, pathext=None):
    effective_platform = sys.platform if platform is None else platform
    if not _is_bare_command(npm_bin, platform=effective_platform):
        return npm_bin

    if effective_platform == "win32":
        search_path = next(
            (v for k, v in child_env.items() if k.upper() == "PATH"),
            None,
        )
        if pathext is not None:
            pathext_raw = pathext
        else:
            pathext_raw = (
                next(
                    (v for k, v in child_env.items() if k.upper() == "PATHEXT"),
                    None,
                )
                or os.environ.get("PATHEXT")
                or ".COM;.EXE;.BAT;.CMD"
            )
        pathext_list = [
            ext if ext.startswith(".") else f".{ext}"
            for raw_ext in pathext_raw.split(";")
            for ext in (raw_ext.strip().upper(),)
            if ext
        ]
        if not pathext_list:
            pathext_list = [".COM", ".EXE", ".BAT", ".CMD"]
        pathext_set = frozenset(pathext_list)
        has_pathext = os.path.splitext(npm_bin)[1].upper() in pathext_set

        if search_path:
            path_sep = ";" if (os.name == "nt" or ";" in search_path) else os.pathsep
            candidate_names = (
                [npm_bin]
                if has_pathext
                else [f"{npm_bin}{ext}" for ext in pathext_list]
            )
            for raw_dir in search_path.split(path_sep):
                search_dir = raw_dir.strip().strip('"')
                if not search_dir or not os.path.isdir(search_dir):
                    continue
                try:
                    dir_entries = sorted(os.listdir(search_dir))
                except OSError:
                    continue
                entries_by_lower = {}
                for entry_name in dir_entries:
                    entries_by_lower.setdefault(entry_name.lower(), entry_name)
                for cand_name in candidate_names:
                    matched = entries_by_lower.get(cand_name.lower())
                    if matched is not None:
                        candidate_path = os.path.join(search_dir, matched)
                        if os.path.isfile(candidate_path):
                            return candidate_path
        raise ValidationError(
            f"failed to resolve npm binary {npm_bin!r} on PATH"
        )

    search_path = child_env.get("PATH")
    resolved = shutil.which(npm_bin, path=search_path)
    if not resolved:
        raise ValidationError(
            f"failed to resolve npm binary {npm_bin!r} on PATH"
        )
    return resolved


def fetch_npm_view_json(npm_bin, pkg_name, version, registry, empty_npmrc, child_env, retries, retry_delay):
    resolved_npm_bin = resolve_npm_bin(npm_bin, child_env)
    pkg_spec = f"{pkg_name}@{version}"
    cmd = [
        resolved_npm_bin,
        "view",
        pkg_spec,
        "--json",
        "--registry",
        registry,
        "--userconfig",
        empty_npmrc,
    ]

    for attempt in range(1, retries + 1):
        try:
            proc = subprocess.run(
                cmd,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                env=child_env,
                timeout=NPM_VIEW_TIMEOUT_SECONDS,
                check=False,
                shell=False,
            )
        except subprocess.TimeoutExpired as exc:
            if attempt < retries:
                sys.stderr.write(
                    f"validate-npm-record: {pkg_spec}: npm view timed out after "
                    f"{NPM_VIEW_TIMEOUT_SECONDS}s (attempt {attempt}/{retries}); retrying\n"
                )
                if retry_delay > 0.0:
                    time.sleep(retry_delay)
                continue
            raise ValidationError(
                f"{pkg_spec}: npm view timed out after {NPM_VIEW_TIMEOUT_SECONDS}s "
                f"({attempt}/{retries} attempt(s))"
            ) from exc
        except OSError as exc:
            raise ValidationError(
                f"{pkg_spec}: failed to execute npm binary {resolved_npm_bin!r}: {exc}"
            ) from exc

        if proc.returncode == 0:
            if not proc.stdout or not proc.stdout.strip():
                if attempt < retries:
                    sys.stderr.write(
                        f"validate-npm-record: {pkg_spec}: npm view returned empty stdout "
                        f"(attempt {attempt}/{retries}); retrying\n"
                    )
                    if retry_delay > 0.0:
                        time.sleep(retry_delay)
                    continue
                raise ValidationError(
                    f"{pkg_spec}: npm view exited 0 with empty stdout after "
                    f"{attempt}/{retries} attempt(s)"
                )
            return proc.stdout

        retryable = is_retryable_failure(
            proc.stdout, proc.stderr, pkg_spec, version, registry
        )
        detail = _summarize_output(proc.stdout, proc.stderr)
        if retryable and attempt < retries:
            sys.stderr.write(
                f"validate-npm-record: {pkg_spec}: transient npm view error "
                f"(exit {proc.returncode}, attempt {attempt}/{retries}; {detail}); retrying\n"
            )
            if retry_delay > 0.0:
                time.sleep(retry_delay)
            continue

        kind = "transient error after retries exhausted" if retryable else "non-retryable error"
        raise ValidationError(
            f"{pkg_spec}: npm view failed ({kind}, exit {proc.returncode}, "
            f"attempt {attempt}/{retries}; {detail})"
        )

    raise ValidationError(f"{pkg_spec}: npm view failed unexpectedly")


def verify_registry_record(entry, version, raw_stdout):
    pkg_name = entry["name"]
    pkg_spec = f"{pkg_name}@{version}"
    expected_integrity = entry["integrity"]

    try:
        rec = json.loads(raw_stdout, parse_constant=_reject_json_constant)
    except ValueError as exc:
        raise ValidationError(
            f"{pkg_spec}: npm view stdout is not valid JSON: {exc}"
        ) from exc

    # 1. Parsed value must be a JSON object (dict).
    if not isinstance(rec, dict):
        raise ValidationError(
            f"{pkg_spec}: expected JSON object from npm view, got {type(rec).__name__}"
        )

    # 2. Exact package name match.
    rec_name = rec.get("name")
    if not isinstance(rec_name, str) or rec_name != pkg_name:
        raise ValidationError(
            f"{pkg_spec}: registry record 'name' mismatch: expected {pkg_name!r}, got {rec_name!r}"
        )

    # 3. Exact version match.
    rec_version = rec.get("version")
    if not isinstance(rec_version, str) or rec_version != version:
        raise ValidationError(
            f"{pkg_spec}: registry record 'version' mismatch: expected {version!r}, got {rec_version!r}"
        )

    # 4. dist must be a dict and dist.integrity must match expected_integrity.
    dist = rec.get("dist")
    if not isinstance(dist, dict):
        raise ValidationError(
            f"{pkg_spec}: registry record 'dist' must be a JSON object, got {type(dist).__name__}"
        )
    actual_integrity = dist.get("integrity")
    if not isinstance(actual_integrity, str) or actual_integrity != expected_integrity:
        raise ValidationError(
            f"{pkg_spec}: dist.integrity mismatch: expected {expected_integrity!r}, "
            f"got {actual_integrity!r}"
        )

    # 5. dist.attestations must be a dict with non-empty dict provenance.
    attestations = dist.get("attestations")
    if not isinstance(attestations, dict):
        raise ValidationError(
            f"{pkg_spec}: dist.attestations must be a JSON object, got {type(attestations).__name__}"
        )
    provenance = attestations.get("provenance")
    if not isinstance(provenance, dict) or len(provenance) == 0:
        raise ValidationError(
            f"{pkg_spec}: dist.attestations.provenance must be a non-empty JSON object, "
            f"got {provenance!r}"
        )

    # 6. repository must be a dict with exact canonical git+https URL.
    repository = rec.get("repository")
    if not isinstance(repository, dict) or repository.get("url") != EXPECTED_REPOSITORY_URL:
        got_url = repository.get("url") if isinstance(repository, dict) else repository
        raise ValidationError(
            f"{pkg_spec}: repository.url mismatch: expected {EXPECTED_REPOSITORY_URL!r}, "
            f"got {got_url!r}"
        )

    # 7. Zero lifecycle scripts: if present, must be {}.
    if "scripts" in rec:
        scripts = rec["scripts"]
        if not isinstance(scripts, dict) or len(scripts) != 0:
            raise ValidationError(
                f"{pkg_spec}: lifecycle scripts are forbidden; 'scripts' must be absent or {{}}, "
                f"got {scripts!r}"
            )

    # 8. Zero runtime dependencies: if present, must be {}.
    if "dependencies" in rec:
        deps = rec["dependencies"]
        if not isinstance(deps, dict) or len(deps) != 0:
            raise ValidationError(
                f"{pkg_spec}: runtime dependencies are forbidden; 'dependencies' must be absent or {{}}, "
                f"got {deps!r}"
            )

    # 9. For unscoped main package 'upstroke': exact 5 optionalDependencies pinned to version.
    if pkg_name == EXPECTED_MAIN_PACKAGE:
        opt_deps = rec.get("optionalDependencies")
        expected_opt_deps = {p: version for p in EXPECTED_PLATFORM_PACKAGES}
        if (
            not isinstance(opt_deps, dict)
            or not all(isinstance(k, str) and isinstance(v, str) for k, v in opt_deps.items())
            or opt_deps != expected_opt_deps
        ):
            raise ValidationError(
                f"{pkg_spec}: optionalDependencies mismatch: expected {expected_opt_deps!r}, "
                f"got {opt_deps!r}"
            )

    # 10. For platform packages: unconditionally verify canonical os/cpu arrays.
    if entry["role"] == "platform":
        if pkg_name not in EXPECTED_PLATFORM_OS_CPU:
            raise ValidationError(
                f"{pkg_spec}: unexpected platform package {pkg_name!r}"
            )
        expected_os, expected_cpu = EXPECTED_PLATFORM_OS_CPU[pkg_name]
        if rec.get("os") != [expected_os]:
            raise ValidationError(
                f"{pkg_spec}: os mismatch: expected {[expected_os]!r}, got {rec.get('os')!r}"
            )
        if rec.get("cpu") != [expected_cpu]:
            raise ValidationError(
                f"{pkg_spec}: cpu mismatch: expected {[expected_cpu]!r}, got {rec.get('cpu')!r}"
            )

    # 11. dist-tags must be a JSON object with a strict X.Y.Z SemVer 'latest' >= expected version.
    dist_tags = rec.get("dist-tags")
    if not isinstance(dist_tags, dict):
        raise ValidationError(
            f"{pkg_spec}: registry record 'dist-tags' must be a JSON object, "
            f"got {type(dist_tags).__name__}"
        )
    latest_tag = dist_tags.get("latest")
    if not isinstance(latest_tag, str) or CORE_SEMVER_RE.fullmatch(latest_tag) is None:
        raise ValidationError(
            f"{pkg_spec}: dist-tags.latest must be a strict X.Y.Z SemVer string, "
            f"got {latest_tag!r}"
        )
    latest_tuple = tuple(int(p) for p in latest_tag.split("."))
    expected_core = tuple(int(p) for p in version.split("-", 1)[0].split("."))
    if latest_tuple < expected_core:
        raise ValidationError(
            f"{pkg_spec}: dist-tags.latest {latest_tag!r} is older than "
            f"expected version {version!r}"
        )


def main(argv):
    cfg = parse_cli_args(argv)
    version = cfg["version"]
    packages = load_and_validate_manifest(cfg["manifest"], version)
    child_env = build_clean_child_env()
    resolved_npm_bin = resolve_npm_bin(cfg["npm_bin"], child_env)

    empty_npmrc = None
    try:
        try:
            with tempfile.NamedTemporaryFile(
                prefix="validate-npm-record-",
                suffix=".npmrc",
                delete=False,
            ) as tmp_npmrc:
                empty_npmrc = tmp_npmrc.name
            os.chmod(empty_npmrc, 0o600)
        except OSError as exc:
            raise ValidationError(
                f"failed to create isolated empty npmrc file: {exc}"
            ) from exc

        for entry in packages:
            raw_stdout = fetch_npm_view_json(
                npm_bin=resolved_npm_bin,
                pkg_name=entry["name"],
                version=version,
                registry=cfg["registry"],
                empty_npmrc=empty_npmrc,
                child_env=child_env,
                retries=cfg["retries"],
                retry_delay=cfg["retry_delay"],
            )
            verify_registry_record(entry, version, raw_stdout)
    finally:
        if empty_npmrc is not None:
            try:
                os.unlink(empty_npmrc)
            except OSError:
                pass

    print(f"validate-npm-record: PASS (6/6 packages verified for {version})")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except CliError as exc:
        sys.stderr.write(f"validate-npm-record: {exc}\n{USAGE}\n")
        sys.exit(2)
    except ValidationError as exc:
        sys.stderr.write(f"validate-npm-record: {exc}\n")
        sys.exit(1)
PY
