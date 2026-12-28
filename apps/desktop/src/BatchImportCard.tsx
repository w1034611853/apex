import { useEffect, useRef, useState } from "react";
import {
  Alert,
  Button,
  Card,
  Input,
  Progress,
  Segmented,
  Space,
  Switch,
  Tag,
  Tooltip,
  Typography,
  message,
} from "antd";
import { invoke } from "@tauri-apps/api/core";
import { desktop } from "./data";
import type { BatchImportStatus } from "./data";
import { AspectMode } from "./settings";

export const GPU_ACCEL_STORAGE_KEY = "apex.batch.hardwareAccel";
export const CONCURRENCY_STORAGE_KEY = "apex.batch.concurrency";

export function buildBatchImportRequest({
  folder,
  account,
  fps,
  skipExisting,
  aspectMode,
  hardwareAccel,
  concurrency,
}: {
  folder: string;
  account: string;
  fps: number;
  skipExisting: boolean;
  aspectMode: AspectMode;
  hardwareAccel: boolean;
  concurrency: number;
}) {
  return {
    folderPath: folder.trim(),
    accountOverride: account.trim() || null,
    fps,
    skipExisting,
    aspectMode,
    hardwareAccel,
    concurrency,
  };
}

function storedHardwareAccel() {
  return (
    typeof localStorage === "undefined" ||
    localStorage.getItem(GPU_ACCEL_STORAGE_KEY) !== "false"
  );
}

function storedConcurrency() {
  if (typeof localStorage === "undefined") return 0;
  const value = Number(localStorage.getItem(CONCURRENCY_STORAGE_KEY));
  return [0, 1, 2, 4, 6].includes(value) ? value : 0;
}

const emptyStatus: BatchImportStatus = {
  running: false,
  cancelled: false,
  folder_path: "",
  total_files: 0,
  processed_files: 0,
  imported_matches: 0,
  skipped_files: 0,
  failed_files: 0,
  current_file: null,
  last_error: null,
  finished: false,
  active_workers: 0,
  hardware_accel: true,
  effective_concurrency: 0,
};

const filename = (path: string | null) => path?.split(/[\\/]/).pop() || "—";

export default function BatchImportCard({
  refreshAll,
}: {
  refreshAll: () => Promise<void>;
}) {
  const [folder, setFolder] = useState("");
  const [account, setAccount] = useState("");
  const [fps, setFps] = useState(1);
  const [skipExisting, setSkipExisting] = useState(true);
  const [hardwareAccel, setHardwareAccel] = useState(storedHardwareAccel);
  const [concurrency, setConcurrency] = useState(storedConcurrency);
  const [status, setStatus] = useState<BatchImportStatus>(emptyStatus);
  const [busy, setBusy] = useState(false);
  const lastImported = useRef(0);
  const initialized = useRef(false);
  const refresh = useRef(refreshAll);
  refresh.current = refreshAll;

  useEffect(() => {
    localStorage.setItem(GPU_ACCEL_STORAGE_KEY, String(hardwareAccel));
  }, [hardwareAccel]);
  useEffect(() => {
    localStorage.setItem(CONCURRENCY_STORAGE_KEY, String(concurrency));
  }, [concurrency]);

  useEffect(() => {
    if (!desktop) return;
    let live = true;
    const poll = async () => {
      try {
        const next = await invoke<BatchImportStatus>("get_batch_import_status");
        if (!live) return;
        setStatus(next);
        if (
          initialized.current &&
          next.imported_matches > lastImported.current
        ) {
          void refresh.current().catch((e) => message.error(String(e)));
        }
        initialized.current = true;
        lastImported.current = next.imported_matches;
      } catch (e) {
        if (live) message.error(String(e));
      }
    };
    void poll();
    const timer = status.running ? setInterval(poll, 500) : undefined;
    return () => {
      live = false;
      if (timer !== undefined) clearInterval(timer);
    };
  }, [status.running]);

  async function start() {
    setBusy(true);
    try {
      const preferences = await invoke<{ aspect_mode: AspectMode }>(
        "get_preferences",
      );
      lastImported.current = 0;
      initialized.current = true;
      await invoke("start_batch_folder_import", {
        request: buildBatchImportRequest({
          folder,
          account,
          fps,
          skipExisting,
          aspectMode: preferences.aspect_mode,
          hardwareAccel,
          concurrency,
        }),
      });
      setStatus({
        ...emptyStatus,
        running: true,
        folder_path: folder.trim(),
        hardware_accel: hardwareAccel,
        effective_concurrency: concurrency,
      });
    } catch (e) {
      message.error(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function cancel() {
    setBusy(true);
    try {
      await invoke("cancel_batch_folder_import");
      setStatus(await invoke<BatchImportStatus>("get_batch_import_status"));
    } catch (e) {
      message.error(String(e));
    } finally {
      setBusy(false);
    }
  }

  const locked = status.running || busy;
  const percent = status.total_files
    ? Math.min(
        100,
        Math.round((100 * status.processed_files) / status.total_files),
      )
    : 0;
  return (
    <Card
      style={{ marginBottom: 20 }}
      title="批量重建账号基础数据（录像文件夹导入）"
    >
      <Space direction="vertical" size="middle" style={{ width: "100%" }}>
        <div>
          <Typography.Text>录像文件夹</Typography.Text>
          <Space.Compact block style={{ marginTop: 6 }}>
            <Input
              disabled={locked}
              placeholder="选择包含 MP4 / MKV / MOV 的文件夹，将递归扫描子目录"
              value={folder}
              onChange={(e) => setFolder(e.target.value)}
            />
            <Button
              disabled={!desktop || locked}
              onClick={() =>
                invoke<string | null>("pick_folder", {
                  initialDir: folder.trim() || null,
                })
                  .then((path) => path && setFolder(path))
                  .catch((e) => message.error(String(e)))
              }
            >
              选择文件夹
            </Button>
          </Space.Compact>
        </div>
        <div>
          <Typography.Text>归属账号（可选）</Typography.Text>
          <Input
            style={{ marginTop: 6 }}
            disabled={locked}
            value={account}
            onChange={(e) => setAccount(e.target.value)}
            placeholder="留空则自动识别视频内账号；填写则强制归入该账号（如 MisakaMikoto6606）"
          />
        </div>
        <Space wrap size="large">
          <Space>
            <Typography.Text>扫描精度</Typography.Text>
            <Segmented
              disabled={locked}
              value={fps}
              onChange={(value) => setFps(Number(value))}
              options={[
                { value: 1, label: "快速模式 (1 FPS · 推荐)" },
                { value: 4, label: "精细模式 (4 FPS · 含完整击倒时间点)" },
              ]}
            />
          </Space>
          <Space>
            <Switch
              disabled={locked}
              checked={skipExisting}
              onChange={setSkipExisting}
            />
            <Typography.Text>自动跳过已导入视频</Typography.Text>
          </Space>
          <Space>
            <Tooltip title="开启后调用显卡 DXVA/NVDEC 硬件解码，失败自动回退软解">
              <Typography.Text>显卡硬件解码加速（GPU 硬解）</Typography.Text>
            </Tooltip>
            <Switch
              disabled={locked}
              checked={hardwareAccel}
              onChange={setHardwareAccel}
            />
          </Space>
          <Space>
            <Typography.Text>并发处理数</Typography.Text>
            <Segmented
              disabled={locked}
              value={concurrency}
              onChange={(value) => setConcurrency(Number(value))}
              options={[
                { value: 0, label: "自动 (推荐)" },
                { value: 1, label: "1 线程 (省资源)" },
                { value: 2, label: "2 线程" },
                { value: 4, label: "4 线程" },
                { value: 6, label: "6 线程" },
              ]}
            />
          </Space>
        </Space>
        <Button
          type={status.running ? "default" : "primary"}
          danger={status.running}
          loading={busy}
          disabled={
            !desktop ||
            (!status.running && !folder.trim()) ||
            (status.running && status.cancelled)
          }
          onClick={status.running ? cancel : start}
        >
          {status.running
            ? status.cancelled
              ? "正在停止…"
              : "停止导入"
            : "开始批量重建"}
        </Button>
        {(status.running || status.finished) && (
          <Card size="small">
            <Space direction="vertical" style={{ width: "100%" }}>
              <Progress
                percent={percent}
                status={
                  status.failed_files || status.cancelled
                    ? "exception"
                    : status.finished
                      ? "success"
                      : "active"
                }
              />
              <Space>
                <Tag color={status.hardware_accel ? "green" : "default"}>
                  {status.hardware_accel ? "GPU 硬解已启用" : "CPU 软解"}
                </Tag>
                <Tag>
                  并发 {status.effective_concurrency || "自动"}
                  {status.active_workers > 0
                    ? ` · ${status.active_workers} 个处理中`
                    : ""}
                </Tag>
              </Space>
              <Typography.Text>
                当前文件：{filename(status.current_file)}
              </Typography.Text>
              <Typography.Text>
                已处理 {status.processed_files} / {status.total_files} · 新入库{" "}
                {status.imported_matches} 局 · 已跳过 {status.skipped_files} ·
                失败 {status.failed_files}
              </Typography.Text>
              {status.cancelled && status.running && (
                <Alert
                  type="info"
                  showIcon
                  message="正在等待当前视频安全停止"
                />
              )}
              {status.last_error && (
                <Alert
                  type="error"
                  showIcon
                  message="部分文件导入失败"
                  description={status.last_error}
                />
              )}
            </Space>
          </Card>
        )}
      </Space>
    </Card>
  );
}
