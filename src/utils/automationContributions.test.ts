import { describe, expect, it } from "vitest";
import type { AutomationContribution } from "../types";
import {
  contributionLabel,
  contributionProblem,
  contributionTextFields,
  newContribution,
  normalizeContribution,
  textToArgs,
  argsToText,
  timeoutMsFromSeconds,
  timeoutSeconds,
} from "./automationContributions";

describe("automation contributions", () => {
  it("falls back to the same labels as the backend", () => {
    expect(contributionLabel({ id: "1", kind: "launchApp", title: " ", path: "C:\\Tools\\app.exe" })).toBe("Launch app.exe");
    expect(contributionLabel({ id: "2", kind: "waitFor", title: "", target: "url", url: " http://localhost:3000 " })).toBe("Wait for http://localhost:3000");
    expect(contributionLabel({ id: "3", kind: "waitFor", title: "", target: "port", port: 5432 })).toBe("Wait for port localhost:5432");
    expect(contributionLabel({ id: "4", kind: "openSite", title: "Docs", url: "https://x.test" })).toBe("Docs");
  });

  it("exposes every token-accepting field", () => {
    const launch: AutomationContribution = { id: "1", kind: "launchApp", title: "T", path: "{{app}}", args: ["--a", "{{b}}"], workingDir: "{{dir}}" };
    expect(contributionTextFields(launch)).toEqual([
      ["Title", "T"], ["Program", "{{app}}"], ["Argument 1", "--a"], ["Argument 2", "{{b}}"], ["Working folder", "{{dir}}"],
    ]);
    expect(contributionTextFields({ id: "2", kind: "waitFor", title: "", target: "port", host: "{{h}}", port: 1 })).toEqual([["Title", ""], ["Host", "{{h}}"]]);
  });

  it("keeps one argument per line, including arguments with spaces", () => {
    expect(textToArgs(argsToText(["--name", "two words"]))).toEqual(["--name", "two words"]);
    expect(textToArgs("a\r\nb")).toEqual(["a", "b"]);
  });

  it("clamps timeouts to what the backend enforces", () => {
    expect(timeoutSeconds({})).toBe(30);
    expect(timeoutMsFromSeconds(0)).toBe(1000);
    expect(timeoutMsFromSeconds(9999)).toBe(600_000);
    expect(timeoutMsFromSeconds(Number.NaN)).toBe(30_000);
  });

  it("drops editor-only state on save", () => {
    expect(normalizeContribution({ id: "1", kind: "launchApp", title: "", path: "app", args: ["--x", "", " "], workingDir: " ", skipIfRunning: false }))
      .toEqual({ id: "1", kind: "launchApp", title: "", path: "app", args: ["--x"] });
    // Blank arguments between others keep their place.
    expect(normalizeContribution({ id: "1", kind: "launchApp", title: "", path: "app", args: ["--value", "", "end"] }))
      .toEqual({ id: "1", kind: "launchApp", title: "", path: "app", args: ["--value", "", "end"] });
    expect(normalizeContribution({ id: "2", kind: "waitFor", title: "", target: "port", url: "http://old", host: "", port: 80, timeoutMs: 30_000 }))
      .toEqual({ id: "2", kind: "waitFor", title: "", target: "port", port: 80 });
    expect(normalizeContribution({ id: "3", kind: "waitFor", title: "", target: "url", url: "http://a", host: "h", port: 1, timeoutMs: 5000 }))
      .toEqual({ id: "3", kind: "waitFor", title: "", target: "url", url: "http://a", timeoutMs: 5000 });
  });

  it("flags shapes the backend rejects", () => {
    expect(contributionProblem(newContribution("launchApp"))).toMatch(/program/);
    expect(contributionProblem({ id: "1", kind: "waitFor", title: "", target: "url", url: "ftp://x" })).toMatch(/http/);
    expect(contributionProblem({ id: "2", kind: "waitFor", title: "", target: "port", port: 70000 })).toMatch(/port/);
    expect(contributionProblem({ id: "3", kind: "waitFor", title: "", target: "port", port: 8080 })).toBeNull();
    expect(contributionProblem(newContribution("waitFor"))).toBeNull();
  });
});
