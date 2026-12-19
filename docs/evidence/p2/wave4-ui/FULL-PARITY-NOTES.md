# Wave 4 路 U（界面）— Leader 回填建议

分支 `team/ui-parity4`（基线 `main` `6b4c2c2`）。改动只落在
`crates/editroom-app/src/**`（除 `backend/preview_worker.rs`、`cli.rs`）、
`scripts/{e2e-wave4.sh,onscreen-capture.sh}`、`docs/SETTINGS.md`、`docs/E2E.md`、
`docs/api/PUBLIC-API.md`（快照重新生成）与本目录。评审（ACCEPT WITH CHANGES）后经 Leader 批准另改
`crates/editroom-settings/src/keys.rs`（`app.theme` 缺省 `system`→`dark` + doc）与其测试
`tests/{keys,settings_file}.rs`（P1-1）；仍未新增设置键，未改 `crates/editroom-render`、`crates/editroom-analysis`。

## issues（`docs/issues/README.md`）

| 编号 | 建议状态 | 依据 |
| --- | --- | --- |
| 7（导出面板裁剪中心） | **已修复**（commit `c8d31c1`） | 导出面板两栏：左为预览 + 可拖裁剪框（暗化框外，亮框内拖；与原版 `ExportSheet.reframeOverlay` 同一 `geometry`/`DragGesture` 公式），右为选项 + `Crop centre X/Y` 步进；`ExportRequest.reframe` 经 `export_composed` 进 `RenderSpec::reframe`（不再写死 0.5,0.5）；`--export-vertical`（原版 `ExportSheet.swift:366`：vertical + (0.3,0.5)）与 `--export-reframe X,Y`（扩展）；E2E `scripts/e2e-wave4.sh` 三步导出红/蓝分色片源：左 (0.3,0.5)=(252,0,0)、中 (126,0,126)、右 (0,0,253)；真窗口截图 `onscreen/06_export_crop.png`。**未做**：`cli.rs` 的 headless `--export`（另一条 `start_export_with` 管线，不在本路文件范围）不带裁剪中心；`--export-reframe` 是扩展（原版没有）。 |
| 8（四小项） | **已修复**（commit `f430576`） | ① `scrub.rs` `ErrorLog`：cpal error 回调首条立即记，其后每 10 s 至多一行并带抑制计数（单测 `output_errors_are_logged_once_then_rate_limited`）；② LUT 识别统一为原版 `GradeBaker` 规则 `actions::look_is_lut`（内置 look 名优先，其余按文件路径，不要求 `.cube` 后缀；`SetLut`/`Look`/inspector 字段/`touches_lut` 同源；单测 `lut_actions_and_the_inspector_agree_without_a_file_suffix`、`look_is_lut_follows_builtin_look_names_not_a_suffix`）；③ `TEXT_SIZE_SLIDER = editroom_editor::document::TEXT_SIZE_RANGE`（1..4096），默认位置 110 pt，测试断言范围与编辑器一致；④ `docs/SETTINGS.md` 恢复 `53f7037` 的 MCP/`download_media` 描述细节（≤5 跳重定向逐跳重校验、`Sources.txt` 规则、冒烟覆盖）。 |
| 12（onscreen-capture 画面与步骤不符） | **已修复**（commit `d935be2`、`bd76e52`、`9a0edb0`；证据 `onscreen-reruns/run-01..08`） | 根因两条：① **hover skimming 移动播放头**——我们的移植在 `lanes_move_core` 的 `DragState::None` 里 `backend.seek(pointer_time)`，而原版 `EditorModel.skim` 用独立 skim 时间 + `SkimLineView` + 预览帧、**不动播放头**；窗口开在桌面光标下/指针扫过时间线就会把播放头 seek 到任意时刻——01:05 那轮 `01` 显示 0:41:08（最后一段视频 0:28 之后，只有音乐 → 预览黑）与 `03` 的 0:16:18 正是这样来的；重跑中 `--script` 模式下真实指针事件也会在两步之间清掉脚本刚设的 skim（`hover` 断言偶发 `actual null`）。修：实现原版 skimmer（`UiState.skim_time` + `Backend::set_skim` + 预览帧 + skim 线/6×6 头；seek/播放/离开 lanes 清除；不在 skimmer 上出声，音频 scrub 仍只在拖播放头时）；`--script` 模式忽略真实 OS 鼠标事件。② **固定 sleep 拍图**——`03` 无 Export 面板是窗口出现后 `sleep 6` 就到了，而脚本驱动在 `wait_idle(30 s)` 之后才跑 `command export`，机器忙时还没跑到。修：新增 `mark <label>` 脚本动词（打印 `script MARK <label>`），`onscreen-capture.sh` 每个脚本化镜头先 **断言期望状态** 再 `mark`，shell 等日志里的 `MARK`（不靠 sleep），连续两次（0.4 s）抓图必须逐字节相同才算稳定，app 提前退出或断言失败判该镜头失败；每次启动用独立 `EDITROOM_SETTINGS_PATH`（不读不写真实设置）。解锁会话连续 8 次 `ONSCREEN_SHOTS=core` 全过（8×6 张 PNG + capture.log 在 `onscreen-reruns/`），01/04/05 8 次 sha256 完全相同；`03` 8 次 sha 不同仅因导出面板显示各 run 目录下的默认输出路径（`run-XX/real-media.mp4`），状态断言 `ui.export.open=true`/`playhead=2` 均过。 |
| 10（真窗口上屏） | 可补一句 | 本轮又在解锁会话留下 14 张 2940×1846 真窗口 PNG（`onscreen/`，含新界面裁剪框/五套主题/真实分析搜索；评审修复后已按缺省 dark 重拍，`capture.log` HEAD `f44a50a` uncommitted=0）与 8 轮核心复跑（`onscreen-reruns/`，每轮 `capture.log` + `sha256.txt`，PNG 去重后 27 张，16 MB）；spike 数字未重测。 |
| 新（建议新增） | **进行中的分析子进程不可取消** | `backend/editor/search.rs` 丢弃 job 只在素材之间置 cancel；正在跑的 whisper/tagger 子进程由 `editroom-analysis` 的 `run_command_status` 只在超时时杀进程组，没有外部 cancel 入口（改它属路线 A，不在本路范围）。影响：长素材转写期间重建索引（例如改了 `analysis.*`）或退出 app，旧子进程最长残留到 `whisperTimeoutSecs`（默认 300 s）；无关设置键已不再触发重建（P2-2 修复），`shutdown()` 已清 `search_job`（P2-3 修复）。建议由路线 A 在 `run_command_status` 加 cancel 句柄（杀进程组）后，本路 `SearchJob` 把 `cancel` 传下去。 |
| 新（建议新增） | **skim 出声与 `playFromSkimmer` 设置键** | Wave 4 的 skimmer 已实现原版主干（独立 skim 线/头、预览帧、不动播放头、Space 从 skimmer 起播=原版缺省 true、`duration > 0` 守卫、`snapFrame` 帧对齐）；未做：原版 skim 时也播 80 ms scrub 声（`EditorModel.scrubSound(at:)`），以及原版 Settings›Shortcuts 的 `playFromSkimmer` 设置键（需在 `editroom-settings` 新增键 + Settings 面板控件；目前固定按原版缺省 true）。 |

## `docs/FULL-PARITY.md` §10 遗留矩阵建议修改

| 行 | 建议 |
| --- | --- |
| `app.theme` 切换 | 改为 **已实现**：五档 `dark`（缺省，原版 `AppTheme.saved ?? .dark`，Theme.swift:52）/ `system`（原版 `auto`，按 `window.appearance()` 取 Light/Dark）/ `grey` / `amber` / `light`；四套非 system 调色板逐值移植自 `Palette.dark/grey/amber/light`；键缺失或未知值回退 `dark`，`Choice::parse` 只收与面板白名单一致的五个拼写；Settings 面板 `‹ value (resolved) ›` 步进，热加载；真窗口截图 `onscreen/07..11_theme_*.png`（默认镜头为深色）、离屏 `e2e/shots/01..04_theme_*.png`。**差异**：原生菜单栏仍由系统按系统外观绘制，不随 `app.theme` 变。 |
| 导出面板裁剪中心 | 改为 **已实现**（issue 7 修复，见上）；`--export-reframe` 是扩展；headless `--export`（`cli.rs`）不带中心。 |
| 真实模型覆盖 | 把「App 搜索面板 tagger 硬编码 unavailable」改为 **已接入**：`backend/editor/search.rs` 后台线程按库签名或分析配置摘要（`analysis.*` 相关字段）重建索引（无关设置不重启分析），`AnalysisConfig::load()`（whisper CLI + `taggerCmd`/`taggerUrl`），先缓存后新鲜分析，面板显示两条 provider 状态、进度（`Index` 前 0/N）、降级原因与逐素材失败；`shutdown()` 清 `search_job`；真机跑通 CLIP 打标搜索（`mountain`→slideshow）与 whisper 转写搜索（`quick brown`→speech_en），截图 `onscreen/12,13_*.png`、`e2e/shots/11,12_*.png`。**仍未实跑**：`taggerUrl` loopback HTTP 端点（属分析路）；进行中的子进程不可立即取消（见上）。 |
| 小项（issue 8） | 改为 **已完成**（见上）。 |
| Audio Scrubbing 可听性 | 「无设备优雅静音并记一次 stderr」仍成立；顺带修了 error 回调无上限刷 stderr（限频）。 |
| 新增一行（建议放 §9/§10） | **时间线 skimming**：原版是独立 skim 线 + 预览帧、不动播放头；本路修掉了移植里 hover 移动播放头的偏差，补齐 Space 从 skimmer 起播（原版缺省）、`duration > 0` 守卫与 `snapFrame` 帧对齐，并有 UI 层单测断言 hover 只 `set_skim` 不 `seek`（`ui.skim_time`、`hover` 脚本动词）。未做：skim 时出声；原版 `playFromSkimmer` 设置键。 |

## 未验证 / 风险

- 主题：真实系统外观切换（Auto 跟随系统 Dark↔Light 实时变化）未在运行中切换系统外观验证（只验证了启动时 `window.appearance()` 解析：本机为 Light）。
- 搜索：`taggerUrl`（loopback HTTP）未在 app 里实跑；whisper 仅 base.en 模型、两个素材；超时/损坏模型在 app 里的 `notes` 呈现只由单测/代码路径覆盖（分析路有真实降级矩阵，app 里未逐个复现）。
- 导出裁剪中心：仅 16:9→9:16 与红蓝分色片源做像素证据；square/custom 形状只走同一 `output_size`/`geometry` 单测。
- `--script` 模式忽略真实鼠标事件是从 Wave 4 开始的行为（仅影响脚本驱动会话，产品窗口不受影响）。
- 真窗口复跑 8 次期间机器仍有其它成员的编译负载（`load` 未逐次记录进 capture.log，capture.log 记录了 HEAD/uncommitted/会话状态）。
- 评审后 flake-hunt 发现的既有 flake（`9d47e8a`）：`closed_loopback_addr()` 只靠 bind 验证候选，macOS ControlCenter 监听 `*:7000` 时 `bind(127.0.0.1:7000)` 仍成功 → 「已关闭端口」实际可达（「reachable in 0 ms」）；现候选必须在探查 listener 释放后 connect 也失败。与本路改动无关，但影响门禁稳定性，建议在合并记录里提一句。
- 评审（ACCEPT WITH CHANGES）后的改动：P1-1（缺省 dark，含 `editroom-settings` 一处缺省值 + 测试）、P2-1/2/3（搜索进度/重建条件/shutdown 清 job）、P2-4（Space 从 skimmer、守卫、帧对齐、UI 单测）、P2-5（REPORT 稳定判定措辞）、P2-6（`crops` 容差 0.001 与 `cover_canvas` 一致）、P2-7（rerun 证据去重 28→16 MB）、P3（`Choice::parse` 拼写与面板白名单统一、`onscreen-capture.sh` trap 清 `APP_PID` 与 `cd || exit`、uncommitted 计数先于写日志）。
