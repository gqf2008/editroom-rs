# Issue 43 — Wave 9 残余（字幕文本框鼠标、TabStrip 实测宽度、E2E `cmd-z` 偶发根因）

分支 `team/caption-polish10`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/caption-polish10`，基点 main `798c280`）。
提交：`777ec82`（字幕文本框鼠标点击/拖选/⇧ 点击）、`fc1b94c`（TabStrip 实测宽度）、`33360b4`（无链接文件夹时跳过空 folder sync
job，修复 E2E `cmd-z` 偶发根因）、`629f931`（rustfmt）、`3ef0d32`（公开 API 快照）。
证据与门禁日志在本目录（`gates/`、`e2e.log`、`shots/`）。
机器/会话：Mac16,12 · macOS 27.2.1 · Apple M4 · Rust 1.100.0；会话状态见 `e2e.log` 首行（离屏 `--script` 渲染，不依赖真实鼠标/窗口焦点）。

## 0. 交付范围

| 项 | 状态 | 位置 |
| --- | --- | --- |
| 1. 字幕文本框鼠标点击定位光标、拖动选择、⇧-点击扩展选区（Wave 9 P2-3） | ✅ | `crates/editroom-app/src/text_input.rs`（`TextInput::place_cursor`）、`inspector.rs`（`caption_text_hit`、`CAPTION_TEXT_PAD_X`/`CAPTION_TEXT_BORDER`、焦点态 `.on_mouse_down`）、`content.rs`（`DragState::CaptionText`、`caption_text_mouse_down`/`caption_text_down_core`/`caption_text_drag_core`/`caption_text_offset_at`，root 与 lanes 的 move/up 路由） |
| 2. TabStrip 溢出改用实测宽度（Wave 9 P2-2） | ✅ | `state.rs`（`UiState::tab_strip_width`）、`content.rs`（`tab_strip_visible_range` 增加 `more_width` 参数、`tab_strip_visible_range_measured` 定点、`tab_more_button_width`、`tab_more_label`、`tab_strip_window_range`、`title_bar` 记录 flex 盒宽度并按标签实测溢出胶囊） |
| 3. E2E `cmd-z` 偶发根因 | ✅ 已定位并修复（无链接文件夹路径） | `crates/editroom-app/src/backend/editor.rs`（`sync_folders` 无链接文件夹时不再起 job）+ 两个单测；残余见 §6 |
| 4. 弹层下层 hover/move 仅外观（可选） | 仅记录，未改 | 见 §6 |
| i18n | 无新增 key（Key 仍 623）；`docs/I18N.md` 未改 | — |
| 公开 API 快照 | 已重生成（+14 行，均为新增 pub/pub(crate) 项） | `docs/api/PUBLIC-API.md`（`3ef0d32`） |
| 文档 | `docs/E2E.md` 字幕文本框一行补充真实窗口鼠标语义（脚本步骤不变） | `docs/E2E.md` |

## 1. 写前检索与复用结论（候选 → 结论）

| 能力 | 候选既有实现（file:line） | 复用结论 |
| --- | --- | --- |
| 折行 / 可见行窗口 / 行内列映射 | `crates/editroom-app/src/text_input.rs`：`wrapped_lines`、`line_index_at`、`visible_line_window`、`move_to` 的 anchor 规则 | **复用**：`caption_text_hit` 直接调 `wrapped_lines` + `visible_line_window`；`TextInput::place_cursor` 只包一层 `move_to` 并清 `desired_col`，不新写选区规则 |
| 字幕文本框几何常量与绘制 | `crates/editroom-app/src/inspector.rs:760–970`：`CAPTION_TEXT_WRAP_WIDTH`、`caption_char_width`、`CAPTION_TEXT_LINE_HEIGHT`、`CAPTION_TEXT_PAD_Y`、`caption_line_pieces`、`caption_text_field` | **复用同一组常量**（新增 `CAPTION_TEXT_PAD_X=8` / `CAPTION_TEXT_BORDER=1` 显式化 `px(8)` + `border_1`，GPUI/Taffy 边框占布局尺寸），命中与绘制共用同一折行/可见窗口模型 |
| 文本焦点与失焦提交 | `content.rs`：`root_mouse_down_core`（`caption_field_bounds` 判内外 → `set_text_focus_core(None)`）、`focus_caption_text_core`、`commit_caption_text_edit_core`、`cancel_caption_text_edit_core`、`caption_text_typed_core` | **不改**：字段 `on_mouse_down` 只置光标/选区并置 `DragState::CaptionText`（无 `.occlude()`、无 `stop_propagation`），root 的点击别处仍按原判内外失焦提交；字段自身 `on_click` → `UiAction::Focus` 在已聚焦同一块时早退 |
| 指针拖拽状态机 | `content.rs`：`DragState::Slider`/`Wheel`/`Marker` + `root_mouse_move_core`/`root_mouse_up_core`；lanes 的 `lane_bounds` 有 `.occlude()`，既有 `Marker` 在 `lanes_move_core`/`lanes_up_core` 里单独路由 | **复用**：新增 `DragState::CaptionText`，按 `Slider` 同一模式在 root move/up 驱动；在 `lanes_move_core`/`lanes_up_core` 加 CaptionText 路由与收尾（lanes 遮挡 root 的 move/up，与既有 Marker 先例一致） |
| 布局宽度记录 | `inspector.rs:3000` `bounds_recorder`（`widgets::canvas_of` + `Arc<Mutex<…>>`）；`content.rs:8774` `reframe_bounds` 同样的 canvas 记录 | **复用同一模式**：`title_bar` 的 flex 项内挂 `widgets::canvas_of` 记录 `tab_strip_width`（`Arc<Mutex<Option<f32>>>`），不新造测量机制 |
| 文本实际宽度测量 | `crates/editroom-app/src/timeline/lanes.rs:1000` `text_width`（`window.text_system().shape_text` + `widgets::text_run_len` + `theme::SANS` + `widgets::mono_fallbacks`）；`widgets.rs:44` `paint_text` | **复用同一 shaping 写法**：`tab_more_button_width` 用 `text_run_len`（UTF-8 字节长度，CJK 必须）、`widgets::ui_fallbacks()`（当前语言 CJK fallback）、`theme::SANS`、11.5 pt MEDIUM（与 `tab_more_button` 的 `.text_size(px(11.5)).font_weight(MEDIUM)` 一致）；shape 失败时回退旧的 124 pt 常量 |
| Tab 溢出分段模型 | `content.rs:6810–6940`：`tab_strip_bounds`、`single_tab_cluster_*`、`tab_row_*`、`tab_strip_visible_range`、`tab_strip_hidden_indices` | **保留**原版语义（连续可见段、始终含活动标签、隐藏清单为补集）与单标签居中/`+`/关闭/右键菜单；`tab_strip_visible_range` 改为接受注入的 `more_width`，`tab_strip_bounds`/`TITLEBAR_RIGHT_GROUP_ALLOWANCE` 降级为首帧/无法测量时的模型 |
| E2E `cmd-z` 路径 | `content.rs`：`caption_text_typed_core`、`commit_caption_text_edit_core`、`edit_caption_text_key`、`tick_marker_idle_commit`；`editroom-editor/src/document.rs`：`edit_live`/`commit_live`/`edit`/`undo`；`editroom-app/src/backend/editor.rs`：`sync_folders`/`start_folder_job`/`finish_folder_job`；`editroom-editor/src/folders.rs`：`apply_folder_plan`（顶部 `self.commit_live()`） | 发现根因：窗口激活 → `on_window_activated_core` → `Backend::sync_folders` → Sync job → `apply_folder_plan` 无条件 `commit_live()` → 正在进行的字幕 live 会话被中途提交成一步 undo（见 §2.3） |

未新增依赖；无环境变量开关；无新设置项。

## 2. 实现摘要

### 2.1 字幕文本框鼠标

- `TextInput::place_cursor(pos, extend)`（`text_input.rs`）：`extend=false` 普通点击把光标放到 `pos`（clamp 到字符边界）并收起选区；`extend=true`（⇧ 点击/拖动）沿用 `move_to` 的锚点规则：无锚点时以原光标为锚点，光标移到 `pos`，回到锚点即收起选区。
- `inspector::caption_text_hit(input, x, y)`（纯函数）：把焦点态文本框坐标（相对字段 bounds 左上角）映射到字节偏移；行列几何与绘制完全一致：`border_1 + px(8)` / `border_1 + py(6)`、行高 15、`wrapped_lines(CAPTION_TEXT_WRAP_WIDTH, caption_char_width)`、`visible_line_window(lines, cursor)`；点击首行上方/末行下方夹到可见窗口首/末行（1–4 行滚动窗口），列取最近的字符边界（恰好半数向行首，半开），始终落在 UTF-8 字符边界；空行/尾随换行落在空行起点。
- `content.rs`：焦点态字段 `.on_mouse_down(Left)` → `caption_text_mouse_down` → `caption_text_down_core`（`text_focus == CaptionText`、按 `caption_field_bounds["caption-text-field"]` 判内外、`place_cursor(offset, shift)`、置 `DragState::CaptionText`）；root `on_mouse_move` → `root_mouse_move_core` 的 `CaptionText` 分支 → `caption_text_drag_core`（`place_cursor(offset, true)`，锚点不动）；root `on_mouse_up` → `root_mouse_up_core` 的 `CaptionText` 分支结束拖拽；指针越过 lanes 时由 `lanes_move_core` 继续（命中夹到末行/行尾）并在 `lanes_up_core` 收尾（lanes `.occlude()` 使 root 收不到其上的 move/up）。
- 与既有行为的关系：字段内按下 → root 的 `root_mouse_down_core` 看到落在 `caption-text-field` bounds 内 → 不失焦；点别处 → 仍走 `set_text_focus_core(None)` 失焦提交（TestWindow 测试断言提交是一步 undo）；不动时间线字幕块/片段选择（测试断言 `caption_selection` 与 clip selection 不变）；`script_mode` 下鼠标处理一律早退，脚本驱动与既有 13 shots 行为不变。

### 2.2 TabStrip 实测宽度

- 标题栏 tab strip 的 `flex_1 min_w_0` content box 上挂 canvas 记录其实际布局宽度到 `UiState::tab_strip_width`（flex 布局已扣掉交通灯、右侧 pill 组、padding 与两个 gap，因此自动随窗口尺寸/语言/可编辑态变化）。
- `tab_strip_window_range(ui, window, window_width, tab_count, active)`：优先用实测 `tab_strip_width`，首帧（未绘制）或测量不可用时退回 `tab_strip_bounds(window_width, TITLEBAR_RIGHT_GROUP_ALLOWANCE)`；溢出胶囊宽度用 `tab_more_button_width(window, label)`（固定 chrome `10*2 + 5 + 7.5` + `shape_text` 实测当前语言标签宽度；shape 失败回退 `TAB_MORE_WIDTH=124`）。
- `tab_strip_visible_range_measured(available, count, active, |hidden| more_width)`：先判全部容纳（`tab_row_min_width`）；否则在隐藏数上做单调定点（从 1 个隐藏起，`hidden_{k+1} = count - fit(hidden_k)`，标签宽度随隐藏数单调不减 → 收敛到最优一致解），再调 `tab_strip_visible_range(…, more_width)`（原版 `TabStrip.split` 语义：连续段、活动标签在段内、隐藏为补集）。
- 单标签居中簇（`single_tab_cluster_*`）、`+`、关闭 ×、右键菜单、`tab_more_button` 行为未改。

### 2.3 E2E `cmd-z` 偶发：根因与修复

**现象（Wave 9 REPORT §5）**：run 1 在 `caption-edit 0` → `shift-enter` → 逐键 `f` `o` `x` → `enter` 提交 → `cmd-z` 后，偶发 `captions.blocks.0.text` 为 `"quick brown f"` 而非 `"quick brown"`。

**根因**：窗口激活回调 `on_window_activated_core` → `Backend::sync_folders()` 无条件启动后台 `FolderJob::Sync` job；即使工程没有链接文件夹，`FolderJobContext::plan(Sync)` 也返回一个空 plan，完成时 `finish_folder_job` → `Editor::apply_folder_plan` 第一行无条件 `self.commit_live()`。当这个 job 恰好在字幕逐键输入期间完成（激活事件由系统异步送达，高负载/合并后首次运行更容易落到输入中间），正在进行的字幕 live 会话被提前提交成一步 undo，下一次按键开新会话（快照 = 已提交的中间稿 "quick brown f"）；Enter 提交后 `cmd-z` 回到的正是中间稿。这与「一次 `quick brown f`、之后 5 轮与复跑均不复现」的时序特征吻合（每次激活只发生一次，完成时刻相对脚本步骤是随机的）。

**修复**（`crates/editroom-app/src/backend/editor.rs` `EditorBackend::sync_folders`）：工程没有链接文件夹时不启动 sync job（无事可同步）。E2E run 1 的工程（`--import clip.mp4 --append`，直接文件导入）没有链接文件夹，因此激活不再产生这个空 job。

**残余**（见 §6）：工程**有**链接文件夹时，激活/手动 Reload/Locate 触发的后台 folder job 完成仍会经过 `Editor::apply_folder_plan` 的 `commit_live()`（在 `editroom-editor` 内，本路只改 `editroom-app`，未改该 crate），若恰好落在字幕输入/滑杆拖动中间同样会拆分 live 会话（多出一步 undo，不丢数据）。

## 3. 红→绿证据

- **E2E `cmd-z` 根因**
  - 红：临时移除 `sync_folders` 的「无链接文件夹跳过」后跑 `cargo test -p editroom-app -- sync_folders_without_linked_folders` →
    `test backend::editor::tests::sync_folders_without_linked_folders_starts_no_job ... FAILED`
    （断言 `backend.media_io.is_none()` 失败：无链接文件夹时激活仍起了 job）。
  - 绿：恢复修复后同一测试 `ok`；`an_empty_folder_sync_plan_splits_an_open_live_edit_like_the_e2e_flake` 确定性复现机制
    （对打开的 rename live 编辑应用一个空 Sync plan → 两次 rename + `end_live_edit` 后第一次 `undo()` 回到中间稿 "One" 而不是 "Cue"）。
  - E2E 复跑结果见 §5。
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
| `sync_folders_without_linked_folders_starts_no_job`（新） | `backend/editor.rs` | 无链接文件夹时 `sync_folders` 不起 job（红→绿见 §3） |
| `an_empty_folder_sync_plan_splits_an_open_live_edit_like_the_e2e_flake`（新） | `backend/editor.rs` | 固定 E2E 偶发机制：空 Sync plan 对打开的 live 编辑调用 `commit_live` 会拆分 undo 步 |

## 5. 门禁与 E2E

代码提交后的门禁（HEAD `3ef0d32`，工作树除本证据目录外无改动；日志在 `gates/`，每条记录退出码）：

| 命令 | 退出码 | 日志 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 0 | `gates/fmt.log` |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy.log` |
| `cargo test --workspace -j 3` | 0（76 个测试二进制 + doctest：1430 passed / 0 failed / 6 ignored） | `gates/test.log` |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `gates/build-evidence.log` |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy-evidence.log` |
| `scripts/api-snapshot.sh --check` | 0（`docs/api/PUBLIC-API.md` 已重生成 +14 行，`3ef0d32`） | `gates/api-snapshot.log` |
| `scripts/dup-ledger.py --check` | 0（无未登记重复；1 条既有登记仍复现） | `gates/dup-ledger.log` |
| `scripts/dup-ledger.py --selftest` | 0 | `gates/dup-selftest.log` |
| `CARGO_JOBS=3 scripts/smoke.sh`（临时 `.media` 符号链接指向主仓 `.media`，跑完已删除） | 0（`SMOKE OK: window rendered a non-blank frame`，2940x1846 px，202094 colours） | `gates/smoke.log` |

E2E（`CARGO_JOBS=3 E2E_OUT_DIR=docs/evidence/p2/caption-polish10 bash scripts/e2e-captions-ui.sh`）：
- 修复后连续 **3 轮** PASS（每轮 13 张 shots，run 1 / zh-Hans / ja 三个窗口进程 exit 0，三个 stdout 均 0 字节；`e2e.log` 为第 3 轮记录，`git HEAD: 3ef0d32…`，`tracked changes outside docs/evidence/p2/caption-polish10: 0`，会话 `lock state: unlocked`）。
- 脚本未改：run 1 含 `caption-edit` → `shift-enter` → 逐键 `f` `o` `x` → `enter` → `cmd-z`（断言 `captions.blocks.0.text="quick brown"`），三轮全部通过；13 shots 文件名与 Wave 9 一致：
  `01_caption_selected_en`、`02_caption_editing_en`、`03_caption_panels_en`、`04_caption_shadow_transform_en`、`05_caption_style_focus_en`、`06_caption_zh_hans`、`07_caption_ja`、`08_caption_multiline_en`、`09_caption_font_picker_en`、`10_caption_palette_en`、`11_caption_context_menu_en`、`12_caption_slider_drag_en`、`13_caption_section_folded_en`（每张 < 1 MB；sha256 见 `e2e.log` `## shots`）。
- 离屏 `--script` 没有真实鼠标，所以字幕文本框的鼠标交互不在 E2E 里，由 §4 的 `TestWindow` 派发测试 + 纯几何测试覆盖；E2E 同时证明脚本模式行为未变、13 shots 未被破坏。

说明：门禁与 E2E 在 `3ef0d32` 上运行；本 REPORT、`gates/`、`e2e.log`、`shots/` 是随后的纯证据提交（不含代码改动）。

## 6. 残余风险 / 未验证项

- **字幕文本框鼠标**：真窗口物理鼠标点击/拖动未在解锁的物理屏幕验证（本机 ToDesk/合成鼠标限制同 issue 32/38；本轮由真实 GPUI `TestWindow` 派发 + 纯几何单测覆盖）。命中列用与折行相同的保守字符宽度估算（ASCII 7.4 / 空格 3.4 / 非 ASCII 12.0 pt），不是实际字形 advance，比例字体下可能偏差几个 pt（与既有折行口径一致）。
- **未聚焦态点击**：未聚焦的紧凑框点击仍是原有行为（聚焦、光标在末尾），不会把光标放到点击位置（未聚焦框不按焦点态的行网格布局）。
- **拖动越界滚动**：拖动可将光标带到当前可见窗口的首/末行（超出夹到末行行尾/首行行首），但不会在 4 行滚动窗口外自动滚动继续选；双击选词未实现。
- **TabStrip 实测宽度**：首帧（尚未绘制）与 shape 失败时仍回退 `tab_strip_bounds` + `TITLEBAR_RIGHT_GROUP_ALLOWANCE=400` / `TAB_MORE_WIDTH=124`；窗口 resize 或切换 tab 后有一帧滞后（33 ms tick 的 `cx.notify` 会重画校正，离屏 `--script` 每张 screenshot 前 `draw_frame` 也会重画；单标签不触发溢出分段）；每帧对「N more tabs」标签做一次 `shape_text`（小字符串，未单独缓存）；胶囊标签宽度按按钮同样字体（UI 字体 + 当前语言 CJK fallback，11.5 pt MEDIUM）测量，与绘制实际 shaping 一致，但若以后改按钮字号/字重需同步 `tab_more_button_width` 里的 11.5/MEDIUM。
- **E2E `cmd-z` 偶发残余**：无链接文件夹路径已修复（E2E 工程的路径）。**有链接文件夹**的工程：激活/Reload/Locate 的后台 folder job 完成时仍会在 `Editor::apply_folder_plan` 顶部 `commit_live()`（`editroom-editor`，本路未改），若落在字幕输入/滑杆拖动中间仍会把 live 会话拆成两步 undo（不丢数据，`cmd-z` 会落到中间稿）。彻底修复需在 editor 侧让「无变化的 plan」不 `commit_live`，或在 app 侧延迟应用 folder plan 到 live 会话结束；未在本路处理。本路在修复前未复现 Wave 9 那一次偶发（属时序竞态）；用单测确定性复现了机制并对 E2E 复跑。
- **弹层下层 hover/move（issue 43 可选第 4 项）**：未改，仅记录——弹层卡片为避免 `.occlude()` 的 root move/up 陷阱只看 mouse-down 的 `stop_propagation`，指针在弹层上移动时下层控件的 hover 高亮仍可能变化（纯外观，不影响点击/状态）。
- **i18n**：无新增文案，Key 仍 623；未改 `docs/I18N.md`。
- **重复台账 / API**：`scripts/dup-ledger.py --check` 通过（1 条既有登记，无新增近似实现）；`docs/api/PUBLIC-API.md` 已重生成。
- **真窗口鼠标类**：tooltip/Font 弹层/色板/右键菜单/多行剪贴板/滑杆拖动的物理鼠标仍未验（同 issue 32/38，属 Wave 9 既有残余，不在本路范围）。
