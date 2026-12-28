// @vitest-environment jsdom
import { useState } from "react";
import { act } from "react";
import { createRoot, Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import CommunityActivationModal from "./CommunityActivationModal";
import SettingsPage from "./SettingsPage";
import { DEFAULT_PREFERENCES } from "./settings";
import { trackVersionClick, useVersionGesture } from "./versionGesture";
import type { HwapexStatus } from "./HwapexSyncCard";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));
vi.mock("@tauri-apps/plugin-autostart", () => ({
  enable: vi.fn(),
  disable: vi.fn(),
  isEnabled: vi.fn(() => Promise.resolve(false)),
}));
vi.mock("./data", () => ({ desktop: true }));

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

function Harness({ checkUpdates }: { checkUpdates: () => void }) {
  const [settings, configure] = useState(DEFAULT_PREFERENCES);
  const [activationOpen, setActivationOpen] = useState(false);
  const onVersionClick = useVersionGesture(checkUpdates, () =>
    setActivationOpen(true),
  );
  return (
    <>
      <SettingsPage
        settings={settings}
        loaded
        save={() => {}}
        configure={configure}
        version="0.5.5"
        checkUpdates={checkUpdates}
        checkingUpdates={false}
        onVersionClick={onVersionClick}
        openOnboarding={() => {}}
      />
      <CommunityActivationModal
        open={activationOpen}
        onClose={() => setActivationOpen(false)}
        onUnlocked={() => {
          configure((current) => ({ ...current, hwapex_unlocked: true }));
          setActivationOpen(false);
        }}
      />
    </>
  );
}

let root: Root;
let container: HTMLDivElement;

async function renderHarness(checkUpdates = vi.fn()) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(<Harness checkUpdates={checkUpdates} />);
    await Promise.resolve();
  });
  return checkUpdates;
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

async function openActivation() {
  const version = Array.from(container.querySelectorAll(".ant-tag")).find(
    (element) => element.textContent?.includes("当前版本 v0.5.5"),
  );
  expect(version).toBeDefined();
  for (let count = 0; count < 5; count += 1) await click(version!);
  expect(document.body.textContent).toContain("输入社区认证码");
}

async function enterCode(code: string) {
  const input = document.querySelector<HTMLInputElement>(
    '.ant-modal input[placeholder="HWAP-XXXX-XXXX"]',
  );
  expect(input).not.toBeNull();
  const setValue = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    "value",
  )!.set!;
  await act(async () => {
    setValue.call(input, code);
    input!.dispatchEvent(new Event("input", { bubbles: true }));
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
  vi.mocked(invoke).mockImplementation((command) =>
    Promise.resolve(command === "hwapex_sync_status" ? loggedOut : undefined),
  );
});

afterEach(async () => {
  if (root) await act(async () => root.unmount());
  document.body.innerHTML = "";
  vi.clearAllMocks();
});

test("locked settings never mount or query the cloud sync card", async () => {
  await renderHarness();
  expect(container.querySelector(".hwapex-sync-card")).toBeNull();
  expect(container.textContent).not.toContain("HWAPEX");
  expect(invoke).not.toHaveBeenCalledWith("hwapex_sync_status");
});

test("five version clicks open activation without checking for updates", async () => {
  const checkUpdates = await renderHarness();
  await openActivation();
  expect(checkUpdates).not.toHaveBeenCalled();
  expect(invoke).not.toHaveBeenCalledWith(
    "verify_community_activation_code",
    expect.anything(),
  );
});

test("successful verification reveals the card and can hide it again", async () => {
  await renderHarness();
  await openActivation();
  await enterCode(" hwap-community-code ");
  await click(button("验证并解锁"));

  expect(invoke).toHaveBeenCalledWith("verify_community_activation_code", {
    code: " hwap-community-code ",
  });
  expect(container.querySelector(".hwapex-sync-card")).not.toBeNull();
  expect(container.textContent).toContain("HWAPEX 云同步");
  expect(document.body.textContent).not.toContain("输入社区认证码");

  await click(button("隐藏入口"));
  expect(invoke).toHaveBeenCalledWith("set_hwapex_unlocked", {
    unlocked: false,
  });
  expect(container.querySelector(".hwapex-sync-card")).toBeNull();
});

test("failed verification keeps the card hidden and shows the error", async () => {
  vi.mocked(invoke).mockImplementation((command) => {
    if (command === "verify_community_activation_code")
      return Promise.reject("认证码无效或已过期");
    return Promise.resolve(
      command === "hwapex_sync_status" ? loggedOut : undefined,
    );
  });
  await renderHarness();
  await openActivation();
  await enterCode("expired");
  await click(button("验证并解锁"));

  expect(document.body.textContent).toContain("认证码无效或已过期");
  expect(container.querySelector(".hwapex-sync-card")).toBeNull();
});

test("version gesture expires clicks outside the three-second window", () => {
  const previous = [1500, 2000, 2500, 3000];
  expect(trackVersionClick(previous, 4500).triggered).toBe(true);
  expect(trackVersionClick(previous, 4501).triggered).toBe(false);
});
