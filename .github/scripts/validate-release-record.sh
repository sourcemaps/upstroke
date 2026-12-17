#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 || -z "$1" ]]; then
  echo "usage: validate-release-record.sh <expected-tag>" >&2
  exit 2
fi

if ! command -v jq >/dev/null 2>&1; then
  echo "validate-release-record: required dependency 'jq' was not found on PATH" >&2
  exit 1
fi

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
release_assets_script="$script_dir/release-assets.sh"
if [[ ! -f "$release_assets_script" ]]; then
  echo "validate-release-record: missing helper script: $release_assets_script" >&2
  exit 1
fi
# shellcheck source=.github/scripts/release-assets.sh
source "$release_assets_script"

expected_tag="$1"
expected_assets="$(release_assets_json)"

if ! jq -e --arg tag "$expected_tag" --argjson expected "$expected_assets" '
  (.tag_name == $tag) and
  (.immutable == true) and
  (.draft == false) and
  (.assets | type == "array") and
  (([.assets[].name] | sort) == ($expected | sort)) and
  all(.assets[]; (.state == "uploaded") and ((.digest // "") | test("^sha256:[0-9a-f]{64}$")))
' >/dev/null; then
  expected_list=""
  for asset in "${RELEASE_ASSETS[@]}"; do
    expected_list+="${expected_list:+, }$asset"
  done
  echo "release must be published, immutable, and contain exactly the five digested assets: $expected_list" >&2
  exit 1
fi
