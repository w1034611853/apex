import { expect, test } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import {
  MapBackdrop,
  Overview,
  RecordingStatusCard,
  TacticalViewSwitcher,
  pages,
  tacticalViewReducer,
} from "./main";
import { sample, type Row } from "./data";

test("recording page keeps status without historical video import controls", () => {
  expect(pages[2]).toBe("录制与监控");
  const markup = renderToStaticMarkup(
    <RecordingStatusCard
      reload={() => {}}
      version="0.5.2"
      checkUpdates={() => {}}
      checkingUpdates={false}
    />,
  );
  expect(markup).toContain("运行状态");
  expect(markup).toContain("载入演示数据");
  expect(markup).not.toContain("导入历史旧录像");
  expect(markup).not.toContain("批量重建账号基础数据");
  expect(markup).not.toContain("模拟实时引擎");
});

test("map data URL stays below transparent review and heatmap overlays", () => {
  const mapDataUrl = "data:image/jpeg;base64,/9j/4AAQSkZJRg==";
  const markup = renderToStaticMarkup(
    <svg>
      <MapBackdrop mapDataUrl={mapDataUrl} />
      <polyline points="0,0 100,100" fill="none" />
      <rect x={0} y={0} width={1000} height={1000} fill="none" />
    </svg>,
  );
  expect(markup).toContain(`href="${mapDataUrl}"`);
  expect(markup).toContain(`xlink:href="${mapDataUrl}"`);
  expect(markup.indexOf("<image")).toBeLessThan(markup.indexOf("<polyline"));
  expect(markup).not.toMatch(
    /<rect[^>]*fill="(?!none|transparent)[^"]*"[^>]*>/,
  );
});

test("unified tactical page switches between single replay and multi-match heatmap", () => {
  const single = renderToStaticMarkup(
    <TacticalViewSwitcher value="单局轨迹复盘" onChange={() => {}} />,
  );
  const heatmap = renderToStaticMarkup(
    <TacticalViewSwitcher value="多局热力图" onChange={() => {}} />,
  );
  for (const markup of [single, heatmap]) {
    expect(markup).toContain("单局轨迹复盘");
    expect(markup).toContain("多局热力图");
  }
  expect(tacticalViewReducer("单局轨迹复盘", "toggle")).toBe("多局热力图");
  expect(tacticalViewReducer("多局热力图", "toggle")).toBe("单局轨迹复盘");
  expect(tacticalViewReducer("多局热力图", "单局轨迹复盘")).toBe(
    "单局轨迹复盘",
  );
});

test("match history renders account names and a muted unclassified fallback", () => {
  const named = {
    ...sample[0],
    game: { ...sample[0].game, account_name: "MisakaMikoto008" },
  };
  const legacy = {
    ...sample[1],
    game: { ...sample[1].game, account_name: "" },
  };
  const markup = renderToStaticMarkup(
    <Overview rows={[named, legacy]} open={() => {}} edit={() => {}} />,
  );
  expect(markup).toContain("MisakaMikoto008");
  expect(markup).toContain("未归类");
  expect(markup).toContain("RP 趋势");
  expect(markup).toContain("请选择单个账号");
  expect(markup).not.toContain("rp-trend-chart");
  const single = renderToStaticMarkup(
    <Overview rows={[named]} open={() => {}} edit={() => {}} />,
  );
  expect(single).toContain("rp-trend-chart");
  expect(markup).toContain("核对");
  expect(markup).not.toContain("编辑 / 核对");
  const header = markup.slice(
    markup.indexOf("<thead"),
    markup.indexOf("</thead>"),
  );
  expect(header.indexOf(">时间<")).toBeLessThan(header.indexOf(">账号<"));
  expect(header.indexOf(">账号<")).toBeLessThan(header.indexOf(">地图<"));
});

test("overview renders an absolute RP route when a total RP anchor exists", () => {
  const rows = structuredClone(sample.slice(0, 2)) as Row[];
  rows[0].stats!.rank_points = 3100;
  rows[1].stats!.rank_points = null;
  const markup = renderToStaticMarkup(
    <Overview
      rows={rows}
      accountKey="ranked-account"
      open={() => {}}
      edit={() => {}}
    />,
  );

  expect(markup).toContain("RP 趋势");
  expect(markup).toContain("初始");
  expect(markup).toContain("当前");
  expect(markup).toContain("净变化");
  expect(markup).toContain("白银");
  expect(markup).not.toContain("设初始分");
});
