import { createRoot } from "react-dom/client";
import { listen } from "@tauri-apps/api/event";
import {
  createOverlayTracker,
  deriveOverlayView,
  OverlayDot,
  OverlayStatus,
  OverlayTone,
} from "./overlay_model";

const dotColors: Record<OverlayDot, string> = {
  rec: "#ff4856",
  select: "#ffb020",
  watch: "#38bdf8",
  standby: "#34d399",
};

const promptStyles: Record<
  OverlayTone,
  { color: string; bg: string; border: string }
> = {
  hint: {
    color: "#fde68a",
    bg: "rgba(245, 158, 11, 0.14)",
    border: "#f59e0b",
  },
  ok: {
    color: "#6ee7b7",
    bg: "rgba(16, 185, 129, 0.16)",
    border: "#10b981",
  },
  info: {
    color: "#bae6fd",
    bg: "rgba(56, 189, 248, 0.14)",
    border: "#38bdf8",
  },
  error: {
    color: "#fca5a5",
    bg: "rgba(239, 68, 68, 0.18)",
    border: "#ef4444",
  },
};

const root = createRoot(document.getElementById("hud")!);
const tracker = createOverlayTracker();
let latestPayload: [OverlayStatus, boolean] | null = null;
let expiryTimer: ReturnType<typeof setTimeout> | null = null;

function renderLatest() {
  if (expiryTimer) {
    clearTimeout(expiryTimer);
    expiryTimer = null;
  }
  if (!latestPayload) return;
  const [status, toast] = latestPayload;
  const audio = (status as OverlayStatus & { audio_status?: string }).audio_status;
  const [game, mic] = audio?.split(" · ") ?? [];
  const signal = (source: string) => source.includes("已收到音频包") ? "已收到音频包" : "未收到音频包";
  const now = Date.now();
  const view = deriveOverlayView(tracker, status, now, toast);
  if (view.nextExpiryMs && view.nextExpiryMs > now) {
    expiryTimer = setTimeout(renderLatest, view.nextExpiryMs - now + 20);
  }
  if (!view.visible) {
    root.render(null);
    return;
  }
  const tone = view.promptLine ? promptStyles[view.promptLine.tone] : null;
  root.render(
    <div className="hud-wrap">
      <style>{`
        .hud-wrap {
          display: flex;
          justify-content: flex-end;
          padding: 2px 4px;
          font: 600 13px/19px "Segoe UI", "PingFang SC", "Microsoft YaHei UI", system-ui, sans-serif;
          color: #f4f7fb;
          pointer-events: none;
          user-select: none;
          font-variant-numeric: tabular-nums;
        }
        .hud-card {
          display: inline-flex;
          flex-direction: column;
          gap: 3px;
          max-width: 100%;
          box-sizing: border-box;
          padding: 8px 14px;
          background: rgba(13, 18, 26, 0.88);
          border: 1px solid rgba(255, 255, 255, 0.15);
          border-radius: 15px;
          box-shadow: 0 6px 18px rgba(0, 0, 0, 0.34);
        }
        .hud-line1 {
          display: flex;
          align-items: center;
          gap: 6px;
          white-space: nowrap;
          overflow: hidden;
        }
        .hud-left {
          flex-shrink: 0;
          display: inline-flex;
          align-items: center;
          gap: 6px;
        }
        .hud-dot {
          font-size: 11px;
          line-height: 1;
        }
        .hud-sep {
          color: rgba(255, 255, 255, 0.34);
          flex-shrink: 0;
        }
        .hud-right {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          color: #dbe7f5;
        }
        .hud-right-muted {
          color: #94a3b8;
          font-weight: 500;
        }
        .hud-line2 {
          color: #cbd5e1;
          white-space: nowrap;
          overflow: hidden;
          text-overflow: ellipsis;
          font-size: 12.5px;
          line-height: 18px;
        }
        .hud-line3 {
          margin-top: 2px;
          padding: 3px 8px;
          border-radius: 8px;
          font-size: 12px;
          line-height: 17px;
          white-space: nowrap;
          overflow: hidden;
          text-overflow: ellipsis;
        }
      `}</style>
      <div className="hud-card">
        <div className="hud-line1">
          <span className="hud-left">
            <span className="hud-dot" style={{ color: dotColors[view.dot] }}>
              ●
            </span>
            <span>{view.headerLeft}</span>
          </span>
          {view.headerRight && (
            <>
              <span className="hud-sep">·</span>
              <span
                className={
                  view.headerRightMuted
                    ? "hud-right hud-right-muted"
                    : "hud-right"
                }
              >
                {view.headerRight}
              </span>
            </>
          )}
        </div>
        {game && (
          <div className="hud-line2">
            {game.split(/[（ ：]/)[0]} · {signal(game)}
            {mic && ` · 麦克风${signal(mic)}`}
          </div>
        )}
        {view.countersLine && (
          <div className="hud-line2">{view.countersLine}</div>
        )}
        {view.promptLine && tone && (
          <div
            className="hud-line3"
            style={{
              color: tone.color,
              background: tone.bg,
              borderLeft: `2.5px solid ${tone.border}`,
            }}
          >
            {view.promptLine.text}
          </div>
        )}
      </div>
    </div>,
  );
}

listen<[OverlayStatus, boolean]>("hud", ({ payload }) => {
  latestPayload = payload;
  renderLatest();
});
