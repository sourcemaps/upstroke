#!/usr/bin/env python3
"""Render the deterministic Homebrew Formula/upstroke.rb from release metadata."""

import argparse
import os
import pathlib
import re
import stat
import sys
import tempfile

_CORE_RE = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
_PRERELEASE_ID_RE = r"(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
_SEMVER_RE = re.compile(
    rf"\A(?P<core>{_CORE_RE})(?:-(?P<prerelease>{_PRERELEASE_ID_RE}(?:\.{_PRERELEASE_ID_RE})*))?\Z",
    re.ASCII,
)
_SHA256_RE = re.compile(r"\A[0-9a-f]{64}\Z", re.ASCII)

_REPO_URL = "https://github.com/sourcemaps/upstroke"
_FORMULA_DESC = "Headless orchestration engine for AI coding agents"


def validate_version(version: str, allow_prerelease: bool = False) -> str:
    """Validate a strict SemVer 2.0.0 version without leading 'v' or '+build'."""
    if not isinstance(version, str):
        raise ValueError(f"invalid version: expected string, got {type(version).__name__}")
    match = _SEMVER_RE.fullmatch(version)
    if match is None:
        raise ValueError(
            f"invalid version {version!r}: expected strict SemVer 2.0.0 "
            "X.Y.Z or X.Y.Z-<prerelease> with no leading 'v', no '+build' metadata, "
            "and no leading zeros on numeric identifiers"
        )
    if match.group("prerelease") is not None and not allow_prerelease:
        raise ValueError(
            f"prerelease version {version!r} is refused by default; "
            "pass --allow-prerelease to render a prerelease formula"
        )
    return version


def validate_sha256(digest: str, label: str = "sha256") -> str:
    """Validate a 64-character lowercase hexadecimal SHA-256 digest."""
    if not isinstance(digest, str):
        raise ValueError(
            f"invalid SHA-256 digest for {label}: expected string, got {type(digest).__name__}"
        )
    if _SHA256_RE.fullmatch(digest) is None:
        raise ValueError(
            f"invalid SHA-256 digest for {label}: "
            f"expected 64 lowercase hex characters, got {digest!r}"
        )
    return digest


def render_formula(
    version: str,
    sha256_darwin_arm64: str,
    sha256_darwin_x64: str,
    sha256_linux_arm64: str,
    sha256_linux_x64: str,
    allow_prerelease: bool = False,
) -> str:
    """Validate inputs and render the deterministic LF-only Ruby Homebrew formula."""
    valid_version = validate_version(version, allow_prerelease=allow_prerelease)
    darwin_arm64 = validate_sha256(sha256_darwin_arm64, "--sha256-darwin-arm64")
    darwin_x64 = validate_sha256(sha256_darwin_x64, "--sha256-darwin-x64")
    linux_arm64 = validate_sha256(sha256_linux_arm64, "--sha256-linux-arm64")
    linux_x64 = validate_sha256(sha256_linux_x64, "--sha256-linux-x64")

    release_base = f"{_REPO_URL}/releases/download/v{valid_version}"
    lines = [
        "class Upstroke < Formula",
        f'  desc "{_FORMULA_DESC}"',
        f'  homepage "{_REPO_URL}"',
        f'  version "{valid_version}"',
        '  license "Apache-2.0"',
        "",
        "  on_macos do",
        "    on_arm do",
        f'      url "{release_base}/upstroke-aarch64-apple-darwin.tar.gz"',
        f'      sha256 "{darwin_arm64}"',
        "    end",
        "",
        "    on_intel do",
        f'      url "{release_base}/upstroke-x86_64-apple-darwin.tar.gz"',
        f'      sha256 "{darwin_x64}"',
        "    end",
        "  end",
        "",
        "  on_linux do",
        "    on_arm do",
        f'      url "{release_base}/upstroke-aarch64-unknown-linux-musl.tar.gz"',
        f'      sha256 "{linux_arm64}"',
        "    end",
        "",
        "    on_intel do",
        f'      url "{release_base}/upstroke-x86_64-unknown-linux-musl.tar.gz"',
        f'      sha256 "{linux_x64}"',
        "    end",
        "  end",
        "",
        "  def install",
        '    bin.install "upstroke"',
        '    doc.install "LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.txt"',
        "  end",
        "",
        "  test do",
        '    assert_match version.to_s, shell_output("#{bin}/upstroke --version")',
        "  end",
        "end",
    ]
    return "\n".join(lines) + "\n"


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Render the deterministic Homebrew Formula/upstroke.rb.",
        allow_abbrev=False,
    )
    parser.add_argument(
        "--version",
        required=True,
        help="Strict SemVer 2.0.0 release version (X.Y.Z, or X.Y.Z-<pre> with --allow-prerelease).",
    )
    parser.add_argument(
        "--sha256-darwin-arm64",
        required=True,
        help="64-character lowercase hex SHA-256 for upstroke-aarch64-apple-darwin.tar.gz.",
    )
    parser.add_argument(
        "--sha256-darwin-x64",
        required=True,
        help="64-character lowercase hex SHA-256 for upstroke-x86_64-apple-darwin.tar.gz.",
    )
    parser.add_argument(
        "--sha256-linux-arm64",
        required=True,
        help="64-character lowercase hex SHA-256 for upstroke-aarch64-unknown-linux-musl.tar.gz.",
    )
    parser.add_argument(
        "--sha256-linux-x64",
        required=True,
        help="64-character lowercase hex SHA-256 for upstroke-x86_64-unknown-linux-musl.tar.gz.",
    )
    parser.add_argument(
        "--allow-prerelease",
        action="store_true",
        help="Allow SemVer 2.0.0 prerelease versions (X.Y.Z-<prerelease>).",
    )
    parser.add_argument(
        "--output",
        default=None,
        help="Write rendered UTF-8 LF formula atomically to this file instead of stdout.",
    )
    return parser


def _write_atomic_utf8_lf(output_arg: str, content: str) -> None:
    if not output_arg:
        raise ValueError("output path must not be empty")
    if output_arg.endswith("/") or output_arg.endswith(os.sep) or (
        os.altsep and output_arg.endswith(os.altsep)
    ):
        raise ValueError(f"output path must be a file path, not a directory: {output_arg!r}")

    output_path = pathlib.Path(output_arg)
    parent = output_path.parent
    if not parent.is_dir():
        raise FileNotFoundError(f"output parent directory does not exist: {parent}")
    if hasattr(output_path, "is_junction") and output_path.is_junction():
        raise ValueError(f"output path must not be a symlink: {output_path}")
    try:
        st = os.lstat(output_path)
    except FileNotFoundError:
        st = None
    if st is not None:
        if stat.S_ISLNK(st.st_mode):
            raise ValueError(f"output path must not be a symlink: {output_path}")
        if stat.S_ISDIR(st.st_mode):
            raise IsADirectoryError(f"output path is a directory: {output_path}")
        if not stat.S_ISREG(st.st_mode):
            raise ValueError(
                f"output path exists and is not a regular file: {output_path}"
            )

    payload = content.encode("utf-8")
    fd, tmp_name = tempfile.mkstemp(
        prefix=f".{output_path.name}.",
        suffix=".tmp",
        dir=str(parent),
    )
    tmp_path = pathlib.Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as handle:
            fd = -1
            handle.write(payload)
            handle.flush()
            if hasattr(os, "fchmod"):
                os.fchmod(handle.fileno(), 0o644)
            os.fsync(handle.fileno())
        os.replace(tmp_path, output_path)
    except BaseException:
        if fd >= 0:
            try:
                os.close(fd)
            except OSError:
                pass
        try:
            tmp_path.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def main(argv=None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)

    try:
        formula = render_formula(
            version=args.version,
            sha256_darwin_arm64=args.sha256_darwin_arm64,
            sha256_darwin_x64=args.sha256_darwin_x64,
            sha256_linux_arm64=args.sha256_linux_arm64,
            sha256_linux_x64=args.sha256_linux_x64,
            allow_prerelease=args.allow_prerelease,
        )
        if args.output is not None:
            _write_atomic_utf8_lf(args.output, formula)
        elif hasattr(sys.stdout, "buffer") and sys.stdout.buffer is not None:
            sys.stdout.flush()
            sys.stdout.buffer.write(formula.encode("utf-8"))
            sys.stdout.buffer.flush()
        else:
            sys.stdout.write(formula)
    except (ValueError, OSError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
