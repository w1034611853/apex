// @vitest-environment jsdom
import { ReactElement, act } from "react";
import { createRoot, Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { enable, disable, isEnabled } from "@tauri-apps/plugin-autostart";
import OnboardingModal from "./OnboardingModal";
import SettingsPage from "./SettingsPage";
import {
  AUTO_START_WATCH_KEY,
  DEFAULT_PREFERENCES,
  MINIMIZE_TO_TRAY_KEY,
  shouldAutoOpenOnboarding,
  refreshSequence,
  onboardingDecision,
} from "./settings";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/plugin-autostart", () => ({
  enable: vi.fn(() => Promise.resolve()),
  disable: vi.fn(() => Promise.resolve()),
  isEnabled: vi.fn(() => Promise.resolve(false)),
}));
vi.mock("./data", () => ({ desktop: true }));

let root: Root;
let container: HTMLDivElement;

async function render(element: ReactElement) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(element);
    await Promise.resolve();
  });
}

async function click(element: Element) {
  await act(async () => {
    element.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await Promise.resolve();
  });
}

function button(text: string) {
  const element = Array.from(document.querySelectorAll("button")).find(
    (candidate) => candidate.textContent?.replace(/\s/g, "").includes(text),
  );
  expect(element, `button ${text}`).toBeDefined();
  return element!;
}

function renderWizard(onSaved = vi.fn(), onClose = vi.fn()) {
  return render(
    <OnboardingModal
      open
      settings={{
        ...DEFAULT_PREFERENCES,
        output_dir: "D:\\ApexReplay",
        microphone: true,
      }}
      onSaved={onSaved}
      onClose={onClose}
    />,
  ).then(() => ({ onSaved, onClose }));
}

beforeEach(() => {
  const values = new Map<string, string>();
  Object.defineProperty(window, "localStorage", {
    configurable: true,
    value: {
      get length() {
        return values.size;
      },
      clear: () => values.clear(),
      getItem: (key: string) => values.get(key) ?? null,
      key: (index: number) => [...values.keys()][index] ?? null,
      removeItem: (key: string) => values.delete(key),
      setItem: (key: string, value: string) => values.set(key, value),
    },
  });
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: vi.fn(() => ({
      matches: false,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })),
  });
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  (
    globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
  ).IS_REACT_ACT_ENVIRONMENT = true;
  vi.mocked(invoke).mockImplementation(async (command) =>
    command === "get_recorder_status" ? { state: "idle" } : undefined,
  );
});

afterEach(async () => {
  if (root) await act(async () => root.unmount());
  document.body.innerHTML = "";
  window.localStorage.clear();
  vi.clearAllMocks();
});

const loadedEmptyLibrary = {
  isDesktop: true,
  preferencesLoaded: true,
  matchesLoaded: true,
  onboardingCompleted: false,
  matchCount: 0,
};

test("first launch with an empty local library opens onboarding automatically", () => {
  expect(shouldAutoOpenOnboarding(loadedEmptyLibrary)).toBe(true);
  expect(
    shouldAutoOpenOnboarding({
      ...loadedEmptyLibrary,
      preferencesLoaded: false,
    }),
  ).toBe(false);
  expect(
    shouldAutoOpenOnboarding({ ...loadedEmptyLibrary, matchesLoaded: false }),
  ).toBe(false);
});

test("existing matches or a completed guide suppress automatic onboarding", () => {
  expect(
    shouldAutoOpenOnboarding({ ...loadedEmptyLibrary, matchCount: 12 }),
  ).toBe(false);
  expect(
    shouldAutoOpenOnboarding({
      ...loadedEmptyLibrary,
      onboardingCompleted: true,
    }),
  ).toBe(false);
});

test("three steps save all preferences and start monitoring", async () => {
  const { onSaved, onClose } = await renderWizard();
  expect(document.body.textContent).toContain("关闭「小地图旋转」");
  expect(document.body.textContent).not.toContain("HWAPEX");

  await click(button("下一步"));
  expect(document.body.textContent).toContain("视频存档目录");
  expect(
    document.querySelector<HTMLInputElement>(
      'input[aria-label="新手引导视频存档目录"]',
    )?.value,
  ).toBe("D:\\ApexReplay");
  await click(button("下一步"));
  expect(document.body.textContent).toContain("完成并立即开启监控");
  expect(document.body.textContent).toContain("录制麦克风");
  await click(button("完成并立即开启监控"));

  expect(invoke).toHaveBeenCalledWith("save_recording_preferences", {
    outputDir: "D:\\ApexReplay",
    autoAnalyze: true,
    microphone: true,
    aspectMode: "auto",
  });
  expect(invoke).toHaveBeenCalledWith("set_overlay_enabled", { enabled: true });
  expect(invoke).toHaveBeenCalledWith("set_minimize_to_tray", {
    enabled: true,
  });
  expect(invoke).toHaveBeenCalledWith("set_onboarding_completed", {
    completed: true,
  });
  expect(invoke).toHaveBeenCalledWith("start_auto_watch", {
    settings: expect.objectContaining({
      output_dir: "D:\\ApexReplay",
      microphone: true,
      onboarding_completed: true,
    }),
  });
  const commands = vi.mocked(invoke).mock.calls.map(([command]) => command);
  expect(commands.indexOf("set_onboarding_completed")).toBeLessThan(
    commands.indexOf("start_auto_watch"),
  );
  expect(window.localStorage.getItem(AUTO_START_WATCH_KEY)).toBe("true");
  expect(window.localStorage.getItem(MINIMIZE_TO_TRAY_KEY)).toBe("true");
  expect(onSaved).toHaveBeenCalledWith(
    expect.objectContaining({ onboarding_completed: true }),
  );
  expect(onClose).toHaveBeenCalledOnce();
});

test("skip persists completion without saving draft settings or starting monitoring", async () => {
  const { onSaved, onClose } = await renderWizard();
  await click(button("跳过引导"));

  expect(invoke).toHaveBeenCalledWith("set_onboarding_completed", {
    completed: true,
  });
  expect(invoke).not.toHaveBeenCalledWith(
    "save_recording_preferences",
    expect.anything(),
  );
  expect(invoke).not.toHaveBeenCalledWith(
    "start_auto_watch",
    expect.anything(),
  );
  expect(onSaved).toHaveBeenCalledWith(
    expect.objectContaining({ onboarding_completed: true }),
  );
  expect(onClose).toHaveBeenCalledOnce();
});

test("settings page reopens the guide on demand", async () => {
  const openOnboarding = vi.fn();
  await render(
    <SettingsPage
      settings={DEFAULT_PREFERENCES}
      loaded
      save={() => {}}
      configure={() => {}}
      version="0.7.0"
      checkUpdates={() => {}}
      checkingUpdates={false}
      onVersionClick={() => {}}
      openOnboarding={openOnboarding}
    />,
  );
  await click(button("重新查看新手引导"));
  expect(openOnboarding).toHaveBeenCalledOnce();
});

test("old account replies and a later empty library cannot reopen setup", () => {
  const next = refreshSequence();
  const a = next();
  const b = next();
  expect(a()).toBe(false);
  expect(b()).toBe(true);
  for (const flag of ["preferencesLoaded", "matchesLoaded"]) {
    const decide = onboardingDecision();
    expect(decide({ ...loadedEmptyLibrary, [flag]: false })).toBeUndefined();
    expect(decide({ ...loadedEmptyLibrary, matchCount: 12 })).toBe("migrate");
    expect(decide(loadedEmptyLibrary)).toBeUndefined();
  }
});
test.each(["save_recording_preferences", "set_onboarding_completed"])(
  "failed %s does not enable future monitoring",
  async (failure) => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === failure) throw new Error("disk");
      if (command === "get_preferences") return DEFAULT_PREFERENCES;
    });
    const { onSaved } = await renderWizard();
    await click(button("下一步"));
    await click(button("下一步"));
    await click(button("完成并立即开启监控"));
    expect(onSaved).not.toHaveBeenCalled();
    expect(localStorage.getItem(AUTO_START_WATCH_KEY)).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith(
      "start_auto_watch",
      expect.anything(),
    );
  },
);
test("unknown autostart is left untouched", async () => {
  vi.mocked(isEnabled).mockRejectedValueOnce(new Error("unknown"));
  const { onSaved } = await renderWizard();
  await click(button("下一步"));
  await click(button("下一步"));
  await click(button("完成并立即开启监控"));
  expect(onSaved).toHaveBeenCalledOnce();
  expect(enable).not.toHaveBeenCalled();
  expect(disable).not.toHaveBeenCalled();
});

test("skipping after autostart fails publishes the recording settings actually saved", async () => {
  let persisted = { ...DEFAULT_PREFERENCES, microphone: false };
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "save_recording_preferences")
      persisted = {
        ...persisted,
        microphone: (args as { microphone: boolean }).microphone,
      };
    if (command === "get_preferences") return { ...persisted };
    if (command === "set_onboarding_completed")
      persisted.onboarding_completed = true;
  });
  vi.mocked(disable).mockRejectedValueOnce(new Error("autostart failed"));
  const onSaved = vi.fn(),
    onClose = vi.fn(),
    onReload = vi.fn();
  await render(
    <OnboardingModal
      open
      settings={persisted}
      onSaved={onSaved}
      onReload={onReload}
      onClose={onClose}
    />,
  );
  await click(button("下一步"));
  await click(document.querySelector('[aria-label="录制麦克风"]')!);
  await click(button("下一步"));
  await click(button("仅保存配置"));
  expect(persisted.microphone).toBe(true);
  expect(onSaved).not.toHaveBeenCalled();
  expect(onReload).toHaveBeenCalledWith(
    expect.objectContaining({ microphone: true }),
  );
  expect(onClose).not.toHaveBeenCalled();
  await click(button("跳过引导"));
  expect(onSaved).toHaveBeenCalledWith({
    ...persisted,
    onboarding_completed: true,
  });
  expect(onClose).toHaveBeenCalledOnce();
  expect(invoke).not.toHaveBeenCalledWith(
    "start_auto_watch",
    expect.anything(),
  );
});

test("failed recording preference write restores the saved microphone value", async () => {
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === "save_recording_preferences") throw new Error("disk");
    if (command === "get_preferences")
      return { ...DEFAULT_PREFERENCES, microphone: true };
  });
  await renderWizard();
  await click(button("下一步"));
  const mic = () => document.querySelector('[aria-label="录制麦克风"]')!;
  await click(mic());
  expect(mic().getAttribute("aria-checked")).toBe("false");
  await click(button("下一步"));
  await click(button("仅保存配置"));
  await click(button("上一步"));
  expect(mic().getAttribute("aria-checked")).toBe("true");
});

test("running monitor locks recording preferences on settings page", async () => {
  const save = vi.fn();
  await render(
    <SettingsPage
      settings={{ ...DEFAULT_PREFERENCES, microphone: true }}
      loaded
      recorderActive
      save={save}
      configure={() => {}}
      version="0.7.0"
      checkUpdates={() => {}}
      checkingUpdates={false}
      onVersionClick={() => {}}
      openOnboarding={() => {}}
    />,
  );
  expect(document.body.textContent).toContain("请先停止监控再修改");
  expect(document.body.textContent).toContain("保存为默认设置");
  const mic = document.querySelector<HTMLButtonElement>(
    '[aria-label="设置混入麦克风"]',
  )!;
  expect(mic.disabled).toBe(true);
  expect(mic.getAttribute("aria-checked")).toBe("true");
  expect(
    document.querySelector<HTMLInputElement>('[aria-label="录像输出目录"]')!
      .disabled,
  ).toBe(true);
  expect(
    document.querySelector(".settings-aspect.ant-select-disabled"),
  ).not.toBeNull();
  expect(save).not.toHaveBeenCalled();
});

test("starting monitoring from tray while onboarding is open locks and discards changed recording draft", async () => {
  const settings = { ...DEFAULT_PREFERENCES, microphone: true };
  const onSaved = vi.fn();
  const wizard = (active: boolean) => (
    <OnboardingModal
      open
      settings={settings}
      onSaved={onSaved}
      onClose={() => {}}
      recorderActive={active}
    />
  );
  await render(wizard(false));
  await click(button("下一步"));
  const mic = () =>
    document.querySelector<HTMLButtonElement>('[aria-label="录制麦克风"]')!;
  await click(mic());
  expect(mic().getAttribute("aria-checked")).toBe("false");
  await act(async () => root.render(wizard(true)));
  expect(mic().disabled).toBe(true);
  expect(mic().getAttribute("aria-checked")).toBe("true");
  expect(document.body.textContent).toContain("请先停止监控再修改");
  expect(button("选择目录").disabled).toBe(true);
  await click(button("下一步"));
  await click(button("仅保存配置"));
  expect(invoke).not.toHaveBeenCalledWith(
    "save_recording_preferences",
    expect.anything(),
  );
  expect(onSaved).toHaveBeenCalledWith(
    expect.objectContaining({ microphone: true }),
  );
});
