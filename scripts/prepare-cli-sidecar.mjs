// Builds snipsy-cli in release mode and copies it to
// src-tauri/binaries/snipsy-cli-<target-triple>[.exe], where Tauri's
// bundle.externalBin picks it up. Runs from beforeBuildCommand, so every
// `tauri build` (local or tauri-action) ships a CLI for its own target.
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const tauriDir = join(root, 'src-tauri');

export function sidecarFileName(triple) {
  const ext = triple.includes('windows') ? '.exe' : '';
  return `snipsy-cli-${triple}${ext}`;
}

export function parseHostTriple(rustcVersionOutput) {
  const line = rustcVersionOutput.split(/\r?\n/).find((l) => l.startsWith('host:'));
  if (!line) throw new Error('Could not find "host:" in `rustc -vV` output.');
  return line.slice('host:'.length).trim();
}

export function resolveTargetTriple(env, hostTriple) {
  return env.TAURI_ENV_TARGET_TRIPLE?.trim() || hostTriple();
}

// Picks the snipsy-cli executable out of `cargo build --message-format=json` output.
export function findCliExecutable(cargoJsonLines) {
  let found = null;
  for (const line of cargoJsonLines.split(/\r?\n/)) {
    if (!line.startsWith('{')) continue;
    const msg = JSON.parse(line);
    if (
      msg.reason === 'compiler-artifact' &&
      msg.target?.name === 'snipsy-cli' &&
      msg.target.kind?.includes('bin') &&
      msg.executable
    ) {
      found = msg.executable;
    }
  }
  if (!found) throw new Error('cargo did not report a snipsy-cli executable.');
  return found;
}

function hostTriple() {
  return parseHostTriple(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }));
}

function main() {
  const triple = resolveTargetTriple(process.env, hostTriple);
  console.log(`Building snipsy-cli for ${triple}...`);
  const build = spawnSync(
    'cargo',
    ['build', '--release', '-p', 'snipsy-cli', '--target', triple, '--message-format=json-render-diagnostics'],
    { cwd: tauriDir, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 64 * 1024 * 1024 },
  );
  if (build.error) throw build.error;
  if (build.status !== 0) {
    process.exit(build.status ?? 1);
  }
  const exe = findCliExecutable(build.stdout);
  const dest = join(tauriDir, 'binaries', sidecarFileName(triple));
  mkdirSync(dirname(dest), { recursive: true });
  copyFileSync(exe, dest);
  if (statSync(dest).size === 0) throw new Error(`${dest} is empty.`);
  console.log(`Copied ${exe} -> ${dest}`);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  main();
}
