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
  Form,
  Collapse,
  Input,
  InputNumber,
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
  FolderInput,
  Play,
  Pause,
  ShieldCheck,
  ChevronsUp,
  RefreshCw,
  Settings as SettingsIcon,
  Share2,
} from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import {
  aggregate,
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
} from "./data";
import BatchImportCard from "./BatchImportCard";
import MatchEditModal from "./MatchEditModal";
import SettingsPage from "./SettingsPage";
import UpdateModal from "./UpdateModal";
import ShareCardModal from "./ShareCardModal";
import HighlightClipper, { EventClipButton } from "./HighlightClipper";
import InteractiveMapViewport from "./InteractiveMapViewport";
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
} from "./settings";
import "./style.css";
const options = (values: string[]) =>
  values.map((value) => ({ value, label: value }));
const signed = (n: number) => (n > 0 ? "+" + n : String(n));
const clock = (ms: number) =>
  [Math.floor(ms / 60000), Math.floor(ms / 1000) % 60]
    .map((n) => String(n).padStart(2, "0"))
    .join(":");
const pages = ["战绩总览", "战术复盘", "导入与状态", "设置"];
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
function Trend({ rows }: { rows: Row[] }) {
  let sum = 0;
  const rp = rows
    .slice()
    .reverse()
    .flatMap((r) =>
      r.stats?.rp_delta != null ? [(sum += r.stats.rp_delta)] : [],
    );
  if (!rp.length) return <Empty />;
  const max = Math.max(1, ...rp),
    min = Math.min(0, ...rp);
  const dots = [0, ...rp].map((v, i) => ({
    x: 35 + (i * 530) / rp.length,
    y: 150 - (115 * (v - min)) / (max - min),
    v,
  }));
  const path = dots.map((p) => p.x + "," + p.y).join(" ");
  return (
    <svg viewBox="0 0 600 185" width="100%">
      <defs>
        <linearGradient id="fill" x2="0" y2="1">
          <stop stopColor="#ff4545" stopOpacity=".4" />
          <stop offset="1" stopColor="#ff4545" stopOpacity="0" />
        </linearGradient>
      </defs>
      {[35, 73, 111, 150].map((y) => (
        <path
          key={y}
          stroke="#303541"
          strokeDasharray="4 5"
          d={"M35 " + y + "H565"}
        />
      ))}
      <polygon points={"35,160 " + path + " 565,160"} fill="url(#fill)" />
      <polyline points={path} fill="none" stroke="#ff5151" strokeWidth="3" />
      {dots.map(({ x, y, v }, i) => (
        <g key={i}>
          <circle cx={x} cy={y} r="4" fill="white">
            <title>{v} RP</title>
          </circle>
          {(i % Math.ceil(dots.length / 8) === 0 || i === rp.length) && (
            <text x={x} y={y - 12} fill="white" textAnchor="middle">
              {signed(v)}
            </text>
          )}
        </g>
      ))}
    </svg>
  );
}
type Totals = ReturnType<typeof aggregate>;
export function Overview({
  rows,
  open,
  edit,
  totals,
}: {
  rows: Row[];
  open: (id: string) => void;
  edit: (row: Row) => void;
  totals?: Totals;
}) {
  const a = totals ?? aggregate(rows);
  const valid = rows.some((r) => r.stats?.damage != null),
    rated = rows.some((r) => r.stats?.placement != null);
  const [group, set] = useState("传奇");
  return (
    <>
      <div className="metrics">
        {Object.entries({
          总场次: a.total,
          吃鸡率: rated ? a.win.toFixed(1) + "%" : "—",
          场均伤害: valid ? Math.round(a.damage) : "—",
          "K/D": rows.some((r) => r.stats?.kills != null)
            ? a.kd.toFixed(2)
            : "—",
          排位分净变化: rows.some((r) => r.stats?.rp_delta != null)
            ? signed(a.rp)
            : "—",
        }).map(([title, value]) => (
          <Card key={title}>
            <Statistic title={title} value={value} formatter={() => value} />
          </Card>
        ))}
      </div>
      <div className="split">
        <Card title="累计 RP 趋势">
          <Trend rows={rows} />
        </Card>
        <Card
          title="对局分布"
          extra={
            <Segmented
              options={["传奇", "地图"]}
              value={group}
              onChange={set}
            />
          }
        >
          {Object.entries(group === "传奇" ? a.legends : a.maps)
            .sort((a, b) => b[1] - a[1])
            .map(([name, n]) => (
              <div key={name}>
                {name}
                <span style={{ float: "right" }}>{n} 场</span>
                <Progress
                  percent={(100 * n) / a.total}
                  size="small"
                  showInfo={false}
                />
              </div>
            ))}
        </Card>
      </div>
      <Card
        title="对局历史"
        extra={
          <Typography.Text type="secondary">点击对局进入复盘 ↗</Typography.Text>
        }
      >
        <Table<Row>
          rowKey={(r) => r.game.id}
          dataSource={rows}
          pagination={{ pageSize: 8, hideOnSinglePage: true }}
          scroll={{ x: 680 }}
          onRow={(r) => ({
            onClick: () => open(r.game.id),
            style: { cursor: "pointer" },
          })}
          columns={[
            {
              title: "时间",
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
            ...(["map_name", "legend"] as const).map((key, i) => ({
              title: i ? "传奇" : "地图",
              dataIndex: ["game", key],
              filters: Object.keys(i ? a.legends : a.maps).map((value) => ({
                value,
                text: value,
              })),
              onFilter: (v: unknown, r: Row) => r.game[key] === v,
            })),
            {
              title: "排名",
              render: (_, r) => (
                <Tag color={r.stats?.placement === 1 ? "gold" : undefined}>
                  {r.stats?.placement ? "#" + r.stats.placement : "—"}
                </Tag>
              ),
            },
            {
              title: "击杀 / 助攻",
              render: (_, r) =>
                r.stats
                  ? (r.stats.kills ?? "—") + " / " + (r.stats.assists ?? "—")
                  : "—",
            },
            { title: "伤害", render: (_, r) => r.stats?.damage ?? "—" },
            {
              title: "段位",
              render: (_, r) => r.stats?.rank_tier ?? "—",
            },
            { title: "总 RP", render: (_, r) => r.stats?.rank_points ?? "—" },
            {
              title: "排位分变化",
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
              render: (_, r) => (
                <Button
                  size="small"
                  onClick={(event) => {
                    event.stopPropagation();
                    edit(r);
                  }}
                >
                  编辑 / 核对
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
function Replay({ r }: { r: Review }) {
  const [t, time] = useState(0),
    [playing, play] = useState(false),
    [speed, rate] = useState(1),
    [active, select] = useState(""),
    [rings, toggle] = useState([1, 2, 3, 4]),
    [actors, toggleActors] = useState<Actor[]>([
      "self",
      "teammate_1",
      "teammate_2",
    ]),
    [broken, error] = useState(false);
  const video = useRef<HTMLVideoElement>(null);
  const mapDataUrl = useMapImage(r.game.map_name);
  const path = r.game.video_path;
  const duration = Math.max(
    1,
    (r.game.ended_at ?? r.game.started_at) - r.game.started_at,
  );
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
    select(id);
    time(ms);
    if (video.current) video.current.currentTime = ms / 1000;
  }
  const hit = (e: Hit) => jump(seek(e.timestamp_ms), e.id);
  const segments = filterTrackSegments(trackSegments(r.track_points), actors);
  const p = actors.includes("self")
    ? position(
        r.track_points.filter((p) => (p.actor ?? "self") === "self"),
        t,
      )
    : undefined;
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
    <div className="split">
      <Card
        title={r.game.map_name}
        extra={
          <Space direction="vertical" size={4}>
            <Checkbox.Group
              options={actorOptions}
              value={actors}
              onChange={(values) => toggleActors(values.map(String) as Actor[])}
            />
            <Checkbox.Group
              options={[1, 2, 3, 4].map((value) => ({
                value,
                label: "R" + value,
              }))}
              value={rings}
              onChange={toggle}
            />
          </Space>
        }
      >
        <InteractiveMapViewport resetKey={r.game.id}>
          <Grid name={r.game.map_name} mapDataUrl={mapDataUrl}>
            <svg viewBox="0 0 1000 1000" style={{ overflow: "hidden" }}>
              {r.ring_zones
                .filter((z) => rings.includes(z.round))
                .map((z) => (
                  <circle
                    key={z.round}
                    cx={z.center_x}
                    cy={z.center_y}
                    r={z.radius}
                    stroke="#78acf5"
                    fill="#569bff09"
                    strokeWidth="3"
                    strokeDasharray="11 6"
                  />
                ))}
              {segments.map(({ actor, segment_id, points }, i) => (
                <polyline
                  key={`${actor}:${segment_id}:${i}`}
                  points={points.map((q) => q.map_x + "," + q.map_y).join(" ")}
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
                        clock(e.timestamp_ms) +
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
            onTimeUpdate={(e) => time(e.currentTarget.currentTime * 1000)}
            onEnded={() => play(false)}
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
            options={[1, 2, 4].map((value) => ({ value, label: value + "×" }))}
            value={speed}
            onChange={rate}
          />
        </Space>
        <HighlightClipper
          videoPath={path}
          currentMs={t}
          durationMs={duration}
        />
        <h3>战斗事件</h3>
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
                {clock(e.timestamp_ms)}{" "}
                <Tag color={colors[e.kind] ?? "cyan"}>
                  {label[e.kind] ?? e.kind}
                </Tag>
                {e.map_x == null ? "未定位" : "↗"}
              </Button>
              <EventClipButton
                videoPath={path}
                timestampMs={e.timestamp_ms}
                durationMs={duration}
                label={label[e.kind] ?? e.kind}
              />
            </div>
          ))}
        </div>
      </Card>
    </div>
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
  settings,
  loaded,
  save,
  configure,
}: {
  visible: boolean;
  refresh: (id?: string, savedAccount?: string) => void;
  onRecordingChange: (recording: boolean) => void;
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
    [busy, lock] = useState(false);
  const active = s.state !== "idle",
    recording = s.state === "recording",
    pending =
      !!s.queue_status?.active_video ||
      !!s.queue_status?.queued_count ||
      s.analysis === "排队中" ||
      s.analysis === "分析中";
  useEffect(() => {
    onRecordingChange(recording);
  }, [recording, onRecordingChange]);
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
  if (!visible)
    return (
      <>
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
            硬件编码 · {s.detected_encoders.join(" / ") || "未检测"}
          </Tag>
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
          {s.native_media_foundation && (
            <Space>
              <Switch
                disabled={!loaded || active}
                checked={settings.microphone ?? false}
                onChange={(microphone) =>
                  configure({ ...settings, microphone })
                }
              />
              混入麦克风（本次会话）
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
        {s.last_live_error && (
          <Alert showIcon type="error" message={s.last_live_error} />
        )}
        {s.last_error && <Alert showIcon type="error" message={s.last_error} />}
      </Space>
    </Card>
  );
}
type SimulationReport = {
  elapsed_ms: number;
  speedup_factor: number;
  frames_processed: number;
  video_duration_ms: number;
  transitions: {
    timestamp_ms: number;
    scene_kind: string;
    match_state: string;
  }[];
  matches: {
    match_id: number | string | null;
    map_name: string;
    started_ms: number;
    ended_ms: number;
    events_by_kind: Record<"elim" | "knock" | "assist" | "death", number>;
    hud_counter_elims: number | null;
    hud_counter_damage: number | null;
    track_points_count: number;
    rings_count: number;
    summary_stats: NonNullable<Row["stats"]>;
    ocr_samples: string[];
  }[];
};
async function previewSimulation(): Promise<SimulationReport> {
  const demo = await review("demo-0");
  const count = (kind: string) =>
    demo.combat_events.filter((e) => e.kind === kind).length;
  return {
    elapsed_ms: 82900,
    speedup_factor: 15.2,
    frames_processed: 5040,
    video_duration_ms: 1260000,
    transitions: [
      { timestamp_ms: 0, scene_kind: "in_match_hud", match_state: "InMatch" },
      {
        timestamp_ms: 1250000,
        scene_kind: "summary",
        match_state: "TentativeEnd",
      },
      { timestamp_ms: 1260000, scene_kind: "eof", match_state: "Idle" },
    ],
    matches: [
      {
        match_id: demo.game.id,
        map_name: demo.game.map_name,
        started_ms: 0,
        ended_ms: 1260000,
        events_by_kind: {
          elim: count("elim") + count("kill"),
          knock: count("knock"),
          assist: count("assist"),
          death: count("death"),
        },
        hud_counter_elims: 4,
        hud_counter_damage: 2318,
        track_points_count: demo.track_points.length,
        rings_count: demo.ring_zones.length,
        summary_stats: {
          ...demo.stats!,
          rank_tier: "Platinum II",
          rank_points: 12450,
        },
        ocr_samples: [
          "#1 · KILLS 4 · ASSISTS 2",
          "伤害 2318 · 存活时间 21:00",
          "Platinum II +168 RP",
        ],
      },
    ],
  };
}
function Diagnostics({
  report: r,
  open,
}: {
  report: SimulationReport;
  open: (id: string) => void;
}) {
  return (
    <Collapse
      defaultActiveKey={["report"]}
      items={[
        {
          key: "report",
          label: (
            <>
              <Tag color="green">{r.speedup_factor.toFixed(1)}x</Tag>
              {desktop ? "回放诊断" : "模拟预览"} · 耗时{" "}
              {(r.elapsed_ms / 1000).toFixed(1)}s · 切局 {r.matches.length} 段
            </>
          ),
          children: (
            <Space direction="vertical" style={{ width: "100%" }}>
              {!r.matches.length && <Empty description="未检测到对局" />}
              {r.matches.map((m, i) => {
                const e = m.events_by_kind,
                  s = m.summary_stats;
                return (
                  <Card
                    size="small"
                    key={i}
                    title={`第 ${i + 1} 局 · ${m.map_name}`}
                    extra={clock(m.started_ms) + " – " + clock(m.ended_ms)}
                  >
                    <Space direction="vertical" style={{ width: "100%" }}>
                      <div>
                        击杀 {e.elim} · 击倒 {e.knock} · 助攻 {e.assist} · 阵亡{" "}
                        {e.death}
                      </div>
                      <div>
                        轨迹 {m.track_points_count} 点 · 毒圈 {m.rings_count} 个
                      </div>
                      <div>
                        HUD 击杀 {m.hud_counter_elims ?? "—"} · 伤害{" "}
                        {m.hud_counter_damage ?? "—"}
                      </div>
                      <Typography.Text strong>
                        结算战绩（Spatial OCR）
                      </Typography.Text>
                      <div>
                        排名 {s.placement ?? "—"} · 击杀 {s.kills ?? "—"} · 助攻{" "}
                        {s.assists ?? "—"} · 伤害 {s.damage ?? "—"}
                      </div>
                      <div>
                        存活{" "}
                        {s.survival_secs == null
                          ? "—"
                          : clock(s.survival_secs * 1000)}{" "}
                        · {s.rank_tier ?? "段位未知"} · {s.rank_points ?? "—"}{" "}
                        RP（{s.rp_delta ?? "—"}）
                      </div>
                      <Collapse
                        ghost
                        items={[
                          {
                            key: "raw",
                            label: "OCR 原始识别文本行",
                            children: (
                              <div style={{ whiteSpace: "pre-wrap" }}>
                                {m.ocr_samples.join("\n") || "未识别到结算文本"}
                              </div>
                            ),
                          },
                        ]}
                      />
                      <Button
                        disabled={m.match_id == null}
                        onClick={() => open(String(m.match_id))}
                      >
                        跳转到复盘工作台查看
                      </Button>
                    </Space>
                  </Card>
                );
              })}
              <Collapse
                ghost
                items={[
                  {
                    key: "scenes",
                    label: `场景切换 · ${r.frames_processed} 帧`,
                    children: r.transitions.map((v, i) => (
                      <div key={i}>
                        {clock(v.timestamp_ms)} · {v.scene_kind} ·{" "}
                        {v.match_state}
                      </div>
                    )),
                  },
                ]}
              />
            </Space>
          ),
        },
      ]}
    />
  );
}
function ImportView({
  reload,
  refresh,
  version,
  checkUpdates,
  checkingUpdates,
}: {
  reload: (id?: string) => void;
  refresh: () => Promise<void>;
  version: string;
  checkUpdates: () => void;
  checkingUpdates: boolean;
}) {
  const [hint, setHint] = useState("");
  const [report, setReport] = useState<SimulationReport>();
  const [simulating, setSimulating] = useState(false);
  async function simulate() {
    setSimulating(true);
    setReport(undefined);
    try {
      const result = desktop
        ? await invoke<SimulationReport>("simulate_live_video", {
            videoPath: video,
            playerHint: hint.trim() || null,
          })
        : await previewSimulation();
      setReport(result);
      await refresh();
    } catch (e) {
      fail(e);
    } finally {
      setSimulating(false);
    }
  }

  const [busy, set] = useState(false);
  const [video, setVideo] = useState("");
  async function run(values?: Record<string, unknown>) {
    set(true);
    try {
      const overrides = Object.fromEntries(
        Object.entries(values ?? {}).filter(([, v]) =>
          typeof v === "string" ? v.trim() : v != null,
        ),
      );
      const id = desktop
        ? values
          ? await invoke<string>("analyze_match_auto", {
              videoPath: video,
              playerHint: hint.trim() || null,
              ...(Object.keys(overrides).length ? { overrides } : {}),
            })
          : await invoke<string>("seed_demo_data")
        : undefined;
      reload(id);
    } catch (e) {
      fail(e);
    } finally {
      set(false);
    }
  }
  return (
    <div className="split">
      <Card title="导入历史旧录像（可选）">
        <Form
          layout="vertical"
          disabled={!desktop || busy || simulating}
          onFinish={run}
        >
          <Space direction="vertical" size="middle" style={{ width: "100%" }}>
            <Space.Compact block>
              <Input
                readOnly
                placeholder="尚未选择视频"
                value={video}
                title={video}
              />
              <Button
                onClick={() =>
                  invoke<string | null>("pick_video_file")
                    .then((path) => {
                      if (path) {
                        setVideo(path);
                        setReport(undefined);
                      }
                    })
                    .catch(fail)
                }
              >
                选择 MP4 视频
              </Button>
            </Space.Compact>
            <Input
              size="small"
              disabled={busy || simulating}
              placeholder="本机玩家名（可选，辅助锁定个人战绩卡）"
              value={hint}
              onChange={(e) => setHint(e.target.value)}
            />
            <Space wrap>
              <Button
                type="primary"
                disabled={!desktop || !video || busy || simulating}
                htmlType="submit"
                loading={busy}
              >
                一键全自动分析
              </Button>
              <Button
                type="primary"
                disabled={busy || simulating || (desktop && !video)}
                loading={simulating}
                onClick={simulate}
              >
                用旧录像模拟实时引擎测试（倍速回放）
              </Button>
            </Space>
            {report && <Diagnostics report={report} open={reload} />}
            <Collapse
              items={[
                {
                  key: "advanced",
                  label: "高级自定义覆盖（一般无需填写）",
                  children: (
                    <>
                      {Object.entries({
                        pack_path: "自定义地图包 JSON",
                        map_image: "参考底图",
                        map_name: "地图名称",
                        legend: "传奇",
                        summary: "结算截图",
                      }).map(([name, label]) => (
                        <Form.Item key={name} name={name} label={label}>
                          <Input allowClear />
                        </Form.Item>
                      ))}
                      <Form.Item name="fps" label="采样帧率">
                        <InputNumber min={4} max={60} placeholder="4" />
                      </Form.Item>
                    </>
                  ),
                },
              ]}
            />
          </Space>
        </Form>
      </Card>
      <Card title="运行状态">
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
          <Button disabled={busy} onClick={() => run()}>
            载入演示数据
          </Button>
          四场排位对局，含移动轨迹、缩圈和战斗事件。重复载入会刷新演示对局。
        </Space>
      </Card>
    </div>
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
function App() {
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
    [recording, setRecording] = useState(false),
    [revision, setRevision] = useState(0),
    [id, choose] = useState(""),
    [r, show] = useState<Review>(),
    [settings, configure] = useState<Preferences>(DEFAULT_PREFERENCES),
    [preferencesLoaded, markPreferencesLoaded] = useState(!desktop);
  const autoWatchAttempted = useRef(false);
  const updater = useUpdater(recording);
  const accountName = account === ALL_ACCOUNTS ? null : account;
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
    setAccount(next);
  }
  function savePreferences(next: Preferences) {
    configure(next);
    if (desktop)
      invoke("save_recording_preferences", {
        outputDir: next.output_dir,
        autoAnalyze: next.auto_analyze,
        aspectMode: next.aspect_mode,
      }).catch(fail);
  }
  useEffect(() => {
    if (desktop) {
      invoke("set_minimize_to_tray", {
        enabled: readMinimizeToTray(),
      }).catch(fail);
      invoke<Preferences>("get_preferences")
        .then(configure)
        .catch(fail)
        .finally(() => markPreferencesLoaded(true));
    }
  }, []);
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
  async function loadRows(name: string | null) {
    const [data, summary] = await Promise.all([
      list(name),
      desktop
        ? invoke<Totals>("get_stats_overview", { accountName: name })
        : undefined,
    ]);
    setTotals(summary || undefined);
    return data;
  }
  async function refresh(
    ready?: string,
    navigate = false,
    savedAccount?: string,
    selected = account,
  ) {
    try {
      const accountList = await listAccounts();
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
      if (nextAccount !== selected) selectAccount(nextAccount);
      const data = await loadRows(
        nextAccount === ALL_ACCOUNTS ? null : nextAccount,
      );
      set(data);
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
          if (ready && data.some((row) => row.game.id === ready)) return ready;
          return data.some((row) => row.game.id === current)
            ? current
            : (data[0]?.game.id ?? "");
        });
      }
    } catch (e) {
      fail(e);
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
    show(undefined);
    if (page === "1" && id)
      review(id)
        .then((data) => live && show(data))
        .catch(fail);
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
          items={[Activity, Target, FolderInput, SettingsIcon].map(
            (Icon, i) => ({
              key: String(i),
              icon: <Icon size={18} />,
              label: pages[i],
            }),
          )}
        />
        <div className="sidebar-footer">
          {updater.state.update && (
            <Button className="update-pill" onClick={() => openUpdates()}>
              有新版本 v{updater.state.update.version}
            </Button>
          )}
          <Button type="text" onClick={() => openUpdates()}>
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
          settings={settings}
          loaded={preferencesLoaded}
          save={savePreferences}
          configure={configure}
        />
        {page === "2" ? (
          <>
            <BatchImportCard refreshAll={async () => refresh()} />
            <ImportView
              reload={reload}
              refresh={async () => refresh()}
              version={updater.state.currentVersion}
              checkUpdates={() => openUpdates(true)}
              checkingUpdates={updater.state.phase === "checking"}
            />
          </>
        ) : page === "3" ? (
          <SettingsPage
            settings={settings}
            loaded={preferencesLoaded}
            save={savePreferences}
            configure={configure}
            version={updater.state.currentVersion}
            checkUpdates={() => openUpdates(true)}
            checkingUpdates={updater.state.phase === "checking"}
            accounts={accounts}
          />
        ) : !rows.length ? (
          <Empty description="当前账号暂无对局">
            <Button type="primary" onClick={() => go("2")}>
              导入或载入演示数据
            </Button>
          </Empty>
        ) : page === "0" ? (
          <Overview rows={rows} open={open} edit={setEditing} totals={totals} />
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
                {r && <Replay key={r.game.id} r={r} />}
              </>
            )}
          </>
        )}
      </Layout.Content>
    </Layout>
  );
}
if (typeof document !== "undefined") {
  createRoot(document.getElementById("root")!).render(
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
