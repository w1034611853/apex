# Apex Replay desktop

From this directory run `npm install`, then `npm run tauri dev` for the native app or `npm run dev` for browser previews on port 5173. Browser mode uses four in-memory fixtures. In the desktop app open 导入与录制 and select 载入演示数据 to save the same fixtures locally. Repeating this replaces only the four reserved demo IDs. Demo matches count toward career totals.

Import one trimmed game per run. Supply absolute paths to a recording (FFmpeg on PATH) or a lexically ordered image directory, a layout JSON such as `../../packs/schema/map-pack.example.json`, and its matching reference image. Set FPS to the frame directory cadence or desired video sampling rate. Summary OCR uses the built-in PP-OCRv5 Mobile model; no external OCR installation is required. Imported games use import time and Ranked mode. Video playback references the original file.

Desktop SQLite coordinates are scaled to a 1000-unit grid by the longer image dimension. Pipeline exports in app-local data retain source pixels. POI labels are schematic. Drops use the first valid fix. The import form does not supply round screenshots or manual death timestamps, so these layers may be empty outside the demo. K/D uses counted deaths with a minimum of one per known non-winning placement and a denominator floor of one. Matches without summary stats still count toward match and distribution totals.

Run `npm test`, `npm run build`, and `cd src-tauri && cargo check` for validation. The standalone Cargo workspace is excluded from root builds.
