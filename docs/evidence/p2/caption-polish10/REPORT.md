# Issue 43 — Wave 9 残余（字幕文本框鼠标、TabStrip 实测宽度、E2E `cmd-z` 偶发根因）

分支 `team/caption-polish10`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/caption-polish10`，基点 main `798c280`）。
首轮提交：`777ec82`（字幕文本框鼠标点击/拖选/⇧ 点击）、`fc1b94c`（TabStrip 实测宽度）、`33360b4`（应用层临时跳过无链接文件夹的
folder sync —— 复审 P2-1 已撤销）、`629f931`（rustfmt）、`3ef0d32`（公开 API 快照）、`6b8e617`（首轮证据）。
复审（ACCEPT WITH CHANGES）修复提交：`80a56f5`（`editroom-editor`：`apply_folder_plan` 仅在真改动文档时 `commit_live`，P1-1）、
`8df2757`（撤销应用层跳过、恢复无条件 Sync job 并补回归测试，P2-1）、`d272238`（注释与定点 `debug_assert`，P3）、
`20eb87f`（merge main `69aa644`，含 media-flake10）、`e26766a`（merge main `3e22fff`，含 media-long10；本文件 §5 的门禁/E2E
就在这个代码 HEAD 上运行）、`2f6ad7d`（merge main `12714c0`，仅证据/gates 日志，`crates/`、`scripts/`、`docs/api` 无差异）；
随后为证据提交（本文件所在提交，HEAD 形如 `2f6ad7d`+1）。
证据与门禁日志在本目录（`gates/`、`e2e.log`、`shots/`）。
机器/会话：Mac16,12 · macOS 27.2.1 · Apple M4 · Rust 1.100.0；会话状态见 `e2e.log` 首行（离屏 `--script` 渲染，不依赖真实鼠标/窗口焦点）。

## 0. 交付范围

| 项 | 状态 | 位置 |
| --- | --- | --- |
| 1. 字幕文本框鼠标点击定位光标、拖动选择、⇧-点击扩展选区（Wave 9 P2-3） | ✅ | `crates/editroom-app/src/text_input.rs`（`TextInput::place_cursor`）、`inspector.rs`（`caption_text_hit`、`CAPTION_TEXT_PAD_X`/`CAPTION_TEXT_BORDER`、焦点态 `.on_mouse_down`）、`content.rs`（`DragState::CaptionText`、`caption_text_mouse_down`/`caption_text_down_core`/`caption_text_drag_core`/`caption_text_offset_at`，root 与 lanes 的 move/up 路由） |
| 2. TabStrip 溢出改用实测宽度（Wave 9 P2-2） | ✅ | `state.rs`（`UiState::tab_strip_width`）、`content.rs`（`tab_strip_visible_range` 增加 `more_width` 参数、`tab_strip_visible_range_measured` 定点、`tab_more_button_width`、`tab_more_label`、`tab_strip_window_range`、`title_bar` 记录 flex 盒宽度并按标签实测溢出胶囊） |
| 3. E2E `cmd-z` 偶发根因 | ✅ 已定位并从根上修复（`editroom-editor`，见 §2.3 与复审 P1-1） | `crates/editroom-editor/src/folders.rs`（`Editor::apply_folder_plan` 先把 plan 应用到暂存副本，文档未变则不 `commit_live`/不记 undo/不 bump revision，同原版 `EditorModel.swift:1781–1782`）；`crates/editroom-app/src/backend/editor.rs`（window-activation 的 Sync job 保持无条件启动） |
| 4. 弹层下层 hover/move 仅外观（可选） | 仅记录，未改 | 见 §6 |
| 复审 P3 注释/断言 | ✅ | `content.rs`（`TITLEBAR_RIGHT_GROUP_ALLOWANCE` 首帧回退说明、lanes 监听器注释纠正、定点单调收敛 `debug_assert`）、`inspector.rs`（光标条 1.5 pt 偏移说明） |
| i18n | 无新增 key（Key 仍 623）；`docs/I18N.md` 未改 | — |
| 公开 API 快照 | 已重生成（+14 行，均为新增 pub/pub(crate) 项；复审修复未再改 API，`--check` 通过） | `docs/api/PUBLIC-API.md`（`3ef0d32`） |
| 文档 | `docs/E2E.md` 字幕文本框一行补充真实窗口鼠标语义（脚本步骤不变） | `docs/E2E.md` |

## 1. 写前检索与复用结论（候选 → 结论）

| 能力 | 候选既有实现（file:line） | 复用结论 |
| --- | --- | --- |
| 折行 / 可见行窗口 / 行内列映射 | `crates/editroom-app/src/text_input.rs`：`wrapped_lines`、`line_index_at`、`visible_line_window`、`move_to` 的 anchor 规则 | **复用**：`caption_text_hit` 直接调 `wrapped_lines` + `visible_line_window`；`TextInput::place_cursor` 只包一层 `move_to` 并清 `desired_col`，不新写选区规则 |
| 字幕文本框几何常量与绘制 | `crates/editroom-app/src/inspector.rs:760–970`：`CAPTION_TEXT_WRAP_WIDTH`、`caption_char_width`、`CAPTION_TEXT_LINE_HEIGHT`、`CAPTION_TEXT_PAD_Y`、`caption_line_pieces`、`caption_text_field` | **复用同一组常量**（新增 `CAPTION_TEXT_PAD_X=8` / `CAPTION_TEXT_BORDER=1` 显式化 `px(8)` + `border_1`，GPUI/Taffy 边框占布局尺寸），命中与绘制共用同一折行/可见窗口模型 |
| 文本焦点与失焦提交 | `content.rs`：`root_mouse_down_core`（`caption_field_bounds` 判内外 → `set_text_focus_core(None)`）、`focus_caption_text_core`、`commit_caption_text_edit_core`、`cancel_caption_text_edit_core`、`caption_text_typed_core` | **不改**：字段 `on_mouse_down` 只置光标/选区并置 `DragState::CaptionText`（无 `.occlude()`、无 `stop_propagation`），root 的点击别处仍按原判内外失焦提交；字段自身 `on_click` → `UiAction::Focus` 在已聚焦同一块时早退 |
| 指针拖拽状态机 | `content.rs`：`DragState::Slider`/`Wheel`/`Marker` + `root_mouse_move_core`/`root_mouse_up_core`；lanes 区有自己的 move/up 监听（无 `.occlude()`），既有 `Marker` 在 `lanes_move_core`/`lanes_up_core` 里单独路由 | **复用**：新增 `DragState::CaptionText`，按 `Slider` 同一模式在 root move/up 驱动；lanes 监听先于 root 到达，同样路由/收尾（与 root 幂等） |
| 布局宽度记录 | `inspector.rs:3000` `bounds_recorder`（`widgets::canvas_of` + `Arc<Mutex<…>>`）；`content.rs:8774` `reframe_bounds` 同样的 canvas 记录 | **复用同一模式**：`title_bar` 的 flex 项内挂 `widgets::canvas_of` 记录 `tab_strip_width`（`Arc<Mutex<Option<f32>>>`），不新造测量机制 |
| 文本实际宽度测量 | `crates/editroom-app/src/timeline/lanes.rs:1000` `text_width`（`window.text_system().shape_text` + `widgets::text_run_len` + `theme::SANS` + `widgets::mono_fallbacks`）；`widgets.rs:44` `paint_text` | **复用同一 shaping 写法**：`tab_more_button_width` 用 `text_run_len`（UTF-8 字节长度，CJK 必须）、`widgets::ui_fallbacks()`（当前语言 CJK fallback）、`theme::SANS`、11.5 pt MEDIUM（与 `tab_more_button` 的 `.text_size(px(11.5)).font_weight(MEDIUM)` 一致）；shape 失败时回退旧的 124 pt 常量 |
| Tab 溢出分段模型 | `content.rs:6810–6940`：`tab_strip_bounds`、`single_tab_cluster_*`、`tab_row_*`、`tab_strip_visible_range`、`tab_strip_hidden_indices` | **保留**原版语义（连续可见段、始终含活动标签、隐藏清单为补集）与单标签居中/`+`/关闭/右键菜单；`tab_strip_visible_range` 改为接受注入的 `more_width`，`tab_strip_bounds`/`TITLEBAR_RIGHT_GROUP_ALLOWANCE` 为首帧/无法测量时的模型 |
| 源文件重命名/换格式（P2-1 复审发现） | `editroom-editor/src/folders.rs` `plan_sync` 步骤 2/4（bookmark 重定位直接导入的素材、同 stem 异扩展名替换）不依赖链接文件夹 | **不能**在 app 层按「无链接文件夹」跳过 Sync job；app 侧 guard 已撤销，根修在 `apply_folder_plan` |
| E2E `cmd-z` 路径 | `content.rs`：`caption_text_typed_core`、`commit_caption_text_edit_core`、`edit_caption_text_key`、`tick_marker_idle_commit`；`editroom-editor/src/document.rs`：`edit_live`/`commit_live`/`edit`/`undo`；`editroom-app/src/backend/editor.rs`：`sync_folders`/`start_folder_job`/`finish_folder_job`；`editroom-editor/src/folders.rs`：`apply_folder_plan`（原顶部 `self.commit_live()`）；原版 `/Volumes/DataExt/GitHub/Editroom/Editroom/Model/EditorModel.swift:1762–1790` | 根因与修复见 §2.3（复审 P1-1 把修复放到 `editroom-editor` 的 `apply_folder_plan`，对齐原版只在「同步后文档不同」分支 `commitLive()` 的语义） |

未新增依赖；无环境变量开关；无新设置项。

## 2. 实现摘要

### 2.1 字幕文本框鼠标

- `TextInput::place_cursor(pos, extend)`（`text_input.rs`）：`extend=false` 普通点击把光标放到 `pos`（clamp 到字符边界）并收起选区；`extend=true`（⇧ 点击/拖动）沿用 `move_to` 的锚点规则：无锚点时以原光标为锚点，光标移到 `pos`，回到锚点即收起选区。
- `inspector::caption_text_hit(input, x, y)`（纯函数）：把焦点态文本框坐标（相对字段 bounds 左上角）映射到字节偏移；行列几何与绘制完全一致：`border_1 + px(8)` / `border_1 + py(6)`、行高 15、`wrapped_lines(CAPTION_TEXT_WRAP_WIDTH, caption_char_width)`、`visible_line_window(lines, cursor)`；点击首行上方/末行下方夹到可见窗口首/末行（1–4 行滚动窗口），列取最近的字符边界（恰好半数向行首，半开），始终落在 UTF-8 字符边界；空行/尾随换行落在空行起点。绘制侧内联光标条（1.5 pt flex 项）会让光标之后的文本右移 1.5 pt，命中按纯文本 run 计算，偏差 ≤1.5 pt（小于最窄保守字宽空格 3.4 的一半 1.7 pt），已在绘制处注释。
- `content.rs`：焦点态字段 `.on_mouse_down(Left)` → `caption_text_mouse_down` → `caption_text_down_core`（`text_focus == CaptionText`、按 `caption_field_bounds["caption-text-field"]` 判内外、`place_cursor(offset, shift)`、置 `DragState::CaptionText`）；root `on_mouse_move` → `root_mouse_move_core` 的 `CaptionText` 分支 → `caption_text_drag_core`（`place_cursor(offset, true)`，锚点不动）；root `on_mouse_up` → `root_mouse_up_core` 的 `CaptionText` 分支结束拖拽；指针在 lanes 上时 lanes 区自己的 move/up 监听（先于 root 到达）同样路由/收尾（命中夹到末行/行尾，与 root 幂等）。
- 与既有行为的关系：字段内按下 → root 的 `root_mouse_down_core` 看到落在 `caption-text-field` bounds 内 → 不失焦；点别处 → 仍走 `set_text_focus_core(None)` 失焦提交（TestWindow 测试断言提交是一步 undo）；不动时间线字幕块/片段选择（测试断言 `caption_selection` 与 clip selection 不变）；`script_mode` 下鼠标处理一律早退，脚本驱动与既有 13 shots 行为不变。

### 2.2 TabStrip 实测宽度

- 标题栏 tab strip 的 `flex_1 min_w_0` content box 上挂 canvas 记录其实际布局宽度到 `UiState::tab_strip_width`（flex 布局已扣掉交通灯、右侧 pill 组、padding 与两个 gap，因此自动随窗口尺寸/语言/可编辑态变化）。
- `tab_strip_window_range(ui, window, window_width, tab_count, active)`：优先用实测 `tab_strip_width`，首帧（未绘制）或测量不可用时退回 `tab_strip_bounds(window_width, TITLEBAR_RIGHT_GROUP_ALLOWANCE)`；溢出胶囊宽度用 `tab_more_button_width(window, label)`（固定 chrome `10*2 + 5 + 7.5` + `shape_text` 实测当前语言标签宽度；shape 失败回退 `TAB_MORE_WIDTH=124`）。
- `tab_strip_visible_range_measured(available, count, active, |hidden| more_width)`：先判全部容纳（`tab_row_min_width`）；否则在隐藏数上做单调定点（从 1 个隐藏起，`hidden_{k+1} = count - fit(hidden_k)`；要求 `more_width` 随隐藏数非减，debug 构建用 `debug_assert` 断言并在未收敛时 panic；标签宽度只在位数/单复数边界跳变，实际 1–3 步收敛），再调 `tab_strip_visible_range(…, more_width)`（原版 `TabStrip.split` 语义：连续段、活动标签在段内、隐藏为补集）。
- 单标签居中簇（`single_tab_cluster_*`）、`+`、关闭 ×、右键菜单、`tab_more_button` 行为未改。

### 2.3 E2E `cmd-z` 偶发：根因与修复

**现象（Wave 9 REPORT §5）**：run 1 在 `caption-edit 0` → `shift-enter` → 逐键 `f` `o` `x` → `enter` 提交 → `cmd-z` 后，偶发 `captions.blocks.0.text` 为 `"quick brown f"` 而非 `"quick brown"`。

**根因**：窗口激活回调 `on_window_activated_core` → `Backend::sync_folders()` 启动后台 `FolderJob::Sync` job；即使无事可同步，`FolderJobContext::plan(Sync)` 也返回一个空 plan，完成时 `finish_folder_job` → `Editor::apply_folder_plan` 第一行无条件 `self.commit_live()`。当这个 job 恰好在字幕逐键输入期间完成（激活事件由系统异步送达，高负载/合并后首次运行更容易落到输入中间），正在进行的字幕 live 会话被提前提交成一步 undo，下一次按键开新会话（快照 = 已提交的中间稿 "quick brown f"）；Enter 提交后 `cmd-z` 回到的正是中间稿。这与「一次 `quick brown f`、之后 5 轮与复跑均不复现」的时序特征吻合（每次激活只发生一次，完成时刻相对脚本步骤是随机的）。

**修复（复审 P1-1，根修在 `editroom-editor`）**：`Editor::apply_folder_plan`（`crates/editroom-editor/src/folders.rs`）先把 plan（Sync / Reload / Locate）应用到 `project` 与 `unreadable` 的暂存副本；若暂存文档与当前文档相同（空 Sync、无变化的 Reload、校验不再通过的 Locate），只保留 `unreadable` 的新记录，直接返回 outcome（`changed=false`），**不** `commit_live`、不记 undo、不 bump revision、不改 dirty。只有真会改动文档时才 `commit_live()`（把打开的 live 编辑结算成更早的一步，同原版 `mutate`/`EditorModel.swift:1781–1782`）并把暂存文档作为下一步提交。这样窗口激活的 Sync job 即使每次都跑、恰好落在字幕输入/滑杆拖动中间，也不会再拆分 live 会话。

**复审 P2-1（撤销应用层 guard）**：首轮在 `EditorBackend::sync_folders` 里按「工程无链接文件夹」跳过 Sync job 是错的——`plan_sync` 步骤 2/4（按 bookmark 跟踪直接导入素材的重命名/移动、采纳同 stem 异扩展名替换）不依赖链接文件夹，且 job 完成是 folder 状态/media view 的刷新点。该 guard 已撤销（`sync_folders` 恢复无条件启动 Sync job），根修由上面的 editor 修复承担。

## 3. 红→绿证据

- **E2E `cmd-z` 根因（editor 修复，复审 P1-1）**
  - 红：临时把 `apply_folder_plan` 恢复为「先无条件 `commit_live()` 再判是否无变化」的旧行为，跑
    `cargo test -p editroom-editor --test folders a_noop_sync_plan_does_not_split`
    → `test a_noop_sync_plan_does_not_split_an_open_live_edit ... FAILED`：
    `left: ["Import", "Add Marker", "Rename Marker"]` / `right: ["Import", "Add Marker"]`（空 Sync plan 把打开的 rename live 编辑提前提交成了单独一步）。
  - 绿：恢复修复后 `a_noop_sync_plan_does_not_split_an_open_live_edit` 与
    `a_changing_sync_plan_commits_an_open_live_edit_as_its_own_earlier_step` 均 `ok`；`editroom-editor --test folders` 全 22 个测试通过。
  - 应用层 `a_noop_folder_sync_job_does_not_split_an_open_live_edit`（走真实 worker 的 Sync job）在 editor 修复后通过。
- **P2-1 应用层回归**：`window_activation_sync_relinks_directly_imported_media_without_linked_folders`（macOS，bookmark）：直接导入的 wav（无链接文件夹）改名后 `sync_folders()` 仍启动 job 并把素材路径/默认名跟随到新文件；撤销 guard 前此测试不成立。
- **字幕文本框鼠标 / TabStrip 实测宽度**：新增功能，无「修前失败」的旧测试；新增测试见 §4（`caption_text_field_mouse_click_drag_and_shift_click_selects` 走真实 GPUI TestWindow 派发；
  `tab_strip_records_its_measured_box_and_button_width` 在真实 TestWindow 里验证记录到实测宽度且范围与纯函数一致）。

## 4. 测试

| 测试 | 位置 | 覆盖 |
| --- | --- | --- |
| `caption_text_hit_maps_clicks_through_wrap_scroll_and_utf8` | `inspector.rs` | 纯几何：ASCII/空格宽度、半字符舍入（半开）、越界到行首/行尾；`héllo 世界` 多字节边界；40 字符折行（36/4）第二行列映射；显式换行；10 行文本 1–4 行滚动窗口（可见窗口 6..10，首行上方/末行下方夹紧）；空文本/尾随换行 |
| `mouse_placement_collapses_extends_and_clamps_to_char_boundaries` | `text_input.rs` | `place_cursor`：普通点击收起选区、clamp 回字符边界、拖动从按下点生长、回到锚点收起、⇧ 点击保留锚点 |
| `caption_text_field_mouse_click_drag_and_shift_click_selects`（`#[gpui::test]`） | `content.rs` | 真实 GPUI TestWindow：按下置光标、拖动选择（往返）、松开结束、⇧ 点击扩展（已有选区 / 无选区两种）、选区不碰字幕块/片段选择、输入后点别处失焦提交为一步 undo、撤销还原 |
| `tab_strip_splits_overflowing_tabs_and_always_keeps_the_active_one`（更新） | `content.rs` | 注入 `more_width` 后原穷举不变量（宽度×数量×活动标签×多档胶囊宽度）仍成立；原 124 pt 期望不变 |
| `tab_strip_splits_with_measured_more_button_widths`（新） | `content.rs` | 英文实测胶囊（64）比 124 pt 多显示一个标签、CJK 宽标签（96）回到 4 个；活动标签锚定；常量闭包与单遍结果一致；随隐藏数变宽的标签定点（20 标签/932.5 pt：单遍 9 个 vs 定点 8 个）；胶囊越宽显示数不增 |
| `tab_strip_records_its_measured_box_and_button_width`（`#[gpui::test]`，新） | `content.rs` | 真实窗口：6 个标签渲染后 `tab_strip_width` 被记录且落在合理范围、`tab_more_button_width` 实测英文标签 > chrome 且 < 124、`tab_strip_window_range` 等于实测宽度的纯分段 |
| `a_noop_sync_plan_does_not_split_an_open_live_edit`（新，复审 P1-1） | `editroom-editor/tests/folders.rs` | 空 Sync plan 在打开的 live 编辑（marker rename）期间应用：不记 undo、会话保持打开、两次 rename 合成一步；红→绿见 §3 |
| `a_changing_sync_plan_commits_an_open_live_edit_as_its_own_earlier_step`（新，复审 P1-1） | `editroom-editor/tests/folders.rs` | 有变化的 Sync（新文件进入）仍先结算 live 编辑为更早一步、同步改动为下一步（原版 `mutate` 语义不回退） |
| `a_noop_folder_sync_job_does_not_split_an_open_live_edit`（新，复审） | `backend/editor.rs` | 真实 worker 的 Sync job（空 plan）完成时不拆分打开的 live 编辑；撤销后第二次 rename 仍合成一步 undo |
| `window_activation_sync_relinks_directly_imported_media_without_linked_folders`（新，复审 P2-1，macOS） | `backend/editor.rs` | 无链接文件夹 + 直接导入的媒体改名 → 窗口激活 `sync_folders()` 仍启动 job 并重定位素材（路径与默认名跟随），不产生第二个/离线条目 |

## 5. 门禁与 E2E

门禁在合并后的代码 HEAD `e26766a`（= 修复 + merge main `3e22fff`（media-long10））上、跟踪树干净（`docs/evidence/p2/caption-polish10/` 之外 0 处改动）
运行；随后 merge 了 main 的纯证据提交 `12714c0`（`git diff e26766a..HEAD -- crates scripts docs/api docs/DUPLICATES.tsv` 为空）。
HEAD / 机器 / 工具链 / 每条日志与命令的对应见 `gates/provenance.txt`。日志在 `gates/`，每条记录退出码：

| 命令 | 退出码 | 日志 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 0 | `gates/fmt.log` |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy.log` |
| `cargo test --workspace -j 3` | 0（77 个测试套件：1435 passed / 0 failed / 10 ignored） | `gates/test.log` |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `gates/build-evidence.log` |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy-evidence.log` |
| `scripts/api-snapshot.sh --check` | 0（合并 main 后仍 up to date） | `gates/api-snapshot.log` |
| `scripts/dup-ledger.py --check` | 0（无未登记重复；1 条既有登记仍复现） | `gates/dup-ledger.log` |
| `scripts/dup-ledger.py --selftest` | 0 | `gates/dup-selftest.log` |
| `CARGO_JOBS=3 scripts/smoke.sh`（临时 `.media` 符号链接指向主仓 `.media`，跑完已删除） | 0（`SMOKE OK: window rendered a non-blank frame`） | `gates/smoke.log` |

E2E（`CARGO_JOBS=3 E2E_OUT_DIR=docs/evidence/p2/caption-polish10 bash scripts/e2e-captions-ui.sh`，脚本未改）：
- 同一代码 HEAD 上逐次运行 **3 次**，每次均 PASS、13 张 shots，run 1 / zh-Hans / ja 三个窗口进程 exit 0、stdout 均 0 字节；三次的完整日志分别是
  `gates/e2e-run1.log`、`gates/e2e-run2.log`、`gates/e2e-run3.log`，`e2e.log` 是第 3 次的完整日志（`shots/` 也是第 3 次的图；
  `git HEAD: e26766a…`，`tracked changes outside docs/evidence/p2/caption-polish10: 0`，`lock state: locked`——离屏 `--script` 锁屏也能跑）。
- run 1 含 `caption-edit` → `shift-enter` → 逐键 `f` `o` `x` → `enter` → `cmd-z`（断言 `captions.blocks.0.text="quick brown"`），三次全部通过；13 shots 文件名与 Wave 9 一致：
  `01_caption_selected_en`、`02_caption_editing_en`、`03_caption_panels_en`、`04_caption_shadow_transform_en`、`05_caption_style_focus_en`、`06_caption_zh_hans`、`07_caption_ja`、`08_caption_multiline_en`、`09_caption_font_picker_en`、`10_caption_palette_en`、`11_caption_context_menu_en`、`12_caption_slider_drag_en`、`13_caption_section_folded_en`（每张 < 1 MB；sha256 见 `e2e.log` `## shots`）。
- 离屏 `--script` 没有真实鼠标，所以字幕文本框的鼠标交互不在 E2E 里，由 §4 的 `TestWindow` 派发测试 + 纯几何测试覆盖；E2E 同时证明脚本模式行为未变、13 shots 未被破坏。

说明：门禁与 E2E 在 `e26766a` 上运行；本 REPORT、`gates/`、`e2e.log`、`shots/` 是随后的纯证据提交（不含代码改动）。上一轮（`6b8e617`）在单次 `e2e.log` 上声称「连续 3 轮 PASS」但只保留了最后一次日志——本轮已按复审要求把三次调用的日志分别保存（`gates/e2e-run{1,2,3}.log`）。

## 6. 残余风险 / 未验证项

- **字幕文本框鼠标**：真窗口物理鼠标点击/拖动未在解锁的物理屏幕验证（本机 ToDesk/合成鼠标限制同 issue 32/38；本轮由真实 GPUI `TestWindow` 派发 + 纯几何单测覆盖）。命中列用与折行相同的保守字符宽度估算（ASCII 7.4 / 空格 3.4 / 非 ASCII 12.0 pt），不是实际字形 advance，比例字体下可能偏差几个 pt（与既有折行口径一致）；内联光标条使其后的文本右移 1.5 pt，命中不计它（≤1.5 pt 偏差，已注释）。
- **未聚焦态点击**：未聚焦的紧凑框点击仍是原有行为（聚焦、光标在末尾），不会把光标放到点击位置（未聚焦框不按焦点态的行网格布局）。
- **拖动越界滚动**：拖动可将光标带到当前可见窗口的首/末行（超出夹到末行行尾/首行行首），但不会在 4 行滚动窗口外自动滚动继续选；双击选词未实现。
- **TabStrip 实测宽度**：首帧（尚未绘制）与 shape 失败时仍回退 `tab_strip_bounds` + `TITLEBAR_RIGHT_GROUP_ALLOWANCE=400` / `TAB_MORE_WIDTH=124`；窗口 resize 或切换 tab 后有一帧滞后（33 ms tick 的 `cx.notify` 会重画校正，离屏 `--script` 每张 screenshot 前 `draw_frame` 也会重画；单标签不触发溢出分段）；每帧对「N more tabs」标签做一次 `shape_text`（小字符串，未单独缓存）；胶囊标签宽度按按钮同样字体（UI 字体 + 当前语言 CJK fallback，11.5 pt MEDIUM）测量，与绘制实际 shaping 一致，但若以后改按钮字号/字重需同步 `tab_more_button_width` 里的 11.5/MEDIUM；`tab_strip_visible_range_measured` 的定点收敛依赖 `more_width_for` 随隐藏数非减（debug 构建有 `debug_assert`）。
- **E2E `cmd-z` 偶发**：根因修复在 editor 的 `apply_folder_plan`（任何 Sync/Reload/Locate plan 不变更文档时都不再 `commit_live`），应用层 Sync job 保持无条件启动。本路在修复前未复现 Wave 9 那一次偶发（属时序竞态），用单测确定性复现了机制并给出红→绿；E2E 见 §5。**残余**：`import_scanned`（导入）与 `finish_save`（保存收尾）仍会 `commit_live`/`end_live_edit`——两者都是显式用户操作（导入任务完成、Cmd-S 写完后结算 live 会话），原版 `mutate`/`write(to:)` 同样先 `commitLive`，保持不变；若将来出现**后台自动**触发的导入/保存落在 live 编辑中间，需同样改为暂存后比较。
- **弹层下层 hover/move（issue 43 可选第 4 项）**：未改，仅记录——弹层卡片为避免 `.occlude()` 的 root move/up 陷阱只看 mouse-down 的 `stop_propagation`，指针在弹层上移动时下层控件的 hover 高亮仍可能变化（纯外观，不影响点击/状态）。
- **i18n**：无新增文案，Key 仍 623；未改 `docs/I18N.md`。
- **重复台账 / API**：`scripts/dup-ledger.py --check` 通过（1 条既有登记，无新增近似实现）；`docs/api/PUBLIC-API.md` 已重生成并在合并 main 后保持 up to date。
- **真窗口鼠标类**：tooltip/Font 弹层/色板/右键菜单/多行剪贴板/滑杆拖动的物理鼠标仍未验（同 issue 32/38，属 Wave 9 既有残余，不在本路范围）。
