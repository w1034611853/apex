# Windows 真机测试清单

## 选择启动方式

- **A · 下载测试包（无需 Rust 或 Node）**。登录 [GitHub Actions](https://github.com/w1034611853/apex/actions/workflows/windows-build.yml)，选择对应提交的 main 构建，在 Artifacts 下载并解压 `pe-audit` 和任选一个程序包。先看 `pe-audit.txt` 末尾，确认审计通过。即使构建成功，tao/muda 仍可能引入 SendInput。若有命中或审计失败，先暂停联机测试并反馈报告。解压 `windows-nsis` 运行安装程序，或解压 `windows-desktop` 直接运行 `apex-desktop.exe`。
- **B · 本地开发**。准备 Node 22、Rust stable（MSVC）、Visual Studio C++ 生成工具、Windows SDK 和 WebView2。在仓库根目录用 PowerShell 执行以下命令。

  ```powershell
  git pull --ff-only
  cd apps/desktop
  npm ci
  npm run tauri dev
  ```

## 开局前

- [ ] Apex 设置中将「小地图旋转（Rotate Minimap）」设为 **关闭（Off）**。
- [ ] 将单个 `apex-desktop.exe` 复制到空目录，在 PATH 中没有 FFmpeg 和 FFprobe 的机器上录制并离线分析 MP4。分别验证麦克风开关、游戏声、视频拖动播放和地图识别。
- [ ] 选 1080p60 或 1440p60。GPU 占用超过 90% 时避开 4K60。记录版本、显卡、分辨率和未录制时的 FPS。

## 三项验收

1. [ ] **手动录制 30 秒**。在靶场点「手动开始录屏」，移动、开火 30 秒，期间让其他应用播放提示音，再点「停止录屏」。回放 MP4，检查画面流畅、枪声同步且未混入提示音，记录同场景录制前后的 FPS 差值。
2. [ ] **完整对局**。在大厅点「开启自动监控」，打完一局再返回大厅。核对自动开始时间、对局边界是否正确分段，以及回大厅后是否触发后台离线分析。记录漏录、重复分段或分析错误的时间点。
3. [ ] **校准留样**。各保存一张原始分辨率 PNG，分别包含局内小地图、结算页和按 M 打开的大地图。保留完整画面，注明赛季、地图、分辨率和 HUD 缩放，供校准 `packs/` 下的真实赛季包使用。
