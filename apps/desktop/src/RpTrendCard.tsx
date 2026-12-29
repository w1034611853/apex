import { useEffect, useMemo, useState } from "react";
import { Button, Card, InputNumber, Modal, Select, Typography } from "antd";
import type { Row } from "./data";
import { RpTrendChart } from "./RpTrendChart";
import {
  buildRpTrend,
  loadInitialRp,
  rankForRp,
  rankTiers,
  saveInitialRp,
  type LobbyRpAnchor,
} from "./rpTrend";

const number = new Intl.NumberFormat("zh-CN");
const signed = (value: number) =>
  `${value > 0 ? "+" : ""}${number.format(value)}`;

export function RpTrendCard({
  rows,
  accountKey,
  lobbyAnchor,
}: {
  rows: Row[];
  accountKey: string;
  lobbyAnchor?: LobbyRpAnchor | null;
}) {
  const [initialRp, setInitialRp] = useState(() => loadInitialRp(accountKey));
  const [editorOpen, setEditorOpen] = useState(false);
  const [draft, setDraft] = useState<number | null>(null);
  const trend = useMemo(
    () => buildRpTrend(rows, initialRp, lobbyAnchor),
    [rows, initialRp, lobbyAnchor],
  );
  const absolute = trend.mode !== "relative";
  const initialTier = absolute
    ? rankForRp(
        trend.initialRp,
        trend.points[0]?.row?.stats?.rank_tier,
        trend.points[0]?.rankTableVersion,
      )
    : null;
  const currentTier = absolute
    ? rankForRp(
        trend.currentRp,
        trend.points.at(-1)?.lobby
          ? lobbyAnchor?.rankTier
          : trend.points.at(-1)?.row?.stats?.rank_tier,
        trend.points.at(-1)?.rankTableVersion,
      )
    : null;

  useEffect(() => {
    setInitialRp(loadInitialRp(accountKey));
    setEditorOpen(false);
  }, [accountKey]);

  function openEditor() {
    setDraft(initialRp);
    setEditorOpen(true);
  }
  function save() {
    if (draft == null) return;
    saveInitialRp(accountKey, draft);
    setInitialRp(draft);
    setEditorOpen(false);
  }

  return (
    <>
      <Card
        className="rp-trend-card"
        title={
          <div className="rp-trend-card-title">
            <div className="rp-trend-title-line">
              <span className="rp-trend-name">RP 趋势</span>
              <span className="rp-trend-route">
                <span>
                  初始 {number.format(trend.initialRp)} RP
                  {initialTier && (
                    <em style={{ color: initialTier.color }}>
                      （{initialTier.name}）
                    </em>
                  )}
                </span>
                <span className="rp-trend-arrow">→</span>
                <span>
                  {absolute
                    ? (trend.points.at(-1)?.matchNumber ?? 0) < rows.length
                      ? "最近已知"
                      : "当前"
                    : "相对变化"}{" "}
                  {number.format(trend.currentRp)} RP
                  {currentTier && (
                    <em style={{ color: currentTier.color }}>
                      （{currentTier.name}）
                    </em>
                  )}
                </span>
                <span
                  className="rp-trend-net"
                  style={{
                    color: trend.netChange >= 0 ? "#65dfbc" : "#ff6868",
                  }}
                >
                  净变化 {signed(trend.netChange)}
                </span>
              </span>
            </div>
            <Typography.Text className="rp-trend-subtitle" type="secondary">
              仅统计排位赛对局 · {trend.points.at(-1)?.lobby
                ? "已接入大厅实时总 RP 锚点，并结合每场排位分变化推导"
                : trend.mode === "relative"
                  ? "暂未检测到总 RP，点击右上角可设初始段位分"
                  : trend.mode === "detected"
                    ? "已按识别到的总 RP 校准，并结合每场排位分变化推导"
                    : "使用手动初始分 · 已按当前账号保存"}
            </Typography.Text>
          </div>
        }
        extra={
          !trend.hasTotalRp && (
            <Button size="small" onClick={openEditor}>
              {initialRp == null ? "设初始分" : "修改初始分"}
            </Button>
          )
        }
      >
        <RpTrendChart trend={trend} />
      </Card>
      <Modal
        title="设初始段位分"
        open={editorOpen}
        onOk={save}
        onCancel={() => setEditorOpen(false)}
        okText="保存初始分"
        cancelText="取消"
        okButtonProps={{ disabled: draft == null }}
        destroyOnHidden
      >
        <div className="initial-rp-editor">
          <label htmlFor="initial-rp-input">初始 RP</label>
          <InputNumber
            id="initial-rp-input"
            min={0}
            max={999999}
            precision={0}
            value={draft}
            placeholder="直接输入初始 RP"
            onChange={setDraft}
            onPressEnter={save}
          />
          <Select<number>
            allowClear
            value={
              rankTiers.some((tier) => tier.rp === draft) ? draft : undefined
            }
            placeholder="或快捷选择 Apex 段位"
            options={rankTiers.map((tier) => ({
              value: tier.rp,
              label: `${tier.name} · ${number.format(tier.rp)} RP`,
            }))}
            onChange={(value) => setDraft(value ?? null)}
          />
          <Typography.Text type="secondary">
            仅用于未识别到总 RP 的历史记录，并按当前账号保存。
          </Typography.Text>
        </div>
      </Modal>
    </>
  );
}
