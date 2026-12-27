import { expect, test } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { MapBackdrop } from "./main";

test("map data URL stays below transparent review and heatmap overlays", () => {
  const mapDataUrl = "data:image/jpeg;base64,/9j/4AAQSkZJRg==";
  const markup = renderToStaticMarkup(
    <svg>
      <MapBackdrop mapDataUrl={mapDataUrl} />
      <polyline points="0,0 100,100" fill="none" />
      <rect x={0} y={0} width={1000} height={1000} fill="none" />
    </svg>,
  );
  expect(markup).toContain(`href="${mapDataUrl}"`);
  expect(markup).toContain(`xlink:href="${mapDataUrl}"`);
  expect(markup.indexOf("<image")).toBeLessThan(markup.indexOf("<polyline"));
  expect(markup).not.toMatch(
    /<rect[^>]*fill="(?!none|transparent)[^"]*"[^>]*>/,
  );
});
