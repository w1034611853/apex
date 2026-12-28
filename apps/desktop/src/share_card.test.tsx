import { afterEach, expect, test, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import {
  ShareCardBody,
  copySharePng,
  saveSharePngBlob,
} from "./ShareCardModal";
import { formatMatchDuration, shareCardLayout } from "./share_card";
import { highlightClipWindow } from "./HighlightClipper";
import { Review, sample } from "./data";

const review = sample[0] as Review;

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test("share card layout promotes a win and computes tactical stats", () => {
  const model = shareCardLayout(review);
  expect(model.placement).toBe("#1");
  expect(model.placementLabel).toBe("冠军");
  expect(model.placementTone).toBe("gold");
  expect(model.rp).toBe("+168 RP");
  expect(model.rpTone).toBe("positive");
  expect(model.account).toBe("演示账号");
  expect(model.stats).toEqual([
    { label: "击杀", value: 4 },
    { label: "助攻", value: 2 },
    { label: "击倒", value: 4 },
    { label: "伤害", value: 2318 },
    { label: "存活 / 录像时长", value: "21:00" },
  ]);
  expect(formatMatchDuration(3671)).toBe("1:01:11");
});

test("privacy layout and top-five treatment update without changing match data", () => {
  const hidden = shareCardLayout(review, true);
  expect(hidden.account).toBe("账号已隐藏");
  expect(review.game.account_name).toBe("演示账号");
  const topFive: Review = {
    ...review,
    stats: { ...review.stats!, placement: 3 },
  };
  expect(shareCardLayout(topFive).placementLabel).toBe("TOP 5");
  expect(shareCardLayout(topFive).placementTone).toBe("silver");
});

test("modal body exposes privacy, teammate, and preview controls", () => {
  const markup = renderToStaticMarkup(
    <ShareCardBody
      hideAccount={false}
      includeTeammates={false}
      preview=""
      rendering={false}
      onHideAccount={() => {}}
      onIncludeTeammates={() => {}}
    />,
  );
  for (const text of ["隐藏账号名", "显示队友轨迹", "1200 × 720"])
    expect(markup).toContain(text);
  expect(markup).toContain("aria-busy");
});

test("copy export writes a PNG clipboard item", async () => {
  const write = vi.fn(async (_items: ClipboardItem[]) => {});
  class ClipboardItemMock {
    constructor(public items: Record<string, Blob>) {}
  }
  vi.stubGlobal("navigator", { clipboard: { write } });
  vi.stubGlobal("ClipboardItem", ClipboardItemMock);
  const blob = new Blob(["png"], { type: "image/png" });
  await copySharePng(blob);
  expect(write).toHaveBeenCalledOnce();
  const item = write.mock.calls[0]![0][0] as unknown as ClipboardItemMock;
  expect(item.items["image/png"]).toBe(blob);
});

test("copy export explains the save fallback when clipboard is unavailable", async () => {
  vi.stubGlobal("navigator", {});
  await expect(copySharePng(new Blob())).rejects.toThrow("保存 PNG");
});

test("save export sends PNG bytes and match id to the native command", async () => {
  let command = "";
  let args: Record<string, unknown> | undefined;
  const invoke = async <T,>(
    name: string,
    payload?: Record<string, unknown>,
  ) => {
    command = name;
    args = payload;
    return "G:/exports/demo-0_share.png" as T;
  };
  const blob = new Blob([new Uint8Array([137, 80, 78, 71])], {
    type: "image/png",
  });
  await expect(saveSharePngBlob(blob, "demo-0", invoke)).resolves.toBe(
    "G:/exports/demo-0_share.png",
  );
  expect(command).toBe("save_share_png");
  expect(args?.matchId).toBe("demo-0");
  expect(args?.bytes).toEqual([137, 80, 78, 71]);
});

test("highlight windows use event lead-in and follow-through with zero clamping", () => {
  expect(highlightClipWindow(60_000)).toEqual({ startSec: 50, endSec: 65 });
  expect(highlightClipWindow(5_000)).toEqual({ startSec: 0, endSec: 10 });
  expect(highlightClipWindow(60_000, 20_000, 10_000)).toEqual({
    startSec: 40,
    endSec: 70,
  });
});

test("highlight windows respect source duration and the three-minute cap", () => {
  expect(highlightClipWindow(119_000, 20_000, 10_000, 120_000)).toEqual({
    startSec: 99,
    endSec: 120,
  });
  expect(highlightClipWindow(60_000, 0, 300_000)).toEqual({
    startSec: 60,
    endSec: 240,
  });
});
