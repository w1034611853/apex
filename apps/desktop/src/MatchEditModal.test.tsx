import { expect, test, vi } from "vitest";
import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import MatchEditModal from "./MatchEditModal";
import { Row, sample } from "./data";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  convertFileSrc: vi.fn(),
}));
vi.mock("./data", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./data")>()),
  desktop: true,
}));
vi.mock("antd", async (importOriginal) => {
  const antd = await importOriginal<typeof import("antd")>();
  return {
    ...antd,
    Modal: ({ children, open }: { children: ReactNode; open: boolean }) =>
      open ? <div>{children}</div> : null,
  };
});

test("match edit modal shows the review reason and all editable fields", () => {
  const match = structuredClone(sample[0]) as Row;
  match.game.needs_review = true;
  match.game.review_note = "缺少结算排名或伤害";
  const markup = renderToStaticMarkup(
    <MatchEditModal
      match={match}
      open
      onClose={() => {}}
      onSaved={() => {}}
    />,
  );
  expect(markup).toContain("缺少结算排名或伤害");
  for (const label of [
    "地图",
    "传奇",
    "排名",
    "击杀",
    "助攻",
    "击倒",
    "伤害",
    "段位",
    "总 RP",
    "RP 变化",
    "账号名称",
  ])
    expect(markup).toContain(label);
});

