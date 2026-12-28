import { expect, test } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import BatchImportCard, { buildBatchImportRequest } from "./BatchImportCard";

test("batch import payload includes GPU acceleration and concurrency", () => {
  expect(
    buildBatchImportRequest({
      folder: "  D:\\Recordings  ",
      account: "  MisakaMikoto6606  ",
      fps: 4,
      skipExisting: true,
      aspectMode: "auto",
      hardwareAccel: false,
      concurrency: 6,
    }),
  ).toEqual({
    folderPath: "D:\\Recordings",
    accountOverride: "MisakaMikoto6606",
    fps: 4,
    skipExisting: true,
    aspectMode: "auto",
    hardwareAccel: false,
    concurrency: 6,
  });
});

test("batch card exposes GPU and concurrency controls", () => {
  const markup = renderToStaticMarkup(
    <BatchImportCard refreshAll={async () => {}} />,
  );
  expect(markup).toContain("显卡硬件解码加速（GPU 硬解）");
  expect(markup).toContain("并发处理数");
  expect(markup).toContain("自动 (推荐)");
  expect(markup).toContain("6 线程");
});
