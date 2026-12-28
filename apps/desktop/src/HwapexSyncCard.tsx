import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Alert,
  Button,
  Card,
  Popover,
  Select,
  Space,
  Switch,
  Tag,
  Typography,
  message,
} from "antd";
import { Cloud, ExternalLink, RefreshCw } from "lucide-react";
import { AccountSummary, desktop } from "./data";

export type HwapexProfile = {
  user_id: number | string;
  username: string;
  display_name: string;
  game_id: string;
  platform: string;
  device_id: string;
  features: string[];
};

export type HwapexAccount = {
  id: string;
  account_name: string;
  name_key: string;
  platform: string;
  is_primary: boolean;
  is_published: boolean;
  current: Record<string, unknown> | null;
  updated_at: string;
};

export type HwapexBinding = {
  origin: string;
  user_id: string;
  local_account_name: string;
  remote_account_id: string;
  remote_account_name: string;
  sync_rank: boolean;
  is_primary: boolean;
  is_published: boolean;
  updated_at: number;
};

export type HwapexStatus = {
  origin: string;
  logged_in: boolean;
  login_waiting: boolean;
  profile: HwapexProfile | null;
  accounts: HwapexAccount[];
  bindings: HwapexBinding[];
  pending_count: number;
  last_synced_at: number | null;
  last_error: string | null;
};

const loggedOut: HwapexStatus = {
  origin: "https://hwapex.misaka.team",
  logged_in: false,
  login_waiting: false,
  profile: null,
  accounts: [],
  bindings: [],
  pending_count: 0,
  last_synced_at: null,
  last_error: null,
};

export default function HwapexSyncCard({
  accounts,
  onChanged,
  onHide,
}: {
  accounts: AccountSummary[];
  onChanged?: () => void;
  onHide?: () => void | Promise<void>;
}) {
  const [status, setStatus] = useState<HwapexStatus>(loggedOut);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState("");

  const refresh = useCallback(async () => {
    if (!desktop) return;
    try {
      setStatus(await invoke<HwapexStatus>("hwapex_sync_status"));
    } catch (error) {
      message.error(`读取 HWAPEX 同步状态失败：${String(error)}`);
    } finally {
      setLoaded(true);
    }
  }, []);

  useEffect(() => {
    void refresh();
    if (!desktop) return;
    const unlisten = listen("hwapex-sync-updated", () => void refresh());
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, [refresh]);

  async function run(command: string, args?: Record<string, unknown>) {
    setBusy(command);
    try {
      const next = await invoke<HwapexStatus | null>(command, args);
      if (next) setStatus(next);
      onChanged?.();
    } catch (error) {
      message.error(String(error));
    } finally {
      setBusy("");
    }
  }

  async function hide() {
    setBusy("set_hwapex_unlocked");
    try {
      await onHide?.();
    } catch (error) {
      message.error(String(error));
    } finally {
      setBusy("");
    }
  }

  const bindingFor = (name: string) =>
    status.bindings.find((binding) => binding.local_account_name === name);
  const lastSync = status.last_synced_at
    ? new Date(status.last_synced_at).toLocaleString("zh-CN")
    : "尚未完成同步";

  return (
    <Card
      className="hwapex-sync-card"
      title={
        <Space>
          <Cloud size={19} />
          <span>HWAPEX 云同步</span>
        </Space>
      }
      extra={
        <Tag color={status.logged_in ? "green" : "default"}>
          {status.logged_in ? "已连接" : "纯本地"}
        </Tag>
      }
    >
      {!status.logged_in ? (
        <div className="hwapex-login-panel">
          {status.last_error && (
            <Alert type="warning" showIcon message={status.last_error} />
          )}
          <div>
            <Typography.Text strong>把排位进度带到榜单</Typography.Text>
            <Typography.Text type="secondary" className="settings-description">
              纯本地默认不联网；登录后可自动同步段位与排位分到 HWAPEX 网站。
            </Typography.Text>
          </div>
          <Space wrap>
            <Button
              type="primary"
              loading={status.login_waiting}
              disabled={!desktop || !loaded}
              onClick={() => void run("hwapex_login_start")}
            >
              {status.login_waiting
                ? "等待浏览器授权"
                : "登录 HWAPEX（浏览器授权）"}
            </Button>
            {status.login_waiting && (
              <Button onClick={() => void run("hwapex_login_cancel")}>
                取消
              </Button>
            )}
            {onHide && (
              <Button
                type="text"
                size="small"
                className="hwapex-hide-entry"
                loading={busy === "set_hwapex_unlocked"}
                onClick={() => void hide()}
              >
                隐藏入口
              </Button>
            )}
          </Space>
        </div>
      ) : (
        <Space direction="vertical" size="large" className="settings-section">
          <div className="hwapex-sync-overview">
            <div>
              <small>连接账号</small>
              <strong>
                {status.profile?.display_name || status.profile?.username}
              </strong>
              <span>@{status.profile?.username}</span>
            </div>
            <div>
              <small>待同步</small>
              <strong>{status.pending_count}</strong>
              <span>场排位记录</span>
            </div>
            <div>
              <small>最近同步</small>
              <strong>{lastSync}</strong>
              <span>{new URL(status.origin).hostname}</span>
            </div>
          </div>
          {status.last_error && (
            <Alert
              showIcon
              type="warning"
              message="同步需要注意"
              description={status.last_error}
            />
          )}
          <Space wrap>
            <Button
              icon={<RefreshCw size={15} />}
              loading={busy === "hwapex_sync_now"}
              onClick={() => void run("hwapex_sync_now")}
            >
              立即同步
            </Button>
            <Button
              icon={<ExternalLink size={15} />}
              onClick={() => void run("hwapex_open_settings")}
            >
              前往网站管理设备与榜单
            </Button>
            <Button
              danger
              loading={busy === "hwapex_logout"}
              onClick={() => void run("hwapex_logout")}
            >
              退出登录
            </Button>
          </Space>
          <div className="hwapex-bindings">
            <div className="hwapex-bindings-heading">
              <div>
                <Typography.Text strong>选择要同步的账号</Typography.Text>
                <Typography.Text
                  type="secondary"
                  className="settings-description"
                >
                  开启后会自动匹配或创建同名游戏
                  ID；关闭仅停止同步，不会删除网站数据。
                </Typography.Text>
              </div>
              <Tag>
                {accounts.filter((account) => account.account_name).length}{" "}
                个本地账号
              </Tag>
            </div>
            {accounts.filter((account) => account.account_name).length ===
              0 && (
              <Typography.Text type="secondary">
                完成对局并识别账号后，可在这里开启段位同步。
              </Typography.Text>
            )}
            {accounts
              .filter((account) => account.account_name)
              .map((account) => {
                const name = account.account_name;
                const binding = bindingFor(name);
                const remoteOptions = status.accounts
                  .filter((remote) => remote.account_name !== name)
                  .map((remote) => ({
                    value: remote.id,
                    label: `${remote.account_name} · ${remote.platform}`,
                  }));
                return (
                  <div className="hwapex-account-row" key={name}>
                    <div className="hwapex-account-identity">
                      <strong>{name}</strong>
                      <span>
                        {binding
                          ? `已关联 · ${binding.remote_account_name}`
                          : `${account.match_count} 场本地对局 · 开启后自动匹配或创建`}
                      </span>
                    </div>
                    <div className="hwapex-account-controls">
                      <label className="hwapex-primary-sync">
                        <Switch
                          size="small"
                          aria-label={`同步段位到 HWAPEX · ${name}`}
                          checked={binding?.sync_rank ?? false}
                          disabled={
                            busy === "hwapex_bind_account" ||
                            busy === "hwapex_update_binding"
                          }
                          onChange={(syncRank) => {
                            if (binding) {
                              void run("hwapex_update_binding", {
                                localAccountName: name,
                                syncRank,
                              });
                            } else if (syncRank) {
                              void run("hwapex_bind_account", {
                                localAccountName: name,
                                remoteAccountId: null,
                              });
                            }
                          }}
                        />
                        <span>同步段位到 HWAPEX</span>
                      </label>
                      {binding?.sync_rank && (
                        <>
                          <label>
                            <Switch
                              size="small"
                              aria-label={`设为主号 · ${name}`}
                              checked={binding.is_primary}
                              disabled={busy === "hwapex_update_binding"}
                              onChange={(isPrimary) =>
                                void run("hwapex_update_binding", {
                                  localAccountName: name,
                                  isPrimary,
                                })
                              }
                            />
                            <span>设为主号</span>
                          </label>
                          <label>
                            <Switch
                              size="small"
                              aria-label={`在排位榜公开 · ${name}`}
                              checked={binding.is_published}
                              disabled={busy === "hwapex_update_binding"}
                              onChange={(isPublished) =>
                                void run("hwapex_update_binding", {
                                  localAccountName: name,
                                  isPublished,
                                  ...(isPublished ? { isPrimary: true } : {}),
                                })
                              }
                            />
                            <span>在排位榜公开</span>
                          </label>
                        </>
                      )}
                      {remoteOptions.length > 0 && (
                        <Popover
                          trigger="click"
                          placement="bottomRight"
                          content={
                            <Select
                              aria-label={`选择已有游戏 ID · ${name}`}
                              placeholder="选择已有游戏 ID"
                              style={{ width: 240 }}
                              options={remoteOptions}
                              onChange={(remoteAccountId) =>
                                void run("hwapex_bind_account", {
                                  localAccountName: name,
                                  remoteAccountId,
                                })
                              }
                            />
                          }
                        >
                          <Button type="text" size="small">
                            关联到已有游戏 ID
                          </Button>
                        </Popover>
                      )}
                    </div>
                  </div>
                );
              })}
          </div>
        </Space>
      )}
    </Card>
  );
}
