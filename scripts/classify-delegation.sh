#!/usr/bin/env bash
# Executable floor classifier for MAINTAINING.md step 7 (standing merge delegation).
#
# Evaluates a git diff (or explicit path list) against:
#   - First limb (known instruments — NOT a closed set):
#       .github/, scripts/, .cargo/, rust-toolchain, rust-toolchain.toml,
#       rustfmt.toml, .rustfmt.toml, .config/nextest.toml, clippy.toml,
#       Cargo.toml, effects/, src/effects.rs, src/effects/,
#       src/rundir/scratch_tree.rs
#   - Second limb (policy/delegation rule sites):
#       CLAUDE.md, AGENTS.md, MAINTAINING.md, findings/PROCESS.md
#
# Exit codes:
#   0  SUBJECT_ONLY   — no known instrument or second-limb policy file touched.
#                       NOTE: known instruments are NOT a closed set; the delegate
#                       must still ask the open-set deception question for every
#                       changed path (MAINTAINING.md step 7).
#   2  OWNER_REQUIRED — at least one known instrument (first limb) or rule site
#                       (second limb) is touched; standing delegation does NOT apply.
#   1  ERROR          — unreadable repo/refs/input or invalid framing (fail closed).
#
# Usage:
#   bash scripts/classify-delegation.sh --base <ref> --head <ref> [--repo <dir>]
#   bash scripts/classify-delegation.sh --paths-file <file> [-z|--nul]
set -euo pipefail
export PATH="/usr/bin:/bin:$PATH"

usage() {
  echo "usage: classify-delegation.sh (--base <ref> --head <ref> [--repo <dir>] | --paths-file <file> [-z|--nul])" >&2
  exit 1
}

base=""
head_ref=""
repo=""
paths_file=""
nul_delimited=0

while (( $# > 0 )); do
  case "$1" in
    --base)       [[ $# -ge 2 ]] || usage; base="$2"; shift 2 ;;
    --head)       [[ $# -ge 2 ]] || usage; head_ref="$2"; shift 2 ;;
    --repo)       [[ $# -ge 2 ]] || usage; repo="$2"; shift 2 ;;
    --paths-file) [[ $# -ge 2 ]] || usage; paths_file="$2"; shift 2 ;;
    -z|--nul)     nul_delimited=1; shift ;;
    *)            usage ;;
  esac
done

if [[ -n "$paths_file" ]]; then
  [[ -z "$base" && -z "$head_ref" ]] || usage
  [[ -r "$paths_file" ]] || { echo "error: unreadable paths file: $paths_file" >&2; exit 1; }
else
  (( nul_delimited == 0 )) || usage
  [[ -n "$base" && -n "$head_ref" ]] || usage
  if [[ -z "$repo" ]]; then
    repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
  fi
fi

classify_path() {
  local raw="$1"
  local p="${raw#./}"
  # Case-folded normalization prevents Windows/macOS case variants from slipping past.
  local lc="${p,,}"

  case "$lc" in
    .github/*|.github|\
    scripts/*|scripts|\
    .cargo/*|.cargo|\
    rust-toolchain|rust-toolchain.toml|\
    rustfmt.toml|.rustfmt.toml|\
    .config/nextest.toml|\
    clippy.toml|\
    cargo.toml|\
    effects/*|effects|\
    src/effects.rs|src/effects/*|\
    src/rundir/scratch_tree.rs)
      printf 'first-limb:instrument\t%s\n' "$p"
      return 0
      ;;
    claude.md|agents.md|maintaining.md|findings/process.md)
      printf 'second-limb:policy-rule\t%s\n' "$p"
      return 0
      ;;
    *)
      return 1
      ;;
  esac
}

declare -a all_paths=()

if [[ -n "$paths_file" ]]; then
  paths_tmp="$(mktemp)"
  trap 'rm -f -- "$paths_tmp"' EXIT
  cat -- "$paths_file" > "$paths_tmp"
  if (( nul_delimited )); then
    while IFS= read -r -d '' line; do
      [[ -z "$line" ]] && continue
      all_paths+=("$line")
    done < "$paths_tmp"
    if [[ -n "$line" ]]; then
      echo "error: unterminated record in -z/--nul --paths-file (missing trailing NUL byte)" >&2
      exit 1
    fi
  else
    raw_bytes="$(wc -c < "$paths_tmp" | tr -d '[:space:]')"
    stripped_bytes="$(tr -d '\0' < "$paths_tmp" | wc -c | tr -d '[:space:]')"
    if [[ "$raw_bytes" != "$stripped_bytes" ]]; then
      echo "error: NUL byte found in --paths-file without -z/--nul; pass -z for NUL-delimited input" >&2
      exit 1
    fi
    while IFS= read -r line || [[ -n "$line" ]]; do
      line="${line%$'\r'}"
      [[ -z "$line" ]] && continue
      all_paths+=("$line")
    done < "$paths_tmp"
  fi
else
  base_sha="$(git -C "$repo" rev-parse --verify --quiet "${base}^{commit}")" \
    || { echo "error: cannot resolve base commit: $base" >&2; exit 1; }
  head_sha="$(git -C "$repo" rev-parse --verify --quiet "${head_ref}^{commit}")" \
    || { echo "error: cannot resolve head commit: $head_ref" >&2; exit 1; }

  mapfile -t merge_bases < <(git -C "$repo" merge-base --all "$base_sha" "$head_sha")
  if (( ${#merge_bases[@]} == 0 )); then
    echo "error: no merge base between $base_sha and $head_sha" >&2
    exit 1
  fi

  declare -A seen=()
  for mb in "${merge_bases[@]}"; do
    diff_tmp="$(mktemp)"
    if ! git -C "$repo" diff --raw --no-renames --no-abbrev -z "$mb" "$head_sha" > "$diff_tmp"; then
      rm -f -- "$diff_tmp"
      echo "error: git diff failed for $mb..$head_sha" >&2
      exit 1
    fi
    # --raw -z emits pairs of NUL-terminated records: metadata then path.
    while IFS= read -r -d '' meta; do
      IFS= read -r -d '' changed || {
        rm -f -- "$diff_tmp"
        echo "error: truncated git diff --raw -z output" >&2
        exit 1
      }
      if [[ -z "${seen[$changed]+x}" ]]; then
        seen["$changed"]=1
        all_paths+=("$changed")
      fi
    done < "$diff_tmp"
    rm -f -- "$diff_tmp"
  done
fi

if (( ${#all_paths[@]} == 0 )); then
  echo "error: empty changed-path list; refusing fail-closed" >&2
  exit 1
fi

declare -a owner_hits=()
for p in "${all_paths[@]}"; do
  if hit="$(classify_path "$p")"; then
    owner_hits+=("$hit")
  fi
done

if (( ${#owner_hits[@]} > 0 )); then
  echo "OWNER_REQUIRED"
  for hit in "${owner_hits[@]}"; do
    printf '  %s\n' "$hit"
  done
  exit 2
fi

echo "SUBJECT_ONLY (no known instrument or second-limb rule site touched; still apply open-set first-limb question per MAINTAINING.md step 7)"
exit 0
