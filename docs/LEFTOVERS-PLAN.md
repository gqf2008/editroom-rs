# 遗留项收尾计划（Wave 4，2026-12-19 22:30 CST）

> 范围：`docs/FULL-PARITY.md` §10 遗留矩阵与 `docs/issues/README.md` 里本机现在能做的项。
> 每路独立 worktree、非作者独立评审、门禁 10 项全 0（且改动过的测试二进制用 `scripts/test-flake-hunt.sh` 循环验证）、`--no-ff` 合并、
> 干净 `main` 门禁通过后推送 `origin`（常设授权，`AGENTS.md` §1）。`docs/issues`、`docs/FULL-PARITY.md` 由 Leader 在合并时回填。

## 路线与文件归属（互不重叠）

| 路 | worktree / 分支 | 任务 | 负责的文件 |
| --- | --- | --- | --- |
| U 界面 | `ui4` / `team/ui-parity4` | issue 7 导出面板裁剪中心+预览裁剪框；`app.theme` 调色板；App 搜索面板接真实 tagger/转写；issue 8 四小项；issue 12 截图异常排查；真窗口截图与 E2E | `crates/editroom-app/src/**`（除 `backend/preview_worker.rs`、`cli.rs`）、`scripts/e2e-*`、`scripts/onscreen-capture.sh`、`docs/SETTINGS.md`、`docs/E2E.md` |
| X 导出 | `export4` / `team/export-parity4` | issue 9 流式/分块音频混音+1h 实测；HEVC 导出（`hevc_videotoolbox`，非 GPL）；`quality` 生效；MCP 音频导出后台作业 | `crates/editroom-export/**`（除 `src/ffmpeg.rs`）、`crates/editroom-audio/**`、`crates/editroom-editor/src/{composed.rs,export_job.rs}`、`crates/editroom-render/src/export.rs`、`crates/editroom-mcp` 的 export 工具部分、`scripts/mcp-long-export.py` |
| D 下载与工具 | `tools4` / `team/tools-parity4` | `download_media` DNS 重绑定固定解析；Windows `Sources.txt` 加固；issue 14（flake 脚本下限/看门狗/`target-dir.sh` 顺序）；issue 6 核实处置；Spike README 与 `ARCHITECTURE.md` §5/§9 回填解锁数字 | `crates/editroom-mcp/src/{download.rs,engine.rs 的 download 部分}`、`scripts/mcp-smoke.*`、`scripts/test-flake-hunt.sh`、`crates/editroom-media/src/{engine.rs,video.rs}`、`spikes/*/README.md`、`docs/ARCHITECTURE.md` |
| R 渲染 | `render4` / `team/render-parity4` | 倒放缓冲覆盖无 alpha 的 HEVC 与预览播放；跨平台 spill 目录；Apple Log 显式转换（移植原版 `Engine/SourceColor.swift`）；Indic/Thai 等 shaping 验证；HDR 工程输出可行性 | `crates/editroom-render/src/**`（除 `export.rs`）、`crates/editroom-editor/src/preview.rs`、`crates/editroom-app/src/backend/preview_worker.rs` |
| A 分析 | `analysis4` / `team/analysis-parity4` | 流式抽音频+墙钟超时；更多 whisper.cpp 模型与第二种 flavor 基准（WER/CER/RTF/RSS）；CLIP 标签集扩展与评估；`taggerUrl` 回环实跑 | `crates/editroom-analysis/**`（除 `tags.rs` 的 `kill_process_group`）、`crates/editroom-settings`（仅新增 `analysis.*` 键时）、`scripts/analysis-*` |
| P 平台 | `platform4` / `team/platform-parity4` | Linux `smoke.sh` 走 Xvfb 抓图并转绿、colima 完整 8 门禁、Linux 打包、Wayland、Xvfb E2E；Windows 静态修复与交叉检查 | `scripts/{smoke.sh,linux-*.sh,package-*}`、`spikes/a-video-to-gpui/src/sysinfo.rs`、`crates/editroom-export/src/ffmpeg.rs` 的查找函数、`crates/editroom-app/src/cli.rs` 路径、`crates/editroom-magic/src/history.rs` 路径、`crates/editroom-mcp/src/util.rs` 路径、`crates/editroom-analysis/src/tags.rs` 的非 Unix 进程组、`docs/PLATFORM.md` |

需要清单外文件时停下来在报告里说明，不要自己改。

## 本机做不了 / 需要 Owner 的项（保持待办，如实标注）

| 项 | 阻塞原因 |
| --- | --- |
| issue 3 音频输出延迟的绝对校准 | 需要物理测量（手机录像或虚拟回环音频设备） |
| 内置扬声器音画同步、Audio Scrubbing 可听性 | 系统默认输出是 ToDesk Virtual Audio 且静音；切换默认输出属于改系统设置，且需要人到机器前听 |
| issue 4 / issue 11 的 Windows 实机 | 没有机器；只做静态修复与交叉检查 |
| HDR 工程输出、Apple Log 自动检测 | R 路给可行性与最小路径结论；ffprobe 8.1 读不到 Apple Log 标记 |
