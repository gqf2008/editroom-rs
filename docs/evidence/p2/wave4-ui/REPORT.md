# Wave 4 路 U（界面）REPORT

分支 `team/ui-parity4`（基于 `main` `6b4c2c2`）；文件范围：
`crates/editroom-app/src/**`（除 `backend/preview_worker.rs`、`cli.rs`）、`scripts/{e2e-wave4.sh,onscreen-capture.sh}`、
`docs/{SETTINGS.md,E2E.md}`、`docs/api/PUBLIC-API.md`（快照重新生成）与本目录。未新增设置键、未改
`crates/editroom-settings`。本目录另见 `FULL-PARITY-NOTES.md`（给 Leader 的回填建议）。

## 0. 结论速览

| 任务 | 状态 | 关键提交 | 证据 |
| --- | --- | --- | --- |
| 1 导出面板裁剪中心（issue 7） | ✅ | `c8d31c1` | 预览裁剪框可拖 + X/Y 步进；`ExportRequest.reframe → RenderSpec::reframe`；`--export-vertical`（原版）/`--export-reframe X,Y`（扩展）；E2E 三中心导出首帧 RGB (252,0,0)/(126,0,126)/(0,0,253)，`e2e/shots/06..09,13`、`onscreen/06_export_crop.png` |
| 2 `app.theme` 调色板 | ✅ | `93c6600` | 原版 `Theme.swift` 五档（`system`=原版 `auto`），四套调色板逐值移植；Settings 步进即时生效 + 外部改文件热加载；`e2e/shots/01..04_theme_*.png`、`onscreen/07..11_theme_*.png` |
| 3 搜索面板接真实分析 | ✅ | `6873bf4`、`0671209` | `backend/editor/search.rs`：后台线程、`AnalysisConfig::load()`、stamp 变化重建、缓存优先再新鲜分析、降级原因/进度/失败注记可见；真实 CLIP `mountain`→slideshow（tags）、whisper `quick brown`→speech_en（transcript）；`e2e/shots/10..12`、`onscreen/12,13` |
| 4 issue 8 四小项 | ✅ | `f430576` | cpal error 限频（首条 + 每 10 s）；LUT 识别统一 `look_is_lut`；TextSize 滑块 1..4096；`SETTINGS.md` 恢复 MCP/download 细节 |
| 5 issue 12 截图异常 | ✅ | `d935be2`、`bd76e52`、`9a0edb0` | 根因：hover skimming 移动播放头（原版是独立 skim 线）+ 固定 sleep 拍图；修 skimmer + `mark` 状态同步 + 稳定双抓 + `--script` 忽略真实指针；解锁会话 8/8 轮复跑通过（`onscreen-reruns/run-01..08`） |
| 6 真窗口截图与 E2E | ✅ | `1761912`、`7392c7b` | `e2e/`（wave4：105 步 / 13 张离屏图；旧套件回归 wave3 206 步 / p2 89 步均 OK）；`onscreen/` 14 张 2940×1846 真窗口 PNG + 8 轮复跑 48 张 |

## 1. 环境

- 机器：Mac16,12 · macOS 27.2.1 · Apple M4 · 10 核 · 16 GB；rustc/cargo 1.100.0。
- 会话：**已解锁**（`ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers` 无 `CGSSessionScreenIsLocked`；
  抓图期间后台 `caffeinate -d -i -u -t 7200`，PID 86800，结束时 kill）。系统外观：Light（`defaults read -g
  AppleInterfaceStyle` 无键）。
- worktree target：`/Volumes/DataExt/tmp/cargo-targets/ui4-31d0a49d`（`scripts/lib/target-dir.sh` 计算，未 export 覆盖）；
  首次构建（编 GPUI/ffmpeg-sys）先抢 `/Volumes/DataExt/tmp/wave3-heavy.lock`，cargo 一律 `-j 2`；构建期间机器上
  另有其它成员编译（load ~3–6）。
- 外盘真实模型（不入库）：whisper.cpp `/Volumes/DataExt/tmp/tools/whisper.cpp/build/bin/whisper-cli`、模型
  `ggml-base.en.bin`；CLIP `/Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32/onnx/model_quantized.onnx` + venv
  `/Volumes/DataExt/tmp/analysis-bench/clip-venv/bin/python`；素材 `slideshow.mp4` / `speech_en.wav`。脚本只用
  隔离的 `EDITROOM_SETTINGS_PATH`（文件位置）与隔离的 `analysis.cacheDir`。

## 2. 各项结论与数字

### 2.1 导出面板裁剪中心（issue 7）

- 代码：`actions.rs` `ExportRequest.reframe: (f64,f64)` + 共享 `export_output_size`/`crops`；`state.rs`
  `ExportUiOptions.reframe`、`select_shape`（改形状复位 0.5,0.5，同原版）、`reframe_geometry`/`reframe_limits`/
  `drag_reframe_center`（移植原版 `ExportSheet.geometry(crop:in:)` 与 `DragGesture`）；`export_composed.rs`
  写 `RenderSpec::reframe` 中心（非有限值回 0.5，范围由 `cover_canvas` 夹住）；`content.rs` 两栏导出面板
  （360×202.5 预览：画面 + 暗化框外 + 亮框内可拖，0.05 步进）；`capture.rs` `--export-vertical`（原版
  `ExportSheet.swift:366`：vertical + (0.3,0.5)）与 `--export-reframe X,Y`（扩展）。
- 测试：`state.rs` `export_options_carry_the_crop_centre_and_reset_it_on_shape_change`、
  `reframe_geometry_matches_the_original_export_sheet`、`dragging_the_crop_window_moves_and_clamps_the_centre`；
  `export_composed` `the_reframe_centre_comes_from_the_request_and_clamps_like_the_compositor`；`capture.rs` 参数解析测试。
- E2E（`e2e/e2e.log`）：360×640 h264 三次导出（红|蓝左右分色 320×180 片源，2 s），首帧平均 RGB：
  - 中心 (0.3, 0.5)：**252.0 / 0.0 / 0.0**（左窗全红）
  - 中心 (0.5, 0.5)：**126.0 / 0.0 / 126.0**（跨红/蓝分界）
  - 中心 (0.8, 0.5)：**0.0 / 0.0 / 253.0**（右窗全蓝）
  - `reframe-drag -72 0`（预览 360 px 宽的 0.2）= 中心 0.5 → 0.3；`--export-vertical` 另起运行断言 shape=vertical、
    reframe=(0.3,0.5)、output=(1080,1920)。
- **未做**：`cli.rs` 的 headless `--export` 是另一条管线（`start_export_with`，不在本路文件范围）；预览只用当前
  播放头的一帧（同原版 ExportSheet 的预览播放器近似）。

### 2.2 `app.theme` 调色板

- 原版核对：`Theme.swift` `AppTheme` = `auto, dark, grey, amber, light`（`auto` 读 `AppleInterfaceStyle` 解析为
  Dark/Light；`saved` 缺省 `.dark`）。`editroom-settings` 的 `app.theme` 取值 `system/light/dark/grey/amber`
  与原版五档一一对应（`system` = 原版 `auto`），**未从键表移除任何值**。
- 实现：`theme.rs` 新增 `GREY/AMBER/LIGHT`（逐值移植 `Palette.grey/amber/light`，含导出面板 `sheet*` 字段）；
  `Choice`/`Resolved`、原子全局调色板；`Workspace::render` 每帧 `theme::sync_from_settings(window.appearance())`，
  `sync_settings_from_file` 也同步（脚本断言即时可见）；全 app 视图 `theme::DARK.*` → `theme::p().*`
  （226 处）；数字色（meter/slider/scrollbar/waveform）映射到调色板字段；导出面板用 `sheet*`。
- Settings 面板：`app.theme` 行为 `‹ value (resolved) ›` 步进（`UiAction::SettingCycle` →
  `settings_ui::cycle_theme` → `commit_text` 校验写入）；外部改文件走热加载。
- 证据：E2E `setting-set dark/grey/amber/light` + `setting-external light` + `setting-reset`，断言
  `ui.theme.background` `#0A0A0A` / `#1C1C1C` / `#100B06` / `#E3E3E0`、`panel`、`text`；离屏截图 4 张；
  真窗口 5 张（`07_theme_system` 与 `11_theme_light` sha256 同为 `6338ce6f…`，因本机系统外观为 Light；
  `08/09/10` 各不相同）。`system` 的预期解析值由脚本按 `AppleInterfaceStyle` 计算。
- 差异/未验证：原生菜单栏由系统按系统外观绘制，不随 `app.theme` 变；运行中切换系统外观的实时跟随未测。

### 2.3 搜索面板接真实分析

- `backend/editor/search.rs`（替换 `wave1::refresh_search`）：库签名 `(id,name,url,kind,duration bits,has_audio)`
  或 `Settings::stamp()` 变化即重建；后台线程 `editroom-search`：`AnalysisConfig::load()` → `WhisperCli` /
  `ExternalCmdTagger`（`analysis.taggerCmd/taggerArgs/taggerUrl`、`analysis.whisper*`、`analysis.cacheDir`）→
  先 `TranscriptStore/TagStore` 磁盘缓存 → 再对缺失素材逐个转写（有音轨的素材）与打标（视频/图片），每条结果
  发一条 `Update` 增量重建 `SearchIndex`；可取消（丢 job 即置 cancel），worker 异常退出记注记不静默。
- 面板显示：`Transcription:` / `Tagging:` 两条 provider 状态；`Search: full/degraded · tags searched · transcript
  searched · reason`；`Analysis running/complete: n of m asset(s)`；逐素材失败 `Analysis note: …`（单条一次）。
- 快照：`search.{tagger_status,tagger_available,transcript_available,searched_tags,searched_transcript,analyzing,
  analyzed,total,note_count}`；`script_is_idle` 等 worker（E2E 自动等待）。
- E2E（`e2e/e2e.log`）：起点无 provider → `degraded=true`、`tagger_available=false`、`transcript_available=false`、
  文件名命中 `redblue`；随后 `setting-external` 写 `analysis.cacheDir/whisperBin/whisperModel/whisperLanguage/
  taggerArgs/taggerCmd`（stamp 变化 → 重建，缓存目录冷）→ `analyzing=false`、`analyzed=3`、`note_count=0`；
  `mountain` → hits.0=`slideshow`，sources=`["tags"]`；`quick brown` → hits.0=`speech_en`，sources=`["transcript"]`。
- 真窗口截图：`onscreen/12_search_tags.png`（面板显示 `cmd-tagger(…/python) available`、whisper-cli available、
  "Analysis complete: 2 of 2 asset(s) analysed"、命中 `slideshow` sources: tags score 106.24 "mountain"）、
  `onscreen/13_search_transcript.png`。
- 单测：`a_worker_without_providers_degrades_and_says_why`（无 provider 降级 + 文件名命中 + 无声视频不进转写）、
  `worker_messages_patch_the_index_and_rebuild_it_for_tags_and_transcripts`、`a_worker_that_dies_before_finishing_is_reported_not_silent`。
- 未验证：`taggerUrl` loopback HTTP 在 app 内未实跑（同一 `ExternalCmdTagger` 路径，分析路契约测试覆盖）；
  真实模型只 base.en + 两个素材。

### 2.4 issue 8 四小项

- cpal error 回调：`scrub.rs` `ErrorLog::on_error`（首条立即，其后每 `ERROR_LOG_INTERVAL = 10 s` 至多一条并带
  "N more since the last report"）；单测 `output_errors_are_logged_once_then_rate_limited`。
- LUT 识别统一：`actions::look_is_lut`（内置 look 名/别名优先，其余都按文件路径，不要求 `.cube` 后缀——原版
  `GradeBaker` 规则）；`SetLut`、`Look(Some(..))`、inspector 的 LUT 字段、`touches_lut` 同源；测试
  `look_is_lut_follows_builtin_look_names_not_a_suffix`、`lut_actions_and_the_inspector_agree_without_a_file_suffix`
  （无后缀 `swap.lut` 可加载且显示 `swap · 3D · size 2`；内置 look 不显示为 LUT；不可读路径被拒）。
- `TEXT_SIZE_SLIDER = editroom_editor::document::TEXT_SIZE_RANGE`（1.0..=4096.0），默认位置 110 pt；
  测试断言范围与编辑器一致。
- `docs/SETTINGS.md` 恢复 `53f7037` 的 MCP/`download_media` 细节（≤5 跳重定向逐跳重校验与地址类别、落盘
  `Downloaded Music/` + `Sources.txt` 规则、冒烟覆盖）。

### 2.5 issue 12：`onscreen-capture.sh` 偶发画面不符

- 复现材料：`docs/evidence/p2/wave3-onscreen/logs/abnormal-run3/`（01 播放头 0:41:08 且预览黑；03 播放头
  0:16:18 且无 Export 面板）。01:05 轮窗口 bounds 1470×923+0+33（开在桌面左上，光标区域内），同命令 01:07 正常。
- 根因：
  1. **hover skimming 移动播放头**：`lanes_move_core` 在 `DragState::None` + `skimming` 下 `backend.seek(pointer_time)`；
     原版 `EditorModel.skim` 用独立 `skimTime` + `SkimLineView` + 预览帧，**播放头不动**。指针经过刚打开的窗口时
     播放头跳到指针时刻（0:41:08 在最后一段视频之后 → 预览黑；0:16:18 是另一次位置），与两张异常图一致。
     Wave 4 的 E2E 也复现了同源竞态：`hover` 后真实指针事件在两步之间清掉 skim（`assert ui.skim_time=3: actual null`，
     两次可复现，移动光标位置后不可复现）。
  2. **固定 sleep 拍图**：03 在窗口出现后 `sleep 6` 拍，而 `--script` 驱动要等 `wait_idle(30 s)` 之后才执行
     `command export`；机器忙时 6 s 还没跑到 → 画面里没有 Export 面板。
- 修复：
  - `d935be2` skimmer：`UiState.skim_time` + `Backend::set_skim`/`EditorBackend::skim_time`（查看器预览 skim 帧，
    播放头/时间码不动；seek/播放/离开 lanes 清除）；skim 线 1pt `ink(0.55)` + 6×6 头（原版 `SkimLineView`）；
    `hover <seconds>` 脚本动词与 `ui.skim_time` 快照；后端单测 `skimming_previews_a_frame_without_moving_the_playhead`。
  - `9a0edb0` `--script` 模式忽略真实 OS 鼠标事件（`UiState.script_mode`；脚本动词直接调 `*_core`）。
  - `bd76e52` `mark <label>` 脚本动词 + `onscreen-capture.sh` 重写：脚本先断言状态再 `mark`；shell 等
    `editroom-app: script MARK <label>`（不靠 sleep）；连抓两次（0.4 s）必须逐字节相同（最多 6 次）；app 提前
    退出/断言失败判镜头失败；每次启动独立 `EDITROOM_SETTINGS_PATH`；新增 06 裁剪框 / 07–11 主题 / 12–13 搜索镜头。
- 验证：解锁会话 `ONSCREEN_SHOTS=core` 连续 8 次完整跑（`onscreen-reruns/run-01..08/`，各 6 张 PNG + `capture.log`
  + 脚本 + app 日志）：**8/8 exit 0**，48 张图全部 `stable=yes`；`01_editor_paused`、`04_magic_panel`、`05_graded`
  8 次 sha256 完全一致（`6338ce6f…` / `0d87fd90…` / `c2054440…`）；`03_export_panel` 8 次 sha 各不同，原因是面板里的
  默认输出路径按 run 目录显示（`run-XX/real-media.mp4`），状态断言 `ui.export.open=true`、`playhead=2` 均通过。
  完整 14 镜头一轮（`onscreen/`，45 s）一次通过，全部 `stable=yes`。

### 2.6 真窗口截图与 E2E

- `e2e/`：`scripts/e2e-wave4.sh`（HEAD `9a0edb0`，日志头 `uncommitted files: 0`）—— **exit 0**，105 步，13 张
  2940×1846 离屏 PNG；导出像素校验 rc=0。
- 旧套件回归（同一 HEAD，scratch 输出，日志 `e2e/regression/`）：`scripts/e2e-wave3.sh` → **exit 0**（206 步，
  8 张图）；`scripts/e2e-p2.sh` → **exit 0**（89 步，导出 517657 B，8 张图）。
- `onscreen/`（真窗口 `screencapture -l`，2940×1846，全部 `stable=yes`）：`01_editor_paused`、`02_playing`、
  `02b_playing_later`、`03_export_panel`、`04_magic_panel`、`05_graded`、`06_export_crop`、
  `07..11_theme_{system,dark,grey,amber,light}`、`12_search_tags`、`13_search_transcript`（14 张）＋ `capture.log`。
  本机默认 `app.theme=system` 解析为 Light，所以默认镜像是浅色界面（与原版 `auto` 语义一致；原版的缺省值是
  `dark`，我们的键表缺省是 `system`，未改键表）。

## 3. 自检命令与退出码

| 命令 | 退出码 | 备注 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy -p editroom-app --all-targets -j 2 -- -D warnings` | 0 | |
| `cargo clippy -p editroom-app --all-targets --features evidence -j 2 -- -D warnings` | 0 | |
| `cargo test -p editroom-app -j 2` | 0 | 91 passed（基线 77 → +14：state 3、theme 2、actions 1、scrub 1、editor 2、search 3、settings_ui 1、export_composed 1） |
| `cargo test -p editroom-app --features evidence -j 2` | 0 | 91 passed |
| `scripts/test-flake-hunt.sh --runs 100 -p editroom-app --bin editroom-app --log docs/evidence/p2/wave4-ui/flake-hunt.log` | 0 | 91 tests × **100 runs，failed_runs=0**，`verdict: stable`（23:34:13–23:40:34，6m21s）；日志 `flake-hunt.log` |
| `scripts/api-snapshot.sh --check` | 0 | 重新生成并提交 `docs/api/PUBLIC-API.md`（+44/−1） |
| `python3 scripts/dup-ledger.py --check` | 0 | no unlisted duplicates, 1 ledger row valid (1 pair above 0.8) |
| `CARGO_JOBS=2 scripts/smoke.sh` | 0 | `SMOKE OK: window rendered a non-blank frame`（2940×1846，203101 色） |

## 4. 未完成 / 未验证 / 风险

- 见 `FULL-PARITY-NOTES.md`「未验证 / 风险」与上文各项：运行中切换系统外观；`taggerUrl` 在 app 内实跑；headless
  `cli.rs --export` 不带裁剪中心（文件范围外）；`app.theme` 的原版缺省为 `dark` 而键表缺省为 `system`（未改键表，
  本机因此默认浅色）；原生菜单栏不随主题；skim 时不出 scrub 声、原版「Space while skimming plays from Skimmer/Playhead」
  设置未加（需新增键）。
- 真窗口复跑期间机器有其它成员编译负载（未逐次记录 load）。
