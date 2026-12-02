import type { ProjectVariable, RunResult, RunStepResult, Script } from "../types";
import { automationVariables } from "./variableUsage";

export interface RunToast {
  title: string;
  detail: string;
  tone: "success" | "error" | "warning" | "info";
}

/** Never reports a cancelled or failed run as completed. */
export function runResultToast(result: RunResult): RunToast {
  const subject = result.kind === "prepare" ? "Prepare" : "Automation";
  switch (result.status) {
    case "succeeded":
      return { title: result.kind === "prepare" ? "Prepare finished" : "Automation completed", detail: result.message, tone: "success" };
    case "failed":
      return { title: `${subject} failed`, detail: result.message, tone: "error" };
    case "cancelled":
      return { title: `${subject} cancelled`, detail: result.message, tone: "warning" };
    case "reviewRequired":
      return { title: "Review required", detail: result.message, tone: "warning" };
  }
}

export function failedStep(result: RunResult): RunStepResult | undefined {
  return result.steps.find((step) => step.status === "failed");
}

/** Why Prepare can't start right now, or null when it can. Start never runs Prepare. */
export function prepareDisabledReason(state: { demoMode: boolean; running: boolean; prepareCount: number }): string | null {
  if (state.demoMode) return "Prepare is off during a live demo. Stop the demo first.";
  if (state.running) return "An automation or Prepare is already running.";
  if (state.prepareCount === 0) return "Turn on Include in Prepare for an automation in Automations.";
  return null;
}

/** Changes whenever the Prepare list, an included automation, or a variable it uses changes, so a stale "last completed" isn't shown. */
export function prepareFingerprint(ids: readonly string[], automations: readonly Script[], variables: readonly ProjectVariable[] = []): string {
  const included = ids.map((id) => automations.find((script) => script.id === id) ?? { id });
  const used = new Set(included.flatMap((script) => ("title" in script ? automationVariables(script) : [])));
  const values = variables.filter((variable) => used.has(variable.name)).map(({ name, value }) => [name, value]);
  const text = JSON.stringify([included, values]);
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index++) {
    hash ^= text.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(16).padStart(8, "0");
}

const LAST_PREPARE_KEY = "snipsy-last-prepare";

interface LastPrepareRecord {
  fingerprint: string;
  completedAt: string;
}

function readAll(storage: Storage): Record<string, LastPrepareRecord> {
  try {
    const parsed = JSON.parse(storage.getItem(LAST_PREPARE_KEY) ?? "{}");
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

/** When this exact Prepare setup last finished on this machine; null when it never did or has changed since. */
export function readLastPrepare(projectPath: string, fingerprint: string, storage: Storage = localStorage): string | null {
  const record = readAll(storage)[projectPath];
  return record && record.fingerprint === fingerprint ? record.completedAt : null;
}

export function recordLastPrepare(projectPath: string, fingerprint: string, completedAt: string, storage: Storage = localStorage): void {
  const all = readAll(storage);
  all[projectPath] = { fingerprint, completedAt };
  storage.setItem(LAST_PREPARE_KEY, JSON.stringify(all));
}

/** Moves one item in an ordered list; out-of-range moves return the list unchanged. */
export function moveId(ids: readonly string[], id: string, direction: -1 | 1): string[] {
  const from = ids.indexOf(id);
  const to = from + direction;
  if (from < 0 || to < 0 || to >= ids.length) return [...ids];
  const next = [...ids];
  [next[from], next[to]] = [next[to], next[from]];
  return next;
}

export function toggleId(ids: readonly string[], id: string, include: boolean): string[] {
  if (include) return ids.includes(id) ? [...ids] : [...ids, id];
  return ids.filter((existing) => existing !== id);
}
