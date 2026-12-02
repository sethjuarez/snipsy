import { AlertTriangle, ArrowDown, ArrowUp, Copy, History, Pencil, Play, Plus, Rocket, Trash2, Workflow, X } from "lucide-react";
import { useState } from "react";
import EmptyState from "./EmptyState";
import type { Script } from "../types";
import { displayHotkey, hotkeyProblem, type HotkeyOwner } from "../utils/hotkeys";
import { matchesQuery } from "../utils/search";
import { contributionSearchText } from "../utils/automationContributions";
import { moveId, toggleId } from "../utils/automationRuns";
import ListFilter, { NoMatches } from "./ui/ListFilter";
import Button from "./ui/Button";
import Kbd from "./ui/Kbd";
import ListRow from "./ui/ListRow";
import StatusBadge from "./ui/StatusBadge";
import type { MenuItem } from "./ui/Menu";

interface ScriptListProps {
  automations: Script[];
  onEdit: (script: Script) => void;
  onDelete: (id: string) => void;
  onRun?: (scriptId: string) => void;
  onDuplicate?: (script: Script) => void;
  onAdd?: () => void;
  runningScriptId?: string | null;
  runHistory?: AutomationRunHistoryItem[];
  hotkeyOwners?: HotkeyOwner[];
  /** Ordered automations the Prepare button runs. */
  prepareIds?: string[];
  onPrepareChange?: (ids: string[]) => void;
  lastPrepareAt?: string | null;
}

export interface AutomationRunHistoryItem {
  scriptId: string;
  title: string;
  status: "success" | "error" | "cancelled";
  message: string;
  completedAt: string;
}

function ScriptList({ automations, onEdit, onDelete, onRun, onDuplicate, onAdd, runningScriptId, runHistory = [], hotkeyOwners, prepareIds = [], onPrepareChange, lastPrepareAt }: ScriptListProps) {
  const [query, setQuery] = useState("");
  if (automations.length === 0) {
    return (
      <EmptyState
        icon={Workflow}
        title="No automations yet"
        description="Automations run a sequence of actions, like opening the sites your demo needs."
        action={onAdd ? { label: "Add automation", icon: <Plus size={12} />, onClick: onAdd, testId: "empty-add-automation" } : undefined}
        tip="Tip: run an automation before you present to set up every browser tab."
        data-testid="automation-empty-state"
      />
    );
  }

  const visible = query.trim()
    ? automations.filter((s) => matchesQuery(
      query,
      s.title,
      s.description,
      s.hotkey ? displayHotkey(s.hotkey) : undefined,
      ...(s.contributionGroups ?? []).flatMap((group) => [group.title, ...group.contributions.flatMap(contributionSearchText)]),
    ))
    : automations;

  return (
    <>
    {onPrepareChange && (
      <PreparePanel automations={automations} prepareIds={prepareIds} onChange={onPrepareChange} lastPrepareAt={lastPrepareAt ?? null} />
    )}
    <ListFilter value={query} onChange={setQuery} label="automations" total={automations.length} shown={visible.length} />
    {visible.length === 0 && <NoMatches query={query} onClear={() => setQuery("")} />}
    <div className="space-y-2" data-testid="automation-list">
      {visible.map((script) => (
        <AutomationRow
          key={script.id}
          script={script}
          onEdit={onEdit}
          onDelete={onDelete}
          onRun={onRun}
          onDuplicate={onDuplicate}
          running={runningScriptId === script.id}
          lastRun={runHistory.find((item) => item.scriptId === script.id)}
          hotkeyOwners={hotkeyOwners}
          prepareIndex={prepareIds.indexOf(script.id)}
          onPrepareToggle={onPrepareChange ? (include) => onPrepareChange(toggleId(prepareIds, script.id, include)) : undefined}
        />
      ))}
    </div>
    </>
  );
}

function AutomationRow({
  script,
  onEdit,
  onDelete,
  onRun,
  onDuplicate,
  running,
  lastRun,
  hotkeyOwners,
  prepareIndex,
  onPrepareToggle,
}: {
  script: Script;
  onEdit: (script: Script) => void;
  onDelete: (id: string) => void;
  onRun?: (scriptId: string) => void;
  onDuplicate?: (script: Script) => void;
  running: boolean;
  lastRun?: AutomationRunHistoryItem;
  hotkeyOwners?: HotkeyOwner[];
  prepareIndex: number;
  onPrepareToggle?: (include: boolean) => void;
}) {
  const actionCount = script.contributionGroups?.reduce((sum, group) => sum + group.contributions.length, 0) ?? 0;
  const problem = hotkeyOwners ? hotkeyProblem(script.hotkey, hotkeyOwners, script.id, true) : null;
  const menuItems: MenuItem[] = [
    ...(onRun ? [{ id: "run", label: "Run now", icon: <Play size={12} />, onSelect: () => onRun(script.id), disabled: running }] : []),
    { id: "edit", label: "Edit", icon: <Pencil size={12} />, onSelect: () => onEdit(script) },
    ...(onDuplicate ? [{ id: "duplicate", label: "Duplicate", icon: <Copy size={12} />, onSelect: () => onDuplicate(script) }] : []),
    { id: "delete", label: "Delete", icon: <Trash2 size={12} />, onSelect: () => onDelete(script.id), danger: true, separated: true },
  ];

  return (
    <ListRow
      menuItems={menuItems}
      menuLabel={`More actions for ${script.title}`}
      data-testid={`automation-${script.id}`}
      actions={
        <>
          {onPrepareToggle && (
            <label className="inline-flex items-center gap-1 text-sm px-1" style={{ color: "var(--color-text-secondary)" }} title="Run this automation when you press Prepare">
              <input
                type="checkbox"
                checked={prepareIndex >= 0}
                onChange={(e) => onPrepareToggle(e.target.checked)}
                aria-label={`Include ${script.title} in Prepare`}
                data-testid={`automation-prepare-${script.id}`}
              />
              Include in Prepare
            </label>
          )}
          {onRun && (
            <Button
              tone="success"
              icon={<Play size={12} />}
              onClick={() => onRun(script.id)}
              disabled={running}
              style={{ cursor: running ? "progress" : "pointer" }}
              aria-label={`${running ? "Running" : "Run"} ${script.title}`}
              data-testid={`automation-run-${script.id}`}
            >
              {running ? "Running..." : "Run"}
            </Button>
          )}
          <Button tone="ghost" icon={<Pencil size={12} />} onClick={() => onEdit(script)} aria-label={`Edit ${script.title}`} data-testid={`automation-edit-${script.id}`}>
            Edit
          </Button>
          <Button tone="danger" icon={<Trash2 size={12} />} onClick={() => onDelete(script.id)} aria-label={`Delete ${script.title}`} data-testid={`automation-delete-${script.id}`}>
            Delete
          </Button>
        </>
      }
    >
      <div className="flex items-center gap-3 min-w-0">
        <h3 className="font-medium truncate text-md" style={{ color: "var(--color-text)" }}>
          {script.title}
        </h3>
        {script.hotkey && <Kbd hotkey={script.hotkey} />}
        <StatusBadge tone={actionCount > 0 ? "accent" : "warning"} data-testid={`automation-count-${script.id}`}>
          {actionCount === 0 ? "No actions" : `${actionCount} action${actionCount === 1 ? "" : "s"}`}
        </StatusBadge>
        {prepareIndex >= 0 && (
          <StatusBadge tone="accent" icon={<Rocket size={10} />} data-testid={`automation-prepare-order-${script.id}`}>
            Prepare #{prepareIndex + 1}
          </StatusBadge>
        )}
        {problem && (
          <StatusBadge tone={problem.tone} icon={<AlertTriangle size={10} />} title={problem.detail} data-testid={`automation-status-${script.id}`}>
            {problem.label}
          </StatusBadge>
        )}
        {lastRun?.status === "error" && (
          <StatusBadge tone="danger" icon={<AlertTriangle size={10} />} title={lastRun.message} data-testid={`automation-failed-${script.id}`}>
            Last run failed
          </StatusBadge>
        )}
      </div>
      {script.description && (
        <p className="text-base mt-0.5 truncate" style={{ color: "var(--color-text-secondary)" }}>
          {script.description}
        </p>
      )}
      {lastRun && (
        <p className="flex items-center gap-1 text-sm mt-1" style={{ color: lastRun.status === "success" ? "var(--color-success)" : lastRun.status === "cancelled" ? "var(--color-warning, #f59e0b)" : "var(--color-danger)" }} data-testid={`automation-last-run-${script.id}`}>
          <History size={11} />
          Last run {new Date(lastRun.completedAt).toLocaleTimeString()}: {lastRun.message}
        </p>
      )}
    </ListRow>
  );
}

function PreparePanel({ automations, prepareIds, onChange, lastPrepareAt }: {
  automations: Script[];
  prepareIds: string[];
  onChange: (ids: string[]) => void;
  lastPrepareAt: string | null;
}) {
  return (
    <section
      className="mb-3 p-3 rounded"
      style={{ backgroundColor: "var(--color-surface-alt)", border: "1px solid var(--color-border)" }}
      aria-labelledby="prepare-panel-title"
      data-testid="prepare-panel"
    >
      <div className="flex items-center gap-2 mb-1">
        <Rocket size={14} style={{ color: "var(--color-accent)" }} aria-hidden="true" />
        <h3 id="prepare-panel-title" className="font-medium text-md" style={{ color: "var(--color-text)" }}>Prepare</h3>
        {lastPrepareAt && (
          <span className="text-sm" style={{ color: "var(--color-text-secondary)" }} data-testid="prepare-last-completed">
            Setup last completed {new Date(lastPrepareAt).toLocaleString()}
          </span>
        )}
      </div>
      {prepareIds.length === 0 ? (
        <p className="text-sm" style={{ color: "var(--color-text-secondary)" }} data-testid="prepare-empty">
          Turn on Include in Prepare for the automations that set up your demo. Prepare runs them in order from the title bar; Start never runs them.
        </p>
      ) : (
        <ol className="flex flex-col gap-1" data-testid="prepare-list">
          {prepareIds.map((id, index) => {
            const title = automations.find((script) => script.id === id)?.title ?? id;
            return (
              <li key={id} className="flex items-center gap-2 text-base" style={{ color: "var(--color-text)" }} data-testid={`prepare-item-${index}`}>
                <span className="font-mono tabular-nums text-sm w-5" style={{ color: "var(--color-text-secondary)" }} aria-hidden="true">{index + 1}</span>
                <span className="flex-1 truncate">{title}</span>
                <button type="button" className="p-1 rounded disabled:opacity-30" style={{ color: "var(--color-text-secondary)" }} disabled={index === 0} onClick={() => onChange(moveId(prepareIds, id, -1))} aria-label={`Move ${title} earlier in Prepare`} data-testid={`prepare-up-${index}`}>
                  <ArrowUp size={14} />
                </button>
                <button type="button" className="p-1 rounded disabled:opacity-30" style={{ color: "var(--color-text-secondary)" }} disabled={index === prepareIds.length - 1} onClick={() => onChange(moveId(prepareIds, id, 1))} aria-label={`Move ${title} later in Prepare`} data-testid={`prepare-down-${index}`}>
                  <ArrowDown size={14} />
                </button>
                <button type="button" className="p-1 rounded" style={{ color: "var(--color-danger)" }} onClick={() => onChange(toggleId(prepareIds, id, false))} aria-label={`Remove ${title} from Prepare`} data-testid={`prepare-remove-${index}`}>
                  <X size={14} />
                </button>
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}

export default ScriptList;
