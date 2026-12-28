# Apex Replay v0.5.0

**Apex Legends 本地录制、战术复盘与高光分享工具。**<br>
**Local recording, tactical review, and highlight sharing for Apex Legends.**

Apex Replay 在 Windows 上直接捕获游戏画面并原生录制，在对局结束后生成可交互的战术复盘。对局录像、识别结果、账号数据与分享内容均保存在本机。

## 下载与自动更新 / Download & Auto-Update

**[下载最新版 Apex Replay](https://github.com/w1034611853/apex/releases/latest)**<br>
**[Download the latest Apex Replay release](https://github.com/w1034611853/apex/releases/latest)**

桌面端支持签名更新包检查与 GitHub Releases 自动更新，也可随时从发布页手动下载。发布构建仅由本仓库公开的 GitHub Actions 工作流产生，发布流程已准备好接入 SignPath 代码签名。

## 功能 / Features

- **原生 60 FPS 录制**：零拷贝 Windows Graphics Capture / D3D11 捕获，Windows Media Foundation 原生编码；日常录制无需外部 FFmpeg 或 OBS。
- **高清战术复盘**：内置高清地图、移动轨迹、战斗事件与毒圈同步，多局热力图，以及观战状态下的双队友独立轨迹。
- **实时悬浮 HUD**：零注入、鼠标穿透的桌面提示，显示录制状态、地图、击杀、助攻、伤害与排位分识别进度。
- **多账号管理**：按游戏进程与识别到的玩家名隔离对局，支持账号筛选、改名、合并与删除。
- **内置轻量 OCR**：4.51 MB 的 PP-OCRv5 Mobile 模型直接嵌入桌面程序，使用纯 Rust `tract-onnx` 离线推理；支持 720p 至 2160p、16:9 / 16:10 / 21:9 与拉伸分辨率，无需安装 Tesseract 或下载运行时模型。
- **排位分校对**：大厅总 RP 差值自动补全漏掉的结算变化，并与 OCR 结果交叉核对；低置信度对局显示「待确认」，可查看结算快照并手动修正。
- **分享与高光**：一键生成 PNG 战术分享图，使用 Windows 原生媒体能力裁剪指定时间范围或战斗事件高光。
- **桌面常驻**：系统托盘菜单、关闭窗口最小化到托盘、开机自启动、启动后自动监控，以及签名 GitHub Releases 自动更新。

## 安全、反作弊与隐私 / Security, Anti-Cheat & Privacy

- 对局处理与数据存储 **100% 本地完成**，不包含遥测、分析上报或广告。网络连接仅用于 GitHub Releases 更新检查与下载。
- **不注入游戏，不读取或写入游戏内存，不安装钩子，不模拟键鼠或手柄输入。** 捕获仅使用 Windows 官方 Graphics Capture 与音频接口。
- CI 强制执行源码禁用 API 检查与严格的 PE 导入表审计；发布二进制的目标是 **0 个禁止导入项**，同时检查延迟加载导入与可疑运行时装载名称。策略与允许列表见 `scripts/check-forbidden-apis.sh`、`scripts/check-pe-imports.py` 和 `docs/anti-cheat.md`。
- 发布构建仅来自公开 GitHub Actions 工作流；更新包经过签名校验。项目采用 SignPath-ready 发布流程。

## 致谢与开源许可 / Acknowledgements & Open Source Licenses

Apex Replay 建立在下述开源工作与公开资料之上。完整出处、版本与许可文本见 **[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)**。

- **[FisiFla/replayed](https://github.com/FisiFla/replayed)** — **MIT OR Apache-2.0**。提供零拷贝捕获、编码、回放与媒体基础，以及源码和 PE 导入防护机制。
- **[ShiQu1218/Aditor](https://github.com/ShiQu1218/Aditor)** — **GPL-3.0-or-later**。提供 Apex 视觉事件识别与对局跟踪器基础、相关测试和 HUD 模板。
- **[Apex Legends Wiki](https://apexlegends.wiki.gg/wiki/Legend)** — 传奇识别所用的数值特征由其公开肖像与技能图标离线计算得出；构建过程不下载或打包原始美术文件，相关权利归各自所有者。

Apex Replay 是非官方社区项目，**与 Electronic Arts、Respawn Entertainment 无隶属关系，也未获得其赞助或认可**。Apex Legends 及相关名称、图像与素材权利归各自所有者。

本项目以 **[GPL-3.0-only](LICENSE)** 发布。

## English Overview

Apex Replay v0.5.0 combines 60 FPS zero-copy WGC/D3D11 capture and native Windows Media Foundation recording with an interactive, offline tactical workbench. It includes HD embedded maps, synchronized rings and combat events, multi-match heatmaps, separate dual-teammate spectator tracks, a real-time click-through overlay, and multi-account management.

A packed 4.51 MB PP-OCRv5 Mobile model runs offline through pure-Rust `tract-onnx`, with resolution- and stretch-aware geometry from 720p through 2160p. Lobby RP differentials backfill missing ranked results and cross-check OCR. Low-confidence matches are flagged **待确认 / Needs Review**, retain a settlement snapshot, and can be corrected in a manual edit dialog. Players can export PNG tactical share cards and create native highlight clips. The desktop app also provides a system tray, auto-start options, and signed GitHub Releases auto-updates.

Match processing and stored data remain local. Apex Replay contains no telemetry or ads and performs no game injection, memory access, hooks, or input simulation. Public GitHub Actions workflows enforce both source-level and strict PE import audits, with zero forbidden imports required for release binaries.

## 开发者构建与 CLI / Developer Build & CLI

桌面端开发需要 Windows、支持 Rust 2024 edition 的稳定工具链、Node.js 与 Python 3.12。地图和 OCR 模型下载后会校验 SHA-256 并嵌入构建；首次打包模型需要 pinned NumPy 与 ONNX Python 包，之后使用本地缓存。

```sh
python3 -m pip install numpy==2.5.5 onnx==1.24.0
python3 scripts/fetch-map-assets.py
python3 scripts/fetch-ocr-model.py
cd apps/desktop
npm ci
npm run tauri dev
npm run tauri build
```

核心 Rust 测试与前端检查：

```sh
cargo test -p apex-vision -p apex-events -p apex-store -p apex-pipeline -p apex-recorder -p apex-probe
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
cd apps/desktop && npm test && npm run build
```

`apex-probe` 仍提供离线分析与地图标定 CLI；地图包格式见 [packs/README.md](packs/README.md)。

```sh
cargo build --release -p apex-probe
target/release/apex-probe analyze-match --input match.mp4 --map map.png \
  --map-name Olympus --pack my-pack.json --fps 4 --db matches.sqlite --out review
```

架构与安全设计见 [docs/architecture.md](docs/architecture.md) 和 [docs/anti-cheat.md](docs/anti-cheat.md)。
