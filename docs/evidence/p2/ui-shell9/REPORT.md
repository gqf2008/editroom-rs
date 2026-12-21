# Issue 40（`team/ui-shell9`）— GPUI shell / 其它界面残余

分支 `team/ui-shell9`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/ui-shell9`，基点 main `c3ab77e`）。
范围：issue 40 里「UI shell / 其它界面」五项（字幕/导出/`editroom-magic` 等其余项由其它分支负责，本分支不改）。
机器/会话：Mac16,12 · macOS 27.2.1 · Apple M4 · Rust 1.100.0；证据抓图是**离屏** `--script` 路径
（`Window::render_to_image`，evidence 特性构建），**不是真窗口上屏/真实鼠标验证**；会话锁屏状态记在 `e2e.log`。

## 0. 交付范围

| # | 项（issue 40） | 状态 | 实现 / 结论 |
| --- | --- | --- | --- |
| 1 | GPUI shell 无 tooltip/hover 样式基础设施 | ✅ 实现并接线 | 新增 `crates/editroom-app/src/tooltip.rs`：在 GPUI 自带 tooltip 宿主（`StatefulInteractiveElement::tooltip`）上加样式与共享延时（500 ms）、返回本地化文案的 `TooltipView`；定位避让窗口右/下边由 GPUI `Window::prepaint_tooltip` 负责（flip 到指针左侧/上方），不新建覆盖层、不加 `.occlude()`（不给控件加 `BlockMouse` hitbox，根/子层派发顺序不变）。`widgets::hover_bg`（`Theme.hover` = ink@hoverAlpha）提供 hover 填充。接入：轨道头 M/S/眼/锁（`timeline/track_header.rs`）、C1 字幕头眼睛、预览 Fit 缩放按钮（`preview.rs`）。i18n 新增 `TooltipHide/Show/Unlock/ViewerZoom` 四语（M/S/Lock 复用已有 `InspectorMute/Solo/Lock`）。 |
| 2 | TabStrip 无 “N more tabs” 溢出菜单 | ✅ 实现 | 对照原版 `Editroom/UI/TabStrip.swift` 的 `split` / `MoreTabsButton`：`tab_strip_visible_range` 在最小宽度放不下时按 `minTab + gap` 选连续的一段（必含活动标签，靠右或结束于活动标签），其余进 “N more tabs” 胶囊按钮；菜单复用 `context_menu::OpenMenu` / `open_context_menu_core`（kind `tab-more`），条目为隐藏标签（标题 + 未保存 `•`），点击走既有 `UiAction::SwitchTab`（未保存/关闭/新建流程原样）。多标签分支里 tab 的 close × 与右键菜单、末尾 `+` 保留；单标签居中分支未动。i18n 新增 `TabMoreTabsOne/Other` 四语（英文单复数）。 |
| 3 | 轨道头每帧 `is_dir()` stat | ✅ 实现（实际站点是链接文件夹快照/媒体面板文件夹行） | 写前检索：`timeline/track_header.rs` 无任何文件系统调用；每帧的 `is_dir` 在 `backend/editor.rs` 的 `refresh()`（每个链接文件夹 `FolderView.missing`）与 `library.rs` 的 `folder_missing` / `missing_root`（每帧每个文件夹行/块）。新增 `crates/editroom-app/src/folder_cache.rs` 的 `DirCache`（注入式 probe、命中缓存、测试可观测 probe 计数），backend 与 `UiState` 各持一份：稳态帧不再 stat；在项目重置、文件夹集合变化、导入完成、`reload/locate/sync` 开始与完成、`remove_folder`/`remove_assets`、UI 文件夹切换（`OpenFolder` 用 `forget_under`）、`reload/reload-sync/locate` 事件、窗口激活同步、`normalize/library_folder_up`、切 tab（`clear_transient_ui`）时失效。 |
| 4 | reveal Linux/Windows 仅命令构造单测 | ✅ 补齐测试 + 修边界 | 保留 `backend/reveal.rs` 原有构造测试（含空格路径、非 UTF-8 OsString、当前平台至少一条命令），新增：引号 + 非 ASCII 路径在各平台逐字进参数不拆分；相对路径（`clips/a.mov`）、裸文件名（`a.mov`）、根路径 `/`、带尾斜杠目录；每平台参数个数/顺序（mac `open -R <path>`、win `explorer /select,"<path>"` 一个参数、Linux `xdg-open <folder>` 后 `gio open <folder>`）。**修复** Linux 裸相对文件名：`Path::new("a.mov").parent()` 是 `Some("")`，旧代码会把空串传给 `xdg-open`；现在传 `.`（当前目录）。 |
| 5 | 列表行/搜索 place 行视觉未真窗口核对 | ⚠ 离屏核对（非真窗口） | `docs/evidence/p2/ui-shell9/run.sh` 走既有 evidence 特性 + `--script` 离屏抓图：缩略图网格、`app.mediaLayout=list` 的列表行（文件夹行 + 视频/音频/图片资产行）、库搜索框占位行（空查询/输入查询）、Search 面板空查询占位行与命中行、简中列表、以及 TabStrip 溢出按钮（11 标签）。结果与限制见 §3。 |

**明确不做 / 限制**：
- 没有真窗口上屏鼠标点击核对：本机 ToDesk 远控会话吞原生窗口合成鼠标（issue 32/38 已知），本分支用离屏 `--script` 渲染核对视觉与几何，不声称真窗口验证。
- tooltip 的 hover 显示/500 ms 延时/边缘翻转没有真鼠标触发抓图（`--script` 无指针悬停；由 GPUI 自带 tooltip 宿主实现并由源码守卫 + 常量测试覆盖）。
- 没有新增行为设置/环境变量开关（Owner 铁律）；tooltip 与溢出菜单默认启用。

## 1. 写前检索与复用结论

| 能力 | 候选既有实现（file:line） | 复用结论 |
| --- | --- | --- |
| Tooltip 宿主 | `crates/editroom-app/src/context_menu.rs:1-370`（自绘 `absolute` 卡片 + `OpenMenu`/`clamp_anchor`/`point_in_any` + bounds 记录） | **不复用**做 tooltip：它是点击/右键菜单，需要 hitbox 与 bounds/outside-click 逻辑，把悬停层做成覆盖层会碰到 Wave 6/7 的 hit-test/occlude 陷阱；GPUI 0.3.0 自带 `InteractiveElement::tooltip` / `tooltip_show_delay` 与 `Window::prepaint_tooltip`（指针旁定位 + 右/下边缘翻转，无额外 hitbox），直接复用，只加 `TooltipView` 样式与共享延时。 |
| Tooltip 接入控件 | `crates/editroom-app/src/widgets.rs:250`（`mini_key`，20×20 MiniKey）、`timeline/track_header.rs:234-520` 的 M/S/眼/锁与 C1 眼、`preview.rs:392,473`（Fit 药丸） | 复用原控件与既有 `on_click`/`on_mouse_down` 监听；只包一层 `with_tooltip` + `widgets::hover_bg`（`theme::ink(theme::p().hover_alpha)`，原版 `Theme.hover`）；不改变 hitbox。 |
| 原版 tooltip 文案 | `/Volumes/DataExt/GitHub/Editroom/Editroom/UI/TimelinePanel.swift:616,639,725,751`（Mute/Solo/Hide/Show/Lock/Unlock）、`PreviewView.swift:419`（Viewer zoom）、`TimelinePanel.swift:540`（Captions） | 文案对照原版；复用已有 key（`InspectorMute/Solo/Lock`、`MenuShow/HideCaptions`），新增 4 个 `Tooltip*` key。 |
| TabStrip 溢出 | 原版 `Editroom/UI/TabStrip.swift`（`split`、`MoreTabsButton`、`minTab=84`/`moreWidth=124`/`plusWidth=26`）；本仓 `content.rs:6205`（`tab_strip_bounds`）/`:6251`（`tab_strip_visible_range`）/`:6298`（`title_bar`）/`:6515`（`tab_more_button`）/`:6636`（`tab_menu_overlay`）/`:3998`（`open_context_menu_core`）/`:876`（`UiAction::SwitchTab`）、`popups_blocked_by_modal`、`root_mouse_down_core` | 布局算法逐条件移植（`per = TAB_MIN_WIDTH + TAB_GAP`，`TAB_MORE_WIDTH=124`）；菜单**复用** `context_menu::OpenMenu`/`open_context_menu_core`（kind `tab-more`）而不是新写第三套弹层，因此自动获得 anchor clamp、outside-click、Esc、与 marker/zoom/tab 菜单互斥；切换标签复用 `UiAction::SwitchTab`/`switch_tab`（含 `clear_transient_ui`）。 |
| 每帧 `is_dir` | `crates/editroom-app/src/backend/editor.rs:1200-1226` `refresh()` 的 `project_folders`（旧 `Path::new(&folder.path).is_dir()`）、`library.rs:588`（`folder_missing`）、`library.rs:227`（`missing_root`）、`state.rs:560`（`dir_cache`） | **新写** `folder_cache::DirCache`（仓内无目录存在性缓存；两处消费者一个是 backend 快照一个是 UI 私有渲染，抽成独立零依赖小结构由两者共用；测试注入 probe 计数验证“稳态帧 0 次 stat + 失效后重探”）。没有新建文件监听器（避免引入 notify 依赖）。 |
| 跨平台 reveal | `crates/editroom-app/src/backend/reveal.rs` 的 `RevealCommand`/`reveal_commands` 与已有 3 个测试（空格、非 UTF-8、当前平台） | **扩展同文件测试**，不改命令形态（mac `open -R`、win `explorer /select,"…"`、Linux `xdg-open` → `gio open`）；只修 Linux 裸相对文件名的空 parent 边界。 |
| 离屏证据流程 | `crates/editroom-app/src/script.rs:740-1100`（runner）、`docs/E2E.md`、`docs/evidence/p2/captions-ui7/run.sh` 样式 | 复用 `--script`/`--capture-dir`/`setting-set`/`search`/`panel`/`tab-new`/`shot` 动词与 `EDITROOM_SETTINGS_PATH` 隔离，不新增脚本动词。 |

## 2. 测试与红→绿

新增/扩展测试（全部在 `crates/editroom-app`）：

- `tooltip.rs`：`tooltip_show_delay_is_the_shared_constant`（500 ms 显式常量）；`tooltip_texts_are_localized_in_every_language`（新 key 四语非空且英日不同）；`tooltip_mechanism_adds_no_occluder`（源码守卫：tooltip 机制用 GPUI 宿主、不出现 `.occlude()`/`.occlude_mouse()`，track_header/preview/`title_bar` 同时检查 `.occlude(` 与 `.occlude_mouse(`——锁住 Wave 6 hit-test 回归）。
- `folder_cache.rs`：`repeated_lookups_probe_once_until_invalidated`（同路径只探一次、失效后重探、probe 计数可观测）；`forget_under_drops_only_the_subtree`（子树（含边界 `/media/AB` 不被误删）/单路径/根前缀）。
- `backend/editor.rs`：`refresh_caches_linked_folder_is_dir_until_invalidated`（真实临时文件夹：导入后首帧只 probe 1 次、5 帧稳态 0 新增 probe、磁盘删除后缓存答案保持、`sync_folders()` 失效后 `missing=true`）。
- `library.rs`：`folder_missing_uses_the_dir_cache_and_only_probes_on_a_miss`（链接根用后端 `missing` 不 probe；子文件夹唯一路径各探一次、重复帧不再探；`invalidate()` 后重探）。
- `backend/reveal.rs`：`paths_with_quotes_and_non_ascii_reach_every_platform_verbatim`、`relative_and_bare_paths_resolve_as_documented`、`each_platform_command_has_the_expected_argument_shape`（含 Linux 裸相对文件名修复断言 `.`）。
- `content.rs`：`switching_tabs_reprobes_linked_folders`（切 tab 是刷新点：磁盘移动链接文件夹后，进入该 tab 的 snapshot 重新探测并 `missing=true`）；`imported_event_refreshes_the_panel_folder_cache`（注入 probe 计数：缓存为缺失的子文件夹在 `Imported` 事件后重探）；`tab_strip_splits_overflowing_tabs_and_always_keeps_the_active_one`（五标签在最小窗口宽全显；六标签 4+more+plus；活动标签在左/中/右都被保留；对 0..2000 宽 × 1..24 标签穷举断言连续、含活动、隐藏集为补集）；`tab_overflow_menu_lists_hidden_tabs_and_switches_to_them`（隐藏项 id/标签含脏点/`UiAction::SwitchTab` 动作且 `!menu_stays_open(SwitchTab)`（`handle_action` 在动作前关闭菜单）；越界 index 跳过；空列表/模态不打开；卡片内点击保持、外部点击关闭、Esc 关闭；切换标签后菜单消失；派发顺序源码守卫：`on_mouse_down` + `stop_propagation`，无 `.occlude()`）。

红→绿说明：
- Linux 裸相对文件名的失败路径是旧实现把 `Path::new("a.mov").parent()` 的空串交给 `xdg-open`；新测试 `relative_and_bare_paths_resolve_as_documented` 断言 `.`。修复与测试同提交，未单独留存修复前失败日志。
- 每帧 `is_dir` 的对照由 `refresh_caches_linked_folder_is_dir_until_invalidated` / `folder_missing_uses_the_dir_cache_and_only_probes_on_a_miss` 的 probe 计数断言固定（旧实现每帧每路径都会 probe）；缓存与测试同提交，未单独留存旧实现失败日志。
- 溢出分隔与菜单行为测试在实现前会失败（`tab_strip_visible_range` 不存在/菜单不打开）；与实现同分支提交。

## 3. 离屏视觉证据（`docs/evidence/p2/ui-shell9/`）

- 命令：`CARGO_JOBS=3 bash docs/evidence/p2/ui-shell9/run.sh`（日志 `e2e.log`，图在 `shots/`）。
- 内容：`--import` 生成 4 个媒体（clip1.mp4 视频+音轨、clip2.mp4 纯视频、tone.wav 音频、still.png 图片）与链接文件夹 `B-roll/broll.mp4`；`--size 1480x940`。
- 截图（见 `e2e.log` 的 sha256/清单）：
  - `01_library_thumbnails.png` — 缩略图网格（tile 尺寸/圆角/时长/尺寸角标、文件夹块、库搜索框占位行）
  - `02_library_list.png` — `app.mediaLayout=list` 列表行（文件夹行 + 视频/音频/图片行：48×27 缩略图/播放符号/音符/图片符号、名称、时长·类型/尺寸）
  - `03_library_list_filtered.png` — 库搜索输入后过滤的列表行（占位行被查询取代）
  - `04_search_panel_empty.png` — Search 面板空查询（SearchPlaceholder 查询占位行 + 状态行 + 说明）
  - `05_search_panel_hits.png` — Search 面板命中行（名称 + sources/score/snippet 行）
  - `06_library_list_zh_hans.png` — 简中界面下的列表布局与占位行（四语本地化）
  - `07_tabstrip_overflow.png` — 11 个标签时标题栏显示 “N more tabs” 胶囊 + 活动标签段 + `+`
- 核对结果（离屏图 2940×1846，窗口 1480×940 @2x；像素测量见报告下方）：
  - 缩略图网格：tile 宽 108 pt（`theme::GRID_TILE_WIDTH`），4:3 缩略图 + 文件名 + 时长角标（`0:04`/`0:02`/`0:03`/`0:00`）/`320×180`/音频 `♪` 占位；链接文件夹 `B-roll` 显示为文件夹块（`1 item`）；库搜索框为空时显示占位 `Search`。
  - 列表布局（`app.mediaLayout=list`）：文件夹行与资产行同 40 pt（截图 80 px）高、行距 3 pt（6 px）；48×27 pt 缩略图（截图 96×54 px，clip1 行 y=371..424 px）在行内垂直居中（行内缩进 4 pt + 面板 12 pt）；资产行名称 + `时长 · 320×180`/`Audio`/`Photo` 两行文本；行宽为面板内 12 pt 边距（x 24..480 px = 12..240 pt），GPUI 命中框就是整行元素 rect。
  - 搜索框占位行：30 pt 高（60 px，y 192..251 px），空查询时 `Search` / 简中 `搜索`；输入 `clip` 后占位被查询文本取代，列表只剩 `clip1`/`clip2`（`03/06`）。
  - Search 面板：空查询显示查询占位行 `Search media…`（`assets::SearchPlaceholder`）与说明行（`04`）；输入 `clip` 后两条命中行（`clip1`/`clip2`，`sources: filename · score 30.00`，`05`）。
  - TabStrip 溢出：11 个标签时标题栏从左到右为 `3 more tabs ⌄` 胶囊、8 个显示标签（最右活动标签为 pill）、`+`；右侧 Search/MCP/Settings/Magic/Export 照常（`07`）。
- 限制：全部是离屏 `Window::render_to_image` 输出（不含原生交通灯，标题栏左侧留空属预期）；`--script` 模式忽略真实 OS 鼠标，因此点击几何来自元素几何（列表行为 40 pt 高整行可点、缩略图 48×27、文件夹行同 40 pt；GPUI 命中框即元素 rect）并按截图核对位置/尺寸，未做真实鼠标点击；真窗口点击仍见 issue 32/38 的远控会话限制。

## 4. 命令与结果

**干净树门禁记录：`docs/evidence/p2/ui-shell9/gates/`**（`summary.txt` + 每个 gate 的原始日志：`build.log`、`test.log`、`clippy.log`、`fmt.log`、`build-evidence.log`、`clippy-evidence.log`、`api-snapshot.log`、`dup-ledger.log`、`dup-selftest.log`、`smoke.log`）。`summary.txt` 记录：`HEAD 7b26b12 · uncommitted files: 0 · rustc 1.100.0`，10/10 gate 退出码 0（`GATES GREEN`），`test.log` 为 70 个 test binary/doc-test 全 ok（合计 1371 passed；`test.log` 中逐项 `test result: ok`）。

（以下命令均在 worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/ui-shell9`，target `/Volumes/DataExt/tmp/cargo-targets/ui-shell9-0b26a0f5`）

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 0 | 无格式差异 |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | Finished in 1m 40s，无警告 |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | Finished in 11.12s，无警告 |
| `cargo test -p editroom-app -j 3` | 0 | 279 passed; 0 failed（含 P2 修复新增的 2 个测试；首次跑出 `folder_locate_dialog…` 依赖每帧 stat 的断言，已按缓存语义改为在 refresh 点后断言——见 §2） |
| `cargo test --workspace -j 3` | 0（干净树门禁一次通过，`gates/test.log`） | 70 个 test binary/doc-test 全 ok（1371 passed）；早前一轮唯一失败是 `editroom-media pool::tests::seeking_past_a_long_gop_recycles_the_skipped_frames`（该测试用进程级 `BIG_ALLOCATIONS` 计数，并行其它测试的 ≥1 MiB 分配会混入；单测与 `-p editroom-media --lib` 44 个测试重跑均通过）——与本次改动无关的既有并行 flake，未改动该 crate |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `run.sh` 内执行；日志 `e2e.log` 第 10 行 `cargo build ... exit=0` |
| `CARGO_JOBS=3 bash docs/evidence/p2/ui-shell9/run.sh` | 0 | 37 script steps OK；7 张 PNG（2940×1846，296–576 KB）；stdout 0 字节 |
| `scripts/api-snapshot.sh --check` | 0 | 已重生成 `docs/api/PUBLIC-API.md`（+22 行：DirCache/Tooltip/Tab overflow 公开项）并入库 |
| `scripts/dup-ledger.py --check` | 0 | no unlisted duplicates, 1 ledger row valid |
| `scripts/dup-ledger.py --selftest` | 0 | selftest ok |
| `CARGO_JOBS=3 scripts/smoke.sh` | 0 | `SMOKE OK: window rendered a non-blank frame`（2940×1846，202094 colours）；临时 `.media` → 主工作区 `.media` 符号链接已删除、未入库 |

## 5. 未验证 / 剩余风险

- **tooltip 真鼠标**：500 ms hover 延时与窗口边缘翻转由 GPUI `InteractiveElement::tooltip` / `Window::prepaint_tooltip` 提供（依赖源码核对），`--script` 没有指针悬停，未做真实鼠标悬停截图；加上本机原生窗口合成鼠标受 ToDesk 远控会话影响（issue 32/38），真窗口 hover 未物理验证。源码守卫锁住「不 `.occlude()`、不加额外 hitbox」。
- **TabStrip 溢出菜单的真鼠标点击**：分割/菜单生命周期/动作由核心测试覆盖，溢出按钮视觉由离屏图核对；真实鼠标点击菜单项未物理验证（同上远控会话限制）。另：`TAB_MORE_WIDTH=124` 为原版常量，日文/繁中较长按钮文案的宽度未单独截图核对（未溢出裁切风险低）。
- **文件夹 missing 缓存语义**：磁盘上文件夹被移走后，`FolderView.missing` / 文件夹行只在刷新点（窗口激活 sync、Reload Folder、Locate、打开/切换/返回文件夹、导入、项目重置、切 tab）重探；不做每帧 stat、不引入文件系统监听（避免新依赖）。既有 `folder_locate_dialog…` 测试已相应改为先调用 refresh 点再断言。
- **视觉证据**：全部离屏 `Window::render_to_image`（296–576 KB，2940×1846），不是上屏真窗口；没有原生交通灯；点击几何按 GPUI 元素 rect + 截图像素测量记录（无真实鼠标点击）。
- **reveal Linux/Windows**：仅命令构造单测（含引号/非 ASCII/相对/裸文件名/根/尾斜杠/参数个数）；Linux 修复了裸相对文件名的空 parent（改为 `.`），未在 Linux/Windows 实机打开文件管理器验证；macOS 走既有 `open -R`（未本分支重跑）。
- **workspace 测试 flake**：首轮 `editroom-media` 的 `seeking_past_a_long_gop_recycles_the_skipped_frames` 在并行 workspace 下因全局 `BIG_ALLOCATIONS` 计数混入其它测试分配而失败一次；单测/单包与第二轮 workspace 全绿，属既有并行 flake，不在本分支修改范围。
- **TabStrip 宽度预算常量**：溢出分割沿用固定 `TITLEBAR_RIGHT_GROUP_ALLOWANCE = 400`（右组 pill 实测约 389 pt 英文）与 `TAB_MORE_WIDTH = 124`（原版 `moreWidth`）；非英语右组实际宽度或更长按钮文案可能让估算略有偏差（400 为保守值；未逐语言逐窗口宽度穷举边界，单测覆盖 0..2000 宽与 1..24 标签的活动标签保留/连续/补集不变量）。
- **共享文档**：issue 40 行（`docs/issues/README.md`）与 `docs/FULL-PARITY.md` 的 Wave 7 清单留给 Leader 合并多个分支时统一更新（本分支不动共享清单行以免与 captions/export 分支冲突）；`docs/I18N.md` 的 key 计数（611 → 617）已同步。
