#!/usr/bin/env node

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { gunzipSync } from 'node:zlib';

const SCRIPT_PATH = fileURLToPath(import.meta.url);
const DEFAULT_REPO_ROOT = path.resolve(path.dirname(SCRIPT_PATH), '..');

const EXPECTED_REPO_URL = 'git+https://github.com/sourcemaps/upstroke.git';
const EXPECTED_HOMEPAGE = 'https://github.com/sourcemaps/upstroke';
const EXPECTED_BUGS_URL = 'https://github.com/sourcemaps/upstroke/issues';

const CORE_PART_RE = /^(?:0|[1-9][0-9]*)$/;
const PRERELEASE_ALNUM_RE = /^[0-9A-Za-z-]+$/;
const HAS_NON_DIGIT_RE = /[A-Za-z-]/;
const CONTROL_OR_WHITESPACE_RE = /[\x00-\x1f\x7f\s]/;
const CONTROL_CHAR_RE = /[\x00-\x1f\x7f]/;
const PACKAGE_DIR_RE = /^[a-z0-9-]+$/;
const TARGET_TRIPLE_RE = /^[A-Za-z0-9._-]+$/;
const NPM_PACKAGE_NAME_RE = /^(?:@[a-z0-9][a-z0-9._-]*\/)?[a-z0-9][a-z0-9._-]*$/;
const OS_CPU_RE = /^[a-z0-9_-]+$/;
const WINDOWS_DRIVE_RE = /^[A-Za-z]:/;

const MACHO_MAGICS = new Set([
  0xfeedface, // 32-bit big-endian Mach-O (MH_MAGIC)
  0xfeedfacf, // 64-bit big-endian Mach-O (MH_MAGIC_64)
  0xcefaedfe, // 32-bit little-endian Mach-O (MH_CIGAM)
  0xcffaedfe, // 64-bit little-endian Mach-O (MH_CIGAM_64)
  0xcafebabe, // Universal/fat Mach-O (FAT_MAGIC)
]);

export const MAX_ARCHIVE_EXPANDED_BYTES = 256 * 1024 * 1024;

const PYTHON_ZIP_EXTRACT_SCRIPT = [
  'import json',
  'import os',
  'import stat',
  'import sys',
  'import zipfile',
  '',
  'def fail(msg):',
  '    sys.stderr.write(msg + "\\n")',
  '    sys.exit(1)',
  '',
  'if sys.version_info[0] < 3:',
  '    fail("Python 3 is required to extract zip archives")',
  '',
  'if len(sys.argv) != 5:',
  '    fail("Expected arguments: archive_path extract_dir expected_json max_expanded_bytes")',
  '',
  'archive_path = sys.argv[1]',
  'extract_dir = sys.argv[2]',
  'try:',
  '    expected = json.loads(sys.argv[3])',
  'except Exception as exc:',
  '    fail(f"Invalid expected member list JSON: {exc}")',
  '',
  'try:',
  '    max_bytes = int(sys.argv[4])',
  'except Exception as exc:',
  '    fail(f"Invalid max_expanded_bytes value: {exc}")',
  'if max_bytes <= 0:',
  '    fail(f"max_expanded_bytes must be a positive integer, got {max_bytes}")',
  '',
  'if not isinstance(expected, list) or not all(isinstance(x, str) for x in expected):',
  '    fail("Expected member list must be an array of strings")',
  'expected_set = set(expected)',
  'if len(expected_set) != len(expected):',
  '    fail("Expected member list contains duplicates")',
  '',
  'try:',
  '    zf = zipfile.ZipFile(archive_path, "r")',
  'except Exception as exc:',
  '    fail(f"Failed to open zip archive: {exc}")',
  '',
  'with zf:',
  '    infos = zf.infolist()',
  '    seen = set()',
  '    verified = []',
  '    for info in infos:',
  '        raw = info.orig_filename',
  '        name = info.filename',
  '        if not isinstance(raw, str) or len(raw) == 0:',
  '            fail("Zip archive contains an empty raw member name")',
  '        if "\\x00" in raw:',
  '            fail(f"Zip member {raw!r} contains NUL byte")',
  '        if not isinstance(name, str) or len(name) == 0:',
  '            fail("Zip archive contains an empty member name")',
  '        if raw != name:',
  '            fail(f"Zip member raw name {raw!r} differs from sanitized name {name!r}")',
  '        if info.is_dir() or (info.external_attr & 0x10) != 0:',
  '            fail(f"Zip archive contains disallowed directory entry: {name!r}")',
  '        mode_type = (info.external_attr >> 16) & 0o170000',
  '        if mode_type not in (0, stat.S_IFREG):',
  '            fail(f"Zip member {name!r} has disallowed Unix file mode type: {oct(mode_type)}")',
  '        if "\\x00" in name:',
  '            fail(f"Zip member {name!r} contains NUL byte")',
  '        if "/" in name or "\\\\" in name:',
  '            fail(f"Zip member {name!r} contains path separator")',
  '        if ".." in name:',
  '            fail(f"Zip member {name!r} contains parent-traversal sequence \'..\'")',
  '        if ":" in name:',
  '            fail(f"Zip member {name!r} contains colon or drive prefix")',
  '        if name.startswith("."):',
  '            fail(f"Zip member {name!r} starts with a leading dot")',
  '        if any(ord(ch) < 32 or ord(ch) == 127 for ch in name):',
  '            fail(f"Zip member {name!r} contains control character")',
  '        if name in seen:',
  '            fail(f"Zip archive contains duplicate member: {name!r}")',
  '        seen.add(name)',
  '        verified.append(info)',
  '',
  '    if seen != expected_set:',
  '        missing = sorted(expected_set - seen)',
  '        extra = sorted(seen - expected_set)',
  '        fail(f"Zip archive member mismatch (missing={missing}, extra={extra})")',
  '',
  '    total_declared = 0',
  '    for info in verified:',
  '        if not isinstance(info.file_size, int) or info.file_size < 0:',
  '            fail(f"Zip member {info.filename!r} has invalid declared size: {info.file_size!r}")',
  '        total_declared += info.file_size',
  '    if total_declared > max_bytes:',
  '        fail(f"Zip archive declared expanded size ({total_declared} bytes) exceeds maximum allowed limit ({max_bytes} bytes)")',
  '',
  '    extract_real = os.path.realpath(extract_dir)',
  '    total_extracted = 0',
  '    for info in verified:',
  '        dest = os.path.join(extract_real, info.filename)',
  '        dest_real = os.path.realpath(dest)',
  '        if os.path.dirname(dest_real) != extract_real or os.path.basename(dest_real) != info.filename:',
  '            fail(f"Refusing zip extraction outside target directory: {info.filename!r}")',
  '        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL',
  '        if hasattr(os, "O_NOFOLLOW"):',
  '            flags |= os.O_NOFOLLOW',
  '        if hasattr(os, "O_BINARY"):',
  '            flags |= os.O_BINARY',
  '        fd = os.open(dest, flags, 0o644)',
  '        try:',
  '            out_f = os.fdopen(fd, "wb")',
  '        except Exception:',
  '            os.close(fd)',
  '            raise',
  '        with out_f:',
  '            with zf.open(info, "r") as in_f:',
  '                while True:',
  '                    chunk = in_f.read(min(1024 * 1024, (max_bytes - total_extracted) + 1))',
  '                    if not chunk:',
  '                        break',
  '                    total_extracted += len(chunk)',
  '                    if total_extracted > max_bytes:',
  '                        fail(f"Zip archive expanded size exceeds maximum allowed limit ({max_bytes} bytes)")',
  '                    out_f.write(chunk)',
].join('\n');

function isPlainObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function hasOwn(obj, key) {
  return Object.prototype.hasOwnProperty.call(obj, key);
}

function sha256Hex(buffer) {
  return createHash('sha256').update(buffer).digest('hex');
}

function sriSha512(buffer) {
  return `sha512-${createHash('sha512').update(buffer).digest('base64')}`;
}

function writeFileExactMode(filePath, content, mode) {
  fs.writeFileSync(filePath, content, { mode });
  fs.chmodSync(filePath, mode);
}

function copyFileExactMode(srcPath, destPath, mode) {
  fs.copyFileSync(srcPath, destPath);
  fs.chmodSync(destPath, mode);
}

function resolveMaxExpandedBytes(value, label = 'maxExpandedBytes') {
  if (value === undefined) {
    return MAX_ARCHIVE_EXPANDED_BYTES;
  }
  if (!Number.isSafeInteger(value) || value <= 0) {
    throw new Error(`${label} must be a positive safe integer, got ${JSON.stringify(value)}`);
  }
  return value;
}

function moveDirectory(srcDir, destDir) {
  try {
    fs.renameSync(srcDir, destDir);
    return;
  } catch (err) {
    if (!err || (err.code !== 'EXDEV' && err.code !== 'EPERM')) {
      throw err;
    }
  }
  copyDirectoryRecursive(srcDir, destDir);
}

function copyDirectoryRecursive(srcDir, destDir) {
  fs.mkdirSync(destDir, { recursive: true });
  for (const dirent of fs.readdirSync(srcDir, { withFileTypes: true })) {
    const srcPath = path.join(srcDir, dirent.name);
    const destPath = path.join(destDir, dirent.name);
    if (dirent.isDirectory()) {
      copyDirectoryRecursive(srcPath, destPath);
    } else if (dirent.isFile()) {
      const stat = fs.lstatSync(srcPath);
      copyFileExactMode(srcPath, destPath, stat.mode & 0o777);
    } else {
      throw new Error(`Refusing to copy non-regular entry "${srcPath}"`);
    }
  }
}

function assertRegularNonEmptyFile(filePath, label) {
  const flags =
    fs.constants.O_RDONLY | (fs.constants.O_NONBLOCK || 0) | (fs.constants.O_NOFOLLOW || 0);
  let fd;
  try {
    fd = fs.openSync(filePath, flags);
  } catch (err) {
    if (err && err.code === 'ELOOP') {
      throw new Error(`Required ${label} at "${filePath}" must be a regular file (symlink refused)`);
    }
    if (err && (err.code === 'EISDIR' || err.code === 'ENXIO')) {
      throw new Error(`Required ${label} at "${filePath}" must be a regular file`);
    }
    const detail = err && err.message ? err.message : String(err);
    throw new Error(`Missing required ${label} at "${filePath}": ${detail}`);
  }
  try {
    const stat = fs.fstatSync(fd);
    if (!stat.isFile()) {
      throw new Error(`Required ${label} at "${filePath}" must be a regular file`);
    }
    if (stat.size <= 0) {
      throw new Error(`Required ${label} at "${filePath}" must not be empty`);
    }
    const bytes = fs.readFileSync(fd);
    if (bytes.length === 0) {
      throw new Error(`Required ${label} at "${filePath}" must not be empty`);
    }
    return bytes;
  } finally {
    fs.closeSync(fd);
  }
}

/**
 * Fail closed when `--pack` is requested on Windows, where Unix `0o755`
 * execute bits on platform binaries cannot be preserved inside npm tarballs.
 */
export function assertPackSupportedOnPlatform(platform = process.platform) {
  if (platform === 'win32') {
    throw new Error(
      '--pack is unsupported on Windows because Windows cannot preserve Unix 0o755 execute bits on platform binaries inside npm tarballs; run --pack on Linux or macOS'
    );
  }
}

/**
 * Normalize CRLF (`\r\n`) byte sequences to LF (`\n`), returning `buffer`
 * unchanged when it contains no CR (`0x0d`) byte and failing closed on any
 * stray lone CR (`0x0d` not immediately followed by `0x0a`).
 */
export function normalizeCrlfToLf(buffer, label = 'input') {
  const name = typeof label === 'string' && label.length > 0 ? label : 'input';
  let bytes;
  if (Buffer.isBuffer(buffer)) {
    bytes = buffer;
  } else if (buffer instanceof Uint8Array) {
    bytes = Buffer.from(buffer.buffer, buffer.byteOffset, buffer.byteLength);
  } else {
    throw new Error(`normalizeCrlfToLf requires a Buffer or Uint8Array for ${name}`);
  }

  if (!bytes.includes(0x0d)) {
    return buffer;
  }

  let crlfCount = 0;
  for (let i = 0; i < bytes.length; i += 1) {
    if (bytes[i] === 0x0d) {
      if (i + 1 >= bytes.length || bytes[i + 1] !== 0x0a) {
        throw new Error(
          `${name} contains stray lone CR (0x0d) byte at offset ${i}; only LF or CRLF line endings are allowed`
        );
      }
      crlfCount += 1;
    }
  }

  const out = Buffer.allocUnsafe(bytes.length - crlfCount);
  let writePos = 0;
  for (let i = 0; i < bytes.length; i += 1) {
    const b = bytes[i];
    if (b === 0x0d) {
      continue;
    }
    out[writePos] = b;
    writePos += 1;
  }
  return out;
}

function formatObservedMagic(bytes, requiredLen) {
  if (bytes.length < requiredLen) {
    const hex = bytes.length > 0 ? ` (0x${bytes.toString('hex')})` : '';
    return `${bytes.length} byte(s)${hex}, shorter than required ${requiredLen} bytes`;
  }
  const sampleLen = Math.min(bytes.length, 4);
  return `0x${bytes.subarray(0, sampleLen).toString('hex')}`;
}

/**
 * Validate that extracted binary bytes begin with the expected executable
 * magic header for the platform entry's target OS (`linux` ELF, `darwin`
 * Mach-O / fat Mach-O, or `win32` PE `MZ`).
 */
export function assertExpectedBinaryMagic(binaryBytes, entry) {
  let bytes;
  if (Buffer.isBuffer(binaryBytes)) {
    bytes = binaryBytes;
  } else if (binaryBytes instanceof Uint8Array) {
    bytes = Buffer.from(binaryBytes.buffer, binaryBytes.byteOffset, binaryBytes.byteLength);
  } else {
    throw new Error('assertExpectedBinaryMagic requires a Buffer or Uint8Array for binaryBytes');
  }

  if (!isPlainObject(entry)) {
    throw new Error('assertExpectedBinaryMagic requires a platform entry object');
  }

  const binaryName =
    typeof entry.binaryName === 'string' && entry.binaryName.length > 0
      ? entry.binaryName
      : '<unknown-binary>';
  const archiveName =
    typeof entry.archiveName === 'string' && entry.archiveName.length > 0
      ? entry.archiveName
      : '<unknown-archive>';
  const target =
    typeof entry.target === 'string' && entry.target.length > 0 ? entry.target : '<unknown-target>';
  const targetOs = entry.os;

  if (targetOs === 'linux') {
    if (
      bytes.length < 4 ||
      bytes[0] !== 0x7f ||
      bytes[1] !== 0x45 ||
      bytes[2] !== 0x4c ||
      bytes[3] !== 0x46
    ) {
      throw new Error(
        `Extracted binary "${binaryName}" in "${archiveName}" for target ${target} (${targetOs}) does not match expected ELF magic bytes (0x7f454c46, "\\x7fELF"); observed ${formatObservedMagic(bytes, 4)}`
      );
    }
    return;
  }

  if (targetOs === 'darwin') {
    if (bytes.length < 4 || !MACHO_MAGICS.has(bytes.readUInt32BE(0))) {
      throw new Error(
        `Extracted binary "${binaryName}" in "${archiveName}" for target ${target} (${targetOs}) does not match expected Mach-O magic bytes (0xfeedface, 0xfeedfacf, 0xcefaedfe, 0xcffaedfe, or 0xcafebabe); observed ${formatObservedMagic(bytes, 4)}`
      );
    }
    return;
  }

  if (targetOs === 'win32') {
    if (bytes.length < 2 || bytes[0] !== 0x4d || bytes[1] !== 0x5a) {
      throw new Error(
        `Extracted binary "${binaryName}" in "${archiveName}" for target ${target} (${targetOs}) does not match expected Windows PE "MZ" magic bytes (0x4d5a); observed ${formatObservedMagic(bytes, 2)}`
      );
    }
    return;
  }

  throw new Error(
    `Unsupported target OS ${JSON.stringify(targetOs)} for binary "${binaryName}" in "${archiveName}" (${target})`
  );
}

function assertSafeFlatFilename(name, label) {
  if (typeof name !== 'string' || name.length === 0) {
    throw new Error(`${label} must be a non-empty string`);
  }
  if (name.includes('\0')) {
    throw new Error(`${label} must not contain NUL bytes`);
  }
  if (CONTROL_CHAR_RE.test(name)) {
    throw new Error(`${label} must not contain control characters`);
  }
  if (name.includes('/') || name.includes('\\')) {
    throw new Error(`${label} must not contain path separators: ${JSON.stringify(name)}`);
  }
  if (name.includes('..')) {
    throw new Error(`${label} must not contain parent-traversal "..": ${JSON.stringify(name)}`);
  }
  if (name.startsWith('.')) {
    throw new Error(`${label} must not start with a leading dot: ${JSON.stringify(name)}`);
  }
  if (name.includes(':') || WINDOWS_DRIVE_RE.test(name)) {
    throw new Error(`${label} must not contain a colon or drive prefix: ${JSON.stringify(name)}`);
  }
  if (path.basename(name) !== name) {
    throw new Error(`${label} must be a flat filename: ${JSON.stringify(name)}`);
  }
}

function isSameOrAncestorOfCwd(outDir, outStat) {
  let cwd;
  try {
    cwd = process.cwd();
  } catch {
    return false;
  }

  if (process.platform === 'win32') {
    let outReal;
    try {
      outReal = path.resolve(fs.realpathSync(outDir)).toLowerCase();
    } catch {
      outReal = path.resolve(outDir).toLowerCase();
    }
    let cwdReal;
    try {
      cwdReal = path.resolve(fs.realpathSync(cwd)).toLowerCase();
    } catch {
      cwdReal = path.resolve(cwd).toLowerCase();
    }
    if (cwdReal === outReal) {
      return true;
    }
    const prefix = outReal.endsWith(path.sep) ? outReal : `${outReal}${path.sep}`;
    return cwdReal.startsWith(prefix);
  }

  try {
    const cwdStat = fs.statSync(cwd);
    if (cwdStat.dev === outStat.dev && cwdStat.ino === outStat.ino) {
      return true;
    }
  } catch {
    // Continue walking ancestors below if direct statSync(cwd) fails.
  }

  let cur;
  try {
    cur = fs.realpathSync(cwd);
  } catch {
    cur = cwd;
  }
  cur = path.resolve(cur);

  while (true) {
    try {
      const curStat = fs.statSync(cur);
      if (curStat.dev === outStat.dev && curStat.ino === outStat.ino) {
        return true;
      }
    } catch {
      // Keep walking upward if an intermediate component cannot be stat'd.
    }
    const parent = path.dirname(cur);
    if (parent === cur) {
      break;
    }
    cur = parent;
  }

  return false;
}

function makeUnwritableParentError(outDir, outParent, cause) {
  const code = cause && typeof cause.code === 'string' ? cause.code : 'EACCES';
  const err = new Error(
    `Cannot atomically publish to "${outDir}": parent directory "${outParent}" is not writable for atomic publication (${code}); pass a non-existent subdirectory inside the writable directory, e.g. "${path.join(outDir, 'staged')}"`
  );
  if (cause && typeof cause.code === 'string') {
    err.code = cause.code;
  }
  return err;
}

function assertOutParentWritableEarly(outDir) {
  if (process.platform === 'win32') {
    return;
  }
  const outParent = path.dirname(outDir);
  let ancestor = outParent;
  while (true) {
    try {
      fs.statSync(ancestor);
      break;
    } catch (err) {
      if (err && err.code === 'ENOENT') {
        const parent = path.dirname(ancestor);
        if (parent === ancestor) {
          return;
        }
        ancestor = parent;
        continue;
      }
      if (err && (err.code === 'EACCES' || err.code === 'EROFS' || err.code === 'EPERM')) {
        throw makeUnwritableParentError(outDir, outParent, err);
      }
      return;
    }
  }
  try {
    fs.accessSync(ancestor, fs.constants.W_OK);
  } catch (err) {
    if (err && (err.code === 'EACCES' || err.code === 'EROFS' || err.code === 'EPERM')) {
      throw makeUnwritableParentError(outDir, outParent, err);
    }
  }
}

function assertOutDirReady(outDir) {
  if (path.dirname(outDir) === outDir) {
    throw new Error(
      `Refusing --out "${outDir}": cannot atomically publish to a filesystem root; pass a subdirectory path instead`
    );
  }
  let stat;
  try {
    stat = fs.lstatSync(outDir);
  } catch (err) {
    if (err && err.code === 'ENOENT') {
      return { existed: false, mode: null };
    }
    const detail = err && err.message ? err.message : String(err);
    throw new Error(`Cannot inspect --out path "${outDir}": ${detail}`);
  }
  if (!stat.isDirectory()) {
    throw new Error(`Refusing --out "${outDir}": path already exists and is not a directory`);
  }
  if (isSameOrAncestorOfCwd(outDir, stat)) {
    throw new Error(
      `Refusing --out "${outDir}": target directory is the current working directory or an ancestor of it; pass a subdirectory path instead (for example, --out ./staged)`
    );
  }
  const existing = fs.readdirSync(outDir);
  if (existing.length > 0) {
    throw new Error(
      `Refusing --out "${outDir}": directory is not empty (${existing.length} existing entries)`
    );
  }
  return { existed: true, mode: stat.mode & 0o7777 };
}

/**
 * Strictly validate a SemVer 2.0.0 version string without build metadata (`+...`)
 * and compute the npm dist-tag (`"next"` for prereleases, `"latest"` otherwise).
 */
export function validateSemver(version) {
  if (typeof version !== 'string' || version.length === 0) {
    throw new Error('Version must be a non-empty string');
  }
  if (CONTROL_OR_WHITESPACE_RE.test(version)) {
    throw new Error(
      `Invalid SemVer ${JSON.stringify(version)}: whitespace and control characters are not allowed`
    );
  }
  if (version.startsWith('v') || version.startsWith('V')) {
    throw new Error(`Invalid SemVer ${JSON.stringify(version)}: leading "v" is not allowed`);
  }
  if (version.includes('+')) {
    throw new Error(`Invalid SemVer ${JSON.stringify(version)}: build metadata ("+...") is not allowed`);
  }

  const dashIdx = version.indexOf('-');
  const core = dashIdx === -1 ? version : version.slice(0, dashIdx);
  const prerelease = dashIdx === -1 ? null : version.slice(dashIdx + 1);

  const coreParts = core.split('.');
  if (coreParts.length !== 3) {
    throw new Error(`Invalid SemVer ${JSON.stringify(version)}: core version must have X.Y.Z format`);
  }
  for (const part of coreParts) {
    if (!CORE_PART_RE.test(part)) {
      throw new Error(
        `Invalid SemVer ${JSON.stringify(version)}: numeric core component ${JSON.stringify(part)} is invalid`
      );
    }
  }

  if (prerelease !== null) {
    if (prerelease.length === 0) {
      throw new Error(`Invalid SemVer ${JSON.stringify(version)}: prerelease suffix must not be empty`);
    }
    const ids = prerelease.split('.');
    for (const id of ids) {
      if (id.length === 0) {
        throw new Error(
          `Invalid SemVer ${JSON.stringify(version)}: prerelease contains an empty identifier`
        );
      }
      if (!PRERELEASE_ALNUM_RE.test(id)) {
        throw new Error(
          `Invalid SemVer ${JSON.stringify(version)}: prerelease identifier ${JSON.stringify(id)} contains invalid characters`
        );
      }
      if (!HAS_NON_DIGIT_RE.test(id) && !CORE_PART_RE.test(id)) {
        throw new Error(
          `Invalid SemVer ${JSON.stringify(version)}: numeric prerelease identifier ${JSON.stringify(id)} must not have leading zeros`
        );
      }
    }
  }

  return {
    version,
    distTag: prerelease !== null ? 'next' : 'latest',
  };
}

/**
 * Strictly parse and validate CLI arguments.
 */
export function parseArgs(argv = process.argv.slice(2)) {
  if (!Array.isArray(argv)) {
    throw new Error('CLI arguments must be an array');
  }

  const valueFlags = new Set(['--version', '--archives', '--out', '--repo-root']);
  const seen = new Set();
  const parsed = {
    version: null,
    archives: null,
    out: null,
    repoRoot: DEFAULT_REPO_ROOT,
    pack: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const token = argv[i];
    if (typeof token !== 'string') {
      throw new Error(`CLI argument at index ${i} must be a string`);
    }
    if (!token.startsWith('-')) {
      throw new Error(`Unexpected positional argument: ${JSON.stringify(token)}`);
    }
    if (token === '-' || token === '--') {
      throw new Error(`Unexpected argument: ${JSON.stringify(token)}`);
    }

    const eqIdx = token.indexOf('=');
    const flag = eqIdx === -1 ? token : token.slice(0, eqIdx);
    const inlineValue = eqIdx === -1 ? null : token.slice(eqIdx + 1);

    if (flag === '--pack') {
      if (inlineValue !== null) {
        throw new Error('Flag --pack does not accept a value');
      }
      if (seen.has(flag)) {
        throw new Error(`Duplicate flag: ${flag}`);
      }
      seen.add(flag);
      parsed.pack = true;
      continue;
    }

    if (!valueFlags.has(flag)) {
      throw new Error(`Unknown flag: ${flag}`);
    }
    if (seen.has(flag)) {
      throw new Error(`Duplicate flag: ${flag}`);
    }
    seen.add(flag);

    let value;
    if (inlineValue !== null) {
      if (inlineValue.length === 0) {
        throw new Error(`Missing value for flag: ${flag}`);
      }
      value = inlineValue;
    } else {
      if (i + 1 >= argv.length) {
        throw new Error(`Missing value for flag: ${flag}`);
      }
      const next = argv[i + 1];
      if (typeof next !== 'string' || next.length === 0 || next.startsWith('-')) {
        throw new Error(`Missing value for flag: ${flag}`);
      }
      value = next;
      i += 1;
    }

    if (flag === '--version') {
      parsed.version = value;
    } else if (flag === '--archives') {
      parsed.archives = value;
    } else if (flag === '--out') {
      parsed.out = value;
    } else if (flag === '--repo-root') {
      parsed.repoRoot = value;
    }
  }

  const missing = [];
  if (parsed.version === null) {
    missing.push('--version');
  }
  if (parsed.archives === null) {
    missing.push('--archives');
  }
  if (parsed.out === null) {
    missing.push('--out');
  }
  if (missing.length > 0) {
    throw new Error(`Missing required flag(s): ${missing.join(', ')}`);
  }

  validateSemver(parsed.version);

  return parsed;
}

function isZeroBlock(buf, offset) {
  for (let i = 0; i < 512; i += 1) {
    if (buf[offset + i] !== 0) {
      return false;
    }
  }
  return true;
}

function align512(size) {
  if (size === 0) {
    return 0;
  }
  const rem = size % 512;
  return rem === 0 ? size : size + (512 - rem);
}

function parseTarOctal(header, start, length, { allowBase256 = false, field }) {
  const slice = header.subarray(start, start + length);
  if (allowBase256 && (slice[0] & 0x80) !== 0) {
    if ((slice[0] & 0x40) !== 0) {
      throw new Error(`Tar header ${field} uses disallowed negative base-256 encoding`);
    }
    let value = BigInt(slice[0] & 0x7f);
    for (let i = 1; i < slice.length; i += 1) {
      value = (value << 8n) | BigInt(slice[i]);
    }
    if (value > BigInt(Number.MAX_SAFE_INTEGER)) {
      throw new Error(`Tar header ${field} exceeds safe integer range`);
    }
    return Number(value);
  }

  const nulIdx = slice.indexOf(0x00);
  const raw = (nulIdx === -1 ? slice : slice.subarray(0, nulIdx)).toString('ascii');
  const trimmed = raw.replace(/^ +| +$/g, '');
  if (!/^[0-7]+$/.test(trimmed)) {
    throw new Error(`Invalid octal value for tar header ${field}: ${JSON.stringify(raw)}`);
  }
  const parsed = parseInt(trimmed, 8);
  if (!Number.isSafeInteger(parsed) || parsed < 0) {
    throw new Error(`Tar header ${field} is out of safe integer range`);
  }
  return parsed;
}

function verifyTarChecksum(header, offset) {
  const expected = parseTarOctal(header, 148, 8, { allowBase256: false, field: 'checksum' });
  let unsignedSum = 0;
  let signedSum = 0;
  for (let i = 0; i < 512; i += 1) {
    const b = i >= 148 && i < 156 ? 0x20 : header[i];
    unsignedSum += b;
    signedSum += b < 128 ? b : b - 256;
  }
  if (unsignedSum !== expected && signedSum !== expected) {
    throw new Error(
      `Invalid tar header checksum at offset ${offset}: expected ${expected}, computed ${unsignedSum}`
    );
  }
}

function readTarHeaderString(header, start, length, fieldName) {
  const slice = header.subarray(start, start + length);
  const nulIdx = slice.indexOf(0x00);
  if (nulIdx === -1) {
    return slice.toString('utf8');
  }
  for (let i = nulIdx + 1; i < slice.length; i += 1) {
    if (slice[i] !== 0x00) {
      throw new Error(`Tar header ${fieldName} contains non-NUL bytes after NUL terminator`);
    }
  }
  return slice.subarray(0, nulIdx).toString('utf8');
}

function parsePaxRecords(payloadBuf) {
  const records = Object.create(null);
  let pos = 0;
  while (pos < payloadBuf.length) {
    const spaceIdx = payloadBuf.indexOf(0x20, pos);
    if (spaceIdx === -1 || spaceIdx === pos) {
      throw new Error(`Malformed PAX extended header at offset ${pos}: missing record length`);
    }
    const lenStr = payloadBuf.subarray(pos, spaceIdx).toString('ascii');
    if (!/^[1-9][0-9]*$/.test(lenStr)) {
      throw new Error(`Malformed PAX extended header length: ${JSON.stringify(lenStr)}`);
    }
    const recordLen = Number(lenStr);
    if (
      !Number.isSafeInteger(recordLen) ||
      recordLen <= spaceIdx - pos + 1 ||
      pos + recordLen > payloadBuf.length
    ) {
      throw new Error(`Invalid PAX record length ${recordLen} at offset ${pos}`);
    }
    const recordEnd = pos + recordLen;
    if (payloadBuf[recordEnd - 1] !== 0x0a) {
      throw new Error(`Malformed PAX extended header at offset ${pos}: record missing trailing LF`);
    }
    const body = payloadBuf.subarray(spaceIdx + 1, recordEnd - 1);
    const eqIdx = body.indexOf(0x3d);
    if (eqIdx === -1 || eqIdx === 0) {
      throw new Error(`Malformed PAX extended header at offset ${pos}: missing keyword=value`);
    }
    const keyBuf = body.subarray(0, eqIdx);
    const valBuf = body.subarray(eqIdx + 1);
    if (keyBuf.includes(0x00)) {
      throw new Error('Malformed PAX extended header: NUL byte in keyword');
    }
    const key = keyBuf.toString('utf8');
    if (key.startsWith('GNU.sparse.')) {
      throw new Error(
        `Tar archive PAX header contains disallowed sparse keyword ${JSON.stringify(key)}`
      );
    }
    const value = valBuf.toString('utf8');
    records[key] = value;
    pos = recordEnd;
  }
  return records;
}

function validateTarMemberPath(memberPath, allowSubpaths) {
  if (typeof memberPath !== 'string' || memberPath.length === 0) {
    throw new Error('Tar archive contains an empty member path');
  }
  if (memberPath.includes('\0')) {
    throw new Error(`Tar member path contains NUL byte: ${JSON.stringify(memberPath)}`);
  }
  if (CONTROL_CHAR_RE.test(memberPath)) {
    throw new Error(`Tar member path contains control character: ${JSON.stringify(memberPath)}`);
  }
  if (memberPath.includes('\\')) {
    throw new Error(`Tar member path contains backslash: ${JSON.stringify(memberPath)}`);
  }
  if (memberPath.startsWith('/') || WINDOWS_DRIVE_RE.test(memberPath)) {
    throw new Error(`Tar member path is absolute: ${JSON.stringify(memberPath)}`);
  }
  if (memberPath.includes('..')) {
    throw new Error(`Tar member path contains parent-traversal "..": ${JSON.stringify(memberPath)}`);
  }

  if (!allowSubpaths) {
    if (memberPath.includes('/')) {
      throw new Error(`Tar member path contains forward slash: ${JSON.stringify(memberPath)}`);
    }
    if (memberPath.startsWith('.')) {
      throw new Error(`Tar member path starts with leading dot: ${JSON.stringify(memberPath)}`);
    }
    if (memberPath.includes(':')) {
      throw new Error(`Tar member path contains colon: ${JSON.stringify(memberPath)}`);
    }
    return;
  }

  if (memberPath.endsWith('/')) {
    throw new Error(`Tar member path must not end with "/": ${JSON.stringify(memberPath)}`);
  }
  const segments = memberPath.split('/');
  for (const segment of segments) {
    if (segment.length === 0) {
      throw new Error(`Tar member path contains empty segment: ${JSON.stringify(memberPath)}`);
    }
    if (segment.startsWith('.')) {
      throw new Error(
        `Tar member path contains leading-dot segment ${JSON.stringify(segment)}: ${JSON.stringify(memberPath)}`
      );
    }
    if (segment.includes(':') || WINDOWS_DRIVE_RE.test(segment)) {
      throw new Error(`Tar member path contains colon: ${JSON.stringify(memberPath)}`);
    }
  }
}

function describeDisallowedTypeflag(byte) {
  const ch = String.fromCharCode(byte);
  if (ch === '1') return 'hardlink ("1")';
  if (ch === '2') return 'symlink ("2")';
  if (ch === '3') return 'character device ("3")';
  if (ch === '4') return 'block device ("4")';
  if (ch === '5') return 'directory ("5")';
  if (ch === '6') return 'FIFO ("6")';
  if (ch === 'K') return 'GNU longlink ("K")';
  return `unknown typeflag (0x${byte.toString(16).padStart(2, '0')})`;
}

/**
 * Pure-Node tar-gzip header inspector supporting POSIX, ustar, PAX ('x'/'g'),
 * and GNU longname ('L') headers. Fail-closed on symlinks, hardlinks, directories,
 * devices/FIFOs, unknown typeflags, non-empty linknames, traversal, duplicates,
 * and trailing non-zero data after EOF zero blocks.
 */
export function inspectTarGzBuffer(gzBuffer, options = {}) {
  let rawGz;
  if (Buffer.isBuffer(gzBuffer)) {
    rawGz = gzBuffer;
  } else if (gzBuffer instanceof Uint8Array) {
    rawGz = Buffer.from(gzBuffer.buffer, gzBuffer.byteOffset, gzBuffer.byteLength);
  } else {
    throw new Error('inspectTarGzBuffer requires a Buffer or Uint8Array');
  }

  let normalizedOpts;
  if (Array.isArray(options)) {
    normalizedOpts = {
      expectedMembers: options,
      allowSubpaths: options.some((m) => typeof m === 'string' && m.includes('/')),
    };
  } else if (options === undefined || options === null) {
    normalizedOpts = {};
  } else if (isPlainObject(options)) {
    normalizedOpts = options;
  } else {
    throw new Error('inspectTarGzBuffer options must be an object or array of expected member names');
  }

  const allowSubpaths = Boolean(normalizedOpts.allowSubpaths);
  const maxExpandedBytes = resolveMaxExpandedBytes(
    normalizedOpts.maxExpandedBytes,
    'maxExpandedBytes'
  );
  let expectedSet = null;
  if (normalizedOpts.expectedMembers !== undefined && normalizedOpts.expectedMembers !== null) {
    if (
      !Array.isArray(normalizedOpts.expectedMembers) ||
      !normalizedOpts.expectedMembers.every((m) => typeof m === 'string' && m.length > 0)
    ) {
      throw new Error('expectedMembers must be an array of non-empty strings');
    }
    expectedSet = new Set(normalizedOpts.expectedMembers);
    if (expectedSet.size !== normalizedOpts.expectedMembers.length) {
      throw new Error('expectedMembers must not contain duplicates');
    }
  }

  let tarBuf;
  try {
    tarBuf = gunzipSync(rawGz, { maxOutputLength: maxExpandedBytes });
  } catch (err) {
    if (
      err &&
      (err.code === 'ERR_BUFFER_TOO_LARGE' ||
        /cannot create a Buffer larger than|maxOutputLength/i.test(String(err.message || '')))
    ) {
      throw new Error(
        `Tar archive decompressed size exceeds maximum allowed limit (${maxExpandedBytes} bytes)`
      );
    }
    const detail = err && err.message ? err.message : String(err);
    throw new Error(`Failed to gunzip tar.gz buffer: ${detail}`);
  }
  if (tarBuf.length > maxExpandedBytes) {
    throw new Error(
      `Tar archive decompressed size exceeds maximum allowed limit (${maxExpandedBytes} bytes)`
    );
  }

  if (tarBuf.length === 0 || tarBuf.length % 512 !== 0) {
    throw new Error(
      `Invalid tar stream length ${tarBuf.length}: expected a non-empty multiple of 512 bytes`
    );
  }

  const entries = [];
  const seenNames = new Set();
  const globalPax = Object.create(null);
  let pendingPax = null;
  let pendingGnuLongName = null;
  let offset = 0;

  while (offset < tarBuf.length) {
    if (isZeroBlock(tarBuf, offset)) {
      if (pendingPax !== null || pendingGnuLongName !== null) {
        throw new Error('Tar archive contains dangling metadata header before end-of-archive');
      }
      for (let i = offset; i < tarBuf.length; i += 1) {
        if (tarBuf[i] !== 0) {
          throw new Error(`Tar archive contains non-zero trailing data at offset ${i} after zero block`);
        }
      }
      break;
    }

    const header = tarBuf.subarray(offset, offset + 512);
    verifyTarChecksum(header, offset);

    const typeflagByte = header[156];
    const typeflag = String.fromCharCode(typeflagByte);

    if (
      typeflagByte !== 0x30 &&
      typeflagByte !== 0x00 &&
      typeflagByte !== 0x78 &&
      typeflagByte !== 0x67 &&
      typeflagByte !== 0x4c
    ) {
      throw new Error(
        `Tar archive contains disallowed ${describeDisallowedTypeflag(typeflagByte)} entry at offset ${offset}`
      );
    }

    const headerLinkname = readTarHeaderString(header, 157, 100, 'linkname');
    if (headerLinkname.length > 0) {
      throw new Error(
        `Tar archive contains disallowed non-empty linkname ${JSON.stringify(headerLinkname)} at offset ${offset}`
      );
    }

    const headerSize = parseTarOctal(header, 124, 12, { allowBase256: true, field: 'size' });
    const paddedHeaderSize = align512(headerSize);

    if (typeflagByte === 0x78) {
      // PAX per-entry extended header ('x')
      if (pendingPax !== null) {
        throw new Error(`Tar archive contains duplicate PAX 'x' header at offset ${offset}`);
      }
      if (offset + 512 + paddedHeaderSize > tarBuf.length) {
        throw new Error(`Truncated PAX 'x' payload at offset ${offset}`);
      }
      const paxPayload = tarBuf.subarray(offset + 512, offset + 512 + headerSize);
      const paxRecords = parsePaxRecords(paxPayload);
      if (hasOwn(paxRecords, 'linkpath') && paxRecords.linkpath.length > 0) {
        throw new Error(
          `Tar archive PAX header contains disallowed non-empty linkpath ${JSON.stringify(paxRecords.linkpath)}`
        );
      }
      pendingPax = paxRecords;
      offset += 512 + paddedHeaderSize;
      continue;
    }

    if (typeflagByte === 0x67) {
      // PAX global extended header ('g')
      if (pendingPax !== null || pendingGnuLongName !== null) {
        throw new Error(`Tar archive contains PAX 'g' header while per-entry metadata is pending at offset ${offset}`);
      }
      if (offset + 512 + paddedHeaderSize > tarBuf.length) {
        throw new Error(`Truncated PAX 'g' payload at offset ${offset}`);
      }
      const paxPayload = tarBuf.subarray(offset + 512, offset + 512 + headerSize);
      const paxRecords = parsePaxRecords(paxPayload);
      for (const [key, value] of Object.entries(paxRecords)) {
        if (value === '') {
          delete globalPax[key];
        } else {
          globalPax[key] = value;
        }
      }
      if (hasOwn(globalPax, 'linkpath') && globalPax.linkpath.length > 0) {
        throw new Error(
          `Tar archive global PAX header contains disallowed non-empty linkpath ${JSON.stringify(globalPax.linkpath)}`
        );
      }
      offset += 512 + paddedHeaderSize;
      continue;
    }

    if (typeflagByte === 0x4c) {
      // GNU longname ('L')
      if (pendingGnuLongName !== null) {
        throw new Error(`Tar archive contains duplicate GNU longname 'L' header at offset ${offset}`);
      }
      if (headerSize === 0) {
        throw new Error(`Tar archive contains empty GNU longname 'L' header at offset ${offset}`);
      }
      if (offset + 512 + paddedHeaderSize > tarBuf.length) {
        throw new Error(`Truncated GNU longname 'L' payload at offset ${offset}`);
      }
      let rawLong = tarBuf.subarray(offset + 512, offset + 512 + headerSize);
      if (rawLong[rawLong.length - 1] === 0x00) {
        rawLong = rawLong.subarray(0, rawLong.length - 1);
      }
      if (rawLong.length === 0) {
        throw new Error(`Tar archive GNU longname 'L' header resolved to empty name at offset ${offset}`);
      }
      if (rawLong.includes(0x00)) {
        throw new Error(`Tar archive GNU longname 'L' header contains embedded NUL byte at offset ${offset}`);
      }
      pendingGnuLongName = rawLong.toString('utf8');
      offset += 512 + paddedHeaderSize;
      continue;
    }

    // Regular file ('0' or '\0')
    const headerMode = parseTarOctal(header, 100, 8, { allowBase256: false, field: 'mode' });
    const modeFileType = headerMode & 0o170000;
    if (modeFileType !== 0 && modeFileType !== 0o100000) {
      throw new Error(
        `Tar regular file entry at offset ${offset} has disallowed file mode type 0o${modeFileType.toString(8)}`
      );
    }

    if (
      (pendingPax !== null && hasOwn(pendingPax, 'linkpath') && pendingPax.linkpath.length > 0) ||
      (hasOwn(globalPax, 'linkpath') && globalPax.linkpath.length > 0)
    ) {
      throw new Error(`Tar entry at offset ${offset} carries disallowed PAX linkpath`);
    }

    const paxSizeStr =
      pendingPax !== null && hasOwn(pendingPax, 'size')
        ? pendingPax.size
        : hasOwn(globalPax, 'size')
          ? globalPax.size
          : null;

    let effectiveSize = headerSize;
    if (paxSizeStr !== null) {
      if (!CORE_PART_RE.test(paxSizeStr)) {
        throw new Error(`Invalid PAX size value ${JSON.stringify(paxSizeStr)} at offset ${offset}`);
      }
      const parsedPaxSize = Number(paxSizeStr);
      if (!Number.isSafeInteger(parsedPaxSize)) {
        throw new Error(`PAX size value ${paxSizeStr} exceeds safe integer range at offset ${offset}`);
      }
      if (headerSize !== 0 && headerSize !== parsedPaxSize && headerSize !== 0o77777777777) {
        throw new Error(
          `Conflicting tar header size (${headerSize}) and PAX size (${parsedPaxSize}) at offset ${offset}`
        );
      }
      effectiveSize = parsedPaxSize;
    }

    const paddedSize = align512(effectiveSize);
    if (offset + 512 + paddedSize > tarBuf.length) {
      throw new Error(`Truncated tar file payload at offset ${offset}`);
    }

    const hasPaxPath = pendingPax !== null && hasOwn(pendingPax, 'path');
    if (hasPaxPath && pendingGnuLongName !== null) {
      throw new Error(
        `Tar entry at offset ${offset} has ambiguous simultaneous PAX path and GNU longname`
      );
    }

    let memberPath;
    if (hasPaxPath) {
      memberPath = pendingPax.path;
    } else if (pendingGnuLongName !== null) {
      memberPath = pendingGnuLongName;
    } else if (hasOwn(globalPax, 'path')) {
      memberPath = globalPax.path;
    } else {
      const headerName = readTarHeaderString(header, 0, 100, 'name');
      const magic = header.subarray(257, 263).toString('latin1');
      if (magic === 'ustar\0') {
        const prefix = readTarHeaderString(header, 345, 155, 'prefix');
        memberPath = prefix.length > 0 ? `${prefix}/${headerName}` : headerName;
      } else {
        memberPath = headerName;
      }
    }

    pendingPax = null;
    pendingGnuLongName = null;

    validateTarMemberPath(memberPath, allowSubpaths);
    if (seenNames.has(memberPath)) {
      throw new Error(`Tar archive contains duplicate member: ${JSON.stringify(memberPath)}`);
    }
    seenNames.add(memberPath);

    entries.push({
      name: memberPath,
      mode: headerMode,
      size: effectiveSize,
      typeflag,
    });

    offset += 512 + paddedSize;
  }

  if (pendingPax !== null || pendingGnuLongName !== null) {
    throw new Error('Tar archive ended with dangling metadata header');
  }

  if (expectedSet !== null) {
    const missing = [...expectedSet].filter((name) => !seenNames.has(name)).sort();
    const extra = [...seenNames].filter((name) => !expectedSet.has(name)).sort();
    if (missing.length > 0 || extra.length > 0) {
      throw new Error(
        `Tar archive member mismatch (missing=${JSON.stringify(missing)}, extra=${JSON.stringify(extra)})`
      );
    }
  }

  return entries;
}

function loadAndValidatePlatforms(repoRoot) {
  const platformsPath = path.join(repoRoot, 'npm', 'platforms.json');
  const raw = assertRegularNonEmptyFile(platformsPath, 'platform manifest').toString('utf8');
  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    const detail = err && err.message ? err.message : String(err);
    throw new Error(`Invalid JSON in platform manifest "${platformsPath}": ${detail}`);
  }

  if (!Array.isArray(parsed) || parsed.length !== 5) {
    throw new Error(
      `Platform manifest "${platformsPath}" must be a 5-element array (found ${Array.isArray(parsed) ? parsed.length : typeof parsed})`
    );
  }

  const seenTargets = new Set();
  const seenPackageNames = new Set();
  const seenPackageDirs = new Set();
  const seenArchiveNames = new Set();
  const seenOsCpu = new Set();

  const validated = [];
  for (let i = 0; i < parsed.length; i += 1) {
    const entry = parsed[i];
    const ctx = `Platform manifest entry[${i}]`;
    if (!isPlainObject(entry)) {
      throw new Error(`${ctx} must be an object`);
    }

    const requiredFields = [
      'target',
      'packageName',
      'packageDir',
      'os',
      'cpu',
      'binaryName',
      'archiveName',
      'archiveFormat',
    ];
    for (const field of requiredFields) {
      if (typeof entry[field] !== 'string' || entry[field].length === 0) {
        throw new Error(`${ctx}.${field} must be a non-empty string`);
      }
      if (CONTROL_OR_WHITESPACE_RE.test(entry[field])) {
        throw new Error(`${ctx}.${field} must not contain whitespace or control characters`);
      }
    }

    if (!TARGET_TRIPLE_RE.test(entry.target)) {
      throw new Error(`${ctx}.target is invalid: ${JSON.stringify(entry.target)}`);
    }
    if (!NPM_PACKAGE_NAME_RE.test(entry.packageName)) {
      throw new Error(`${ctx}.packageName is invalid: ${JSON.stringify(entry.packageName)}`);
    }
    if (!PACKAGE_DIR_RE.test(entry.packageDir)) {
      throw new Error(
        `${ctx}.packageDir must match ^[a-z0-9-]+$: ${JSON.stringify(entry.packageDir)}`
      );
    }
    if (entry.packageDir === 'upstroke') {
      throw new Error(`${ctx}.packageDir must not collide with main package directory "upstroke"`);
    }
    if (!OS_CPU_RE.test(entry.os) || !OS_CPU_RE.test(entry.cpu)) {
      throw new Error(`${ctx} has invalid os/cpu: ${JSON.stringify(entry.os)}/${JSON.stringify(entry.cpu)}`);
    }
    if (entry.binaryName !== 'upstroke' && entry.binaryName !== 'upstroke.exe') {
      throw new Error(
        `${ctx}.binaryName must be strictly "upstroke" or "upstroke.exe", got ${JSON.stringify(entry.binaryName)}`
      );
    }
    if (entry.archiveFormat !== 'tar.gz' && entry.archiveFormat !== 'zip') {
      throw new Error(
        `${ctx}.archiveFormat must be strictly "tar.gz" or "zip", got ${JSON.stringify(entry.archiveFormat)}`
      );
    }
    assertSafeFlatFilename(entry.archiveName, `${ctx}.archiveName`);

    if (seenTargets.has(entry.target)) {
      throw new Error(`${ctx}: duplicate target ${JSON.stringify(entry.target)}`);
    }
    seenTargets.add(entry.target);

    if (seenPackageNames.has(entry.packageName)) {
      throw new Error(`${ctx}: duplicate packageName ${JSON.stringify(entry.packageName)}`);
    }
    seenPackageNames.add(entry.packageName);

    if (seenPackageDirs.has(entry.packageDir)) {
      throw new Error(`${ctx}: duplicate packageDir ${JSON.stringify(entry.packageDir)}`);
    }
    seenPackageDirs.add(entry.packageDir);

    if (seenArchiveNames.has(entry.archiveName)) {
      throw new Error(`${ctx}: duplicate archiveName ${JSON.stringify(entry.archiveName)}`);
    }
    seenArchiveNames.add(entry.archiveName);

    const osCpuKey = `${entry.os}:${entry.cpu}`;
    if (seenOsCpu.has(osCpuKey)) {
      throw new Error(`${ctx}: duplicate (os, cpu) pair (${entry.os}, ${entry.cpu})`);
    }
    seenOsCpu.add(osCpuKey);

    validated.push({
      target: entry.target,
      packageName: entry.packageName,
      packageDir: entry.packageDir,
      os: entry.os,
      cpu: entry.cpu,
      binaryName: entry.binaryName,
      archiveName: entry.archiveName,
      archiveFormat: entry.archiveFormat,
    });
  }

  return validated;
}

function loadAndValidateMainTemplate(repoRoot, platforms) {
  const templatePath = path.join(repoRoot, 'npm', 'upstroke', 'package.json');
  const raw = assertRegularNonEmptyFile(templatePath, 'main package template manifest').toString('utf8');
  let template;
  try {
    template = JSON.parse(raw);
  } catch (err) {
    const detail = err && err.message ? err.message : String(err);
    throw new Error(`Invalid JSON in main package template "${templatePath}": ${detail}`);
  }

  if (!isPlainObject(template)) {
    throw new Error(`Main package template "${templatePath}" must be a JSON object`);
  }
  if (template.name !== 'upstroke') {
    throw new Error(
      `Main package template "${templatePath}" must have name "upstroke", got ${JSON.stringify(template.name)}`
    );
  }

  if (hasOwn(template, 'dependencies')) {
    if (!isPlainObject(template.dependencies) || Object.keys(template.dependencies).length !== 0) {
      throw new Error(`Main package template "${templatePath}" must declare zero dependencies`);
    }
  }
  if (hasOwn(template, 'scripts')) {
    if (!isPlainObject(template.scripts) || Object.keys(template.scripts).length !== 0) {
      throw new Error(`Main package template "${templatePath}" must declare zero scripts`);
    }
  }
  if (hasOwn(template, 'main')) {
    throw new Error(`Main package template "${templatePath}" must not declare "main"`);
  }
  if (hasOwn(template, 'exports')) {
    throw new Error(`Main package template "${templatePath}" must not declare "exports"`);
  }
  if (hasOwn(template, 'private') && typeof template.private !== 'boolean') {
    throw new Error(
      `Main package template "${templatePath}" field "private" must be a boolean when present`
    );
  }

  if (!isPlainObject(template.repository) || template.repository.url !== EXPECTED_REPO_URL) {
    throw new Error(
      `Main package template "${templatePath}" repository.url must equal ${JSON.stringify(EXPECTED_REPO_URL)}`
    );
  }

  if (
    !isPlainObject(template.bin) ||
    Object.keys(template.bin).length !== 1 ||
    template.bin.upstroke !== 'bin/upstroke.js'
  ) {
    throw new Error(
      `Main package template "${templatePath}" must declare bin { "upstroke": "bin/upstroke.js" }`
    );
  }

  if (!isPlainObject(template.optionalDependencies)) {
    throw new Error(`Main package template "${templatePath}" must declare optionalDependencies`);
  }
  const templateOptKeys = new Set(Object.keys(template.optionalDependencies));
  const platformPkgNames = new Set(platforms.map((p) => p.packageName));
  const missingOpt = [...platformPkgNames].filter((name) => !templateOptKeys.has(name)).sort();
  const extraOpt = [...templateOptKeys].filter((name) => !platformPkgNames.has(name)).sort();
  if (missingOpt.length > 0 || extraOpt.length > 0) {
    throw new Error(
      `Main package template optionalDependencies mismatch (missing=${JSON.stringify(missingOpt)}, extra=${JSON.stringify(extraOpt)})`
    );
  }

  return template;
}

function runPythonZipExtractor(
  snapshotPath,
  originalArchivePath,
  extractDir,
  expectedFiles,
  maxExpandedBytes
) {
  const resolvedMaxBytes = resolveMaxExpandedBytes(maxExpandedBytes, 'maxExpandedBytes');
  const args = [
    '-I',
    '-c',
    PYTHON_ZIP_EXTRACT_SCRIPT,
    snapshotPath,
    extractDir,
    JSON.stringify(expectedFiles),
    String(resolvedMaxBytes),
  ];
  const candidates = ['python3', 'python'];
  for (let i = 0; i < candidates.length; i += 1) {
    const py = candidates[i];
    try {
      execFileSync(py, args, {
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
      });
      return;
    } catch (err) {
      if (err && err.code === 'ENOENT' && i < candidates.length - 1) {
        continue;
      }
      const stderr = err && typeof err.stderr === 'string' ? err.stderr.trim() : '';
      const detail = stderr || (err && err.message ? err.message : String(err));
      throw new Error(
        `Zip archive inspection/extraction failed for "${originalArchivePath}": ${detail}`
      );
    }
  }
}

function extractArchiveSafely(
  entry,
  snapshotPath,
  originalArchivePath,
  archiveBytes,
  extractDir,
  expectedMembers,
  maxExpandedBytes
) {
  const resolvedMaxBytes = resolveMaxExpandedBytes(maxExpandedBytes, 'maxExpandedBytes');
  if (entry.archiveFormat === 'tar.gz') {
    try {
      inspectTarGzBuffer(archiveBytes, {
        allowSubpaths: false,
        expectedMembers,
        maxExpandedBytes: resolvedMaxBytes,
      });
    } catch (err) {
      const detail = err && err.message ? err.message : String(err);
      throw new Error(`Tar archive inspection failed for "${originalArchivePath}": ${detail}`);
    }
    try {
      execFileSync('tar', ['-xzf', snapshotPath, '-C', extractDir], {
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
      });
    } catch (err) {
      const stderr = err && typeof err.stderr === 'string' ? err.stderr.trim() : '';
      const detail = stderr || (err && err.message ? err.message : String(err));
      throw new Error(`tar extraction failed for "${originalArchivePath}": ${detail}`);
    }
    return;
  }

  if (entry.archiveFormat === 'zip') {
    runPythonZipExtractor(
      snapshotPath,
      originalArchivePath,
      extractDir,
      expectedMembers,
      resolvedMaxBytes
    );
    return;
  }

  throw new Error(`Unsupported archiveFormat ${JSON.stringify(entry.archiveFormat)}`);
}

function buildPlatformPackageManifest(entry, version) {
  return {
    name: entry.packageName,
    version,
    description: `Platform binary for upstroke (${entry.target})`,
    license: 'Apache-2.0',
    homepage: EXPECTED_HOMEPAGE,
    bugs: {
      url: EXPECTED_BUGS_URL,
    },
    repository: {
      type: 'git',
      url: EXPECTED_REPO_URL,
      directory: 'npm',
    },
    os: [entry.os],
    cpu: [entry.cpu],
    preferUnplugged: true,
    files: ['bin', 'LICENSE', 'NOTICE', 'THIRD-PARTY-NOTICES.txt', 'README.md'],
  };
}

function buildPlatformReadme(entry) {
  return [
    `# ${entry.packageName}`,
    '',
    `Prebuilt platform binary for \`upstroke\` targeting Rust triple \`${entry.target}\` (\`${entry.os}\` / \`${entry.cpu}\`).`,
    '',
    'This package is an internal platform package and is not intended to be installed directly.',
    'Install the main `upstroke` package instead:',
    '',
    '```bash',
    'npm install -g upstroke',
    '```',
    '',
    `See [${EXPECTED_HOMEPAGE}](${EXPECTED_HOMEPAGE}) for documentation, source code, and license terms.`,
    '',
  ].join('\n');
}

function buildMainPackageManifest(template, platforms, version) {
  const manifest = structuredClone(template);
  delete manifest.private;
  manifest.version = version;
  const optionalDependencies = {};
  for (const entry of platforms) {
    Object.defineProperty(optionalDependencies, entry.packageName, {
      value: version,
      enumerable: true,
      writable: true,
      configurable: true,
    });
  }
  manifest.optionalDependencies = optionalDependencies;
  return manifest;
}

function buildCleanNpmEnv(npmCacheDir) {
  const env = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (
      /^npm_config_(cache|loglevel|silent|update_notifier|fund|audit|ignore_scripts)$/i.test(key)
    ) {
      continue;
    }
    if (value !== undefined) {
      env[key] = value;
    }
  }
  env.npm_config_cache = npmCacheDir;
  env.npm_config_update_notifier = 'false';
  env.npm_config_fund = 'false';
  env.npm_config_audit = 'false';
  env.npm_config_ignore_scripts = 'true';
  return env;
}

function runNpmPack(
  pkgDir,
  tarballsDir,
  npmEnv,
  expectedName,
  expectedVersion,
  platform = process.platform
) {
  assertPackSupportedOnPlatform(platform);
  const packArgs = ['pack', '--pack-destination', tarballsDir, '--json'];

  let stdout;
  try {
    stdout = execFileSync('npm', packArgs, {
      cwd: pkgDir,
      env: npmEnv,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
    });
  } catch (err) {
    const stderr = err && typeof err.stderr === 'string' ? err.stderr.trim() : '';
    const detail = stderr || (err && err.message ? err.message : String(err));
    throw new Error(`npm pack failed for "${expectedName}" in "${pkgDir}": ${detail}`);
  }

  let parsed;
  try {
    parsed = JSON.parse(stdout.trim());
  } catch (err) {
    const detail = err && err.message ? err.message : String(err);
    throw new Error(`Failed to parse npm pack --json output for "${expectedName}": ${detail}`);
  }

  if (!Array.isArray(parsed) || parsed.length !== 1 || !isPlainObject(parsed[0])) {
    throw new Error(`Unexpected npm pack --json output shape for "${expectedName}"`);
  }

  const record = parsed[0];
  if (record.name !== expectedName || record.version !== expectedVersion) {
    throw new Error(
      `npm pack metadata mismatch: expected ${expectedName}@${expectedVersion}, got ${record.name}@${record.version}`
    );
  }
  assertSafeFlatFilename(record.filename, `npm pack tarball filename for ${expectedName}`);
  if (!record.filename.endsWith('.tgz')) {
    throw new Error(
      `Unexpected tarball extension for "${expectedName}": ${JSON.stringify(record.filename)}`
    );
  }

  return record.filename;
}

/**
 * Validate inputs, extract and verify release archives, stage all 6 npm packages,
 * optionally pack and verify tarballs, and write deterministic manifest.json.
 */
export function stagePackages(options) {
  if (!isPlainObject(options)) {
    throw new Error('stagePackages requires an options object');
  }

  const rawVersion = options.version;
  const rawArchives = options.archivesDir !== undefined ? options.archivesDir : options.archives;
  const rawOut = options.outDir !== undefined ? options.outDir : options.out;
  const rawRepoRoot = options.repoRoot !== undefined ? options.repoRoot : DEFAULT_REPO_ROOT;
  const pack = Boolean(options.pack);
  const publishPlatform = options.platform !== undefined ? options.platform : process.platform;
  if (typeof publishPlatform !== 'string' || publishPlatform.length === 0) {
    throw new Error('stagePackages option platform must be a non-empty string when provided');
  }
  const maxArchiveExpandedBytes = resolveMaxExpandedBytes(
    options.maxArchiveExpandedBytes,
    'maxArchiveExpandedBytes'
  );

  const { version, distTag } = validateSemver(rawVersion);

  if (typeof rawArchives !== 'string' || rawArchives.length === 0) {
    throw new Error('stagePackages requires a non-empty archives directory path');
  }
  if (typeof rawOut !== 'string' || rawOut.length === 0) {
    throw new Error('stagePackages requires a non-empty out directory path');
  }
  if (typeof rawRepoRoot !== 'string' || rawRepoRoot.length === 0) {
    throw new Error('stagePackages requires a non-empty repoRoot directory path');
  }

  if (pack) {
    assertPackSupportedOnPlatform(publishPlatform);
  }

  const repoRoot = path.resolve(rawRepoRoot);
  const archivesDir = path.resolve(rawArchives);
  const outDir = path.resolve(rawOut);

  // Refuse --out early if it is a filesystem root, CWD/ancestor, non-directory,
  // non-empty directory, or under an unwritable parent on POSIX.
  assertOutDirReady(outDir);
  assertOutParentWritableEarly(outDir);

  let repoRootStat;
  try {
    repoRootStat = fs.statSync(repoRoot);
  } catch (err) {
    const detail = err && err.message ? err.message : String(err);
    throw new Error(`Invalid --repo-root "${repoRoot}": ${detail}`);
  }
  if (!repoRootStat.isDirectory()) {
    throw new Error(`--repo-root "${repoRoot}" must be a directory`);
  }

  let archivesStat;
  try {
    archivesStat = fs.statSync(archivesDir);
  } catch (err) {
    const detail = err && err.message ? err.message : String(err);
    throw new Error(`Invalid --archives "${archivesDir}": ${detail}`);
  }
  if (!archivesStat.isDirectory()) {
    throw new Error(`--archives "${archivesDir}" must be a directory`);
  }

  // Validate platform manifest and main package template.
  const platforms = loadAndValidatePlatforms(repoRoot);
  const mainTemplate = loadAndValidateMainTemplate(repoRoot, platforms);

  // Verify and LF-normalize repository root LICENSE, NOTICE, launcher shim, and main README.
  const rootLicensePath = path.join(repoRoot, 'LICENSE');
  const rootLicenseBytes = normalizeCrlfToLf(
    assertRegularNonEmptyFile(rootLicensePath, 'repository LICENSE'),
    `repository LICENSE "${rootLicensePath}"`
  );
  const rootNoticePath = path.join(repoRoot, 'NOTICE');
  const rootNoticeBytes = normalizeCrlfToLf(
    assertRegularNonEmptyFile(rootNoticePath, 'repository NOTICE'),
    `repository NOTICE "${rootNoticePath}"`
  );
  const launcherPath = path.join(repoRoot, 'npm', 'upstroke', 'bin', 'upstroke.js');
  const launcherBytes = normalizeCrlfToLf(
    assertRegularNonEmptyFile(launcherPath, 'launcher shim'),
    `launcher shim "${launcherPath}"`
  );
  const mainReadmePath = path.join(repoRoot, 'npm', 'upstroke', 'README.md');
  const mainReadmeBytes = normalizeCrlfToLf(
    assertRegularNonEmptyFile(mainReadmePath, 'main package README'),
    `main package README "${mainReadmePath}"`
  );

  // Verify all 5 expected archives exist as regular non-empty files before staging anything.
  const archiveInputs = platforms.map((entry) => {
    const archivePath = path.join(archivesDir, entry.archiveName);
    let stat;
    try {
      stat = fs.lstatSync(archivePath);
    } catch (err) {
      const detail = err && err.message ? err.message : String(err);
      throw new Error(`Missing expected release archive "${archivePath}": ${detail}`);
    }
    if (!stat.isFile()) {
      throw new Error(`Expected release archive "${archivePath}" must be a regular file`);
    }
    if (stat.size <= 0) {
      throw new Error(`Expected release archive "${archivePath}" must not be empty`);
    }
    return { entry, archivePath };
  });

  // Stage into an isolated temp workspace so --out remains untouched if any check fails.
  const workDir = fs.mkdtempSync(path.join(os.tmpdir(), 'upstroke-stage-work-'));
  try {
    const workPackagesDir = path.join(workDir, 'packages');
    fs.mkdirSync(workPackagesDir, { recursive: true });

    const stagedItems = [];

    for (const { entry, archivePath } of archiveInputs) {
      const archiveBytes = assertRegularNonEmptyFile(archivePath, `release archive ${entry.archiveName}`);
      const archiveSha256 = sha256Hex(archiveBytes);
      const expectedMembers = [entry.binaryName, 'LICENSE', 'NOTICE', 'THIRD-PARTY-NOTICES.txt'];
      const expectedSet = new Set(expectedMembers);

      let binaryBytes;
      let extractedLicense;
      let extractedNotice;
      let extractedThirdPartyNotices;
      let binarySha256;

      const extractDir = fs.mkdtempSync(path.join(os.tmpdir(), 'upstroke-stage-extract-'));
      try {
        const snapshotDir = fs.mkdtempSync(path.join(os.tmpdir(), 'upstroke-stage-snapshot-'));
        try {
          const snapshotPath = path.join(snapshotDir, entry.archiveName);
          writeFileExactMode(snapshotPath, archiveBytes, 0o600);
          extractArchiveSafely(
            entry,
            snapshotPath,
            archivePath,
            archiveBytes,
            extractDir,
            expectedMembers,
            maxArchiveExpandedBytes
          );
        } finally {
          fs.rmSync(snapshotDir, { recursive: true, force: true });
        }

        const actualNames = fs.readdirSync(extractDir);
        const actualSet = new Set(actualNames);
        const missing = expectedMembers.filter((name) => !actualSet.has(name)).sort();
        const extra = actualNames.filter((name) => !expectedSet.has(name)).sort();
        if (missing.length > 0 || extra.length > 0 || actualNames.length !== expectedMembers.length) {
          throw new Error(
            `Post-extraction member mismatch for "${entry.archiveName}" (missing=${JSON.stringify(missing)}, extra=${JSON.stringify(extra)})`
          );
        }

        for (const memberName of expectedMembers) {
          const memberPath = path.join(extractDir, memberName);
          const memberStat = fs.lstatSync(memberPath);
          if (!memberStat.isFile()) {
            throw new Error(
              `Extracted member "${memberName}" from "${entry.archiveName}" is not a regular file`
            );
          }
          if (memberStat.size <= 0) {
            throw new Error(
              `Extracted member "${memberName}" from "${entry.archiveName}" must not be empty`
            );
          }
        }

        extractedLicense = fs.readFileSync(path.join(extractDir, 'LICENSE'));
        if (Buffer.compare(extractedLicense, rootLicenseBytes) !== 0) {
          throw new Error(
            `Extracted LICENSE in "${entry.archiveName}" is not byte-identical to repository LICENSE`
          );
        }

        extractedNotice = fs.readFileSync(path.join(extractDir, 'NOTICE'));
        if (Buffer.compare(extractedNotice, rootNoticeBytes) !== 0) {
          throw new Error(
            `Extracted NOTICE in "${entry.archiveName}" is not byte-identical to repository NOTICE`
          );
        }

        extractedThirdPartyNotices = fs.readFileSync(
          path.join(extractDir, 'THIRD-PARTY-NOTICES.txt')
        );
        if (extractedThirdPartyNotices.length === 0) {
          throw new Error(
            `Extracted THIRD-PARTY-NOTICES.txt in "${entry.archiveName}" must not be empty`
          );
        }

        binaryBytes = fs.readFileSync(path.join(extractDir, entry.binaryName));
        if (binaryBytes.length === 0) {
          throw new Error(
            `Extracted binary "${entry.binaryName}" in "${entry.archiveName}" must not be empty`
          );
        }
        assertExpectedBinaryMagic(binaryBytes, entry);
        binarySha256 = sha256Hex(binaryBytes);
      } finally {
        fs.rmSync(extractDir, { recursive: true, force: true });
      }

      // Stage platform package directory.
      const pkgDir = path.join(workPackagesDir, entry.packageDir);
      const binDir = path.join(pkgDir, 'bin');
      fs.mkdirSync(binDir, { recursive: true });

      const platformManifest = buildPlatformPackageManifest(entry, version);
      writeFileExactMode(
        path.join(pkgDir, 'package.json'),
        `${JSON.stringify(platformManifest, null, 2)}\n`,
        0o644
      );
      const binMode = entry.os === 'win32' ? 0o644 : 0o755;
      writeFileExactMode(path.join(binDir, entry.binaryName), binaryBytes, binMode);
      writeFileExactMode(path.join(pkgDir, 'LICENSE'), extractedLicense, 0o644);
      writeFileExactMode(path.join(pkgDir, 'NOTICE'), extractedNotice, 0o644);
      writeFileExactMode(
        path.join(pkgDir, 'THIRD-PARTY-NOTICES.txt'),
        extractedThirdPartyNotices,
        0o644
      );
      writeFileExactMode(path.join(pkgDir, 'README.md'), buildPlatformReadme(entry), 0o644);

      stagedItems.push({
        workPkgDir: pkgDir,
        expectedTarMembers: [
          'package/package.json',
          `package/bin/${entry.binaryName}`,
          'package/LICENSE',
          'package/NOTICE',
          'package/THIRD-PARTY-NOTICES.txt',
          'package/README.md',
        ],
        executableTarMember: entry.os === 'win32' ? null : `package/bin/${entry.binaryName}`,
        manifestEntry: {
          name: entry.packageName,
          version,
          role: 'platform',
          target: entry.target,
          os: entry.os,
          cpu: entry.cpu,
          packageDir: `packages/${entry.packageDir}`,
          binaryPath: `bin/${entry.binaryName}`,
          binarySha256,
          archiveName: entry.archiveName,
          archiveSha256,
          tarball: null,
          integrity: null,
        },
      });
    }

    // Stage main `upstroke` package last.
    const mainPkgDir = path.join(workPackagesDir, 'upstroke');
    const mainBinDir = path.join(mainPkgDir, 'bin');
    fs.mkdirSync(mainBinDir, { recursive: true });

    const stagedMainManifest = buildMainPackageManifest(mainTemplate, platforms, version);
    writeFileExactMode(
      path.join(mainPkgDir, 'package.json'),
      `${JSON.stringify(stagedMainManifest, null, 2)}\n`,
      0o644
    );
    writeFileExactMode(path.join(mainBinDir, 'upstroke.js'), launcherBytes, 0o755);
    writeFileExactMode(path.join(mainPkgDir, 'LICENSE'), rootLicenseBytes, 0o644);
    writeFileExactMode(path.join(mainPkgDir, 'NOTICE'), rootNoticeBytes, 0o644);
    writeFileExactMode(path.join(mainPkgDir, 'README.md'), mainReadmeBytes, 0o644);

    stagedItems.push({
      workPkgDir: mainPkgDir,
      expectedTarMembers: [
        'package/package.json',
        'package/bin/upstroke.js',
        'package/LICENSE',
        'package/NOTICE',
        'package/README.md',
      ],
      executableTarMember: 'package/bin/upstroke.js',
      manifestEntry: {
        name: 'upstroke',
        version,
        role: 'main',
        target: null,
        os: null,
        cpu: null,
        packageDir: 'packages/upstroke',
        binaryPath: 'bin/upstroke.js',
        binarySha256: null,
        archiveName: null,
        archiveSha256: null,
        tarball: null,
        integrity: null,
      },
    });

    // Optionally pack all 6 packages (5 platform packages first, then `upstroke` last).
    let workTarballsDir = null;
    if (pack) {
      workTarballsDir = path.join(workDir, 'tarballs');
      fs.mkdirSync(workTarballsDir, { recursive: true });

      const npmCacheDir = fs.mkdtempSync(path.join(os.tmpdir(), 'upstroke-npm-cache-'));
      try {
        const npmEnv = buildCleanNpmEnv(npmCacheDir);
        const seenTarballs = new Set();

        for (const item of stagedItems) {
          const filename = runNpmPack(
            item.workPkgDir,
            workTarballsDir,
            npmEnv,
            item.manifestEntry.name,
            version,
            publishPlatform
          );
          if (seenTarballs.has(filename)) {
            throw new Error(`Duplicate tarball filename produced by npm pack: ${filename}`);
          }
          seenTarballs.add(filename);

          const tarballPath = path.join(workTarballsDir, filename);
          const tarballBytes = assertRegularNonEmptyFile(
            tarballPath,
            `packed tarball for ${item.manifestEntry.name}`
          );
          const integrity = sriSha512(tarballBytes);

          const tarEntries = inspectTarGzBuffer(tarballBytes, {
            allowSubpaths: true,
            expectedMembers: item.expectedTarMembers,
            maxExpandedBytes: maxArchiveExpandedBytes,
          });

          if (item.executableTarMember !== null) {
            const binEntry = tarEntries.find((e) => e.name === item.executableTarMember);
            if (!binEntry) {
              throw new Error(
                `Packed tarball for "${item.manifestEntry.name}" is missing executable member "${item.executableTarMember}"`
              );
            }
            const permBits = binEntry.mode & 0o777;
            if (permBits !== 0o755) {
              throw new Error(
                `Packed tarball for "${item.manifestEntry.name}" has mode 0o${permBits.toString(8)} on "${item.executableTarMember}", expected 0o755`
              );
            }
          }

          item.manifestEntry.tarball = `tarballs/${filename}`;
          item.manifestEntry.integrity = integrity;
        }

        const actualTarballs = fs.readdirSync(workTarballsDir);
        if (
          actualTarballs.length !== seenTarballs.size ||
          !actualTarballs.every((name) => seenTarballs.has(name))
        ) {
          throw new Error(
            `Unexpected files in tarballs directory: ${JSON.stringify(actualTarballs.sort())}`
          );
        }
      } finally {
        fs.rmSync(npmCacheDir, { recursive: true, force: true });
      }
    }

    const manifest = {
      version,
      distTag,
      packages: stagedItems.map((item) => item.manifestEntry),
    };

    // Final fail-closed check before staging output on the same filesystem as --out.
    const latestOutDir = assertOutDirReady(outDir);
    const outParent = path.dirname(outDir);
    if (!latestOutDir.existed) {
      try {
        fs.mkdirSync(outParent, { recursive: true });
      } catch (err) {
        if (err && (err.code === 'EACCES' || err.code === 'EROFS' || err.code === 'EPERM')) {
          throw makeUnwritableParentError(outDir, outParent, err);
        }
        throw err;
      }
    }

    const manifestJson = `${JSON.stringify(manifest, null, 2)}\n`;
    const includeTarballs = pack && workTarballsDir !== null;

    let wrapperDir;
    try {
      wrapperDir = fs.mkdtempSync(path.join(outParent, '.upstroke-stage-publish-'));
    } catch (err) {
      if (err && (err.code === 'EACCES' || err.code === 'EROFS' || err.code === 'EPERM')) {
        throw makeUnwritableParentError(outDir, outParent, err);
      }
      throw err;
    }

    const publishDir = path.join(wrapperDir, 'out');
    let publishDirCommitted = false;
    let commitErr = null;
    try {
      fs.mkdirSync(publishDir, { mode: latestOutDir.existed ? 0o700 : 0o777 });
      moveDirectory(workPackagesDir, path.join(publishDir, 'packages'));
      if (includeTarballs) {
        moveDirectory(workTarballsDir, path.join(publishDir, 'tarballs'));
      }
      writeFileExactMode(path.join(publishDir, 'manifest.json'), manifestJson, 0o644);
      if (latestOutDir.existed && publishPlatform !== 'win32') {
        fs.chmodSync(publishDir, latestOutDir.mode);
      }

      if (!latestOutDir.existed) {
        fs.renameSync(publishDir, outDir);
        publishDirCommitted = true;
      } else if (publishPlatform !== 'win32') {
        fs.renameSync(publishDir, outDir);
        publishDirCommitted = true;
      } else {
        fs.rmdirSync(outDir);
        try {
          fs.renameSync(publishDir, outDir);
          publishDirCommitted = true;
        } catch (err) {
          const code = err && err.code;
          if (
            code !== 'EEXIST' &&
            code !== 'ENOTEMPTY' &&
            code !== 'EPERM' &&
            code !== 'EACCES'
          ) {
            try {
              fs.mkdirSync(outDir);
            } catch {
              // Best-effort recreation of the empty directory; preserve original error.
            }
          }
          throw err;
        }
      }
    } catch (err) {
      commitErr = err;
      throw err;
    } finally {
      if (!publishDirCommitted && process.platform !== 'win32') {
        try {
          fs.chmodSync(publishDir, 0o700);
        } catch {
          // Best-effort mode restoration before cleanup.
        }
      }
      try {
        fs.rmSync(wrapperDir, { recursive: true, force: true });
      } catch (cleanupErr) {
        if (commitErr === null) {
          throw cleanupErr;
        }
      }
    }

    return manifest;
  } finally {
    fs.rmSync(workDir, { recursive: true, force: true });
  }
}

function isDirectExecution() {
  if (!process.argv[1]) {
    return false;
  }
  try {
    const scriptRealPath = fs.realpathSync(SCRIPT_PATH);
    const entryRealPath = fs.realpathSync(path.resolve(process.argv[1]));
    if (process.platform === 'win32') {
      return scriptRealPath.toLowerCase() === entryRealPath.toLowerCase();
    }
    return scriptRealPath === entryRealPath;
  } catch {
    return false;
  }
}

if (isDirectExecution()) {
  try {
    const parsed = parseArgs(process.argv.slice(2));
    stagePackages(parsed);
  } catch (err) {
    const message = err && err.message ? err.message : String(err);
    process.stderr.write(`stage.mjs: ${message}\n`);
    process.exit(1);
  }
}
