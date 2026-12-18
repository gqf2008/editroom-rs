# P2 e2e-parity — 交互 E2E 与播放指标交付报告

分支：`team/e2e-parity`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/e2e-parity`，基于 `main def7308`）。
范围：`scripts/e2e-p2.sh`、`scripts/playback-metrics.sh`（新）、
`crates/editroom-media/examples/player_bench.rs`（最小增量：JSON 增加 `frames_decoded` /
`lateness_samples` / `unsupported_clips`）、`docs/E2E.md`、`docs/evidence/p2/e2e/**`。
不改其它 crate 源码，不改 `docs/FULL-PARITY.md`。无新增第三方依赖。
未 push / 未合并 / 未派生下级代理。

## 写前检索 / 复用结论

| 能力 | 既有实现（file:line） | 结论 |
| --- | --- | --- |
| 脚本化窗口驱动 / 指令解析 / 断言 | `crates/editroom-app/src/script.rs:48`（`ScriptStep`）、`:119`（`parse_script`）、`:468`（runner） | 直接复用 `editroom-app --script`；本次只给 `scripts/e2e-p2.sh` 加 `E2E_OUT_DIR` 与树状态快照，未改 app 源码 |
| E2E 会话快照 | `crates/editroom-app/src/backend/editor/wave1.rs:1373` `script_state` | 复用；`assert` 路径文档见 `docs/E2E.md` §2.3 |
| 交互 E2E 场景 | `scripts/e2e-p2.sh`（现有 89 步） | 复用并在干净树重跑，证据落到 `docs/evidence/p2/e2e/` |
| 播放统计 | `crates/editroom-media/src/player.rs:25` `PlayerStats`、`:399` `Player::stats` | 复用；`player_bench` 原本已打印大部分字段，仅补 `frames_decoded` / `lateness_samples` / `unsupported_clips` |
| 播放基准驱动程序 | `crates/editroom-media/examples/player_bench.rs`（已支持 `--timeline`、`--backend`、`--seconds`） | 复用，不新建第二份 benchmark 示例；新增 `scripts/playback-metrics.sh` 只做编排（素材、release 构建、4 组运行、日志/JSON 汇总） |
| 真上屏截图 | `scripts/capture-window.sh`（`screencapture -x -o -l <windowid>`） | 直接复用，产物放 `docs/evidence/p2/e2e/editroom-app-screencapture.png` |
| 门禁/索引 | `scripts/gates.sh`、`scripts/api-snapshot.sh`、`scripts/dup-ledger.py` | 复用；未新增近似实现（`dup-ledger --check`、`--selftest` 均 0） |

## 提交

- `0043370` feat(scripts): playback metrics script and E2E output dir override
- `e8f6225` fix(scripts): snapshot HEAD/uncommitted before writing evidence output
- `2b0463a` docs(evidence): P2 E2E log (89 steps), 8 offscreen shots, playback metrics, real window capture
- 本报告与 `docs/E2E.md`、`scripts-smoke.log`、gates 证据见后续提交（`git log -- docs/E2E.md docs/evidence/p2/e2e/REPORT.md`）

## 1. 交互 E2E（干净树）

- 树状态：HEAD `e8f622572d16ff7d7b4f688aa87aeeb89aa30f82`，运行前 uncommitted files **0**（`e2e.log` 头部记录；`.media` 是 git-ignored 测试素材软链，不计入）。
- 命令：`CARGO_JOBS=4 E2E_OUT_DIR=docs/evidence/p2/e2e scripts/e2e-p2.sh`。
- 退出码：**0**；stderr：`editroom-app: script OK (89 step(s))`，89 条 `script [NN] ok`；stdout bytes **0**。
- 会话锁屏状态（日志头部）：**unlocked**。全部截图仍为 `Window::render_to_image` 离屏 PNG（2940×1846，8 张，各 11k–26k 色，非空白检查通过）。
- 导出校验（日志内 ffprobe/ebur128）：
  - `out_vertical.mp4`：h264 1080×1920、aac 48000 Hz stereo、duration 7.500000 s、size 520889 B；ebur128 积分响度 **−14.0 LUFS**（请求 −14）。
  - `out_range.mp4`（in=1 s, out=3 s，重编码路径）：h264 1080×1920、aac、duration **2.000000 s**、size 457395 B。
- 调色预览像素证据：`compare-shot 03_before_grade 0.2` → mean abs diff **2.034**（阈值 0.2）。
- 8 张截图（`docs/evidence/p2/e2e/shots/`）：`01_initial.png`、`02_after_trim.png`、`03_before_grade.png`、`04_after_grade.png`、`05_transition_text.png`、`06_magic_preview.png`、`07_export_sheet.png`、`08_final.png`。
- 与 `docs/evidence/p2/ui/shots/` 对照：5 张字节相同（02/03/04/05/06），01/07/08 不同（同一场景在主分支 `def7308` 上重跑，属于当前 HEAD 的截图）；本目录的 8 张为本轮刷新结果，未改动 `docs/evidence/p2/ui/`。
- 步骤与覆盖对照见 `docs/E2E.md` §3。E2E 的合成导出在 debug 构建下逐帧 CPU 合成（1080×1920），只作正确性证据，不是性能数字。

## 2. 播放质量指标（PlayerStats）

- 树状态：HEAD `e8f622572d16ff7d7b4f688aa87aeeb89aa30f82`，运行前 uncommitted files **0**；会话锁屏状态：**unlocked**。
- 命令：`CARGO_JOBS=4 scripts/playback-metrics.sh` → 退出码 **0**（4 组运行）。
- 机器：Mac16,12 · macOS 27.2.1 · Apple M4 · 10 逻辑核 · 16 GB RAM · rustc/cargo 1.100.0。
- 负载与时间线（每组 `--seconds 10`，总长 32 s）：
  - `1080p_3clip`：`.media/demo/dillama-arrival.mp4` 12 s + `dillama-fence.mp4` 10 s + `dillama-jump.mp4` 10 s（均 1920×1080 H.264@24）。
  - `720p_3clip`：`.media/clip-a.mp4` 12 s + `clip-c.mov` 8 s + `clip-a.mp4` 12 s（1280×720：H.264@30 / HEVC@25 / H.264@30）。
- 后端：requested `software` 与 `videotoolbox`，两次 `backend_actual` 均为所请求后端（`fallback_reason=null`）。
- 口径：`PlayerStats` 自 `Player::open` 起单调计数（含 play 前解码 lead-in 与 10 s 播放窗口）；
  `silent: true`（音频管线/ring/cpal 回调真实计数 underrun，设备收到全零采样，主时钟为系统墙钟）；
  2 个 player worker 线程（audio render、video）+ CoreAudio 回调线程 + bench 主线程 60 Hz 轮询；
  `cpu_percent` 为播放窗口内进程级 `getrusage` / wall；lateness = `max(0, now − 帧排定时刻)`，
  `frames_late` = 晚于时间槽（>1 帧间隔）。详见 `docs/E2E.md` §4.3。

| run | backend_actual | frames_decoded | frames_shown | shown_fps_avg | frames_late | audio_underruns | lateness p50 / p95 / max (ms) | cpu% (process) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | ---: |
| 1080p_3clip / software | software | 246 | 240 | 24.00 | 1 | 1 | 0.66 / 2.42 / 49.72 | 34.4 |
| 1080p_3clip / videotoolbox | videotoolbox | 246 | 240 | 24.00 | 3 | 1 | 5.19 / 9.15 / 137.99 | 14.4 |
| 720p_3clip / software | software | 308 | 301 | 30.09 | 0 | 0 | 0.47 / 1.18 / 12.93 | 13.7 |
| 720p_3clip / videotoolbox | videotoolbox | 308 | 301 | 30.09 | 2 | 0 | 0.74 / 1.19 / 87.68 | 9.7 |

说明：1080p 两组的 `audio_underruns=1` 发生在启动阶段（stderr：`editroom-media: audio stream error: A buffer underrun or overrun occurred.`），720p 为 0；`lateness_samples` 分别为 240 / 240 / 301 / 301，与 `frames_shown` 一致。每次只跑 10 s、每组仅 1 次，不是统计均值；`frames_decoded` 比 `frames_shown` 多 6–7 帧是 lead-in/预解码。
原值：`docs/evidence/p2/e2e/playback.log`（环境、ffprobe、原始 stderr、RESULT_JSON、汇总表）与 `docs/evidence/p2/e2e/playback.json`。

## 3. 真上屏与锁屏

- 锁屏状态观测（`ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - -`）：
  - 16:44 +0800 含 `CGSSessionScreenIsLocked: true` → **locked**；
  - 16:53 +0800 该键消失（`UserIsActive` 断言存在）→ **unlocked**；
  - 之后 E2E（16:58）与播放指标（16:57）运行时均为 unlocked。
- `screencapture -x <target>` 在解锁后 exit 0（2940×1912 PNG，3,091,076 B）；整屏图只用于确认可用性，因包含整个桌面未入库并已删除。
- 真上屏窗口图：`CARGO_JOBS=4 scripts/capture-window.sh docs/evidence/p2/e2e/editroom-app-screencapture.png` → exit **0**，`CAPTURE OK: window 64564`，输出 **2940×1846 PNG（420,912 B）已入库**。抓取对象是 `--demo` 对齐壳窗口（脚本固定 `--demo`），不是真实 editor 工作区；非离屏，走真实 `screencapture -x -o -l <windowid>`。
- 原始记录：`docs/evidence/p2/e2e/screencapture.log`。
- 未做：真实 editor（打开工程）窗口的屏幕抓图；解锁环境下的可听输出音画同步测量（见 §7）。

## 4. 其它脚本冒烟（退出码）

在 HEAD `2b0463a`、干净树（uncommitted files 0；未跟踪的本地 `.media` 测试素材软链不计，与 `gates.sh` 口径一致）上运行，原始输出摘要见 `docs/evidence/p2/e2e/scripts-smoke.log`。

| 脚本 | 命令 | 退出码 | 结论/备注 |
| --- | --- | ---: | --- |
| `scripts/smoke.sh` | `CARGO_JOBS=4 scripts/smoke.sh` | 0 | `SMOKE OK: window rendered a non-blank frame`（2940×1846，202542 色） |
| `scripts/mcp-smoke.sh` | `MCP_SMOKE_LOG=<target>/mcp-smoke.log CARGO_JOBS=4 scripts/mcp-smoke.sh` | 0 | `MCP SMOKE OK: 210 checks passed`；日志写到临时路径，未覆盖已入库 `docs/evidence/p2/mcp/mcp.log` |
| `scripts/p1-evidence.sh` | `CARGO_JOBS=4 scripts/p1-evidence.sh` | 0 | `P1 EVIDENCE OK`；改写的 `docs/evidence/p1` 已 `git checkout --` 还原，无残留 diff |
| `scripts/ui-align.sh` | `CARGO_JOBS=4 scripts/ui-align.sh` | 0 | `UI-ALIGN OK`；改写的 `docs/evidence/ui-alignment` 已还原 |
| `scripts/magic-evidence.sh` | `CARGO_JOBS=4 scripts/magic-evidence.sh` | 0 | `MAGIC EVIDENCE OK`；改写的 `docs/evidence/p2/magic` 已还原 |
| `scripts/gates.sh` | `CARGO_JOBS=4 LOG_DIR=docs/evidence/p2/e2e/gates scripts/gates.sh` | 0 | 干净树全绿，见 §5 |

## 5. 门禁（干净树）

在干净树（HEAD `694183d`，uncommitted files **0**，本 worktree 自己的 target dir
`/Volumes/DataExt/tmp/cargo-targets/e2e-parity-0c81403c`）上运行
`CARGO_JOBS=4 LOG_DIR=docs/evidence/p2/e2e/gates scripts/gates.sh`，全部退出码 0，
`GATES GREEN`；日志与汇总在 `docs/evidence/p2/e2e/gates/`。
（同一份代码在证据提交 `2b0463a` 的干净树上也跑过一次全绿；下面是最终文档提交后的复跑数字，target 已热。）

| gate | 退出码 | 耗时 | 命令 |
| --- | ---: | ---: | --- |
| build | 0 | 0s | `cargo build --workspace -j 4` |
| test | 0 | 28s | `cargo test --workspace -j 4` |
| clippy | 0 | 1s | `cargo clippy --workspace --all-targets -j 4 -- -D warnings` |
| fmt | 0 | 1s | `cargo fmt --all -- --check` |
| build-evidence | 0 | 0s | `cargo build -p editroom-app --features evidence -j 4` |
| clippy-evidence | 0 | 0s | `cargo clippy -p editroom-app --features evidence --all-targets -j 4 -- -D warnings` |
| api-snapshot | 0 | 0s | `scripts/api-snapshot.sh --check` |
| dup-ledger | 0 | 1s | `python3 scripts/dup-ledger.py --check` |
| dup-selftest | 0 | 0s | `python3 scripts/dup-ledger.py --selftest` |
| smoke | 0 | 4s | `scripts/smoke.sh` |

summary: `build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0`，`GATES GREEN`。

## 6. 证据文件清单（`docs/evidence/p2/e2e/`）

- `e2e.log` — 干净树 E2E 运行：命令、脚本全文、stderr、导出 ffprobe/ebur128、截图清单。
- `shots/01_initial.png` … `shots/08_final.png` — 8 张离屏全分辨率截图（2940×1846）。
- `playback.log` / `playback.json` — 4 组播放指标（环境、ffprobe、原始输出、JSON 数组）。
- `screencapture.log` — 锁屏状态观测与真上屏抓图记录。
- `editroom-app-screencapture.png` — 真实上屏窗口截图（`--demo` 壳，2940×1846）。
- `scripts-smoke.log` — 其它脚本冒烟的命令/退出码/尾部输出。
- `gates/summary.txt` + `gates/*.log` — 干净树门禁日志。
- 说明文档：`docs/E2E.md`（脚本语法、覆盖表、播放口径与复跑命令、未验证项）。

## 7. 未验证项 / 限制（如实）

1. **可听输出 / 设备时钟下的音画同步**：`player_bench` 固定 `silent: true`（设备全零输出、墙钟主时钟）；真实扬声器/蓝牙设备下的 underrun 与音画同步未测。虽然本次补到了解锁会话的真上屏窗口图，但没有做「真上屏 + 可听」的播放同步测量。
2. **真上屏的呈现帧率/present 延迟**：player_bench 是离屏 60 Hz 轮询；不含 GPUI display link、`nextDrawable` 等待与 present，不能外推为上屏帧率结论。
3. **真实 editor 工作区窗口截图**：`capture-window.sh` 只启动 `--demo` 壳；带工程的真实 editor 窗口屏幕抓图未做。
4. **E2E 合成性能**：E2E 导出在 debug 构建下全分辨率 1080×1920 逐帧 CPU 合成，仅验证正确性（尺寸/时长/响度/像素差）；release 合成帧耗时见 `docs/evidence/p2/render/REPORT.md`。
5. **样本量**：每个播放负载/后端只跑 1 次 10 s，未做多次运行统计；1080p 启动阶段 `audio_underruns=1` 未做多次复现分离。
6. **平台**：仅在 macOS 27.2.1 / Apple M4（Metal、VideoToolbox）验证；Linux/Windows 未验证。
7. **锁屏限制**：本会话 16:44 时锁屏、16:53 后解锁；锁屏期间未做的真上屏抓图已在解锁后补做（`--demo` 壳），但无头/离屏证据不依赖锁屏状态。
