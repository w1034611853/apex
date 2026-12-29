import { useEffect, useRef } from "react";
import {
  init,
  use,
  type EChartsCoreOption,
  type EChartsType,
} from "echarts/core";
import { LineChart } from "echarts/charts";
import {
  GridComponent,
  MarkLineComponent,
  TooltipComponent,
} from "echarts/components";
import { CanvasRenderer } from "echarts/renderers";
import { rankForRp, rankTiers, type RpTrend } from "./rpTrend";

use([
  LineChart,
  GridComponent,
  TooltipComponent,
  MarkLineComponent,
  CanvasRenderer,
]);

const number = new Intl.NumberFormat("zh-CN");
const signed = (value: number) =>
  `${value > 0 ? "+" : ""}${number.format(value)}`;
const escapeHtml = (value: string) =>
  value.replace(
    /[&<>"']/g,
    (character) =>
      ({
        "&": "&amp;",
        "<": "&lt;",
        ">": "&gt;",
        '"': "&quot;",
        "'": "&#39;",
      })[character]!,
  );

export function RpTrendChart({ trend }: { trend: RpTrend }) {
  const container = useRef<HTMLDivElement>(null);
  const chart = useRef<EChartsType | null>(null);

  useEffect(() => {
    if (!container.current) return;
    const instance = init(container.current, undefined, { renderer: "canvas" });
    chart.current = instance;
    const observer = new ResizeObserver(() => instance.resize());
    observer.observe(container.current);
    return () => {
      observer.disconnect();
      instance.dispose();
      chart.current = null;
    };
  }, []);

  useEffect(() => {
    chart.current?.setOption(chartOption(trend), { notMerge: true });
  }, [trend]);

  return (
    <div
      ref={container}
      className="rp-trend-chart"
      role="img"
      aria-label="RP 趋势图"
    />
  );
}

export function chartOption(trend: RpTrend): EChartsCoreOption {
  const values = trend.points.map((point) => point.rp);
  const versions = [
    ...new Set(
      trend.points.map((point) => point.rankTableVersion ?? "current_v2"),
    ),
  ];
  const actualMin = Math.min(...values);
  const actualMax = Math.max(...values);
  const span = actualMax - actualMin;
  const padding = Math.max(60, span * 0.16);
  const proximity = Math.max(250, span * 0.25);
  const nearbyTiers =
    trend.mode === "relative"
      ? []
      : rankTiers
          .slice(1)
          .filter(
            (tier) =>
              tier.rp >= actualMin - proximity &&
              tier.rp <= actualMax + proximity,
          );
  const min = Math.floor(
    Math.min(actualMin - padding, ...nearbyTiers.map((tier) => tier.rp - 40)),
  );
  const max = Math.ceil(
    Math.max(actualMax + padding, ...nearbyTiers.map((tier) => tier.rp + 40)),
  );
  const labels = trend.points.map((point) => {
    if (point.lobby) return "大厅实时";
    if (!point.row) return "初始";
    const date = new Date(point.row.game.started_at).toLocaleDateString(
      "zh-CN",
      {
        month: "2-digit",
        day: "2-digit",
      },
    );
    return `#${point.matchNumber}\n${date}`;
  });
  const tooltipFormatter = (params: unknown) => {
    const items = params as { dataIndex: number; value?: number | null }[];
    const item = Array.isArray(items)
      ? (items.find((entry) => entry.value != null) ?? items[0])
      : items;
    const point = trend.points[item?.dataIndex ?? 0];
    if (!point) return "";
    const tier =
      trend.mode === "relative"
        ? null
        : rankForRp(
            point.rp,
            point.row?.stats?.rank_tier,
            point.rankTableVersion,
          );
    const total = `<div class="rp-tooltip-total">${number.format(point.rp)} RP${
      tier
        ? ` <span style="color:${tier.color}">${escapeHtml(tier.name)}</span>`
        : ""
    }</div>`;
    if (!point.row)
      return `<div class="rp-tooltip-title">${point.lobby ? "大厅实时总 RP" : "初始段位分"}</div>${total}`;
    const { game, stats } = point.row;
    const delta = stats?.rp_delta;
    return [
      `<div class="rp-tooltip-title">${new Date(game.started_at).toLocaleString("zh-CN")}</div>`,
      `<div class="rp-tooltip-match">第 ${point.matchNumber} 场 · ${escapeHtml(game.map_name)} · ${escapeHtml(game.legend)}</div>`,
      `<div class="rp-tooltip-row"><span>排名</span><strong>${
        stats?.placement ? `#${stats.placement}` : "—"
      }</strong></div>`,
      `<div class="rp-tooltip-row"><span>单局 RP</span><strong style="color:${
        delta == null ? "#8e96a8" : delta >= 0 ? "#65dfbc" : "#ff6868"
      }">${delta == null ? "—" : signed(delta)}</strong></div>`,
      total,
    ].join("");
  };

  return {
    animationDuration:
      typeof window !== "undefined" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
        ? 0
        : 450,
    backgroundColor: "transparent",
    grid: { left: 18, right: 24, top: 30, bottom: 12, containLabel: true },
    tooltip: {
      trigger: "axis",
      confine: true,
      backgroundColor: "#11151ded",
      borderColor: "#3b4655",
      borderWidth: 1,
      padding: [12, 14],
      textStyle: { color: "#dce3ee", fontSize: 12 },
      extraCssText:
        "box-shadow:0 12px 32px #0009;border-radius:7px;backdrop-filter:blur(10px);",
      formatter: tooltipFormatter,
    },
    xAxis: {
      type: "category",
      data: labels,
      boundaryGap: false,
      axisLine: { lineStyle: { color: "#35404e" } },
      axisTick: { show: false },
      axisLabel: {
        color: "#8e96a8",
        fontSize: 11,
        lineHeight: 16,
        hideOverlap: true,
        margin: 12,
      },
    },
    yAxis: {
      type: "value",
      min,
      max,
      scale: true,
      splitNumber: 4,
      axisLabel: {
        color: "#8e96a8",
        fontSize: 11,
        formatter: (value: number) => number.format(value),
      },
      splitLine: { lineStyle: { color: "#29313d", type: "dashed" } },
    },
    series: versions.map((version, versionIndex) => ({
      name: version === "legacy_v1" ? "总 RP（旧计分表）" : "总 RP",
      type: "line" as const,
      data: trend.points.map((point) =>
        (point.rankTableVersion ?? "current_v2") === version ? point.rp : null,
      ),
      showSymbol: values.length <= 40,
      symbol: "circle",
      symbolSize: 7,
      lineStyle: { color: "#ff6868", width: 2.5 },
      itemStyle: { color: "#ff8585", borderColor: "#171a22", borderWidth: 2 },
      emphasis: { scale: 1.5, itemStyle: { color: "#fff" } },
      areaStyle: {
        color: {
          type: "linear" as const,
          x: 0,
          y: 0,
          x2: 0,
          y2: 1,
          colorStops: [
            { offset: 0, color: "#ff515138" },
            { offset: 1, color: "#ff515100" },
          ],
        },
      },
      markLine: {
        silent: true,
        symbol: ["none", "none"],
        lineStyle: { color: "#71809180", type: "dashed" as const, width: 1 },
        label: {
          formatter: "{b} · {c} RP",
          position: "insideEndTop" as const,
          color: "#98a4b5",
          fontSize: 10,
        },
        data:
          versionIndex === 0
            ? nearbyTiers.map((tier) => ({ name: tier.name, yAxis: tier.rp }))
            : [],
      },
    })),
  };
}
