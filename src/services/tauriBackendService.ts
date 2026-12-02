import { auditaurInvoke as invoke, auditaurListen, untracedInvoke } from "./auditaur";
import type { BackendService, DemoModeOptions, HotkeyIssue, SnippetHotkey } from "./backendService";
import type { AppSettings, ArchiveSummary, Project, ProjectData, ProjectVariable, MonitorInfo, ProjectImage, RunProgress, RunResult, StreamDeckButton, TextSnippet, VideoSnippet } from "../types";

export class TauriBackendService implements BackendService {
  async createProject(
    path: string,
    name: string,
    description: string,
  ): Promise<ProjectData> {
    return invoke<ProjectData>("create_project", { path, name, description });
  }

  async openProject(path: string): Promise<ProjectData> {
    return invoke<ProjectData>("open_project", { path });
  }

  async saveProject(path: string, name: string, description: string): Promise<Project> {
    return invoke<Project>("save_project", { path, name, description });
  }

  async saveProjectVariables(path: string, variables: ProjectVariable[]): Promise<Project> {
    return invoke<Project>("save_project_variables", { path, variables });
  }

  async getAppSettings(): Promise<AppSettings> {
    return invoke<AppSettings>("get_app_settings");
  }

  async setAppSettings(settings: AppSettings): Promise<AppSettings> {
    return invoke<AppSettings>("set_app_settings", { settings });
  }

  async exportProject(projectPath: string, archivePath: string): Promise<ArchiveSummary> {
    return invoke<ArchiveSummary>("export_project", { projectPath, archivePath });
  }

  async importProject(archivePath: string, destinationPath: string): Promise<ArchiveSummary> {
    return invoke<ArchiveSummary>("import_project", { archivePath, destinationPath });
  }

  async selectArchiveSavePath(defaultName: string): Promise<string | null> {
    const { save } = await import("@tauri-apps/plugin-dialog");
    return save({
      title: "Export project",
      defaultPath: defaultName,
      filters: [{ name: "Snipsy project", extensions: ["zip"] }],
    });
  }

  async saveTextSnippets(
    path: string,
    snippets: TextSnippet[],
  ): Promise<void> {
    return invoke("save_text_snippets", { path, snippets });
  }

  async saveVideoSnippets(
    path: string,
    snippets: VideoSnippet[],
  ): Promise<void> {
    return invoke("save_video_snippets", { path, snippets });
  }

  async enterDemoMode(hotkeys: SnippetHotkey[], options?: DemoModeOptions): Promise<HotkeyIssue[]> {
    return invoke("enter_demo_mode", { hotkeys, keepAwake: options?.keepAwake ?? false });
  }

  async exitDemoMode(): Promise<void> {
    return invoke("exit_demo_mode");
  }

  async isDemoMode(): Promise<boolean> {
    return invoke<boolean>("is_demo_mode");
  }

  async deliverText(
    text: string,
    method: string,
    typeDelay?: number,
    typoChance?: number,
    typeVariation?: number,
    shiftEnter?: boolean,
    projectPath?: string,
    raw?: boolean,
  ): Promise<void> {
    return invoke("deliver_text", {
      text,
      method,
      typeDelay,
      typoChance,
      typeVariation,
      shiftEnter,
      projectPath,
      raw,
    });
  }

  async importVideo(
    projectPath: string,
    sourceFilePath: string,
  ): Promise<string> {
    return invoke<string>("import_video", { projectPath, sourceFilePath });
  }

  async getImportedVideos(projectPath: string): Promise<import("../types").ImportedVideo[]> {
    return invoke<import("../types").ImportedVideo[]>("list_imported_videos", { projectPath });
  }

  async saveVideoThumbnail(
    projectPath: string,
    relativePath: string,
    jpegBase64: string,
  ): Promise<string> {
    return invoke<string>("save_video_thumbnail", { projectPath, relativePath, jpegBase64 });
  }

  async importImage(projectPath: string, sourceFilePath: string): Promise<ProjectImage> {
    return invoke<ProjectImage>("import_image", { projectPath, sourceFilePath });
  }

  async importImageData(projectPath: string, name: string, dataBase64: string): Promise<ProjectImage> {
    return untracedInvoke<ProjectImage>("import_image_data", { projectPath, name, dataBase64 });
  }

  async listProjectImages(projectPath: string): Promise<ProjectImage[]> {
    return invoke<ProjectImage[]>("list_project_images", { projectPath });
  }

  async deleteProjectImage(projectPath: string, key: string): Promise<void> {
    return invoke("delete_project_image", { projectPath, key });
  }

  async selectImageFile(): Promise<string | null> {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const result = await open({
      multiple: false,
      filters: [{ name: "Images", extensions: ["png", "jpg", "jpeg"] }],
    });
    if (Array.isArray(result)) return result[0] ?? null;
    return result;
  }

  async playVideo(
    projectPath: string | null,
    videoFile: string,
    startTime: number,
    endTime: number,
    speed: number,
    transitionActions?: import("../types").TransitionAction[],
    targetMonitor?: string,
    endBehavior?: string,
    hideCursor?: boolean,
    backgroundColor?: string,
    clickToPlay?: boolean,
    muted?: boolean,
    pauseStops?: import("../types").PauseStop[],
  ): Promise<void> {
    return invoke("play_video", {
      projectPath: projectPath ?? null,
      videoFile,
      startTime,
      endTime,
      speed,
      transitionActions: transitionActions ?? null,
      targetMonitor: targetMonitor ?? null,
      endBehavior: endBehavior ?? null,
      hideCursor: hideCursor ?? null,
      backgroundColor: backgroundColor ?? null,
      clickToPlay: clickToPlay ?? null,
      muted: muted ?? null,
      pauseStops: pauseStops ?? null,
    });
  }

  async showPlaybackWindow(): Promise<void> {
    return invoke("show_playback_window");
  }

  async closePlaybackWindow(): Promise<void> {
    return invoke("close_playback_window");
  }

  async saveAutomation(
    projectPath: string,
    script: import("../types").Script,
  ): Promise<void> {
    return invoke("save_automation", { projectPath, script });
  }

  async loadAutomations(
    projectPath: string,
  ): Promise<import("../types").Script[]> {
    return invoke("load_automations", { projectPath });
  }

  async deleteAutomation(projectPath: string, id: string): Promise<void> {
    return invoke("delete_automation", { projectPath, id });
  }

  async runAutomation(projectPath: string, scriptId: string): Promise<RunResult> {
    return invoke("run_automation", { projectPath, scriptId });
  }

  async runPrepare(projectPath: string): Promise<RunResult> {
    return invoke("run_prepare", { projectPath });
  }

  async approveAutomationReview(reviewId: string, remember: boolean): Promise<RunResult> {
    return invoke("approve_automation_review", { reviewId, remember });
  }

  async dismissAutomationReview(reviewId: string): Promise<void> {
    return invoke("dismiss_automation_review", { reviewId });
  }

  async cancelAutomationRun(): Promise<boolean> {
    return invoke("cancel_automation_run");
  }

  async savePrepareAutomations(projectPath: string, ids: string[]): Promise<Project> {
    return invoke("save_prepare_automations", { path: projectPath, ids });
  }

  async onAutomationProgress(handler: (progress: RunProgress) => void): Promise<() => void> {
    return auditaurListen<RunProgress>("automation-run-progress", (event) => handler(event.payload));
  }

  async onAutomationFinished(handler: (result: RunResult) => void): Promise<() => void> {
    return auditaurListen<RunResult>("automation-run-finished", (event) => handler(event.payload));
  }

  async activateDemoTray(): Promise<void> {
    return invoke("activate_demo_tray");
  }

  async deactivateDemoTray(): Promise<void> {
    return invoke("deactivate_demo_tray");
  }

  async isElevated(): Promise<boolean> {
    return invoke<boolean>("is_elevated");
  }

  async relaunchAsAdmin(): Promise<void> {
    return invoke("relaunch_as_admin");
  }

  async selectVideoFile(): Promise<string | null> {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const result = await open({
      multiple: false,
      filters: [
        { name: "Video Files", extensions: ["mp4", "mkv", "avi", "mov", "webm", "wmv"] },
      ],
    });
    if (Array.isArray(result)) return result[0] ?? null;
    return result;
  }

  async deleteVideo(projectPath: string, relativePath: string): Promise<void> {
    return invoke("delete_video", { projectPath, relativePath });
  }

  async getVideoFps(videoPath: string): Promise<number> {
    return invoke<number>("get_video_fps", { videoPath });
  }

  async listMonitors(): Promise<MonitorInfo[]> {
    return invoke<MonitorInfo[]>("list_monitors");
  }

  async captureMonitorPreview(monitorName: string): Promise<string> {
    return invoke<string>("capture_monitor_preview", { monitorName });
  }

  async setStreamDeckActiveProject(projectPath: string | null): Promise<void> {
    return invoke("set_stream_deck_active_project", { projectPath });
  }

  async listStreamDeckButtons(projectPath: string): Promise<StreamDeckButton[]> {
    return invoke<StreamDeckButton[]>("list_stream_deck_buttons", { projectPath });
  }

}
