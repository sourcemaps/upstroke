#!/usr/bin/env python3
"""Generate deterministic LF-only THIRD-PARTY-NOTICES.txt for upstroke release archives.

Implements r316 Q2 and SPEC-9 using pure Python 3 standard library only
(zero external binaries beyond `cargo metadata` when `--metadata-json` is omitted).
"""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

ALLOWED_SPDX_IDS = frozenset({
    "Apache-2.0",
    "MIT",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "Unlicense",
    "Unicode-3.0",
    "BSL-1.0",
})

UNLICENSE_ONLY_IDS = frozenset({"Unlicense"})
LINKED_LIB_KINDS = frozenset({"lib", "rlib", "staticlib", "cdylib", "dylib"})
LICENSE_FILE_PREFIXES = ("LICENSE", "COPYING", "UNLICENSE")
NOTICE_FILE_PREFIX = "NOTICE"
SEPARATOR_LINE = "=" * 80
MAX_SPDX_DEPTH = 64
TARGET_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]*$")

_SPDX_TOKEN_RE = re.compile(
    r"(?:"
    r"(?P<LPAREN>\()"
    r"|(?P<RPAREN>\))"
    r"|(?P<SLASH>/)"
    r"|(?P<IDENT>[A-Za-z0-9][A-Za-z0-9.-]*\+?)(?![A-Za-z0-9.+-])"
    r")"
)

_MIT_PERMISSION_AND_WARRANTY = "\n".join([
    "Permission is hereby granted, free of charge, to any person obtaining a copy",
    "of this software and associated documentation files (the \"Software\"), to deal",
    "in the Software without restriction, including without limitation the rights",
    "to use, copy, modify, merge, publish, distribute, sublicense, and/or sell",
    "copies of the Software, and to permit persons to whom the Software is",
    "furnished to do so, subject to the following conditions:",
    "",
    "The above copyright notice and this permission notice shall be included in all",
    "copies or substantial portions of the Software.",
    "",
    "THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR",
    "IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,",
    "FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE",
    "AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER",
    "LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,",
    "OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE",
    "SOFTWARE.",
])


class NoticeError(Exception):
    """Raised on any fail-closed validation, metadata, license, or I/O error."""


def _require_single_line_str(value, field_name, context):
    if not isinstance(value, str) or not value.strip():
        raise NoticeError(f"{context}: missing or empty string field {field_name!r}")
    if "\r" in value or "\n" in value or "\x00" in value:
        raise NoticeError(
            f"{context}: field {field_name!r} contains forbidden line break or NUL byte"
        )
    return value


def _optional_single_line_str(value, field_name, context):
    if value is None:
        return None
    if not isinstance(value, str):
        raise NoticeError(f"{context}: field {field_name!r} must be a string or null")
    if "\r" in value or "\n" in value or "\x00" in value:
        raise NoticeError(
            f"{context}: field {field_name!r} contains forbidden line break or NUL byte"
        )
    cleaned = value.strip()
    return cleaned if cleaned else None


def _tokenize_spdx(expr):
    if not isinstance(expr, str):
        raise NoticeError("SPDX license expression must be a string")
    for ch in expr:
        if ch not in (" ", "\t") and (ord(ch) < 0x20 or ord(ch) == 0x7F):
            raise NoticeError(f"invalid control character in SPDX expression: {expr!r}")

    tokens = []
    pos = 0
    length = len(expr)
    while pos < length:
        while pos < length and expr[pos] in (" ", "\t"):
            pos += 1
        if pos >= length:
            break
        match = _SPDX_TOKEN_RE.match(expr, pos)
        if match is None:
            raise NoticeError(
                f"unexpected token in SPDX expression {expr!r} at offset {pos}"
            )
        pos = match.end()
        if match.group("LPAREN") is not None:
            tokens.append(("LPAREN", "("))
        elif match.group("RPAREN") is not None:
            tokens.append(("RPAREN", ")"))
        elif match.group("SLASH") is not None:
            tokens.append(("OR", "/"))
        else:
            ident = match.group("IDENT")
            if ident == "AND":
                tokens.append(("AND", "AND"))
            elif ident == "OR":
                tokens.append(("OR", "OR"))
            elif ident == "WITH":
                tokens.append(("WITH", "WITH"))
            elif ident in ("AND+", "OR+", "WITH+"):
                raise NoticeError(
                    f"invalid operator token {ident!r} in SPDX expression: {expr!r}"
                )
            else:
                tokens.append(("ID", ident))

    if not tokens:
        raise NoticeError("empty SPDX license expression")
    tokens.append(("EOF", ""))
    return tokens


class _SpdxParser:
    """Recursive-descent parser for SPDX license expressions.

    Precedence (highest to lowest):
      1. Parentheses and `ID [WITH ID]` atoms
      2. Binary `AND`
      3. Binary `OR` (including legacy `/` normalized to `OR`)
    """

    def __init__(self, raw, tokens):
        self.raw = raw
        self.tokens = tokens
        self.index = 0

    def _peek(self):
        return self.tokens[self.index]

    def _advance(self):
        tok = self.tokens[self.index]
        if tok[0] != "EOF":
            self.index += 1
        return tok

    def parse(self):
        ast = self._parse_or(0)
        kind, val = self._peek()
        if kind != "EOF":
            raise NoticeError(
                f"unexpected trailing token {val or kind!r} in SPDX expression: {self.raw!r}"
            )
        return ast

    def _parse_or(self, depth):
        node = self._parse_and(depth)
        while self._peek()[0] == "OR":
            self._advance()
            rhs = self._parse_and(depth)
            node = ("OR", node, rhs)
        return node

    def _parse_and(self, depth):
        node = self._parse_primary(depth)
        while self._peek()[0] == "AND":
            self._advance()
            rhs = self._parse_primary(depth)
            node = ("AND", node, rhs)
        return node

    def _parse_primary(self, depth):
        if depth > MAX_SPDX_DEPTH:
            raise NoticeError(
                f"SPDX expression exceeds maximum nesting depth ({MAX_SPDX_DEPTH}): {self.raw!r}"
            )
        kind, val = self._peek()
        if kind == "LPAREN":
            self._advance()
            inner = self._parse_or(depth + 1)
            if self._peek()[0] != "RPAREN":
                raise NoticeError(f"unmatched '(' in SPDX expression: {self.raw!r}")
            self._advance()
            return inner
        if kind == "ID":
            self._advance()
            if self._peek()[0] == "WITH":
                self._advance()
                exc_kind, exc_val = self._peek()
                if exc_kind != "ID" or exc_val.endswith("+"):
                    raise NoticeError(
                        f"invalid exception identifier after WITH in SPDX expression: {self.raw!r}"
                    )
                self._advance()
                return ("ATOM", f"{val} WITH {exc_val}")
            return ("ATOM", val)
        raise NoticeError(
            f"unexpected token {val or kind!r} in SPDX expression: {self.raw!r}"
        )


def parse_spdx(expr):
    """Parse an SPDX license expression into a tuple AST, failing closed on any error."""
    tokens = _tokenize_spdx(expr)
    return _SpdxParser(expr, tokens).parse()


def eval_spdx(ast, allowed_ids):
    """Evaluate a parsed SPDX AST against `allowed_ids`."""
    op = ast[0]
    if op == "ATOM":
        return ast[1] in allowed_ids
    if op == "AND":
        return eval_spdx(ast[1], allowed_ids) and eval_spdx(ast[2], allowed_ids)
    if op == "OR":
        return eval_spdx(ast[1], allowed_ids) or eval_spdx(ast[2], allowed_ids)
    raise NoticeError(f"internal error: unknown SPDX AST operator {op!r}")


def load_metadata(target, manifest_path=None, metadata_json=None):
    """Load Cargo metadata JSON from `--metadata-json` or by running `cargo metadata`."""
    if metadata_json is not None:
        path = Path(metadata_json)
        try:
            raw_bytes = path.read_bytes()
        except OSError as exc:
            raise NoticeError(f"failed to read metadata JSON {path}: {exc}") from exc
        try:
            text = raw_bytes.decode("utf-8-sig")
        except UnicodeDecodeError as exc:
            raise NoticeError(f"metadata JSON {path} is not valid UTF-8: {exc}") from exc
        try:
            data = json.loads(text)
        except json.JSONDecodeError as exc:
            raise NoticeError(f"failed to parse metadata JSON {path}: {exc}") from exc
        return data

    cmd = [
        "cargo",
        "metadata",
        "--locked",
        "--filter-platform",
        target,
        "--format-version",
        "1",
    ]
    if manifest_path is not None:
        cmd.extend(["--manifest-path", manifest_path])

    try:
        proc = subprocess.run(cmd, capture_output=True, check=False)
    except OSError as exc:
        raise NoticeError(f"failed to execute {' '.join(cmd)}: {exc}") from exc

    if proc.returncode != 0:
        stderr_text = proc.stderr.decode("utf-8", errors="replace").strip()
        detail = f": {stderr_text}" if stderr_text else ""
        raise NoticeError(
            f"cargo metadata exited with status {proc.returncode}{detail}"
        )

    try:
        stdout_text = proc.stdout.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise NoticeError(f"cargo metadata stdout is not valid UTF-8: {exc}") from exc

    try:
        return json.loads(stdout_text)
    except json.JSONDecodeError as exc:
        raise NoticeError(f"failed to parse cargo metadata JSON: {exc}") from exc


def is_proc_macro_only(pkg):
    """Return True iff `pkg` defines at least one proc-macro target and zero linked library targets."""
    pkg_id = pkg.get("id", "<unknown>")
    targets = pkg.get("targets")
    if not isinstance(targets, list):
        raise NoticeError(f"package {pkg_id!r} has missing or invalid 'targets' list")
    has_proc_macro = False
    has_linked_lib = False
    for target in targets:
        if not isinstance(target, dict):
            raise NoticeError(f"package {pkg_id!r} has non-object entry in 'targets'")
        kinds = target.get("kind")
        if not isinstance(kinds, list) or not all(isinstance(k, str) for k in kinds):
            raise NoticeError(
                f"package {pkg_id!r} has missing or invalid target 'kind' list"
            )
        if "proc-macro" in kinds:
            has_proc_macro = True
        if any(k in LINKED_LIB_KINDS for k in kinds):
            has_linked_lib = True
    return has_proc_macro and not has_linked_lib


def collect_runtime_packages(metadata, target):
    """Traverse normal non-proc-macro-only edges from `resolve.root` and return sorted packages."""
    if not isinstance(metadata, dict):
        raise NoticeError("metadata JSON top-level value must be an object")

    packages = metadata.get("packages")
    if not isinstance(packages, list):
        raise NoticeError("metadata JSON missing or invalid 'packages' list")

    resolve = metadata.get("resolve")
    if not isinstance(resolve, dict):
        raise NoticeError("metadata JSON missing or invalid 'resolve' object")

    root_id = resolve.get("root")
    if not isinstance(root_id, str) or not root_id:
        raise NoticeError("metadata JSON missing or invalid 'resolve.root' string")

    nodes = resolve.get("nodes")
    if not isinstance(nodes, list):
        raise NoticeError("metadata JSON missing or invalid 'resolve.nodes' list")

    pkg_by_id = {}
    for pkg in packages:
        if not isinstance(pkg, dict):
            raise NoticeError("metadata JSON 'packages' contains a non-object entry")
        pkg_id = pkg.get("id")
        if not isinstance(pkg_id, str) or not pkg_id:
            raise NoticeError("metadata JSON package has missing or invalid 'id'")
        if pkg_id in pkg_by_id:
            raise NoticeError(f"metadata JSON contains duplicate package id: {pkg_id!r}")
        pkg_by_id[pkg_id] = pkg

    node_by_id = {}
    for node in nodes:
        if not isinstance(node, dict):
            raise NoticeError("metadata JSON 'resolve.nodes' contains a non-object entry")
        node_id = node.get("id")
        if not isinstance(node_id, str) or not node_id:
            raise NoticeError("metadata JSON resolve node has missing or invalid 'id'")
        if node_id in node_by_id:
            raise NoticeError(
                f"metadata JSON contains duplicate resolve node id: {node_id!r}"
            )
        node_by_id[node_id] = node

    if root_id not in pkg_by_id:
        raise NoticeError(f"resolve.root {root_id!r} not found in metadata 'packages'")
    if root_id not in node_by_id:
        raise NoticeError(f"resolve.root {root_id!r} not found in metadata 'resolve.nodes'")

    worklist = [root_id]
    work_idx = 0
    expanded = {root_id}
    runtime_ids = set()

    while work_idx < len(worklist):
        current_id = worklist[work_idx]
        work_idx += 1
        node = node_by_id[current_id]
        deps = node.get("deps")
        if not isinstance(deps, list):
            raise NoticeError(
                f"resolve node {current_id!r} has missing or invalid 'deps' list"
            )
        for dep in deps:
            if not isinstance(dep, dict):
                raise NoticeError(
                    f"resolve node {current_id!r} has non-object entry in 'deps'"
                )
            dep_id = dep.get("pkg")
            if not isinstance(dep_id, str) or not dep_id:
                raise NoticeError(
                    f"resolve node {current_id!r} has dep with missing or invalid 'pkg'"
                )
            if "dep_kinds" in dep:
                dep_kinds = dep["dep_kinds"]
                if not isinstance(dep_kinds, list):
                    raise NoticeError(
                        f"resolve node {current_id!r} dep {dep_id!r} has invalid 'dep_kinds'"
                    )
            else:
                dep_kinds = []

            has_normal_kind = False
            for entry in dep_kinds:
                if not isinstance(entry, dict):
                    raise NoticeError(
                        f"resolve node {current_id!r} dep {dep_id!r} has non-object dep_kind entry"
                    )
                kind = entry.get("kind")
                if kind is None:
                    has_normal_kind = True
                elif kind not in ("dev", "build"):
                    raise NoticeError(
                        f"resolve node {current_id!r} dep {dep_id!r} has unsupported dep kind {kind!r}"
                    )

            if not has_normal_kind:
                continue
            if dep_id == root_id:
                continue

            dep_pkg = pkg_by_id.get(dep_id)
            if dep_pkg is None:
                raise NoticeError(
                    f"dependency {dep_id!r} referenced by {current_id!r} not found in 'packages'"
                )
            if is_proc_macro_only(dep_pkg):
                continue
            if dep_id not in node_by_id:
                raise NoticeError(
                    f"dependency {dep_id!r} referenced by {current_id!r} not found in 'resolve.nodes'"
                )

            if dep_id not in runtime_ids:
                runtime_ids.add(dep_id)
                if dep_id not in expanded:
                    expanded.add(dep_id)
                    worklist.append(dep_id)

    if not runtime_ids:
        raise NoticeError(
            f"zero linked third-party runtime packages discovered for target {target!r}"
        )

    runtime_pkgs = []
    for pkg_id in runtime_ids:
        pkg = pkg_by_id[pkg_id]
        name = _require_single_line_str(pkg.get("name"), "name", f"package {pkg_id!r}")
        version = _require_single_line_str(
            pkg.get("version"), "version", f"package {pkg_id!r}"
        )
        runtime_pkgs.append((name, version, pkg_id, pkg))

    runtime_pkgs.sort(key=lambda item: (item[0], item[1], item[2]))
    return [item[3] for item in runtime_pkgs]


def _read_regular_file_bytes(path):
    if hasattr(os, "O_NOFOLLOW"):
        flags = os.O_RDONLY | os.O_NOFOLLOW
        try:
            fd = os.open(os.fspath(path), flags)
        except OSError as exc:
            raise NoticeError(f"failed to open {path}: {exc}") from exc
        try:
            handle = os.fdopen(fd, "rb")
        except OSError as exc:
            os.close(fd)
            raise NoticeError(f"failed to wrap file descriptor for {path}: {exc}") from exc
        try:
            with handle:
                return handle.read()
        except OSError as exc:
            raise NoticeError(f"failed to read {path}: {exc}") from exc

    try:
        with path.open("rb") as handle:
            return handle.read()
    except OSError as exc:
        raise NoticeError(f"failed to read {path}: {exc}") from exc


def _read_normalized_text(path):
    raw_bytes = _read_regular_file_bytes(path)
    try:
        text = raw_bytes.decode("utf-8-sig")
    except UnicodeDecodeError as exc:
        raise NoticeError(f"file {path} is not valid UTF-8: {exc}") from exc
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    lines = text.split("\n")
    while lines and lines[-1].strip() == "":
        lines.pop()
    if not lines:
        return ""
    return "\n".join(lines) + "\n"


def _capture_crate_record(pkg):
    pkg_id = pkg["id"]
    name = _require_single_line_str(pkg.get("name"), "name", f"package {pkg_id!r}")
    version = _require_single_line_str(
        pkg.get("version"), "version", f"package {pkg_id!r}"
    )
    ctx = f"crate {name} {version} ({pkg_id})"

    spdx_raw = _require_single_line_str(pkg.get("license"), "license", ctx)
    spdx = spdx_raw.strip()
    ast = parse_spdx(spdx)
    if not eval_spdx(ast, ALLOWED_SPDX_IDS):
        raise NoticeError(
            f"{ctx}: license {spdx!r} does not satisfy permitted SPDX allowlist"
        )

    repository = _optional_single_line_str(pkg.get("repository"), "repository", ctx)
    homepage = _optional_single_line_str(pkg.get("homepage"), "homepage", ctx)
    repo_url = repository or homepage or f"https://crates.io/crates/{name}"

    manifest_raw = _require_single_line_str(
        pkg.get("manifest_path"), "manifest_path", ctx
    )
    if manifest_raw.endswith(("/", "\\")):
        raise NoticeError(f"{ctx}: invalid manifest_path ending in separator: {manifest_raw!r}")
    crate_dir = Path(manifest_raw).parent
    try:
        is_crate_dir = crate_dir.is_dir()
    except OSError as exc:
        raise NoticeError(
            f"{ctx}: failed to stat crate directory {crate_dir}: {exc}"
        ) from exc
    if not is_crate_dir:
        raise NoticeError(
            f"{ctx}: crate directory does not exist or is not a directory: {crate_dir}"
        )

    try:
        with os.scandir(crate_dir) as it:
            entries = sorted(it, key=lambda e: (e.name.casefold(), e.name))
    except OSError as exc:
        raise NoticeError(f"{ctx}: failed to inspect crate directory {crate_dir}: {exc}") from exc

    license_entries = []
    notice_entries = []
    for entry in entries:
        upper = entry.name.upper()
        is_license = upper.startswith(LICENSE_FILE_PREFIXES)
        is_notice = upper.startswith(NOTICE_FILE_PREFIX)
        try:
            entry_is_symlink = entry.is_symlink()
        except OSError as exc:
            raise NoticeError(
                f"{ctx}: failed to inspect entry {entry.path}: {exc}"
            ) from exc
        if entry_is_symlink:
            if is_license or is_notice:
                raise NoticeError(
                    f"{ctx}: refusing symlink for license/notice file: {entry.path}"
                )
            continue
        try:
            entry_is_dir = entry.is_dir(follow_symlinks=False)
        except OSError as exc:
            raise NoticeError(
                f"{ctx}: failed to inspect entry {entry.path}: {exc}"
            ) from exc
        if entry_is_dir:
            continue
        if not (is_license or is_notice):
            continue
        try:
            entry_is_file = entry.is_file(follow_symlinks=False)
        except OSError as exc:
            raise NoticeError(
                f"{ctx}: failed to inspect entry {entry.path}: {exc}"
            ) from exc
        if not entry_is_file:
            raise NoticeError(
                f"{ctx}: refusing non-regular license/notice file: {entry.path}"
            )
        if "\r" in entry.name or "\n" in entry.name:
            raise NoticeError(
                f"{ctx}: license/notice filename contains line break: {entry.name!r}"
            )
        if is_license:
            license_entries.append((entry.name, Path(entry.path)))
        else:
            notice_entries.append((entry.name, Path(entry.path)))

    if not license_entries and not eval_spdx(ast, UNLICENSE_ONLY_IDS):
        raise NoticeError(
            f"{ctx}: no license file found in {crate_dir} (SPDX: {spdx!r})"
        )

    captured_files = []
    for filename, path in license_entries:
        content = _read_normalized_text(path)
        if not content:
            raise NoticeError(
                f"{ctx}: license file {path} is empty or whitespace-only"
            )
        captured_files.append((filename, content))
    for filename, path in notice_entries:
        captured_files.append((filename, _read_normalized_text(path)))

    return {
        "name": name,
        "version": version,
        "license": spdx,
        "repository": repo_url,
        "files": captured_files,
    }


def _render_runtime_libraries(target):
    parts = [
        SEPARATOR_LINE,
        "=== Statically Linked Runtime Libraries ===",
        "",
        "--- Rust Standard Library (std) ---",
        "License: MIT OR Apache-2.0",
        "Repository: https://github.com/rust-lang/rust",
        "",
        "Copyright (c) The Rust Project Developers",
        "",
        _MIT_PERMISSION_AND_WARRANTY,
        "",
        "Alternatively, the Rust Standard Library may be used under the terms of the",
        "Apache License, Version 2.0, reproduced in the bundled LICENSE file.",
    ]

    if target.endswith("-musl"):
        parts.extend([
            "",
            "--- musl libc ---",
            "License: MIT",
            "Repository: https://musl.libc.org/",
            "",
            "Copyright © 2005-2020 Rich Felker, et al.",
            "",
            _MIT_PERMISSION_AND_WARRANTY,
            "",
            "--- LLVM libunwind ---",
            "License: Apache-2.0 WITH LLVM-exception",
            "Repository: https://github.com/llvm/llvm-project",
            "",
            "LLVM libunwind is statically linked as part of Rust's musl target runtime.",
            "It is licensed under the Apache License, Version 2.0 with the LLVM Exception;",
            "see the bundled LICENSE file for the full Apache License, Version 2.0 terms.",
        ])

    return "\n".join(parts) + "\n"


def render_notices(target, crate_records):
    """Render deterministic LF-only THIRD-PARTY-NOTICES.txt content."""
    sections = [
        "\n".join([
            "Third-Party Notices for upstroke",
            f"Target: {target}",
            "",
            "This archive includes third-party Rust crates and statically linked runtime",
            "libraries. Each component's license and notice texts are reproduced below.",
        ]) + "\n"
    ]

    for record in crate_records:
        crate_lines = [
            SEPARATOR_LINE,
            f"=== {record['name']} {record['version']} ===",
            f"License: {record['license']}",
            f"Repository: {record['repository']}",
        ]
        block = "\n".join(crate_lines) + "\n"
        for filename, content in record["files"]:
            block += f"\n--- {filename} ---\n{content}"
        sections.append(block)

    sections.append(_render_runtime_libraries(target))
    rendered = "\n".join(sections)
    if "\r" in rendered:
        raise NoticeError("internal error: generated notices contain CR byte")
    return rendered


def _build_parser():
    parser = argparse.ArgumentParser(
        prog="generate-third-party-notices.py",
        description="Generate deterministic LF-only THIRD-PARTY-NOTICES.txt for a Rust target.",
        allow_abbrev=False,
    )
    parser.add_argument(
        "--target",
        required=True,
        help="Rust target triple (e.g. x86_64-unknown-linux-musl).",
    )
    parser.add_argument(
        "--output",
        required=True,
        help="Destination path for the generated THIRD-PARTY-NOTICES.txt file.",
    )
    parser.add_argument(
        "--manifest-path",
        default=None,
        help="Optional path to Cargo.toml passed to `cargo metadata`.",
    )
    parser.add_argument(
        "--metadata-json",
        default=None,
        help="Optional pre-generated `cargo metadata` JSON file (skips invoking cargo).",
    )
    return parser


def main(argv=None):
    parser = _build_parser()
    args = parser.parse_args(argv)

    try:
        if not TARGET_RE.fullmatch(args.target):
            raise NoticeError(f"invalid --target triple: {args.target!r}")
        if not args.output or not args.output.strip() or "\x00" in args.output:
            raise NoticeError("--output must be a valid non-empty path")
        if args.manifest_path is not None and (
            not args.manifest_path.strip() or "\x00" in args.manifest_path
        ):
            raise NoticeError("--manifest-path must be a valid non-empty path when provided")
        if args.metadata_json is not None and (
            not args.metadata_json.strip() or "\x00" in args.metadata_json
        ):
            raise NoticeError("--metadata-json must be a valid non-empty path when provided")

        metadata = load_metadata(
            target=args.target,
            manifest_path=args.manifest_path,
            metadata_json=args.metadata_json,
        )
        runtime_pkgs = collect_runtime_packages(metadata, args.target)
        crate_records = [_capture_crate_record(pkg) for pkg in runtime_pkgs]
        rendered = render_notices(args.target, crate_records)

        output_path = Path(args.output)
        try:
            output_path.parent.mkdir(parents=True, exist_ok=True)
            with output_path.open("w", encoding="utf-8", newline="\n") as handle:
                handle.write(rendered)
        except OSError as exc:
            raise NoticeError(
                f"failed to write notices file {output_path}: {exc}"
            ) from exc
    except NoticeError as exc:
        sys.stderr.write(f"generate-third-party-notices: {exc}\n")
        return 1

    return 0


if __name__ == "__main__":
    sys.exit(main())
