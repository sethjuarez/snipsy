import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Script, TextSnippet, VideoSnippet } from "../types";

const backend = vi.hoisted(() => ({
  createProject: vi.fn(),
  openProject: vi.fn(),
  saveProject: vi.fn(),
  saveProjectVariables: vi.fn(),
  savePrepareAutomations: vi.fn(),
  saveTextSnippets: vi.fn(),
  saveVideoSnippets: vi.fn(),
  loadAutomations: vi.fn(),
  saveAutomation: vi.fn(),
  deleteAutomation: vi.fn(),
  enterDemoMode: vi.fn(),
  exitDemoMode: vi.fn(),
  isDemoMode: vi.fn(),
  activateDemoTray: vi.fn(),
  deactivateDemoTray: vi.fn(),
  setStreamDeckActiveProject: vi.fn(),
}));

vi.mock("../services", () => ({ getBackend: () => backend }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ hide: vi.fn(), show: vi.fn(), setFocus: vi.fn() }),
}));

const { buildDemoHotkeys, useProjectStore } = await import("./projectStore");
const { useKeepAwakeStore } = await import("./keepAwakeStore");

const text = (id: string, hotkey: string): TextSnippet => ({
  id, title: id, description: "", text: `text ${id}`, hotkey, delivery: "paste",
});
const video = (id: string, hotkey: string): VideoSnippet => ({
  id, title: id, description: "", videoFile: "v.mp4", startTime: 0, endTime: 1, hotkey, speed: 1,
});
const script = (id: string, hotkey?: string): Script => ({ id, title: id, description: "", hotkey });

const registeredIds = () => {
  const calls = backend.enterDemoMode.mock.calls;
  return (calls[calls.length - 1][0] as { id: string; hotkey: string }[]).map((h) => `${h.id}:${h.hotkey}`);
};

beforeEach(async () => {
  for (const fn of Object.values(backend)) fn.mockReset().mockResolvedValue(undefined);
  backend.enterDemoMode.mockResolvedValue([]);
  backend.loadAutomations.mockResolvedValue([]);
  backend.isDemoMode.mockResolvedValue(false);
  useProjectStore.setState({
    projectPath: "C:/project",
    projectName: "Project",
    textSnippets: [],
    videoSnippets: [],
    automations: [],
    demoMode: false,
    demoHotkeyIssues: [],
    demoHotkeySyncError: null,
  });
  await useProjectStore.getState().syncDemoHotkeys(); // drain the queue between tests
});

describe("updateProject", () => {
  it("saves the name and description and renames the recent entry", async () => {
    localStorage.setItem("snipsy:recentProjects", JSON.stringify([
      { path: "C:/project", name: "Project", lastOpened: "2024-01-01T00:00:00.000Z" },
      { path: "C:/other", name: "Other", lastOpened: "2024-01-01T00:00:00.000Z" },
    ]));
    backend.saveProject.mockResolvedValue({ name: "Renamed", description: "Notes" });

    await useProjectStore.getState().updateProject(" Renamed ", " Notes ");

    expect(backend.saveProject).toHaveBeenCalledWith("C:/project", " Renamed ", " Notes ");
    const state = useProjectStore.getState();
    expect(state.projectName).toBe("Renamed");
    expect(state.projectDescription).toBe("Notes");
    expect(state.recentProjects.map((r) => `${r.path}:${r.name}`)).toEqual(["C:/project:Renamed", "C:/other:Other"]);
  });

  it("keeps the old name when the backend rejects", async () => {
    backend.saveProject.mockRejectedValue("Project name cannot be empty.");
    await expect(useProjectStore.getState().updateProject("", "")).rejects.toBe("Project name cannot be empty.");
    expect(useProjectStore.getState().projectName).toBe("Project");
  });
});

describe("project variables", () => {
  it("loads variables on open and keeps what the backend saved", async () => {
    backend.openProject.mockResolvedValue({
      project: { name: "P", description: "", variables: [{ name: "host", value: "a" }], tokenGrammar: 1 },
      textSnippets: [],
      videoSnippets: [],
    });
    await useProjectStore.getState().openProject("C:/project");
    expect(useProjectStore.getState().projectVariables).toEqual([{ name: "host", value: "a" }]);
    expect(useProjectStore.getState().projectTokenGrammar).toBe(1);

    backend.saveProjectVariables.mockResolvedValue({ name: "P", description: "", variables: [{ name: "host", value: "b" }] });
    await useProjectStore.getState().setProjectVariables([{ name: " host ", value: "b" }]);
    expect(backend.saveProjectVariables).toHaveBeenCalledWith("C:/project", [{ name: " host ", value: "b" }]);
    expect(useProjectStore.getState().projectVariables).toEqual([{ name: "host", value: "b" }]);

    useProjectStore.getState().closeProject();
    expect(useProjectStore.getState().projectVariables).toEqual([]);
  });
});

describe("Prepare list", () => {
  const open = async () => {
    backend.openProject.mockResolvedValue({
      project: { name: "P", description: "", prepareAutomationIds: ["a"] },
      textSnippets: [],
      videoSnippets: [],
    });
    await useProjectStore.getState().openProject("C:/project");
  };

  it("applies quick successive edits in order without losing one", async () => {
    await open();
    const pending: ((ids: string[]) => void)[] = [];
    backend.savePrepareAutomations.mockImplementation((_path: string, ids: string[]) =>
      new Promise((resolve) => pending.push(() => resolve({ name: "P", description: "", prepareAutomationIds: ids }))));

    const first = useProjectStore.getState().setPrepareAutomationIds(["a", "b"]);
    expect(useProjectStore.getState().prepareAutomationIds).toEqual(["a", "b"]);
    const second = useProjectStore.getState().setPrepareAutomationIds([...useProjectStore.getState().prepareAutomationIds, "c"]);
    expect(useProjectStore.getState().prepareAutomationIds).toEqual(["a", "b", "c"]);

    await vi.waitFor(() => expect(pending).toHaveLength(1));
    pending[0]([]);
    await first;
    // The older save finishing doesn't undo the newer edit, and saves run one at a time.
    expect(useProjectStore.getState().prepareAutomationIds).toEqual(["a", "b", "c"]);
    await vi.waitFor(() => expect(pending).toHaveLength(2));
    pending[1]([]);
    await second;
    expect(backend.savePrepareAutomations.mock.calls.map((call) => call[1])).toEqual([["a", "b"], ["a", "b", "c"]]);
    expect(useProjectStore.getState().prepareAutomationIds).toEqual(["a", "b", "c"]);
  });

  it("restores the previous list when a save fails", async () => {
    await open();
    backend.savePrepareAutomations.mockRejectedValue(new Error("disk full"));
    await expect(useProjectStore.getState().setPrepareAutomationIds([])).rejects.toThrow("disk full");
    expect(useProjectStore.getState().prepareAutomationIds).toEqual(["a"]);
  });
});

describe("buildDemoHotkeys", () => {
  it("lists text, video, then automations with hotkeys, carrying delivery data", () => {
    const hotkeys = buildDemoHotkeys({
      projectPath: "C:/project",
      textSnippets: [text("t", "Ctrl+1")],
      videoSnippets: [video("v", "Ctrl+2")],
      automations: [script("s", "Ctrl+3"), script("none")],
    });
    expect(hotkeys.map((h) => [h.id, h.snippetType])).toEqual([["t", "text"], ["v", "video"], ["s", "automation"]]);
    expect(hotkeys[0]).toMatchObject({ text: "text t", delivery: "paste", projectPath: "C:/project" });
    expect(hotkeys[1]).toMatchObject({ projectPath: "C:/project", videoFile: "v.mp4" });
    expect(hotkeys[2]).toMatchObject({ projectPath: "C:/project", scriptId: "s" });
  });

  it("carries fast-type timing and typo settings for text hotkeys", () => {
    const [hotkey] = buildDemoHotkeys({
      projectPath: "C:/project",
      textSnippets: [{
        ...text("t", "Ctrl+1"),
        delivery: "fast-type",
        typeDelay: 20,
        typoChance: 4,
        typeVariation: 50,
        shiftEnter: true,
        raw: true,
      }],
      videoSnippets: [],
      automations: [],
    });
    expect(hotkey).toMatchObject({
      delivery: "fast-type",
      typeDelay: 20,
      typoChance: 4,
      typeVariation: 50,
      shiftEnter: true,
      raw: true,
    });
  });
});

describe("demo hotkey sync", () => {
  it("passes the Keep awake choice to the backend", async () => {
    const lastOptions = () => backend.enterDemoMode.mock.calls[backend.enterDemoMode.mock.calls.length - 1][1];
    useKeepAwakeStore.setState({ keepAwake: true });
    await useProjectStore.getState().enterDemoMode();
    expect(lastOptions()).toEqual({ keepAwake: true });
    await useProjectStore.getState().exitDemoMode();

    useKeepAwakeStore.setState({ keepAwake: false });
    await useProjectStore.getState().enterDemoMode();
    expect(lastOptions()).toEqual({ keepAwake: false });
    await useProjectStore.getState().exitDemoMode();
    useKeepAwakeStore.setState({ keepAwake: true });
  });

  it("stays off and rejects when the backend can't go live", async () => {
    backend.enterDemoMode.mockRejectedValueOnce("keep-awake failed");
    vi.spyOn(console, "error").mockImplementation(() => {});
    await expect(useProjectStore.getState().enterDemoMode()).rejects.toBe("keep-awake failed");
    expect(useProjectStore.getState().demoMode).toBe(false);
    expect(backend.activateDemoTray).not.toHaveBeenCalled();

    await useProjectStore.getState().setTextSnippets([text("t", "Ctrl+1")]);
    expect(backend.enterDemoMode).toHaveBeenCalledTimes(1);
  });

  it("does not touch backend hotkeys outside demo mode", async () => {
    await useProjectStore.getState().setTextSnippets([text("t", "Ctrl+1")]);
    expect(backend.saveTextSnippets).toHaveBeenCalled();
    expect(backend.enterDemoMode).not.toHaveBeenCalled();
  });

  it("re-registers hotkeys when a snippet changes during demo mode", async () => {
    const store = useProjectStore.getState();
    await store.setTextSnippets([text("t", "Ctrl+1")]);
    await store.enterDemoMode();
    expect(registeredIds()).toEqual(["t:Ctrl+1"]);

    await useProjectStore.getState().setTextSnippets([text("t", "Ctrl+9")]);
    expect(registeredIds()).toEqual(["t:Ctrl+9"]);

    await useProjectStore.getState().setVideoSnippets([video("v", "Ctrl+2")]);
    expect(registeredIds()).toEqual(["t:Ctrl+9", "v:Ctrl+2"]);

    await useProjectStore.getState().saveAutomation(script("s", "Ctrl+3"));
    expect(registeredIds()).toEqual(["t:Ctrl+9", "v:Ctrl+2", "s:Ctrl+3"]);

    await useProjectStore.getState().deleteAutomation("s");
    expect(registeredIds()).toEqual(["t:Ctrl+9", "v:Ctrl+2"]);
  });

  it("stores issues reported by the backend and clears them on exit", async () => {
    const issue = { snippetId: "b", hotkey: "Ctrl+1", kind: "duplicate" as const, detail: "a" };
    backend.enterDemoMode.mockResolvedValue([issue]);
    await useProjectStore.getState().enterDemoMode();
    expect(useProjectStore.getState().demoHotkeyIssues).toEqual([issue]);

    await useProjectStore.getState().exitDemoMode();
    expect(useProjectStore.getState().demoHotkeyIssues).toEqual([]);
  });

  it("records a failed live re-sync and clears it on the next success or exit", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await useProjectStore.getState().enterDemoMode();
    backend.enterDemoMode.mockRejectedValueOnce(new Error("boom"));
    await useProjectStore.getState().setTextSnippets([text("t", "Ctrl+1")]);
    expect(backend.saveTextSnippets).toHaveBeenCalled();
    expect(useProjectStore.getState().demoHotkeySyncError).toContain("boom");

    await useProjectStore.getState().setTextSnippets([text("t", "Ctrl+2")]);
    expect(useProjectStore.getState().demoHotkeySyncError).toBeNull();

    backend.enterDemoMode.mockRejectedValueOnce(new Error("again"));
    await useProjectStore.getState().setTextSnippets([text("t", "Ctrl+3")]);
    await useProjectStore.getState().exitDemoMode();
    expect(useProjectStore.getState().demoHotkeySyncError).toBeNull();
  });

  it("runs a quick enter then exit in order, ending with hotkeys cleared", async () => {
    const order: string[] = [];
    backend.enterDemoMode.mockImplementation(async () => {
      await new Promise((resolve) => setTimeout(resolve, 10));
      order.push("enter");
      return [];
    });
    backend.exitDemoMode.mockImplementation(async () => { order.push("exit"); });
    const store = useProjectStore.getState();
    const entering = store.enterDemoMode();
    const exiting = store.exitDemoMode();
    await Promise.all([entering, exiting]);
    // Enter was cancelled before it started, so only exit runs.
    expect(order).toEqual(["exit"]);
    expect(useProjectStore.getState().demoMode).toBe(false);
  });

  it("exits demo mode when the project closes", async () => {
    await useProjectStore.getState().enterDemoMode();
    useProjectStore.getState().closeProject();
    await useProjectStore.getState().syncDemoHotkeys();
    expect(backend.exitDemoMode).toHaveBeenCalled();
    expect(useProjectStore.getState().demoMode).toBe(false);
  });

  it("re-syncs hotkeys on project open even if automations fail to load", async () => {
    await useProjectStore.getState().enterDemoMode();
    backend.openProject.mockResolvedValue({
      project: { name: "Other", description: "" },
      textSnippets: [text("o", "Ctrl+5")],
      videoSnippets: [],
    });
    backend.loadAutomations.mockRejectedValue(new Error("bad automations"));
    await expect(useProjectStore.getState().openProject("C:/other")).rejects.toThrow("bad automations");
    expect(registeredIds()).toEqual(["o:Ctrl+5"]);
  });

  it("reconcile clears a backend demo session the frontend lost", async () => {
    backend.isDemoMode.mockResolvedValue(true);
    await useProjectStore.getState().reconcileDemoMode();
    expect(backend.exitDemoMode).toHaveBeenCalled();
    expect(backend.deactivateDemoTray).toHaveBeenCalled();
  });

  it("reconcile leaves a live frontend demo session alone", async () => {
    await useProjectStore.getState().enterDemoMode();
    backend.isDemoMode.mockResolvedValue(true);
    await useProjectStore.getState().reconcileDemoMode();
    expect(backend.exitDemoMode).not.toHaveBeenCalled();
  });
});
