import { describe, expect, it } from "vitest";
import type { RunResult, Script } from "../types";
import {
  failedStep,
  moveId,
  prepareDisabledReason,
  prepareFingerprint,
  readLastPrepare,
  recordLastPrepare,
  runResultToast,
  toggleId,
} from "./automationRuns";

const result = (overrides: Partial<RunResult>): RunResult => ({
  kind: "prepare",
  title: "Prepare",
  source: "app",
  status: "succeeded",
  message: "done",
  steps: [],
  ...overrides,
});

class MemoryStorage implements Storage {
  private items = new Map<string, string>();
  get length() { return this.items.size; }
  clear() { this.items.clear(); }
  getItem(key: string) { return this.items.get(key) ?? null; }
  key(index: number) { return [...this.items.keys()][index] ?? null; }
  removeItem(key: string) { this.items.delete(key); }
  setItem(key: string, value: string) { this.items.set(key, value); }
}

const script = (id: string, url = "https://a.test"): Script => ({
  id,
  title: id,
  contributionGroups: [{ id: `${id}-g`, title: "Step", contributions: [{ id: `${id}-c`, kind: "openSite", title: "", url }] }],
} as Script);

describe("runResultToast", () => {
  it("never reports a cancelled run as completed", () => {
    const toast = runResultToast(result({ status: "cancelled", message: "Stopped at step 2." }));
    expect(toast.tone).toBe("warning");
    expect(toast.title).toBe("Prepare cancelled");
    expect(toast.title).not.toMatch(/complete|finished/i);
  });

  it("labels failures and review requests by run kind", () => {
    expect(runResultToast(result({ kind: "automation", status: "failed" })).title).toBe("Automation failed");
    expect(runResultToast(result({ status: "reviewRequired" })).title).toBe("Review required");
    expect(runResultToast(result({ status: "succeeded" })).tone).toBe("success");
  });

  it("finds the failed step among partial results", () => {
    const steps = [
      { automationId: "a", automationTitle: "A", label: "one", kind: "openSite" as const, status: "succeeded" as const },
      { automationId: "a", automationTitle: "A", label: "two", kind: "waitFor" as const, status: "failed" as const, detail: "timed out" },
    ];
    expect(failedStep(result({ status: "failed", steps }))?.label).toBe("two");
  });
});

describe("prepareDisabledReason", () => {
  it("blocks Prepare during a demo, during a run, and with an empty list", () => {
    expect(prepareDisabledReason({ demoMode: true, running: false, prepareCount: 2 })).toMatch(/live demo/);
    expect(prepareDisabledReason({ demoMode: false, running: true, prepareCount: 2 })).toMatch(/already running/);
    expect(prepareDisabledReason({ demoMode: false, running: false, prepareCount: 0 })).toMatch(/Include in Prepare/);
    expect(prepareDisabledReason({ demoMode: false, running: false, prepareCount: 1 })).toBeNull();
  });
});

describe("last Prepare record", () => {
  it("changes fingerprint when order or an included automation changes", () => {
    const a = script("a");
    const b = script("b");
    const base = prepareFingerprint(["a", "b"], [a, b]);
    expect(prepareFingerprint(["a", "b"], [a, b])).toBe(base);
    expect(prepareFingerprint(["b", "a"], [a, b])).not.toBe(base);
    expect(prepareFingerprint(["a", "b"], [script("a", "https://changed.test"), b])).not.toBe(base);
    expect(prepareFingerprint(["a"], [a, script("c")])).toBe(prepareFingerprint(["a"], [a]));
  });

  it("changes fingerprint when a variable an included automation uses changes", () => {
    const a = script("a", "https://{{var:host}}/");
    const base = prepareFingerprint(["a"], [a], [{ name: "host", value: "one" }, { name: "other", value: "x" }]);
    expect(prepareFingerprint(["a"], [a], [{ name: "host", value: "two" }, { name: "other", value: "x" }])).not.toBe(base);
    expect(prepareFingerprint(["a"], [a], [{ name: "host", value: "one" }, { name: "other", value: "y" }])).toBe(base);
  });

  it("only returns a completion for the same project and setup", () => {
    const storage = new MemoryStorage();
    recordLastPrepare("/p1", "f1", "2024-01-01T00:00:00Z", storage);
    recordLastPrepare("/p2", "f2", "2024-02-01T00:00:00Z", storage);
    expect(readLastPrepare("/p1", "f1", storage)).toBe("2024-01-01T00:00:00Z");
    expect(readLastPrepare("/p1", "changed", storage)).toBeNull();
    expect(readLastPrepare("/p3", "f1", storage)).toBeNull();
  });

  it("ignores corrupt storage", () => {
    const storage = new MemoryStorage();
    storage.setItem("snipsy-last-prepare", "{not json");
    expect(readLastPrepare("/p", "f", storage)).toBeNull();
    recordLastPrepare("/p", "f", "now", storage);
    expect(readLastPrepare("/p", "f", storage)).toBe("now");
  });
});

describe("Prepare list editing", () => {
  it("moves within bounds and leaves edges unchanged", () => {
    expect(moveId(["a", "b", "c"], "b", -1)).toEqual(["b", "a", "c"]);
    expect(moveId(["a", "b", "c"], "b", 1)).toEqual(["a", "c", "b"]);
    expect(moveId(["a", "b"], "a", -1)).toEqual(["a", "b"]);
    expect(moveId(["a", "b"], "b", 1)).toEqual(["a", "b"]);
    expect(moveId(["a"], "missing", 1)).toEqual(["a"]);
  });

  it("appends on include without duplicating and removes on exclude", () => {
    expect(toggleId(["a"], "b", true)).toEqual(["a", "b"]);
    expect(toggleId(["a", "b"], "a", true)).toEqual(["a", "b"]);
    expect(toggleId(["a", "b"], "a", false)).toEqual(["b"]);
  });
});
