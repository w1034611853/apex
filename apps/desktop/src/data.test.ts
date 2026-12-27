import { test, expect } from "vitest";
import {
  position,
  seek,
  aggregate,
  sample,
  forAccount,
  trackSegments,
  filterTrackSegments,
  TrackPoint,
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
