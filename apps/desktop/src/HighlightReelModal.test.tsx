// @vitest-environment jsdom
import { act, type ReactElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import HighlightReelModal, {
  planHighlightReel,
  type HighlightReelEvent,
} from "./HighlightReelModal";
import type { Hit } from "./data";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

let root: Root | undefined;
let container: HTMLDivElement | undefined;

const hits = [
  {
    id: "kill-1",
    timestamp_ms: 30_000,
    kind: "kill",
    map_x: null,
    map_y: null,
  },
  {
    id: "knock-1",
    timestamp_ms: 32_000,
    kind: "knock",
    map_x: null,
    map_y: null,
  },
  {
    id: "assist-1",
    timestamp_ms: 65_000,
    kind: "assist",
    map_x: null,
    map_y: null,
  },
] as Hit[];

function event(id: string, tsS: number, kind = "kill"): HighlightReelEvent {
  return { id, tsS, kind, label: kind };
}

async function render(element: ReactElement) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root!.render(element);
    await Promise.resolve();
  });
}

function button(text: string) {
  const found = Array.from(document.querySelectorAll("button")).find(
    (candidate) =>
      candidate.textContent
        ?.replace(/\s/g, "")
        .includes(text.replace(/\s/g, "")),
  );
  expect(found, `button ${text}`).toBeDefined();
  return found!;
}

async function click(element: Element) {
  await act(async () => {
    element.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await Promise.resolve();
  });
}

async function changeInput(label: string, value: number) {
  const input = document.querySelector<HTMLInputElement>(
    `input[aria-label="${label}"]`,
  )!;
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    "value",
  )!.set!;
  await act(async () => {
    setter.call(input, String(value));
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
    await Promise.resolve();
  });
}

function modal(events: Hit[] = hits) {
  return (
    <HighlightReelModal
      open
      videoPath={"G:\\recordings\\match.mp4"}
      durationMs={120_000}
      events={events}
      onClose={() => {}}
    />
  );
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
  if (root) {
    const current = root;
    root = undefined;
    await act(async () => current.unmount());
  }
  container?.remove();
  container = undefined;
  document.body.innerHTML = "";
  vi.clearAllMocks();
});

test("planner sorts events, merges rapid kills and clamps both boundaries", () => {
  const clips = planHighlightReel(
    [event("late", 40), event("a", 30), event("b", 31), event("c", 32)],
    60,
  );
  expect(clips).toHaveLength(1);
  expect(clips[0].startS).toBe(22);
  expect(clips[0].endS).toBe(44);
  expect(clips[0].eventCount).toBe(4);
  expect(clips[0].events.map((item) => item.tsS)).toEqual([30, 31, 32, 40]);

  expect(planHighlightReel([event("zero", 0)], 60)[0].startS).toBe(0);
  expect(planHighlightReel([event("end", 60)], 60)[0].endS).toBe(60);
});

test("quick filters and buffering controls recalculate merged clips and total duration", async () => {
  await render(modal());
  expect(
    document.querySelector(".highlight-reel-summary")?.textContent,
  ).toContain("已选 2 个高光");
  expect(
    document.querySelector(".highlight-reel-summary")?.textContent,
  ).toContain("智能合并为 1 段 · 预计成片 00:14");

  await click(button("仅击杀"));
  expect(
    document.querySelector(".highlight-reel-summary")?.textContent,
  ).toContain("已选 1 个高光");
  expect(
    document.querySelector(".highlight-reel-summary")?.textContent,
  ).toContain("预计成片 00:12");

  await click(button("全选战斗事件"));
  await changeInput("事件前缓冲（秒）", 2);
  expect(
    document.querySelector(".highlight-reel-summary")?.textContent,
  ).toContain("智能合并为 2 段 · 预计成片 00:14");

  await changeInput("相邻合并阈值（秒）", 30);
  expect(
    document.querySelector(".highlight-reel-summary")?.textContent,
  ).toContain("智能合并为 1 段 · 预计成片 00:41");

  await click(button("清空"));
  expect(
    document.querySelector(".highlight-reel-summary")?.textContent,
  ).toContain("已选 0 个高光");
  expect(button("导出高光 MP4").hasAttribute("disabled")).toBe(true);
});

test("export invokes IPC with selected events and displays the saved path", async () => {
  vi.mocked(invoke).mockResolvedValue({
    output_path: "G:\\recordings\\highlights\\match_highlight_1.mp4",
    clip_count: 1,
    duration_sec: 14,
    bytes_written: 12345,
  });
  await render(modal());
  await click(button("导出高光 MP4"));

  expect(invoke).toHaveBeenNthCalledWith(1, "export_highlight_reel", {
    sourceVideo: "G:\\recordings\\match.mp4",
    durationSec: 120,
    events: [
      { ts_s: 30, kind: "kill", label: "击杀" },
      { ts_s: 32, kind: "knock", label: "击倒" },
    ],
    prePaddingS: 8,
    postPaddingS: 4,
    mergeGapS: 2,
  });
  expect(document.body.textContent).toContain(
    "G:\\recordings\\highlights\\match_highlight_1.mp4",
  );

  await click(button("打开文件夹"));
  expect(invoke).toHaveBeenNthCalledWith(2, "reveal_file_in_explorer", {
    path: "G:\\recordings\\highlights\\match_highlight_1.mp4",
  });
});

test("export failures remain readable in the modal", async () => {
  vi.mocked(invoke).mockRejectedValue(new Error("所选时间范围内没有视频样本"));
  await render(modal());
  await click(button("导出高光 MP4"));
  expect(document.querySelector(".ant-alert-error")?.textContent).toContain(
    "所选时间范围内没有视频样本",
  );
});

test("a custom timestamp can be selected without automatic events", async () => {
  await render(modal([]));
  await changeInput("自定义高光秒数", 42);
  await click(button("添加"));
  expect(
    document.querySelector(".highlight-reel-summary")?.textContent,
  ).toContain("已选 1 个高光");
  expect(document.body.textContent).toContain("00:34 – 00:46");
});

test("two bookmarks without kills are selected and can create a reel", async () => {
  vi.mocked(invoke).mockResolvedValue({
    output_path: "bookmarks.mp4",
    clip_count: 2,
    duration_sec: 24,
    bytes_written: 12345,
  });
  await render(
    modal([
      {
        ...hits[2],
        id: "bookmark-1",
        timestamp_ms: 30_000,
        kind: "bookmark",
        label: "同一精彩标签",
      },
      {
        ...hits[2],
        id: "bookmark-2",
        timestamp_ms: 65_000,
        kind: "bookmark",
        label: "同一精彩标签",
      },
    ]),
  );
  expect(
    document.querySelector(".highlight-reel-summary")?.textContent,
  ).toContain("已选 2 个高光");
  expect(document.body.textContent).toContain("含高光书签");
  expect(document.body.textContent).toContain("同一精彩标签");
  await click(button("导出高光 MP4"));
  expect(invoke).toHaveBeenCalledWith(
    "export_highlight_reel",
    expect.objectContaining({
      events: [
        { ts_s: 30, kind: "bookmark", label: "同一精彩标签" },
        { ts_s: 65, kind: "bookmark", label: "同一精彩标签" },
      ],
    }),
  );
});

test("second imported match uses original timestamps for automatic and manual clips", async () => {
  await render(
    <HighlightReelModal
      open
      videoPath="original.mp4"
      durationMs={600000}
      offsetMs={1200000}
      events={[{ ...hits[0], timestamp_ms: 1250000 }]}
      onClose={() => {}}
    />,
  );
  expect(document.body.textContent).toContain("20:42 – 20:54");
  await changeInput("自定义高光秒数", 50);
  await click(button("添加"));
  await click(button("导出高光 MP4"));
  expect(invoke).toHaveBeenCalledWith(
    "export_highlight_reel",
    expect.objectContaining({
      durationSec: 1800,
      events: [
        expect.objectContaining({ ts_s: 1250 }),
        expect.objectContaining({ ts_s: 1250 }),
      ],
    }),
  );
});

test("unverified legacy import uses the entire media timeline and warns before manual entry", async () => {
  await render(
    <HighlightReelModal
      open
      videoPath="legacy.mp4"
      durationMs={600000}
      offsetMs={null}
      mediaDurationMs={2100000}
      events={[{ ...hits[0], timestamp_ms: 1250000 }]}
      onClose={() => {}}
    />,
  );
  expect(document.body.textContent).toContain("原片绝对时间");
  await changeInput("自定义高光秒数", 1250);
  await click(button("添加"));
  await click(button("导出高光 MP4"));
  expect(invoke).toHaveBeenCalledWith(
    "export_highlight_reel",
    expect.objectContaining({
      durationSec: 2100,
      events: [
        expect.objectContaining({ ts_s: 1250 }),
        expect.objectContaining({ ts_s: 1250 }),
      ],
    }),
  );
});
test("unknown offset without media metadata cannot export", async () => {
  await render(
    <HighlightReelModal
      open
      videoPath="legacy.mp4"
      durationMs={600000}
      offsetMs={null}
      events={hits}
      onClose={() => {}}
    />,
  );
  expect(button("导出高光 MP4").hasAttribute("disabled")).toBe(true);
});
