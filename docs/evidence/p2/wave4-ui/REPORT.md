# Wave 4 路 U（界面）REPORT

分支 `team/ui-parity4`（基于 `main` `6b4c2c2`）；文件范围：
`crates/editroom-app/src/**`（除 `backend/preview_worker.rs`、`cli.rs`）、`scripts/{e2e-wave4.sh,onscreen-capture.sh}`、
`docs/{SETTINGS.md,E2E.md}`、`docs/api/PUBLIC-API.md`（快照重新生成）与本目录；独立评审后经 Leader 批准另改了
`crates/editroom-settings/src/keys.rs`（`app.theme` 缺省值 `system`→`dark` + doc）及其测试
`tests/{keys,settings_file}.rs`（评审 P1-1）。未新增设置键。本目录另见 `FULL-PARITY-NOTES.md`（给 Leader 的回填建议）。

## 0. 结论速览

| 任务 | 状态 | 关键提交 | 证据 |
| --- | --- | --- | --- |
| 1 导出面板裁剪中心（issue 7） | ✅ | `c8d31c1` | 预览裁剪框可拖 + X/Y 步进；`ExportRequest.reframe → RenderSpec::reframe`；`--export-vertical`（原版）/`--export-reframe X,Y`（扩展）；E2E 三中心导出首帧 RGB (252,0,0)/(126,0,126)/(0,0,253)，`e2e/shots/06..09,13`、`onscreen/06_export_crop.png` |
| 2 `app.theme` 调色板 | ✅ | `93c6600`、`2547261`（评审 P1-1：缺省改 `dark`，同原版 `?? .dark`） | 原版 `Theme.swift` 五档（`system`=原版 `auto`），四套调色板逐值移植；缺省 `dark`；Settings 步进即时生效 + 外部改文件热加载；`e2e/shots/01..04_theme_*.png`、`onscreen/07..11_theme_*.png` |
| 3 搜索面板接真实分析 | ✅ | `6873bf4`、`0671209`、`a3e3843`（评审 P2-1/2/3） | `backend/editor/search.rs`：后台线程、`AnalysisConfig::load()`、分析配置摘要变化重建（库签名或 `analysis.*` 摘要，不因无关设置重启）、缓存优先再新鲜分析、进度从 0/N 起、`shutdown()` 清 job、降级原因/失败注记可见；真实 CLIP `mountain`→slideshow（tags）、whisper `quick brown`→speech_en（transcript）；`e2e/shots/10..12`、`onscreen/12,13` |
| 4 issue 8 四小项 | ✅ | `f430576` | cpal error 限频（首条 + 每 10 s）；LUT 识别统一 `look_is_lut`；TextSize 滑块 1..4096；`SETTINGS.md` 恢复 MCP/download 细节 |
| 5 issue 12 截图异常 | ✅ | `d935be2`、`bd76e52`、`9a0edb0`、`2c0ff97`（评审 P2-4 补齐） | 根因：hover skimming 移动播放头（原版是独立 skim 线）+ 固定 sleep 拍图；修 skimmer（含 Space 从 skimmer 起播、duration>0 守卫、帧对齐）+ `mark` 状态同步 + 稳定双抓 + `--script` 忽略真实指针；解锁会话 8/8 轮复跑通过（`onscreen-reruns/run-01..08`） |
| 6 真窗口截图与 E2E | ✅ | `1761912`、`7392c7b`、`5ce8fb4`（刷新） | `e2e/`（wave4：104 步 / 13 张离屏图；旧套件回归 wave3 206 步 / p2 89 步均 OK）；`onscreen/` 14 张 2940×1846 真窗口 PNG + 8 轮复跑（去重后 27 张唯一 PNG + 每轮 sha256.txt） |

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
  Dark/Light；`saved` 缺省 `.dark`，Theme.swift:52）。`editroom-settings` 的 `app.theme` 取值
  `system/light/dark/grey/amber` 与原版五档一一对应（`system` = 原版 `auto`），**未从键表移除任何值**。
  **缺省 `dark`**（评审 P1-1 修复 `2547261`）：键表缺省原为 Wave 3 的 `system`，主题接上后浅色系统上首次启动
  会变浅色（与原版及本分支之前相反）；现 `keys.rs` 缺省 `"dark"`，`Choice::DEFAULT`/未知值回退 `Dark`，
  `Choice::parse` 只接受与 Settings 面板白名单一致的五个拼写（去掉 `auto`/`gray` 别名，P3）。
- 实现：`theme.rs` 新增 `GREY/AMBER/LIGHT`（逐值移植 `Palette.grey/amber/light`，含导出面板 `sheet*` 字段）；
  `Choice`/`Resolved`、原子全局调色板；`Workspace::render` 每帧 `theme::sync_from_settings(window.appearance())`，
  `sync_settings_from_file` 也同步（脚本断言即时可见）；全 app 视图 `theme::DARK.*` → `theme::p().*`
  （226 处）；数字色（meter/slider/scrollbar/waveform）映射到调色板字段；导出面板用 `sheet*`。
- Settings 面板：`app.theme` 行为 `‹ value (resolved) ›` 步进（`UiAction::SettingCycle` →
  `settings_ui::cycle_theme` → `commit_text` 校验写入）；外部改文件走热加载。
- 证据：E2E 开头断言缺省 `ui.theme.choice=dark`、`resolved=dark`、`background=#0A0A0A`；`setting-set grey/amber`、
  `setting-external light`（热加载）、`setting-set system`（解析为 `$system_look`）、`setting-reset` 回到 `dark`；
  断言 `#0A0A0A` / `#1C1C1C` / `#100B06` / `#E3E3E0`、`panel`、`text`；离屏截图 4 张；真窗口 5 张
  （`07_theme_system` 与 `11_theme_light` sha256 同为 `6338ce6f…`，因本机系统外观为 Light；`08_theme_dark` 与
  默认镜头 `01_editor_paused` 同为 `3b0b64f2…`，`09/10` 各不相同）。`system` 的预期解析值由脚本按
  `AppleInterfaceStyle` 计算。
- 差异/未验证：原生菜单栏由系统按系统外观绘制，不随 `app.theme` 变；运行中切换系统外观的实时跟随未测。

### 2.3 搜索面板接真实分析

- `backend/editor/search.rs`（替换 `wave1::refresh_search`）：库签名 `(id,name,url,kind,duration bits,has_audio)`
  或 **分析配置摘要**（`AnalysisConfig::load()` 的 whisper*/tagger*/cacheDir 字段哈希；无关设置 `app.*`/`mcp.*`/
  `magic.*` 不再触发重建，评审 P2-2）变化即重建；后台线程 `editroom-search`：`AnalysisConfig::load()` →
  `WhisperCli` / `ExternalCmdTagger`（`analysis.taggerCmd/taggerArgs/taggerUrl`、`analysis.whisper*`、
  `analysis.cacheDir`）→ 先 `TranscriptStore/TagStore` 磁盘缓存 → 再对缺失素材逐个转写（有音轨的素材）与打标
  （视频/图片），每条结果发一条 `Update` 增量重建 `SearchIndex`；可取消（丢 job 即置 cancel），
  `EditorBackend::shutdown()` 丢弃 `search_job`（评审 P2-3），worker 异常退出记注记不静默。
- 面板显示：`Transcription:` / `Tagging:` 两条 provider 状态；`Search: full/degraded · tags searched · transcript
  searched · reason`；`Analysis running/complete: n of m asset(s)`（`start_build` 先置 `pending = total`，
  worker 的 `Index` 到达前显示 0/N，不再出现假进度 N/N；评审 P2-1）；逐素材失败 `Analysis note: …`（单条一次）。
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
  `worker_messages_patch_the_index_and_rebuild_it_for_tags_and_transcripts`、`a_worker_that_dies_before_finishing_is_reported_not_silent`、
  `the_config_digest_tracks_only_the_analysis_settings`（P2-2）、
  `progress_starts_at_zero_until_the_worker_reports_the_index`（P2-1：0/3 → 2/3 → 3/3）。
- 未验证 / 剩余：`taggerUrl` loopback HTTP 在 app 内未实跑（同一 `ExternalCmdTagger` 路径，分析路契约测试覆盖）；
  真实模型只 base.en + 两个素材；**进行中的 whisper/tagger 子进程不能被 cancel 立即打断**（`run_command_status`
  只在超时时杀进程组；需要 `editroom-analysis` 支持外部 cancel，路线 A 范围，不在本路修改）——已记入
  `FULL-PARITY-NOTES.md` 作为后续 issue。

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
  - `2c0ff97`（评审 P2-4 补齐）：Space 在 skim 时从 skimmer 起播并清 skim（原版 `playFromSkimmer` 缺省 true，
    `EditorModel.play`）；hover skim 加原版守卫（`skimming && !playing && duration > 0`）与 `snapFrame` 帧对齐
    `(t*fps).round()/fps`；hover 逻辑抽出 `hover_skim_time`/`hover_lanes_skim` 并加 UI 层 Probe 单测
    `hovering_the_lanes_sets_only_the_skimmer_and_never_seeks`（断言只调 `set_skim`、`seek` 调用数 0、skimming 关/空
    时间线清 skim）。未做：skim 时出声、原版 `playFromSkimmer` 设置键（记入 NOTES 待办）。
  - `9a0edb0` `--script` 模式忽略真实 OS 鼠标事件（`UiState.script_mode`；脚本动词直接调 `*_core`）。
  - `bd76e52` `mark <label>` 脚本动词 + `onscreen-capture.sh` 重写：脚本先断言状态再 `mark`；shell 等
    `editroom-app: script MARK <label>`（不靠 sleep）；连抓两次（0.4 s）必须逐字节相同（最多 6 次）；app 提前
    退出/断言失败判镜头失败；每次启动独立 `EDITROOM_SETTINGS_PATH`；新增 06 裁剪框 / 07–11 主题 / 12–13 搜索镜头。
- 验证：解锁会话 `ONSCREEN_SHOTS=core` 连续 8 次完整跑（`onscreen-reruns/run-01..08/`）：**8/8 exit 0**。
  稳定判定口径（评审 P2-5 改正）：静态镜头 4/6 每轮（`01_editor_paused`、`03_export_panel`、`04_magic_panel`、
  `05_graded`）走 `capture_stable` 记为 `stable=yes`（8 轮共 **32/48**）；`02_playing`、`02b_playing_later` 是播放中
  画面，按设计用 `shot_once` 单抓，不参与稳定判定（`capture.log` 里这两行没有 `stable=yes`）。
  `01_editor_paused`、`04_magic_panel`、`05_graded` 8 次 sha256 完全一致（`3b0b64f2…` / `93d4719b…` / `a97ab51f…`，
  为缺省 dark 下的值）；`03_export_panel` 8 次 sha 各不同，原因是面板里的默认输出路径按 run 目录显示
  （`run-XX/real-media.mp4`），状态断言 `ui.export.open=true`、`playhead=2` 均通过。完整 14 镜头一轮（`onscreen/`，
  约 45 s）一次通过：静态镜头 **12/14** `stable=yes`，2 张播放镜头单抓（同上口径）。
  去重（评审 P2-7）：`onscreen-reruns/` 保留每轮 `capture.log`、脚本、app 日志与 `sha256.txt`（6 张图的完整 sha256）；
  PNG 只保留唯一内容（`01/04/05` 逐字节相同只在 `run-01` 存一份，`02/02b/03` 每轮各存），目录从 28 MB 降到 16 MB。
  日志头说明：`onscreen/capture.log` 为 `HEAD f44a50a uncommitted=0`（干净树拍摄）；`onscreen-reruns/run-XX/capture.log`
  的 `uncommitted=32..81` 是循环里已被本轮改写的证据文件（PNG/日志）本身，源码 0 改动（HEAD 均为修复提交 `5ce8fb4`）。

### 2.6 真窗口截图与 E2E

- `e2e/`：`scripts/e2e-wave4.sh`（评审修复后重跑：HEAD `27d74ba`，日志头 `uncommitted files: 0`）—— **exit 0**，
  104 步，13 张 2940×1846 离屏 PNG；导出像素校验 rc=0；缺省主题断言 dark、`system` 断言系统外观、reset 回 dark。
- 旧套件回归（在 main 合并后重跑，日志 `e2e/regression/`，均 `uncommitted files: 0`）：`scripts/e2e-p2.sh` → **exit 0**（89 步、
  8 张图；HEAD `ad70e4f`）；`scripts/e2e-wave3.sh` → **exit 0**（206 步、8 张图；HEAD `69b8a29`）。
- `onscreen/`（真窗口 `screencapture -l`，2940×1846，评审修复后重拍，HEAD `f44a50a` uncommitted=0）：`01_editor_paused`、
  `02_playing`、`02b_playing_later`、`03_export_panel`、`04_magic_panel`、`05_graded`、`06_export_crop`、
  `07..11_theme_{system,dark,grey,amber,light}`、`12_search_tags`、`13_search_transcript`（14 张）＋ `capture.log`。
  静态镜头 12/14 `stable=yes`（`02_playing`/`02b_playing_later` 为播放中单抓 `shot_once`，不判稳定）。
  缺省 `app.theme=dark`（评审 P1-1 修复后），默认镜头为深色界面（`01_editor_paused` 与 `08_theme_dark` sha 相同）；
  `07_theme_system` 在本机（系统外观 Light）仍解析为 light，与 `11_theme_light` sha 相同。

## 3. 自检命令与退出码

| 命令 | 退出码 | 备注 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy -p editroom-app --all-targets -j 2 -- -D warnings` | 0 | |
| `cargo clippy -p editroom-app --all-targets --features evidence -j 2 -- -D warnings` | 0 | |
| `cargo test -p editroom-app -p editroom-settings -j 2` | 0 | app 95 passed（基线 77 → +18）、settings 各测试二进制 13/3/19/4/1 passed |
| `cargo test -p editroom-app --features evidence -j 2` | 0 | 95 passed |
| `cargo clippy -p editroom-settings --all-targets -j 2 -- -D warnings` | 0 | |
| `scripts/test-flake-hunt.sh --runs 100 -p editroom-app --bin editroom-app --log docs/evidence/p2/wave4-ui/flake-hunt.log --log-dir …` | 0 | 95 tests × **100 runs，failed_runs=0**，`verdict: stable`（00:17:48–00:25:23，7m35s；日志 `flake-hunt.log`）；首轮 91 tests ×100 曾 1 次 `run_provider_check…` 失败 → 见 §4 的 `9d47e8a` 修复 |
| `scripts/api-snapshot.sh --check` | 0 | 重新生成并提交 `docs/api/PUBLIC-API.md`（评审修复后 +3 行） |
| `python3 scripts/dup-ledger.py --check` | 0 | no unlisted duplicates, 1 ledger row valid (1 pair above 0.8) |
| `CARGO_JOBS=2 scripts/smoke.sh` | 0 | `SMOKE OK: window rendered a non-blank frame`（2940×1846，203101 色） |

## 4. 未完成 / 未验证 / 风险

- 见 `FULL-PARITY-NOTES.md`「未验证 / 风险」与上文各项：运行中切换系统外观；`taggerUrl` 在 app 内实跑；headless
  `cli.rs --export` 不带裁剪中心（文件范围外）；原生菜单栏不随主题；**剩余 issue（记入 NOTES）**：进行中的
  whisper/tagger 子进程不能立即取消（需改 `editroom-analysis`，路线 A）、skim 时不出 scrub 声、原版
  `app.playFromSkimmer` 设置键未加（Space 目前固定按原版缺省 true：从 skimmer 起播）。
- 真窗口复跑期间机器有其它成员编译负载（未逐次记录 load）。
- **评审后 flake-hunt 发现并修复的既有 flake**（`9d47e8a`，非本路引入）：`run_provider_check_validates_configuration_and_probes_local_endpoints`
  在 100 轮里偶发 1 次，失败输出为 `openai-compat: local endpoint http://127.0.0.1:7000/v1 reachable in 0 ms`：macOS
  ControlCenter（AirPlay Receiver）监听 `*:7000`，而 `closed_loopback_addr()` 只用 `TcpListener::bind(127.0.0.1:port)`
  验证候选（通配监听存在时该 bind 仍成功），把 7000 当成了已关闭端口。修：候选还要在探查 listener 释放后
  `connect_timeout(50 ms)` 失败才接受；新增单测 `closed_loopback_addr_is_really_closed_and_distinct_per_call`。
