# FULL-PARITY / issue 建议（给 Leader 回填）

## 建议登记的缺陷（Owner 报：窗口三个控制按钮是摆设）
- **背景**：`main.rs` / `script.rs` / `capture.rs` 调 `window.set_native_titlebar_visibility(false)`
  隐藏原生标题栏（红黄绿按钮），`content.rs::title_bar` 自画的三个圆点无点击处理、标题栏无拖动，
  导致窗口无法关闭/最小化/缩放。原版 Editroom 保留原生 traffic lights
  （`Editroom/UI/ContentView.swift:147` 只设 `titlebarAppearsTransparent`）。
- **修复**（`fix/window-controls`）：三处 `set_native_titlebar_visibility(false)` 全部去掉；保留透明
  标题栏并把 `traffic_light_position` 设为 `(16,18)` 使原生按钮落在 52pt 栏内；删除自画圆点；
  普通运行重新 await `cx.open_window` 的 Task（否则不建窗）；最后一个窗口关闭后 `cx.quit()`。
- **关窗/退出语义**（对齐原版 `EditroomApp.swift:90-93` 的 Save / Don't Save / Cancel）：
  红按钮（`on_window_should_close`）与 `Quit` 菜单 / ⌘Q（新增 keymap `cmd-q` → `Quit`，根视图
  `on_action` 处理）都走既有未保存面板：干净直接关/退；脏工程关窗被拒并弹面板（`PendingAction::CloseWindow`/
  `QuitApp`）；Save 保存完成后关/退（保存期间再改会重问；无路径先 Save As）；Discard 直接关/退；
  Cancel/Escape 留在窗口。多标签：`dirty_tabs()` 检查全部标签，`plan_exit` 选活跃脏标签，否则最小
  脏标签；Save 后仍有其它脏标签会切过去继续问，全部干净才关/退。原先 `main.rs` 全局 Quit 处理器在
  脏工程下直接 `cx.quit()` 会静默丢编辑，已移除。
- **验收**：`cargo test -p editroom-app`（`confirm::tests` 新增 4 个纯状态机测试）；真窗口解锁会话：
  原生三按钮可见且 AX 可识别、黄→最小化、绿→缩放/全屏、红（干净）→进程退出码 0、Quit 菜单（干净）→
  退出码 0、红（脏）→窗口保持+Unsaved Changes 面板、Escape→取消；`docs/evidence/p2/wave4-wincontrols/REPORT.md`。
- **未验证（见 REPORT §4.3）**：屏幕在 15:18:20 被锁 + 本会话无法用 CGEvent 合成鼠标事件，
  Save/Discard 的真窗口点击路径、脏工程 Quit 面板真窗口路径、标题栏拖动/双击缩放/标题栏 pill 点击
  未在真窗口实测（单测/代码路径覆盖）。

## 文档变更
- `docs/E2E.md` §2.1：说明原生标题栏在普通/`--script`/`--capture` 中都可见、离屏 PNG 不含原生按钮、
  关窗/退出走未保存面板。
- `docs/api/PUBLIC-API.md`：重生成（新增 `plan_exit`、`ExitStep`、`Workspace::request_quit`、`quit_app`）。
- 未改 `docs/REVIEW-P4.md`、`docs/FULL-PARITY.md`、`docs/issues/`（留给 Leader）。

## 建议另立的 issue（既有问题，非本次改动引入）
### e2e-p2 第 86 步「导出 → open → 再导出」超时（基线同样复现）
- **背景**：`scripts/e2e-p2.sh` 在完整 89 步脚本里第二次 composed 导出（`open final.room` 之后的
  in/out range 导出）超过 `--script` 的 180s 等待上限（`script [86] FAIL: timed out after 180s waiting
  for background work`）。最小复现：同一后端先 `export` 一次（vertical, loudness -14），再 `open`
  已保存工程，再 `export`（range inout）→ 改动前 main 基线二进制（`b42520d`）与本分支二进制都以
  3:27（user ≈205.6/205.8s）在同一 export 步超时；单独 `--open` 后 range 导出 87-92s 正常，
  两标签/隔离 settings 也正常。证据：`docs/evidence/p2/wave4-wincontrols/e2e-p2-fail-run{1,2}.log`、
  `two-export-*.log`、`two-export-baseline-main.provenance.txt`。本会话屏幕 15:18:20 起锁定，
  未在解锁会话复测，不能排除与锁屏/负载相关。
- **期望**：定位第二次 composed 导出变慢的原因（或让 `--script` 的等待/导出进度合理超时并给出诊断），
  使 `scripts/e2e-p2.sh` 在干净树稳定通过。
- **验收**：解锁会话里 `scripts/e2e-p2.sh` 退出码 0；若为性能问题，记录两次导出的帧数/耗时对比。
- **负责人**：媒体/导出（TBD）；**优先级**：P2（回归门禁）。

### 已知限制：外部 `NSApp terminate:` 路径绕过未保存面板
- GPUI 0.3.0 macOS 平台未实现 `applicationShouldTerminate:`，Dock 菜单 Quit、注销/关机等外部终止路径
  不经过 `windowShouldClose:` 也不经过 `Quit` action，会绕过 Save / Discard / Cancel 面板（本次改动前
  也如此）。已写进 `docs/E2E.md` 的已知限制；若需覆盖需上游 GPUI 支持或在平台层拦截。

## issue 27 解锁会话真窗口复验（2026-12-20 17:53–18:08，分支 `test/verify-win27`）

证据：`docs/evidence/p2/wave4-wincontrols/unlock-verify/REPORT.md`（原始日志、PNG、诊断脚本 `tools/`）。
未改应用代码；**未发现新 bug**。（评审后：`00-environment.txt` 已改为 `tools/env-snapshot.sh` 生成的
脱敏版，不含设备 ID / 对端 IP:端口 / 用户名 / 其它会话命令行；T5/T4/T3e 重跑以消除 `wait_exit` 的
exit-file 缺失与悬空引用；`tools/lib.sh` 的 AX 助手改按 `$APP_PID` 的 unix id 定位。）

- **PASS（真窗口，AX + `postToPid` 键盘驱动）**
  - 1 最小化（黄）→ ⌘Q / Quit 菜单：干净立即退出 rc=0；脏工程进程保持，还原窗口后见面板
    “Untitled has unsaved changes. Save them before quitting editroom-rs?”（T1）。
  - 2 窗口被自写不透明全屏 cover 窗口完全遮挡、app 非活跃 → Quit 菜单 / ⌘Q：干净 rc=0；脏工程保持、
    移开遮挡后见同一面板（T2；走的是 `main.rs` 全局 Quit 回退 → `quit_from_menu`）。
  - 3 脏面板 Save / Cancel：已保存 `.room` 以 `--open` + `--import clip-b --append` 变脏 → ⌘Q → 面板 →
    Enter（同 Save 按钮的 `confirm_save_core`）→ `.room` 1→2 media refs、sha 变化、进程 rc=0；
    未命名 → Enter 出 Save As 对话框 → 键入路径 → Enter → 写出无 `.room` 后缀的 `untitled-saved-room`
    （3267 B，1 media ref）、进程 rc=0；Escape 取消（面板关、窗口/进程在、仍脏）（T3/T3e/T3c）。
  - 5 原生三按钮：AX 枚举 close/full screen/minimize @(150,112)/(196,112)/(173,112) 16×16；黄→最小化
    on-screen 窗口 1→0 / `AXMinimized=false` 还原 0→1；绿→主窗满屏 (0,33,1470×923) + 全屏标题栏条
    (0,33,1470×32) / `AXFullScreen=false` 还原 (135,95,1200×801)；红（干净）→进程退出 rc=0（窗口随之
    消失）；红（脏）→拒关+面板 “Save them before closing the window?”（T5/T5b）。
- **未做到（环境阻塞，非 app 缺陷）**
  - 3d 未保存面板 **Discard** 的真点击、以及 Save 按钮的鼠标真点击（Save 仅经 Enter 验证了同一核心路径；
    Discard 没有键盘路径，真窗口仍未验证，仍由 Workspace 级单测覆盖）。
  - 4 标题栏空白处**拖动**、**双击缩放**、**pills**（Search/MCP/Settings/Magic/Export）**点击**：
    窗口 bounds 未变、5 张 pill 截图彼此逐字节相同且与干净基线 `T5-titlebar-clean.png` 相同
    （sha256 `2a1ea8a5…`，无面板打开）。
  - 原因（`unlock-verify/input-diagnosis.txt`）——**推断，未做停 tap 对照**：权限均为 true
    （`AXIsProcessTrusted` / `CGPreflightPostEventAccess` / `CGPreflightListenEventAccess`）。
    最小 AppKit 探针实测：`.cghidEventTap` / `.cgSessionEventTap` 注入的鼠标点击到不了窗口
    （session 级 listen-only tap 还能看到，annotated 级看不到，即消失在 tapPoint 1→2 之间）；
    `.cgAnnotatedSessionEventTap` 注入能进 NSApplication 的本地 monitor，但 `NSEvent.windowNumber=0`，
    `NSWindow` 不分发给 `NSView`；`IOHIDUserDevice` 无 entitlement（nil）；System Events `click at`
    对 GPUI（无 AX 元素）报 -10000。tap 列表里 tapPoint 1 上**唯一带鼠标 mask 的 defaultTap** 是
    `ToDesk_Session`（pid 92434，16:35 起，2 条远端 ESTABLISHED；它另一个 tap 为键盘 mask 7168——
    键盘经 tap 注入是否被吞未测，键盘只验证了绕开所有 tap 的 `CGEvent.postToPid`）。因此最可能的
    原因是 ToDesk 远控会话期间该 defaultTap 吞掉了本地注入的鼠标事件。
- **建议 issue 27 状态**：改为「基本完成（真窗口）」——复验项 1、2、3（Save/Cancel）、5 真窗口 PASS；
  余下 2 项（§3d 的 Discard/Save 鼠标点击、§4 的标题栏拖动/双击/pills）标注「待**无 ToDesk 远控会话**
  （session 级 defaultTap 不在）的解锁会话复跑，或有真实指针时人工点一次」，或另立一条低优先待办。

### 建议另立的 issue（既有观察，非窗口修复引入；低优先）
- **Save As 相对路径按进程 cwd 解析**：Save As 对话框接受相对路径，`Editor::prepare_save`
  （`crates/editroom-editor/src/project_io.rs:95`）用 `std::path::absolute` 相对进程 cwd 解析；Finder
  启动的 app cwd 通常是 `/`，用户输入 `foo.room` 会写到根目录。建议：相对路径按 `$HOME` 或工程当前
  目录解析，或提示必须是绝对路径（复验 T3e 第一次用无 unicode 映射的键码得到的 `aaaa…` 就写到了进程
  cwd）。**验收**：相对路径输入有确定规则 + 测试 + 文档说明；**优先级**：低。
- **未保存面板内 Discard 无键盘路径**：面板打开时 `handle_key_core`（`crates/editroom-app/src/content.rs:1712-1721`）
  只处理 Escape（Cancel）/ Enter（Save），键盘用户无法选 Discard。建议加快捷键触发
  `UiAction::ConfirmDiscard`（与 Discard 按钮同一路径）或给按钮加焦点。**验收**：键盘可触达 Discard +
  测试；**优先级**：低。
