import { spawnSync } from "node:child_process";
import { basename } from "node:path";

// Snipsy is single-instance, so a newly launched app exits if one is already running.
export function parseWindowsProcesses(stdout) {
  if (!stdout?.trim()) return [];
  return [JSON.parse(stdout)].flat().map((p) => ({ pid: p.ProcessId, path: p.ExecutablePath ?? "unknown" }));
}

export function parsePsProcesses(stdout) {
  return (stdout ?? "")
    .split(/\r?\n/)
    .map((line) => line.trim().match(/^(\d+)\s+(.+)$/))
    .filter((match) => match && basename(match[2]).toLowerCase() === "snipsy")
    .map((match) => ({ pid: Number(match[1]), path: match[2] }));
}

export function findRunningSnipsy(platform = process.platform) {
  if (platform === "win32") {
    const result = spawnSync("powershell", [
      "-NoProfile",
      "-Command",
      "Get-CimInstance Win32_Process -Filter \"Name='snipsy.exe'\" | Select-Object ProcessId,ExecutablePath | ConvertTo-Json -Compress",
    ], { encoding: "utf8" });
    return parseWindowsProcesses(result.stdout);
  }
  const result = spawnSync("ps", ["-axo", "pid=,comm="], { encoding: "utf8" });
  return parsePsProcesses(result.stdout);
}

export function describeRunningSnipsy(processes) {
  const list = processes.map((p) => `pid ${p.pid}, path ${p.path}`).join("; ");
  return `another Snipsy is running (${list}); close it first`;
}
