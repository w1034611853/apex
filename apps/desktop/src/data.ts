import { invoke } from "@tauri-apps/api/core";
import demos from "./demo.json";
export const desktop =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
type Demo = (typeof demos)[number];
export type GameMode = "ranked" | "pubs" | "mixtape" | "ltm" | "unknown";
export type ModeFilter = "all" | "ranked" | "pubs" | "mixtape";
export type SquadMember = {
  player_name: string;
  legend: string | null;
  is_local: boolean;
  kills: number | null;
  assists: number | null;
  knocks: number | null;
  damage: number | null;
  survival_time_s: number | null;
};
export type Row = {
  squad_members?: SquadMember[];
  game: Omit<Demo["game"], "video_path" | "ended_at"> & {
    video_path: string | null;
    ended_at: number | null;
    account_name: string;
    teammate_1_name: string | null;
    teammate_2_name: string | null;
    needs_review: boolean;
    review_note: string | null;
    review_snapshot_path: string | null;
    rp_source: string;
    capture?: string;
    shared_video?: boolean;
    video_start_ms?: number | null;
    manual_locks: string;
    edited: boolean;
    rank_table_version?: "legacy_v1" | "current_v2" | string;
  };
  stats:
    | ({ [K in keyof Demo["stats"]]: number | null } & {
        rank_tier?: string | null;
        rank_points?: number | null;
        knocks?: number | null;
      })
    | null;
  deaths: number;
};
export type Point = { map_x: number; map_y: number };
export type Actor = "self" | "teammate_1" | "teammate_2";
export type TrackPoint = Point & {
  timestamp_ms: number;
  confidence: number;
  actor?: Actor;
  segment_id?: number;
};
export type TrackSegment = {
  actor: Actor;
  segment_id: number;
  points: TrackPoint[];
};
export type Hit = {
  timestamp_ms: number;
  kind: string;
  id: string;
  map_x: number | null;
  map_y: number | null;
  label?: string | null;
};
export type RingZone = {
  round: number;
  timestamp_ms: number;
  center_x: number;
  center_y: number;
  radius: number;
  kind: string;
  confidence: number;
  source?: "full_map" | "minimap_arc" | "legacy" | string;
  closing_started_at_ms?: number | null;
  closed_at_ms?: number | null;
};
export type Review = Pick<Row, "game" | "stats"> &
  Omit<
    Pick<Demo, "track_points" | "ring_zones">,
    "track_points" | "ring_zones"
  > & {
    track_points: TrackPoint[];
    ring_zones: RingZone[];
    combat_events: Hit[];
    squad_members: SquadMember[];
  };
export type Heat = Point & { kind: string; count: number };
export type AccountSummary = {
  account_name: string;
  match_count: number;
  latest_started_at: number;
  latest_rank_tier: string | null;
  latest_rank_points: number | null;
};
export function trackSegments(points: TrackPoint[]): TrackSegment[] {
  const groups = new Map<
    string,
    { actor: Actor; segment_id: number; legacy: boolean; runs: TrackPoint[][] }
  >();
  for (const point of points) {
    const actor = point.actor ?? "self";
    const segment_id = point.segment_id ?? 0;
    const key = `${actor}:${segment_id}`;
    const group = groups.get(key) ?? {
      actor,
      segment_id,
      legacy: true,
      runs: [],
    };
    group.legacy &&= point.actor == null || point.segment_id == null;
    const previous = group.runs.at(-1)?.at(-1);
    if (
      previous &&
      point.timestamp_ms - previous.timestamp_ms <= 40000 &&
      Math.hypot(point.map_x - previous.map_x, point.map_y - previous.map_y) <=
        250
    ) {
      group.runs.at(-1)!.push(point);
    } else {
      group.runs.push([point]);
    }
    groups.set(key, group);
  }
  const segments: TrackSegment[] = [];
  for (const { actor, segment_id, legacy, runs } of groups.values()) {
    if (legacy && runs.length > 1) {
      while (runs.length > 1 && runs[0].length <= 2) runs.shift();
      while (runs.length > 1 && runs.at(-1)!.length <= 2) runs.pop();
    }
    for (const points of runs) segments.push({ actor, segment_id, points });
  }
  return segments;
}

export function filterTrackSegments(
  segments: TrackSegment[],
  visible: Actor[],
) {
  return segments.filter((segment) => visible.includes(segment.actor));
}

export function position(
  points: (Point & { timestamp_ms: number })[],
  t: number,
) {
  const i = points.findIndex((p) => p.timestamp_ms >= t);
  if (i <= 0) return i === 0 ? points[0] : points.at(-1);
  const a = points[i - 1],
    b = points[i],
    f = (t - a.timestamp_ms) / (b.timestamp_ms - a.timestamp_ms);
  return {
    map_x: a.map_x + (b.map_x - a.map_x) * f,
    map_y: a.map_y + (b.map_y - a.map_y) * f,
  };
}
export const seek = (ms: number) => Math.max(0, ms - 5000);
export function gameMode(row: Row): GameMode {
  const mode = row.game.mode.replace(/\s/g, "").toLowerCase();
  if (mode === "排位" || ["ranked", "排位赛", "排位賽"].some((label) => mode.includes(label)))
    return "ranked";
  if (row.game.rp_source === "verified_ranked_page") return "ranked";
  if (
    [
      "pubs",
      "trios",
      "duos",
      "battleroyale",
      "三人组",
      "三人組",
      "双人组",
      "雙人組",
    ].some((label) => mode.includes(label))
  )
    return "pubs";
  if (
    [
      "mixtape",
      "tdm",
      "control",
      "gunrun",
      "团队死斗",
      "團隊死鬥",
      "控制",
      "子弹时间",
      "子彈時間",
      "混战",
      "混戰",
    ].some((label) => mode.includes(label))
  )
    return "mixtape";
  if (
    ["ltm", "wildcard", "外卡", "限时", "限時"].some((label) =>
      mode.includes(label),
    )
  )
    return "ltm";
  if (
    row.stats?.rank_points != null ||
    row.stats?.rank_tier ||
    (row.stats?.rp_delta != null && row.stats.rp_delta !== 0)
  )
    return "ranked";
  return row.stats?.rp_delta != null ? "ranked" : "unknown";
}

export function filterRowsByMode(rows: Row[], filter: ModeFilter) {
  if (filter === "all") return rows;
  return rows.filter((row) => {
    const mode = gameMode(row);
    return filter === "mixtape"
      ? mode === "mixtape" || mode === "ltm"
      : mode === filter;
  });
}

export const gameModeLabel = (row: Row) =>
  ({
    ranked: "排位赛",
    pubs: "普通匹配",
    mixtape: "混战",
    ltm: "限时娱乐",
    unknown: "未知模式",
  })[gameMode(row)];

export const gameModeColor = (row: Row) =>
  ({
    ranked: "gold",
    pubs: "blue",
    mixtape: "purple",
    ltm: "magenta",
    unknown: "default",
  })[gameMode(row)];

export function aggregate(rows: Row[]) {
  const stats = rows.flatMap((r) => (r.stats ? [r.stats] : []));
  const ranked = stats.filter((s) => s.placement != null);
  const deaths = rows.reduce(
    (n, r) =>
      n +
      (r.stats?.kills != null
        ? Math.max(r.deaths, Number((r.stats.placement ?? 0) > 1))
        : 0),
    0,
  );
  const groups = (field: "map_name" | "legend") => {
    const obj: Record<string, number> = Object.create(null);
    for (const { game } of rows) obj[game[field]] = (obj[game[field]] ?? 0) + 1;
    return obj;
  };
  return {
    total: rows.length,
    win:
      (100 * ranked.filter((s) => s.placement === 1).length) /
      (ranked.length || 1),
    kd: stats.reduce((n, s) => n + (s.kills ?? 0), 0) / (deaths || 1),
    damage:
      stats.reduce((n, s) => n + (s.damage ?? 0), 0) /
      (stats.filter((s) => s.damage != null).length || 1),
    rp: rows
      .filter((row) => gameMode(row) === "ranked")
      .reduce((n, row) => n + (row.stats?.rp_delta ?? 0), 0),
    maps: groups("map_name"),
    legends: groups("legend"),
  };
}
export const sample = demos.map((r) => ({
  ...r,
  game: {
    ...r.game,
    account_name: "演示账号",
    teammate_1_name: null,
    teammate_2_name: null,
    needs_review: false,
    review_note: null,
    review_snapshot_path: null,
    rp_source: "unknown",
    manual_locks: "",
    edited: false,
  },
  track_points: r.track_points as TrackPoint[],
  squad_members: [] as SquadMember[],
  deaths: r.combat_events.filter((e) => e.kind === "death").length,
}));
const deletedAccounts = new Set<string>();
const deletedMatches = new Set<string>();
const available = () =>
  sample.filter(
    (r) =>
      !deletedAccounts.has(r.game.account_name) &&
      !deletedMatches.has(r.game.id),
  );
export const forAccount = <T extends { game: { account_name: string } }>(
  rows: T[],
  accountName?: string | null,
) =>
  accountName == null
    ? rows
    : rows.filter((r) => r.game.account_name === accountName.trim());
export const list = async (accountName?: string | null) =>
  desktop
    ? invoke<Row[]>("list_matches", { filter: {}, accountName })
    : forAccount(available(), accountName);
export const listAccounts = async (): Promise<AccountSummary[]> => {
  if (desktop) return invoke<AccountSummary[]>("list_accounts");
  const accounts = new Map<string, Row[]>();
  for (const row of available()) {
    const rows = accounts.get(row.game.account_name) ?? [];
    rows.push(row);
    accounts.set(row.game.account_name, rows);
  }
  return [...accounts]
    .map(([account_name, rows]) => {
      const latest = rows.reduce((a, b) =>
        a.game.started_at > b.game.started_at ? a : b,
      );
      const latestRanked = rows
        .filter((row) => gameMode(row) === "ranked")
        .reduce<Row | undefined>(
          (latest, row) =>
            !latest || row.game.started_at > latest.game.started_at
              ? row
              : latest,
          undefined,
        );
      return {
        account_name,
        match_count: rows.length,
        latest_started_at: latest.game.started_at,
        latest_rank_tier: latestRanked?.stats?.rank_tier ?? null,
        latest_rank_points: latestRanked?.stats?.rank_points ?? null,
      };
    })
    .sort((a, b) => b.latest_started_at - a.latest_started_at);
};
export const deleteAccount = async (accountName: string) => {
  if (desktop) return invoke<number>("delete_account", { accountName });
  const count = available().filter(
    (r) => r.game.account_name === accountName,
  ).length;
  deletedAccounts.add(accountName);
  return count;
};
export const renameAccount = async (oldName: string, newName: string) => {
  newName = newName.trim();
  if (desktop) return invoke<number>("rename_account", { oldName, newName });
  let count = 0;
  for (const row of available()) {
    if (row.game.account_name === oldName) {
      row.game.account_name = newName;
      count += 1;
    }
  }
  return count;
};
export const review = async (matchId: string) =>
  desktop
    ? invoke<Review>("get_match_review", { matchId })
    : sample.find((r) => r.game.id === matchId)!;
export type MatchDetails = {
  map_name: string;
  legend: string;
  placement: number | null;
  kills: number | null;
  assists: number | null;
  knocks: number | null;
  damage: number | null;
  rank_tier: string | null;
  rank_points: number | null;
  rp_delta: number | null;
  account_name: string;
};

export async function deleteMatch(matchId: string, deleteVideoFile: boolean) {
  if (desktop)
    return invoke<string>("delete_match", { matchId, deleteVideoFile });
  const exists = available().some((row) => row.game.id === matchId);
  if (exists) deletedMatches.add(matchId);
  return exists;
}

export type MatchDetailsPatch = Partial<MatchDetails> & {
  base: MatchDetails;
};

export function matchDetailsForRow(row: Row): MatchDetails {
  return {
    map_name: row.game.map_name,
    legend: row.game.legend,
    placement: row.stats?.placement ?? null,
    kills: row.stats?.kills ?? null,
    assists: row.stats?.assists ?? null,
    knocks: row.stats?.knocks ?? null,
    damage: row.stats?.damage ?? null,
    rank_tier: row.stats?.rank_tier ?? null,
    rank_points: row.stats?.rank_points ?? null,
    rp_delta: row.stats?.rp_delta ?? null,
    account_name: row.game.account_name,
  };
}

export function dirtyMatchDetails(
  base: MatchDetails,
  values: MatchDetails,
): MatchDetailsPatch {
  const patch: MatchDetailsPatch = { base };
  const target = patch as Record<string, unknown>;
  const keys = [
    "map_name",
    "legend",
    "placement",
    "kills",
    "assists",
    "knocks",
    "damage",
    "rank_tier",
    "rank_points",
    "rp_delta",
    "account_name",
  ] as const;
  for (const key of keys) {
    const nullable = !["map_name", "legend", "account_name"].includes(key);
    const value = values[key] ?? (nullable ? null : "");
    const previous =
      key === "rank_tier"
        ? (base[key] ?? "")
        : (base[key] ?? (nullable ? null : ""));
    const compared = key === "rank_tier" ? (value ?? "") : value;
    if (!Object.is(compared, previous)) target[key] = value;
  }
  return patch;
}

export async function updateMatchDetails(
  matchId: string,
  details: MatchDetailsPatch,
) {
  if ("rank_tier" in details)
    details = { ...details, rank_tier: details.rank_tier?.trim() || null };
  if (desktop)
    return invoke<boolean>("update_match_details", { matchId, details });
  const row = sample.find((row) => row.game.id === matchId) as Row | undefined;
  if (!row) return false;
  const { base: _, ...patch } = details;
  for (const key of ["map_name", "legend", "account_name"] as const)
    if (key in patch) row.game[key] = patch[key]!;
  if (row.stats)
    for (const key of [
      "placement",
      "kills",
      "assists",
      "knocks",
      "damage",
      "rank_tier",
      "rank_points",
      "rp_delta",
    ] as const)
      if (key in patch) Object.assign(row.stats, { [key]: patch[key] });
  const dirty = Object.keys(patch);
  row.game.manual_locks = [
    ...new Set([...row.game.manual_locks.split(",").filter(Boolean), ...dirty]),
  ].join(",");
  row.game.edited = true;
  if (
    dirty.some((key) => ["rank_tier", "rank_points", "rp_delta"].includes(key))
  )
    row.game.rp_source = "manual";
  row.game.needs_review = false;
  row.game.review_note = null;
  return true;
}

export async function getMatchSnapshot(matchId: string) {
  if (!desktop) return null;
  return invoke<string | null>("get_match_snapshot", { matchId });
}

export const heat = async (
  mapName: string,
  kindFilter: string,
  accountName?: string | null,
) =>
  desktop
    ? invoke<Heat[]>("get_heatmap", { mapName, kindFilter, accountName })
    : forAccount(available(), accountName)
        .filter((r) => r.game.map_name === mapName)
        .flatMap((r) => [
          ...r.combat_events,
          ...r.track_points
            .filter((p) => (p.actor ?? "self") === "self")
            .slice(0, 1)
            .map((p) => ({ ...p, kind: "drop" })),
        ])
        .filter((p) => kindFilter === "all" || p.kind === kindFilter)
        .map((p) => ({ ...p, count: 1 }));
const mapImages = new Map<string, string>();
export async function getMapImage(mapName: string) {
  const cached = mapImages.get(mapName);
  if (cached !== undefined) return cached;
  if (!desktop) return "";
  const mapDataUrl =
    (await invoke<string | null>("get_map_image", { mapName })) ?? "";
  mapImages.set(mapName, mapDataUrl);
  return mapDataUrl;
}
