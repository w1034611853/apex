import type { RingZone, TrackPoint } from "./data";

export type RingMode = "timeline" | "all";
export type PlayerRingState = "inside" | "outside" | "unknown";

export function normalizeRingZones(zones: RingZone[]): RingZone[] {
  const byRound = new Map<number, RingZone>();
  for (const zone of zones) {
    if (!Number.isInteger(zone.round) || zone.round < 1 || zone.round > 6)
      continue;
    const previous = byRound.get(zone.round);
    if (
      !previous ||
      (previous.source !== "full_map" && zone.source === "full_map") ||
      (previous.source === zone.source && zone.confidence > previous.confidence)
    )
      byRound.set(zone.round, zone);
  }
  return [...byRound.values()].sort((a, b) => a.round - b.round);
}

export function timelineRings(zones: RingZone[], timestampMs: number) {
  const ordered = normalizeRingZones(zones);
  let currentIndex = -1;
  ordered.forEach((zone, index) => {
    if (zone.timestamp_ms <= timestampMs) currentIndex = index;
  });
  if (currentIndex < 0) return { current: undefined, next: undefined };
  if (currentIndex === 0) return { current: ordered[0], next: undefined };
  return {
    current: ordered[currentIndex - 1],
    next: ordered[currentIndex],
  };
}

export function playerRingState(
  point: Pick<TrackPoint, "map_x" | "map_y"> | undefined,
  zone: RingZone | undefined,
): PlayerRingState {
  if (!point || !zone) return "unknown";
  return Math.hypot(point.map_x - zone.center_x, point.map_y - zone.center_y) <=
    zone.radius
    ? "inside"
    : "outside";
}

export type RoundAnalysis = {
  zone: RingZone;
  insideRatio: number | null;
  entryDistance: number | null;
};

export function analyzeRound(
  zone: RingZone,
  next: RingZone | undefined,
  points: TrackPoint[],
  durationMs: number,
): RoundAnalysis {
  const self = points
    .filter(
      (point) =>
        (point.actor ?? "self") === "self" &&
        point.timestamp_ms >= zone.timestamp_ms &&
        point.timestamp_ms < (next?.timestamp_ms ?? durationMs + 1),
    )
    .sort((a, b) => a.timestamp_ms - b.timestamp_ms);
  if (!self.length) return { zone, insideRatio: null, entryDistance: null };
  const inside = (point: TrackPoint) =>
    Math.hypot(point.map_x - zone.center_x, point.map_y - zone.center_y) <=
    zone.radius;
  const insideCount = self.filter(inside).length;
  let entryDistance: number | null = inside(self[0]) ? 0 : null;
  if (entryDistance === null) {
    entryDistance = 0;
    for (let i = 1; i < self.length; i++) {
      entryDistance += Math.hypot(
        self[i].map_x - self[i - 1].map_x,
        self[i].map_y - self[i - 1].map_y,
      );
      if (inside(self[i])) break;
    }
  }
  return {
    zone,
    insideRatio: insideCount / self.length,
    entryDistance,
  };
}

export function survivedRound(zones: RingZone[], survivalMs: number): number {
  return (
    normalizeRingZones(zones)
      .reverse()
      .find((zone) => zone.timestamp_ms <= survivalMs)?.round ?? 0
  );
}
