// @vitest-environment jsdom
import { act } from "react";
import { createRoot, Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { App } from "./main";
import { sample } from "./data";
import { DEFAULT_PREFERENCES } from "./settings";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: async () => "0.5.3" }));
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
  const button = Array.from(document.querySelectorAll("button")).find(
    (b) => b.textContent?.replace(/\s/g, "") === text,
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
    expect(content()).toContain("Apex Replay v0.5.3");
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

test("history renders before overview, and stays visible if overview rejects", async () => {
  let reject!: (error: Error) => void;
  queries.get_stats_overview = () =>
    new Promise((_, fail) => {
      reject = fail;
    });
  await act(async () => root.render(<App />));
  expect(
    document.querySelectorAll(".match-history-table tr[data-row-key]"),
  ).toHaveLength(2);
  await act(async () => reject(new Error("overview failed")));
  expect(content()).toContain("概览统计异常");
  expect(content()).toContain("overview failed");
  expect(content()).not.toMatch(/暂无对局|自动引导|无法读取对局历史/);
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
