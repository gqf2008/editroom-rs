# REVIEW-P1 — Phase 1 独立评审记录（进行中，待回填处置状态）

> 评审对象：`team/editor-core`（adbfd39）、`team/editor-interaction`（5410d07）、`team/ui-shell`（0daf99a）。
> 方式：Leader 起三个彼此独立的评审代理（均非作者，只读，未修改仓库），各自拿到一份任务书与完整 diff。
> 结论均为 **ACCEPT WITH CHANGES**，无 P0。P1 修复由各自成员在工作区完成并补回归测试后由 Leader 复核合并。
> 本文件在修复完成后回填每条处置与最终状态。

## 1. 结论总览

| 评审 | 对象 | 结论 | P0 | P1 | P2 |
| --- | --- | --- | ---: | ---: | ---: |
| R1 | team/editor-core（editor crate 6 提交，~6100 行） | ACCEPT WITH CHANGES | 0 | 4 | 12 |
| R2 | team/editor-interaction（命令表 + 几何/命中/trim/选择，~4900 行） | ACCEPT WITH CHANGES | 0 | 2 | 7 |
| R3 | team/ui-shell（app 模块化 + 真实媒体 + 对照证据，~5700 行） | ACCEPT WITH CHANGES | 0 | 7 | 若干 |

## 2. 发现（原始记录，待回填处置）

### R1 — editor-core

P1：
1. `Editor::trim` 未实现原版 trimLimits（`document.rs:300-311`、`editroom-project/src/edit.rs:270-334`）：不查同轨相邻片段（可裁出重叠→导出 Unsupported）；minDur 用 `MIN_CLIP`(1/60) 而非 `max(MIN_CLIP,1/fps)`；image/freeze 可裁出负 start（与 `media_timeline` 夹 0 不一致）。
2. 组裁剪（链接音画）无法一步撤销：`TrimEdit` 只带单 clip、`Editor::trim` 只裁一个；原版 `TimelineCanvas.swift:930-946` 用同一 d 一起裁、一次 mutate。
3. 缩略图缓存比较方向反：`visuals.rs:279-281,640` 先小后大永远拿到小图。
4. `Editor::save`/`open` 相对路径时 `relativePath` 写错：`project_io.rs:81-84`，`Path::new("out.room").parent()==Some("")` 丢 `..`；save 写盘失败前已改内存。

P2：
5. 波形缓存忽略 `peaks_per_second`（`visuals.rs:553-558`）。
6. `last_job_error` 永不清除（`visuals.rs:435-439`）。
7. `Editor::split` 锁定轨仍成功（`document.rs:295-298`，注释错）。
8. `Playback::open` 吞 `Player::open` 错误并报 Unimplemented；骨架注释过时；lib.rs 未再导出 PlayerOptions/PlayerStats/VideoBackend。
9. 无 `Editor::clear_in_out()` 一步撤销 API。
10. 媒体丢失无可发现/重连 API（`missing_assets`/`relink`）。
11. `Editor::drop` 里 export 与 visuals 共用 deadline（`document.rs:567-573`）。
12. `start_export` 线程起不来时 `ExportJob::wait()` 永久阻塞（`export_job.rs:174-189`）。
13. `finite()` 放过溢出成 inf 的时间 → 序列化成 `null` → 自己打不开的文件（`document.rs:553-561`、`:368-380`、`project.rs` to_json）。
14. 加载工程无数值校验（fps、width/height、有限值），`EditError::BadDocument` 未使用。
15. `import(&[p,p])` added 含重复 id。
16. 测试：fixtures 缺失 ffmpeg 静默通过；gen_video 非原子；README 工作区表缺 editor/project。
JSON 兼容核对：键名/可选性与原版一致；无原版 App 真存出的样本互读证据。

### R2 — editor-interaction

P1：
1. trim 拖拽 `TrimEdit` 被 `Editor::trim` 浮点边界拒绝：头拖最左 `source_time_at` 可为 −8e-17（30fps 131/760 组合失败；例 start=2.0, source_start=0.1 → to=1.9）；60fps 最短长度差 1 ulp 被 `TrimTooShort`（2340 例中~1300）。`interaction.rs:1075-1080,1087-1092,987-1021`。
2. `goToEnd`/`previousEdit`/`nextEdit` 未贴帧、未夹 0，违反 `CommandOutcome::playhead` 契约（`commands.rs:549-568,579-584,215-219,1098-1110`）。

P2：
3. 拖拽中 clip 消失后 `finish()` 吐未校验 `to`（`interaction.rs:913-921` 未清 delta）。
4. `enabled_split` 与实际 split 条件不一致（ramped clip、半帧窗口、非网格播放头）。
5. `Rect::contains` 含最大边，与 `CGRect.contains` 半开不同（`interaction.rs:140-142`）。
6. 缺失素材 clip drag 越源起点（`timeline_map.rs:160-170`、`interaction.rs:1032-1034` 用 `source_limit.is_some()` 错代 `plays_source`）；`source_limit` 三分支无单测；`is_freeze` 重复。
7. fps≤0/NaN 未防护（`commands.rs:791,1077,1091,1101`、`interaction.rs:1058,1101`）。
8. 近似重复链接/解锁逻辑三份（`commands.rs:906-948`、`interaction.rs:1125-1157`、`editroom-project/src/edit.rs:49-87`）未登记。
9. 测试：`tests/commands.rs:875-913` 丢弃 `is_enabled` 未断言一致性；缺各类边界；CJK 标记名宽度近似。

### R3 — ui-shell

P1：
1. 音频素材时长恒 0:00（`backend/real.rs:334-336` 的 `asset_path` 未处理 audio_only；`demo.rs:493` 才是对的且成死代码）；DIFF.md:52 把 0:00 写成有意设计。
2. UI 线程阻塞 IO：`real.rs:95` `snapshot()` 首次 OnceLock 在渲染线程同步 probe 9 素材。
3. 标题未居中（`content.rs:97-100` 多一个 flex_1）但 DIFF 写 centered/same。
4. 原生 traffic lights 从未隐藏（`main.rs:76-80`），真实解锁会话双套按钮；无 `set_native_titlebar_visibility(false)`。
5. `TextRun.len` 按字符数填应为 UTF-8 字节数（`widgets.rs:35`、`timeline/lanes.rs:532`）→ `dB`/`· 200%` 尾截断。
6. DIFF.md 数字与代码/原版不符：标题栏 52 vs 44、transport 76 vs 64、GRADE 轮 68/4/8 vs 72/6/9、meter 4 vs 5、最小宽 1080 vs 1100、双 hairline（`content.rs:142` 与 `inspector.rs:25` 等）；ui-align.sh 裁剪按 52/76。
7. 解码失败静默（`real.rs:447-456` `.ok()`、1×1 降级）且 `capture.rs:113` 超时仍 exit 0；`.media/demo` 不可由仓库脚本复现（`demo.rs:479-481` 写死绝对路径）。

P2：
- `scripts/ui-align.sh`：capture 失败分支死代码；`-j 4` 不合 §11；硬编码 1470x923；外部绝对路径；未 rm 旧 PNG；Pillow 未登记。
- `--at` 不更新监看帧（`real.rs:410-425` 写死 DEMO_CLIPS[3]）；overlay_text 错烧。
- `content.rs:139` 不传 `ui.library_width`；`real.rs:192-194` track_label 错位；track id 全 0。
- inspector 伪造读数（`inspector.rs:44-49` fade_in 永远 max(0.2)、accent 写死）。
- `timeline/ruler.rs:49-58` 零宽度死循环（pps=0→NaN）。
- 高倍缩放波形未裁剪（`lanes.rs:491-521` ~2.2 万 quad/帧）。
- demo V2 `fence-2`/`jump-1` 也 linked → A1 twin 与 V1 重叠。
- capture：stdout println；头注 `[--empty]`；`--size` 解析失败静默；非 evidence 构建/无 path 挂起；`process::exit(0)` 跳过清理；ui-decode 线程无停止/join。
- 复用结论缺失（demo 替代 editroom-project 能力）；非 GUI 行为无测试。
- MONO "Menlo" 跨平台缺失；demo_dir 绝对路径。

## 3. 处置（修复后回填，2026-12-18）

### R1 editor-core — 已修复并合并（修复提交 9968a46、65ce820、8e26b3e、3859d0b、0f791bf、1b5412c、adaa101、84e1c1a、abc8d52、83c13cc、94b57de、18f7504、d6517af；合并 f0e9345）
- P1-1 trimLimits：editroom-project `trim_head/tail` 查同轨 prevEnd/nextStart（排除组与同 link）、minDur=max(MIN_CLIP,1/fps)、head≥0，新增 `EditError::TrimOverlap`；测试覆盖。
- P1-2 组裁剪：新增 `Editor::trim_group`（共享 limits、一次 edit 一步撤销、失败回滚）。
- P1-3 缩略图：`Thumb` 存请求 max_width，命中 `>=`；先小后大测试。
- P1-4 相对路径：open/save 开头 `absolute`；save 先 clone 再 stamp。测试覆盖。
- P2-5..16 全部处置（波形 pps、last_job_error 清除、锁定轨 split、Playback Result+再导出+文档、clear_in_out、missing_assets/relink、drop 分开 deadline、export spawn 失败返回 Err、to_json 非有限报错+加载校验、import 去重、fixtures 原子化+SKIPPED 可见+README）。
- 未做：drop deadline 无独立确定性回归测试；Playback 两种状态测试。

### R2 editor-interaction — 已修复并合并（d677b72、ef57c7c；合并 e5f287e）
- P1-1 trim 端点余量（TRIM_MARGIN=1e-9；30/60fps 矩阵回归 + 原例）。
- P1-2 goToEnd/previousEdit/nextEdit 统一 `max(0, snap_frame)`。
- P2-3..9 全部处置（clip 消失清 delta/step；split enabled 与 project 同一判定 + 一致性测试；Rect 半开；plays_source 用 kind&&!frozen + is_freeze 统一；fps 守卫 half_frame；linked/unlocked 单一实现；CJK 宽 + enabled↔run 一致性断言）。
- 合并时适配：`Project::to_json` 返回 Result（测试加 expect）；零 fps 测试改为断言加载时 `BadDocument` 拒绝。
- 剩余风险：`visuals.rs` 仍有一份 `is_freeze`；`set_in_point/out_point` 经 project snap 在 fps≤0 下未本地规避（加载校验已拒绝此类文件）；CJK 宽为双格近似。

### R3 ui-shell — 已修复并合并（347110d、e06a9ae、725b021；合并 f0d821b）
- P1-1 音频时长：改用 `demo::asset_path`，DIFF 改写为真实探测值。
- P1-2 probe 移到后台 worker。
- P1-3 标题居中（绝对定位整窗中心）。
- P1-4 macOS 调用 `set_native_titlebar_visibility(false)`；解锁会话实机效果未验证（写入 DIFF）。
- P1-5 TextRun.len 改 UTF-8 字节；单测。
- P1-6 指标按原版源码修正（标题栏 52、transport 76、最小宽 1080、GRADE 轮 78/3/11——评审引用的 68/4/8 与源码/截图不符，以源码为准并更新 DIFF、meter 6pt、去双 hairline、Skim 拼写等）；重出 8 张对照图与 DIFF。
- P1-7 解码失败 stderr + capture 非 0；demo 素材可复现（scripts/gen-demo-media.sh 与 gen-test-media.sh --demo）；demo_dir 相对 workspace。
- P2 全部处置（ui-align.sh 修正、--at 跟随 playhead、library_width/track_label/id、inspector 真值/空态、ruler 防死循环、波形可见区裁剪、demo A1 不重叠、capture 清理与参数报错、MONO 平台回退、22 个 app 单测、复用结论写入 DIFF）。
- 未验证：解锁会话原生标题栏隐藏效果；Linux/Windows 字体与窗口。

## 4. 合并与门禁记录

- f0e9345 merge team/editor-core：`scripts/gates.sh` GATES GREEN（全 0）。
- e5f287e merge team/editor-interaction：`scripts/gates.sh` GATES GREEN（全 0）。
- f0d821b merge team/ui-shell：`scripts/gates.sh` GATES GREEN（全 0）。
- 三份评审结论均为 ACCEPT WITH CHANGES，修复后由 Leader 复核并跑门禁后合并。

## 5. app-wiring 角色评审（四份并行，2026-12-18）

| 评审 | 角色 | 结论 | P0 | P1 |
| --- | --- | --- | ---: | ---: |
| R4 | 功能 / 交互一致性 | ACCEPT WITH CHANGES | 0 | 6 |
| R5 | 并发 / 音画同步 | ACCEPT WITH CHANGES | 0 | 4 |
| R6 | 内存安全 / 资源释放 / 许可证 | ACCEPT WITH CHANGES | 0 | 3 |
| R7 | 证据 / 基准稳健性 | ACCEPT WITH CHANGES | 0 | 3 |

R4（功能）：F1 Sticky 默认开（应 off）致拖边缘修剪无效；F2 无参数默认仍在 demo 后端致窗口内 New/Open/Import/Export 报错、拖拽导入假成功；F3 缩放后绘制与命中 pps 限幅不一致；F4 New/Open 丢未保存修改无确认；F5 offline（缺失素材）映射错；F6 交互纯逻辑无测试 + 绘/命中 1–2px 垂直偏差；P2 若干（死控件、transport 两端按钮应为 prev/next edit、文本焦点键位、enabled 菜单、滚动/缩放、标尺 drag 泄漏、offline relink 等）。
R5（并发/音画）：C1 Player::open 失败泄漏 2 线程且每次点播放重试再泄漏；C2 UI 线程同步 probe/open/save IO；C3 stop/shutdown 多余解码与无上限 join；C4 暂停/结束先显示旧静帧；P2 ticker 30Hz 无条件下唤醒、快照副作用重入、缓存指针 ABA、sync_timeline 依赖渲染、reset_with 不清 failures、--play 判据退化等。
R6（内存安全/资源）：S1 VisualCache 指针身份 ABA + IdTable/缓存不回收（still 忽略 t）；S2 导出 `-y` 直接截断目标、失败不清理、可覆盖源素材/工程；S3=C1；P2 锁中毒 expect、非 evidence capture 跳 shutdown、ffprobe 无超时不可取消、工程加载无大小上限/非普通文件、import/open/save UI 线程、失败分支刷屏、evidence 含本机绝对路径、`-` 开头路径被当 flag、save 目录目标。
R7（证据/基准）：E1 证据目录应为 docs/evidence/p1/ 且有 README+summary（gates.sh header/summary 未落文件、无法证明绑定 HEAD）；E2 CLI `--trim` 只裁单 clip 致链接音画 0.5s 错位；E3「一条命令 素材→时间线→导出」闭环不存在、README 路径跑不通、chain.log 未记 argv/cwd/HEAD/完整 ffprobe；P2 ffprobe 摘要缺 sample_rate/channels、DIFF 不实陈述、smoke 依赖 .media/demo 未写明、证据目录无 README、大提交拆分为宜。

### 处置（已修复并合并，merge 90da8ba；修复提交 b1abb4d、aa7546c、72d96a7、bde0798）

- F1–F6：全部修复。sticky/audio scrubbing 默认 off 且标注未实现、skimming on；默认启动改为 `EditorBackend(Editor::empty())`，`--demo` 仅显式；`UiState::pps` 单一限幅源；New/Open/Close dirty 时 Save/Discard/Cancel 面板；offline 按 `Editor::missing_assets()`；`YLayout` 复用 `interaction::TimelineGeometry` 常量并有一致性测试；补纯逻辑/后端单测。
- C1–C4：全部修复。`Player::open` 先建流再 spawn（失败零泄漏，注入失败测试）；后端缓存 Playback 错误不再重试；GUI import probe/open/save 移到后台线程；stop/shutdown 只 pause 不再 seek 0，`PlayerInner` 1s 有界 join；暂停仅当静帧时刻等于 playhead 才切换；`PlayerOptions::silent` 用系统时钟（D-016）。
- S1–S4：全部修复。视觉缓存内容身份键 + 持有源 Arc + revision 清理；导出写同目录临时文件成功后 rename，失败清理，已存在需确认/`--overwrite`，拒绝工程/素材目标；锁中毒恢复、`#![forbid(unsafe_code)]`、非 evidence capture 早退、`try_from_secs_f64`、工程加载 ≤64MiB/拒目录/范围校验。
- E1–E3：全部修复。`docs/evidence/p1/`（a/b/c 全分辨率 PNG、`d_ffprobe.txt`、`chain.log`、`README.md`、`summary.txt`）；`gates.sh` header+summary 落文件；CLI `--trim` 走 `trim_group` 并断言链接组一致；`scripts/p1-evidence.sh` 一条命令闭环，README 可跑。
- 复核（Verification 评审，结论 ACCEPT WITH CHANGES → 修复后通过）：18 条 P1 真实修复；新发现 N1（取消未保存确认的 Save As 后 `save_as_after` 残留，之后普通 Save As 会触发已取消的 New/Open 致数据丢失）→ bde0798 用 `SaveAsFlow` 状态机修复并加红→绿测试 `confirm::tests::cancelling_save_as_disarms_the_pending_action`；顺带修 README 颜色数、`capture-window.sh --demo`、`ExportReport::command` 文档。
- 遗留（已写入 ARCHITECTURE §3.3 / p1 README / decisions）：sticky trim、audio scrubbing、`Editor::move_clips`（片段拖动）未实现且 UI 明确提示；offline 仅在 revision 变化时刷新、应用内 relink 入口未接；交互/键盘/拖拽无 GPUI 端到端自动回放；Linux/Windows 未实机验证；解锁会话原生标题栏隐藏与真实上屏未验证；截图是离屏渲染不是 screencapture。
