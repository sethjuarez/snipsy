import { useCallback, useEffect, useRef, useState } from "react";
import { getBackend } from "../services";
import type { ActiveRunStatus, ReviewRequest, RunProgress, RunResult, Script } from "../types";
import { runResultToast } from "../utils/automationRuns";

export interface ActiveRun {
  title: string;
  scriptId?: string;
  progress?: RunProgress;
}

interface Options {
  projectPath: string | null;
  automations: Script[];
  showToast: (title: string, detail?: string, tone?: "success" | "error" | "warning" | "info") => void;
  /** Called with every automation result started from the app. */
  onAutomationResult?: (scriptId: string, result: RunResult | Error) => void;
}

/** Runs automations from the app, and follows runs started by hotkeys or Stream Deck. */
export function useAutomationRuns({ projectPath, automations, showToast, onAutomationResult }: Options) {
  const backend = getBackend();
  const [appRun, setAppRun] = useState<ActiveRun | null>(null);
  const [liveProgress, setLiveProgress] = useState<RunProgress | null>(null);
  // A run already going when the app mounted (e.g. after a reload), until its first event.
  const [existingRun, setExistingRun] = useState<ActiveRunStatus | null>(null);
  const [review, setReview] = useState<{ request: ReviewRequest; scriptId?: string } | null>(null);
  const appRunIds = useRef(new Set<string>());

  useEffect(() => {
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    const keep = (unlisten: () => void) => (disposed ? unlisten() : unlisteners.push(unlisten));
    const finishedRunIds = new Set<string>();
    let sawProgress = false;
    const progressReady = backend.onAutomationProgress((progress) => {
      sawProgress = true;
      setExistingRun(null);
      setLiveProgress(progress);
    }).then(keep);
    const finishedReady = backend.onAutomationFinished((result) => {
      if (result.runId) finishedRunIds.add(result.runId);
      setLiveProgress((current) => (current && current.runId === result.runId ? null : current));
      setExistingRun((current) => (current && current.runId === result.runId ? null : current));
      // App runs report through their own call; only surface hotkey and Stream Deck outcomes here.
      if (result.source === "app" || (result.runId && appRunIds.current.has(result.runId))) return;
      const toast = runResultToast(result);
      const detail = result.status === "reviewRequired"
        ? `${result.message} Run it once from Snipsy to review the programs it launches.`
        : toast.detail;
      showToast(toast.title, detail, toast.tone);
    }).then(keep);
    // Subscribe first so a run that ends while we ask isn't shown forever.
    void Promise.all([progressReady, finishedReady])
      .then(() => backend.getAutomationRunStatus())
      .then((status) => {
        if (!disposed && status && !sawProgress && !finishedRunIds.has(status.runId)) setExistingRun(status);
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, [backend, showToast]);

  const handleResult = useCallback((result: RunResult, scriptId?: string) => {
    if (result.runId) appRunIds.current.add(result.runId);
    if (result.status === "reviewRequired" && result.review) {
      setReview({ request: result.review, scriptId });
      return;
    }
    const toast = runResultToast(result);
    showToast(toast.title, toast.detail, toast.tone);
    if (scriptId) onAutomationResult?.(scriptId, result);
  }, [onAutomationResult, showToast]);

  const track = useCallback(async (run: ActiveRun, call: () => Promise<RunResult>) => {
    setAppRun(run);
    try {
      handleResult(await call(), run.scriptId);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      showToast("Automation failed", message, "error");
      if (run.scriptId) onAutomationResult?.(run.scriptId, new Error(message));
    } finally {
      setAppRun(null);
    }
  }, [handleResult, onAutomationResult, showToast]);

  const startAutomation = useCallback((scriptId: string) => {
    if (!projectPath) return Promise.resolve();
    const title = automations.find((script) => script.id === scriptId)?.title ?? "Automation";
    return track({ title, scriptId }, () => backend.runAutomation(projectPath, scriptId));
  }, [automations, backend, projectPath, track]);

  const approveReview = useCallback((remember: boolean) => {
    const pending = review;
    if (!pending) return Promise.resolve();
    setReview(null);
    return track(
      { title: pending.request.title, scriptId: pending.scriptId },
      () => backend.approveAutomationReview(pending.request.reviewId, remember),
    );
  }, [backend, review, track]);

  const dismissReview = useCallback(() => {
    const pending = review;
    setReview(null);
    if (pending) void backend.dismissAutomationReview(pending.request.reviewId).catch(() => {});
  }, [backend, review]);

  const cancelRun = useCallback(() => {
    void backend.cancelAutomationRun().catch((error) => showToast("Couldn't cancel", String(error), "error"));
  }, [backend, showToast]);

  const activeRun: ActiveRun | null = appRun
    ? { ...appRun, progress: liveProgress ?? undefined }
    : liveProgress
      ? { title: liveProgress.title, progress: liveProgress }
      : existingRun
        ? { title: existingRun.title }
        : null;

  return {
    activeRun,
    running: activeRun !== null,
    review: review?.request ?? null,
    startAutomation,
    approveReview,
    dismissReview,
    cancelRun,
  };
}
