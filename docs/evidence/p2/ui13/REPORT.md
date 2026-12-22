# Issue 44 / 43 — 界面低优先小项（Wave 13，`team/ui13`）

分支 `team/ui13`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/ui13`，基点 main `e9870b1`）。
机器/会话：Mac16,12 · macOS 27.2.1 · Apple M4 · Rust 1.100.0；离屏 `--script` 渲染，不依赖真实鼠标/窗口焦点
（会话状态见 `gates/e2e.log` 首行）。

## 0. 逐项处置

| 项 | 状态 | 位置 |
| --- | --- | --- |
| 1a. 字幕文本框双击选词（Unicode 字母数字/`_`、连续 CJK、标点/空白分段），三击选逻辑行 | ✅ 完成 | `text_input.rs`（`word_range_at`、`TextInput::select_word_at`/`select_line_at`/`select_range`）、`inspector.rs`（`caption_text_char_hit`）、`content.rs`（`caption_text_down_click_core`、`caption_text_focus_click_core`） |
| 1b. 字幕文本框拖选越过上下边界自动滚动（33 ms tick 逐行、选区跟随、不越界） | ✅ 完成 | `content.rs`（`DragState::CaptionText { pointer }`、`tick_caption_text_autoscroll`、`caption_text_scroll_line_core`，33 ms tick 调用） |
| 1c. 未聚焦字幕文本框点击：聚焦并把光标放到点击处（保持一步 undo/失焦提交；`--script` 不变） | ✅ 完成 | `inspector.rs`（未聚焦字段 `.on_click` → `on_caption_text_click`）、`content.rs`（`on_caption_text_click`、`caption_text_focus_click_core`） |
| 1d. 命中/折行仍用 `wrapped_lines`/`visible_line_window`/`caption_char_width` 保守字宽估算 | 保留并记录（评估见 §6） | `inspector.rs`（`caption_text_hit`、`caption_text_char_hit`、`caption_text_offset_on_line`） |
| 2a. `tab_more_button_width` 每帧 shaping → 按 (语言, 隐藏数) 缓存 | ✅ 完成 | `state.rs`（`UiState::tab_more_widths`）、`content.rs`（`measure_tab_more_label`、`tab_more_width_cached`、`tab_more_button_width_cached`、`tab_strip_window_range`） |
| 2b. 首帧/measurement-failed 回退常量（400/124）与 resize/切 tab 一帧滞后 | 保留常量；测得宽度变化时 `on_next_frame` 立即补一帧（把滞后从 ≤33 ms 缩到 1 帧；GPUI 布局限制无法同帧消除，残余见 §6） | `content.rs`（`title_bar` 的 `tab_strip_width` canvas：变化 >0.5 pt 时 `Window::on_next_frame` → `cx.notify`）；失败测量不缓存（下帧重试） |
| 3. 弹层下层 hover/move 仅外观 | 不做，保留记录（技术理由见 §2.4；GPUI hover 是几何 hit-test 结果，move 阶段 `stop_propagation` 无法阻止下层 hover，唯一能改的行为 `.occlude()`/`.block_mouse_except_scroll()` 同时会挡 root move/up 拖动；已扩展源码守卫测试） | `content.rs` 测试 `popup_card_roots_stop_mouse_down_without_occlude` 增加断言 |
| 4. `import_scanned`/`finish_save` 的 `commit_live` 语义（同原版） | 不动（显式用户操作先结算 live，同原版 `mutate`/`write(to:)`；issue 44 原文即注明保持） | — |
| i18n / 设置 / 环境变量 / 依赖 | 无新增文案（Key 仍 623）、无新设置、无环境变量开关、无新依赖 | — |
| 公开 API 快照 | 已重生成（`docs/api/PUBLIC-API.md`，+9 行，均为新增 pub/pub(crate) 项） | `docs/api/PUBLIC-API.md` |
| 文档 | `docs/E2E.md` 字幕文本框行补充新鼠标语义；`docs/issues/README.md` issue 44 状态行 | `docs/E2E.md`、`docs/issues/README.md` |

## 1. 写前检索与复用结论（候选实现 → 结论）

| 能力 | 候选既有实现（file:line） | 复用/不重复结论 |
| --- | --- | --- |
| 文本框折行/可见行窗口/光标/选区 | `crates/editroom-app/src/text_input.rs`：`wrapped_lines`、`line_index_at`、`visible_line_window`、`TextInput::place_cursor`/`move_to`/`logical_line_bounds` | **复用**：折行与可见窗口沿用；选区 `select_range`/`select_word_at`/`select_line_at` 只是把既有 `anchor`/`cursor`/`desired_col` 规则封装（`place_cursor` 的 extend 语义不变）；词边界只新增 `word_range_at` |
| 字幕文本框绘制/命中几何 | `inspector.rs`：`CAPTION_TEXT_WRAP_WIDTH`/`CAPTION_TEXT_LINE_HEIGHT`/`CAPTION_TEXT_PAD_X`/`CAPTION_TEXT_PAD_Y`/`CAPTION_TEXT_BORDER`/`caption_char_width`、`caption_text_field`、`caption_text_hit` | **复用同一组常量和几何**：抽出 `caption_text_visible_line`/`caption_text_column_x`/`caption_text_offset_on_line`，`caption_text_hit` 行为不变；新增 `caption_text_char_hit`（同一折行/窗口，只把列改成指针所在字符格）供双击选词 |
| 字幕文本框鼠标/焦点提交 | `content.rs`：`caption_text_mouse_down`、`caption_text_down_core`、`caption_text_drag_core`、`caption_text_offset_at`、`lanes_move_core`/`lanes_up_core` 的 `CaptionText` 路由、`root_mouse_move_core`/`root_mouse_up_core`、`focus_caption_text_core`、`commit_caption_text_edit_core`、`caption_text_typed_core` | **复用**：双击/三击只扩展同一个按下处理（`caption_text_down_click_core`，`caption_text_down_core` 保留为单击入口）；拖选状态机仍是 `DragState::CaptionText`（加 `pointer` 字段供 tick 读）；未聚焦点击复用 `focus_caption_text_core` 的 seed/一步 undo 路径，只在之后 `place_cursor`/选区 |
| 33 ms tick | `content.rs` `Workspace::new` 的 `cx.background_executor().timer(33ms)` 循环（已有 `tick_marker_idle_commit`） | **复用**：在同一个 tick 循环加 `this.tick_caption_text_autoscroll();`；不新建定时器/线程 |
| TabStrip 溢出宽度测量 | `content.rs`：`tab_strip_visible_range_measured`、`tab_more_button_width`、`tab_more_label`、`tab_strip_window_range`、`title_bar` 的 `canvas_of` 记录 `tab_strip_width`；`widgets::text_run_len`/`ui_fallbacks`、`theme::SANS` | **复用**：shaping 写法与字体不变，只是把结果按 `(i18n::Lang, hidden)` 存入 `UiState::tab_more_widths`（`HashMap`）；`tab_more_button_width`（pub(crate)）保留为未缓存测量供 API 快照/测试 |
| 布局宽度记录/补帧 | `title_bar` 的 `widgets::canvas_of` + `Arc<Mutex<Option<f32>>>`；GPUI `Window::on_next_frame` | **复用**同一 canvas；宽度变化时 `on_next_frame` 里 `weak_entity().update(|_, cx| cx.notify())`，不新增全局状态/不 `.occlude()` |
| 弹层卡片鼠标按下拦截 | `context_menu.rs` `block_popup_mouse_down`/`overlay`；`inspector.rs` `caption_font_overlay`/`caption_color_overlay`；GPUI `window.rs` `HitboxId::is_hovered`/`hit_test`/`hover_hitbox_count`、`elements/div.rs` `on_mouse_move`/`stop_propagation` | **不改**：评估后 `on_mouse_move` + `stop_propagation` 不能改变 hover（见 §2.4）；保留 `block_popup_mouse_down` 的 mouse-down 拦截与无 `.occlude()` 语义 |

未新增依赖；无环境变量开关；无新设置项。

## 2. 实现摘要

### 2.1 字幕文本框双击选词 / 三击选行

- `TextInput`（`text_input.rs`）新增：
  - `select_range(start, end)`：clamp 到 UTF-8 字符边界，排序后 `anchor=Some(start)`、`cursor=end`，空范围收起选区。
  - `word_range_at(text, pos)`：把字符分为 4 类——`Word`（非 CJK 的 Unicode `is_alphanumeric` 与 `_`，含带重音拉丁字母/数字）、`Cjk`（Han、平假名/片假名、Hangul 的连续段视为一个词）、`Whitespace`（连续空白，含换行）、`Punct`（连续标点/符号）；返回 `pos` 所在字符的同类最大连续段。定义写入函数文档与测试：`你好世界` 整词；`abc世界def` → `abc` / `世界` / `def`；`foo-bar!` → `foo` / `-` / `bar` / `!`；`snake_case_2` 一整词；空文本 `(0,0)`。
  - `select_word_at(pos)` / `select_line_at(pos)`（三击选 `logical_line_bounds` 的逻辑行；空行只放光标）。
- `inspector.rs` 新增 `caption_text_char_hit(input, x, y)`：同一 `wrapped_lines` + `visible_line_window` + 行高/内边距几何，按保守字宽找指针**所在字符格**（越界夹到行首/行末字符；空行为 `None`），避免双击落在字符右半时误选边界后的空白。
- `content.rs`：`caption_text_mouse_down` 透传 `event.click_count`；`caption_text_down_core`（单击，保留原签名）→ `caption_text_down_click_core`：`click_count >= 3` 选逻辑行，`== 2` 用 `caption_text_char_hit` + `select_word_at` 选词（空行退回放光标），否则维持原先 `place_cursor(offset, extend)`（⇧ 点击/拖动语义不变）；所有按下都置 `DragState::CaptionText { pointer }`。双击/三击是完整选区，不叠加 ⇧ 锚点；双击后按住仍可继续以词的起点为锚点拖动（沿用 `place_cursor(extend=true)`）。
- 未聚焦框：`inspector.rs` 未聚焦 `caption_text_field` 的 `.on_click` 由 `UiAction::Focus` action 改为 `Workspace::on_caption_text_click`（见 §2.3）。

### 2.2 拖选自动滚动

- `DragState::CaptionText` 携带最后指针 `pointer: (f32, f32)`（按下/每次 `caption_text_drag_core` 更新；root 与 lanes 两条 move 路径幂等）。
- 33 ms tick 循环新增 `this.tick_caption_text_autoscroll();`：
  - 仅在 `DragState::CaptionText` 且非 `script_mode` 时生效；
  - 用字幕文本框最后一次记录的 bounds（`caption_field_bounds["caption-text-field"]`）判断指针 `y`：低于下边界 → 向下，高于上边界 → 向上，框内不动；
  - `caption_text_scroll_line_core` 取当前光标所在显示行 `index`，目标行 `index ± 1` 必须仍在 `wrapped_lines` 范围内（越界返回 false，光标停首/末行），列用同一 `caption_text_offset_on_line` 按指针 `x` 取最近字符边界；`place_cursor(offset, extend=true)` 扩展选区（锚点不动），`visible_line_window` 随之每拍滚动一行（1–4 行窗口）；
  - 不产生超出 `text.len()` 的偏移；鼠标松开（root/lanes up）清 drag 后停止；脚本模式早退。
- 测试走真实 TestWindow 事件（按下、移到框外、`tick_caption_text_autoscroll` 多拍、移回上方、松开），并断言初始会话中 33 ms tick 调用已接线。

### 2.3 未聚焦点击定位光标

- `inspector.rs` 未聚焦字段的 `.on_click` 改为 `cx.listener` → `Workspace::on_caption_text_click`（`ClickEvent::Mouse` 的 `down.click_count` 与松开位置；键盘触发（无 pointer）保持仅聚焦）。
- `caption_text_focus_click_core(position, click_count)`：
  - 未聚焦：先记录当前（未聚焦）字段 bounds，再调用既有 `focus_caption_text_core()` 走原 seed/`end_live_edit`/切块提交逻辑；成功后用 `caption_text_offset_at`（`caption_text_hit`）把点击位置换算成字节偏移并 `place_cursor(offset, false)`（双击/三击同样选词/行）；
  - 已聚焦（例如快速双击的第二击仍落在第一击聚焦帧之前绘制的未聚焦元素上）：`click_count >= 2` 时同样按当前 bounds 选词/行；单击交给聚焦字段自己的 mouse-down 处理器，不重复处理；
  - `--script`：`on_caption_text_click` 直接走旧的 `focus_caption_text_core()`（光标在末尾），脚本动词完全不变。
- 一步 undo / 失焦提交语义不变：聚焦只 seed 缓冲，`caption_text_typed_core` 仍走 live 编辑，点别处 `set_text_focus_core(None)` → `commit_caption_text_edit_core`（一步 undo）。

### 2.4 弹层下层 hover/move（评估结论：不做，保留记录）

GPUI 0.3.0 的 hover 不是 move 监听器的状态，而是渲染帧 hit-test 的几何结果：
`Window::dispatch_mouse_event` 先做 `mouse_hit_test = rendered_frame.hit_test(mouse_position)`；`hit_test`（`src/window.rs`）从最前 hitbox 向后收集 `ids`，直到 `HitboxBehavior::BlockMouse`；`hover_hitbox_count` 在遇到 `BlockMouseExceptScroll` 时截断。`HitboxId::is_hovered` 只看 `ids[..hover_hitbox_count]`；`div.rs` 的 `on_mouse_move`/`on_mouse_down` 只检查 `hitbox.is_hovered(window)` 并受 `cx.propagate_event`/`stop_propagation` 控制。因此：

- 弹层卡片上 `on_mouse_move` + `stop_propagation` 在 bubble 阶段只能让**下层的 move 监听器/状态**（如 lanes skim/hover_gain）收不到事件，**不会**把下层 hitbox 从 `mouse_hit_test.ids` 的 hover 集合里去掉，下层 `.hover()` 高亮仍由几何 hit-test 决定；
- 唯一能改变 hover 集合的是 hitbox behavior：`.occlude()`（`BlockMouse`）或 `.block_mouse_except_scroll()`（`BlockMouseExceptScroll`）；两者都会让下层的 hitbox（包括 root 的 listener）不再 `is_hovered`，从而在拖动越过卡片时丢失 root 的 move/up 监听（Wave 6/7 的 root move/up 陷阱），且会挡滚动/违背「不改坏原版语义」；
- 弹层打开时不存在需要保持的 root 拖动，但加 move 拦截既不能消除目标外观（下层 `.hover()` 高亮），又会屏蔽下层状态监听（skim 等），风险 > 收益。故保持既有 mouse-down 拦截（`block_popup_mouse_down`）+ 无 `.occlude()`，在 `popup_card_roots_stop_mouse_down_without_occlude` 守卫测试中补充断言：`block_popup_mouse_down`、`context_menu::overlay`、`caption_font_overlay`、`caption_color_overlay` 均不含 `.occlude()`/`.occlude_mouse(`/`.block_mouse_except_scroll(`。

### 2.5 TabStrip 宽度缓存与补帧

- `state.rs`：`UiState::tab_more_widths: Arc<Mutex<HashMap<(i18n::Lang, usize), f32>>>`。键覆盖 `tab_more_button_width` 的全部输入：隐藏标签数（决定英文单复数/数字位数）+ 当前语言（`i18n::current()` 决定 `ui_fallbacks()` 的 CJK fallback 家族）；字体家族是编译期常量 `theme::SANS`，字号/字重/颜色固定（11.5 / MEDIUM），因此无需把字体字符串放进键（若以后 UI 字体变成运行时配置，键须加入字体，已在字段/函数注释写明）。
- `content.rs`：`tab_more_button_width` 仍为未缓存测量（`tab_more_width_from_measurement(measure_tab_more_label(..))`，失败回退 `TAB_MORE_WIDTH=124`）；新增 `tab_more_width_cached`（命中直接返回；成功测量写入；`None` 不缓存，下一帧重试）与 `tab_more_button_width_cached(ui, window, hidden)`，`tab_strip_window_range` 的闭包改用它。
- 首帧/失败回退：`TAB_MORE_WIDTH=124`、`TITLEBAR_RIGHT_GROUP_ALLOWANCE=400`/`tab_strip_bounds` 仍是首帧/测量失败的模型值（`tab_strip_width` 为 `None` 时），保留原语义；`retry` 只影响失败测量。
- 一帧滞后：`title_bar` 的 `canvas_of` 在 paint（布局之后）记录实际 flex 宽；若宽度与上次差 >0.5 pt（首帧 `None` 也算变化），调用 `window.on_next_frame(move |_, cx| { let _ = view.update(cx, |_, cx| cx.notify()); })`，在下一帧绘制前把视图标脏并立即补画一帧（不等 33 ms tick），并自校正到稳定（宽度不再变 → 不再排帧）。切 tab 换到另一个 `UiState` 时若其缓存宽度过期，同样由该机制在一帧内校正；若宽度恰好相同则无滞后。仍无法在**同一次 render** 内拿到布局宽度（GPUI 布局在 render 之后），故首帧/尺寸变化后仍有固有 1 帧滞后，见 §6。

## 3. 红→绿证据

新增行为没有「修前失败」的旧测试；为确认新测试确实在检验行为，做了临时反向改动的红跑（`red-green/red.log`，随后恢复为最终代码，恢复后同一命令 `red-green/green.log`）：

- 临时改动：`TextInput::select_word_at`/`select_line_at` 退化为仅放光标；`caption_text_focus_click_core` 单击分支不放光标（旧行为，光标在末尾）；`caption_text_scroll_line_core` 目标行改为当前行（不滚动）；`tab_more_width_cached` 不写缓存。
- 红（`red.log`，exit 101/101）：
  - `caption_text_double_click_selects_words_and_triple_click_selects_the_line` 失败（词选区为 `None`/游标不符）
  - `caption_text_focus_click_core_handles_stale_frames_and_script_mode` 失败（`left: None, right: Some("world")`）
  - `caption_text_unfocused_click_focuses_and_places_the_cursor_at_the_click` 失败（`left: 11, right: 5`，光标在末尾）
  - `caption_text_drag_past_the_field_autoscrolls_the_visible_lines` 失败（`assertion failed: stepped`）
  - `tab_more_width_cache_keys_by_language_and_hidden_count` 失败（`left: 131.5, right: 62.5`，缓存未复用）
  - `tab_more_button_width_is_shaped_once_per_key_across_frames` 失败（第二帧重新 shaping）
- 绿（`green.log`）：`caption_text_` 12 passed / 0 failed；`tab_more_` 2 passed / 0 failed（exit 0/0）。
- 代码恢复：`content.rs`、`text_input.rs` 与红跑前备份逐字节一致（最终 diff 即本报告所在提交）。

## 4. 测试

| 测试 | 位置 | 覆盖 |
| --- | --- | --- |
| `word_selection_groups_unicode_words_cjk_runs_punctuation_and_whitespace` | `text_input.rs` | 词分类定义：拉丁/数字/`_`、重音字母、CJK 连续段（中文/日文）、Latin 与 CJK 相邻拆分、标点/空白段、末字符、UTF-8 clamp、空文本 |
| `select_word_line_and_range_set_anchor_and_cursor` | `text_input.rs` | `select_word_at`、`select_line_at`、`select_range` 排序/越界/clamp/收起、空行 |
| `caption_text_char_and_word_hit_pick_the_character_cell_under_the_pointer` | `inspector.rs` | `caption_text_char_hit` + `word_range_at`：字符格命中（左右半）、空格、行尾夹紧、CJK 12 pt 格、空行 `None` |
| `caption_text_double_click_selects_words_and_triple_click_selects_the_line`（`#[gpui::test]`） | `content.rs` | 真实 TestWindow：双击选 `world`、双击选 `你好`（CJK 连续词）、三击选整逻辑行、松开结束 drag |
| `caption_text_unfocused_click_focuses_and_places_the_cursor_at_the_click`（`#[gpui::test]`） | `content.rs` | 未聚焦点击 → 聚焦 + 缓冲 seed + 光标在点击处（非末尾）；在该处输入走 live；点别处失焦提交一步 undo |
| `caption_text_focus_click_core_handles_stale_frames_and_script_mode` | `content.rs` | 快速双击第二击落在旧未聚焦帧：选词/选行；已聚焦单击 core 不重复；聚焦 core 仍 seed 末尾（脚本/键盘路径） |
| `caption_text_script_mode_click_only_focuses_at_the_end`（`#[gpui::test]`） | `content.rs` | `script_mode` 下合成点击只聚焦，光标仍在末尾 |
| `caption_text_drag_past_the_field_autoscrolls_the_visible_lines`（`#[gpui::test]`） | `content.rs` | 真实事件拖到上下边界外：夹到可见首/末行，每 tick 滚一行 + 选区锚点不动；到首/末行停止且不越界；松开停止；脚本模式 tick 无效 |
| `caption_text_autoscroll_is_wired_into_the_tick_loop` | `content.rs` | 源码守卫：33 ms tick 循环调用 `tick_caption_text_autoscroll` |
| `tab_more_width_cache_keys_by_language_and_hidden_count` | `content.rs` | 纯函数：同 (语言, 隐藏数) 复用一个测量（不重复 shaping）、不同隐藏数/语言重测、失败不缓存并重试 |
| `tab_more_button_width_is_shaped_once_per_key_across_frames`（`#[gpui::test]`） | `content.rs` | 真实 TestWindow（20 标签溢出）：首帧 shape 并写入缓存；强制下一帧重画后 paint 次数增加而 shape 次数不变；缓存键/值合理 |
| `popup_card_roots_stop_mouse_down_without_occlude`（扩展） | `content.rs` | 弹层卡片仅 mouse-down 拦截，不含 `.occlude()`/`.occlude_mouse(`/`.block_mouse_except_scroll(`（含理由注释） |
| 既有 `caption_text_field_mouse_click_drag_and_shift_click_selects`、`tab_strip_*` | `content.rs` | 回归：原点击/拖选/⇧ 点击/失焦提交、TabStrip 分段与实测宽度测试仍通过（见 §5 test.log） |

## 5. 门禁与 E2E

门禁在最终代码 + 文档的跟踪树改动的同一工作树上运行（基点 `e9870b1`；`scripts/gates.sh` 记录的 uncommitted files: 8 =
4 个 crate 源文件 + `docs/E2E.md` + `docs/api/PUBLIC-API.md` + `docs/issues/README.md` 这 7 个跟踪改动 + untracked 证据目录 1 行），
`LOG_DIR=docs/evidence/p2/ui13/gates CARGO_JOBS=3 scripts/gates.sh`，逐条退出码：

| 命令 | 退出码 | 日志 |
| --- | --- | --- |
| `cargo build --workspace -j 3` | 0 | `gates/build.log` |
| `cargo test --workspace -j 3` | 0（78 个测试套件：1465 passed / 0 failed / 10 ignored） | `gates/test.log` |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy.log` |
| `cargo fmt --all -- --check` | 0 | `gates/fmt.log` |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `gates/build-evidence.log` |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy-evidence.log` |
| `scripts/api-snapshot.sh --check` | 0（`docs/api/PUBLIC-API.md` 已重生成，+9 行） | `gates/api-snapshot.log` |
| `scripts/dup-ledger.py --check` | 0（无未登记重复；1 条既有登记仍复现） | `gates/dup-ledger.log` |
| `scripts/dup-ledger.py --selftest` | 0（selftest ok） | `gates/dup-selftest.log` |
| `CARGO_JOBS=3 scripts/smoke.sh`（临时 `.media` 符号链接指向主仓 `.media`，跑完已删除） | 0（`SMOKE OK: window rendered a non-blank frame`） | `gates/smoke.log` |

汇总见 `gates/summary.txt`：`build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0` · `GATES GREEN`。

E2E（`CARGO_JOBS=3 E2E_OUT_DIR=docs/evidence/p2/ui13 bash scripts/e2e-captions-ui.sh`，脚本未改）：
- 退出码 0，`e2e-captions-ui PASS: 13 shots`；完整日志 `e2e.log`（头部：`git HEAD: e9870b10d66837b97d1052ee2c7651f4cbd3394e`，
  `tracked changes outside docs/evidence/p2/ui13: 7`，`lock state: unlocked`）。run 1（en）/ run 2（zh-Hans）/ run 3（ja）的窗口进程均 exit 0、stdout 均 0 字节；
  13 张 shots 在 `shots/`（每张 < 750 KB；sha256 见 `e2e.log` `## shots`）：`01_caption_selected_en`、`02_caption_editing_en`、
  `03_caption_panels_en`、`04_caption_shadow_transform_en`、`05_caption_style_focus_en`、`06_caption_zh_hans`、`07_caption_ja`、
  `08_caption_multiline_en`、`09_caption_font_picker_en`、`10_caption_palette_en`、`11_caption_context_menu_en`、`12_caption_slider_drag_en`、
  `13_caption_section_folded_en`。
- 离屏 `--script` 没有真实鼠标，字幕文本框的新鼠标交互不在 E2E 的脚本步骤里（由 §4 的 TestWindow + 纯逻辑测试覆盖）；E2E 证明脚本模式与既有 13 shots 未回归。
- i18n：未新增文案（Key 表不变）；无新设置/环境变量开关/依赖。
- 备注：E2E 运行时临时 `.media` 符号链接存在，之后删除；`e2e.log` 的 `repo state at capture` 记录了 7 个跟踪改动与工作树 diff sha256。

### 复审修复后（HEAD `9d6aeef`，已合并 main `f0142cc`/core13）

代码修复提交 `9d6aeef` 后的干净代码树（`gates/summary.txt` 头部：HEAD `9d6aeef`，uncommitted files: 3 —— 全在本证据目录内：
`REPORT.md` 修改与两份 review red/green 日志；跟踪的代码/文档改动 0），`LOG_DIR=docs/evidence/p2/ui13/gates CARGO_JOBS=3 scripts/gates.sh`，10/10 exit 0、`GATES GREEN`：

| 命令 | 退出码 | 日志 |
| --- | --- | --- |
| `cargo build --workspace -j 3` | 0（12s） | `gates/build.log` |
| `cargo test --workspace -j 3` | 0（141s；78 个测试套件：1475 passed / 0 failed / 10 ignored，含 core13 与本次新增测试） | `gates/test.log` |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy.log` |
| `cargo fmt --all -- --check` | 0 | `gates/fmt.log` |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `gates/build-evidence.log` |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy-evidence.log` |
| `scripts/api-snapshot.sh --check` | 0（合并 main 后重生成：2940 行） | `gates/api-snapshot.log` |
| `scripts/dup-ledger.py --check` | 0 | `gates/dup-ledger.log` |
| `scripts/dup-ledger.py --selftest` | 0 | `gates/dup-selftest.log` |
| `CARGO_JOBS=3 scripts/smoke.sh`（临时 `.media` 符号链接，跑完已删除） | 0 | `gates/smoke.log` |

E2E（`CARGO_JOBS=3 E2E_OUT_DIR=docs/evidence/p2/ui13 bash scripts/e2e-captions-ui.sh`）：exit 0，PASS 13 shots；
`e2e.log` 头部 `git HEAD: 9d6aeef67809bf15623046e19ac26592ad3b08d5`、`tracked changes outside docs/evidence/p2/ui13: 0`、`lock state: unlocked`；
en/zh-Hans/ja 均通过、stdout 0 字节，13 张 shots（每张 < 750 KB）sha256 见 `e2e.log`。

### 二轮复审修复后（HEAD `37d1976`）

二轮复审 P2（聚焦双击/三击后拖动松手把选区收缩成一个词/行）修复提交 `37d1976` 后的干净代码树（`gates/summary.txt` 头部：HEAD `37d1976`，uncommitted files: 2 —— 均在证据目录内；跟踪的代码/文档改动 0），`LOG_DIR=docs/evidence/p2/ui13/gates CARGO_JOBS=3 scripts/gates.sh`，10/10 exit 0、`GATES GREEN`：

| 命令 | 退出码 | 日志 |
| --- | --- | --- |
| `cargo build --workspace -j 3` | 0 | `gates/build.log` |
| `cargo test --workspace -j 3` | 0（78 个测试套件：1476 passed / 0 failed / 10 ignored） | `gates/test.log` |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy.log` |
| `cargo fmt --all -- --check` | 0 | `gates/fmt.log` |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `gates/build-evidence.log` |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy-evidence.log` |
| `scripts/api-snapshot.sh --check` | 0 | `gates/api-snapshot.log` |
| `scripts/dup-ledger.py --check` | 0 | `gates/dup-ledger.log` |
| `scripts/dup-ledger.py --selftest` | 0 | `gates/dup-selftest.log` |
| `CARGO_JOBS=3 scripts/smoke.sh`（临时 `.media` 符号链接，跑完已删除） | 0 | `gates/smoke.log` |

E2E：exit 0，PASS 13 shots；`e2e.log` 头部 `git HEAD: 37d1976ccec1fb44dc513b94e485a1bb0b25fa90`、`tracked changes outside docs/evidence/p2/ui13: 0`、`lock state: unlocked`；en/zh-Hans/ja 通过、stdout 0 字节，13 张 shots。

## 6. 残余风险 / 未验证项

- **保守字宽估算（评估后保留）**：`caption_text_hit`/`caption_text_char_hit`/`caption_text_offset_on_line` 与绘制折行继续用 `caption_char_width`（空白 3.4 / ASCII 7.4 / 非 ASCII 12.0 pt），不是实际字形 advance。要换成真实字形测量需在纯几何函数里引入 `Window`/text system（所有几何单测与 `TextInput` 纯逻辑会失去无窗口可测性），且绘制侧是 GPUI Div 文本布局、当前折行/滚动窗口是以该估算为准的模型；改动会把命中、折行、绘制、滚动窗口四处联动，风险大。保留并记录：比例字体下点击/选中位置可偏差几个 pt（与既有 issue 43 口径一致）；内联光标条 1.5 pt 偏移仍不计入命中（≤1.5 pt，既有注释）。双击选词用字符格起点，格内点击稳定；软换行处一个词跨行时按整段字节范围选中。
- **未聚焦点击几何**：未聚焦字段是紧凑 `.line_clamp(4)`（`min_h(28)`）布局：它总是从第 0 条显示行开始画前 4 行，不随光标滚动。命中已改用**从顶部锚定**的窗口（`caption_text_hit_from_top`/`caption_text_char_hit_from_top`，first = 0、最多 `MAX_VISIBLE_LINES` 行）——聚焦 seed 把光标放到末尾后，聚焦态的 `visible_line_window` 会落到最后 4 行，若误用会把 row 0 映射到 `total - 4` 行（复审 P1：7 行文本时 row 0 → 第 3 行）；未聚焦点击和 stale unfocused 帧（含双击选词）都用顶部窗口，单行与 row 0 已精确。仍保留的近似是**行高**：未聚焦紧凑框的实际行高与聚焦态模型 15 pt 可能差几 pt（多行紧凑布局的 row 1..3 纵向位置可能偏差，row 0 与单行不受影响）；未聚焦框只处理点击（不武装拖选；拖选仍需在聚焦态）。`--script` 不受影响。
- **拖动自动滚动**：滚动由 33 ms tick 驱动（每拍一行，最长 33 ms 一行；不是平滑像素滚动）；指针需移动事件更新保存位置；指针跨过带 `.occlude()` 的控件（分隔条把手）时 root/lanes 监听不更新 `pointer`，tick 会用最后一次位置（停在原地或继续原方向，until move resumes）；松手在窗口外/被遮挡处若收不到 up，drag 会保留到下一次 up/状态清理（与既有 `CaptionText` 一致）。三击选**逻辑行**（以显式换行为界），不是视觉折行段落。
- **TabStrip**：首帧（`tab_strip_width=None`）仍用 `tab_strip_bounds(..., TITLEBAR_RIGHT_GROUP_ALLOWANCE=400)`；测量失败仍回退 `TAB_MORE_WIDTH=124`（失败不写缓存，下帧重试）。布局宽度只能在 paint 时得到，故首帧/窗口 resize/切到宽度过期的 tab 后仍有 1 帧滞后（已用 `on_next_frame` 在下一帧开始前标脏补画，把原先最长 33 ms 的 tick 等待降为 1 帧；无法同帧计算）。`tab_more_widths` 键依赖固定的 `theme::SANS` 与语言 fallback；若未来 UI 字体运行时可变必须扩展键。测试环境的 `on_next_frame` 回调不会被 TestWindow 的 `run_until_parked` 自动执行（现有测试不依赖它；真实平台帧循环会执行），未在真实窗口重测视觉滞后。
- **弹层下层 hover**：未改（见 §2.4）：指针悬停在弹层卡片上时，下层控件 `.hover()` 高亮仍可能随几何 hit-test 变化（纯外观，点击/状态不受影响）；这是 GPUI hitbox 模型的限制，`on_mouse_move`+`stop_propagation` 无效，`occlude`/`block_mouse_except_scroll` 会破坏 root move/up 拖动。
- **真窗口鼠标**：本轮所有新交互由 GPUI `TestWindow` 派发测试 + 纯逻辑测试覆盖；当前会话锁屏且任务明确不做真窗口上屏操作，未在本轮重新做物理鼠标/合成鼠标真窗口复验（Wave 11 `macos-mouse11` 已验证旧的字幕文本框点击/拖选/⇧ 点击与 TabStrip 溢出菜单）。E2E `--script` 无真实鼠标，13 shots 仅证明脚本模式与既有路径未回归。
- **其它 issue 44 UI 项**：`import_scanned`/`finish_save` 的 `commit_live` 保持原版语义未动；其余 issue 44 条目为媒体/MCP/打包/平台类，不在本路范围。


## 7. 复审修复（ACCEPT WITH CHANGES）

复审（HEAD `4c98bc8`）1 P1 + P2 项，均在同一分支修复；同时合并 main（core13，`f0142cc`，含 `docs/issues/README.md` 冲突按双方保留合并、`docs/FULL-PARITY.md` 自动合并）与 `docs/api/PUBLIC-API.md` 重生成。

| 项 | 修复 | 测试 |
| --- | --- | --- |
| P1 未聚焦 >4 行文本点击行错位 | `inspector.rs`：`caption_text_visible_line_from(input, y, from_top)`；新增 `caption_text_hit_from_top`/`caption_text_char_hit_from_top`/`caption_text_char_hit_from`（`from_top` 时窗口 `(0, min(lines, MAX_VISIBLE_LINES))`，对应未聚焦 `.line_clamp(4)`）；`content.rs`：`caption_text_focus_click_core` 的未聚焦与 stale-frame 分支都走 `caption_text_select_at_core(..., from_top = true)`，聚焦态保持 `visible_line_window` 不变 | `caption_text_unfocused_click_uses_the_top_of_the_clamped_multiline_field`（7 行文本，真实 TestWindow：row 0 单击光标在 line 0 起点；row 0 双击选中 `beta`）；`caption_text_focus_and_focused_click_cores_guard_bounds_and_geometry`（未聚焦 seed 光标在末尾后双击仍选 row 0 的 `beta`）；`caption_text_hit_from_top_uses_the_unfocused_clamped_window`（纯几何：聚焦窗口 row 0=line 3 vs 顶部窗口 row 0=line 0、row 1=line 1、`beta` 格=byte 6） |
| P2-1 tick 无焦点保护 / 失焦后 drag 残留 | `content.rs`：`tick_caption_text_autoscroll` 增加 `text_focus != CaptionText` 守卫；`set_text_focus_core` 离开 CaptionText 时（commit 后）清除 `DragState::CaptionText` | `caption_text_autoscroll_stops_when_focus_leaves_and_clears_the_drag`（失焦清 drag 且 tick 不动；即使 drag 残留而 focus 丢失，tick 也不动光标） |
| P2-2 stale-frame 分支无 `point_in` 守卫 | `content.rs`：`caption_text_focus_click_core` 在换算偏移前 `point_in(bounds, ...)`，miss 时返回 `!already_focused`（未聚焦首击已聚焦、光标留在末尾；已聚焦 stale 分支不动选区）；`caption_text_focused_click_core` 同样 `point_in` 守卫 | 同上 core 测试：bounds 外 `(10,10)` 的双击/三击/focused 双击都被忽略，选区不变 |
| P2-3 快速双击 1 帧竞态 | `content.rs`：新增 `on_caption_text_focused_click`/`caption_text_focused_click_core`，聚焦字段的 `.on_click` 由 `UiAction::Focus` action 改为该 listener：单击不做（mouse-down 已处理），`click_count >= 2` 且点在记录 bounds 内时用**聚焦态**窗口补做选词/选行（覆盖第二击 down 在旧未聚焦帧、click 落在新聚焦 hitbox 的竞态；旧 Focus action 只早退）；未 seed 时仍走 `focus_caption_text_core`（旧 Focus 语义） | 同上 core 测试：`caption_text_focused_click_core` 单击返回 false 不改选区，双击在 `hello world` 的 `world` 格选中 `world`；既有 `caption_text_field_mouse_click_drag_and_shift_click_selects`、`caption_text_double_click_selects_words_and_triple_click_selects_the_line` 回归通过 |
| 红→绿 | 临时把 `caption_text_hit_from_top`/`caption_text_char_hit_from_top` 改回聚焦窗口：3 个新测试失败（`review-p1-red.log`，exit 101）；恢复后 `caption_text_` 16 passed（`review-p1-green.log`，exit 0） | `red-green/review-p1-red.log` / `review-p1-green.log` |
| 二轮复审 P2：聚焦双击/三击后拖动松手把选区收缩成一个词/行 | 根因：P2-3 的聚焦 `on_click` 回退在 GPUI 中拖动后仍会触发（元素没有 `on_drag` 监听器消费 pending press），`on_caption_text_focused_click` 用松手点又执行一次选词/选行。修复：`content.rs` 的 `on_caption_text_focused_click` 对 `ClickEvent::Mouse` 比较 down/up 位移，超过 2 pt（与 gpui-0.3.0 `DRAG_THRESHOLD` 同值，模块常量 `CAPTION_CLICK_DRAG_THRESHOLD`）即视为拖动并直接返回（选区扩展已由 move/up 的 `caption_text_drag_core` 完成）；静止的 double/triple-click stale-race 回退与单击拖动不变 | `caption_text_focused_click_fallback_ignores_drags_and_keeps_multiclicks`（真实 TestWindow：聚焦双击 `hello` 后拖到 55 → 选区 `hello wo`，松手保持；三击整行后拖到 55 → 选区 `(0,8)`，松手保持；静止双击选 `hello`/三击选整行；单击拖动仍 `(1,8)` `ello wo`）。红→绿：临时忽略 `moved` 守卫 → 失败 `left: (Some((6,11)), Some("world")) right: (Some((0,8)), Some("hello wo"))`（`review-p2-drag-click-red.log`，exit 101）；恢复后通过（`review-p2-drag-click-green.log`，exit 0） |

复审修复后的完整门禁与 E2E 结果见下方「§5 门禁与 E2E（复审修复后）」；二轮 P2 修复提交 `37d1976` 后在同样条件下重跑，结果见 §5「二轮复审修复后」。
