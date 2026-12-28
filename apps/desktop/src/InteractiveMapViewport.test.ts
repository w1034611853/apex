import { describe, expect, test } from "vitest";
import {
  INITIAL_MAP_TRANSFORM,
  clampZoom,
  panMapBy,
  zoomMapAt,
} from "./InteractiveMapViewport";

const size = { width: 1000, height: 1000 };

describe("interactive map viewport", () => {
  test("zoom in, zoom out, and reset clamp to 1× through 5×", () => {
    expect(clampZoom(0.2)).toBe(1);
    expect(clampZoom(8)).toBe(5);
    const zoomed = zoomMapAt(
      INITIAL_MAP_TRANSFORM,
      2.5,
      { x: 500, y: 500 },
      size,
    );
    expect(zoomed).toEqual({ scale: 2.5, x: -750, y: -750 });
    const reset = zoomMapAt(zoomed, 1, { x: 500, y: 500 }, size);
    expect(reset).toEqual(INITIAL_MAP_TRANSFORM);
  });

  test("wheel-style zoom follows the cursor and panning stays on the map", () => {
    const zoomed = zoomMapAt(
      INITIAL_MAP_TRANSFORM,
      2,
      { x: 250, y: 250 },
      size,
    );
    expect(zoomed).toEqual({ scale: 2, x: -250, y: -250 });
    expect(panMapBy(zoomed, { x: 900, y: -900 }, size)).toEqual({
      scale: 2,
      x: 0,
      y: -1000,
    });
    expect(panMapBy(zoomed, { x: -2000, y: 2000 }, size)).toEqual({
      scale: 2,
      x: -1000,
      y: 0,
    });
  });
});
