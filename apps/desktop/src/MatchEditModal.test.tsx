// @vitest-environment jsdom
import { expect, test, vi } from "vitest";
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import MatchEditModal from "./MatchEditModal";
import { deleteMatch, Row, sample } from "./data";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  convertFileSrc: vi.fn(),
}));
vi.mock("./data", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./data")>()),
  deleteMatch: vi.fn(),
  desktop: true,
}));
vi.mock("antd", async (importOriginal) => {
  const antd = await importOriginal<typeof import("antd")>();
  return {
    ...antd,
    Modal: ({
      children,
      footer,
      open,
    }: {
      children: ReactNode;
      footer?: ReactNode;
      open: boolean;
    }) =>
      open ? (
        <div>
          {children}
          {footer}
        </div>
      ) : null,
    Popconfirm: ({
      children,
      description,
      onConfirm,
    }: {
      children: ReactNode;
      description?: ReactNode;
      onConfirm?: () => void;
    }) => (
      <div>
        {description}
        {children}
        <button onClick={onConfirm}>确认删除</button>
      </div>
    ),
  };
});

test("match edit modal shows the review reason and all editable fields", () => {
  const match = structuredClone(sample[0]) as Row;
  match.game.needs_review = true;
  match.game.review_note = "缺少结算排名或伤害";
  const markup = renderToStaticMarkup(
    <MatchEditModal match={match} open onClose={() => {}} onSaved={() => {}} />,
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

test("delete confirmation defaults to removing video and refreshes after deletion", async () => {
  vi.mocked(deleteMatch).mockResolvedValue(true);
  const onSaved = vi.fn(async () => {});
  const onClose = vi.fn();
  const container = document.body.appendChild(document.createElement("div"));
  const root = createRoot(container);
  await act(async () => {
    root.render(
      <MatchEditModal
        match={structuredClone(sample[0]) as Row}
        open
        onClose={onClose}
        onSaved={onSaved}
      />,
    );
  });

  const checkbox = container.querySelector<HTMLInputElement>(
    'input[type="checkbox"]',
  );
  expect(checkbox?.checked).toBe(true);
  expect(container.textContent).toContain("同时删除本地录像文件");
  const confirm = Array.from(container.querySelectorAll("button")).find(
    (button) => button.textContent === "确认删除",
  );
  expect(confirm).toBeDefined();
  await act(async () => {
    confirm!.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await Promise.resolve();
  });

  expect(onSaved).toHaveBeenCalledWith(sample[0].game.account_name);
  expect(onClose).toHaveBeenCalledOnce();
  expect(deleteMatch).toHaveBeenCalledWith(sample[0].game.id, true);
  await act(async () => root.unmount());
  container.remove();
});

test.each([true, false])(
  "import defaults to keeping the original (shared %s)",
  async (shared) => {
    const match = structuredClone(sample[0]) as Row;
    Object.assign(match.game, {
      capture: "import",
      shared_video: shared,
      video_path: "D:/original.mp4",
    });
    const container = document.body.appendChild(document.createElement("div"));
    const root = createRoot(container);
    await act(async () =>
      root.render(
        <MatchEditModal
          match={match}
          open
          onClose={() => {}}
          onSaved={() => {}}
        />,
      ),
    );
    const checkbox = container.querySelector<HTMLInputElement>(
      'input[type="checkbox"]',
    )!;
    expect(checkbox.checked).toBe(false);
    expect(checkbox.disabled).toBe(shared);
    expect(container.textContent).toContain("D:/original.mp4");
    if (shared) expect(container.textContent).toContain("多局共用");
    await act(async () => root.unmount());
    container.remove();
  },
);
