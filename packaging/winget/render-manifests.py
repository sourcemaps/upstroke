#!/usr/bin/env python3
"""Render deterministic multi-file winget 1.9.0 manifests from release metadata."""

import argparse
import os
import pathlib
import re
import sys
import tempfile

_CORE_RE = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
_PRERELEASE_ID_RE = r"(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
_SEMVER_RE = re.compile(
    rf"\A(?P<core>{_CORE_RE})(?:-(?P<prerelease>{_PRERELEASE_ID_RE}(?:\.{_PRERELEASE_ID_RE})*))?\Z",
    re.ASCII,
)
_SHA256_RE = re.compile(r"\A[0-9a-fA-F]{64}\Z", re.ASCII)

_PACKAGE_ID = "sourcemaps.upstroke"
_PUBLISHER = "sourcemaps"
_PUBLISHER_URL = "https://github.com/sourcemaps"
_REPO_URL = "https://github.com/sourcemaps/upstroke"
_SHORT_DESCRIPTION = (
    "Headless orchestration engine for AI coding agents \u2014 "
    "the conductor, not an instrument"
)
_MANIFEST_VERSION = "1.9.0"

VERSION_MANIFEST_FILENAME = f"{_PACKAGE_ID}.yaml"
LOCALE_MANIFEST_FILENAME = f"{_PACKAGE_ID}.locale.en-US.yaml"
INSTALLER_MANIFEST_FILENAME = f"{_PACKAGE_ID}.installer.yaml"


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
            "pass --allow-prerelease to render prerelease manifests"
        )
    return version


def validate_and_normalize_sha256(
    digest: str, label: str = "--sha256-windows-x64"
) -> str:
    """Validate a 64-character hex SHA-256 digest and return canonical uppercase hex."""
    if not isinstance(digest, str):
        raise ValueError(
            f"invalid SHA-256 digest for {label}: expected string, got {type(digest).__name__}"
        )
    if _SHA256_RE.fullmatch(digest) is None:
        raise ValueError(
            f"invalid SHA-256 digest for {label}: "
            f"expected 64 hex characters, got {digest!r}"
        )
    return digest.upper()


def render_manifests(
    version: str,
    sha256_windows_x64: str,
    allow_prerelease: bool = False,
) -> dict:
    """Validate inputs and render the 3 deterministic LF-only winget 1.9.0 manifests."""
    valid_version = validate_version(version, allow_prerelease=allow_prerelease)
    valid_sha256 = validate_and_normalize_sha256(
        sha256_windows_x64, "--sha256-windows-x64"
    )

    version_manifest = (
        "\n".join(
            [
                f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.{_MANIFEST_VERSION}.schema.json",
                f"PackageIdentifier: {_PACKAGE_ID}",
                f"PackageVersion: {valid_version}",
                "DefaultLocale: en-US",
                "ManifestType: version",
                f"ManifestVersion: {_MANIFEST_VERSION}",
            ]
        )
        + "\n"
    )

    locale_manifest = (
        "\n".join(
            [
                f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.{_MANIFEST_VERSION}.schema.json",
                f"PackageIdentifier: {_PACKAGE_ID}",
                f"PackageVersion: {valid_version}",
                "PackageLocale: en-US",
                f"Publisher: {_PUBLISHER}",
                f"PublisherUrl: {_PUBLISHER_URL}",
                f"PublisherSupportUrl: {_REPO_URL}/issues",
                "PackageName: upstroke",
                f"PackageUrl: {_REPO_URL}",
                "License: Apache-2.0",
                f"LicenseUrl: {_REPO_URL}/blob/v{valid_version}/LICENSE",
                f"ShortDescription: {_SHORT_DESCRIPTION}",
                "Tags:",
                "  - ai",
                "  - agents",
                "  - automation",
                "  - cli",
                "  - orchestration",
                f"ReleaseNotesUrl: {_REPO_URL}/releases/tag/v{valid_version}",
                "ManifestType: defaultLocale",
                f"ManifestVersion: {_MANIFEST_VERSION}",
            ]
        )
        + "\n"
    )

    installer_manifest = (
        "\n".join(
            [
                f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.{_MANIFEST_VERSION}.schema.json",
                f"PackageIdentifier: {_PACKAGE_ID}",
                f"PackageVersion: {valid_version}",
                "InstallerType: zip",
                "NestedInstallerType: portable",
                "NestedInstallerFiles:",
                "  - RelativeFilePath: upstroke.exe",
                "    PortableCommandAlias: upstroke",
                "Installers:",
                "  - Architecture: x64",
                f"    InstallerUrl: {_REPO_URL}/releases/download/v{valid_version}/upstroke-x86_64-pc-windows-msvc.zip",
                f"    InstallerSha256: {valid_sha256}",
                "ManifestType: installer",
                f"ManifestVersion: {_MANIFEST_VERSION}",
            ]
        )
        + "\n"
    )

    return {
        VERSION_MANIFEST_FILENAME: version_manifest,
        LOCALE_MANIFEST_FILENAME: locale_manifest,
        INSTALLER_MANIFEST_FILENAME: installer_manifest,
    }


def write_manifests(output_dir, manifests: dict) -> list:
    """Safely write rendered manifests into an empty or new output directory in UTF-8 LF."""
    if not isinstance(output_dir, (str, os.PathLike)):
        raise ValueError(
            f"invalid output directory: expected path, got {type(output_dir).__name__}"
        )
    raw_dir = os.fspath(output_dir)
    if not isinstance(raw_dir, str) or not raw_dir:
        raise ValueError("output directory path must not be empty")
    if "\x00" in raw_dir:
        raise ValueError("output directory path must not contain NUL bytes")

    if not isinstance(manifests, dict) or not manifests:
        raise ValueError("manifests must be a non-empty mapping of filename to content")

    encoded_manifests = []
    for name, content in manifests.items():
        if (
            not isinstance(name, str)
            or not name
            or name in (".", "..")
            or "/" in name
            or "\\" in name
            or os.sep in name
            or (os.altsep and os.altsep in name)
            or "\x00" in name
        ):
            raise ValueError(f"invalid manifest filename: {name!r}")
        if not isinstance(content, str):
            raise ValueError(
                f"invalid manifest content for {name!r}: expected string, got {type(content).__name__}"
            )
        if "\r" in content:
            raise ValueError(
                f"manifest content for {name!r} must use LF line endings only"
            )
        encoded_manifests.append((name, content.encode("utf-8")))

    out_path = pathlib.Path(raw_dir)
    if ".." in out_path.parts:
        raise ValueError(
            f"output directory path must not contain '..' components: {out_path}"
        )
    if out_path.is_symlink() or (
        hasattr(out_path, "is_junction") and out_path.is_junction()
    ):
        raise ValueError(f"output directory must not be a symlink: {out_path}")

    if out_path.exists():
        if not out_path.is_dir():
            raise ValueError(
                f"output directory path exists and is not a directory: {out_path}"
            )
        with os.scandir(out_path) as entries:
            if any(True for _ in entries):
                raise ValueError(f"output directory is not empty: {out_path}")

        staged = []
        written = []
        current_fd = -1
        try:
            for name, payload in encoded_manifests:
                current_fd, tmp_name = tempfile.mkstemp(
                    prefix=f".{name}.",
                    suffix=".tmp",
                    dir=str(out_path),
                )
                tmp_path = pathlib.Path(tmp_name)
                staged.append((tmp_path, out_path / name))
                with os.fdopen(current_fd, "wb") as handle:
                    current_fd = -1
                    handle.write(payload)
                    handle.flush()
                    if hasattr(os, "fchmod"):
                        os.fchmod(handle.fileno(), 0o644)
                    os.fsync(handle.fileno())

            for tmp_path, target_path in staged:
                os.replace(tmp_path, target_path)
                written.append(target_path)
        except BaseException:
            if current_fd >= 0:
                try:
                    os.close(current_fd)
                except OSError:
                    pass
            for tmp_path, _ in staged:
                try:
                    tmp_path.unlink(missing_ok=True)
                except OSError:
                    pass
            for target_path in written:
                try:
                    target_path.unlink(missing_ok=True)
                except OSError:
                    pass
            raise

        return written

    missing_parents = []
    probe = out_path.parent
    while not probe.exists() and not probe.is_symlink():
        missing_parents.append(probe)
        parent = probe.parent
        if parent == probe:
            break
        probe = parent

    created_dirs = []
    wrapper_dir = None
    stage_dir = None
    staged_files = []
    current_fd = -1
    committed = False
    open_flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0)
    try:
        for ancestor in reversed(missing_parents):
            ancestor.mkdir(exist_ok=False)
            created_dirs.append(ancestor)

        wrapper_dir = pathlib.Path(
            tempfile.mkdtemp(
                prefix=".upstroke-winget-stage-",
                dir=str(out_path.parent),
            )
        )
        stage_dir = wrapper_dir / "out"
        os.mkdir(stage_dir)

        for name, payload in encoded_manifests:
            staged_path = stage_dir / name
            current_fd = os.open(staged_path, open_flags, 0o600)
            staged_files.append(staged_path)
            with os.fdopen(current_fd, "wb") as handle:
                current_fd = -1
                handle.write(payload)
                handle.flush()
                if hasattr(os, "fchmod"):
                    os.fchmod(handle.fileno(), 0o644)
                os.fsync(handle.fileno())

        os.replace(stage_dir, out_path)
        committed = True
    except BaseException:
        if current_fd >= 0:
            try:
                os.close(current_fd)
            except OSError:
                pass
        if not committed:
            for staged_path in staged_files:
                try:
                    staged_path.unlink(missing_ok=True)
                except OSError:
                    pass
            if stage_dir is not None:
                try:
                    stage_dir.rmdir()
                except OSError:
                    pass
            if wrapper_dir is not None:
                try:
                    wrapper_dir.rmdir()
                except OSError:
                    pass
            for created in reversed(created_dirs):
                try:
                    created.rmdir()
                except OSError:
                    pass
        raise
    finally:
        if committed and wrapper_dir is not None:
            try:
                wrapper_dir.rmdir()
            except OSError:
                pass

    return [out_path / name for name, _ in encoded_manifests]


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Render deterministic multi-file winget 1.9.0 manifests.",
        allow_abbrev=False,
    )
    parser.add_argument(
        "--version",
        required=True,
        help="Strict SemVer 2.0.0 release version (X.Y.Z, or X.Y.Z-<pre> with --allow-prerelease).",
    )
    parser.add_argument(
        "--sha256-windows-x64",
        required=True,
        help="64-character hex SHA-256 for upstroke-x86_64-pc-windows-msvc.zip.",
    )
    parser.add_argument(
        "--output-dir",
        required=True,
        help="Empty or nonexistent directory into which the 3 UTF-8 LF manifests are written.",
    )
    parser.add_argument(
        "--allow-prerelease",
        action="store_true",
        help="Allow SemVer 2.0.0 prerelease versions (X.Y.Z-<prerelease>).",
    )
    return parser


def main(argv=None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)

    try:
        manifests = render_manifests(
            version=args.version,
            sha256_windows_x64=args.sha256_windows_x64,
            allow_prerelease=args.allow_prerelease,
        )
        write_manifests(args.output_dir, manifests)
    except (ValueError, OSError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
