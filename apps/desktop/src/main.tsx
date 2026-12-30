import {
  useState,
  useEffect,
  useMemo,
  useReducer,
  useRef,
  ReactNode,
  Dispatch,
  SetStateAction,
} from "react";
import { createRoot } from "react-dom/client";
import {
  Badge,
  Switch,
  Layout,
  Menu,
  ConfigProvider,
  theme,
  Table,
  Card,
  Statistic,
  Progress,
  Button,
  Space,
  Tag,
  Empty,
  Select,
  Segmented,
  Slider,
  Checkbox,
  Input,
  Alert,
  message,
  Tooltip,
  Typography,
  Modal,
  Popconfirm,
} from "antd";
import {
  Activity,
  Target,
  Monitor,
  Play,
  Pause,
  ShieldCheck,
  ChevronsUp,
  RefreshCw,
  Settings as SettingsIcon,
  Share2,
  Clapperboard,
} from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import {
  aggregate,
  filterRowsByMode,
  gameMode,
  gameModeColor,
  gameModeLabel,
  desktop,
  list,
  listAccounts,
  deleteAccount,
  renameAccount,
  review,
  heat,
  getMapImage,
  position,
  seek,
  Row,
  Review,
  Hit,
  Heat,
  AccountSummary,
  trackSegments,
  filterTrackSegments,
  Actor,
  ModeFilter,
  SquadMember,
} from "./data";
import MatchEditModal from "./MatchEditModal";
import SettingsPage from "./SettingsPage";
import OnboardingModal from "./OnboardingModal";
import UpdateModal from "./UpdateModal";
import CommunityActivationModal from "./CommunityActivationModal";
import ShareCardModal from "./ShareCardModal";
import HighlightClipper, { EventClipButton } from "./HighlightClipper";
import HighlightReelModal, {
  createHighlightReelDraft,
  type HighlightReelDraft,
} from "./HighlightReelModal";
import InteractiveMapViewport from "./InteractiveMapViewport";
import {
  analyzeRound,
  normalizeRingZones,
  playerRingState,
  survivedRound,
  timelineRings,
} from "./ringAnalysis";
import { RpTrendCard } from "./RpTrendCard";
import type { LobbyRpAnchor } from "./rpTrend";
import {
  PlayableMask,
  isPlayableHeatPoint,
  loadPlayableMask,
} from "./mapBounds";
import { useUpdater } from "./updater";
import {
  DEFAULT_PREFERENCES,
  Preferences,
  readAutoStartWatch,
  readMinimizeToTray,
  refreshSequence,
  saveRecordingPreferences,
  onboardingDecision,
} from "./settings";
import { useVersionGesture } from "./versionGesture";
import "./style.css";
const options = (values: string[]) =>
  values.map((value) => ({ value, label: value }));
const signed = (n: number) => (n > 0 ? "+" + n : String(n));
const clock = (ms: number) =>
  [Math.floor(ms / 60000), Math.floor(ms / 1000) % 60]
    .map((n) => String(n).padStart(2, "0"))
    .join(":");
export const pages = ["战绩总览", "战术复盘", "录制与监控", "设置"];
export const tacticalViews = ["单局轨迹复盘", "多局热力图"] as const;
export type TacticalView = (typeof tacticalViews)[number];
export function tacticalViewReducer(
  current: TacticalView,
  action: TacticalView | "toggle",
): TacticalView {
  if (action !== "toggle") return action;
  return current === "单局轨迹复盘" ? "多局热力图" : "单局轨迹复盘";
}
export function TacticalViewSwitcher({
  value,
  onChange,
}: {
  value: TacticalView;
  onChange: (view: TacticalView) => void;
}) {
  return (
    <Segmented
      className="tactical-view-switcher"
      aria-label="战术复盘视图"
      options={tacticalViews.map((view) => ({ value: view, label: view }))}
      value={value}
      onChange={(view) => onChange(view as TacticalView)}
    />
  );
}
const ALL_ACCOUNTS = "__all_accounts__";
const ACCOUNT_PREFERENCE = "apex-replay.selected-account";
const accountLabel = (name: string) => name || "未归类账号";
const fail = (e: unknown) => message.error(String(e));
type Totals = ReturnType<typeof aggregate>;
export function Overview({
  rows: allRows,
  open,
  edit,
  totals,
  accountKey = ALL_ACCOUNTS,
  lobbyAnchor,
}: {
  rows: Row[];
  open: (id: string) => void;
  edit: (row: Row) => void;
  totals?: Totals;
  accountKey?: string;
  lobbyAnchor?: LobbyRpAnchor | null;
}) {
  const [modeFilter, setModeFilter] = useState<ModeFilter>("all");
  const rows = filterRowsByMode(allRows, modeFilter);
  const a = modeFilter === "all" && totals ? totals : aggregate(rows);
  const multiple = new Set(rows.map((r) => r.game.account_name)).size > 1;
  const trendKey = rows[0]?.game.account_name ?? accountKey;
  const valid = rows.some((r) => r.stats?.damage != null),
    rated = rows.some((r) => r.stats?.placement != null);
  const [group, set] = useState("传奇");
  return (
    <>
      <Space style={{ marginBottom: 16 }}>
        <Segmented
          aria-label="对局模式筛选"
          value={modeFilter}
          onChange={(value) => setModeFilter(value as ModeFilter)}
          options={[
            { value: "all", label: "全部模式" },
            { value: "ranked", label: "排位赛" },
            { value: "pubs", label: "普通匹配" },
            { value: "mixtape", label: "混战/娱乐" },
          ]}
        />
      </Space>
      {lobbyAnchor && (
        <Alert
          type="success"
          showIcon
          message={`大厅实时段位 · ${lobbyAnchor.rankTier} · ${lobbyAnchor.rankPoints} RP`}
          description="该读数已按当前账号作为 RP 趋势的最新真实锚点。"
          style={{ marginBottom: 16 }}
        />
      )}
      <div className="metrics">
        {Object.entries({
          总场次: a.total,
          吃鸡率: rated ? a.win.toFixed(1) + "%" : "—",
          场均伤害: valid ? Math.round(a.damage) : "—",
          "K/D": rows.some((r) => r.stats?.kills != null)
            ? a.kd.toFixed(2)
            : "—",
          排位分净变化:
            !multiple &&
            rows.some(
              (r) => gameMode(r) === "ranked" && r.stats?.rp_delta != null,
            )
              ? signed(a.rp)
              : "—",
        }).map(([title, value]) => (
          <Card key={title}>
            <Statistic title={title} value={value} formatter={() => value} />
          </Card>
        ))}
      </div>
      <div className="split">
        {multiple ? (
          <Card title="RP 趋势">请选择单个账号查看 RP 趋势</Card>
        ) : (
          <RpTrendCard
            key={trendKey}
            rows={rows}
            accountKey={trendKey}
            lobbyAnchor={lobbyAnchor}
          />
        )}
        <Card
          className="match-distribution-card"
          title="对局分布"
          extra={
            <Segmented
              options={["传奇", "地图"]}
              value={group}
              onChange={set}
            />
          }
        >
          <div className="match-distribution-list">
            {Object.entries(group === "传奇" ? a.legends : a.maps)
              .sort((a, b) => b[1] - a[1])
              .map(([name, n]) => (
                <div className="match-distribution-item" key={name}>
                  <div className="match-distribution-item-heading">
                    <span>{name}</span>
                    <span>{n} 场</span>
                  </div>
                  <Progress
                    percent={(100 * n) / a.total}
                    size="small"
                    showInfo={false}
                    strokeColor={{ from: "#8a3943", to: "#62b8b5" }}
                    trailColor="#272c36"
                  />
                </div>
              ))}
          </div>
        </Card>
      </div>
      <Card
        title="对局历史"
        extra={
          <Typography.Text type="secondary">点击对局进入复盘 ↗</Typography.Text>
        }
      >
        <Table<Row>
          className="match-history-table"
          rowKey={(r) => r.game.id}
          dataSource={rows}
          pagination={{ pageSize: 8, hideOnSinglePage: true }}
          scroll={{ x: "max-content" }}
          onRow={(r) => ({
            onClick: () => open(r.game.id),
            style: { cursor: "pointer" },
          })}
          columns={[
            {
              title: "时间",
              width: 220,
              render: (_, r) => (
                <Space>
                  {new Date(r.game.started_at).toLocaleString("zh-CN")}
                  {r.game.needs_review && (
                    <Tooltip title={r.game.review_note || "请核对对局数据"}>
                      <Tag color="amber">待确认</Tag>
                    </Tooltip>
                  )}
                </Space>
              ),
            },
            {
              title: "账号",
              width: 170,
              render: (_: unknown, r: Row) => {
                const name = r.game.account_name.trim();
                return (
                  <Typography.Text
                    ellipsis={{ tooltip: name || "未归类" }}
                    style={{
                      maxWidth: 150,
                      color: name ? undefined : "#8e96a8",
                    }}
                  >
                    {name || "未归类"}
                  </Typography.Text>
                );
              },
            },
            {
              title: "模式",
              width: 110,
              render: (_, r) => (
                <Tooltip title={r.game.rp_source === "ranked_top_unverified" ? "排位页顶部读数（未核实）" : undefined}>
                  <Tag color={gameModeColor(r)}>{gameModeLabel(r)}</Tag>
                </Tooltip>
              ),
            },
            ...(["map_name", "legend"] as const).map((key, i) => ({
              title: i ? "传奇" : "地图",
              width: i ? 130 : 160,
              dataIndex: ["game", key],
              filters: Object.keys(i ? a.legends : a.maps).map((value) => ({
                value,
                text: value,
              })),
              onFilter: (v: unknown, r: Row) => r.game[key] === v,
            })),
            {
              title: "排名",
              width: 80,
              render: (_, r) => (
                <Tag color={r.stats?.placement === 1 ? "gold" : undefined}>
                  {r.stats?.placement ? "#" + r.stats.placement : "—"}
                </Tag>
              ),
            },
            {
              title: "击杀 / 助攻",
              width: 120,
              render: (_, r) =>
                r.stats
                  ? (r.stats.kills ?? "—") + " / " + (r.stats.assists ?? "—")
                  : "—",
            },
            {
              title: "伤害",
              width: 100,
              render: (_, r) => r.stats?.damage ?? "—",
            },
            {
              title: "段位",
              width: 110,
              render: (_, r) => r.stats?.rank_tier ?? "—",
            },
            {
              title: "总 RP",
              width: 110,
              render: (_, r) => r.stats?.rank_points ?? "—",
            },
            {
              title: "排位分变化",
              width: 120,
              render: (_, r) =>
                r.stats?.rp_delta == null ? (
                  "—"
                ) : (
                  <b
                    style={{
                      color: r.stats.rp_delta >= 0 ? "#65dfbc" : "#ff6868",
                    }}
                  >
                    {signed(r.stats.rp_delta)}
                  </b>
                ),
            },
            {
              title: "操作",
              width: 80,
              render: (_, r) => (
                <Button
                  size="small"
                  autoInsertSpace={false}
                  onClick={(event) => {
                    event.stopPropagation();
                    edit(r);
                  }}
                >
                  核对
                </Button>
              ),
            },
          ]}
        />
      </Card>
    </>
  );
}
const pois: Record<string, string[]> = {
  "World's Edge": ["Skyhook", "Fragment", "Lava Siphon"],
  "Storm Point": ["North Pad", "Cascade Falls", "Barometer"],
  "Broken Moon": ["The Core", "Terraformer", "The Divide"],
  "E-District": ["Resort", "City Hall", "Stadium"],
};
const mapKeys: Record<string, string> = {
  世界尽头: "worlds_edge",
  "World's Edge": "worlds_edge",
  风暴点: "storm_point",
  "Storm Point": "storm_point",
  电涌区: "e_district",
  "E-District": "e_district",
};
const actorStyles = {
  self: { color: "#ade4ef", dash: undefined },
  teammate_1: { color: "#f59e0b", dash: "6 4" },
  teammate_2: { color: "#a855f7", dash: "6 4" },
} as const;
export function MapBackdrop({ mapDataUrl }: { mapDataUrl: string }) {
  return (
    <image
      href={mapDataUrl}
      xlinkHref={mapDataUrl}
      x={0}
      y={0}
      width={1000}
      height={1000}
      preserveAspectRatio="none"
      opacity={0.88}
    />
  );
}
function useMapImage(name: string) {
  const key = mapKeys[name];
  const [mapDataUrl, setMapDataUrl] = useState("");
  useEffect(() => {
    let live = true;
    setMapDataUrl("");
    if (key)
      getMapImage(name)
        .then((url) => live && setMapDataUrl(url))
        .catch(fail);
    return () => {
      live = false;
    };
  }, [name, key]);
  return mapDataUrl;
}
function Grid({
  name,
  mapDataUrl,
  children,
}: {
  name: string;
  mapDataUrl: string;
  children: ReactNode;
}) {
  return (
    <div className="grid" style={{ overflow: "hidden" }}>
      <svg viewBox="0 0 1000 1000" style={{ overflow: "hidden" }}>
        {mapDataUrl && <MapBackdrop mapDataUrl={mapDataUrl} />}
        {Array.from({ length: 10 }, (_, i) => (
          <text key={i} x={40 + i * 100} y={32} fill="#79899c" fontSize={22}>
            {String.fromCharCode(65 + i)}
          </text>
        ))}
        {(pois[name] ?? []).map((p, i) => (
          <text
            key={p}
            x={[90, 465, 630][i]}
            y={220 + 287 * i}
            fontSize="27"
            fill="#8798ab"
          >
            {p}
          </text>
        ))}
      </svg>
      {children}
    </div>
  );
}
const colors: Record<string, string> = {
  knock: "#ffc34e",
  elim: "#ff5353",
  kill: "#ff5353",
  assist: "#59ddc3",
  death: "#b994ff",
};
const label: Record<string, string> = {
  knock: "击倒",
  elim: "淘汰",
  kill: "击杀",
  squad_wipe: "团灭",
  bookmark: "书签",
  self_downed: "倒地",
  assist: "助攻",
  assist_elim: "助攻淘汰",
  assist_knock: "助攻击倒",
  death: "阵亡",
};
export function SquadStats({ members }: { members: SquadMember[] }) {
  if (!members.length) return null;
  return (
    <Card className="squad-stats" title="本局小队战绩">
      <div className="squad-stats-grid">
        {members.map((member) => (
          <section
            className={`squad-member-card${member.is_local ? " local" : ""}`}
            key={`${member.player_name}-${member.is_local}`}
          >
            <Space wrap>
              <Typography.Text strong>{member.player_name}</Typography.Text>
              <Tag color={member.is_local ? "cyan" : undefined}>
                {member.is_local ? "本人" : "队友"}
              </Tag>
            </Space>
            <Typography.Text type="secondary" className="squad-member-legend">
              {member.legend || "传奇未知"}
            </Typography.Text>
            <div className="squad-member-metrics">
              <Statistic title="伤害" value={member.damage ?? "—"} />
              <Statistic title="击杀" value={member.kills ?? "—"} />
              <Statistic title="助攻" value={member.assists ?? "—"} />
              <Statistic title="击倒" value={member.knocks ?? "—"} />
            </div>
            {member.survival_time_s != null && (
              <Typography.Text type="secondary">
                存活 {clock(member.survival_time_s * 1000)}
              </Typography.Text>
            )}
          </section>
        ))}
      </div>
    </Card>
  );
}

export function replayMediaTime(matchMs: number, offsetMs?: number | null) {
  return Math.max(0, matchMs + (offsetMs === null ? 0 : (offsetMs ?? 0)));
}

export function replayMatchTime(
  mediaMs: number,
  durationMs: number,
  offsetMs?: number | null,
) {
  const relative = mediaMs - (offsetMs === null ? 0 : (offsetMs ?? 0));
  return Math.max(0, Math.min(durationMs, relative));
}

export function Replay({
  r,
  reelDraft,
  onReelDraftChange,
}: {
  r: Review;
  reelDraft?: HighlightReelDraft;
  onReelDraftChange?: (
    change: (current: HighlightReelDraft) => HighlightReelDraft,
  ) => void;
}) {
  const [t, time] = useState(0),
    [playing, play] = useState(false),
    [speed, rate] = useState(1),
    [active, select] = useState(""),
    [rings, toggle] = useState<number[]>([]),
    [ringMode, setRingMode] = useState<"timeline" | "all">("timeline"),
    [actors, toggleActors] = useState<Actor[]>([
      "self",
      "teammate_1",
      "teammate_2",
    ]),
    [broken, error] = useState(false);
  const [reelOpen, setReelOpen] = useState(false);
  const video = useRef<HTMLVideoElement>(null);
  const [media, setMedia] = useState<{ path: string; ms: number }>();
  const mapDataUrl = useMapImage(r.game.map_name);
  const path = r.game.video_path;
  const offsetMs = r.game.video_start_ms;
  const matchDuration = Math.max(
    1,
    (r.game.ended_at ?? r.game.started_at) - r.game.started_at,
  );
  const duration =
    offsetMs === null && media && media.path === path
      ? media.ms
      : matchDuration;
  const eventTime = (event: Hit) =>
    event.timestamp_ms - (offsetMs === null ? 0 : (offsetMs ?? 0));
  // Keep export events on the source clock. Map consumers use match time.
  const offset = offsetMs ?? 0;
  const tracks = r.track_points.map((point) => ({
    ...point, timestamp_ms: point.timestamp_ms - offset,
  }));
  const orderedRings = normalizeRingZones(r.ring_zones.map((zone) => ({
    ...zone,
    timestamp_ms: zone.timestamp_ms - offset,
    closing_started_at_ms: zone.closing_started_at_ms == null ? zone.closing_started_at_ms : zone.closing_started_at_ms - offset,
    closed_at_ms: zone.closed_at_ms == null ? zone.closed_at_ms : zone.closed_at_ms - offset,
  })));
  useEffect(() => {
    toggle(orderedRings.map((zone) => zone.round));
    setRingMode("timeline");
    select("");
  }, [r.game.id]);
  useEffect(() => {
    const v = video.current;
    if (v) {
      v.playbackRate = speed;
      if (playing) v.play().catch(() => play(false));
      else v.pause();
      return;
    }
    if (!playing) return;
    let last = performance.now();
    const timer = setInterval(() => {
      const now = performance.now(),
        dt = now - last;
      last = now;
      time((x) => Math.min(duration, x + dt * speed));
    }, 50);
    return () => clearInterval(timer);
  }, [playing, speed, broken, duration]);
  useEffect(() => {
    if (t >= duration) play(false);
  }, [t, duration]);
  function jump(ms: number, id = "") {
    const target = Math.max(0, Math.min(duration, ms));
    select(id);
    time(target);
    if (video.current)
      video.current.currentTime = replayMediaTime(target, offsetMs) / 1000;
  }
  const hit = (e: Hit) => jump(seek(eventTime(e)), e.id);
  const segments = filterTrackSegments(trackSegments(tracks), actors);
  const p = actors.includes("self")
    ? position(
        tracks.filter((p) => (p.actor ?? "self") === "self"),
        t,
      )
    : undefined;
  const activeRings = timelineRings(orderedRings, t);
  const visibleRings =
    ringMode === "all"
      ? orderedRings.filter(
          (zone) =>
            rings.includes(zone.round) || active === `ring-${zone.round}`,
        )
      : [activeRings.current, activeRings.next].flatMap((zone) =>
          zone ? [zone] : [],
        );
  const ringState = playerRingState(p, activeRings.current ?? activeRings.next);
  const actorOptions = [
    { value: "self", label: "本人" },
    ...(["teammate_1", "teammate_2"] as const)
      .filter(
        (actor) =>
          r.game[`${actor}_name`] ||
          r.track_points.some((p) => p.actor === actor),
      )
      .map((actor) => ({
        value: actor as Actor,
        label: `${actor === "teammate_1" ? "队友 1" : "队友 2"}${r.game[`${actor}_name`] ? ` (${r.game[`${actor}_name`]})` : ""}`,
      })),
  ];
  return (
    <>
      <SquadStats members={r.squad_members ?? []} />
      <div className="split">
        <Card
          title={r.game.map_name}
          extra={
            <Space direction="vertical" size={4}>
              <Checkbox.Group
                options={actorOptions}
                value={actors}
                onChange={(values) =>
                  toggleActors(values.map(String) as Actor[])
                }
              />
              <Space wrap size={4}>
                <Segmented
                  size="small"
                  value={ringMode}
                  options={[
                    { value: "timeline", label: "跟随时间轴" },
                    { value: "all", label: "显示全部" },
                  ]}
                  onChange={(value) => setRingMode(value as "timeline" | "all")}
                />
                {orderedRings.map((zone) => (
                  <Tag.CheckableTag
                    key={zone.round}
                    checked={rings.includes(zone.round)}
                    onChange={(checked) => {
                      toggle((current) =>
                        checked
                          ? [...new Set([...current, zone.round])]
                          : current.filter((round) => round !== zone.round),
                      );
                      jump(zone.timestamp_ms, `ring-${zone.round}`);
                    }}
                  >
                    R{zone.round}
                  </Tag.CheckableTag>
                ))}
              </Space>
            </Space>
          }
        >
          <InteractiveMapViewport resetKey={r.game.id}>
            <Grid name={r.game.map_name} mapDataUrl={mapDataUrl}>
              <svg viewBox="0 0 1000 1000" style={{ overflow: "hidden" }}>
                {visibleRings.map((z) => {
                  const current = z.round === activeRings.current?.round;
                  const selected = active === `ring-${z.round}`;
                  return (
                    <Tooltip
                      key={z.round}
                      title={`R${z.round} · ${z.source === "full_map" ? "大地图精确标定" : z.source === "minimap_arc" ? "小地图多帧弧线拟合" : "旧记录"}`}
                    >
                      <circle
                        cx={z.center_x}
                        cy={z.center_y}
                        r={z.radius}
                        stroke={
                          selected ? "#ffffff" : current ? "#f2b84b" : "#78acf5"
                        }
                        fill={current ? "#f2b84b0b" : "#569bff09"}
                        strokeWidth={selected || current ? 4 : 3}
                        strokeDasharray={current ? undefined : "11 6"}
                        onClick={() => jump(z.timestamp_ms, `ring-${z.round}`)}
                      />
                    </Tooltip>
                  );
                })}
                {segments.map(({ actor, segment_id, points }, i) => (
                  <polyline
                    key={`${actor}:${segment_id}:${i}`}
                    points={points
                      .map((q) => q.map_x + "," + q.map_y)
                      .join(" ")}
                    stroke={actorStyles[actor].color}
                    strokeDasharray={actorStyles[actor].dash}
                    strokeWidth="5"
                    strokeLinejoin="round"
                    fill="none"
                  />
                ))}
                {r.combat_events.map(
                  (e) =>
                    e.map_x != null &&
                    e.map_y != null && (
                      <Tooltip
                        key={e.id}
                        title={
                          clock(eventTime(e)) +
                          " · " +
                          (label[e.kind] ?? e.kind)
                        }
                      >
                        <circle
                          className="marker"
                          cx={e.map_x}
                          cy={e.map_y}
                          r={active === e.id ? 23 : 15}
                          fill={colors[e.kind] ?? "#59ddc3"}
                          stroke={active === e.id ? "white" : "#151821"}
                          strokeWidth="5"
                          onClick={() => hit(e)}
                        />
                      </Tooltip>
                    ),
                )}
                {p && (
                  <circle
                    className="pulse"
                    cx={p.map_x}
                    cy={p.map_y}
                    r="13"
                    fill="white"
                    stroke="#16bfee"
                    strokeWidth="6"
                    pointerEvents="none"
                  />
                )}
              </svg>
            </Grid>
          </InteractiveMapViewport>
          <div className="ring-analysis" aria-label="毒圈轮次分析">
            <Space wrap size={8}>
              <Tag color="blue">
                本局存活至 R
                {survivedRound(
                  orderedRings,
                  (r.stats?.survival_secs ?? duration / 1000) * 1000,
                )}
              </Tag>
              {activeRings.current && (
                <Tag>当前 R{activeRings.current.round}</Tag>
              )}
              {activeRings.next && (
                <Tag color="cyan">下一轮 R{activeRings.next.round}</Tag>
              )}
              <Tag
                color={
                  ringState === "inside"
                    ? "green"
                    : ringState === "outside"
                      ? "orange"
                      : "default"
                }
              >
                {ringState === "inside"
                  ? "圈内"
                  : ringState === "outside"
                    ? "跑毒中（圈外）"
                    : "玩家位置未知"}
              </Tag>
            </Space>
            <div className="ring-analysis-rounds">
              {orderedRings.map((zone, index) => {
                const analysis = analyzeRound(
                  zone,
                  orderedRings[index + 1],
                  tracks,
                  duration,
                );
                return (
                  <Button
                    key={zone.round}
                    size="small"
                    type={active === `ring-${zone.round}` ? "primary" : "text"}
                    onClick={() =>
                      jump(zone.timestamp_ms, `ring-${zone.round}`)
                    }
                  >
                    R{zone.round} ·{" "}
                    {zone.source === "full_map"
                      ? "M 精确"
                      : zone.source === "minimap_arc"
                        ? "弧线拟合"
                        : "旧记录"}
                    {analysis.insideRatio != null &&
                      ` · 圈内 ${Math.round(analysis.insideRatio * 100)}%`}
                    {analysis.entryDistance != null &&
                      analysis.entryDistance > 0 &&
                      ` · 进圈 ${Math.round(analysis.entryDistance)}`}
                  </Button>
                );
              })}
            </div>
          </div>
        </Card>
        <Card
          title="回放时间轴"
          extra={<Tag>{path && !broken ? "本地视频" : "轨迹模拟"}</Tag>}
        >
          {path && !broken && (
            <video
              ref={video}
              src={
                "__TAURI_INTERNALS__" in window
                  ? convertFileSrc(path, "apexmedia")
                  : path
              }
              onLoadedMetadata={(e) => {
                const seconds = e.currentTarget.duration;
                if (Number.isFinite(seconds) && seconds > 0) {
                  setMedia({ path, ms: seconds * 1000 });
                  if (offsetMs !== null && offsetMs !== undefined)
                    e.currentTarget.currentTime = offsetMs / 1000;
                  time(
                    replayMatchTime(
                      e.currentTarget.currentTime * 1000,
                      seconds * 1000,
                      offsetMs,
                    ),
                  );
                }
              }}
              onTimeUpdate={(e) => {
                const mediaMs = e.currentTarget.currentTime * 1000;
                const endMs = replayMediaTime(matchDuration, offsetMs);
                if (offsetMs !== null && mediaMs >= endMs) {
                  e.currentTarget.pause();
                  e.currentTarget.currentTime = endMs / 1000;
                  time(matchDuration);
                  play(false);
                } else {
                  time(replayMatchTime(mediaMs, duration, offsetMs));
                }
              }}
              onEnded={() => {
                time(duration);
                play(false);
              }}
              onError={() => {
                error(true);
                message.warning("视频无法播放，已切换到模拟回放");
              }}
            />
          )}
          <Slider
            value={t}
            max={duration}
            onChange={(v) => jump(v)}
            tooltip={{ formatter: (v) => clock(v ?? 0) }}
          />
          <Space wrap>
            <Button
              type="primary"
              aria-label={playing ? "暂停" : "播放"}
              icon={playing ? <Pause size={16} /> : <Play size={16} />}
              onClick={() => {
                if (t >= duration) jump(0);
                play(!playing);
              }}
            />
            {clock(t)} / {clock(duration)}
            <Segmented
              options={[1, 2, 4].map((value) => ({
                value,
                label: value + "×",
              }))}
              value={speed}
              onChange={rate}
            />
          </Space>
          <HighlightClipper
            videoPath={path}
            currentMs={t}
            durationMs={matchDuration}
            offsetMs={offsetMs}
            mediaDurationMs={
              media && media.path === path ? media.ms : undefined
            }
          />
          <div className="events-heading">
            <h3>战斗事件</h3>
            <Tooltip
              title={
                path
                  ? "勾选自动打点或添加自定义时间点，合并导出高光视频"
                  : "此对局没有本地录像"
              }
            >
              <Button
                className="highlight-reel-entry"
                size="small"
                icon={<Clapperboard size={15} />}
                disabled={!path}
                onClick={() => setReelOpen(true)}
              >
                高光一键成片
              </Button>
            </Tooltip>
          </div>
          <div className="events">
            {!r.combat_events.length && <Empty />}
            {r.combat_events.map((e) => (
              <div className="event-row" key={e.id}>
                <Button
                  block
                  className="event-seek"
                  type={active === e.id ? "primary" : "text"}
                  onClick={() => hit(e)}
                >
                  {clock(eventTime(e))}{" "}
                  <Tag color={colors[e.kind] ?? "cyan"}>
                    {label[e.kind] ?? e.kind}
                  </Tag>
                  {e.kind === "bookmark" && e.label && <span>{e.label}</span>}
                  {e.map_x == null ? "未定位" : "↗"}
                </Button>
                <EventClipButton
                  videoPath={path}
                  timestampMs={e.timestamp_ms}
                  durationMs={matchDuration}
                  offsetMs={offsetMs}
                  mediaDurationMs={
                    media && media.path === path ? media.ms : undefined
                  }
                  label={label[e.kind] ?? e.kind}
                />
              </div>
            ))}
          </div>
        </Card>
        <HighlightReelModal
          open={reelOpen}
          videoPath={path}
          durationMs={matchDuration}
          mediaDurationMs={media && media.path === path ? media.ms : undefined}
          offsetMs={r.game.video_start_ms}
          events={r.combat_events}
          onClose={() => setReelOpen(false)}
          draft={reelDraft}
          onDraftChange={onReelDraftChange}
        />
      </div>
    </>
  );
}
function Density({
  maps,
  accountName,
  revision,
}: {
  maps: string[];
  accountName: string | null;
  revision: number;
}) {
  const [map, choose] = useState(maps[0]),
    [kind, filter] = useState("all"),
    [points, set] = useState<Heat[]>([]),
    [mask, setMask] = useState<PlayableMask | null>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const mapDataUrl = useMapImage(map);
  useEffect(() => {
    if (!maps.includes(map)) choose(maps[0]);
  }, [maps, map]);
  useEffect(() => {
    let live = true;
    set([]);
    heat(map, kind, accountName)
      .then((p) => live && set(p))
      .catch(fail);
    return () => {
      live = false;
    };
  }, [map, kind, accountName, revision]);
  useEffect(() => {
    let live = true;
    setMask(null);
    void loadPlayableMask(mapDataUrl).then((value) => {
      if (live) setMask(value);
    });
    return () => {
      live = false;
    };
  }, [mapDataUrl]);
  const playablePoints = useMemo(
    () => points.filter((point) => isPlayableHeatPoint(point, mask)),
    [points, mask],
  );
  useEffect(() => {
    const c = canvas.current!.getContext("2d")!;
    c.clearRect(0, 0, 1000, 1000);
    const peak = Math.max(1, ...playablePoints.map((p) => p.count));
    c.globalCompositeOperation = "lighter";
    for (const { map_x: x, map_y: y, count } of playablePoints) {
      const g = c.createRadialGradient(x, y, 0, x, y, 115);
      g.addColorStop(0, "#ffcb65");
      g.addColorStop(0.36, "#fa4036ac");
      g.addColorStop(1, "#aa103000");
      c.globalAlpha = Math.sqrt(count / peak);
      c.fillStyle = g;
      c.fillRect(x - 115, y - 115, 230, 230);
    }
  }, [playablePoints]);
  const cells: Record<string, number> = {};
  for (const p of playablePoints) {
    const key =
      String.fromCharCode(65 + Math.floor(p.map_x / 100)) +
      (1 + Math.floor(p.map_y / 100));
    cells[key] = (cells[key] ?? 0) + p.count;
  }
  return (
    <>
      <Space wrap>
        <Select
          style={{ width: 180 }}
          options={options(maps)}
          value={map}
          onChange={choose}
        />
        <Segmented
          value={kind}
          onChange={filter}
          options={["all", "elim", "knock", "death", "drop"].map(
            (value, i) => ({
              value,
              label: ["全部", "淘汰", "击倒", "阵亡", "落点"][i],
            }),
          )}
        />
      </Space>
      <div className="split">
        <Card>
          <InteractiveMapViewport resetKey={map}>
            <Grid name={map} mapDataUrl={mapDataUrl}>
              <canvas width={1000} height={1000} ref={canvas} />
            </Grid>
          </InteractiveMapViewport>
        </Card>
        <Card title="热点排行">
          <Table
            rowKey="key"
            dataSource={Object.entries(cells)
              .map(([key, count]) => ({ key, count }))
              .sort((a, b) => b.count - a.count)}
            columns={[
              { title: "网格", dataIndex: "key" },
              { title: "次数", dataIndex: "count" },
            ]}
            pagination={{ pageSize: 8, hideOnSinglePage: true }}
          />
          落点取首个有效定位。
        </Card>
      </div>
    </>
  );
}
const phases = {
  idle: "空闲",
  starting: "正在启动",
  waiting: "等待 Apex",
  watching: "监控中",
  recording: "录制中",
  stopping: "正在保存",
};
type LiveStatus = {
  actual_fps?: number;
  rank_tier?: string | null;
  rank_points?: number | null;
  live_player_name?: string | null;
  live_legend?: string | null;
  live_rank_tier?: string | null;
  live_lobby_rank_tier?: string | null;
  live_lobby_rank_points?: number | null;
  live_lobby_observed_at?: number | null;
  live_lobby_account_name?: string | null;
  live_map_name?: string | null;
  live_rings_count?: number;
  live_match_elapsed_secs?: number;
  live_summary_captured?: boolean;
  live_ranked_captured?: boolean;
  live_ranked_watching?: boolean;
  live_placement?: number | null;
  live_rp_delta?: number | null;
  overlay_notice?: string | null;
  overlay_hint?: string | null;
  live_kills?: number;
  live_knocks?: number;
  live_assists?: number;
  live_participations?: number;
  live_damage?: number;
  live_deaths?: number;
  live_summary_detected?: boolean;
  saved_matches_count?: number;
  ranked_revision?: number;
  last_saved_match_id?: string;
  last_saved_account_name?: string | null;
  audio_status?: string;
  can_cancel_shutdown?: boolean;
  shutdown_error?: string;
  save_failures?: Record<string,string>;
  last_live_error?: string;
  dropped_frames?: number;
  templates_loaded?: boolean;
  bundled_packs_count?: number;
  bundled_maps_count?: number;
  map_scans?: number;
  live_map?: string | null;
  scene_kind?: string;
  match_state?: string;
  state: keyof typeof phases;
  auto: boolean;
  os: string;
  apex_running: boolean;
  detected_encoders: string[];
  hardware_encoders_probed?: boolean;
  native_media_foundation?: boolean;
  ffmpeg_available: boolean;
  zero_copy_supported: boolean;
  output?: string;
  bookmark_count: number;
  analysis: string;
  queue_status?: {
    queued_count: number;
    active_video?: string;
    last_analyzed_match_id?: string;
    last_analysis_error?: string;
  };
  last_error?: string;
};
function RecorderPanel({
  visible,
  refresh,
  onRecordingChange,
  onActiveChange,
  settings,
  loaded,
  save,
  configure,
  onLobbyRank,
}: {
  visible: boolean;
  refresh: (id?: string, savedAccount?: string) => void;
  onRecordingChange: (recording: boolean) => void;
  onActiveChange: (active: boolean) => void;
  onLobbyRank: (anchor: LobbyRpAnchor | null) => void;
  settings: Preferences;
  loaded: boolean;
  save: (next: Preferences) => void;
  configure: Dispatch<SetStateAction<Preferences>>;
}) {
  const [s, set] = useState<LiveStatus>({
    state: "idle",
    auto: false,
    os: "",
    apex_running: false,
    detected_encoders: [],
    ffmpeg_available: false,
    zero_copy_supported: false,
    bookmark_count: 0,
    analysis: "",
  });
  const [label, edit] = useState(""),
    [busy, lock] = useState(false),
    [probingHardware, setProbingHardware] = useState(false);
  async function probeHardware() {
    if (!desktop || probingHardware) return;
    setProbingHardware(true);
    try {
      set(await invoke<LiveStatus>("probe_hardware_encoders"));
    } catch (e) {
      fail(e);
    } finally {
      setProbingHardware(false);
    }
  }
  const active = s.state !== "idle",
    recording = s.state === "recording",
    pending =
      !!s.queue_status?.active_video ||
      !!s.queue_status?.queued_count ||
      s.analysis === "排队中" ||
      s.analysis === "分析中";
  useEffect(() => {
    onRecordingChange(recording);
    onActiveChange(active);
  }, [recording, active, onActiveChange, onRecordingChange]);
  useEffect(() => {
    if (
      s.live_lobby_rank_tier &&
      s.live_lobby_rank_points != null &&
      s.live_lobby_observed_at != null &&
      s.live_lobby_account_name != null
    ) {
      onLobbyRank({
        accountName: s.live_lobby_account_name,
        rankTier: s.live_lobby_rank_tier,
        rankPoints: s.live_lobby_rank_points,
        observedAt: s.live_lobby_observed_at,
      });
    } else {
      onLobbyRank(null);
    }
  }, [
    s.live_lobby_rank_tier,
    s.live_lobby_rank_points,
    s.live_lobby_observed_at,
    s.live_lobby_account_name,
    onLobbyRank,
  ]);
  useEffect(() => {
    if (visible) void probeHardware();
  }, [visible]);
  useEffect(() => {
    if (!desktop) return;
    let live = true;
    const unlisten = listen<LiveStatus>("analysis_ready", ({ payload }) => {
      if (live) set(payload);
    }).catch(fail);
    const poll = () =>
      invoke<LiveStatus>("get_recorder_status", { passive: !visible })
        .then((v) => {
          if (live) set(v);
        })
        .catch(fail);
    poll();
    const id = setInterval(poll, visible || active || pending ? 500 : 1500);
    return () => {
      live = false;
      clearInterval(id);
      void unlisten.then((stop) => {
        if (typeof stop === "function") stop();
      });
    };
  }, [visible, active, pending]);
  const announcedSave = useRef<string>();
  useEffect(() => {
    const savedId = s.last_saved_match_id;
    const newSave = !!savedId && announcedSave.current !== savedId;
    if (savedId && newSave) announcedSave.current = savedId;
    const id = savedId ?? s.queue_status?.last_analyzed_match_id;
    if (id || s.last_live_error || s.queue_status?.last_analysis_error)
      refresh(id, newSave ? (s.last_saved_account_name ?? "") : undefined);
  }, [
    s.saved_matches_count,
    s.last_saved_match_id,
    s.last_saved_account_name,
    s.ranked_revision,
    s.last_live_error,
    s.queue_status?.last_analyzed_match_id,
    s.queue_status?.last_analysis_error,
  ]);
  async function act(command: string) {
    lock(true);
    try {
      if (desktop) {
        await invoke(command, {
          settings,
          label,
          runAnalysis: settings.auto_analyze,
        });
        set(
          await invoke<LiveStatus>("get_recorder_status", {
            passive: !visible,
          }),
        );
      } else if (command === "add_bookmark")
        set({ ...s, bookmark_count: s.bookmark_count + 1 });
      else if (command === "stop_recording") set({ ...s, state: "idle" });
      else {
        const auto = command === "start_auto_watch";
        set({
          ...s,
          auto,
          state: auto ? "waiting" : "recording",
          output: auto ? undefined : "预览 / apex-demo.mp4",
          bookmark_count: 0,
        });
      }
      if (command === "add_bookmark") edit("");
    } catch (e) {
      fail(e);
    } finally {
      lock(false);
    }
  }
  const notices = <>
    {s.can_cancel_shutdown && <Button onClick={()=>invoke("cancel_shutdown").catch(fail)}>正在保存，取消退出或安装</Button>}
    {s.shutdown_error && <Alert type="warning" message={s.shutdown_error} />}
    {active && s.audio_status && <Alert type={s.audio_status.includes("无游戏声音") ? "warning" : "info"} message={s.audio_status} />}
    {Object.entries(s.save_failures ?? {}).map(([path,error])=><Alert key={path} type="error" message={`保存失败 · ${path} · ${error}`} action={<Button onClick={()=>invoke("retry_save",{path}).catch(fail)}>重试保存</Button>} />)}
  </>;
  if (!visible)
    return (
      <>
        {notices}
        {s.last_live_error && (
          <Alert type="error" message={s.last_live_error} />
        )}
        {s.queue_status?.last_analysis_error && (
          <Alert type="error" message={s.queue_status.last_analysis_error} />
        )}
        {active ? (
          <Button
            danger={recording}
            onClick={() => act("stop_recording")}
            disabled={busy || s.state === "stopping"}
          >
            {recording
              ? s.auto
                ? "自动监控录制中"
                : "手动录屏中"
              : phases[s.state]}{" "}
            · 停止
          </Button>
        ) : null}
      </>
    );
  return (
    <Card
      style={{ marginBottom: 20 }}
      title="录屏与自动监控"
      extra={
        <Badge
          status={recording ? "error" : active ? "processing" : "default"}
          text={
            recording
              ? s.auto
                ? "自动监控 · 对局录制中"
                : "手动录屏中 · 不按局切分"
              : phases[s.state]
          }
        />
      }
    >
      <Space direction="vertical" size="middle" style={{ width: "100%" }}>
        <Space wrap>
          <Tag color={s.apex_running ? "green" : "default"}>
            Apex · {s.apex_running ? "已检测" : "未检测"}
          </Tag>
          <Tag color={s.zero_copy_supported ? "cyan" : "default"}>
            硬件编码 ·{" "}
            {!s.hardware_encoders_probed
              ? "按需检测"
              : s.detected_encoders.join(" / ") || "未检测到"}
          </Tag>
          <Button
            size="small"
            loading={probingHardware}
            onClick={() => void probeHardware()}
          >
            刷新硬件诊断
          </Button>
          <Tag
            color={
              s.native_media_foundation || s.ffmpeg_available
                ? "green"
                : "default"
            }
          >
            {s.native_media_foundation
              ? "原生引擎 · 就绪 (零外部依赖)"
              : `FFmpeg · ${s.ffmpeg_available ? "就绪" : "未检测"}`}
          </Tag>
          <Tag color={s.templates_loaded ? "green" : "default"}>
            {s.templates_loaded ? "模板就绪" : "模板未加载"}
          </Tag>
          <Tag
            color={
              s.bundled_maps_count &&
              s.bundled_maps_count === s.bundled_packs_count
                ? "green"
                : "default"
            }
          >
            内置地图包: {s.bundled_packs_count ?? 0} · 已解码地图:{" "}
            {s.bundled_maps_count ?? 0}
            {recording &&
              ` · 扫描 ${s.map_scans ?? 0} 次 · ${s.live_map ?? "识别中"}`}
          </Tag>
          <Tag>
            实时 {(s.actual_fps ?? 0).toFixed(1)} FPS / 丢帧{" "}
            {s.dropped_frames ?? 0}
          </Tag>
          <Tag>
            场景 · {s.scene_kind || "等待"} / 对局 · {s.match_state || "空闲"}
          </Tag>
          {s.live_lobby_rank_tier && s.live_lobby_rank_points != null && (
            <Tag color="green">
              大厅已读 · {s.live_lobby_rank_tier} · {s.live_lobby_rank_points}{" "}
              RP
            </Tag>
          )}
          <Tag color={s.saved_matches_count ? "green" : "default"}>
            已保存 {s.saved_matches_count ?? 0} 局
          </Tag>
          <span>最新保存 · {s.last_saved_match_id || "—"}</span>
          <span>
            书签 {s.bookmark_count} · {s.analysis || "空闲"}
          </span>
          <span>
            本局实时：击杀 {s.live_kills ?? 0} · 击倒 {s.live_knocks ?? 0} ·
            助攻 {s.live_assists ?? 0} · 老板分 {s.live_participations ?? 0} ·
            伤害 {s.live_damage ?? 0} · 死亡 {s.live_deaths ?? 0}
            {s.live_summary_detected ? " · 已识别结算" : ""}
            {s.rank_tier && " · " + s.rank_tier}
            {s.rank_points != null && " · " + s.rank_points + " RP"}
          </span>
        </Space>
        <Alert
          showIcon
          type="info"
          message={
            !desktop
              ? "浏览器预览仅模拟操作，不会写入文件。"
              : recording && !s.auto
                ? "手动录屏中：不会按局自动切分。点击停止录屏后完成 MP4 并保存复盘。"
                : s.os && s.os !== "windows"
                  ? "离线测试模式 · 手动录制生成测试画面，自动监控仅等待。"
                  : "录制中实时识别战斗、轨迹与结算，结束即保存，无需导入。未找到 Apex 窗口时，手动录屏将录制主屏幕及系统声音。自动监控仅捕获游戏，按局保存录像。"
          }
        />
        <Space wrap>
          <span>画面比例 / 拉伸模式</span>
          <Select
            aria-label="画面比例 / 拉伸模式"
            style={{ width: 310 }}
            disabled={active || !loaded}
            value={settings.aspect_mode}
            onChange={(aspect_mode) => save({ ...settings, aspect_mode })}
            options={[
              { value: "auto", label: "自动检测（推荐）" },
              { value: "native", label: "原生 16:9" },
              { value: "stretch4x3", label: "4:3 拉伸" },
              { value: "stretch16x10", label: "16:10 拉伸" },
              { value: "native21x9", label: "21:9" },
            ]}
          />
        </Space>
        <Space wrap>
          <Input
            style={{ width: 390 }}
            disabled={active || !loaded}
            addonBefore="输出目录"
            placeholder="默认应用录制目录"
            value={settings.output_dir}
            onChange={(e) =>
              configure({ ...settings, output_dir: e.target.value })
            }
            onBlur={() =>
              save({ ...settings, output_dir: settings.output_dir.trim() })
            }
          />
          <Button
            disabled={!desktop || active || !loaded}
            onClick={() =>
              invoke<string | null>("pick_folder", {
                initialDir: settings.output_dir,
              })
                .then((path) => {
                  if (path) save({ ...settings, output_dir: path });
                })
                .catch(fail)
            }
          >
            选择目录
          </Button>
          <Button
            disabled={!desktop || !loaded}
            onClick={() =>
              invoke("open_folder", { path: settings.output_dir }).catch(fail)
            }
          >
            打开目录
          </Button>
        </Space>
        <Space wrap>
          {active ? (
            <Button
              danger
              disabled={busy || s.state === "stopping"}
              onClick={() => act("stop_recording")}
            >
              {s.auto ? "停止监控" : "停止录屏"}
            </Button>
          ) : (
            <>
              <Button
                type="primary"
                disabled={busy || !loaded}
                onClick={() => act("start_manual_recording")}
              >
                手动开始录屏（不按局切分）
              </Button>
              <Button
                disabled={busy || !loaded}
                onClick={() => act("start_auto_watch")}
              >
                开启自动监控
              </Button>
            </>
          )}
          {s.native_media_foundation && <Space>
            <Switch disabled={!loaded || active} checked={settings.system_fallback ?? false}
              onChange={(system_fallback)=>save({...settings,system_fallback})}/>
            不支持进程音频时改用系统混音（会录入通话及其他应用声音）
          </Space>}
          {s.native_media_foundation && (
            <Space>
              <Switch
                disabled={!loaded || active}
                checked={settings.microphone ?? false}
                onChange={(microphone) => save({ ...settings, microphone })}
              />
              混入麦克风（保存为默认设置，重启后仍生效）
            </Space>
          )}
          <Space>
            <Switch
              disabled={!loaded}
              checked={settings.overlay_enabled}
              onChange={(enabled) => {
                const apply = () =>
                  configure((prev) => ({ ...prev, overlay_enabled: enabled }));
                if (desktop)
                  invoke("set_overlay_enabled", { enabled })
                    .then(apply)
                    .catch(fail);
                else apply();
              }}
            />
            桌面悬浮提示 (零注入穿透)
          </Space>
          <Space.Compact>
            <Input
              placeholder="高光名称（可选）"
              value={label}
              onChange={(e) => edit(e.target.value)}
            />
            <Button
              disabled={!recording || busy}
              onClick={() => act("add_bookmark")}
            >
              添加高光书签
            </Button>
          </Space.Compact>
        </Space>
        {s.output && (
          <Space>
            <Typography.Text copyable>{s.output}</Typography.Text>
          </Space>
        )}
        {s.queue_status?.last_analysis_error &&
          s.queue_status.last_analysis_error !== s.last_error && (
            <Alert type="error" message={s.queue_status.last_analysis_error} />
          )}
        {notices}
        {s.last_live_error && (
          <Alert showIcon type="error" message={s.last_live_error} />
        )}
        {s.last_error && <Alert showIcon type="error" message={s.last_error} />}
      </Space>
    </Card>
  );
}
export function RecordingStatusCard({
  reload,
  version,
  checkUpdates,
  checkingUpdates,
}: {
  reload: (id?: string) => void;
  version: string;
  checkUpdates: () => void;
  checkingUpdates: boolean;
}) {
  const [busy, setBusy] = useState(false);
  async function loadDemo() {
    setBusy(true);
    try {
      const id = desktop ? await invoke<string>("seed_demo_data") : undefined;
      reload(id);
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <Card className="recording-status-card" title="运行状态">
      <Space direction="vertical" size="large">
        <Tag color="cyan">
          {!desktop
            ? "浏览器 · 内存演示"
            : navigator.platform.includes("Win")
              ? "Windows · 本地录制"
              : "macOS · 离线复盘"}
        </Tag>
        <Alert
          showIcon
          icon={<ShieldCheck />}
          type="success"
          message="零注入 · 本地分析"
          description="录屏和复盘数据保存在本机，不读取游戏内存，不向游戏注入代码或叠加层。"
        />
        <Space wrap>
          <Tag>当前版本 v{version}</Tag>
          <Button loading={checkingUpdates} onClick={checkUpdates}>
            检查更新
          </Button>
        </Space>
        <Button loading={busy} onClick={() => void loadDemo()}>
          载入演示数据
        </Button>
        <Typography.Text type="secondary">
          四场排位对局，含移动轨迹、缩圈和战斗事件。重复载入会刷新演示对局。
        </Typography.Text>
      </Space>
    </Card>
  );
}
export function AccountManager({
  open,
  close,
  accounts,
  onChanged,
}: {
  open: boolean;
  close: () => void;
  accounts: AccountSummary[];
  onChanged: (oldName: string, newName?: string) => Promise<void>;
}) {
  const [deleting, setDeleting] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<AccountSummary | null>(null);
  const [newName, setNewName] = useState("");
  const [saving, setSaving] = useState(false);
  async function remove(account: AccountSummary) {
    setDeleting(account.account_name);
    try {
      await deleteAccount(account.account_name);
      message.success(
        `已删除账号「${accountLabel(account.account_name)}」的战绩记录`,
      );
      await onChanged(account.account_name);
    } catch (e) {
      fail(e);
    } finally {
      setDeleting(null);
    }
  }
  async function rename() {
    if (!renaming) return;
    const name = newName.trim();
    if (!name) {
      message.warning("请输入新的账号名称");
      return;
    }
    setSaving(true);
    try {
      const oldName = renaming.account_name;
      const count = await renameAccount(oldName, name);
      message.success(
        `已将 ${count} 场战绩改名 / 合并到「${accountLabel(name)}」`,
      );
      setRenaming(null);
      await onChanged(oldName, name);
    } catch (e) {
      fail(e);
    } finally {
      setSaving(false);
    }
  }
  return (
    <Modal
      title="账号管理"
      open={open}
      onCancel={close}
      footer={null}
      width={720}
      destroyOnClose
    >
      <Table<AccountSummary>
        rowKey="account_name"
        dataSource={accounts}
        pagination={false}
        locale={{ emptyText: "暂无账号战绩" }}
        columns={[
          {
            title: "账号",
            width: 220,
            ellipsis: true,
            render: (_, a) => accountLabel(a.account_name),
          },
          { title: "场次", dataIndex: "match_count", width: 70 },
          {
            title: "最新段位 / RP",
            width: 170,
            render: (_, a) =>
              `${a.latest_rank_tier ?? "—"} / ${a.latest_rank_points ?? "—"}`,
          },
          {
            title: "操作",
            width: 220,
            render: (_, a) => (
              <Space>
                <Button
                  size="small"
                  disabled={deleting !== null || saving}
                  onClick={() => {
                    setNewName(a.account_name);
                    setRenaming(a);
                  }}
                >
                  改名 / 合并
                </Button>
                <Popconfirm
                  title={`确认删除账号「${accountLabel(a.account_name)}」的全部 ${a.match_count} 条战绩记录？仅删除本地数据库记录，不会删除磁盘上的 MP4 录像文件。`}
                  okText="确认删除"
                  cancelText="取消"
                  okButtonProps={{
                    danger: true,
                    loading: deleting === a.account_name,
                  }}
                  onConfirm={() => remove(a)}
                >
                  <Button
                    danger
                    size="small"
                    disabled={deleting !== null || saving}
                  >
                    删除账号
                  </Button>
                </Popconfirm>
              </Space>
            ),
          },
        ]}
      />
      <Modal
        title={`改名 / 合并「${accountLabel(renaming?.account_name ?? "")}」`}
        open={renaming !== null}
        onOk={rename}
        onCancel={() => setRenaming(null)}
        okText="确认改名 / 合并"
        cancelText="取消"
        confirmLoading={saving}
        okButtonProps={{ disabled: !newName.trim() }}
      >
        <Input
          autoFocus
          value={newName}
          maxLength={40}
          placeholder="输入正确的账号名称"
          onChange={(e) => setNewName(e.target.value)}
          onPressEnter={rename}
        />
        <Typography.Text type="secondary">
          如果新名称已存在，两个账号的本地战绩会自动合并。
        </Typography.Text>
      </Modal>
    </Modal>
  );
}
type HistoryState = "loading" | "ready" | { error: string };
type DatabaseLocation = { path: string; directory: string };

function HistoryError({
  error,
  version,
  retry,
}: {
  error: string;
  version: string;
  retry: () => void;
}) {
  const [location, setLocation] = useState<DatabaseLocation>();
  const [pathError, setPathError] = useState("");
  useEffect(() => {
    if (desktop) {
      invoke<DatabaseLocation>("get_database_location")
        .then(setLocation)
        .catch((e) => setPathError(String(e)));
    }
  }, []);
  return (
    <Alert
      type="error"
      showIcon
      role="alert"
      message="无法读取对局历史"
      description={
        <Space direction="vertical" style={{ overflowWrap: "anywhere" }}>
          <span>{error}</span>
          <span>Apex Replay v{version}</span>
          {desktop && (
            <span>
              数据库路径　{location?.path ?? (pathError || "正在获取…")}
            </span>
          )}
          <span>请保留原始数据库和备份文件，勿卸载或删除应用数据。</span>
          <Space>
            <Button type="primary" onClick={retry}>
              重试
            </Button>
            {desktop && (
              <Button
                disabled={!location}
                onClick={() =>
                  location &&
                  void invoke("open_folder", {
                    path: location.directory,
                  }).catch(fail)
                }
              >
                打开数据目录
              </Button>
            )}
          </Space>
        </Space>
      }
    />
  );
}

export function App() {
  const [page, go] = useState("0"),
    [tacticalView, setTacticalView] = useReducer(
      tacticalViewReducer,
      "单局轨迹复盘",
    ),
    [rows, set] = useState<Row[]>([]),
    [totals, setTotals] = useState<Totals>(),
    [accounts, setAccounts] = useState<AccountSummary[]>([]),
    [account, setAccount] = useState(
      () => localStorage.getItem(ACCOUNT_PREFERENCE) ?? ALL_ACCOUNTS,
    ),
    [managing, setManaging] = useState(false),
    [editing, setEditing] = useState<Row | null>(null),
    [shareOpen, setShareOpen] = useState(false),
    [updateOpen, setUpdateOpen] = useState(false),
    [activationOpen, setActivationOpen] = useState(false),
    [recording, setRecording] = useState(false),
    [recorderActive, setRecorderActive] = useState(false),
    [lobbyAnchor, setLobbyAnchor] = useState<LobbyRpAnchor | null>(null),
    [savingPreferences, setSavingPreferences] = useState(false),
    [revision, setRevision] = useState(0),
    [id, choose] = useState(""),
    [r, show] = useState<Review>(),
    [settings, configure] = useState<Preferences>(DEFAULT_PREFERENCES),
    [preferencesLoaded, markPreferencesLoaded] = useState(!desktop),
    [history, setHistory] = useState<HistoryState>("loading"),
    [onboardingOpen, setOnboardingOpen] = useState(false);
  const [reelDrafts, setReelDrafts] = useState<
    Record<string, HighlightReelDraft>
  >({});
  const totalMatches = accounts.reduce(
    (sum, item) => sum + item.match_count,
    0,
  );
  const matchesLoaded = history === "ready";
  const nextRequest = useRef(refreshSequence());
  const decideGuide = useRef(onboardingDecision());
  const [preferenceError, setPreferenceError] = useState(false);
  const [settingsRevision, setSettingsRevision] = useState(0);
  const autoWatchAttempted = useRef(false);
  const updater = useUpdater(recording);
  const accountName = account === ALL_ACCOUNTS ? null : account;
  const clickVersion = useVersionGesture(
    () => openUpdates(),
    () => {
      if (settings.hwapex_unlocked) go("3");
      else setActivationOpen(true);
    },
  );
  function openUpdates(runCheck = false) {
    setUpdateOpen(true);
    if (runCheck || !updater.state.update) void updater.check();
  }
  function open(id: string) {
    choose(id);
    setTacticalView("单局轨迹复盘");
    go("1");
  }
  useEffect(() => {
    if (!desktop) return;
    const unlisten = listen("tray-check-updates", () => openUpdates(true));
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, [updater.check]);
  function selectAccount(next: string) {
    localStorage.setItem(ACCOUNT_PREFERENCE, next);
    if (next !== account) {
      nextRequest.current();
      setHistory("loading");
      set([]);
      setTotals(undefined);
      setAccount(next);
    }
  }
  async function savePreferences(next: Preferences) {
    if (recorderActive || savingPreferences) return;
    setSavingPreferences(true);
    try {
      if (desktop) await saveRecordingPreferences(next);
      // Commit the recording fields only after the backend confirms the write.
      configure((current) => ({
        ...current,
        output_dir: next.output_dir,
        auto_analyze: next.auto_analyze,
        microphone: next.microphone,
        system_fallback: next.system_fallback,
        aspect_mode: next.aspect_mode,
      }));
    } catch (error) {
      fail(error);
      // The directory input can already contain an unsaved edit.
      if (desktop) {
        try {
          configure(await invoke<Preferences>("get_preferences"));
        } catch (readError) {
          markPreferencesLoaded(false);
          setPreferenceError(true);
          fail(readError);
        }
      }
    } finally {
      setSavingPreferences(false);
    }
  }
  function loadPreferences() {
    setPreferenceError(false);
    markPreferencesLoaded(false);
    invoke<Preferences>("get_preferences")
      .then((value) => {
        configure(value);
        markPreferencesLoaded(true);
        void invoke("set_minimize_to_tray", {
          enabled: readMinimizeToTray(),
        }).catch(fail);
      })
      .catch((error) => {
        setPreferenceError(true);
        fail(error);
      });
  }
  useEffect(() => {
    if (desktop) loadPreferences();
  }, []);
  useEffect(() => {
    const action = decideGuide.current({
      isDesktop: desktop,
      preferencesLoaded,
      matchesLoaded,
      onboardingCompleted: settings.onboarding_completed,
      matchCount: Math.max(totalMatches, rows.length),
    });
    if (action === "open") setOnboardingOpen(true);
    if (action === "migrate") {
      invoke("set_onboarding_completed", { completed: true })
        .then(() =>
          configure((current) => ({ ...current, onboarding_completed: true })),
        )
        .catch(fail);
    }
  }, [
    preferencesLoaded,
    matchesLoaded,
    settings.onboarding_completed,
    totalMatches,
    rows.length,
  ]);
  useEffect(() => {
    if (
      !desktop ||
      !preferencesLoaded ||
      autoWatchAttempted.current ||
      !readAutoStartWatch()
    )
      return;
    autoWatchAttempted.current = true;
    void invoke<LiveStatus>("get_recorder_status", { passive: true })
      .then(async (status) => {
        if (status.state === "idle")
          await invoke("start_auto_watch", { settings });
      })
      .catch((error) =>
        message.error(`自动开启游戏监控失败：${String(error)}`),
      );
  }, [preferencesLoaded]);
  async function refresh(
    ready?: string,
    navigate = false,
    savedAccount?: string,
    selected = account,
  ) {
    const current = nextRequest.current();
    setHistory("loading");
    try {
      const accountList = await listAccounts();
      if (!current()) return;
      setAccounts(accountList);
      const fallback =
        accountList.find((a) => a.account_name)?.account_name ?? ALL_ACCOUNTS;
      const valid =
        selected === ALL_ACCOUNTS ||
        accountList.some((a) => a.account_name === selected);
      const useDefault =
        selected === ALL_ACCOUNTS &&
        localStorage.getItem(ACCOUNT_PREFERENCE) === null &&
        accountList.some((a) => a.account_name);
      const nextAccount = !valid || useDefault ? fallback : selected;
      const name = nextAccount === ALL_ACCOUNTS ? null : nextAccount;
      const data = await list(name);
      if (!current()) return;
      if (nextAccount !== selected) {
        localStorage.setItem(ACCOUNT_PREFERENCE, nextAccount);
        setAccount(nextAccount);
      }
      setTotals(data.length ? aggregate(data) : undefined);
      set(data);
      setHistory("ready");
      setRevision((value) => value + 1);
      if (
        ready &&
        savedAccount !== undefined &&
        nextAccount !== ALL_ACCOUNTS &&
        nextAccount !== savedAccount
      ) {
        message.open({
          content: `新对局已保存至「${accountLabel(savedAccount)}」，点击切换查看`,
          onClick: () => selectAccount(savedAccount),
          style: { cursor: "pointer" },
        });
      }
      if (navigate) {
        if (ready && data.some((row) => row.game.id === ready)) open(ready);
        else {
          choose(data[0]?.game.id ?? "");
          go("0");
        }
      } else {
        choose((current) => {
          // Background saves must not replace a review with an open editor or export.
          if (page === "1" && data.some((row) => row.game.id === current)) return current;
          if (ready && data.some((row) => row.game.id === ready)) return ready;
          return data.some((row) => row.game.id === current)
            ? current
            : (data[0]?.game.id ?? "");
        });
      }
    } catch (e) {
      if (current()) setHistory({ error: String(e) });
    }
  }
  function reload(id?: string) {
    void refresh(id, true);
  }
  useEffect(() => {
    void refresh();
  }, [account, page]);
  useEffect(() => {
    const refreshOnFocus = () => {
      if (document.visibilityState === "visible") void refresh();
    };
    window.addEventListener("focus", refreshOnFocus);
    document.addEventListener("visibilitychange", refreshOnFocus);
    return () => {
      window.removeEventListener("focus", refreshOnFocus);
      document.removeEventListener("visibilitychange", refreshOnFocus);
    };
  }, [account]);
  useEffect(() => {
    let live = true;
    if (page === "1" && id) {
      show((current) => (current?.game.id === id ? current : undefined));
      review(id)
        .then((data) => live && show(data))
        .catch(fail);
    } else {
      show(undefined);
    }
    return () => {
      live = false;
    };
  }, [page, id, rows]);
  return (
    <Layout>
      <Layout.Sider width={212} breakpoint="lg" collapsedWidth={64}>
        <div className="brand">
          <ChevronsUp size={34} />
          <span>APEX REPLAY</span>
        </div>
        <Menu
          mode="inline"
          selectedKeys={[page]}
          onClick={(e) => go(e.key)}
          items={[Activity, Target, Monitor, SettingsIcon].map((Icon, i) => ({
            key: String(i),
            icon: <Icon size={18} />,
            label: pages[i],
          }))}
        />
        <div className="sidebar-footer">
          {updater.state.update && (
            <Button className="update-pill" onClick={() => openUpdates()}>
              有新版本 v{updater.state.update.version}
            </Button>
          )}
          <Button type="text" onClick={clickVersion}>
            v{updater.state.currentVersion} · 检查更新
          </Button>
        </div>
      </Layout.Sider>
      <Layout.Content>
        <header>
          <div>
            <small>
              APEX REPLAY　 /　 0{+page + 1}
              {page === "3" ? " / 系统设置" : ""}
            </small>
            <h1>{pages[+page]}</h1>
          </div>
          <Space wrap>
            {totalMatches > 0 && (
              <Typography.Text type="secondary">
                全部账号共 {totalMatches} 场
              </Typography.Text>
            )}
            <Select
              aria-label="账号筛选"
              style={{ width: 250 }}
              value={account}
              onChange={selectAccount}
              options={[
                { value: ALL_ACCOUNTS, label: "全部账号" },
                ...accounts.map((a) => ({
                  value: a.account_name,
                  label: `${accountLabel(a.account_name)} (${a.match_count} 场)`,
                })),
              ]}
            />
            <Button
              icon={<RefreshCw size={16} />}
              onClick={() => void refresh()}
            >
              刷新
            </Button>
            <Button onClick={() => setManaging(true)}>账号管理</Button>
            {page === "1" && tacticalView === "单局轨迹复盘" && r && (
              <Button
                type="primary"
                icon={<Share2 size={16} />}
                onClick={() => setShareOpen(true)}
              >
                生成分享图
              </Button>
            )}
            <Tag color={desktop ? "cyan" : "orange"}>
              {desktop ? "本地数据库" : "浏览器演示"}
            </Tag>
          </Space>
        </header>
        <AccountManager
          open={managing}
          close={() => setManaging(false)}
          accounts={accounts}
          onChanged={async (oldName, newName) => {
            const selected =
              newName !== undefined &&
              account !== ALL_ACCOUNTS &&
              account === oldName
                ? newName
                : account;
            if (selected !== account) selectAccount(selected);
            await refresh(undefined, false, undefined, selected);
          }}
        />
        <ShareCardModal
          open={shareOpen && page === "1" && tacticalView === "单局轨迹复盘"}
          review={r}
          onClose={() => setShareOpen(false)}
        />
        <CommunityActivationModal
          open={activationOpen}
          onClose={() => setActivationOpen(false)}
          onUnlocked={() => {
            configure((current) => ({ ...current, hwapex_unlocked: true }));
            setActivationOpen(false);
            go("3");
          }}
        />
        {preferenceError && (
          <Button onClick={loadPreferences}>重试读取偏好设置</Button>
        )}
        <OnboardingModal
          open={onboardingOpen}
          recorderActive={recorderActive}
          settings={settings}
          onReload={configure}
          onSaved={(next) => {
            configure(next);
            setSettingsRevision((n) => n + 1);
          }}
          onClose={() => setOnboardingOpen(false)}
        />
        <UpdateModal
          open={updateOpen}
          close={() => setUpdateOpen(false)}
          recording={recording}
          state={updater.state}
          check={() => void updater.check()}
          install={() => void updater.install()}
          restart={() => void updater.restart()}
        />
        <MatchEditModal
          match={editing}
          open={editing !== null}
          onClose={() => setEditing(null)}
          onSaved={async () => refresh()}
        />
        <RecorderPanel
          visible={page === "2"}
          refresh={(ready, savedAccount) =>
            void refresh(ready, false, savedAccount)
          }
          onRecordingChange={setRecording}
          onActiveChange={setRecorderActive}
          onLobbyRank={setLobbyAnchor}
          settings={settings}
          loaded={preferencesLoaded && !savingPreferences}
          save={savePreferences}
          configure={configure}
        />
        {page === "2" ? (
          <RecordingStatusCard
            reload={reload}
            version={updater.state.currentVersion}
            checkUpdates={() => openUpdates(true)}
            checkingUpdates={updater.state.phase === "checking"}
          />
        ) : page === "3" ? (
          <SettingsPage
            key={settingsRevision}
            recorderActive={recorderActive}
            settings={settings}
            loaded={preferencesLoaded && !savingPreferences}
            save={savePreferences}
            configure={configure}
            version={updater.state.currentVersion}
            checkUpdates={() => openUpdates(true)}
            onVersionClick={clickVersion}
            openOnboarding={() => setOnboardingOpen(true)}
            checkingUpdates={updater.state.phase === "checking"}
            accounts={accounts}
          />
        ) : typeof history === "object" ? (
          <HistoryError
            error={history.error}
            version={updater.state.currentVersion}
            retry={() => void refresh()}
          />
        ) : !rows.length && history === "loading" ? (
          <Card role="status" loading title="正在读取对局历史…" />
        ) : !rows.length && totalMatches > 0 ? (
          <Empty
            description={
              account === ALL_ACCOUNTS
                ? "对局数量与账号统计不一致，请刷新重试"
                : "当前筛选没有匹配的对局"
            }
          >
            <Button
              onClick={() =>
                account === ALL_ACCOUNTS
                  ? void refresh()
                  : selectAccount(ALL_ACCOUNTS)
              }
            >
              {account === ALL_ACCOUNTS ? "重试" : "查看全部账号"}
            </Button>
          </Empty>
        ) : !rows.length ? (
          <Empty description="本地数据库暂无对局">
            <Button type="primary" onClick={() => go("2")}>
              前往录制与监控
            </Button>
          </Empty>
        ) : page === "0" ? (
          <>
            <Overview
              rows={rows}
              open={open}
              edit={setEditing}
              totals={totals}
              accountKey={account}
              lobbyAnchor={
                account !== ALL_ACCOUNTS && lobbyAnchor?.accountName === account
                  ? lobbyAnchor
                  : null
              }
            />
          </>
        ) : (
          <>
            <TacticalViewSwitcher
              value={tacticalView}
              onChange={setTacticalView}
            />
            {tacticalView === "多局热力图" ? (
              <Density
                maps={[...new Set(rows.map((r) => r.game.map_name))]}
                accountName={accountName}
                revision={revision}
              />
            ) : (
              <>
                <div className="tactical-match-toolbar">
                  <Select
                    aria-label="选择复盘对局"
                    style={{ width: "min(100%, 440px)" }}
                    value={id}
                    onChange={choose}
                    options={rows.map(({ game: g }) => ({
                      value: g.id,
                      label: [
                        ...(account === ALL_ACCOUNTS
                          ? [accountLabel(g.account_name)]
                          : []),
                        g.map_name,
                        g.legend,
                        new Date(g.started_at).toLocaleString(),
                      ].join(" · "),
                    }))}
                  />
                  <Button
                    disabled={!r}
                    onClick={() => {
                      const selected = rows.find(
                        (row) => row.game.id === r?.game.id,
                      );
                      if (selected) setEditing(selected);
                    }}
                  >
                    编辑 / 核对
                  </Button>
                  {r?.game.needs_review && (
                    <Tooltip title={r.game.review_note || "请核对对局数据"}>
                      <Tag className="tactical-status-tag" color="amber">
                        待确认
                      </Tag>
                    </Tooltip>
                  )}
                  {r?.stats && (
                    <Tag className="tactical-status-tag" color="cyan">
                      段位 {r.stats.rank_tier ?? "—"} · 排位分{" "}
                      {r.stats.rp_delta == null
                        ? "—"
                        : signed(r.stats.rp_delta)}{" "}
                      / 总 RP {r.stats.rank_points ?? "—"}
                    </Tag>
                  )}
                </div>
                {r && (
                  <Replay
                    key={r.game.id}
                    r={r}
                    reelDraft={reelDrafts[r.game.id]}
                    onReelDraftChange={(change) =>
                      setReelDrafts((current) => ({
                        ...current,
                        [r.game.id]: change(
                          current[r.game.id] ?? createHighlightReelDraft(),
                        ),
                      }))
                    }
                  />
                )}
              </>
            )}
          </>
        )}
      </Layout.Content>
    </Layout>
  );
}
const root = typeof document !== "undefined" && document.getElementById("root");
if (root) {
  createRoot(root).render(
    <ConfigProvider
      theme={{
        algorithm: theme.darkAlgorithm,
        token: {
          colorPrimary: "#DA292A",
          colorBgLayout: "#0c0e13",
          colorBgContainer: "#161a22",
          colorBorderSecondary: "#282f3a",
          borderRadius: 8,
        },
        components: {
          Layout: { siderBg: "#11141b" },
          Menu: {
            itemBg: "transparent",
            itemSelectedBg: "#361d24",
            itemSelectedColor: "#ff6868",
            itemHeight: 46,
          },
        },
      }}
    >
      <App />
    </ConfigProvider>,
  );
}
