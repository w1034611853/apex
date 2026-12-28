import { expect, test } from "vitest";
import {
  isPlayableHeatPoint,
  maskIncludesPoint,
  terrainPixel,
  withinPlayableBounds,
} from "./mapBounds";

test("black outer void and extreme edges cannot create heatmap cells", () => {
  const terrain = new Uint8Array(100 * 100);
  terrain[50 * 100 + 50] = 1;
  const mask = { side: 100, terrain };
  expect(maskIncludesPoint(mask, 500, 500)).toBe(true);
  expect(maskIncludesPoint(mask, 50, 50)).toBe(false);
  expect(isPlayableHeatPoint({ map_x: 50, map_y: 50 }, mask)).toBe(false);
  expect(isPlayableHeatPoint({ map_x: 500, map_y: 500 }, mask)).toBe(true);
  expect(withinPlayableBounds(20, 500)).toBe(false);
  expect(withinPlayableBounds(500, 980)).toBe(false);
  expect(terrainPixel([0, 0, 0])).toBe(false);
  expect(terrainPixel([42, 55, 62])).toBe(true);
});
