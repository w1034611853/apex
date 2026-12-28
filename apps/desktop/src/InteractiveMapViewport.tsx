import { Button } from "antd";
import {
  PointerEvent as ReactPointerEvent,
  ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";

export type MapTransform = { scale: number; x: number; y: number };
export type MapSize = { width: number; height: number };
export type MapPoint = { x: number; y: number };

export const INITIAL_MAP_TRANSFORM: MapTransform = { scale: 1, x: 0, y: 0 };
export const clampZoom = (scale: number) => Math.min(5, Math.max(1, scale));

export function clampPan(transform: MapTransform, size: MapSize): MapTransform {
  if (transform.scale <= 1) return { ...transform, x: 0, y: 0 };
  return {
    ...transform,
    x: Math.min(0, Math.max(size.width * (1 - transform.scale), transform.x)),
    y: Math.min(0, Math.max(size.height * (1 - transform.scale), transform.y)),
  };
}

export function zoomMapAt(
  current: MapTransform,
  requestedScale: number,
  anchor: MapPoint,
  size: MapSize,
): MapTransform {
  const scale = clampZoom(requestedScale);
  const ratio = scale / current.scale;
  return clampPan(
    {
      scale,
      x: anchor.x - (anchor.x - current.x) * ratio,
      y: anchor.y - (anchor.y - current.y) * ratio,
    },
    size,
  );
}

export function panMapBy(
  current: MapTransform,
  delta: MapPoint,
  size: MapSize,
): MapTransform {
  return clampPan(
    { ...current, x: current.x + delta.x, y: current.y + delta.y },
    size,
  );
}

export default function InteractiveMapViewport({
  children,
  resetKey,
}: {
  children: ReactNode;
  resetKey?: string | number;
}) {
  const viewport = useRef<HTMLDivElement>(null);
  const drag = useRef<{ id: number; x: number; y: number } | null>(null);
  const [transform, setTransform] = useState(INITIAL_MAP_TRANSFORM);

  useEffect(() => {
    drag.current = null;
    setTransform(INITIAL_MAP_TRANSFORM);
  }, [resetKey]);

  const geometry = () => {
    const rect = viewport.current?.getBoundingClientRect();
    return {
      rect,
      size: { width: rect?.width ?? 0, height: rect?.height ?? 0 },
    };
  };
  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      event.stopPropagation();
      const { rect, size } = geometry();
      if (!rect) return;
      const anchor = {
        x: event.clientX - rect.left,
        y: event.clientY - rect.top,
      };
      setTransform((current) =>
        zoomMapAt(
          current,
          current.scale * Math.exp(-event.deltaY * 0.0015),
          anchor,
          size,
        ),
      );
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, []);
  const zoomBy = (factor: number) => {
    const { size } = geometry();
    setTransform((current) =>
      zoomMapAt(
        current,
        current.scale * factor,
        { x: size.width / 2, y: size.height / 2 },
        size,
      ),
    );
  };
  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (transform.scale <= 1 || event.button !== 0) return;
    drag.current = { id: event.pointerId, x: event.clientX, y: event.clientY };
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const start = drag.current;
    if (!start || start.id !== event.pointerId) return;
    const { size } = geometry();
    const delta = { x: event.clientX - start.x, y: event.clientY - start.y };
    drag.current = { ...start, x: event.clientX, y: event.clientY };
    setTransform((current) => panMapBy(current, delta, size));
  };
  const stopDragging = () => {
    drag.current = null;
  };

  return (
    <div className="interactive-map">
      <div
        ref={viewport}
        className={`interactive-map-viewport${transform.scale > 1 ? " is-zoomed" : ""}`}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={stopDragging}
        onPointerCancel={stopDragging}
        aria-label="地图缩放与平移"
      >
        <div
          className="interactive-map-transform"
          style={{
            transform: `translate(${transform.x}px, ${transform.y}px) scale(${transform.scale})`,
          }}
        >
          {children}
        </div>
      </div>
      <div className="interactive-map-toolbar" aria-label="地图缩放控件">
        <span className="interactive-map-hint">滚轮缩放 · 拖拽平移</span>
        <Button
          size="small"
          aria-label="放大"
          onClick={() => zoomBy(1.25)}
          disabled={transform.scale >= 5}
        >
          + 放大
        </Button>
        <Button
          size="small"
          aria-label="缩小"
          onClick={() => zoomBy(0.8)}
          disabled={transform.scale <= 1}
        >
          - 缩小
        </Button>
        <Button
          size="small"
          aria-label="重置地图缩放"
          onClick={() => setTransform(INITIAL_MAP_TRANSFORM)}
          disabled={transform.scale === 1}
        >
          1× 重置
        </Button>
        <output aria-live="polite">{transform.scale.toFixed(1)}×</output>
      </div>
    </div>
  );
}
