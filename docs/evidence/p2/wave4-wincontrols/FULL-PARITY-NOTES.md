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
