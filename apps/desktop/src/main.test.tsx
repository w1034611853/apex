import { expect, test } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import {
  MapBackdrop,
  Overview,
  TacticalViewSwitcher,
  tacticalViewReducer,
} from "./main";
import { sample } from "./data";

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
  const header = markup.slice(
    markup.indexOf("<thead"),
    markup.indexOf("</thead>"),
  );
  expect(header.indexOf(">时间<")).toBeLessThan(header.indexOf(">账号<"));
  expect(header.indexOf(">账号<")).toBeLessThan(header.indexOf(">地图<"));
});
