import { strict as assert } from 'node:assert';
import { spawnSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { deflateRawSync, gunzipSync, gzipSync } from 'node:zlib';

import {
  MAX_ARCHIVE_EXPANDED_BYTES,
  assertExpectedBinaryMagic,
  assertPackSupportedOnPlatform,
  inspectTarGzBuffer,
  normalizeCrlfToLf,
  stagePackages,
} from '../stage.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..', '..');
const STAGE_SCRIPT_PATH = path.join(REPO_ROOT, 'npm', 'stage.mjs');
const PLATFORMS_PATH = path.join(REPO_ROOT, 'npm', 'platforms.json');
const ROOT_LICENSE_PATH = path.join(REPO_ROOT, 'LICENSE');
const ROOT_NOTICE_PATH = path.join(REPO_ROOT, 'NOTICE');
const SHIM_PATH = path.join(REPO_ROOT, 'npm', 'upstroke', 'bin', 'upstroke.js');
const MAIN_README_PATH = path.join(REPO_ROOT, 'npm', 'upstroke', 'README.md');
const MAIN_TEMPLATE_PATH = path.join(REPO_ROOT, 'npm', 'upstroke', 'package.json');

const STAGE_TIMEOUT_MS = 15_000;
const STAGE_PACK_TIMEOUT_MS = 60_000;
const EXPECTED_REPO_URL = 'git+https://github.com/sourcemaps/upstroke.git';

function normalizeReferenceLf(buf, label) {
  if (!buf.includes(0x0d)) {
    return buf;
  }
  const out = [];
  for (let i = 0; i < buf.length; i += 1) {
    if (buf[i] === 0x0d) {
      assert.ok(
        i + 1 < buf.length && buf[i + 1] === 0x0a,
        `Reference ${label} contains stray lone CR (0x0d) byte at offset ${i}`
      );
      continue;
    }
    out.push(buf[i]);
  }
  return Buffer.from(out);
}

const PLATFORMS = JSON.parse(fs.readFileSync(PLATFORMS_PATH, 'utf8'));
const ROOT_LICENSE_BYTES = normalizeReferenceLf(fs.readFileSync(ROOT_LICENSE_PATH), 'LICENSE');
const ROOT_NOTICE_BYTES = normalizeReferenceLf(fs.readFileSync(ROOT_NOTICE_PATH), 'NOTICE');
const ROOT_SHIM_BYTES = normalizeReferenceLf(fs.readFileSync(SHIM_PATH), 'npm/upstroke/bin/upstroke.js');
const ROOT_MAIN_README_BYTES = normalizeReferenceLf(
  fs.readFileSync(MAIN_README_PATH),
  'npm/upstroke/README.md'
);

const CRC32_TABLE = new Uint32Array(256);
for (let i = 0; i < 256; i += 1) {
  let c = i;
  for (let bit = 0; bit < 8; bit += 1) {
    c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  CRC32_TABLE[i] = c >>> 0;
}

function crc32(buf) {
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    crc = CRC32_TABLE[(crc ^ buf[i]) & 0xff] ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function sha256Hex(buf) {
  return createHash('sha256').update(buf).digest('hex');
}

function sriSha512(buf) {
  return `sha512-${createHash('sha512').update(buf).digest('base64')}`;
}

function withTempDirSync(prefix, fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  try {
    const childTmpDir = path.join(dir, 'child-tmp');
    fs.mkdirSync(childTmpDir);
    return fn(dir, childTmpDir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function writeAsciiField(buf, offset, length, value) {
  const bytes = Buffer.from(value, 'utf8');
  if (bytes.length > length) {
    throw new Error(`Tar field exceeds ${length} bytes: ${JSON.stringify(value)}`);
  }
  bytes.copy(buf, offset);
}

/**
 * Pure-Node POSIX ustar `.tar.gz` builder supporting regular files and symlinks.
 */
function buildTarGz(entries) {
  const chunks = [];
  const fixedMtimeOctal = `${(1700000000).toString(8).padStart(11, '0')}\0`;

  for (const entry of entries) {
    const typeflag = entry.typeflag ?? '0';
    const mode = entry.mode ?? (typeflag === '2' ? 0o777 : 0o644);
    const linkname = entry.linkname ?? '';
    const content =
      typeflag === '0'
        ? Buffer.isBuffer(entry.content)
          ? entry.content
          : Buffer.from(entry.content ?? '')
        : Buffer.alloc(0);

    const header = Buffer.alloc(512, 0);
    writeAsciiField(header, 0, 100, entry.name);
    writeAsciiField(header, 100, 8, `${(mode & 0o7777).toString(8).padStart(7, '0')}\0`);
    writeAsciiField(header, 108, 8, '0000000\0');
    writeAsciiField(header, 116, 8, '0000000\0');
    writeAsciiField(header, 124, 12, `${content.length.toString(8).padStart(11, '0')}\0`);
    writeAsciiField(header, 136, 12, fixedMtimeOctal);
    header.fill(0x20, 148, 156);
    header[156] = typeflag.charCodeAt(0);
    if (linkname.length > 0) {
      writeAsciiField(header, 157, 100, linkname);
    }
    writeAsciiField(header, 257, 6, 'ustar\0');
    writeAsciiField(header, 263, 2, '00');
    writeAsciiField(header, 265, 32, 'root\0');
    writeAsciiField(header, 297, 32, 'root\0');
    writeAsciiField(header, 329, 8, '0000000\0');
    writeAsciiField(header, 337, 8, '0000000\0');

    let sum = 0;
    for (let i = 0; i < 512; i += 1) {
      sum += header[i];
    }
    writeAsciiField(header, 148, 8, `${sum.toString(8).padStart(6, '0')}\0 `);

    chunks.push(header);
    if (content.length > 0) {
      chunks.push(content);
      const rem = content.length % 512;
      if (rem !== 0) {
        chunks.push(Buffer.alloc(512 - rem, 0));
      }
    }
  }

  // Two 512-byte zero blocks mark end-of-archive.
  chunks.push(Buffer.alloc(1024, 0));
  return gzipSync(Buffer.concat(chunks));
}

/**
 * Pure-Node STORED/DEFLATE `.zip` builder supporting Unix external file attributes
 * (regular files and Unix symlinks) and arbitrary raw member names.
 */
function buildZip(entries) {
  const localParts = [];
  const centralParts = [];
  let offset = 0;

  for (const entry of entries) {
    const nameBuf = Buffer.from(entry.name, 'utf8');
    const content = Buffer.isBuffer(entry.content)
      ? entry.content
      : Buffer.from(entry.content ?? '');
    const checksum = crc32(content);
    const useDeflate = Boolean(entry.deflate);
    const compressionMethod = useDeflate ? 8 : 0;
    const payload = useDeflate ? deflateRawSync(content) : content;
    const declaredUncompressedSize =
      entry.declaredSize !== undefined ? entry.declaredSize : content.length;
    const externalAttr = (entry.externalAttr ?? (0o100644 << 16)) >>> 0;

    const localHeader = Buffer.alloc(30);
    localHeader.writeUInt32LE(0x04034b50, 0);
    localHeader.writeUInt16LE(20, 4);
    localHeader.writeUInt16LE(0x0800, 6);
    localHeader.writeUInt16LE(compressionMethod, 8);
    localHeader.writeUInt16LE(0, 10);
    localHeader.writeUInt16LE(0x0021, 12);
    localHeader.writeUInt32LE(checksum, 14);
    localHeader.writeUInt32LE(payload.length, 18);
    localHeader.writeUInt32LE(declaredUncompressedSize, 22);
    localHeader.writeUInt16LE(nameBuf.length, 26);
    localHeader.writeUInt16LE(0, 28);

    localParts.push(localHeader, nameBuf, payload);

    const centralHeader = Buffer.alloc(46);
    centralHeader.writeUInt32LE(0x02014b50, 0);
    centralHeader.writeUInt16LE((3 << 8) | 20, 4);
    centralHeader.writeUInt16LE(20, 6);
    centralHeader.writeUInt16LE(0x0800, 8);
    centralHeader.writeUInt16LE(compressionMethod, 10);
    centralHeader.writeUInt16LE(0, 12);
    centralHeader.writeUInt16LE(0x0021, 14);
    centralHeader.writeUInt32LE(checksum, 16);
    centralHeader.writeUInt32LE(payload.length, 20);
    centralHeader.writeUInt32LE(declaredUncompressedSize, 24);
    centralHeader.writeUInt16LE(nameBuf.length, 28);
    centralHeader.writeUInt16LE(0, 30);
    centralHeader.writeUInt16LE(0, 32);
    centralHeader.writeUInt16LE(0, 34);
    centralHeader.writeUInt16LE(0, 36);
    centralHeader.writeUInt32LE(externalAttr, 38);
    centralHeader.writeUInt32LE(offset, 42);

    centralParts.push(centralHeader, nameBuf);
    offset += localHeader.length + nameBuf.length + payload.length;
  }

  const centralDirBuf = Buffer.concat(centralParts);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralDirBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);

  return Buffer.concat([...localParts, centralDirBuf, eocd]);
}

function parseTarOctal(header, start, length, allowBase256) {
  const slice = header.subarray(start, start + length);
  if (allowBase256 && (slice[0] & 0x80) !== 0) {
    let val = BigInt(slice[0] & 0x7f);
    for (let i = 1; i < slice.length; i += 1) {
      val = (val << 8n) | BigInt(slice[i]);
    }
    return Number(val);
  }
  const nulIdx = slice.indexOf(0);
  const text = (nulIdx === -1 ? slice : slice.subarray(0, nulIdx)).toString('ascii').trim();
  assert.match(text, /^[0-7]+$/, `Invalid tar octal value: ${JSON.stringify(text)}`);
  return Number.parseInt(text, 8);
}

function readTarString(header, start, length) {
  const slice = header.subarray(start, start + length);
  const nulIdx = slice.indexOf(0);
  return (nulIdx === -1 ? slice : slice.subarray(0, nulIdx)).toString('utf8');
}

function parsePaxHeaders(payload) {
  const records = Object.create(null);
  let pos = 0;
  while (pos < payload.length) {
    const spaceIdx = payload.indexOf(0x20, pos);
    assert.ok(spaceIdx > pos, 'Malformed PAX header record');
    const len = Number.parseInt(payload.subarray(pos, spaceIdx).toString('ascii'), 10);
    assert.ok(Number.isInteger(len) && len > spaceIdx - pos + 1 && pos + len <= payload.length);
    assert.strictEqual(payload[pos + len - 1], 0x0a, 'Malformed PAX header missing trailing LF');
    const body = payload.subarray(spaceIdx + 1, pos + len - 1);
    const eqIdx = body.indexOf(0x3d);
    assert.ok(eqIdx > 0, 'Malformed PAX keyword=value');
    const key = body.subarray(0, eqIdx).toString('utf8');
    const value = body.subarray(eqIdx + 1).toString('utf8');
    records[key] = value;
    pos += len;
  }
  return records;
}

/**
 * Independent pure-Node tar.gz reader for verifying packed npm tarballs
 * (exact members, regular-file types only, file modes, and contents).
 */
function readTarGzEntries(gzBuffer) {
  const tarBuf = gunzipSync(gzBuffer);
  assert.ok(tarBuf.length > 0 && tarBuf.length % 512 === 0, 'Invalid tar stream length');

  const entries = [];
  const seenNames = new Set();
  const globalPax = Object.create(null);
  let pendingPax = null;
  let pendingLongName = null;
  let offset = 0;

  while (offset < tarBuf.length) {
    const header = tarBuf.subarray(offset, offset + 512);
    let allZero = true;
    for (let i = 0; i < 512; i += 1) {
      if (header[i] !== 0) {
        allZero = false;
        break;
      }
    }
    if (allZero) {
      assert.strictEqual(pendingPax, null, 'Dangling PAX header at end of tar archive');
      assert.strictEqual(pendingLongName, null, 'Dangling GNU longname at end of tar archive');
      for (let i = offset; i < tarBuf.length; i += 1) {
        assert.strictEqual(tarBuf[i], 0, `Unexpected non-zero byte at tar offset ${i}`);
      }
      break;
    }

    const expectedChecksum = parseTarOctal(header, 148, 8, false);
    let unsignedSum = 0;
    let signedSum = 0;
    for (let i = 0; i < 512; i += 1) {
      const b = i >= 148 && i < 156 ? 0x20 : header[i];
      unsignedSum += b;
      signedSum += b < 128 ? b : b - 256;
    }
    assert.ok(
      unsignedSum === expectedChecksum || signedSum === expectedChecksum,
      `Tar checksum mismatch at offset ${offset}`
    );

    const typeflagByte = header[156];
    const headerSize = parseTarOctal(header, 124, 12, true);
    const align512 = (n) => (n === 0 ? 0 : Math.ceil(n / 512) * 512);

    if (typeflagByte === 0x78) {
      const padded = align512(headerSize);
      assert.ok(offset + 512 + padded <= tarBuf.length, 'Truncated PAX x header');
      const payload = tarBuf.subarray(offset + 512, offset + 512 + headerSize);
      pendingPax = parsePaxHeaders(payload);
      offset += 512 + padded;
      continue;
    }
    if (typeflagByte === 0x67) {
      const padded = align512(headerSize);
      assert.ok(offset + 512 + padded <= tarBuf.length, 'Truncated PAX g header');
      const payload = tarBuf.subarray(offset + 512, offset + 512 + headerSize);
      for (const [k, v] of Object.entries(parsePaxHeaders(payload))) {
        if (v === '') {
          delete globalPax[k];
        } else {
          globalPax[k] = v;
        }
      }
      offset += 512 + padded;
      continue;
    }
    if (typeflagByte === 0x4c) {
      const padded = align512(headerSize);
      assert.ok(offset + 512 + padded <= tarBuf.length, 'Truncated GNU longname header');
      let rawLong = tarBuf.subarray(offset + 512, offset + 512 + headerSize);
      if (rawLong.length > 0 && rawLong[rawLong.length - 1] === 0) {
        rawLong = rawLong.subarray(0, rawLong.length - 1);
      }
      pendingLongName = rawLong.toString('utf8');
      offset += 512 + padded;
      continue;
    }

    assert.ok(
      typeflagByte === 0x30 || typeflagByte === 0x00,
      `Unexpected non-regular tar typeflag 0x${typeflagByte.toString(16)} at offset ${offset}`
    );

    const mode = parseTarOctal(header, 100, 8, false);
    const paxSize =
      pendingPax && Object.prototype.hasOwnProperty.call(pendingPax, 'size')
        ? Number.parseInt(pendingPax.size, 10)
        : Object.prototype.hasOwnProperty.call(globalPax, 'size')
          ? Number.parseInt(globalPax.size, 10)
          : null;
    const size = paxSize !== null ? paxSize : headerSize;

    let name;
    if (pendingPax && Object.prototype.hasOwnProperty.call(pendingPax, 'path')) {
      name = pendingPax.path;
    } else if (pendingLongName !== null) {
      name = pendingLongName;
    } else if (Object.prototype.hasOwnProperty.call(globalPax, 'path')) {
      name = globalPax.path;
    } else {
      const baseName = readTarString(header, 0, 100);
      const magic = header.subarray(257, 263).toString('latin1');
      if (magic === 'ustar\0') {
        const prefix = readTarString(header, 345, 155);
        name = prefix.length > 0 ? `${prefix}/${baseName}` : baseName;
      } else {
        name = baseName;
      }
    }

    pendingPax = null;
    pendingLongName = null;

    assert.strictEqual(seenNames.has(name), false, `Duplicate tar member: ${name}`);
    seenNames.add(name);

    const paddedSize = align512(size);
    assert.ok(offset + 512 + paddedSize <= tarBuf.length, `Truncated tar entry payload: ${name}`);
    const data = Buffer.from(tarBuf.subarray(offset + 512, offset + 512 + size));
    entries.push({ name, mode, size, data });
    offset += 512 + paddedSize;
  }

  assert.strictEqual(pendingPax, null, 'Dangling PAX header at EOF');
  assert.strictEqual(pendingLongName, null, 'Dangling GNU longname at EOF');

  return entries;
}

/**
 * Populate `archivesDir` with synthetic release archives for all 5 platforms
 * (4 `.tar.gz` + 1 `.zip`), returning per-target expected digests and bytes.
 */
function createSyntheticArchives(archivesDir, overrides = {}) {
  fs.mkdirSync(archivesDir, { recursive: true });
  const fixtures = new Map();

  for (let i = 0; i < PLATFORMS.length; i += 1) {
    const entry = PLATFORMS[i];
    const override = overrides[entry.target] || {};
    if (override.omit) {
      continue;
    }

    let magicHeader;
    if (entry.os === 'linux') {
      magicHeader = Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01, 0x01, i + 1]);
    } else if (entry.os === 'darwin') {
      magicHeader = Buffer.from([0xcf, 0xfa, 0xed, 0xfe, 0x00, i + 1]);
    } else if (entry.os === 'win32') {
      magicHeader = Buffer.from([0x4d, 0x5a, 0x90, 0x00, 0x00, i + 1]);
    } else {
      throw new Error(`Unsupported synthetic fixture OS: ${entry.os}`);
    }

    const binaryBytes = Buffer.concat([
      magicHeader,
      Buffer.from(`synthetic-upstroke-binary:${entry.target}:${entry.packageName}\n`, 'utf8'),
    ]);
    const thirdPartyNoticesBytes = Buffer.from(
      `Third-party license notices for ${entry.target}\nComponent: synthetic-dep 1.0.0 (MIT OR Apache-2.0)\n`,
      'utf8'
    );

    const defaultEntries = [
      {
        name: entry.binaryName,
        content: binaryBytes,
        mode: entry.os === 'win32' ? 0o644 : 0o755,
      },
      {
        name: 'LICENSE',
        content: ROOT_LICENSE_BYTES,
        mode: 0o644,
      },
      {
        name: 'NOTICE',
        content: ROOT_NOTICE_BYTES,
        mode: 0o644,
      },
      {
        name: 'THIRD-PARTY-NOTICES.txt',
        content: thirdPartyNoticesBytes,
        mode: 0o644,
      },
    ];

    const finalEntries = override.mutateEntries
      ? override.mutateEntries(defaultEntries, entry)
      : defaultEntries;

    const archiveBytes =
      entry.archiveFormat === 'tar.gz' ? buildTarGz(finalEntries) : buildZip(finalEntries);
    const archivePath = path.join(archivesDir, entry.archiveName);
    fs.writeFileSync(archivePath, archiveBytes);

    fixtures.set(entry.target, {
      entry,
      archivePath,
      archiveBytes,
      archiveSha256: sha256Hex(archiveBytes),
      binaryBytes,
      binarySha256: sha256Hex(binaryBytes),
      thirdPartyNoticesBytes,
    });
  }

  return fixtures;
}

function toCrlfBuffer(lfBuf) {
  assert.strictEqual(lfBuf.includes(0x0d), false, 'Expected LF-only input buffer');
  const out = [];
  for (let i = 0; i < lfBuf.length; i += 1) {
    if (lfBuf[i] === 0x0a) {
      out.push(0x0d, 0x0a);
    } else {
      out.push(lfBuf[i]);
    }
  }
  const crlf = Buffer.from(out);
  assert.strictEqual(crlf.includes(0x0d), true, 'Expected CRLF conversion to introduce CR bytes');
  return crlf;
}

function createTempRepoRoot(destRoot, overrides = {}) {
  const npmDir = path.join(destRoot, 'npm');
  const mainPkgDir = path.join(npmDir, 'upstroke');
  const mainBinDir = path.join(mainPkgDir, 'bin');
  fs.mkdirSync(mainBinDir, { recursive: true });

  fs.copyFileSync(PLATFORMS_PATH, path.join(npmDir, 'platforms.json'));

  const template = JSON.parse(fs.readFileSync(MAIN_TEMPLATE_PATH, 'utf8'));
  const finalTemplate = overrides.mutateMainTemplate
    ? overrides.mutateMainTemplate(template)
    : template;
  fs.writeFileSync(
    path.join(mainPkgDir, 'package.json'),
    `${JSON.stringify(finalTemplate, null, 2)}\n`,
    'utf8'
  );

  fs.writeFileSync(path.join(destRoot, 'LICENSE'), overrides.licenseBytes ?? ROOT_LICENSE_BYTES);
  fs.writeFileSync(path.join(destRoot, 'NOTICE'), overrides.noticeBytes ?? ROOT_NOTICE_BYTES);

  const shimDest = path.join(mainBinDir, 'upstroke.js');
  fs.writeFileSync(shimDest, overrides.launcherBytes ?? ROOT_SHIM_BYTES, { mode: 0o755 });
  if (process.platform !== 'win32') {
    fs.chmodSync(shimDest, 0o755);
  }

  fs.writeFileSync(
    path.join(mainPkgDir, 'README.md'),
    overrides.mainReadmeBytes ?? ROOT_MAIN_README_BYTES
  );

  return destRoot;
}

function findExecutableOnPath(toolName) {
  const pathEnv = process.env.PATH || '';
  for (const dir of pathEnv.split(path.delimiter)) {
    if (!dir) {
      continue;
    }
    const candidate = path.join(dir, toolName);
    try {
      const stat = fs.statSync(candidate);
      if (!stat.isFile()) {
        continue;
      }
      fs.accessSync(candidate, fs.constants.X_OK);
      return candidate;
    } catch {
      // Keep scanning PATH entries.
    }
  }
  return null;
}

function runStage(args, childTmpDir, timeoutMs = STAGE_TIMEOUT_MS, extraEnv = {}, cwd = REPO_ROOT) {
  assert.ok(
    typeof childTmpDir === 'string' && childTmpDir.length > 0,
    'runStage requires a private childTmpDir inside the test temp directory'
  );
  const result = spawnSync(process.execPath, [STAGE_SCRIPT_PATH, ...args], {
    cwd,
    env: {
      ...process.env,
      TMPDIR: childTmpDir,
      TMP: childTmpDir,
      TEMP: childTmpDir,
      ...extraEnv,
    },
    encoding: 'utf8',
    timeout: timeoutMs,
    killSignal: 'SIGKILL',
  });
  assert.strictEqual(
    result.error,
    undefined,
    `stage.mjs spawn errored (timeout=${timeoutMs}ms): ${result.error ? result.error.message : ''}`
  );
  return result;
}

function assertStageFailedClosed(result, outDir, expectedStderrPattern) {
  assert.strictEqual(result.signal, null);
  assert.notStrictEqual(
    result.status,
    0,
    `Expected non-zero exit code, got 0 (stdout=${JSON.stringify(result.stdout)})`
  );
  assert.ok(result.stderr.trim().length > 0, 'Expected diagnostic message on stderr');
  if (expectedStderrPattern) {
    assert.match(result.stderr, expectedStderrPattern);
  }
  assert.strictEqual(
    fs.existsSync(path.join(outDir, 'manifest.json')),
    false,
    'Failed staging run must NOT write manifest.json'
  );
  assert.strictEqual(
    fs.existsSync(path.join(outDir, 'packages')),
    false,
    'Failed staging run must NOT leave staged packages in --out'
  );
}

test('assertPackSupportedOnPlatform refuses win32 and allows linux and darwin', () => {
  assert.doesNotThrow(() => assertPackSupportedOnPlatform('linux'));
  assert.doesNotThrow(() => assertPackSupportedOnPlatform('darwin'));

  assert.throws(
    () => assertPackSupportedOnPlatform('win32'),
    (err) => {
      assert.ok(err instanceof Error);
      assert.match(err.message, /--pack/i);
      assert.match(err.message, /Windows/i);
      assert.match(err.message, /0o755/);
      assert.match(err.message, /execute bits/i);
      assert.match(err.message, /Linux/i);
      assert.match(err.message, /macOS/i);
      return true;
    }
  );
});

test('normalizeCrlfToLf converts CRLF to LF, preserves LF buffers, and refuses stray lone CR', () => {
  const lfBuf = Buffer.from('#!/usr/bin/env node\nconsole.log("ok — utf8");\n', 'utf8');
  assert.strictEqual(normalizeCrlfToLf(lfBuf, 'test LF'), lfBuf);

  const crlfBuf = Buffer.from('#!/usr/bin/env node\r\nconsole.log("ok — utf8");\r\n', 'utf8');
  const normalized = normalizeCrlfToLf(crlfBuf, 'test CRLF');
  assert.strictEqual(normalized.includes(0x0d), false);
  assert.strictEqual(Buffer.compare(normalized, lfBuf), 0);

  const mixedBuf = Buffer.from('line1\nline2\r\nline3\n', 'utf8');
  assert.strictEqual(
    Buffer.compare(normalizeCrlfToLf(mixedBuf, 'test mixed'), Buffer.from('line1\nline2\nline3\n', 'utf8')),
    0
  );

  const badCases = [
    Buffer.from('hello\rworld\n', 'utf8'),
    Buffer.from('hello\nworld\r', 'utf8'),
    Buffer.from('hello\r\r\nworld\n', 'utf8'),
    Buffer.from('\r', 'utf8'),
  ];
  for (const badBuf of badCases) {
    assert.throws(
      () => normalizeCrlfToLf(badBuf, 'custom-fixture-label'),
      /custom-fixture-label.*stray lone CR/i
    );
  }
});

test('assertExpectedBinaryMagic validates ELF, all 5 Mach-O magics, and PE MZ per target OS', () => {
  const linuxEntry = PLATFORMS.find((p) => p.os === 'linux');
  const darwinEntry = PLATFORMS.find((p) => p.os === 'darwin');
  const win32Entry = PLATFORMS.find((p) => p.os === 'win32');
  assert.ok(linuxEntry && darwinEntry && win32Entry);

  const elfBuf = Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01, 0x01, 0x00]);
  const elfSlicedBacking = new Uint8Array([0x00, 0x00, 0x7f, 0x45, 0x4c, 0x46, 0x02]);
  const elfUint8View = elfSlicedBacking.subarray(2);

  assert.doesNotThrow(() => assertExpectedBinaryMagic(elfBuf, linuxEntry));
  assert.doesNotThrow(() => assertExpectedBinaryMagic(elfUint8View, linuxEntry));
  assert.throws(
    () => assertExpectedBinaryMagic(elfBuf, darwinEntry),
    (err) => {
      assert.ok(err instanceof Error);
      assert.ok(err.message.includes(darwinEntry.binaryName));
      assert.ok(err.message.includes(darwinEntry.archiveName));
      assert.ok(err.message.includes(darwinEntry.target));
      assert.match(err.message, /Mach-O/);
      assert.match(err.message, /0x7f454c46/);
      return true;
    }
  );
  assert.throws(
    () => assertExpectedBinaryMagic(elfBuf, win32Entry),
    (err) => {
      assert.ok(err instanceof Error);
      assert.ok(err.message.includes(win32Entry.binaryName));
      assert.ok(err.message.includes(win32Entry.archiveName));
      assert.ok(err.message.includes(win32Entry.target));
      assert.match(err.message, /Windows PE.*"MZ"/);
      assert.match(err.message, /0x7f454c46/);
      return true;
    }
  );

  const machoCases = [
    { hex: 'feedface', bytes: [0xfe, 0xed, 0xfa, 0xce, 0x00, 0x01] },
    { hex: 'feedfacf', bytes: [0xfe, 0xed, 0xfa, 0xcf, 0x00, 0x02] },
    { hex: 'cefaedfe', bytes: [0xce, 0xfa, 0xed, 0xfe, 0x00, 0x03] },
    { hex: 'cffaedfe', bytes: [0xcf, 0xfa, 0xed, 0xfe, 0x00, 0x04] },
    { hex: 'cafebabe', bytes: [0xca, 0xfe, 0xba, 0xbe, 0x00, 0x05] },
  ];
  for (const { hex, bytes } of machoCases) {
    const machoBuf = Buffer.from(bytes);
    assert.doesNotThrow(() => assertExpectedBinaryMagic(machoBuf, darwinEntry));
    assert.doesNotThrow(() => assertExpectedBinaryMagic(new Uint8Array(bytes), darwinEntry));
    assert.throws(
      () => assertExpectedBinaryMagic(machoBuf, linuxEntry),
      new RegExp(`ELF.*0x${hex}`)
    );
    assert.throws(
      () => assertExpectedBinaryMagic(machoBuf, win32Entry),
      new RegExp(`Windows PE.*"MZ".*0x${hex}`)
    );
  }

  const mzBuf = Buffer.from([0x4d, 0x5a, 0x90, 0x00, 0x03, 0x00]);
  const mzMinBuf = Buffer.from([0x4d, 0x5a]);
  assert.doesNotThrow(() => assertExpectedBinaryMagic(mzBuf, win32Entry));
  assert.doesNotThrow(() => assertExpectedBinaryMagic(mzMinBuf, win32Entry));
  assert.doesNotThrow(() => assertExpectedBinaryMagic(new Uint8Array([0x4d, 0x5a]), win32Entry));
  assert.throws(() => assertExpectedBinaryMagic(mzBuf, linuxEntry), /ELF.*0x4d5a9000/);
  assert.throws(() => assertExpectedBinaryMagic(mzBuf, darwinEntry), /Mach-O.*0x4d5a9000/);

  const invalidBytesCases = [
    Buffer.alloc(0),
    Buffer.from([0x7f]),
    Buffer.from([0x4d]),
    Buffer.from([0x7f, 0x45, 0x4c]),
    Buffer.from('fixture', 'utf8'),
  ];
  for (const badBytes of invalidBytesCases) {
    assert.throws(() => assertExpectedBinaryMagic(badBytes, linuxEntry), /ELF/);
    assert.throws(() => assertExpectedBinaryMagic(badBytes, darwinEntry), /Mach-O/);
    assert.throws(() => assertExpectedBinaryMagic(badBytes, win32Entry), /Windows PE.*"MZ"/);
  }

  assert.throws(
    () =>
      assertExpectedBinaryMagic(elfBuf, {
        target: 'x86_64-unknown-freebsd',
        os: 'freebsd',
        binaryName: 'upstroke',
        archiveName: 'upstroke-x86_64-unknown-freebsd.tar.gz',
      }),
    /Unsupported target OS.*"freebsd"/i
  );
  assert.throws(
    () => assertExpectedBinaryMagic('MZ', win32Entry),
    /Buffer or Uint8Array/i
  );
});

test('full --pack staging (--version 0.2.0 --pack) into spaced output directory', () => {
  withTempDirSync('upstroke-stage-pack-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'release archives');
    const outDir = path.join(tmpDir, 'staged output dir');
    const fixtures = createSyntheticArchives(archivesDir);

    assert.strictEqual(fixtures.size, 5);
    assert.strictEqual(outDir.includes(' '), true);

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir, '--pack'],
      childTmpDir,
      STAGE_PACK_TIMEOUT_MS
    );

    if (process.platform === 'win32') {
      assertStageFailedClosed(
        result,
        outDir,
        /--pack is unsupported on Windows.*0o755.*Linux or macOS/i
      );
      assert.strictEqual(fs.existsSync(path.join(outDir, 'tarballs')), false);
      return;
    }

    assert.strictEqual(result.signal, null);
    assert.strictEqual(result.status, 0, `stage.mjs failed:\n${result.stderr}`);

    // Verify manifest.json structure, ordering, and hashes.
    const manifestPath = path.join(outDir, 'manifest.json');
    assert.strictEqual(fs.existsSync(manifestPath), true);
    const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));

    assert.strictEqual(manifest.version, '0.2.0');
    assert.strictEqual(manifest.distTag, 'latest');
    assert.strictEqual(Array.isArray(manifest.packages), true);
    assert.strictEqual(manifest.packages.length, 6);

    const platformItems = manifest.packages.slice(0, 5);
    const mainItem = manifest.packages[5];
    assert.strictEqual(mainItem.name, 'upstroke');
    assert.strictEqual(mainItem.role, 'main');
    assert.strictEqual(mainItem.version, '0.2.0');
    assert.strictEqual(mainItem.target, null);
    assert.strictEqual(mainItem.binarySha256, null);
    assert.strictEqual(mainItem.archiveName, null);
    assert.strictEqual(mainItem.archiveSha256, null);

    const expectedTarballFiles = [];

    // Verify all 5 platform packages and their tarballs.
    for (let i = 0; i < PLATFORMS.length; i += 1) {
      const platform = PLATFORMS[i];
      const item = platformItems[i];
      const fixture = fixtures.get(platform.target);

      assert.strictEqual(item.role, 'platform');
      assert.strictEqual(item.name, platform.packageName);
      assert.strictEqual(item.version, '0.2.0');
      assert.strictEqual(item.target, platform.target);
      assert.strictEqual(item.os, platform.os);
      assert.strictEqual(item.cpu, platform.cpu);
      assert.strictEqual(item.archiveName, platform.archiveName);
      assert.strictEqual(item.binarySha256, fixture.binarySha256);
      assert.strictEqual(item.archiveSha256, fixture.archiveSha256);
      assert.strictEqual(typeof item.tarball, 'string');
      assert.ok(item.tarball.startsWith('tarballs/') && item.tarball.endsWith('.tgz'));

      const pkgDir = path.join(outDir, item.packageDir);
      const pkgJson = JSON.parse(fs.readFileSync(path.join(pkgDir, 'package.json'), 'utf8'));

      assert.strictEqual(pkgJson.name, platform.packageName);
      assert.strictEqual(pkgJson.version, '0.2.0');
      assert.strictEqual(pkgJson.license, 'Apache-2.0');
      assert.strictEqual(pkgJson.repository?.url, EXPECTED_REPO_URL);
      assert.strictEqual('private' in pkgJson, false);
      assert.strictEqual('dependencies' in pkgJson, false);
      assert.strictEqual('scripts' in pkgJson, false);
      assert.strictEqual('main' in pkgJson, false);
      assert.strictEqual('exports' in pkgJson, false);
      assert.strictEqual(pkgJson.preferUnplugged, true);
      assert.deepStrictEqual(pkgJson.os, [platform.os]);
      assert.deepStrictEqual(pkgJson.cpu, [platform.cpu]);
      assert.strictEqual(Array.isArray(pkgJson.files), true);
      assert.strictEqual(pkgJson.files.includes('THIRD-PARTY-NOTICES.txt'), true);

      // Byte-identical LICENSE, NOTICE, binary, and THIRD-PARTY-NOTICES.txt.
      assert.strictEqual(
        Buffer.compare(fs.readFileSync(path.join(pkgDir, 'LICENSE')), ROOT_LICENSE_BYTES),
        0
      );
      assert.strictEqual(
        Buffer.compare(fs.readFileSync(path.join(pkgDir, 'NOTICE')), ROOT_NOTICE_BYTES),
        0
      );
      assert.strictEqual(
        Buffer.compare(
          fs.readFileSync(path.join(pkgDir, 'THIRD-PARTY-NOTICES.txt')),
          fixture.thirdPartyNoticesBytes
        ),
        0
      );
      assert.strictEqual(
        Buffer.compare(
          fs.readFileSync(path.join(pkgDir, 'bin', platform.binaryName)),
          fixture.binaryBytes
        ),
        0
      );

      // Verify tarball exists, integrity matches SRI SHA-512, members and Unix mode match.
      const tarballPath = path.join(outDir, item.tarball);
      assert.strictEqual(fs.statSync(tarballPath).isFile(), true);
      expectedTarballFiles.push(path.basename(tarballPath));

      const tarballBytes = fs.readFileSync(tarballPath);
      assert.strictEqual(item.integrity, sriSha512(tarballBytes));

      const tarEntries = readTarGzEntries(tarballBytes);
      const tarByName = new Map(tarEntries.map((e) => [e.name, e]));
      const actualMembers = tarEntries.map((e) => e.name).sort();
      const expectedMembers = [
        'package/LICENSE',
        'package/NOTICE',
        'package/README.md',
        'package/THIRD-PARTY-NOTICES.txt',
        `package/bin/${platform.binaryName}`,
        'package/package.json',
      ].sort();
      assert.deepStrictEqual(actualMembers, expectedMembers);

      assert.strictEqual(Buffer.compare(tarByName.get('package/LICENSE').data, ROOT_LICENSE_BYTES), 0);
      assert.strictEqual(Buffer.compare(tarByName.get('package/NOTICE').data, ROOT_NOTICE_BYTES), 0);
      assert.strictEqual(
        Buffer.compare(tarByName.get(`package/bin/${platform.binaryName}`).data, fixture.binaryBytes),
        0
      );
      const packedPlatformPkgJson = JSON.parse(
        tarByName.get('package/package.json').data.toString('utf8')
      );
      assert.strictEqual('private' in packedPlatformPkgJson, false);

      if (platform.os !== 'win32') {
        const binEntry = tarByName.get(`package/bin/${platform.binaryName}`);
        assert.ok(binEntry, `Missing binary tar entry for ${platform.packageName}`);
        assert.strictEqual(
          binEntry.mode & 0o777,
          0o755,
          `Expected 0o755 on ${platform.packageName} binary, got 0o${(binEntry.mode & 0o777).toString(8)}`
        );
      }
    }

    // Verify main `upstroke` staged package manifest, files, and tarball.
    const mainPkgDir = path.join(outDir, mainItem.packageDir);
    const mainPkgJson = JSON.parse(fs.readFileSync(path.join(mainPkgDir, 'package.json'), 'utf8'));

    assert.strictEqual(mainPkgJson.name, 'upstroke');
    assert.strictEqual(mainPkgJson.version, '0.2.0');
    assert.strictEqual(mainPkgJson.license, 'Apache-2.0');
    assert.strictEqual(mainPkgJson.repository?.url, EXPECTED_REPO_URL);
    assert.strictEqual('private' in mainPkgJson, false);
    assert.strictEqual('dependencies' in mainPkgJson, false);
    assert.strictEqual('scripts' in mainPkgJson, false);
    assert.strictEqual('main' in mainPkgJson, false);
    assert.strictEqual('exports' in mainPkgJson, false);
    assert.strictEqual(mainPkgJson.engines?.node, '>=18');

    const expectedOptDeps = {};
    for (const platform of PLATFORMS) {
      expectedOptDeps[platform.packageName] = '0.2.0';
    }
    assert.deepStrictEqual(mainPkgJson.optionalDependencies, expectedOptDeps);
    for (const pinnedVersion of Object.values(mainPkgJson.optionalDependencies)) {
      assert.strictEqual(pinnedVersion, '0.2.0');
      assert.strictEqual(pinnedVersion.startsWith('^') || pinnedVersion.startsWith('~'), false);
    }

    assert.strictEqual(
      Buffer.compare(fs.readFileSync(path.join(mainPkgDir, 'LICENSE')), ROOT_LICENSE_BYTES),
      0
    );
    assert.strictEqual(
      Buffer.compare(fs.readFileSync(path.join(mainPkgDir, 'NOTICE')), ROOT_NOTICE_BYTES),
      0
    );

    const mainTarballPath = path.join(outDir, mainItem.tarball);
    assert.strictEqual(fs.statSync(mainTarballPath).isFile(), true);
    expectedTarballFiles.push(path.basename(mainTarballPath));

    const mainTarballBytes = fs.readFileSync(mainTarballPath);
    assert.strictEqual(mainItem.integrity, sriSha512(mainTarballBytes));

    const mainTarEntries = readTarGzEntries(mainTarballBytes);
    const mainTarByName = new Map(mainTarEntries.map((e) => [e.name, e]));
    const actualMainMembers = mainTarEntries.map((e) => e.name).sort();
    const expectedMainMembers = [
      'package/LICENSE',
      'package/NOTICE',
      'package/README.md',
      'package/bin/upstroke.js',
      'package/package.json',
    ].sort();
    assert.deepStrictEqual(actualMainMembers, expectedMainMembers);

    assert.strictEqual(Buffer.compare(mainTarByName.get('package/LICENSE').data, ROOT_LICENSE_BYTES), 0);
    assert.strictEqual(Buffer.compare(mainTarByName.get('package/NOTICE').data, ROOT_NOTICE_BYTES), 0);
    assert.strictEqual(
      Buffer.compare(mainTarByName.get('package/bin/upstroke.js').data, ROOT_SHIM_BYTES),
      0
    );

    const packedMainPkgJson = JSON.parse(
      mainTarByName.get('package/package.json').data.toString('utf8')
    );
    assert.strictEqual('private' in packedMainPkgJson, false);
    assert.strictEqual(packedMainPkgJson.name, 'upstroke');
    assert.strictEqual(packedMainPkgJson.version, '0.2.0');

    const shimTarEntry = mainTarByName.get('package/bin/upstroke.js');
    assert.ok(shimTarEntry, 'Missing package/bin/upstroke.js in main tarball');
    assert.strictEqual(
      shimTarEntry.mode & 0o777,
      0o755,
      `Expected 0o755 on launcher shim in main tarball, got 0o${(shimTarEntry.mode & 0o777).toString(8)}`
    );

    // Ensure exact 6 staged package directories and exact 6 tarballs.
    const actualPackageDirs = fs.readdirSync(path.join(outDir, 'packages')).sort();
    const expectedPackageDirs = [...PLATFORMS.map((p) => p.packageDir), 'upstroke'].sort();
    assert.deepStrictEqual(actualPackageDirs, expectedPackageDirs);

    const actualTarballFiles = fs.readdirSync(path.join(outDir, 'tarballs')).sort();
    assert.deepStrictEqual(actualTarballFiles, expectedTarballFiles.sort());
  });
});

test('pre-release staging (--version 0.2.0-rc.1, without --pack)', () => {
  withTempDirSync('upstroke-stage-prerelease-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    createSyntheticArchives(archivesDir);

    const result = runStage(
      ['--version', '0.2.0-rc.1', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assert.strictEqual(result.signal, null);
    assert.strictEqual(result.status, 0, `stage.mjs failed:\n${result.stderr}`);

    const manifest = JSON.parse(fs.readFileSync(path.join(outDir, 'manifest.json'), 'utf8'));
    assert.strictEqual(manifest.version, '0.2.0-rc.1');
    assert.strictEqual(manifest.distTag, 'next');
    assert.strictEqual(manifest.packages.length, 6);

    for (const item of manifest.packages) {
      assert.strictEqual(item.version, '0.2.0-rc.1');
      assert.strictEqual(item.tarball, null);
      assert.strictEqual(item.integrity, null);
    }

    assert.strictEqual(fs.existsSync(path.join(outDir, 'tarballs')), false);

    const mainPkgJson = JSON.parse(
      fs.readFileSync(path.join(outDir, 'packages', 'upstroke', 'package.json'), 'utf8')
    );
    assert.strictEqual(mainPkgJson.version, '0.2.0-rc.1');
    assert.strictEqual('private' in mainPkgJson, false);
    for (const platform of PLATFORMS) {
      assert.strictEqual(mainPkgJson.optionalDependencies[platform.packageName], '0.2.0-rc.1');
      const platPkgJson = JSON.parse(
        fs.readFileSync(path.join(outDir, 'packages', platform.packageDir, 'package.json'), 'utf8')
      );
      assert.strictEqual('private' in platPkgJson, false);
    }
  });
});

test('negative: missing one of the 5 release archives fails closed', () => {
  withTempDirSync('upstroke-stage-missing-archive-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    createSyntheticArchives(archivesDir, {
      'aarch64-apple-darwin': { omit: true },
    });

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /Missing expected release archive/i);
  });
});

test('negative: missing THIRD-PARTY-NOTICES.txt in tar.gz archive fails closed', () => {
  withTempDirSync('upstroke-stage-missing-tpn-tar-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    createSyntheticArchives(archivesDir, {
      'x86_64-unknown-linux-musl': {
        mutateEntries: (entries) => entries.filter((e) => e.name !== 'THIRD-PARTY-NOTICES.txt'),
      },
    });

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /THIRD-PARTY-NOTICES\.txt/);
  });
});

test('negative: missing THIRD-PARTY-NOTICES.txt in zip archive fails closed', () => {
  withTempDirSync('upstroke-stage-missing-tpn-zip-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    createSyntheticArchives(archivesDir, {
      'x86_64-pc-windows-msvc': {
        mutateEntries: (entries) => entries.filter((e) => e.name !== 'THIRD-PARTY-NOTICES.txt'),
      },
    });

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /THIRD-PARTY-NOTICES\.txt/);
  });
});

test('negative: empty (0-byte) THIRD-PARTY-NOTICES.txt fails closed (tar.gz and zip)', () => {
  for (const target of ['aarch64-unknown-linux-musl', 'x86_64-pc-windows-msvc']) {
    withTempDirSync('upstroke-stage-empty-tpn-', (tmpDir, childTmpDir) => {
      const archivesDir = path.join(tmpDir, 'archives');
      const outDir = path.join(tmpDir, 'out');
      createSyntheticArchives(archivesDir, {
        [target]: {
          mutateEntries: (entries) =>
            entries.map((e) =>
              e.name === 'THIRD-PARTY-NOTICES.txt' ? { ...e, content: Buffer.alloc(0) } : e
            ),
        },
      });

      const result = runStage(
        ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
        childTmpDir
      );
      assertStageFailedClosed(result, outDir, /THIRD-PARTY-NOTICES\.txt.*must not be empty/i);
    });
  }
});

test('negative: CRLF-corrupted or modified NOTICE in archive fails closed', () => {
  const crlfNotice = Buffer.from(
    ROOT_NOTICE_BYTES.toString('utf8').replace(/\r?\n/g, '\r\n'),
    'utf8'
  );
  assert.notStrictEqual(
    Buffer.compare(crlfNotice, ROOT_NOTICE_BYTES),
    0,
    'Test setup requires CRLF NOTICE bytes to differ from repository NOTICE'
  );
  const tamperedNotice = Buffer.concat([ROOT_NOTICE_BYTES, Buffer.from('\ntampered\n', 'utf8')]);

  const cases = [
    { target: 'x86_64-apple-darwin', badNotice: crlfNotice },
    { target: 'x86_64-pc-windows-msvc', badNotice: tamperedNotice },
  ];

  for (const { target, badNotice } of cases) {
    withTempDirSync('upstroke-stage-bad-notice-', (tmpDir, childTmpDir) => {
      const archivesDir = path.join(tmpDir, 'archives');
      const outDir = path.join(tmpDir, 'out');
      createSyntheticArchives(archivesDir, {
        [target]: {
          mutateEntries: (entries) =>
            entries.map((e) => (e.name === 'NOTICE' ? { ...e, content: badNotice } : e)),
        },
      });

      const result = runStage(
        ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
        childTmpDir
      );
      assertStageFailedClosed(result, outDir, /NOTICE.*byte-identical/i);
    });
  }
});

test('negative: invalid SemVer strings fail closed without writing manifest', () => {
  const invalidVersions = ['v0.2.0', '0.2', '01.2.3', '0.2.0+build1', '0.2.0-', '0.2.0 bad'];

  withTempDirSync('upstroke-stage-bad-semver-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    createSyntheticArchives(archivesDir);

    for (let i = 0; i < invalidVersions.length; i += 1) {
      const badVersion = invalidVersions[i];
      const outDir = path.join(tmpDir, `out-${i}`);
      const result = runStage(
        ['--version', badVersion, '--archives', archivesDir, '--out', outDir],
        childTmpDir
      );
      assertStageFailedClosed(result, outDir, /Invalid SemVer/i);
    }
  });
});

test('negative: parent path traversal member in tar.gz archive fails closed with no escaped file', () => {
  withTempDirSync('upstroke-stage-traversal-tar-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    const sentinelName = `upstroke-tar-escape-${randomBytes(8).toString('hex')}.txt`;

    createSyntheticArchives(archivesDir, {
      'x86_64-unknown-linux-musl': {
        mutateEntries: (entries) => [
          { name: `../${sentinelName}`, content: Buffer.from('escaped\n', 'utf8'), mode: 0o644 },
          ...entries,
        ],
      },
    });

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /parent-traversal|\.\./i);

    for (const dir of [tmpDir, childTmpDir, outDir, archivesDir, os.tmpdir(), REPO_ROOT]) {
      assert.strictEqual(
        fs.existsSync(path.join(dir, sentinelName)),
        false,
        `Traversal member must not create file in ${dir}`
      );
    }
  });
});

test('negative: parent path traversal member in zip archive fails closed with no escaped file', () => {
  withTempDirSync('upstroke-stage-traversal-zip-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    const sentinelName = `upstroke-zip-escape-${randomBytes(8).toString('hex')}.txt`;

    createSyntheticArchives(archivesDir, {
      'x86_64-pc-windows-msvc': {
        mutateEntries: (entries) => [
          {
            name: `../${sentinelName}`,
            content: Buffer.from('escaped\n', 'utf8'),
            externalAttr: (0o100644 << 16) >>> 0,
          },
          ...entries,
        ],
      },
    });

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /path separator|parent-traversal|\.\./i);

    for (const dir of [tmpDir, childTmpDir, outDir, archivesDir, os.tmpdir(), REPO_ROOT]) {
      assert.strictEqual(
        fs.existsSync(path.join(dir, sentinelName)),
        false,
        `Traversal member must not create file in ${dir}`
      );
    }
  });
});

test('negative: symlink member inside tar.gz archive fails closed', () => {
  withTempDirSync('upstroke-stage-symlink-tar-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');

    createSyntheticArchives(archivesDir, {
      'aarch64-unknown-linux-musl': {
        mutateEntries: (entries) =>
          entries.map((e) =>
            e.name === 'THIRD-PARTY-NOTICES.txt'
              ? { name: 'THIRD-PARTY-NOTICES.txt', typeflag: '2', linkname: 'LICENSE', mode: 0o777 }
              : e
          ),
      },
    });

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /disallowed symlink/i);
  });
});

test('negative: symlink member inside zip archive fails closed', () => {
  withTempDirSync('upstroke-stage-symlink-zip-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');

    createSyntheticArchives(archivesDir, {
      'x86_64-pc-windows-msvc': {
        mutateEntries: (entries) =>
          entries.map((e) =>
            e.name === 'THIRD-PARTY-NOTICES.txt'
              ? {
                  name: 'THIRD-PARTY-NOTICES.txt',
                  content: Buffer.from('LICENSE', 'utf8'),
                  externalAttr: (0o120777 << 16) >>> 0,
                }
              : e
          ),
      },
    });

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /disallowed Unix file mode type/i);
  });
});

test('negative: unexpected extra AppleDouble member inside tar.gz archive fails closed', () => {
  withTempDirSync('upstroke-stage-appledouble-tar-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');

    createSyntheticArchives(archivesDir, {
      'x86_64-apple-darwin': {
        mutateEntries: (entries) => [
          ...entries,
          { name: '._upstroke', content: Buffer.from('appledouble-resource-fork\n', 'utf8'), mode: 0o644 },
        ],
      },
    });

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /leading dot|\._upstroke/i);
  });
});

test('CRLF repo-root inputs are normalized to LF and template "private": true is stripped', () => {
  withTempDirSync('upstroke-stage-crlf-private-', (tmpDir, childTmpDir) => {
    const tempRepoRoot = path.join(tmpDir, 'repo-root');
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');

    createTempRepoRoot(tempRepoRoot, {
      mutateMainTemplate: (template) => ({
        ...template,
        private: true,
      }),
      licenseBytes: toCrlfBuffer(ROOT_LICENSE_BYTES),
      noticeBytes: toCrlfBuffer(ROOT_NOTICE_BYTES),
      launcherBytes: toCrlfBuffer(ROOT_SHIM_BYTES),
      mainReadmeBytes: toCrlfBuffer(ROOT_MAIN_README_BYTES),
    });

    const fixtureTemplate = JSON.parse(
      fs.readFileSync(path.join(tempRepoRoot, 'npm', 'upstroke', 'package.json'), 'utf8')
    );
    assert.strictEqual(fixtureTemplate.private, true);
    assert.strictEqual(ROOT_LICENSE_BYTES.includes(0x0d), false);
    assert.strictEqual(ROOT_NOTICE_BYTES.includes(0x0d), false);

    createSyntheticArchives(archivesDir);

    const result = runStage(
      [
        '--version',
        '0.2.0',
        '--archives',
        archivesDir,
        '--out',
        outDir,
        '--repo-root',
        tempRepoRoot,
      ],
      childTmpDir
    );
    assert.strictEqual(result.signal, null);
    assert.strictEqual(result.status, 0, `stage.mjs failed:\n${result.stderr}`);

    const mainPkgDir = path.join(outDir, 'packages', 'upstroke');
    const stagedMainPkgJson = JSON.parse(
      fs.readFileSync(path.join(mainPkgDir, 'package.json'), 'utf8')
    );
    assert.strictEqual('private' in stagedMainPkgJson, false);
    assert.strictEqual(stagedMainPkgJson.version, '0.2.0');

    const stagedShim = fs.readFileSync(path.join(mainPkgDir, 'bin', 'upstroke.js'));
    const stagedLicense = fs.readFileSync(path.join(mainPkgDir, 'LICENSE'));
    const stagedNotice = fs.readFileSync(path.join(mainPkgDir, 'NOTICE'));
    const stagedReadme = fs.readFileSync(path.join(mainPkgDir, 'README.md'));

    assert.strictEqual(stagedShim.includes(0x0d), false);
    assert.strictEqual(stagedLicense.includes(0x0d), false);
    assert.strictEqual(stagedNotice.includes(0x0d), false);
    assert.strictEqual(stagedReadme.includes(0x0d), false);

    assert.strictEqual(Buffer.compare(stagedShim, ROOT_SHIM_BYTES), 0);
    assert.strictEqual(Buffer.compare(stagedLicense, ROOT_LICENSE_BYTES), 0);
    assert.strictEqual(Buffer.compare(stagedNotice, ROOT_NOTICE_BYTES), 0);
    assert.strictEqual(Buffer.compare(stagedReadme, ROOT_MAIN_README_BYTES), 0);

    for (const platform of PLATFORMS) {
      const platPkgDir = path.join(outDir, 'packages', platform.packageDir);
      const platPkgJson = JSON.parse(
        fs.readFileSync(path.join(platPkgDir, 'package.json'), 'utf8')
      );
      assert.strictEqual('private' in platPkgJson, false);
      const platLicense = fs.readFileSync(path.join(platPkgDir, 'LICENSE'));
      const platNotice = fs.readFileSync(path.join(platPkgDir, 'NOTICE'));
      assert.strictEqual(platLicense.includes(0x0d), false);
      assert.strictEqual(platNotice.includes(0x0d), false);
      assert.strictEqual(Buffer.compare(platLicense, ROOT_LICENSE_BYTES), 0);
      assert.strictEqual(Buffer.compare(platNotice, ROOT_NOTICE_BYTES), 0);
    }
  });
});

test('negative: stray lone CR in repo-root launcher shim fails closed', () => {
  withTempDirSync('upstroke-stage-lone-cr-', (tmpDir, childTmpDir) => {
    const tempRepoRoot = path.join(tmpDir, 'repo-root');
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');

    createTempRepoRoot(tempRepoRoot, {
      launcherBytes: Buffer.concat([ROOT_SHIM_BYTES, Buffer.from('\n// stray\rcr\n', 'utf8')]),
    });
    createSyntheticArchives(archivesDir);

    const result = runStage(
      [
        '--version',
        '0.2.0',
        '--archives',
        archivesDir,
        '--out',
        outDir,
        '--repo-root',
        tempRepoRoot,
      ],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /launcher shim.*stray lone CR/i);
  });
});

test('negative: non-boolean "private" field in main package template fails closed', () => {
  withTempDirSync('upstroke-stage-bad-private-', (tmpDir, childTmpDir) => {
    const tempRepoRoot = path.join(tmpDir, 'repo-root');
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');

    createTempRepoRoot(tempRepoRoot, {
      mutateMainTemplate: (template) => ({
        ...template,
        private: 'true',
      }),
    });
    createSyntheticArchives(archivesDir);

    const result = runStage(
      [
        '--version',
        '0.2.0',
        '--archives',
        archivesDir,
        '--out',
        outDir,
        '--repo-root',
        tempRepoRoot,
      ],
      childTmpDir
    );
    assertStageFailedClosed(result, outDir, /"private" must be a boolean/i);
  });
});

test(
  'negative: symlinked repo-root file is refused via O_NOFOLLOW',
  process.platform === 'win32'
    ? { skip: 'POSIX O_NOFOLLOW symlink test is skipped on win32' }
    : {},
  () => {
    withTempDirSync('upstroke-stage-nofollow-', (tmpDir, childTmpDir) => {
      const tempRepoRoot = path.join(tmpDir, 'repo-root');
      const archivesDir = path.join(tmpDir, 'archives');
      const outDir = path.join(tmpDir, 'out');

      createTempRepoRoot(tempRepoRoot);
      const licensePath = path.join(tempRepoRoot, 'LICENSE');
      fs.unlinkSync(licensePath);
      fs.symlinkSync(path.join(tempRepoRoot, 'NOTICE'), licensePath);

      createSyntheticArchives(archivesDir);

      const result = runStage(
        [
          '--version',
          '0.2.0',
          '--archives',
          archivesDir,
          '--out',
          outDir,
          '--repo-root',
          tempRepoRoot,
        ],
        childTmpDir
      );
      assertStageFailedClosed(result, outDir, /repository LICENSE.*must be a regular file.*symlink/i);
    });
  }
);

test(
  'single-read archive snapshot defeats TOCTOU overwrite for tar.gz and zip targets',
  process.platform === 'win32'
    ? { skip: 'POSIX PATH wrapper TOCTOU test is skipped on win32' }
    : {},
  () => {
    withTempDirSync('upstroke-stage-toctou-', (tmpDir, childTmpDir) => {
      const realTar = findExecutableOnPath('tar');
      const realPython3 = findExecutableOnPath('python3');
      assert.ok(realTar, 'Expected tar executable on PATH');
      assert.ok(realPython3, 'Expected python3 executable on PATH');

      const archivesDir = path.join(tmpDir, 'archives');
      const tamperedDir = path.join(tmpDir, 'tampered');
      const wrapperBinDir = path.join(tmpDir, 'wrapper-bin');
      const outDir = path.join(tmpDir, 'out');
      const logFile = path.join(tmpDir, 'wrapper-invocations.log');
      fs.mkdirSync(wrapperBinDir, { recursive: true });

      const originalFixtures = createSyntheticArchives(archivesDir);

      const tamperedOverrides = {};
      const tamperedBinaryByTarget = new Map();
      for (const platform of PLATFORMS) {
        const tamperedBinary = Buffer.from(
          `TAMPERED-TOCTOU-BINARY:${platform.target}:${platform.packageName}\n`,
          'utf8'
        );
        tamperedBinaryByTarget.set(platform.target, tamperedBinary);
        tamperedOverrides[platform.target] = {
          mutateEntries: (entries) =>
            entries.map((e) =>
              e.name === platform.binaryName ? { ...e, content: tamperedBinary } : e
            ),
        };
      }
      const tamperedFixtures = createSyntheticArchives(tamperedDir, tamperedOverrides);

      for (const platform of PLATFORMS) {
        const orig = originalFixtures.get(platform.target);
        const tamp = tamperedFixtures.get(platform.target);
        const tampBin = tamperedBinaryByTarget.get(platform.target);
        assert.notStrictEqual(tamp.archiveSha256, orig.archiveSha256);
        assert.notStrictEqual(sha256Hex(tampBin), orig.binarySha256);
      }

      const tarWrapper = [
        '#!/bin/sh',
        'set -eu',
        'archive_arg=""',
        'expect_file=0',
        'for arg in "$@"; do',
        '  if [ "$expect_file" -eq 1 ]; then',
        '    archive_arg="$arg"',
        '    break',
        '  fi',
        '  case "$arg" in',
        '    -*f) expect_file=1 ;;',
        '  esac',
        'done',
        'if [ -n "$archive_arg" ]; then',
        '  base=$(basename -- "$archive_arg")',
        '  if [ -f "$TOCTOU_ARCHIVES_DIR/$base" ] && [ -f "$TOCTOU_TAMPERED_DIR/$base" ]; then',
        '    cp "$TOCTOU_TAMPERED_DIR/$base" "$TOCTOU_ARCHIVES_DIR/$base"',
        '    printf \'tar\\t%s\\t%s\\n\' "$base" "$archive_arg" >> "$TOCTOU_LOG_FILE"',
        '  fi',
        'fi',
        'exec "$TOCTOU_REAL_TAR" "$@"',
        '',
      ].join('\n');

      const python3Wrapper = [
        '#!/bin/sh',
        'set -eu',
        'archive_arg=""',
        'if [ "$#" -ge 4 ] && [ "$1" = "-I" ] && [ "$2" = "-c" ]; then',
        '  archive_arg="$4"',
        'fi',
        'if [ -n "$archive_arg" ]; then',
        '  base=$(basename -- "$archive_arg")',
        '  if [ -f "$TOCTOU_ARCHIVES_DIR/$base" ] && [ -f "$TOCTOU_TAMPERED_DIR/$base" ]; then',
        '    cp "$TOCTOU_TAMPERED_DIR/$base" "$TOCTOU_ARCHIVES_DIR/$base"',
        '    printf \'python3\\t%s\\t%s\\n\' "$base" "$archive_arg" >> "$TOCTOU_LOG_FILE"',
        '  fi',
        'fi',
        'exec "$TOCTOU_REAL_PYTHON3" "$@"',
        '',
      ].join('\n');

      const tarWrapperPath = path.join(wrapperBinDir, 'tar');
      const python3WrapperPath = path.join(wrapperBinDir, 'python3');
      fs.writeFileSync(tarWrapperPath, tarWrapper, { encoding: 'utf8', mode: 0o755 });
      fs.chmodSync(tarWrapperPath, 0o755);
      fs.writeFileSync(python3WrapperPath, python3Wrapper, { encoding: 'utf8', mode: 0o755 });
      fs.chmodSync(python3WrapperPath, 0o755);

      const result = runStage(
        ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
        childTmpDir,
        STAGE_TIMEOUT_MS,
        {
          PATH: `${wrapperBinDir}${path.delimiter}${process.env.PATH || ''}`,
          TOCTOU_ARCHIVES_DIR: archivesDir,
          TOCTOU_TAMPERED_DIR: tamperedDir,
          TOCTOU_LOG_FILE: logFile,
          TOCTOU_REAL_TAR: realTar,
          TOCTOU_REAL_PYTHON3: realPython3,
        }
      );

      assert.strictEqual(result.signal, null);
      assert.strictEqual(result.status, 0, `stage.mjs failed:\n${result.stderr}`);

      assert.strictEqual(fs.existsSync(logFile), true, 'Expected wrapper scripts to be invoked');
      const logLines = fs
        .readFileSync(logFile, 'utf8')
        .trim()
        .split('\n')
        .map((line) => line.split('\t'));
      assert.strictEqual(logLines.length, PLATFORMS.length);

      const loggedTarArchives = new Set();
      const loggedZipArchives = new Set();
      for (const [tool, base, passedPath] of logLines) {
        assert.notStrictEqual(
          path.resolve(passedPath),
          path.resolve(path.join(archivesDir, base)),
          `Extractor ${tool} must receive private snapshot path, not caller archive ${base}`
        );
        assert.strictEqual(
          fs.existsSync(passedPath),
          false,
          `Private snapshot "${passedPath}" must be removed after extraction`
        );
        if (tool === 'tar') {
          loggedTarArchives.add(base);
        } else if (tool === 'python3') {
          loggedZipArchives.add(base);
        } else {
          assert.fail(`Unexpected wrapper tool logged: ${tool}`);
        }
      }

      const expectedTarArchives = new Set(
        PLATFORMS.filter((p) => p.archiveFormat === 'tar.gz').map((p) => p.archiveName)
      );
      const expectedZipArchives = new Set(
        PLATFORMS.filter((p) => p.archiveFormat === 'zip').map((p) => p.archiveName)
      );
      assert.deepStrictEqual(loggedTarArchives, expectedTarArchives);
      assert.deepStrictEqual(loggedZipArchives, expectedZipArchives);

      // Verify every original file in --archives was actually overwritten by the wrappers.
      for (const platform of PLATFORMS) {
        const orig = originalFixtures.get(platform.target);
        const tamp = tamperedFixtures.get(platform.target);
        const onDiskSha = sha256Hex(fs.readFileSync(orig.archivePath));
        assert.strictEqual(
          onDiskSha,
          tamp.archiveSha256,
          `Expected TOCTOU wrapper to overwrite ${platform.archiveName} in --archives`
        );
      }

      // Verify staged binaries and manifest hashes still match the original untouched fixtures.
      const manifest = JSON.parse(fs.readFileSync(path.join(outDir, 'manifest.json'), 'utf8'));
      const platformItems = manifest.packages.filter((p) => p.role === 'platform');
      assert.strictEqual(platformItems.length, PLATFORMS.length);

      for (const item of platformItems) {
        const orig = originalFixtures.get(item.target);
        assert.strictEqual(item.archiveSha256, orig.archiveSha256);
        assert.strictEqual(item.binarySha256, orig.binarySha256);
        const stagedBinBytes = fs.readFileSync(path.join(outDir, item.packageDir, item.binaryPath));
        assert.strictEqual(Buffer.compare(stagedBinBytes, orig.binaryBytes), 0);
      }

      // Verify no scratch temp directories leaked inside childTmpDir.
      const leakedTempEntries = fs
        .readdirSync(childTmpDir)
        .filter((name) => name.startsWith('upstroke-stage-'));
      assert.deepStrictEqual(leakedTempEntries, []);
    });
  }
);

test('negative: ELF binary inside Windows zip archive fails closed with PE/MZ magic mismatch', () => {
  withTempDirSync('upstroke-stage-magic-elf-in-win-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    const elfBytes = Buffer.concat([
      Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01, 0x01, 0x00]),
      Buffer.from('elf-disguised-as-windows-exe\n', 'utf8'),
    ]);

    createSyntheticArchives(archivesDir, {
      'x86_64-pc-windows-msvc': {
        mutateEntries: (entries) =>
          entries.map((e) => (e.name === 'upstroke.exe' ? { ...e, content: elfBytes } : e)),
      },
    });

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
      childTmpDir
    );
    assertStageFailedClosed(
      result,
      outDir,
      /upstroke\.exe.*upstroke-x86_64-pc-windows-msvc\.zip.*(?:Windows PE|MZ).*0x7f454c46/i
    );
  });
});

test('negative: cross-platform binaries in Linux and macOS tar.gz archives fail closed', () => {
  const crossOsCases = [
    {
      label: 'windows-mz-in-linux',
      target: 'x86_64-unknown-linux-musl',
      binaryName: 'upstroke',
      wrongBytes: Buffer.concat([
        Buffer.from([0x4d, 0x5a, 0x90, 0x00, 0x00, 0x01]),
        Buffer.from('windows-pe-in-linux-archive\n', 'utf8'),
      ]),
      expectedPattern: /upstroke.*x86_64-unknown-linux-musl.*ELF.*0x4d5a9000/i,
    },
    {
      label: 'linux-elf-in-darwin',
      target: 'aarch64-apple-darwin',
      binaryName: 'upstroke',
      wrongBytes: Buffer.concat([
        Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01, 0x01, 0x01]),
        Buffer.from('linux-elf-in-macos-archive\n', 'utf8'),
      ]),
      expectedPattern: /upstroke.*aarch64-apple-darwin.*Mach-O.*0x7f454c46/i,
    },
  ];

  for (const { label, target, binaryName, wrongBytes, expectedPattern } of crossOsCases) {
    withTempDirSync(`upstroke-stage-magic-${label}-`, (tmpDir, childTmpDir) => {
      const archivesDir = path.join(tmpDir, 'archives');
      const outDir = path.join(tmpDir, 'out');

      createSyntheticArchives(archivesDir, {
        [target]: {
          mutateEntries: (entries) =>
            entries.map((e) => (e.name === binaryName ? { ...e, content: wrongBytes } : e)),
        },
      });

      const result = runStage(
        ['--version', '0.2.0', '--archives', archivesDir, '--out', outDir],
        childTmpDir
      );
      assertStageFailedClosed(result, outDir, expectedPattern);
    });
  }
});

test('atomic publish: non-existent --out stays absent on manifest ENOSPC and clean retry succeeds', () => {
  withTempDirSync('upstroke-stage-atomic-new-', (tmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outParent = path.join(tmpDir, 'publish-parent');
    const outDir = path.join(outParent, 'out');
    createSyntheticArchives(archivesDir);

    const options = {
      version: '0.2.0',
      archivesDir,
      outDir,
      repoRoot: REPO_ROOT,
      pack: false,
    };

    const originalWriteFileSync = fs.writeFileSync;
    let injectedCalls = 0;
    try {
      fs.writeFileSync = function patchedWriteFileSync(filePath, ...rest) {
        if (typeof filePath === 'string' && path.basename(filePath) === 'manifest.json') {
          injectedCalls += 1;
          const err = new Error(`ENOSPC: no space left on device, write '${filePath}'`);
          err.code = 'ENOSPC';
          throw err;
        }
        return originalWriteFileSync.call(this, filePath, ...rest);
      };

      assert.throws(
        () => stagePackages(options),
        (err) => err && err.code === 'ENOSPC'
      );
    } finally {
      fs.writeFileSync = originalWriteFileSync;
    }

    assert.strictEqual(injectedCalls, 1, 'Expected ENOSPC fault on manifest.json write');
    assert.strictEqual(fs.existsSync(outDir), false, 'Failed run must leave non-existent --out absent');
    assert.strictEqual(fs.existsSync(path.join(outDir, 'packages')), false);
    assert.strictEqual(fs.existsSync(path.join(outDir, 'manifest.json')), false);
    assert.deepStrictEqual(
      fs.readdirSync(outParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
      [],
      'Failed run must remove all sibling .upstroke-stage-publish-* directories'
    );

    const manifest = stagePackages(options);
    assert.strictEqual(manifest.version, '0.2.0');
    assert.strictEqual(manifest.packages.length, 6);
    assert.strictEqual(fs.existsSync(path.join(outDir, 'manifest.json')), true);
    const actualPackageDirs = fs.readdirSync(path.join(outDir, 'packages')).sort();
    const expectedPackageDirs = [...PLATFORMS.map((p) => p.packageDir), 'upstroke'].sort();
    assert.deepStrictEqual(actualPackageDirs, expectedPackageDirs);
    if (process.platform !== 'win32') {
      const probeDir = path.join(outParent, 'umask-probe');
      fs.mkdirSync(probeDir);
      const expectedMode = fs.statSync(probeDir).mode & 0o777;
      fs.rmdirSync(probeDir);
      assert.strictEqual(
        fs.statSync(outDir).mode & 0o777,
        expectedMode,
        `Committed --out directory must match umask-derived mode 0o${expectedMode.toString(8)} on non-win32`
      );
    }
    assert.deepStrictEqual(
      fs.readdirSync(outParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
      []
    );
  });
});

test('negative: refuses any pre-existing --out path (empty/non-empty dir, file, symlink) without modifying or removing it', () => {
  withTempDirSync('upstroke-stage-existing-out-', (tmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    createSyntheticArchives(archivesDir);

    const existingPathRe =
      /Refusing --out .*path already exists; pass a new directory path that does not exist yet/i;

    // Pre-existing empty directories (0o700 and 0o770 on POSIX; plain empty directory on win32).
    if (process.platform !== 'win32') {
      for (const desiredMode of [0o700, 0o770]) {
        const outParent = path.join(tmpDir, `empty-parent-${desiredMode.toString(8)}`);
        const outDir = path.join(outParent, 'out');
        fs.mkdirSync(outParent, { recursive: true });
        fs.mkdirSync(outDir, { mode: desiredMode });
        fs.chmodSync(outDir, desiredMode);
        const beforeStat = fs.lstatSync(outDir);
        assert.strictEqual(beforeStat.mode & 0o777, desiredMode);

        assert.throws(
          () =>
            stagePackages({
              version: '0.2.0',
              archivesDir,
              outDir,
              repoRoot: REPO_ROOT,
              pack: false,
            }),
          existingPathRe
        );

        // Verify refusal happened early before inspecting --archives.
        assert.throws(
          () =>
            stagePackages({
              version: '0.2.0',
              archivesDir: path.join(tmpDir, 'missing-archives-should-not-be-read'),
              outDir,
              repoRoot: REPO_ROOT,
              pack: false,
            }),
          existingPathRe
        );

        const afterStat = fs.lstatSync(outDir);
        assert.strictEqual(afterStat.isDirectory(), true);
        assert.deepStrictEqual(fs.readdirSync(outDir), []);
        assert.strictEqual(afterStat.dev, beforeStat.dev);
        assert.strictEqual(afterStat.ino, beforeStat.ino);
        assert.strictEqual(afterStat.mode & 0o777, desiredMode);
        assert.strictEqual(afterStat.mode & 0o7777, beforeStat.mode & 0o7777);
        assert.deepStrictEqual(
          fs.readdirSync(outParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
          []
        );
      }
    } else {
      const outParent = path.join(tmpDir, 'empty-parent-win32');
      const outDir = path.join(outParent, 'out');
      fs.mkdirSync(outDir, { recursive: true });

      assert.throws(
        () =>
          stagePackages({
            version: '0.2.0',
            archivesDir,
            outDir,
            repoRoot: REPO_ROOT,
            pack: false,
          }),
        existingPathRe
      );

      assert.strictEqual(fs.lstatSync(outDir).isDirectory(), true);
      assert.deepStrictEqual(fs.readdirSync(outDir), []);
      assert.deepStrictEqual(
        fs.readdirSync(outParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
        []
      );
    }

    // Pre-existing non-empty directory is refused without modifying its contents.
    const nonEmptyParent = path.join(tmpDir, 'non-empty-parent');
    const nonEmptyOutDir = path.join(nonEmptyParent, 'out');
    fs.mkdirSync(nonEmptyOutDir, { recursive: true });
    const sentinelPath = path.join(nonEmptyOutDir, 'keep.txt');
    const sentinelBytes = Buffer.from('do-not-modify\n', 'utf8');
    fs.writeFileSync(sentinelPath, sentinelBytes);

    assert.throws(
      () =>
        stagePackages({
          version: '0.2.0',
          archivesDir,
          outDir: nonEmptyOutDir,
          repoRoot: REPO_ROOT,
          pack: false,
        }),
      existingPathRe
    );
    assert.deepStrictEqual(fs.readdirSync(nonEmptyOutDir), ['keep.txt']);
    assert.strictEqual(Buffer.compare(fs.readFileSync(sentinelPath), sentinelBytes), 0);
    assert.deepStrictEqual(
      fs.readdirSync(nonEmptyParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
      []
    );

    // Pre-existing regular file is refused without modifying or deleting it.
    const fileParent = path.join(tmpDir, 'file-parent');
    const fileOutPath = path.join(fileParent, 'out');
    fs.mkdirSync(fileParent, { recursive: true });
    const fileBytes = Buffer.from('existing-regular-file\n', 'utf8');
    fs.writeFileSync(fileOutPath, fileBytes);
    const fileStatBefore = fs.lstatSync(fileOutPath);

    assert.throws(
      () =>
        stagePackages({
          version: '0.2.0',
          archivesDir,
          outDir: fileOutPath,
          repoRoot: REPO_ROOT,
          pack: false,
        }),
      existingPathRe
    );
    const fileStatAfter = fs.lstatSync(fileOutPath);
    assert.strictEqual(fileStatAfter.isFile(), true);
    assert.strictEqual(Buffer.compare(fs.readFileSync(fileOutPath), fileBytes), 0);
    if (process.platform !== 'win32') {
      assert.strictEqual(fileStatAfter.dev, fileStatBefore.dev);
      assert.strictEqual(fileStatAfter.ino, fileStatBefore.ino);
    }
    assert.deepStrictEqual(
      fs.readdirSync(fileParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
      []
    );

    // Pre-existing symlinks (both valid target and dangling symlink) on POSIX.
    if (process.platform !== 'win32') {
      const linkParent = path.join(tmpDir, 'symlink-parent');
      const linkTarget = path.join(linkParent, 'real-target');
      const validLinkOut = path.join(linkParent, 'valid-link-out');
      const danglingTarget = path.join(linkParent, 'missing-target');
      const danglingLinkOut = path.join(linkParent, 'dangling-link-out');

      fs.mkdirSync(linkTarget, { recursive: true });
      fs.symlinkSync(linkTarget, validLinkOut);
      fs.symlinkSync(danglingTarget, danglingLinkOut);
      assert.strictEqual(fs.existsSync(danglingLinkOut), false);
      assert.strictEqual(fs.lstatSync(danglingLinkOut).isSymbolicLink(), true);

      assert.throws(
        () =>
          stagePackages({
            version: '0.2.0',
            archivesDir,
            outDir: validLinkOut,
            repoRoot: REPO_ROOT,
            pack: false,
          }),
        existingPathRe
      );
      assert.strictEqual(fs.lstatSync(validLinkOut).isSymbolicLink(), true);
      assert.strictEqual(fs.readlinkSync(validLinkOut), linkTarget);
      assert.deepStrictEqual(fs.readdirSync(linkTarget), []);

      assert.throws(
        () =>
          stagePackages({
            version: '0.2.0',
            archivesDir,
            outDir: danglingLinkOut,
            repoRoot: REPO_ROOT,
            pack: false,
          }),
        existingPathRe
      );
      assert.strictEqual(fs.lstatSync(danglingLinkOut).isSymbolicLink(), true);
      assert.strictEqual(fs.readlinkSync(danglingLinkOut), danglingTarget);
      assert.strictEqual(fs.existsSync(danglingTarget), false);
      assert.deepStrictEqual(
        fs.readdirSync(linkParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
        []
      );

      // Non-ENOENT lstatSync failure (ENOTDIR when parent component is a regular file).
      assert.throws(
        () =>
          stagePackages({
            version: '0.2.0',
            archivesDir,
            outDir: path.join(fileOutPath, 'child'),
            repoRoot: REPO_ROOT,
            pack: false,
          }),
        /Cannot inspect --out path/i
      );
    }
  });
});

test('atomic publish: new --out respects umask on POSIX and commits atomically via single rename', () => {
  withTempDirSync('upstroke-stage-umask-rename-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    createSyntheticArchives(archivesDir);
    const expectedPackageDirs = [...PLATFORMS.map((p) => p.packageDir), 'upstroke'].sort();

    // Newly created --out under restrictive umask 0o077 must get 0o700, not hardcoded 0o755.
    if (process.platform !== 'win32') {
      const umaskParent = path.join(tmpDir, 'umask-parent');
      const umaskOutDir = path.join(umaskParent, 'out');
      fs.mkdirSync(umaskParent, { recursive: true });

      const umaskScript = [
        'import { pathToFileURL } from "node:url";',
        'process.umask(0o077);',
        'const { stagePackages } = await import(pathToFileURL(process.env.UPSTROKE_STAGE_SCRIPT).href);',
        'stagePackages({',
        '  version: "0.2.0",',
        '  archivesDir: process.env.UPSTROKE_ARCHIVES_DIR,',
        '  outDir: process.env.UPSTROKE_OUT_DIR,',
        '  repoRoot: process.env.UPSTROKE_REPO_ROOT,',
        '  pack: false,',
        '});',
      ].join('\n');

      const child = spawnSync(process.execPath, ['--input-type=module', '-e', umaskScript], {
        cwd: REPO_ROOT,
        env: {
          ...process.env,
          TMPDIR: childTmpDir,
          TMP: childTmpDir,
          TEMP: childTmpDir,
          UPSTROKE_STAGE_SCRIPT: STAGE_SCRIPT_PATH,
          UPSTROKE_ARCHIVES_DIR: archivesDir,
          UPSTROKE_OUT_DIR: umaskOutDir,
          UPSTROKE_REPO_ROOT: REPO_ROOT,
        },
        encoding: 'utf8',
        timeout: STAGE_TIMEOUT_MS,
        killSignal: 'SIGKILL',
      });
      assert.strictEqual(child.error, undefined);
      assert.strictEqual(child.signal, null);
      assert.strictEqual(child.status, 0, `umask child failed:\n${child.stderr}`);
      assert.strictEqual(fs.existsSync(path.join(umaskOutDir, 'manifest.json')), true);
      assert.strictEqual(
        fs.statSync(umaskOutDir).mode & 0o777,
        0o700,
        'Newly created --out under umask 0o077 must have mode 0o700, not 0o755'
      );
      assert.deepStrictEqual(
        fs.readdirSync(umaskParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
        []
      );
    }

    // Both default platform and platform: 'win32' commit via exactly one fs.renameSync onto outDir
    // and zero fs.rmdirSync / publishDir fs.chmodSync calls.
    const platformCases = [
      { label: 'default', extraOptions: {} },
      { label: 'win32', extraOptions: { platform: 'win32' } },
    ];
    for (const { label, extraOptions } of platformCases) {
      const outParent = path.join(tmpDir, `single-rename-${label}-parent`);
      const outDir = path.join(outParent, 'out');
      fs.mkdirSync(outParent, { recursive: true });

      const originalRenameSync = fs.renameSync;
      const originalRmdirSync = fs.rmdirSync;
      const originalChmodSync = fs.chmodSync;
      const renameCalls = [];
      const rmdirCalls = [];
      const publishDirChmodCalls = [];

      try {
        fs.renameSync = function spiedRenameSync(oldPath, newPath) {
          if (typeof newPath === 'string' && path.resolve(newPath) === path.resolve(outDir)) {
            renameCalls.push({ oldPath, newPath });
          }
          return originalRenameSync.call(this, oldPath, newPath);
        };
        fs.rmdirSync = function spiedRmdirSync(target, ...rest) {
          if (typeof target === 'string' && path.resolve(target) === path.resolve(outDir)) {
            rmdirCalls.push(target);
          }
          return originalRmdirSync.call(this, target, ...rest);
        };
        fs.chmodSync = function spiedChmodSync(target, mode) {
          if (
            typeof target === 'string' &&
            (path.resolve(target) === path.resolve(outDir) ||
              (path.basename(target) === 'out' &&
                path.basename(path.dirname(target)).startsWith('.upstroke-stage-publish-')))
          ) {
            publishDirChmodCalls.push({ target, mode });
          }
          return originalChmodSync.call(this, target, mode);
        };

        const manifest = stagePackages({
          version: '0.2.0',
          archivesDir,
          outDir,
          repoRoot: REPO_ROOT,
          pack: false,
          ...extraOptions,
        });
        assert.strictEqual(manifest.version, '0.2.0');
        assert.strictEqual(manifest.packages.length, 6);
      } finally {
        fs.renameSync = originalRenameSync;
        fs.rmdirSync = originalRmdirSync;
        fs.chmodSync = originalChmodSync;
      }

      assert.strictEqual(
        renameCalls.length,
        1,
        `Expected exactly 1 fs.renameSync onto outDir for ${label}, got ${renameCalls.length}`
      );
      assert.strictEqual(path.basename(renameCalls[0].oldPath), 'out');
      assert.strictEqual(
        path.basename(path.dirname(renameCalls[0].oldPath)).startsWith('.upstroke-stage-publish-'),
        true
      );
      assert.deepStrictEqual(
        rmdirCalls,
        [],
        `Expected zero fs.rmdirSync calls on outDir for ${label}`
      );
      assert.deepStrictEqual(
        publishDirChmodCalls,
        [],
        `Expected zero fs.chmodSync calls on publishDir/outDir for ${label}`
      );
      assert.strictEqual(fs.existsSync(path.join(outDir, 'manifest.json')), true);
      assert.deepStrictEqual(fs.readdirSync(path.join(outDir, 'packages')).sort(), expectedPackageDirs);
      assert.deepStrictEqual(
        fs.readdirSync(outParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
        []
      );
    }
  });
});

test('atomic publish: non-existent --out under unwritable parent (0o555 and EROFS) is refused cleanly', () => {
  withTempDirSync('upstroke-stage-unwritable-parent-', (tmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    createSyntheticArchives(archivesDir);

    if (process.platform !== 'win32' && !(typeof process.getuid === 'function' && process.getuid() === 0)) {
      const roParent = path.join(tmpDir, 'ro-parent');
      const roOutDir = path.join(roParent, 'out');
      fs.mkdirSync(roParent, { recursive: true });
      fs.chmodSync(roParent, 0o555);
      try {
        assert.throws(
          () =>
            stagePackages({
              version: '0.2.0',
              archivesDir,
              outDir: roOutDir,
              repoRoot: REPO_ROOT,
              pack: false,
            }),
          (err) => {
            assert.ok(err instanceof Error);
            assert.strictEqual(err.code, 'EACCES');
            assert.match(err.message, /Cannot atomically stage/i);
            assert.match(err.message, /parent directory .* is not writable for atomic staging/i);
            assert.match(err.message, /EACCES/);
            assert.strictEqual(
              err.message.includes(path.join(roOutDir, 'staged')),
              false,
              `Error must not suggest nested staged child under --out: ${err.message}`
            );
            return true;
          }
        );

        // Verify refusal happened early before inspecting/extracting archives.
        assert.throws(
          () =>
            stagePackages({
              version: '0.2.0',
              archivesDir: path.join(tmpDir, 'missing-archives-should-not-be-read'),
              outDir: roOutDir,
              repoRoot: REPO_ROOT,
              pack: false,
            }),
          (err) =>
            err instanceof Error &&
            err.code === 'EACCES' &&
            /parent directory .* is not writable for atomic staging/i.test(err.message) &&
            !err.message.includes(path.join(roOutDir, 'staged'))
        );

        assert.strictEqual(
          fs.existsSync(roOutDir),
          false,
          'Refused unwritable-parent run must leave non-existent --out absent'
        );
        assert.deepStrictEqual(
          fs.readdirSync(roParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
          []
        );
      } finally {
        fs.chmodSync(roParent, 0o755);
      }
    }

    // Mocked EROFS on sibling mkdtempSync (cross-platform, also exercises publish-time refusal).
    const rofsParent = path.join(tmpDir, 'rofs-parent');
    const rofsOutDir = path.join(rofsParent, 'out');
    fs.mkdirSync(rofsParent, { recursive: true });

    const originalMkdtempSync = fs.mkdtempSync;
    let rofsCalls = 0;
    try {
      fs.mkdtempSync = function patchedMkdtempSync(prefix, ...rest) {
        if (typeof prefix === 'string' && path.basename(prefix).startsWith('.upstroke-stage-publish-')) {
          rofsCalls += 1;
          const err = new Error(`EROFS: read-only file system, mkdtemp '${prefix}'`);
          err.code = 'EROFS';
          throw err;
        }
        return originalMkdtempSync.call(this, prefix, ...rest);
      };

      assert.throws(
        () =>
          stagePackages({
            version: '0.2.0',
            archivesDir,
            outDir: rofsOutDir,
            repoRoot: REPO_ROOT,
            pack: false,
          }),
        (err) => {
          assert.ok(err instanceof Error);
          assert.strictEqual(err.code, 'EROFS');
          assert.match(err.message, /Cannot atomically stage/i);
          assert.match(err.message, /parent directory .* is not writable for atomic staging/i);
          assert.match(err.message, /EROFS/);
          assert.strictEqual(
            err.message.includes(path.join(rofsOutDir, 'staged')),
            false,
            `Error must not suggest nested staged child under --out: ${err.message}`
          );
          return true;
        }
      );
    } finally {
      fs.mkdtempSync = originalMkdtempSync;
    }

    assert.strictEqual(rofsCalls, 1);
    assert.strictEqual(
      fs.existsSync(rofsOutDir),
      false,
      'Mocked EROFS refusal must leave non-existent --out absent'
    );
    assert.deepStrictEqual(
      fs.readdirSync(rofsParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
      []
    );
  });
});

test('atomic publish: concurrent race preserves winner output (POSIX and simulated Windows)', () => {
  withTempDirSync('upstroke-stage-race-', (tmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const fixtures = createSyntheticArchives(archivesDir);
    const expectedPackageDirs = [...PLATFORMS.map((p) => p.packageDir), 'upstroke'].sort();

    function assertWinnerIntact(outDir, expectedVersion) {
      const manifestPath = path.join(outDir, 'manifest.json');
      assert.strictEqual(fs.existsSync(manifestPath), true, 'Winner manifest.json must remain intact');
      const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
      assert.strictEqual(manifest.version, expectedVersion);
      assert.strictEqual(manifest.packages.length, 6);
      assert.deepStrictEqual(fs.readdirSync(path.join(outDir, 'packages')).sort(), expectedPackageDirs);
      for (const platform of PLATFORMS) {
        const fixture = fixtures.get(platform.target);
        const stagedBin = fs.readFileSync(
          path.join(outDir, 'packages', platform.packageDir, 'bin', platform.binaryName)
        );
        assert.strictEqual(Buffer.compare(stagedBin, fixture.binaryBytes), 0);
      }
    }

    // Part 1: POSIX writable-parent race where concurrent winner creates and populates outDir before loser renames.
    if (process.platform !== 'win32') {
      const posixParent = path.join(tmpDir, 'posix-race-parent');
      const posixOutDir = path.join(posixParent, 'out');
      fs.mkdirSync(posixParent, { recursive: true });

      const winnerOptions = {
        version: '0.2.0',
        archivesDir,
        outDir: posixOutDir,
        repoRoot: REPO_ROOT,
        pack: false,
      };
      const loserOptions = {
        version: '0.2.1',
        archivesDir,
        outDir: posixOutDir,
        repoRoot: REPO_ROOT,
        pack: false,
      };

      const originalRenameSync = fs.renameSync;
      let raceTriggered = false;
      try {
        fs.renameSync = function patchedRenameSync(oldPath, newPath) {
          if (
            !raceTriggered &&
            typeof oldPath === 'string' &&
            typeof newPath === 'string' &&
            path.basename(oldPath) === 'out' &&
            path.basename(path.dirname(oldPath)).startsWith('.upstroke-stage-publish-') &&
            path.resolve(newPath) === path.resolve(posixOutDir)
          ) {
            raceTriggered = true;
            fs.renameSync = originalRenameSync;
            stagePackages(winnerOptions);
            return originalRenameSync.call(this, oldPath, newPath);
          }
          return originalRenameSync.call(this, oldPath, newPath);
        };

        assert.throws(
          () => stagePackages(loserOptions),
          (err) => err && (err.code === 'ENOTEMPTY' || err.code === 'EEXIST')
        );
      } finally {
        fs.renameSync = originalRenameSync;
      }

      assert.strictEqual(raceTriggered, true);
      assertWinnerIntact(posixOutDir, '0.2.0');
      assert.deepStrictEqual(
        fs.readdirSync(posixParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
        []
      );
    }

    // Part 2: Simulated Windows (platform: 'win32') race for both EPERM and EEXIST on renameSync.
    for (const errCode of ['EPERM', 'EEXIST']) {
      const winParent = path.join(tmpDir, `win-race-${errCode.toLowerCase()}-parent`);
      const winOutDir = path.join(winParent, 'out');
      fs.mkdirSync(winParent, { recursive: true });

      const originalRenameSync = fs.renameSync;
      let raceTriggered = false;
      try {
        fs.renameSync = function patchedRenameSync(oldPath, newPath) {
          if (
            !raceTriggered &&
            typeof oldPath === 'string' &&
            typeof newPath === 'string' &&
            path.basename(oldPath) === 'out' &&
            path.basename(path.dirname(oldPath)).startsWith('.upstroke-stage-publish-') &&
            path.resolve(newPath) === path.resolve(winOutDir)
          ) {
            raceTriggered = true;
            fs.renameSync = originalRenameSync;
            stagePackages({
              version: '0.2.0',
              archivesDir,
              outDir: winOutDir,
              repoRoot: REPO_ROOT,
              pack: false,
              platform: 'win32',
            });
            const err = new Error(
              `${errCode}: simulated Windows rename collision, rename '${oldPath}' -> '${newPath}'`
            );
            err.code = errCode;
            throw err;
          }
          return originalRenameSync.call(this, oldPath, newPath);
        };

        assert.throws(
          () =>
            stagePackages({
              version: '0.2.1',
              archivesDir,
              outDir: winOutDir,
              repoRoot: REPO_ROOT,
              pack: false,
              platform: 'win32',
            }),
          (err) => err && err.code === errCode
        );
      } finally {
        fs.renameSync = originalRenameSync;
      }

      assert.strictEqual(raceTriggered, true);
      assertWinnerIntact(winOutDir, '0.2.0');
      assert.deepStrictEqual(
        fs.readdirSync(winParent).filter((name) => name.startsWith('.upstroke-stage-publish-')),
        []
      );
    }
  });
});

test('negative: refuses --out ., CWD ancestors, and filesystem root without mutating CWD', () => {
  withTempDirSync('upstroke-stage-cwd-guard-', (tmpDir, childTmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    createSyntheticArchives(archivesDir);

    const existingPathRe =
      /Refusing --out .*path already exists; pass a new directory path that does not exist yet/i;

    // Part 1: CLI child process running with cwd === empty outDir and --out .
    const cwdOutDir = path.join(tmpDir, 'caller-cwd');
    fs.mkdirSync(cwdOutDir, { recursive: true });
    const beforeStat = fs.statSync(cwdOutDir);

    const result = runStage(
      ['--version', '0.2.0', '--archives', archivesDir, '--out', '.'],
      childTmpDir,
      STAGE_TIMEOUT_MS,
      {},
      cwdOutDir
    );
    assertStageFailedClosed(result, cwdOutDir, existingPathRe);
    assert.deepStrictEqual(fs.readdirSync(cwdOutDir), []);
    if (process.platform !== 'win32') {
      const afterStat = fs.statSync(cwdOutDir);
      assert.strictEqual(afterStat.dev, beforeStat.dev);
      assert.strictEqual(afterStat.ino, beforeStat.ino);
    }
    assert.deepStrictEqual(
      fs.readdirSync(tmpDir).filter((name) => name.startsWith('.upstroke-stage-publish-')),
      []
    );

    // Part 2: outDir is an ancestor of process.cwd().
    const ancestorOutDir = path.join(tmpDir, 'ancestor-out');
    const nestedCwd = path.join(ancestorOutDir, 'nested', 'work');
    fs.mkdirSync(nestedCwd, { recursive: true });

    const savedCwd = process.cwd();
    try {
      process.chdir(nestedCwd);
      assert.throws(
        () =>
          stagePackages({
            version: '0.2.0',
            archivesDir,
            outDir: ancestorOutDir,
            repoRoot: REPO_ROOT,
            pack: false,
          }),
        existingPathRe
      );
    } finally {
      process.chdir(savedCwd);
    }
    assert.strictEqual(fs.existsSync(nestedCwd), true);
    assert.deepStrictEqual(
      fs.readdirSync(tmpDir).filter((name) => name.startsWith('.upstroke-stage-publish-')),
      []
    );

    // Part 3: Filesystem root is refused cleanly before staging (before reading --archives).
    const fsRoot = path.parse(tmpDir).root;
    const missingArchives = path.join(tmpDir, 'missing-archives-should-not-be-read');
    assert.throws(
      () =>
        stagePackages({
          version: '0.2.0',
          archivesDir: missingArchives,
          outDir: fsRoot,
          repoRoot: REPO_ROOT,
          pack: false,
        }),
      existingPathRe
    );

    // Unmounted filesystem root (ENOENT on lstatSync) is also refused before staging.
    const originalLstatSync = fs.lstatSync;
    try {
      fs.lstatSync = function patchedLstatSync(target, ...rest) {
        if (typeof target === 'string' && target === fsRoot) {
          const err = new Error(`ENOENT: no such file or directory, lstat '${target}'`);
          err.code = 'ENOENT';
          throw err;
        }
        return originalLstatSync.call(this, target, ...rest);
      };

      assert.throws(
        () =>
          stagePackages({
            version: '0.2.0',
            archivesDir: missingArchives,
            outDir: fsRoot,
            repoRoot: REPO_ROOT,
            pack: false,
          }),
        /Refusing --out .*cannot atomically stage to a filesystem root; pass a new directory path that does not exist yet/i
      );
    } finally {
      fs.lstatSync = originalLstatSync;
    }
  });
});

test(
  'negative: FIFO replacing repo-root platform manifest fails immediately without hanging',
  process.platform === 'win32'
    ? { skip: 'POSIX mkfifo FIFO test is skipped on win32' }
    : {},
  () => {
    withTempDirSync('upstroke-stage-fifo-', (tmpDir, childTmpDir) => {
      const tempRepoRoot = path.join(tmpDir, 'repo-root');
      const archivesDir = path.join(tmpDir, 'archives');
      const outDir = path.join(tmpDir, 'out');

      createTempRepoRoot(tempRepoRoot);
      createSyntheticArchives(archivesDir);

      const platformsPath = path.join(tempRepoRoot, 'npm', 'platforms.json');
      fs.unlinkSync(platformsPath);
      const mkfifo = spawnSync('mkfifo', [platformsPath], { encoding: 'utf8' });
      assert.strictEqual(mkfifo.error, undefined, `mkfifo failed to spawn: ${mkfifo.error?.message}`);
      assert.strictEqual(mkfifo.status, 0, `mkfifo failed: ${mkfifo.stderr}`);
      assert.strictEqual(fs.lstatSync(platformsPath).isFIFO(), true);

      const result = runStage(
        [
          '--version',
          '0.2.0',
          '--archives',
          archivesDir,
          '--out',
          outDir,
          '--repo-root',
          tempRepoRoot,
        ],
        childTmpDir,
        5_000
      );
      assertStageFailedClosed(result, outDir, /platform manifest.*must be a regular file/i);
      assert.strictEqual(fs.existsSync(outDir), false);
    });
  }
);

test('inspectTarGzBuffer enforces maxExpandedBytes and exports MAX_ARCHIVE_EXPANDED_BYTES', () => {
  assert.strictEqual(MAX_ARCHIVE_EXPANDED_BYTES, 256 * 1024 * 1024);

  const bombTarGz = buildTarGz([
    {
      name: 'upstroke',
      content: Buffer.alloc(64 * 1024, 0),
      mode: 0o755,
    },
  ]);
  assert.ok(
    bombTarGz.length < 1024,
    `Expected highly compressible tar.gz fixture (<1024 bytes), got ${bombTarGz.length} bytes`
  );

  assert.throws(
    () => inspectTarGzBuffer(bombTarGz, { maxExpandedBytes: 4096 }),
    /exceeds maximum allowed limit.*4096/i
  );

  for (const invalidLimit of [0, -1, 1.5, '4096', null, NaN, Infinity]) {
    assert.throws(
      () => inspectTarGzBuffer(bombTarGz, { maxExpandedBytes: invalidLimit }),
      /positive safe integer/i
    );
  }

  const entries = inspectTarGzBuffer(bombTarGz, { maxExpandedBytes: 128 * 1024 });
  assert.strictEqual(entries.length, 1);
  assert.strictEqual(entries[0].name, 'upstroke');
  assert.strictEqual(entries[0].size, 64 * 1024);
});

test('negative: stagePackages enforces maxArchiveExpandedBytes on oversized tar.gz and DEFLATE zip archives', () => {
  const capBytes = 32 * 1024;

  // Case 1: Highly compressible oversized .tar.gz archive.
  withTempDirSync('upstroke-stage-bomb-tar-', (tmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    const bigElf = Buffer.concat([
      Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01, 0x01, 0x00]),
      Buffer.alloc(128 * 1024, 0),
    ]);

    const fixtures = createSyntheticArchives(archivesDir, {
      'x86_64-unknown-linux-musl': {
        mutateEntries: (entries) =>
          entries.map((e) => (e.name === 'upstroke' ? { ...e, content: bigElf } : e)),
      },
    });
    const tarArchiveSize = fs.statSync(fixtures.get('x86_64-unknown-linux-musl').archivePath).size;
    assert.ok(
      tarArchiveSize < capBytes,
      `Expected compressed tar.gz (${tarArchiveSize} bytes) to be smaller than expansion cap (${capBytes} bytes)`
    );

    assert.throws(
      () =>
        stagePackages({
          version: '0.2.0',
          archivesDir,
          outDir,
          repoRoot: REPO_ROOT,
          pack: false,
          maxArchiveExpandedBytes: capBytes,
        }),
      /exceeds maximum allowed limit.*32768/i
    );
    assert.strictEqual(fs.existsSync(outDir), false);
  });

  // Case 2: Highly compressible oversized DEFLATE .zip archive (honest declared size).
  withTempDirSync('upstroke-stage-bomb-zip-declared-', (tmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    const bigPe = Buffer.concat([
      Buffer.from([0x4d, 0x5a, 0x90, 0x00, 0x00, 0x01]),
      Buffer.alloc(128 * 1024, 0),
    ]);

    const fixtures = createSyntheticArchives(archivesDir, {
      'x86_64-pc-windows-msvc': {
        mutateEntries: (entries) =>
          entries.map((e) =>
            e.name === 'upstroke.exe' ? { ...e, content: bigPe, deflate: true } : { ...e, deflate: true }
          ),
      },
    });
    const zipArchiveSize = fs.statSync(fixtures.get('x86_64-pc-windows-msvc').archivePath).size;
    assert.ok(
      zipArchiveSize < capBytes,
      `Expected compressed zip (${zipArchiveSize} bytes) to be smaller than expansion cap (${capBytes} bytes)`
    );

    assert.throws(
      () =>
        stagePackages({
          version: '0.2.0',
          archivesDir,
          outDir,
          repoRoot: REPO_ROOT,
          pack: false,
          maxArchiveExpandedBytes: capBytes,
        }),
      /declared expanded size.*exceeds maximum allowed limit.*32768/i
    );
    assert.strictEqual(fs.existsSync(outDir), false);
  });

  // Case 3: Spoofed small declaredSize in a DEFLATE .zip archive still fails closed cleanly.
  withTempDirSync('upstroke-stage-bomb-zip-spoofed-', (tmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    const bigPe = Buffer.concat([
      Buffer.from([0x4d, 0x5a, 0x90, 0x00, 0x00, 0x01]),
      Buffer.alloc(128 * 1024, 0),
    ]);

    const fixtures = createSyntheticArchives(archivesDir, {
      'x86_64-pc-windows-msvc': {
        mutateEntries: (entries) =>
          entries.map((e) =>
            e.name === 'upstroke.exe'
              ? { ...e, content: bigPe, deflate: true, declaredSize: 64 }
              : { ...e, deflate: true }
          ),
      },
    });
    const zipArchiveSize = fs.statSync(fixtures.get('x86_64-pc-windows-msvc').archivePath).size;
    assert.ok(
      zipArchiveSize < capBytes,
      `Expected compressed zip (${zipArchiveSize} bytes) to be smaller than expansion cap (${capBytes} bytes)`
    );

    assert.throws(
      () =>
        stagePackages({
          version: '0.2.0',
          archivesDir,
          outDir,
          repoRoot: REPO_ROOT,
          pack: false,
          maxArchiveExpandedBytes: capBytes,
        }),
      /exceeds maximum allowed limit|Bad CRC-32/i
    );
    assert.strictEqual(fs.existsSync(outDir), false);
  });

  // Positive control: normal synthetic archives succeed under the same 32 KiB cap.
  withTempDirSync('upstroke-stage-bomb-control-', (tmpDir) => {
    const archivesDir = path.join(tmpDir, 'archives');
    const outDir = path.join(tmpDir, 'out');
    createSyntheticArchives(archivesDir);

    const manifest = stagePackages({
      version: '0.2.0',
      archivesDir,
      outDir,
      repoRoot: REPO_ROOT,
      pack: false,
      maxArchiveExpandedBytes: capBytes,
    });
    assert.strictEqual(manifest.version, '0.2.0');
    assert.strictEqual(fs.existsSync(path.join(outDir, 'manifest.json')), true);
  });
});
