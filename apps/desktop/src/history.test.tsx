// @vitest-environment jsdom
import { act } from "react";
import { createRoot, Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { App, Replay } from "./main";
import { sample } from "./data";
import { DEFAULT_PREFERENCES } from "./settings";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  convertFileSrc: vi.fn((path: string) => path),
}));
let announceSave: (event: { payload: unknown }) => void;
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, callback: typeof announceSave) => {
    if (name === "analysis_ready") announceSave = callback;
    return () => {};
  },
}));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: async () => "0.8.0" }));
vi.mock("@tauri-apps/plugin-updater", () => ({ check: async () => null }));
vi.mock("./data", async (original) => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  return original<typeof import("./data")>();
});
vi.mock("./OnboardingModal", () => ({
  default: ({ open }: { open: boolean }) =>
    open ? <span>自动引导</span> : null,
}));

const directory = "D:\\Local\\local.apex.replay";
const path = directory + "\\review.sqlite";
const rows = sample.slice(0, 2).map((row, i) => ({
  ...row,
  game: { ...row.game, account_name: i ? "Account B" : "Account A" },
}));
let root: Root;
let queries: Record<string, () => unknown>;
const content = () => document.body.textContent!;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("matchMedia", () => ({
    matches: false,
    addListener() {},
    removeListener() {},
  }));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("localStorage", {
    getItem: (key: string) =>
      key === "apex-replay.selected-account" ? "__all_accounts__" : null,
    setItem: vi.fn(),
  });
  queries = {
    get_preferences: () => DEFAULT_PREFERENCES,
    get_database_location: () => ({ directory, path }),
    get_recorder_status: () => ({ state: "idle" }),
    list_accounts: () =>
      rows.map(({ game }) => ({
        account_name: game.account_name,
        match_count: 1,
      })),
    list_matches: () => rows,
  };
  vi.mocked(invoke).mockImplementation(async (command) => queries[command]?.());
  root = createRoot(document.body.appendChild(document.createElement("div")));
});

afterEach(async () => {
  await act(async () => root.unmount());
  document.body.replaceChildren();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

async function click(text: string) {
  const button = Array.from(document.querySelectorAll("button")).find((b) =>
    b.textContent?.replace(/\s/g, "").includes(text.replace(/\s/g, "")),
  );
  expect(button).toBeDefined();
  await act(async () => button!.click());
}

test.each(["list_accounts", "list_matches"])(
  "%s failure persists with diagnostics and retry",
  async (command) => {
    queries[command] = () => Promise.reject("database is locked");
    await act(async () => root.render(<App />));
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      "database is locked",
    );
    expect(content()).toContain("Apex Replay v0.8.0");
    expect(content()).toContain(path);
    expect(content()).not.toMatch(/暂无对局|自动引导/);
    if (command === "list_matches")
      expect(content()).toContain("全部账号共 2 场");
    await click("打开数据目录");
    expect(invoke).toHaveBeenCalledWith("open_folder", { path: directory });
    expect(content()).toContain("无法读取对局历史");
    queries.list_accounts = () => [];
    queries.list_matches = () => [];
    await click("重试");
    expect(content()).not.toContain("database is locked");
    expect(content()).toContain("本地数据库暂无对局");
    expect(content()).toContain("自动引导");
  },
);

test("history overview reuses the lightweight list without a second match query", async () => {
  await act(async () => root.render(<App />));
  expect(
    document.querySelectorAll(".match-history-table tr[data-row-key]"),
  ).toHaveLength(2);
  expect(
    vi
      .mocked(invoke)
      .mock.calls.filter(([command]) => command === "list_matches"),
  ).toHaveLength(1);
  expect(
    vi
      .mocked(invoke)
      .mock.calls.filter(([command]) => command === "get_stats_overview"),
  ).toHaveLength(0);
  const records = document.querySelectorAll(
    ".match-history-table tr[data-row-key]",
  );
  expect(
    Array.from(records, (row) => row.getAttribute("data-row-key")),
  ).toEqual(rows.map((r) => r.game.id));
});

test("account counts appear while rows load and prevent false empty-library onboarding", async () => {
  let finish!: (rows: never[]) => void;
  queries.list_matches = () =>
    new Promise((resolve) => {
      finish = resolve;
    });
  await act(async () => root.render(<App />));
  expect(content()).toContain("全部账号共 2 场");
  expect(content()).toContain("正在读取对局历史");
  expect(content()).not.toMatch(/暂无对局|自动引导/);
  await act(async () => finish([]));
  expect(content()).toContain("对局数量与账号统计不一致");
  expect(content()).not.toMatch(/暂无对局|自动引导/);
});

test("focus refresh keeps the mounted reel draft and export task for the same match", async () => {
  const reviewRow = {
    ...rows[0],
    game: { ...rows[0].game, video_path: "G:/match.mp4" },
  };
  queries.list_matches = () => rows.map((row) => ({ ...row }));
  queries.get_match_review = () => structuredClone(reviewRow);
  let finishExport!: (value: unknown) => void;
  queries.export_highlight_reel = () =>
    new Promise((resolve) => {
      finishExport = resolve;
    });
  await act(async () => root.render(<App />));
  const row = document.querySelector<HTMLTableRowElement>(
    ".match-history-table tr[data-row-key]",
  )!;
  await act(async () => row.click());
  await click("高光一键成片");
  expect(content()).toContain("高光一键成片");

  const input = document.querySelector<HTMLInputElement>(
    'input[aria-label="自定义高光秒数"]',
  )!;
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    "value",
  )!.set!;
  await act(async () => {
    setter.call(input, "42");
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await click("添加");
  expect(content()).toContain("00:34 – 00:46");
  await click("导出高光 MP4");
  expect(content()).toContain("正在导出高光");

  await act(async () => {
    window.dispatchEvent(new Event("focus"));
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(content()).toContain("00:34 – 00:46");
  expect(content()).toContain("正在导出高光");
  const reviewCalls = () => vi.mocked(invoke).mock.calls.filter(([name]) => name === "get_match_review");
  const beforeSave = reviewCalls().length;
  await act(async () => {
    announceSave({ payload: { state: "idle", last_saved_match_id: rows[1].game.id, saved_matches_count: 1 } });
  });
  expect(reviewCalls().length).toBeGreaterThan(beforeSave);
  expect(reviewCalls().at(-1)?.[1]).toMatchObject({ matchId: reviewRow.game.id });
  expect(content()).toContain("正在导出高光");
  expect(
    vi
      .mocked(invoke)
      .mock.calls.filter(([command]) => command === "export_highlight_reel"),
  ).toHaveLength(1);

  await act(async () => {
    finishExport({
      output_path: "G:/highlights/preserved.mp4",
      clip_count: 1,
      duration_sec: 12,
      bytes_written: 100,
    });
    await Promise.resolve();
  });
  expect(content()).toContain("G:/highlights/preserved.mp4");
});

test("an empty account filter offers all matches without opening onboarding", async () => {
  vi.stubGlobal("localStorage", {
    getItem: (key: string) =>
      key === "apex-replay.selected-account" ? "Account A" : null,
    setItem: vi.fn(),
  });
  queries.list_matches = () => [];
  await act(async () => root.render(<App />));
  expect(content()).toContain("全部账号共 2 场");
  expect(content()).toContain("当前筛选没有匹配的对局");
  expect(content()).not.toMatch(/暂无对局|自动引导/);
  queries.list_matches = () => rows;
  await click("查看全部账号");
  expect(invoke).toHaveBeenCalledWith("list_matches", {
    accountName: null,
    filter: {},
  });
  expect(
    document.querySelectorAll(".match-history-table tr[data-row-key]"),
  ).toHaveLength(2);
});

test("second match uses source time once for map position and ring jumps", async () => {
  const review = {
    ...rows[0],
    game: { ...rows[0].game, started_at: 0, ended_at: 600000, video_start_ms: 1200000, video_path: "G:/long.mp4" },
    track_points: [111, 222].map((map_x, index) => ({
      map_x, map_y: 333, timestamp_ms: 1200000 + index * 50000, confidence: 1,
    })),
    ring_zones: [{
      round: 1, timestamp_ms: 1250000, closing_started_at_ms: 1260000, closed_at_ms: 1280000,
      center_x: 100, center_y: 200, radius: 300, kind: "safe", confidence: 1,
    }],
    combat_events: [],
  };
  await act(async () => root.render(<Replay r={review} />));
  const video = document.querySelector("video")!;
  await act(async () => {
    video.currentTime = 1250;
    video.dispatchEvent(new Event("timeupdate"));
  });
  expect(document.querySelector("circle.pulse")?.getAttribute("cx")).toBe("222");
  video.currentTime = 1210;
  const button = Array.from(document.querySelectorAll("button")).find(b => b.textContent?.includes("R1 ·"))!;
  await act(async () => button.click());
  expect(video.currentTime).toBe(1250);
});
