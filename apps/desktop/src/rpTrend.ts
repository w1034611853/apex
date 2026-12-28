import type { Row } from "./data";

export const rankTiers = [
  { name: "菜鸟", english: "Rookie", rp: 0, span: 1000, color: "#95ac9b" },
  { name: "青铜", english: "Bronze", rp: 1000, span: 500, color: "#b58b67" },
  { name: "白银", english: "Silver", rp: 3000, span: 500, color: "#b8c4d2" },
  { name: "黄金", english: "Gold", rp: 5000, span: 750, color: "#e8bd62" },
  { name: "白金", english: "Platinum", rp: 8000, span: 750, color: "#63c7c5" },
  { name: "钻石", english: "Diamond", rp: 11000, span: 1000, color: "#879ceb" },
  { name: "大师", english: "Master", rp: 15000, span: 0, color: "#b58ce2" },
] as const;

export type RpTrendPoint = {
  rp: number;
  row: Row | null;
  matchNumber: number;
};

export type RpTrend = {
  points: RpTrendPoint[];
  initialRp: number;
  currentRp: number;
  netChange: number;
  hasTotalRp: boolean;
  mode: "detected" | "manual" | "relative";
};

export function rankForRp(rp: number, raw?: string | null) {
  const major =
    [...rankTiers].reverse().find((tier) => rp >= tier.rp) ?? rankTiers[0];
  const division =
    major.rp === 0 || major.rp === 15000
      ? ""
      : ` ${["IV", "III", "II", "I"][Math.floor((rp - major.rp) / major.span)]}`;
  const inferred = { ...major, name: `${major.name}${division}` };
  const candidate = raw?.trim();
  if (
    candidate &&
    (candidate === inferred.name ||
      candidate.toLowerCase() === `${major.english}${division}`.toLowerCase())
  ) {
    return { ...inferred, name: candidate };
  }
  return inferred;
}

export function buildRpTrend(
  rows: Row[],
  savedInitialRp?: number | null,
): RpTrend {
  const matches = rows
    .map((row, index) => ({ row, index }))
    .sort(
      (a, b) =>
        a.row.game.started_at - b.row.game.started_at || a.index - b.index,
    )
    .map(({ row }) => row);
  const total = (row: Row) =>
    row.game.needs_review ? null : row.stats?.rank_points;
  const anchor = matches.findIndex((row) => total(row) != null);
  const hasTotalRp = anchor >= 0;
  const hasManualInitial =
    savedInitialRp != null && Number.isFinite(savedInitialRp);
  const values = Array<number>(matches.length + 1).fill(0);

  if (hasTotalRp) {
    values[anchor + 1] = matches[anchor].stats!.rank_points!;
    for (let i = anchor; i >= 0; i--)
      values[i] = values[i + 1] - (matches[i].stats?.rp_delta ?? 0);
    for (let i = anchor + 1; i < matches.length; i++)
      values[i + 1] =
        total(matches[i]) ?? values[i] + (matches[i].stats?.rp_delta ?? 0);
  } else {
    values[0] = hasManualInitial ? savedInitialRp : 0;
    for (let i = 0; i < matches.length; i++)
      values[i + 1] =
        total(matches[i]) ?? values[i] + (matches[i].stats?.rp_delta ?? 0);
  }

  return {
    points: values.map((rp, index) => ({
      rp,
      row: index === 0 ? null : matches[index - 1],
      matchNumber: index,
    })),
    initialRp: values[0],
    currentRp: values.at(-1)!,
    netChange: values.at(-1)! - values[0],
    hasTotalRp,
    mode: hasTotalRp ? "detected" : hasManualInitial ? "manual" : "relative",
  };
}

export type InitialRpStorage = Pick<Storage, "getItem" | "setItem">;
export const INITIAL_RP_STORAGE_PREFIX = "apex-replay.initial-rp:";

export function initialRpStorageKey(accountKey: string) {
  return INITIAL_RP_STORAGE_PREFIX + accountKey;
}

export function loadInitialRp(
  accountKey: string,
  storage?: InitialRpStorage,
): number | null {
  const target =
    storage ??
    (typeof window === "undefined" ? undefined : window.localStorage);
  const value = target?.getItem(initialRpStorageKey(accountKey));
  if (value == null || !/^\d+$/.test(value)) return null;
  const rp = Number(value);
  return Number.isSafeInteger(rp) ? rp : null;
}

export function saveInitialRp(
  accountKey: string,
  rp: number,
  storage?: InitialRpStorage,
) {
  if (!Number.isSafeInteger(rp) || rp < 0)
    throw new RangeError("初始 RP 必须是非负整数");
  const target =
    storage ??
    (typeof window === "undefined" ? undefined : window.localStorage);
  target?.setItem(initialRpStorageKey(accountKey), String(rp));
}
