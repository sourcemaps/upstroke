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
const MAIN_PACKAGE_JSON_PATH = path.join(REPO_ROOT, 'npm', 'upstroke', 'package.json');
const PLATFORMS_PATH = path.join(REPO_ROOT, 'npm', 'platforms.json');

const CHILD_TIMEOUT_MS = 15_000;
const IS_WIN32 = process.platform === 'win32';

const PYTHON_PTY_SIGINT_HELPER = [
  'import json',
  'import os',
  'import pty',
  'import select',
  'import signal',
  'import subprocess',
  'import sys',
  'import time',
  '',
  'if sys.version_info[0] < 3:',
  '    sys.stderr.write("Python 3 is required\\n")',
  '    sys.exit(1)',
  '',
  'node_bin = sys.argv[1]',
  'shim_path = sys.argv[2]',
  'pkg_root = sys.argv[3]',
  '',
  'master_fd = None',
  'slave_fd = None',
  'proc = None',
  'stdout_chunks = []',
  'stderr_chunks = []',
  'signal_sent = False',
  'timed_out = False',
  'returncode = None',
  '',
  'try:',
  '    master_fd, slave_fd = pty.openpty()',
  '    proc = subprocess.Popen(',
  '        [node_bin, shim_path],',
  '        stdin=slave_fd,',
  '        stdout=subprocess.PIPE,',
  '        stderr=subprocess.PIPE,',
  '        cwd=pkg_root,',
  '        start_new_session=True,',
  '        close_fds=True,',
  '    )',
  '    os.close(slave_fd)',
  '    slave_fd = None',
  '',
  '    stdout_fd = proc.stdout.fileno()',
  '    stderr_fd = proc.stderr.fileno()',
  '    read_fds = [stdout_fd, stderr_fd]',
  '    stdout_bytes = b""',
  '    deadline = time.monotonic() + 10.0',
  '',
  '    while read_fds:',
  '        remaining = deadline - time.monotonic()',
  '        if remaining <= 0:',
  '            timed_out = True',
  '            break',
  '        ready, _, _ = select.select(read_fds, [], [], min(remaining, 0.25))',
  '        for fd in ready:',
  '            chunk = os.read(fd, 4096)',
  '            if not chunk:',
  '                read_fds.remove(fd)',
  '                continue',
  '            if fd == stdout_fd:',
  '                stdout_chunks.append(chunk)',
  '                stdout_bytes += chunk',
  '                if not signal_sent and b"READY_TTY\\n" in stdout_bytes:',
  '                    signal_sent = True',
  '                    try:',
  '                        os.kill(proc.pid, signal.SIGINT)',
  '                    except ProcessLookupError:',
  '                        pass',
  '            else:',
  '                stderr_chunks.append(chunk)',
  '',
  '    if not timed_out:',
  '        remaining = max(0.0, deadline - time.monotonic())',
  '        try:',
  '            returncode = proc.wait(timeout=remaining)',
  '        except subprocess.TimeoutExpired:',
  '            timed_out = True',
  'finally:',
  '    if proc is not None:',
  '        if proc.poll() is None or timed_out:',
  '            try:',
  '                os.kill(-proc.pid, signal.SIGKILL)',
  '            except ProcessLookupError:',
  '                pass',
  '            try:',
  '                proc.wait(timeout=2.0)',
  '            except subprocess.TimeoutExpired:',
  '                pass',
  '        for stream in (proc.stdout, proc.stderr):',
  '            if stream is not None:',
  '                try:',
  '                    stream.close()',
  '                except OSError:',
  '                    pass',
  '    if slave_fd is not None:',
  '        try:',
  '            os.close(slave_fd)',
  '        except OSError:',
  '            pass',
  '    if master_fd is not None:',
  '        try:',
  '            os.close(master_fd)',
  '        except OSError:',
  '            pass',
  '',
  'stdout_text = b"".join(stdout_chunks).decode("utf-8", errors="replace")',
  'stderr_text = b"".join(stderr_chunks).decode("utf-8", errors="replace")',
  'if timed_out:',
  '    sys.stderr.write(',
  '        f"PTY SIGINT helper timed out after 10s (signal_sent={signal_sent}, "',
  '        f"stdout={stdout_text!r}, stderr={stderr_text!r})\\n"',
  '    )',
  '    sys.exit(1)',
  '',
  'print(',
  '    json.dumps(',
  '        {',
  '            "returncode": returncode,',
  '            "stdout": stdout_text,',
  '            "stderr": stderr_text,',
  '        }',
  '    )',
  ')',
].join('\n');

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
        optionalDependencies: {
          [hostPlatform.packageName]: '0.0.0-test',
        },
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

function runPythonPtyHelper(args, { cwd, env }) {
  const candidates = ['python3', 'python'];
  let lastResult = null;
  for (let i = 0; i < candidates.length; i += 1) {
    const py = candidates[i];
    const result = spawnSync(py, args, {
      cwd,
      env,
      encoding: 'utf8',
      timeout: CHILD_TIMEOUT_MS,
      killSignal: 'SIGKILL',
    });
    if (result.error && result.error.code === 'ENOENT' && i < candidates.length - 1) {
      lastResult = result;
      continue;
    }
    return result;
  }
  return lastResult;
}

test('shim table parity with platforms.json and launcher file hygiene', () => {
  const rawShim = fs.readFileSync(SHIM_PATH);
  if (!IS_WIN32) {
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

    const stat = fs.statSync(SHIM_PATH);
    assert.notStrictEqual(
      stat.mode & 0o111,
      0,
      `npm/upstroke/bin/upstroke.js must have executable mode bits (got 0o${(stat.mode & 0o777).toString(8)})`
    );
  } else {
    for (let i = 0; i < rawShim.length; i += 1) {
      if (rawShim[i] === 0x0d) {
        assert.ok(
          i + 1 < rawShim.length && rawShim[i + 1] === 0x0a,
          `npm/upstroke/bin/upstroke.js contains stray lone CR (0x0d) byte at offset ${i}`
        );
      }
    }
    const normalizedShim = rawShim.toString('utf8').replace(/\r\n/g, '\n');
    assert.strictEqual(
      normalizedShim.startsWith('#!/usr/bin/env node\n'),
      true,
      'npm/upstroke/bin/upstroke.js must begin with a Unix node shebang'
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

test('dev template npm/upstroke/package.json declares "private": true', () => {
  const mainPackageJson = JSON.parse(fs.readFileSync(MAIN_PACKAGE_JSON_PATH, 'utf8'));
  assert.strictEqual(
    mainPackageJson.private,
    true,
    'npm/upstroke/package.json must declare "private": true to prevent accidental direct publishing'
  );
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

test(
  'Unix TTY SIGINT sent directly to shim PID is forwarded to stub and settles cleanly',
  IS_WIN32 || !hostPlatform
    ? { skip: 'Unix signal forwarding is skipped on win32 or unsupported platforms' }
    : {},
  () => {
    withTempDirSync('upstroke-shim-sigint-tty-', (tmpDir) => {
      const stubSource = [
        "'use strict';",
        'if (!(process.stdin && process.stdin.isTTY === true)) {',
        "  process.stderr.write('expected TTY stdin\\n');",
        '  process.exit(97);',
        '}',
        'const safetyTimer = setTimeout(() => process.exit(98), 5000);',
        "process.on('SIGINT', () => {",
        '  clearTimeout(safetyTimer);',
        "  process.stdout.write('STUB_GOT_SIGINT\\n');",
        '  process.exit(0);',
        '});',
        "process.stdout.write('READY_TTY\\n');",
        '',
      ].join('\n');

      const { pkgRoot, copiedShimPath } = createShimFixture(tmpDir, stubSource);
      const pyResult = runPythonPtyHelper(
        ['-I', '-c', PYTHON_PTY_SIGINT_HELPER, process.execPath, copiedShimPath, pkgRoot],
        {
          cwd: pkgRoot,
          env: buildCleanEnv(),
        }
      );

      assert.strictEqual(
        pyResult.error,
        undefined,
        `Python PTY helper errored (timeout=${CHILD_TIMEOUT_MS}ms): ${pyResult.error ? pyResult.error.message : ''}`
      );
      assert.strictEqual(
        pyResult.signal,
        null,
        `Python PTY helper terminated by signal ${pyResult.signal} (stderr=${JSON.stringify(pyResult.stderr)})`
      );
      assert.strictEqual(
        pyResult.status,
        0,
        `Python PTY helper failed with status ${pyResult.status} (stdout=${JSON.stringify(pyResult.stdout)}, stderr=${JSON.stringify(pyResult.stderr)})`
      );

      const result = JSON.parse(pyResult.stdout);
      assert.strictEqual(
        result.returncode,
        0,
        `Expected shim exit code 0 on TTY SIGINT, got ${result.returncode} (stdout=${JSON.stringify(result.stdout)}, stderr=${JSON.stringify(result.stderr)})`
      );
      assert.strictEqual(
        result.stdout.includes('READY_TTY'),
        true,
        `Expected READY_TTY in stdout, got ${JSON.stringify(result.stdout)}`
      );
      assert.strictEqual(
        result.stdout.includes('STUB_GOT_SIGINT'),
        true,
        `Expected STUB_GOT_SIGINT in stdout, got ${JSON.stringify(result.stdout)}`
      );
      assert.strictEqual(
        result.stderr,
        '',
        `Expected empty stderr, got ${JSON.stringify(result.stderr)}`
      );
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

async function runHookedShim(copiedShimPath, hookDataUrl, { cwd, env, pidFile, probeStdin = false }) {
  return await new Promise((resolve, reject) => {
    const launcher = spawn(process.execPath, ['--import', hookDataUrl, copiedShimPath], {
      cwd,
      env,
      stdio: ['pipe', 'pipe', 'pipe'],
      detached: !IS_WIN32,
    });

    let stdout = '';
    let stderr = '';
    let settled = false;
    let exitInfo = null;
    let childPid = null;
    let childAliveError = null;
    let childAliveAfterExit = null;

    launcher.stdin.on('error', () => {
      // Expected EPIPE when probing stdin after launcher and child have exited.
    });

    const readChildPid = () => {
      if (!pidFile || !fs.existsSync(pidFile)) {
        return null;
      }
      const parsed = Number.parseInt(fs.readFileSync(pidFile, 'utf8').trim(), 10);
      return Number.isInteger(parsed) && parsed > 0 ? parsed : null;
    };

    const killAll = () => {
      const recordedPid = childPid ?? readChildPid();
      if (recordedPid !== null) {
        try {
          process.kill(recordedPid, 'SIGKILL');
        } catch {
          // Child already exited.
        }
      }
      if (!IS_WIN32 && typeof launcher.pid === 'number') {
        try {
          process.kill(-launcher.pid, 'SIGKILL');
        } catch {
          // Process group already exited.
        }
      }
      if (launcher.exitCode === null && launcher.signalCode === null) {
        try {
          launcher.kill('SIGKILL');
        } catch {
          // Launcher already exited.
        }
      }
      launcher.stdin.destroy();
      launcher.stdout.destroy();
      launcher.stderr.destroy();
    };

    const finishReject = (err) => {
      if (settled) {
        return;
      }
      settled = true;
      clearTimeout(timer);
      killAll();
      if (launcher.exitCode !== null || launcher.signalCode !== null) {
        reject(err);
        return;
      }
      const fallback = setTimeout(() => reject(err), 500);
      fallback.unref();
      launcher.once('close', () => {
        clearTimeout(fallback);
        reject(err);
      });
    };

    const timer = setTimeout(() => {
      finishReject(
        new Error(
          `Timed out after ${CHILD_TIMEOUT_MS}ms waiting for hooked shim (exitInfo=${JSON.stringify(exitInfo)}, stdout=${JSON.stringify(stdout)}, stderr=${JSON.stringify(stderr)})`
        )
      );
    }, CHILD_TIMEOUT_MS);

    launcher.stdout.setEncoding('utf8');
    launcher.stderr.setEncoding('utf8');

    launcher.stdout.on('data', (chunk) => {
      stdout += chunk;
    });

    launcher.stderr.on('data', (chunk) => {
      stderr += chunk;
    });

    launcher.on('error', (err) => {
      finishReject(err);
    });

    launcher.once('exit', (code, signal) => {
      exitInfo = { code, signal };
      const recordedPid = readChildPid();
      if (recordedPid !== null) {
        childPid = recordedPid;
        try {
          process.kill(childPid, 0);
          childAliveAfterExit = true;
        } catch (err) {
          childAliveError = err;
          childAliveAfterExit = !(err && err.code === 'ESRCH');
        }
      }
      if (probeStdin) {
        try {
          if (!launcher.stdin.destroyed) {
            launcher.stdin.write('ORPHAN_PROBE\n');
            launcher.stdin.end();
          }
        } catch {
          // Pipe already closed.
        }
      } else {
        try {
          if (!launcher.stdin.destroyed) {
            launcher.stdin.end();
          }
        } catch {
          // Pipe already closed.
        }
      }
    });

    launcher.on('close', (code, signal) => {
      if (settled) {
        return;
      }
      settled = true;
      clearTimeout(timer);
      const recordedPid = childPid ?? readChildPid();
      if (recordedPid !== null) {
        try {
          process.kill(recordedPid, 'SIGKILL');
        } catch {
          // Child already gone.
        }
      }
      resolve({
        code: exitInfo ? exitInfo.code : code,
        signal: exitInfo ? exitInfo.signal : signal,
        stdout,
        stderr,
        childPid: recordedPid,
        childAliveAfterExit,
        childAliveError,
      });
    });
  });
}

test(
  'Unix startup SIGTERM delivered during spawn terminates child cleanly without orphaning',
  IS_WIN32 || !hostPlatform
    ? { skip: 'Unix startup signal race test is skipped on win32 or unsupported platforms' }
    : {},
  async () => {
    await withTempDir('upstroke-shim-startup-sigterm-', async (tmpDir) => {
      const stubSource = ['#!/bin/sh', 'exec cat', ''].join('\n');
      const { pkgRoot, copiedShimPath } = createShimFixture(tmpDir, stubSource);
      const pidFile = path.join(tmpDir, 'child-pid.txt');

      const hookSource = [
        "import childProcess from 'node:child_process';",
        "import fs from 'node:fs';",
        'const pidFile = process.env.UPSTROKE_TEST_CHILD_PID_FILE;',
        'const origSpawn = childProcess.spawn;',
        'let intercepted = false;',
        'childProcess.spawn = function hookedSpawn(...args) {',
        '  const child = origSpawn.apply(this, args);',
        '  if (!intercepted) {',
        '    intercepted = true;',
        '    if (pidFile && typeof child.pid === "number") {',
        '      fs.writeFileSync(pidFile, String(child.pid), "utf8");',
        '    }',
        '    process.kill(process.pid, "SIGTERM");',
        '  }',
        '  return child;',
        '};',
      ].join('\n');
      const hookDataUrl = `data:text/javascript,${encodeURIComponent(hookSource)}`;

      const result = await runHookedShim(copiedShimPath, hookDataUrl, {
        cwd: pkgRoot,
        env: buildCleanEnv({ UPSTROKE_TEST_CHILD_PID_FILE: pidFile }),
        pidFile,
        probeStdin: true,
      });

      assert.strictEqual(
        result.signal,
        'SIGTERM',
        `Expected SIGTERM termination, got signal=${result.signal}, code=${result.code}, stderr=${JSON.stringify(result.stderr)}`
      );
      assert.strictEqual(result.code, null);
      assert.ok(
        Number.isInteger(result.childPid) && result.childPid > 0,
        `Expected hook to record child PID in ${pidFile}`
      );
      assert.strictEqual(
        result.childAliveAfterExit,
        false,
        `Expected child PID ${result.childPid} to be dead after launcher exit`
      );
      assert.strictEqual(
        result.childAliveError && result.childAliveError.code,
        'ESRCH',
        `Expected ESRCH probing child PID ${result.childPid}, got ${result.childAliveError}`
      );
      assert.strictEqual(
        result.stdout,
        '',
        `Expected empty stdout after probing stdin (orphaned child would echo), got ${JSON.stringify(result.stdout)}`
      );
    });
  }
);

test(
  'Unix startup queued SIGTERM flushes to child and exits cleanly when spawn yields no PID',
  IS_WIN32 || !hostPlatform
    ? { skip: 'Unix startup signal queue test is skipped on win32 or unsupported platforms' }
    : {},
  async () => {
    await withTempDir('upstroke-shim-startup-queue-', async (tmpDir) => {
      const stubSource = ['#!/bin/sh', 'exec cat', ''].join('\n');
      const { pkgRoot, copiedShimPath } = createShimFixture(tmpDir, stubSource);
      const pidFile = path.join(tmpDir, 'queued-child-pid.txt');

      // Case 1: synchronous process.emit('SIGTERM') inside wrapped spawn before
      // returning a real child with a numeric PID exercises pendingSignals flush.
      const queueHookSource = [
        "import childProcess from 'node:child_process';",
        "import fs from 'node:fs';",
        'const pidFile = process.env.UPSTROKE_TEST_CHILD_PID_FILE;',
        'const origSpawn = childProcess.spawn;',
        'let intercepted = false;',
        'childProcess.spawn = function hookedSpawn(...args) {',
        '  const child = origSpawn.apply(this, args);',
        '  if (!intercepted) {',
        '    intercepted = true;',
        '    if (pidFile && typeof child.pid === "number") {',
        '      fs.writeFileSync(pidFile, String(child.pid), "utf8");',
        '    }',
        '    process.emit("SIGTERM");',
        '  }',
        '  return child;',
        '};',
      ].join('\n');
      const queueHookDataUrl = `data:text/javascript,${encodeURIComponent(queueHookSource)}`;

      const queuedResult = await runHookedShim(copiedShimPath, queueHookDataUrl, {
        cwd: pkgRoot,
        env: buildCleanEnv({ UPSTROKE_TEST_CHILD_PID_FILE: pidFile }),
        pidFile,
        probeStdin: true,
      });

      assert.strictEqual(
        queuedResult.signal,
        'SIGTERM',
        `Expected SIGTERM termination after queued flush, got signal=${queuedResult.signal}, code=${queuedResult.code}, stderr=${JSON.stringify(queuedResult.stderr)}`
      );
      assert.strictEqual(queuedResult.code, null);
      assert.ok(
        Number.isInteger(queuedResult.childPid) && queuedResult.childPid > 0,
        `Expected hook to record child PID in ${pidFile}`
      );
      assert.strictEqual(queuedResult.childAliveAfterExit, false);
      assert.strictEqual(queuedResult.childAliveError && queuedResult.childAliveError.code, 'ESRCH');
      assert.strictEqual(queuedResult.stdout, '');

      // Case 2: synchronous process.emit('SIGTERM') before returning an
      // EventEmitter without a numeric pid exits cleanly with SIGTERM without hanging.
      const noPidSyncHookSource = [
        "import childProcess from 'node:child_process';",
        "import { EventEmitter } from 'node:events';",
        'childProcess.spawn = function hookedSpawn() {',
        '  const fakeChild = new EventEmitter();',
        '  fakeChild.exitCode = null;',
        '  fakeChild.signalCode = null;',
        '  process.emit("SIGTERM");',
        '  return fakeChild;',
        '};',
      ].join('\n');
      const noPidSyncHookDataUrl = `data:text/javascript,${encodeURIComponent(noPidSyncHookSource)}`;

      const noPidSyncResult = await runHookedShim(copiedShimPath, noPidSyncHookDataUrl, {
        cwd: pkgRoot,
        env: buildCleanEnv(),
      });

      assert.strictEqual(
        noPidSyncResult.signal,
        'SIGTERM',
        `Expected SIGTERM exit when spawn returns no numeric pid (queued), got signal=${noPidSyncResult.signal}, code=${noPidSyncResult.code}, stderr=${JSON.stringify(noPidSyncResult.stderr)}`
      );
      assert.strictEqual(noPidSyncResult.code, null);

      // Case 3: asynchronous SIGTERM delivered while child has no numeric pid
      // (e.g. pending async spawn error) also exits cleanly with SIGTERM without hanging.
      const noPidAsyncHookSource = [
        "import childProcess from 'node:child_process';",
        "import { EventEmitter } from 'node:events';",
        'childProcess.spawn = function hookedSpawn() {',
        '  const fakeChild = new EventEmitter();',
        '  fakeChild.exitCode = null;',
        '  fakeChild.signalCode = null;',
        '  setTimeout(() => process.exit(99), 5000);',
        '  setImmediate(() => process.kill(process.pid, "SIGTERM"));',
        '  return fakeChild;',
        '};',
      ].join('\n');
      const noPidAsyncHookDataUrl = `data:text/javascript,${encodeURIComponent(noPidAsyncHookSource)}`;

      const noPidAsyncResult = await runHookedShim(copiedShimPath, noPidAsyncHookDataUrl, {
        cwd: pkgRoot,
        env: buildCleanEnv(),
      });

      assert.strictEqual(
        noPidAsyncResult.signal,
        'SIGTERM',
        `Expected SIGTERM exit when async signal arrives with no numeric pid, got signal=${noPidAsyncResult.signal}, code=${noPidAsyncResult.code}, stderr=${JSON.stringify(noPidAsyncResult.stderr)}`
      );
      assert.strictEqual(noPidAsyncResult.code, null);
    });
  }
);

test(
  'optional platform package version mismatch in ancestor node_modules fails closed without running stale binary',
  hostPlatform ? {} : { skip: `Unsupported host platform ${process.platform} ${process.arch}` },
  () => {
    withTempDirSync('upstroke-shim-version-mismatch-', (tmpDir) => {
      // Ancestor node_modules holds an older 0.1.0 platform package whose stub
      // would print OLD_VERSION_EXECUTED and exit 0 if ever spawned.
      const ancestorPlatDir = path.join(
        tmpDir,
        'node_modules',
        ...hostPlatform.packageName.split('/')
      );
      const ancestorPlatBinDir = path.join(ancestorPlatDir, 'bin');
      fs.mkdirSync(ancestorPlatBinDir, { recursive: true });

      const ancestorPlatPkgPath = path.join(ancestorPlatDir, 'package.json');
      fs.writeFileSync(
        ancestorPlatPkgPath,
        `${JSON.stringify(
          {
            name: hostPlatform.packageName,
            version: '0.1.0',
            os: [hostPlatform.os],
            cpu: [hostPlatform.cpu],
          },
          null,
          2
        )}\n`,
        'utf8'
      );

      const ancestorPlatBinPath = path.join(ancestorPlatBinDir, hostPlatform.binaryName);
      const oldStubSource = [
        "'use strict';",
        'process.stdout.write("OLD_VERSION_EXECUTED\\n");',
        'process.exit(0);',
        '',
      ].join('\n');

      let leadingArgs = [];
      if (IS_WIN32) {
        fs.copyFileSync(process.execPath, ancestorPlatBinPath);
        const oldStubScriptPath = path.join(tmpDir, 'old-stub.cjs');
        fs.writeFileSync(oldStubScriptPath, oldStubSource, 'utf8');
        leadingArgs = [oldStubScriptPath];
      } else {
        fs.writeFileSync(ancestorPlatBinPath, `#!/usr/bin/env node\n${oldStubSource}`, {
          encoding: 'utf8',
          mode: 0o755,
        });
        fs.chmodSync(ancestorPlatBinPath, 0o755);
      }

      // Nested app holds upstroke 0.2.0 pinning the platform package to 0.2.0
      // with NO nested platform package (simulating --omit=optional).
      const appDir = path.join(tmpDir, 'app');
      const nestedUpstrokeDir = path.join(appDir, 'node_modules', 'upstroke');
      const nestedBinDir = path.join(nestedUpstrokeDir, 'bin');
      fs.mkdirSync(nestedBinDir, { recursive: true });

      const copiedShimPath = path.join(nestedBinDir, 'upstroke.js');
      fs.copyFileSync(SHIM_PATH, copiedShimPath);
      if (!IS_WIN32) {
        fs.chmodSync(copiedShimPath, 0o755);
      }

      const nestedRootPkgPath = path.join(nestedUpstrokeDir, 'package.json');
      fs.writeFileSync(
        nestedRootPkgPath,
        `${JSON.stringify(
          {
            name: 'upstroke',
            version: '0.2.0',
            bin: { upstroke: 'bin/upstroke.js' },
            optionalDependencies: {
              [hostPlatform.packageName]: '0.2.0',
            },
          },
          null,
          2
        )}\n`,
        'utf8'
      );

      const result = runShimSync(copiedShimPath, leadingArgs, {
        cwd: appDir,
        env: buildCleanEnv(),
      });

      assert.strictEqual(result.signal, null);
      assert.strictEqual(
        result.status,
        1,
        `Expected exit code 1 on version mismatch, got ${result.status} (stdout=${JSON.stringify(result.stdout)}, stderr=${JSON.stringify(result.stderr)})`
      );
      assert.strictEqual(
        result.stdout,
        '',
        `Stale 0.1.0 binary must never execute, got stdout=${JSON.stringify(result.stdout)}`
      );

      const stderr = result.stderr;
      assert.ok(stderr.includes(hostPlatform.packageName), stderr);
      assert.ok(stderr.includes('0.2.0'), stderr);
      assert.ok(stderr.includes('0.1.0'), stderr);
      assert.match(stderr, /version mismatch/i);
      assert.ok(stderr.includes('--omit=optional'), stderr);
      assert.ok(stderr.includes('--no-optional'), stderr);
      assert.ok(stderr.includes('cargo install upstroke --locked'), stderr);
      assert.ok(stderr.includes('https://github.com/sourcemaps/upstroke/releases'), stderr);

      // Direct unit check against resolveBinaryPath with the same mismatched fixture.
      assert.throws(
        () =>
          shim.resolveBinaryPath({
            platform: hostPlatform.os,
            arch: hostPlatform.cpu,
            resolve: (specifier) => {
              assert.strictEqual(specifier, `${hostPlatform.packageName}/package.json`);
              return ancestorPlatPkgPath;
            },
            rootPackageJsonPath: nestedRootPkgPath,
          }),
        (err) => {
          assert.strictEqual(err.code, 'UPSTROKE_VERSION_MISMATCH');
          assert.ok(err.message.includes(hostPlatform.packageName), err.message);
          assert.ok(err.message.includes('0.2.0'), err.message);
          assert.ok(err.message.includes('0.1.0'), err.message);
          assert.ok(err.message.includes(ancestorPlatPkgPath), err.message);
          return true;
        }
      );
    });
  }
);

test('resolveBinaryPath enforces optionalDependencies pin, manifest validity, and binary file check', () => {
  withTempDirSync('upstroke-shim-resolve-pin-', (tmpDir) => {
    const entry = shim.lookupPlatform('linux', 'x64');
    assert.ok(entry);

    const rootPkgPath = path.join(tmpDir, 'root-package.json');
    const platDir = path.join(tmpDir, 'plat');
    const platBinDir = path.join(platDir, 'bin');
    const platPkgPath = path.join(platDir, 'package.json');
    const platBinPath = path.join(platBinDir, entry.binaryName);
    fs.mkdirSync(platBinDir, { recursive: true });
    fs.writeFileSync(platBinPath, 'stub', 'utf8');

    const resolvePlatformManifest = (specifier) => {
      assert.strictEqual(specifier, `${entry.packageName}/package.json`);
      return platPkgPath;
    };

    // 1. Mismatch against root version throws UPSTROKE_VERSION_MISMATCH with formatVersionMismatchMessage.
    fs.writeFileSync(
      rootPkgPath,
      JSON.stringify({
        name: 'upstroke',
        version: '0.2.0',
        optionalDependencies: { [entry.packageName]: '0.2.0' },
      }),
      'utf8'
    );
    fs.writeFileSync(
      platPkgPath,
      JSON.stringify({ name: entry.packageName, version: '0.1.0' }),
      'utf8'
    );

    const expectedMsg = shim.formatVersionMismatchMessage({
      entry,
      expectedVersion: '0.2.0',
      foundVersion: '0.1.0',
      resolvedPackagePath: platPkgPath,
    });
    assert.throws(
      () =>
        shim.resolveBinaryPath({
          platform: 'linux',
          arch: 'x64',
          resolve: resolvePlatformManifest,
          rootPackageJsonPath: rootPkgPath,
        }),
      (err) => {
        assert.strictEqual(err.code, 'UPSTROKE_VERSION_MISMATCH');
        assert.strictEqual(err.message, expectedMsg);
        return true;
      }
    );

    // 2. Mismatch against optionalDependencies pin even when root.version === platform.version.
    fs.writeFileSync(
      rootPkgPath,
      JSON.stringify({
        name: 'upstroke',
        version: '0.2.0',
        optionalDependencies: { [entry.packageName]: '0.2.1' },
      }),
      'utf8'
    );
    fs.writeFileSync(
      platPkgPath,
      JSON.stringify({ name: entry.packageName, version: '0.2.0' }),
      'utf8'
    );

    assert.throws(
      () =>
        shim.resolveBinaryPath({
          platform: 'linux',
          arch: 'x64',
          resolve: resolvePlatformManifest,
          rootPackageJsonPath: rootPkgPath,
        }),
      (err) => {
        assert.strictEqual(err.code, 'UPSTROKE_VERSION_MISMATCH');
        assert.ok(err.message.includes('0.2.1'), err.message);
        assert.ok(err.message.includes('0.2.0'), err.message);
        return true;
      }
    );

    // 2b. Missing optionalDependencies object, missing entry.packageName key, or empty/non-string
    // pin each throw UPSTROKE_INVALID_MANIFEST even when root.version === platform.version.
    for (const badOptionalDeps of [undefined, null, [], '0.2.0']) {
      const rootManifest = { name: 'upstroke', version: '0.2.0' };
      if (badOptionalDeps !== undefined) {
        rootManifest.optionalDependencies = badOptionalDeps;
      }
      fs.writeFileSync(rootPkgPath, JSON.stringify(rootManifest), 'utf8');
      assert.throws(
        () =>
          shim.resolveBinaryPath({
            platform: 'linux',
            arch: 'x64',
            resolve: resolvePlatformManifest,
            rootPackageJsonPath: rootPkgPath,
          }),
        (err) => {
          assert.strictEqual(err.code, 'UPSTROKE_INVALID_MANIFEST');
          assert.ok(err.message.includes(rootPkgPath), err.message);
          assert.ok(err.message.includes('optionalDependencies'), err.message);
          return true;
        }
      );
    }

    fs.writeFileSync(
      rootPkgPath,
      JSON.stringify({
        name: 'upstroke',
        version: '0.2.0',
        optionalDependencies: { '@upstroke/cli-darwin-arm64': '0.2.0' },
      }),
      'utf8'
    );
    assert.throws(
      () =>
        shim.resolveBinaryPath({
          platform: 'linux',
          arch: 'x64',
          resolve: resolvePlatformManifest,
          rootPackageJsonPath: rootPkgPath,
        }),
      (err) => {
        assert.strictEqual(err.code, 'UPSTROKE_INVALID_MANIFEST');
        assert.ok(err.message.includes(rootPkgPath), err.message);
        assert.ok(err.message.includes(entry.packageName), err.message);
        return true;
      }
    );

    for (const badPin of ['', '   ', 123, null, {}]) {
      fs.writeFileSync(
        rootPkgPath,
        JSON.stringify({
          name: 'upstroke',
          version: '0.2.0',
          optionalDependencies: { [entry.packageName]: badPin },
        }),
        'utf8'
      );
      assert.throws(
        () =>
          shim.resolveBinaryPath({
            platform: 'linux',
            arch: 'x64',
            resolve: resolvePlatformManifest,
            rootPackageJsonPath: rootPkgPath,
          }),
        (err) => {
          assert.strictEqual(err.code, 'UPSTROKE_INVALID_MANIFEST');
          assert.ok(err.message.includes(rootPkgPath), err.message);
          assert.ok(err.message.includes(entry.packageName), err.message);
          return true;
        }
      );
    }

    // 3. Invalid platform package name or missing version fails closed with UPSTROKE_INVALID_MANIFEST.
    fs.writeFileSync(
      rootPkgPath,
      JSON.stringify({
        name: 'upstroke',
        version: '0.2.0',
        optionalDependencies: { [entry.packageName]: '0.2.0' },
      }),
      'utf8'
    );
    fs.writeFileSync(
      platPkgPath,
      JSON.stringify({ name: '@upstroke/wrong-pkg', version: '0.2.0' }),
      'utf8'
    );
    assert.throws(
      () =>
        shim.resolveBinaryPath({
          platform: 'linux',
          arch: 'x64',
          resolve: resolvePlatformManifest,
          rootPackageJsonPath: rootPkgPath,
        }),
      (err) => {
        assert.strictEqual(err.code, 'UPSTROKE_INVALID_MANIFEST');
        return true;
      }
    );

    fs.writeFileSync(platPkgPath, JSON.stringify({ name: entry.packageName }), 'utf8');
    assert.throws(
      () =>
        shim.resolveBinaryPath({
          platform: 'linux',
          arch: 'x64',
          resolve: resolvePlatformManifest,
          rootPackageJsonPath: rootPkgPath,
        }),
      (err) => {
        assert.strictEqual(err.code, 'UPSTROKE_INVALID_MANIFEST');
        return true;
      }
    );

    // 4. Matching manifest and existing binary file succeeds and returns binPath.
    fs.writeFileSync(
      platPkgPath,
      JSON.stringify({ name: entry.packageName, version: '0.2.0' }),
      'utf8'
    );
    assert.strictEqual(
      shim.resolveBinaryPath({
        platform: 'linux',
        arch: 'x64',
        resolve: resolvePlatformManifest,
        rootPackageJsonPath: rootPkgPath,
      }),
      platBinPath
    );

    // 5. Matching manifest but missing binary file fails closed with formatMissingBinaryMessage.
    fs.unlinkSync(platBinPath);
    assert.throws(
      () =>
        shim.resolveBinaryPath({
          platform: 'linux',
          arch: 'x64',
          resolve: resolvePlatformManifest,
          rootPackageJsonPath: rootPkgPath,
        }),
      (err) => {
        assert.strictEqual(err.code, 'ENOENT');
        assert.ok(err.message.includes(entry.packageName), err.message);
        return true;
      }
    );
  });
});

test(
  'missing optionalDependencies pin in root package fails closed without running ancestor binary',
  hostPlatform ? {} : { skip: `Unsupported host platform ${process.platform} ${process.arch}` },
  () => {
    withTempDirSync('upstroke-shim-missing-pin-', (tmpDir) => {
      // Ancestor node_modules holds a same-version 0.2.0 platform package whose
      // stub would print UNPINNED_BINARY_EXECUTED and exit 0 if ever spawned.
      const ancestorPlatDir = path.join(
        tmpDir,
        'node_modules',
        ...hostPlatform.packageName.split('/')
      );
      const ancestorPlatBinDir = path.join(ancestorPlatDir, 'bin');
      fs.mkdirSync(ancestorPlatBinDir, { recursive: true });

      fs.writeFileSync(
        path.join(ancestorPlatDir, 'package.json'),
        `${JSON.stringify(
          {
            name: hostPlatform.packageName,
            version: '0.2.0',
            os: [hostPlatform.os],
            cpu: [hostPlatform.cpu],
          },
          null,
          2
        )}\n`,
        'utf8'
      );

      const ancestorPlatBinPath = path.join(ancestorPlatBinDir, hostPlatform.binaryName);
      const stubSource = [
        "'use strict';",
        'process.stdout.write("UNPINNED_BINARY_EXECUTED\\n");',
        'process.exit(0);',
        '',
      ].join('\n');

      let leadingArgs = [];
      if (IS_WIN32) {
        fs.copyFileSync(process.execPath, ancestorPlatBinPath);
        const stubScriptPath = path.join(tmpDir, 'unpinned-stub.cjs');
        fs.writeFileSync(stubScriptPath, stubSource, 'utf8');
        leadingArgs = [stubScriptPath];
      } else {
        fs.writeFileSync(ancestorPlatBinPath, `#!/usr/bin/env node\n${stubSource}`, {
          encoding: 'utf8',
          mode: 0o755,
        });
        fs.chmodSync(ancestorPlatBinPath, 0o755);
      }

      // Nested app holds upstroke 0.2.0 with hostPlatform.packageName omitted
      // from optionalDependencies.
      const appDir = path.join(tmpDir, 'app');
      const nestedUpstrokeDir = path.join(appDir, 'node_modules', 'upstroke');
      const nestedBinDir = path.join(nestedUpstrokeDir, 'bin');
      fs.mkdirSync(nestedBinDir, { recursive: true });

      const copiedShimPath = path.join(nestedBinDir, 'upstroke.js');
      fs.copyFileSync(SHIM_PATH, copiedShimPath);
      if (!IS_WIN32) {
        fs.chmodSync(copiedShimPath, 0o755);
      }

      const otherEntry = platformsManifest.find((p) => p.packageName !== hostPlatform.packageName);
      assert.ok(otherEntry);
      fs.writeFileSync(
        path.join(nestedUpstrokeDir, 'package.json'),
        `${JSON.stringify(
          {
            name: 'upstroke',
            version: '0.2.0',
            bin: { upstroke: 'bin/upstroke.js' },
            optionalDependencies: {
              [otherEntry.packageName]: '0.2.0',
            },
          },
          null,
          2
        )}\n`,
        'utf8'
      );

      const result = runShimSync(copiedShimPath, leadingArgs, {
        cwd: appDir,
        env: buildCleanEnv(),
      });

      assert.strictEqual(result.signal, null);
      assert.strictEqual(
        result.status,
        1,
        `Expected exit code 1 when optionalDependencies pin is missing, got ${result.status} (stdout=${JSON.stringify(result.stdout)}, stderr=${JSON.stringify(result.stderr)})`
      );
      assert.strictEqual(
        result.stdout,
        '',
        `Unpinned ancestor binary must never execute, got stdout=${JSON.stringify(result.stdout)}`
      );
      assert.ok(result.stderr.includes('optionalDependencies'), result.stderr);
      assert.ok(result.stderr.includes(hostPlatform.packageName), result.stderr);
      assert.match(result.stderr, /missing or invalid/i);
    });
  }
);

test(
  'POSIX .bin symlink under node --preserve-symlinks-main resolves both hoisted and nested platform packages',
  IS_WIN32 || !hostPlatform
    ? { skip: 'POSIX symlink resolution test is skipped on win32 or unsupported platforms' }
    : {},
  () => {
    for (const layout of ['hoisted', 'nested']) {
      withTempDirSync(`upstroke-shim-symlink-${layout}-`, (tmpDir) => {
        const nodeModulesDir = path.join(tmpDir, 'node_modules');
        const dotBinDir = path.join(nodeModulesDir, '.bin');
        const upstrokeDir = path.join(nodeModulesDir, 'upstroke');
        const upstrokeBinDir = path.join(upstrokeDir, 'bin');
        fs.mkdirSync(dotBinDir, { recursive: true });
        fs.mkdirSync(upstrokeBinDir, { recursive: true });

        const copiedShimPath = path.join(upstrokeBinDir, 'upstroke.js');
        fs.copyFileSync(SHIM_PATH, copiedShimPath);
        fs.chmodSync(copiedShimPath, 0o755);

        fs.writeFileSync(
          path.join(upstrokeDir, 'package.json'),
          `${JSON.stringify(
            {
              name: 'upstroke',
              version: '0.2.0',
              bin: { upstroke: 'bin/upstroke.js' },
              optionalDependencies: {
                [hostPlatform.packageName]: '0.2.0',
              },
            },
            null,
            2
          )}\n`,
          'utf8'
        );

        const platBaseNodeModules =
          layout === 'hoisted' ? nodeModulesDir : path.join(upstrokeDir, 'node_modules');
        const platDir = path.join(platBaseNodeModules, ...hostPlatform.packageName.split('/'));
        const platBinDir = path.join(platDir, 'bin');
        fs.mkdirSync(platBinDir, { recursive: true });

        fs.writeFileSync(
          path.join(platDir, 'package.json'),
          `${JSON.stringify(
            {
              name: hostPlatform.packageName,
              version: '0.2.0',
              os: [hostPlatform.os],
              cpu: [hostPlatform.cpu],
            },
            null,
            2
          )}\n`,
          'utf8'
        );

        const platBinPath = path.join(platBinDir, hostPlatform.binaryName);
        const marker = `SYMLINK_OK_${layout.toUpperCase()}`;
        const stubSource = [
          '#!/usr/bin/env node',
          "'use strict';",
          `process.stdout.write(${JSON.stringify(`${marker}\n`)});`,
          'process.exit(0);',
          '',
        ].join('\n');
        fs.writeFileSync(platBinPath, stubSource, { encoding: 'utf8', mode: 0o755 });
        fs.chmodSync(platBinPath, 0o755);

        const symlinkPath = path.join(dotBinDir, 'upstroke');
        fs.symlinkSync('../upstroke/bin/upstroke.js', symlinkPath);

        const result = spawnSync(process.execPath, ['--preserve-symlinks-main', symlinkPath], {
          cwd: tmpDir,
          env: buildCleanEnv(),
          encoding: 'utf8',
          timeout: CHILD_TIMEOUT_MS,
          killSignal: 'SIGKILL',
        });

        assert.strictEqual(
          result.error,
          undefined,
          `Symlink (${layout}) child errored: ${result.error ? result.error.message : ''}`
        );
        assert.strictEqual(result.signal, null);
        assert.strictEqual(
          result.status,
          0,
          `Expected exit 0 for ${layout} layout under --preserve-symlinks-main, got ${result.status} (stderr=${JSON.stringify(result.stderr)})`
        );
        assert.strictEqual(result.stdout.trim(), marker);
        assert.strictEqual(result.stderr, '');
      });
    }
  }
);

test('shouldForwardSignalToChild suppresses only SIGINT on win32', () => {
  assert.strictEqual(shim.shouldForwardSignalToChild('win32', 'SIGINT'), false);
  assert.strictEqual(shim.shouldForwardSignalToChild('win32', 'SIGTERM'), true);
  assert.strictEqual(shim.shouldForwardSignalToChild('linux', 'SIGINT'), true);
  assert.strictEqual(shim.shouldForwardSignalToChild('darwin', 'SIGINT'), true);
  assert.strictEqual(shim.shouldForwardSignalToChild('linux', 'SIGTERM'), true);
  assert.strictEqual(shim.shouldForwardSignalToChild('linux', 'SIGHUP'), true);
  assert.strictEqual(shim.shouldForwardSignalToChild('linux', 'SIGQUIT'), true);
});

test('win32 main() waits for child on post-spawn SIGINT, forwards SIGTERM, and exits early on pre-spawn or no-PID SIGINT', async () => {
  await withTempDir('upstroke-shim-win32-ctrl-c-', async (tmpDir) => {
    const winEntry = shim.lookupPlatform('win32', 'x64');
    assert.ok(winEntry);

    const pkgRoot = path.join(tmpDir, 'upstroke win32 fixture');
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
          optionalDependencies: {
            [winEntry.packageName]: '0.0.0-test',
          },
        },
        null,
        2
      )}\n`,
      'utf8'
    );

    const platPkgDir = path.join(pkgRoot, 'node_modules', ...winEntry.packageName.split('/'));
    const platBinDir = path.join(platPkgDir, 'bin');
    fs.mkdirSync(platBinDir, { recursive: true });

    fs.writeFileSync(
      path.join(platPkgDir, 'package.json'),
      `${JSON.stringify(
        {
          name: winEntry.packageName,
          version: '0.0.0-test',
          os: [winEntry.os],
          cpu: [winEntry.cpu],
        },
        null,
        2
      )}\n`,
      'utf8'
    );

    fs.writeFileSync(path.join(platBinDir, winEntry.binaryName), 'fake-win32-exe', 'utf8');

    // Case 1: Post-spawn SIGINT on win32 does not call child.kill('SIGINT'),
    // keeps the launcher alive until the child exits on its own, then exits 0.
    const postSigintReport = path.join(tmpDir, 'post-sigint-report.json');
    const postSigintHook = [
      "import childProcess from 'node:child_process';",
      "import { EventEmitter } from 'node:events';",
      "import fs from 'node:fs';",
      "Object.defineProperty(process, 'platform', { value: 'win32', configurable: true });",
      "Object.defineProperty(process, 'arch', { value: 'x64', configurable: true });",
      'const reportFile = process.env.UPSTROKE_TEST_REPORT_FILE;',
      'const state = { spawnCalls: 0, killCalls: [], sigintListenerCount: 0, childExitEmitted: false, exitedBeforeChildExit: false, exitCode: null };',
      "process.on('exit', (code) => {",
      '  state.exitCode = code;',
      '  if (!state.childExitEmitted) state.exitedBeforeChildExit = true;',
      "  fs.writeFileSync(reportFile, JSON.stringify(state), 'utf8');",
      '});',
      'childProcess.spawn = function hookedSpawn() {',
      '  state.spawnCalls += 1;',
      '  const fakeChild = new EventEmitter();',
      '  fakeChild.pid = 42424;',
      '  fakeChild.exitCode = null;',
      '  fakeChild.signalCode = null;',
      '  fakeChild.kill = function spyKill(sig) {',
      '    state.killCalls.push(sig);',
      '    return true;',
      '  };',
      '  setImmediate(() => {',
      "    state.sigintListenerCount = process.listenerCount('SIGINT');",
      "    process.emit('SIGINT');",
      '    setTimeout(() => {',
      '      state.childExitEmitted = true;',
      '      fakeChild.exitCode = 0;',
      "      fakeChild.emit('exit', 0, null);",
      '    }, 50);',
      '  });',
      '  return fakeChild;',
      '};',
    ].join('\n');

    const postSigintResult = await runHookedShim(
      copiedShimPath,
      `data:text/javascript,${encodeURIComponent(postSigintHook)}`,
      {
        cwd: pkgRoot,
        env: buildCleanEnv({ UPSTROKE_TEST_REPORT_FILE: postSigintReport }),
      }
    );

    assert.strictEqual(postSigintResult.signal, null);
    assert.strictEqual(
      postSigintResult.code,
      0,
      `Expected exit 0 after win32 post-spawn SIGINT and child exit, got ${postSigintResult.code} (stderr=${JSON.stringify(postSigintResult.stderr)})`
    );
    assert.strictEqual(postSigintResult.stderr, '');
    const postSigintState = JSON.parse(fs.readFileSync(postSigintReport, 'utf8'));
    assert.strictEqual(postSigintState.spawnCalls, 1);
    assert.strictEqual(postSigintState.sigintListenerCount, 1);
    assert.deepStrictEqual(postSigintState.killCalls, []);
    assert.strictEqual(postSigintState.childExitEmitted, true);
    assert.strictEqual(postSigintState.exitedBeforeChildExit, false);
    assert.strictEqual(postSigintState.exitCode, 0);

    // Case 2: Post-spawn SIGTERM on win32 still forwards SIGTERM to child.kill,
    // then exits with the child's exit code (1).
    const postSigtermReport = path.join(tmpDir, 'post-sigterm-report.json');
    const postSigtermHook = [
      "import childProcess from 'node:child_process';",
      "import { EventEmitter } from 'node:events';",
      "import fs from 'node:fs';",
      "Object.defineProperty(process, 'platform', { value: 'win32', configurable: true });",
      "Object.defineProperty(process, 'arch', { value: 'x64', configurable: true });",
      'const reportFile = process.env.UPSTROKE_TEST_REPORT_FILE;',
      'const state = { spawnCalls: 0, killCalls: [], childExitEmitted: false, exitedBeforeChildExit: false, exitCode: null };',
      "process.on('exit', (code) => {",
      '  state.exitCode = code;',
      '  if (!state.childExitEmitted) state.exitedBeforeChildExit = true;',
      "  fs.writeFileSync(reportFile, JSON.stringify(state), 'utf8');",
      '});',
      'childProcess.spawn = function hookedSpawn() {',
      '  state.spawnCalls += 1;',
      '  const fakeChild = new EventEmitter();',
      '  fakeChild.pid = 42425;',
      '  fakeChild.exitCode = null;',
      '  fakeChild.signalCode = null;',
      '  fakeChild.kill = function spyKill(sig) {',
      '    state.killCalls.push(sig);',
      '    return true;',
      '  };',
      '  setImmediate(() => {',
      "    process.emit('SIGTERM');",
      '    setTimeout(() => {',
      '      state.childExitEmitted = true;',
      '      fakeChild.exitCode = 1;',
      "      fakeChild.emit('exit', 1, null);",
      '    }, 20);',
      '  });',
      '  return fakeChild;',
      '};',
    ].join('\n');

    const postSigtermResult = await runHookedShim(
      copiedShimPath,
      `data:text/javascript,${encodeURIComponent(postSigtermHook)}`,
      {
        cwd: pkgRoot,
        env: buildCleanEnv({ UPSTROKE_TEST_REPORT_FILE: postSigtermReport }),
      }
    );

    assert.strictEqual(postSigtermResult.signal, null);
    assert.strictEqual(
      postSigtermResult.code,
      1,
      `Expected exit 1 after win32 post-spawn SIGTERM and child exit, got ${postSigtermResult.code} (stderr=${JSON.stringify(postSigtermResult.stderr)})`
    );
    assert.strictEqual(postSigtermResult.stderr, '');
    const postSigtermState = JSON.parse(fs.readFileSync(postSigtermReport, 'utf8'));
    assert.strictEqual(postSigtermState.spawnCalls, 1);
    assert.deepStrictEqual(postSigtermState.killCalls, ['SIGTERM']);
    assert.strictEqual(postSigtermState.childExitEmitted, true);
    assert.strictEqual(postSigtermState.exitedBeforeChildExit, false);
    assert.strictEqual(postSigtermState.exitCode, 1);

    // Case 3: Pre-spawn SIGINT on win32 exits 1 without calling childProcess.spawn.
    const preSigintReport = path.join(tmpDir, 'pre-sigint-report.json');
    const preSigintHook = [
      "import childProcess from 'node:child_process';",
      "import { EventEmitter } from 'node:events';",
      "import fs from 'node:fs';",
      "Object.defineProperty(process, 'platform', { value: 'win32', configurable: true });",
      "Object.defineProperty(process, 'arch', { value: 'x64', configurable: true });",
      'const reportFile = process.env.UPSTROKE_TEST_REPORT_FILE;',
      'const state = { emittedPreSpawn: false, spawnCalls: 0, killCalls: [], exitCode: null };',
      "process.on('exit', (code) => {",
      '  state.exitCode = code;',
      "  fs.writeFileSync(reportFile, JSON.stringify(state), 'utf8');",
      '});',
      'const origProcessOn = process.on;',
      'process.on = function hookedProcessOn(event, listener) {',
      '  const ret = origProcessOn.call(this, event, listener);',
      "  if (!state.emittedPreSpawn && event === 'SIGINT') {",
      '    state.emittedPreSpawn = true;',
      "    process.emit('SIGINT');",
      '  }',
      '  return ret;',
      '};',
      'childProcess.spawn = function hookedSpawn() {',
      '  state.spawnCalls += 1;',
      '  const fakeChild = new EventEmitter();',
      '  fakeChild.pid = 42426;',
      '  fakeChild.exitCode = null;',
      '  fakeChild.signalCode = null;',
      '  fakeChild.kill = function spyKill(sig) {',
      '    state.killCalls.push(sig);',
      '    return true;',
      '  };',
      "  setImmediate(() => fakeChild.emit('exit', 99, null));",
      '  return fakeChild;',
      '};',
    ].join('\n');

    const preSigintResult = await runHookedShim(
      copiedShimPath,
      `data:text/javascript,${encodeURIComponent(preSigintHook)}`,
      {
        cwd: pkgRoot,
        env: buildCleanEnv({ UPSTROKE_TEST_REPORT_FILE: preSigintReport }),
      }
    );

    assert.strictEqual(preSigintResult.signal, null);
    assert.strictEqual(
      preSigintResult.code,
      1,
      `Expected exit 1 on win32 pre-spawn SIGINT, got ${preSigintResult.code} (stderr=${JSON.stringify(preSigintResult.stderr)})`
    );
    assert.strictEqual(preSigintResult.stderr, '');
    const preSigintState = JSON.parse(fs.readFileSync(preSigintReport, 'utf8'));
    assert.strictEqual(preSigintState.emittedPreSpawn, true);
    assert.strictEqual(preSigintState.spawnCalls, 0);
    assert.deepStrictEqual(preSigintState.killCalls, []);
    assert.strictEqual(preSigintState.exitCode, 1);

    // Case 4: No-PID SIGINT on win32 still exits 1 cleanly without hanging.
    const noPidSigintReport = path.join(tmpDir, 'nopid-sigint-report.json');
    const noPidSigintHook = [
      "import childProcess from 'node:child_process';",
      "import { EventEmitter } from 'node:events';",
      "import fs from 'node:fs';",
      "Object.defineProperty(process, 'platform', { value: 'win32', configurable: true });",
      "Object.defineProperty(process, 'arch', { value: 'x64', configurable: true });",
      'const reportFile = process.env.UPSTROKE_TEST_REPORT_FILE;',
      'const state = { spawnCalls: 0, killCalls: [], exitCode: null };',
      "process.on('exit', (code) => {",
      '  state.exitCode = code;',
      "  fs.writeFileSync(reportFile, JSON.stringify(state), 'utf8');",
      '});',
      'childProcess.spawn = function hookedSpawn() {',
      '  state.spawnCalls += 1;',
      '  const fakeChild = new EventEmitter();',
      '  fakeChild.exitCode = null;',
      '  fakeChild.signalCode = null;',
      '  fakeChild.kill = function spyKill(sig) {',
      '    state.killCalls.push(sig);',
      '    return true;',
      '  };',
      '  setTimeout(() => process.exit(99), 5000);',
      "  setImmediate(() => process.emit('SIGINT'));",
      '  return fakeChild;',
      '};',
    ].join('\n');

    const noPidSigintResult = await runHookedShim(
      copiedShimPath,
      `data:text/javascript,${encodeURIComponent(noPidSigintHook)}`,
      {
        cwd: pkgRoot,
        env: buildCleanEnv({ UPSTROKE_TEST_REPORT_FILE: noPidSigintReport }),
      }
    );

    assert.strictEqual(noPidSigintResult.signal, null);
    assert.strictEqual(
      noPidSigintResult.code,
      1,
      `Expected exit 1 on win32 no-PID SIGINT, got ${noPidSigintResult.code} (stderr=${JSON.stringify(noPidSigintResult.stderr)})`
    );
    assert.strictEqual(noPidSigintResult.stderr, '');
    const noPidSigintState = JSON.parse(fs.readFileSync(noPidSigintReport, 'utf8'));
    assert.strictEqual(noPidSigintState.spawnCalls, 1);
    assert.deepStrictEqual(noPidSigintState.killCalls, []);
    assert.strictEqual(noPidSigintState.exitCode, 1);
  });
});
