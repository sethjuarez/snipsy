import type { AutomationContribution, AutomationContributionKind, Script } from "../types";

export const DEFAULT_WAIT_TIMEOUT_MS = 30_000;
export const MIN_WAIT_TIMEOUT_SECONDS = 1;
export const MAX_WAIT_TIMEOUT_SECONDS = 600;

export const CONTRIBUTION_KIND_LABELS: Record<AutomationContributionKind, string> = {
  openSite: "Open site",
  launchApp: "Launch app",
  waitFor: "Wait for",
};

export function newContribution(kind: AutomationContributionKind): AutomationContribution {
  const id = crypto.randomUUID();
  switch (kind) {
    case "openSite":
      return { id, kind, title: "Open site", url: "https://" };
    case "launchApp":
      return { id, kind, title: "Launch app", path: "" };
    case "waitFor":
      return { id, kind, title: "Wait for server", target: "url", url: "http://localhost:3000" };
  }
}

function fileName(path: string): string {
  const trimmed = path.trim();
  return trimmed.split(/[\\/]/).filter(Boolean).pop() ?? trimmed;
}

/** Same fallback label the backend uses in progress and results. */
export function contributionLabel(contribution: AutomationContribution): string {
  const title = contribution.title?.trim();
  if (title) return title;
  switch (contribution.kind) {
    case "openSite":
      return contribution.url.trim();
    case "launchApp":
      return `Launch ${fileName(contribution.path)}`;
    case "waitFor":
      return contribution.target === "url"
        ? `Wait for ${(contribution.url ?? "").trim()}`
        : `Wait for port ${contribution.host?.trim() || "localhost"}:${contribution.port ?? ""}`;
  }
}

/** Every field that accepts tokens, with the name used in problem messages. */
export function contributionTextFields(contribution: AutomationContribution): [label: string, text: string][] {
  const fields: [string, string][] = [["Title", contribution.title ?? ""]];
  switch (contribution.kind) {
    case "openSite":
      fields.push(["URL", contribution.url]);
      break;
    case "launchApp":
      fields.push(["Program", contribution.path]);
      (contribution.args ?? []).forEach((arg, index) => fields.push([`Argument ${index + 1}`, arg]));
      if (contribution.workingDir) fields.push(["Working folder", contribution.workingDir]);
      break;
    case "waitFor":
      if (contribution.target === "url") fields.push(["URL", contribution.url ?? ""]);
      else fields.push(["Host", contribution.host ?? ""]);
      break;
  }
  return fields;
}

/** Searchable text for a list filter. */
export function contributionSearchText(contribution: AutomationContribution): string[] {
  return contributionTextFields(contribution).map(([, text]) => text);
}

/** One argument per line; trailing blank lines are dropped when saved. */
export const argsToText = (args: readonly string[] | undefined) => (args ?? []).join("\n");
export const textToArgs = (text: string) => text.split(/\r?\n/);

export function timeoutSeconds(contribution: { timeoutMs?: number }): number {
  return Math.round((contribution.timeoutMs ?? DEFAULT_WAIT_TIMEOUT_MS) / 1000);
}

/** The backend clamps to the same range, so the editor shows what will actually happen. */
export function timeoutMsFromSeconds(seconds: number): number {
  const whole = Number.isFinite(seconds) ? Math.round(seconds) : DEFAULT_WAIT_TIMEOUT_MS / 1000;
  return Math.min(MAX_WAIT_TIMEOUT_SECONDS, Math.max(MIN_WAIT_TIMEOUT_SECONDS, whole)) * 1000;
}

/** Cleans editor-only state before a save: trailing blank arguments, unused wait fields, default timeout. */
export function normalizeContribution(contribution: AutomationContribution): AutomationContribution {
  switch (contribution.kind) {
    case "openSite":
      return contribution;
    case "launchApp": {
      // Only trailing blank lines are editor leftovers; anything between arguments is kept so positions don't shift.
      const args = [...(contribution.args ?? [])];
      while (args.length && args[args.length - 1].trim() === "") args.pop();
      const workingDir = contribution.workingDir?.trim() ? contribution.workingDir : undefined;
      return {
        id: contribution.id,
        kind: "launchApp",
        title: contribution.title,
        path: contribution.path,
        ...(args.length ? { args } : {}),
        ...(workingDir ? { workingDir } : {}),
        ...(contribution.skipIfRunning ? { skipIfRunning: true } : {}),
      };
    }
    case "waitFor": {
      const timeoutMs = contribution.timeoutMs === undefined || contribution.timeoutMs === DEFAULT_WAIT_TIMEOUT_MS
        ? undefined
        : contribution.timeoutMs;
      const base = { id: contribution.id, kind: "waitFor" as const, title: contribution.title, ...(timeoutMs !== undefined ? { timeoutMs } : {}) };
      return contribution.target === "url"
        ? { ...base, target: "url", url: contribution.url ?? "" }
        : {
          ...base,
          target: "port",
          ...(contribution.host?.trim() ? { host: contribution.host } : {}),
          ...(contribution.port !== undefined ? { port: contribution.port } : {}),
        };
    }
  }
}

/** A problem the backend would reject before running, shown inline in the editor. */
export function contributionProblem(contribution: AutomationContribution): string | null {
  switch (contribution.kind) {
    case "openSite":
      return null;
    case "launchApp":
      return contribution.path.trim() ? null : "Choose a program to launch.";
    case "waitFor": {
      if (contribution.target === "url") {
        return /^https?:\/\//i.test((contribution.url ?? "").trim()) ? null : "Enter an http:// or https:// URL.";
      }
      const port = contribution.port;
      if (port === undefined || !Number.isInteger(port) || port < 1 || port > 65535) return "Enter a port from 1 to 65535.";
      return null;
    }
  }
}

export function scriptLaunchesPrograms(script: Script): boolean {
  return (script.contributionGroups ?? []).some((group) => group.contributions.some((c) => c.kind === "launchApp"));
}
