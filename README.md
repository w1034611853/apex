# apex-replay

Local, zero-injection Apex Legends replay analysis under [GPL-3.0-only](LICENSE).
Step 1 is an offline Rust probe. Recording and desktop integration are planned.

## Run

Use stable Rust with edition 2024 support. Install ffmpeg on PATH for video.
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
