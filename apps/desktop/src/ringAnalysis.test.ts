import { expect, test } from "vitest";
import type { RingZone, TrackPoint } from "./data";
import {
  analyzeRound,
  normalizeRingZones,
  playerRingState,
  survivedRound,
  timelineRings,
} from "./ringAnalysis";

const zone = (
  round: number,
  timestamp_ms: number,
  radius: number,
  source = "full_map",
): RingZone => ({
  round,
  timestamp_ms,
  center_x: 500,
  center_y: 500,
  radius,
  kind: "ring",
  confidence: 0.9,
  source,
});
const track = (
  timestamp_ms: number,
  map_x: number,
  map_y = 500,
): TrackPoint => ({
  timestamp_ms,
  map_x,
  map_y,
  confidence: 1,
});

test("timeline selects the current outer ring and the next safe ring through R6", () => {
  const zones = [zone(1, 0, 400), zone(2, 100, 250), zone(3, 200, 120)];
  expect(timelineRings(zones, 50)).toMatchObject({
    current: { round: 1 },
    next: undefined,
  });
  expect(timelineRings(zones, 150)).toMatchObject({
    current: { round: 1 },
    next: { round: 2 },
  });
  expect(timelineRings(zones, 250)).toMatchObject({
    current: { round: 2 },
    next: { round: 3 },
  });
  const late = [zone(5, 400, 40), zone(6, 500, 15)];
  expect(timelineRings(late, 500).current?.round).toBe(5);
  expect(timelineRings(late, 500).next?.round).toBe(6);
});

test("player state uses actual circle geometry", () => {
  const current = zone(1, 0, 100);
  expect(playerRingState({ map_x: 550, map_y: 500 }, current)).toBe("inside");
  expect(playerRingState({ map_x: 650, map_y: 500 }, current)).toBe("outside");
  expect(playerRingState(undefined, current)).toBe("unknown");
});

test("round analysis reports inside ratio and distance travelled to enter", () => {
  const current = zone(1, 0, 100);
  const points = [
    track(0, 650),
    track(10, 630),
    track(20, 610),
    track(30, 590),
    track(40, 570),
    track(50, 550),
  ];
  const analysis = analyzeRound(current, undefined, points, 60);
  expect(analysis.insideRatio).toBe(0.5);
  expect(analysis.entryDistance).toBe(60);
  expect(survivedRound([current, zone(2, 100, 60)], 100)).toBe(2);
});

test("full-map calibration wins per round and invalid rounds are ignored", () => {
  const zones = normalizeRingZones([
    zone(2, 100, 240, "minimap_arc"),
    zone(2, 90, 250, "full_map"),
    zone(7, 100, 20),
  ]);
  expect(zones).toHaveLength(1);
  expect(zones[0]).toMatchObject({ round: 2, timestamp_ms: 90, radius: 250 });
});
