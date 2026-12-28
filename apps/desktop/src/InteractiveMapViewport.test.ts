// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import InteractiveMapViewport, {
  INITIAL_MAP_TRANSFORM,
  clampZoom,
  panMapBy,
  zoomMapAt,
} from "./InteractiveMapViewport";

const size = { width: 1000, height: 1000 };
let root: Root | undefined;
let container: HTMLDivElement | undefined;

beforeEach(() => {
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: vi.fn(() => ({
      matches: false,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })),
  });
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  (
    globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
  ).IS_REACT_ACT_ENVIRONMENT = true;
});

afterEach(async () => {
  if (root) {
    const current = root;
    root = undefined;
    await act(async () => current.unmount());
  }
  container?.remove();
  container = undefined;
  vi.clearAllMocks();
});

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

  test("native wheel events zoom the map without scrolling the outer page", async () => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await act(async () => {
      root!.render(
        createElement(
          InteractiveMapViewport,
          null,
          createElement("div", null, "地图"),
        ),
      );
    });
    const viewport = container.querySelector(
      ".interactive-map-viewport",
    ) as HTMLDivElement;
    vi.spyOn(viewport, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      width: 1000,
      height: 1000,
    } as DOMRect);
    const event = new WheelEvent("wheel", {
      bubbles: true,
      cancelable: true,
      clientX: 250,
      clientY: 250,
      deltaY: -100,
    });
    const preventDefault = vi.spyOn(event, "preventDefault");
    const stopPropagation = vi.spyOn(event, "stopPropagation");

    await act(async () => {
      viewport.dispatchEvent(event);
      await Promise.resolve();
    });

    expect(preventDefault).toHaveBeenCalledOnce();
    expect(stopPropagation).toHaveBeenCalledOnce();
    expect(container.querySelector("output")?.textContent).toBe("1.2×");
    expect(
      container.querySelector<HTMLElement>(".interactive-map-transform")?.style
        .transform,
    ).toContain("scale(1.161");
    expect(container.textContent).toContain("滚轮缩放 · 拖拽平移");
  });
});
