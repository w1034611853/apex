import { useEffect, useMemo, useState } from "react";
import {
  Alert,
  Button,
  Checkbox,
  Divider,
  Empty,
  Input,
  InputNumber,
  Modal,
  Space,
  Tag,
  Typography,
} from "antd";
import {
  CheckSquare,
  Clapperboard,
  Film,
  FolderOpen,
  Plus,
  Scissors,
  Sparkles,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import type { Hit } from "./data";
import "./highlight_reel.css";

export const DEFAULT_REEL_OPTIONS = {
  prePaddingS: 8,
  postPaddingS: 4,
  mergeGapS: 2,
};

export type HighlightReelEvent = {
  id: string;
  tsS: number;
  kind: string;
  label: string;
  custom?: boolean;
};

export type HighlightReelClip = {
  startS: number;
  endS: number;
  durationS: number;
  eventCount: number;
  events: HighlightReelEvent[];
};

export type HighlightReelResult = {
  output_path: string;
  clip_count: number;
  duration_sec: number;
  bytes_written: number;
};

export type HighlightReelDraft = {
  customEvents: HighlightReelEvent[];
  selectedIds: string[];
  prePaddingS: number;
  postPaddingS: number;
  mergeGapS: number;
  customSeconds: number;
  customLabel: string;
  busy: boolean;
  error: string;
  result?: HighlightReelResult;
  initialized: boolean;
};

export function createHighlightReelDraft(): HighlightReelDraft {
  return {
    customEvents: [],
    selectedIds: [],
    prePaddingS: DEFAULT_REEL_OPTIONS.prePaddingS,
    postPaddingS: DEFAULT_REEL_OPTIONS.postPaddingS,
    mergeGapS: DEFAULT_REEL_OPTIONS.mergeGapS,
    customSeconds: 0,
    customLabel: "",
    busy: false,
    error: "",
    initialized: false,
  };
}

let nextCustomEventId = 0;

const eventLabels: Record<string, string> = {
  kill: "击杀",
  elim: "淘汰",
  knock: "击倒",
  assist: "助攻",
  assist_elim: "助攻淘汰",
  assist_knock: "助攻击倒",
  death: "阵亡",
  damage: "伤害",
  ring: "毒圈",
  squad_wipe: "团灭",
  bookmark: "书签",
};

const eventColors: Record<string, string> = {
  kill: "red",
  elim: "red",
  knock: "gold",
  assist: "green",
  assist_elim: "green",
  assist_knock: "green",
  death: "purple",
  ring: "blue",
};

export function highlightEventLabel(kind: string) {
  return eventLabels[kind] ?? kind;
}

export function formatReelClock(seconds: number) {
  const rounded = Math.max(0, Math.round(seconds));
  return `${String(Math.floor(rounded / 60)).padStart(2, "0")}:${String(
    rounded % 60,
  ).padStart(2, "0")}`;
}

export function planHighlightReel(
  events: HighlightReelEvent[],
  durationS: number,
  options = DEFAULT_REEL_OPTIONS,
  startSec = 0,
): HighlightReelClip[] {
  if (!Number.isFinite(durationS) || durationS <= 0) return [];
  const clips = events
    .filter((event) => Number.isFinite(event.tsS))
    .map((event) => {
      const startS = Math.max(startSec, event.tsS - options.prePaddingS);
      const endS = Math.min(durationS, event.tsS + options.postPaddingS);
      return {
        startS,
        endS,
        durationS: Math.max(0, endS - startS),
        eventCount: 1,
        events: [event],
      };
    })
    .filter((clip) => clip.durationS > 0)
    .sort((a, b) => a.startS - b.startS || a.endS - b.endS);
  const merged: HighlightReelClip[] = [];
  for (const clip of clips) {
    const previous = merged.at(-1);
    if (!previous || clip.startS > previous.endS + options.mergeGapS) {
      merged.push({ ...clip, events: [...clip.events] });
      continue;
    }
    previous.startS = Math.min(previous.startS, clip.startS);
    previous.endS = Math.max(previous.endS, clip.endS);
    previous.durationS = previous.endS - previous.startS;
    previous.eventCount += clip.eventCount;
    previous.events.push(...clip.events);
    previous.events.sort((a, b) => a.tsS - b.tsS);
  }
  return merged;
}

export async function exportHighlightReel(
  sourceVideo: string,
  durationSec: number,
  events: HighlightReelEvent[],
  options = DEFAULT_REEL_OPTIONS,
  startSec = 0,
) {
  return invoke<HighlightReelResult>("export_highlight_reel", {
    sourceVideo,
    ...(startSec ? { startSec } : {}),
    durationSec,
    events: events.map((event) => ({
      ts_s: event.tsS,
      kind: event.kind,
      label: event.label,
    })),
    prePaddingS: options.prePaddingS,
    postPaddingS: options.postPaddingS,
    mergeGapS: options.mergeGapS,
  });
}

export default function HighlightReelModal({
  open,
  videoPath,
  offsetMs: segmentStart = 0,
  mediaDurationMs,
  durationMs,
  events,
  onClose,
  draft,
  onDraftChange,
}: {
  open: boolean;
  videoPath?: string | null;
  offsetMs?: number | null;
  mediaDurationMs?: number;
  durationMs: number;
  events: Hit[];
  onClose: () => void;
  draft?: HighlightReelDraft;
  onDraftChange?: (
    change: (current: HighlightReelDraft) => HighlightReelDraft,
  ) => void;
}) {
  const unknown = segmentStart === null;
  const offsetMs = segmentStart ?? 0;
  const endMs = unknown
    ? (mediaDurationMs ?? 0)
    : Math.min(durationMs + offsetMs, mediaDurationMs ?? Infinity);
  const durationS = Math.max(0, endMs / 1000);
  const automaticEvents = useMemo<HighlightReelEvent[]>(
    () =>
      events.map((event) => ({
        id: event.id,
        tsS: event.timestamp_ms / 1000,
        kind: event.kind,
        label:
          event.kind === "bookmark"
            ? event.label?.trim() || "高光书签"
            : highlightEventLabel(event.kind),
      })),
    [events],
  );
  const [localDraft, setLocalDraft] = useState(createHighlightReelDraft);
  const state = draft ?? localDraft;
  const updateDraft = (
    change: (current: HighlightReelDraft) => HighlightReelDraft,
  ) => {
    if (onDraftChange) onDraftChange(change);
    else setLocalDraft(change);
  };
  const {
    customEvents,
    selectedIds,
    prePaddingS,
    postPaddingS,
    mergeGapS,
    customSeconds,
    customLabel,
    busy,
    error,
    result,
  } = state;
  const allEvents = useMemo(
    () => [...automaticEvents, ...customEvents],
    [automaticEvents, customEvents],
  );
  const selectedEvents = useMemo(
    () => allEvents.filter((event) => selectedIds.includes(event.id)),
    [allEvents, selectedIds],
  );
  const clips = useMemo(
    () =>
      planHighlightReel(
        selectedEvents,
        durationS,
        {
          prePaddingS,
          postPaddingS,
          mergeGapS,
        },
        offsetMs / 1000,
      ),
    [selectedEvents, durationS, offsetMs, prePaddingS, postPaddingS, mergeGapS],
  );
  const totalDuration = clips.reduce((sum, clip) => sum + clip.durationS, 0);
  const bookmarkIds = allEvents
    .filter((event) => event.kind === "bookmark")
    .map((event) => event.id);
  const allBookmarksSelected =
    bookmarkIds.length > 0 &&
    bookmarkIds.every((id) => selectedIds.includes(id));

  useEffect(() => {
    if (!open || state.initialized) return;
    updateDraft((current) => ({
      ...current,
      selectedIds: automaticEvents
        .filter((event) =>
          ["kill", "elim", "knock", "bookmark"].includes(event.kind),
        )
        .map((event) => event.id),
      initialized: true,
      result: undefined,
      error: "",
    }));
  }, [open, state.initialized, automaticEvents]);

  function changeOption(
    key: "prePaddingS" | "postPaddingS" | "mergeGapS",
    value: number,
  ) {
    updateDraft((current) => ({
      ...current,
      [key]: value,
      result: undefined,
      error: "",
    }));
  }

  function selectKinds(kinds?: string[]) {
    updateDraft((current) => ({
      ...current,
      selectedIds: allEvents
        .filter(
          (event) =>
            event.kind !== "bookmark" && (!kinds || kinds.includes(event.kind)),
        )
        .map((event) => event.id),
      result: undefined,
      error: "",
    }));
  }

  function toggleBookmarks(checked: boolean) {
    const ids = allEvents
      .filter((event) => event.kind === "bookmark")
      .map((event) => event.id);
    updateDraft((current) => ({
      ...current,
      selectedIds: checked
        ? [...new Set([...current.selectedIds, ...ids])]
        : current.selectedIds.filter((id) => !ids.includes(id)),
      result: undefined,
      error: "",
    }));
  }

  function toggleEvent(id: string, checked: boolean) {
    updateDraft((current) => ({
      ...current,
      selectedIds: checked
        ? [...new Set([...current.selectedIds, id])]
        : current.selectedIds.filter((x) => x !== id),
      result: undefined,
      error: "",
    }));
  }

  function addCustomEvent() {
    const id = `custom-${++nextCustomEventId}`;
    const event: HighlightReelEvent = {
      id,
      tsS: customSeconds + offsetMs / 1000,
      kind: "custom",
      label: customLabel.trim() || "自定义高光",
      custom: true,
    };
    updateDraft((current) => ({
      ...current,
      customEvents: [...current.customEvents, event],
      selectedIds: [...current.selectedIds, id],
      customLabel: "",
      result: undefined,
      error: "",
    }));
  }

  async function runExport() {
    if (!videoPath || !selectedEvents.length || busy) return;
    updateDraft((current) => ({
      ...current,
      busy: true,
      error: "",
      result: undefined,
    }));
    try {
      const exported = await exportHighlightReel(
        videoPath,
        durationS,
        selectedEvents,
        {
          prePaddingS,
          postPaddingS,
          mergeGapS,
        },
        offsetMs / 1000,
      );
      updateDraft((current) => ({ ...current, result: exported }));
    } catch (cause) {
      updateDraft((current) => ({ ...current, error: String(cause) }));
    } finally {
      updateDraft((current) => ({ ...current, busy: false }));
    }
  }

  async function reveal() {
    if (!result) return;
    try {
      await invoke("reveal_file_in_explorer", { path: result.output_path });
    } catch (cause) {
      updateDraft((current) => ({ ...current, error: String(cause) }));
    }
  }

  return (
    <Modal
      className="highlight-reel-modal"
      open={open}
      onCancel={onClose}
      getContainer={false}
      width={980}
      title={
        <Space>
          <Clapperboard size={19} />
          高光一键成片
        </Space>
      }
      maskClosable={!busy}
      keyboard={!busy}
      closable={!busy}
      footer={[
        <Button key="cancel" disabled={busy} onClick={onClose}>
          取消
        </Button>,
        <Button
          key="export"
          type="primary"
          icon={<Film size={16} />}
          loading={busy}
          disabled={!videoPath || !selectedEvents.length || !clips.length}
          onClick={() => void runExport()}
        >
          {busy ? "正在导出高光…" : "导出高光 MP4"}
        </Button>,
      ]}
    >
      {unknown && (
        <Alert
          type="warning"
          showIcon
          message={
            durationS > 0
              ? "旧导入无法确认本局起点。自动事件和手填秒数均按原片绝对时间计算，请从原片开头计时。"
              : "旧导入无法确认本局起点，尚未读取到原片时长，无法导出。"
          }
        />
      )}
      <div className="highlight-reel-layout" aria-busy={busy}>
        <section className="highlight-reel-events" aria-label="高光事件选择">
          <div className="highlight-reel-section-heading">
            <Space size={7}>
              <CheckSquare size={16} />
              <span>选择高光</span>
            </Space>
            <Typography.Text type="secondary">
              {selectedEvents.length} / {allEvents.length}
            </Typography.Text>
          </div>
          <Space wrap size={6} className="highlight-reel-filters">
            <Button
              size="small"
              onClick={() => selectKinds(["kill", "elim", "knock"])}
            >
              全选击杀/击倒
            </Button>
            <Button size="small" onClick={() => selectKinds(["kill", "elim"])}>
              仅击杀
            </Button>
            <Button size="small" onClick={() => selectKinds()}>
              全选战斗事件
            </Button>
            <Checkbox
              checked={allBookmarksSelected}
              disabled={!bookmarkIds.length}
              onChange={(event) => toggleBookmarks(event.target.checked)}
            >
              含高光书签
            </Checkbox>
            <Button
              size="small"
              onClick={() =>
                updateDraft((current) => ({
                  ...current,
                  selectedIds: [],
                  result: undefined,
                  error: "",
                }))
              }
            >
              清空
            </Button>
          </Space>
          <div className="highlight-reel-event-list">
            {!allEvents.length && (
              <Empty
                image={Empty.PRESENTED_IMAGE_SIMPLE}
                description="暂无自动打点，可在下方添加自定义时间点"
              />
            )}
            {allEvents.map((event) => (
              <label className="highlight-reel-event" key={event.id}>
                <Checkbox
                  checked={selectedIds.includes(event.id)}
                  onChange={(value) =>
                    toggleEvent(event.id, value.target.checked)
                  }
                  aria-label={`选择 ${formatReelClock(event.tsS)} ${event.label}`}
                />
                <span className="highlight-reel-event-time">
                  {formatReelClock(event.tsS)}
                </span>
                {event.kind === "bookmark" ? (
                  <>
                    <Tag color="gold">书签</Tag>
                    <span>{event.label}</span>
                  </>
                ) : (
                  <Tag color={eventColors[event.kind] ?? "cyan"}>
                    {event.label}
                  </Tag>
                )}
                {event.custom && <Tag>手动</Tag>}
              </label>
            ))}
          </div>
          <div className="highlight-reel-custom">
            <Typography.Text strong>
              {unknown ? "原片绝对时间（秒）" : "补充自定义时间点"}
            </Typography.Text>
            <Space.Compact block>
              <InputNumber
                aria-label="自定义高光秒数"
                min={0}
                max={Math.max(0, (endMs - offsetMs) / 1000)}
                precision={1}
                value={customSeconds}
                onChange={(value) =>
                  updateDraft((current) => ({
                    ...current,
                    customSeconds: value ?? 0,
                  }))
                }
                placeholder="时间"
                suffix="秒"
              />
              <Input
                aria-label="自定义高光描述"
                value={customLabel}
                onChange={(event) =>
                  updateDraft((current) => ({
                    ...current,
                    customLabel: event.target.value,
                  }))
                }
                placeholder="例如：残局一打三"
                maxLength={40}
              />
              <Button
                icon={<Plus size={15} />}
                disabled={durationS <= 0}
                onClick={addCustomEvent}
              >
                添加
              </Button>
            </Space.Compact>
          </div>
        </section>

        <section className="highlight-reel-preview" aria-label="智能合并预览">
          <div className="highlight-reel-section-heading">
            <Space size={7}>
              <Scissors size={16} />
              <span>成片设置</span>
            </Space>
          </div>
          <div className="highlight-reel-options">
            <label>
              <span>事件前缓冲（秒）</span>
              <InputNumber
                aria-label="事件前缓冲（秒）"
                min={1}
                max={30}
                precision={1}
                value={prePaddingS}
                onChange={(value) => changeOption("prePaddingS", value ?? 8)}
              />
            </label>
            <label>
              <span>事件后缓冲（秒）</span>
              <InputNumber
                aria-label="事件后缓冲（秒）"
                min={1}
                max={30}
                precision={1}
                value={postPaddingS}
                onChange={(value) => changeOption("postPaddingS", value ?? 4)}
              />
            </label>
            <label>
              <span>相邻合并阈值（秒）</span>
              <InputNumber
                aria-label="相邻合并阈值（秒）"
                min={0}
                max={30}
                precision={1}
                value={mergeGapS}
                onChange={(value) => changeOption("mergeGapS", value ?? 2)}
              />
            </label>
          </div>
          <div className="highlight-reel-summary" aria-live="polite">
            <Sparkles size={18} />
            <div>
              <strong>已选 {selectedEvents.length} 个高光</strong>
              <span>
                智能合并为 {clips.length} 段 · 预计成片{" "}
                {formatReelClock(totalDuration)}
              </span>
            </div>
          </div>
          <Divider>合并后的镜头</Divider>
          <div className="highlight-reel-clip-list">
            {!clips.length && (
              <Typography.Text type="secondary">
                勾选事件后，这里会显示连续镜头的拼接顺序。
              </Typography.Text>
            )}
            {clips.map((clip, index) => (
              <div
                className="highlight-reel-clip"
                key={`${clip.startS}-${clip.endS}`}
              >
                <span className="highlight-reel-clip-index">{index + 1}</span>
                <div>
                  <strong>
                    {formatReelClock(clip.startS)} –{" "}
                    {formatReelClock(clip.endS)}
                  </strong>
                  <span>
                    {clip.eventCount} 个高光 · {formatReelClock(clip.durationS)}{" "}
                    · {clip.events.map((event) => event.label).join("、")}
                  </span>
                </div>
              </div>
            ))}
          </div>
          {error && (
            <Alert
              type="error"
              showIcon
              message="导出失败"
              description={error}
            />
          )}
          {result && (
            <Alert
              type="success"
              showIcon
              message="高光 MP4 已导出"
              description={
                <div className="highlight-reel-result">
                  <Typography.Text>{result.output_path}</Typography.Text>
                  <Button
                    size="small"
                    icon={<FolderOpen size={14} />}
                    onClick={() => void reveal()}
                  >
                    打开文件夹
                  </Button>
                </div>
              }
            />
          )}
        </section>
      </div>
    </Modal>
  );
}
