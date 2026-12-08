import type { RunResult, RunStepResult } from "../types";

export interface RunToast {
  title: string;
  detail: string;
  tone: "success" | "error" | "warning" | "info";
}

/** Never reports a cancelled or failed run as completed. */
export function runResultToast(result: RunResult): RunToast {
  switch (result.status) {
    case "succeeded":
      return { title: "Automation completed", detail: result.message, tone: "success" };
    case "failed":
      return { title: "Automation failed", detail: result.message, tone: "error" };
    case "cancelled":
      return { title: "Automation cancelled", detail: result.message, tone: "warning" };
    case "reviewRequired":
      return { title: "Review required", detail: result.message.replace(/^Review required:\s*/, ""), tone: "warning" };
  }
}

export function failedStep(result: RunResult): RunStepResult | undefined {
  return result.steps.find((step) => step.status === "failed");
}
