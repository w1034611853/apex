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

Cargo.lock pins dependencies. FFmpeg and the optional CLI/test-only Tesseract integration use separately installed programs.

## Built-in PP-OCRv5 OCR

The built-in recognizer uses [PaddlePaddle PP-OCRv5_mobile_rec](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec) and the local fallback detector uses [PaddlePaddle PP-OCRv5_mobile_det](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det), both licensed under [Apache-2.0](licenses/LICENSE-APACHE). The ONNX conversions are distributed by [RapidAI/RapidOCR](https://github.com/RapidAI/RapidOCR) and pinned to the `ch_PP-OCRv5_rec_mobile.onnx` and `ch_PP-OCRv5_det_mobile.onnx` assets in RapidOCR v3.10.0. The embedded models and the recognizer's character dictionary retain the original metadata and notices.

`scripts/fetch-ocr-model.py` verifies the pinned source SHA-256 values, then applies a local per-output-channel signed-int8 weight packing transform with FP32 scales. The original large FP32 initializers are restored once during initialization; inference remains FP32. The 4,509,351-byte recognizer and 1,372,481-byte detector packed models are embedded in the executable by `apex-vision`. Inference uses [tract-onnx 0.23.12](https://crates.io/crates/tract-onnx/0.23.12), licensed MIT OR Apache-2.0. No runtime model download or external OCR process is used by the desktop application.

## Legend recognition

The numeric features in `crates/apex-vision/src/legend_features.rs` were
computed offline from the square portraits and tactical and ultimate icons
linked from the [Apex Legends Wiki roster](https://apexlegends.wiki.gg/wiki/Legend)
and its individual legend pages. The original game art belongs to its respective
owners. The build neither downloads nor packages those source files.
