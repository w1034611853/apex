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
  row.game.ended_at = startedAt;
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
    expect(rankForRp(10450).name).toBe("白金 II");
    expect(rankForRp(10450, "白金 II").name).toBe("白金 II");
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

  test("round trips every non-uniform 2026 division boundary", async () => {
    const { rankDivisions } = await import("./rpTrend");
    let previousEnd = -1;
    for (const division of rankDivisions) {
      expect(division.rp).toBe(previousEnd + 1);
      const name = `${division.name}${division.division ? ` ${division.division}` : ""}`;
      const high = division.span ? division.rp + division.span - 1 : 999999;
      expect(rankForRp(division.rp).name).toBe(name);
      expect(rankForRp(high).name).toBe(name);
      if (division.rp > 0)
        expect(rankForRp(division.rp - 1).name).not.toBe(name);
      if (high < 999999) expect(rankForRp(high + 1).name).not.toBe(name);
      previousEnd = high;
    }
    expect(previousEnd).toBe(999999);
    expect(rankForRp(5249).name).toBe("白银 I");
    expect(rankForRp(5250).name).toBe("黄金 IV");
    expect(rankForRp(10749).name).toBe("白金 II");
    expect(rankForRp(10750).name).toBe("白金 I");
    expect(rankForRp(11749).name).toBe("白金 I");
    expect(rankForRp(11750, "钻石 III").name).toBe("钻石 IV");
    expect(rankForRp(12750).name).toBe("钻石 III");
    expect(rankForRp(15749).name).toBe("钻石 I");
    expect(rankForRp(15750)).toMatchObject({ name: "大师", color: "#b58ce2" });
  });

  test("backtracks known deltas from a lobby-only total RP anchor", () => {
    const lobbyAnchor = {
      accountName: "account-a",
      rankTier: "钻石 IV",
      rankPoints: 12060,
      observedAt: 3,
    };
    const trend = buildRpTrend(
      [match(1, 50), match(2, -20)],
      null,
      lobbyAnchor,
    );
    expect(trend.points.map((point) => point.rp)).toEqual([
      12030, 12080, 12060,
    ]);
    expect(trend.netChange).toBe(30);
    expect(trend.points.at(-1)).toMatchObject({ lobby: true, rp: 12060 });

    const unknown = buildRpTrend(
      [match(1, null), match(2, -20)],
      null,
      lobbyAnchor,
    );
    expect(unknown.points.map((point) => point.rp)).toEqual([12080, 12060]);
    expect(unknown.points[0].row).toBeNull();
    expect(unknown.netChange).toBe(-20);
  });

  test("isolates legacy and current rank tables without a false cross-version gain", () => {
    const legacy = match(1, null, 10450);
    legacy.game.rank_table_version = "legacy_v1";
    legacy.stats!.rank_tier = "Platinum I";
    const current = match(2, 50, 10950);
    current.game.rank_table_version = "current_v2";
    current.stats!.rank_tier = "Platinum I";
    const trend = buildRpTrend([current, legacy]);

    expect(trend.points.map((point) => point.rp)).toEqual([
      10450, 10450, 10900, 10950,
    ]);
    expect(trend.netChange).toBe(50);
    expect(trend.points.at(-2)?.versionBreak).toBe(true);
    expect(rankForRp(10450, "Platinum I", "legacy_v1").name).toBe("Platinum I");
    expect(rankForRp(11310, "Diamond IV", "legacy_v1").name).toBe("Diamond IV");
    expect(rankForRp(13120, "Diamond III", "legacy_v1").name).toBe(
      "Diamond III",
    );
  });

  test("uses a same-account live lobby total as the latest trend anchor", () => {
    const rows = [match(1, 50, 3000), match(2, null)];
    const trend = buildRpTrend(rows, null, {
      accountName: "account-a",
      rankTier: "白银 III",
      rankPoints: 3100,
      observedAt: 3,
    });
    expect(trend.points.map((point) => point.rp)).toEqual([
      2950, 3000, 3000, 3100,
    ]);
    expect(trend.points.at(-1)).toMatchObject({ lobby: true, rp: 3100 });
    expect(trend.currentRp).toBe(3100);
    expect(trend.mode).toBe("detected");
  });
});

test("mixed versions keep only anchored balances and preserve single lobby points", () => {
  for (const delta of [-20, null])
    for (const old of [10450, undefined])
      for (const lobby of [false, true]) {
        const legacy = match(1, null, old);
        legacy.game.rank_table_version = "legacy_v1";
        const current = match(2, delta);
        current.game.rank_table_version = "current_v2";
        const trend = buildRpTrend(
          [legacy, current],
          null,
          lobby
            ? {
                accountName: "A",
                rankTier: "白金 I",
                rankPoints: 10950,
                observedAt: 3,
              }
            : null,
        );
        expect(trend.points.length).toBeGreaterThan(0);
        expect(trend.mode).toBe(lobby || old ? "detected" : "relative");
        expect(trend.currentRp).toBe(lobby ? 10950 : (old ?? delta ?? 0));
        if (lobby) expect(trend.points.at(-1)?.lobby).toBe(true);
      }
});

test("RP trends ignore pubs, mixtape and LTM rows including zero deltas", () => {
  const ranked = match(1, 50, 3000);
  const pubs = match(2, 0);
  pubs.game.mode = "pubs";
  pubs.stats!.rank_tier = null;
  const control = match(3, 0);
  control.game.mode = "Control";
  control.stats!.rank_tier = null;
  const wildcard = match(4, 0);
  wildcard.game.mode = "Wildcard";
  wildcard.stats!.rank_tier = null;

  const trend = buildRpTrend([wildcard, control, ranked, pubs]);
  expect(trend.points.map((point) => point.rp)).toEqual([2950, 3000]);
  expect(trend.netChange).toBe(50);
  expect(trend.points[1].row?.game.id).toBe("match-1");
});
