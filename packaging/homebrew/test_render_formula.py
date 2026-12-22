#!/usr/bin/env python3
"""Offline unit tests for packaging/homebrew/render-formula.py."""

import importlib.util
import os
import pathlib
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

RENDERER_PATH = pathlib.Path(__file__).resolve().parent / "render-formula.py"

DIGEST_DARWIN_ARM64 = "1" * 64
DIGEST_DARWIN_X64 = "2" * 64
DIGEST_LINUX_ARM64 = "3" * 64
DIGEST_LINUX_X64 = "4" * 64

GOLDEN_FORMULA_0_2_0 = (
    "class Upstroke < Formula\n"
    '  desc "Headless orchestration engine for AI coding agents"\n'
    '  homepage "https://github.com/sourcemaps/upstroke"\n'
    '  version "0.2.0"\n'
    '  license "Apache-2.0"\n'
    "\n"
    "  on_macos do\n"
    "    on_arm do\n"
    '      url "https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-aarch64-apple-darwin.tar.gz"\n'
    f'      sha256 "{DIGEST_DARWIN_ARM64}"\n'
    "    end\n"
    "\n"
    "    on_intel do\n"
    '      url "https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-x86_64-apple-darwin.tar.gz"\n'
    f'      sha256 "{DIGEST_DARWIN_X64}"\n'
    "    end\n"
    "  end\n"
    "\n"
    "  on_linux do\n"
    "    on_arm do\n"
    '      url "https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-aarch64-unknown-linux-musl.tar.gz"\n'
    f'      sha256 "{DIGEST_LINUX_ARM64}"\n'
    "    end\n"
    "\n"
    "    on_intel do\n"
    '      url "https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-x86_64-unknown-linux-musl.tar.gz"\n'
    f'      sha256 "{DIGEST_LINUX_X64}"\n'
    "    end\n"
    "  end\n"
    "\n"
    "  def install\n"
    '    bin.install "upstroke"\n'
    '    doc.install "LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.txt"\n'
    "  end\n"
    "\n"
    "  test do\n"
    '    assert_match version.to_s, shell_output("#{bin}/upstroke --version")\n'
    "  end\n"
    "end\n"
)


def _load_renderer():
    spec = importlib.util.spec_from_file_location("render_formula", RENDERER_PATH)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"failed to load module spec from {RENDERER_PATH}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


renderer = _load_renderer()


def _base_cli_args(version: str = "0.2.0") -> list:
    return [
        "--version",
        version,
        "--sha256-darwin-arm64",
        DIGEST_DARWIN_ARM64,
        "--sha256-darwin-x64",
        DIGEST_DARWIN_X64,
        "--sha256-linux-arm64",
        DIGEST_LINUX_ARM64,
        "--sha256-linux-x64",
        DIGEST_LINUX_X64,
    ]


def _run_cli(args: list) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(RENDERER_PATH), *args],
        capture_output=True,
        check=False,
    )


class TestRenderFormula(unittest.TestCase):
    def test_golden_formula_exact_output(self) -> None:
        rendered = renderer.render_formula(
            version="0.2.0",
            sha256_darwin_arm64=DIGEST_DARWIN_ARM64,
            sha256_darwin_x64=DIGEST_DARWIN_X64,
            sha256_linux_arm64=DIGEST_LINUX_ARM64,
            sha256_linux_x64=DIGEST_LINUX_X64,
        )
        self.assertNotIn("\r", rendered)
        self.assertTrue(rendered.endswith("\n"))
        self.assertFalse(rendered.endswith("\n\n"))
        self.assertIn("upstroke-aarch64-apple-darwin.tar.gz", rendered)
        self.assertIn("upstroke-x86_64-apple-darwin.tar.gz", rendered)
        self.assertIn("upstroke-aarch64-unknown-linux-musl.tar.gz", rendered)
        self.assertIn("upstroke-x86_64-unknown-linux-musl.tar.gz", rendered)
        self.assertNotIn("linux-gnu", rendered)
        self.assertIn('license "Apache-2.0"', rendered)
        self.assertIn('bin.install "upstroke"', rendered)
        self.assertIn(
            'doc.install "LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.txt"',
            rendered,
        )
        self.assertIn("  test do\n", rendered)
        self.assertEqual(
            rendered.encode("utf-8"),
            GOLDEN_FORMULA_0_2_0.encode("utf-8"),
        )

    def test_formula_desc_meets_homebrew_audit_rules(self) -> None:
        rendered = renderer.render_formula(
            version="0.2.0",
            sha256_darwin_arm64=DIGEST_DARWIN_ARM64,
            sha256_darwin_x64=DIGEST_DARWIN_X64,
            sha256_linux_arm64=DIGEST_LINUX_ARM64,
            sha256_linux_x64=DIGEST_LINUX_X64,
        )
        desc_lines = [
            line for line in rendered.splitlines() if line.lstrip().startswith("desc ")
        ]
        self.assertEqual(len(desc_lines), 1)
        desc_line = desc_lines[0]
        self.assertTrue(desc_line.startswith('  desc "') and desc_line.endswith('"'))
        desc = desc_line[len('  desc "') : -1]

        self.assertGreater(len(desc), 0)
        self.assertLessEqual(len(desc), 80)
        self.assertEqual(desc, desc.strip())
        self.assertTrue(desc[0].isupper())
        self.assertFalse(desc.endswith("."))
        self.assertFalse(desc.lower().startswith(("a ", "an ", "the ")))
        self.assertNotIn("upstroke", desc.lower())

    def test_each_digest_lands_in_its_own_platform_block(self) -> None:
        rendered = renderer.render_formula(
            version="0.2.0",
            sha256_darwin_arm64=DIGEST_DARWIN_ARM64,
            sha256_darwin_x64=DIGEST_DARWIN_X64,
            sha256_linux_arm64=DIGEST_LINUX_ARM64,
            sha256_linux_x64=DIGEST_LINUX_X64,
        )
        lines = rendered.splitlines()
        expected_pairs = [
            (
                '      url "https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-aarch64-apple-darwin.tar.gz"',
                f'      sha256 "{DIGEST_DARWIN_ARM64}"',
                DIGEST_DARWIN_ARM64,
            ),
            (
                '      url "https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-x86_64-apple-darwin.tar.gz"',
                f'      sha256 "{DIGEST_DARWIN_X64}"',
                DIGEST_DARWIN_X64,
            ),
            (
                '      url "https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-aarch64-unknown-linux-musl.tar.gz"',
                f'      sha256 "{DIGEST_LINUX_ARM64}"',
                DIGEST_LINUX_ARM64,
            ),
            (
                '      url "https://github.com/sourcemaps/upstroke/releases/download/v0.2.0/upstroke-x86_64-unknown-linux-musl.tar.gz"',
                f'      sha256 "{DIGEST_LINUX_X64}"',
                DIGEST_LINUX_X64,
            ),
        ]
        for url_line, sha_line, digest in expected_pairs:
            with self.subTest(digest=digest[:8]):
                self.assertEqual(rendered.count(digest), 1)
                self.assertEqual(lines.count(url_line), 1)
                idx = lines.index(url_line)
                self.assertEqual(lines[idx + 1], sha_line)

    def test_prerelease_refused_by_default_and_allowed_with_flag(self) -> None:
        with self.assertRaises(ValueError):
            renderer.validate_version("0.2.0-rc.1")
        with self.assertRaises(ValueError):
            renderer.render_formula(
                version="0.2.0-rc.1",
                sha256_darwin_arm64=DIGEST_DARWIN_ARM64,
                sha256_darwin_x64=DIGEST_DARWIN_X64,
                sha256_linux_arm64=DIGEST_LINUX_ARM64,
                sha256_linux_x64=DIGEST_LINUX_X64,
            )

        refused = _run_cli(_base_cli_args(version="0.2.0-rc.1"))
        self.assertNotEqual(refused.returncode, 0)
        self.assertEqual(refused.stdout, b"")
        self.assertIn(b"prerelease", refused.stderr.lower())

        self.assertEqual(
            renderer.validate_version("0.2.0-rc.1", allow_prerelease=True),
            "0.2.0-rc.1",
        )
        rendered = renderer.render_formula(
            version="0.2.0-rc.1",
            sha256_darwin_arm64=DIGEST_DARWIN_ARM64,
            sha256_darwin_x64=DIGEST_DARWIN_X64,
            sha256_linux_arm64=DIGEST_LINUX_ARM64,
            sha256_linux_x64=DIGEST_LINUX_X64,
            allow_prerelease=True,
        )
        self.assertIn('  version "0.2.0-rc.1"\n', rendered)
        self.assertIn("/releases/download/v0.2.0-rc.1/", rendered)

        allowed = _run_cli([*_base_cli_args(version="0.2.0-rc.1"), "--allow-prerelease"])
        self.assertEqual(allowed.returncode, 0, allowed.stderr.decode("utf-8", "replace"))
        self.assertEqual(allowed.stderr, b"")
        self.assertEqual(allowed.stdout, rendered.encode("utf-8"))

    def test_malformed_and_injection_versions_refused(self) -> None:
        bad_versions = [
            "",
            "v0.2.0",
            "01.2.0",
            "0.2",
            "0.2.0+build1",
            "0.2.0-",
            "0.2.0-.1",
            "0.2.0-01",
            '0.2.0"\nputs 1',
            "0.2.0 #{system}",
            " 0.2.0 ",
            "0.2.0\n",
            "0.2.0-rc.01",
            "0.2.0-rc.1+build1",
        ]
        for bad in bad_versions:
            with self.subTest(version=bad):
                with self.assertRaises(ValueError):
                    renderer.validate_version(bad, allow_prerelease=False)
                with self.assertRaises(ValueError):
                    renderer.validate_version(bad, allow_prerelease=True)
                proc = _run_cli([*_base_cli_args(version=bad), "--allow-prerelease"])
                self.assertNotEqual(proc.returncode, 0)
                self.assertEqual(proc.stdout, b"")

    def test_invalid_sha256_digests_refused_per_platform(self) -> None:
        platforms = [
            "--sha256-darwin-arm64",
            "--sha256-darwin-x64",
            "--sha256-linux-arm64",
            "--sha256-linux-x64",
        ]
        bad_digests = [
            ("63-hex", "a" * 63),
            ("65-hex", "a" * 65),
            ("uppercase", "A" * 64),
            ("mixed-case", "a" * 63 + "F"),
            ("non-hex-g", "g" + "a" * 63),
            ("sha256-prefix", "sha256:" + "a" * 64),
            ("sha256-prefix-64-len", "sha256:" + "a" * 57),
            ("leading-space", " " + "a" * 64),
            ("trailing-newline", "a" * 64 + "\n"),
            ("empty", ""),
        ]
        for flag in platforms:
            for kind, bad_digest in bad_digests:
                with self.subTest(flag=flag, kind=kind):
                    with self.assertRaises(ValueError) as ctx:
                        renderer.validate_sha256(bad_digest, flag)
                    self.assertIn(flag, str(ctx.exception))

                    args = _base_cli_args()
                    idx = args.index(flag)
                    args[idx + 1] = bad_digest
                    proc = _run_cli(args)
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertEqual(proc.stdout, b"")
                    self.assertIn(flag.encode("utf-8"), proc.stderr)

            with self.subTest(flag=flag, kind="missing-flag"):
                args = _base_cli_args()
                idx = args.index(flag)
                del args[idx : idx + 2]
                proc = _run_cli(args)
                self.assertNotEqual(proc.returncode, 0)
                self.assertEqual(proc.stdout, b"")

    def test_cli_stdout_and_output_file_and_no_partial_write(self) -> None:
        stdout_proc = _run_cli(_base_cli_args())
        self.assertEqual(
            stdout_proc.returncode,
            0,
            stdout_proc.stderr.decode("utf-8", "replace"),
        )
        self.assertEqual(stdout_proc.stderr, b"")
        self.assertEqual(stdout_proc.stdout, GOLDEN_FORMULA_0_2_0.encode("utf-8"))
        self.assertNotIn(b"\r", stdout_proc.stdout)

        with tempfile.TemporaryDirectory() as tmpdir:
            tmp_root = pathlib.Path(tmpdir)
            out_path = tmp_root / "upstroke.rb"
            file_proc = _run_cli([*_base_cli_args(), "--output", str(out_path)])
            self.assertEqual(
                file_proc.returncode,
                0,
                file_proc.stderr.decode("utf-8", "replace"),
            )
            self.assertEqual(file_proc.stdout, b"")
            self.assertEqual(file_proc.stderr, b"")
            self.assertEqual(out_path.read_bytes(), GOLDEN_FORMULA_0_2_0.encode("utf-8"))
            self.assertEqual([p.name for p in tmp_root.iterdir()], ["upstroke.rb"])

        with tempfile.TemporaryDirectory() as tmpdir:
            tmp_root = pathlib.Path(tmpdir)
            target = tmp_root / "should-not-exist.rb"
            bad_sha_args = _base_cli_args()
            bad_sha_args[bad_sha_args.index("--sha256-linux-x64") + 1] = "z" * 64
            bad_cases = [
                [*_base_cli_args(version="0.2.0-rc.1"), "--output", str(target)],
                [*_base_cli_args(version="v0.2.0"), "--output", str(target)],
                [*bad_sha_args, "--output", str(target)],
                [*_base_cli_args(), "--unknown-flag", "--output", str(target)],
                [*_base_cli_args(), "stray-positional", "--output", str(target)],
            ]
            for args in bad_cases:
                with self.subTest(args=args):
                    proc = _run_cli(args)
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertFalse(target.exists())
                    self.assertEqual(list(tmp_root.iterdir()), [])

        with tempfile.TemporaryDirectory() as tmpdir:
            existing = pathlib.Path(tmpdir) / "upstroke.rb"
            sentinel = b"# existing formula\n"
            existing.write_bytes(sentinel)
            proc = _run_cli([*_base_cli_args(version="v0.2.0"), "--output", str(existing)])
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(existing.read_bytes(), sentinel)
            self.assertEqual([p.name for p in pathlib.Path(tmpdir).iterdir()], ["upstroke.rb"])

        with tempfile.TemporaryDirectory() as tmpdir:
            missing_parent = pathlib.Path(tmpdir) / "does-not-exist" / "upstroke.rb"
            proc = _run_cli([*_base_cli_args(), "--output", str(missing_parent)])
            self.assertNotEqual(proc.returncode, 0)
            self.assertFalse(missing_parent.exists())

    @unittest.skipUnless(os.name == "posix", "POSIX file mode check")
    def test_output_file_mode_is_0644_on_posix(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            tmp_root = pathlib.Path(tmpdir)

            new_path = tmp_root / "new-upstroke.rb"
            new_proc = _run_cli([*_base_cli_args(), "--output", str(new_path)])
            self.assertEqual(
                new_proc.returncode,
                0,
                new_proc.stderr.decode("utf-8", "replace"),
            )
            self.assertEqual(new_proc.stdout, b"")
            self.assertEqual(new_proc.stderr, b"")
            self.assertEqual(
                new_path.read_bytes(),
                GOLDEN_FORMULA_0_2_0.encode("utf-8"),
            )
            self.assertEqual(stat.S_IMODE(new_path.stat().st_mode), 0o644)

            existing = tmp_root / "existing-upstroke.rb"
            existing.write_bytes(b"# old\n")
            os.chmod(existing, 0o644)
            self.assertEqual(stat.S_IMODE(existing.stat().st_mode), 0o644)

            overwrite_proc = _run_cli([*_base_cli_args(), "--output", str(existing)])
            self.assertEqual(
                overwrite_proc.returncode,
                0,
                overwrite_proc.stderr.decode("utf-8", "replace"),
            )
            self.assertEqual(overwrite_proc.stdout, b"")
            self.assertEqual(overwrite_proc.stderr, b"")
            self.assertEqual(
                existing.read_bytes(),
                GOLDEN_FORMULA_0_2_0.encode("utf-8"),
            )
            self.assertEqual(stat.S_IMODE(existing.stat().st_mode), 0o644)

    def test_output_refuses_symlinks_directories_and_non_regular_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            tmp_root = pathlib.Path(tmpdir)
            existing_dir = tmp_root / "existing-dir"
            existing_dir.mkdir()

            with self.assertRaises(IsADirectoryError):
                renderer._write_atomic_utf8_lf(str(existing_dir), GOLDEN_FORMULA_0_2_0)

            proc = _run_cli([*_base_cli_args(), "--output", str(existing_dir)])
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(proc.stdout, b"")
            self.assertNotEqual(proc.stderr, b"")
            self.assertTrue(existing_dir.is_dir())
            self.assertEqual(list(existing_dir.iterdir()), [])
            self.assertEqual([p.name for p in tmp_root.iterdir()], ["existing-dir"])

        with tempfile.TemporaryDirectory() as tmpdir:
            tmp_root = pathlib.Path(tmpdir)
            real_file = tmp_root / "real-formula.rb"
            sentinel = b"# old tap formula\n"
            real_file.write_bytes(sentinel)
            real_dir = tmp_root / "real-dir"
            real_dir.mkdir()
            missing_target = tmp_root / "missing-target"

            file_link = tmp_root / "file-link.rb"
            dir_link = tmp_root / "dir-link"
            dangling_link = tmp_root / "dangling-link.rb"

            symlinks_supported = True
            try:
                file_link.symlink_to(real_file)
                dir_link.symlink_to(real_dir, target_is_directory=True)
                dangling_link.symlink_to(missing_target)
            except OSError:
                symlinks_supported = False

            if symlinks_supported:
                for label, link in (
                    ("file-symlink", file_link),
                    ("dir-symlink", dir_link),
                    ("dangling-symlink", dangling_link),
                ):
                    with self.subTest(kind=label):
                        with self.assertRaises(ValueError) as ctx:
                            renderer._write_atomic_utf8_lf(
                                str(link), GOLDEN_FORMULA_0_2_0
                            )
                        self.assertIn("symlink", str(ctx.exception))

                        proc = _run_cli([*_base_cli_args(), "--output", str(link)])
                        self.assertNotEqual(proc.returncode, 0)
                        self.assertEqual(proc.stdout, b"")
                        self.assertNotEqual(proc.stderr, b"")
                        self.assertTrue(link.is_symlink())

                self.assertEqual(real_file.read_bytes(), sentinel)
                self.assertEqual(list(real_dir.iterdir()), [])
                self.assertFalse(missing_target.exists())
                self.assertEqual(
                    sorted(p.name for p in tmp_root.iterdir()),
                    sorted(
                        [
                            "real-formula.rb",
                            "real-dir",
                            "file-link.rb",
                            "dir-link",
                            "dangling-link.rb",
                        ]
                    ),
                )

        if os.name == "posix":
            if os.path.exists(os.devnull) and not stat.S_ISREG(
                os.lstat(os.devnull).st_mode
            ):
                with self.subTest(kind="devnull"):
                    with self.assertRaises(ValueError) as ctx:
                        renderer._write_atomic_utf8_lf(
                            os.devnull, GOLDEN_FORMULA_0_2_0
                        )
                    self.assertIn("regular file", str(ctx.exception))

                    proc = _run_cli([*_base_cli_args(), "--output", os.devnull])
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertEqual(proc.stdout, b"")
                    self.assertNotEqual(proc.stderr, b"")
                    self.assertFalse(stat.S_ISREG(os.lstat(os.devnull).st_mode))

            if hasattr(os, "mkfifo"):
                with self.subTest(kind="fifo"):
                    with tempfile.TemporaryDirectory() as tmpdir:
                        tmp_root = pathlib.Path(tmpdir)
                        fifo_path = tmp_root / "out.fifo"
                        os.mkfifo(fifo_path)

                        with self.assertRaises(ValueError) as ctx:
                            renderer._write_atomic_utf8_lf(
                                str(fifo_path), GOLDEN_FORMULA_0_2_0
                            )
                        self.assertIn("regular file", str(ctx.exception))

                        proc = _run_cli(
                            [*_base_cli_args(), "--output", str(fifo_path)]
                        )
                        self.assertNotEqual(proc.returncode, 0)
                        self.assertEqual(proc.stdout, b"")
                        self.assertNotEqual(proc.stderr, b"")
                        self.assertTrue(stat.S_ISFIFO(os.lstat(fifo_path).st_mode))
                        self.assertEqual(
                            [p.name for p in tmp_root.iterdir()], ["out.fifo"]
                        )

    def test_ruby_syntax_check(self) -> None:
        rendered = renderer.render_formula(
            version="0.2.0",
            sha256_darwin_arm64=DIGEST_DARWIN_ARM64,
            sha256_darwin_x64=DIGEST_DARWIN_X64,
            sha256_linux_arm64=DIGEST_LINUX_ARM64,
            sha256_linux_x64=DIGEST_LINUX_X64,
        )
        with tempfile.TemporaryDirectory() as tmpdir:
            formula_path = pathlib.Path(tmpdir) / "upstroke.rb"
            formula_path.write_bytes(rendered.encode("utf-8"))
            ruby = shutil.which("ruby")
            if os.environ.get("CI", "").lower() == "true":
                self.assertIsNotNone(
                    ruby,
                    "CI=true requires ruby on PATH to verify formula syntax via `ruby -c`",
                )
            elif ruby is None:
                self.skipTest("ruby not installed locally; set CI=true (or run under CI once wired in D3b) to require ruby -c")

            result = subprocess.run(
                [ruby, "-c", str(formula_path)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(
                result.returncode,
                0,
                f"ruby -c failed (rc={result.returncode}): "
                f"stdout={result.stdout!r} stderr={result.stderr!r}",
            )


if __name__ == "__main__":
    unittest.main()
