#!/usr/bin/env python3
"""Offline unit tests for packaging/winget/render-manifests.py."""

import importlib.util
import os
import pathlib
import stat
import subprocess
import sys
import tempfile
import unittest
import unittest.mock

RENDERER_PATH = pathlib.Path(__file__).resolve().parent / "render-manifests.py"

DIGEST_LOWER = "0123456789abcdef" * 4
DIGEST_MIXED = "0123456789aBcDeF" * 4
DIGEST_UPPER = "0123456789ABCDEF" * 4

EXPECTED_FILENAMES = (
    "sourcemaps.upstroke.yaml",
    "sourcemaps.upstroke.locale.en-US.yaml",
    "sourcemaps.upstroke.installer.yaml",
)

GOLDEN_VERSION_0_2_0 = (
    "# yaml-language-server: $schema=https://aka.ms/winget-manifest.version.1.9.0.schema.json\n"
    "PackageIdentifier: sourcemaps.upstroke\n"
    "PackageVersion: 0.2.0\n"
    "DefaultLocale: en-US\n"
    "ManifestType: version\n"
    "ManifestVersion: 1.9.0\n"
)

GOLDEN_LOCALE_0_2_0 = (
    "# yaml-language-server: $schema=https://aka.ms/winget-manifest.defaultLocale.1.9.0.schema.json\n"
    "PackageIdentifier: sourcemaps.upstroke\n"
    "PackageVersion: 0.2.0\n"
    "PackageLocale: en-US\n"
    "Publisher: sourcemaps\n"
    "PublisherUrl: https://github.com/sourcemaps\n"
    "PublisherSupportUrl: https://github.com/sourcemaps/upstroke/issues\n"
    "PackageName: upstroke\n"
    "PackageUrl: https://github.com/sourcemaps/upstroke\n"
    "License: Apache-2.0\n"
    "LicenseUrl: https://github.com/sourcemaps/upstroke/blob/v0.2.0/LICENSE\n"
    "ShortDescription: Headless orchestration engine for AI coding agents \u2014 the conductor, not an instrument\n"
    "Tags:\n"
    "  - ai\n"
    "  - agents\n"
    "  - automation\n"
    "  - cli\n"
    "  - orchestration\n"
    "ReleaseNotesUrl: https://github.com/sourcemaps/upstroke/releases/tag/v0.2.0\n"
    "ManifestType: defaultLocale\n"
    "ManifestVersion: 1.9.0\n"
)

GOLDEN_INSTALLER_0_2_0 = (
    "# yaml-language-server: $schema=https://aka.ms/winget-manifest.installer.1.9.0.schema.json\n"
    "PackageIdentifier: sourcemaps.upstroke\n"
    "PackageVersion: 0.2.0\n"
    "InstallerType: zip\n"
    "NestedInstallerType: portable\n"
    "NestedInstallerFiles:\n"
    "  - RelativeFilePath: upstroke.exe\n"
    "    PortableCommandAlias: upstroke\n"
    "Installers:\n"
    "  - Architecture: x64\n"
    "    InstallerUrl: https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-x86_64-pc-windows-msvc.zip\n"
    f"    InstallerSha256: {DIGEST_UPPER}\n"
    "ManifestType: installer\n"
    "ManifestVersion: 1.9.0\n"
)

GOLDEN_MANIFESTS_0_2_0 = {
    "sourcemaps.upstroke.yaml": GOLDEN_VERSION_0_2_0,
    "sourcemaps.upstroke.locale.en-US.yaml": GOLDEN_LOCALE_0_2_0,
    "sourcemaps.upstroke.installer.yaml": GOLDEN_INSTALLER_0_2_0,
}


def _load_renderer():
    spec = importlib.util.spec_from_file_location("render_manifests", RENDERER_PATH)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"failed to load module spec from {RENDERER_PATH}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


renderer = _load_renderer()


def _base_cli_args(
    output_dir,
    version: str = "0.2.0",
    sha256_windows_x64: str = DIGEST_LOWER,
) -> list:
    return [
        "--version",
        version,
        "--sha256-windows-x64",
        sha256_windows_x64,
        "--output-dir",
        str(output_dir),
    ]


def _run_cli(args: list) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(RENDERER_PATH), *args],
        capture_output=True,
        check=False,
    )


class TestRenderManifests(unittest.TestCase):
    def test_golden_manifests_exact_output(self) -> None:
        rendered = renderer.render_manifests(
            version="0.2.0",
            sha256_windows_x64=DIGEST_LOWER,
        )
        self.assertEqual(tuple(rendered.keys()), EXPECTED_FILENAMES)
        for filename, expected in GOLDEN_MANIFESTS_0_2_0.items():
            with self.subTest(source="api", filename=filename):
                actual = rendered[filename]
                self.assertNotIn("\r", actual)
                self.assertTrue(actual.endswith("\n"))
                self.assertFalse(actual.endswith("\n\n"))
                self.assertEqual(actual.encode("utf-8"), expected.encode("utf-8"))

        with tempfile.TemporaryDirectory() as tmpdir:
            out_dir = pathlib.Path(tmpdir) / "manifests"
            proc = _run_cli(_base_cli_args(out_dir))
            self.assertEqual(
                proc.returncode,
                0,
                proc.stderr.decode("utf-8", "replace"),
            )
            self.assertEqual(proc.stdout, b"")
            self.assertEqual(proc.stderr, b"")
            self.assertEqual(
                sorted(p.name for p in out_dir.iterdir()),
                sorted(EXPECTED_FILENAMES),
            )
            for filename, expected in GOLDEN_MANIFESTS_0_2_0.items():
                with self.subTest(source="cli", filename=filename):
                    raw = (out_dir / filename).read_bytes()
                    self.assertNotIn(b"\r", raw)
                    self.assertTrue(raw.endswith(b"\n"))
                    self.assertFalse(raw.endswith(b"\n\n"))
                    self.assertEqual(raw, expected.encode("utf-8"))

    def test_sha256_normalized_to_uppercase_and_invalid_rejected(self) -> None:
        for kind, raw_digest in [
            ("lowercase", DIGEST_LOWER),
            ("mixed-case", DIGEST_MIXED),
            ("uppercase", DIGEST_UPPER),
        ]:
            with self.subTest(valid_kind=kind):
                self.assertEqual(
                    renderer.validate_and_normalize_sha256(raw_digest),
                    DIGEST_UPPER,
                )
                rendered = renderer.render_manifests(
                    version="0.2.0",
                    sha256_windows_x64=raw_digest,
                )
                installer = rendered["sourcemaps.upstroke.installer.yaml"]
                self.assertIn(f"    InstallerSha256: {DIGEST_UPPER}\n", installer)
                self.assertNotIn(DIGEST_LOWER, installer)

                with tempfile.TemporaryDirectory() as tmpdir:
                    out_dir = pathlib.Path(tmpdir) / "out"
                    proc = _run_cli(
                        _base_cli_args(out_dir, sha256_windows_x64=raw_digest)
                    )
                    self.assertEqual(
                        proc.returncode,
                        0,
                        proc.stderr.decode("utf-8", "replace"),
                    )
                    self.assertEqual(
                        (out_dir / "sourcemaps.upstroke.installer.yaml").read_bytes(),
                        GOLDEN_INSTALLER_0_2_0.encode("utf-8"),
                    )

        bad_digests = [
            ("63-hex", "a" * 63),
            ("65-hex", "a" * 65),
            ("non-hex-lower", "g" + "a" * 63),
            ("non-hex-upper", "G" + "A" * 63),
            ("sha256-prefix", "sha256:" + "a" * 64),
            ("sha256-prefix-64-len", "sha256:" + "a" * 57),
            ("leading-space", " " + "a" * 64),
            ("trailing-space", "a" * 64 + " "),
            ("trailing-newline", "a" * 64 + "\n"),
            ("interior-whitespace", "a" * 31 + " " + "a" * 32),
            ("empty", ""),
        ]
        for kind, bad_digest in bad_digests:
            with self.subTest(invalid_kind=kind):
                with self.assertRaises(ValueError):
                    renderer.validate_and_normalize_sha256(bad_digest)
                with self.assertRaises(ValueError):
                    renderer.render_manifests("0.2.0", bad_digest)

                with tempfile.TemporaryDirectory() as tmpdir:
                    out_dir = pathlib.Path(tmpdir) / "should-not-be-created"
                    proc = _run_cli(
                        _base_cli_args(out_dir, sha256_windows_x64=bad_digest)
                    )
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertEqual(proc.stdout, b"")
                    self.assertNotEqual(proc.stderr, b"")
                    self.assertFalse(out_dir.exists())

    def test_prerelease_refused_by_default_and_allowed_with_flag(self) -> None:
        with self.assertRaises(ValueError):
            renderer.validate_version("0.2.0-rc.1")
        with self.assertRaises(ValueError):
            renderer.render_manifests("0.2.0-rc.1", DIGEST_LOWER)

        with tempfile.TemporaryDirectory() as tmpdir:
            out_dir = pathlib.Path(tmpdir) / "refused"
            refused = _run_cli(_base_cli_args(out_dir, version="0.2.0-rc.1"))
            self.assertNotEqual(refused.returncode, 0)
            self.assertEqual(refused.stdout, b"")
            self.assertIn(b"prerelease", refused.stderr.lower())
            self.assertFalse(out_dir.exists())

        self.assertEqual(
            renderer.validate_version("0.2.0-rc.1", allow_prerelease=True),
            "0.2.0-rc.1",
        )
        rendered = renderer.render_manifests(
            version="0.2.0-rc.1",
            sha256_windows_x64=DIGEST_LOWER,
            allow_prerelease=True,
        )
        self.assertIn(
            "PackageVersion: 0.2.0-rc.1\n",
            rendered["sourcemaps.upstroke.yaml"],
        )
        self.assertIn(
            "LicenseUrl: https://github.com/sourcemaps/upstroke/blob/v0.2.0-rc.1/LICENSE\n",
            rendered["sourcemaps.upstroke.locale.en-US.yaml"],
        )
        self.assertIn(
            "ReleaseNotesUrl: https://github.com/sourcemaps/upstroke/releases/tag/v0.2.0-rc.1\n",
            rendered["sourcemaps.upstroke.locale.en-US.yaml"],
        )
        self.assertIn(
            "    InstallerUrl: https://github.com/sourcemaps/upstroke/releases/download/v0.2.0-rc.1/upstroke-x86_64-pc-windows-msvc.zip\n",
            rendered["sourcemaps.upstroke.installer.yaml"],
        )

        with tempfile.TemporaryDirectory() as tmpdir:
            out_dir = pathlib.Path(tmpdir) / "allowed"
            allowed = _run_cli(
                [*_base_cli_args(out_dir, version="0.2.0-rc.1"), "--allow-prerelease"]
            )
            self.assertEqual(
                allowed.returncode,
                0,
                allowed.stderr.decode("utf-8", "replace"),
            )
            self.assertEqual(allowed.stdout, b"")
            self.assertEqual(allowed.stderr, b"")
            for filename, expected_text in rendered.items():
                self.assertEqual(
                    (out_dir / filename).read_bytes(),
                    expected_text.encode("utf-8"),
                )

    def test_malformed_and_yaml_injection_versions_refused(self) -> None:
        bad_versions = [
            "",
            "v0.2.0",
            "01.2.0",
            "0.02.0",
            "0.2",
            "0.2.0+meta",
            "0.2.0-rc.1+meta",
            "0.2.0-",
            "0.2.0-.1",
            "0.2.0-01",
            "0.2.0-rc.01",
            "0.2.0\nEvil: true",
            "0.2.0: bad",
            "0.2.0 # comment",
            '0.2.0"quoted"',
            "0.2.0'quoted'",
            " 0.2.0 ",
            "0.2.0\n",
            "0.2.0\r\n",
            "0.2.0\x07",
        ]
        with self.assertRaises(ValueError):
            renderer.validate_version("0.2.0\x00", allow_prerelease=True)

        for bad in bad_versions:
            with self.subTest(version=bad):
                with self.assertRaises(ValueError):
                    renderer.validate_version(bad, allow_prerelease=False)
                with self.assertRaises(ValueError):
                    renderer.validate_version(bad, allow_prerelease=True)

                with tempfile.TemporaryDirectory() as tmpdir:
                    out_dir = pathlib.Path(tmpdir) / "must-not-exist"
                    proc = _run_cli(
                        [*_base_cli_args(out_dir, version=bad), "--allow-prerelease"]
                    )
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertEqual(proc.stdout, b"")
                    self.assertFalse(out_dir.exists())

    def test_refuses_non_empty_or_file_output_dir(self) -> None:
        manifests = renderer.render_manifests("0.2.0", DIGEST_LOWER)

        # Empty output-dir path is refused cleanly.
        with self.assertRaises(ValueError):
            renderer.write_manifests("", manifests)
        empty_arg_proc = _run_cli(_base_cli_args(""))
        self.assertNotEqual(empty_arg_proc.returncode, 0)
        self.assertEqual(empty_arg_proc.stdout, b"")

        # Existing regular file is refused without modifying it.
        with tempfile.TemporaryDirectory() as tmpdir:
            existing_file = pathlib.Path(tmpdir) / "existing-file"
            sentinel = b"do not touch\n"
            existing_file.write_bytes(sentinel)

            with self.assertRaises(ValueError):
                renderer.write_manifests(existing_file, manifests)
            self.assertEqual(existing_file.read_bytes(), sentinel)

            proc = _run_cli(_base_cli_args(existing_file))
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(proc.stdout, b"")
            self.assertEqual(existing_file.read_bytes(), sentinel)

        # Existing non-empty directory (regular file or dotfile) is refused untouched.
        for stale_name in ("stale.yaml", ".hidden-stale"):
            with self.subTest(stale_entry=stale_name):
                with tempfile.TemporaryDirectory() as tmpdir:
                    non_empty = pathlib.Path(tmpdir) / "non-empty"
                    non_empty.mkdir()
                    stale_file = non_empty / stale_name
                    sentinel = b"stale manifest\n"
                    stale_file.write_bytes(sentinel)

                    with self.assertRaises(ValueError):
                        renderer.write_manifests(non_empty, manifests)
                    self.assertEqual(
                        [p.name for p in non_empty.iterdir()],
                        [stale_name],
                    )
                    self.assertEqual(stale_file.read_bytes(), sentinel)

                    proc = _run_cli(_base_cli_args(non_empty))
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertEqual(proc.stdout, b"")
                    self.assertEqual(
                        [p.name for p in non_empty.iterdir()],
                        [stale_name],
                    )
                    self.assertEqual(stale_file.read_bytes(), sentinel)

        # Symlink output paths (dir symlink, file symlink, dangling symlink) are refused.
        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            real_empty = root / "real-empty"
            real_empty.mkdir()
            real_file = root / "real-file"
            real_file.write_bytes(b"real\n")

            dir_link = root / "dir-link"
            file_link = root / "file-link"
            dangling_link = root / "dangling-link"
            symlinks_supported = True
            try:
                dir_link.symlink_to(real_empty, target_is_directory=True)
                file_link.symlink_to(real_file)
                dangling_link.symlink_to(root / "missing-target")
            except OSError:
                symlinks_supported = False

            if symlinks_supported:
                for label, link_arg in [
                    ("dir-link", str(dir_link)),
                    ("dir-link-trailing-sep", str(dir_link) + os.sep),
                    ("file-link", str(file_link)),
                    ("dangling-link", str(dangling_link)),
                ]:
                    with self.subTest(symlink=label):
                        with self.assertRaises(ValueError):
                            renderer.write_manifests(link_arg, manifests)
                        proc = _run_cli(_base_cli_args(link_arg))
                        self.assertNotEqual(proc.returncode, 0)
                        self.assertEqual(proc.stdout, b"")
                self.assertEqual(list(real_empty.iterdir()), [])
                self.assertEqual(real_file.read_bytes(), b"real\n")
                self.assertFalse((root / "missing-target").exists())

        # Strict CLI rejects unknown flags, stray positionals, and abbreviated flags without creating output dir.
        with tempfile.TemporaryDirectory() as tmpdir:
            out_dir = pathlib.Path(tmpdir) / "never-created"
            strict_bad_cases = [
                [*_base_cli_args(out_dir), "--unknown-flag"],
                [*_base_cli_args(out_dir), "stray-positional"],
                [
                    "--ver",
                    "0.2.0",
                    "--sha256-windows-x64",
                    DIGEST_LOWER,
                    "--output-dir",
                    str(out_dir),
                ],
                ["--version", "0.2.0", "--output-dir", str(out_dir)],
            ]
            for args in strict_bad_cases:
                with self.subTest(cli_args=args):
                    proc = _run_cli(args)
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertEqual(proc.stdout, b"")
                    self.assertFalse(out_dir.exists())

        # Existing empty directory succeeds.
        with tempfile.TemporaryDirectory() as tmpdir:
            empty_dir = pathlib.Path(tmpdir) / "empty"
            empty_dir.mkdir()
            proc = _run_cli(_base_cli_args(empty_dir))
            self.assertEqual(
                proc.returncode,
                0,
                proc.stderr.decode("utf-8", "replace"),
            )
            self.assertEqual(
                sorted(p.name for p in empty_dir.iterdir()),
                sorted(EXPECTED_FILENAMES),
            )

        # Nonexistent nested path succeeds and creates parents.
        with tempfile.TemporaryDirectory() as tmpdir:
            nested_dir = pathlib.Path(tmpdir) / "a" / "b" / "0.2.0"
            proc = _run_cli(_base_cli_args(nested_dir))
            self.assertEqual(
                proc.returncode,
                0,
                proc.stderr.decode("utf-8", "replace"),
            )
            self.assertEqual(
                sorted(p.name for p in nested_dir.iterdir()),
                sorted(EXPECTED_FILENAMES),
            )

    def test_manifests_parse_as_valid_yaml_with_exact_fields(self) -> None:
        try:
            import yaml
        except ImportError:
            if os.environ.get("CI", "").lower() == "true":
                self.fail(
                    "CI=true requires PyYAML (yaml) to validate rendered winget manifests"
                )
            self.skipTest(
                "PyYAML not installed locally; set CI=true (or run under CI once wired in D3b) to require YAML parsing"
            )

        with tempfile.TemporaryDirectory() as tmpdir:
            out_dir = pathlib.Path(tmpdir) / "yaml-check"
            proc = _run_cli(_base_cli_args(out_dir, sha256_windows_x64=DIGEST_MIXED))
            self.assertEqual(
                proc.returncode,
                0,
                proc.stderr.decode("utf-8", "replace"),
            )

            version_doc = yaml.safe_load(
                (out_dir / "sourcemaps.upstroke.yaml").read_text(encoding="utf-8")
            )
            locale_doc = yaml.safe_load(
                (out_dir / "sourcemaps.upstroke.locale.en-US.yaml").read_text(
                    encoding="utf-8"
                )
            )
            installer_doc = yaml.safe_load(
                (out_dir / "sourcemaps.upstroke.installer.yaml").read_text(
                    encoding="utf-8"
                )
            )

        self.assertEqual(
            version_doc,
            {
                "PackageIdentifier": "sourcemaps.upstroke",
                "PackageVersion": "0.2.0",
                "DefaultLocale": "en-US",
                "ManifestType": "version",
                "ManifestVersion": "1.9.0",
            },
        )
        self.assertEqual(version_doc["PackageIdentifier"], "sourcemaps.upstroke")
        self.assertEqual(version_doc["PackageVersion"], "0.2.0")
        self.assertEqual(version_doc["DefaultLocale"], "en-US")
        self.assertEqual(version_doc["ManifestType"], "version")
        self.assertEqual(version_doc["ManifestVersion"], "1.9.0")

        self.assertEqual(
            locale_doc,
            {
                "PackageIdentifier": "sourcemaps.upstroke",
                "PackageVersion": "0.2.0",
                "PackageLocale": "en-US",
                "Publisher": "sourcemaps",
                "PublisherUrl": "https://github.com/sourcemaps",
                "PublisherSupportUrl": "https://github.com/sourcemaps/upstroke/issues",
                "PackageName": "upstroke",
                "PackageUrl": "https://github.com/sourcemaps/upstroke",
                "License": "Apache-2.0",
                "LicenseUrl": "https://github.com/sourcemaps/upstroke/blob/v0.2.0/LICENSE",
                "ShortDescription": (
                    "Headless orchestration engine for AI coding agents \u2014 "
                    "the conductor, not an instrument"
                ),
                "Tags": ["ai", "agents", "automation", "cli", "orchestration"],
                "ReleaseNotesUrl": "https://github.com/sourcemaps/upstroke/releases/tag/v0.2.0",
                "ManifestType": "defaultLocale",
                "ManifestVersion": "1.9.0",
            },
        )
        self.assertEqual(locale_doc["License"], "Apache-2.0")
        self.assertEqual(locale_doc["ManifestType"], "defaultLocale")
        self.assertEqual(locale_doc["ManifestVersion"], "1.9.0")

        self.assertEqual(
            installer_doc,
            {
                "PackageIdentifier": "sourcemaps.upstroke",
                "PackageVersion": "0.2.0",
                "InstallerType": "zip",
                "NestedInstallerType": "portable",
                "NestedInstallerFiles": [
                    {
                        "RelativeFilePath": "upstroke.exe",
                        "PortableCommandAlias": "upstroke",
                    }
                ],
                "Installers": [
                    {
                        "Architecture": "x64",
                        "InstallerUrl": (
                            "https://github.com/sourcemaps/upstroke/releases/download/"
                            "v0.2.0/upstroke-x86_64-pc-windows-msvc.zip"
                        ),
                        "InstallerSha256": DIGEST_UPPER,
                    }
                ],
                "ManifestType": "installer",
                "ManifestVersion": "1.9.0",
            },
        )
        self.assertEqual(installer_doc["InstallerType"], "zip")
        self.assertEqual(installer_doc["NestedInstallerType"], "portable")
        self.assertEqual(
            installer_doc["NestedInstallerFiles"],
            [
                {
                    "RelativeFilePath": "upstroke.exe",
                    "PortableCommandAlias": "upstroke",
                }
            ],
        )
        self.assertEqual(installer_doc["Installers"][0]["Architecture"], "x64")
        self.assertEqual(
            installer_doc["Installers"][0]["InstallerUrl"],
            "https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-x86_64-pc-windows-msvc.zip",
        )
        self.assertEqual(
            installer_doc["Installers"][0]["InstallerSha256"],
            DIGEST_UPPER,
        )
        self.assertEqual(installer_doc["ManifestType"], "installer")
        self.assertEqual(installer_doc["ManifestVersion"], "1.9.0")

    def test_dotdot_output_dir_refused_without_creating_dirs(self) -> None:
        manifests = renderer.render_manifests("0.2.0", DIGEST_LOWER)

        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            empty = root / "empty"
            empty.mkdir()

            dotdot_back = empty / "leaked_sub" / ".."
            with self.assertRaises(ValueError):
                renderer.write_manifests(dotdot_back, manifests)
            self.assertEqual(list(empty.iterdir()), [])

            proc = _run_cli(_base_cli_args(dotdot_back))
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(proc.stdout, b"")
            self.assertNotEqual(proc.stderr, b"")
            self.assertEqual(list(empty.iterdir()), [])

            valid_proc = _run_cli(_base_cli_args(empty))
            self.assertEqual(
                valid_proc.returncode,
                0,
                valid_proc.stderr.decode("utf-8", "replace"),
            )
            self.assertEqual(valid_proc.stdout, b"")
            self.assertEqual(valid_proc.stderr, b"")
            self.assertEqual(
                sorted(p.name for p in empty.iterdir()),
                sorted(EXPECTED_FILENAMES),
            )

        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            for label, bad_dir in [
                ("interior-dotdot", root / "a" / ".." / "b"),
                ("bare-dotdot", ".."),
            ]:
                with self.subTest(case=label):
                    with self.assertRaises(ValueError):
                        renderer.write_manifests(bad_dir, manifests)
                    proc = _run_cli(_base_cli_args(bad_dir))
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertEqual(proc.stdout, b"")
                    self.assertNotEqual(proc.stderr, b"")
                    self.assertFalse((root / "a").exists())
                    self.assertFalse((root / "b").exists())
                    self.assertEqual(list(root.iterdir()), [])

    def test_mid_path_mkdir_failure_rolls_back_created_ancestors(self) -> None:
        manifests = renderer.render_manifests("0.2.0", DIGEST_LOWER)

        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            overlong_dir = root / "leaked_parent" / ("a" * 260)
            proc = _run_cli(_base_cli_args(overlong_dir))
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(proc.stdout, b"")
            self.assertNotEqual(proc.stderr, b"")
            self.assertEqual(list(root.iterdir()), [])

        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            target = root / "a" / "b" / "c" / "d"
            failing_parent = root / "a" / "b" / "c"
            real_mkdir = pathlib.Path.mkdir
            mkdir_calls = []

            def flaky_mkdir(path_self, *args, **kwargs):
                mkdir_calls.append(path_self)
                if path_self == failing_parent:
                    self.assertTrue((root / "a" / "b").is_dir())
                    raise OSError("simulated mkdir failure")
                return real_mkdir(path_self, *args, **kwargs)

            with unittest.mock.patch.object(
                pathlib.Path, "mkdir", new=flaky_mkdir
            ):
                with self.assertRaises(OSError):
                    renderer.write_manifests(target, manifests)

            self.assertEqual(
                mkdir_calls,
                [root / "a", root / "a" / "b", root / "a" / "b" / "c"],
            )
            self.assertEqual(list(root.iterdir()), [])

    def test_write_or_replace_failure_rolls_back_and_allows_retry(self) -> None:
        manifests = renderer.render_manifests("0.2.0", DIGEST_LOWER)

        # Fresh nested out_path: atomic os.replace failure rolls back and allows retry.
        with self.subTest(case="fresh-replace-failure"):
            with tempfile.TemporaryDirectory() as tmpdir:
                root = pathlib.Path(tmpdir)
                target = root / "a" / "b" / "manifests"
                with unittest.mock.patch.object(
                    renderer.os,
                    "replace",
                    side_effect=OSError("simulated atomic dir replace failure"),
                ):
                    with self.assertRaises(OSError):
                        renderer.write_manifests(target, manifests)

                self.assertFalse(target.exists())
                self.assertEqual(list(root.iterdir()), [])

                written = renderer.write_manifests(target, manifests)
                self.assertEqual(
                    written,
                    [target / name for name in EXPECTED_FILENAMES],
                )
                self.assertEqual(
                    [p.name for p in target.parent.iterdir()],
                    ["manifests"],
                )
                self.assertEqual(
                    sorted(p.name for p in target.iterdir()),
                    sorted(EXPECTED_FILENAMES),
                )
                for name, expected in GOLDEN_MANIFESTS_0_2_0.items():
                    self.assertEqual(
                        (target / name).read_bytes(),
                        expected.encode("utf-8"),
                    )

        # Fresh out_path: mid-staging fsync failure rolls back and allows retry.
        with self.subTest(case="fresh-fsync-failure"):
            with tempfile.TemporaryDirectory() as tmpdir:
                root = pathlib.Path(tmpdir)
                target = root / "manifests"
                real_fsync = os.fsync
                fsync_calls = 0

                def flaky_fsync(fd):
                    nonlocal fsync_calls
                    fsync_calls += 1
                    if fsync_calls == 2:
                        raise OSError("simulated fsync failure")
                    return real_fsync(fd)

                with unittest.mock.patch.object(
                    renderer.os, "fsync", side_effect=flaky_fsync
                ):
                    with self.assertRaises(OSError):
                        renderer.write_manifests(target, manifests)

                self.assertEqual(fsync_calls, 2)
                self.assertFalse(target.exists())
                self.assertEqual(list(root.iterdir()), [])

                written = renderer.write_manifests(target, manifests)
                self.assertEqual(
                    written,
                    [target / name for name in EXPECTED_FILENAMES],
                )
                self.assertEqual(
                    [p.name for p in target.parent.iterdir()],
                    ["manifests"],
                )
                self.assertEqual(
                    sorted(p.name for p in target.iterdir()),
                    sorted(EXPECTED_FILENAMES),
                )
                for name, expected in GOLDEN_MANIFESTS_0_2_0.items():
                    self.assertEqual(
                        (target / name).read_bytes(),
                        expected.encode("utf-8"),
                    )

        # Pre-existing empty out_path: mid-rename os.replace failure rolls back and allows retry.
        with self.subTest(case="empty-mid-replace-failure"):
            with tempfile.TemporaryDirectory() as tmpdir:
                root = pathlib.Path(tmpdir)
                empty = root / "empty"
                empty.mkdir()
                real_replace = os.replace
                replace_calls = 0

                def flaky_replace(src, dst):
                    nonlocal replace_calls
                    replace_calls += 1
                    if replace_calls == 2:
                        raise OSError("simulated second replace failure")
                    return real_replace(src, dst)

                with unittest.mock.patch.object(
                    renderer.os, "replace", side_effect=flaky_replace
                ):
                    with self.assertRaises(OSError):
                        renderer.write_manifests(empty, manifests)

                self.assertEqual(replace_calls, 2)
                self.assertTrue(empty.is_dir())
                self.assertEqual(list(empty.iterdir()), [])

                written = renderer.write_manifests(empty, manifests)
                self.assertEqual(
                    written,
                    [empty / name for name in EXPECTED_FILENAMES],
                )
                self.assertEqual(
                    sorted(p.name for p in empty.iterdir()),
                    sorted(EXPECTED_FILENAMES),
                )
                for name, expected in GOLDEN_MANIFESTS_0_2_0.items():
                    self.assertEqual(
                        (empty / name).read_bytes(),
                        expected.encode("utf-8"),
                    )

    @unittest.skipUnless(os.name == "posix", "POSIX file mode check")
    def test_output_manifests_mode_is_0644_on_posix(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            fresh_dir = root / "fresh"
            empty_dir = root / "empty"
            empty_dir.mkdir()

            for label, out_dir in [
                ("fresh", fresh_dir),
                ("empty", empty_dir),
            ]:
                with self.subTest(target=label):
                    proc = _run_cli(_base_cli_args(out_dir))
                    self.assertEqual(
                        proc.returncode,
                        0,
                        proc.stderr.decode("utf-8", "replace"),
                    )
                    self.assertEqual(proc.stdout, b"")
                    self.assertEqual(proc.stderr, b"")
                    for name in EXPECTED_FILENAMES:
                        with self.subTest(filename=name):
                            mode = stat.S_IMODE((out_dir / name).stat().st_mode)
                            self.assertEqual(
                                mode,
                                0o644,
                                f"expected 0o644 for {name}, got {oct(mode)}",
                            )

            self.assertEqual(
                sorted(p.name for p in fresh_dir.parent.iterdir()),
                ["empty", "fresh"],
            )

        with self.subTest(target="fresh-umask-0022"):
            with tempfile.TemporaryDirectory() as tmpdir:
                root = pathlib.Path(tmpdir)
                umask_dir = root / "fresh-umask"
                child_code = (
                    "import os, sys; "
                    "os.umask(0o022); "
                    "os.execv(sys.executable, [sys.executable, *sys.argv[1:]])"
                )
                proc = subprocess.run(
                    [
                        sys.executable,
                        "-c",
                        child_code,
                        str(RENDERER_PATH),
                        *_base_cli_args(umask_dir),
                    ],
                    capture_output=True,
                    check=False,
                )
                self.assertEqual(
                    proc.returncode,
                    0,
                    proc.stderr.decode("utf-8", "replace"),
                )
                self.assertEqual(proc.stdout, b"")
                self.assertEqual(proc.stderr, b"")
                self.assertEqual(
                    [p.name for p in umask_dir.parent.iterdir()],
                    ["fresh-umask"],
                )
                dir_mode = stat.S_IMODE(umask_dir.stat().st_mode) & 0o777
                self.assertEqual(
                    dir_mode,
                    0o755,
                    f"expected 0o755 for published directory under umask 0o022, got {oct(dir_mode)}",
                )
                for name in EXPECTED_FILENAMES:
                    with self.subTest(filename=name):
                        mode = stat.S_IMODE((umask_dir / name).stat().st_mode)
                        self.assertEqual(
                            mode,
                            0o644,
                            f"expected 0o644 for {name}, got {oct(mode)}",
                        )


if __name__ == "__main__":
    unittest.main()
