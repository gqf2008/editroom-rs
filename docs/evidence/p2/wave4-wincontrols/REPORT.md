# Wave 4 — 原生窗口控制按钮（红/黄/绿）与关窗/退出未保存流程

分支：`fix/window-controls`（worktree `.worktrees/wincontrols`，基于 `main` `b42520d`）。

## 1. 缺陷与根因

Owner 报：窗口左上角三个控制按钮是摆设——点关闭关不掉、不能最小化、不能缩放。

- `crates/editroom-app/src/main.rs:251-256` 用 `TitlebarOptions { appears_transparent: true,
  traffic_light_position: None }` 开窗，随后 `main.rs:289`（`script.rs:667`、`capture.rs:389`
  同样）调用 `window.set_native_titlebar_visibility(false)`，把原生标题栏连同红黄绿按钮藏掉。
- `crates/editroom-app/src/content.rs` 的 `title_bar()` 自己画了三个 12pt 圆点
  （`traffic_light()`），没有任何点击处理；标题栏也没有拖动/双击处理 → 三个点是纯装饰，
  窗口关不掉、最小化/缩放不了，标题栏也拖不动。
- 原版 Editroom `Editroom/UI/ContentView.swift:147` 只设 `titlebarAppearsTransparent = true`，
  保留原生按钮；只有 `ViewerScreen.swift` 全屏查看时才隐藏。对齐原版应恢复原生按钮。

## 2. 修法

### 2.1 恢复原生红黄绿按钮（不再自画）
- 去掉三处 `set_native_titlebar_visibility(false)`（`main.rs`、`script.rs`、`capture.rs`）；
  普通运行、`--script`、`--capture` 都保持原生标题栏可见。
- `main.rs` 的 `TitlebarOptions`：`appears_transparent: true` 保留（壳仍画 52pt 标题栏背景），
  `traffic_light_position: Some(point(px(16.0), px(18.0)))`。GPUI 0.3.0 的
  `gpui_platform_macos::window::MacWindowState::move_traffic_light` 把原生标题栏容器高度设为
  `button_height + 2*y`（≈52pt）并把 close/minimize/zoom 放到 `(16,18)` 起，视觉上正好落在
  52pt 标题栏里（实测圆心 y≈25pt，栏中心 26pt；x≈22.75 / 45.75 / 68.75pt）。
- `content.rs::title_bar` 删掉自画圆点与 `traffic_light()`；右侧 pill、标签与居中标题的布局不变
  （中间用 `flex_1` 撑开，左侧留空给原生按钮）。
- 标题栏拖动与双击缩放沿用 AppKit 原生标题栏（`WindowOptions::app_owns_titlebar_drag` 保持默认
  `false`；GPUI 0.3.0 文档：默认交给 AppKit 拖标题栏，macOS 27 上标题栏点击有解歧义延迟但仍送达内容）。
- **普通运行必须重新 await `cx.open_window` 返回的 `Task`**：去掉隐藏标题栏的 spawn 后，原先
  `opened` 任务无人 poll，窗口不会被创建（实测：进程在事件循环里但无任何窗口）；
  现在普通路径 spawn 一个只 await 并打印打开失败的任务，`script`/`capture` 分支照旧 await。

### 2.2 关窗 / 退出走未保存面板
- `confirm.rs`：`PendingAction` 新增 `CloseWindow`、`QuitApp`；新增纯函数
  `plan_exit(dirty_tabs, active_tab) -> ExitStep::{Proceed, Confirm(tab)}`（空 → 直接；
  活跃标签脏 → 弹在活跃标签；否则弹在编号最小的脏标签），复用既有 `UnsavedFlow` /
  `SaveAsFlow` / `resume_after_save`。
- `content.rs`（`Workspace`）：
  - `dirty_tabs()`：活跃标签问 live backend，非活跃标签问各自 backend（兜底 `slot.dirty`）。覆盖**全部标签**。
  - `render` 首次注册 `window.on_window_should_close`：红按钮触发的 `windowShouldClose:` →
    `on_window_should_close`：全部干净返回 `true`（AppKit 正常关窗）；有脏标签返回 `false`
    并弹 Save / Discard / Cancel 面板（pending = `CloseWindow`，需要时先切到脏标签）。
  - 根元素 `.on_action` 接 `crate::Quit`：`request_quit` 与关窗同一流程（pending = `QuitApp`）；
    面板已开时不再覆盖当前提问（保守，不丢已有 pending 请求）。
  - Save：沿用 `confirm_save_core`（有路径直接 `save_to(None)`，无路径先弹 Save As 并
    `save_as_after.arm(action, binding)`）；`BackendEvent::Saved` → `resume_after_save`（保存期间
    又改了会重新提问）→ `Proceed(CloseWindow|QuitApp)` → `resume_exit_after_save` 重新 `plan_exit`：
    还有其它脏标签就切过去继续问，全部干净才关窗/退出。
  - Discard：`ConfirmDiscard` → `perform_pending_core` → `start_exit(Close|Quit)` 直接关/退。
  - Cancel / Escape：`ui.unsaved.cancel()`，窗口与编辑保留。
  - 通过 `pending_exit` 标志在下一帧 `render`（手上有 `window` / `App`）执行
    `window.remove_window()` 或 `crate::quit_app(cx)`；`Saved` 等异步事件在窗口 update 之外到达，
    所以只置标志。
- `main.rs`：移除原先无条件的全局 `Quit` 处理器（它会在脏工程下直接 `cx.quit()`，静默丢弃编辑）；
  改为在 `Workspace` 根视图处理；用 `cx.bind_keys` 把 `cmd-q`（非 macOS `ctrl-q`）绑到 `Quit`，
  菜单项通过 GPUI keymap 显示并响应 ⌘Q。`on_window_closed` 观察者：最后一个窗口关闭
  （`cx.windows().is_empty()`）即 `cx.quit()`，进程干净退出。`quit_app` 打印 `--stats`（如有）、
  `shutdown_backend`、`cx.quit()`（`on_app_quit` 观察者仍会再 shutdown 一次，幂等）。
- `confirm_overlay` 文案补 `closing the window` / `quitting editroom-rs`。

## 3. 写前检索（候选既有实现与复用结论）

| 能力 | 既有实现 | 复用结论 |
| --- | --- | --- |
| 未保存确认面板 / Save·Discard·Cancel 状态机 | `crates/editroom-app/src/confirm.rs`（`UnsavedFlow`、`SaveAsFlow`、`TabBinding`、`resume_after_save`），`content.rs` `ui.unsaved` / `confirm_save_core` / `ConfirmDiscard` / `ConfirmCancel` / `confirm_overlay` | 复用：只扩展 `PendingAction` 两个变体与纯函数 `plan_exit`，Save/As/失败恢复/切标签失效全部沿用既有机制 |
| 关窗回调 | GPUI `Window::on_window_should_close`（`gpui-0.3.0/src/window.rs:7905`，macOS 实现 `windowShouldClose:` → `should_close_callback`） | 复用 GPUI 平台回调，不自行改 AppKit |
| 程序化关窗 / 退出 | GPUI `Window::remove_window`、`App::quit`、`on_window_closed` / `on_app_quit` | 复用；`pending_exit` 只负责把动作带到下一帧 render |
| 原生按钮定位 | GPUI `TitlebarOptions::traffic_light_position`（`gpui_platform_macos/src/window.rs:722-800` `move_traffic_light`） | 复用 |
| 标题栏拖动/双击缩放 | AppKit 原生标题栏（`app_owns_titlebar_drag=false`） | 复用；不重复实现 `start_window_move`/`zoom_window` |
| 退出时 stats 打印 | `main.rs` 原 `Quit` 全局处理器内联代码 | 抽成 `quit_app` 复用同一段输出格式 |

重复台账：`python3 scripts/dup-ledger.py --check` 通过（未新增近似重复簇）。

## 4. 验证

### 4.1 静态 / 单元 / 脚本
见 `GATES.md`（本目录）与提交记录；关键项：
- `cargo test -p editroom-app -j 2`：103 passed（其中 `confirm::tests` 9 个；新增 4 个：
  clean 直接关/退、dirty 关窗拒绝+弹面板+Save/Discard/Cancel、dirty 退出同流程与保存中再改重问、
  多标签按脏标签逐个提问顺序）。
- `cargo clippy -p editroom-app --all-targets -j 2 -- -D warnings` 与 `--features evidence`：exit 0。
- `cargo fmt --all -- --check`：exit 0。
- `scripts/api-snapshot.sh --check`：exit 0（`docs/api/PUBLIC-API.md` 已重生成并提交，新增
  `plan_exit`、`ExitStep`、`request_quit`、`quit_app`）。
- `python3 scripts/dup-ledger.py --check`：exit 0。
- `scripts/smoke.sh`：exit 0（离屏窗口非空白）。
- `scripts/e2e-p2.sh`、`scripts/e2e-wave3.sh`、`scripts/e2e-wave4.sh`：见 `GATES.md`。

### 4.2 真窗口证据（会话解锁，15:16–15:18；15:18:20 屏幕被锁定）
本会话 15:18:20 起 `CGSSessionScreenIsLocked=true`（见 `lock-state.txt`），此前解锁时用
`scripts/screencapture -l <windowid>` 与 Accessibility（AX）对真实窗口取证：
- 原生按钮可见、位置正确：`A-titlebar-clean.png`（左上角红黄绿出现在 52pt 栏内）与
  `A-native-buttons-ax.txt`（AX 三个原生按钮：close (150,112)、minimize (173,112)、full screen (196,112)，16×16）。
- 黄按钮最小化：`A-minimize.txt` —— 窗口 `kCGWindowIsOnscreen` 1→0，AX 取消最小化后 0→1。
- 绿按钮缩放/全屏：`A-green-zoom.txt` —— 窗口 bounds `(135,95,1200×801)` → `(0,33,1470×923)`（铺满屏幕）。
- 红按钮关闭（干净工程）：`A-close-clean.txt` —— `close button` AXPress 后窗口消失、进程退出、**退出码 0**。
- Quit 菜单（干净工程）：`B-quit-menu-clean.txt` —— 应用菜单项 `Quit editroom-rs` 的
  `AXMenuItemCmdChar=Q`、`AXMenuItemCmdModifiers=0`（即 ⌘Q 绑定已生效）；AX 点击后进程退出、**退出码 0**。
- 红按钮关闭（脏工程）：`C-close-dirty-panel.txt` + `C0-dirty-project.png` + `C1-unsaved-panel.png`
  —— 用 `--new --import .media/clip-a.mp4 --append` 造成脏工程；AX 点红按钮后**窗口仍在、进程仍在**，
  截图显示 “Unsaved Changes — Untitled has unsaved changes. Save them before closing the window? / Cancel / Discard / Save”。
- Cancel：`C2-cancel-escape.txt` + `C2-after-cancel.png` —— Escape（`CGEvent.postToPid` 键盘事件）后
  面板关闭，窗口/进程在，工程仍为脏（标题 `Untitled •`）且 clip 未丢。

### 4.3 未能在真窗口验证的项（如实）
- 屏幕在 C2 之后（15:18:20）被锁，之后的真窗口步骤无法进行（`screencapture -l` 失败、AX 不可用）。
- 本会话无法用 CGEvent 模拟**鼠标点击/拖拽**：HID tap / session tap 的合成 mouseDown 连最小 AppKit
  测试窗口也未收到（键盘 `postToPid` 能送达 GPUI，已用它验证 Escape/Cancel 与 cmd-n）。因此以下只由
  单元测试 / 代码路径覆盖，真窗口未验：
  - 面板 Save（含 Save As 输入路径）→ 保存完成 → 关窗/退出；Discard 点击 → 关窗/退出；
  - 脏工程下 Quit 菜单 / ⌘Q 弹出面板（同一 `request_exit` 路径，单测覆盖 `QuitApp`）；
  - 标题栏拖动、双击缩放、点击标题栏里的 Search/MCP/Settings/Magic/Export 按钮（原生标题栏拖动
    属 AppKit 默认行为；GPUI `app_owns_titlebar_drag=false`；macOS 27 上标题栏点击可能有解歧义延迟）。
- 非 macOS（Linux/Windows）：去掉了自画圆点后依赖平台自身的窗口装饰提供关闭/最小化/缩放按钮；
  此前自画圆点在这些平台上也只是装饰（无点击处理）。未在 Linux/Windows 上验证（本机只验 macOS）。
- 未改系统设置；未动其他 worktree/进程。

### 4.4 `scripts/e2e-p2.sh` 的失败与归因（非本次改动回归）
`e2e-p2.sh` 在本会话两次都在第 [86] 步（in/out range 导出 `out_range.mp4`）报
`timed out after 180s waiting for background work`（app exit 1）。归因实验：
- 单独跑 `--open final.room` + `shape vertical` + `range inout` + 导出：本分支二进制 87s、基线
  （main target 的改动前二进制）92s，均通过；加两标签、loudness -14、隔离 settings 仍 86-94s 通过。
- 最小复现“先导出一次 → `open final.room` → 再导出”：本分支 3:27（user 205.8s）超时失败；
  **改动前基线二进制同样 3:27（user 205.6s）在同一 `export` 步超时失败**（`two-export` / `two-export-main` 日志）。
- 结论：失败是既有问题（同一后端先完成一次 composed 导出、`open` 工程后再导出时软件合成慢到超过
  180s 等待），与本次窗口控制/退出改动无关。按纪律未修（超出任务边界）；建议 Leader 立 issue
  跟踪，并在解锁会话里复跑确认是否与锁屏/机器负载有关。相关日志：
  `e2e-p2-fail-run1.log`、`e2e-p2-fail-run2.log`（本目录）。

## 5. 复现命令
见本目录 `REPRO.md`。
