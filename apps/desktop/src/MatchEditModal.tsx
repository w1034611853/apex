import { useEffect, useRef, useState } from "react";
import {
  Alert,
  Button,
  Checkbox,
  Col,
  Form,
  Input,
  InputNumber,
  Modal,
  Popconfirm,
  Row as GridRow,
  Typography,
  message,
} from "antd";
import {
  gameModeLabel,
  deleteMatch,
  getMatchSnapshot,
  MatchDetails,
  Row,
  dirtyMatchDetails,
  matchDetailsForRow,
  updateMatchDetails,
} from "./data";

export default function MatchEditModal({
  match,
  open,
  onClose,
  onSaved,
}: {
  match: Row | null;
  open: boolean;
  onClose: () => void;
  onSaved: (accountName: string) => void | Promise<void>;
}) {
  const [form] = Form.useForm<MatchDetails>();
  const [snapshot, setSnapshot] = useState<string | null>(null);
  const baseline = useRef<MatchDetails | null>(null);
  const [saving, setSaving] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteVideo, setDeleteVideo] = useState(false);

  useEffect(() => {
    let live = true;
    setSnapshot(null);
    setDeleteVideo(
      match?.game.capture !== "import" && !match?.game.shared_video,
    );
    if (open && match?.game.review_snapshot_path)
      getMatchSnapshot(match.game.id)
        .then((data) => {
          if (live) setSnapshot(data);
        })
        .catch((error) => message.error(`读取结算快照失败：${String(error)}`));
    return () => {
      live = false;
    };
  }, [
    open,
    match?.game.capture,
    match?.game.shared_video,
    match?.game.id,
    match?.game.review_snapshot_path,
  ]);

  useEffect(() => {
    if (!open || !match) return;
    const base = matchDetailsForRow(match);
    baseline.current = base;
    form.setFieldsValue({ ...base, rank_tier: base.rank_tier ?? "" });
  }, [open, match?.game.id]);

  if (!match) return null;
  const stats = match.stats;

  async function save(values: MatchDetails) {
    if (!match) return;
    setSaving(true);
    try {
      const base = baseline.current ?? matchDetailsForRow(match);
      const patch = dirtyMatchDetails(base, {
        ...values,
        rank_tier: values.rank_tier ?? "",
      });
      if (!(await updateMatchDetails(match.game.id, patch)))
        throw new Error("未找到对局");
      await onSaved(patch.account_name ?? base.account_name);
      message.success("对局数据已更新，本次修改字段已人工锁定");
      onClose();
    } catch (error) {
      const reason = String(error);
      if (reason.includes("总 RP") || reason.includes("RP 变化")) {
        form.setFields([
          {
            name: reason.includes("总 RP") ? "rank_points" : "rp_delta",
            errors: [reason],
          },
        ]);
      } else message.error(`保存对局失败：${reason}`);
    } finally {
      setSaving(false);
    }
  }

  async function remove() {
    if (!match) return;
    setDeleting(true);
    try {
      const result = await deleteMatch(
        match.game.id,
        deleteVideo && !match.game.shared_video,
      );
      if (!result || result === "missing") throw new Error("未找到对局");
      await onSaved(match.game.account_name);
      if (result === "cleanup_failed" || result === "protected")
        message.warning(
          "记录已删、文件未删：" +
            (result === "protected" ? "共享录像或归属不明" : "文件清理失败"),
        );
      else message.success("对局已删除");
      onClose();
    } catch (error) {
      message.error(`删除对局失败：${String(error)}`);
    } finally {
      setDeleting(false);
    }
  }

  return (
    <Modal
      title="编辑 / 核对对局"
      open={open}
      onCancel={onClose}
      width={900}
      footer={
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 16,
          }}
        >
          <Popconfirm
            title="确认删除该对局？"
            description={
              <div>
                <div style={{ marginBottom: 8 }}>对局数据删除后无法恢复。</div>
                {match.game.shared_video && <div>多局共用原片，仅删除记录</div>}
                {match.game.capture === "import" && (
                  <div>{match.game.video_path}</div>
                )}
                <Checkbox
                  checked={deleteVideo}
                  disabled={deleting || match.game.shared_video}
                  onChange={(event) => setDeleteVideo(event.target.checked)}
                >
                  同时删除本地录像文件
                </Checkbox>
              </div>
            }
            okText="确认删除"
            cancelText="取消"
            okButtonProps={{ danger: true, loading: deleting }}
            onConfirm={remove}
          >
            <Button danger disabled={saving || deleting}>
              删除该对局
            </Button>
          </Popconfirm>
          <div>
            <Button onClick={onClose} disabled={deleting}>
              取消
            </Button>
            <Button
              type="primary"
              loading={saving}
              disabled={deleting}
              onClick={() => form.submit()}
            >
              保存并确认
            </Button>
          </div>
        </div>
      }
      destroyOnClose
    >
      <Typography.Paragraph>
        {gameModeLabel(match)} · {match.game.needs_review ? "待核对" : "已记录"}
      </Typography.Paragraph>
      {match.squad_members?.map((member, slot) => (
        <Typography.Paragraph key={slot}>
          {member.is_local ? "本人" : "队友"} · {member.player_name || "未识别"} · {member.legend || "未知传奇"}
          {" · "}{member.kills ?? "—"} 杀 / {member.assists ?? "—"} 助 / {member.knocks ?? "—"} 击倒 / {member.damage ?? "—"} 伤害 / {member.survival_time_s ?? "—"} 秒
        </Typography.Paragraph>
      ))}
      {match.game.review_note && (
        <Alert
          type="warning"
          showIcon
          message={match.game.review_note}
          style={{ marginBottom: 16 }}
        />
      )}
      <Alert
        type="info"
        showIcon
        message={`RP 来源：${match.game.rp_source === "ranked_top_unverified" ? "排位页顶部读数（未核实）" : match.game.rp_source || "未知"}`}
        description="保存后，本次编辑字段会由人工锁定，晚到识别与大厅回填不会覆盖。"
        style={{ marginBottom: 16 }}
      />
      {snapshot && (
        <div style={{ marginBottom: 20, textAlign: "center" }}>
          <Typography.Text type="secondary">结算快照</Typography.Text>
          <img
            src={snapshot}
            alt="对局结算快照"
            style={{
              display: "block",
              width: "100%",
              maxHeight: 360,
              objectFit: "contain",
              marginTop: 8,
              background: "#0c0e13",
            }}
          />
        </div>
      )}
      <Form<MatchDetails>
        form={form}
        layout="vertical"
        onFinish={save}
        initialValues={{
          map_name: match.game.map_name,
          legend: match.game.legend,
          placement: stats?.placement ?? null,
          kills: stats?.kills ?? null,
          assists: stats?.assists ?? null,
          knocks: stats?.knocks ?? null,
          damage: stats?.damage ?? null,
          rank_tier: stats?.rank_tier ?? "",
          rank_points: stats?.rank_points ?? null,
          rp_delta: stats?.rp_delta ?? null,
          account_name: match.game.account_name,
        }}
      >
        <GridRow gutter={16}>
          <Col span={12}>
            <Form.Item
              name="map_name"
              label="地图"
              rules={[{ required: true }]}
            >
              <Input />
            </Form.Item>
          </Col>
          <Col span={12}>
            <Form.Item name="legend" label="传奇" rules={[{ required: true }]}>
              <Input />
            </Form.Item>
          </Col>
          {[
            ["placement", "排名", 1, 60],
            ["kills", "击杀", 0, 60],
            ["assists", "助攻", 0, 60],
            ["knocks", "击倒", 0, 60],
            ["damage", "伤害", 0, 30000],
            ["rank_points", "总 RP", 0, 999999],
            ["rp_delta", "RP 变化", -1000, 1000],
          ].map(([name, label, min, max]) => (
            <Col span={8} key={String(name)}>
              <Form.Item
                name={name as keyof MatchDetails}
                label={String(label)}
              >
                <InputNumber
                  aria-label={String(label)}
                  min={Number(min)}
                  max={Number(max)}
                  precision={0}
                  style={{ width: "100%" }}
                />
              </Form.Item>
            </Col>
          ))}
          <Col span={12}>
            <Form.Item name="rank_tier" label="段位">
              <Input allowClear placeholder="例如 Platinum II / 铂金 II" />
            </Form.Item>
          </Col>
          <Col span={12}>
            <Form.Item name="account_name" label="账号名称">
              <Input allowClear />
            </Form.Item>
          </Col>
        </GridRow>
      </Form>
    </Modal>
  );
}
