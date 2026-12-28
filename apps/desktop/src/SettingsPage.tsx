import { Dispatch, SetStateAction, useEffect, useState } from "react";
import {
  Button,
  Card,
  Input,
  Select,
  Space,
  Switch,
  Tag,
  Typography,
  message,
} from "antd";
import { invoke } from "@tauri-apps/api/core";
import { isEnabled } from "@tauri-apps/plugin-autostart";
import { desktop } from "./data";
import {
  AspectMode,
  RECORDING_LOCK_MESSAGE,
  Preferences,
  persistAutoStartWatch,
  persistMinimizeToTray,
  readAutoStartWatch,
  readMinimizeToTray,
  setAutostartEnabled,
} from "./settings";
import { RELEASES_URL } from "./updater";
import HwapexSyncCard from "./HwapexSyncCard";
import type { AccountSummary } from "./data";

const aspectOptions: { value: AspectMode; label: string }[] = [
  { value: "auto", label: "自动检测（推荐）" },
  { value: "native", label: "原生 16:9" },
  { value: "stretch4x3", label: "4:3 拉伸" },
  { value: "stretch16x10", label: "16:10 拉伸" },
  { value: "native21x9", label: "21:9" },
];

export default function SettingsPage({
  settings,
  loaded,
  recorderActive = false,
  save,
  configure,
  version,
  checkUpdates,
  checkingUpdates,
  accounts = [],
  onVersionClick,
  openOnboarding,
}: {
  settings: Preferences;
  loaded: boolean;
  recorderActive?: boolean;
  save: (next: Preferences) => void;
  configure: Dispatch<SetStateAction<Preferences>>;
  version: string;
  checkUpdates: () => void;
  checkingUpdates: boolean;
  accounts?: AccountSummary[];
  onVersionClick: () => void;
  openOnboarding: () => void;
}) {
  const [autostart, setAutostart] = useState<boolean | null>(
    desktop ? null : false,
  );
  const [autostartLoaded, setAutostartLoaded] = useState(false);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [autoStartWatch, setAutoStartWatch] = useState(readAutoStartWatch);
  const [minimizeToTray, setMinimizeToTray] = useState(readMinimizeToTray);

  useEffect(() => {
    let live = true;
    if (!desktop) {
      setAutostartLoaded(true);
      return;
    }
    isEnabled()
      .then((enabled) => {
        if (live) setAutostart(enabled);
      })
      .catch((error) =>
        message.error(`读取开机自启动状态失败：${String(error)}`),
      )
      .finally(() => {
        if (live) setAutostartLoaded(true);
      });
    return () => {
      live = false;
    };
  }, []);

  async function toggleAutostart(enabled: boolean) {
    if (!desktop) {
      message.warning("开机自启动仅在桌面应用中可用");
      return;
    }
    setAutostartBusy(true);
    try {
      await setAutostartEnabled(enabled);
      setAutostart(enabled);
      message.success(enabled ? "已开启开机自启动" : "已关闭开机自启动");
    } catch (error) {
      message.error(`设置开机自启动失败：${String(error)}`);
    } finally {
      setAutostartBusy(false);
    }
  }

  function toggleAutoStartWatch(enabled: boolean) {
    try {
      persistAutoStartWatch(enabled);
      setAutoStartWatch(enabled);
    } catch (error) {
      message.error(`保存启动偏好失败：${String(error)}`);
    }
  }

  function toggleMinimizeToTray(enabled: boolean) {
    const apply = () => {
      persistMinimizeToTray(enabled);
      setMinimizeToTray(enabled);
    };
    if (desktop)
      invoke("set_minimize_to_tray", { enabled })
        .then(apply)
        .catch((error) => message.error(`保存托盘设置失败：${String(error)}`));
    else apply();
  }

  function toggleOverlay(enabled: boolean) {
    const apply = () =>
      configure((current) => ({ ...current, overlay_enabled: enabled }));
    if (desktop) {
      invoke("set_overlay_enabled", { enabled })
        .then(apply)
        .catch((error) => message.error(String(error)));
    } else {
      apply();
    }
  }

  async function hideHwapex() {
    await invoke("set_hwapex_unlocked", { unlocked: false });
    configure((current) => ({ ...current, hwapex_unlocked: false }));
  }

  return (
    <div className="settings-page">
      {settings.hwapex_unlocked && (
        <HwapexSyncCard accounts={accounts} onHide={hideHwapex} />
      )}
      <Card title="启动与后台行为">
        <div className="settings-list">
          <div className="settings-row">
            <div>
              <Typography.Text strong>开机自启动</Typography.Text>
              <Typography.Text
                type="secondary"
                className="settings-description"
              >
                登录 Windows 后自动启动 Apex Replay。
              </Typography.Text>
            </div>
            <Switch
              aria-label="开机自启动"
              checked={autostart ?? false}
              disabled={autostart === null}
              loading={autostartBusy || !autostartLoaded}
              onChange={(enabled) => void toggleAutostart(enabled)}
            />
          </div>
          <div className="settings-row">
            <div>
              <Typography.Text strong>启动后自动开启游戏监控</Typography.Text>
              <Typography.Text
                type="secondary"
                className="settings-description"
              >
                下次启动桌面应用时自动监控
                Apex；已有监控或录制任务时不会重复启动。
              </Typography.Text>
            </div>
            <Switch
              aria-label="启动后自动开启游戏监控"
              checked={autoStartWatch}
              onChange={toggleAutoStartWatch}
            />
          </div>
          <div className="settings-row">
            <div>
              <Typography.Text strong>
                关闭窗口时最小化到系统托盘
              </Typography.Text>
              <Typography.Text
                type="secondary"
                className="settings-description"
              >
                保持 Apex 监控在后台运行；可从托盘菜单恢复窗口或彻底退出。
              </Typography.Text>
            </div>
            <Switch
              aria-label="关闭窗口时最小化到系统托盘"
              checked={minimizeToTray}
              onChange={toggleMinimizeToTray}
            />
          </div>
        </div>
      </Card>

      <Card title="录制与画面设置">
        <Space direction="vertical" size="large" className="settings-section">
          {recorderActive && (
            <Typography.Text type="warning">
              {RECORDING_LOCK_MESSAGE}
            </Typography.Text>
          )}
          <div>
            <Typography.Text strong>录像输出目录</Typography.Text>
            <Space.Compact block className="settings-directory">
              <Input
                aria-label="录像输出目录"
                disabled={!loaded || recorderActive}
                placeholder="默认应用录制目录"
                value={settings.output_dir}
                onChange={(event) =>
                  configure((current) => ({
                    ...current,
                    output_dir: event.target.value,
                  }))
                }
                onBlur={() =>
                  save({ ...settings, output_dir: settings.output_dir.trim() })
                }
              />
              <Button
                disabled={!desktop || !loaded || recorderActive}
                onClick={() =>
                  invoke<string | null>("pick_folder", {
                    initialDir: settings.output_dir,
                  })
                    .then((path) => {
                      if (path) save({ ...settings, output_dir: path });
                    })
                    .catch((error) => message.error(String(error)))
                }
              >
                选择目录
              </Button>
              <Button
                disabled={!desktop || !loaded}
                onClick={() =>
                  invoke("open_folder", { path: settings.output_dir }).catch(
                    (error) => message.error(String(error)),
                  )
                }
              >
                打开目录
              </Button>
            </Space.Compact>
          </div>
          <div className="settings-row">
            <div>
              <Typography.Text strong>画面比例 / 拉伸屏模式</Typography.Text>
              <Typography.Text
                type="secondary"
                className="settings-description"
              >
                实时录制与监控使用同一画面识别配置。
              </Typography.Text>
            </div>
            <Select
              aria-label="设置画面比例 / 拉伸屏模式"
              className="settings-aspect"
              disabled={!loaded || recorderActive}
              value={settings.aspect_mode}
              onChange={(aspect_mode) => save({ ...settings, aspect_mode })}
              options={aspectOptions}
            />
          </div>
          <div className="settings-row">
            <div>
              <Typography.Text strong>混入麦克风</Typography.Text>
              <Typography.Text
                type="secondary"
                className="settings-description"
              >
                保存为默认设置，重启后仍生效。开启后，麦克风与游戏声音会混入同一条音轨。
              </Typography.Text>
            </div>
            <Switch
              aria-label="设置混入麦克风"
              disabled={!loaded || recorderActive}
              checked={settings.microphone ?? false}
              onChange={(microphone) => save({ ...settings, microphone })}
            />
          </div>
          <div className="settings-row">
            <div>
              <Typography.Text strong>
                桌面悬浮提示（零注入穿透）
              </Typography.Text>
              <Typography.Text
                type="secondary"
                className="settings-description"
              >
                在桌面显示录制和战绩提示，不读取游戏内存，也不拦截鼠标操作。
              </Typography.Text>
            </div>
            <Switch
              aria-label="设置桌面悬浮提示"
              disabled={!loaded}
              checked={settings.overlay_enabled}
              onChange={toggleOverlay}
            />
          </div>
        </Space>
      </Card>

      <Card title="版本与在线更新">
        <div className="settings-row">
          <Space wrap>
            <Tag color="cyan" onClick={onVersionClick}>
              当前版本 v{version}
            </Tag>
            <Typography.Text type="secondary">
              从 GitHub Releases 获取签名更新。
            </Typography.Text>
          </Space>
          <Space wrap>
            <Button loading={checkingUpdates} onClick={checkUpdates}>
              检查更新
            </Button>
            <Button href={RELEASES_URL} target="_blank" rel="noreferrer">
              GitHub Releases
            </Button>
          </Space>
        </div>
      </Card>

      <Card size="small" className="settings-onboarding">
        <div className="settings-row">
          <div>
            <Typography.Text strong>首次启动引导</Typography.Text>
            <Typography.Text type="secondary" className="settings-description">
              复查游戏内设置，或重新配置存档目录与后台行为。
            </Typography.Text>
          </div>
          <Button type="text" disabled={!loaded} onClick={openOnboarding}>
            重新查看新手引导
          </Button>
        </div>
      </Card>
    </div>
  );
}
