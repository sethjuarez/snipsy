export interface Project {
  name: string;
  description: string;
  /** Values for `{{var:name}}` tokens. */
  variables?: ProjectVariable[];
  /** Token grammar version the project was written for. */
  tokenGrammar?: number;
  /** Automations the Prepare button runs, in order. */
  prepareAutomationIds?: string[];
}

export interface ProjectVariable {
  name: string;
  value: string;
  description?: string;
}

/** App-wide settings stored by the backend in the app data folder. */
export interface AppSettings {
  /** Put back what was on the clipboard after Snipsy pastes through it. */
  restoreClipboard: boolean;
  /** Wait after the last paste before restoring, for slow targets. */
  clipboardRestoreDelayMs: number;
}

export type DeliveryMethod = "fast-type" | "paste";

export type StreamDeckIcon =
  | {
      kind: "preset";
      value: "text" | "code" | "terminal" | "play" | "rocket";
      background?: string;
      foreground?: string;
    }
  | {
      kind: "emoji";
      value: string;
      background?: string;
      foreground?: string;
    }
  | {
      kind: "generated";
      background?: string;
      foreground?: string;
    }
  | {
      kind: "image";
      value: string;
      background?: string;
    };

export interface TextSnippet {
  id: string;
  title: string;
  description: string;
  text: string;
  hotkey: string;
  delivery: DeliveryMethod;
  typeDelay?: number;
  /** Fast-type only: percent chance each letter (A–Z) or digit is mistyped, then fixed. */
  typoChance?: number;
  /** Fast-type only: percent of random variation in key timing. */
  typeVariation?: number;
  /** Fast-type only: type line breaks as Shift+Enter so chat apps add a line instead of sending. */
  shiftEnter?: boolean;
  /** Type the text exactly as written; `{{...}}` tokens are not resolved. */
  raw?: boolean;
  streamDeckIcon?: StreamDeckIcon;
}

export interface TransitionAction {
  triggerAt: string;
  action: string;
  x?: number;
  y?: number;
}

export interface PauseSpotlight {
  regions: PauseSpotlightRegion[];
  showLabel?: boolean;
  style?: PauseSpotlightStyle;
}

export type PauseSpotlightRegion = RectanglePauseSpotlightRegion;

export interface RectanglePauseSpotlightRegion {
  type: "rectangle";
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface PauseSpotlightStyle {
  blur?: number;
  dimOpacity?: number;
  borderColor?: string;
  borderWidth?: number;
  glow?: boolean;
}

export interface PauseStop {
  time: number;
  label?: string;
  spotlight?: PauseSpotlight;
  zoom?: PauseZoom;
}

/** ZoomIt-style zoom: anchor point (percent of the video frame, stays fixed on screen) and magnification. */
export interface PauseZoom {
  x: number;
  y: number;
  scale: number;
  durationMs?: number;
}

export interface MonitorInfo {
  name: string;
  width: number;
  height: number;
  x: number;
  y: number;
  scaleFactor: number;
}

export type EndBehavior = "close" | "freeze";

export interface VideoSnippet {
  id: string;
  title: string;
  description: string;
  videoFile: string;
  startTime: number;
  endTime: number;
  hotkey: string;
  speed: number;
  targetMonitor?: string;
  endBehavior?: EndBehavior;
  hideCursor?: boolean;
  backgroundColor?: string;
  clickToPlay?: boolean;
  muted?: boolean;
  pauseStops?: PauseStop[];
  transitionActions?: TransitionAction[];
  streamDeckIcon?: StreamDeckIcon;
}

export interface Script {
  id: string;
  title: string;
  description: string;
  hotkey?: string;
  contributionGroups?: AutomationContributionGroup[];
  streamDeckIcon?: StreamDeckIcon;
}

export interface AutomationContributionGroup {
  id: string;
  title: string;
  contributions: AutomationContribution[];
}

export type AutomationContribution =
  | OpenSiteContribution
  | LaunchAppContribution
  | WaitForContribution;

export type AutomationContributionKind = AutomationContribution["kind"];

export interface OpenSiteContribution {
  id: string;
  kind: "openSite";
  title?: string;
  url: string;
}

/** Starts a program with an argument list; never goes through a shell. */
export interface LaunchAppContribution {
  id: string;
  kind: "launchApp";
  title?: string;
  /** Absolute, or relative to the project folder; a bare name is looked up on PATH. */
  path: string;
  /** One entry per argument, passed as-is. */
  args?: string[];
  /** Absolute or project-relative; defaults to the project folder. */
  workingDir?: string;
  /** Skip the launch when this executable is already running (arguments aren't compared). */
  skipIfRunning?: boolean;
}

/** Waits until a URL answers 2xx or a TCP port accepts connections. */
export interface WaitForContribution {
  id: string;
  kind: "waitFor";
  title?: string;
  target: "url" | "port";
  url?: string;
  /** Defaults to localhost. */
  host?: string;
  port?: number;
  /** Defaults to 30 seconds. */
  timeoutMs?: number;
}

export type RunKind = "automation" | "prepare";
export type RunSource = "app" | "hotkey" | "streamDeck";
export type RunStatus = "succeeded" | "failed" | "cancelled" | "reviewRequired";
export type StepStatus =
  | "pending"
  | "running"
  | "succeeded"
  | "skipped"
  | "failed"
  | "cancelled";

export interface RunStepResult {
  automationId: string;
  automationTitle: string;
  label: string;
  kind: AutomationContributionKind;
  status: StepStatus;
  detail?: string;
}

/** A program a run will launch, exactly as it will start. */
export interface ReviewLaunch {
  automationTitle: string;
  label: string;
  program: string;
  args: string[];
  workingDir: string;
  skipIfRunning: boolean;
}

export interface ReviewRequest {
  reviewId: string;
  kind: RunKind;
  title: string;
  launches: ReviewLaunch[];
}

export interface RunResult {
  runId?: string;
  kind: RunKind;
  title: string;
  source: RunSource;
  status: RunStatus;
  message: string;
  steps: RunStepResult[];
  review?: ReviewRequest;
}

export interface RunProgress {
  runId: string;
  kind: RunKind;
  title: string;
  stepIndex: number;
  stepCount: number;
  automationIndex: number;
  automationCount: number;
  step: RunStepResult;
}

export interface ImportedVideo {
  name: string;
  relativePath: string;
  absolutePath: string;
  thumbnailPath: string | null;
}

/** An image in the project's `images/` folder; text snippets embed it as `{{image:<key>}}`. */
export interface ProjectImage {
  /** File name inside `images/`, e.g. `logo.png`. */
  key: string;
  absolutePath: string;
  width: number;
  height: number;
  bytes: number;
}

/** Result of exporting or importing a project archive. */
export interface ArchiveSummary {
  path: string;
  fileCount: number;
}

export interface ProjectData {
  project: Project;
  textSnippets: TextSnippet[];
  videoSnippets: VideoSnippet[];
}

export interface StreamDeckButton {
  id: string;
  title: string;
  snippetType: "text" | "video" | "automation";
  hotkey: string;
  iconDataUrl: string;
}

