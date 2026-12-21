# 解锁会话一次性测量与证据（2026-12-21，`team/unlocked11`）

基线 `main` `e525f7e`；分支 `team/unlocked11`（worktree `.worktrees/unlocked11`）。本目录收集三件事：

1. **Spike B `live` 60 s 复测**（issue 22 残余：按实测刷新间隔推导 lead 之后，在解锁会话里实测
   60 Hz 与 30 Hz 两种刷新状态）；
2. **Spike A 软解 60 s 上屏 `realtime` 对照**（issue 5 ①/③ 补全：spike5 的上屏 `realtime` 60 s
   只有 VideoToolbox，没有同口径的软件解码）；
3. **i18n issue 33 残余：Settings / MCP / 未保存确认面板的四语真窗口镜头**。

## 0. 机器、会话与口径

- 机器：Mac16,12 · Apple M4（10 逻辑核）· 16 GB · macOS 27.2.1（26B131）· Darwin 27.2.0 arm64；
  Rust 1.100.0（`rust-toolchain.toml`）；FFmpeg 8.1；Release 构建。
- 目标目录（worktree 自己的外盘 target）：`/Volumes/DataExt/tmp/cargo-targets/unlocked11-e2e74662`。
- **全部上屏任务期间会话未锁屏**：每轮前后用 `ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - -`
  查 `CGSSessionScreenIsLocked`（见 `logs/session.log`、`i18n-panels/capture.log`），18:28–19:03 的
  Spike B / i18n / Spike A 测量与截图期间都没有出现锁屏；19:20:56 复查时**会话已经锁屏**（此后只剩离屏的
  门禁命令，无上屏任务）。没有改任何系统设置、默认音频设备、语言或 Dock，没有终止或修改 ToDesk。
- **默认输出设备在测量前就是内置「MacBook Air扬声器」**（设备 113，48000 Hz · 2 ch，latency 7.58 ms =
  buffer 256 + device 60 + safety 48 帧；`logs/audio-device-start.txt`），**不是** 12-19 那轮的
  ToDesk Virtual Audio。测量没有切换默认输出。系统输出音量 `true`（静音）；没有耳听验证。
- 机器**非空载**（另一个会话的进程常驻）；本路测量/截图期间不编译、不跑 gates（唯一例外：i18n
  截图的取景时刻，Spike A 的 70 s 片源编码正在后台跑，load 见 §3 与 `i18n-panels/capture.log`
  末尾 `load averages: 14.21 9.08 5.70`——i18n 截图只验非空白与文字，不是性能数字）。每项测量
  前后的 load 与锁屏状态逐条记在日志里。
- 所有上屏测量都是真实窗口（GPUI 刷新回调驱动、`screencapture -l`/spike 自己的窗口），不是离屏；
  离屏数字没有混入这里的上屏结论。
- 每个百分数写明口径：Spike A 的 `进程 CPU%` 是 spike 进程在测量窗口内的 CPU 时间 / 墙钟，一核 =
  100%（整机 1000%）；i18n 不给性能数字。
- 证据清单：`logs/`（Spike B/Spike A 原始日志 + `session.log`）、`i18n-panels/`（脚本、日志、PNG、
  `verify.txt`）、`audio_default.swift`（只读设备信息用的 CoreAudio 属性读取器，取自
  `docs/evidence/p2/wave4-avsync-builtin/`）。

## 1. Spike B `live` 60 s 复测（issue 22 残余）

命令（release 二进制 `/Volumes/DataExt/tmp/cargo-targets/unlocked11-e2e74662/release/spike-b-audio`，
sha256 `3a8754fac05cf6a63e4f967020406d11924cc00a0907e74d75df8d877db72230`；音频夹具从主仓库
`spikes/b-audio-sync/.media/` 复制，sha256 见 `logs/spike-b-media.sha256`）：

```bash
spike-b-audio --json --label beeps-wav-live-u11-r<N> --mode live \
  --input spikes/b-audio-sync/.media/beeps-48000.wav --seconds 60 --warmup 5
```

5 次运行（r1…r5），原始日志 `logs/spike-b-live-r{1..5}.log`；每轮前后锁屏状态与 load 在
`logs/session.log`。结果：

| 轮次 | 刷新状态 | 帧数 | lead ms（来源） | mean | p50 | p95 | p99 | max | drift | 备注 |
| --- | --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| r1 | —（看门狗结束） | — | — | — | — | — | — | — | — | 退出码 2，`measured 0.00 s`，无 `RESULT_ROW` |
| r2 | 60 Hz（漏刷新） | 2671 | 8.34 (measured) | +10.99 | 8.27 | 16.60 | 16.62 | 16.64 | 8.36 | interval p50 16.69、p95 33.43；约 1/5 拍被跳过 |
| r3 | **30 Hz** | 1800 | 16.66 (measured) | +16.50 | 16.53 | 16.62 | 16.64 | 16.65 | 0.03 | 干净 30 Hz 轮 |
| r4 | 60 Hz（漏刷新） | 2820 | 8.33 (measured) | +10.51 | 8.30 | 16.62 | 16.63 | 16.65 | 8.36 | interval p50 16.68、p95 33.39 |
| r5 | **60 Hz** | 3600 | 8.33 (measured) | +8.27 | 8.29 | 8.31 | 8.32 | 8.32 | 0.01 | 干净 60 Hz 轮 |

- 设备：全部 `device = MacBook Air扬声器`（内置扬声器）、48000 Hz、256 帧回调、`latency_ms` 7.583、
  12207–12212 次回调、回调 jitter p95 0.016–0.020 ms / max 0.071–0.089 ms（r2 0.078、r3 0.089、r4 0.072、r5 0.071）。
- **r5（干净 60 Hz）**：lead 由运行时实测帧间隔的中位数（16.67 ms）的一半得到 8.33 ms（`measured`），
  mean +8.27 ms = lead − 0.06，|e| p50 8.29 / p95 8.31 / p99 8.32 / max 8.32，60 s drift +0.01 ms；
  3600 帧 = 每拍一帧。
- **r3（干净 30 Hz）**：lead 16.66 ms（`measured`，33.33/2），mean +16.50 = lead − 0.17，p95 16.62，
  max 16.65，drift +0.03 ms；1800 帧 = 每两拍一帧。这是 issue 22 之后第一次在 60 s 上屏测量里拿到
  30 Hz 分支（12-20 内置扬声器那轮 30 Hz 时 lead 还是写死的 4.167 ms）。
- **r2 / r4**：60 Hz 但有漏拍（2671 / 2820 / 3600 帧），误差双峰（p50 ≈ 8.3、p95 ≈ 16.6 ms），drift 8.36 ms
  来自漏拍在首末十分之一的分布而不是时钟漂移；lead 仍 8.33–8.34 ms。漏拍原因未定位（同时有别的会话）。
- r1 被看门狗按期限结束（报告 `WATCHDOG: the run was ended by its deadline`、
  `spike-b-audio: no complete measurement`、退出码 2，`measured 0.00 s · 50 frames`），**不是结果**，
  保留为日志证据（`check-spike-tables.py` 校验它没有 `RESULT_ROW`）。
- 已写入 `spikes/b-audio-sync/README.md`「解锁会话复测（2026-12-21，issue 22 残余）」，表格由
  `docs/evidence/p2/wave4-tools/check-spike-tables.py` 对每个日志的 `RESULT_ROW` / `RESULT_JSON`
  逐格核对（同时核对 JSON 与行内数字在舍入半格内一致、设备是内置扬声器、`live_lead_source=measured`）。
- 未验证（不变）：物理校准（issue 3 / §9 U2）、显示管线固有延迟、耳听验证、30 Hz 状态的外部原因（issue 43）。

## 2. Spike A 软解 60 s 上屏 `realtime` 对照（issue 5 ①/③ 补全）

spike5 的解锁轮上屏 `realtime` 60 s 只做了 VideoToolbox（3 个 P1 片源）；同一口径的软件解码（`--hwaccel software`）
缺失，本轮补测。70 s 不循环片源由 `spikes/a-video-to-gpui/gen_media.sh --long` 生成（worktree 的
`.media/`，不入库；sha256 见 `logs/spike-a-media.sha256`；生成用时：h264-1080p30 40 s、hevc-1080p30 92 s、
h264-4kp30 232 s、hevc-4kp30 413 s，由 10 s 片源从主仓库复制使脚本跳过）。命令（脚本
`run-spike-a-soft-live.sh`；release 二进制 sha256 `ea70fc3ad554187cfad7ec80c9c02216e04a767f8e6816bb5619d84cb925ec79`）：

```bash
"$BIN" --json --label <clip> --hwaccel software --mode realtime \
  --input spikes/a-video-to-gpui/.media/<clip>.mp4 --seconds 60 --warmup 2
# <clip> = h264-1080p30-70s, h264-4kp30-70s, hevc-4kp30-70s（各 1 次）
```

会话与负载（`logs/session.log`）：每轮前后 `session=unlocked`；load（1 分钟均值）3.56 → 2.69、2.69 → 2.53、
2.53 → 3.42；测量期间本路不编译、不跑别的重负载（机器本身非空载，另一个会话的进程常驻）。日志
`logs/spike-a-soft-live-<clip>.log`（`LIVE_ATTEMPT … attempt=1`，无重试）。

| 片源 | 刷新回调 fps | interval p50 ms | refresh_hz | 窗口活跃 | 显示帧率 | 进程 CPU% | 每帧 CPU ms | shown / received / dropped | 窗口内丢帧率 | lateness p50 / p95 / max ms | 首帧 ms | 峰值 RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: | --- | ---: | ---: |
| h264-1080p30-70s | 32.98 | 33.33 | 60.0 | 0.18 | 29.983 | 41 | 13.6 | 1799 / 1862 / 1 | 0.056% | 0.8 / 1.0 / 1.2 | 122 | 286.8 |
| h264-4kp30-70s | 30.38 | 33.33 | 60.0 | 0.03 | 30.000 | 123 | 41.1 | 1800 / 1862 / 0 | 0.000% | 31.5 / 31.6 / 31.7 | 156 | 810.1 |
| hevc-4kp30-70s | 30.37 | 33.33 | 60.0 | 0.03 | 30.000 | 143 | 47.8 | 1800 / 1862 / 0 | 0.000% | 15.4 / 15.4 / 15.6 | 139 | 896.6 |

口径与读数（表在 README「软解 60 s 上屏」、由 `check-spike-tables.py` 逐格核对；`进程 CPU%` 是 spike 进程在
测量窗口内的 CPU 时间 / 墙钟，一核 = 100%，整机 1000%；`shown/received/dropped` 与 `lateness` 同 spike5 硬解节）：

- **真窗口、已解锁，但实测刷新回调约 30 Hz、窗口非前台**：三次 `refresh_hz` 字段都报显示器 60.0，可是
  `vsync_fps` 只有 30.4–33.0（`interval` p50 33.33 ms ≈ 30 Hz）——**不是 60 Hz**；`window_active_ratio` 只有
  0.03–0.18（前台应用是别的程序：`osascript … frontmost` 看到 Feishu，窗口没有被遮挡，GPUI 给刷新回调、
  `timed_out=false`、`never_painted=false`）。spike5 硬解那 3 行是 60 Hz、`window_active_ratio=1.0`。因此这三行
  **不与 spike5 硬解 60 s 行直接并排**，只说明「30 Hz 刷新下软解 60 s 能跟上」。
- **结果**：30 Hz 刷新下三个片源都是 30.0 fps，1080p H.264 窗口内丢 1 帧（0.056%）、两个 4K30 0 丢帧；
  进程 CPU 41 / 123 / 143%、每帧 CPU 13.6 / 41.1 / 47.8 ms、峰值 RSS 286.8 / 810.1 / 896.6 MiB——与 spike5
  软解离屏 60 Hz 模拟（42.7 / 125.6 / 143.9%、14.2 / 41.9 / 48.0 ms，CPU 口径相同）同量级。
- **lateness**（时间线时钟 − 新帧 pts）：0.8 / 31.5 / 15.4 ms（三种相位；p95 1.0 / 31.6 / 15.4），都在 30 Hz
  一帧 33.3 ms 之内；不含显示管线固有延迟。
- **没有拿到 60 Hz 刷新下的软解 60 s 上屏**：用 System Events 把 spike 窗口设为 frontmost 的短试（`logs/probes/`，
  这些试跑不在 `logs/session.log` 的正式轮记录里）里 `window_active_ratio` 升到 0.78–1.0、`interval` p50 回到
  16.67 ms（60 Hz），但焦点会被别的应用抢回：一次 60 s 试跑（`probes/spike-a-activation-probe-5.log`）是混合的
  40.9 回调/s、活跃 0.54（该轮 `shown 1799` 帧，也佐证当时会话解锁、窗口可绘制），未作为结果。
  没有改任何系统设置；这三个 30 Hz 轮已作为正式结果记录，不把它说成 60 Hz。
- 已写入 `spikes/a-video-to-gpui/README.md`「软解 60 s 上屏 `realtime`（2026-12-21，issue 5 ①/③ 补全）」、
  `docs/ARCHITECTURE.md` §5/§9 U1；`check-spike-tables.py` 新增 `spike_a_soft_live()` 对 `RESULT_JSON` 逐格核对
  （同时校验 `hwaccel=software`、`hw_frames=0`、`sw_frames>0`、`measured_s=60`、`duration_s=70`、未超时/未空白）。

## 3. i18n issue 33：Settings / MCP / 未保存确认面板的四语真窗口镜头

- 范围：issue 33 的「补三面板四语真窗口图」。剩余（不在本次范围）：物理切换 macOS 系统语言、
  Windows 真机 CJK、后端自由文本仍英文。
- 二进制：本 worktree 的 `--features evidence` Release 构建
  `/Volumes/DataExt/tmp/cargo-targets/unlocked11-e2e74662/release/editroom-app`（`cargo build --release
  -p editroom-app --features evidence -j 8`，rc 0；不碰产品代码）。
- 脚本：`i18n-panels/capture-panels.sh`（改写自 `scripts/onscreen-capture.sh` 的窗口选择 /
  `script MARK` 同步 / 两次 `screencapture -x -o -l <windowid>` 逐字节相同才记 `stable=yes` 的口径；
  新增 `PANELS_NO_IMPORT` / `PANELS_LANGS` / `PANELS_SHOTS` / `PANELS_ATTEMPTS`）。最终一轮命令：

```bash
PANELS_NO_IMPORT=1 EDITROOM_APP=<release evidence editroom-app> \
  docs/evidence/p2/unlocked11/i18n-panels/capture-panels.sh \
  docs/evidence/p2/unlocked11/i18n-panels
```

  每语每次启动一个独立的隔离设置文件 `i18n-panels/settings-<lang>.json`（写 `app.language`，文件式，
  不改宿主系统语言、不读写用户真实设置）；窗口是**未导入素材的空项目**：Settings 与 MCP 用
  `panel settings|mcp`（`assert ui.panel=…`），未保存确认面板用 `command addMarker` 使项目变脏后
  `command new` 触发（`wait 400` 后 `mark`）。`capture.log`：`HEAD e525f7e`、`session=unlocked`、
  每语三张都是 `ATTEMPT OK … (attempt=1)`、`stable=yes`、`PANELS OK: 12 shots`、结束 `session=unlocked`。
- **12 张真窗口 PNG**（`screencapture -l`，2940×1846，共 4,593,688 B ≈ 4.38 MiB）与逐张非空白校验
  （`i18n-panels/verify.txt`，`verify-panels.py`，Pillow 8-bit 灰度均值 YAVG 与颜色数）：

| 语言 | Settings | MCP | 未保存确认 |
| --- | --- | --- | --- |
| en | `en_settings.png` 459,205 B · YAVG 18.0 · 836 色 | `en_mcp.png` 341,114 B · 16.5 · 727 | `en_unsaved.png` 297,475 B · 15.7 · 770 |
| zh-Hans | `zh-Hans_settings.png` 464,754 B · 17.9 · 787 | `zh-Hans_mcp.png` 359,090 B · 16.6 · 2045 | `zh-Hans_unsaved.png` 308,872 B · 15.6 · 2088 |
| zh-Hant | `zh-Hant_settings.png` 481,043 B · 18.0 · 2121 | `zh-Hant_mcp.png` 364,181 B · 16.6 · 2044 | `zh-Hant_unsaved.png` 311,845 B · 15.7 · 2087 |
| ja | `ja_settings.png` 504,432 B · 18.1 · 2166 | `ja_mcp.png` 373,567 B · 16.6 · 2048 | `ja_unsaved.png` 328,110 B · 15.7 · 2089 |

- 目检（缩略 JPEG 1600px 以内；未直接读 >1 MB 的 PNG）：`zh-Hant_settings.png` 显示原生红绿灯 +
  标题「未命名」、设置面板（「設定」「設定檔案（熱載入）」「還原」「關閉」、`magic.remoteEnabled` 等
  键名+说明）；`zh-Hant_unsaved.png` 显示「未儲存的變更 / 未命名 有未儲存的變更。要在開始新專案之前儲存嗎？
  取消 / 捨棄 / 儲存」；`zh-Hant_mcp.png` 显示「MCP 伺服器 / 啟動本機 MCP 伺服器 / 關閉」与英文命令行
  （命令行按 `docs/I18N.md` 保留英文）；`ja_settings.png` 显示「設定 / 設定ファイル（ホットリロード）/
  リセット / 閉じる」；`en_unsaved.png` 显示 "Unsaved Changes … Cancel / Discard / Save"。无豆腐块。
- **限制 1（空项目窗口）**：最终 12 张的窗口没有导入素材（空项目），所以 Settings/MCP 背后的编辑器是
  空状态、未保存面板是空项目上 `command addMarker` 造成的脏状态。原因是下面的字体阻塞只出现在带素材的
  zh-Hant 窗口上；为了让四语一致、可一次复现，统一用空项目窗口。
- **限制 2（zh-Hant 带素材窗口的字体阻塞，如实记录）**：第一次尝试（带 `--import .media/clip-a.mp4
  --append` 的项目窗口）时，zh-Hant 启动后的**首帧**两次卡在 CoreText
  `TFontCascade::CreateFallback → TDownloadableFontManager::Download → DownloadFontsForProperties`
  （`libFontRegistryUI`，等 fontd 的可下载字体查询：采样栈停在 `CFMessagePortSendRequest`；**未保留采样文本**，仅记录当时 `sample` 输出的符号名），
  `script` 头行未输出（app 日志 0 字节），窗口不绘制；en / zh-Hans / ja 与空项目 zh-Hant 都能正常起窗。
  当时 80 s 内未返回，进程被计数超时终止；原因未查、**未改产品代码**。疑似 zh-Hant fallback 列表里
  未安装的 `Hiragino Sans CNS`（macOS 可下载字体）在带素材窗口的某个字符串上被 CoreText 触发下载查询
  （空项目窗口不触发）。旧尝试的日志保留在 `i18n-panels/capture-attempts-populated-window.log`
  （en/zh-Hans/ja 的带素材窗口镜头与 zh-Hant 的失败尝试）；最终入库的 12 张是空项目窗口这一轮。
- **限制 3**：不包含运行中切换 macOS 系统语言（`app.language=system` 的物理跟随），不包含 Windows；
  译文仍未经母语者校对（issue 28）。
- 已同步：`docs/I18N.md`「未验证 / 已知限制」新增一条；`docs/issues/README.md` 第 33 行状态改为部分完成
  并列出剩余项。

## 4. 命令与退出码

门禁在全部测量与证据完成后运行，不与测量并发；`CARGO_TARGET_DIR` 指向本 worktree 自己的外盘 target
`/Volumes/DataExt/tmp/cargo-targets/unlocked11-e2e74662`（`logs/gates/summary-worktree-target.txt`），
smoke 用 `scripts/lib/target-dir.sh` 的同一目录（`logs/gates/smoke.log`，`summary.txt`）。日志在
`logs/gates/`。

| 命令 | 退出码 | 记录 |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | |
| `cargo test --workspace -j 3` | 0 | 78 个 `test result: ok` 段、0 failed |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | |
| `scripts/api-snapshot.sh --check` | 0 | Public API snapshot up to date |
| `python3 scripts/dup-ledger.py --check` | 0 | no unlisted duplicates |
| `python3 scripts/dup-ledger.py --selftest` | 0 | selftest ok |
| `CARGO_JOBS=3 scripts/smoke.sh`（临时 `.media/demo`、`.media/voice.wav` 链接到主仓库的测试素材，跑完删除） | 0 | `SMOKE OK: window rendered a non-blank frame`（2940×1846，202094 colours） |
| `python3 docs/evidence/p2/wave4-tools/check-spike-tables.py --check` | 0 | `spike tables: all rows match the logs`（新增 Spike B 2026-12-21 表与 Spike A 软解表） |

更早一轮同样全部 0（`summary.txt`，其中 fmt/clippy/test 当时用继承的共享 `_direct` 目录；随后改用
本 worktree 自己的 target 目录重跑，见上）。解锁/锁屏与负载记录在 `logs/session.log`、
`i18n-panels/capture.log`。

## 5. 未验证 / 限制汇总

- Spike B：绝对音画对齐的物理校准（issue 3 / §9 U2）仍未做；显示管线固有延迟（`nextDrawable`/present +
  一帧在屏停留）未测；「听到」时刻仍是 CoreAudio 属性计算值；未耳听验证；30 Hz 刷新状态的外部原因
  （issue 43）未查；r2/r4 的漏刷新原因未定位。
- Spike A：每个片源只跑 1 次（同 spike5 口径），机器非空载，不跨轮与 10 s 片源/硬解轮直接比较；
  不测显示管线固有延迟与绝对对齐。
- i18n：见 §3 限制 1–3；zh-Hant 带素材窗口的 CoreText 可下载字体阻塞未定位、未修。
