import { describe, expect, it, vi } from "vitest";
import { openRequestedProject } from "./openRequests";

describe("openRequestedProject", () => {
  it("opens the pending project once and reports when there is none", async () => {
    const pending = ["C:/demo", null];
    const backend = { takePendingOpenProject: vi.fn(async () => pending.shift() ?? null) };
    const open = vi.fn(async () => {});

    await expect(openRequestedProject(backend, open)).resolves.toBe(true);
    await expect(openRequestedProject(backend, open)).resolves.toBe(false);
    expect(open).toHaveBeenCalledExactlyOnceWith("C:/demo");
  });

  it("runs requests one at a time, even after a failed open", async () => {
    const pending = ["a", "b"];
    const backend = { takePendingOpenProject: vi.fn(async () => pending.shift() ?? null) };
    const events: string[] = [];
    let release!: () => void;
    const open = vi.fn((path: string) => {
      events.push(`start ${path}`);
      if (path === "a") {
        return new Promise<void>((_, reject) => {
          release = () => {
            events.push("fail a");
            reject(new Error("broken"));
          };
        });
      }
      events.push(`done ${path}`);
      return Promise.resolve();
    });

    const first = openRequestedProject(backend, open);
    const second = openRequestedProject(backend, open);
    await vi.waitFor(() => expect(events).toEqual(["start a"]));
    release();
    await expect(first).rejects.toThrow("broken");
    await expect(second).resolves.toBe(true);
    expect(events).toEqual(["start a", "fail a", "start b", "done b"]);
  });
});
