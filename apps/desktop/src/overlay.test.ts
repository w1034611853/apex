import { describe, expect, test } from "vitest";
import {
  createOverlayTracker,
  deriveOverlayView,
  OverlayStatus,
  RANKED_CONFIRM_MS,
  RING_CONFIRM_MS,
  SUMMARY_CONFIRM_MS,
} from "./overlay_model";

function baseStatus(overrides: Partial<OverlayStatus> = {}): OverlayStatus {
  return {
    state: "recording",
    auto: true,
    scene_kind: "in_match",
    match_state: "in_match",
    actual_fps: 54.2,
    live_kills: 0,
    live_knocks: 0,
    live_assists: 0,
    live_participations: 0,
    live_damage: 0,
    live_rings_count: 0,
    live_match_elapsed_secs: 0,
    live_summary_captured: false,
    live_ranked_captured: false,
    live_ranked_watching: false,
    saved_matches_count: 0,
    ranked_revision: 0,
    ...overrides,
  };
}

describe("overlay smart status & coaching prompts", () => {
  test("full lifecycle: match start -> identity locked -> M-key hint -> ring ✓ -> summary hint -> saved ✓ -> Ranked hint -> Ranked ✓", () => {
    const tracker = createOverlayTracker();

    // 0. Watching lobby before queue
    let view = deriveOverlayView(
      tracker,
      baseStatus({
        state: "watching",
        scene_kind: "lobby",
        match_state: "idle",
      }),
      1000,
    );
    expect(view.visible).toBe(true);
    expect(view.headerLeft).toBe("自动监控 · 待机");
    expect(view.headerRight).toBeNull();
    expect(view.countersLine).toBeNull();
    expect(view.promptLine).toBeNull();

    // 1. Match starts on Legend Select (0s): start toast + recognizing placeholder
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "legend_select",
        match_state: "in_match",
        live_match_elapsed_secs: 1,
        last_event: { seq: 1, kind: "match_started", title: "开始录制" },
      }),
      2000,
    );
    expect(view.dot).toBe("select");
    expect(view.headerLeft).toBe("选人中 · 新局开始");
    expect(view.headerRight).toBe("已开始录制 · 识别中...");
    expect(view.headerRightMuted).toBe(true);
    expect(view.countersLine).toBe("击杀 0 · 助攻 0 · 老板分 0 · 伤害 0");
    expect(view.promptLine).toEqual({
      tone: "info",
      text: "🎬 已开始录制新对局",
    });

    // 2. Identity progressively locks on Legend Select (account + legend + rank)
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "legend_select",
        live_match_elapsed_secs: 3,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
      }),
      4000,
    );
    expect(view.headerLeft).toBe("选人中 · 新局开始");
    expect(view.headerRight).toBe("MisakaMikoto008 · 动力小子 · 钻石 IV");
    expect(view.headerRightMuted).toBe(false);

    // 3. Dropship / early match (6s..29s): Line 3 hides so HUD never nags during drop
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "in_match",
        live_match_elapsed_secs: 15,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
      }),
      16000,
    );
    expect(view.dot).toBe("rec");
    expect(view.headerLeft).toBe("自动 REC · 54fps · 击倒 0");
    expect(view.promptLine).toBeNull();

    // 4a. In-match >= 30s, map still unknown & rings == 0 -> combined map + ring M-key hint
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "in_match",
        live_match_elapsed_secs: 31,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
      }),
      32000,
    );
    expect(view.promptLine).toEqual({
      tone: "hint",
      text: "💡 按一下 M 开大地图，辅助识别地图与毒圈",
    });

    // 4b. Map locks ("电涌区"), rings still 0 -> ring-specific M-key hint & full 4-chip header
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "in_match",
        live_match_elapsed_secs: 35,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
        live_map_name: "电涌区",
      }),
      36000,
    );
    expect(view.headerRight).toBe(
      "MisakaMikoto008 · 动力小子 · 钻石 IV · 电涌区",
    );
    expect(view.promptLine).toEqual({
      tone: "hint",
      text: "💡 按一下 M 开大地图，可记录本轮毒圈",
    });

    // 5. Player presses M -> ring 1 captured -> green ✓ for 5s, then hides during combat
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "in_match",
        live_match_elapsed_secs: 40,
        live_rings_count: 1,
        live_knocks: 1,
        live_kills: 2,
        live_assists: 1,
        live_damage: 664,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
        live_map_name: "电涌区",
      }),
      40_000,
    );
    expect(view.headerLeft).toBe("自动 REC · 54fps · 击倒 1");
    expect(view.countersLine).toBe("击杀 2 · 助攻 1 · 老板分 0 · 伤害 664");
    expect(view.promptLine).toEqual({
      tone: "ok",
      text: "✓ 已记录第 1 轮毒圈",
    });

    // Still visible just before 5s
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "in_match",
        live_match_elapsed_secs: 44,
        live_rings_count: 1,
        live_kills: 2,
        live_assists: 1,
        live_damage: 664,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
        live_map_name: "电涌区",
      }),
      40_000 + RING_CONFIRM_MS - 100,
    );
    expect(view.promptLine?.text).toBe("✓ 已记录第 1 轮毒圈");

    // Disappears after 5s so HUD stays minimal during fights
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "in_match",
        live_match_elapsed_secs: 46,
        live_rings_count: 1,
        live_kills: 2,
        live_assists: 1,
        live_damage: 664,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
        live_map_name: "电涌区",
      }),
      40_000 + RING_CONFIRM_MS + 100,
    );
    expect(view.promptLine).toBeNull();

    // 6. Match ends -> enters post-match summary scene before card captured
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "summary",
        match_state: "tentative_end",
        live_match_elapsed_secs: 600,
        live_rings_count: 1,
        live_kills: 2,
        live_assists: 1,
        live_damage: 664,
        live_summary_captured: false,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
        live_map_name: "电涌区",
      }),
      60_000,
    );
    expect(view.promptLine).toEqual({
      tone: "hint",
      text: "💡 停留「总结」页 1 秒，自动记录战绩",
    });

    // 7. Summary card captured & saved (before Ranked watching or when not waiting on Ranked)
    view = deriveOverlayView(
      tracker,
      baseStatus({
        scene_kind: "summary",
        match_state: "tentative_end",
        live_match_elapsed_secs: 601,
        live_rings_count: 1,
        live_placement: 12,
        live_kills: 2,
        live_assists: 1,
        live_damage: 664,
        live_summary_captured: true,
        saved_matches_count: 1,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
        live_map_name: "电涌区",
      }),
      61_000,
    );
    expect(view.promptLine).toEqual({
      tone: "ok",
      text: "✓ 本局战绩已入库（#12 · 2/1 · 664伤）",
    });

    // 8. Post-match 30s Ranked observer starts watching -> takes priority 1
    view = deriveOverlayView(
      tracker,
      baseStatus({
        state: "watching",
        scene_kind: "summary",
        match_state: "idle",
        live_placement: 12,
        live_kills: 2,
        live_assists: 1,
        live_damage: 664,
        live_summary_captured: true,
        live_ranked_watching: true,
        live_ranked_captured: false,
        saved_matches_count: 1,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_rank_tier: "钻石 IV",
        live_map_name: "电涌区",
      }),
      63_000,
    );
    expect(view.dot).toBe("watch");
    expect(view.promptLine).toEqual({
      tone: "hint",
      text: "💡 切到「排位」页停留 1 秒，自动记录加减分",
    });

    // 9. Player switches to 排位 tab -> Ranked RP captured -> green confirmation for ~6s
    view = deriveOverlayView(
      tracker,
      baseStatus({
        state: "watching",
        scene_kind: "summary",
        match_state: "idle",
        live_placement: 12,
        live_kills: 2,
        live_assists: 1,
        live_damage: 664,
        live_summary_captured: true,
        live_ranked_watching: true,
        live_ranked_captured: true,
        live_rank_tier: "钻石 IV",
        live_rp_delta: 207,
        ranked_revision: 1,
        saved_matches_count: 1,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_map_name: "电涌区",
      }),
      65_000,
    );
    expect(view.promptLine).toEqual({
      tone: "ok",
      text: "✓ 排位已更新（钻石 IV · +207 RP）",
    });

    // 10. After 6s Ranked confirmation expires and player returns to lobby -> minimal standby pill
    view = deriveOverlayView(
      tracker,
      baseStatus({
        state: "watching",
        scene_kind: "lobby",
        match_state: "idle",
        live_summary_captured: true,
        live_ranked_watching: false,
        live_ranked_captured: true,
        live_rank_tier: "钻石 IV",
        live_rp_delta: 207,
        ranked_revision: 1,
        saved_matches_count: 1,
        live_player_name: "MisakaMikoto008",
        live_legend: "动力小子",
        live_map_name: "电涌区",
      }),
      65_000 + RANKED_CONFIRM_MS + 100,
    );
    expect(view.headerLeft).toBe("自动监控 · 待机");
    // Stale match legend & map are omitted in lobby; account & rank persist
    expect(view.headerRight).toBe("MisakaMikoto008 · 钻石 IV");
    expect(view.countersLine).toBeNull();
    expect(view.promptLine).toBeNull();
  });

  test("summary confirmation auto-hides after 5s when not waiting on Ranked, and negative RP formats cleanly", () => {
    const tracker = createOverlayTracker();
    deriveOverlayView(
      tracker,
      baseStatus({ scene_kind: "summary", live_summary_captured: false }),
      1000,
    );
    let view = deriveOverlayView(
      tracker,
      baseStatus({
        state: "watching",
        scene_kind: "lobby",
        live_summary_captured: true,
        saved_matches_count: 1,
        live_kills: 0,
        live_assists: 0,
        live_damage: 120,
      }),
      2000,
    );
    expect(view.promptLine).toEqual({
      tone: "ok",
      text: "✓ 本局战绩已入库（0/0 · 120伤）",
    });

    view = deriveOverlayView(
      tracker,
      baseStatus({
        state: "watching",
        scene_kind: "lobby",
        live_summary_captured: true,
        saved_matches_count: 1,
      }),
      2000 + SUMMARY_CONFIRM_MS + 50,
    );
    expect(view.promptLine).toBeNull();

    // Negative RP delta formatting
    view = deriveOverlayView(
      tracker,
      baseStatus({
        state: "watching",
        scene_kind: "summary",
        live_ranked_captured: true,
        live_rank_tier: "白金 II",
        live_rp_delta: -38,
        ranked_revision: 1,
      }),
      10_000,
    );
    expect(view.promptLine).toEqual({
      tone: "ok",
      text: "✓ 排位已更新（白金 II · -38 RP）",
    });
  });

  test("new match requeue clears post-match confirmations while keeping preserved account & rank", () => {
    const tracker = createOverlayTracker();
    deriveOverlayView(
      tracker,
      baseStatus({
        state: "watching",
        scene_kind: "summary",
        live_ranked_captured: true,
        live_rank_tier: "钻石 IV",
        live_rp_delta: 120,
        ranked_revision: 1,
        live_player_name: "MisakaMikoto008",
      }),
      1000,
    );

    const nextMatch = deriveOverlayView(
      tracker,
      baseStatus({
        state: "recording",
        scene_kind: "legend_select",
        live_match_elapsed_secs: 0,
        live_player_name: "MisakaMikoto008",
        live_rank_tier: "钻石 IV",
        live_legend: null,
        live_map_name: null,
        live_rings_count: 0,
        live_summary_captured: false,
        live_ranked_captured: false,
        live_ranked_watching: false,
        last_event: { seq: 2, kind: "match_started", title: "开始录制" },
      }),
      2000,
    );
    expect(nextMatch.headerLeft).toBe("选人中 · 新局开始");
    expect(nextMatch.headerRight).toBe("MisakaMikoto008 · 钻石 IV");
    expect(nextMatch.promptLine).toEqual({
      tone: "info",
      text: "🎬 已开始录制新对局",
    });
  });
});

test("ring M-key hint fires once per HUD round and stays silent while spectating", () => {
  const tracker = createOverlayTracker();
  const status = (overrides: Partial<OverlayStatus> = {}) =>
    baseStatus({
      live_match_elapsed_secs: 90,
      live_map_name: "电涌区",
      live_hud_ring_round: 1,
      ...overrides,
    });
  let view = deriveOverlayView(tracker, status(), 31_000);
  expect(view.promptLine?.text).toContain("可记录本轮毒圈");
  expect(
    deriveOverlayView(tracker, status(), 32_000).promptLine,
  ).not.toBeNull();
  expect(deriveOverlayView(tracker, status(), 40_000).promptLine).toBeNull();

  view = deriveOverlayView(
    tracker,
    status({
      live_rings_count: 1,
      live_ring_round: 1,
      live_ring_source: "full_map",
      live_ring_confidence: 0.82,
    }),
    45_000,
  );
  expect(view.promptLine?.text).toBe("✓ 已记录第 1 轮毒圈");
  expect(
    deriveOverlayView(
      tracker,
      status({
        live_rings_count: 1,
        live_ring_round: 1,
        live_ring_source: "full_map",
        live_ring_confidence: 0.82,
      }),
      55_000,
    ).promptLine,
  ).toBeNull();

  expect(
    deriveOverlayView(tracker, status({ live_hud_ring_round: 2 }), 60_000)
      .promptLine?.text,
  ).toContain("可记录本轮毒圈");
  view = deriveOverlayView(
    tracker,
    status({
      live_hud_ring_round: 2,
      live_rings_count: 2,
      live_ring_round: 2,
      live_ring_source: "full_map",
      live_ring_confidence: 0.91,
    }),
    61_000,
  );
  expect(view.promptLine?.text).toBe("✓ 已记录第 2 轮毒圈");
  expect(
    deriveOverlayView(
      tracker,
      status({
        live_hud_ring_round: 2,
        live_rings_count: 2,
        live_ring_round: 2,
        live_ring_source: "full_map",
        live_ring_confidence: 0.91,
      }),
      70_000,
    ).promptLine,
  ).toBeNull();

  for (const override of [
    { live_spectating: true },
    { live_player_alive: false },
  ]) {
    expect(
      deriveOverlayView(
        tracker,
        status({ live_hud_ring_round: 3, ...override }),
        80_000,
      ).promptLine,
    ).toBeNull();
  }
});

test("spectating shows one stable phase and suppresses start and M-key prompts", () => {
  const tracker = createOverlayTracker();
  const status = baseStatus({
    scene_kind: "spectating",
    match_state: "spectating",
    live_spectating: true,
    live_player_alive: false,
    live_match_elapsed_secs: 1,
    live_hud_ring_round: 2,
    last_event: { seq: 8, kind: "match_started", title: "开始录制" },
  });
  for (const now of [1000, 2000, 31000, 90000]) {
    const view = deriveOverlayView(tracker, status, now);
    expect(view.headerLeft).toBe("观战中 · 54fps · 击倒 0");
    expect(view.promptLine).toBeNull();
  }
  const respawned = deriveOverlayView(
    tracker,
    baseStatus({
      scene_kind: "in_match",
      match_state: "in_match",
      live_spectating: false,
      live_player_alive: true,
      live_match_elapsed_secs: 95,
    }),
    95000,
  );
  expect(respawned.headerLeft).toBe("自动 REC · 54fps · 击倒 0");
});
