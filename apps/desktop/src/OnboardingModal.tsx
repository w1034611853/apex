import { useEffect, useState } from "react";
import {
  Button,
  Card,
  Descriptions,
  Divider,
  Input,
  Modal,
  Space,
  Steps,
  Switch,
  Tag,
  Typography,
  message,
} from "antd";
import { invoke } from "@tauri-apps/api/core";
import { isEnabled } from "@tauri-apps/plugin-autostart";
import {
  Crosshair,
  Mic,
  Monitor,
  Navigation,
  ShieldCheck,
  UserRound,
} from "lucide-react";
import { desktop } from "./data";
import {
  Preferences,
  RECORDING_LOCK_MESSAGE,
  saveRecordingPreferences,
  AUTO_START_WATCH_KEY,
  MINIMIZE_TO_TRAY_KEY,
  persistAutoStartWatch,
  persistMinimizeToTray,
  readAutoStartWatch,
  readMinimizeToTray,
  setAutostartEnabled,
} from "./settings";

export type OnboardingConfiguration = {
  settings: Preferences;
  autoStartWatch: boolean;
  minimizeToTray: boolean;
  autostart: boolean | null;
  recorderActive: boolean;
};

async function saveConfiguration(configuration: OnboardingConfiguration) {
  const next = {
    ...configuration.settings,
    minimize_to_tray: configuration.minimizeToTray,
    onboarding_completed: true,
  };
  const operations: [string, () => Promise<unknown>][] = desktop
    ? [
        [
          "保存录像与识别设置",
          async () => {
            if (!configuration.recorderActive)
              await saveRecordingPreferences(next);
          },
        ],
        [
          "保存局内悬浮窗设置",
          () =>
            invoke("set_overlay_enabled", { enabled: next.overlay_enabled }),
        ],
        [
          "保存托盘行为",
          () =>
            invoke("set_minimize_to_tray", {
              enabled: configuration.minimizeToTray,
            }),
        ],
        [
          "同步开机自启动",
          async () => {
            if (configuration.autostart !== null)
              await setAutostartEnabled(configuration.autostart);
          },
        ],
      ]
    : [];
  for (const [label, operation] of operations) {
    try {
      await operation();
    } catch (error) {
      throw new Error(`${label}失败：${String(error)}`);
    }
  }
  const previous = [AUTO_START_WATCH_KEY, MINIMIZE_TO_TRAY_KEY].map(
    (key) => [key, localStorage.getItem(key)] as const,
  );
  try {
    persistMinimizeToTray(configuration.minimizeToTray);
    persistAutoStartWatch(configuration.autoStartWatch);
    if (desktop) await invoke("set_onboarding_completed", { completed: true });
  } catch (error) {
    for (const [key, value] of previous) {
      if (value === null) localStorage.removeItem(key);
      else localStorage.setItem(key, value);
    }
    throw new Error("保存启动偏好或标记新手引导完成失败：" + String(error));
  }
  return next;
}

function PreferenceToggle({
  label,
  description,
  checked,
  onChange,
  loading = false,
  disabled = false,
}: {
  label: string;
  description: string;
  checked: boolean;
  onChange: (enabled: boolean) => void;
  loading?: boolean;
  disabled?: boolean;
}) {
  return (
    <div className="onboarding-preference">
      <div>
        <Typography.Text strong>{label}</Typography.Text>
        <Typography.Text type="secondary">{description}</Typography.Text>
      </div>
      <Switch
        aria-label={label}
        checked={checked}
        loading={loading}
        disabled={disabled}
        onChange={onChange}
      />
    </div>
  );
}

const gameChecks = [
  {
    icon: Navigation,
    title: "关闭「小地图旋转」",
    description: "保持正北朝上，确保小地图走位定位与热力图准确。",
    tag: "轨迹必备",
  },
  {
    icon: Monitor,
    title: "显示模式选择「无边框窗口」",
    description: "切屏不断录，并支持局内点击穿透悬浮窗。",
    tag: "推荐",
  },
  {
    icon: UserRound,
    title: "关闭「匿名模式 / 主播模式」",
    description: "避免昵称变成随机占位名，让个人账号自动归类。",
    tag: "账号识别",
  },
];

export default function OnboardingModal({
  open,
  recorderActive = false,
  settings,
  onSaved,
  onReload,
  onClose,
}: {
  open: boolean;
  recorderActive?: boolean;
  settings: Preferences;
  onSaved: (settings: Preferences) => void;
  onReload?: (settings: Preferences) => void;
  onClose: () => void;
}) {
  const [step, setStep] = useState(0);
  const [draft, setDraft] = useState(settings);
  const [autoStartWatch, setAutoStartWatch] = useState(true);
  const [minimizeToTray, setMinimizeToTray] = useState(true);
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [autostartLoaded, setAutostartLoaded] = useState(!desktop);
  const [busy, setBusy] = useState(false);
  const [picking, setPicking] = useState(false);
  const [saveFailed, setSaveFailed] = useState(false);

  useEffect(() => {
    if (!open) return;
    setStep(0);
    setSaveFailed(false);
    setDraft({ ...settings });
    setAutoStartWatch(
      !settings.onboarding_completed &&
        localStorage.getItem(AUTO_START_WATCH_KEY) === null
        ? true
        : readAutoStartWatch(),
    );
    setMinimizeToTray(readMinimizeToTray());
    setAutostart(null);
    setAutostartLoaded(!desktop);
    if (!desktop) return;
    let live = true;
    isEnabled()
      .then((enabled) => {
        if (live) setAutostart(enabled);
      })
      .catch((error) => {
        message.error(`读取开机自启动状态失败：${String(error)}`);
      })
      .finally(() => {
        if (live) setAutostartLoaded(true);
      });
    return () => {
      live = false;
    };
  }, [open]);

  // Monitoring can also start from the tray while the wizard is open.
  useEffect(() => {
    if (open && recorderActive)
      setDraft((current) => ({
        ...current,
        microphone: settings.microphone,
        output_dir: settings.output_dir,
      }));
  }, [open, recorderActive, settings.microphone, settings.output_dir]);

  async function pickDirectory() {
    setPicking(true);
    try {
      const path = await invoke<string | null>("pick_folder", {
        initialDir: draft.output_dir,
      });
      if (path) setDraft((current) => ({ ...current, output_dir: path }));
    } catch (error) {
      message.error(`选择录像存档目录失败：${String(error)}`);
    } finally {
      setPicking(false);
    }
  }

  async function finish(startWatch: boolean) {
    setBusy(true);
    try {
      const next = await saveConfiguration({
        recorderActive,
        settings: recorderActive
          ? { ...settings, overlay_enabled: draft.overlay_enabled }
          : draft,
        autoStartWatch,
        minimizeToTray,
        autostart,
      });
      onSaved(next);
      if (startWatch && desktop) {
        try {
          const status = await invoke<{ state: string; auto: boolean }>(
            "get_recorder_status",
            { passive: true },
          );
          if (status?.state === "idle")
            await invoke("start_auto_watch", { settings: next });
          else if (!status?.auto)
            throw new Error("已有录制任务或暂时无法读取监控状态");
        } catch (error) {
          message.error(`配置已保存，但开启游戏监控失败：${String(error)}`);
          return;
        }
      }
      message.success(
        startWatch ? "配置已保存，游戏监控已开启" : "引导配置已保存",
      );
      onClose();
    } catch (error) {
      setSaveFailed(true);
      message.error(String(error));
      if (desktop) {
        setAutostart(await isEnabled().catch(() => null));
        try {
          const saved = await invoke<Preferences>("get_preferences");
          if (!saved) throw new Error("未读取到已保存的偏好");
          setDraft(saved);
          onReload?.(saved);
          setAutoStartWatch(readAutoStartWatch());
          setMinimizeToTray(saved.minimize_to_tray ?? readMinimizeToTray());
        } catch {
          message.error("无法读取已保存的偏好，跳过时将重新读取。");
        }
      }
    } finally {
      setBusy(false);
    }
  }

  async function skip() {
    setBusy(true);
    try {
      // A previous attempt can have committed recording preferences before
      // another operation failed. Never publish the initial props over them.
      const saved =
        desktop && saveFailed
          ? await invoke<Preferences>("get_preferences")
          : settings;
      if (desktop) {
        if (saveFailed && saved.minimize_to_tray != null)
          persistMinimizeToTray(saved.minimize_to_tray);
        await invoke("set_onboarding_completed", { completed: true });
      }
      onSaved({ ...saved, onboarding_completed: true });
      onClose();
    } catch (error) {
      message.error(`跳过引导失败：${String(error)}`);
    } finally {
      setBusy(false);
    }
  }

  const enabled = (value: boolean) => (
    <Tag color={value ? "red" : "default"}>{value ? "开启" : "关闭"}</Tag>
  );

  return (
    <Modal
      className="onboarding-modal"
      open={open}
      width={760}
      centered
      closable={false}
      keyboard={false}
      maskClosable={false}
      title={
        <div className="onboarding-heading">
          <div>
            <Typography.Text className="onboarding-eyebrow">
              首次启动 · 约 1 分钟
            </Typography.Text>
            <Typography.Title level={3}>准备好记录每一次对局</Typography.Title>
          </div>
          <Tag icon={<ShieldCheck size={13} />} color="red">
            100% 本地分析
          </Tag>
        </div>
      }
      footer={
        <div className="onboarding-footer">
          <Button type="text" disabled={busy} onClick={() => void skip()}>
            跳过引导
          </Button>
          <Space>
            {step > 0 && (
              <Button disabled={busy} onClick={() => setStep(step - 1)}>
                上一步
              </Button>
            )}
            {step < 2 ? (
              <Button type="primary" onClick={() => setStep(step + 1)}>
                下一步
              </Button>
            ) : (
              <>
                <Button
                  disabled={busy || !autostartLoaded}
                  onClick={() => void finish(false)}
                >
                  仅保存配置
                </Button>
                <Button
                  type="primary"
                  loading={busy}
                  disabled={!autostartLoaded || recorderActive}
                  onClick={() => void finish(true)}
                >
                  完成并立即开启监控
                </Button>
              </>
            )}
          </Space>
        </div>
      }
    >
      <Steps
        className="onboarding-steps"
        current={step}
        size="small"
        items={[
          { title: "游戏内设置" },
          { title: "存档与后台" },
          { title: "确认并启用" },
        ]}
      />
      <div className="onboarding-content">
        {recorderActive && step > 0 && (
          <Typography.Paragraph type="warning">
            {RECORDING_LOCK_MESSAGE}
          </Typography.Paragraph>
        )}
        {saveFailed && (
          <Typography.Paragraph type="warning">
            部分设置可能已保存，跳过时会按实际保存结果更新。
          </Typography.Paragraph>
        )}
        {step === 0 && (
          <>
            <Typography.Paragraph className="onboarding-intro">
              请在 Apex 的游戏设置中核对以下三项，它们直接影响识别准确率。
            </Typography.Paragraph>
            <div className="onboarding-checks">
              {gameChecks.map(({ icon: Icon, title, description, tag }) => (
                <Card
                  key={title}
                  size="small"
                  className="onboarding-check-card"
                >
                  <div className="onboarding-check-icon">
                    <Icon size={20} />
                  </div>
                  <div className="onboarding-check-copy">
                    <Space size={8} wrap>
                      <Typography.Text strong>{title}</Typography.Text>
                      <Tag>{tag}</Tag>
                    </Space>
                    <Typography.Text type="secondary">
                      {description}
                    </Typography.Text>
                  </div>
                </Card>
              ))}
            </div>
            <div className="onboarding-assurance">
              <Crosshair size={18} />
              <Typography.Text type="secondary">
                已自动适配 720p / 1080p / 2K 及 16:9・16:10・4:3 拉伸屏。100%
                本地纯视觉分析，零游戏注入。
              </Typography.Text>
            </div>
          </>
        )}
        {step === 1 && (
          <>
            <div className="onboarding-directory">
              <Typography.Text strong>视频存档目录</Typography.Text>
              <Space.Compact block>
                <Input
                  aria-label="新手引导视频存档目录"
                  readOnly
                  placeholder="默认应用录制目录"
                  value={draft.output_dir}
                />
                <Button
                  loading={picking}
                  disabled={!desktop || recorderActive}
                  onClick={() => void pickDirectory()}
                >
                  选择目录
                </Button>
              </Space.Compact>
            </div>
            <div className="onboarding-preferences">
              <PreferenceToggle
                label="启动软件自动开启监控"
                description="打开 Apex Replay 后立即等待对局，无需手动点击。"
                checked={autoStartWatch}
                onChange={setAutoStartWatch}
              />
              <PreferenceToggle
                label="开机自启"
                description="登录系统后自动启动 Apex Replay。"
                checked={autostart ?? false}
                disabled={autostart === null}
                loading={!autostartLoaded}
                onChange={setAutostart}
              />
              <PreferenceToggle
                label="关闭窗口最小化到托盘"
                description="关闭主窗口后继续在后台监控，可从托盘彻底退出。"
                checked={minimizeToTray}
                onChange={setMinimizeToTray}
              />
            </div>
            <Divider plain>局内与声音（可选）</Divider>
            <div className="onboarding-preferences onboarding-optional">
              <PreferenceToggle
                label="局内实时悬浮窗"
                description="显示录制与战绩提示，不读取游戏内存，不拦截鼠标。"
                checked={draft.overlay_enabled}
                onChange={(overlay_enabled) =>
                  setDraft((current) => ({ ...current, overlay_enabled }))
                }
              />
              <PreferenceToggle
                label="录制麦克风"
                description="保存为默认设置，重启后仍生效。开启后将麦克风与游戏声音混音。"
                disabled={recorderActive}
                checked={draft.microphone ?? false}
                onChange={(microphone) =>
                  setDraft((current) => ({ ...current, microphone }))
                }
              />
            </div>
          </>
        )}
        {step === 2 && (
          <>
            <Typography.Paragraph className="onboarding-intro">
              配置已就绪。开启监控后，检测到 Apex 对局就会自动录制与分析。
            </Typography.Paragraph>
            <Descriptions
              className="onboarding-summary"
              bordered
              column={1}
              size="small"
              items={[
                {
                  key: "directory",
                  label: "视频存档目录",
                  children: draft.output_dir || "默认应用录制目录",
                },
                {
                  key: "autostart",
                  label: "开机自启",
                  children:
                    autostart === null ? "保持原设置" : enabled(autostart),
                },
                {
                  key: "watch",
                  label: "启动自动监控",
                  children: enabled(autoStartWatch),
                },
                {
                  key: "tray",
                  label: "托盘常驻",
                  children: enabled(minimizeToTray),
                },
                {
                  key: "overlay",
                  label: "局内实时悬浮窗",
                  children: enabled(draft.overlay_enabled),
                },
                {
                  key: "microphone",
                  label: "录制麦克风",
                  children: enabled(draft.microphone ?? false),
                },
              ]}
            />
            <div className="onboarding-assurance">
              <ShieldCheck size={18} />
              <Typography.Text type="secondary">
                所有录像与对局数据仅保存在本机，可随时在设置中修改。
              </Typography.Text>
            </div>
          </>
        )}
      </div>
    </Modal>
  );
}
