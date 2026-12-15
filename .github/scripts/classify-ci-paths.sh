#!/usr/bin/env bash
# Fail-closed path classifier for .github/workflows/ci.yml.
#
# Decides whether a `pull_request` event touches EXCLUSIVELY allowlisted
# documentation, finding records, or policy/shell-gate scripts so PR-event CI may
# run `findings-gates` (all five shell gates) instead of the Rust compilation and
# cross-platform test matrix. The emitted fast-path token remains
# `mode=findings_only` (matching the stable `findings-gates` job name expected by
# downstream head checks).
#
# Allowlisted paths for `mode=findings_only` on `pull_request`:
#   1. Regular 100644 files (A/M/D):
#      - Top-level severity-named finding records:
#        `findings/P[0-3]_<category>_<YYYYMMDDHHMM>_<slug>.md`
#      - Standards docs (`standards/<name>.md`) EXCEPT deleting
#        `standards/02_standards_automated_baseline.md` (existence asserted by
#        `src/effects/tests.rs` and mirrored in `test-docs-consistency.sh` C7).
#      - Design docs (`design/<name>.md`) EXCEPT (case-insensitively) the three
#        files compiled via `include_str!` into Rust tests:
#          `design/15_design_event_log_resume_run_layout.md`
#          `design/25_design_export_decisions_schema.md`
#          `design/27_design_capacity_protocol.md`
#   2. Regular 100644 files (M only — never deleted on the fast path):
#      - `findings/README.md`, `findings/PROCESS.md`
#      - Core root docs: `AGENTS.md`, `CLAUDE.md`, `CODING_STANDARDS.md`,
#        `CONTRIBUTING.md`, `DESIGN.md`, `CHANGELOG.md`, and `MAINTAINING.md`
#        (`MAINTAINING.md` is compiled via `include_str!` into `src/export.rs`,
#        whose full required-and-forbidden token check is mirrored by
#        `test-docs-consistency.sh` C7 and re-verified on `merge_group`).
#      - `.github/pull_request_template.md`
#      (`README.md` is explicitly excluded because `src/export.rs` compiles it via `include_str!`.)
#   3. Regular 100644 or 100755 script files (A/M/D):
#      - `scripts/<name>.sh`, `scripts/<name>.py`
#      - `.github/scripts/<name>.sh` EXCEPT `.github/scripts/classify-ci-paths.sh`
#        (edits to the classifier itself force `mode=full` while this guard holds).
#
# Invariants:
#   - Non-`pull_request` events (`merge_group`, `push`, etc.) ALWAYS emit `mode=full`.
#   - Any missing/unresolvable SHA, git failure, short read, or unexpected raw diff
#     record exits non-zero (causing `classify` to fail and `upstroke-ci` to settle red).
#   - Empty diffs, symlinks, submodules, typechanges, executable `.md` files,
#     subdirectories, path traversal (`..`), Windows reserved device names,
#     `.github/workflows/*`, `fixtures/*`, `src/*`, `Cargo.*`, `clippy.toml`,
#     `effects/*`, `examples/*`, or any other path outside the allowlist emit `mode=full`.
#   - Every common ancestor returned by `git merge-base --all PR_BASE_SHA PR_HEAD_SHA`
#     must qualify as `findings_only` (preventing criss-cross merge-base choice from
#     hiding a non-allowlisted change).
#   - When `HEAD != PR_HEAD_SHA`: if `HEAD` is a two-parent synthetic PR merge commit
#     with `HEAD^2 == PR_HEAD_SHA` (and no third parent), `HEAD^1..HEAD` (and every
#     common ancestor of `HEAD^1` and `PR_HEAD_SHA` to `PR_HEAD_SHA`) must also qualify
#     as `findings_only`; any other checkout mismatch emits `mode=full`.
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
if ! head_cur="$(git rev-parse --verify --quiet HEAD)" || [[ ! "$head_cur" =~ $sha_re ]]; then
  echo "classify-ci-paths: HEAD does not resolve to a commit" >&2
  exit 1
fi

raw_file="$(mktemp)"
trap 'rm -f -- "$raw_file"' EXIT

finding_path_re='^findings/P[0-3]_(correctness|crash-consistency|security-trust|portability|liveness|performance|compatibility|docs-contract)_[0-9]{12}_[a-z0-9][a-z0-9-]*\.md$'
standards_doc_re='^standards/[A-Za-z0-9][A-Za-z0-9._-]*\.md$'
design_doc_re='^design/[A-Za-z0-9][A-Za-z0-9._-]*\.md$'
modify_only_doc_re='^(AGENTS|CLAUDE|CODING_STANDARDS|CONTRIBUTING|DESIGN|MAINTAINING|CHANGELOG)\.md$|^findings/(README|PROCESS)\.md$|^\.github/pull_request_template\.md$'
script_path_re='^(scripts/[A-Za-z0-9][A-Za-z0-9._-]*\.(sh|py)|\.github/scripts/[A-Za-z0-9][A-Za-z0-9._-]*\.sh)$'
win_reserved_stem_re='^(con|prn|aux|nul|com[1-9]|lpt[1-9])$'
meta_re='^:([0-7]{6}) ([0-7]{6}) [0-9a-f]{40} [0-9a-f]{40} ([A-Z])$'

is_regular_nonexec_amd() {
  local old_mode="$1" new_mode="$2" status="$3"
  case "$status" in
    A) [[ "$old_mode" == "000000" && "$new_mode" == "100644" ]] ;;
    M) [[ "$old_mode" == "100644" && "$new_mode" == "100644" ]] ;;
    D) [[ "$old_mode" == "100644" && "$new_mode" == "000000" ]] ;;
    *) return 1 ;;
  esac
}

is_regular_script_amd() {
  local old_mode="$1" new_mode="$2" status="$3"
  case "$status" in
    A) [[ "$old_mode" == "000000" && ( "$new_mode" == "100644" || "$new_mode" == "100755" ) ]] ;;
    M) [[ ( "$old_mode" == "100644" || "$old_mode" == "100755" ) && ( "$new_mode" == "100644" || "$new_mode" == "100755" ) ]] ;;
    D) [[ ( "$old_mode" == "100644" || "$old_mode" == "100755" ) && "$new_mode" == "000000" ]] ;;
    *) return 1 ;;
  esac
}

is_fast_entry() {
  local old_mode="$1" new_mode="$2" status="$3" path="$4"
  local lower_path base_name stem

  # Reject newlines or path-traversal segments anywhere.
  if [[ "$path" == *$'\n'* || "$path" == *".."* ]]; then
    return 1
  fi

  # Reject Windows reserved device filenames (e.g. standards/aux.md, scripts/con.sh)
  # so a path that fails checkout on Windows never skips the OS matrix.
  lower_path="${path,,}"
  base_name="${lower_path##*/}"
  stem="${base_name%%.*}"
  if [[ "$stem" =~ $win_reserved_stem_re ]]; then
    return 1
  fi

  # Scripts under scripts/ or .github/scripts/ (excluding classify-ci-paths.sh itself).
  if [[ "$path" =~ $script_path_re ]]; then
    [[ "$lower_path" != ".github/scripts/classify-ci-paths.sh" ]] || return 1
    is_regular_script_amd "$old_mode" "$new_mode" "$status"
    return $?
  fi

  # Everything else on the fast path must be a regular non-executable 100644 markdown file.
  is_regular_nonexec_amd "$old_mode" "$new_mode" "$status" || return 1

  if [[ "$path" =~ $finding_path_re ]]; then
    return 0
  fi

  if [[ "$path" =~ $modify_only_doc_re ]]; then
    [[ "$status" == "M" ]]
    return $?
  fi

  if [[ "$path" =~ $standards_doc_re ]]; then
    if [[ "$lower_path" == "standards/02_standards_automated_baseline.md" && "$status" == "D" ]]; then
      return 1
    fi
    return 0
  fi

  if [[ "$path" =~ $design_doc_re ]]; then
    # Match case-insensitively so case variants cannot collide with Rust include_str!
    # targets on case-insensitive macOS/Windows checkouts.
    case "$lower_path" in
      design/15_design_event_log_resume_run_layout.md|\
      design/25_design_export_decisions_schema.md|\
      design/27_design_capacity_protocol.md)
        return 1
        ;;
    esac
    return 0
  fi

  return 1
}

# Returns:
#   0 -> nonempty range and every entry qualifies for `mode=findings_only` (fast path)
#   1 -> valid diff, but empty or includes a non-fast / non-regular entry (use mode=full)
#   2 -> producer, read, or parse failure (fail closed: exit non-zero)
check_range_is_fast() {
  local from="$1" to="$2"
  local diff_status=0 count_status=0 records_written=-1 records_parsed=0
  local all_fast=1 entry_count=0 meta path old_mode new_mode status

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

    if ! is_fast_entry "$old_mode" "$new_mode" "$status" "$path"; then
      all_fast=0
    fi
  done < "$raw_file"

  if (( records_parsed != records_written )); then
    echo "classify-ci-paths: short read ($records_parsed of $records_written records) for $from..$to" >&2
    return 2
  fi
  if (( entry_count == 0 || all_fast == 0 )); then
    return 1
  fi
  return 0
}

check_all_merge_bases() {
  local b="$1" h="$2" mb_out mb rc
  if ! mb_out="$(git merge-base --all "$b" "$h")" || [[ -z "$mb_out" ]]; then
    echo "classify-ci-paths: could not compute merge bases for $b and $h" >&2
    return 2
  fi
  local found_any=0
  while IFS= read -r mb; do
    [[ -z "$mb" ]] && continue
    if [[ ! "$mb" =~ $sha_re ]]; then
      echo "classify-ci-paths: unexpected merge-base SHA '$mb' for $b and $h" >&2
      return 2
    fi
    found_any=1
    rc=0
    check_range_is_fast "$mb" "$h" || rc=$?
    if (( rc != 0 )); then
      return "$rc"
    fi
  done <<< "$mb_out"
  if (( found_any == 0 )); then
    echo "classify-ci-paths: no merge base returned for $b and $h" >&2
    return 2
  fi
  return 0
}

rc=0
check_all_merge_bases "$base_sha" "$head_sha" || rc=$?
if (( rc == 2 )); then
  exit 1
elif (( rc != 0 )); then
  emit_mode full
  exit 0
fi

# When HEAD is not PR_HEAD_SHA itself (e.g. GitHub's synthetic merge commit
# `refs/pull/<n>/merge`), verify HEAD is a two-parent merge whose second parent is
# PR_HEAD_SHA, verify HEAD^1..HEAD (the exact merged tree CI will test), and when
# HEAD^1 differs from PR_BASE_SHA also verify all merge bases of HEAD^1 and PR_HEAD_SHA.
# Any other mismatch fails closed to `mode=full` instead of standing down silently.
if [[ "$head_cur" != "$head_sha" ]]; then
  p1="$(git rev-parse --verify --quiet 'HEAD^1' 2>/dev/null || true)"
  p2="$(git rev-parse --verify --quiet 'HEAD^2' 2>/dev/null || true)"
  p3="$(git rev-parse --verify --quiet 'HEAD^3' 2>/dev/null || true)"
  if [[ -z "$p1" || "$p2" != "$head_sha" || -n "$p3" ]]; then
    emit_mode full
    exit 0
  fi
  if [[ "$p1" != "$base_sha" ]]; then
    rc=0
    check_all_merge_bases "$p1" "$head_sha" || rc=$?
    if (( rc == 2 )); then
      exit 1
    elif (( rc != 0 )); then
      emit_mode full
      exit 0
    fi
  fi
  rc=0
  check_range_is_fast "$p1" HEAD || rc=$?
  if (( rc == 2 )); then
    exit 1
  elif (( rc != 0 )); then
    emit_mode full
    exit 0
  fi
fi

emit_mode findings_only
exit 0
