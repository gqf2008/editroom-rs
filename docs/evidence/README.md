# evidence — Phase 0 验收证据

每一项验收对应这个目录里的文件。所有命令都在同一台机器上执行（Apple M4，10 核，16 GB，macOS 27.2.1，Rust 1.100.0，
FFmpeg 8.1；明细见 `environment.txt`）。

| 验收项 | 证据 | 怎么来的 |
| --- | --- | --- |
| `cargo build --workspace -j 8` → 0 | `gates/summary.txt` 的 `build` 行、`gates/build.log` | `LOG_DIR=docs/evidence/gates scripts/gates.sh` |
| `cargo test --workspace -j 8` → 0 | `gates/summary.txt` 的 `test` 行、`gates/test.log` | 同上 |
| `cargo clippy --workspace --all-targets -j 8 -- -D warnings` → 0 | `gates/summary.txt` 的 `clippy` 行、`gates/clippy.log` | 同上 |
| `cargo fmt --all -- --check` → 0 | `gates/summary.txt` 的 `fmt` 行、`gates/fmt.log`（空文件即无差异） | 同上 |
| `editroom-app` 在 macOS 上开出 GPUI 窗口、渲染非空白 | `editroom-app-window.png`、`gates/smoke.log` | `scripts/smoke.sh`（应用自己离屏渲染并数颜色）；见下节 |
| Spike A 跑过、数字已记录 | `spike-a-run.log`（`run_all.sh` 的输出 + 每个运行的整份报告） | `spikes/a-video-to-gpui/run_all.sh` |
| Spike B 跑过、数字已记录 | `spike-b-run.log`、`spike-b-timer-frame.png`（它存下的一帧） | `spikes/b-audio-sync/run_all.sh` |
| 多次运行之间的出入 | `earlier-runs/` | 同样的命令在此之前的几轮 |
| 独立评审怎么组织的 | `review-brief.md`、`../REVIEW-P0.md` | 四个评审代理各拿一份任务书 |
| 机器与环境 | `environment.txt` | 收集时执行的系统命令，见文件内容 |

`gates/summary.txt` 是 `scripts/gates.sh` 的完整标准输出：先列日期、HEAD、工具链和 target 目录，然后每条门禁一行
（名称、退出码、耗时、命令），最后一行是 `GATES GREEN` 或 `GATES FAILED`。四条必需门禁之后还有五条补充门禁
（`evidence` 特性的构建与 clippy、公开 API 快照、重复台账及其自测、冒烟），它们也必须都是 0。

## 关于窗口证据图：为什么不是 `screencapture`

验收条件写的是「用 `screencapture` 截图」。执行这次任务时会话一直是**锁屏**状态
（`ioreg` 里 `CGSSessionScreenIsLocked = true`，自 2026-12-17 19:05:28 起；显示器处于休眠），此时：

- `screencapture -l <窗口号> <文件>` 返回 `could not create image from window`（退出码 1）；
- `screencapture -x <文件>` 得到一张全黑图（2940×1912）；
- 窗口本身是开着的：`CGWindowListCopyWindowInfo` 能列出 `owner=editroom-app name=editroom-rs` 的窗口，有正常的位置和大小。

所以证据图改用应用自己的渲染器：`editroom-app --capture <png>`（`evidence` 特性）打开同一个窗口，
用 GPUI / Metal 离屏渲染 5 帧，把最后一帧写成 PNG，并由程序自己数颜色（少于 12 种判为空白，退出码 3）。
这张图（2240×1522 像素，766 种颜色）证明的是「GPUI 窗口能开、Metal 渲染内容正确、文字正常」；**它不是屏幕截图**。

「窗口真的显示在屏幕上」需要在未锁屏的会话里补证，命令已经写好但没有跑通过：

```bash
scripts/capture-window.sh docs/evidence/editroom-app-screencapture.png
```

它开窗、等窗口出现、`screencapture -l <窗口号>`、关窗。见 `docs/ARCHITECTURE.md` §9 U1 与 `docs/issues/` 第 2 条。

## 这一轮测量的两个前提

- **会话锁屏、显示器休眠。** GPUI 在窗口被遮挡时暂停它的刷新回调，锁屏时等于全部暂停（上屏模式在测量窗口内一次回调都没有）。
  所以两个 spike 的 GPUI 数字都来自离屏模式（`offscreen` / `timer`）：同一套布局、绘制、上传、渲染代码，由定时器或紧凑循环驱动，
  再用 `Window::render_to_image` 读回。真实上屏的数字没有测到。
- **不是空载。** 机器上还有别的会话和后台进程；测量期间本仓库没有编译任务，同一会话的代理进程自己占一个核的 10–15%。没有做隔离。

## 显示器

内建 13.6" Liquid Retina：面板 2560×1664 物理像素，当前缩放模式下是 1470×956 逻辑点、2940×1912 backing 像素。
4K 片源在这块屏上放不到 1:1，Spike A 里 4K 的画布是 2940×1726 像素（上传的仍是完整的 3840×2160 帧）。
