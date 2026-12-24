#!/usr/bin/env bash
set -euo pipefail

# Prerequisite checks (SPEC-10): fail clearly if jq or Python 3 is unavailable.
if ! command -v jq >/dev/null 2>&1; then
  echo "test-release-record: missing required prerequisite 'jq' on PATH" >&2
  exit 1
fi

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd -- "$script_dir/../.." && pwd)"
release_assets_script="$script_dir/release-assets.sh"
if [[ ! -f "$release_assets_script" ]]; then
  echo "test-release-record: missing helper script '$release_assets_script'" >&2
  exit 1
fi
# shellcheck source=.github/scripts/release-assets.sh
source "$release_assets_script"

if ! _release_resolve_python3; then
  echo "test-release-record: missing required prerequisite Python 3 on PATH (probed: python3, python, py -3)" >&2
  exit 1
fi

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

validator="$script_dir/validate-release-record.sh"
draft_selector="$script_dir/release-draft-ids.sh"
notices_generator="$script_dir/generate-third-party-notices.py"
archive_verifier="$script_dir/verify-release-archive.sh"
release_workflow="$repo_root/.github/workflows/release.yml"
ci_workflow="$repo_root/.github/workflows/ci.yml"
tag="v9.8.7"

# =============================================================================
# Suite 1: release-assets.sh, validate-release-record.sh, release-draft-ids.sh
# =============================================================================

expected_targets=$'x86_64-unknown-linux-musl\naarch64-unknown-linux-musl\naarch64-apple-darwin\nx86_64-apple-darwin\nx86_64-pc-windows-msvc'
expected_assets=$'upstroke-x86_64-unknown-linux-musl.tar.gz\nupstroke-aarch64-unknown-linux-musl.tar.gz\nupstroke-aarch64-apple-darwin.tar.gz\nupstroke-x86_64-apple-darwin.tar.gz\nupstroke-x86_64-pc-windows-msvc.zip'
expected_pairs=$'x86_64-unknown-linux-musl upstroke-x86_64-unknown-linux-musl.tar.gz\naarch64-unknown-linux-musl upstroke-aarch64-unknown-linux-musl.tar.gz\naarch64-apple-darwin upstroke-aarch64-apple-darwin.tar.gz\nx86_64-apple-darwin upstroke-x86_64-apple-darwin.tar.gz\nx86_64-pc-windows-msvc upstroke-x86_64-pc-windows-msvc.zip'
expected_json='["upstroke-aarch64-apple-darwin.tar.gz","upstroke-aarch64-unknown-linux-musl.tar.gz","upstroke-x86_64-apple-darwin.tar.gz","upstroke-x86_64-pc-windows-msvc.zip","upstroke-x86_64-unknown-linux-musl.tar.gz"]'

got_targets="$(bash "$release_assets_script" --targets)"
if [[ "$got_targets" != "$expected_targets" ]]; then
  echo "release-assets.sh --targets mismatch" >&2
  exit 1
fi
got_assets="$(bash "$release_assets_script" --assets)"
if [[ "$got_assets" != "$expected_assets" ]]; then
  echo "release-assets.sh --assets mismatch" >&2
  exit 1
fi
got_pairs="$(bash "$release_assets_script" --pairs)"
if [[ "$got_pairs" != "$expected_pairs" ]]; then
  echo "release-assets.sh --pairs mismatch" >&2
  exit 1
fi
got_json="$(bash "$release_assets_script" --json)"
if [[ "$got_json" != "$expected_json" ]]; then
  echo "release-assets.sh --json mismatch: got $got_json" >&2
  exit 1
fi
if ! jq -e --argjson want "$expected_json" '. == $want' <<< "$got_json" >/dev/null; then
  echo "release-assets.sh --json did not parse as expected JSON array" >&2
  exit 1
fi

rc=0
bash "$release_assets_script" 2>/dev/null || rc=$?
if [[ "$rc" -ne 2 ]]; then
  echo "release-assets.sh with no args exited $rc, expected 2" >&2
  exit 1
fi
rc=0
bash "$release_assets_script" --unknown-flag 2>/dev/null || rc=$?
if [[ "$rc" -ne 2 ]]; then
  echo "release-assets.sh with unknown flag exited $rc, expected 2" >&2
  exit 1
fi

# Verify sourced release-assets.sh helpers and rejection of unknown targets/assets.
(
  # shellcheck source=.github/scripts/release-assets.sh
  source "$release_assets_script"

  if (( ${#RELEASE_TARGETS[@]} != 5 || ${#RELEASE_ASSETS[@]} != 5 || ${#RELEASE_BINARIES[@]} != 5 )); then
    echo "release-assets.sh arrays must each have 5 entries" >&2
    exit 1
  fi

  for (( i = 0; i < 5; i++ )); do
    t="${RELEASE_TARGETS[i]}"
    a="${RELEASE_ASSETS[i]}"
    b="${RELEASE_BINARIES[i]}"
    if [[ "$(release_asset_for_target "$t")" != "$a" ]]; then
      echo "release_asset_for_target mismatch for $t" >&2
      exit 1
    fi
    if [[ "$(release_target_for_asset "$a")" != "$t" ]]; then
      echo "release_target_for_asset mismatch for $a" >&2
      exit 1
    fi
    if [[ "$(release_binary_for_target "$t")" != "$b" ]]; then
      echo "release_binary_for_target mismatch for $t" >&2
      exit 1
    fi
    if [[ "$t" == "x86_64-pc-windows-msvc" && "$b" != "upstroke.exe" ]]; then
      echo "expected upstroke.exe for Windows target, got $b" >&2
      exit 1
    fi
    if [[ "$t" != "x86_64-pc-windows-msvc" && "$b" != "upstroke" ]]; then
      echo "expected upstroke for Unix target $t, got $b" >&2
      exit 1
    fi
  done

  if [[ "$(release_assets_json)" != "$expected_json" ]]; then
    echo "sourced release_assets_json mismatch" >&2
    exit 1
  fi

  if release_asset_for_target "x86_64-unknown-linux-gnu" >/dev/null 2>&1; then
    echo "release_asset_for_target accepted unknown legacy target x86_64-unknown-linux-gnu" >&2
    exit 1
  fi
  if release_asset_for_target "" >/dev/null 2>&1; then
    echo "release_asset_for_target accepted empty target" >&2
    exit 1
  fi
  if release_target_for_asset "upstroke-x86_64-unknown-linux-gnu.tar.gz" >/dev/null 2>&1; then
    echo "release_target_for_asset accepted unknown legacy asset" >&2
    exit 1
  fi
  if release_target_for_asset "" >/dev/null 2>&1; then
    echo "release_target_for_asset accepted empty asset" >&2
    exit 1
  fi
  if release_binary_for_target "x86_64-unknown-linux-gnu" >/dev/null 2>&1; then
    echo "release_binary_for_target accepted unknown target" >&2
    exit 1
  fi

  if ! py_cmd_out="$(release_python3_cmd)"; then
    echo "release_python3_cmd failed to resolve a working Python 3 interpreter" >&2
    exit 1
  fi
  case "$py_cmd_out" in
    python3|python|$'py\n-3') ;;
    *)
      echo "release_python3_cmd emitted unexpected output: $py_cmd_out" >&2
      exit 1
      ;;
  esac
  if release_python3_cmd extra >/dev/null 2>&1; then
    echo "release_python3_cmd accepted unexpected argument" >&2
    exit 1
  fi
)

# Verify validate-release-record.sh CLI usage exit code (2).
rc=0
bash "$validator" 2>/dev/null <<< '{}' || rc=$?
if [[ "$rc" -ne 2 ]]; then
  echo "validate-release-record.sh with no args exited $rc, expected 2" >&2
  exit 1
fi
rc=0
bash "$validator" "" 2>/dev/null <<< '{}' || rc=$?
if [[ "$rc" -ne 2 ]]; then
  echo "validate-release-record.sh with empty arg exited $rc, expected 2" >&2
  exit 1
fi
rc=0
bash "$validator" "$tag" extra 2>/dev/null <<< '{}' || rc=$?
if [[ "$rc" -ne 2 ]]; then
  echo "validate-release-record.sh with 2 args exited $rc, expected 2" >&2
  exit 1
fi

valid_release='{
  "tag_name": "v9.8.7",
  "immutable": true,
  "draft": false,
  "assets": [
    {"name":"upstroke-x86_64-unknown-linux-musl.tar.gz","state":"uploaded","digest":"sha256:0101010101010101010101010101010101010101010101010101010101010101"},
    {"name":"upstroke-aarch64-unknown-linux-musl.tar.gz","state":"uploaded","digest":"sha256:0202020202020202020202020202020202020202020202020202020202020202"},
    {"name":"upstroke-aarch64-apple-darwin.tar.gz","state":"uploaded","digest":"sha256:0303030303030303030303030303030303030303030303030303030303030303"},
    {"name":"upstroke-x86_64-apple-darwin.tar.gz","state":"uploaded","digest":"sha256:0404040404040404040404040404040404040404040404040404040404040404"},
    {"name":"upstroke-x86_64-pc-windows-msvc.zip","state":"uploaded","digest":"sha256:0505050505050505050505050505050505050505050505050505050505050505"}
  ]
}'

expect_pass() {
  local name="$1"
  local body="$2"
  if ! printf '%s' "$body" | bash "$validator" "$tag"; then
    echo "expected release fixture to pass: $name" >&2
    exit 1
  fi
}

expect_fail() {
  local name="$1"
  local body="$2"
  local err_file="$tmp_dir/validator-stderr.txt"
  local status=0
  printf '%s' "$body" | bash "$validator" "$tag" 2>"$err_file" || status=$?
  if [[ "$status" -ne 1 ]]; then
    echo "expected release fixture to fail with exit 1 ($name), got exit $status" >&2
    exit 1
  fi
  local err_text
  err_text="$(cat "$err_file")"
  if [[ "$err_text" != *"five digested assets"* ]]; then
    echo "validator failure diagnostic ($name) did not mention five digested assets: $err_text" >&2
    exit 1
  fi
  while IFS= read -r expected_asset; do
    if [[ "$err_text" != *"$expected_asset"* ]]; then
      echo "validator failure diagnostic ($name) did not name expected asset '$expected_asset': $err_text" >&2
      exit 1
    fi
  done <<< "$expected_assets"
}

expect_pass "complete immutable release" "$valid_release"
expect_fail "mutable release" "$(jq '.immutable = false' <<< "$valid_release")"
expect_fail "draft release" "$(jq '.draft = true' <<< "$valid_release")"
expect_fail "wrong tag" "$(jq '.tag_name = "v9.8.6"' <<< "$valid_release")"
expect_fail "missing asset" "$(jq 'del(.assets[0])' <<< "$valid_release")"
expect_fail "extra asset" "$(jq '.assets += [{"name":"extra.bin","state":"uploaded","digest":"sha256:0606060606060606060606060606060606060606060606060606060606060606"}]' <<< "$valid_release")"
expect_fail "asset without digest" "$(jq '.assets[0].digest = null' <<< "$valid_release")"
expect_fail "malformed digest" "$(jq '.assets[0].digest = "sha256:03"' <<< "$valid_release")"
expect_fail "asset still uploading" "$(jq '.assets[0].state = "new"' <<< "$valid_release")"
expect_fail "legacy linux-gnu asset instead of linux-musl" "$(jq '(.assets[] | select(.name == "upstroke-x86_64-unknown-linux-musl.tar.gz")).name = "upstroke-x86_64-unknown-linux-gnu.tar.gz"' <<< "$valid_release")"

release_pages='[
  [
    {"id":101,"tag_name":"v9.8.7","draft":true,"author":{"login":"github-actions[bot]"}},
    {"id":102,"tag_name":"v9.8.7","draft":false,"author":{"login":"github-actions[bot]"}},
    {"id":201,"tag_name":"v1.0.0","draft":true,"author":{"login":"human-maintainer"}}
  ],
  [
    {"id":103,"tag_name":"v9.8.7","draft":true,"author":{"login":"github-actions[bot]"}}
  ]
]'
draft_ids="$(printf '%s' "$release_pages" | bash "$draft_selector" "$tag")"
if [[ "$draft_ids" != $'101\n103' ]]; then
  echo "draft selector did not return every and only same-tag draft" >&2
  exit 1
fi
if printf '%s' '{"not":"slurped pages"}' | bash "$draft_selector" "$tag" 2>/dev/null; then
  echo "draft selector accepted a malformed API response" >&2
  exit 1
fi
foreign_draft="$(jq '. += [[{"id":104,"tag_name":"v9.8.7","draft":true,"author":{"login":"human-maintainer"}}]]' <<< "$release_pages")"
if printf '%s' "$foreign_draft" | bash "$draft_selector" "$tag" 2>/dev/null; then
  echo "draft selector accepted a same-tag draft owned by another principal" >&2
  exit 1
fi

# =============================================================================
# Suite 2: Offline fixtures for generate-third-party-notices.py (r316 Q2/SPEC-9)
# =============================================================================

release_run_python3 - "$notices_generator" "$tmp_dir" <<'PY'
import json
import os
from pathlib import Path
import subprocess
import sys

generator = sys.argv[1]
work_root = Path(sys.argv[2]) / "suite2_notices"
crates_root = work_root / "crates"
crates_root.mkdir(parents=True, exist_ok=True)


def make_crate(
    dirname,
    name,
    version,
    spdx,
    files,
    targets=None,
    repository=None,
    homepage=None,
    symlinks=None,
):
    crate_dir = crates_root / dirname
    crate_dir.mkdir(parents=True, exist_ok=True)
    manifest = crate_dir / "Cargo.toml"
    manifest.write_text(f'[package]\nname = "{name}"\nversion = "{version}"\n', encoding="utf-8")
    for fname, content in files.items():
        if isinstance(content, bytes):
            (crate_dir / fname).write_bytes(content)
        else:
            (crate_dir / fname).write_text(content, encoding="utf-8")
    if symlinks:
        for link_name, target_path in symlinks.items():
            os.symlink(target_path, crate_dir / link_name)
    pkg_id = f"registry+https://github.com/rust-lang/crates.io-index#{name}@{version}"
    return {
        "id": pkg_id,
        "name": name,
        "version": version,
        "license": spdx,
        "repository": repository,
        "homepage": homepage,
        "manifest_path": str(manifest),
        "targets": targets if targets is not None else [{"kind": ["lib"]}],
    }


def run_generator(target, metadata_path, output_path):
    return subprocess.run(
        [
            sys.executable,
            generator,
            "--target",
            target,
            "--metadata-json",
            str(metadata_path),
            "--output",
            str(output_path),
        ],
        capture_output=True,
        check=False,
    )


# Root package
root_dir = crates_root / "root_upstroke"
root_dir.mkdir(parents=True, exist_ok=True)
root_manifest = root_dir / "Cargo.toml"
root_manifest.write_text('[package]\nname = "upstroke"\nversion = "0.2.0"\n', encoding="utf-8")
root_pkg = {
    "id": "path+file:///repo/upstroke#0.2.0",
    "name": "upstroke",
    "version": "0.2.0",
    "license": "Apache-2.0",
    "repository": "https://github.com/sourcemaps/upstroke",
    "homepage": None,
    "manifest_path": str(root_manifest),
    "targets": [{"kind": ["bin", "lib"]}],
}

# Positive runtime crates covering every allowlisted SPDX ID, compound OR/AND,
# parentheses, legacy slash, dynamic NOTICE, CRLF normalization, and SPEC-9 lowercase files.
apache_notice_text = "Apache Crate Dynamic Attribution Notice\nCopyright 2026 Example Apache Author"
win_link_apache_text = "WINDOWS-LINK LOWERCASE APACHE-2.0 VERBATIM TEXT\nLine 2 of Apache-2.0."
win_link_mit_text = "WINDOWS-LINK LOWERCASE MIT VERBATIM TEXT\nLine 2 of MIT."
win_link_notice_text = "WINDOWS-LINK LOWERCASE NOTICE.TXT VERBATIM TEXT\nLine 2 of notice.txt."

runtime_crates = [
    make_crate(
        "apache_crate",
        "apache-crate",
        "1.0.0",
        "Apache-2.0",
        {"LICENSE": "Apache 2.0 License Text\n", "NOTICE": apache_notice_text + "\n"},
        repository="https://example.invalid/apache-crate",
    ),
    make_crate(
        "mit_crate",
        "mit-crate",
        "1.0.0",
        "MIT",
        {"LICENSE-MIT": b"MIT License Text With CRLF\r\nSecond Line\r\n"},
        homepage="https://example.invalid/mit-crate",
    ),
    make_crate(
        "transitive_runtime_crate",
        "transitive-runtime-crate",
        "2.0.0",
        "MIT",
        {"LICENSE": "Transitive MIT Text\n"},
    ),
    make_crate(
        "bsd2_crate",
        "bsd2-crate",
        "1.0.0",
        "BSD-2-Clause",
        {"LICENSE": "BSD-2-Clause Text\n"},
    ),
    make_crate(
        "bsd3_crate",
        "bsd3-crate",
        "1.0.0",
        "BSD-3-Clause",
        {"COPYING": "BSD-3-Clause Copying Text\n"},
    ),
    make_crate(
        "isc_crate",
        "isc-crate",
        "1.0.0",
        "ISC",
        {"LICENSE-ISC": "ISC License Text\n"},
    ),
    make_crate(
        "zlib_crate",
        "zlib-crate",
        "1.0.0",
        "Zlib",
        {"LICENSE": "Zlib License Text\n"},
    ),
    make_crate(
        "unlicense_crate",
        "unlicense-crate",
        "1.0.0",
        "Unlicense",
        {"UNLICENSE": "Unlicense Dedication Text\n"},
    ),
    make_crate(
        "unlicense_bare_crate",
        "unlicense-bare-crate",
        "1.0.0",
        "Unlicense",
        {},
    ),
    make_crate(
        "unicode_crate",
        "unicode-crate",
        "1.0.0",
        "Unicode-3.0",
        {"LICENSE-UNICODE": "Unicode-3.0 Text\n"},
    ),
    make_crate(
        "bsl_crate",
        "bsl-crate",
        "1.0.0",
        "BSL-1.0",
        {"LICENSE-BSL": "Boost Software License 1.0 Text\n"},
    ),
    make_crate(
        "windows_link",
        "windows-link",
        "0.2.1",
        "MIT OR Apache-2.0",
        {
            "license-apache-2.0": win_link_apache_text + "\n",
            "license-mit": win_link_mit_text + "\n",
            "notice.txt": win_link_notice_text + "\n",
        },
        repository="https://github.com/microsoft/windows-rs",
    ),
    make_crate(
        "compound_and_crate",
        "compound-and-crate",
        "1.0.0",
        "ISC AND Zlib",
        {"LICENSE-ISC": "Compound ISC Text\n", "LICENSE-ZLIB": "Compound Zlib Text\n"},
    ),
    make_crate(
        "paren_crate",
        "paren-crate",
        "1.0.0",
        "(MIT OR Apache-2.0) AND Unicode-3.0",
        {"LICENSE": "Parenthesized SPDX Text\n"},
    ),
    make_crate(
        "slash_crate",
        "slash-crate",
        "1.0.0",
        "MIT/Apache-2.0",
        {"LICENSE-MIT": "Slash MIT Text\n", "LICENSE-APACHE": "Slash Apache Text\n"},
    ),
]

# Excluded crates: dev dep (yaml-rust2 with ZERO license files!), build dep,
# proc-macro-only dep, and a host-only transitive dep reachable only via proc-macro.
dev_yaml = make_crate(
    "yaml_rust2",
    "yaml-rust2",
    "0.10.0",
    "MIT OR Apache-2.0",
    {},
)
build_dep = make_crate(
    "build_helper",
    "build-helper",
    "0.1.0",
    "MIT",
    {},
)
proc_macro_dep = make_crate(
    "derive_macro",
    "derive-macro",
    "1.0.0",
    "MIT",
    {},
    targets=[{"kind": ["proc-macro"]}],
)
host_only_transitive = make_crate(
    "host_only_transitive",
    "host-only-transitive",
    "1.0.0",
    "GPL-3.0-only",
    {},
    targets=[{"kind": ["lib"]}],
)

all_packages = [root_pkg] + runtime_crates + [
    dev_yaml,
    build_dep,
    proc_macro_dep,
    host_only_transitive,
]

direct_runtime = [p for p in runtime_crates if p["name"] != "transitive-runtime-crate"]
mit_pkg = next(p for p in runtime_crates if p["name"] == "mit-crate")
transitive_pkg = next(p for p in runtime_crates if p["name"] == "transitive-runtime-crate")

root_deps = [{"pkg": p["id"], "dep_kinds": [{"kind": None}]} for p in direct_runtime]
root_deps.extend([
    {"pkg": dev_yaml["id"], "dep_kinds": [{"kind": "dev"}]},
    {"pkg": build_dep["id"], "dep_kinds": [{"kind": "build"}]},
    {"pkg": proc_macro_dep["id"], "dep_kinds": [{"kind": None}]},
])

nodes = [{"id": root_pkg["id"], "deps": root_deps}]
for p in runtime_crates:
    deps = []
    if p["id"] == mit_pkg["id"]:
        deps.append({"pkg": transitive_pkg["id"], "dep_kinds": [{"kind": None}]})
    nodes.append({"id": p["id"], "deps": deps})
nodes.extend([
    {"id": dev_yaml["id"], "deps": []},
    {"id": build_dep["id"], "deps": []},
    {
        "id": proc_macro_dep["id"],
        "deps": [{"pkg": host_only_transitive["id"], "dep_kinds": [{"kind": None}]}],
    },
    {"id": host_only_transitive["id"], "deps": []},
])

positive_meta = {
    "packages": all_packages,
    "resolve": {"root": root_pkg["id"], "nodes": nodes},
}
positive_meta_path = work_root / "positive-metadata.json"
positive_meta_path.write_text(json.dumps(positive_meta, indent=2), encoding="utf-8")

musl_targets = ("x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl")
non_musl_targets = (
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc",
)

for target in musl_targets + non_musl_targets:
    out_path = work_root / f"notices-{target}.txt"
    proc = run_generator(target, positive_meta_path, out_path)
    if proc.returncode != 0:
        raise SystemExit(
            f"Suite 2 positive control failed for {target} (rc={proc.returncode}): "
            f"{proc.stderr.decode('utf-8', errors='replace')}"
        )
    raw_bytes = out_path.read_bytes()
    if b"\r" in raw_bytes:
        raise SystemExit(f"Suite 2 output for {target} contains CR byte")
    text = raw_bytes.decode("utf-8")

    # Every runtime crate included.
    for p in runtime_crates:
        header = f"=== {p['name']} {p['version']} ==="
        if header not in text:
            raise SystemExit(f"Suite 2 ({target}): missing runtime crate header {header!r}")

    # Excluded crates (dev, build, proc-macro, host-only transitive) absent.
    for excluded in ("yaml-rust2", "build-helper", "derive-macro", "host-only-transitive"):
        if excluded in text:
            raise SystemExit(f"Suite 2 ({target}): excluded crate {excluded!r} leaked into output")

    # Dynamic NOTICE capture for Apache-2.0 crate.
    if f"--- NOTICE ---\n{apache_notice_text}" not in text:
        raise SystemExit(f"Suite 2 ({target}): dynamic NOTICE text for apache-crate not captured")

    # Explicit lowercase fixture (SPEC-9): windows-link license-apache-2.0, license-mit, notice.txt.
    for fname, expected_body in (
        ("license-apache-2.0", win_link_apache_text),
        ("license-mit", win_link_mit_text),
        ("notice.txt", win_link_notice_text),
    ):
        needle = f"--- {fname} ---\n{expected_body}"
        if needle not in text:
            raise SystemExit(
                f"Suite 2 ({target}): SPEC-9 lowercase file {fname!r} verbatim text missing"
            )

    # Static runtime notices.
    if "Rust Standard Library" not in text:
        raise SystemExit(f"Suite 2 ({target}): missing 'Rust Standard Library' static notice")
    if target in musl_targets:
        if "musl libc" not in text:
            raise SystemExit(f"Suite 2 ({target}): missing 'musl libc' notice on musl target")
    else:
        if "musl libc" in text:
            raise SystemExit(f"Suite 2 ({target}): unexpected 'musl libc' notice on non-musl target")

# Determinism & LF-only: reverse packages, resolve.nodes, and every node's deps.
reversed_meta = {
    "packages": list(reversed(all_packages)),
    "resolve": {
        "root": root_pkg["id"],
        "nodes": [
            {"id": n["id"], "deps": list(reversed(n["deps"]))}
            for n in reversed(nodes)
        ],
    },
}
reversed_meta_path = work_root / "positive-metadata-reversed.json"
reversed_meta_path.write_text(json.dumps(reversed_meta, indent=2), encoding="utf-8")

orig_bytes = (work_root / "notices-x86_64-unknown-linux-musl.txt").read_bytes()
rev_out = work_root / "notices-x86_64-unknown-linux-musl-reversed.txt"
proc = run_generator("x86_64-unknown-linux-musl", reversed_meta_path, rev_out)
if proc.returncode != 0:
    raise SystemExit(
        f"Suite 2 reversed determinism run failed (rc={proc.returncode}): "
        f"{proc.stderr.decode('utf-8', errors='replace')}"
    )
rev_bytes = rev_out.read_bytes()
if b"\r" in rev_bytes:
    raise SystemExit("Suite 2 reversed determinism output contains CR byte")
if orig_bytes != rev_bytes:
    raise SystemExit("Suite 2 determinism failure: reversed metadata order changed output bytes")

# Negative controls (each must exit non-zero).
outside_target = work_root / "outside-license.txt"
outside_target.write_text("Outside target license text\n", encoding="utf-8")

negative_cases = [
    ("copyleft GPL-3.0-only", "neg_gpl", "GPL-3.0-only", {"LICENSE": "GPL text\n"}, None, False, "SPDX allowlist"),
    (
        "mixed copyleft MIT AND GPL-3.0-only",
        "neg_mixed_gpl",
        "MIT AND GPL-3.0-only",
        {"LICENSE": "Mixed GPL text\n"},
        None,
        False,
        "SPDX allowlist",
    ),
    (
        "unrecognized license Proprietary-1.0",
        "neg_proprietary",
        "Proprietary-1.0",
        {"LICENSE": "Proprietary text\n"},
        None,
        False,
        "SPDX allowlist",
    ),
    (
        "null license field",
        "neg_null_license",
        None,
        {"LICENSE": "Some text\n"},
        None,
        False,
        "license",
    ),
    (
        "missing license field",
        "neg_missing_license",
        None,
        {"LICENSE": "Some text\n"},
        None,
        True,
        "license",
    ),
    (
        "non-Unlicense MIT crate with zero license files",
        "neg_mit_no_file",
        "MIT",
        {"README.md": "Not a license file\n"},
        None,
        False,
        "no license file found",
    ),
    (
        "symlink LICENSE inside crate directory",
        "neg_symlink_license",
        "MIT",
        {},
        {"LICENSE": str(outside_target)},
        False,
        "refusing symlink",
    ),
    (
        "0-byte LICENSE file",
        "neg_empty_license",
        "MIT",
        {"LICENSE": b""},
        None,
        False,
        "empty",
    ),
    (
        "whitespace-only LICENSE-MIT file",
        "neg_whitespace_license",
        "MIT",
        {"LICENSE-MIT": b"  \r\n\t \n"},
        None,
        False,
        "empty",
    ),
]

for desc, dirname, spdx, files, symlinks, omit_license, expected_err in negative_cases:
    bad_pkg = make_crate(dirname, dirname.replace("_", "-"), "1.0.0", spdx, files, symlinks=symlinks)
    if omit_license:
        bad_pkg.pop("license", None)
    meta = {
        "packages": [root_pkg, bad_pkg],
        "resolve": {
            "root": root_pkg["id"],
            "nodes": [
                {"id": root_pkg["id"], "deps": [{"pkg": bad_pkg["id"], "dep_kinds": [{"kind": None}]}]},
                {"id": bad_pkg["id"], "deps": []},
            ],
        },
    }
    meta_path = work_root / f"{dirname}.json"
    meta_path.write_text(json.dumps(meta), encoding="utf-8")
    out_path = work_root / f"{dirname}.txt"
    proc = run_generator("x86_64-unknown-linux-musl", meta_path, out_path)
    stderr_text = proc.stderr.decode("utf-8", errors="replace")
    if proc.returncode != 1:
        raise SystemExit(
            f"Suite 2 negative control ({desc}) exited {proc.returncode}, expected 1: {stderr_text}"
        )
    if expected_err not in stderr_text:
        raise SystemExit(
            f"Suite 2 negative control ({desc}) stderr missing {expected_err!r}: {stderr_text!r}"
        )
PY

# =============================================================================
# Suite 3: Offline fixtures for verify-release-archive.sh (r316 Q2 / SPEC-4)
# =============================================================================

release_run_python3 - "$archive_verifier" "$tmp_dir" <<'PY'
import io
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tarfile
import zipfile

verifier = sys.argv[1]
work_root = Path(sys.argv[2]) / "suite3_archives"
repo_dir = work_root / "repo"
repo_dir.mkdir(parents=True, exist_ok=True)

license_lf = b"Apache License\nVersion 2.0, January 2004\nTest LICENSE fixture.\n"
notice_lf = b"upstroke fixture NOTICE\nCopyright 2026 Cameron Lambert\n"
(repo_dir / "LICENSE").write_bytes(license_lf)
(repo_dir / "NOTICE").write_bytes(notice_lf)


def sample_notices(target):
    lines = [
        "Third-Party Notices for upstroke",
        f"Target: {target}",
        "",
        "=== clap 4.5.0 ===",
        "=== serde 1.0.0 ===",
        "=== tokio 1.40.0 ===",
    ]
    if target.endswith("-unknown-linux-musl"):
        lines.append("=== libc 0.2.0 ===")
        lines.append("=== Statically Linked Runtime Libraries ===")
        lines.append("--- Rust Standard Library (std) ---")
        lines.append("--- musl libc ---")
    elif target.endswith("-apple-darwin"):
        lines.append("=== libc 0.2.0 ===")
        lines.append("=== Statically Linked Runtime Libraries ===")
        lines.append("--- Rust Standard Library (std) ---")
    elif target == "x86_64-pc-windows-msvc":
        lines.append("=== windows-link 0.2.1 ===")
        lines.append("=== windows-sys 0.59.0 ===")
        lines.append("=== Statically Linked Runtime Libraries ===")
        lines.append("--- Rust Standard Library (std) ---")
    else:
        raise ValueError(f"unexpected target: {target}")
    return ("\n".join(lines) + "\n").encode("utf-8")


def write_tar_gz(path, entries):
    """entries: list of (name, mode, data_or_None, tar_type, linkname)"""
    path.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(path, "w:gz") as tf:
        for name, mode, data, tar_type, linkname in entries:
            ti = tarfile.TarInfo(name=name)
            ti.mode = mode
            ti.type = tar_type
            if tar_type == tarfile.REGTYPE:
                ti.size = len(data)
                tf.addfile(ti, io.BytesIO(data))
            else:
                ti.size = 0
                ti.linkname = linkname or ""
                tf.addfile(ti)


def write_zip(path, entries):
    """entries: list of (name, unix_mode, data)"""
    path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for name, unix_mode, data in entries:
            info = zipfile.ZipInfo(filename=name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 3
            info.external_attr = unix_mode << 16
            zf.writestr(info, data)


def valid_tar_entries(target):
    return [
        ("upstroke", 0o755, b"\x7fELFdummy-binary-payload", tarfile.REGTYPE, None),
        ("LICENSE", 0o644, license_lf, tarfile.REGTYPE, None),
        ("NOTICE", 0o644, notice_lf, tarfile.REGTYPE, None),
        ("THIRD-PARTY-NOTICES.txt", 0o644, sample_notices(target), tarfile.REGTYPE, None),
    ]


def valid_zip_entries(target):
    return [
        ("upstroke.exe", 0o100755, b"MZdummy-windows-pe-payload"),
        ("LICENSE", 0o100644, license_lf),
        ("NOTICE", 0o100644, notice_lf),
        ("THIRD-PARTY-NOTICES.txt", 0o100644, sample_notices(target)),
    ]


def run_verify(archive_path, target):
    return subprocess.run(
        ["bash", verifier, str(archive_path), target, "--repo-root", str(repo_dir)],
        capture_output=True,
        check=False,
    )


def assert_pass(desc, archive_path, target):
    proc = run_verify(archive_path, target)
    if proc.returncode != 0:
        raise SystemExit(
            f"Suite 3 positive control failed ({desc}, rc={proc.returncode}): "
            f"{proc.stderr.decode('utf-8', errors='replace')}"
        )


def assert_fail(desc, archive_path, target, expected_err):
    proc = run_verify(archive_path, target)
    stderr_text = proc.stderr.decode("utf-8", errors="replace")
    if proc.returncode != 1:
        raise SystemExit(
            f"Suite 3 negative control ({desc}) exited {proc.returncode}, expected 1: "
            f"{stderr_text}"
        )
    if expected_err not in stderr_text:
        raise SystemExit(
            f"Suite 3 negative control ({desc}) stderr missing {expected_err!r}: {stderr_text!r}"
        )


# Positive controls for all 5 targets (explicitly covering musl, macOS, Windows).
valid_dir = work_root / "valid"
for target, filename in (
    ("x86_64-unknown-linux-musl", "upstroke-x86_64-unknown-linux-musl.tar.gz"),
    ("aarch64-unknown-linux-musl", "upstroke-aarch64-unknown-linux-musl.tar.gz"),
    ("aarch64-apple-darwin", "upstroke-aarch64-apple-darwin.tar.gz"),
    ("x86_64-apple-darwin", "upstroke-x86_64-apple-darwin.tar.gz"),
):
    p = valid_dir / filename
    write_tar_gz(p, valid_tar_entries(target))
    assert_pass(f"valid {filename}", p, target)

win_valid = valid_dir / "upstroke-x86_64-pc-windows-msvc.zip"
write_zip(win_valid, valid_zip_entries("x86_64-pc-windows-msvc"))
assert_pass("valid upstroke-x86_64-pc-windows-msvc.zip", win_valid, "x86_64-pc-windows-msvc")

# Negative mutations.
musl_target = "x86_64-unknown-linux-musl"
musl_name = "upstroke-x86_64-unknown-linux-musl.tar.gz"
mac_target = "aarch64-apple-darwin"
mac_name = "upstroke-aarch64-apple-darwin.tar.gz"
win_target = "x86_64-pc-windows-msvc"
win_name = "upstroke-x86_64-pc-windows-msvc.zip"

# 1. Missing THIRD-PARTY-NOTICES.txt (.tar.gz and .zip)
p = work_root / "neg_missing_notices_tar" / musl_name
write_tar_gz(p, [e for e in valid_tar_entries(musl_target) if e[0] != "THIRD-PARTY-NOTICES.txt"])
assert_fail("missing THIRD-PARTY-NOTICES.txt in tar.gz", p, musl_target, "missing required archive member: 'THIRD-PARTY-NOTICES.txt'")

p = work_root / "neg_missing_notices_zip" / win_name
write_zip(p, [e for e in valid_zip_entries(win_target) if e[0] != "THIRD-PARTY-NOTICES.txt"])
assert_fail("missing THIRD-PARTY-NOTICES.txt in zip", p, win_target, "missing required archive member: 'THIRD-PARTY-NOTICES.txt'")

# 2. Extra file README.md (.tar.gz and .zip)
p = work_root / "neg_extra_readme_tar" / musl_name
write_tar_gz(
    p,
    valid_tar_entries(musl_target) + [("README.md", 0o644, b"extra\n", tarfile.REGTYPE, None)],
)
assert_fail("extra README.md in tar.gz", p, musl_target, "unexpected archive member: 'README.md'")

p = work_root / "neg_extra_readme_zip" / win_name
write_zip(p, valid_zip_entries(win_target) + [("README.md", 0o100644, b"extra\n")])
assert_fail("extra README.md in zip", p, win_target, "unexpected archive member: 'README.md'")

# 3. macOS AppleDouble file ._upstroke
p = work_root / "neg_appledouble" / mac_name
write_tar_gz(
    p,
    valid_tar_entries(mac_target) + [("._upstroke", 0o644, b"appledouble", tarfile.REGTYPE, None)],
)
assert_fail("macOS AppleDouble ._upstroke", p, mac_target, "AppleDouble")

# 4. Symlink entry inside .tar.gz AND Unix symlink entry inside .zip
p = work_root / "neg_tar_symlink" / musl_name
entries = [
    ("LICENSE", 0o777, None, tarfile.SYMTYPE, "NOTICE") if e[0] == "LICENSE" else e
    for e in valid_tar_entries(musl_target)
]
write_tar_gz(p, entries)
assert_fail("symlink entry inside tar.gz", p, musl_target, "is a symlink")

p = work_root / "neg_zip_symlink" / win_name
entries = [
    ("LICENSE", 0o120777, b"NOTICE") if e[0] == "LICENSE" else e
    for e in valid_zip_entries(win_target)
]
write_zip(p, entries)
assert_fail("Unix symlink entry inside zip", p, win_target, "is a Unix symlink")

# 5. Path traversal ../evil and leading slash /upstroke
p = work_root / "neg_traversal" / musl_name
write_tar_gz(
    p,
    valid_tar_entries(musl_target) + [("../evil", 0o644, b"evil\n", tarfile.REGTYPE, None)],
)
assert_fail("path traversal ../evil", p, musl_target, "forbidden '..'")

p = work_root / "neg_leading_slash" / musl_name
entries = [
    ("/upstroke", e[1], e[2], e[3], e[4]) if e[0] == "upstroke" else e
    for e in valid_tar_entries(musl_target)
]
write_tar_gz(p, entries)
assert_fail("leading slash /upstroke", p, musl_target, "forbidden leading '/'")

# 6. Wrong Unix mode: 0644 on upstroke and 0755 on LICENSE
p = work_root / "neg_bin_mode_0644" / musl_name
entries = [
    (e[0], 0o644, e[2], e[3], e[4]) if e[0] == "upstroke" else e
    for e in valid_tar_entries(musl_target)
]
write_tar_gz(p, entries)
assert_fail("wrong Unix mode 0644 on upstroke", p, musl_target, "Unix mode 0o0644; expected 0o0755")

p = work_root / "neg_license_mode_0755" / musl_name
entries = [
    (e[0], 0o755, e[2], e[3], e[4]) if e[0] == "LICENSE" else e
    for e in valid_tar_entries(musl_target)
]
write_tar_gz(p, entries)
assert_fail("wrong Unix mode 0755 on LICENSE", p, musl_target, "Unix mode 0o0755; expected 0o0644")

# 7. Byte-mismatched LICENSE, and CRLF \r\n LICENSE/NOTICE inside Windows .zip (SPEC-4)
p = work_root / "neg_license_mismatch" / musl_name
entries = [
    (e[0], e[1], b"TAMPERED LICENSE\n", e[3], e[4]) if e[0] == "LICENSE" else e
    for e in valid_tar_entries(musl_target)
]
write_tar_gz(p, entries)
assert_fail("byte-mismatched LICENSE", p, musl_target, "do not match expected LICENSE")

p = work_root / "neg_zip_crlf_license" / win_name
entries = [
    (e[0], e[1], license_lf.replace(b"\n", b"\r\n")) if e[0] == "LICENSE" else e
    for e in valid_zip_entries(win_target)
]
write_zip(p, entries)
assert_fail("CRLF LICENSE inside Windows zip (SPEC-4)", p, win_target, "archived LICENSE contains CR")

p = work_root / "neg_zip_crlf_notice" / win_name
entries = [
    (e[0], e[1], notice_lf.replace(b"\n", b"\r\n")) if e[0] == "NOTICE" else e
    for e in valid_zip_entries(win_target)
]
write_zip(p, entries)
assert_fail("CRLF NOTICE inside Windows zip (SPEC-4)", p, win_target, "archived NOTICE contains CR")

# 8. Missing target-specific THIRD-PARTY-NOTICES.txt markers
p = work_root / "neg_missing_musl_marker" / musl_name
bad_musl_notices = sample_notices(musl_target).replace(b"musl libc", b"generic libc")
entries = [
    (e[0], e[1], bad_musl_notices, e[3], e[4]) if e[0] == "THIRD-PARTY-NOTICES.txt" else e
    for e in valid_tar_entries(musl_target)
]
write_tar_gz(p, entries)
assert_fail("THIRD-PARTY-NOTICES.txt missing musl libc on linux-musl", p, musl_target, "'musl libc'")

p = work_root / "neg_missing_win_sys_marker" / win_name
bad_win_notices = sample_notices(win_target).replace(b"=== windows-sys ", b"=== other-sys ")
entries = [
    (e[0], e[1], bad_win_notices) if e[0] == "THIRD-PARTY-NOTICES.txt" else e
    for e in valid_zip_entries(win_target)
]
write_zip(p, entries)
assert_fail("THIRD-PARTY-NOTICES.txt missing windows-sys on windows-msvc", p, win_target, "'=== windows-sys '")

# 9. Mismatched archive filename vs target-triple
assert_fail(
    "mismatched archive filename vs target-triple",
    valid_dir / mac_name,
    musl_target,
    "archive basename",
)

# 10. Portable Python 3 resolution under fake PATH (PR589-WINDOWS-PYTHON3-MISSING).
bash_bin = shutil.which("bash")
if not bash_bin:
    raise SystemExit("Suite 3: required 'bash' executable not found on PATH")

py_exe_q = shlex.quote(sys.executable)
valid_archive = valid_dir / musl_name


def write_shim(bin_dir, name, content):
    bin_dir.mkdir(parents=True, exist_ok=True)
    shim = bin_dir / name
    shim.write_bytes(content.encode("utf-8"))
    shim.chmod(0o755)


def run_verify_with_path(fake_bin):
    return subprocess.run(
        [bash_bin, verifier, str(valid_archive), musl_target, "--repo-root", str(repo_dir)],
        capture_output=True,
        check=False,
        env={**os.environ, "PATH": str(fake_bin)},
    )


def assert_path_pass(desc, fake_bin):
    proc = run_verify_with_path(fake_bin)
    if proc.returncode != 0:
        raise SystemExit(
            f"Suite 3 fake-PATH ({desc}) exited {proc.returncode}, expected 0: "
            f"{proc.stderr.decode('utf-8', errors='replace')}"
        )


def assert_path_fail(desc, fake_bin, expected_err):
    proc = run_verify_with_path(fake_bin)
    stderr_text = proc.stderr.decode("utf-8", errors="replace")
    if proc.returncode != 1:
        raise SystemExit(
            f"Suite 3 fake-PATH ({desc}) exited {proc.returncode}, expected 1: "
            f"{stderr_text}"
        )
    if expected_err not in stderr_text:
        raise SystemExit(
            f"Suite 3 fake-PATH ({desc}) stderr missing {expected_err!r}: {stderr_text!r}"
        )


failing_py3_shim = "#!/bin/sh\nexit 49\n"
working_py_shim = f'#!/bin/sh\nexec {py_exe_q} "$@"\n'
working_py_launcher_shim = (
    "#!/bin/sh\n"
    'if [ "${1:-}" = "-3" ]; then\n'
    "  shift\n"
    f'  exec {py_exe_q} "$@"\n'
    "fi\n"
    "exit 1\n"
)
fake_py2_shim = (
    "#!/bin/sh\n"
    'if [ "${1:-}" = "-c" ] && [ "$#" -ge 2 ]; then\n'
    "  shift\n"
    '  code="$1"\n'
    "  shift\n"
    f"  exec {py_exe_q} -c '\n"
    "import sys, types\n"
    "real_sys = sys\n"
    "code = real_sys.argv[1]\n"
    'fake_sys = types.ModuleType("sys")\n'
    "fake_sys.__dict__.update(real_sys.__dict__)\n"
    'fake_sys.version_info = (2, 7, 18, "final", 0)\n'
    'fake_sys.argv = ["-c"] + real_sys.argv[2:]\n'
    'real_sys.modules["sys"] = fake_sys\n'
    "try:\n"
    '    exec(compile(code, "<fake-py2>", "exec"), {"__name__": "__main__"})\n'
    "finally:\n"
    '    real_sys.modules["sys"] = real_sys\n'
    '\' "$code" "$@"\n'
    "fi\n"
    "exit 1\n"
)

# (a) Failing python3 stub (exit 49, WindowsApps Store alias) + working python -> exit 0.
fake_bin_a = work_root / "fake_path_a"
write_shim(fake_bin_a, "python3", failing_py3_shim)
write_shim(fake_bin_a, "python", working_py_shim)
assert_path_pass("(a) failing python3 + working python", fake_bin_a)

# (b) Failing python3 stub + fake Python 2 python + working py -3 -> exit 0.
fake_bin_b = work_root / "fake_path_b"
write_shim(fake_bin_b, "python3", failing_py3_shim)
write_shim(fake_bin_b, "python", fake_py2_shim)
write_shim(fake_bin_b, "py", working_py_launcher_shim)
assert_path_pass("(b) failing python3 + fake py2 python + working py -3", fake_bin_b)

# (c) Failing python3 stub ONLY -> fail closed with exit 1 and stderr mentioning python3.
fake_bin_c = work_root / "fake_path_c"
write_shim(fake_bin_c, "python3", failing_py3_shim)
assert_path_fail("(c) failing python3 only", fake_bin_c, "python3")

# (d) Fake Python 2 python ONLY -> fail closed with exit 1 and stderr mentioning python3.
fake_bin_d = work_root / "fake_path_d"
write_shim(fake_bin_d, "python", fake_py2_shim)
assert_path_fail("(d) fake Python 2 only", fake_bin_d, "python3")

# 11. Offline git repository fixture exercising --git-head mode (PR589-GIT-HEAD-MODE-NEVER-EXERCISED):
git_bin = shutil.which("git")
if not git_bin:
    raise SystemExit("Suite 3: required 'git' executable not found on PATH")

git_env = {
    k: v
    for k, v in os.environ.items()
    if k
    not in (
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    )
}
git_env["GIT_CONFIG_GLOBAL"] = os.devnull
git_env["GIT_CONFIG_SYSTEM"] = os.devnull


def run_git(*args):
    cmd = [git_bin, *args]
    proc = subprocess.run(cmd, env=git_env, capture_output=True, check=False)
    if proc.returncode != 0:
        stdout_text = proc.stdout.decode("utf-8", errors="replace")
        stderr_text = proc.stderr.decode("utf-8", errors="replace")
        raise SystemExit(
            f"Suite 3 git fixture command {cmd!r} failed (rc={proc.returncode}): "
            f"stdout={stdout_text!r} stderr={stderr_text!r}"
        )
    return proc


git_repo = work_root / "git_head_repo"
run_git("init", "-q", str(git_repo))
for cfg_key, cfg_val in (
    ("user.name", "upstroke CI"),
    ("user.email", "ci@upstroke.local"),
    ("core.autocrlf", "false"),
    ("commit.gpgsign", "false"),
    ("gc.auto", "0"),
    ("core.hooksPath", os.devnull),
):
    run_git("-C", str(git_repo), "config", "--local", cfg_key, cfg_val)

(git_repo / "LICENSE").write_bytes(license_lf)
(git_repo / "NOTICE").write_bytes(notice_lf)
run_git("-C", str(git_repo), "add", "LICENSE", "NOTICE")
run_git("-C", str(git_repo), "commit", "-q", "-m", "commit LF LICENSE and NOTICE")

tampered_wt_notice = b"TAMPERED WORKING TREE NOTICE\n"
(git_repo / "LICENSE").write_bytes(license_lf.replace(b"\n", b"\r\n"))
(git_repo / "NOTICE").write_bytes(tampered_wt_notice)


def run_verify_git(archive_path, target, target_repo, use_git_head):
    return subprocess.run(
        [
            bash_bin,
            verifier,
            str(archive_path),
            target,
            "--repo-root",
            str(target_repo),
            *(["--git-head"] if use_git_head else []),
        ],
        capture_output=True,
        check=False,
        env=git_env,
    )


def assert_git_pass(desc, archive_path, target, target_repo, use_git_head):
    proc = run_verify_git(archive_path, target, target_repo, use_git_head)
    if proc.returncode != 0:
        raise SystemExit(
            f"Suite 3 --git-head ({desc}) exited {proc.returncode}, expected 0: "
            f"{proc.stderr.decode('utf-8', errors='replace')}"
        )


def assert_git_fail(desc, archive_path, target, target_repo, use_git_head, *expected_errs):
    proc = run_verify_git(archive_path, target, target_repo, use_git_head)
    stderr_text = proc.stderr.decode("utf-8", errors="replace")
    if proc.returncode != 1:
        raise SystemExit(
            f"Suite 3 --git-head ({desc}) exited {proc.returncode}, expected 1: "
            f"{stderr_text}"
        )
    for expected_err in expected_errs:
        if expected_err not in stderr_text:
            raise SystemExit(
                f"Suite 3 --git-head ({desc}) stderr missing {expected_err!r}: {stderr_text!r}"
            )


# (a) Valid .tar.gz and .zip archives built from committed LF LICENSE/NOTICE pass with
# --repo-root <git_repo> --git-head despite CRLF LICENSE and tampered NOTICE in the working tree.
assert_git_pass(
    "(a) valid tar.gz with --git-head",
    valid_dir / musl_name,
    musl_target,
    git_repo,
    True,
)
assert_git_pass(
    "(a) valid zip with --git-head",
    win_valid,
    win_target,
    git_repo,
    True,
)

# (b) Tampered archives fail closed with --repo-root <git_repo> --git-head.
assert_git_fail(
    "(b) tampered LICENSE tar.gz with --git-head",
    work_root / "neg_license_mismatch" / musl_name,
    musl_target,
    git_repo,
    True,
    "do not match expected LICENSE",
)

p_wt_notice_tar = work_root / "neg_git_head_wt_notice_tar" / musl_name
entries = [
    (e[0], e[1], tampered_wt_notice, e[3], e[4]) if e[0] == "NOTICE" else e
    for e in valid_tar_entries(musl_target)
]
write_tar_gz(p_wt_notice_tar, entries)
assert_git_fail(
    "(b) archive matching mutated working-tree NOTICE tar.gz with --git-head",
    p_wt_notice_tar,
    musl_target,
    git_repo,
    True,
    "do not match expected NOTICE",
)

p_wt_notice_zip = work_root / "neg_git_head_wt_notice_zip" / win_name
entries = [
    (e[0], e[1], tampered_wt_notice) if e[0] == "NOTICE" else e
    for e in valid_zip_entries(win_target)
]
write_zip(p_wt_notice_zip, entries)
assert_git_fail(
    "(b) archive matching mutated working-tree NOTICE zip with --git-head",
    p_wt_notice_zip,
    win_target,
    git_repo,
    True,
    "do not match expected NOTICE",
)

# (c) Omitting --git-head against git_repo fails closed on valid archives, reporting both
# the working-tree CRLF LICENSE and the working-tree NOTICE mismatch.
assert_git_fail(
    "(c) valid tar.gz against git_repo without --git-head",
    valid_dir / musl_name,
    musl_target,
    git_repo,
    False,
    "contains CR",
    "do not match expected NOTICE",
)
assert_git_fail(
    "(c) valid zip against git_repo without --git-head",
    win_valid,
    win_target,
    git_repo,
    False,
    "contains CR",
    "do not match expected NOTICE",
)

# (d) Passing --git-head against non-git repo_dir fails closed without working-tree fallback.
assert_git_fail(
    "(d) valid tar.gz against non-git repo_dir with --git-head",
    valid_dir / musl_name,
    musl_target,
    repo_dir,
    True,
    "HEAD:LICENSE",
)
assert_git_fail(
    "(d) valid zip against non-git repo_dir with --git-head",
    win_valid,
    win_target,
    repo_dir,
    True,
    "HEAD:LICENSE",
)
PY

# =============================================================================
# Suite 4: Live release.yml structural + ci.yml nextest-parity checks (SPEC-8)
# Pure Python 3 standard library ONLY — zero PyYAML/yaml import.
# =============================================================================

maintaining_doc="$repo_root/MAINTAINING.md"
release_run_python3 - "$release_workflow" "$ci_workflow" "$release_assets_script" "$maintaining_doc" <<'PY'
import json
from pathlib import Path
import re
import subprocess
import sys

release_yml_path = Path(sys.argv[1])
ci_yml_path = Path(sys.argv[2])
release_assets_script = sys.argv[3]
maintaining_path = Path(sys.argv[4])

KEY_VAL_RE = re.compile(r'^(?:"([^"]+)"|\'([^\']+)\'|([A-Za-z0-9_.-]+)):(?:[ \t]+(.*)|[ \t]*)$')
BLOCK_SCALAR_RE = re.compile(r'^[|>][+-]?$')
YAML_MERGE_KEY_RE = re.compile(r'(?:^|[\s,{]|-\s+)(?:"<<"|\'<<\'|<<)\s*:')
YAML_ALIAS_RE = re.compile(r"(?:^|[\s,\[:{])\*[A-Za-z0-9_-]+")
PINNED_ACTION_RE = re.compile(r'^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$')
NEXTEST_ARCHIVE_CMD_RE = re.compile(r'(?:^|[\s"\'])nextest\s+archive\b')
NEXTEST_RUN_CMD_RE = re.compile(r'(?:^|[\s"\'])nextest\s+run\b')
NEXTEST_URL_RE = re.compile(
    r'https://github\.com/nextest-rs/nextest/releases/download/'
    r'cargo-nextest-([0-9]+\.[0-9]+\.[0-9]+)/'
    r'cargo-nextest-([0-9]+\.[0-9]+\.[0-9]+)-([A-Za-z0-9_-]+)\.(?:tar\.gz|zip)'
)
UNIX_SHA_RE = re.compile(
    r'echo\s+"([0-9a-f]{64})  \$archive"\s*\|\s*(?:sha256sum|shasum -a 256)\s+-c\s+-'
)
WIN_SHA_RE = re.compile(r"\$hash\s+-cne\s+'([0-9a-f]{64})'")


def strip_yaml_comment(text):
    """Strip an unquoted trailing YAML comment (# at start or preceded by space/tab)."""
    s = text.strip()
    if not s:
        return ""
    in_single = False
    in_double = False
    i = 0
    while i < len(s):
        ch = s[i]
        if in_single:
            if ch == "'":
                if i + 1 < len(s) and s[i + 1] == "'":
                    i += 2
                    continue
                in_single = False
        elif in_double:
            if ch == "\\" and i + 1 < len(s):
                i += 2
                continue
            if ch == '"':
                in_double = False
        else:
            if ch == "'" and (i == 0 or s[i - 1] in (" ", "\t", "[", "{", ",", ":", "(", "=")):
                in_single = True
            elif ch == '"':
                in_double = True
            elif ch == "#" and (i == 0 or s[i - 1] in (" ", "\t")):
                return s[:i].rstrip()
        i += 1
    return s


def unquote_scalar(val):
    if len(val) >= 2 and val[0] == '"' and val[-1] == '"':
        try:
            return json.loads(val)
        except json.JSONDecodeError:
            return val[1:-1]
    if len(val) >= 2 and val[0] == "'" and val[-1] == "'":
        return val[1:-1].replace("''", "'")
    return val


def parse_inline_list(val):
    inner = val[1:-1].strip()
    if not inner:
        return []
    items = []
    buf = []
    in_single = False
    in_double = False
    i = 0
    while i < len(inner):
        ch = inner[i]
        if in_single:
            buf.append(ch)
            if ch == "'":
                in_single = False
        elif in_double:
            buf.append(ch)
            if ch == "\\" and i + 1 < len(inner):
                i += 1
                buf.append(inner[i])
            elif ch == '"':
                in_double = False
        else:
            if ch == "'":
                in_single = True
                buf.append(ch)
            elif ch == '"':
                in_double = True
                buf.append(ch)
            elif ch == ",":
                items.append(unquote_scalar("".join(buf).strip()))
                buf = []
            else:
                buf.append(ch)
        i += 1
    tail = "".join(buf).strip()
    if tail:
        items.append(unquote_scalar(tail))
    return items


def parse_inline_value(raw_val):
    cleaned = strip_yaml_comment(raw_val)
    if cleaned == "{}":
        return {}
    if cleaned == "[]":
        return []
    if cleaned.startswith("[") and cleaned.endswith("]"):
        return parse_inline_list(cleaned)
    return unquote_scalar(cleaned)


def parse_workflow_yaml_text(raw_text, source_name="<memory>"):
    """Fail-closed pure-stdlib indentation/block parser for GitHub Actions YAML."""
    raw_lines = raw_text.splitlines()
    n = len(raw_lines)

    def line_indent(idx):
        line = raw_lines[idx]
        stripped = line.lstrip(" ")
        if stripped.startswith("\t"):
            raise ValueError(f"{source_name}:{idx + 1}: tab indentation is not permitted")
        return len(line) - len(stripped)

    def next_sig(idx):
        while idx < n:
            s = raw_lines[idx].strip()
            if s != "" and not s.startswith("#"):
                break
            idx += 1
        return idx

    def consume_block_scalar(start_idx, parent_indent):
        collected = []
        idx = start_idx
        while idx < n:
            if raw_lines[idx].strip() == "":
                collected.append("")
                idx += 1
            elif line_indent(idx) > parent_indent:
                collected.append(raw_lines[idx])
                idx += 1
            else:
                break
        non_empty = [line for line in collected if line.strip() != ""]
        if not non_empty:
            return "", idx
        min_ind = min(len(line) - len(line.lstrip(" ")) for line in non_empty)
        dedented = [line[min_ind:] if len(line) >= min_ind else "" for line in collected]
        while dedented and dedented[-1] == "":
            dedented.pop()
        return "\n".join(dedented), idx

    def parse_mapping_entry(entry_text, line_idx, key_indent, block_parent_indent):
        m = KEY_VAL_RE.match(entry_text)
        if not m:
            raise ValueError(f"{source_name}:{line_idx + 1}: malformed YAML mapping entry: {entry_text!r}")
        key = m.group(1) or m.group(2) or m.group(3)
        raw_val = (m.group(4) or "").strip()
        val_clean = strip_yaml_comment(raw_val)

        if val_clean == "":
            nxt = next_sig(line_idx + 1)
            if nxt < n:
                nxt_ind = line_indent(nxt)
                nxt_rest = raw_lines[nxt][nxt_ind:]
                if nxt_ind > key_indent or (
                    nxt_ind == key_indent and (nxt_rest == "-" or nxt_rest.startswith("- "))
                ):
                    val, after = parse_block(nxt, key_indent)
                    return key, val, after
            return key, None, line_idx + 1

        if BLOCK_SCALAR_RE.fullmatch(val_clean):
            val, after = consume_block_scalar(line_idx + 1, block_parent_indent)
            return key, val, after

        return key, parse_inline_value(raw_val), line_idx + 1

    def parse_block(idx, min_indent):
        idx = next_sig(idx)
        if idx >= n or line_indent(idx) < min_indent:
            return None, idx
        base = line_indent(idx)
        rest = raw_lines[idx][base:]

        if rest == "-" or rest.startswith("- "):
            items = []
            while idx < n:
                idx = next_sig(idx)
                if idx >= n or line_indent(idx) != base:
                    break
                cur = raw_lines[idx][base:]
                if not (cur == "-" or cur.startswith("- ")):
                    break
                after_dash = cur[2:] if cur.startswith("- ") else ""
                item_indent = base + 2
                if strip_yaml_comment(after_dash) == "":
                    item, idx = parse_block(idx + 1, base + 1)
                    items.append(item)
                elif KEY_VAL_RE.match(after_dash):
                    k, v, idx = parse_mapping_entry(after_dash, idx, item_indent, item_indent)
                    mapping = {k: v}
                    while idx < n:
                        idx = next_sig(idx)
                        if idx >= n or line_indent(idx) != item_indent:
                            break
                        sib = raw_lines[idx][item_indent:]
                        if sib == "-" or sib.startswith("- "):
                            break
                        k2, v2, idx = parse_mapping_entry(sib, idx, item_indent, item_indent)
                        if k2 in mapping:
                            raise ValueError(f"{source_name}:{idx}: duplicate YAML key {k2!r}")
                        mapping[k2] = v2
                    items.append(mapping)
                else:
                    items.append(parse_inline_value(after_dash))
                    idx += 1
            return items, idx

        mapping = {}
        while idx < n:
            idx = next_sig(idx)
            if idx >= n or line_indent(idx) != base:
                break
            cur = raw_lines[idx][base:]
            if cur == "-" or cur.startswith("- "):
                break
            k, v, idx = parse_mapping_entry(cur, idx, base, base)
            if k in mapping:
                raise ValueError(f"{source_name}:{idx}: duplicate YAML key {k!r}")
            mapping[k] = v
        return mapping, idx

    parsed, end_idx = parse_block(0, 0)
    remaining = next_sig(end_idx)
    if remaining != n:
        raise ValueError(
            f"{source_name}:{remaining + 1}: YAML parser stopped before EOF at line {raw_lines[remaining]!r}"
        )
    if not isinstance(parsed, dict):
        raise ValueError(f"{source_name}: workflow root must be a YAML mapping")
    return parsed, raw_text


def parse_workflow_yaml(path):
    """Fail-closed pure-stdlib indentation/block parser for GitHub Actions YAML."""
    return parse_workflow_yaml_text(path.read_text(encoding="utf-8"), str(path))


def as_list(val):
    if isinstance(val, list):
        return val
    if isinstance(val, str):
        return [val]
    return []


def extract_nextest_specs(workflow, wf_name):
    """Extract {job_id: (platform, version, sha256)} from every cargo-nextest install step."""
    found = {}
    jobs = workflow.get("jobs", {})
    for job_id, job in jobs.items():
        if not isinstance(job, dict):
            continue
        for step in job.get("steps") or []:
            if not isinstance(step, dict):
                continue
            run_body = step.get("run")
            if not isinstance(run_body, str) or "nextest-rs/nextest/releases/download/" not in run_body:
                continue
            urls = NEXTEST_URL_RE.findall(run_body)
            if len(urls) != 1:
                raise AssertionError(
                    f"{wf_name} job {job_id!r}: expected exactly 1 cargo-nextest download URL, found {len(urls)}"
                )
            tag_ver, file_ver, platform = urls[0]
            if tag_ver != file_ver:
                raise AssertionError(
                    f"{wf_name} job {job_id!r}: nextest tag version {tag_ver!r} != filename version {file_ver!r}"
                )
            unix_shas = UNIX_SHA_RE.findall(run_body)
            win_shas = WIN_SHA_RE.findall(run_body)
            if platform == "x86_64-pc-windows-msvc":
                if "Get-FileHash -Algorithm SHA256" not in run_body or len(win_shas) != 1:
                    raise AssertionError(
                        f"{wf_name} job {job_id!r}: missing Windows SHA-256 verification for cargo-nextest"
                    )
                digest = win_shas[0]
            else:
                if len(unix_shas) != 1:
                    raise AssertionError(
                        f"{wf_name} job {job_id!r}: missing Unix SHA-256 verification for cargo-nextest"
                    )
                digest = unix_shas[0]
            if job_id in found:
                raise AssertionError(f"{wf_name} job {job_id!r}: multiple cargo-nextest install steps")
            found[job_id] = (platform, tag_ver, digest)
    return found


errors = []


def check(cond, msg):
    if not cond:
        errors.append(msg)


# Load canonical release targets/archives from release-assets.sh.
pairs_proc = subprocess.run(
    ["bash", release_assets_script, "--pairs"],
    capture_output=True,
    text=True,
    check=True,
)
canonical_pairs = [tuple(line.split()) for line in pairs_proc.stdout.strip().splitlines()]
canonical_assets = [asset for _target, asset in canonical_pairs]
check(len(canonical_pairs) == 5, f"expected 5 canonical release pairs, got {len(canonical_pairs)}")

rel, rel_raw = parse_workflow_yaml(release_yml_path)
ci, _ci_raw = parse_workflow_yaml(ci_yml_path)

# 1. Top-level triggers, RUSTFLAGS, permissions.
rel_on = rel.get("on")
check(isinstance(rel_on, dict), "release.yml missing top-level 'on:' mapping")
if isinstance(rel_on, dict):
    check("workflow_dispatch" in rel_on, "release.yml missing top-level 'workflow_dispatch:' trigger")
    push_cfg = rel_on.get("push")
    check(
        isinstance(push_cfg, dict) and bool(push_cfg.get("tags")),
        "release.yml missing 'on.push.tags'",
    )

rel_env = rel.get("env")
check(
    isinstance(rel_env, dict) and rel_env.get("RUSTFLAGS") == "-D warnings",
    "release.yml missing workflow-level 'RUSTFLAGS: -D warnings'",
)
rel_perms = rel.get("permissions")
check(
    isinstance(rel_perms, dict) and rel_perms.get("contents") == "read",
    "release.yml missing top-level 'permissions: {contents: read}'",
)

jobs = rel.get("jobs")
check(isinstance(jobs, dict) and bool(jobs), "release.yml missing 'jobs:' mapping")
if not isinstance(jobs, dict):
    jobs = {}

# 2. Every uses: action pinned to 40-hex SHA; forbidden strings absent.
uses_count = 0
checkout_count = 0
for job_id, job in jobs.items():
    if not isinstance(job, dict):
        continue
    if "uses" in job:
        uses_count += 1
        val = str(job["uses"])
        check(
            bool(PINNED_ACTION_RE.fullmatch(val)),
            f"release.yml job {job_id!r} uses unpinned action: {val!r}",
        )
    for idx, step in enumerate(job.get("steps") or []):
        if not isinstance(step, dict):
            continue
        if "uses" in step:
            uses_count += 1
            val = str(step["uses"])
            check(
                bool(PINNED_ACTION_RE.fullmatch(val)),
                f"release.yml job {job_id!r} step {idx} uses unpinned action: {val!r}",
            )
            # 3. Every actions/checkout step sets persist-credentials: false.
            if val.startswith("actions/checkout@"):
                checkout_count += 1
                with_cfg = step.get("with")
                check(
                    isinstance(with_cfg, dict)
                    and str(with_cfg.get("persist-credentials", "")).lower() == "false",
                    f"release.yml job {job_id!r} step {idx} actions/checkout missing 'persist-credentials: false'",
                )

check(uses_count > 0, "release.yml parsed zero 'uses:' steps")
check(checkout_count >= len(jobs), f"release.yml has {len(jobs)} jobs but only {checkout_count} checkout steps")

for forbidden in ("extract-ci-shards.py", "fromJSON", "taiki-e/install-action"):
    check(
        forbidden.lower() not in rel_raw.lower(),
        f"release.yml must not reference forbidden pattern {forbidden!r}",
    )

# 4. verify job invariants.
verify_job = jobs.get("verify")
check(isinstance(verify_job, dict), "release.yml missing 'verify' job")
if isinstance(verify_job, dict):
    verify_outputs = verify_job.get("outputs")
    check(
        isinstance(verify_outputs, dict) and bool(verify_outputs.get("version")),
        "verify job must export outputs.version",
    )
    verify_steps = [s for s in (verify_job.get("steps") or []) if isinstance(s, dict)]
    verify_runs = [s.get("run", "") for s in verify_steps if isinstance(s.get("run"), str)]
    all_verify_run = "\n".join(verify_runs)

    check(
        "grep -m1 '^version'" not in all_verify_run,
        "verify job must not use fragile `grep -m1 '^version'`",
    )
    check(
        "tomllib" in all_verify_run and '["package"]["version"]' in all_verify_run,
        "verify job must use structural Python tomllib for [package].version",
    )
    check(
        any(
            s.get("run", "").strip() == "cargo fmt --check" and "if" not in s
            for s in verify_steps
        ),
        "verify job missing unconditional 'cargo fmt --check'",
    )
    check(
        any(
            s.get("run", "").strip() == "cargo clippy --locked --all-targets --all-features -- -D warnings"
            and "if" not in s
            for s in verify_steps
        ),
        "verify job missing unconditional 'cargo clippy --locked --all-targets --all-features -- -D warnings'",
    )
    check(
        any(
            s.get("run", "").strip() == "bash .github/scripts/test-release-record.sh"
            and "if" not in s
            for s in verify_steps
        ),
        "verify job missing unconditional 'bash .github/scripts/test-release-record.sh'",
    )

    ancestry_steps = [
        s for s in verify_steps
        if isinstance(s.get("run"), str) and "merge-base --is-ancestor" in s["run"]
    ]
    check(len(ancestry_steps) == 1, "verify job must have a tag-ancestry check step")
    expected_fetch_guard = (
        "git rev-parse --verify --quiet refs/remotes/origin/master >/dev/null "
        "|| git fetch --no-tags origin master:refs/remotes/origin/master"
    )
    for s in ancestry_steps:
        check(
            s.get("if") == "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')",
            "verify job tag-ancestry step must be guarded for tag push so workflow_dispatch runs cleanly",
        )
        ancestry_lines = [ln.strip() for ln in s["run"].splitlines()]
        check(
            expected_fetch_guard in ancestry_lines,
            f"verify job tag-ancestry step must guard git fetch with {expected_fetch_guard!r}",
        )

    version_steps = [
        s for s in verify_steps
        if isinstance(s.get("run"), str) and "tomllib" in s["run"]
    ]
    check(len(version_steps) == 1, "verify job must have a manifest version step using tomllib")
    for s in version_steps:
        run_txt = s["run"]
        check(
            'GITHUB_EVENT_NAME' in run_txt and 'refs/tags/v*' in run_txt,
            "verify job tag-equality check must be guarded so workflow_dispatch runs cleanly",
        )

# 5. All 4 build-tests-* jobs.
build_specs = [
    ("build-tests-linux-musl-x64", "x86_64-unknown-linux-musl"),
    ("build-tests-linux-musl-arm64", "aarch64-unknown-linux-musl"),
    ("build-tests-macos", None),
    ("build-tests-windows", None),
]
for job_id, musl_target in build_specs:
    job = jobs.get(job_id)
    check(isinstance(job, dict), f"release.yml missing {job_id!r} job")
    if not isinstance(job, dict):
        continue
    check(
        set(as_list(job.get("needs"))) == {"verify"},
        f"{job_id}: needs must equal {{'verify'}}, got {as_list(job.get('needs'))!r}",
    )
    outputs = job.get("outputs")
    check(
        isinstance(outputs, dict) and bool(outputs.get("rust_version")),
        f"{job_id}: must export outputs.rust_version",
    )
    steps = [s for s in (job.get("steps") or []) if isinstance(s, dict)]

    archive_steps = [
        s for s in steps
        if isinstance(s.get("run"), str) and NEXTEST_ARCHIVE_CMD_RE.search(s["run"])
    ]
    check(len(archive_steps) == 1, f"{job_id}: expected exactly 1 nextest archive step")
    if archive_steps:
        run_txt = archive_steps[0]["run"]
        archive_lines = [ln for ln in run_txt.splitlines() if NEXTEST_ARCHIVE_CMD_RE.search(ln)]
        check(len(archive_lines) == 1, f"{job_id}: expected 1 nextest archive command line")
        if archive_lines:
            cmd = archive_lines[0]
            for flag in ("--locked", "--all-targets", "--all-features", ".tar.zst"):
                check(flag in cmd, f"{job_id}: nextest archive command missing {flag!r}")
            if musl_target is not None:
                check(
                    f"--target {musl_target}" in cmd,
                    f"{job_id}: musl build missing '--target {musl_target}'",
                )
                check(
                    '--config-file "$RUNNER_TEMP/nextest-musl.toml"' in cmd,
                    f"{job_id}: musl build missing '--config-file \"$RUNNER_TEMP/nextest-musl.toml\"'",
                )
                check(
                    f"{musl_target}/debug/deps" in run_txt,
                    f"{job_id}: nextest-musl.toml missing '{musl_target}/debug/deps'",
                )
                check(
                    f"{musl_target}/debug/build" in run_txt,
                    f"{job_id}: nextest-musl.toml missing '{musl_target}/debug/build'",
                )

    upload_steps = [
        s for s in steps
        if str(s.get("uses", "")).startswith("actions/upload-artifact@")
    ]
    check(len(upload_steps) == 1, f"{job_id}: expected 1 upload-artifact step")
    if upload_steps:
        w = upload_steps[0].get("with") or {}
        check(
            str(w.get("path", "")).endswith(".tar.zst"),
            f"{job_id}: uploaded archive path must end with .tar.zst",
        )
        check(
            str(w.get("retention-days", "")) == "1",
            f"{job_id}: upload-artifact must set retention-days: 1",
        )
        check(
            str(w.get("compression-level", "")) == "0",
            f"{job_id}: upload-artifact must set compression-level: 0",
        )

# 6. All 4 test-* jobs.
test_specs = [
    ("test-linux-musl-x64", "build-tests-linux-musl-x64", 4, "x86_64-unknown-linux-musl", False),
    ("test-linux-musl-arm64", "build-tests-linux-musl-arm64", 4, "aarch64-unknown-linux-musl", False),
    ("test-macos", "build-tests-macos", 8, None, True),
    ("test-windows", "build-tests-windows", 16, None, True),
]
for job_id, build_job_id, shard_count, musl_target, needs_folds_case in test_specs:
    job = jobs.get(job_id)
    check(isinstance(job, dict), f"release.yml missing {job_id!r} job")
    if not isinstance(job, dict):
        continue
    check(
        build_job_id in as_list(job.get("needs")),
        f"{job_id}: must depend on {build_job_id!r} in needs",
    )

    matrix_inc = (((job.get("strategy") or {}).get("matrix") or {}).get("include")) or []
    partitions = [str(entry.get("partition", "")) for entry in matrix_inc if isinstance(entry, dict)]
    expected_parts = [f"{i}/{shard_count}" for i in range(1, shard_count + 1)]
    check(
        partitions == expected_parts,
        f"{job_id}: partitions must be exact contiguous 1/{shard_count}..{shard_count}/{shard_count}, got {partitions}",
    )

    steps = [s for s in (job.get("steps") or []) if isinstance(s, dict)]
    rust_steps = [
        s for s in steps
        if str(s.get("uses", "")).startswith("dtolnay/rust-toolchain@")
    ]
    check(len(rust_steps) == 1, f"{job_id}: expected 1 dtolnay/rust-toolchain step")
    if rust_steps:
        rw = rust_steps[0].get("with") or {}
        want_tc = f"${{{{ needs.{build_job_id}.outputs.rust_version }}}}"
        check(
            rw.get("toolchain") == want_tc,
            f"{job_id}: toolchain must be {want_tc!r}, got {rw.get('toolchain')!r}",
        )
        check(
            "clippy" in str(rw.get("components", "")),
            f"{job_id}: rust-toolchain must install components: clippy",
        )
        if musl_target is not None:
            check(
                rw.get("targets") == musl_target,
                f"{job_id}: musl shard must install targets: {musl_target}",
            )

    run_steps = [
        s for s in steps
        if isinstance(s.get("run"), str) and NEXTEST_RUN_CMD_RE.search(s["run"])
    ]
    check(len(run_steps) == 1, f"{job_id}: expected 1 nextest run step")
    if run_steps:
        rstep = run_steps[0]
        rtxt = rstep["run"]
        for tok in (
            "nextest run",
            "--profile ci",
            "--archive-file",
            "--workspace-remap",
            "--partition",
            "count:${{ matrix.partition }}",
        ):
            check(tok in rtxt, f"{job_id}: nextest run step missing {tok!r}")
        if needs_folds_case:
            step_env = rstep.get("env") or {}
            check(
                step_env.get("UPSTROKE_TEST_TEMP_FOLDS_CASE") == "1",
                f"{job_id}: must set UPSTROKE_TEST_TEMP_FOLDS_CASE: '1'",
            )

# 7. test-windows specific invariants.
win_test_job = jobs.get("test-windows")
if isinstance(win_test_job, dict):
    win_matrix = (((win_test_job.get("strategy") or {}).get("matrix") or {}).get("include")) or []
    floors = []
    for entry in win_matrix:
        if isinstance(entry, dict) and "floor" in entry:
            try:
                val = int(str(entry["floor"]))
                floors.append(val)
            except ValueError:
                errors.append(f"test-windows: non-integer floor {entry['floor']!r}")
    check(
        len(floors) == 16 and all(f > 0 for f in floors) and sum(floors) >= 1700,
        f"test-windows: expected 16 positive shard floors summing >= 1700, got count={len(floors)} sum={sum(floors)}",
    )
    win_steps = [s for s in (win_test_job.get("steps") or []) if isinstance(s, dict)]
    win_run_steps = [
        s for s in win_steps
        if isinstance(s.get("run"), str) and NEXTEST_RUN_CMD_RE.search(s["run"])
    ]
    if win_run_steps:
        ws = win_run_steps[0]
        wenv = ws.get("env") or {}
        wrun = ws["run"]
        check(
            wenv.get("EXPECTED_RUST_VERSION") == "${{ needs.build-tests-windows.outputs.rust_version }}",
            "test-windows: test step must pass EXPECTED_RUST_VERSION from build-tests-windows.outputs.rust_version",
        )
        check("EXPECTED_RUST_VERSION" in wrun and "rustc --version" in wrun and "cargo --version" in wrun,
              "test-windows: must verify PATH rustc/cargo against EXPECTED_RUST_VERSION")
        check("Start-Process" in wrun, "test-windows: must invoke nextest via Start-Process")
        check("Tee-Object" not in wrun, "test-windows: must not pipe nextest via Tee-Object")
        check(
            "Win32_Process" in wrun and "upstroke%" in wrun,
            "test-windows: must enforce Win32_Process upstroke% survivor guard",
        )
        check(
            "Summary" in wrun and "$summary.Count -ne 1" in wrun,
            "test-windows: must enforce single Summary line check",
        )
        check(
            "${{ matrix.floor }}" in wrun,
            "test-windows: must enforce matrix.floor against parsed passing count",
        )

# 8. Live ci.yml nextest-parity check.
ci_nextest = extract_nextest_specs(ci, "ci.yml")
rel_nextest = extract_nextest_specs(rel, "release.yml")
check(len(ci_nextest) >= 6, f"ci.yml expected at least 6 cargo-nextest install jobs, found {len(ci_nextest)}")

expected_rel_nextest_jobs = {
    "build-tests-linux-musl-x64": "x86_64-unknown-linux-gnu",
    "test-linux-musl-x64": "x86_64-unknown-linux-gnu",
    "build-tests-linux-musl-arm64": "aarch64-unknown-linux-gnu",
    "test-linux-musl-arm64": "aarch64-unknown-linux-gnu",
    "build-tests-macos": "universal-apple-darwin",
    "test-macos": "universal-apple-darwin",
    "build-tests-windows": "x86_64-pc-windows-msvc",
    "test-windows": "x86_64-pc-windows-msvc",
}
for jid, want_plat in expected_rel_nextest_jobs.items():
    if jid not in rel_nextest:
        errors.append(f"release.yml job {jid!r} missing SHA-256-verified cargo-nextest install")
    elif rel_nextest[jid][0] != want_plat:
        errors.append(
            f"release.yml job {jid!r} downloads nextest platform {rel_nextest[jid][0]!r}, expected {want_plat!r}"
        )


def collapse_by_platform(specs, wf_name):
    versions = set()
    by_plat = {}
    for jid, (plat, ver, sha) in specs.items():
        versions.add(ver)
        if plat in by_plat and by_plat[plat] != (ver, sha):
            errors.append(
                f"{wf_name}: inconsistent nextest pin for {plat}: {by_plat[plat]} vs {(ver, sha)} in {jid}"
            )
        by_plat[plat] = (ver, sha)
    if len(versions) != 1:
        errors.append(f"{wf_name}: expected single cargo-nextest version across jobs, got {sorted(versions)}")
    return next(iter(versions)) if len(versions) == 1 else None, by_plat


ci_ver, ci_by_plat = collapse_by_platform(ci_nextest, "ci.yml")
rel_ver, rel_by_plat = collapse_by_platform(rel_nextest, "release.yml")

check(
    ci_ver is not None and rel_ver is not None and ci_ver == rel_ver,
    f"cargo-nextest version drift between ci.yml ({ci_ver}) and release.yml ({rel_ver})",
)

for shared_plat in (
    "x86_64-unknown-linux-gnu",
    "universal-apple-darwin",
    "x86_64-pc-windows-msvc",
):
    check(shared_plat in ci_by_plat, f"ci.yml missing cargo-nextest entry for {shared_plat}")
    check(shared_plat in rel_by_plat, f"release.yml missing cargo-nextest entry for {shared_plat}")
    if shared_plat in ci_by_plat and shared_plat in rel_by_plat:
        check(
            ci_by_plat[shared_plat] == rel_by_plat[shared_plat],
            f"cargo-nextest SHA-256/version drift for {shared_plat}: "
            f"ci.yml={ci_by_plat[shared_plat]} vs release.yml={rel_by_plat[shared_plat]}",
        )

arm_plat = "aarch64-unknown-linux-gnu"
check(arm_plat in rel_by_plat, f"release.yml missing cargo-nextest entry for {arm_plat}")
if arm_plat in rel_by_plat:
    arm_ver, arm_sha = rel_by_plat[arm_plat]
    check(
        arm_ver == ci_ver,
        f"release.yml {arm_plat} nextest version {arm_ver!r} != ci.yml version {ci_ver!r}",
    )
    check(
        bool(re.fullmatch(r"[0-9a-f]{64}", arm_sha)),
        f"release.yml {arm_plat} nextest digest is not 64-hex: {arm_sha!r}",
    )

# 9. binaries job invariants.
bin_job = jobs.get("binaries")
check(isinstance(bin_job, dict), "release.yml missing 'binaries' job")
if isinstance(bin_job, dict):
    bin_needs = set(as_list(bin_job.get("needs")))
    want_bin_needs = {"test-linux-musl-x64", "test-linux-musl-arm64", "test-macos", "test-windows"}
    check(
        want_bin_needs.issubset(bin_needs),
        f"binaries job must need all 4 test-* jobs {sorted(want_bin_needs)}, got {sorted(bin_needs)}",
    )
    bin_matrix = (((bin_job.get("strategy") or {}).get("matrix") or {}).get("include")) or []
    matrix_pairs = [
        (str(e.get("target", "")), str(e.get("archive", "")))
        for e in bin_matrix
        if isinstance(e, dict)
    ]
    check(
        len(matrix_pairs) == len(set(matrix_pairs)) and set(matrix_pairs) == set(canonical_pairs),
        f"binaries matrix pairs {matrix_pairs} do not match release-assets.sh {canonical_pairs}",
    )

    bin_steps = [s for s in (bin_job.get("steps") or []) if isinstance(s, dict)]
    setup_python_steps = [
        s for s in bin_steps
        if s.get("uses") == "actions/setup-python@ece7cb06caefa5fff74198d8649806c4678c61a1"
        and isinstance(s.get("with"), dict)
        and s["with"].get("python-version") == "3.12"
    ]
    check(
        len(setup_python_steps) == 1,
        "binaries job must pin actions/setup-python@ece7cb06caefa5fff74198d8649806c4678c61a1 with python-version '3.12'",
    )

    bare_python3_re = re.compile(r"(?:^|[\s;|&(])python3(?:\s|$)")
    for s in bin_steps:
        run_body = s.get("run")
        if not isinstance(run_body, str):
            continue
        step_name = s.get("name") or "<unnamed>"
        for ln in run_body.splitlines():
            code_line = ln.split("#", 1)[0]
            check(
                bare_python3_re.search(code_line) is None,
                f"binaries step {step_name!r} invokes bare 'python3' on line {ln!r}; use release_run_python3",
            )

    release_run_py3_re = re.compile(r"(?:^|[\s;|&(])release_run_python3(?:\s|$)")
    for expected_step_prefix in (
        "Verify static CRT imports",
        "Stage release files and attribution",
        "Package (Windows)",
    ):
        matched_steps = [
            s for s in bin_steps
            if str(s.get("name", "")).startswith(expected_step_prefix)
        ]
        check(
            len(matched_steps) == 1,
            f"binaries job expected exactly 1 step starting with {expected_step_prefix!r}, found {len(matched_steps)}",
        )
        if len(matched_steps) == 1:
            run_body = matched_steps[0].get("run") or ""
            has_release_run_py3 = any(
                release_run_py3_re.search(ln.split("#", 1)[0]) is not None
                for ln in run_body.splitlines()
            )
            check(
                has_release_run_py3,
                f"binaries step {matched_steps[0].get('name')!r} must invoke release_run_python3",
            )

    build_cmd_steps = [
        s for s in bin_steps
        if isinstance(s.get("run"), str) and "cargo build" in s["run"]
    ]
    check(len(build_cmd_steps) >= 2, "binaries job must have unix and windows cargo build steps")
    for s in build_cmd_steps:
        check("--locked" in s["run"], f"binaries cargo build step missing --locked: {s.get('name')!r}")

    win_build_steps = [
        s for s in build_cmd_steps
        if s.get("if") == "runner.os == 'Windows'"
    ]
    check(len(win_build_steps) == 1, "binaries job missing dedicated Windows build step")
    if win_build_steps:
        win_rf = str((win_build_steps[0].get("env") or {}).get("RUSTFLAGS", ""))
        check(
            "-D warnings" in win_rf and "-C target-feature=+crt-static" in win_rf,
            f"binaries Windows build must preserve '-D warnings' alongside '-C target-feature=+crt-static', got {win_rf!r}",
        )

    win_verify_steps = [
        s for s in bin_steps
        if s.get("if") == "runner.os == 'Windows'"
        and isinstance(s.get("run"), str)
        and "VCRUNTIME140" in s["run"]
    ]
    check(len(win_verify_steps) == 1, "binaries job missing Windows VCRUNTIME140 zero-import check")

    linux_verify_steps = [
        s for s in bin_steps
        if s.get("if") == "runner.os == 'Linux'"
        and isinstance(s.get("run"), str)
        and "dynamically linked" in s["run"]
        and "statically linked" in s["run"]
        and "ldd" in s["run"]
    ]
    check(len(linux_verify_steps) == 1, "binaries job missing Linux musl static-linkage check")

    mac_pkg_steps = [
        s for s in bin_steps
        if s.get("if") == "runner.os == 'macOS'"
        and isinstance(s.get("run"), str)
        and "COPYFILE_DISABLE=1" in s["run"]
    ]
    check(len(mac_pkg_steps) == 1, "binaries job missing COPYFILE_DISABLE=1 on macOS packaging")

    all_bin_runs = "\n".join(s.get("run", "") for s in bin_steps if isinstance(s.get("run"), str))
    check("git show HEAD:LICENSE" in all_bin_runs, "binaries job missing `git show HEAD:LICENSE` (SPEC-4)")
    check("git show HEAD:NOTICE" in all_bin_runs, "binaries job missing `git show HEAD:NOTICE` (SPEC-4)")
    check(
        ".github/scripts/generate-third-party-notices.py" in all_bin_runs,
        "binaries job must run generate-third-party-notices.py",
    )
    check(
        ".github/scripts/verify-release-archive.sh" in all_bin_runs and "--git-head" in all_bin_runs,
        "binaries job must run verify-release-archive.sh with --git-head",
    )

# 10. github-release job invariants.
gh_rel_job = jobs.get("github-release")
check(isinstance(gh_rel_job, dict), "release.yml missing 'github-release' job")
if isinstance(gh_rel_job, dict):
    check(
        set(as_list(gh_rel_job.get("needs"))) == {"verify", "binaries"},
        f"github-release job needs must equal {{'verify', 'binaries'}}, got {as_list(gh_rel_job.get('needs'))!r}",
    )
    check(
        gh_rel_job.get("if") == "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')",
        f"github-release job missing tag-push gate, got {gh_rel_job.get('if')!r}",
    )
    gh_steps = [s for s in (gh_rel_job.get("steps") or []) if isinstance(s, dict)]
    dl_steps = [
        s for s in gh_steps
        if str(s.get("uses", "")).startswith("actions/download-artifact@")
    ]
    check(
        len(dl_steps) == 1,
        f"github-release job must have exactly 1 actions/download-artifact step, found {len(dl_steps)}",
    )
    if len(dl_steps) == 1:
        dl_with = dl_steps[0].get("with")
        if not isinstance(dl_with, dict):
            dl_with = {}
        check(
            dl_with.get("path") == "${{ runner.temp }}/release-assets",
            f"github-release actions/download-artifact must set with.path to '${{{{ runner.temp }}}}/release-assets', got {dl_with.get('path')!r}",
        )
        check(
            str(dl_with.get("merge-multiple", "")).lower() == "true",
            f"github-release actions/download-artifact must set merge-multiple: true, got {dl_with.get('merge-multiple')!r}",
        )
        wanted_pattern = (
            "upstroke-{" + ",".join(asset[len("upstroke-"):] for asset in canonical_assets) + "}"
        )
        check(
            dl_with.get("pattern") == wanted_pattern,
            f"github-release actions/download-artifact must set pattern to '{wanted_pattern}', got {dl_with.get('pattern')!r}",
        )
    action_indices = [
        i for i, s in enumerate(gh_steps)
        if str(s.get("uses", "")).startswith("softprops/action-gh-release@")
    ]
    check(len(action_indices) == 1, "github-release job must have exactly 1 softprops/action-gh-release step")
    if len(action_indices) == 1:
        gh_idx = action_indices[0]
        files_raw = str((gh_steps[gh_idx].get("with") or {}).get("files", ""))
        listed_files = [ln.strip() for ln in files_raw.splitlines() if ln.strip()]
        asset_prefix = "${{ runner.temp }}/release-assets/"
        all_prefixed = all(f.startswith(asset_prefix) for f in listed_files)
        stripped_assets = [f[len(asset_prefix):] for f in listed_files]
        check(
            all_prefixed
            and len(listed_files) == len(set(listed_files))
            and set(stripped_assets) == set(canonical_assets),
            f"softprops/action-gh-release files {listed_files} must each start with {asset_prefix!r} with unique basenames matching release-assets.sh {canonical_assets}",
        )

        git_head_re = re.compile(r"(?:^|\s)--git-head(?:\s|$)")
        bare_asset_re = re.compile(r'(?:^|\s)["\']?\$\{?asset\}?["\']?(?:\s|$)')
        assets_dir_assign_re = re.compile(r"^\s*(?:(?:export|readonly)\s+)?assets_dir=")
        assets_dir_isolated_re = re.compile(
            r'^\s*(?:(?:export|readonly)\s+)?assets_dir=["\']?\$\{?RUNNER_TEMP\}?/release-assets["\']?\s*$'
        )

        pre_verify_invocations = []
        for i, s in enumerate(gh_steps):
            if i >= gh_idx or not isinstance(s.get("run"), str):
                continue
            current_assets_dir_isolated = False
            for ln in s["run"].splitlines():
                code_line = ln.split("#", 1)[0]
                if assets_dir_assign_re.search(code_line):
                    current_assets_dir_isolated = assets_dir_isolated_re.search(code_line) is not None
                if ".github/scripts/verify-release-archive.sh" in code_line:
                    has_git_head = git_head_re.search(code_line) is not None
                    uses_bare_asset = bare_asset_re.search(code_line) is not None
                    uses_isolated = (
                        "$RUNNER_TEMP/release-assets/" in code_line
                        or "${RUNNER_TEMP}/release-assets/" in code_line
                        or (
                            current_assets_dir_isolated
                            and ("$assets_dir/" in code_line or "${assets_dir}/" in code_line)
                        )
                    )
                    pre_verify_invocations.append((code_line.strip(), has_git_head, uses_bare_asset, uses_isolated))

        check(
            len(pre_verify_invocations) >= 1,
            "github-release must run verify-release-archive.sh BEFORE softprops/action-gh-release",
        )
        for cmd_line, has_git_head, uses_bare_asset, uses_isolated in pre_verify_invocations:
            check(
                has_git_head,
                f"github-release pre-publication verify-release-archive.sh must pass --git-head: {cmd_line!r}",
            )
            check(
                uses_isolated and not uses_bare_asset,
                f"github-release pre-publication verify-release-archive.sh must pass isolated $RUNNER_TEMP/release-assets asset path (not bare \"$asset\"): {cmd_line!r}",
            )

        post_vra_lines = []
        saw_verify_asset_idx = None
        published_va_checks = []
        for i, s in enumerate(gh_steps):
            if i <= gh_idx or not isinstance(s.get("run"), str):
                continue
            code_lines = [ln.split("#", 1)[0] for ln in s["run"].splitlines()]
            va_line_idxs = [
                idx for idx, ln in enumerate(code_lines)
                if "gh release verify-asset" in ln
            ]
            vra_line_idxs = [
                idx for idx, ln in enumerate(code_lines)
                if ".github/scripts/verify-release-archive.sh" in ln
            ]
            if va_line_idxs and vra_line_idxs:
                for idx in vra_line_idxs:
                    if idx > va_line_idxs[-1]:
                        post_vra_lines.append(code_lines[idx].strip())
            elif saw_verify_asset_idx is not None and i > saw_verify_asset_idx and vra_line_idxs:
                for idx in vra_line_idxs:
                    post_vra_lines.append(code_lines[idx].strip())
            if va_line_idxs and saw_verify_asset_idx is None:
                saw_verify_asset_idx = i

            current_assets_dir_isolated = False
            in_published_block = False
            for ln in code_lines:
                if assets_dir_assign_re.search(ln):
                    current_assets_dir_isolated = assets_dir_isolated_re.search(ln) is not None
                if "PUBLISHED_IN_THIS_RUN" in ln and re.search(r"(?:^|\s)if\b", ln):
                    in_published_block = True
                if in_published_block or ("PUBLISHED_IN_THIS_RUN" in ln and "gh release verify-asset" in ln):
                    if "gh release verify-asset" in ln:
                        uses_bare_asset = bare_asset_re.search(ln) is not None
                        uses_direct_isolated = (
                            "$RUNNER_TEMP/release-assets/$asset" in ln
                            or "${RUNNER_TEMP}/release-assets/$asset" in ln
                            or "$RUNNER_TEMP/release-assets/${asset}" in ln
                            or "${RUNNER_TEMP}/release-assets/${asset}" in ln
                        )
                        uses_var_isolated = current_assets_dir_isolated and (
                            "$assets_dir/$asset" in ln
                            or "${assets_dir}/$asset" in ln
                            or "$assets_dir/${asset}" in ln
                            or "${assets_dir}/${asset}" in ln
                        )
                        published_va_checks.append(
                            (ln.strip(), not uses_bare_asset and (uses_direct_isolated or uses_var_isolated))
                        )
                if in_published_block and re.search(r"(?:^|[;\s])fi(?:\s|$)", ln):
                    in_published_block = False

        check(
            len(post_vra_lines) >= 1,
            "github-release must run verify-release-archive.sh AFTER gh release verify-asset",
        )
        for cmd_line in post_vra_lines:
            check(
                git_head_re.search(cmd_line) is not None,
                f"github-release post-publication verify-release-archive.sh invocation must pass --git-head on that invocation line: {cmd_line!r}",
            )
        check(
            len(published_va_checks) >= 1 and all(ok for _ln, ok in published_va_checks),
            "github-release PUBLISHED_IN_THIS_RUN gh release verify-asset must reference isolated $RUNNER_TEMP/release-assets directory ($assets_dir/$asset or $RUNNER_TEMP/release-assets/$asset), not bare \"$asset\"",
        )
    all_gh_runs = "\n".join(s.get("run", "") for s in gh_steps if isinstance(s.get("run"), str))
    check(
        ".github/scripts/validate-release-record.sh" in all_gh_runs,
        "github-release must invoke validate-release-record.sh",
    )

# 11. crates-io job invariants.
crates_job = jobs.get("crates-io")
check(isinstance(crates_job, dict), "release.yml missing 'crates-io' job")
if isinstance(crates_job, dict):
    check(
        set(as_list(crates_job.get("needs"))) == {"verify", "github-release"},
        f"crates-io job needs must equal {{'verify', 'github-release'}}, got {as_list(crates_job.get('needs'))!r}",
    )
    expected_crates_if = (
        "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v') && "
        "(!contains(needs.verify.outputs.version, '-') || vars.UPSTROKE_CRATES_ALLOW_PRERELEASE == 'true')"
    )
    check(
        crates_job.get("if") == expected_crates_if,
        f"crates-io job 'if' gate must equal {expected_crates_if!r}, got {crates_job.get('if')!r}",
    )
    crates_steps = [s for s in (crates_job.get("steps") or []) if isinstance(s, dict)]
    publish_runs = [
        s["run"] for s in crates_steps
        if isinstance(s.get("run"), str) and "cargo publish" in s["run"]
    ]
    check(len(publish_runs) == 1, "crates-io job must have exactly 1 cargo publish step")
    for prun in publish_runs:
        check(
            "cargo publish --locked" in prun,
            f"crates-io job must run 'cargo publish --locked', got {prun!r}",
        )


def flatten_job_strings(obj):
    out = []
    if isinstance(obj, str):
        out.append(obj)
    elif isinstance(obj, dict):
        for k, v in obj.items():
            out.append(str(k))
            out.extend(flatten_job_strings(v))
    elif isinstance(obj, list):
        for item in obj:
            out.extend(flatten_job_strings(item))
    elif obj is not None:
        out.append(str(obj))
    return out


def check_d3b_release_invariants(rel_dict, rel_raw_text):
    d3b_errors = []

    def d3b_check(cond, msg):
        if not cond:
            d3b_errors.append(msg)

    # Workflow-level env: strict pin & secretless / alias guard
    # (PR619-WINGET-SECRETLESS-GATE-MISSES-WORKFLOW-ENV).
    expected_rel_env = {"CARGO_TERM_COLOR": "always", "RUSTFLAGS": "-D warnings"}
    d3b_env = rel_dict.get("env") if isinstance(rel_dict, dict) else None
    d3b_check(
        d3b_env == expected_rel_env,
        f"release.yml workflow-level 'env' must equal {expected_rel_env!r}, got {d3b_env!r}",
    )
    d3b_check(
        re.search(r"\bsecrets\b", "\n".join(flatten_job_strings(d3b_env)), re.IGNORECASE) is None,
        "release.yml workflow-level 'env' must contain zero 'secrets' references",
    )
    top_env_raw_lines = []
    in_top_env = False
    for raw_ln in rel_raw_text.splitlines():
        if not in_top_env:
            if re.match(r"^env:\s*(?:#.*)?$", raw_ln):
                in_top_env = True
                top_env_raw_lines.append(raw_ln)
            continue
        stripped = raw_ln.lstrip(" ")
        if stripped and not stripped.startswith("#"):
            if len(raw_ln) - len(stripped) == 0:
                break
        top_env_raw_lines.append(raw_ln)
    top_env_raw_text = "\n".join(top_env_raw_lines)
    d3b_check(
        bool(top_env_raw_lines)
        and "CARGO_TERM_COLOR" in top_env_raw_text
        and "RUSTFLAGS" in top_env_raw_text,
        "release.yml top-level raw 'env' block extraction must cover 'CARGO_TERM_COLOR' and 'RUSTFLAGS'",
    )
    d3b_check(
        bool(top_env_raw_lines)
        and re.search(r"\bsecrets\b", top_env_raw_text, re.IGNORECASE) is None,
        "release.yml top-level raw 'env' block must contain zero 'secrets' references",
    )
    for env_ln in top_env_raw_lines[1:]:
        env_stripped = env_ln.strip()
        if not env_stripped or env_stripped.startswith("#"):
            continue
        code_ln = strip_yaml_comment(env_stripped)
        d3b_check(
            YAML_MERGE_KEY_RE.search(code_ln) is None,
            f"release.yml top-level raw 'env' block must not use YAML merge keys: {env_ln!r}",
        )
        d3b_check(
            YAML_ALIAS_RE.search(code_ln) is None,
            f"release.yml top-level raw 'env' block must not use YAML aliases: {env_ln!r}",
        )

    d3b_jobs = rel_dict.get("jobs") if isinstance(rel_dict, dict) else {}
    if not isinstance(d3b_jobs, dict):
        d3b_jobs = {}

    # 12. homebrew job invariants.
    hb_job = d3b_jobs.get("homebrew")
    d3b_check(isinstance(hb_job, dict), "release.yml missing 'homebrew' job")
    if isinstance(hb_job, dict):
        hb_needs = set(as_list(hb_job.get("needs")))
        d3b_check(
            {"verify", "github-release"}.issubset(hb_needs),
            f"homebrew job needs must contain 'verify' and 'github-release', got {as_list(hb_job.get('needs'))!r}",
        )
        d3b_check(
            "crates-io" not in hb_needs and "winget-manifests" not in hb_needs,
            f"homebrew job must run in parallel with crates-io and winget-manifests, got needs={as_list(hb_job.get('needs'))!r}",
        )
        d3b_check(
            hb_job.get("permissions") == {"attestations": "read", "contents": "read"},
            f"homebrew job permissions must equal {{'attestations': 'read', 'contents': 'read'}}, got {hb_job.get('permissions')!r}",
        )
        hb_timeout = hb_job.get("timeout-minutes")
        d3b_check(
            hb_timeout is not None and str(hb_timeout).isdigit() and int(str(hb_timeout)) > 0,
            f"homebrew job must set positive timeout-minutes, got {hb_timeout!r}",
        )
        hb_if = " ".join(str(hb_job.get("if") or "").split())
        expected_hb_if = (
            "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v') && "
            "vars.UPSTROKE_HOMEBREW_PUBLISH == 'true' && !contains(needs.verify.outputs.version, '-')"
        )
        d3b_check(
            hb_if == expected_hb_if,
            f"homebrew job 'if' gate must equal {expected_hb_if!r}, got {hb_if!r}",
        )
        d3b_check(
            hb_job.get("environment") == "homebrew",
            f"homebrew job environment must equal 'homebrew', got {hb_job.get('environment')!r}",
        )
        hb_steps = [s for s in (hb_job.get("steps") or []) if isinstance(s, dict)]
        hb_all_text = "\n".join(flatten_job_strings(hb_job))
        hb_code_runs = "\n".join(
            ln.split("#", 1)[0]
            for s in hb_steps
            if isinstance(s.get("run"), str)
            for ln in s["run"].splitlines()
        )
        for required_tok in ("HOMEBREW_TAP_TOKEN", "sourcemaps/homebrew-tap"):
            d3b_check(
                required_tok in hb_all_text,
                f"homebrew job must reference {required_tok!r}",
            )
        for required_run_tok in (
            "packaging/homebrew/render-formula.py",
            "ruby -c",
            "gh release verify-asset",
            ".github/scripts/validate-release-record.sh",
            "http.https://github.com/.extraheader",
            "repos/sourcemaps/homebrew-tap",
            ".default_branch",
            "head=sourcemaps:release/v",
            '.head.repo.full_name == "sourcemaps/homebrew-tap"',
            '--base "$default_branch"',
        ):
            d3b_check(
                required_run_tok in hb_code_runs,
                f"homebrew job run steps must reference {required_run_tok!r}",
            )
        d3b_check(
            re.search(r"\bgh release verify\s", hb_code_runs) is not None,
            "homebrew job run steps must invoke 'gh release verify'",
        )
        d3b_check(
            re.search(r"\bgh\s+pr\s+list\b", hb_code_runs) is None,
            "homebrew job run steps must not invoke 'gh pr list' (use owner-qualified same-repo pulls REST query)",
        )
        tap_checkouts = [
            s for s in hb_steps
            if str(s.get("uses", "")).startswith("actions/checkout@")
            and isinstance(s.get("with"), dict)
            and s["with"].get("repository") == "sourcemaps/homebrew-tap"
        ]
        d3b_check(
            len(tap_checkouts) == 1,
            f"homebrew job must check out sourcemaps/homebrew-tap via actions/checkout, found {len(tap_checkouts)}",
        )
        for s in hb_steps:
            if "uses" in s:
                d3b_check(
                    str(s["uses"]).startswith("actions/checkout@"),
                    f"homebrew job must not use third-party actions, found {s['uses']!r}",
                )

    # 13. winget-manifests job invariants.
    wg_job = d3b_jobs.get("winget-manifests")
    d3b_check(isinstance(wg_job, dict), "release.yml missing 'winget-manifests' job")
    if isinstance(wg_job, dict):
        wg_needs = set(as_list(wg_job.get("needs")))
        d3b_check(
            {"verify", "github-release"}.issubset(wg_needs),
            f"winget-manifests job needs must contain 'verify' and 'github-release', got {as_list(wg_job.get('needs'))!r}",
        )
        d3b_check(
            "crates-io" not in wg_needs and "homebrew" not in wg_needs,
            f"winget-manifests job must run in parallel with crates-io and homebrew, got needs={as_list(wg_job.get('needs'))!r}",
        )
        d3b_check(
            wg_job.get("permissions") == {"attestations": "read", "contents": "read"},
            f"winget-manifests job permissions must equal {{'attestations': 'read', 'contents': 'read'}}, got {wg_job.get('permissions')!r}",
        )
        wg_timeout = wg_job.get("timeout-minutes")
        d3b_check(
            wg_timeout is not None and str(wg_timeout).isdigit() and int(str(wg_timeout)) > 0,
            f"winget-manifests job must set positive timeout-minutes, got {wg_timeout!r}",
        )
        wg_if = " ".join(str(wg_job.get("if") or "").split())
        expected_wg_if = (
            "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v') && "
            "vars.UPSTROKE_WINGET_PUBLISH == 'true' && !contains(needs.verify.outputs.version, '-')"
        )
        d3b_check(
            wg_if == expected_wg_if,
            f"winget-manifests job 'if' gate must equal {expected_wg_if!r}, got {wg_if!r}",
        )
        d3b_check(
            "environment" not in wg_job,
            f"winget-manifests job must not declare an 'environment' key, got {wg_job.get('environment')!r}",
        )
        wg_all_text = "\n".join(flatten_job_strings(wg_job))
        d3b_check(
            re.search(r"\bsecrets\b", wg_all_text, re.IGNORECASE) is None,
            "winget-manifests job must contain zero 'secrets' references",
        )
        wg_raw_lines = []
        in_wg_raw = False
        for raw_ln in rel_raw_text.splitlines():
            if not in_wg_raw:
                if re.match(r"^  winget-manifests:\s*(?:#.*)?$", raw_ln):
                    in_wg_raw = True
                    wg_raw_lines.append(raw_ln)
                continue
            stripped = raw_ln.lstrip(" ")
            if stripped and not stripped.startswith("#"):
                if len(raw_ln) - len(stripped) <= 2:
                    break
            wg_raw_lines.append(raw_ln)
        wg_raw_text = "\n".join(wg_raw_lines)
        d3b_check(
            bool(wg_raw_lines) and "actions/upload-artifact@" in wg_raw_text,
            "winget-manifests raw YAML block extraction must cover 'actions/upload-artifact@'",
        )
        d3b_check(
            bool(wg_raw_lines) and re.search(r"\bsecrets\b", wg_raw_text, re.IGNORECASE) is None,
            "winget-manifests raw YAML block must contain zero 'secrets' references",
        )
        block_scalar_indent = None
        for wg_ln in wg_raw_lines[1:]:
            stripped = wg_ln.lstrip(" ")
            indent = len(wg_ln) - len(stripped)
            if block_scalar_indent is not None:
                if stripped == "" or indent > block_scalar_indent:
                    continue
                block_scalar_indent = None
            if stripped == "" or stripped.startswith("#"):
                continue
            code_ln = strip_yaml_comment(stripped)
            d3b_check(
                YAML_MERGE_KEY_RE.search(code_ln) is None,
                f"winget-manifests raw YAML block must not use YAML merge keys: {wg_ln!r}",
            )
            d3b_check(
                YAML_ALIAS_RE.search(code_ln) is None,
                f"winget-manifests raw YAML block must not use YAML aliases: {wg_ln!r}",
            )
            kv_candidate = code_ln[2:].lstrip(" ") if code_ln.startswith("- ") else code_ln
            m_kv = KEY_VAL_RE.match(kv_candidate)
            if m_kv and BLOCK_SCALAR_RE.fullmatch((m_kv.group(4) or "").strip()):
                block_scalar_indent = (
                    indent + (len(code_ln) - len(kv_candidate))
                    if code_ln.startswith("- ")
                    else indent
                )
        wg_steps = [s for s in (wg_job.get("steps") or []) if isinstance(s, dict)]
        wg_code_runs = "\n".join(
            ln.split("#", 1)[0]
            for s in wg_steps
            if isinstance(s.get("run"), str)
            for ln in s["run"].splitlines()
        )
        d3b_check(
            "winget-manifests-v" in wg_all_text,
            "winget-manifests job must reference 'winget-manifests-v' artifact name",
        )
        for required_run_tok in (
            "packaging/winget/render-manifests.py",
            "GITHUB_STEP_SUMMARY",
            "winget validate",
            "gh release verify-asset",
            ".github/scripts/validate-release-record.sh",
        ):
            d3b_check(
                required_run_tok in wg_code_runs,
                f"winget-manifests job run steps must reference {required_run_tok!r}",
            )
        d3b_check(
            re.search(r"\bgh release verify\s", wg_code_runs) is not None,
            "winget-manifests job run steps must invoke 'gh release verify'",
        )
        for s in wg_steps:
            if "uses" in s:
                wg_uses = str(s["uses"])
                d3b_check(
                    wg_uses.startswith(("actions/checkout@", "actions/upload-artifact@")),
                    f"winget-manifests job must only use actions/checkout@ or actions/upload-artifact@, found {s['uses']!r}",
                )
        wg_uploads = [
            s for s in wg_steps
            if str(s.get("uses", "")).startswith("actions/upload-artifact@")
        ]
        d3b_check(
            len(wg_uploads) == 1,
            f"winget-manifests job must have exactly 1 actions/upload-artifact step, found {len(wg_uploads)}",
        )
        if len(wg_uploads) == 1:
            wg_up_with = wg_uploads[0].get("with") or {}
            d3b_check(
                str(wg_up_with.get("name", "")).startswith("winget-manifests-v"),
                f"winget-manifests upload-artifact name must start with 'winget-manifests-v', got {wg_up_with.get('name')!r}",
            )
            d3b_check(
                str(wg_up_with.get("if-no-files-found", "")) == "error",
                f"winget-manifests upload-artifact must set if-no-files-found: error, got {wg_up_with.get('if-no-files-found')!r}",
            )

    return d3b_errors


def run_d3b_negative_controls(rel_dict, rel_raw_text):
    """Deterministic in-memory mutation tests for D3b invariants
    (PR619-GATE-REPAIRS-HAVE-NO-NEGATIVE-CONTROL).
    """
    nc_errors = []

    def replace_once(src, old, new, case_name):
        count = src.count(old)
        if count != 1:
            nc_errors.append(
                f"negative control {case_name!r}: expected exactly 1 occurrence of target anchor, found {count}"
            )
            return None
        mutated = src.replace(old, new, 1)
        if mutated == src:
            nc_errors.append(f"negative control {case_name!r}: mutation was a no-op")
            return None
        return mutated

    def assert_d3b_rejects(case_name, mut_raw, *expected_substrings):
        if mut_raw is None:
            return
        if mut_raw == rel_raw_text:
            nc_errors.append(f"negative control {case_name!r}: mutated text equals original")
            return
        try:
            mut_rel, _ = parse_workflow_yaml_text(mut_raw, f"<negative-control:{case_name}>")
        except Exception as exc:
            nc_errors.append(
                f"negative control {case_name!r}: mutated workflow failed to parse: {exc}"
            )
            return
        got_errors = check_d3b_release_invariants(mut_rel, mut_raw)
        if not got_errors:
            nc_errors.append(
                f"negative control {case_name!r}: expected D3b invariant failure, but check passed"
            )
            return
        joined = "\n".join(got_errors)
        for needle in expected_substrings:
            if needle not in joined:
                nc_errors.append(
                    f"negative control {case_name!r}: expected diagnostic containing {needle!r}, got {got_errors!r}"
                )

    wg_render_env_anchor = (
        "      - name: Render winget manifests\n"
        "        shell: bash\n"
        "        env:\n"
        "          RELEASE_VERSION: ${{ needs.verify.outputs.version }}\n"
    )
    wg_summary_step_anchor = (
        "      - name: Write local winget submission instructions\n"
        "        shell: bash\n"
        "        env:\n"
        "          RELEASE_VERSION: ${{ needs.verify.outputs.version }}\n"
    )
    top_env_anchor = (
        "env:\n"
        "  CARGO_TERM_COLOR: always\n"
        "  RUSTFLAGS: -D warnings\n"
    )

    # 1. homebrew missing attestations: read.
    assert_d3b_rejects(
        "homebrew-missing-attestations-read",
        replace_once(
            rel_raw_text,
            (
                "    permissions:\n"
                "      attestations: read\n"
                "      contents: read\n"
                "    environment: homebrew\n"
            ),
            (
                "    permissions:\n"
                "      contents: read\n"
                "    environment: homebrew\n"
            ),
            "homebrew-missing-attestations-read",
        ),
        "homebrew job permissions",
    )

    # 2. winget-manifests missing attestations: read.
    assert_d3b_rejects(
        "winget-missing-attestations-read",
        replace_once(
            rel_raw_text,
            (
                "    permissions:\n"
                "      attestations: read\n"
                "      contents: read\n"
                "    steps:\n"
                "      - name: Checkout sourcemaps/upstroke\n"
            ),
            (
                "    permissions:\n"
                "      contents: read\n"
                "    steps:\n"
                "      - name: Checkout sourcemaps/upstroke\n"
            ),
            "winget-missing-attestations-read",
        ),
        "winget-manifests job permissions",
    )

    # 3. homebrew fork-PR lookup escapes (3 distinct cases).
    assert_d3b_rejects(
        "homebrew-inject-gh-pr-list",
        replace_once(
            rel_raw_text,
            '          existing_pr="$(gh api --paginate --slurp \\\n',
            (
                '          gh pr list --repo sourcemaps/homebrew-tap --head "release/v${RELEASE_VERSION}"\n'
                '          existing_pr="$(gh api --paginate --slurp \\\n'
            ),
            "homebrew-inject-gh-pr-list",
        ),
        "must not invoke 'gh pr list'",
    )
    assert_d3b_rejects(
        "homebrew-drop-owner-qualified-head",
        replace_once(
            rel_raw_text,
            "head=sourcemaps:release/v",
            "head=release/v",
            "homebrew-drop-owner-qualified-head",
        ),
        "head=sourcemaps:release/v",
    )
    assert_d3b_rejects(
        "homebrew-drop-pr-create-base",
        replace_once(
            rel_raw_text,
            (
                '              --repo sourcemaps/homebrew-tap \\\n'
                '              --base "$default_branch" \\\n'
            ),
            '              --repo sourcemaps/homebrew-tap \\\n',
            "homebrew-drop-pr-create-base",
        ),
        '--base "$default_branch"',
    )

    # 4. winget-manifests secret reference escapes (2 distinct cases).
    assert_d3b_rejects(
        "winget-secret-bracket-syntax",
        replace_once(
            rel_raw_text,
            wg_render_env_anchor,
            wg_render_env_anchor + "          WINGET_TOKEN: ${{ secrets['WINGET_TOKEN'] }}\n",
            "winget-secret-bracket-syntax",
        ),
        "secrets",
    )
    assert_d3b_rejects(
        "winget-secret-tojson",
        replace_once(
            rel_raw_text,
            wg_render_env_anchor,
            wg_render_env_anchor + "          DUMP: ${{ toJSON(secrets) }}\n",
            "winget-secret-tojson",
        ),
        "secrets",
    )

    # 5. winget-manifests secret placed after 0-space or 2-space # comment (2 distinct cases).
    assert_d3b_rejects(
        "winget-secret-after-0-space-comment",
        replace_once(
            rel_raw_text,
            wg_summary_step_anchor,
            "# zero-space comment\n"
            + wg_summary_step_anchor
            + "          LEAK: ${{ secrets.WINGET_TOKEN }}\n",
            "winget-secret-after-0-space-comment",
        ),
        "winget-manifests raw YAML block must contain zero 'secrets' references",
    )
    assert_d3b_rejects(
        "winget-secret-after-2-space-comment",
        replace_once(
            rel_raw_text,
            wg_summary_step_anchor,
            "  # two-space comment\n"
            + wg_summary_step_anchor
            + "          LEAK: ${{ secrets.WINGET_TOKEN }}\n",
            "winget-secret-after-2-space-comment",
        ),
        "winget-manifests raw YAML block must contain zero 'secrets' references",
    )

    # 6. winget-manifests adding disallowed uses: actions/setup-python@... step.
    assert_d3b_rejects(
        "winget-disallowed-setup-python",
        replace_once(
            rel_raw_text,
            "      - name: Render winget manifests\n",
            (
                "      - name: Setup Python\n"
                "        uses: actions/setup-python@ece7cb06caefa5fff74198d8649806c4678c61a1\n"
                "        with:\n"
                '          python-version: "3.12"\n'
                "\n"
                "      - name: Render winget manifests\n"
            ),
            "winget-disallowed-setup-python",
        ),
        "must only use actions/checkout@ or actions/upload-artifact@",
    )

    # 7. Top-level workflow env: mutations.
    assert_d3b_rejects(
        "top-level-env-secret-leak",
        replace_once(
            rel_raw_text,
            top_env_anchor,
            top_env_anchor + "  LEAK: ${{ secrets.FOO }}\n",
            "top-level-env-secret-leak",
        ),
        "release.yml workflow-level 'env' must equal",
        "release.yml workflow-level 'env' must contain zero 'secrets' references",
        "release.yml top-level raw 'env' block must contain zero 'secrets' references",
    )
    assert_d3b_rejects(
        "top-level-env-extra-var",
        replace_once(
            rel_raw_text,
            top_env_anchor,
            top_env_anchor + '  EXTRA_VAR: "1"\n',
            "top-level-env-extra-var",
        ),
        "release.yml workflow-level 'env' must equal",
    )
    assert_d3b_rejects(
        "top-level-env-quoted-merge-alias",
        replace_once(
            rel_raw_text,
            top_env_anchor,
            top_env_anchor + '  "<<": *anchor\n',
            "top-level-env-quoted-merge-alias",
        ),
        "release.yml workflow-level 'env' must equal",
        "release.yml top-level raw 'env' block must not use YAML merge keys",
        "release.yml top-level raw 'env' block must not use YAML aliases",
    )

    # 8. winget-manifests YAML merge/alias escapes (3 distinct cases).
    assert_d3b_rejects(
        "winget-yaml-alias-value",
        replace_once(
            rel_raw_text,
            wg_render_env_anchor,
            wg_render_env_anchor + "          ALIAS_VAL: *secret_anchor\n",
            "winget-yaml-alias-value",
        ),
        "winget-manifests raw YAML block must not use YAML aliases",
    )
    assert_d3b_rejects(
        "winget-yaml-quoted-merge-alias",
        replace_once(
            rel_raw_text,
            wg_render_env_anchor,
            wg_render_env_anchor + '          "<<": *anchor\n',
            "winget-yaml-quoted-merge-alias",
        ),
        "winget-manifests raw YAML block must not use YAML merge keys",
        "winget-manifests raw YAML block must not use YAML aliases",
    )
    unquoted_merge_case = "winget-yaml-unquoted-merge-alias"
    mut_unquoted_merge = replace_once(
        rel_raw_text,
        wg_render_env_anchor,
        wg_render_env_anchor + "          <<: *anchor\n",
        unquoted_merge_case,
    )
    if mut_unquoted_merge is not None:
        if mut_unquoted_merge == rel_raw_text:
            nc_errors.append(f"negative control {unquoted_merge_case!r}: mutated text equals original")
        else:
            try:
                parse_workflow_yaml_text(
                    mut_unquoted_merge,
                    f"<negative-control:{unquoted_merge_case}>",
                )
            except ValueError:
                pass
            else:
                nc_errors.append(
                    f"negative control {unquoted_merge_case!r}: expected parse_workflow_yaml_text to raise ValueError on unquoted '<<: *anchor'"
                )
            raw_scan_errors = check_d3b_release_invariants(rel_dict, mut_unquoted_merge)
            joined_raw = "\n".join(raw_scan_errors)
            for needle in (
                "winget-manifests raw YAML block must not use YAML merge keys",
                "winget-manifests raw YAML block must not use YAML aliases",
            ):
                if needle not in joined_raw:
                    nc_errors.append(
                        f"negative control {unquoted_merge_case!r}: raw block scan missing {needle!r}, got {raw_scan_errors!r}"
                    )

    # 9. Mutating && to || in if: expressions (2 distinct cases).
    assert_d3b_rejects(
        "homebrew-if-or-mutation",
        replace_once(
            rel_raw_text,
            "      vars.UPSTROKE_HOMEBREW_PUBLISH == 'true' &&\n",
            "      vars.UPSTROKE_HOMEBREW_PUBLISH == 'true' ||\n",
            "homebrew-if-or-mutation",
        ),
        "homebrew job 'if' gate must equal",
    )
    assert_d3b_rejects(
        "winget-if-or-mutation",
        replace_once(
            rel_raw_text,
            "      vars.UPSTROKE_WINGET_PUBLISH == 'true' &&\n",
            "      vars.UPSTROKE_WINGET_PUBLISH == 'true' ||\n",
            "winget-if-or-mutation",
        ),
        "winget-manifests job 'if' gate must equal",
    )

    # 10. Commenting out verification commands in run: scripts (3 distinct cases).
    hb_verify_anchor = (
        '          gh release verify "$GITHUB_REF_NAME"\n'
        '          release_json="$(gh api -H \'X-GitHub-Api-Version: 2026-03-10\' \\\n'
        '            "repos/$GITHUB_REPOSITORY/releases/tags/$GITHUB_REF_NAME")"\n'
        '          printf \'%s\' "$release_json" | \\\n'
        '            bash .github/scripts/validate-release-record.sh "$GITHUB_REF_NAME"\n'
        '\n'
        '          rm -rf "$RUNNER_TEMP/hb-assets"\n'
    )
    assert_d3b_rejects(
        "homebrew-comment-out-gh-release-verify",
        replace_once(
            rel_raw_text,
            hb_verify_anchor,
            hb_verify_anchor.replace(
                '          gh release verify "$GITHUB_REF_NAME"\n',
                '          # gh release verify "$GITHUB_REF_NAME"\n',
                1,
            ),
            "homebrew-comment-out-gh-release-verify",
        ),
        "homebrew job run steps must invoke 'gh release verify'",
    )
    assert_d3b_rejects(
        "homebrew-comment-out-ruby-c",
        replace_once(
            rel_raw_text,
            '          ruby -c "$RUNNER_TEMP/upstroke.rb"\n',
            '          # ruby -c "$RUNNER_TEMP/upstroke.rb"\n',
            "homebrew-comment-out-ruby-c",
        ),
        "homebrew job run steps must reference 'ruby -c'",
    )
    wg_verify_anchor = (
        '          gh release verify "$GITHUB_REF_NAME"\n'
        '          release_json="$(gh api -H \'X-GitHub-Api-Version: 2026-03-10\' \\\n'
        '            "repos/$GITHUB_REPOSITORY/releases/tags/$GITHUB_REF_NAME")"\n'
        '          printf \'%s\' "$release_json" | \\\n'
        '            bash .github/scripts/validate-release-record.sh "$GITHUB_REF_NAME"\n'
        '\n'
        '          rm -rf "$RUNNER_TEMP/wg-assets"\n'
    )
    assert_d3b_rejects(
        "winget-comment-out-gh-release-verify",
        replace_once(
            rel_raw_text,
            wg_verify_anchor,
            wg_verify_anchor.replace(
                '          gh release verify "$GITHUB_REF_NAME"\n',
                '          # gh release verify "$GITHUB_REF_NAME"\n',
                1,
            ),
            "winget-comment-out-gh-release-verify",
        ),
        "winget-manifests job run steps must invoke 'gh release verify'",
    )

    return nc_errors


def check_d2c_release_invariants(rel_dict, rel_raw_text):
    d2c_errors = []

    def d2c_check(cond, msg):
        if not cond:
            d2c_errors.append(msg)

    # Workflow-level env: zero secrets and zero NPM_TOKEN in both parsed dict
    # and raw top-level env: block.
    d2c_env = rel_dict.get("env") if isinstance(rel_dict, dict) else None
    d2c_env_text = "\n".join(flatten_job_strings(d2c_env))
    d2c_check(
        re.search(r"\bsecrets\b", d2c_env_text, re.IGNORECASE) is None,
        "release.yml workflow-level 'env' must contain zero 'secrets' references",
    )
    d2c_check(
        re.search(r"NPM_TOKEN", d2c_env_text, re.IGNORECASE) is None,
        "release.yml workflow-level 'env' must contain zero 'NPM_TOKEN' references",
    )
    top_env_raw_lines = []
    in_top_env = False
    for raw_ln in rel_raw_text.splitlines():
        if not in_top_env:
            if re.match(r"^env:\s*(?:#.*)?$", raw_ln):
                in_top_env = True
                top_env_raw_lines.append(raw_ln)
            continue
        stripped = raw_ln.lstrip(" ")
        if stripped and not stripped.startswith("#"):
            if len(raw_ln) - len(stripped) == 0:
                break
        top_env_raw_lines.append(raw_ln)
    top_env_raw_text = "\n".join(top_env_raw_lines)
    d2c_check(
        bool(top_env_raw_lines)
        and re.search(r"\bsecrets\b", top_env_raw_text, re.IGNORECASE) is None,
        "release.yml top-level raw 'env' block must contain zero 'secrets' references",
    )
    d2c_check(
        bool(top_env_raw_lines)
        and re.search(r"NPM_TOKEN", top_env_raw_text, re.IGNORECASE) is None,
        "release.yml top-level raw 'env' block must contain zero 'NPM_TOKEN' references",
    )

    d2c_jobs = rel_dict.get("jobs") if isinstance(rel_dict, dict) else {}
    if not isinstance(d2c_jobs, dict):
        d2c_jobs = {}

    # 14. npm OIDC Trusted Publishing job invariants (D2c).
    npm_job = d2c_jobs.get("npm")
    d2c_check(isinstance(npm_job, dict), "release.yml missing 'npm' job")
    if isinstance(npm_job, dict):
        npm_needs = set(as_list(npm_job.get("needs")))
        d2c_check(
            npm_needs == {"verify", "github-release"},
            f"npm job needs must equal {{'verify', 'github-release'}}, got {as_list(npm_job.get('needs'))!r}",
        )
        d2c_check(
            npm_job.get("environment") == "npm",
            f"npm job environment must equal 'npm', got {npm_job.get('environment')!r}",
        )
        d2c_check(
            npm_job.get("runs-on") == "ubuntu-latest",
            f"npm job runs-on must equal 'ubuntu-latest', got {npm_job.get('runs-on')!r}",
        )
        npm_timeout = npm_job.get("timeout-minutes")
        d2c_check(
            npm_timeout is not None
            and not isinstance(npm_timeout, bool)
            and str(npm_timeout).isdigit()
            and int(str(npm_timeout)) > 0,
            f"npm job must set positive integer timeout-minutes, got {npm_timeout!r}",
        )
        expected_npm_perms = {
            "attestations": "read",
            "contents": "read",
            "id-token": "write",
        }
        d2c_check(
            npm_job.get("permissions") == expected_npm_perms,
            f"npm job permissions must equal {expected_npm_perms!r}, got {npm_job.get('permissions')!r}",
        )
        npm_if = " ".join(str(npm_job.get("if") or "").split())
        expected_npm_if = (
            "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v') && "
            "vars.UPSTROKE_NPM_PUBLISH == 'true' && !contains(needs.verify.outputs.version, '-')"
        )
        d2c_check(
            npm_if == expected_npm_if,
            f"npm job 'if' gate must equal {expected_npm_if!r}, got {npm_if!r}",
        )

        # Strict uses: allowlist on npm steps.
        expected_checkout_uses = "actions/checkout@11d5960a326750d5838078e36cf38b85af677262"
        expected_setup_node_uses = "actions/setup-node@249970729cb0ef3589644e2896645e5dc5ba9c38"
        allowed_npm_uses = {expected_checkout_uses, expected_setup_node_uses}
        npm_steps = [s for s in (npm_job.get("steps") or []) if isinstance(s, dict)]
        for s in npm_steps:
            if "uses" in s:
                u = str(s["uses"])
                d2c_check(
                    u in allowed_npm_uses,
                    f"npm job must only use {sorted(allowed_npm_uses)!r}, found {u!r}",
                )

        npm_checkouts = [
            s for s in npm_steps
            if str(s.get("uses", "")) == expected_checkout_uses
        ]
        d2c_check(
            len(npm_checkouts) == 1,
            f"npm job must have exactly 1 pinned actions/checkout step, found {len(npm_checkouts)}",
        )
        if len(npm_checkouts) == 1:
            cw = npm_checkouts[0].get("with") or {}
            d2c_check(
                isinstance(cw, dict) and str(cw.get("persist-credentials", "")).lower() == "false",
                f"npm job actions/checkout must set persist-credentials: false, got {cw!r}",
            )

        npm_setup_nodes = [
            s for s in npm_steps
            if str(s.get("uses", "")) == expected_setup_node_uses
        ]
        d2c_check(
            len(npm_setup_nodes) == 1,
            f"npm job must have exactly 1 pinned actions/setup-node step, found {len(npm_setup_nodes)}",
        )
        if len(npm_setup_nodes) == 1:
            nw = npm_setup_nodes[0].get("with") or {}
            d2c_check(
                isinstance(nw, dict) and str(nw.get("node-version", "")) == "24",
                f"npm job actions/setup-node must set node-version: '24', got {nw!r}",
            )
            d2c_check(
                isinstance(nw, dict) and str(nw.get("package-manager-cache", "")).lower() == "false",
                f"npm job actions/setup-node must set package-manager-cache: false, got {nw!r}",
            )

        # Zero secrets and zero NPM_TOKEN across parsed npm job and raw npm: YAML block.
        npm_all_text = "\n".join(flatten_job_strings(npm_job))
        d2c_check(
            re.search(r"\bsecrets\b", npm_all_text, re.IGNORECASE) is None,
            "npm job must contain zero 'secrets' references",
        )
        d2c_check(
            re.search(r"NPM_TOKEN", npm_all_text, re.IGNORECASE) is None,
            "npm job must contain zero 'NPM_TOKEN' references",
        )

        npm_raw_lines = []
        in_npm_raw = False
        for raw_ln in rel_raw_text.splitlines():
            if not in_npm_raw:
                if re.match(r"^  npm:\s*(?:#.*)?$", raw_ln):
                    in_npm_raw = True
                    npm_raw_lines.append(raw_ln)
                continue
            stripped = raw_ln.lstrip(" ")
            if stripped and not stripped.startswith("#"):
                if len(raw_ln) - len(stripped) <= 2:
                    break
            npm_raw_lines.append(raw_ln)
        npm_raw_text = "\n".join(npm_raw_lines)
        d2c_check(
            bool(npm_raw_lines) and "validate-npm-record.sh" in npm_raw_text,
            "npm raw YAML block extraction must cover 'validate-npm-record.sh'",
        )
        d2c_check(
            bool(npm_raw_lines) and re.search(r"\bsecrets\b", npm_raw_text, re.IGNORECASE) is None,
            "npm raw YAML block must contain zero 'secrets' references",
        )
        d2c_check(
            bool(npm_raw_lines) and re.search(r"NPM_TOKEN", npm_raw_text, re.IGNORECASE) is None,
            "npm raw YAML block must contain zero 'NPM_TOKEN' references",
        )

        # Zero YAML merge keys and zero YAML aliases in npm_raw_lines[1:] outside block scalars.
        block_scalar_indent = None
        for npm_ln in npm_raw_lines[1:]:
            stripped = npm_ln.lstrip(" ")
            indent = len(npm_ln) - len(stripped)
            if block_scalar_indent is not None:
                if stripped == "" or indent > block_scalar_indent:
                    continue
                block_scalar_indent = None
            if stripped == "" or stripped.startswith("#"):
                continue
            code_ln = strip_yaml_comment(stripped)
            d2c_check(
                YAML_MERGE_KEY_RE.search(code_ln) is None,
                f"npm raw YAML block must not use YAML merge keys: {npm_ln!r}",
            )
            d2c_check(
                YAML_ALIAS_RE.search(code_ln) is None,
                f"npm raw YAML block must not use YAML aliases: {npm_ln!r}",
            )
            kv_candidate = code_ln[2:].lstrip(" ") if code_ln.startswith("- ") else code_ln
            m_kv = KEY_VAL_RE.match(kv_candidate)
            if m_kv and BLOCK_SCALAR_RE.fullmatch((m_kv.group(4) or "").strip()):
                block_scalar_indent = (
                    indent + (len(code_ln) - len(kv_candidate))
                    if code_ln.startswith("- ")
                    else indent
                )

        # Comment-stripped run-script pins.
        npm_code_lines = [
            ln.split("#", 1)[0]
            for s in npm_steps
            if isinstance(s.get("run"), str)
            for ln in s["run"].splitlines()
        ]
        npm_code_runs = "\n".join(npm_code_lines)

        d2c_check(
            re.search(r"\bgh release verify\s", npm_code_runs) is not None,
            "npm job run steps must invoke 'gh release verify'",
        )
        d2c_check(
            "gh release verify-asset" in npm_code_runs,
            "npm job run steps must invoke 'gh release verify-asset'",
        )
        d2c_check(
            ".github/scripts/validate-release-record.sh" in npm_code_runs,
            "npm job run steps must invoke '.github/scripts/validate-release-record.sh'",
        )
        d2c_check(
            any(
                ".github/scripts/verify-release-archive.sh" in ln and "--git-head" in ln
                for ln in npm_code_lines
            ),
            "npm job run steps must invoke '.github/scripts/verify-release-archive.sh' with '--git-head'",
        )

        npm_ver_steps = [
            "\n".join(ln.split("#", 1)[0] for ln in s["run"].splitlines())
            for s in npm_steps
            if isinstance(s.get("run"), str)
            and any("npm --version" in ln.split("#", 1)[0] for ln in s["run"].splitlines())
        ]
        d2c_check(
            len(npm_ver_steps) == 1
            and all(
                re.search(r"\bconst\s+minMajor\s*=\s*11\s*;", body)
                and re.search(r"\bconst\s+minMinor\s*=\s*5\s*;", body)
                and re.search(r"\bconst\s+minPatch\s*=\s*1\s*;", body)
                for body in npm_ver_steps
            ),
            "npm job must verify 'npm --version' against SemVer floor 11.5.1 (minMajor=11, minMinor=5, minPatch=1)",
        )

        stage_step_matches = []
        for s in npm_steps:
            if not isinstance(s.get("run"), str):
                continue
            step_code_lines = [ln.split("#", 1)[0] for ln in s["run"].splitlines()]
            for idx, ln in enumerate(step_code_lines):
                if "npm/stage.mjs" in ln:
                    has_rm_rf_before = any("rm -rf" in prev for prev in step_code_lines[:idx])
                    stage_step_matches.append((ln.strip(), has_rm_rf_before))
        d2c_check(
            len(stage_step_matches) == 1,
            f"npm job must invoke 'npm/stage.mjs' exactly once, found {len(stage_step_matches)}",
        )
        for stage_ln, has_rm_rf_before in stage_step_matches:
            for flag in ("--archives", "--out", "--pack"):
                d2c_check(
                    flag in stage_ln,
                    f"npm job 'npm/stage.mjs' invocation missing {flag!r}: {stage_ln!r}",
                )
            d2c_check(
                "--assets" not in stage_ln,
                f"npm job 'npm/stage.mjs' invocation must not use '--assets': {stage_ln!r}",
            )
            d2c_check(
                has_rm_rf_before,
                f"npm job must run 'rm -rf' before invoking 'npm/stage.mjs': {stage_ln!r}",
            )

        npm_publish_lines = [
            ln.strip() for ln in npm_code_lines
            if re.search(r"\bnpm\s+publish\b", ln)
        ]
        d2c_check(
            len(npm_publish_lines) == 1,
            f"npm job must have exactly 1 uncommented 'npm publish' invocation, found {len(npm_publish_lines)}",
        )
        for pub_ln in npm_publish_lines:
            for required_flag in (
                "--provenance",
                "--access public",
                "--ignore-scripts",
                "--tag latest",
                "--userconfig",
            ):
                d2c_check(
                    required_flag in pub_ln,
                    f"npm job 'npm publish' invocation missing {required_flag!r}: {pub_ln!r}",
                )
            d2c_check(
                re.search(
                    r"(?:^|\s)--registry\s+https://registry\.npmjs\.org/(?:\s|$)",
                    pub_ln,
                )
                is not None,
                f"npm job 'npm publish' invocation missing '--registry https://registry.npmjs.org/': {pub_ln!r}",
            )
            d2c_check(
                re.search(r"(?:^|\s)</dev/null(?:\s|$)", pub_ln) is not None,
                f"npm job 'npm publish' invocation missing '</dev/null': {pub_ln!r}",
            )

        npm_view_lines = [
            ln.strip() for ln in npm_code_lines
            if re.match(r"^\s*npm\s+view\b", ln)
        ]
        d2c_check(
            len(npm_view_lines) == 2,
            f"npm job must have exactly 2 uncommented 'npm view' invocations (version idempotency + dist-tags guard), found {len(npm_view_lines)}",
        )
        per_version_view_lines = [
            ln for ln in npm_view_lines
            if "${pkg_name}@${pkg_ver}" in ln and "--json" in ln
        ]
        dist_tags_view_lines = [
            ln for ln in npm_view_lines
            if "dist-tags" in ln and "--json" in ln
        ]
        d2c_check(
            len(per_version_view_lines) == 1,
            f"npm job must have exactly 1 per-version 'npm view' lookup (${{pkg_name}}@${{pkg_ver}} --json), found {len(per_version_view_lines)}",
        )
        d2c_check(
            len(dist_tags_view_lines) == 1,
            f"npm job must have exactly 1 pre-publish 'npm view ... dist-tags --json' guard, found {len(dist_tags_view_lines)}",
        )
        for view_ln in npm_view_lines:
            d2c_check(
                re.search(r"(?:^|\s)--json(?:\s|$)", view_ln) is not None,
                f"npm job 'npm view' invocation missing '--json': {view_ln!r}",
            )
            d2c_check(
                re.search(
                    r"(?:^|\s)--registry\s+https://registry\.npmjs\.org/(?:\s|$)",
                    view_ln,
                )
                is not None,
                f"npm job 'npm view' invocation missing '--registry https://registry.npmjs.org/': {view_ln!r}",
            )
            d2c_check(
                re.search(r"(?:^|\s)--userconfig(?:\s|$)", view_ln) is not None,
                f"npm job 'npm view' invocation missing '--userconfig': {view_ln!r}",
            )
            d2c_check(
                re.search(r"(?:^|\s)</dev/null(?:\s|$)", view_ln) is not None,
                f"npm job 'npm view' invocation missing '</dev/null': {view_ln!r}",
            )

        publish_steps = [
            s for s in npm_steps
            if isinstance(s.get("run"), str)
            and any(re.search(r"\bnpm\s+publish\b", ln.split("#", 1)[0]) for ln in s["run"].splitlines())
        ]
        d2c_check(
            len(publish_steps) == 1,
            f"npm job must have exactly 1 step invoking 'npm publish', found {len(publish_steps)}",
        )
        if len(publish_steps) == 1:
            pub_step_code_lines = [
                ln.split("#", 1)[0] for ln in publish_steps[0]["run"].splitlines()
            ]
            dist_tags_idxs = [
                idx for idx, ln in enumerate(pub_step_code_lines)
                if re.match(r"^\s*npm\s+view\b", ln) and "dist-tags" in ln
            ]
            publish_idxs = [
                idx for idx, ln in enumerate(pub_step_code_lines)
                if re.search(r"\bnpm\s+publish\b", ln)
            ]
            d2c_check(
                len(dist_tags_idxs) == 1 and len(publish_idxs) == 1,
                "npm publish step must contain both the 'npm view ... dist-tags' guard and 'npm publish'",
            )
            if len(dist_tags_idxs) == 1 and len(publish_idxs) == 1:
                dist_tags_idx = dist_tags_idxs[0]
                publish_idx = publish_idxs[0]
                d2c_check(
                    dist_tags_idx < publish_idx,
                    "npm publish step must run 'npm view ... dist-tags' guard strictly BEFORE 'npm publish'",
                )
                if dist_tags_idx < publish_idx:
                    guard_block = "\n".join(pub_step_code_lines[dist_tags_idx + 1 : publish_idx])
                    for guard_tok in ("dist-tags", "latest", "parseStrictCoreSemver", "process.exit(1)"):
                        d2c_check(
                            guard_tok in guard_block,
                            f"npm pre-publish dist-tags guard between 'npm view dist-tags' and 'npm publish' missing {guard_tok!r}",
                        )

        validate_npm_lines = [
            ln.strip() for ln in npm_code_lines
            if ".github/scripts/validate-npm-record.sh" in ln
        ]
        d2c_check(
            len(validate_npm_lines) == 1,
            f"npm job must invoke '.github/scripts/validate-npm-record.sh' exactly once, found {len(validate_npm_lines)}",
        )
        for val_ln in validate_npm_lines:
            for required_flag in ("--version", "--manifest", "--retries"):
                d2c_check(
                    required_flag in val_ln,
                    f"npm job 'validate-npm-record.sh' invocation missing {required_flag!r}: {val_ln!r}",
                )

    return d2c_errors


def run_d2c_negative_controls(rel_dict, rel_raw_text):
    """Deterministic in-memory mutation tests for D2c npm OIDC invariants."""
    nc_errors = []

    def replace_once(src, old, new, case_name):
        count = src.count(old)
        if count != 1:
            nc_errors.append(
                f"D2c negative control {case_name!r}: expected exactly 1 occurrence of target anchor, found {count}"
            )
            return None
        mutated = src.replace(old, new, 1)
        if mutated == src:
            nc_errors.append(f"D2c negative control {case_name!r}: mutation was a no-op")
            return None
        return mutated

    def assert_d2c_rejects(case_name, mut_raw, *expected_substrings):
        if mut_raw is None:
            return
        if mut_raw == rel_raw_text:
            nc_errors.append(f"D2c negative control {case_name!r}: mutated text equals original")
            return
        try:
            mut_rel, _ = parse_workflow_yaml_text(mut_raw, f"<d2c-negative-control:{case_name}>")
        except Exception as exc:
            nc_errors.append(
                f"D2c negative control {case_name!r}: mutated workflow failed to parse: {exc}"
            )
            return
        got_errors = check_d2c_release_invariants(mut_rel, mut_raw)
        if not got_errors:
            nc_errors.append(
                f"D2c negative control {case_name!r}: expected D2c invariant failure, but check passed"
            )
            return
        joined = "\n".join(got_errors)
        for needle in expected_substrings:
            if needle not in joined:
                nc_errors.append(
                    f"D2c negative control {case_name!r}: expected diagnostic containing {needle!r}, got {got_errors!r}"
                )

    npm_perms_env_anchor = (
        "    permissions:\n"
        "      attestations: read\n"
        "      contents: read\n"
        "      id-token: write\n"
        "    environment: npm\n"
    )
    npm_stage_env_anchor = (
        "      - name: Stage and pack npm packages\n"
        "        shell: bash\n"
        "        env:\n"
        "          RELEASE_VERSION: ${{ needs.verify.outputs.version }}\n"
    )
    npm_summary_step_anchor = (
        "      - name: Write npm publication summary\n"
        "        shell: bash\n"
        "        env:\n"
        "          RELEASE_VERSION: ${{ needs.verify.outputs.version }}\n"
    )
    top_env_anchor = (
        "env:\n"
        "  CARGO_TERM_COLOR: always\n"
        "  RUSTFLAGS: -D warnings\n"
    )
    npm_publish_line_anchor = (
        '              npm publish "$tgz" --provenance --access public --ignore-scripts '
        '--tag latest --registry https://registry.npmjs.org/ --userconfig "$empty_npmrc" </dev/null\n'
    )
    npm_view_line_anchor = (
        '            npm view "${pkg_name}@${pkg_ver}" --json '
        '--registry https://registry.npmjs.org/ --userconfig "$empty_npmrc" '
        '</dev/null >"$view_out_file" 2>"$view_err_file" || view_rc=$?\n'
    )
    npm_dist_tags_line_anchor = (
        '              npm view "${pkg_name}" dist-tags --json '
        '--registry https://registry.npmjs.org/ --userconfig "$empty_npmrc" '
        '</dev/null >"$dist_tags_out_file" 2>"$dist_tags_err_file" || dist_tags_rc=$?\n'
    )
    npm_validate_line_anchor = (
        '          bash .github/scripts/validate-npm-record.sh --version "$RELEASE_VERSION" '
        '--manifest "$RUNNER_TEMP/npm-staged/manifest.json" --retries 6 --retry-delay 10\n'
    )
    npm_setup_node_anchor = (
        "      - name: Setup Node.js\n"
        "        uses: actions/setup-node@249970729cb0ef3589644e2896645e5dc5ba9c38 # v6.5.0\n"
        "        with:\n"
        "          node-version: '24'\n"
        "          package-manager-cache: false\n"
    )
    npm_stage_cmd_anchor = (
        '          node npm/stage.mjs --version "$RELEASE_VERSION" --archives "$assets_dir" --out "$staged_dir" --pack\n'
    )

    # 1. npm-missing-id-token-write
    assert_d2c_rejects(
        "npm-missing-id-token-write",
        replace_once(
            rel_raw_text,
            npm_perms_env_anchor,
            npm_perms_env_anchor.replace("      id-token: write\n", "", 1),
            "npm-missing-id-token-write",
        ),
        "npm job permissions",
    )

    # 2. npm-missing-attestations-read
    assert_d2c_rejects(
        "npm-missing-attestations-read",
        replace_once(
            rel_raw_text,
            npm_perms_env_anchor,
            npm_perms_env_anchor.replace("      attestations: read\n", "", 1),
            "npm-missing-attestations-read",
        ),
        "npm job permissions",
    )

    # 3. npm-missing-environment
    assert_d2c_rejects(
        "npm-missing-environment",
        replace_once(
            rel_raw_text,
            npm_perms_env_anchor,
            npm_perms_env_anchor.replace("    environment: npm\n", "", 1),
            "npm-missing-environment",
        ),
        "npm job environment",
    )

    # 4. npm-secrets-reference (both secrets.NPM_AUTH and toJSON(secrets))
    assert_d2c_rejects(
        "npm-secrets-reference-dot",
        replace_once(
            rel_raw_text,
            npm_stage_env_anchor,
            npm_stage_env_anchor + "          NPM_AUTH: ${{ secrets.NPM_AUTH }}\n",
            "npm-secrets-reference-dot",
        ),
        "npm job must contain zero 'secrets' references",
        "npm raw YAML block must contain zero 'secrets' references",
    )
    assert_d2c_rejects(
        "npm-secrets-reference-tojson",
        replace_once(
            rel_raw_text,
            npm_stage_env_anchor,
            npm_stage_env_anchor + "          DUMP: ${{ toJSON(secrets) }}\n",
            "npm-secrets-reference-tojson",
        ),
        "npm job must contain zero 'secrets' references",
        "npm raw YAML block must contain zero 'secrets' references",
    )

    # 5. npm-token-reference (job-level and workflow-level env:)
    assert_d2c_rejects(
        "npm-token-reference",
        replace_once(
            rel_raw_text,
            npm_stage_env_anchor,
            npm_stage_env_anchor + "          NPM_TOKEN: dummy-token\n",
            "npm-token-reference",
        ),
        "npm job must contain zero 'NPM_TOKEN' references",
        "npm raw YAML block must contain zero 'NPM_TOKEN' references",
    )
    assert_d2c_rejects(
        "top-level-env-npm-token",
        replace_once(
            rel_raw_text,
            top_env_anchor,
            top_env_anchor + "  NPM_TOKEN: dummy-token\n",
            "top-level-env-npm-token",
        ),
        "workflow-level 'env' must contain zero 'NPM_TOKEN' references",
        "top-level raw 'env' block must contain zero 'NPM_TOKEN' references",
    )

    # 6. npm-secrets-after-0-space-and-2-space-comment
    assert_d2c_rejects(
        "npm-secrets-after-0-space-comment",
        replace_once(
            rel_raw_text,
            npm_summary_step_anchor,
            "# zero-space comment\n"
            + npm_summary_step_anchor
            + "          LEAK: ${{ secrets.NPM_AUTH }}\n",
            "npm-secrets-after-0-space-comment",
        ),
        "npm raw YAML block must contain zero 'secrets' references",
    )
    assert_d2c_rejects(
        "npm-secrets-after-2-space-comment",
        replace_once(
            rel_raw_text,
            npm_summary_step_anchor,
            "  # two-space comment\n"
            + npm_summary_step_anchor
            + "          LEAK: ${{ secrets.NPM_AUTH }}\n",
            "npm-secrets-after-2-space-comment",
        ),
        "npm raw YAML block must contain zero 'secrets' references",
    )

    # 7. npm YAML alias/merge escapes (3 distinct cases)
    assert_d2c_rejects(
        "npm-yaml-alias-value",
        replace_once(
            rel_raw_text,
            npm_stage_env_anchor,
            npm_stage_env_anchor + "          ALIAS_VAL: *secret_anchor\n",
            "npm-yaml-alias-value",
        ),
        "npm raw YAML block must not use YAML aliases",
    )
    assert_d2c_rejects(
        "npm-yaml-quoted-merge-alias",
        replace_once(
            rel_raw_text,
            npm_stage_env_anchor,
            npm_stage_env_anchor + '          "<<": *anchor\n',
            "npm-yaml-quoted-merge-alias",
        ),
        "npm raw YAML block must not use YAML merge keys",
        "npm raw YAML block must not use YAML aliases",
    )
    unquoted_merge_case = "npm-yaml-unquoted-merge-alias"
    mut_unquoted_merge = replace_once(
        rel_raw_text,
        npm_stage_env_anchor,
        npm_stage_env_anchor + "          <<: *anchor\n",
        unquoted_merge_case,
    )
    if mut_unquoted_merge is not None:
        if mut_unquoted_merge == rel_raw_text:
            nc_errors.append(f"D2c negative control {unquoted_merge_case!r}: mutated text equals original")
        else:
            try:
                parse_workflow_yaml_text(
                    mut_unquoted_merge,
                    f"<d2c-negative-control:{unquoted_merge_case}>",
                )
            except ValueError:
                pass
            else:
                nc_errors.append(
                    f"D2c negative control {unquoted_merge_case!r}: expected parse_workflow_yaml_text to raise ValueError on unquoted '<<: *anchor'"
                )
            raw_scan_errors = check_d2c_release_invariants(rel_dict, mut_unquoted_merge)
            joined_raw = "\n".join(raw_scan_errors)
            for needle in (
                "npm raw YAML block must not use YAML merge keys",
                "npm raw YAML block must not use YAML aliases",
            ):
                if needle not in joined_raw:
                    nc_errors.append(
                        f"D2c negative control {unquoted_merge_case!r}: raw block scan missing {needle!r}, got {raw_scan_errors!r}"
                    )

    # 8. npm-if-or-mutation
    assert_d2c_rejects(
        "npm-if-or-mutation",
        replace_once(
            rel_raw_text,
            "      vars.UPSTROKE_NPM_PUBLISH == 'true' &&\n",
            "      vars.UPSTROKE_NPM_PUBLISH == 'true' ||\n",
            "npm-if-or-mutation",
        ),
        "npm job 'if' gate must equal",
    )

    # 9. npm-comment-out-npm-publish-provenance
    assert_d2c_rejects(
        "npm-comment-out-npm-publish-provenance",
        replace_once(
            rel_raw_text,
            npm_publish_line_anchor,
            "              # " + npm_publish_line_anchor.lstrip(" "),
            "npm-comment-out-npm-publish-provenance",
        ),
        "npm publish",
    )

    # 10. npm-disallowed-uses-action
    assert_d2c_rejects(
        "npm-disallowed-uses-action",
        replace_once(
            rel_raw_text,
            "      - name: Stage and pack npm packages\n",
            (
                "      - name: Setup Python\n"
                "        uses: actions/setup-python@ece7cb06caefa5fff74198d8649806c4678c61a1\n"
                "        with:\n"
                '          python-version: "3.12"\n'
                "\n"
                "      - name: Stage and pack npm packages\n"
            ),
            "npm-disallowed-uses-action",
        ),
        "npm job must only use",
    )

    # 11. npm-missing-ignore-scripts
    assert_d2c_rejects(
        "npm-missing-ignore-scripts",
        replace_once(
            rel_raw_text,
            npm_publish_line_anchor,
            npm_publish_line_anchor.replace(" --ignore-scripts", "", 1),
            "npm-missing-ignore-scripts",
        ),
        "--ignore-scripts",
    )

    # 12. npm-missing-validate-npm-record
    assert_d2c_rejects(
        "npm-missing-validate-npm-record",
        replace_once(
            rel_raw_text,
            npm_validate_line_anchor,
            "          # " + npm_validate_line_anchor.lstrip(" "),
            "npm-missing-validate-npm-record",
        ),
        "validate-npm-record.sh",
    )

    # 13. npm-setup-node-missing-cache-false
    assert_d2c_rejects(
        "npm-setup-node-missing-cache-false",
        replace_once(
            rel_raw_text,
            npm_setup_node_anchor,
            npm_setup_node_anchor.replace("          package-manager-cache: false\n", "", 1),
            "npm-setup-node-missing-cache-false",
        ),
        "package-manager-cache",
    )

    # 14. npm-stage-wrong-assets-flag
    assert_d2c_rejects(
        "npm-stage-wrong-assets-flag",
        replace_once(
            rel_raw_text,
            npm_stage_cmd_anchor,
            npm_stage_cmd_anchor.replace("--archives", "--assets", 1),
            "npm-stage-wrong-assets-flag",
        ),
        "--archives",
        "--assets",
    )

    # 15a. npm-missing-registry
    assert_d2c_rejects(
        "npm-missing-registry",
        replace_once(
            rel_raw_text,
            npm_publish_line_anchor,
            npm_publish_line_anchor.replace(" --registry https://registry.npmjs.org/", "", 1),
            "npm-missing-registry",
        ),
        "--registry https://registry.npmjs.org/",
    )

    # 15b. npm-wrong-registry
    assert_d2c_rejects(
        "npm-wrong-registry",
        replace_once(
            rel_raw_text,
            npm_publish_line_anchor,
            npm_publish_line_anchor.replace(
                "https://registry.npmjs.org/",
                "https://registry.npmjs.org/evil",
                1,
            ),
            "npm-wrong-registry",
        ),
        "--registry https://registry.npmjs.org/",
    )

    # 15c. npm-publish-missing-devnull
    assert_d2c_rejects(
        "npm-publish-missing-devnull",
        replace_once(
            rel_raw_text,
            npm_publish_line_anchor,
            npm_publish_line_anchor.replace(" </dev/null", "", 1),
            "npm-publish-missing-devnull",
        ),
        "</dev/null",
    )

    # 15d. npm-view-missing-devnull
    assert_d2c_rejects(
        "npm-view-missing-devnull",
        replace_once(
            rel_raw_text,
            npm_view_line_anchor,
            npm_view_line_anchor.replace(" </dev/null", "", 1),
            "npm-view-missing-devnull",
        ),
        "</dev/null",
    )

    # 15e. npm-view-missing-registry
    assert_d2c_rejects(
        "npm-view-missing-registry",
        replace_once(
            rel_raw_text,
            npm_view_line_anchor,
            npm_view_line_anchor.replace(" --registry https://registry.npmjs.org/", "", 1),
            "npm-view-missing-registry",
        ),
        "--registry https://registry.npmjs.org/",
    )

    # 15f. npm-dist-tags-guard-commented-out
    assert_d2c_rejects(
        "npm-dist-tags-guard-commented-out",
        replace_once(
            rel_raw_text,
            npm_dist_tags_line_anchor,
            "              # " + npm_dist_tags_line_anchor.lstrip(" "),
            "npm-dist-tags-guard-commented-out",
        ),
        "dist-tags",
        "npm view",
    )

    # 15g. npm-dist-tags-missing-devnull
    assert_d2c_rejects(
        "npm-dist-tags-missing-devnull",
        replace_once(
            rel_raw_text,
            npm_dist_tags_line_anchor,
            npm_dist_tags_line_anchor.replace(" </dev/null", "", 1),
            "npm-dist-tags-missing-devnull",
        ),
        "</dev/null",
    )

    # 15h. npm-dist-tags-missing-registry
    assert_d2c_rejects(
        "npm-dist-tags-missing-registry",
        replace_once(
            rel_raw_text,
            npm_dist_tags_line_anchor,
            npm_dist_tags_line_anchor.replace(" --registry https://registry.npmjs.org/", "", 1),
            "npm-dist-tags-missing-registry",
        ),
        "--registry https://registry.npmjs.org/",
    )

    # 15i. npm-dist-tags-after-publish
    mut_dist_tags_after_pub = replace_once(
        rel_raw_text,
        npm_dist_tags_line_anchor,
        "",
        "npm-dist-tags-after-publish-remove",
    )
    if mut_dist_tags_after_pub is not None:
        mut_dist_tags_after_pub = replace_once(
            mut_dist_tags_after_pub,
            npm_publish_line_anchor,
            npm_publish_line_anchor + npm_dist_tags_line_anchor,
            "npm-dist-tags-after-publish-insert",
        )
    assert_d2c_rejects(
        "npm-dist-tags-after-publish",
        mut_dist_tags_after_pub,
        "strictly BEFORE 'npm publish'",
    )

    # 15j. npm-version-floor-lowered
    assert_d2c_rejects(
        "npm-version-floor-lowered",
        replace_once(
            rel_raw_text,
            "          const minPatch = 1;\n",
            "          const minPatch = 0;\n",
            "npm-version-floor-lowered",
        ),
        "11.5.1",
    )

    return nc_errors


def _parse_npm_bootstrap_steps(maint_text):
    start_marker = "Do not assume the `npm` environment is already protected:"
    end_marker = "The `homebrew` job"
    start_idx = maint_text.find(start_marker)
    if start_idx == -1:
        return None, f"MAINTAINING.md missing npm bootstrap start marker {start_marker!r}"
    end_idx = maint_text.find(end_marker, start_idx + len(start_marker))
    if end_idx == -1:
        return None, f"MAINTAINING.md missing npm bootstrap end marker {end_marker!r}"
    section = maint_text[start_idx:end_idx]

    steps = []
    current_num = None
    current_lines = []
    in_fence = False
    for raw_ln in section.splitlines():
        if re.match(r"^\s*```", raw_ln):
            in_fence = not in_fence
            if current_num is not None:
                current_lines.append(raw_ln)
            continue
        if not in_fence:
            m_step = re.match(r"^(\d+)\.\s+(.*)$", raw_ln)
            if m_step:
                if current_num is not None:
                    steps.append((current_num, "\n".join(current_lines)))
                current_num = int(m_step.group(1))
                current_lines = [m_step.group(2)]
                continue
        if current_num is not None:
            current_lines.append(raw_ln)
    if current_num is not None:
        steps.append((current_num, "\n".join(current_lines)))
    return steps, None


def check_d2c_maintaining_bootstrap_order(maint_text):
    m_errors = []

    def m_check(cond, msg):
        if not cond:
            m_errors.append(msg)

    steps, parse_err = _parse_npm_bootstrap_steps(maint_text)
    if parse_err is not None:
        return [parse_err]

    nums = [num for num, _body in steps]
    m_check(
        len(steps) >= 4 and nums == list(range(1, len(steps) + 1)),
        f"MAINTAINING.md npm bootstrap must have contiguous numbered steps starting at 1, got {nums!r}",
    )

    env_create_steps = []
    env_readback_steps = []
    affirmative_trust_steps = []
    enable_steps = []
    bodies_by_num = {}

    for step_num, body in steps:
        bodies_by_num[step_num] = body
        has_put_env = (
            "--method PUT" in body
            and "repos/sourcemaps/upstroke/environments/npm" in body
        )
        has_post_policy = (
            "--method POST" in body
            and "repos/sourcemaps/upstroke/environments/npm/deployment-branch-policies" in body
        )
        if has_put_env and has_post_policy:
            env_create_steps.append(step_num)

        has_readback_env = (
            "gh api repos/sourcemaps/upstroke/environments/npm" in body
            and "gh api repos/sourcemaps/upstroke/environments/npm/deployment-branch-policies" in body
            and "--method PUT" not in body
            and "--method POST" not in body
        )
        if has_readback_env:
            env_readback_steps.append(step_num)

        plain_body = re.sub(r"[*_`]", "", re.sub(r"\s+", " ", body))
        has_affirmative_trust = False
        for clause in re.split(r"(?:\.(?=\s|$)|[!?;—–])", plain_body):
            if not re.search(r"\bTrusted\s+Publishers\b", clause, re.IGNORECASE):
                continue
            for m in re.finditer(r"\bconfigure\b", clause, re.IGNORECASE):
                tail = clause[m.end() :]
                if not re.search(r"\bTrusted\s+Publishers\b", tail, re.IGNORECASE):
                    continue
                prefix = clause[: m.start()]
                if not re.search(r"\b(?:do\s+not|don't|never)\b", prefix, re.IGNORECASE):
                    has_affirmative_trust = True
                    break
            if has_affirmative_trust:
                break
        if has_affirmative_trust:
            affirmative_trust_steps.append(step_num)

        if "gh variable set UPSTROKE_NPM_PUBLISH" in body:
            enable_steps.append(step_num)

    m_check(
        len(env_create_steps) == 1,
        f"MAINTAINING.md npm bootstrap must have exactly 1 environment creation/protection step, found {env_create_steps!r}",
    )
    m_check(
        len(env_readback_steps) == 1,
        f"MAINTAINING.md npm bootstrap must have exactly 1 environment readback step, found {env_readback_steps!r}",
    )
    m_check(
        len(affirmative_trust_steps) == 1,
        f"MAINTAINING.md npm bootstrap must have exactly 1 affirmative Trusted Publishers configuration step, found {affirmative_trust_steps!r}",
    )
    m_check(
        len(enable_steps) == 1,
        f"MAINTAINING.md npm bootstrap must have exactly 1 UPSTROKE_NPM_PUBLISH enable step, found {enable_steps!r}",
    )

    if len(env_create_steps) == 1 and len(env_readback_steps) == 1:
        env_create_step = env_create_steps[0]
        env_readback_step = env_readback_steps[0]
        m_check(
            env_readback_step > env_create_step,
            f"MAINTAINING.md npm bootstrap: environment readback (step {env_readback_step}) must come strictly AFTER environment creation/protection (step {env_create_step})",
        )
        if affirmative_trust_steps:
            for trust_step in affirmative_trust_steps:
                m_check(
                    trust_step > env_readback_step,
                    f"MAINTAINING.md npm bootstrap: configuring Trusted Publishers (step {trust_step}) must come strictly AFTER npm environment protection and readback (step {env_readback_step})",
                )

    if len(affirmative_trust_steps) == 1:
        trusted_pub_step = affirmative_trust_steps[0]
        trust_body = bodies_by_num[trusted_pub_step]
        for req_tok in ("sourcemaps/upstroke", "release.yml", "npm"):
            m_check(
                req_tok in trust_body,
                f"MAINTAINING.md npm bootstrap: Trusted Publishers step {trusted_pub_step} missing required token {req_tok!r}",
            )
        if len(enable_steps) == 1:
            enable_step = enable_steps[0]
            m_check(
                enable_step > trusted_pub_step,
                f"MAINTAINING.md npm bootstrap: enabling UPSTROKE_NPM_PUBLISH (step {enable_step}) must come strictly AFTER configuring Trusted Publishers (step {trusted_pub_step})",
            )

    return m_errors


def run_d2c_maintaining_negative_controls(maint_text):
    """Deterministic in-memory mutation tests for MAINTAINING.md npm bootstrap order."""
    nc_errors = []

    def assert_maint_rejects(case_name, mut_text, *expected_substrings):
        if mut_text is None:
            return
        if mut_text == maint_text:
            nc_errors.append(f"MAINTAINING negative control {case_name!r}: mutation was a no-op")
            return
        got_errors = check_d2c_maintaining_bootstrap_order(mut_text)
        if not got_errors:
            nc_errors.append(
                f"MAINTAINING negative control {case_name!r}: expected bootstrap-order failure, but check passed"
            )
            return
        joined = "\n".join(got_errors)
        for needle in expected_substrings:
            if needle not in joined:
                nc_errors.append(
                    f"MAINTAINING negative control {case_name!r}: expected diagnostic containing {needle!r}, got {got_errors!r}"
                )

    def swap_bootstrap_steps(text, step_a, step_b, case_name):
        start_marker = "Do not assume the `npm` environment is already protected:"
        end_marker = "The `homebrew` job"
        s_idx = text.find(start_marker)
        e_idx = text.find(end_marker, s_idx + len(start_marker)) if s_idx != -1 else -1
        if s_idx == -1 or e_idx == -1:
            nc_errors.append(f"MAINTAINING negative control {case_name!r}: bootstrap section markers missing")
            return None
        section = text[s_idx:e_idx]
        m_a = re.search(rf"(?m)^{step_a}\. ", section)
        m_b = re.search(rf"(?m)^{step_b}\. ", section)
        if not m_a or not m_b or m_a.start() >= m_b.start():
            nc_errors.append(
                f"MAINTAINING negative control {case_name!r}: failed to locate steps {step_a} and {step_b}"
            )
            return None
        m_next = re.search(rf"(?m)^{step_b + 1}\. ", section[m_b.end():])
        b_end = m_b.end() + m_next.start() if m_next else len(section)
        body_a = section[m_a.end():m_b.start()]
        body_b = section[m_b.end():b_end]
        mut_section = (
            section[:m_a.start()]
            + f"{step_a}. "
            + body_b
            + f"{step_b}. "
            + body_a
            + section[b_end:]
        )
        return text[:s_idx] + mut_section + text[e_idx:]

    # 1. maintaining-npm-trust-before-env-protection
    step1_anchor = "under the 2FA-protected `upstroke` npm org (with tokens disallowed on each package)."
    if maint_text.count(step1_anchor) != 1:
        nc_errors.append(
            f"MAINTAINING negative control 'maintaining-npm-trust-before-env-protection': expected 1 occurrence of step1_anchor, found {maint_text.count(step1_anchor)}"
        )
    else:
        mut_early_trust = maint_text.replace(
            step1_anchor,
            "under the 2FA-protected `upstroke` npm org (with tokens disallowed on each package) "
            "and configure npmjs.org Trusted Publishers on all six packages.",
            1,
        )
        assert_maint_rejects(
            "maintaining-npm-trust-before-env-protection",
            mut_early_trust,
            "Trusted Publishers",
            "strictly AFTER",
        )

    # 2. maintaining-npm-trust-before-env-readback
    assert_maint_rejects(
        "maintaining-npm-trust-before-env-readback",
        swap_bootstrap_steps(maint_text, 3, 4, "maintaining-npm-trust-before-env-readback"),
        "Trusted Publishers",
        "strictly AFTER",
    )

    # 3. maintaining-npm-enable-before-trust
    assert_maint_rejects(
        "maintaining-npm-enable-before-trust",
        swap_bootstrap_steps(maint_text, 4, 5, "maintaining-npm-enable-before-trust"),
        "UPSTROKE_NPM_PUBLISH",
        "strictly AFTER",
    )

    return nc_errors


# The actions the release workflow may use. Whoever adds one first reads whether it restores a cache.
RELEASE_ACTIONS = {
    "actions/checkout",
    "actions/download-artifact",
    "actions/setup-node",
    "actions/setup-python",
    "actions/upload-artifact",
    "dtolnay/rust-toolchain",
    "rust-lang/crates-io-auth-action",
    "softprops/action-gh-release",
}


def check_release_restores_no_cache(rel_raw_text):
    """No job of the release workflow may restore a cache. A tag's run can read one that a run on `master` saved, and nothing
    verifies it. That includes the test jobs, whose code runs in the same workflow run as the jobs that publish.

    This reads the file's text, so the YAML form doesn't matter. setup-node can cache by default, so it may stand only once: in the
    npm job, where check_d2c_release_invariants reads its input.

    This check and check_release_downloads_own_files look for caches and other runs' files in the steps with `uses` and their inputs.
    They are aimed at mistakes made in good faith. They don't see what a `run` script fetches, for example with `gh run download` or
    `curl`, what `actions/checkout` brings with `ref` or `repository`, what a container image holds, what a listed action does by
    itself, or a word hidden on purpose, for example by a YAML escape. Whoever reads a change of this workflow looks for those.
    """
    uses_key_re = re.compile(r"""(?<![\w-])uses["']?\s*:""", re.IGNORECASE)
    uses_line_re = re.compile(r"(?:- )?uses: ([^\s@]+)@[0-9a-f]{40}(?: +#.*)?")
    cache_off_line = "package-manager-cache: false"

    cache_errors = []
    setup_node_count = 0
    for raw_ln in rel_raw_text.splitlines():
        ln = raw_ln.strip()
        if ln.startswith("#"):
            continue
        if uses_key_re.search(ln):
            m = uses_line_re.fullmatch(ln)
            if m is None or m.group(1) not in RELEASE_ACTIONS:
                cache_errors.append(
                    f"release.yml may only use a listed action, as `uses: NAME@<40 hex>`, found {ln!r}"
                )
            elif m.group(1) == "actions/setup-node":
                setup_node_count += 1
        if ln != cache_off_line and "cache" in ln.lower():
            cache_errors.append(f"release.yml must not restore a cache, found {ln!r}")
    if setup_node_count != 1:
        cache_errors.append(
            "release.yml must use actions/setup-node exactly once, in the npm job, because it can cache by default, "
            f"found {setup_node_count}"
        )
    return cache_errors


# The inputs that each job of the release workflow gives actions/download-artifact. A job that isn't listed doesn't use it.
RELEASE_DOWNLOAD_INPUTS = {
    "github-release": {"path", "merge-multiple", "pattern"},
    "test-linux-musl-arm64": {"name", "path"},
    "test-linux-musl-x64": {"name", "path"},
    "test-macos": {"name", "path"},
    "test-windows": {"name", "path"},
}


def check_release_downloads_own_files(rel_dict, rel_raw_text):
    """A job of the release workflow may download only what a job of the same run uploaded. Inputs such as `run-id` with
    `github-token` make actions/download-artifact take files of another run, and `name` goes before `pattern`. So each of its steps
    has exactly the inputs that RELEASE_DOWNLOAD_INPUTS lists for its job.

    It reads the parsed file, so it also counts the action's lines in the text: a line that is no step it has read is an error.

    The docstring of check_release_restores_no_cache says what these checks don't see.
    """
    download_errors = []
    steps_read = 0
    for job_id, job in rel_dict.get("jobs", {}).items():
        if not isinstance(job, dict):
            continue
        for step in job.get("steps") or []:
            if not isinstance(step, dict) or not str(step.get("uses", "")).startswith("actions/download-artifact@"):
                continue
            steps_read += 1
            wanted = RELEASE_DOWNLOAD_INPUTS.get(job_id)
            found = step.get("with")
            if wanted is None:
                download_errors.append(f"release.yml job {job_id!r} must not use actions/download-artifact")
            elif not isinstance(found, dict) or set(found) != wanted:
                download_errors.append(
                    f"release.yml job {job_id!r} must give actions/download-artifact exactly the inputs "
                    f"{sorted(wanted)}, found {found!r}"
                )
    lines_in_text = sum(
        bool(re.match(r"(?:- )?uses: actions/download-artifact@", ln.strip())) for ln in rel_raw_text.splitlines()
    )
    if steps_read != lines_in_text:
        download_errors.append(
            f"release.yml has {lines_in_text} actions/download-artifact lines, but this check reads {steps_read} such steps"
        )
    return download_errors


def run_release_cache_negative_controls(rel_raw_text):
    """Deterministic in-memory mutation tests for check_release_restores_no_cache and check_release_downloads_own_files."""

    def run_both_checks(raw_text):
        parsed, _ = parse_workflow_yaml_text(raw_text)
        return check_release_restores_no_cache(raw_text) + check_release_downloads_own_files(parsed, raw_text)

    # The controls need a clean workflow to add to.
    if run_both_checks(rel_raw_text):
        return []
    nc_errors = []

    verify_step = "      - run: cargo fmt --check\n"
    binaries_step = "      - name: Record toolchain version\n"
    new_job = "  verify:\n"
    release_download_input = "          merge-multiple: true\n"
    # The upload has the same `name`, so only both lines together stand once.
    macos_download_inputs = "          name: upstroke-tests-macos\n          path: ${{ runner.temp }}\n"
    actions_rule = "may only use a listed action"
    word_rule = "must not restore a cache"
    setup_node_rule = "must use actions/setup-node exactly once"
    no_download_rule = "must not use actions/download-artifact"
    inputs_rule = "must give actions/download-artifact exactly the inputs"
    count_rule = "actions/download-artifact lines, but this check reads"

    # (case, whole lines in front of which the text is added, added text, rules that must speak)
    cases = [
        (
            "verify-rust-cache",
            verify_step,
            "      - uses: Swatinem/rust-cache@0000000000000000000000000000000000000000\n",
            (actions_rule, word_rule),
        ),
        (
            "binaries-rust-cache",
            binaries_step,
            "      - uses: Swatinem/rust-cache@0000000000000000000000000000000000000000\n",
            (actions_rule, word_rule),
        ),
        (
            "step-in-braces",
            binaries_step,
            "      - { uses: actions/checkout@0000000000000000000000000000000000000000 }\n",
            (actions_rule,),
        ),
        (
            "reusable-workflow",
            new_job,
            (
                "  another-archive:\n"
                "    uses: ./.github/workflows/another-archive.yml\n"
            ),
            (actions_rule,),
        ),
        (
            "unlisted-action",
            binaries_step,
            "      - uses: actions/setup-go@0000000000000000000000000000000000000000\n",
            (actions_rule,),
        ),
        (
            "cache-input-in-braces",
            binaries_step,
            (
                "      - uses: actions/setup-python@0000000000000000000000000000000000000000\n"
                "        with: { cache: pip }\n"
            ),
            (word_rule,),
        ),
        (
            "cache-input-capital",
            binaries_step,
            (
                "      - uses: actions/setup-python@0000000000000000000000000000000000000000\n"
                "        with:\n"
                "          Cache: pip\n"
            ),
            (word_rule,),
        ),
        (
            "package-manager-cache-true",
            binaries_step,
            (
                "      - uses: actions/setup-python@0000000000000000000000000000000000000000\n"
                "        with:\n"
                "          package-manager-cache: true\n"
            ),
            (word_rule,),
        ),
        (
            "setup-node-without-its-line",
            binaries_step,
            "      - uses: actions/setup-node@0000000000000000000000000000000000000000\n",
            (setup_node_rule,),
        ),
        (
            "setup-node-line-on-another-step",
            binaries_step,
            (
                "      - uses: actions/setup-node@0000000000000000000000000000000000000000\n"
                "      - uses: actions/setup-python@0000000000000000000000000000000000000000\n"
                "        with:\n"
                "          package-manager-cache: false\n"
            ),
            (setup_node_rule,),
        ),
        (
            "release-download-from-another-run",
            release_download_input,
            (
                "          run-id: 1234567890\n"
                "          github-token: ${{ github.token }}\n"
            ),
            (inputs_rule,),
        ),
        (
            "release-download-by-name",
            release_download_input,
            "          name: upstroke-x86_64-unknown-linux-musl.tar.gz\n",
            (inputs_rule,),
        ),
        (
            "test-download-from-another-run",
            macos_download_inputs,
            "          run-id: 1234567890\n",
            (inputs_rule,),
        ),
        (
            "download-in-binaries",
            binaries_step,
            "      - uses: actions/download-artifact@0000000000000000000000000000000000000000\n",
            (no_download_rule,),
        ),
        (
            "download-after-folded-name",
            binaries_step,
            (
                "      - name: >-\n"
                "          Fetch the archives\n"
                "        uses: actions/download-artifact@0000000000000000000000000000000000000000\n"
                "        with:\n"
                "          name: upstroke-tests-windows\n"
                "          path: ${{ runner.temp }}\n"
            ),
            (no_download_rule,),
        ),
        (
            "allowed-download-after-folded-name",
            "      - name: Test, and witness that the suite ran\n",
            (
                "      - name: >-\n"
                "          Fetch the archives\n"
                "        uses: actions/download-artifact@0000000000000000000000000000000000000000\n"
                "        with:\n"
                "          name: upstroke-tests-windows\n"
                "          path: ${{ runner.temp }}\n"
            ),
            (),
        ),
        (
            "download-under-capital-steps",
            new_job,
            (
                "  reuse-artifacts:\n"
                "    runs-on: ubuntu-latest\n"
                "    Steps:\n"
                "      - uses: actions/download-artifact@0000000000000000000000000000000000000000\n"
                "        with:\n"
                "          run-id: 1234567890\n"
                "          github-token: ${{ github.token }}\n"
            ),
            (count_rule,),
        ),
    ]
    for case_name, anchor, added, rules in cases:
        places = [m.start() for m in re.finditer("^" + re.escape(anchor), rel_raw_text, re.MULTILINE)]
        if len(places) != 1:
            nc_errors.append(
                f"negative control {case_name!r}: expected exactly 1 line {anchor!r}, found {len(places)}"
            )
            continue
        at = places[0]
        got_errors = run_both_checks(rel_raw_text[:at] + added + rel_raw_text[at:])
        if len(got_errors) != len(rules) or any(
            sum(rule in got for got in got_errors) != 1 for rule in rules
        ):
            nc_errors.append(
                f"negative control {case_name!r}: expected exactly 1 message from each of {rules!r} "
                f"and no other, got {got_errors!r}"
            )

    return nc_errors


errors.extend(check_release_restores_no_cache(rel_raw))
errors.extend(check_release_downloads_own_files(rel, rel_raw))
errors.extend(run_release_cache_negative_controls(rel_raw))
errors.extend(check_d3b_release_invariants(rel, rel_raw))
errors.extend(run_d3b_negative_controls(rel, rel_raw))
errors.extend(check_d2c_release_invariants(rel, rel_raw))
errors.extend(run_d2c_negative_controls(rel, rel_raw))
maint_text = maintaining_path.read_text(encoding="utf-8")
errors.extend(check_d2c_maintaining_bootstrap_order(maint_text))
errors.extend(run_d2c_maintaining_negative_controls(maint_text))

if errors:
    for err in errors:
        sys.stderr.write(f"Suite 4 workflow check failed: {err}\n")
    sys.exit(1)
PY

# =============================================================================
# Suite 5: Offline packaging unit test suites (r316 Q4 / SPEC-10)
# =============================================================================

for suite_dir in "$repo_root/packaging/homebrew" "$repo_root/packaging/winget"; do
  suite_status=0
  suite_out="$(release_run_python3 -B -m unittest discover -s "$suite_dir" -p 'test_*.py' -v 2>&1)" || suite_status=$?
  printf '%s\n' "$suite_out"
  if [[ "$suite_status" -ne 0 ]]; then
    echo "Suite 5 packaging unit tests failed for '$suite_dir' (exit $suite_status)" >&2
    exit "$suite_status"
  fi
  if ! grep -Eq '^Ran [1-9][0-9]* tests? in ' <<< "$suite_out"; then
    echo "Suite 5 packaging unit tests discovered zero tests in '$suite_dir'" >&2
    exit 1
  fi
done

# =============================================================================
# Suite 6: Offline fixtures for validate-npm-record.sh (D2c)
# =============================================================================

npm_validator="$script_dir/validate-npm-record.sh"
if [[ ! -f "$npm_validator" ]]; then
  echo "test-release-record: missing helper script '$npm_validator'" >&2
  exit 1
fi

release_run_python3 - "$npm_validator" "$tmp_dir" <<'PY'
import base64
import copy
import hashlib
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys

npm_validator = sys.argv[1]
work_root = Path(sys.argv[2]) / "npm-record-suite"
work_root.mkdir(parents=True, exist_ok=True)

bash_bin = shutil.which("bash")
if not bash_bin:
    raise SystemExit("Suite 6: required 'bash' executable not found on PATH")

PLATFORMS = (
    ("@upstroke/cli-linux-x64", "linux", "x64"),
    ("@upstroke/cli-linux-arm64", "linux", "arm64"),
    ("@upstroke/cli-darwin-arm64", "darwin", "arm64"),
    ("@upstroke/cli-darwin-x64", "darwin", "x64"),
    ("@upstroke/cli-win32-x64", "win32", "x64"),
)
TEST_VERSION = "1.2.3"
CANONICAL_REPO_URL = "git+https://github.com/sourcemaps/upstroke.git"


def fake_sri(seed):
    digest = hashlib.sha512(seed.encode("utf-8")).digest()
    return "sha512-" + base64.b64encode(digest).decode("ascii")


def make_manifest(version=TEST_VERSION):
    pkgs = []
    for pkg_name, pkg_os, pkg_cpu in PLATFORMS:
        pkgs.append(
            {
                "name": pkg_name,
                "version": version,
                "role": "platform",
                "os": pkg_os,
                "cpu": pkg_cpu,
                "tarball": f"tarballs/{pkg_name.replace('@', '').replace('/', '-')}-{version}.tgz",
                "integrity": fake_sri(f"{pkg_name}@{version}"),
            }
        )
    pkgs.append(
        {
            "name": "upstroke",
            "version": version,
            "role": "main",
            "os": None,
            "cpu": None,
            "tarball": f"tarballs/upstroke-{version}.tgz",
            "integrity": fake_sri(f"upstroke@{version}"),
        }
    )
    return {
        "version": version,
        "distTag": "latest",
        "packages": pkgs,
    }


def make_valid_records(manifest):
    version = manifest["version"]
    records = {}
    for entry in manifest["packages"]:
        pkg_name = entry["name"]
        rec = {
            "name": pkg_name,
            "version": version,
            "dist-tags": {
                "latest": version,
            },
            "dist": {
                "integrity": entry["integrity"],
                "attestations": {
                    "url": f"https://registry.npmjs.org/-/npm/v1/attestations/{pkg_name}@{version}",
                    "provenance": {
                        "predicateType": "https://slsa.dev/provenance/v1",
                    },
                },
            },
            "repository": {
                "type": "git",
                "url": CANONICAL_REPO_URL,
            },
        }
        if entry["role"] == "platform":
            rec["os"] = [entry["os"]]
            rec["cpu"] = [entry["cpu"]]
        else:
            rec["optionalDependencies"] = {p_name: version for p_name, _, _ in PLATFORMS}
        records[f"{pkg_name}@{version}"] = rec
    return records


stub_py = work_root / "stub_npm.py"
stub_py.write_text(
    """import json
import os
from pathlib import Path
import sys

args = sys.argv[1:]
if (
    len(args) != 7
    or args[0] != "view"
    or args[2] != "--json"
    or args[3] != "--registry"
    or args[5] != "--userconfig"
):
    sys.stderr.write(f"stub-npm: unexpected arguments: {args!r}\\n")
    sys.exit(99)

userconfig_path = Path(args[6])
if not userconfig_path.is_file() or userconfig_path.stat().st_size != 0:
    sys.stderr.write(f"stub-npm: --userconfig must point to an empty file: {args[6]!r}\\n")
    sys.exit(98)

if os.environ.get("STUB_REQUIRE_CLEAN_ENV") == "1":
    for forbidden in ("NODE_AUTH_TOKEN", "npm_config_userconfig", "NPM_CONFIG_USERCONFIG"):
        if forbidden in os.environ:
            sys.stderr.write(f"stub-npm: forbidden ambient env var leaked: {forbidden}\\n")
            sys.exit(97)

pkg_spec = args[1]
cfg_path = Path(os.environ["STUB_CONFIG_JSON"])
state_dir = Path(os.environ["STUB_STATE_DIR"])
state_dir.mkdir(parents=True, exist_ok=True)
counters_path = state_dir / "counters.json"
calls_path = state_dir / "calls.jsonl"

if counters_path.exists():
    counters = json.loads(counters_path.read_text(encoding="utf-8"))
else:
    counters = {}

attempt = counters.get(pkg_spec, 0) + 1
counters[pkg_spec] = attempt
counters_path.write_text(json.dumps(counters), encoding="utf-8")

with calls_path.open("a", encoding="utf-8") as fh:
    fh.write(json.dumps({"pkg_spec": pkg_spec, "attempt": attempt, "registry": args[4]}) + "\\n")

config = json.loads(cfg_path.read_text(encoding="utf-8"))
if pkg_spec not in config:
    sys.stderr.write(f"stub-npm: unconfigured package spec {pkg_spec!r}\\n")
    sys.exit(96)

responses = config[pkg_spec]
if isinstance(responses, dict):
    responses = [responses]
resp = responses[min(attempt - 1, len(responses) - 1)]
if resp.get("stdout"):
    sys.stdout.write(resp["stdout"])
if resp.get("stderr"):
    sys.stderr.write(resp["stderr"])
sys.exit(int(resp.get("rc", 0)))
""",
    encoding="utf-8",
)

if sys.platform == "win32":
    stub_npm = work_root / "stub-npm.cmd"
    stub_npm.write_text(
        f'@echo off\r\n"{sys.executable}" "{stub_py}" %*\r\n',
        encoding="utf-8",
    )
else:
    stub_npm = work_root / "stub-npm"
    stub_npm.write_text(
        f'#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(stub_py))} "$@"\n',
        encoding="utf-8",
    )
    stub_npm.chmod(0o755)


def run_case(
    case_name,
    manifest_obj,
    responses_map,
    version=TEST_VERSION,
    use_env_npm_bin=False,
    retries=1,
    retry_delay="0",
    extra_env=None,
    use_default_path_npm=False,
    npm_bin_override=None,
):
    case_dir = work_root / case_name
    if case_dir.exists():
        shutil.rmtree(case_dir)
    case_dir.mkdir(parents=True, exist_ok=True)

    manifest_path = case_dir / "manifest.json"
    manifest_path.write_text(json.dumps(manifest_obj, indent=2), encoding="utf-8")

    cfg_path = case_dir / "stub-config.json"
    cfg_path.write_text(json.dumps(responses_map, indent=2), encoding="utf-8")

    state_dir = case_dir / "state"
    cmd = [
        bash_bin,
        npm_validator,
        "--version",
        version,
        "--manifest",
        str(manifest_path),
        "--retries",
        str(retries),
        "--retry-delay",
        str(retry_delay),
    ]
    env = {k: v for k, v in os.environ.items() if k.upper() != "UPSTROKE_NPM_BIN"}
    env["STUB_CONFIG_JSON"] = str(cfg_path)
    env["STUB_STATE_DIR"] = str(state_dir)
    if npm_bin_override is not None:
        cmd.extend(["--npm-bin", str(npm_bin_override)])
    elif use_default_path_npm:
        pass
    elif use_env_npm_bin:
        env["UPSTROKE_NPM_BIN"] = str(stub_npm)
    else:
        cmd.extend(["--npm-bin", str(stub_npm)])
    if extra_env:
        if sys.platform == "win32":
            extra_upper = {k.upper() for k in extra_env}
            env = {k: v for k, v in env.items() if k.upper() not in extra_upper}
        env.update(extra_env)
    if use_default_path_npm:
        env = {k: v for k, v in env.items() if k.upper() != "UPSTROKE_NPM_BIN"}

    proc = subprocess.run(cmd, env=env, capture_output=True, text=True, check=False)
    calls = []
    calls_file = state_dir / "calls.jsonl"
    if calls_file.exists():
        for ln in calls_file.read_text(encoding="utf-8").splitlines():
            if ln.strip():
                calls.append(json.loads(ln))
    return proc, calls


def to_ok_responses(records):
    return {
        spec: [{"rc": 0, "stdout": json.dumps(rec), "stderr": ""}]
        for spec, rec in records.items()
    }


def assert_npm_fail(case_name, manifest_obj, responses_map, expected_err, version=TEST_VERSION):
    proc, _calls = run_case(case_name, manifest_obj, responses_map, version=version)
    if proc.returncode != 1:
        raise SystemExit(
            f"Suite 6 ({case_name}) exited {proc.returncode}, expected 1: "
            f"stdout={proc.stdout!r} stderr={proc.stderr!r}"
        )
    if expected_err not in proc.stderr:
        raise SystemExit(
            f"Suite 6 ({case_name}) stderr missing {expected_err!r}: {proc.stderr!r}"
        )


base_manifest = make_manifest(TEST_VERSION)
base_records = make_valid_records(base_manifest)

# 1. Happy path 6/6 pass (--npm-bin).
proc, calls = run_case("case01_happy_cli_flag", base_manifest, to_ok_responses(base_records))
if proc.returncode != 0:
    raise SystemExit(
        f"Suite 6 (case01_happy_cli_flag) failed (rc={proc.returncode}): "
        f"stdout={proc.stdout!r} stderr={proc.stderr!r}"
    )
if f"PASS (6/6 packages verified for {TEST_VERSION})" not in proc.stdout:
    raise SystemExit(f"Suite 6 (case01_happy_cli_flag) unexpected stdout: {proc.stdout!r}")
if len(calls) != 6:
    raise SystemExit(f"Suite 6 (case01_happy_cli_flag) expected 6 npm view calls, got {len(calls)}")

# 2. Happy path via UPSTROKE_NPM_BIN with explicit empty "scripts": {} AND retry recovery (E404 -> 200).
retry_records = copy.deepcopy(base_records)
for rec in retry_records.values():
    rec["scripts"] = {}
    rec["dependencies"] = {}
retry_responses = to_ok_responses(retry_records)
retry_spec = f"upstroke@{TEST_VERSION}"
retry_responses[retry_spec] = [
    {
        "rc": 1,
        "stdout": json.dumps({"error": {"code": "E404", "summary": "404 Not Found"}}),
        "stderr": "npm error code E404\n",
    },
    {
        "rc": 0,
        "stdout": json.dumps(retry_records[retry_spec]),
        "stderr": "",
    },
]
proc, calls = run_case(
    "case02_happy_env_bin_empty_scripts_retry",
    base_manifest,
    retry_responses,
    use_env_npm_bin=True,
    retries=2,
    retry_delay="0",
    extra_env={
        "NODE_AUTH_TOKEN": "ambient-token-must-be-stripped",
        "STUB_REQUIRE_CLEAN_ENV": "1",
    },
)
if proc.returncode != 0:
    raise SystemExit(
        f"Suite 6 (case02_happy_env_bin_empty_scripts_retry) failed (rc={proc.returncode}): "
        f"stdout={proc.stdout!r} stderr={proc.stderr!r}"
    )
if f"PASS (6/6 packages verified for {TEST_VERSION})" not in proc.stdout:
    raise SystemExit(
        f"Suite 6 (case02_happy_env_bin_empty_scripts_retry) unexpected stdout: {proc.stdout!r}"
    )
if "retrying" not in proc.stderr:
    raise SystemExit(
        f"Suite 6 (case02_happy_env_bin_empty_scripts_retry) expected retry diagnostic on stderr: {proc.stderr!r}"
    )
retried_calls = [c for c in calls if c["pkg_spec"] == retry_spec]
if len(retried_calls) != 2:
    raise SystemExit(
        f"Suite 6 (case02_happy_env_bin_empty_scripts_retry) expected 2 attempts for {retry_spec}, got {len(retried_calls)}"
    )

# 3. Integrity mismatch fail.
bad_integrity = copy.deepcopy(base_records)
bad_integrity[f"@upstroke/cli-linux-x64@{TEST_VERSION}"]["dist"]["integrity"] = fake_sri("tampered-tarball")
assert_npm_fail("case03_integrity_mismatch", base_manifest, to_ok_responses(bad_integrity), "dist.integrity mismatch")

# 4a. Missing dist.attestations fail.
no_attest = copy.deepcopy(base_records)
del no_attest[f"@upstroke/cli-darwin-arm64@{TEST_VERSION}"]["dist"]["attestations"]
assert_npm_fail("case04a_missing_attestations", base_manifest, to_ok_responses(no_attest), "dist.attestations")

# 4b. Empty dist.attestations.provenance: {} fail.
empty_prov = copy.deepcopy(base_records)
empty_prov[f"@upstroke/cli-darwin-x64@{TEST_VERSION}"]["dist"]["attestations"]["provenance"] = {}
assert_npm_fail(
    "case04b_empty_provenance",
    base_manifest,
    to_ok_responses(empty_prov),
    "dist.attestations.provenance",
)

# 5a. Missing optionalDependencies entry fail (4 instead of 5).
missing_opt = copy.deepcopy(base_records)
del missing_opt[f"upstroke@{TEST_VERSION}"]["optionalDependencies"]["@upstroke/cli-win32-x64"]
assert_npm_fail(
    "case05a_missing_optional_dep",
    base_manifest,
    to_ok_responses(missing_opt),
    "optionalDependencies mismatch",
)

# 5b. Wrong-version optionalDependencies fail.
wrong_ver_opt = copy.deepcopy(base_records)
wrong_ver_opt[f"upstroke@{TEST_VERSION}"]["optionalDependencies"]["@upstroke/cli-win32-x64"] = "1.2.2"
assert_npm_fail(
    "case05b_wrong_version_optional_dep",
    base_manifest,
    to_ok_responses(wrong_ver_opt),
    "optionalDependencies mismatch",
)

# 6. Unexpected lifecycle scripts ({"postinstall": "echo pwn"}) fail.
bad_scripts = copy.deepcopy(base_records)
bad_scripts[f"@upstroke/cli-linux-arm64@{TEST_VERSION}"]["scripts"] = {"postinstall": "echo pwn"}
assert_npm_fail(
    "case06_unexpected_lifecycle_scripts",
    base_manifest,
    to_ok_responses(bad_scripts),
    "lifecycle scripts are forbidden",
)

# 7. Wrong repository.url (git+https://github.com/eventloops/upstroke.git) fail.
bad_repo = copy.deepcopy(base_records)
bad_repo[f"upstroke@{TEST_VERSION}"]["repository"]["url"] = "git+https://github.com/eventloops/upstroke.git"
assert_npm_fail(
    "case07_wrong_repository_url",
    base_manifest,
    to_ok_responses(bad_repo),
    "repository.url mismatch",
)

# 8a. Wrong version from npm view fail.
bad_view_ver = copy.deepcopy(base_records)
bad_view_ver[f"@upstroke/cli-win32-x64@{TEST_VERSION}"]["version"] = "9.9.9"
assert_npm_fail(
    "case08a_wrong_npm_view_version",
    base_manifest,
    to_ok_responses(bad_view_ver),
    "registry record 'version' mismatch",
)

# 8b. Manifest version mismatch fail.
bad_manifest_ver = make_manifest("1.2.2")
assert_npm_fail(
    "case08b_manifest_version_mismatch",
    bad_manifest_ver,
    to_ok_responses(base_records),
    "manifest version mismatch",
    version=TEST_VERSION,
)

# 9a. Wrong name fail.
bad_name = copy.deepcopy(base_records)
bad_name[f"upstroke@{TEST_VERSION}"]["name"] = "@evil/upstroke"
assert_npm_fail(
    "case09a_wrong_name",
    base_manifest,
    to_ok_responses(bad_name),
    "registry record 'name' mismatch",
)

# 9b. JSON array response fail.
array_responses = to_ok_responses(base_records)
array_responses[f"upstroke@{TEST_VERSION}"] = [
    {"rc": 0, "stdout": json.dumps([base_records[f"upstroke@{TEST_VERSION}"]]), "stderr": ""}
]
assert_npm_fail(
    "case09b_json_array_response",
    base_manifest,
    array_responses,
    "expected JSON object from npm view",
)

# 10. Incomplete manifest (only 5 packages) fail.
incomplete_manifest = copy.deepcopy(base_manifest)
incomplete_manifest["packages"] = incomplete_manifest["packages"][:5]
assert_npm_fail(
    "case10_incomplete_manifest_5_packages",
    incomplete_manifest,
    to_ok_responses(base_records),
    "must be a list of length 6",
)

# 11a. Bare default 'npm' resolved from PATH (including Windows PATHEXT .cmd over extensionless POSIX shim).
bare_case_dir = work_root / "case11a_bare_npm_path_resolution_env"
if bare_case_dir.exists():
    shutil.rmtree(bare_case_dir)
bare_bin_dir = bare_case_dir / "bare-bin"
bare_bin_dir.mkdir(parents=True, exist_ok=True)
if sys.platform == "win32":
    decoy_npm = bare_bin_dir / "npm"
    decoy_npm.write_bytes(b"#!/bin/sh\nexit 88\n")
    win_npm_cmd = bare_bin_dir / "npm.cmd"
    win_npm_cmd.write_bytes(
        f'@echo off\r\n"{sys.executable}" "{stub_py}" %*\r\n'.encode("utf-8")
    )
else:
    posix_npm = bare_bin_dir / "npm"
    posix_npm.write_text(
        f'#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(stub_py))} "$@"\n',
        encoding="utf-8",
    )
    posix_npm.chmod(0o755)
ambient_path = os.environ.get("PATH", "")
bare_path = f"{bare_bin_dir}{os.pathsep}{ambient_path}" if ambient_path else str(bare_bin_dir)
proc, calls = run_case(
    "case11a_bare_npm_path_resolution",
    base_manifest,
    to_ok_responses(base_records),
    use_default_path_npm=True,
    extra_env={"PATH": bare_path},
)
if proc.returncode != 0:
    raise SystemExit(
        f"Suite 6 (case11a_bare_npm_path_resolution) failed (rc={proc.returncode}): "
        f"stdout={proc.stdout!r} stderr={proc.stderr!r}"
    )
if f"PASS (6/6 packages verified for {TEST_VERSION})" not in proc.stdout:
    raise SystemExit(
        f"Suite 6 (case11a_bare_npm_path_resolution) unexpected stdout: {proc.stdout!r}"
    )
if len(calls) != 6:
    raise SystemExit(
        f"Suite 6 (case11a_bare_npm_path_resolution) expected 6 npm view calls, got {len(calls)}"
    )

# 11b. Missing bare npm binary fails closed before running npm view.
proc, calls = run_case(
    "case11b_missing_bare_npm_fails_closed",
    base_manifest,
    to_ok_responses(base_records),
    npm_bin_override="nonexistent-upstroke-npm-binary-d2c",
)
if proc.returncode != 1:
    raise SystemExit(
        f"Suite 6 (case11b_missing_bare_npm_fails_closed) exited {proc.returncode}, expected 1: "
        f"stdout={proc.stdout!r} stderr={proc.stderr!r}"
    )
if "failed to resolve npm binary" not in proc.stderr:
    raise SystemExit(
        f"Suite 6 (case11b_missing_bare_npm_fails_closed) stderr missing 'failed to resolve npm binary': {proc.stderr!r}"
    )
if len(calls) != 0:
    raise SystemExit(
        f"Suite 6 (case11b_missing_bare_npm_fails_closed) expected 0 npm view calls, got {len(calls)}"
    )

# 12a. Minimal manifest omitting 'os' and 'cpu' on all 5 platform entries still passes valid records.
minimal_manifest = copy.deepcopy(base_manifest)
for entry in minimal_manifest["packages"][:5]:
    entry.pop("os", None)
    entry.pop("cpu", None)
proc, calls = run_case(
    "case12a_minimal_manifest_without_os_cpu_passes",
    minimal_manifest,
    to_ok_responses(base_records),
)
if proc.returncode != 0:
    raise SystemExit(
        f"Suite 6 (case12a_minimal_manifest_without_os_cpu_passes) failed (rc={proc.returncode}): "
        f"stdout={proc.stdout!r} stderr={proc.stderr!r}"
    )
if f"PASS (6/6 packages verified for {TEST_VERSION})" not in proc.stdout:
    raise SystemExit(
        f"Suite 6 (case12a_minimal_manifest_without_os_cpu_passes) unexpected stdout: {proc.stdout!r}"
    )
if len(calls) != 6:
    raise SystemExit(
        f"Suite 6 (case12a_minimal_manifest_without_os_cpu_passes) expected 6 npm view calls, got {len(calls)}"
    )

# 12b. Minimal manifest still rejects mismatched registry 'os' via canonical table.
bad_min_os = copy.deepcopy(base_records)
bad_min_os[f"@upstroke/cli-darwin-arm64@{TEST_VERSION}"]["os"] = ["linux"]
assert_npm_fail(
    "case12b_minimal_manifest_wrong_registry_os_fails",
    minimal_manifest,
    to_ok_responses(bad_min_os),
    "os mismatch",
)

# 12c. Minimal manifest still rejects mismatched registry 'cpu' via canonical table.
bad_min_cpu = copy.deepcopy(base_records)
bad_min_cpu[f"@upstroke/cli-win32-x64@{TEST_VERSION}"]["cpu"] = ["arm64"]
assert_npm_fail(
    "case12c_minimal_manifest_wrong_registry_cpu_fails",
    minimal_manifest,
    to_ok_responses(bad_min_cpu),
    "cpu mismatch",
)

# 12d. Manifest with mismatched 'os' fails closed before invoking npm view.
bad_manifest_os = copy.deepcopy(base_manifest)
bad_manifest_os["packages"][0]["os"] = "darwin"
proc, calls = run_case(
    "case12d_manifest_wrong_os_fails",
    bad_manifest_os,
    to_ok_responses(base_records),
)
if proc.returncode != 1 or "os mismatch" not in proc.stderr or len(calls) != 0:
    raise SystemExit(
        f"Suite 6 (case12d_manifest_wrong_os_fails) unexpected result "
        f"(rc={proc.returncode}, calls={len(calls)}): stderr={proc.stderr!r}"
    )

# 12e. Manifest with mismatched 'cpu' fails closed before invoking npm view.
bad_manifest_cpu = copy.deepcopy(base_manifest)
bad_manifest_cpu["packages"][4]["cpu"] = "arm64"
proc, calls = run_case(
    "case12e_manifest_wrong_cpu_fails",
    bad_manifest_cpu,
    to_ok_responses(base_records),
)
if proc.returncode != 1 or "cpu mismatch" not in proc.stderr or len(calls) != 0:
    raise SystemExit(
        f"Suite 6 (case12e_manifest_wrong_cpu_fails) unexpected result "
        f"(rc={proc.returncode}, calls={len(calls)}): stderr={proc.stderr!r}"
    )

# 13a. dist-tags.latest strictly newer than validated version passes (numeric 1.10.0 > 1.2.3).
newer_latest_records = copy.deepcopy(base_records)
for rec in newer_latest_records.values():
    rec["dist-tags"] = {"latest": "1.10.0"}
proc, calls = run_case(
    "case13a_dist_tags_latest_newer_semver_passes",
    base_manifest,
    to_ok_responses(newer_latest_records),
)
if proc.returncode != 0:
    raise SystemExit(
        f"Suite 6 (case13a_dist_tags_latest_newer_semver_passes) failed (rc={proc.returncode}): "
        f"stdout={proc.stdout!r} stderr={proc.stderr!r}"
    )
if f"PASS (6/6 packages verified for {TEST_VERSION})" not in proc.stdout:
    raise SystemExit(
        f"Suite 6 (case13a_dist_tags_latest_newer_semver_passes) unexpected stdout: {proc.stdout!r}"
    )
if len(calls) != 6:
    raise SystemExit(
        f"Suite 6 (case13a_dist_tags_latest_newer_semver_passes) expected 6 npm view calls, got {len(calls)}"
    )

# 13b. dist-tags.latest older than expected version fails closed.
older_latest = copy.deepcopy(base_records)
older_latest[f"@upstroke/cli-linux-x64@{TEST_VERSION}"]["dist-tags"] = {"latest": "1.2.2"}
assert_npm_fail(
    "case13b_dist_tags_latest_older_fails",
    base_manifest,
    to_ok_responses(older_latest),
    "dist-tags.latest",
)

# 13c. dist-tags.latest older numerically (1.2.9 < 1.10.0 despite lexicographic '1.2.9' > '1.10.0') fails closed.
ver_1_10 = "1.10.0"
manifest_1_10 = make_manifest(ver_1_10)
records_1_10 = make_valid_records(manifest_1_10)
records_1_10[f"upstroke@{ver_1_10}"]["dist-tags"] = {"latest": "1.2.9"}
assert_npm_fail(
    "case13c_dist_tags_latest_older_numeric_fails",
    manifest_1_10,
    to_ok_responses(records_1_10),
    "dist-tags.latest",
    version=ver_1_10,
)

# 13d. Missing dist-tags object fails closed.
missing_dist_tags = copy.deepcopy(base_records)
del missing_dist_tags[f"upstroke@{TEST_VERSION}"]["dist-tags"]
assert_npm_fail(
    "case13d_missing_dist_tags_object_fails",
    base_manifest,
    to_ok_responses(missing_dist_tags),
    "dist-tags",
)

# 13e. Missing dist-tags.latest key fails closed.
empty_dist_tags = copy.deepcopy(base_records)
empty_dist_tags[f"@upstroke/cli-darwin-arm64@{TEST_VERSION}"]["dist-tags"] = {}
assert_npm_fail(
    "case13e_missing_dist_tags_latest_key_fails",
    base_manifest,
    to_ok_responses(empty_dist_tags),
    "dist-tags.latest",
)

# 13f. Unparseable / prerelease dist-tags.latest fails closed.
bad_latest = copy.deepcopy(base_records)
bad_latest[f"@upstroke/cli-win32-x64@{TEST_VERSION}"]["dist-tags"] = {"latest": "1.2.3-rc.1"}
assert_npm_fail(
    "case13f_unparseable_dist_tags_latest_fails",
    base_manifest,
    to_ok_responses(bad_latest),
    "dist-tags.latest",
)

# 14a-14e. Linux-runnable Windows resolve_npm_bin regression tests against the real embedded Python.
validator_text = Path(npm_validator).read_text(encoding="utf-8")
py_start_marker = "release_run_python3 \"${py_args[@]}\" <<'PY'\n"
py_start_idx = validator_text.find(py_start_marker)
if py_start_idx == -1:
    raise SystemExit(
        f"Suite 6 (case14): missing embedded Python start marker in {npm_validator}"
    )
py_body_start = py_start_idx + len(py_start_marker)
py_end_marker = "\nPY"
py_end_idx = validator_text.rfind(py_end_marker)
if (
    py_end_idx == -1
    or py_end_idx <= py_body_start
    or validator_text[py_end_idx + len(py_end_marker) :].strip() != ""
):
    raise SystemExit(
        f"Suite 6 (case14): missing embedded Python end marker in {npm_validator}"
    )
py_src = validator_text[py_body_start : py_end_idx + 1]
val_ns = {"__name__": "validate_npm_record_under_test"}
exec(compile(py_src, str(npm_validator), "exec"), val_ns)
resolve_npm_bin = val_ns["resolve_npm_bin"]
ValidationError = val_ns["ValidationError"]

case14_root = work_root / "case14_win32_resolve_npm_bin"
if case14_root.exists():
    shutil.rmtree(case14_root)
case14_root.mkdir(parents=True, exist_ok=True)

# 14a. win32 prefers npm.cmd over extensionless executable POSIX shim npm.
win_dir = case14_root / "win_dir"
win_dir.mkdir(parents=True, exist_ok=True)
win_posix_shim = win_dir / "npm"
win_posix_shim.write_bytes(b"#!/bin/sh\nexit 88\n")
win_posix_shim.chmod(0o755)
win_cmd_shim = win_dir / "npm.cmd"
win_cmd_shim.write_bytes(b"@echo off\r\nexit /b 0\r\n")
win_cmd_shim.chmod(0o644)
got_14a = resolve_npm_bin(
    "npm",
    {"PATH": str(win_dir)},
    platform="win32",
    pathext=".COM;.EXE;.BAT;.CMD",
)
if got_14a != str(win_cmd_shim):
    raise SystemExit(
        f"Suite 6 (case14a_win32_prefers_npm_cmd_over_posix_shim): expected {str(win_cmd_shim)!r}, got {got_14a!r}"
    )

# 14b. win32 rejects directory containing only an extensionless POSIX shim.
posix_only_dir = case14_root / "posix_only_dir"
posix_only_dir.mkdir(parents=True, exist_ok=True)
posix_only_shim = posix_only_dir / "npm"
posix_only_shim.write_bytes(b"#!/bin/sh\nexit 88\n")
posix_only_shim.chmod(0o755)
try:
    got_14b = resolve_npm_bin(
        "npm",
        {"PATH": str(posix_only_dir)},
        platform="win32",
        pathext=".COM;.EXE;.BAT;.CMD",
    )
except ValidationError as exc:
    if "failed to resolve npm binary" not in str(exc):
        raise SystemExit(
            f"Suite 6 (case14b_win32_rejects_posix_shim_only): unexpected error message {str(exc)!r}"
        )
else:
    raise SystemExit(
        f"Suite 6 (case14b_win32_rejects_posix_shim_only): expected ValidationError, got {got_14b!r}"
    )

# 14c. win32 skips earlier POSIX-only dir and resolves later dir's npm.cmd via case-insensitive 'path' and ';'.
dir1 = case14_root / "dir1"
dir1.mkdir(parents=True, exist_ok=True)
dir1_shim = dir1 / "npm"
dir1_shim.write_bytes(b"#!/bin/sh\nexit 88\n")
dir1_shim.chmod(0o755)
dir2 = case14_root / "dir2"
dir2.mkdir(parents=True, exist_ok=True)
dir2_cmd = dir2 / "npm.cmd"
dir2_cmd.write_bytes(b"@echo off\r\nexit /b 0\r\n")
dir2_cmd.chmod(0o644)
got_14c = resolve_npm_bin(
    "npm",
    {"path": f"{dir1};{dir2}"},
    platform="win32",
    pathext=".COM;.EXE;.BAT;.CMD",
)
if got_14c != str(dir2_cmd):
    raise SystemExit(
        f"Suite 6 (case14c_win32_skips_posix_dir_finds_later_cmd_case_insensitive_path): expected {str(dir2_cmd)!r}, got {got_14c!r}"
    )

# 14d. win32 honors PATHEXT precedence order (.EXE before .CMD vs .CMD before .EXE).
order_dir = case14_root / "order_dir"
order_dir.mkdir(parents=True, exist_ok=True)
order_posix = order_dir / "npm"
order_posix.write_bytes(b"#!/bin/sh\nexit 88\n")
order_posix.chmod(0o755)
order_cmd = order_dir / "npm.cmd"
order_cmd.write_bytes(b"@echo off\r\nexit /b 0\r\n")
order_cmd.chmod(0o644)
order_exe = order_dir / "npm.exe"
order_exe.write_bytes(b"MZfake\n")
order_exe.chmod(0o644)
got_14d_exe = resolve_npm_bin(
    "npm",
    {"PATH": str(order_dir)},
    platform="win32",
    pathext=".COM;.EXE;.BAT;.CMD",
)
if got_14d_exe != str(order_exe):
    raise SystemExit(
        f"Suite 6 (case14d_win32_respects_pathext_precedence exe-first): expected {str(order_exe)!r}, got {got_14d_exe!r}"
    )
got_14d_cmd = resolve_npm_bin(
    "npm",
    {"PATH": str(order_dir)},
    platform="win32",
    pathext=".CMD;.EXE",
)
if got_14d_cmd != str(order_cmd):
    raise SystemExit(
        f"Suite 6 (case14d_win32_respects_pathext_precedence cmd-first): expected {str(order_cmd)!r}, got {got_14d_cmd!r}"
    )

# 14e. win32 explicit .cmd suffix and absolute Windows drive path.
got_14e_suffix = resolve_npm_bin(
    "npm.cmd",
    {"PATH": str(win_dir)},
    platform="win32",
    pathext=".COM;.EXE;.BAT;.CMD",
)
if got_14e_suffix != str(win_cmd_shim):
    raise SystemExit(
        f"Suite 6 (case14e_win32_explicit_cmd_suffix_and_drive_path suffix): expected {str(win_cmd_shim)!r}, got {got_14e_suffix!r}"
    )
win_drive_path = r"C:\Program Files\nodejs\npm.cmd"
got_14e_drive = resolve_npm_bin(
    win_drive_path,
    {},
    platform="win32",
    pathext=".COM;.EXE;.BAT;.CMD",
)
if got_14e_drive != win_drive_path:
    raise SystemExit(
        f"Suite 6 (case14e_win32_explicit_cmd_suffix_and_drive_path drive): expected {win_drive_path!r}, got {got_14e_drive!r}"
    )
PY

echo "release record fixtures: PASS"
