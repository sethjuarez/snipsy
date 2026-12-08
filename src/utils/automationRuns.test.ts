import { describe, expect, it } from "vitest";
import type { RunResult } from "../types";
import { failedStep, runResultToast } from "./automationRuns";

const result = (overrides: Partial<RunResult>): RunResult => ({
  title: "Setup",
  source: "app",
  status: "succeeded",
  message: "done",
  steps: [],
  ...overrides,
});

describe("runResultToast", () => {
  it("never reports a cancelled run as completed", () => {
    const toast = runResultToast(result({ status: "cancelled", message: "Stopped at step 2." }));
    expect(toast.tone).toBe("warning");
    expect(toast.title).toBe("Automation cancelled");
    expect(toast.title).not.toMatch(/complete|finished/i);
  });

  it("labels failures and review requests", () => {
    expect(runResultToast(result({ status: "failed" }))).toMatchObject({ title: "Automation failed", tone: "error" });
    expect(runResultToast(result({ status: "reviewRequired" })).title).toBe("Review required");
    expect(runResultToast(result({ status: "succeeded" }))).toMatchObject({ title: "Automation completed", tone: "success" });
  });

  it("doesn't repeat the title or the review hint in a hotkey review toast", () => {
    const message = "Review required: \u201cX\u201d launches programs that haven't been reviewed on this machine. Run it once from Snipsy to review them.";
    const toast = runResultToast(result({ status: "reviewRequired", source: "hotkey", message }));
    expect(toast.detail).toBe("\u201cX\u201d launches programs that haven't been reviewed on this machine. Run it once from Snipsy to review them.");
  });

  it("finds the failed step among partial results", () => {
    const steps = [
      { label: "one", kind: "openSite" as const, status: "succeeded" as const },
      { label: "two", kind: "waitFor" as const, status: "failed" as const, detail: "timed out" },
    ];
    expect(failedStep(result({ status: "failed", steps }))?.label).toBe("two");
  });
});
