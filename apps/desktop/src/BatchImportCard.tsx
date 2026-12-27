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
  Typography,
  message,
} from "antd";
import { invoke } from "@tauri-apps/api/core";
import { desktop } from "./data";

type AspectMode = "auto" | "native" | "stretch4x3" | "stretch16x10";
type BatchImportStatus = {
  running: boolean;
  cancelled: boolean;
  folder_path: string;
  total_files: number;
  processed_files: number;
  imported_matches: number;
  skipped_files: number;
  failed_files: number;
  current_file: string | null;
  last_error: string | null;
  finished: boolean;
};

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
  const [status, setStatus] = useState<BatchImportStatus>(emptyStatus);
  const [busy, setBusy] = useState(false);
  const lastImported = useRef(0);
  const initialized = useRef(false);
  const refresh = useRef(refreshAll);
  refresh.current = refreshAll;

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
        request: {
          folderPath: folder.trim(),
          accountOverride: account.trim() || null,
          fps,
          skipExisting,
          aspectMode: preferences.aspect_mode,
        },
      });
      setStatus({
        ...emptyStatus,
        running: true,
        folder_path: folder.trim(),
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
