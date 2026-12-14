#!/usr/bin/env bash
# Fail-closed path classifier for .github/workflows/ci.yml.
#
# Decides whether a `pull_request` event touches EXCLUSIVELY top-level severity-named
# finding records (`findings/P[0-3]_<category>_<YYYYMMDDHHMM>_<slug>.md` as regular
# 100644 files, added, modified, or deleted) so PR-event CI may run `findings-gates`
# instead of the Rust compilation and cross-platform test matrix.
#
# Invariants:
#   - Non-`pull_request` events (`merge_group`, `push`, etc.) ALWAYS emit `mode=full`.
#   - Any missing/unresolvable SHA, git failure, short read, or unexpected raw diff
#     record exits non-zero (causing `classify` to fail and `upstroke-ci` to settle red).
#   - Empty diffs, non-regular modes (symlinks, executables, submodules), typechanges,
#     renames crossing outside `findings/`, `findings/README.md`, `findings/PROCESS.md`,
#     subdirectories, or any other path emit `mode=full`.
#   - When `HEAD` is GitHub's synthetic PR merge commit (`HEAD^1 == PR_BASE_SHA` and
#     `HEAD^2 == PR_HEAD_SHA` with no third parent), BOTH `merge_base..PR_HEAD_SHA` and
#     `PR_BASE_SHA..HEAD` must qualify as `findings_only`.
set -euo pipefail
export LC_ALL=C

emit_mode() {
  local mode="$1"
  printf 'mode=%s\n' "$mode"
  if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    printf 'mode=%s\n' "$mode" >> "$GITHUB_OUTPUT"
  fi
}

if [[ "${EVENT_NAME:-}" != "pull_request" ]]; then
  emit_mode full
  exit 0
fi

base_sha="${PR_BASE_SHA:-}"
head_sha="${PR_HEAD_SHA:-}"
sha_re='^[0-9a-f]{40}$'
if [[ ! "$base_sha" =~ $sha_re || ! "$head_sha" =~ $sha_re ]]; then
  echo "classify-ci-paths: PR_BASE_SHA and PR_HEAD_SHA must be 40-char lowercase hex SHAs (got base='${base_sha}' head='${head_sha}')" >&2
  exit 1
fi
if ! git rev-parse --verify --quiet "${base_sha}^{commit}" >/dev/null; then
  echo "classify-ci-paths: PR_BASE_SHA does not resolve to a commit: $base_sha" >&2
  exit 1
fi
if ! git rev-parse --verify --quiet "${head_sha}^{commit}" >/dev/null; then
  echo "classify-ci-paths: PR_HEAD_SHA does not resolve to a commit: $head_sha" >&2
  exit 1
fi
if ! merge_base="$(git merge-base "$base_sha" "$head_sha")" || [[ ! "$merge_base" =~ $sha_re ]]; then
  echo "classify-ci-paths: could not compute merge base for $base_sha and $head_sha" >&2
  exit 1
fi

raw_file="$(mktemp)"
trap 'rm -f -- "$raw_file"' EXIT

# Exact top-level severity-named finding record path (excludes README.md, PROCESS.md,
# subdirectories, uppercase/non-ASCII, spaces, and any path outside findings/).
finding_path_re='^findings/P[0-3]_(correctness|crash-consistency|security-trust|portability|liveness|performance|compatibility|docs-contract)_[0-9]{12}_[a-z0-9][a-z0-9-]*\.md$'
meta_re='^:([0-7]{6}) ([0-7]{6}) [0-9a-f]{40} [0-9a-f]{40} ([A-Z])$'

# Returns:
#   0 -> nonempty range and every entry is a regular 100644 A/M/D finding record
#   1 -> valid diff, but empty or includes a non-finding / non-regular entry (use mode=full)
#   2 -> producer, read, or parse failure (fail closed: exit non-zero)
check_range_is_findings_only() {
  local from="$1" to="$2"
  local diff_status=0 count_status=0 records_written=-1 records_parsed=0
  local all_findings=1 entry_count=0 meta path old_mode new_mode status

  : > "$raw_file"
  git diff --raw --no-renames --no-abbrev -z "$from" "$to" > "$raw_file" || diff_status=$?
  if (( diff_status != 0 )); then
    echo "classify-ci-paths: git diff failed ($diff_status) for $from..$to" >&2
    return 2
  fi

  records_written="$(tr -dc '\000' < "$raw_file" | wc -c | tr -d '[:space:]')" || {
    count_status=$?
    records_written=-1
  }
  if (( count_status != 0 )) || [[ ! "$records_written" =~ ^[0-9]+$ ]]; then
    echo "classify-ci-paths: could not count NUL records in raw diff for $from..$to" >&2
    return 2
  fi
  if (( records_written == 0 )); then
    return 1
  fi
  if (( records_written % 2 != 0 )); then
    echo "classify-ci-paths: odd NUL record count ($records_written) in raw diff for $from..$to" >&2
    return 2
  fi

  while IFS= read -r -d '' meta; do
    records_parsed=$(( records_parsed + 1 ))
    if ! IFS= read -r -d '' path; then
      break
    fi
    records_parsed=$(( records_parsed + 1 ))
    entry_count=$(( entry_count + 1 ))

    if [[ ! "$meta" =~ $meta_re ]]; then
      echo "classify-ci-paths: unrecognised raw diff header: $meta" >&2
      return 2
    fi
    old_mode="${BASH_REMATCH[1]}"
    new_mode="${BASH_REMATCH[2]}"
    status="${BASH_REMATCH[3]}"

    case "$status" in
      A) [[ "$old_mode" == "000000" && "$new_mode" == "100644" ]] || all_findings=0 ;;
      M) [[ "$old_mode" == "100644" && "$new_mode" == "100644" ]] || all_findings=0 ;;
      D) [[ "$old_mode" == "100644" && "$new_mode" == "000000" ]] || all_findings=0 ;;
      *) all_findings=0 ;;
    esac

    if [[ "$path" == *$'\n'* ]] || [[ ! "$path" =~ $finding_path_re ]]; then
      all_findings=0
    fi
  done < "$raw_file"

  if (( records_parsed != records_written )); then
    echo "classify-ci-paths: short read ($records_parsed of $records_written records) for $from..$to" >&2
    return 2
  fi
  if (( entry_count == 0 || all_findings == 0 )); then
    return 1
  fi
  return 0
}

rc=0
check_range_is_findings_only "$merge_base" "$head_sha" || rc=$?
if (( rc == 2 )); then
  exit 1
elif (( rc != 0 )); then
  emit_mode full
  exit 0
fi

# When running on GitHub's synthetic merge commit (`refs/pull/<n>/merge`), also verify
# the exact tested merge diff against `PR_BASE_SHA`.
p1="$(git rev-parse --verify --quiet 'HEAD^1' 2>/dev/null || true)"
p2="$(git rev-parse --verify --quiet 'HEAD^2' 2>/dev/null || true)"
p3="$(git rev-parse --verify --quiet 'HEAD^3' 2>/dev/null || true)"
if [[ "$p1" == "$base_sha" && "$p2" == "$head_sha" && -z "$p3" ]]; then
  rc=0
  check_range_is_findings_only "$base_sha" HEAD || rc=$?
  if (( rc == 2 )); then
    exit 1
  elif (( rc != 0 )); then
    emit_mode full
    exit 0
  fi
fi

emit_mode findings_only
exit 0
