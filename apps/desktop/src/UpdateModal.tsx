import { Alert, Button, Modal, Progress, Space, Tag, Typography } from "antd";
import {
  downloadPercent,
  formatMB,
  RECORDING_WARNING,
  RELEASES_URL,
  UpdateState,
} from "./updater";

function releaseDate(date?: string) {
  if (!date) return "未提供";
  const parsed = new Date(date);
  return Number.isNaN(parsed.getTime()) ? date : parsed.toLocaleString("zh-CN");
}

export default function UpdateModal({
  open,
  close,
  recording,
  state,
  check,
  install,
  restart,
}: {
  open: boolean;
  close: () => void;
  recording: boolean;
  state: UpdateState;
  check: () => void;
  install: () => void;
  restart: () => void;
}) {
  const { phase, currentVersion, update, progress, error } = state;
  const checking = phase === "checking";
  const downloading = phase === "downloading";
  const busy = checking || downloading;
  return (
    <Modal
      title="应用更新"
      open={open}
      onCancel={close}
      width={560}
      footer={
        <Space wrap>
          <Button href={RELEASES_URL} target="_blank" rel="noreferrer">
            手动下载
          </Button>
          <Button disabled={busy} onClick={check}>
            检查更新
          </Button>
          {phase === "ready" ? (
            <Button type="primary" disabled={recording} onClick={restart}>
              重启以完成更新
            </Button>
          ) : (
            <Button
              type="primary"
              disabled={!update || recording || busy}
              loading={downloading}
              onClick={install}
            >
              {downloading
                ? "正在下载并安装"
                : error && update
                  ? "重试下载并更新"
                  : "立即下载并重启更新"}
            </Button>
          )}
        </Space>
      }
    >
      <Space direction="vertical" size="middle" className="update-modal-body">
        <div className="update-version-line">
          <Typography.Text>当前版本 v{currentVersion}</Typography.Text>
          {update && (
            <>
              <Typography.Text type="secondary">→</Typography.Text>
              <Tag color="red">新版本 v{update.version}</Tag>
            </>
          )}
        </div>
        {checking && (
          <Alert showIcon type="info" message="正在检查 GitHub Releases…" />
        )}
        {phase === "up-to-date" && (
          <Alert showIcon type="success" message="当前已是最新版本" />
        )}
        {update && (
          <div>
            <Typography.Text type="secondary">
              发布日期：{releaseDate(update.date)}
            </Typography.Text>
            <Typography.Paragraph className="update-notes">
              {update.body?.trim() || "本次发布未提供更新说明。"}
            </Typography.Paragraph>
          </div>
        )}
        {(downloading || phase === "ready") && (
          <div>
            <Progress
              percent={downloadPercent(progress)}
              status={phase === "ready" ? "success" : "active"}
            />
            <Typography.Text type="secondary">
              已下载 {formatMB(progress.downloaded)} MB /{" "}
              {formatMB(progress.total)} MB
            </Typography.Text>
          </div>
        )}
        {phase === "ready" && recording && (
          <Alert
            showIcon
            type="info"
            message="更新已就绪，录制结束后可重启完成更新"
          />
        )}
        {recording && update && phase !== "ready" && (
          <Alert showIcon type="warning" message={RECORDING_WARNING} />
        )}
        {phase === "error" && (
          <Alert
            showIcon
            type="error"
            message="自动更新失败"
            description={
              <Space direction="vertical" size={4}>
                <span>{error}</span>
                <Typography.Link href={RELEASES_URL} target="_blank">
                  打开 GitHub Releases 手动下载
                </Typography.Link>
              </Space>
            }
          />
        )}
      </Space>
    </Modal>
  );
}
