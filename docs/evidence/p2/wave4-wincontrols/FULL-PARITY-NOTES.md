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
