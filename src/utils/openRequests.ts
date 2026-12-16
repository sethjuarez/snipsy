import type { BackendService } from "../services/backendService";

let queue: Promise<unknown> = Promise.resolve();

/**
 * Opens the project another process asked for (`snipsy-cli open`), if any.
 * Calls run one at a time so a startup check and a forwarded request can't
 * open projects out of order. Resolves true when a project was opened.
 */
export function openRequestedProject(
  backend: Pick<BackendService, "takePendingOpenProject">,
  open: (path: string) => Promise<void>,
): Promise<boolean> {
  const run = queue.then(async () => {
    const path = await backend.takePendingOpenProject();
    if (!path) return false;
    await open(path);
    return true;
  });
  queue = run.catch(() => undefined);
  return run;
}
