#!/usr/bin/env bash
# verify-release-archive.sh: fail-closed release archive content and attribution
# verifier implementing r316 Q2 and r316 c1 SPEC-4.
#
# Usage:
#   verify-release-archive.sh <archive-path> <target-triple> [--repo-root <dir>] [--git-head]
#
# Exit codes:
#   0  archive passes all structural, permission, integrity, and attribution checks
#   1  verification failure or missing runtime prerequisite (diagnostic on stderr)
#   2  invalid CLI arguments (diagnostic and usage on stderr)
set -euo pipefail

usage() {
  printf 'usage: verify-release-archive.sh <archive-path> <target-triple> [--repo-root <dir>] [--git-head]\n' >&2
}

positional=()
repo_root=""
repo_root_set=0
use_git_head=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --repo-root)
      if [[ "$repo_root_set" -ne 0 ]]; then
        printf 'verify-release-archive: --repo-root specified more than once\n' >&2
        usage
        exit 2
      fi
      if [[ $# -lt 2 || -z "$2" || "$2" == "--git-head" || "$2" == "--repo-root" || "$2" == "--" ]]; then
        printf 'verify-release-archive: --repo-root requires a non-empty directory argument\n' >&2
        usage
        exit 2
      fi
      repo_root="$2"
      repo_root_set=1
      shift 2
      ;;
    --repo-root=*)
      if [[ "$repo_root_set" -ne 0 ]]; then
        printf 'verify-release-archive: --repo-root specified more than once\n' >&2
        usage
        exit 2
      fi
      repo_root="${1#--repo-root=}"
      if [[ -z "$repo_root" ]]; then
        printf 'verify-release-archive: --repo-root requires a non-empty directory argument\n' >&2
        usage
        exit 2
      fi
      repo_root_set=1
      shift
      ;;
    --git-head)
      use_git_head=1
      shift
      ;;
    --)
      shift
      while [[ $# -gt 0 ]]; do
        positional+=("$1")
        shift
      done
      ;;
    -*)
      printf 'verify-release-archive: unknown option: %s\n' "$1" >&2
      usage
      exit 2
      ;;
    *)
      positional+=("$1")
      shift
      ;;
  esac
done

if (( ${#positional[@]} != 2 )); then
  printf 'verify-release-archive: expected 2 positional arguments (<archive-path> <target-triple>), got %d\n' "${#positional[@]}" >&2
  usage
  exit 2
fi

archive_path="${positional[0]}"
target="${positional[1]}"

if [[ -z "$archive_path" ]]; then
  printf 'verify-release-archive: <archive-path> must not be empty\n' >&2
  usage
  exit 2
fi
if [[ -z "$target" ]]; then
  printf 'verify-release-archive: <target-triple> must not be empty\n' >&2
  usage
  exit 2
fi

script_path="${BASH_SOURCE[0]}"
case "$script_path" in
  */*)
    script_parent="${script_path%/*}"
    if ! script_dir="$(cd -- "${script_parent:-/}" && pwd)"; then
      printf 'verify-release-archive: failed to resolve script directory from %s\n' "$script_path" >&2
      exit 1
    fi
    ;;
  *)
    script_dir="$(pwd)"
    ;;
esac

release_assets_script="$script_dir/release-assets.sh"
if [[ ! -f "$release_assets_script" ]]; then
  printf 'verify-release-archive: missing helper script: %s\n' "$release_assets_script" >&2
  exit 1
fi
# shellcheck source=.github/scripts/release-assets.sh
source "$release_assets_script"

if ! _release_resolve_python3; then
  printf 'verify-release-archive: required Python 3 interpreter was not found on PATH\n' >&2
  exit 1
fi

if ! expected_archive="$(release_asset_for_target "$target")"; then
  printf 'verify-release-archive: invalid or unsupported release target: %s\n' "$target" >&2
  exit 1
fi
if ! expected_binary="$(release_binary_for_target "$target")"; then
  printf 'verify-release-archive: failed to resolve expected binary for target: %s\n' "$target" >&2
  exit 1
fi
if [[ -z "$expected_archive" || -z "$expected_binary" ]]; then
  printf 'verify-release-archive: release-assets.sh returned empty metadata for target: %s\n' "$target" >&2
  exit 1
fi

if [[ "$repo_root_set" -ne 0 ]]; then
  if [[ ! -d "$repo_root" ]]; then
    printf 'verify-release-archive: --repo-root is not an existing directory: %s\n' "$repo_root" >&2
    exit 1
  fi
  if ! repo_root="$(cd -- "$repo_root" && pwd)"; then
    printf 'verify-release-archive: failed to access --repo-root directory: %s\n' "$repo_root" >&2
    exit 1
  fi
else
  if ! repo_root="$(cd -- "$script_dir/../.." && pwd)"; then
    printf 'verify-release-archive: failed to resolve default repository root from %s\n' "$script_dir" >&2
    exit 1
  fi
fi

"${RELEASE_PYTHON3_CMD[@]}" - "$archive_path" "$target" "$expected_archive" "$expected_binary" "$repo_root" "$use_git_head" <<'PY'
import gzip
import os
import stat
import subprocess
import sys
import tarfile
import zipfile
import zlib

CHUNK_SIZE = 65536
TEXT_MEMBERS = ("LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.txt")
UNIX_IFMT_MASK = 0o170000
UNIX_IFREG = 0o100000
UNIX_IFDIR = 0o040000
UNIX_IFLNK = 0o120000
DOS_DIR_ATTR = 0x10


class VerifyError(Exception):
    """Raised when archive verification fails."""


def validate_member_name(name):
    if not name:
        return "archive contains a member with an empty name"
    if "\x00" in name:
        return f"archive member {name!r} contains a NUL byte"
    if name.startswith("/"):
        return f"archive member {name!r} has forbidden leading '/'"
    if name.startswith("./"):
        return f"archive member {name!r} has forbidden leading './'"
    if name.startswith("._"):
        return f"archive member {name!r} matches forbidden AppleDouble prefix '._'"
    if ".." in name:
        return f"archive member {name!r} contains forbidden '..' sequence"
    if "\\" in name or "/" in name:
        parts = name.replace("\\", "/").split("/")
        if any(part.startswith("._") for part in parts):
            return (
                f"archive member {name!r} contains path separator and forbidden "
                f"AppleDouble component (._*)"
            )
        return (
            f"archive member {name!r} contains path separator; "
            f"archive entries must be strictly flat root files"
        )
    return None


def required_notice_markers(target):
    markers = [
        "Third-Party Notices for upstroke",
        f"Target: {target}",
        "=== Statically Linked Runtime Libraries ===",
        "Rust Standard Library",
        "=== tokio ",
        "=== clap ",
        "=== serde ",
    ]
    if target.endswith("-unknown-linux-musl"):
        markers.extend(["=== libc ", "musl libc"])
    elif target.endswith("-apple-darwin"):
        markers.append("=== libc ")
    elif target == "x86_64-pc-windows-msvc":
        markers.extend(["=== windows-sys ", "=== windows-link "])
    else:
        raise VerifyError(
            f"no target-specific THIRD-PARTY-NOTICES.txt rules defined for target {target!r}"
        )
    return markers


def read_expected_doc(repo_root, filename, use_git_head):
    if use_git_head:
        spec = f"HEAD:{filename}"
        cmd = ["git", "-C", repo_root, "show", spec]
        try:
            proc = subprocess.run(cmd, capture_output=True, check=False)
        except OSError as exc:
            raise VerifyError(
                f"failed to execute git to read {spec} in {repo_root}: {exc}"
            ) from exc
        if proc.returncode != 0:
            stderr_msg = proc.stderr.decode("utf-8", errors="replace").strip()
            detail = f": {stderr_msg}" if stderr_msg else ""
            raise VerifyError(
                f"git -C {repo_root} show {spec} exited {proc.returncode}{detail}"
            )
        data = proc.stdout
        source = f"git {spec} ({repo_root})"
    else:
        doc_path = os.path.join(repo_root, filename)
        try:
            st = os.stat(doc_path)
        except OSError as exc:
            raise VerifyError(
                f"expected {filename} not found or unreadable at {doc_path}: {exc}"
            ) from exc
        if not stat.S_ISREG(st.st_mode):
            raise VerifyError(
                f"expected {filename} at {doc_path} is not a regular file"
            )
        try:
            with open(doc_path, "rb") as handle:
                data = handle.read()
        except OSError as exc:
            raise VerifyError(
                f"failed to read expected {filename} at {doc_path}: {exc}"
            ) from exc
        source = doc_path

    if not data:
        raise VerifyError(f"expected {filename} from {source} is empty")
    return data, source


def verify_gzip_stream(archive_path):
    try:
        with gzip.open(archive_path, "rb") as gz:
            while True:
                chunk = gz.read(CHUNK_SIZE)
                if not chunk:
                    break
    except (zlib.error, EOFError, OSError) as exc:
        raise VerifyError(
            f"archive {archive_path} failed gzip integrity check: {exc}"
        ) from exc


def inspect_tar_gz(archive_path, expected_binary, expected_members):
    verify_gzip_stream(archive_path)

    errors = []
    seen_names = set()
    valid_members = {}

    try:
        with tarfile.open(archive_path, "r:gz") as tf:
            members = tf.getmembers()
            for member in members:
                name = member.name
                member_bad = False

                if name in seen_names:
                    errors.append(f"duplicate archive member: {name!r}")
                    member_bad = True
                else:
                    seen_names.add(name)

                name_err = validate_member_name(name)
                if name_err is not None:
                    errors.append(name_err)
                    member_bad = True

                if not member.isreg():
                    if member.issym():
                        kind = "symlink"
                    elif member.islnk():
                        kind = "hardlink"
                    elif member.isdir():
                        kind = "directory"
                    elif member.isfifo():
                        kind = "FIFO"
                    elif member.ischr():
                        kind = "character device"
                    elif member.isblk():
                        kind = "block device"
                    else:
                        kind = f"non-regular entry (type={member.type!r})"
                    errors.append(
                        f"tar member {name!r} is a {kind}; only regular files are permitted"
                    )
                    member_bad = True

                if name not in expected_members:
                    if name_err is None:
                        errors.append(f"unexpected archive member: {name!r}")
                    member_bad = True

                if not member_bad:
                    expected_mode = 0o755 if name == expected_binary else 0o644
                    actual_mode = member.mode & 0o7777
                    if actual_mode != expected_mode:
                        errors.append(
                            f"tar member {name!r} has Unix mode 0o{actual_mode:04o}; "
                            f"expected 0o{expected_mode:04o}"
                        )
                    valid_members[name] = member

            missing = sorted(expected_members - seen_names)
            for name in missing:
                errors.append(f"missing required archive member: {name!r}")

            if errors:
                return None, errors

            text_payloads = {}
            bin_member = valid_members[expected_binary]
            if bin_member.size <= 0:
                errors.append(
                    f"binary payload {expected_binary!r} must be non-empty "
                    f"(got {bin_member.size} bytes)"
                )
            else:
                bin_stream = tf.extractfile(bin_member)
                if bin_stream is None:
                    errors.append(
                        f"failed to extract binary payload {expected_binary!r} from tar archive"
                    )
                else:
                    read_size = 0
                    with bin_stream:
                        while True:
                            chunk = bin_stream.read(CHUNK_SIZE)
                            if not chunk:
                                break
                            read_size += len(chunk)
                    if read_size <= 0 or read_size != bin_member.size:
                        errors.append(
                            f"binary payload {expected_binary!r} read size mismatch "
                            f"(read {read_size} bytes, header declared {bin_member.size} bytes)"
                        )

            for doc_name in TEXT_MEMBERS:
                doc_member = valid_members[doc_name]
                doc_stream = tf.extractfile(doc_member)
                if doc_stream is None:
                    errors.append(
                        f"failed to extract {doc_name!r} from tar archive"
                    )
                    continue
                with doc_stream:
                    data = doc_stream.read()
                if len(data) != doc_member.size:
                    errors.append(
                        f"tar member {doc_name!r} read size mismatch "
                        f"(read {len(data)} bytes, header declared {doc_member.size} bytes)"
                    )
                    continue
                text_payloads[doc_name] = data
    except (tarfile.TarError, zlib.error, EOFError, OSError) as exc:
        raise VerifyError(
            f"failed to inspect tar.gz archive {archive_path}: {exc}"
        ) from exc

    return text_payloads, errors


def inspect_zip(archive_path, expected_binary, expected_members):
    errors = []
    seen_names = set()
    valid_infos = {}

    try:
        with zipfile.ZipFile(archive_path, "r") as zf:
            infos = zf.infolist()
            for info in infos:
                name = info.filename
                entry_bad = False

                if name in seen_names:
                    errors.append(f"duplicate archive member: {name!r}")
                    entry_bad = True
                else:
                    seen_names.add(name)

                is_dir_entry = bool(name) and info.is_dir()
                unix_type = (info.external_attr >> 16) & UNIX_IFMT_MASK
                dos_dir = (info.external_attr & DOS_DIR_ATTR) != 0

                if unix_type == UNIX_IFLNK:
                    errors.append(
                        f"zip member {name!r} is a Unix symlink; symlinks are forbidden"
                    )
                    entry_bad = True
                if is_dir_entry or unix_type == UNIX_IFDIR or dos_dir:
                    errors.append(
                        f"zip member {name!r} is a directory entry; "
                        f"only flat regular files are permitted"
                    )
                    entry_bad = True
                elif unix_type not in (0, UNIX_IFREG, UNIX_IFLNK):
                    errors.append(
                        f"zip member {name!r} has non-regular Unix file type "
                        f"0o{unix_type:06o}; only regular files are permitted"
                    )
                    entry_bad = True

                if info.flag_bits & 0x1:
                    errors.append(
                        f"zip member {name!r} is encrypted; encrypted archives are forbidden"
                    )
                    entry_bad = True

                name_err = validate_member_name(name)
                if name_err is not None:
                    errors.append(name_err)
                    entry_bad = True

                if name not in expected_members:
                    if name_err is None and not is_dir_entry:
                        errors.append(f"unexpected archive member: {name!r}")
                    entry_bad = True

                if not entry_bad:
                    valid_infos[name] = info

            missing = sorted(expected_members - seen_names)
            for name in missing:
                errors.append(f"missing required archive member: {name!r}")

            if errors:
                return None, errors

            bad_crc_member = zf.testzip()
            if bad_crc_member is not None:
                errors.append(
                    f"zip CRC/integrity check failed for member {bad_crc_member!r}"
                )
                return None, errors

            text_payloads = {}
            bin_info = valid_infos[expected_binary]
            if bin_info.file_size <= 0:
                errors.append(
                    f"binary payload {expected_binary!r} must be non-empty "
                    f"(got {bin_info.file_size} bytes)"
                )
            else:
                read_size = 0
                with zf.open(bin_info, "r") as bin_stream:
                    while True:
                        chunk = bin_stream.read(CHUNK_SIZE)
                        if not chunk:
                            break
                        read_size += len(chunk)
                if read_size <= 0 or read_size != bin_info.file_size:
                    errors.append(
                        f"binary payload {expected_binary!r} read size mismatch "
                        f"(read {read_size} bytes, header declared {bin_info.file_size} bytes)"
                    )

            for doc_name in TEXT_MEMBERS:
                doc_info = valid_infos[doc_name]
                with zf.open(doc_info, "r") as doc_stream:
                    data = doc_stream.read()
                if len(data) != doc_info.file_size:
                    errors.append(
                        f"zip member {doc_name!r} read size mismatch "
                        f"(read {len(data)} bytes, header declared {doc_info.file_size} bytes)"
                    )
                    continue
                text_payloads[doc_name] = data
    except (
        zipfile.BadZipFile,
        zipfile.LargeZipFile,
        RuntimeError,
        NotImplementedError,
        zlib.error,
        EOFError,
        OSError,
    ) as exc:
        raise VerifyError(
            f"failed to inspect zip archive {archive_path}: {exc}"
        ) from exc

    return text_payloads, errors


def verify_text_members(text_payloads, expected_docs, target):
    errors = []

    for doc_name in ("LICENSE", "NOTICE"):
        archived = text_payloads[doc_name]
        expected, source = expected_docs[doc_name]

        if b"\r" in archived:
            errors.append(
                f"archived {doc_name} contains CR (\\r) byte(s); must be LF-only (SPEC-4)"
            )
        if b"\r" in expected:
            errors.append(
                f"expected {doc_name} from {source} contains CR (\\r) byte(s); "
                f"pass --git-head when verifying on a CRLF working tree"
            )
        elif archived != expected:
            errors.append(
                f"archived {doc_name} bytes do not match expected {doc_name} from {source} "
                f"(archived {len(archived)} bytes, expected {len(expected)} bytes)"
            )

    notices_bytes = text_payloads["THIRD-PARTY-NOTICES.txt"]
    if not notices_bytes:
        errors.append("archived THIRD-PARTY-NOTICES.txt must not be empty")
    else:
        if b"\r" in notices_bytes:
            errors.append(
                "archived THIRD-PARTY-NOTICES.txt contains CR (\\r) byte(s); must be LF-only"
            )
        try:
            notices_text = notices_bytes.decode("utf-8")
        except UnicodeDecodeError as exc:
            errors.append(
                f"archived THIRD-PARTY-NOTICES.txt is not valid UTF-8: {exc}"
            )
        else:
            for marker in required_notice_markers(target):
                if marker not in notices_text:
                    errors.append(
                        f"archived THIRD-PARTY-NOTICES.txt is missing required marker "
                        f"for target {target}: {marker!r}"
                    )

    return errors


def main(argv):
    if len(argv) != 7:
        raise VerifyError(
            f"internal error: expected 6 arguments from wrapper, got {len(argv) - 1}"
        )

    archive_path = argv[1]
    target = argv[2]
    expected_archive = argv[3]
    expected_binary = argv[4]
    repo_root = argv[5]
    use_git_head_raw = argv[6]

    if use_git_head_raw not in ("0", "1"):
        raise VerifyError(
            f"internal error: invalid use_git_head flag {use_git_head_raw!r}"
        )
    use_git_head = use_git_head_raw == "1"

    actual_basename = os.path.basename(archive_path)
    if actual_basename != expected_archive:
        raise VerifyError(
            f"archive basename {actual_basename!r} does not match expected archive "
            f"{expected_archive!r} for target {target}"
        )

    try:
        st = os.stat(archive_path)
    except OSError as exc:
        raise VerifyError(
            f"archive path does not exist or cannot be stat'd ({archive_path}): {exc}"
        ) from exc
    if not stat.S_ISREG(st.st_mode):
        raise VerifyError(f"archive path is not a regular file: {archive_path}")

    if expected_archive.endswith(".tar.gz"):
        archive_format = "tar.gz"
        if expected_binary != "upstroke":
            raise VerifyError(
                f"internal error: expected binary 'upstroke' for .tar.gz target "
                f"{target}, got {expected_binary!r}"
            )
    elif expected_archive.endswith(".zip"):
        archive_format = "zip"
        if expected_binary != "upstroke.exe":
            raise VerifyError(
                f"internal error: expected binary 'upstroke.exe' for .zip target "
                f"{target}, got {expected_binary!r}"
            )
    else:
        raise VerifyError(
            f"unsupported release archive format for {expected_archive!r}"
        )

    required_notice_markers(target)

    expected_members = {
        expected_binary,
        "LICENSE",
        "NOTICE",
        "THIRD-PARTY-NOTICES.txt",
    }

    if archive_format == "tar.gz":
        text_payloads, errors = inspect_tar_gz(
            archive_path, expected_binary, expected_members
        )
    else:
        text_payloads, errors = inspect_zip(
            archive_path, expected_binary, expected_members
        )

    if errors:
        for err in errors:
            sys.stderr.write(f"verify-release-archive: {err}\n")
        return 1

    expected_docs = {
        "LICENSE": read_expected_doc(repo_root, "LICENSE", use_git_head),
        "NOTICE": read_expected_doc(repo_root, "NOTICE", use_git_head),
    }

    text_errors = verify_text_members(text_payloads, expected_docs, target)
    if text_errors:
        for err in text_errors:
            sys.stderr.write(f"verify-release-archive: {err}\n")
        return 1

    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv))
    except VerifyError as exc:
        sys.stderr.write(f"verify-release-archive: {exc}\n")
        sys.exit(1)
PY
