#!/usr/bin/env node
'use strict';

const childProcess = require('child_process');
const os = require('os');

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

function resolveBinaryPath(
  platform = process.platform,
  arch = process.arch,
  resolveFn = require.resolve
) {
  if (platform && typeof platform === 'object') {
    const opts = platform;
    platform = opts.platform !== undefined ? opts.platform : process.platform;
    arch = opts.arch !== undefined ? opts.arch : process.arch;
    resolveFn = opts.resolve !== undefined ? opts.resolve : require.resolve;
  }

  const entry = lookupPlatform(platform, arch);
  if (!entry) {
    const err = new Error(formatMissingBinaryMessage(platform, arch, null, null));
    err.code = 'UPSTROKE_UNSUPPORTED_PLATFORM';
    throw err;
  }

  const specifier = `${entry.packageName}/bin/${entry.binaryName}`;
  try {
    return resolveFn(specifier);
  } catch (cause) {
    const err = new Error(formatMissingBinaryMessage(platform, arch, entry, cause));
    err.code = cause && typeof cause.code === 'string' ? cause.code : 'MODULE_NOT_FOUND';
    err.cause = cause;
    throw err;
  }
}

function main() {
  let binPath;
  try {
    binPath = resolveBinaryPath(process.platform, process.arch);
  } catch (err) {
    const message = err && err.message ? err.message : String(err);
    process.stderr.write(`${message}\n`);
    process.exit(1);
  }

  let child;
  try {
    child = childProcess.spawn(binPath, process.argv.slice(2), { stdio: 'inherit' });
  } catch (err) {
    const detail = err && err.message ? err.message : String(err);
    process.stderr.write(`upstroke: failed to spawn "${binPath}": ${detail}\n`);
    process.exit(1);
  }

  let settled = false;
  const signalListeners = [];

  function removeSignalListeners() {
    for (const [sig, handler] of signalListeners) {
      process.removeListener(sig, handler);
    }
    signalListeners.length = 0;
  }

  const handledSignals =
    process.platform === 'win32'
      ? ['SIGINT', 'SIGTERM']
      : ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT'];

  for (const sig of handledSignals) {
    const handler = () => {
      if (
        settled ||
        child.exitCode !== null ||
        child.signalCode !== null ||
        typeof child.pid !== 'number'
      ) {
        return;
      }
      if (
        sig === 'SIGINT' &&
        process.platform !== 'win32' &&
        process.stdin &&
        process.stdin.isTTY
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
    };
    signalListeners.push([sig, handler]);
    process.on(sig, handler);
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
      if (process.platform === 'win32') {
        process.exit(1);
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

    process.exit(typeof code === 'number' ? code : 1);
  });
}

module.exports = {
  PLATFORMS,
  lookupPlatform,
  resolveBinaryPath,
  formatMissingBinaryMessage,
};

if (require.main === module) {
  main();
}
