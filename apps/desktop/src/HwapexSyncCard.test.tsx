// @vitest-environment jsdom
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { createRoot, Root } from "react-dom/client";
import { act } from "react";
import { invoke } from "@tauri-apps/api/core";
import HwapexSyncCard, { HwapexStatus } from "./HwapexSyncCard";
import type { AccountSummary } from "./data";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));
vi.mock("./data", () => ({ desktop: true }));

const accounts: AccountSummary[] = [
  {
    account_name: "MisakaMikoto008",
    match_count: 18,
    latest_started_at: 1,
    latest_rank_tier: "Diamond III",
    latest_rank_points: 13000,
  },
  {
    account_name: "MisakaMikoto6606",
    match_count: 7,
    latest_started_at: 2,
    latest_rank_tier: "Platinum II",
    latest_rank_points: 10000,
  },
];

const loggedOut: HwapexStatus = {
  origin: "https://hwapex.misaka.team",
  logged_in: false,
  login_waiting: false,
  profile: null,
  accounts: [],
  bindings: [],
  pending_count: 0,
  last_synced_at: null,
  last_error: null,
};

const loggedIn: HwapexStatus = {
  ...loggedOut,
  logged_in: true,
  profile: {
    user_id: 42,
    username: "misaka",
    display_name: "御坂美琴",
    game_id: "MisakaMikoto008",
    platform: "PC",
    device_id: "device",
    features: ["rank"],
  },
  accounts: [
    {
      id: "remote-008",
      account_name: "MisakaMikoto008",
      name_key: "misakamikoto008",
      platform: "PC",
      is_primary: true,
      is_published: true,
      current: null,
      updated_at: "2026-01-01T00:00:00Z",
    },
  ],
  bindings: [
    {
      origin: "https://hwapex.misaka.team",
      user_id: "42",
      local_account_name: "MisakaMikoto008",
      remote_account_id: "remote-008",
      remote_account_name: "MisakaMikoto008",
      sync_rank: true,
      is_primary: true,
      is_published: true,
      updated_at: 1,
    },
  ],
  pending_count: 3,
  last_synced_at: 1_700_000_000_000,
};

let root: Root;
let container: HTMLDivElement;

async function render(status: HwapexStatus) {
  vi.mocked(invoke).mockImplementation((command) =>
    Promise.resolve(command === "hwapex_sync_status" ? status : status),
  );
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(<HwapexSyncCard accounts={accounts} />);
  });
}

function button(text: string) {
  const element = Array.from(container.querySelectorAll("button")).find(
    (candidate) =>
      candidate.textContent
        ?.replace(/\s/g, "")
        .includes(text.replace(/\s/g, "")),
  );
  expect(element, `button ${text}`).toBeDefined();
  return element!;
}

async function click(element: Element) {
  await act(async () => {
    element.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await Promise.resolve();
  });
}

beforeEach(() => {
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
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.clearAllMocks();
});

test("logged-out card starts and cancels browser login", async () => {
  await render(loggedOut);
  expect(container.textContent).toContain("纯本地默认不联网");
  vi.mocked(invoke).mockImplementation((command) =>
    Promise.resolve(
      command === "hwapex_login_start"
        ? { ...loggedOut, login_waiting: true }
        : loggedOut,
    ),
  );
  await click(button("登录 HWAPEX（浏览器授权）"));
  expect(invoke).toHaveBeenCalledWith("hwapex_login_start", undefined);
  await click(button("取消"));
  expect(invoke).toHaveBeenCalledWith("hwapex_login_cancel", undefined);
});

test("one switch automatically binds an account and cleanly disables sync", async () => {
  await render(loggedIn);
  expect(container.textContent).toContain("御坂美琴");
  expect(container.textContent).toContain("3场排位记录");
  expect(container.textContent).toContain("已关联 · MisakaMikoto008");
  expect(container.textContent).not.toContain("选择已有云端账号");
  expect(container.textContent).not.toContain("绑定/创建云端账号");

  await click(
    container.querySelector(
      '[aria-label="同步段位到 HWAPEX · MisakaMikoto6606"]',
    )!,
  );
  expect(invoke).toHaveBeenCalledWith("hwapex_bind_account", {
    localAccountName: "MisakaMikoto6606",
    remoteAccountId: null,
  });

  await click(
    container.querySelector(
      '[aria-label="同步段位到 HWAPEX · MisakaMikoto008"]',
    )!,
  );
  expect(invoke).toHaveBeenCalledWith("hwapex_update_binding", {
    localAccountName: "MisakaMikoto008",
    syncRank: false,
  });

  await click(button("立即同步"));
  expect(invoke).toHaveBeenCalledWith("hwapex_sync_now", undefined);
  await click(button("退出登录"));
  expect(invoke).toHaveBeenCalledWith("hwapex_logout", undefined);
});

test("publishing an enabled account also makes it primary", async () => {
  const unpublished: HwapexStatus = {
    ...loggedIn,
    bindings: loggedIn.bindings.map((binding) => ({
      ...binding,
      is_primary: false,
      is_published: false,
    })),
  };
  await render(unpublished);

  await click(
    container.querySelector('[aria-label="在排位榜公开 · MisakaMikoto008"]')!,
  );
  expect(invoke).toHaveBeenCalledWith("hwapex_update_binding", {
    localAccountName: "MisakaMikoto008",
    isPublished: true,
    isPrimary: true,
  });
});

test("disabled sync hides primary and publishing controls without unbinding", async () => {
  const disabled: HwapexStatus = {
    ...loggedIn,
    bindings: loggedIn.bindings.map((binding) => ({
      ...binding,
      sync_rank: false,
    })),
  };
  await render(disabled);

  expect(
    container.querySelector(
      '[aria-label="同步段位到 HWAPEX · MisakaMikoto008"]',
    ),
  ).not.toBeNull();
  expect(
    container.querySelector('[aria-label="设为主号 · MisakaMikoto008"]'),
  ).toBeNull();
  expect(
    container.querySelector('[aria-label="在排位榜公开 · MisakaMikoto008"]'),
  ).toBeNull();
});
