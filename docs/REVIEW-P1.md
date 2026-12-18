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
