# apex-replay

Local, zero-injection Apex Legends replay analysis under [GPL-3.0-only](LICENSE).
Step 1 is an offline Rust probe. Recording and desktop integration are planned.

## Run

Use stable Rust with edition 2024 support. On macOS and Linux install ffmpeg on PATH for video. Windows uses Media Foundation. Run `python scripts/fetch-map-assets.py` before building to embed verified map backdrops.
Supply your own north-up map and captures. Disable **Rotate Minimap** and
[calibrate a pack](packs/README.md) for your map, zoom and HUD.

```sh
cargo build --release -p apex-probe
cp packs/schema/map-pack.example.json my-pack.json
# Adjust my-pack.json before processing footage.
target/release/apex-probe track --map map.png --input match.mp4 --fps 1 --pack my-pack.json --out out
target/release/apex-probe track --map map.png --input frames --fps 1 --pack my-pack.json --events 2,10 --out out-frames
target/release/apex-probe ring --input bigmap.png
target/release/apex-probe summary --input summary.png --pack my-pack.json
target/release/apex-probe summary --input summary.png --pack my-pack.json --tesseract
```

Video extraction temporarily stores all sampled PNGs on disk. Start with a short clip.
Directories use lexicographic PNG/JPEG order and assume the stated fps. Keep output
outside the input folder. In trajectory.json, sample i represents i/fps seconds.
Coordinates are smoothed map pixels from top left. Confidence is the raw match
score. Null samples break the line in trajectory_overlay.png. Events are optional
zero-based sample indices drawn in orange.

Ring prints the strongest white or orange circle in screenshot pixels or null.
Summary prints integers, survival_time in seconds and null for unparsed fields.
Built-in templates expect separated bright 3×5-style digits on dark backgrounds.
Try optional Tesseract on real fonts. Example ROIs and thresholds are experimental.
Only synthetic data has been validated. Zoom changes, map borders, HUD clutter
and mismatched textures can cause missed or false detections.

Run `cargo test` and `cargo clippy --all-targets -- -D warnings`.
See [architecture](docs/architecture.md) and [notices](THIRD_PARTY_NOTICES.md).

## Analyze a single trimmed match

Run from a checkout containing `templates/apex/icons`. Use at least 4 fps so
successive combat banners can be confirmed within 250 ms.

```sh
target/release/apex-probe analyze-match --input match.mp4 --map map.png --map-name Olympus \
  --pack my-pack.json --fps 4 --db matches.sqlite --out review --legend Ash --mode ranked \
  --summary summary.png --big-map round1.png --ring-ms 90000 --death-ms 180000
target/release/apex-probe list-matches --db matches.sqlite
target/release/apex-probe heatmap --db matches.sqlite --map Olympus
```

Summary, ring crops and manual deaths are optional. Repeat `--big-map` in round
order using full, aligned map crops with the reference aspect ratio. Ring and
death times are match-relative milliseconds. Omitted ring times default to zero.
Deaths need explicit timestamps because banner detection only supplies combat
events. Unreadable required summary counters stop the import. Try `--tesseract`
or omit the summary. Set `--started-at` in Unix milliseconds when file creation
or modification time is unsuitable. Reusing an explicit `--id` replaces its
snapshot in one SQLite transaction.

The review directory contains `match_review.json` and `trajectory_overlay.png`.
For each event the analyzer interpolates between fixes within `--window-ms`
(default 1000) or takes the one nearby fix. Events without a nearby fix retain
null coordinates. Heatmaps group counted, located events by kind and exact
map pixel coordinates. Keep map scales consistent for each map name.
