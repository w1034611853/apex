import { Actor, Review, trackSegments } from "./data";
import { normalizeRingZones } from "./ringAnalysis";

export const SHARE_CARD_WIDTH = 1200;
export const SHARE_CARD_HEIGHT = 720;
export const SHARE_CARD_PIXEL_SCALE = 2;

const palette = {
  background: "#090d14",
  panel: "#101722",
  panelRaised: "#151e2a",
  border: "#293747",
  text: "#f3f7fb",
  muted: "#8b9bad",
  cyan: "#55d9ef",
  amber: "#f2b84b",
  violet: "#ae83f7",
  red: "#e14b50",
  gold: "#f5c968",
  silver: "#b9c8d8",
  green: "#63dcb9",
};

export type ShareCardOptions = {
  hideAccount: boolean;
  includeTeammates: boolean;
  mapDataUrl?: string;
  pixelScale?: number;
};

export function formatMatchDuration(seconds: number) {
  const value = Math.max(0, Math.round(seconds));
  const hours = Math.floor(value / 3600);
  const minutes = Math.floor((value % 3600) / 60);
  const rest = value % 60;
  return hours
    ? `${hours}:${String(minutes).padStart(2, "0")}:${String(rest).padStart(2, "0")}`
    : `${String(minutes).padStart(2, "0")}:${String(rest).padStart(2, "0")}`;
}

export function shareCardLayout(review: Review, hideAccount = false) {
  const stats = review.stats;
  const placement = stats?.placement;
  const knocks = review.combat_events.filter((event) =>
    ["knock", "assist_knock"].includes(event.kind),
  ).length;
  const survival =
    stats?.survival_secs ??
    ((review.game.ended_at ?? review.game.started_at) -
      review.game.started_at) /
      1000;
  const rp = stats?.rp_delta;
  return {
    title: "APEX REPLAY",
    subtitle: "TACTICAL MATCH RECORD",
    match: `${review.game.map_name || "未知地图"} / ${review.game.legend || "未知传奇"}`,
    date: new Date(review.game.started_at).toLocaleString("zh-CN", {
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    }),
    placement: placement ? `#${placement}` : "#—",
    placementLabel:
      placement === 1
        ? "冠军"
        : placement != null && placement <= 5
          ? "TOP 5"
          : "PLACEMENT",
    placementTone:
      placement === 1
        ? "gold"
        : placement != null && placement <= 5
          ? "silver"
          : "default",
    rankTier: stats?.rank_tier || "未记录段位",
    rp: rp == null ? "RP —" : `${rp > 0 ? "+" : ""}${rp} RP`,
    rpTone: rp == null ? "muted" : rp >= 0 ? "positive" : "negative",
    account: hideAccount
      ? "账号已隐藏"
      : review.game.account_name.trim() || "未归类账号",
    stats: [
      { label: "击杀", value: stats?.kills ?? "—" },
      { label: "助攻", value: stats?.assists ?? "—" },
      { label: "击倒", value: knocks },
      { label: "伤害", value: stats?.damage ?? "—" },
      { label: "存活 / 录像时长", value: formatMatchDuration(survival) },
    ],
  };
}

function roundedRect(
  context: CanvasRenderingContext2D,
  x: number,
  y: number,
  width: number,
  height: number,
  radius: number,
) {
  context.beginPath();
  context.moveTo(x + radius, y);
  context.lineTo(x + width - radius, y);
  context.quadraticCurveTo(x + width, y, x + width, y + radius);
  context.lineTo(x + width, y + height - radius);
  context.quadraticCurveTo(
    x + width,
    y + height,
    x + width - radius,
    y + height,
  );
  context.lineTo(x + radius, y + height);
  context.quadraticCurveTo(x, y + height, x, y + height - radius);
  context.lineTo(x, y + radius);
  context.quadraticCurveTo(x, y, x + radius, y);
  context.closePath();
}

function text(
  context: CanvasRenderingContext2D,
  value: string | number,
  x: number,
  y: number,
  size: number,
  color = palette.text,
  weight = 500,
  align: CanvasTextAlign = "left",
) {
  context.fillStyle = color;
  context.font = `${weight} ${size}px "Chakra Petch", "Microsoft YaHei", sans-serif`;
  context.textAlign = align;
  context.textBaseline = "alphabetic";
  context.fillText(String(value), x, y);
}

function line(
  context: CanvasRenderingContext2D,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  color: string,
  width = 1,
) {
  context.strokeStyle = color;
  context.lineWidth = width;
  context.beginPath();
  context.moveTo(x1, y1);
  context.lineTo(x2, y2);
  context.stroke();
}

const actorStyles: Record<Actor, { color: string; dash: number[] }> = {
  self: { color: palette.cyan, dash: [] },
  teammate_1: { color: palette.amber, dash: [8, 6] },
  teammate_2: { color: palette.violet, dash: [8, 6] },
};

function drawMap(
  context: CanvasRenderingContext2D,
  review: Review,
  image: HTMLImageElement | null,
  includeTeammates: boolean,
) {
  const x = 36;
  const y = 48;
  const size = 624;
  const scale = size / 1000;
  const point = (mapX: number, mapY: number) => ({
    x: x + mapX * scale,
    y: y + mapY * scale,
  });
  context.save();
  roundedRect(context, x, y, size, size, 6);
  context.clip();
  context.fillStyle = "#101a23";
  context.fillRect(x, y, size, size);
  if (image) context.drawImage(image, x, y, size, size);
  context.fillStyle = "rgba(4, 10, 17, .35)";
  context.fillRect(x, y, size, size);

  for (let i = 0; i <= 10; i++) {
    const offset = (size * i) / 10;
    line(
      context,
      x + offset,
      y,
      x + offset,
      y + size,
      "rgba(133, 169, 190, .13)",
    );
    line(
      context,
      x,
      y + offset,
      x + size,
      y + offset,
      "rgba(133, 169, 190, .13)",
    );
  }
  for (const zone of normalizeRingZones(review.ring_zones)) {
    const center = point(zone.center_x, zone.center_y);
    context.strokeStyle = "rgba(103, 170, 246, .78)";
    context.fillStyle = "rgba(62, 131, 210, .055)";
    context.lineWidth = 1.7;
    context.setLineDash([8, 6]);
    context.beginPath();
    context.arc(center.x, center.y, zone.radius * scale, 0, Math.PI * 2);
    context.fill();
    context.stroke();
    context.setLineDash([]);
    text(
      context,
      `R${zone.round}`,
      center.x + 5,
      center.y - zone.radius * scale + 18,
      12,
      "#a6c8ef",
      700,
    );
  }

  const visible: Actor[] = includeTeammates
    ? ["self", "teammate_1", "teammate_2"]
    : ["self"];
  const segments = trackSegments(review.track_points).filter((segment) =>
    visible.includes(segment.actor),
  );
  for (const segment of segments.filter(
    (segment) => segment.actor !== "self",
  )) {
    drawTrack(context, segment.points, point, actorStyles[segment.actor]);
  }
  for (const segment of segments.filter(
    (segment) => segment.actor === "self",
  )) {
    drawTrack(context, segment.points, point, actorStyles.self);
  }
  context.shadowBlur = 0;

  const drop = review.track_points.find(
    (track) => (track.actor ?? "self") === "self",
  );
  if (drop) {
    const p = point(drop.map_x, drop.map_y);
    context.fillStyle = palette.text;
    context.strokeStyle = "#0a1018";
    context.lineWidth = 2;
    context.beginPath();
    context.moveTo(p.x, p.y - 7);
    context.lineTo(p.x + 7, p.y + 6);
    context.lineTo(p.x - 7, p.y + 6);
    context.closePath();
    context.fill();
    context.stroke();
  }
  for (const event of review.combat_events) {
    if (event.map_x == null || event.map_y == null) continue;
    const p = point(event.map_x, event.map_y);
    const isDeath = event.kind === "death";
    const isKnock =
      event.kind.includes("knock") || event.kind === "self_downed";
    context.fillStyle = isDeath
      ? palette.violet
      : isKnock
        ? palette.amber
        : palette.red;
    context.strokeStyle = "#0b111a";
    context.lineWidth = 2;
    context.beginPath();
    if (isKnock) {
      context.moveTo(p.x, p.y - 7);
      context.lineTo(p.x + 7, p.y);
      context.lineTo(p.x, p.y + 7);
      context.lineTo(p.x - 7, p.y);
      context.closePath();
    } else {
      context.arc(p.x, p.y, isDeath ? 6 : 5, 0, Math.PI * 2);
    }
    context.fill();
    context.stroke();
    if (isDeath) {
      line(context, p.x - 4, p.y - 4, p.x + 4, p.y + 4, palette.text, 1.4);
      line(context, p.x + 4, p.y - 4, p.x - 4, p.y + 4, palette.text, 1.4);
    }
  }
  const vignette = context.createRadialGradient(
    x + size / 2,
    y + size / 2,
    size * 0.2,
    x + size / 2,
    y + size / 2,
    size * 0.7,
  );
  vignette.addColorStop(0, "rgba(3, 7, 12, 0)");
  vignette.addColorStop(1, "rgba(3, 7, 12, .58)");
  context.fillStyle = vignette;
  context.fillRect(x, y, size, size);
  context.restore();
  roundedRect(context, x, y, size, size, 6);
  context.strokeStyle = palette.border;
  context.lineWidth = 1;
  context.stroke();
}

function drawTrack(
  context: CanvasRenderingContext2D,
  points: { map_x: number; map_y: number }[],
  point: (x: number, y: number) => { x: number; y: number },
  style: { color: string; dash: number[] },
) {
  if (!points.length) return;
  context.strokeStyle = style.color;
  context.lineWidth = style.dash.length ? 2 : 3;
  context.lineJoin = "round";
  context.lineCap = "round";
  context.setLineDash(style.dash);
  context.shadowColor = style.color;
  context.shadowBlur = style.dash.length ? 0 : 9;
  context.beginPath();
  points.forEach((track, index) => {
    const p = point(track.map_x, track.map_y);
    if (index) context.lineTo(p.x, p.y);
    else context.moveTo(p.x, p.y);
  });
  context.stroke();
  context.setLineDash([]);
  context.shadowBlur = 0;
}

function drawSummary(
  context: CanvasRenderingContext2D,
  review: Review,
  hideAccount: boolean,
) {
  const model = shareCardLayout(review, hideAccount);
  context.fillStyle = palette.panel;
  context.fillRect(684, 0, 516, SHARE_CARD_HEIGHT);
  context.fillStyle = palette.red;
  context.beginPath();
  context.moveTo(684, 0);
  context.lineTo(704, 0);
  context.lineTo(684, 118);
  context.closePath();
  context.fill();
  text(context, model.title, 724, 65, 28, palette.text, 800);
  text(context, model.subtitle, 726, 88, 10, palette.red, 700);
  text(context, model.match, 724, 125, 18, palette.text, 600);
  text(context, model.date, 724, 150, 12, palette.muted, 400);

  roundedRect(context, 716, 177, 432, 126, 7);
  context.fillStyle =
    model.placementTone === "gold" ? "#2b2419" : palette.panelRaised;
  context.fill();
  context.strokeStyle =
    model.placementTone === "gold" ? "#6c5730" : palette.border;
  context.stroke();
  const placementColor =
    model.placementTone === "gold"
      ? palette.gold
      : model.placementTone === "silver"
        ? palette.silver
        : palette.text;
  text(context, model.placement, 738, 254, 70, placementColor, 800);
  text(context, model.placementLabel, 920, 221, 18, placementColor, 700);
  text(context, model.rankTier, 920, 248, 14, palette.text, 600);
  const rpColor =
    model.rpTone === "positive"
      ? palette.green
      : model.rpTone === "negative"
        ? "#ff7779"
        : palette.muted;
  text(context, model.rp, 920, 277, 20, rpColor, 700);

  const startY = 328;
  model.stats.forEach((stat, index) => {
    const wide = index === 4;
    const column = wide ? 0 : index % 2;
    const row = wide ? 2 : Math.floor(index / 2);
    const cellX = 716 + column * 220;
    const cellY = startY + row * 88;
    const cellWidth = wide ? 432 : 212;
    roundedRect(context, cellX, cellY, cellWidth, 76, 5);
    context.fillStyle = palette.panelRaised;
    context.fill();
    text(context, stat.label, cellX + 15, cellY + 23, 11, palette.muted, 500);
    text(
      context,
      stat.value,
      cellX + 15,
      cellY + 57,
      wide ? 24 : 27,
      palette.text,
      700,
    );
  });

  roundedRect(context, 716, 610, 432, 48, 24);
  context.fillStyle = "#0c121b";
  context.fill();
  context.strokeStyle = palette.border;
  context.stroke();
  context.fillStyle = hideAccount ? palette.muted : palette.cyan;
  context.beginPath();
  context.arc(738, 634, 4, 0, Math.PI * 2);
  context.fill();
  text(
    context,
    model.account,
    754,
    640,
    14,
    hideAccount ? palette.muted : palette.text,
    500,
  );
  text(context, "LOCAL MATCH DATA", 1128, 640, 9, palette.muted, 600, "right");
}

function loadImage(dataUrl: string): Promise<HTMLImageElement | null> {
  return new Promise((resolve) => {
    const image = new Image();
    image.onload = () => resolve(image);
    image.onerror = () => resolve(null);
    image.src = dataUrl;
  });
}

export async function renderShareCard(
  review: Review,
  options: ShareCardOptions,
): Promise<HTMLCanvasElement> {
  const scale = options.pixelScale ?? SHARE_CARD_PIXEL_SCALE;
  const canvas = document.createElement("canvas");
  canvas.width = SHARE_CARD_WIDTH * scale;
  canvas.height = SHARE_CARD_HEIGHT * scale;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("当前环境无法创建分享图画布");
  context.scale(scale, scale);
  context.fillStyle = palette.background;
  context.fillRect(0, 0, SHARE_CARD_WIDTH, SHARE_CARD_HEIGHT);
  const image = options.mapDataUrl ? await loadImage(options.mapDataUrl) : null;
  drawMap(context, review, image, options.includeTeammates);
  drawSummary(context, review, options.hideAccount);
  text(context, "本人", 46, 702, 11, palette.cyan, 600);
  if (options.includeTeammates) {
    text(context, "队友 1", 92, 702, 11, palette.amber, 600);
    text(context, "队友 2", 158, 702, 11, palette.violet, 600);
  }
  text(
    context,
    "△ 降落点　 ● 击杀　 ◆ 击倒　 × 阵亡",
    658,
    702,
    10,
    palette.muted,
    400,
    "right",
  );
  return canvas;
}

export function canvasToPng(canvas: HTMLCanvasElement): Promise<Blob> {
  return new Promise((resolve, reject) => {
    canvas.toBlob((blob) => {
      if (blob) resolve(blob);
      else reject(new Error("生成 PNG 失败，请重试"));
    }, "image/png");
  });
}
