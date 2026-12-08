import { describe, expect, it } from "vitest";
import { MockBackendService } from "./mockBackendService";
import type { Script } from "../types";

const launcher: Script = {
  id: "launcher",
  title: "Start tools",
  contributionGroups: [{
    id: "g1",
    title: "Tools",
    contributions: [
      { id: "c1", kind: "launchApp", title: "", path: "notepad", args: ["notes.txt"] },
      { id: "c2", kind: "waitFor", title: "", target: "port", port: 3000 },
    ],
  }],
} as Script;

const site: Script = {
  id: "site",
  title: "Docs",
  contributionGroups: [{ id: "g2", title: "Open", contributions: [{ id: "c3", kind: "openSite", title: "", url: "https://docs.test" }] }],
} as Script;

async function backendWith(...scripts: Script[]) {
  const backend = new MockBackendService();
  await backend.openProject("/p");
  for (const script of scripts) await backend.saveAutomation("/p", script);
  return backend;
}

describe("MockBackendService automation runs", () => {
  it("asks for review before launching, and Run once does not remember trust", async () => {
    const backend = await backendWith(launcher);
    const first = await backend.runAutomation("/p", "launcher");
    expect(first.status).toBe("reviewRequired");
    expect(first.steps).toEqual([]);
    expect(first.review?.launches).toEqual([
      expect.objectContaining({ program: "notepad", args: ["notes.txt"], skipIfRunning: false }),
    ]);

    const ran = await backend.approveAutomationReview(first.review!.reviewId, false);
    expect(ran.status).toBe("succeeded");
    expect(ran.steps.map((step) => step.kind)).toEqual(["launchApp", "waitFor"]);
    expect((await backend.runAutomation("/p", "launcher")).status).toBe("reviewRequired");
  });

  it("skips review after Trust on this machine until the launch changes", async () => {
    const backend = await backendWith(launcher);
    const review = (await backend.runAutomation("/p", "launcher")).review!;
    await backend.approveAutomationReview(review.reviewId, true);
    expect((await backend.runAutomation("/p", "launcher")).status).toBe("succeeded");

    const changed = structuredClone(launcher);
    (changed.contributionGroups![0].contributions[0] as { args: string[] }).args = ["other.txt"];
    await backend.saveAutomation("/p", changed);
    expect((await backend.runAutomation("/p", "launcher")).status).toBe("reviewRequired");
  });

  it("rejects stale or dismissed reviews", async () => {
    const backend = await backendWith(launcher);
    const review = (await backend.runAutomation("/p", "launcher")).review!;
    await backend.dismissAutomationReview(review.reviewId);
    await expect(backend.approveAutomationReview(review.reviewId, true)).rejects.toThrow(/expired/);
  });

  it("reports progress for each step and the finished result", async () => {
    const backend = await backendWith(site);
    const progress: string[] = [];
    const finished: string[] = [];
    await backend.onAutomationProgress((event) => progress.push(event.step.label));
    await backend.onAutomationFinished((result) => finished.push(result.status));
    const result = await backend.runAutomation("/p", "site");
    expect(result).toMatchObject({ title: "Docs", status: "succeeded" });
    expect(progress).toEqual(["https://docs.test"]);
    expect(finished).toEqual(["succeeded"]);
  });
});
