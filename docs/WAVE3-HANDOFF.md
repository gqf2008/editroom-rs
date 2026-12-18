# Wave 3 handoff（21:35 CST，main @ c5a6538）

已完成并入 main（详见 docs/WAVE3-STATUS.md / docs/SETTINGS.md / docs/REVIEW-P2.md）：
- 夹具隔离（7436c84、b8f1480）；editroom-settings 基座（f00d2a0）；magic 迁移（65b49f4）；analysis 迁移+5 键（d8b6a48）；MCP settings + get_settings/set_setting（88270ea）；render ClipEffects（10e6bc1）；editor setter + cutToBeat + app Cut to Beat（f20d30e）；E 上屏脚本+阻塞记录（d7ced85）。
- 干净树 gates GATES GREEN（10/10）。

剩余 Wave 3（全新 worktree、基于 main c5a6538）：
- A 界面：Settings 面板接 editroom-settings（全部 25 键可见可点、热加载）；inspector 文本样式/变换控件接线新 setter；`.cube` 文件加载 UI；Audio Scrubbing UI；多标签页；Magic provider 可操作；E2E 扩覆盖（滑杆/转场控件/导出取消/relink/多标签/cut-to-beat/设置热加载）；真窗口截图（需屏幕录制权限）。
- B 渲染：文字 shaping（swash/unicode-bidi 已在 Cargo.toml 未用）；cover 画布合成后裁剪 reframe；Reverser 内存缓冲+性能数字；HEVC alpha 可用路径验证；HDR/Log（PQ/HLG→Rec.709，Apple Log 明确不支持）。
- C MCP+导出：13 原版工具（download_media、analyze_media、get_transcript、look_at_media、note_media、get_frame、set_captions、remove_range、list_looks、auto_edit、set_title_style、add_solid、set_solid_color）+ 7 ◐ 项（move 换轨、set_audio fade、playback 输出、export 走合成导出与选项、search_media 内容搜索、set_marker 改/颜色、set_track label/gain）；download.rs/analysis.rs 接线；长工程 1h 导出内存；门禁证据归并；mcp-smoke 扩展。
- D 真实模型：外盘已有 `/Volumes/DataExt/tmp/tools/whisper.cpp`（94M）与 `/Volumes/DataExt/tmp/models/whisper`（606M，sha256 与 HF LFS 匹配）；用 `analysis.*` 设置（analysis.whisperBin/whisperModel 等）跑真实转写/CLIP 基准、WER/CER、降级体验、证据 docs/evidence/p2/wave3-analysis/。
- E 平台+真上屏：colima（COLIMA_HOME=/Volumes/DataExt/tmp/colima，已停，数据 9.4G 保留）跑 Linux build/test/Xvfb smoke（容器内编译 FFmpeg 8.x LGPL 到 /opt/ffmpeg）；Windows 交叉检查；真上屏需授予 Screen Recording 权限后重跑 scripts/onscreen-capture.sh（此前得到 1000×1000 占位图）；present 帧率、可听设备同步。

纪律：成员 model=opus/sonnet；cargo -j2（全机≤8）；不得把编译中间文件/模型放内盘；行为开关禁用 env（只认 editroom-settings）；不 git add -A；提交带 Co-Authored-By: Claude Bot <noreply@anthropic.com>；每路独立评审→门禁 10 项全 0→合并→FULL-PARITY 回填。
