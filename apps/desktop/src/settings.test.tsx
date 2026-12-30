import { afterEach, expect, test, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { disable, enable } from "@tauri-apps/plugin-autostart";
import SettingsPage from "./SettingsPage";
import {
  AUTO_START_WATCH_KEY,
  DEFAULT_PREFERENCES,
  MINIMIZE_TO_TRAY_KEY,
  persistAutoStartWatch,
  persistMinimizeToTray,
  readAutoStartWatch,
  readMinimizeToTray,
  setAutostartEnabled,
} from "./settings";

vi.mock("@tauri-apps/plugin-autostart", () => ({
  enable: vi.fn(),
  disable: vi.fn(),
  isEnabled: vi.fn(),
}));
vi.mock("./data", () => ({ desktop: true }));

afterEach(() => vi.clearAllMocks());

test("autostart toggle calls the official plugin enable and disable actions", async () => {
  await setAutostartEnabled(true);
  expect(enable).toHaveBeenCalledOnce();
  expect(disable).not.toHaveBeenCalled();

  await setAutostartEnabled(false);
  expect(disable).toHaveBeenCalledOnce();
  expect(enable).toHaveBeenCalledOnce();
});

test("auto-start-watch preference persists and reads its real value", () => {
  const values = new Map<string, string>();
  const storage = {
    getItem: vi.fn((key: string) => values.get(key) ?? null),
    setItem: vi.fn((key: string, value: string) => values.set(key, value)),
  };

  expect(readAutoStartWatch(storage)).toBe(false);
  persistAutoStartWatch(true, storage);
  expect(storage.setItem).toHaveBeenLastCalledWith(
    AUTO_START_WATCH_KEY,
    "true",
  );
  expect(readAutoStartWatch(storage)).toBe(true);

  persistAutoStartWatch(false, storage);
  expect(storage.setItem).toHaveBeenLastCalledWith(
    AUTO_START_WATCH_KEY,
    "false",
  );
  expect(readAutoStartWatch(storage)).toBe(false);
});

test("minimize-to-tray defaults on and persists the selected value", () => {
  const values = new Map<string, string>();
  const storage = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: vi.fn((key: string, value: string) => values.set(key, value)),
  };
  expect(readMinimizeToTray(storage)).toBe(true);
  persistMinimizeToTray(false, storage);
  expect(storage.setItem).toHaveBeenLastCalledWith(
    MINIMIZE_TO_TRAY_KEY,
    "false",
  );
  expect(readMinimizeToTray(storage)).toBe(false);
  persistMinimizeToTray(true, storage);
  expect(readMinimizeToTray(storage)).toBe(true);
});

test("settings page exposes version, recording preferences, and update actions", () => {
  const markup = renderToStaticMarkup(
    <SettingsPage
      settings={{
        ...DEFAULT_PREFERENCES,
        output_dir: "G:\\Outplayed",
        aspect_mode: "native21x9",
      }}
      loaded
      save={() => {}}
      configure={() => {}}
      version="0.7.1"
      checkUpdates={() => {}}
      onVersionClick={() => {}}
      openOnboarding={() => {}}
      checkingUpdates={false}
    />,
  );

  expect(markup).toContain("v0.7.1");
  expect(markup).toContain("启动与后台行为");
  expect(markup).toContain("启动后自动开启游戏监控");
  expect(markup).toContain("关闭窗口时最小化到系统托盘");
  expect(markup).toContain("G:\\Outplayed");
  expect(markup).toContain("21:9");
  expect(markup).toContain("检查更新");
  expect(markup).toContain("GitHub Releases");
  expect(markup).toContain("重新查看新手引导");
  expect(markup).not.toContain("HWAPEX");
});
