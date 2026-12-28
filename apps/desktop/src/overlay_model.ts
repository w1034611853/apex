export type OverlayEvent = {
  seq: number;
  kind: string;
  title: string;
  detail?: string;
};

export type OverlayStatus = {
  state: string;
  auto?: boolean;
  scene_kind?: string;
  match_state?: string;
  actual_fps?: number;
  live_kills?: number;
  live_knocks?: number;
  live_assists?: number;
  live_participations?: number;
  live_damage?: number;
  live_player_name?: string | null;
  live_legend?: string | null;
  live_rank_tier?: string | null;
  rank_tier?: string | null;
  rank_points?: number | null;
  live_rp_delta?: number | null;
  live_placement?: number | null;
  live_map_name?: string | null;
  live_map?: string | null;
  live_rings_count?: number;
  live_ring_round?: number;
  live_ring_source?: string;
  live_ring_confidence?: number;
  live_hud_ring_round?: number;
  live_spectating?: boolean;
  live_player_alive?: boolean;
  live_match_elapsed_secs?: number;
  live_summary_captured?: boolean;
  live_ranked_captured?: boolean;
  live_ranked_watching?: boolean;
  saved_matches_count?: number;
  ranked_revision?: number;
  overlay_notice?: string | null;
  overlay_hint?: string | null;
  last_event?: OverlayEvent | null;
};

export type OverlayTone = "hint" | "ok" | "info" | "error";
export type OverlayDot = "rec" | "select" | "watch" | "standby";

export type OverlayLine3 = {
  tone: OverlayTone;
  text: string;
};

export type OverlayViewModel = {
  visible: boolean;
  dot: OverlayDot;
  headerLeft: string;
  headerRight: string | null;
  headerRightMuted: boolean;
  countersLine: string | null;
  promptLine: OverlayLine3 | null;
  nextExpiryMs: number | null;
};

export type OverlayTracker = {
  initialized: boolean;
  lastEventSeq: number;
  lastRingsCount: number;
  wasSummaryCaptured: boolean;
  wasRankedCaptured: boolean;
  lastSavedMatchesCount: number;
  lastRankedRevision: number;
  ringConfirmedUntil: number;
  ringHintedRound: number;
  ringHintUntil: number;
  summaryConfirmedUntil: number;
  rankedConfirmedUntil: number;
};

export const RING_CONFIRM_MS = 5000;
export const SUMMARY_CONFIRM_MS = 5000;
export const RANKED_CONFIRM_MS = 6000;
export const MATCH_START_NOTICE_SECS = 6;
export const RING_HINT_AFTER_SECS = 30;

export function createOverlayTracker(): OverlayTracker {
  return {
    initialized: false,
    lastEventSeq: 0,
    lastRingsCount: 0,
    wasSummaryCaptured: false,
    wasRankedCaptured: false,
    lastSavedMatchesCount: 0,
    lastRankedRevision: 0,
    ringConfirmedUntil: 0,
    ringHintedRound: 0,
    ringHintUntil: 0,
    summaryConfirmedUntil: 0,
    rankedConfirmedUntil: 0,
  };
}

function cleanText(v?: string | null): string | null {
  const trimmed = v?.trim();
  return trimmed ? trimmed : null;
}

export function formatRankedConfirmation(s: OverlayStatus): string {
  const details: string[] = [];
  const tier = cleanText(s.live_rank_tier) ?? cleanText(s.rank_tier);
  if (tier) details.push(tier);
  if (s.live_rp_delta != null) {
    const sign = s.live_rp_delta >= 0 ? "+" : "";
    details.push(`${sign}${s.live_rp_delta} RP`);
  } else if (s.rank_points != null) {
    details.push(`${s.rank_points} RP`);
  }
  return details.length
    ? `✓ 排位已更新（${details.join(" · ")}）`
    : "✓ 排位已更新";
}

export function formatSummaryConfirmation(s: OverlayStatus): string {
  const details: string[] = [];
  if (s.live_placement != null) details.push(`#${s.live_placement}`);
  details.push(`${s.live_kills ?? 0}/${s.live_assists ?? 0}`);
  details.push(`${s.live_damage ?? 0}伤`);
  return `✓ 本局战绩已入库（${details.join(" · ")}）`;
}

export function deriveOverlayView(
  tracker: OverlayTracker,
  s: OverlayStatus,
  nowMs: number,
  toast = false,
): OverlayViewModel {
  const rings = s.live_rings_count ?? 0;
  const summaryCaptured = Boolean(s.live_summary_captured);
  const rankedCaptured = Boolean(s.live_ranked_captured);
  const savedCount = s.saved_matches_count ?? 0;
  const rankedRev = s.ranked_revision ?? 0;
  const elapsed = s.live_match_elapsed_secs ?? 0;
  const eventSeq = s.last_event?.seq ?? 0;
  const isNewMatchEvent =
    s.last_event?.kind === "match_started" && eventSeq !== tracker.lastEventSeq;
  if (isNewMatchEvent) {
    tracker.ringHintedRound = 0;
    tracker.ringHintUntil = 0;
  }

  if (
    isNewMatchEvent ||
    (s.state === "recording" &&
      rings === 0 &&
      !summaryCaptured &&
      !rankedCaptured &&
      s.scene_kind !== "summary")
  ) {
    tracker.ringConfirmedUntil = 0;
    tracker.summaryConfirmedUntil = 0;
    tracker.rankedConfirmedUntil = 0;
  }

  if (!tracker.initialized) {
    tracker.initialized = true;
    tracker.lastSavedMatchesCount = savedCount;
    tracker.lastRankedRevision = rankedRev;
    if (rings > 0 && s.state === "recording") {
      tracker.ringConfirmedUntil = nowMs + RING_CONFIRM_MS;
    }
    if (summaryCaptured && s.scene_kind !== "lobby") {
      tracker.summaryConfirmedUntil = nowMs + SUMMARY_CONFIRM_MS;
    }
    if (rankedCaptured && s.scene_kind !== "lobby") {
      tracker.rankedConfirmedUntil = nowMs + RANKED_CONFIRM_MS;
    }
  } else {
    if (rings > tracker.lastRingsCount && rings > 0) {
      tracker.ringConfirmedUntil = nowMs + RING_CONFIRM_MS;
    } else if (rings === 0) {
      tracker.ringConfirmedUntil = 0;
    }

    if (
      (summaryCaptured && !tracker.wasSummaryCaptured) ||
      savedCount > tracker.lastSavedMatchesCount
    ) {
      tracker.summaryConfirmedUntil = nowMs + SUMMARY_CONFIRM_MS;
    }

    if (
      (rankedCaptured && !tracker.wasRankedCaptured) ||
      rankedRev > tracker.lastRankedRevision
    ) {
      tracker.rankedConfirmedUntil = nowMs + RANKED_CONFIRM_MS;
    }
  }

  tracker.lastEventSeq = eventSeq;
  tracker.lastRingsCount = rings;
  tracker.wasSummaryCaptured = summaryCaptured;
  tracker.wasRankedCaptured = rankedCaptured;
  tracker.lastSavedMatchesCount = savedCount;
  tracker.lastRankedRevision = rankedRev;

  const isRecording = s.state === "recording" || s.state === "starting";
  const isWatching = s.state === "watching";
  const isSpectating =
    isRecording &&
    (s.scene_kind === "spectating" ||
      s.match_state === "spectating" ||
      Boolean(s.live_spectating));
  const isSelect =
    !isSpectating &&
    (s.state === "recording" ||
      s.state === "watching" ||
      s.state === "starting") &&
    (s.scene_kind === "legend_select" ||
      s.scene_kind === "pre_match" ||
      s.scene_kind === "countdown" ||
      s.match_state === "countdown");
  const mapName = cleanText(s.live_map_name) ?? cleanText(s.live_map);
  const ringRound = s.live_ring_round ?? rings;
  const calibrated =
    ringRound > 0 &&
    (s.live_ring_source === "full_map" ||
      (s.live_ring_confidence ?? 0) >= 0.25);
  const hudRound = s.live_hud_ring_round || Math.max(1, ringRound);
  const canHint =
    isRecording &&
    !isSpectating &&
    (s.scene_kind === "in_match" || s.scene_kind === "in_match_hud") &&
    elapsed >= RING_HINT_AFTER_SECS &&
    s.live_player_alive !== false &&
    !s.live_spectating &&
    (hudRound > ringRound || !calibrated);
  if (calibrated && hudRound <= ringRound) tracker.ringHintUntil = 0;
  if (canHint && tracker.ringHintedRound < hudRound) {
    tracker.ringHintedRound = hudRound;
    tracker.ringHintUntil = nowMs + 5000;
  }
  const showRingHint = canHint && nowMs < tracker.ringHintUntil;
  const rankTier = cleanText(s.live_rank_tier) ?? cleanText(s.rank_tier);
  const playerName = cleanText(s.live_player_name);
  const legendName = cleanText(s.live_legend);

  let promptLine: OverlayLine3 | null = null;
  let activeExpiry: number | null = null;

  if (s.live_ranked_watching && !rankedCaptured) {
    promptLine = {
      tone: "hint",
      text: "💡 切到「排位」页停留 1 秒，自动记录加减分",
    };
  } else if (rankedCaptured && nowMs < tracker.rankedConfirmedUntil) {
    promptLine = {
      tone: "ok",
      text: formatRankedConfirmation(s),
    };
    activeExpiry = tracker.rankedConfirmedUntil;
  } else if (nowMs < tracker.summaryConfirmedUntil) {
    promptLine = {
      tone: "ok",
      text: formatSummaryConfirmation(s),
    };
    activeExpiry = tracker.summaryConfirmedUntil;
  } else if (s.scene_kind === "summary" && !summaryCaptured) {
    promptLine = {
      tone: "hint",
      text: "💡 停留「总结」页 1 秒，自动记录战绩",
    };
  } else if (rings > 0 && nowMs < tracker.ringConfirmedUntil) {
    promptLine = {
      tone: "ok",
      text: `✓ 已记录第 ${rings} 轮毒圈`,
    };
    activeExpiry = tracker.ringConfirmedUntil;
  } else if (showRingHint) {
    promptLine = {
      tone: "hint",
      text: mapName
        ? "💡 按一下 M 开大地图，可记录本轮毒圈"
        : "💡 按一下 M 开大地图，辅助识别地图与毒圈",
    };
  } else if (isRecording && !isSpectating && elapsed < MATCH_START_NOTICE_SECS) {
    promptLine = {
      tone: "info",
      text: s.auto === false ? "🎬 手动录制已开启" : "🎬 已开始录制新对局",
    };
  } else if (toast && s.last_event) {
    const e = s.last_event;
    if (e.kind === "bookmark_added") {
      promptLine = {
        tone: "ok",
        text: e.detail ? `✓ 已添加高光书签 · ${e.detail}` : "✓ 已添加高光书签",
      };
    } else if (e.kind === "error") {
      promptLine = {
        tone: "error",
        text: e.detail ? `${e.title} · ${e.detail}` : e.title,
      };
    } else if (e.kind === "auto_watch_started" && !isRecording && !isWatching) {
      promptLine = {
        tone: "info",
        text: "自动监控已开启 · 等待 Apex 启动",
      };
    } else if (e.kind === "apex_detected" && !isRecording) {
      promptLine = {
        tone: "ok",
        text: "✓ 已检测到 Apex 窗口",
      };
    }
  }

  let dot: OverlayDot = "standby";
  let headerLeft = s.auto === false ? "录屏就绪" : "自动监控 · 待机";
  if (isSelect) {
    dot = "select";
    headerLeft =
      isRecording && (s.live_knocks ?? 0) > 0
        ? `选人中 · 新局开始 · 击倒 ${s.live_knocks}`
        : "选人中 · 新局开始";
  } else if (isSpectating) {
    dot = "rec";
    const fps = Math.round(s.actual_fps ?? 0) || "–";
    headerLeft = `观战中 · ${fps}fps · 击倒 ${s.live_knocks ?? 0}`;
  } else if (isRecording) {
    dot = "rec";
    const fps = Math.round(s.actual_fps ?? 0) || "–";
    headerLeft = `${s.auto === false ? "手动" : "自动"} REC · ${fps}fps · 击倒 ${s.live_knocks ?? 0}`;
  } else if (s.live_ranked_watching) {
    dot = "watch";
    headerLeft = "自动监控 · 待机";
  } else if (isWatching) {
    dot = "standby";
    headerLeft = "自动监控 · 待机";
  }

  const inPostMatchFlow =
    s.scene_kind === "summary" ||
    Boolean(s.live_ranked_watching) ||
    nowMs < tracker.summaryConfirmedUntil ||
    nowMs < tracker.rankedConfirmedUntil;

  const chips = (
    isRecording || isSelect || inPostMatchFlow
      ? [playerName, legendName, rankTier, mapName]
      : [playerName, rankTier]
  ).filter((v): v is string => Boolean(v));

  let headerRight: string | null = null;
  let headerRightMuted = false;
  if (chips.length > 0) {
    headerRight = chips.join(" · ");
  } else if (isRecording || isSelect) {
    headerRight = "已开始录制 · 识别中...";
    headerRightMuted = true;
  }

  const countersLine =
    isRecording || inPostMatchFlow
      ? `击杀 ${s.live_kills ?? 0} · 助攻 ${s.live_assists ?? 0} · 老板分 ${s.live_participations ?? 0} · 伤害 ${s.live_damage ?? 0}`
      : null;

  const visible =
    isRecording ||
    isWatching ||
    Boolean(s.live_ranked_watching) ||
    promptLine !== null;

  return {
    visible,
    dot,
    headerLeft,
    headerRight,
    headerRightMuted,
    countersLine,
    promptLine,
    nextExpiryMs: activeExpiry,
  };
}
