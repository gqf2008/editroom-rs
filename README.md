# editroom-rs

用 **Rust + GPUI** 复刻开源 macOS 视频编辑器 [Editroom](https://github.com/robbietilton/Editroom)（MIT），
做成跨平台桌面应用：先 macOS，再 Linux / Windows。

**当前状态：版本 0.1.0 已发布（2026-12-22，tag `v0.1.0`，推送至本机 walgit `origin`）**，
见 [`docs/RELEASE.md`](docs/RELEASE.md)。功能对照见 `docs/FULL-PARITY.md`（含已知降级与未移植项）；平台验证状态与未验证项见
[`docs/PLATFORM.md`](docs/PLATFORM.md)，已知限制见 [`CHANGELOG.md`](CHANGELOG.md)。

默认（无参数）启动真实编辑器（空工程 `Editor::empty()`）；
`--open` / `--new` / `--import` 同样走 `editroom_editor::Editor` + `Playback`。对齐原版的只读 demo 外壳仅由显式 `--demo`
启用（`scripts/smoke.sh`、`scripts/ui-align.sh` 调用时带 `--demo`）；`--demo` 与工程/导出参数同时出现会报错。

## 安装与运行（用户）

> 0.1.0 发布产物清单、最终 SHA-256 与已验证范围见 [`docs/RELEASE.md`](docs/RELEASE.md)，
> 逐平台验证状态/未验证项见 [`docs/PLATFORM.md`](docs/PLATFORM.md)。

- **macOS**（arm64、macOS 13+；本机 macOS 27.2.1 验证，未在从未安装 Homebrew 的实体 Mac / x86_64 / 较旧系统上验证）：
  打开 `Editroom-0.1.0-macos-arm64.dmg`，把 `Editroom.app` 拖入 Applications 后双击运行（Developer ID 签名 +
  Apple 公证/装订，`spctl` 为 Notarized Developer ID）。包内自带 LGPL FFmpeg 与 `ffmpeg`/`ffprobe`，不需要安装 Homebrew。
- **Linux**（Ubuntu 24.04 arm64、glibc 2.39 容器验证；x86_64/其它发行版/旧 glibc/Wayland 桌面未验证，FUSE 直接运行未验证）：
  运行 `Editroom-0.1.0-aarch64.AppImage`（可用 `--appimage-extract-and-run` 规避无 FUSE 环境），或解压
  `Editroom-0.1.0-linux-aarch64.tar.gz` 后运行 `Editroom-0.1.0-aarch64.AppDir/AppRun`。
  包内自带非系统共享库、FFmpeg CLI、23 个随包库许可全文与其它许可/来源文件，不需要系统 FFmpeg。
- **Windows**（**未在 Windows 实机验证**，构建与打包脚本仍是草稿）：若已产出 zip，解压
  `Editroom-<version>-windows-x64.zip` 后双击 `Editroom.exe`；实机验收清单见
  [`docs/WINDOWS-VALIDATION.md`](docs/WINDOWS-VALIDATION.md)。当前不能确认 Windows 构建可用。
- **开发者**：仍可从源码运行 `cargo run -p editroom-app`（构建前提与命令见下节与 `AGENTS.md` §11）。

## 从哪里开始

| 想做什么 | 看哪里 |
| --- | --- |
| 了解怎么协作、构建、跑门禁 | [`AGENTS.md`](AGENTS.md)（`CLAUDE.md` 只是入口） |
| 了解架构、媒体引擎设计、分期路线图与验收标准 | [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) |
| 查原版某个功能 / 文件在 Rust 版里怎么处理 | [`docs/REFERENCE-MAP.md`](docs/REFERENCE-MAP.md) |
| 查 Phase 0 的评审结论 | [`docs/REVIEW-P0.md`](docs/REVIEW-P0.md) |
| 查 Phase 0 的验收证据（门禁日志、窗口图、性能数字） | [`docs/evidence/`](docs/evidence/README.md) |
| 了解为什么做了某个选择 | [`docs/decisions.md`](docs/decisions.md) |
| 查看发版流程、产物清单与发布前检查 | [`docs/RELEASE.md`](docs/RELEASE.md) |
| 查看跨平台验证状态、打包与未验证项 | [`docs/PLATFORM.md`](docs/PLATFORM.md) |
| 查看版本变更/已知限制与第三方 Rust 依赖声明 | [`CHANGELOG.md`](CHANGELOG.md)、[`docs/THIRD-PARTY-RUST.md`](docs/THIRD-PARTY-RUST.md) |

## 构建

前置条件与已知坑（Rust 1.100.0、Metal 工具链、FFmpeg、`font-kit`、外盘 target 目录）都写在 `AGENTS.md` §11。

```bash
scripts/gen-demo-media.sh   # 生成 demo 外壳用的 .media/demo 素材（测试数据，不入库）
scripts/gen-test-media.sh   # 生成 CLI/证据用的 .media/clip-a/b/c、music.m4a、voice.wav
scripts/gates.sh            # build → test → clippy → fmt，逐条打印退出码
scripts/smoke.sh            # editroom-app --demo 开窗并渲染出一帧非空白画面（需 .media/demo）
cargo run -p editroom-app   # 真实编辑器（空工程）
cargo run -p editroom-app -- --demo   # 对齐原版的只读 demo 外壳
```

带真实工程运行（GPUI 窗口，完整交互/快捷键/菜单/拖拽/导出面板；先按上面生成 `.media` 测试素材）：

```bash
cargo run -p editroom-app -- --new --import .media/clip-a.mp4 --import .media/music.m4a --append
cargo run -p editroom-app -- --open cut.room
```

脚本化与无窗口导出（同一套 `Args`：`--import` 可重复；`--select` 在 `--split` 之前按当前片段索引生效，
`--trim` 的索引在 split 之后并连同链接组（音画）一起裁；`--marker <sec>:<name>` 可重复；`--save` 写 `.room`；
目标文件已存在时必须加 `--overwrite`，导出写同目录临时文件后原子 rename，绝不覆盖工程文件或源素材）：

工程有可见字幕轨时，headless `--export` 走与导出面板/MCP 导出相同的合成管线并绘制字幕（转写来自 `analysis.cacheDir` 缓存，或按 `analysis.*` 设置用本地 whisper CLI 新转写；字幕轨隐藏或没有转写时不画字幕、保持简单导出路径）。注意：缓存未命中时导出与 MCP `get_frame` 会同步等待本地转写（每个素材上限 `analysis.whisperTimeoutSecs`，没有调用级超时）；绘制字幕时 headless 输出改走合成导出的 H.264 High 重编码，不再是简单路径的 stream-copy。

```bash
editroom-app --new --import .media/clip-a.mp4 --import .media/clip-b.mp4 --append \
  --select 0 --split 2.0 --marker 1.0:Intro --trim 0:tail:1.5 \
  --save cut.room --export out.mp4      # --export 无窗口运行，进度写 stderr，成功 exit 0
editroom-app --open cut.room --export out.mp4 --overwrite   # 替换已有导出
editroom-app --open cut.room --at 1.0 --capture shot.png       # 需要 --features evidence
editroom-app --open cut.room --play --capture playing.png      # 播放中截图（Playback 真实解码帧）
scripts/p1-evidence.sh               # 一条命令重跑 P1 证据（媒体→时间线→导出→ffprobe→截图）
```

P1 验收证据与说明见 [`docs/evidence/p1/`](docs/evidence/p1/README.md)：`a_media_library.png`、
`b_timeline.png`、`c_playback.png`、`d_ffprobe.txt`、`chain.log`、`summary.txt`。

## 工作区

| crate / 目录 | 内容 |
| --- | --- |
| `crates/editroom-app` | GPUI 桌面壳：`backend/editor.rs`（`Editor` + `Playback` 快照映射、后台 import/open/save）、`content.rs`（命令表、键位、时间线鼠标、对话框、未保存确认、导出/覆盖确认）、`cli.rs`（脚本化链与 headless 导出）、`capture.rs`（`Args` 与离屏截图）、`backend/real.rs`（`--demo` 的 demo 外壳） |
| `crates/editroom-platform` | app 的平台垫片：需要 `unsafe`/Objective-C 的 macOS Dock 图标设置（`editroom-app` 保持 `forbid(unsafe_code)`）；其他平台 no-op |
| `crates/editroom-editor` | 界面无关的编辑器内核：文档会话、撤销栈、媒体缓存、工程存取、导出任务 |
| `crates/editroom-project` | 工程文档模型与剪辑操作，JSON 与原版 `.room`/`.cutplay` 互读 |
| `crates/editroom-media` | 媒体引擎（探测、解码、播放、波形） |
| `crates/editroom-export` | 导出（规划与 ffmpeg 执行） |
| `spikes/a-video-to-gpui` | Spike A：FFmpeg 软件解码 → GPUI 窗口逐帧渲染的 FPS、CPU%、耗时分布 |
| `spikes/b-audio-sync` | Spike B：cpal 播放 + GPUI 播放头，60 秒音画同步误差 |
| `scripts/` | 门禁、冒烟、窗口取证、公开 API 快照、重复实现台账 |
| `docs/` | 架构、参照映射、决策、评审、证据 |

## 参照物（只读）

- 原版：`/Volumes/DataExt/GitHub/Editroom`（Swift / AppKit / AVFoundation，MIT）
- 硬解参照：`/Volumes/DataExt/GitHub/aerodesk`（Rust 远程桌面，FFmpeg / VideoToolbox / D3D11VA / VAAPI）

## 许可证

MIT。编解码只用 FFmpeg（LGPL-2.1+，动态链接或独立进程），不链接任何 GPL 组件；义务清单见 `docs/ARCHITECTURE.md` §8。
应用图标来自原版 Editroom 的 `AppIcon.appiconset`（MIT，Copyright (c) 2026 Wonder Assembly LLC），
来源与许可全文见 `crates/editroom-app/assets/app-icon/README.md`。
