# Issue 26 — macOS 外部终止接入未保存面板（`applicationShouldTerminate:` 运行时钩子）

分支：`team/appquit14`（worktree `.worktrees/appquit14`，基于 `main` `799c2ca`；代码提交 `28be399`、`9fc659d`（评审 P2 修复））。
决策记录：`docs/decisions.md` D-020。

## 1. 问题与根因

应用内的退出入口（红按钮 `windowShouldClose:`、⌘Q、Quit 菜单、未保存面板的 Save/Discard/Cancel）
已走 `plan_exit` / `UnsavedFlow` / `perform_exit`（issue 24/27）；但 GPUI 0.3.0 的 macOS app delegate
没有实现 `applicationShouldTerminate:`：

- `gpui_platform_macos-0.3.0/src/platform.rs:60-161` 用 `ClassBuilder` 注册 `GPUIApplicationDelegate`（`NSResponder` 子类），
  只注册了 `applicationWillFinishLaunching:`、`applicationDidFinishLaunching:`、
  `applicationShouldHandleReopen:hasVisibleWindows:`、`applicationWillTerminate:`、
  `applicationDockMenu:`、`application:openURLs:`、`handleGPUIMenuItem:`、`validateMenuItem:`、`menuWillOpen:` 等，
  **没有 `applicationShouldTerminate:`**；`:556` 在 `Platform::run` 里 `setDelegate:` 后才 `[app run]`。
- AppKit 对没实现该 selector 的 delegate 按默认直接终止：Dock 菜单 Quit、注销/关机、别的进程
  `NSRunningApplication.terminate()` 或 `NSApp terminate:` 都不会经过 `windowShouldClose:` 或 `Quit` action，
  脏工程被直接杀掉（issue 26 的已知限制）。

## 2. 写前检索与方案取舍

| 能力 | 已有实现（file:line） | 复用/结论 |
| --- | --- | --- |
| 未保存面板与 Save/Discard/Cancel 状态机 | `crates/editroom-app/src/confirm.rs`（`PendingAction`/`UnsavedFlow`/`plan_exit`/`SaveAsFlow`）、`content.rs` `request_exit_core`（:3617）/`perform_exit`（:3557）/`on_window_should_close_core`/`quit_from_menu`/`dirty_tabs` | **复用**：外部终止复用 `PendingAction::QuitApp` 与同一面板、逐标签 `plan_exit`；只加 `SaveAsFlow::is_armed`（`confirm.rs:136`）供安全网判断保存是否在途 |
| 退出执行 | `content.rs` `perform_exit`（`WindowExit::Quit` → `crate::quit_app`）、`main.rs` `quit_app`（:190） | **复用并扩展**：批准退出时 `quit_app` 标记一次性 self-quit；外部终止另走 `quit_after_external_termination`（:203）回 `replyToApplicationShouldTerminate:`，不递归 `cx.quit()` |
| 平台 unsafe shim | `crates/editroom-platform/src/lib.rs`（`set_macos_dock_icon_png`，objc2 0.6.5 + objc2-app-kit 0.3.2 精确版本，已在 Cargo.lock） | **复用同一 crate 与依赖**，新增 `termination.rs`；无新依赖 |
| 运行时给已有类加方法 | GPUI `ClassBuilder` 只能注册新类；objc2 暴露 `objc2::ffi::class_addMethod` / `AnyClass::instance_method` / `AnyObject::class`（`runtime/mod.rs:840,1258`） | 方案 B 用它给实际 delegate 类补 selector |
| 真实的输入/窗口工具 | `docs/evidence/p2/macos-mouse11/tools/winctl.swift`（`.cghidEventTap` 点击、`postToPid` 按键、窗口信息） | 复制到本目录 `tools/winctl.swift` 编译使用（源码留档，无新代码） |

候选方案：

- **A（采用）：运行时 `class_addMethod` 到实际 delegate 类**。`object_getClass`（`AnyObject::class`）得到
  `NSApp.delegate` 的实际类 `GPUIApplicationDelegate`，`class_addMethod(sel!(applicationShouldTerminate:), imp, "Q@:@")`。
  不改 delegate 对象、ivar 或其它方法（Dock menu、openURLs、reopen、菜单照旧）；幂等（`installed` 标志 →
  `AlreadyInstalled`）；类上已有实现（上游修复/其它钩子）→ `UpstreamPresent` 不覆盖；拿不到 delegate → `Unavailable` + stderr 警告。
- B（否决）：proxy delegate 替换 `NSApp.delegate` + `forwardingTargetForSelector:`。要自己保证
  `respondsToSelector:` 与全部 delegate 消息转发正确、替换 GPUI 依赖的 delegate 身份，回归面（Dock menu / openURLs / 菜单）更大。
- C（否决）：fork/私有 patch GPUI — 任务硬约束禁止。
- D（否决）：不做，仅记录上游限制 — 保留用户可感知的丢编辑路径（issue 26 本次要解决）。

类型编码：`NSApplicationTerminateReply` 是 `NSUInteger`（64 位 `Q`），方法编码 `Q@:@`（self `@`、_cmd `:`、
sender `NSApplication *` `@`）；真实窗口已确认 AppKit 调到了这个实现（见 §5 T2/T3）。

## 3. 实现

### 3.1 `crates/editroom-platform/src/termination.rs`

- `install_macos_termination_hook(handler) -> TerminationHook`（:181）：主线程 `NSApplication::sharedApplication`
  → 原始 `msg_send![app, delegate]` → 实际类 `object_getClass` → 检查 `instance_method(applicationShouldTerminate:)`
  → `class_addMethod`（编码 `Q@:@`）→ 把 handler（`Rc<dyn Fn() -> TerminationDecision>`）存入线程本地；幂等/退让见上。
- `application_should_terminate`（:290，`extern "C-unwind"`）：纯状态机 `TerminationState`（:87）决定：
  `self_quit` 一次性 → `NSTerminateNow`；`pending`/`asking`（重入）→ `NSTerminateCancel` 并记 stderr；
  无 handler → `NSTerminateNow`；否则调 handler（`catch_unwind` 兜住 panic → `Cancel`），
  `Allow`→`NSTerminateNow`，`Defer`→置 `pending` 并返回 `NSTerminateLater`，`Cancel`→`NSTerminateCancel`。
- `reply_macos_termination(allow) -> bool`（:257）：仅主线程、仅当有 pending（`state.reply()` 恰好一次）时调用
  `-[NSApplication replyToApplicationShouldTerminate:]`；重复/提前 reply 返回 false，不碰 AppKit。
- `allow_next_macos_termination()`（:285）：`quit_app` 的自家退出直通标志（只消费一次）。
- 非 macOS：安装返回 `Unavailable`、reply 返回 false、allow no-op；状态机与测试全平台可跑。

### 3.2 `crates/editroom-app/src/main.rs`

- `install_external_termination_hook`（:258）：启动闭包里用 `cx.to_async()` 注册 handler 并安装；成功打印
  `editroom-app: macOS external termination hook installed (applicationShouldTerminate:)`；失败打印 stderr 警告、不阻塞启动。
- `request_external_termination`（:224）：遍历 `Workspace` 窗口调 `begin_external_termination`；第一个返回 defer 的窗口即
  返回 `Defer`（目前只开一个 `Workspace` 窗口；多窗口时其它脏标签会随同一个 AppKit 请求在后续 Save/Discard 计划里处理或由
  安全网取消——注释里写明）。没有窗口 defer 时先 `print_stats_and_shutdown`（:166）再返回 `Allow`：干净外部退出的
  `NSTerminateNow` 之后 AppKit 直接终止，GPUI `applicationWillTerminate` 只跑 `on_app_quit`（`shutdown_backend`），
  所以 `--stats` 在这里打一次、与 `quit_app` 一致（观察者里再次 `shutdown_backend` 幂等，不重复打印）。
- `quit_app`（:190）：先 `print_stats_and_shutdown`（:166，自原 `quit_app` 抽出，行为不变），
  `editroom_platform::allow_next_macos_termination()` 后 `cx.quit()`（GPUI 的 `Platform::quit` 走主队列异步 `terminate:`）。
- `quit_after_external_termination`（:203）：先 `print_stats_and_shutdown`，再 `cx.spawn` 在下一拍前台任务里
  `reply_macos_termination(true)`（避免在 GPUI update 内触发 AppKit `applicationWillTerminate:` → GPUI quit handler 重入）。

### 3.3 `crates/editroom-app/src/content.rs`

- `begin_external_termination_core`（:3646）：`dirty_tabs()` 为空 → 清掉陈旧提示、返回 false（`NSTerminateNow`）；
  否则 `request_exit_core(PendingAction::QuitApp)`（复用 `plan_exit`：活跃脏标签优先，否则编号最小的脏标签并切过去；
  替换已打开的提示，因为退出是最后的请求），成功后置 `external_termination = true`，返回 true（`NSTerminateLater`）。
- `perform_exit`（:3557）增加 `external: bool`：`WindowExit::Quit` 且 external → `quit_after_external_termination`，
  否则 `quit_app`；`take_external_termination`（:3572）只在 Quit 时消费标志；`perform_exit_now`（:3583）/
  `perform_exit_from_context`（:3592）在真正执行退出时消费标志；所有既有调用点改用它们，语义不变。
- `cancel_unsaved_confirmation`（:3687，Cancel 按钮 / Escape）：取消提示并 `abandon_external_termination`（回 NO）。
- `reconcile_external_termination`（:3698）：安全网——`external_termination` 为真且没有 `pending_exit`、没有待答的
  `QuitApp`、`SaveAsFlow` 未 armed 时，说明流程被丢弃（标签切换、提示被替换、Save As 取消等），回 NO 并记 stderr，
  保证不悬挂 `NSTerminateLater`。在 `render`（:7078）以及取消/替换提示的路径（DialogCancel、文本框 Escape、
  Save As 空路径取消、ShellRequest::SaveAs、`request_action_core`、Close Tab / Close Others 替换）调用；
  **用户切标签 / 关当前标签**也立即调用：`switch_tab`（:1271）包一层 `switch_tab_core`（:1280，无 reconcile）后
  reconcile，`remove_tab_at`（:1553，末尾 :1618）同样 reconcile——这样即使窗口最小化/被遮挡、下一帧 `render` 不跑，
  也不会把已取消的退出面板的 `NSTerminateLater` 挂着；而 `request_exit_core` 选下一个脏标签时走 `switch_tab_core`，
  不会误取消正在进行的多标签外部退出（`internal_exit_tab_switch_keeps_the_deferred_external_reply` 单测）。
  `clear_transient_ui` 自己保留 `ui.unsaved.cancel()`，注释写明两个 Workspace 调用方在其后 reconcile。

### 3.4 状态机安全性

- 同时只允许一个待答复请求：`pending` 期间的第二个 terminate 返回 `Cancel`，不改 pending；handler 执行中（`asking`）
  重入返回 `Cancel`；handler panic → `Cancel`（不欠 reply、不放行）。
- 自家退出（`quit_app`）与外部答复互斥：external 路径不调 `cx.quit()`；`quit_app` 用一次性 self-quit 标志直通。
- 多标签：完全沿用 `plan_exit` + `resume_exit_after_save`（Save 保存后重新 `plan_exit` 问下一个脏标签），
  `external_termination` 在整条流程结束前一直保持，最终退出走 `reply(true)`；中途 Cancel → `reply(false)`。

## 4. 测试

- `editroom-platform` 单测（`termination.rs` `mod tests`，11 passed）：Allow→Now 且不欠 reply、Defer→Later 且 reply 恰好一次、
  cancel 不欠 reply 且不死在 asking、无 handler 直通、self-quit 只消费一次、handler 中重入被拒、handler panic→Cancel、
  提前 reply 被忽略、非 macOS no-op/Unavailable + 既有 3 条 PNG/图标测试。
- `editroom-app` 外部终止/安全网单测（`content.rs` `mod tests`，**9 passed**，`329 filtered out`）：
  干净直通（含陈旧提示清除）、脏延迟 + 切到非活跃脏标签、替换已开提示为 QuitApp、Cancel 清标志、
  Discard/Save 消费标志且 Save As armed 时安全网不误取消、流程被丢弃时安全网回 NO（含被其它请求替换）、
  用户切标签回 NO（`external_termination_is_answered_no_when_a_tab_switch_drops_the_panel`）、
  关当前标签回 NO（`external_termination_is_answered_no_when_closing_the_active_tab_drops_the_panel`）、
  退出流程内部切标签不误取消（`internal_exit_tab_switch_keeps_the_deferred_external_reply`）。
  既有 329 条 app 单测保持通过（`editroom-app` 单测 329 → **338**）。

## 5. 真窗口验证（2026-12-22，解锁会话）

- 会话：**解锁**（`ioreg -n Root -d1 -a | plutil …` 无 `CGSSessionScreenIsLocked`，脚本记录开始/结束均 unlocked；
  **16:52:58–16:53:54 +0800**）。机器 Mac16,12 / macOS 27.2.1（Darwin 27.2.0）。
- 二进制：`/Volumes/DataExt/tmp/cargo-targets/appquit14-7afe03cd/debug/editroom-app`（`cargo build -p editroom-app --features evidence -j 3`，
  sha256 见 `logs/run.log` 的 `app_sha256`）。隔离设置 `EDITROOM_SETTINGS_PATH` = `{app.language: en}`。
- 夹具：`tools/setup.sh` 把 `$REPO/.media/clip-{a,b}.mp4` 复制到 `/Volumes/DataExt/tmp/appquit14/media/`（worktree 没有
  `.media` 时用临时符号链接指向主 checkout 的 `.media` 提供源，跑完删除），再用应用自身生成 `appquit14.room`
  （scratch 的 `clip-a.mp4` 追加到 V1/A1），使 room 引用 scratch 的稳定路径；
  脏工程 = `--open room --import <scratch>/clip-b.mp4 --append --size 1200x800`。
- 环境干扰与处理：本机另有会话的窗口/聊天客户端（Feishu，pid 22022）可能抢焦点并遮挡本窗口（早前一轮遇到，
  T6 的 `screencapture` 返回 rc=1 却又和上一轮的旧 `T6-panel.png` 比较而误判 PASS —— 已修复见下）。
  `tools/run.sh` 现在：(a) `shot()` 先 `rm -f` 同名旧图，再用 `screencapture -x -o -l WID` 重拍并记录 rc/size/mtime；
  rc≠0 或文件缺失/为空 → 打印 `shot <name> FAIL`、删除文件、`SHOT_FAILS++`，每个场景的 verdict 都要求 `SHOT_FAILS=0`；
  `check_panel` 对缺失文件直接判红；脚本开头清空 `shots/*.png`。(b) `front()` 每轮交替尝试
  `NSRunningApplication.activate`、AXRaise、System Events `set frontmost`，并用 `tools/frontpid`（NSWorkspace）校验
  frontmost 是本应用；T6 若第一次截图失败会唤醒窗口、再点一次 Quit 菜单项并重拍一次。最终这轮运行所有 `front()` 一次命中
  （日志里没有 `NOT FRONTMOST`），所有截图均为本轮新写（mtime 16:53:07–16:53:53、rc=0，见 `logs/run.log`），
  `T6-panel.png`（16:53:53，428,457 B）与 `T6-before.png`（16:53:50，429,896 B）都来自本轮，panelcheck PASS。
- 外部终止触发：`tools/terminate.swift`（`NSRunningApplication(processIdentifier:).terminate()`，发
  `kAEQuitApplication` AppleEvent —— 与 Dock Quit / 注销 / 关机同一路径；AppKit 在 `-[NSApplication terminate:]`
  里调 `applicationShouldTerminate:`）。脚本 `tools/run.sh`；完整输出 `logs/run.log`，每例 stderr `logs/cases/t*.log`，
  截图 `shots/`（面板判定：`tools/panelcheck.py` 颜色/亮度差 + 变化像素数，见每行 `verdict=PASS`）。

| # | 场景 | 结果 | 关键证据 |
| --- | --- | --- | --- |
| T1 | 干净工程（`--stats`）+ 外部终止 | **PASS**：立即退出 rc 0，无面板；启动日志有钩子安装成功行（1 行）；`--stats` 恰好 1 行（`editroom-app: stats: no player open`） | `logs/run.log`，`logs/cases/t1.log` |
| T2 | 脏工程 + 外部终止 | **PASS**：进程保持（NSTerminateLater），面板出现（中心平均亮度 59.29→48.83，变化 203,056 px，bbox (720,674)-(1680,927)） | `shots/T2-before.png`、`T2-panel.png` |
| T2a | 面板 **鼠标点击 Cancel** | **PASS**：进程仍在；截图与终止前逐字节相同（sha 唯一 1 个）；第二次外部终止仍弹面板（脏状态保留） | `shots/T2-after-cancel.png`、`T2-panel2.png` |
| T2b | 面板 **⌘D Discard** | **PASS**：退出 rc 0；room 文件 sha 不变（`c4da1632…` → `c4da1632…`） | `logs/run.log`、`logs/cases/t2.log` |
| T3 | 脏工程 + 外部终止 + **Enter Save** | **PASS**：面板出现；退出 rc 0；room 文件写出（sha `c4da1632…`→`86820d5b…`，assets 1→2、clips 2→4） | `shots/T3-before.png`、`T3-panel.png`、`logs/cases/t3.log` |
| T4 | 应用内 **⌘Q** 回归（脏） | **PASS**：面板出现；Escape Cancel 留窗（截图与之前相同）；再 ⌘Q + ⌘D Discard → rc 0、文件 sha 不变（无二次询问） | `shots/T4-panel.png`、`T4-after-cancel.png` |
| T4b | 应用内 **⌘Q + Enter Save** | **PASS**：写出文件（assets 1→2、clips 2→4）后 rc 0 | `logs/run.log` |
| T5 | 红按钮（AXPress `close button`）脏工程 | **PASS**：窗口仍在、进程在、面板出现（drop 10.47）；Escape 后仍活 | `shots/T5-before.png`、`T5-panel.png` |
| T6 | Quit 菜单项（System Events 菜单点击）脏工程 | **PASS**：面板出现（中心 59.29→48.84，drop 10.45，center_changed 203,054 px，bbox (28,34)-(1680,927) 含标题栏激活变化）；进程保持；`T6-panel.png` 本轮新拍 rc=0（16:53:53） | `shots/T6-before.png`、`T6-panel.png` |

结论：真窗口 7/7 PASS（最终二进制 sha256 `388a8de3…`）。说明：Dock 图标右键 Quit / 注销 / 关机没有逐字执行
（注销/关机会关掉会话），验证的是与之相同的 `kAEQuitApplication` AppleEvent 路径的 `NSRunningApplication.terminate()`；
多标签外部终止、外部终止下的未命名工程 Save As 未做真窗口，只有单测/路径覆盖（§7）。应用没有自定义 Dock menu
（`applicationDockMenu:` 未被 app 设置），钩子只给 delegate 类加了一个方法，未改其它 delegate 方法。

## 6. 门禁结果

见本目录 `GATES.md`：fmt / clippy workspace / clippy evidence / build evidence / api snapshot / dup-ledger（含 selftest）/
smoke 全部 rc 0；`cargo test --workspace -j 3` 最终工作树复跑 **1493 passed / 0 failed / 10 ignored**（rc 0）；
真窗口 `tools/run.sh` 在最终二进制（sha256 `388a8de3…`）上 **PASS=7 FAIL=0**（`logs/run.log`，16:52:58–16:53:54；
13 张截图全部本轮 rc=0 新写，无 stale 文件）。本次 P1 修复只改 `tools/` 脚本与证据，未改产品代码；
代码门禁结果仍是 `9fc659d` 的（fmt/clippy/test 未受影响）。

## 7. 未验证 / 剩余风险

- 字面 Dock 图标 Quit、注销、关机未实际执行（只验证同一 AppleEvent 路径的 `terminate()`）。
- **明确限制：窗口最小化 / 被完全遮挡时的外部终止**。脏工程的外部终止返回 `NSTerminateLater` 后只把 Save / Discard /
  Cancel 面板画在窗口里；最小化或被遮挡的窗口不显示面板（GPUI 还会暂停其 display link），AppKit 会一直等待
  `replyToApplicationShouldTerminate:`（进程保持、不丢数据，状态机不悬挂），直到窗口恢复显示后用户作答或进程被杀。
  本轮没有尝试强行激活/还原窗口；reply(true) 用 `cx.spawn` 前台任务（正常可见窗口已验证，GPUI 前台 executor 在主队列上
  跑，不依赖 display link；最小化/被遮挡场景未真窗口验证）。
- **多窗口假设**：`request_external_termination` 在第一个需要确认的 `Workspace` 返回 `Defer` 即停，只应对一次 AppKit 请求；
  本应用目前只打开一个 `Workspace` 窗口，多窗口外部终止未支持/未验证（代码注释与 D-020 写明）。
- 外部终止下的未命名工程 Save As 对话框、多标签逐个 Save 的真实窗口路径未测（单测覆盖 `plan_exit` 跨标签、
  退出流程内部切标签不误取消与 Save As armed 安全网；用户切标签/关当前标签回 NO 有单测）。
- Linux / Windows 没有对应拦截（本钩子只在 macOS 安装）；Linux WM 关闭/Linux/Windows 外部信号行为未验证。
- 依赖 GPUI 0.3.0 的内部 delegate 形态（类名不硬编码，但依赖 `NSApp.delegate` 在应用启动闭包之前已设置、且该类由
  `ClassBuilder` 注册且未实现 `applicationShouldTerminate:`）：升级 GPUI 必须复核 D-020；若上游实现该 selector，
  钩子返回 `UpstreamPresent` 并让位；若 delegate 时序/类型变化，安装返回 `Unavailable` 并打印警告，行为退化为 issue 26 原状。
- 类型编码 `Q@:@` 只适用于 64 位 macOS（本机 arm64 已验证；x86_64 同为 64 位但未实机跑）。
- 钩子在主线程安装/调用/回复；若 handler 被 AppKit 在 GPUI `&mut App` 借用期间调用（本机真窗口未出现；GPUI 自家
  `Platform::quit` 走主队列异步，AppleEvent 由 NSApp run loop 分发），`AsyncApp::update` 会 panic，被 `catch_unwind`
  转为 `NSTerminateCancel`（保守：退出被拒、进程保留，不欠 reply、不丢数据）。

## 8. 复现

```bash
# 构建 evidence 版（供 tools/setup.sh 的 --script 生成夹具与真窗口应用）
cargo build -p editroom-app --features evidence -j 3
docs/evidence/p2/appquit14/tools/build-tools.sh   # winctl + terminate -> /Volumes/DataExt/tmp/appquit14/bin
docs/evidence/p2/appquit14/tools/run.sh           # 7 个场景，写 logs/run.log 与 shots/*.png；需要解锁会话
```

脚本不写死仓库路径：`run.sh` / `setup.sh` 从脚本位置推导 `REPO`（`docs/evidence/p2/appquit14/tools` 上溯 5 层），
`build-tools.sh` 额外编译 `frontpid.swift`（frontmost 校验）；`run.sh` 开头清空 `shots/*.png`、每张图先删后拍并记录
rc/size/mtime，任何截图失败都会让对应场景判 FAIL。
用 `scripts/lib/target-dir.sh` 推导本 checkout 的 `CARGO_TARGET_DIR` 取 `debug/editroom-app`（可用 `APP=...` 覆盖），
并把 `$REPO/.media/clip-{a,b}.mp4` 复制到 scratch `/Volumes/DataExt/tmp/appquit14/media/` 再做夹具；
本 worktree 没有 `.media`，本次运行前临时建了 `.media -> /Volumes/DataExt/GitHub/editroom-rs/.media` 符号链接、跑完删除
（合并回 `main` 后 `.media` 就在仓库根，可直接跑；也可 `MEDIA_SRC=...` 指定素材目录）。

门禁见 `GATES.md`；`docs/api/PUBLIC-API.md` 已随新公开 API（`TerminationDecision`/`TerminationHook`/
`install_macos_termination_hook`/`reply_macos_termination`/`allow_next_macos_termination`）重新生成。
