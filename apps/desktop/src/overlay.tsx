import { createRoot } from "react-dom/client";
import { listen } from "@tauri-apps/api/event";
type Status = {
  state: string;
  live_kills: number;
  live_knocks: number;
  live_assists: number;
  live_participations: number;
  live_damage: number;
  actual_fps: number;
  last_event?: { seq: number; kind: string; title: string; detail?: string };
};
const titles: Record<string, string> = {
  apex_detected: "Apex 已检测",
  match_started: "对局开始 · 自动录制中",
  analysis_started: "对局结束 · 正在后台分析",
  bookmark_added: "已添加高光书签",
};
const root = createRoot(document.getElementById("hud")!);
listen<[Status & { auto: boolean }, boolean]>(
  "hud",
  ({ payload: [s, toast] }) => {
    const e = s.last_event;
    root.render(
      <div
        style={{
          display: "grid",
          justifyItems: "end",
          gap: 8,
          font: "600 14px/20px system-ui",
          color: "#fff",
        }}
      >
        <style>{`span{display:inline-block;max-width:100%;box-sizing:border-box;overflow:hidden;text-overflow:ellipsis;padding:8px 16px;background:#10151ee8;border:1px solid #ffffff24;border-radius:22px;white-space:nowrap;font-variant-numeric:tabular-nums}b{color:#ff4856}@keyframes toast{0%,100%{opacity:0}6%,85%{opacity:1}}`}</style>
        {s.state === "recording" && (
          <span>
            <b>•</b> {s.auto ? "自动" : "手动"} REC ·{" "}
            {Math.round(s.actual_fps) || "–"}fps · 击倒 {s.live_knocks}
            <br />
            击杀 {s.live_kills} · 助攻 {s.live_assists} · 老板分{" "}
            {s.live_participations} · 伤害 {s.live_damage}
          </span>
        )}
        {toast && e && (
          <span
            key={e.seq}
            style={{
              animation: "toast 4s both",
              borderLeft: "3px solid #ff4856",
            }}
          >
            {e.kind === "match_started" && !s.auto
              ? "手动录制中"
              : ["analysis_ready", "kill", "knock"].includes(e.kind) && e.detail
                ? e.detail
                : (titles[e.kind] ?? e.title)}
          </span>
        )}
      </div>,
    );
  },
);
