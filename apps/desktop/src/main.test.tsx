import { expect, test } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import {
  MapBackdrop,
  Overview,
  RecordingStatusCard,
  Replay,
  replayMatchTime,
  replayMediaTime,
  TacticalViewSwitcher,
  pages,
  tacticalViewReducer,
} from "./main";
import { sample, type Review, type Row } from "./data";

test("recording page keeps status without historical video import controls", () => {
  expect(pages[2]).toBe("录制与监控");
  const markup = renderToStaticMarkup(
    <RecordingStatusCard
      reload={() => {}}
      version="0.7.2"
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

test("overview exposes the live lobby rank as an account RP anchor", () => {
  const rows = structuredClone(sample.slice(0, 1)) as Row[];
  rows[0].game.account_name = "account-a";
  rows[0].game.ended_at = rows[0].game.started_at;
  const markup = renderToStaticMarkup(
    <Overview
      rows={rows}
      accountKey="account-a"
      open={() => {}}
      edit={() => {}}
      lobbyAnchor={{
        accountName: "account-a",
        rankTier: "白金 II",
        rankPoints: 10000,
        observedAt: rows[0].game.started_at + 1000,
      }}
    />,
  );
  expect(markup).toContain("大厅实时段位");
  expect(markup).toContain("白金 II");
  expect(markup).toContain("10000 RP");
  expect(markup).toContain("大厅实时总 RP 锚点");
});

test("second match playback maps logical time to the original absolute media range", () => {
  expect(replayMediaTime(0, 1_200_000)).toBe(1_200_000);
  expect(replayMediaTime(50_000, 1_200_000)).toBe(1_250_000);
  expect(replayMatchTime(1_250_000, 600_000, 1_200_000)).toBe(50_000);
  expect(replayMatchTime(1_800_000, 600_000, 1_200_000)).toBe(600_000);
  expect(replayMatchTime(1_250_000, 2_100_000, null)).toBe(1_250_000);
});

test("replay renders detected R1-R6 controls and timeline analysis", () => {
  const review = structuredClone(sample[0]) as Review;
  review.ring_zones = Array.from({ length: 6 }, (_, index) => ({
    ...review.ring_zones[0],
    round: index + 1,
    radius: 420 - index * 60,
    timestamp_ms: index * 100000,
  }));
  const markup = renderToStaticMarkup(<Replay r={review} />);
  for (let round = 1; round <= 6; round++) {
    expect(markup).toContain(`R${round}`);
  }
  for (const text of [
    "跟随时间轴",
    "显示全部",
    "毒圈轮次分析",
    "跑毒中（圈外）",
    "旧记录",
  ]) {
    expect(markup).toContain(text);
  }
});

test("overview labels modes and replay conditionally renders squad cards", () => {
  const ranked = structuredClone(sample[0]) as Review;
  const empty = renderToStaticMarkup(<Replay r={ranked} />);
  expect(empty).not.toContain("本局小队战绩");

  ranked.squad_members = [
    {
      player_name: "Local",
      legend: "Wraith",
      is_local: true,
      kills: 5,
      assists: 2,
      knocks: 3,
      damage: 1800,
      survival_time_s: 788,
    },
    {
      player_name: "Teammate",
      legend: "Horizon",
      is_local: false,
      kills: 2,
      assists: 4,
      knocks: 1,
      damage: 900,
      survival_time_s: 788,
    },
  ];
  const squad = renderToStaticMarkup(<Replay r={ranked} />);
  expect(squad).toContain("本局小队战绩");
  expect(squad).toContain("Local");
  expect(squad).toContain("Teammate");
  expect(squad).toContain("本人");
  expect(squad).toContain("1,800");

  const pubs = structuredClone(sample[0]) as Row;
  pubs.game.mode = "pubs";
  pubs.stats = {
    ...pubs.stats!,
    rank_tier: null,
    rank_points: null,
    rp_delta: 0,
  };
  const rankedRow = structuredClone(sample[0]) as Row;
  const overview = renderToStaticMarkup(
    <Overview rows={[rankedRow, pubs]} open={() => {}} edit={() => {}} />,
  );
  expect(overview).toContain("全部模式");
  expect(overview).toContain("普通匹配");
  expect(overview).toContain("混战/娱乐");
  expect(overview).toContain("仅统计排位赛对局");
});
