import { invoke } from "@tauri-apps/api/core";
import { installDownloaded } from "./updater";
vi.mock("@tauri-apps/api/core",()=>({invoke:vi.fn()}));
import { afterEach, expect, test, vi } from "vitest";
import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { check, Update } from "@tauri-apps/plugin-updater";
import { getVersion } from "@tauri-apps/api/app";
import UpdateModal from "./UpdateModal";
import {
  assertUpdateAllowed,
  checkForUpdate,
  downloadPercent,
  downloadUpdate,
  FALLBACK_VERSION,
  getCurrentVersion,
  initialUpdateState,
  RECORDING_WARNING,
  RELEASES_URL,
  updateReducer,
} from "./updater";

vi.mock("@tauri-apps/plugin-updater", () => ({ check: vi.fn() }));
vi.mock("@tauri-apps/plugin-process", () => ({ relaunch: vi.fn() }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: vi.fn() }));
vi.mock("./data", () => ({ desktop: true }));
vi.mock("antd", async (importOriginal) => {
  const antd = await importOriginal<typeof import("antd")>();
  return {
    ...antd,
    Modal: ({ children, open }: { children: ReactNode; open: boolean }) =>
      open ? <div>{children}</div> : null,
  };
});

afterEach(() => vi.clearAllMocks());

function fakeUpdate(version = "0.8.0") {
  return {
    version,
    date: "2026-12-27T08:00:00Z",
    body: "改进录制稳定性",
    download: vi.fn(), install: vi.fn(),
  } as unknown as Update;
}

test("update checks distinguish available and up-to-date results", async () => {
  const update = fakeUpdate();
  vi.mocked(check).mockResolvedValueOnce(update);
  await expect(checkForUpdate()).resolves.toBe(update);
  expect(
    updateReducer(initialUpdateState, { type: "available", update }),
  ).toMatchObject({ phase: "available", update });

  vi.mocked(check).mockResolvedValueOnce(null);
  await expect(checkForUpdate()).resolves.toBeNull();
  expect(updateReducer(initialUpdateState, { type: "up-to-date" }).phase).toBe(
    "up-to-date",
  );
});

test("version uses Tauri and falls back when app metadata is unavailable", async () => {
  vi.mocked(getVersion).mockResolvedValueOnce("0.8.0");
  await expect(getCurrentVersion()).resolves.toBe("0.8.0");
  vi.mocked(getVersion).mockRejectedValueOnce(
    new Error("not running in Tauri"),
  );
  await expect(getCurrentVersion()).resolves.toBe(FALLBACK_VERSION);
});

test("download events accumulate bytes and calculate a bounded percentage", async () => {
  const update = fakeUpdate();
  vi.mocked(update.download).mockImplementation(async (onEvent) => {
    onEvent?.({ event: "Started", data: { contentLength: 2048 } });
    onEvent?.({ event: "Progress", data: { chunkLength: 1024 } });
    onEvent?.({ event: "Progress", data: { chunkLength: 1024 } });
    onEvent?.({ event: "Finished" });
  });
  const onProgress = vi.fn();
  await downloadUpdate(update, onProgress, false);
  expect(onProgress).toHaveBeenLastCalledWith({
    downloaded: 2048,
    total: 2048,
  });
  expect(downloadPercent({ downloaded: 1024, total: 2048 })).toBe(50);
  expect(downloadPercent({ downloaded: 4096, total: 2048 })).toBe(100);
  expect(downloadPercent({ downloaded: 1024, total: 0 })).toBe(0);
});

test("active recording blocks installation before any updater call", async () => {
  const update = fakeUpdate();
  expect(() => assertUpdateAllowed(true)).toThrow(RECORDING_WARNING);
  await expect(downloadUpdate(update, vi.fn(), true)).rejects.toThrow(
    RECORDING_WARNING,
  );
  expect(update.download).not.toHaveBeenCalled();
});

test("modal exposes release details and a manual-download error fallback", () => {
  const update = fakeUpdate("0.8.0");
  const available = renderToStaticMarkup(
    <UpdateModal
      open
      close={() => {}}
      recording
      state={{ ...initialUpdateState, phase: "available", update }}
      check={() => {}}
      install={() => {}}
      restart={() => {}}
    />,
  );
  expect(available).toContain("v0.8.0");
  expect(available).toContain("v0.8.0");
  expect(available).toContain("改进录制稳定性");
  expect(available).toContain(RECORDING_WARNING);

  const failed = renderToStaticMarkup(
    <UpdateModal
      open
      close={() => {}}
      recording={false}
      state={{ ...initialUpdateState, phase: "error", error: "网络不可用" }}
      check={() => {}}
      install={() => {}}
      restart={() => {}}
    />,
  );
  expect(failed).toContain("网络不可用");
  expect(failed).toContain(`href="${RELEASES_URL}"`);
});

test.each(["对局录制中", "已取消退出", "超时 pending.mp4"])(
  "installation is skipped when admission fails: %s",
  async (reason) => {
    const update = fakeUpdate();
    await downloadUpdate(update, vi.fn(), false);
    vi.mocked(invoke).mockRejectedValueOnce(new Error(reason));
    await expect(installDownloaded(update)).rejects.toThrow(reason);
    expect(invoke).toHaveBeenCalledWith("prepare_install");
    expect(update.install).not.toHaveBeenCalled();
  },
);
