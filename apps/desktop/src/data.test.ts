import { test, expect } from "vitest";
import { position, seek, aggregate, sample, forAccount } from "./data";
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
