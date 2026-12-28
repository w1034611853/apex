import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Alert, Input, Modal } from "antd";

export default function CommunityActivationModal({
  open,
  onClose,
  onUnlocked,
}: {
  open: boolean;
  onClose: () => void;
  onUnlocked: () => void;
}) {
  const [code, setCode] = useState("");
  const [error, setError] = useState("");
  const [verifying, setVerifying] = useState(false);

  function close() {
    setCode("");
    setError("");
    onClose();
  }

  async function verify() {
    if (!code.trim()) {
      setError("请输入社区认证码");
      return;
    }
    setVerifying(true);
    setError("");
    try {
      await invoke("verify_community_activation_code", { code });
      setCode("");
      onUnlocked();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setVerifying(false);
    }
  }

  if (!open) return null;

  return (
    <Modal
      title="输入社区认证码"
      open
      onCancel={close}
      onOk={() => void verify()}
      okText="验证并解锁"
      cancelText="取消"
      confirmLoading={verifying}
      okButtonProps={{ disabled: verifying }}
    >
      <Input
        autoFocus
        value={code}
        disabled={verifying}
        placeholder="HWAP-XXXX-XXXX"
        maxLength={128}
        onChange={(event) => setCode(event.target.value)}
        onPressEnter={() => void verify()}
      />
      {error && (
        <Alert
          className="activation-error"
          type="error"
          showIcon
          message={error}
        />
      )}
    </Modal>
  );
}
