import { useEffect, useState } from "react";
import { Button, Modal, Space, Switch, Typography, message } from "antd";
import {
  Copy,
  Download,
  EyeOff,
  Image as ImageIcon,
  Users,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { Review, getMapImage } from "./data";
import { canvasToPng, renderShareCard } from "./share_card";
import "./share_card.css";

type Invoke = <T>(
  command: string,
  args?: Record<string, unknown>,
) => Promise<T>;

export async function copySharePng(blob: Blob) {
  if (
    typeof navigator === "undefined" ||
    !navigator.clipboard?.write ||
    typeof ClipboardItem === "undefined"
  ) {
    throw new Error("当前环境不支持复制图片，请使用「保存 PNG」");
  }
  await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
}

export async function saveSharePngBlob(
  blob: Blob,
  matchId: string,
  invokeFn: Invoke = invoke,
) {
  const bytes = Array.from(new Uint8Array(await blob.arrayBuffer()));
  return invokeFn<string | null>("save_share_png", { matchId, bytes });
}

export function ShareCardBody({
  hideAccount,
  includeTeammates,
  preview,
  rendering,
  onHideAccount,
  onIncludeTeammates,
}: {
  hideAccount: boolean;
  includeTeammates: boolean;
  preview: string;
  rendering: boolean;
  onHideAccount: (value: boolean) => void;
  onIncludeTeammates: (value: boolean) => void;
}) {
  return (
    <>
      <div className="share-card-options">
        <Space size={24} wrap>
          <label className="share-card-toggle">
            <EyeOff size={16} />
            <span>隐藏账号名</span>
            <Switch
              aria-label="隐藏账号名"
              checked={hideAccount}
              onChange={onHideAccount}
            />
          </label>
          <label className="share-card-toggle">
            <Users size={16} />
            <span>显示队友轨迹</span>
            <Switch
              aria-label="显示队友轨迹"
              checked={includeTeammates}
              onChange={onIncludeTeammates}
            />
          </label>
        </Space>
        <Typography.Text type="secondary">
          1200 × 720 · 2× 高清 PNG
        </Typography.Text>
      </div>
      <div className="share-card-stage" aria-busy={rendering}>
        {preview ? (
          <img
            className="share-card-preview"
            src={preview}
            alt="战术对局分享图预览"
          />
        ) : (
          <div className="share-card-loading">
            <ImageIcon size={24} />
            {rendering ? "正在绘制战术分享图…" : "暂无可预览的对局"}
          </div>
        )}
      </div>
    </>
  );
}

export default function ShareCardModal({
  open,
  review,
  onClose,
}: {
  open: boolean;
  review?: Review;
  onClose: () => void;
}) {
  const [hideAccount, setHideAccount] = useState(false);
  const [includeTeammates, setIncludeTeammates] = useState(false);
  const [preview, setPreview] = useState("");
  const [blob, setBlob] = useState<Blob>();
  const [rendering, setRendering] = useState(false);
  const [copying, setCopying] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!open || !review) return;
    let live = true;
    let objectUrl = "";
    setRendering(true);
    setPreview("");
    setBlob(undefined);
    Promise.resolve()
      .then(() => getMapImage(review.game.map_name))
      .then((mapDataUrl) =>
        renderShareCard(review, {
          hideAccount,
          includeTeammates,
          mapDataUrl,
        }),
      )
      .then(canvasToPng)
      .then((png) => {
        if (!live) return;
        objectUrl = URL.createObjectURL(png);
        setBlob(png);
        setPreview(objectUrl);
      })
      .catch((error) => live && message.error(String(error)))
      .finally(() => live && setRendering(false));
    return () => {
      live = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [open, review, hideAccount, includeTeammates]);

  async function copy() {
    if (!blob) return;
    setCopying(true);
    try {
      await copySharePng(blob);
      message.success("分享图已复制到剪贴板");
    } catch (error) {
      message.warning(String(error));
    } finally {
      setCopying(false);
    }
  }

  async function save() {
    if (!blob || !review) return;
    setSaving(true);
    try {
      const path = await saveSharePngBlob(blob, review.game.id);
      if (path) message.success(`分享图已保存：${path}`);
    } catch (error) {
      message.error(String(error));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Modal
      className="share-card-modal"
      open={open}
      onCancel={onClose}
      getContainer={false}
      width={1120}
      title={
        <Space>
          <ImageIcon size={18} />
          战术分享图
        </Space>
      }
      footer={[
        <Button
          key="copy"
          icon={<Copy size={16} />}
          loading={copying}
          disabled={!blob || rendering}
          onClick={() => void copy()}
        >
          复制图片
        </Button>,
        <Button
          key="save"
          type="primary"
          icon={<Download size={16} />}
          loading={saving}
          disabled={!blob || rendering}
          onClick={() => void save()}
        >
          保存 PNG
        </Button>,
      ]}
    >
      <ShareCardBody
        hideAccount={hideAccount}
        includeTeammates={includeTeammates}
        preview={preview}
        rendering={rendering}
        onHideAccount={setHideAccount}
        onIncludeTeammates={setIncludeTeammates}
      />
    </Modal>
  );
}
