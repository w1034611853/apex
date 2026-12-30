import { useState } from "react";
import { Button, InputNumber, Segmented, Space, Tooltip, message } from "antd";
import { FolderOpen, Scissors } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import "./highlight_clipper.css";

export type ClipWindow = { startSec: number; endSec: number };
export type MediaRange = { startMs: number; endMs: number };
export type HighlightClipResult = {
  output_path: string;
  duration_sec: number;
  bytes_written: number;
};

export function originalMediaRange(
  durationMs: number,
  offsetMs: number | null = 0,
  mediaDurationMs?: number,
): MediaRange {
  const unknown = offsetMs === null;
  const startMs = unknown ? 0 : Math.max(0, offsetMs || 0);
  const logicalEndMs = unknown
    ? Math.max(0, durationMs)
    : startMs + Math.max(0, durationMs);
  const hasMediaDuration =
    mediaDurationMs != null && Number.isFinite(mediaDurationMs);
  return {
    startMs,
    endMs: unknown
      ? hasMediaDuration
        ? Math.max(0, mediaDurationMs)
        : logicalEndMs
      : hasMediaDuration
        ? Math.min(logicalEndMs, Math.max(startMs, mediaDurationMs))
        : logicalEndMs,
  };
}

export function highlightClipWindow(
  timestampMs: number,
  beforeMs = 10_000,
  afterMs = 5_000,
  durationMs?: number,
  offsetMs: number | null = 0,
  mediaDurationMs?: number,
): ClipWindow {
  const range = originalMediaRange(durationMs ?? 0, offsetMs, mediaDurationMs);
  const sourceEndMs =
    durationMs == null || !Number.isFinite(durationMs)
      ? Number.POSITIVE_INFINITY
      : range.endMs;
  const startMs = Math.max(range.startMs, timestampMs - beforeMs);
  const endMs = Math.min(timestampMs + afterMs, sourceEndMs);
  return {
    startSec: startMs / 1000,
    endSec: Math.min(
      startMs / 1000 + 180,
      Math.max(startMs / 1000, endMs / 1000),
    ),
  };
}

export async function exportHighlight(
  sourceVideo: string,
  window: ClipWindow,
  label: string,
) {
  if (window.endSec <= window.startSec) {
    throw new Error("当前播放位置没有可导出的片段");
  }
  return invoke<HighlightClipResult>("export_highlight_clip", {
    sourceVideo,
    startSec: window.startSec,
    endSec: window.endSec,
    label,
  });
}

function useClipExport() {
  const [busy, setBusy] = useState(false);
  async function reveal(path: string) {
    try {
      await invoke("reveal_file_in_explorer", { path });
    } catch (error) {
      message.error(String(error));
    }
  }
  async function run(sourceVideo: string, window: ClipWindow, label: string) {
    setBusy(true);
    try {
      const result = await exportHighlight(sourceVideo, window, label);
      message.success({
        duration: 7,
        content: (
          <span className="clip-success-toast">
            剪辑已保存
            <Button
              type="link"
              size="small"
              icon={<FolderOpen size={14} />}
              onClick={() => void reveal(result.output_path)}
            >
              打开目录
            </Button>
          </span>
        ),
      });
      return result;
    } catch (error) {
      message.error(String(error));
      return undefined;
    } finally {
      setBusy(false);
    }
  }
  return { busy, run };
}

export function EventClipButton({
  videoPath,
  timestampMs,
  durationMs,
  offsetMs = 0,
  mediaDurationMs,
  label,
}: {
  videoPath?: string | null;
  timestampMs: number;
  durationMs?: number;
  offsetMs?: number | null;
  mediaDurationMs?: number;
  label: string;
}) {
  const { busy, run } = useClipExport();
  const button = (
    <Button
      className="event-clip"
      size="small"
      icon={<Scissors size={13} />}
      loading={busy}
      disabled={!videoPath}
      aria-label={`剪辑${label}事件`}
      onClick={() =>
        videoPath &&
        void run(
          videoPath,
          highlightClipWindow(
            timestampMs,
            10_000,
            5_000,
            durationMs,
            offsetMs,
            mediaDurationMs,
          ),
          label,
        )
      }
    >
      剪辑
    </Button>
  );
  return videoPath ? (
    button
  ) : (
    <Tooltip title="此对局没有本地录像">{button}</Tooltip>
  );
}

const presets = {
  short: { before: 10_000, after: 5_000, label: "前 10 秒 ~ 后 5 秒" },
  long: { before: 20_000, after: 10_000, label: "前 20 秒 ~ 后 10 秒" },
  custom: { before: 0, after: 0, label: "自定义" },
};

type Preset = keyof typeof presets;

export default function HighlightClipper({
  videoPath,
  currentMs,
  durationMs,
  offsetMs = 0,
  mediaDurationMs,
}: {
  videoPath?: string | null;
  currentMs: number;
  durationMs: number;
  offsetMs?: number | null;
  mediaDurationMs?: number;
}) {
  const [preset, setPreset] = useState<Preset>("short");
  const [custom, setCustom] = useState<ClipWindow>({ startSec: 0, endSec: 15 });
  const { busy, run } = useClipExport();
  const selected = presets[preset];
  const range = originalMediaRange(durationMs, offsetMs, mediaDurationMs);
  const currentOriginalMs =
    currentMs + (offsetMs === null ? 0 : (offsetMs ?? 0));
  const window =
    preset === "custom"
      ? custom
      : highlightClipWindow(
          currentOriginalMs,
          selected.before,
          selected.after,
          durationMs,
          offsetMs,
          mediaDurationMs,
        );

  function selectPreset(value: Preset) {
    setPreset(value);
    if (value === "custom") {
      const next = highlightClipWindow(
        currentOriginalMs,
        10_000,
        5_000,
        durationMs,
        offsetMs,
        mediaDurationMs,
      );
      setCustom(next);
    }
  }
  const relative = (seconds: number) =>
    offsetMs === null ? seconds : seconds - range.startMs / 1000;
  const absolute = (seconds: number) =>
    offsetMs === null ? seconds : seconds + range.startMs / 1000;

  return (
    <div className="highlight-clip-bar">
      <div className="highlight-clip-heading">
        <Scissors size={15} />
        <span>截取当前片段{offsetMs === null ? "（原片绝对时间）" : ""}</span>
      </div>
      <Space wrap size={8}>
        <Segmented<Preset>
          aria-label="剪辑时间范围"
          value={preset}
          onChange={selectPreset}
          options={Object.entries(presets).map(([value, option]) => ({
            value: value as Preset,
            label: option.label,
          }))}
        />
        {preset === "custom" && (
          <Space size={6} wrap className="custom-clip-range">
            <InputNumber
              aria-label="自定义开始秒数"
              min={0}
              max={(range.endMs - range.startMs) / 1000}
              precision={1}
              value={relative(custom.startSec)}
              onChange={(value) =>
                setCustom((current) => ({
                  ...current,
                  startSec: absolute(value ?? 0),
                }))
              }
              addonBefore="开始"
              suffix="秒"
            />
            <InputNumber
              aria-label="自定义结束秒数"
              min={0}
              max={(range.endMs - range.startMs) / 1000}
              precision={1}
              value={relative(custom.endSec)}
              onChange={(value) =>
                setCustom((current) => ({
                  ...current,
                  endSec: absolute(value ?? 0),
                }))
              }
              addonBefore="结束"
              suffix="秒"
            />
          </Space>
        )}
        <Button
          type="primary"
          icon={<Scissors size={15} />}
          loading={busy}
          disabled={!videoPath || window.endSec <= window.startSec}
          onClick={() => videoPath && void run(videoPath, window, "当前片段")}
        >
          导出 MP4
        </Button>
      </Space>
    </div>
  );
}
