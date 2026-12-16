import { strict as assert } from 'node:assert';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..', '..');
const SHIM_PATH = path.join(REPO_ROOT, 'npm', 'upstroke', 'bin', 'upstroke.js');
const PLATFORMS_PATH = path.join(REPO_ROOT, 'npm', 'platforms.json');

const CHILD_TIMEOUT_MS = 15_000;
const IS_WIN32 = process.platform === 'win32';

const require = createRequire(import.meta.url);
const shim = require(SHIM_PATH);
const platformsManifest = JSON.parse(fs.readFileSync(PLATFORMS_PATH, 'utf8'));
const hostPlatform = shim.lookupPlatform(process.platform, process.arch);

function withTempDirSync(prefix, fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  try {
    return fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

async function withTempDir(prefix, fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  try {
    return await fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function buildCleanEnv(extra = {}) {
  const env = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value === undefined) {
      continue;
    }
    if (key === 'NODE_PATH') {
      continue;
    }
    env[key] = value;
  }

  const nodeBinDir = path.dirname(process.execPath);
  const pathKey = IS_WIN32 && !('PATH' in env) && 'Path' in env ? 'Path' : 'PATH';
  const currentPath = env[pathKey] || '';
  const pathEntries = currentPath.split(path.delimiter).filter(Boolean);
  if (pathEntries[0] !== nodeBinDir) {
    env[pathKey] = currentPath ? `${nodeBinDir}${path.delimiter}${currentPath}` : nodeBinDir;
  }

  for (const [key, value] of Object.entries(extra)) {
    if (value === undefined) {
      delete env[key];
    } else {
      env[key] = value;
    }
  }
  return env;
}

/**
 * Create a temporary package tree whose directory name contains a space, copy
 * the real launcher shim into `bin/upstroke.js`, and install a stub binary at
 * the exact platform package path under `node_modules` (exercising real
 * `require.resolve` with zero env-var overrides).
 */
function createShimFixture(tempRoot, stubJsSource) {
  assert.ok(hostPlatform, `Unsupported test host platform ${process.platform} ${process.arch}`);

  const pkgRoot = path.join(tempRoot, 'upstroke package dir');
  const binDir = path.join(pkgRoot, 'bin');
  fs.mkdirSync(binDir, { recursive: true });

  const copiedShimPath = path.join(binDir, 'upstroke.js');
  fs.copyFileSync(SHIM_PATH, copiedShimPath);
  if (!IS_WIN32) {
    fs.chmodSync(copiedShimPath, 0o755);
  }

  fs.writeFileSync(
    path.join(pkgRoot, 'package.json'),
    `${JSON.stringify(
      {
        name: 'upstroke',
        version: '0.0.0-test',
        bin: { upstroke: 'bin/upstroke.js' },
      },
      null,
      2
    )}\n`,
    'utf8'
  );

  const platPkgDir = path.join(pkgRoot, 'node_modules', ...hostPlatform.packageName.split('/'));
  const platBinDir = path.join(platPkgDir, 'bin');
  fs.mkdirSync(platBinDir, { recursive: true });

  fs.writeFileSync(
    path.join(platPkgDir, 'package.json'),
    `${JSON.stringify(
      {
        name: hostPlatform.packageName,
        version: '0.0.0-test',
        os: [hostPlatform.os],
        cpu: [hostPlatform.cpu],
      },
      null,
      2
    )}\n`,
    'utf8'
  );

  const platBinPath = path.join(platBinDir, hostPlatform.binaryName);
  let leadingArgs = [];

  if (IS_WIN32) {
    // Windows cannot directly execute a #!/usr/bin/env node shebang file as .exe
    // when spawned without a shell. Copy the active node.exe into the platform
    // package binary path and pass the stub script path as its first argument.
    fs.copyFileSync(process.execPath, platBinPath);
    const stubScriptPath = path.join(tempRoot, 'stub-binary.cjs');
    fs.writeFileSync(stubScriptPath, stubJsSource, 'utf8');
    leadingArgs = [stubScriptPath];
  } else {
    const script = stubJsSource.startsWith('#!')
      ? stubJsSource
      : `#!/usr/bin/env node\n${stubJsSource}`;
    fs.writeFileSync(platBinPath, script, { encoding: 'utf8', mode: 0o755 });
    fs.chmodSync(platBinPath, 0o755);
  }

  return { pkgRoot, copiedShimPath, platBinPath, leadingArgs };
}

function runShimSync(copiedShimPath, args, { cwd, env }) {
  const result = spawnSync(process.execPath, [copiedShimPath, ...args], {
    cwd,
    env,
    encoding: 'utf8',
    timeout: CHILD_TIMEOUT_MS,
    killSignal: 'SIGKILL',
  });
  assert.strictEqual(
    result.error,
    undefined,
    `Shim child process errored (timeout=${CHILD_TIMEOUT_MS}ms): ${result.error ? result.error.message : ''}`
  );
  return result;
}

/**
 * Spawn the copied shim asynchronously with a strict timeout deadline, wait for
 * a ready marker on stdout, invoke `onReady(child)`, and await full process
 * close while guaranteeing cleanup of timers and child processes.
 */
async function runInteractiveShim(copiedShimPath, args, { cwd, env, readyMarker, onReady }) {
  return await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [copiedShimPath, ...args], {
      cwd,
      env,
      stdio: ['pipe', 'pipe', 'pipe'],
      detached: !IS_WIN32,
    });

    let stdout = '';
    let stderr = '';
    let readyTriggered = false;
    let settled = false;

    const killTree = () => {
      if (!IS_WIN32 && typeof child.pid === 'number') {
        try {
          process.kill(-child.pid, 'SIGKILL');
        } catch {
          // Process group already exited.
        }
      }
      if (child.exitCode === null && child.signalCode === null) {
        try {
          child.kill('SIGKILL');
        } catch {
          // Child already exited.
        }
      }
      child.stdin.destroy();
      child.stdout.destroy();
      child.stderr.destroy();
    };

    const finishReject = (err) => {
      if (settled) {
        return;
      }
      settled = true;
      clearTimeout(timer);
      killTree();
      if (child.exitCode !== null || child.signalCode !== null) {
        reject(err);
        return;
      }
      const fallback = setTimeout(() => reject(err), 500);
      fallback.unref();
      child.once('close', () => {
        clearTimeout(fallback);
        reject(err);
      });
    };

    const timer = setTimeout(() => {
      finishReject(
        new Error(
          `Timed out after ${CHILD_TIMEOUT_MS}ms waiting for shim (ready=${readyTriggered}, stdout=${JSON.stringify(stdout)}, stderr=${JSON.stringify(stderr)})`
        )
      );
    }, CHILD_TIMEOUT_MS);

    child.stdout.setEncoding('utf8');
    child.stderr.setEncoding('utf8');

    child.stdout.on('data', (chunk) => {
      stdout += chunk;
      if (!readyTriggered && stdout.includes(readyMarker)) {
        readyTriggered = true;
        try {
          onReady(child);
        } catch (err) {
          finishReject(err);
        }
      }
    });

    child.stderr.on('data', (chunk) => {
      stderr += chunk;
    });

    child.on('error', (err) => {
      finishReject(err);
    });

    child.on('close', (code, signal) => {
      if (settled) {
        return;
      }
      settled = true;
      clearTimeout(timer);
      resolve({ code, signal, stdout, stderr, readyTriggered });
    });
  });
}

test('shim table parity with platforms.json and launcher file hygiene', () => {
  const rawShim = fs.readFileSync(SHIM_PATH);
  assert.strictEqual(
    rawShim.includes(0x0d),
    false,
    'npm/upstroke/bin/upstroke.js must use LF line endings only'
  );
  assert.strictEqual(
    rawShim.toString('utf8').startsWith('#!/usr/bin/env node\n'),
    true,
    'npm/upstroke/bin/upstroke.js must begin with a Unix node shebang'
  );

  if (!IS_WIN32) {
    const stat = fs.statSync(SHIM_PATH);
    assert.notStrictEqual(
      stat.mode & 0o111,
      0,
      `npm/upstroke/bin/upstroke.js must have executable mode bits (got 0o${(stat.mode & 0o777).toString(8)})`
    );
  }

  assert.strictEqual(Array.isArray(platformsManifest), true);
  assert.strictEqual(platformsManifest.length, 5);

  const shimEntries = Object.entries(shim.PLATFORMS);
  assert.strictEqual(shimEntries.length, platformsManifest.length);

  const expectedKeys = platformsManifest.map((entry) => `${entry.os}:${entry.cpu}`).sort();
  const actualKeys = Object.keys(shim.PLATFORMS).sort();
  assert.deepStrictEqual(actualKeys, expectedKeys);

  for (const entry of platformsManifest) {
    const key = `${entry.os}:${entry.cpu}`;
    assert.strictEqual(Object.prototype.hasOwnProperty.call(shim.PLATFORMS, key), true);
    const shimEntry = shim.PLATFORMS[key];
    assert.strictEqual(shimEntry.packageName, entry.packageName);
    assert.strictEqual(shimEntry.binaryName, entry.binaryName);
    assert.strictEqual(shimEntry.os, entry.os);
    assert.strictEqual(shimEntry.cpu, entry.cpu);
    assert.strictEqual(shimEntry.target, entry.target);
    assert.deepStrictEqual(shim.lookupPlatform(entry.os, entry.cpu), shimEntry);
  }

  assert.strictEqual(shim.lookupPlatform('win32', 'arm64'), null);
  assert.strictEqual(shim.lookupPlatform('freebsd', 'x64'), null);
});

test(
  'end-to-end exit-code passthrough (0, 1, 2, 3) via copied shim in spaced directory',
  hostPlatform ? {} : { skip: `Unsupported host platform ${process.platform} ${process.arch}` },
  () => {
    withTempDirSync('upstroke-shim-exit-', (tmpDir) => {
      const stubSource = [
        "'use strict';",
        'const code = Number.parseInt(process.argv[2], 10);',
        'if (!Number.isInteger(code)) {',
        '  process.stderr.write("invalid exit code\\n");',
        '  process.exit(99);',
        '}',
        'process.stdout.write(`STUB_EXIT=${code}\\n`);',
        'process.exit(code);',
        '',
      ].join('\n');

      const { pkgRoot, copiedShimPath, leadingArgs } = createShimFixture(tmpDir, stubSource);
      assert.strictEqual(copiedShimPath.includes(' '), true);

      for (const expectedCode of [0, 1, 2, 3]) {
        const result = runShimSync(copiedShimPath, [...leadingArgs, String(expectedCode)], {
          cwd: pkgRoot,
          env: buildCleanEnv(),
        });
        assert.strictEqual(result.signal, null);
        assert.strictEqual(
          result.status,
          expectedCode,
          `Expected exit code ${expectedCode}, got ${result.status} (stderr=${JSON.stringify(result.stderr)})`
        );
        assert.strictEqual(result.stdout.trim(), `STUB_EXIT=${expectedCode}`);
        assert.strictEqual(result.stderr, '');
      }
    });
  }
);

test(
  'verbatim argv forwarding without shell splitting or expansion',
  hostPlatform ? {} : { skip: `Unsupported host platform ${process.platform} ${process.arch}` },
  () => {
    withTempDirSync('upstroke-shim-argv-', (tmpDir) => {
      const stubSource = [
        "'use strict';",
        'process.stdout.write(JSON.stringify(process.argv.slice(2)));',
        '',
      ].join('\n');

      const { pkgRoot, copiedShimPath, leadingArgs } = createShimFixture(tmpDir, stubSource);
      const expectedArgv = [
        'hello world',
        "single 'quoted' arg",
        'double "quoted" arg',
        '$HOME',
        '$(echo nope)',
        '--flag=a b',
        '',
        'back\\slash',
        'pipe | and && echo nope',
      ];

      const result = runShimSync(copiedShimPath, [...leadingArgs, ...expectedArgv], {
        cwd: pkgRoot,
        env: buildCleanEnv(),
      });
      assert.strictEqual(result.signal, null);
      assert.strictEqual(result.status, 0, `stderr=${JSON.stringify(result.stderr)}`);
      assert.strictEqual(result.stderr, '');
      assert.deepStrictEqual(JSON.parse(result.stdout), expectedArgv);
    });
  }
);

test(
  'Unix SIGTERM caught by stub keeps shim alive through cleanup and forwards exit code 42',
  IS_WIN32 || !hostPlatform
    ? { skip: 'Unix signal forwarding is skipped on win32 or unsupported platforms' }
    : {},
  async () => {
    await withTempDir('upstroke-shim-sigterm-catch-', async (tmpDir) => {
      const markerPath = path.join(tmpDir, 'cleanup marker.txt');
      const stubSource = [
        "'use strict';",
        "const fs = require('fs');",
        'const markerPath = process.argv[2];',
        'let handling = false;',
        'const safetyTimer = setTimeout(() => process.exit(98), 15000);',
        "process.on('SIGTERM', () => {",
        '  if (handling) return;',
        '  handling = true;',
        '  clearTimeout(safetyTimer);',
        '  setTimeout(() => {',
        "    fs.writeFileSync(markerPath, 'CLEANUP_DONE\\n', 'utf8');",
        "    process.stdout.write('CLEANUP_DONE\\n');",
        '    process.exit(42);',
        '  }, 100);',
        '});',
        "process.stdout.write('READY\\n');",
        '',
      ].join('\n');

      const { pkgRoot, copiedShimPath } = createShimFixture(tmpDir, stubSource);
      let signalSentAtNs = 0n;

      const result = await runInteractiveShim(copiedShimPath, [markerPath], {
        cwd: pkgRoot,
        env: buildCleanEnv(),
        readyMarker: 'READY\n',
        onReady: (child) => {
          signalSentAtNs = process.hrtime.bigint();
          child.kill('SIGTERM');
        },
      });

      const elapsedMs = Number(process.hrtime.bigint() - signalSentAtNs) / 1e6;
      assert.strictEqual(result.readyTriggered, true);
      assert.strictEqual(result.signal, null);
      assert.strictEqual(result.code, 42, `stderr=${JSON.stringify(result.stderr)}`);
      assert.strictEqual(fs.existsSync(markerPath), true);
      assert.strictEqual(fs.readFileSync(markerPath, 'utf8'), 'CLEANUP_DONE\n');
      assert.strictEqual(result.stdout.includes('CLEANUP_DONE'), true);
      assert.ok(elapsedMs >= 50, `Expected shim to wait for stub cleanup, elapsed=${elapsedMs}ms`);
    });
  }
);

test(
  'Unix SIGTERM killing stub causes shim to terminate with signal SIGTERM',
  IS_WIN32 || !hostPlatform
    ? { skip: 'Unix signal forwarding is skipped on win32 or unsupported platforms' }
    : {},
  async () => {
    await withTempDir('upstroke-shim-sigterm-kill-', async (tmpDir) => {
      const stubSource = [
        "'use strict';",
        'setTimeout(() => process.exit(98), 15000);',
        "process.stdout.write('READY\\n');",
        '',
      ].join('\n');

      const { pkgRoot, copiedShimPath } = createShimFixture(tmpDir, stubSource);

      const result = await runInteractiveShim(copiedShimPath, [], {
        cwd: pkgRoot,
        env: buildCleanEnv(),
        readyMarker: 'READY\n',
        onReady: (child) => {
          child.kill('SIGTERM');
        },
      });

      assert.strictEqual(result.readyTriggered, true);
      assert.strictEqual(result.signal, 'SIGTERM');
      assert.strictEqual(result.code, null);
    });
  }
);

test(
  'Unix non-TTY SIGINT is forwarded to stub and settles cleanly',
  IS_WIN32 || !hostPlatform
    ? { skip: 'Unix signal forwarding is skipped on win32 or unsupported platforms' }
    : {},
  async () => {
    await withTempDir('upstroke-shim-sigint-nontty-', async (tmpDir) => {
      const stubSource = [
        "'use strict';",
        'if (process.stdin && process.stdin.isTTY) {',
        "  process.stderr.write('expected non-TTY stdin\\n');",
        '  process.exit(97);',
        '}',
        'const safetyTimer = setTimeout(() => process.exit(98), 15000);',
        "process.on('SIGINT', () => {",
        '  clearTimeout(safetyTimer);',
        "  process.stdout.write('STUB_GOT_SIGINT\\n');",
        '  process.exit(0);',
        '});',
        "process.stdout.write('READY\\n');",
        '',
      ].join('\n');

      const { pkgRoot, copiedShimPath } = createShimFixture(tmpDir, stubSource);

      const result = await runInteractiveShim(copiedShimPath, [], {
        cwd: pkgRoot,
        env: buildCleanEnv(),
        readyMarker: 'READY\n',
        onReady: (child) => {
          child.kill('SIGINT');
        },
      });

      assert.strictEqual(result.readyTriggered, true);
      assert.strictEqual(result.signal, null);
      assert.strictEqual(result.code, 0, `stderr=${JSON.stringify(result.stderr)}`);
      assert.strictEqual(result.stdout.includes('STUB_GOT_SIGINT'), true);
      assert.strictEqual(result.stderr, '');
    });
  }
);

test('missing platform package diagnostic lists host, causes, all 5 targets, and fallback installs', () => {
  withTempDirSync('upstroke-shim-missing-', (tmpDir) => {
    const isolatedDir = path.join(tmpDir, 'isolated pkg');
    const binDir = path.join(isolatedDir, 'bin');
    fs.mkdirSync(binDir, { recursive: true });

    const copiedShimPath = path.join(binDir, 'upstroke.js');
    fs.copyFileSync(SHIM_PATH, copiedShimPath);
    if (!IS_WIN32) {
      fs.chmodSync(copiedShimPath, 0o755);
    }

    const result = runShimSync(copiedShimPath, [], {
      cwd: isolatedDir,
      env: buildCleanEnv({ NODE_PATH: '' }),
    });

    assert.strictEqual(result.signal, null);
    assert.strictEqual(result.status, 1);

    const stderr = result.stderr;
    const [headline = ''] = stderr.split(/\r?\n/);
    assert.ok(
      headline.includes(`${process.platform} ${process.arch}`),
      `Expected stderr headline to name host ${process.platform} ${process.arch}, got: ${JSON.stringify(headline)}`
    );

    if (hostPlatform) {
      assert.ok(
        headline.includes(hostPlatform.packageName),
        `Expected stderr headline to name expected package ${hostPlatform.packageName}, got: ${JSON.stringify(headline)}`
      );
      assert.ok(stderr.includes('--omit=optional'), stderr);
      assert.ok(stderr.includes('--no-optional'), stderr);
      assert.match(stderr, /lockfile written on another OS/i);
    }

    for (const entry of platformsManifest) {
      assert.ok(
        stderr.includes(`${entry.os} ${entry.cpu}`) && stderr.includes(entry.packageName),
        `Expected stderr to list supported target ${entry.os} ${entry.cpu} (${entry.packageName}):\n${stderr}`
      );
    }

    assert.ok(stderr.includes('cargo install upstroke --locked'), stderr);
    assert.ok(stderr.includes('https://github.com/sourcemaps/upstroke/releases'), stderr);
  });
});

test('formatMissingBinaryMessage for win32 arm64 names x64 emulation (--cpu=x64) and fallbacks', () => {
  const message = shim.formatMissingBinaryMessage('win32', 'arm64', null, null);

  assert.ok(message.includes('win32 arm64'), message);
  assert.match(message, /Windows arm64/i);
  assert.match(message, /Windows x64.*emulation/i);
  assert.ok(message.includes('--cpu=x64'), message);
  assert.ok(message.includes('cargo install upstroke --locked'), message);
  assert.ok(message.includes('https://github.com/sourcemaps/upstroke/releases'), message);

  for (const entry of platformsManifest) {
    assert.ok(
      message.includes(`${entry.os} ${entry.cpu}`) && message.includes(entry.packageName),
      `Expected message to list supported target ${entry.os} ${entry.cpu} (${entry.packageName}):\n${message}`
    );
  }

  assert.throws(
    () => shim.resolveBinaryPath('win32', 'arm64'),
    (err) => {
      assert.strictEqual(err.code, 'UPSTROKE_UNSUPPORTED_PLATFORM');
      assert.strictEqual(err.message, message);
      return true;
    }
  );
});
