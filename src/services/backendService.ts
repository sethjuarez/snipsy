import type {
  AppSettings,
  ArchiveSummary,
  Project,
  ProjectData,
  ProjectVariable,
  ImportedVideo,
  MonitorInfo,
  PauseStop,
  ProjectImage,
  RunProgress,
  RunResult,
  Script,
  StreamDeckButton,
  TextSnippet,
  TransitionAction,
  VideoSnippet,
} from "../types";

export interface SnippetHotkey {
  id: string;
  hotkey: string;
  snippetType: string;
  // Text snippet fields
  text?: string;
  delivery?: string;
  typeDelay?: number;
  typoChance?: number;
  typeVariation?: number;
  shiftEnter?: boolean;
  raw?: boolean;
  // Video snippet fields
  projectPath?: string;
  videoFile?: string;
  startTime?: number;
  endTime?: number;
  speed?: number;
  transitionActions?: TransitionAction[];
  targetMonitor?: string;
  endBehavior?: string;
  hideCursor?: boolean;
  backgroundColor?: string;
  clickToPlay?: boolean;
  muted?: boolean;
  pauseStops?: PauseStop[];
  scriptId?: string;
}

/** A hotkey demo mode could not arm. For duplicates, `detail` is the snippet id that kept the combo. */
export interface DemoModeOptions {
  /** Prevent sleep and Away status while live. */
  keepAwake?: boolean;
}

export interface HotkeyIssue {
  snippetId: string;
  hotkey: string;
  kind: "duplicate" | "failed";
  detail: string;
}

export interface BackendService {
  createProject(
    path: string,
    name: string,
    description: string,
  ): Promise<ProjectData>;
  openProject(path: string): Promise<ProjectData>;
  /** Rename the project or change its description; returns the saved values. */
  saveProject(path: string, name: string, description: string): Promise<Project>;
  /** Replace the project's `{{var:name}}` values; returns the saved project. */
  saveProjectVariables(path: string, variables: ProjectVariable[]): Promise<Project>;
  getAppSettings(): Promise<AppSettings>;
  /** Save app-wide settings; returns them as stored (delays are clamped). */
  setAppSettings(settings: AppSettings): Promise<AppSettings>;
  /** Zip the project folder (videos included) into a single archive. */
  exportProject(projectPath: string, archivePath: string): Promise<ArchiveSummary>;
  /** Unzip a project archive into an empty folder. */
  importProject(archivePath: string, destinationPath: string): Promise<ArchiveSummary>;
  /** Ask where to save a project archive; null when cancelled. */
  selectArchiveSavePath(defaultName: string): Promise<string | null>;
  saveTextSnippets(path: string, snippets: TextSnippet[]): Promise<void>;
  saveVideoSnippets(path: string, snippets: VideoSnippet[]): Promise<void>;
  enterDemoMode(hotkeys: SnippetHotkey[], options?: DemoModeOptions): Promise<HotkeyIssue[]>;
  exitDemoMode(): Promise<void>;
  isDemoMode(): Promise<boolean>;
  deliverText(
    text: string,
    method: string,
    typeDelay?: number,
    typoChance?: number,
    typeVariation?: number,
    shiftEnter?: boolean,
    /** Needed when the text references `{{image:key}}` images. */
    projectPath?: string,
    /** Type the text literally, without resolving tokens. */
    raw?: boolean,
  ): Promise<void>;
  importVideo(projectPath: string, sourceFilePath: string): Promise<string>;
  getImportedVideos(projectPath: string): Promise<ImportedVideo[]>;
  /** Persist a JPEG thumbnail for an imported video; returns its absolute path. */
  saveVideoThumbnail(
    projectPath: string,
    relativePath: string,
    jpegBase64: string,
  ): Promise<string>;
  /** Copy a PNG or JPEG into the project's `images/` folder; identical images are reused. */
  importImage(projectPath: string, sourceFilePath: string): Promise<ProjectImage>;
  /** Store base64 PNG or JPEG bytes, such as a pasted screenshot, in the project. */
  importImageData(projectPath: string, name: string, dataBase64: string): Promise<ProjectImage>;
  listProjectImages(projectPath: string): Promise<ProjectImage[]>;
  deleteProjectImage(projectPath: string, key: string): Promise<void>;
  /** Ask for a PNG or JPEG file; null when cancelled. */
  selectImageFile(): Promise<string | null>;
  playVideo(
    projectPath: string | null,
    videoFile: string,
    startTime: number,
    endTime: number,
    speed: number,
    transitionActions?: TransitionAction[],
    targetMonitor?: string,
    endBehavior?: string,
    hideCursor?: boolean,
    backgroundColor?: string,
    clickToPlay?: boolean,
    muted?: boolean,
    pauseStops?: PauseStop[],
  ): Promise<void>;
  showPlaybackWindow(): Promise<void>;
  closePlaybackWindow(): Promise<void>;
  saveAutomation(projectPath: string, script: Script): Promise<void>;
  loadAutomations(projectPath: string): Promise<Script[]>;
  deleteAutomation(projectPath: string, id: string): Promise<void>;
  /** Run one automation. Launches that haven't been reviewed come back as `reviewRequired`. */
  runAutomation(projectPath: string, scriptId: string): Promise<RunResult>;
  /** Run the project's Prepare list in order. Refused during a live demo. */
  runPrepare(projectPath: string): Promise<RunResult>;
  /** Run the reviewed plan exactly as shown; `remember` trusts it on this machine. */
  approveAutomationReview(reviewId: string, remember: boolean): Promise<RunResult>;
  dismissAutomationReview(reviewId: string): Promise<void>;
  /** Ask the running automation or Prepare to stop; false when nothing runs. */
  cancelAutomationRun(): Promise<boolean>;
  /** Save which automations Prepare runs, in order; returns the saved project. */
  savePrepareAutomations(projectPath: string, ids: string[]): Promise<Project>;
  /** Step updates for any run, including hotkey and Stream Deck runs. Returns an unsubscribe. */
  onAutomationProgress(handler: (progress: RunProgress) => void): Promise<() => void>;
  onAutomationFinished(handler: (result: RunResult) => void): Promise<() => void>;
  activateDemoTray(): Promise<void>;
  deactivateDemoTray(): Promise<void>;
  isElevated(): Promise<boolean>;
  relaunchAsAdmin(): Promise<void>;
  selectVideoFile(): Promise<string | null>;
  deleteVideo(projectPath: string, relativePath: string): Promise<void>;
  getVideoFps(videoPath: string): Promise<number>;
  listMonitors(): Promise<MonitorInfo[]>;
  captureMonitorPreview(monitorName: string): Promise<string>;
  setStreamDeckActiveProject(projectPath: string | null): Promise<void>;
  listStreamDeckButtons(projectPath: string): Promise<StreamDeckButton[]>;

}
