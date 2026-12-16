#!/usr/bin/env bash
# release-assets.sh: single source of truth for the five r316 Q1 release targets,
# archive filenames, and binary names.
#
# Usable either by sourcing (`source .github/scripts/release-assets.sh`, which
# leaves caller shell options untouched) or by direct execution
# (`bash .github/scripts/release-assets.sh <--targets|--assets|--pairs|--json>`).
#
#   target                      archive                                     format  binary
#   --------------------------  ------------------------------------------  ------  ------------
#   x86_64-unknown-linux-musl   upstroke-x86_64-unknown-linux-musl.tar.gz   tar.gz  upstroke
#   aarch64-unknown-linux-musl  upstroke-aarch64-unknown-linux-musl.tar.gz  tar.gz  upstroke
#   aarch64-apple-darwin        upstroke-aarch64-apple-darwin.tar.gz        tar.gz  upstroke
#   x86_64-apple-darwin         upstroke-x86_64-apple-darwin.tar.gz         tar.gz  upstroke
#   x86_64-pc-windows-msvc      upstroke-x86_64-pc-windows-msvc.zip         zip     upstroke.exe

RELEASE_TARGETS=(
  "x86_64-unknown-linux-musl"
  "aarch64-unknown-linux-musl"
  "aarch64-apple-darwin"
  "x86_64-apple-darwin"
  "x86_64-pc-windows-msvc"
)

RELEASE_ASSETS=(
  "upstroke-x86_64-unknown-linux-musl.tar.gz"
  "upstroke-aarch64-unknown-linux-musl.tar.gz"
  "upstroke-aarch64-apple-darwin.tar.gz"
  "upstroke-x86_64-apple-darwin.tar.gz"
  "upstroke-x86_64-pc-windows-msvc.zip"
)

RELEASE_BINARIES=(
  "upstroke"
  "upstroke"
  "upstroke"
  "upstroke"
  "upstroke.exe"
)

# release_asset_for_target <target>: print the exact release archive filename
# for <target>, or write an error to stderr and return 1 for any unknown target.
release_asset_for_target() {
  if [[ $# -ne 1 ]]; then
    printf 'release-assets: expected exactly one release target, got %d argument(s)\n' "$#" >&2
    return 1
  fi
  if [[ -z "$1" ]]; then
    printf 'release-assets: release target must not be empty\n' >&2
    return 1
  fi
  local target="$1" i=0
  for (( i = 0; i < ${#RELEASE_TARGETS[@]}; i++ )); do
    if [[ "${RELEASE_TARGETS[i]}" == "$target" ]]; then
      printf '%s\n' "${RELEASE_ASSETS[i]}"
      return $?
    fi
  done
  printf 'release-assets: unknown release target: %s\n' "$target" >&2
  return 1
}

# release_target_for_asset <asset>: print the exact Rust target triple for
# <asset>, or write an error to stderr and return 1 for any unknown asset.
release_target_for_asset() {
  if [[ $# -ne 1 ]]; then
    printf 'release-assets: expected exactly one release asset, got %d argument(s)\n' "$#" >&2
    return 1
  fi
  if [[ -z "$1" ]]; then
    printf 'release-assets: release asset must not be empty\n' >&2
    return 1
  fi
  local asset="$1" i=0
  for (( i = 0; i < ${#RELEASE_ASSETS[@]}; i++ )); do
    if [[ "${RELEASE_ASSETS[i]}" == "$asset" ]]; then
      printf '%s\n' "${RELEASE_TARGETS[i]}"
      return $?
    fi
  done
  printf 'release-assets: unknown release asset: %s\n' "$asset" >&2
  return 1
}

# release_binary_for_target <target>: print the packaged executable name
# (`upstroke.exe` for Windows, `upstroke` for Unix targets), or write an error
# to stderr and return 1 for any unknown target.
release_binary_for_target() {
  if [[ $# -ne 1 ]]; then
    printf 'release-assets: expected exactly one release target, got %d argument(s)\n' "$#" >&2
    return 1
  fi
  if [[ -z "$1" ]]; then
    printf 'release-assets: release target must not be empty\n' >&2
    return 1
  fi
  local target="$1" i=0
  for (( i = 0; i < ${#RELEASE_TARGETS[@]}; i++ )); do
    if [[ "${RELEASE_TARGETS[i]}" == "$target" ]]; then
      printf '%s\n' "${RELEASE_BINARIES[i]}"
      return $?
    fi
  done
  printf 'release-assets: unknown release target: %s\n' "$target" >&2
  return 1
}

# release_assets_json: print the byte-sorted JSON array of all 5 release archive
# filenames using pure bash (no external dependencies).
release_assets_json() {
  if [[ $# -ne 0 ]]; then
    printf 'release-assets: release_assets_json takes no arguments\n' >&2
    return 1
  fi

  (
    export LC_ALL=C
    if (( ${#RELEASE_ASSETS[@]} == 0 )); then
      printf '[]\n'
      exit $?
    fi

    local -a sorted=("${RELEASE_ASSETS[@]}")
    local n="${#sorted[@]}" i=1 j=0 key="" json="[" sep="" item=""
    for (( i = 1; i < n; i++ )); do
      key="${sorted[i]}"
      j=$(( i - 1 ))
      while (( j >= 0 )) && [[ "${sorted[j]}" > "$key" ]]; do
        sorted[j + 1]="${sorted[j]}"
        j=$(( j - 1 ))
      done
      sorted[j + 1]="$key"
    done

    for item in "${sorted[@]}"; do
      case "$item" in
        *\"*|*\\*|*[[:cntrl:]]*)
          printf 'release-assets: unsupported character in asset name: %s\n' "$item" >&2
          exit 1
          ;;
      esac
      json+="${sep}\"${item}\""
      sep=","
    done
    json+="]"

    printf '%s\n' "$json"
  )
}

if [[ "${BASH_SOURCE[0]:-}" == "$0" ]]; then
  set -euo pipefail

  if [[ $# -ne 1 ]]; then
    printf 'usage: release-assets.sh <--targets|--assets|--pairs|--json>\n' >&2
    exit 2
  fi

  case "$1" in
    --targets)
      printf '%s\n' "${RELEASE_TARGETS[@]}"
      ;;
    --assets)
      printf '%s\n' "${RELEASE_ASSETS[@]}"
      ;;
    --pairs)
      for (( i = 0; i < ${#RELEASE_TARGETS[@]}; i++ )); do
        printf '%s %s\n' "${RELEASE_TARGETS[i]}" "${RELEASE_ASSETS[i]}"
      done
      ;;
    --json)
      release_assets_json
      ;;
    *)
      printf 'release-assets: unknown option: %s\n' "$1" >&2
      printf 'usage: release-assets.sh <--targets|--assets|--pairs|--json>\n' >&2
      exit 2
      ;;
  esac
fi
