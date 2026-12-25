# Local pipeline

**Hot path (planned)**. A Windows capture worker will feed WGC surfaces to
Media Foundation, retaining encoded packets in a bounded RAM ring. A timestamped
event stream can request clips. Keep disk IO, OCR and map matching off the capture
thread. Drop analysis samples under load. Preserve the PE import guard and keep
game process access out of the desktop layer.

**Cold path (today)**. apex-probe decodes local frames and passes normalized
crops into apex-vision. The tracker caches two clipped gradient maps, ranks
sparse NCC candidates on blurred edges and refines eight peaks at pixel precision.
Weak local matches trigger global search. Offline forward and reverse smoothing
preserves gaps. Ring detection scores deterministic three-point hypotheses and
refits inliers by least squares. OCR adapters accept grayscale fields. A future
Windows adapter can implement OcrBackend around Windows.Media.Ocr outside the core.

**Integration (planned)**. Join Aditor events and sampled fixes by media timestamp.
Tauri/Svelte can read saved telemetry and clips locally. No server is required.
