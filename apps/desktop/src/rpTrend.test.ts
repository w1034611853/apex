import { describe, expect, test } from "vitest";
import { sample, type Row } from "./data";
import {
  buildRpTrend,
  loadInitialRp,
  rankForRp,
  saveInitialRp,
} from "./rpTrend";

function match(startedAt: number, rpDelta: number | null, rankPoints?: number) {
  const row = structuredClone(sample[0]) as Row;
  row.game.id = `match-${startedAt}`;
  row.game.started_at = startedAt;
  row.stats = {
    ...row.stats!,
    rp_delta: rpDelta,
    rank_points: rankPoints ?? null,
  };
  return row;
}

describe("buildRpTrend", () => {
  test("derives the initial RP and both directions from a total RP anchor", () => {
    const rows = [match(3, -40), match(1, 50), match(2, 100, 3000)];
    const trend = buildRpTrend(rows);

    expect(trend.mode).toBe("detected");
    expect(trend.points.map((point) => point.rp)).toEqual([
      2850, 2900, 3000, 2960,
    ]);
    expect(trend.initialRp).toBe(2850);
    expect(trend.currentRp).toBe(2960);
    expect(trend.netChange).toBe(110);
    expect(trend.points[2].row?.game.id).toBe("match-2");
  });

  test("uses a persisted manual initial RP only when no total RP exists", () => {
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => values.set(key, value),
    };
    saveInitialRp("account-a", 5400, storage);

    expect(loadInitialRp("account-a", storage)).toBe(5400);
    expect(loadInitialRp("account-b", storage)).toBeNull();
    const rows = [match(2, -70), match(1, 20)];
    expect(
      buildRpTrend(rows, loadInitialRp("account-a", storage)),
    ).toMatchObject({
      mode: "manual",
      initialRp: 5400,
      currentRp: 5350,
      netChange: -50,
    });
    expect(buildRpTrend(rows, null)).toMatchObject({
      mode: "relative",
      initialRp: 0,
      currentRp: -50,
    });
  });

  test("maps RP boundaries to Apex rank names and colors", () => {
    expect(rankForRp(1199).name).toBe("青铜");
    expect(rankForRp(1200).name).toBe("白银");
    expect(rankForRp(8200).name).toBe("钻石");
    expect(rankForRp(12000)).toMatchObject({ name: "大师", color: "#b58ce2" });
  });
});
