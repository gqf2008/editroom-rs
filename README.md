# editroom-rs

用 **Rust + GPUI** 复刻开源 macOS 视频编辑器 [Editroom](https://github.com/robbietilton/Editroom)（MIT），
做成跨平台桌面应用：先 macOS，再 Linux / Windows。

**当前阶段：P1**——`editroom-project` / `editroom-media` / `editroom-export` / `editroom-editor` 内核，
以及接上真实编辑会话的 GPUI 桌面壳（`editroom-app`）。默认无参数或 `--demo` 运行对齐原版的 demo 画面（`scripts/smoke.sh`、
`scripts/ui-align.sh` 依赖它）；`--open` / `--new` / `--import` 走 `editroom_editor::Editor` + `Playback`。

## 从哪里开始

| 想做什么 | 看哪里 |
| --- | --- |
| 了解怎么协作、构建、跑门禁 | [`AGENTS.md`](AGENTS.md)（`CLAUDE.md` 只是入口） |
| 了解架构、媒体引擎设计、分期路线图与验收标准 | [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) |
| 查原版某个功能 / 文件在 Rust 版里怎么处理 | [`docs/REFERENCE-MAP.md`](docs/REFERENCE-MAP.md) |
| 查 Phase 0 的评审结论 | [`docs/REVIEW-P0.md`](docs/REVIEW-P0.md) |
| 查 Phase 0 的验收证据（门禁日志、窗口图、性能数字） | [`docs/evidence/`](docs/evidence/README.md) |
| 了解为什么做了某个选择 | [`docs/decisions.md`](docs/decisions.md) |

## 构建

前置条件与已知坑（Rust 1.100.0、Metal 工具链、FFmpeg、`font-kit`、外盘 target 目录）都写在 `AGENTS.md` §11。

```bash
scripts/gen-demo-media.sh   # 生成桌面壳 demo 用的 .media/demo 素材（测试数据，不入库）
scripts/gates.sh            # build → test → clippy → fmt，逐条打印退出码
scripts/smoke.sh            # editroom-app 开窗并渲染出一帧非空白画面
cargo run -p editroom-app   # 对齐原版的 demo 外壳（或 --demo）
```

带真实工程运行（GPUI 窗口，完整交互/快捷键/菜单/拖拽/导出面板）：

```bash
cargo run -p editroom-app -- --new --import clip-a.mp4 --import music.m4a --append
cargo run -p editroom-app -- --open cut.room
```

脚本化与无窗口导出（同一套 `Args`：`--import` 可重复；`--select` 在 `--split` 之前按当前片段索引生效，
`--trim` 的索引在 split 之后；`--marker <sec>:<name>` 可重复；`--save` 写 `.room`）：

```bash
editroom-app --new --import a.mp4 --import b.mp4 --append \
  --select 0 --split 2.0 --marker 1.0:Intro --trim 0:tail:1.5 \
  --save cut.room --export out.mp4      # --export 无窗口运行，进度写 stderr，成功 exit 0
editroom-app --open cut.room --at 1.0 --capture shot.png       # 需要 --features evidence
editroom-app --open cut.room --play --capture playing.png      # 播放中截图（Playback 真实解码帧）
```

## 工作区

| crate / 目录 | 内容 |
| --- | --- |
| `crates/editroom-app` | GPUI 桌面壳：`backend/editor.rs`（`Editor` + `Playback` 快照映射）、`content.rs`（命令表、键位、时间线鼠标、对话框、导出面板）、`cli.rs`（脚本化链与 headless 导出）、`capture.rs`（`Args` 与离屏截图）、`backend/real.rs`（demo 外壳） |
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
