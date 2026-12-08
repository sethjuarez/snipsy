import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  findCliExecutable,
  parseHostTriple,
  resolveTargetTriple,
  sidecarFileName,
} from '../prepare-cli-sidecar.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const read = (path) => readFileSync(join(root, path), 'utf8');

test('sidecar file names carry the target triple and .exe only on Windows', () => {
  assert.equal(sidecarFileName('x86_64-pc-windows-msvc'), 'snipsy-cli-x86_64-pc-windows-msvc.exe');
  assert.equal(sidecarFileName('aarch64-pc-windows-msvc'), 'snipsy-cli-aarch64-pc-windows-msvc.exe');
  assert.equal(sidecarFileName('aarch64-apple-darwin'), 'snipsy-cli-aarch64-apple-darwin');
  assert.equal(sidecarFileName('x86_64-unknown-linux-gnu'), 'snipsy-cli-x86_64-unknown-linux-gnu');
});

test('target triple comes from Tauri, falling back to the rustc host', () => {
  const host = () => 'x86_64-pc-windows-msvc';
  assert.equal(resolveTargetTriple({ TAURI_ENV_TARGET_TRIPLE: 'aarch64-pc-windows-msvc' }, host), 'aarch64-pc-windows-msvc');
  assert.equal(resolveTargetTriple({ TAURI_ENV_TARGET_TRIPLE: '' }, host), 'x86_64-pc-windows-msvc');
  assert.equal(resolveTargetTriple({}, host), 'x86_64-pc-windows-msvc');
  assert.equal(
    parseHostTriple('rustc 1.90.0 (abc 2026-01-01)\r\nbinary: rustc\r\nhost: aarch64-apple-darwin\r\nrelease: 1.90.0\r\n'),
    'aarch64-apple-darwin',
  );
  assert.throws(() => parseHostTriple('rustc 1.90.0'));
});

test('the CLI executable is read from cargo JSON messages', () => {
  const lines = [
    'Compiling...',
    JSON.stringify({ reason: 'compiler-artifact', target: { name: 'snipsy-core', kind: ['lib'] }, executable: null }),
    JSON.stringify({ reason: 'compiler-artifact', target: { name: 'snipsy-cli', kind: ['bin'] }, executable: '/t/release/snipsy-cli' }),
    JSON.stringify({ reason: 'build-finished', success: true }),
  ].join('\n');
  assert.equal(findCliExecutable(lines), '/t/release/snipsy-cli');
  assert.throws(() => findCliExecutable(JSON.stringify({ reason: 'build-finished' })));
});

test('tauri build bundles the sidecar and runs the Windows PATH hooks', () => {
  const conf = JSON.parse(read('src-tauri/tauri.conf.json'));
  assert.deepEqual(conf.bundle.externalBin, ['binaries/snipsy-cli']);
  assert.match(conf.build.beforeBuildCommand, /npm run prepare:cli/);
  assert.equal(conf.bundle.windows.nsis.installerHooks, 'windows/hooks.nsh');
  const hooks = read('src-tauri/windows/hooks.nsh');
  assert.match(hooks, /!macro NSIS_HOOK_POSTINSTALL[\s\S]*SNIPSY_USER_PATH add/);
  assert.match(hooks, /!macro NSIS_HOOK_POSTUNINSTALL[\s\S]*SNIPSY_USER_PATH remove/);
  assert.match(hooks, /\$\{SNIPSY_HOOKS_DIR\}\\user-path\.ps1/);
  assert.ok(existsSync(join(root, 'src-tauri/windows/user-path.ps1')));
});

test('CLI and core crate versions stay in lockstep with the app', () => {
  const version = JSON.parse(read('package.json')).version;
  const config = JSON.parse(read('release-please-config.json'));
  const extraFiles = config.packages['.']['extra-files'].map((f) => f.path);
  for (const crate of ['src-tauri/Cargo.toml', 'src-tauri/crates/snipsy-core/Cargo.toml', 'src-tauri/crates/snipsy-cli/Cargo.toml']) {
    assert.ok(extraFiles.includes(crate), `${crate} is not bumped by release-please`);
    assert.match(read(crate), new RegExp(`^version = "${version.replaceAll('.', '\\.')}"$`, 'm'), `${crate} is not ${version}`);
  }
});

const windowsOnly = { skip: process.platform !== 'win32' && 'user PATH hooks are Windows-only' };

test('user-path.ps1 adds the install dir once and removes only it', windowsOnly, () => {
  const key = `Software\\SnipsyPathTest-${process.pid}`;
  const regKey = `HKCU\\${key}`;
  const script = join(root, 'src-tauri', 'windows', 'user-path.ps1');
  const dir = 'C:\\Users\\O\'Brien Test\\AppData\\Local\\Snipsy';
  const run = (mode) =>
    execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', script, mode], {
      env: { ...process.env, SNIPSY_PATH_DIR: dir, SNIPSY_PATH_KEY: key },
      stdio: 'pipe',
    });
  const ps = (code) =>
    execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', code], { encoding: 'utf8' }).trim();
  const readPath = () =>
    ps(`$k=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('${key}'); $k.GetValueKind('Path').ToString() + '|' + $k.GetValue('Path','',[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)`);
  const q = (s) => s.replaceAll("'", "''");
  const original = '%USERPROFILE%\\bin;C:\\Tools\\';
  try {
    ps(`$k=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('${key}'); $k.SetValue('Path','${original}',[Microsoft.Win32.RegistryValueKind]::ExpandString)`);
    run('add');
    assert.equal(readPath(), `ExpandString|${original};${dir}`);
    run('add');
    assert.equal(readPath(), `ExpandString|${original};${dir}`, 'second add (update) must not duplicate');
    run('remove');
    assert.equal(readPath(), `ExpandString|${original}`);
    run('remove');
    assert.equal(readPath(), `ExpandString|${original}`);

    ps(`$k=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('${key}'); $k.SetValue('Path','${q(dir.toUpperCase())}\\;C:\\Tools',[Microsoft.Win32.RegistryValueKind]::String)`);
    run('add');
    assert.equal(readPath(), `String|${dir.toUpperCase()}\\;C:\\Tools`, 'existing entry matches ignoring case and trailing slash');
    run('remove');
    assert.equal(readPath(), 'String|C:\\Tools');

    ps(`[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('${key}').DeleteValue('Path')`);
    run('add');
    assert.equal(readPath(), `ExpandString|${dir}`);
  } finally {
    try {
      execFileSync('reg.exe', ['delete', regKey, '/f'], { stdio: 'ignore' });
    } catch {
      // already gone
    }
  }
});
