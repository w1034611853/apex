import { gameMode, type Row } from "./data";

const colors = {
  rookie: "#95ac9b",
  bronze: "#b58b67",
  silver: "#b8c4d2",
  gold: "#e8bd62",
  platinum: "#63c7c5",
  diamond: "#879ceb",
  master: "#b58ce2",
} as const;

export const rankDivisions = [
  {
    name: "菜鸟",
    english: "Rookie",
    division: "IV",
    rp: 0,
    span: 250,
    color: colors.rookie,
  },
  {
    name: "菜鸟",
    english: "Rookie",
    division: "III",
    rp: 250,
    span: 250,
    color: colors.rookie,
  },
  {
    name: "菜鸟",
    english: "Rookie",
    division: "II",
    rp: 500,
    span: 250,
    color: colors.rookie,
  },
  {
    name: "菜鸟",
    english: "Rookie",
    division: "I",
    rp: 750,
    span: 250,
    color: colors.rookie,
  },
  {
    name: "青铜",
    english: "Bronze",
    division: "IV",
    rp: 1000,
    span: 500,
    color: colors.bronze,
  },
  {
    name: "青铜",
    english: "Bronze",
    division: "III",
    rp: 1500,
    span: 500,
    color: colors.bronze,
  },
  {
    name: "青铜",
    english: "Bronze",
    division: "II",
    rp: 2000,
    span: 500,
    color: colors.bronze,
  },
  {
    name: "青铜",
    english: "Bronze",
    division: "I",
    rp: 2500,
    span: 500,
    color: colors.bronze,
  },
  {
    name: "白银",
    english: "Silver",
    division: "IV",
    rp: 3000,
    span: 500,
    color: colors.silver,
  },
  {
    name: "白银",
    english: "Silver",
    division: "III",
    rp: 3500,
    span: 500,
    color: colors.silver,
  },
  {
    name: "白银",
    english: "Silver",
    division: "II",
    rp: 4000,
    span: 500,
    color: colors.silver,
  },
  {
    name: "白银",
    english: "Silver",
    division: "I",
    rp: 4500,
    span: 750,
    color: colors.silver,
  },
  {
    name: "黄金",
    english: "Gold",
    division: "IV",
    rp: 5250,
    span: 750,
    color: colors.gold,
  },
  {
    name: "黄金",
    english: "Gold",
    division: "III",
    rp: 6000,
    span: 750,
    color: colors.gold,
  },
  {
    name: "黄金",
    english: "Gold",
    division: "II",
    rp: 6750,
    span: 750,
    color: colors.gold,
  },
  {
    name: "黄金",
    english: "Gold",
    division: "I",
    rp: 7500,
    span: 750,
    color: colors.gold,
  },
  {
    name: "白金",
    english: "Platinum",
    division: "IV",
    rp: 8250,
    span: 750,
    color: colors.platinum,
  },
  {
    name: "白金",
    english: "Platinum",
    division: "III",
    rp: 9000,
    span: 750,
    color: colors.platinum,
  },
  {
    name: "白金",
    english: "Platinum",
    division: "II",
    rp: 9750,
    span: 1000,
    color: colors.platinum,
  },
  {
    name: "白金",
    english: "Platinum",
    division: "I",
    rp: 10750,
    span: 1000,
    color: colors.platinum,
  },
  {
    name: "钻石",
    english: "Diamond",
    division: "IV",
    rp: 11750,
    span: 1000,
    color: colors.diamond,
  },
  {
    name: "钻石",
    english: "Diamond",
    division: "III",
    rp: 12750,
    span: 1000,
    color: colors.diamond,
  },
  {
    name: "钻石",
    english: "Diamond",
    division: "II",
    rp: 13750,
    span: 1000,
    color: colors.diamond,
  },
  {
    name: "钻石",
    english: "Diamond",
    division: "I",
    rp: 14750,
    span: 1000,
    color: colors.diamond,
  },
  {
    name: "大师",
    english: "Master",
    division: "",
    rp: 15750,
    span: 0,
    color: colors.master,
  },
] as const;

export const rankTiers = rankDivisions.filter(
  (tier) => tier.division === "IV" || tier.division === "",
);

const legacyRankDivisions = [
  { name: "菜鸟", english: "Rookie", rp: 0, span: 1000, divisions: [""] },
  {
    name: "青铜",
    english: "Bronze",
    rp: 1000,
    span: 500,
    divisions: ["IV", "III", "II", "I"],
  },
  {
    name: "白银",
    english: "Silver",
    rp: 3000,
    span: 500,
    divisions: ["IV", "III", "II", "I"],
  },
  {
    name: "黄金",
    english: "Gold",
    rp: 5000,
    span: 750,
    divisions: ["IV", "III", "II", "I"],
  },
  {
    name: "白金",
    english: "Platinum",
    rp: 8000,
    span: 750,
    divisions: ["IV", "III", "II", "I"],
  },
  {
    name: "钻石",
    english: "Diamond",
    rp: 11000,
    span: 1000,
    divisions: ["IV", "III", "II", "I"],
  },
  { name: "大师", english: "Master", rp: 15000, span: 0, divisions: [""] },
].flatMap((major) =>
  major.divisions.map((division, index) => ({
    name: major.name,
    english: major.english,
    division,
    rp: major.rp + index * major.span,
    span: major.span,
    color: colors[major.english.toLowerCase() as keyof typeof colors],
  })),
);

const versionOf = (row: Row) => row.game.rank_table_version ?? "current_v2";

export type RpTrendPoint = {
  rp: number;
  row: Row | null;
  matchNumber: number;
  lobby?: boolean;
  rankTableVersion?: string;
  versionBreak?: boolean;
};

export type LobbyRpAnchor = {
  accountName: string;
  rankTier: string;
  rankPoints: number;
  observedAt: number;
};

export type RpTrend = {
  points: RpTrendPoint[];
  initialRp: number;
  currentRp: number;
  netChange: number;
  hasTotalRp: boolean;
  mode: "detected" | "manual" | "relative";
};

export function rankForRp(
  rp: number,
  raw?: string | null,
  rankTableVersion: string = "current_v2",
) {
  const divisions =
    rankTableVersion === "legacy_v1" ? legacyRankDivisions : rankDivisions;
  const division =
    [...divisions].reverse().find((tier) => rp >= tier.rp) ?? divisions[0];
  const suffix = division.division ? ` ${division.division}` : "";
  const inferred = {
    ...division,
    name: `${division.name}${suffix}`,
    english: `${division.english}${suffix}`,
  };
  const candidate = raw?.trim();
  if (candidate && rankTableVersion === "legacy_v1") {
    return { ...inferred, name: candidate, english: candidate };
  }
  if (
    candidate &&
    (candidate === inferred.name ||
      candidate.toLowerCase() === inferred.english.toLowerCase())
  ) {
    return { ...inferred, name: candidate };
  }
  return inferred;
}

export function buildRpTrend(
  rows: Row[],
  savedInitialRp?: number | null,
  lobbyAnchor?: LobbyRpAnchor | null,
): RpTrend {
  const matches = rows
    .filter((row) => gameMode(row) === "ranked")
    .map((row, index) => ({ row, index }))
    .sort(
      (a, b) =>
        a.row.game.started_at - b.row.game.started_at || a.index - b.index,
    )
    .map(({ row }) => row);
  const total = (row: Row) =>
    row.game.needs_review ? null : row.stats?.rank_points;
  const anchor = matches.findIndex((row) => total(row) != null);
  const hasLobbyAnchor =
    lobbyAnchor != null &&
    Number.isSafeInteger(lobbyAnchor.rankPoints) &&
    lobbyAnchor.rankPoints >= 0 &&
    lobbyAnchor.observedAt >=
      (matches.at(-1)?.game.ended_at ?? matches.at(-1)?.game.started_at ?? 0);
  const hasTotalRp = anchor >= 0 || hasLobbyAnchor;
  const hasManualInitial =
    savedInitialRp != null && Number.isFinite(savedInitialRp);
  const crossesVersion = matches.some(
    (row, index) =>
      index > 0 && versionOf(row) !== versionOf(matches[index - 1]),
  );
  if (crossesVersion) {
    return buildSegmentedRpTrend(
      matches,
      savedInitialRp,
      lobbyAnchor,
      hasManualInitial,
    );
  }
  if (anchor < 0 && hasLobbyAnchor) {
    const values = [lobbyAnchor.rankPoints];
    const lobbyVersion = "current_v2";
    for (let i = matches.length - 1; i >= 0; i--) {
      const delta = matches[i].stats?.rp_delta;
      if (
        delta == null ||
        matches[i].game.needs_review ||
        versionOf(matches[i]) !== lobbyVersion
      )
        break;
      values.unshift(values[0] - delta);
    }
    const offset = matches.length - values.length + 1;
    const points = values.map((rp, index) => ({
      rp,
      row: index === 0 ? null : matches[offset + index - 1],
      matchNumber: offset + index,
      lobby: index === values.length - 1,
      rankTableVersion: lobbyVersion,
    }));
    return {
      points,
      initialRp: points[0].rp,
      currentRp: points.at(-1)!.rp,
      netChange: points.at(-1)!.rp - points[0].rp,
      hasTotalRp,
      mode: "detected",
    };
  }

  const values = Array<number>(matches.length + 1).fill(0);

  if (anchor >= 0) {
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

  const points: RpTrendPoint[] = values.map((rp, index) => ({
    rp,
    row: index === 0 ? null : matches[index - 1],
    matchNumber: index,
    rankTableVersion: matches[Math.max(0, index - 1)]
      ? versionOf(matches[Math.max(0, index - 1)])
      : "current_v2",
    versionBreak:
      index > 1 &&
      versionOf(matches[index - 1]) !== versionOf(matches[index - 2]),
  }));
  if (hasLobbyAnchor)
    points.push({
      rp: lobbyAnchor.rankPoints,
      row: null,
      matchNumber: matches.length + 1,
      lobby: true,
      rankTableVersion: "current_v2",
      versionBreak:
        matches.length > 0 && versionOf(matches.at(-1)!) !== "current_v2",
    });

  return {
    points,
    initialRp: points[0].rp,
    currentRp: points.at(-1)!.rp,
    netChange: points.at(-1)!.rp - points[0].rp,
    hasTotalRp,
    mode: hasTotalRp ? "detected" : hasManualInitial ? "manual" : "relative",
  };
}

function buildSegmentedRpTrend(
  matches: Row[],
  savedInitialRp: number | null | undefined,
  lobbyAnchor: LobbyRpAnchor | null | undefined,
  hasManualInitial: boolean,
): RpTrend {
  const segments: Row[][] = [];
  for (const row of matches) {
    const segment = segments.at(-1);
    if (segment && versionOf(segment[0]) === versionOf(row)) segment.push(row);
    else segments.push([row]);
  }
  const trends = segments.map((segment, index) =>
    buildRpTrend(
      segment,
      index === 0 ? savedInitialRp : null,
      index === segments.length - 1 ? lobbyAnchor : null,
    ),
  );
  const points: RpTrendPoint[] = [];
  const anchored = trends.some((t) => t.mode !== "relative");
  let matchOffset = 0;
  trends.forEach((trend, index) => {
    const keep = anchored
      ? trend.mode !== "relative"
      : index === trends.length - 1;
    if (keep) {
      const first = trend.points[0];
      const start =
        points.length &&
        first &&
        !first.lobby &&
        first.row === null &&
        first.rp === points.at(-1)?.rp &&
        first.matchNumber + matchOffset === points.at(-1)?.matchNumber
          ? 1
          : 0;
      for (const point of trend.points.slice(start)) {
        points.push({
          ...point,
          matchNumber: point.matchNumber + matchOffset,
          versionBreak: index > 0 && point === trend.points[start],
        });
      }
    }
    matchOffset += segments[index].length;
  });
  const netChange = matches.reduce(
    (sum, row) =>
      sum + (row.game.needs_review ? 0 : (row.stats?.rp_delta ?? 0)),
    0,
  );
  return {
    points,
    initialRp: points[0]?.rp ?? 0,
    currentRp: points.at(-1)?.rp ?? 0,
    netChange,
    hasTotalRp: trends.some((trend) => trend.hasTotalRp),
    mode: trends.some((trend) => trend.hasTotalRp)
      ? "detected"
      : hasManualInitial
        ? "manual"
        : "relative",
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
