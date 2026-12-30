import { test, expect } from "vitest";
import {
  position,
  seek,
  aggregate,
  sample,
  forAccount,
  trackSegments,
  filterTrackSegments,
  filterRowsByMode,
  dirtyMatchDetails,
  matchDetailsForRow,
  gameMode,
  TrackPoint,
  Row,
} from "./data";
test("interpolates and clamps playback", () => {
  const p = [
    { map_x: 1, map_y: 3, timestamp_ms: 10 },
    { map_x: 3, map_y: 7, timestamp_ms: 20 },
  ];
  expect(position(p, 15)).toEqual({ map_x: 2, map_y: 5 });
  expect(position(p, 30)).toEqual(p[1]);
  expect(position([], 0)).toBeUndefined();
});
test("five second pre-roll", () =>
  expect([1200, 7300].map(seek)).toEqual([0, 2300]));
test("an old legend-only form never sends empty RP fields", () => {
  const stale = structuredClone(sample[0]) as Row;
  stale.stats = {
    ...stale.stats!,
    rank_tier: null,
    rank_points: null,
    rp_delta: null,
  };
  const base = matchDetailsForRow(stale);
  const patch = dirtyMatchDetails(base, { ...base, legend: "Loba" });
  expect(patch).toEqual({ base, legend: "Loba" });
  expect(patch).not.toHaveProperty("rank_tier");
  expect(patch).not.toHaveProperty("rank_points");
  expect(patch).not.toHaveProperty("rp_delta");
  expect(dirtyMatchDetails(base, { ...base, rank_points: null })).toEqual({
    base,
  });
  expect(dirtyMatchDetails(base, { ...base, rank_tier: "" })).toEqual({ base });
});

test("career totals", () =>
  expect(aggregate(sample)).toMatchObject({
    total: 4,
    win: 25,
    rp: 241,
    kd: 10 / 3,
    damage: 1442,
    legends: { Wraith: 2 },
  }));
test("partial OCR excludes unknown damage and kills from averages", () => {
  const row = {
    ...sample[0],
    stats: { ...sample[0].stats, kills: null, damage: null, placement: 2 },
  };
  expect(aggregate([...sample, row])).toMatchObject({
    damage: 1442,
    kd: 10 / 3,
  });
});
test("match list groups recognized Chinese legend names", () => {
  const row = { ...sample[0], game: { ...sample[0].game, legend: "动力小子" } };
  expect(aggregate([row]).legends).toEqual({ 动力小子: 1 });
});
test("account filters distinguish combined, named, and legacy matches", () => {
  const legacy = {
    ...sample[0],
    game: { ...sample[0].game, account_name: "" },
  };
  const other = {
    ...sample[1],
    game: { ...sample[1].game, account_name: "xgboost" },
  };
  const rows = [sample[0], legacy, other];
  expect(forAccount(rows)).toHaveLength(3);
  expect(forAccount(rows, "演示账号")).toEqual([sample[0]]);
  expect(forAccount(rows, "")).toEqual([legacy]);
  expect(forAccount(rows, "unknown")).toEqual([]);
});

const point = (
  timestamp_ms: number,
  x: number,
  actor?: TrackPoint["actor"],
  segment_id?: number,
): TrackPoint => ({
  timestamp_ms,
  map_x: x,
  map_y: 100,
  confidence: 1,
  actor,
  segment_id,
});

test("track grouping keeps actors and explicit life segments independent", () => {
  const segments = trackSegments([
    point(0, 100, "self", 0),
    point(1000, 110, "teammate_1", 0),
    point(2000, 120, "self", 0),
    point(3000, 500, "teammate_2", 3),
    point(4000, 140, "self", 1),
    point(5000, 150, "self", 1),
  ]);
  expect(segments.map((s) => [s.actor, s.segment_id, s.points.length])).toEqual(
    [
      ["self", 0, 2],
      ["teammate_1", 0, 1],
      ["teammate_2", 3, 1],
      ["self", 1, 2],
    ],
  );
});

test("legacy guard trims one and two point isolated start and end tails", () => {
  const segments = trackSegments([
    point(0, 800),
    point(1000, 810),
    point(2000, 100),
    point(3000, 110),
    point(4000, 120),
    point(5000, 900),
    point(6000, 910),
  ]);
  expect(segments).toHaveLength(1);
  expect(segments[0].points.map((p) => p.map_x)).toEqual([100, 110, 120]);
});

test("legend toggles filter complete actor tracks without crossing colors", () => {
  const segments = trackSegments([
    point(0, 100, "self", 0),
    point(1000, 110, "self", 0),
    point(0, 300, "teammate_1", 0),
    point(1000, 310, "teammate_1", 0),
    point(0, 500, "teammate_2", 0),
  ]);
  expect(filterTrackSegments(segments, ["teammate_1"])).toEqual([segments[1]]);
  expect(filterTrackSegments(segments, ["self", "teammate_2"])).toEqual([
    segments[0],
    segments[2],
  ]);
});

test("mode filters group casual modes and exclude their RP from totals", () => {
  const pubs = structuredClone(sample[0]) as Row;
  pubs.game.id = "pubs";
  pubs.game.mode = "pubs";
  pubs.stats = {
    ...pubs.stats!,
    rank_tier: "白金 IV",
    rank_points: null,
    rp_delta: 0,
  };
  const control = structuredClone(sample[1]) as Row;
  control.game.id = "control";
  control.game.mode = "Control";
  control.stats = {
    ...control.stats!,
    rank_tier: null,
    rank_points: null,
    rp_delta: null,
  };
  const wildcard = structuredClone(sample[2]) as Row;
  wildcard.game.id = "wildcard";
  wildcard.game.mode = "Wildcard";
  wildcard.stats = {
    ...wildcard.stats!,
    rank_tier: null,
    rank_points: null,
    rp_delta: null,
  };
  const ranked = sample[3];
  const rows = [pubs, control, wildcard, ranked];

  expect(gameMode(pubs)).toBe("pubs");
  expect(filterRowsByMode(rows, "all")).toHaveLength(4);
  expect(filterRowsByMode(rows, "ranked")).toEqual([ranked]);
  expect(filterRowsByMode(rows, "pubs")).toEqual([pubs]);
  expect(filterRowsByMode(rows, "mixtape")).toEqual([control, wildcard]);
  expect(aggregate(rows).rp).toBe(ranked.stats!.rp_delta);
});

test("排位 summary remains ranked without a verified RP delta", () => {
  const row = structuredClone(sample[0]) as Row;
  row.game.mode = "排位";
  row.game.rp_source = "ranked_top_unverified";
  row.stats = null;
  expect(gameMode(row)).toBe("ranked");
});
