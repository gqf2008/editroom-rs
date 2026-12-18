# P1 evidence — `team/app-wiring` 修复后的证据

本目录由 `scripts/p1-evidence.sh` 一条命令重建（素材 → 构建 evidence 特性 → CLI 编辑链 → 导出 →
ffprobe → 离屏截图），门禁汇总由 `CARGO_JOBS=4 LOG_DIR=docs/evidence/p1 scripts/gates.sh`
写入 `summary.txt`。精确命令、cwd、`git rev-parse HEAD`、ffprobe 原始输出都在 `chain.log`。

## 验收项映射

| 验收项 | 文件 | 说明（来自 `chain.log` / `d_ffprobe.txt`） |
| --- | --- | --- |
| a. 媒体库导入真实视频 | `a_media_library.png`（2940×1846 PNG） | `editroom-app --new --import .media/clip-a.mp4 --import .media/clip-b.mp4 --import .media/clip-c.mov --import .media/music.m4a --at 0.5 --capture …`；左侧 MEDIA 面板显示 4 个真实素材的缩略图/时长（clip-a 12.0s、clip-b 10.0s、clip-c 8.0s、music 20.0s），capture 程序报告 4050 种颜色（非空白） |
| b. 时间线 ≥3 视频片段 + 音频轨 + 播放头 + 标记 | `b_timeline.png`（2940×1846 PNG） | `--open p1.room --at 1.0 --capture …`；`p1.room` 含 3 个视频素材裁剪出的 4 个视频片段（`clip-a` 0.0s×1.5s 与 2.0s×10.0s、`clip-b` 12.0s×10.0s、`clip-c` 22.0s×8.0s）、V1 链接到 A1 的音频片段（每对音画起止一致）与 A2 的 `music` 20.0s，`markers: [(1.0, 'Intro'), (3.5, 'Beat')]`；截图左侧/时间线可见轨道、波形、两个标记旗与 1.0s 播放头（时间码 `00:00:01:00 / 00:00:50:00`），16172 种颜色 |
| c. 播放中真实解码画面 | `c_playback.png`（2940×1846 PNG） | `--open p1.room --play --capture …`；播放键显示暂停图标（正在播放），时间码随播放推进（本次 `00:00:01:00`，b 中为定格 1.0s；实际值以 `chain.log` 的 c-playback 段为准），监视器显示由 `Playback` 真实解码的一帧（CLI 报告 p1.mp4 同为 H.264 1920×1080@30）；capture 报告非空白（本次 16167 种颜色，见 `chain.log`） |
| d. 导出文件 ffprobe 原始输出 | `d_ffprobe.txt`、`chain.log` 的 `d-ffprobe` 段 | 命令：`ffprobe -v error -show_entries format=format_name,duration,size,bit_rate:stream=index,codec_name,codec_type,width,height,r_frame_rate,avg_frame_rate,sample_rate,channels,duration -of default=noprint_wrappers=1 p1.mp4`。结果：视频 `h264` 1920×1080、`r_frame_rate=30/1`；音频 `aac`、`sample_rate=48000`、`channels=2`；`duration=50.000000`、`size=3454439`、`bit_rate=552710`；容器 `mov,mp4,m4a,3gp,3g2,mj2`（详见 `d_ffprobe.txt`） |
| 门禁日志（header + summary + GATES GREEN） | `summary.txt`、各 `*.log` | `CARGO_JOBS=4 LOG_DIR=docs/evidence/p1 scripts/gates.sh`：header 含时间、HEAD 短 SHA、未提交数、rustc/cargo、`CARGO_TARGET_DIR`；每行一条门禁 exit code；最后一行为 `GATES GREEN` |

`chain.log` 还完整记录了 CLI 编辑链的精确 argv、stdout 字节数（0，stdout 保持干净）、导出 stderr（进度与策略
`Reencode { video_encoder: "h264_videotoolbox" }`）与 `p1.room` 的片段摘要（可以看到 `--trim 0:tail:1.5` 同时把链接的
视频与音频都裁到 1.5s）。

## 怎么重跑

前置：macOS + Metal 工具链、FFmpeg（`ffmpeg`/`ffprobe`，Homebrew 或 PATH）、Rust 1.100.0（见 `AGENTS.md` §11）。
测试素材可由 `scripts/gen-test-media.sh` 生成到 `.media/`（git-ignored 测试数据；脚本在缺失时自动生成）。

```bash
scripts/p1-evidence.sh                                  # 重建本目录的 a/b/c/d 与 chain.log
CARGO_JOBS=4 LOG_DIR=docs/evidence/p1 scripts/gates.sh  # 重建 summary.txt 与逐门禁日志
```

`scripts/p1-evidence.sh` 里的 CLI 链（`cwd` 为仓库根）：

```bash
editroom-app --new --import .media/clip-a.mp4 --import .media/clip-b.mp4 --import .media/clip-c.mov \
  --import .media/music.m4a --append --select 0 --split 2.0 \
  --marker 1.0:Intro --marker 3.5:Beat --trim 0:tail:1.5 \
  --save p1.room --export p1.mp4
```

## 口径与局限（未验证项）

- **截图是离屏渲染，不是 `screencapture`**：三张 PNG 由应用自己的 `--capture`（`evidence` 特性，
  `Window::render_to_image`）离屏渲染 5 帧后写出并数颜色判非空白；它证明窗口布局/绘制/真实素材/播放帧正确，
  不等于屏幕截图。运行 `scripts/p1-evidence.sh` 时本机会话为**未锁屏**（`ioreg -n Root` 里没有
  `CGSSessionScreenIsLocked` 键，见 `chain.log` 的 `lock state: unlocked`）；离屏路径在锁屏时也能跑，但
  「窗口真的显示在屏幕上」未由 `screencapture` 端到端验证。
- **交互、键盘、拖拽没有端到端自动验证**：鼠标修剪/选择/框选、快捷键（包括文本框内 ←/→/Home/End/⌫ 不触发命令）、
  菜单、拖拽导入、未保存确认（Save/Discard/Cancel）与导出覆盖确认的逻辑由纯函数单测 + 后端单测覆盖
  （`confirm::tests`、`state::tests`、`timeline::geometry::tests`、`backend::editor::tests`、
  `content::tests` 等），但没有自动驱动 GPUI 窗口逐项点击/按键的回放证据。
- **Linux / Windows 未验证**：本次只在 macOS 上构建、运行、截图；跨平台（x11/wayland/font-kit）仍按 §11 的说明
  未经机器验证。
- **播放中的截图是抓取时刻的一帧**：`c_playback.png` 的暂停图标与推进后的时间码由 `Playback` 运行状态与时钟给出，
  不是音画同步测量；同步误差/性能数字仍以 `spikes/` 与各自 README 为准。
- `p1.room`、`p1.mp4` 等工作产物在 `CARGO_TARGET_DIR/p1-evidence/`（仓库外），不入库；入库的是本目录的
  全分辨率 PNG、`d_ffprobe.txt`、`chain.log`、`summary.txt` 与门禁日志。
- 本目录的 `summary.txt` 记录的是运行门禁时的 HEAD 与未提交文件数；若之后仅提交证据文件本身，代码内容与
  `chain.log` 的 HEAD 一致，提交后可在干净树上重跑门禁更新。
