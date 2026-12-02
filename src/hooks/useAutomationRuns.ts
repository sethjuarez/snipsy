import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getBackend } from "../services";
import type { ProjectVariable, ReviewRequest, RunKind, RunProgress, RunResult, Script } from "../types";
import { prepareFingerprint, readLastPrepare, recordLastPrepare, runResultToast } from "../utils/automationRuns";

export interface ActiveRun {
  kind: RunKind;
  title: string;
  scriptId?: string;
  progress?: RunProgress;
}

interface Options {
  projectPath: string | null;
  automations: Script[];
  prepareIds: string[];
  variables?: ProjectVariable[];
  showToast: (title: string, detail?: string, tone?: "success" | "error" | "warning" | "info") => void;
  /** Called with every automation (not Prepare) result started from the app. */
  onAutomationResult?: (scriptId: string, result: RunResult | Error) => void;
}

const NO_VARIABLES: ProjectVariable[] = [];

/** Runs automations and Prepare from the app, and follows runs started by hotkeys or Stream Deck. */
export function useAutomationRuns({ projectPath, automations, prepareIds, variables = NO_VARIABLES, showToast, onAutomationResult }: Options) {
  const backend = getBackend();
  const [appRun, setAppRun] = useState<ActiveRun | null>(null);
  const [liveProgress, setLiveProgress] = useState<RunProgress | null>(null);
  const [review, setReview] = useState<{ request: ReviewRequest; scriptId?: string } | null>(null);
  const fingerprint = useMemo(() => prepareFingerprint(prepareIds, automations, variables), [prepareIds, automations, variables]);
  const [lastPrepareAt, setLastPrepareAt] = useState<string | null>(null);
  const appRunIds = useRef(new Set<string>());

  useEffect(() => {
    setLastPrepareAt(projectPath ? readLastPrepare(projectPath, fingerprint) : null);
  }, [projectPath, fingerprint]);

  useEffect(() => {
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    const keep = (unlisten: () => void) => (disposed ? unlisten() : unlisteners.push(unlisten));
    void backend.onAutomationProgress((progress) => setLiveProgress(progress)).then(keep).catch(() => {});
    void backend.onAutomationFinished((result) => {
      setLiveProgress((current) => (current && current.runId === result.runId ? null : current));
      // App runs report through their own call; only surface hotkey and Stream Deck outcomes here.
      if (result.source === "app" || (result.runId && appRunIds.current.has(result.runId))) return;
      const toast = runResultToast(result);
      const detail = result.status === "reviewRequired"
        ? `${result.message} Run it once from Snipsy to review the programs it launches.`
        : toast.detail;
      showToast(toast.title, detail, toast.tone);
    }).then(keep).catch(() => {});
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
    if (result.kind === "prepare" && result.status === "succeeded" && projectPath) {
      const completedAt = new Date().toISOString();
      recordLastPrepare(projectPath, fingerprint, completedAt);
      setLastPrepareAt(completedAt);
    }
    if (scriptId) onAutomationResult?.(scriptId, result);
  }, [fingerprint, onAutomationResult, projectPath, showToast]);

  const track = useCallback(async (run: ActiveRun, call: () => Promise<RunResult>) => {
    setAppRun(run);
    try {
      handleResult(await call(), run.scriptId);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      showToast(`${run.kind === "prepare" ? "Prepare" : "Automation"} failed`, message, "error");
      if (run.scriptId) onAutomationResult?.(run.scriptId, new Error(message));
    } finally {
      setAppRun(null);
    }
  }, [handleResult, onAutomationResult, showToast]);

  const startAutomation = useCallback((scriptId: string) => {
    if (!projectPath) return Promise.resolve();
    const title = automations.find((script) => script.id === scriptId)?.title ?? "Automation";
    return track({ kind: "automation", title, scriptId }, () => backend.runAutomation(projectPath, scriptId));
  }, [automations, backend, projectPath, track]);

  const startPrepare = useCallback(() => {
    if (!projectPath) return Promise.resolve();
    return track({ kind: "prepare", title: "Prepare" }, () => backend.runPrepare(projectPath));
  }, [backend, projectPath, track]);

  const approveReview = useCallback((remember: boolean) => {
    const pending = review;
    if (!pending) return Promise.resolve();
    setReview(null);
    return track(
      { kind: pending.request.kind, title: pending.request.title, scriptId: pending.scriptId },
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
      ? { kind: liveProgress.kind, title: liveProgress.title, progress: liveProgress }
      : null;

  return {
    activeRun,
    running: activeRun !== null,
    review: review?.request ?? null,
    lastPrepareAt,
    startAutomation,
    startPrepare,
    approveReview,
    dismissReview,
    cancelRun,
  };
}
