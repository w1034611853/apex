import { expect, test, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { ReactNode } from "react";
import { AccountManager } from "./main";

vi.mock("antd", async (importOriginal) => {
  const antd = await importOriginal<typeof import("antd")>();
  return {
    ...antd,
    Modal: ({ children, open }: { children: ReactNode; open: boolean }) =>
      open ? <div>{children}</div> : null,
    Popconfirm: ({
      children,
      okButtonProps,
    }: {
      children: ReactNode;
      okButtonProps?: { loading?: boolean };
    }) => (
      <div>
        {children}
        <button
          className={okButtonProps?.loading ? "ant-btn-loading" : undefined}
        >
          确认删除
        </button>
      </div>
    ),
  };
});

test("unclassified account confirmation does not start in a loading state", () => {
  const markup = renderToStaticMarkup(
    <AccountManager
      open
      close={() => {}}
      accounts={[
        {
          account_name: "",
          match_count: 18,
          latest_started_at: 1,
          latest_rank_tier: null,
          latest_rank_points: null,
        },
      ]}
      onChanged={async () => {}}
    />,
  );
  expect(markup).toContain("未归类账号");
  expect(markup).toContain("确认删除");
  expect(markup).not.toContain("ant-btn-loading");
});
