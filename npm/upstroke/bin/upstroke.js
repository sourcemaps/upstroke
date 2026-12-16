#!/usr/bin/env node
'use strict';

const childProcess = require('child_process');
const fs = require('fs');
const moduleApi = require('module');
const os = require('os');
const path = require('path');

function getRealScriptPath() {
  try {
    return fs.realpathSync(__filename);
  } catch (_err) {
    return __filename;
  }
}

function shouldForwardSignalToChild(platform, signal) {
  return !(platform === 'win32' && signal === 'SIGINT');
}

function isPlainObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function hasOwn(obj, key) {
  return Object.prototype.hasOwnProperty.call(obj, key);
}

const PLATFORMS = Object.freeze({
  'linux:x64': Object.freeze({
    packageName: '@upstroke/cli-linux-x64',
    binaryName: 'upstroke',
    os: 'linux',
    cpu: 'x64',
    target: 'x86_64-unknown-linux-musl',
  }),
  'linux:arm64': Object.freeze({
    packageName: '@upstroke/cli-linux-arm64',
    binaryName: 'upstroke',
    os: 'linux',
    cpu: 'arm64',
    target: 'aarch64-unknown-linux-musl',
  }),
  'darwin:arm64': Object.freeze({
    packageName: '@upstroke/cli-darwin-arm64',
    binaryName: 'upstroke',
    os: 'darwin',
    cpu: 'arm64',
    target: 'aarch64-apple-darwin',
  }),
  'darwin:x64': Object.freeze({
    packageName: '@upstroke/cli-darwin-x64',
    binaryName: 'upstroke',
    os: 'darwin',
    cpu: 'x64',
    target: 'x86_64-apple-darwin',
  }),
  'win32:x64': Object.freeze({
    packageName: '@upstroke/cli-win32-x64',
    binaryName: 'upstroke.exe',
    os: 'win32',
    cpu: 'x64',
    target: 'x86_64-pc-windows-msvc',
  }),
});

function lookupPlatform(platform = process.platform, arch = process.arch) {
  if (typeof platform !== 'string' || typeof arch !== 'string') {
    return null;
  }
  const key = `${platform}:${arch}`;
  return Object.prototype.hasOwnProperty.call(PLATFORMS, key) ? PLATFORMS[key] : null;
}

function formatMissingBinaryMessage(platformOrOpts, arch, third, fourth) {
  let platform;
  let cpu;
  let entry;
  let cause;

  if (platformOrOpts && typeof platformOrOpts === 'object') {
    platform = platformOrOpts.platform;
    cpu = platformOrOpts.arch;
    entry =
      platformOrOpts.entry !== undefined
        ? platformOrOpts.entry
        : lookupPlatform(platform, cpu);
    cause =
      platformOrOpts.cause !== undefined
        ? platformOrOpts.cause
        : platformOrOpts.error;
  } else {
    platform = platformOrOpts;
    cpu = arch;
    if (third && typeof third === 'object' && 'packageName' in third) {
      entry = third;
      cause = fourth;
    } else if (fourth !== undefined) {
      entry = third;
      cause = fourth;
    } else {
      entry = lookupPlatform(platform, cpu);
      cause = third;
    }
  }

  const detectedPlatform = typeof platform === 'string' ? platform : String(platform);
  const detectedArch = typeof cpu === 'string' ? cpu : String(cpu);
  const errorCode =
    cause && typeof cause.code === 'string' && cause.code.length > 0 ? cause.code : null;
  const codeSuffix = errorCode ? ` (${errorCode})` : '';

  const lines = [];

  if (entry) {
    lines.push(
      `upstroke: could not locate the prebuilt binary package "${entry.packageName}" for ${detectedPlatform} ${detectedArch}${codeSuffix}.`
    );
    lines.push('');
    lines.push('Likely causes:');
    lines.push(
      '  - Your package manager was invoked with --omit=optional or --no-optional, skipping platform packages.'
    );
    lines.push(
      '  - Dependencies were installed from a lockfile written on another OS or CPU architecture.'
    );
    lines.push(
      '  - Reinstall with optional dependencies enabled (for example: npm install -g upstroke).'
    );
  } else {
    lines.push(
      `upstroke: prebuilt npm binaries are not available for platform ${detectedPlatform} ${detectedArch}${codeSuffix}.`
    );
    if (detectedPlatform === 'win32' && detectedArch === 'arm64') {
      lines.push('');
      lines.push(
        'Note: Windows arm64 is not yet built natively. The Windows x64 build runs under emulation:'
      );
      lines.push(
        '  - On arm64 Node.js, download the Windows x64 GitHub release archive from https://github.com/sourcemaps/upstroke/releases instead.'
      );
      lines.push(
        '  - npm install -g upstroke --cpu=x64 works only with an x64 build of Node.js.'
      );
    }
  }

  lines.push('');
  lines.push('Supported platforms:');
  for (const item of Object.values(PLATFORMS)) {
    lines.push(`  - ${item.os} ${item.cpu} (${item.packageName})`);
  }

  lines.push('');
  lines.push('Alternative install options:');
  lines.push('  - cargo install upstroke --locked');
  lines.push('  - https://github.com/sourcemaps/upstroke/releases');

  return lines.join('\n');
}

function formatVersionMismatchMessage({
  entry,
  expectedVersion,
  foundVersion,
  resolvedPackagePath,
} = {}) {
  const packageName =
    entry && typeof entry.packageName === 'string' ? entry.packageName : 'unknown platform package';
  const expected =
    typeof expectedVersion === 'string' && expectedVersion.length > 0
      ? expectedVersion
      : String(expectedVersion);
  const found =
    typeof foundVersion === 'string' && foundVersion.length > 0
      ? foundVersion
      : String(foundVersion);
  const manifestPath =
    typeof resolvedPackagePath === 'string' && resolvedPackagePath.length > 0
      ? resolvedPackagePath
      : '<unknown>';

  const lines = [
    `upstroke: version mismatch for platform package "${packageName}": expected ${expected}, found ${found} (resolved at ${manifestPath}).`,
    '',
    'Likely causes:',
    '  - Your package manager was invoked with --omit=optional or --no-optional, leaving an older or different platform package resolved from an ancestor node_modules directory.',
    `  - The installed "${packageName}" package is out of sync with the "upstroke" launcher package.`,
    '',
    'How to fix:',
    `  - Reinstall with optional dependencies enabled so "upstroke" and "${packageName}" both match version ${expected} (for example: npm install -g upstroke@${expected}).`,
    '',
    'Alternative install options:',
    '  - cargo install upstroke --locked',
    '  - https://github.com/sourcemaps/upstroke/releases',
  ];

  return lines.join('\n');
}

function readJsonManifest(manifestPath, label) {
  let raw;
  try {
    raw = fs.readFileSync(manifestPath, 'utf8');
  } catch (cause) {
    const detail = cause && cause.message ? cause.message : String(cause);
    const err = new Error(`upstroke: failed to read ${label} manifest at "${manifestPath}": ${detail}`);
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    err.cause = cause;
    throw err;
  }

  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (cause) {
    const detail = cause && cause.message ? cause.message : String(cause);
    const err = new Error(`upstroke: failed to parse ${label} manifest at "${manifestPath}": ${detail}`);
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    err.cause = cause;
    throw err;
  }

  if (!isPlainObject(parsed)) {
    const err = new Error(
      `upstroke: invalid ${label} manifest at "${manifestPath}": expected a JSON object.`
    );
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    throw err;
  }

  return parsed;
}

function resolveBinaryPath(
  platform = process.platform,
  arch = process.arch,
  resolveFn = require.resolve,
  rootPackageJsonPath
) {
  if (platform && typeof platform === 'object') {
    const opts = platform;
    platform = opts.platform !== undefined ? opts.platform : process.platform;
    arch = opts.arch !== undefined ? opts.arch : process.arch;
    resolveFn = opts.resolve !== undefined ? opts.resolve : require.resolve;
    rootPackageJsonPath =
      opts.rootPackageJsonPath !== undefined ? opts.rootPackageJsonPath : undefined;
  }

  const entry = lookupPlatform(platform, arch);
  if (!entry) {
    const err = new Error(formatMissingBinaryMessage(platform, arch, null, null));
    err.code = 'UPSTROKE_UNSUPPORTED_PLATFORM';
    throw err;
  }

  const realScriptPath = getRealScriptPath();
  const realScriptDir = path.dirname(realScriptPath);

  const manifestSpecifier = `${entry.packageName}/package.json`;
  let platformPkgJsonPath;
  try {
    platformPkgJsonPath =
      resolveFn === require.resolve && realScriptPath !== __filename
        ? moduleApi.createRequire(realScriptPath).resolve(manifestSpecifier)
        : resolveFn(manifestSpecifier);
  } catch (cause) {
    const err = new Error(formatMissingBinaryMessage(platform, arch, entry, cause));
    err.code = cause && typeof cause.code === 'string' ? cause.code : 'MODULE_NOT_FOUND';
    err.cause = cause;
    throw err;
  }

  if (typeof platformPkgJsonPath !== 'string' || platformPkgJsonPath.length === 0) {
    const err = new Error(
      `upstroke: invalid resolved manifest path for "${entry.packageName}": expected a non-empty string.`
    );
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    throw err;
  }

  let resolvedRootPackageJsonPath;
  if (rootPackageJsonPath === undefined) {
    resolvedRootPackageJsonPath = path.resolve(realScriptDir, '..', 'package.json');
  } else if (typeof rootPackageJsonPath === 'string' && rootPackageJsonPath.length > 0) {
    resolvedRootPackageJsonPath = rootPackageJsonPath;
  } else {
    const err = new Error('upstroke: rootPackageJsonPath must be a non-empty string.');
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    throw err;
  }

  const platformPkg = readJsonManifest(platformPkgJsonPath, 'platform package');
  const rootPkg = readJsonManifest(resolvedRootPackageJsonPath, 'root package');

  if (typeof rootPkg.version !== 'string' || rootPkg.version.trim().length === 0) {
    const err = new Error(
      `upstroke: invalid root package manifest at "${resolvedRootPackageJsonPath}": missing non-empty string "version".`
    );
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    throw err;
  }

  if (!isPlainObject(rootPkg.optionalDependencies)) {
    const err = new Error(
      `upstroke: invalid root package manifest at "${resolvedRootPackageJsonPath}": missing object "optionalDependencies".`
    );
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    throw err;
  }

  const rawPinned = hasOwn(rootPkg.optionalDependencies, entry.packageName)
    ? rootPkg.optionalDependencies[entry.packageName]
    : undefined;
  if (typeof rawPinned !== 'string' || rawPinned.trim().length === 0) {
    const err = new Error(
      `upstroke: invalid root package manifest at "${resolvedRootPackageJsonPath}": missing or invalid optionalDependencies["${entry.packageName}"] (expected non-empty string).`
    );
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    throw err;
  }
  const pinnedOptionalVersion = rawPinned;

  if (platformPkg.name !== undefined && platformPkg.name !== entry.packageName) {
    const err = new Error(
      `upstroke: invalid platform package manifest at "${platformPkgJsonPath}": expected name "${entry.packageName}", found ${JSON.stringify(platformPkg.name)}.`
    );
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    throw err;
  }

  if (typeof platformPkg.version !== 'string' || platformPkg.version.trim().length === 0) {
    const err = new Error(
      `upstroke: invalid platform package manifest at "${platformPkgJsonPath}": missing non-empty string "version".`
    );
    err.code = 'UPSTROKE_INVALID_MANIFEST';
    throw err;
  }

  if (platformPkg.version !== rootPkg.version) {
    const err = new Error(
      formatVersionMismatchMessage({
        entry,
        expectedVersion: rootPkg.version,
        foundVersion: platformPkg.version,
        resolvedPackagePath: platformPkgJsonPath,
      })
    );
    err.code = 'UPSTROKE_VERSION_MISMATCH';
    throw err;
  }

  if (platformPkg.version !== pinnedOptionalVersion) {
    const err = new Error(
      formatVersionMismatchMessage({
        entry,
        expectedVersion: pinnedOptionalVersion,
        foundVersion: platformPkg.version,
        resolvedPackagePath: platformPkgJsonPath,
      })
    );
    err.code = 'UPSTROKE_VERSION_MISMATCH';
    throw err;
  }

  const binPath = path.join(path.dirname(platformPkgJsonPath), 'bin', entry.binaryName);
  let binStat;
  try {
    binStat = fs.statSync(binPath);
  } catch (cause) {
    const err = new Error(formatMissingBinaryMessage(platform, arch, entry, cause));
    err.code = cause && typeof cause.code === 'string' ? cause.code : 'MODULE_NOT_FOUND';
    err.cause = cause;
    throw err;
  }

  if (!binStat.isFile()) {
    const cause = new Error(`Expected regular file at "${binPath}"`);
    cause.code = binStat.isDirectory() ? 'EISDIR' : 'ENOENT';
    const err = new Error(formatMissingBinaryMessage(platform, arch, entry, cause));
    err.code = cause.code;
    err.cause = cause;
    throw err;
  }

  return binPath;
}

function main() {
  let binPath;
  try {
    binPath = resolveBinaryPath(process.platform, process.arch);
  } catch (err) {
    const message = err && err.message ? err.message : String(err);
    process.stderr.write(`${message}\n`);
    process.exit(1);
    return;
  }

  let child = null;
  let settled = false;
  const pendingSignals = [];
  const signalListeners = [];

  function removeSignalListeners() {
    for (const [sig, handler] of signalListeners) {
      process.removeListener(sig, handler);
    }
    signalListeners.length = 0;
  }

  function exitWithSignal(signal) {
    if (process.platform === 'win32') {
      process.exit(1);
      return;
    }
    const sigNum =
      (os.constants && os.constants.signals && os.constants.signals[signal]) || 1;
    try {
      process.kill(process.pid, signal);
    } catch (_err) {
      // Fall through to POSIX 128 + signum exit fallback.
    }
    process.exit(128 + sigNum);
  }

  function forwardSignalToChild(sig) {
    if (!shouldForwardSignalToChild(process.platform, sig)) {
      return;
    }
    if (
      settled ||
      !child ||
      child.exitCode !== null ||
      child.signalCode !== null ||
      typeof child.pid !== 'number'
    ) {
      return;
    }
    try {
      child.kill(sig);
    } catch (err) {
      if (!err || err.code !== 'ESRCH') {
        const rawDetail = err && err.message ? err.message : String(err);
        const detail = rawDetail.replace(/[\r\n]+/g, ' ');
        const code =
          err && typeof err.code === 'string' && err.code.length > 0 && !detail.includes(err.code)
            ? ` (${err.code})`
            : '';
        process.stderr.write(`upstroke: failed to forward ${sig} to child: ${detail}${code}\n`);
      }
    }
  }

  const handledSignals =
    process.platform === 'win32'
      ? ['SIGINT', 'SIGTERM']
      : ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT'];

  for (const sig of handledSignals) {
    const handler = () => {
      if (settled) {
        return;
      }
      if (!child) {
        pendingSignals.push(sig);
        return;
      }
      if (typeof child.pid !== 'number') {
        settled = true;
        removeSignalListeners();
        exitWithSignal(sig);
        return;
      }
      forwardSignalToChild(sig);
    };
    signalListeners.push([sig, handler]);
    process.on(sig, handler);
  }

  if (pendingSignals.length > 0) {
    settled = true;
    removeSignalListeners();
    exitWithSignal(pendingSignals[0]);
    return;
  }

  try {
    child = childProcess.spawn(binPath, process.argv.slice(2), { stdio: 'inherit' });
  } catch (err) {
    settled = true;
    removeSignalListeners();
    if (pendingSignals.length > 0) {
      exitWithSignal(pendingSignals[0]);
      return;
    }
    const detail = err && err.message ? err.message : String(err);
    process.stderr.write(`upstroke: failed to spawn "${binPath}": ${detail}\n`);
    process.exit(1);
    return;
  }

  child.on('error', (err) => {
    if (settled) {
      return;
    }
    settled = true;
    removeSignalListeners();
    const detail = err && err.message ? err.message : String(err);
    process.stderr.write(`upstroke: failed to spawn "${binPath}": ${detail}\n`);
    process.exit(1);
  });

  child.on('exit', (code, signal) => {
    if (settled) {
      return;
    }
    settled = true;
    removeSignalListeners();

    if (signal) {
      exitWithSignal(signal);
      return;
    }

    process.exit(typeof code === 'number' ? code : 1);
  });

  if (pendingSignals.length > 0) {
    if (typeof child.pid === 'number') {
      for (const sig of pendingSignals.splice(0, pendingSignals.length)) {
        forwardSignalToChild(sig);
      }
    } else {
      settled = true;
      removeSignalListeners();
      exitWithSignal(pendingSignals[0]);
      return;
    }
  }
}

module.exports = {
  PLATFORMS,
  lookupPlatform,
  resolveBinaryPath,
  formatMissingBinaryMessage,
  formatVersionMismatchMessage,
  shouldForwardSignalToChild,
};

if (require.main === module) {
  main();
}
