import type { ReviewRequest } from "../types";
import Dialog from "./ui/Dialog";
import Button from "./ui/Button";

interface AutomationReviewDialogProps {
  review: ReviewRequest;
  onRunOnce: () => void;
  onTrust: () => void;
  onCancel: () => void;
}

/** Shows exactly what a run will launch before Snipsy starts any program. */
function AutomationReviewDialog({ review, onRunOnce, onTrust, onCancel }: AutomationReviewDialogProps) {
  return (
    <Dialog title={`Review programs: ${review.title}`} onClose={onCancel} width={640} data-testid="automation-review-dialog">
      <div className="px-4 pb-4 flex flex-col gap-3 overflow-y-auto">
        <p className="text-base" style={{ color: "var(--color-text-secondary)" }}>
          {review.kind === "prepare" ? "Prepare" : "This automation"} launches {review.launches.length === 1 ? "this program" : "these programs"} on this computer.
          Only continue if you trust this project.
        </p>
        <ol className="flex flex-col gap-2" data-testid="automation-review-launches">
          {review.launches.map((launch, index) => (
            <li
              key={index}
              className="rounded p-3 text-sm"
              style={{ backgroundColor: "var(--color-surface-inset)", border: "1px solid var(--color-border-subtle)", color: "var(--color-text)" }}
              data-testid={`automation-review-launch-${index}`}
            >
              <div className="font-medium">{launch.automationTitle} → {launch.label}</div>
              <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 mt-1">
                <dt style={{ color: "var(--color-text-secondary)" }}>Program</dt>
                <dd className="font-mono break-all">{launch.program}</dd>
                <dt style={{ color: "var(--color-text-secondary)" }}>Arguments</dt>
                <dd className="font-mono break-all">
                  {launch.args.length === 0 ? <span style={{ color: "var(--color-text-secondary)" }}>None</span> : (
                    <ol className="list-decimal pl-4">
                      {launch.args.map((arg, argIndex) => <li key={argIndex}>{arg === "" ? "(empty)" : arg}</li>)}
                    </ol>
                  )}
                </dd>
                <dt style={{ color: "var(--color-text-secondary)" }}>Working folder</dt>
                <dd className="font-mono break-all">{launch.workingDir}</dd>
                {launch.skipIfRunning && (
                  <>
                    <dt style={{ color: "var(--color-text-secondary)" }}>If running</dt>
                    <dd>Skipped when this program is already running</dd>
                  </>
                )}
              </dl>
            </li>
          ))}
        </ol>
        <p className="text-sm" style={{ color: "var(--color-text-secondary)" }}>
          Snipsy doesn't check what these arguments do. Trusting remembers this exact list on this computer; any change asks again.
        </p>
        <div className="flex justify-end gap-2">
          <Button tone="secondary" onClick={onCancel} data-testid="automation-review-cancel">Cancel</Button>
          <Button tone="secondary" onClick={onRunOnce} data-testid="automation-review-run-once">Run once</Button>
          <Button tone="primary" onClick={onTrust} data-testid="automation-review-trust">Trust on this machine</Button>
        </div>
      </div>
    </Dialog>
  );
}

export default AutomationReviewDialog;
