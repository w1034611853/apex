export type PlayableMask = {
  side: number;
  terrain: Uint8Array;
};

export const withinPlayableBounds = (x: number, y: number) =>
  Number.isFinite(x) &&
  Number.isFinite(y) &&
  x >= 40 &&
  x <= 960 &&
  y >= 40 &&
  y <= 960;

export function terrainPixel([r, g, b]: readonly [number, number, number]) {
  const luma = (77 * r + 150 * g + 29 * b) >> 8;
  return luma >= 12 || Math.max(r, g, b) >= 36;
}

export function maskIncludesPoint(mask: PlayableMask, x: number, y: number) {
  const px = Math.round((x / 1000) * (mask.side - 1));
  const py = Math.round((y / 1000) * (mask.side - 1));
  for (let dy = -1; dy <= 1; dy += 1) {
    for (let dx = -1; dx <= 1; dx += 1) {
      const sx = Math.min(mask.side - 1, Math.max(0, px + dx));
      const sy = Math.min(mask.side - 1, Math.max(0, py + dy));
      if (mask.terrain[sy * mask.side + sx]) return true;
    }
  }
  return false;
}

export function isPlayableHeatPoint(
  point: { map_x: number; map_y: number },
  mask: PlayableMask | null,
) {
  return (
    withinPlayableBounds(point.map_x, point.map_y) &&
    (!mask || maskIncludesPoint(mask, point.map_x, point.map_y))
  );
}

export async function loadPlayableMask(
  mapDataUrl: string,
): Promise<PlayableMask | null> {
  if (!mapDataUrl) return null;
  const image = new Image();
  image.src = mapDataUrl;
  try {
    await image.decode();
  } catch {
    return null;
  }
  const side = 256;
  const canvas = document.createElement("canvas");
  canvas.width = side;
  canvas.height = side;
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) return null;
  context.drawImage(image, 0, 0, side, side);
  const pixels = context.getImageData(0, 0, side, side).data;
  const terrain = new Uint8Array(side * side);
  for (let i = 0; i < terrain.length; i += 1) {
    const offset = i * 4;
    terrain[i] = Number(
      terrainPixel([pixels[offset], pixels[offset + 1], pixels[offset + 2]]),
    );
  }
  return { side, terrain };
}
