import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ActiveRunStatus, RunResult } from "../types";

let status: ActiveRunStatus | null = null;
let finished: ((result: RunResult) => void) | null = null;
const backend = {
  onAutomationProgress: vi.fn(async () => () => {}),
  onAutomationFinished: vi.fn(async (handler: (result: RunResult) => void) => {
    finished = handler;
    return () => {};
  }),
  getAutomationRunStatus: vi.fn(async () => status),
};
vi.mock("../services", () => ({ getBackend: () => backend }));

const { useAutomationRuns } = await import("./useAutomationRuns");

function mount() {
  return renderHook(() => useAutomationRuns({ projectPath: null, automations: [], showToast: () => {} }));
}

describe("useAutomationRuns", () => {
  beforeEach(() => {
    status = null;
    finished = null;
  });

  it("shows a run that was already going when the app mounted, until it finishes", async () => {
    status = { runId: "r1", title: "Setup", source: "hotkey" };
    const { result } = mount();
    await waitFor(() => expect(result.current.activeRun?.title).toBe("Setup"));

    act(() => finished?.({ runId: "r1", title: "Setup", source: "hotkey", status: "cancelled", message: "", steps: [] }));
    expect(result.current.activeRun).toBeNull();
  });

  it("shows nothing when no run is going", async () => {
    const { result } = mount();
    await waitFor(() => expect(backend.getAutomationRunStatus).toHaveBeenCalled());
    expect(result.current.activeRun).toBeNull();
  });
});
