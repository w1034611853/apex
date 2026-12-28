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

  test("new trusted totals reset drift, flagged totals do not", () => {
    const flagged = match(3, 20, 13000);
    flagged.game.needs_review = true;
    expect(
      buildRpTrend([
        match(1, 30, 10200),
        match(2, null, 10450),
        flagged,
        match(4, 10),
      ]).points.map((p) => p.rp),
    ).toEqual([10170, 10200, 10450, 10470, 10480]);
    expect(rankForRp(10450).name).toBe("白金 I");
    expect(rankForRp(10450, "白金 I").name).toBe("白金 I");
    expect(rankForRp(14999).name).toBe("钻石 I");
    expect(rankForRp(11792, "钻石 III").name).toBe("钻石 IV");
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

  test("maps every 2026 division boundary to Apex rank names and colors", () => {
    for (const [base, span, name] of [
      [1000, 500, "青铜"],
      [3000, 500, "白银"],
      [5000, 750, "黄金"],
      [8000, 750, "白金"],
      [11000, 1000, "钻石"],
    ] as const) {
      for (const [index, division] of ["IV", "III", "II", "I"].entries()) {
        const low = base + index * span;
        expect(rankForRp(low).name).toBe(`${name} ${division}`);
        expect(rankForRp(low + span - 1).name).toBe(`${name} ${division}`);
      }
    }
    expect(rankForRp(11393, "钻石 III").name).toBe("钻石 IV");
    expect(rankForRp(11792, "钻石 III").name).toBe("钻石 IV");
    expect(rankForRp(12000).name).toBe("钻石 III");
    expect(rankForRp(15000)).toMatchObject({ name: "大师", color: "#b58ce2" });
  });
});
