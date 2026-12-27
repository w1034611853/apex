# Third-party notices

[FisiFla/replayed](https://github.com/FisiFla/replayed) at
[bb2055762b141831cf6a2f5cdb249607d82b5c66](https://github.com/FisiFla/replayed/tree/bb2055762b141831cf6a2f5cdb249607d82b5c66)
is licensed MIT OR Apache-2.0. Copyright (c) 2026 FisiFla.
See [MIT](licenses/LICENSE-MIT) and [Apache-2.0](licenses/LICENSE-APACHE).
Imported capture, encoder, loopback, replay and media with local package metadata,
the source and PE guards and allowlist, and adapted the policy and source guard
to omit the upstream game watcher.

## Apex recognition

[ShiQu1218/Aditor](https://github.com/ShiQu1218/Aditor) at
[409fe1faa056059c9f33fe83b488897fa6d4bf3e](https://github.com/ShiQu1218/Aditor/tree/409fe1faa056059c9f33fe83b488897fa6d4bf3e)
provides the Rust recognition code, selected tests and cropped fixtures in
`crates/apex-events` and the HUD templates in `templates/apex`.

Copyright © 2026 ShiQu1218 and Aditor contributors. The engine is licensed
under GPL-3.0-or-later (see [GPL v3](LICENSE)). The 2026-12-25 port extracts
the Apex frame processing and match tracker, adapts template paths and omits
video decoding, capture, desktop integration and other games. Rights in the
underlying Apex Legends imagery remain with their respective owners.

Cargo.lock pins dependencies. FFmpeg and Tesseract are separately installed programs.

## Legend recognition

The numeric features in `crates/apex-vision/src/legend_features.rs` were
computed offline from the square portraits and tactical and ultimate icons
linked from the [Apex Legends Wiki roster](https://apexlegends.wiki.gg/wiki/Legend)
and its individual legend pages. The original game art belongs to its respective
owners. The build neither downloads nor packages those source files.
