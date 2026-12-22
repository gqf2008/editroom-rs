# issue 32 / 38 / 41 / 44 — macOS 真窗口鼠标复验（解锁会话，CGEvent `.cghidEventTap`）

- 日期：2026-12-21 18:27–18:55 +0800（初验轮）；19:03 起修复标题栏双击缩放、单测、merge main 与干净树门禁（§7）
- 分支：`team/macos-mouse11`（初验轮基于 `main` `e525f7e`；其后 `aed789f`/`92f91dd` 改了 `crates/editroom-app/src/content.rs`（标题栏双击缩放），并 merge `main`；本目录是复验与修复的全部证据与记录，最终状态见 §7）
- 机器 / 会话：Mac16,12 · macOS 27.2.1 · 主显示器 1470×956 pt（Retina 2x）· 会话**解锁**
  （`ioreg` 的 `IOConsoleUsers` 无 `CGSSessionScreenIsLocked`，测前测后一致，见 `logs/diagnosis.log`）
- 二进制：初验轮（§1–§6）用 `main` 门禁构建 `/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94/debug/editroom-app`
  （evidence 特性，sha256 `9c601467…`，`logs/binary.sha256`）；**初验轮没有编译**（避免与并行会话的上屏测量/编译争抢）。
  修复后的二进制由本分支自己的 target（`/Volumes/DataExt/tmp/cargo-targets/macos-mouse11-fe3fba9d/debug/editroom-app`）产出，见 §7
- 证据：`tools/`（驱动脚本与 Swift 工具）、`logs/`（每个场景的原始日志与 `shots.sha256`）、`shots/`（56 张真窗口
  `screencapture -l` PNG，2400×1602 px ≈ 1200×801 pt，均 < 1 MB；sha256 清单在 `logs/shots.sha256`）
- 夹具：`fixture-make-captions.txt` 用 `--script` 在离屏窗口里生成 `captions.room`（`clip.mp4` 4 s 640×360 视频+音轨、
  假 whisper CLI 3 句字幕 `quick brown` / `fox jumps` / `over lazy`、字幕样式 size 88 / align left / reveal /
  color `#FFE066` / shadow on / x 0.3 / y 0.6）；设置文件经 `EDITROOM_SETTINGS_PATH` 隔离
  （`app.language=en` + `analysis.whisper*` 指向假 CLI）。每个场景开始前把夹具复制到 `runs/<tag>.room` 再在
  正常模式（非 `--script`）打开，保存用 ⌘S（`postToPid` 真实键码，issue 27 已验证的方式），断言读回保存后的 `.room` JSON。

## 1. 可达性结论：**不再被拦截（`.cghidEventTap` 合成鼠标可达 GPUI 窗口）**

`tools/diagnosis.sh` → `logs/diagnosis.log`：

- 本机**没有** `ToDesk_Session` 进程（只有 `ToDesk_Service` + `ToDesk_Session_Proxy`）。`CGGetEventTapList` 共 5 条：
  - `PixPin tapPoint=1 options=0 mask=7168`（defaultTap，**只有键盘位** keyDown/keyUp/flagsChanged）；
  - `ViewBridgeAuxiliary` / `universalaccessd` 的 listen-only tap（无鼠标 mask）。
  - **没有任何带鼠标 mask 的 session 级 defaultTap**（issue 27 时 `ToDesk_Session` 的那条不在）。
- 权限：`AXIsProcessTrusted=true`、`CGPreflightPostEventAccess=true`、`CGPreflightListenEventAccess=true`；主屏 (0,0,1470,956)。
- 最小 AppKit 探针（`tools/probe-mouse.swift`，400×332 带标题栏窗口，内容中心 (500,504)）：
  - `.cghidEventTap` 合成点击 → NSView 收到 `MOUSEDOWN win=(200.0, 152.0)` / `MOUSEUP`；
  - `.cgAnnotatedSessionEventTap` 点击 → local monitor 看到 `type=1/2` 但 `winNum=0`，不送达（与 issue 27 一致）。
  - 结论：本次所有交互都用 **`.cghidEventTap`**（`winctl … hid`）。
- 真 app 的旁证：标题栏 5 个 pill 点击都打开了对应面板/导出表（§2.1），A1 的 M/S、字幕块点击、拖拽等均生效。
- **双击标题栏缩放不生效**（§3，缺陷），但同一点拖动能移动窗口（AppKit 原生标题栏拖动），探针标准 NSWindow
  用同一合成双击能缩放（`logs/probe-zoom.log`：`300 324 400 332` → `0 33 1470 923`）。这是应用行为问题，不是事件不可达。

并发注记：另一个成员（unlocked11）同时在本机做上屏 spike 测量与 i18n 面板 `--script` 抓屏（其窗口 1458×917）。
本节所有点击前都用 AppleScript 把本窗口置前并核实前台 unix id 为本进程（`lib.sh: activate`）。同一时段系统弹出过
`FontRegistryUIAgent`“正在准备下载…”字体下载确认框（拦住对方的 zh-Hant 抓屏），我们用 AX 点了“取消”（没有下载/安装任何东西、
未改系统设置）。

## 2. 逐项结果（真窗口、正常模式、`.cghidEventTap` 合成鼠标）

| # | 项 | 操作（窗口坐标 pt） | 期望 | 实测 | 证据（`shots/`、`logs/`） | 结果 |
| --- | --- | --- | --- | --- | --- | --- |
| 2.1 | 标题栏 pills 点击（issue 27/32 遗留） | 点 Search (816,24) / MCP (876,24) / Settings (948,24) / Magic (1057,24) / Export (1150,24) | 各自打开面板/导出表 | 5 张截图分别显示 Search & Transcripts 面板、MCP Server 面板、Settings（设置文件 + 键列表）、Magic 面板、Export 表；Esc 关导出表后点 Search 显示搜索面板 | `tA-00-initial.png`、`tA-01-pill-{Search,MCP,Settings,Magic,Export}.png`、`tA-02-escape-then-search.png`；`tA.log` | PASS |
| 2.2 | 标题栏空白处拖动（issue 27/32 遗留） | 从 (400,24) 拖到 (300,80)（Δ−100,+56） | 窗口随拖动移动 | 窗口 bounds `(134,94)` → `(35,150)`（Δ −99,+56）；对照 `tA3`: 从 (400,20) 拖到 (500,80) → `(135,95)` → `(234,154)`（Δ +99,+59） | `tA-03-after-drag.png`；`tA.log`、`tA3-dblclick-positions.log` | PASS |
| 2.3 | 标题栏双击缩放（issue 27/32 遗留） | 双击标题栏空白处 (400,24) 等 5 个位置 (400/200/700/110/740, 20)，间隔 0.8 s | 窗口缩放（系统 AppleActionOnDoubleClick 未设置 → 默认 Zoom） | 5 次窗口 bounds 均保持 `135 95 1200 801`，前后截图逐字节相同（`ab3626e2…`，`tA2` 三张同 sha）；同一合成双击在探针标准 NSWindow 上从 400×332 放大到 1470×923 | `tA2-00/01/02-*.png`（同 sha）、`tA3-00-before.png`、`tA3-01-after-double-clicks.png`；`tA2.log`、`tA3-dblclick-positions.log`、`probe-zoom.log` | **初验 FAIL（缺陷，§3）→ 已修复（§7）** |
| 2.4 | 未保存面板 Cancel / Discard / Save 鼠标点击（issue 32 遗留） | 打开 `tB.room` → 点 A1 的 M (53,716) 变脏 → ⌘Q 弹面板（`tB-01-quit-panel.png`：“tB1 has unsaved changes. Save them before quitting editroom-rs?”）→ 点 Cancel (633,430) / 再 ⌘Q → 点 Discard (719,430)；`tB2` 点 Save (788,430) | Cancel 关面板且进程在；Discard 退出且不写文件；Save 写盘后退出 | Cancel：进程 alive、面板关闭（`tB-02`）；Discard：进程退出 rc=0，`tB1.room` sha256 前后一致 `fc52ab6d…`；Save：退出 rc=0，`tB2.room` 里 `audioTracks[0].muted == True`（A1 M 已保存） | `tB-00-dirty.png`、`tB-01-quit-panel.png`、`tB-02-after-cancel.png`、`tB-03-quit-panel2.png`、`tB-04-save-panel.png`；`tB-unsaved.log` | PASS |
| 2.5 | 字幕块右键菜单（Wave 9）：可见、Delete 生效、undo、Edit 聚焦、点击不穿透 | 点 C1 字幕块 (320,527) 选中 → 右键 (320,527) → 截图 → 左键 “Delete Caption” (380,578) → ⌘S → ⌘Z → ⌘S → 再右键 → 点 “Edit Caption” (380,549) → Esc | 菜单卡片可见；Delete 删掉该块；⌘Z 恢复（一步）；Edit 聚焦文本框且不清空选择/不带动下层 | 菜单卡片可见（Edit/Delete/Remove Captions from Clip/Hide/Delete Track）；Delete 后 C1 轨第一块消失，保存的 `.room` 出现 `captionFixes` = `[(0.0,''), (0.45,'')]`（该块两词被清空），其余两块在；⌘Z 后 `captionFixes` 消失、块回来；Edit 后检查器 CAPTION 文本域聚焦（橙色边框、光标在末尾）、播放头跳到块中点 0.567、选择保持（检查器仍是 Caption 而非 Sequence） | `tC-00-selected.png`、`tC-01-menu.png`、`tC-02-after-delete.png`、`tC-03-after-undo.png`、`tC-04-menu-again.png`、`tC-05-edit-focus.png`、`tC-06-after-escape.png`；`tC-caption-menu.log` | PASS |
| 2.6 | FontPicker 弹层（Wave 9） | 选中字幕块 → 点 Font 按钮 (1085,279) → 点列表第 3 行 “Al Bayan” (1050,400) → ⌘S | 弹层打开（搜索框 + 列表 + System ✓）；点行设置字体并关闭；不带动其下 Size 滑杆 | 弹层 260×360 于按钮下方（盖住 Weight/Size/Tracking/Align）；点行后保存的 `.room`：`captions.style.fontName == "Al Bayan"`，`size == 88.0` 未变 | `tD-00-panel.png`、`tD-01-font-open.png`、`tD-02-after-pick.png`；`tD-font.log` | PASS |
| 2.7 | 12 色色板（Wave 9） | 选中字幕块 → 在检查器 (1040,250) 滚轮 −320 px → 点 Text 色块 (990,190) → 截图 → 点第 1 行第 5 个色块 #FF9500 (1104,222) → ⌘S | 6×2 12 色弹层打开；选色生效并关闭；不带动其下 Word highlight/Outline 行 | 弹层盖在 Word highlight 行上方，6×2 十二色；选后 `textColor=[1.0, 0.5843, 0.0]`（#FF9500），`highlightColor=[1,0.84,0.25]`、`outlineColor=[0,0,0]`、`size=88` 均未变 | `tE-00-panel-top.png`、`tE-01-scrolled.png`、`tE-02-palette-open.png`、`tE-03-after-pick.png`；`tE-palette.log` | PASS |
| 2.8 | 字幕文本框鼠标：点击定位光标、拖动选择、Shift 点击、文字不改、失焦提交（Wave 10） | 选中块 → 点文本框 (1040,152) 聚焦 → 点 (925,152) → 从 (945,152) 拖到 (925,152) → Shift+点 (975,152) → ⌘S → 点 (1150,152) → 键入 `x` → 点空轨道 (700,700) → ⌘S → ⌘Z → ⌘S | 点击定位光标（未聚焦点击光标在末尾）；拖动选 “ck”；Shift 点击扩展；不输入时文字不变；失焦提交为一步 undo | 聚焦后光标在末尾；拖动选中 `ck`（`tF-03`）；Shift 点击把选区扩展到 `brow`（锚点=按下处 6 → 光标 10，`tF-04`）；鼠标操作后保存的 `.room` 无 `captionFixes`（文字未改）；在末尾键入 `x` → 点别处提交后 `captionFixes=[(0,'quick'),(0.45,'brownx')]`（`tF-05/06`）；⌘Z 后 `captionFixes` 消失。另：`tF2` 点 (925) 后键入 `z` → 文本 `quizck brown`，保存的 `.room` `captionFixes=[(0.0,'quizck'),(0.45,'brown')]`，证明点击确实把光标放在 “qui” 之后（偏移 3） | `tF-01-field-focus.png`、`tF-02-click-caret.png`、`tF-03-drag-selection.png`、`tF-04-shift-click.png`、`tF-05-typed.png`、`tF-06-after-commit.png`、`tF2-01-typed-after-click.png`、`tF2-02-after-escape.png`；`tF-caption-text.log`、`tF2-click-caret.log`、`tF3-escape-twice.log` | PASS |
| 2.9 | 字幕滑杆拖动（Wave 9）：live 预览、松手一步 undo | 选中块 → 截图 → 按住 Size 滑块 (1048,344) 拖到 (1100,344)，按住时截图 → 松手截图 → ⌘S → ⌘Z → ⌘S | 拖动中预览立即跟随；松手记一步；undo 回 88 | 拖动中（仍按住）数值框显示 255、滑块到 0.84、预览字幕 “quick” 明显放大（`tG-01-drag-live.png`）；松手后保存的 `.room` `style.size=255.0`；⌘Z 后 `size=88.0` | `tG-00-before.png`、`tG-01-drag-live.png`、`tG-02-released.png`；`tG-slider.log` | PASS |
| 2.10 | tooltip（Wave 9） | 鼠标移到 A1 M (53,716) / S (75,716) / V1 眼睛 (136,651) / 预览 Fit (787,400)，各等 0.9 s 截图；再移到画面中 (600,250) 等 0.6 s 截图 | hover ≥500 ms 出现 tooltip；移开消失 | 依次显示 “Mute”、“Solo”、“Hide”、“Viewer zoom”（深色圆角气泡，带 hover 高亮）；移开后截图与起始截图**逐字节相同**（sha256 `e6dd97ff…`）→ 气泡消失 | `tH-00-before.png`、`tH-01-tooltip-mute.png`、`tH-01b-tooltip-solo.png`、`tH-02-tooltip-hide.png`、`tH-03-tooltip-zoom.png`、`tH-04-after-away.png`；`tH-tooltip.log` | PASS |
| 2.11 | TabStrip 溢出菜单（Wave 9/10） | 1200 pt 窗口打开清理过的工程 → ⌘T ×12（13 个 tab）→ 截图 → 点 “7 more tabs ⌄” 胶囊 (190,24) → 截图 → 点菜单第一项 (300,43) | 窄窗口出现 “N more tabs”；点击打开隐藏标签菜单；切换隐藏标签 | 标题栏显示 `7 more tabs ⌄` + 6 个 Untitled + `+`（toast “New project in tab 13 (13 tabs open)”）；点击后菜单在指针处列出隐藏标签（首项 `tI`，后 6 个 Untitled）；点首项后活动标签切到 `tI`（隐藏标签）：时间线与字幕轨回来，标题栏显示 `7 more tabs ⌄` + `tI`（活动 pill）+ 5 个 Untitled | `tI-00-single.png`、`tI-01-many-tabs.png`、`tI-02-overflow-menu.png`、`tI-03-switched.png`；`tI-tabs.log` | PASS |

补充观察（非缺陷）：
- **中文输入法下的 Esc（`tF2`/`tF3`）**：本机输入源是拼音（`com.apple.inputmethod.SCIM.ITABC`）。在字幕文本框里键入一个字符后，
  第一次 Esc 被 IME 吞掉（GPUI 先把非打印键交给 input context，见 `gpui_platform_macos/src/window.rs:3040-3085` 的注释），
  画面与文本不变；**第二次 Esc** 才回到 Workspace 的 Esc 分支，回滚草稿并失焦（`tF3-escape-twice.log`：两次 Esc 后
  `captionFixes=None`，截图 `tF3-02` 与 `tF3-01` 相同、`tF3-03` 改变）。这是系统 IME 的行为，不是应用缺陷；
  issue 27 当时也记录了中文输入法把 `.` 打成 `。`。
- `tF2` 在 Esc 未生效时仍按 ⌘S：保存的 `.room` 含正在输入的 live 编辑文本（`quizck`）—— 保存写的是当前工程状态。
- 测试工具自身修正：最初 `winctl` 用 `CGEvent(mouseEventSource: nil, …)` 发点击，会继承上一次 shift-click 事件留下的
  Shift flags（`tF` 第一次跑时点 (1150,152) 带了 Shift，选区 `brown` 被随后键入的 `x` 替换成 `quick x`）；已改为
  普通点击/移动/拖动显式清 `flags`（`tools/winctl.swift: postClear`），重跑 `tF` 后结果为 `quick brownx`。

## 3. 发现的缺陷：标题栏双击不缩放（已修复，见 §7）

> 2026-12-21 19:0x：已按缺陷流程修复并加测试（`aed789f` + `92f91dd`，merge main 后 `09c2364`）；修复说明、测试与
> 真窗口复验状态见 §7。下面是初验时的记录。

- **现象**：真窗口里双击标题栏空白处（5 个 x 位置都试过）窗口 bounds 不变（`135 95 1200 801`），截图逐字节相同；
  同一合成双击在标准 AppKit NSWindow 探针上能正常 Zoom（`0 33 1470 923`），同一点拖动能移动窗口（说明是 AppKit 原生标题栏拖动区域）。
- **原因**：这是 GPUI 的自绘标题栏（`WindowOptions.titlebar: appears_transparent + traffic_light_position`，
  `crates/editroom-app/src/main.rs:367-377`）。GPUI 0.3.0 为自绘标题栏提供 `Window::titlebar_double_click()`
  （`gpui-0.3.0/src/window.rs:7967` → `gpui_platform_macos/src/window.rs:2393`，按 `AppleActionOnDoubleClick`
  执行 Zoom / Minimize），但 **应用从未调用它**：`crates/editroom-app/src/content.rs:7190 fn title_bar(...)` 的标题栏
  div 没有任何双击（`click_count == 2`）处理，全仓 `grep titlebar_double_click` 只有 GPUI 自己的定义。
  AppKit 原生双击缩放动作在这个透明标题栏 + 全尺寸内容视图的窗口上不会被触发（拖动能触发）。
- **影响**：issue 27/32 的“标题栏双击缩放”验收项不满足；对用户是标准 macOS 标题栏手势失效（系统设置为 Zoom 时）。
- **建议修法**（未在本轮实施）：在 `title_bar()` 的标题栏背景区域挂 `on_mouse_down(Left)`，当
  `event.click_count == 2` 时调用 `window.titlebar_double_click()`；为不误伤 pill/tab/关闭 × 等子控件，要么让这些控件在
  mouse-down 上 `stop_propagation()`，要么只把监听挂在背景层（复用 GPUI `Window::titlebar_double_click` 的系统动作，
  不自己实现 zoom/minimize）。按缺陷流程应先加一个 `#[gpui::test]` 或窗口级测试固定双击标题栏调用 `titlebar_double_click`
  （或纯函数判定）+ 真窗口复验。
- **为何未修**：本轮任务要求不并发大量编译（另一个成员正在跑上屏测量/编译，同一 target 全量门禁要编译数分钟），
  且修复涉及标题栏事件冒泡范围（pill/tab/×）需要设计取舍与全门禁；按任务说明在报告中给出 `file:line` 与失败场景。
  已在 issue 32/44 行注明。

## 4. 截图清单（`shots/`，56 张，均 < 1 MB；size/sha256 见 `logs/shots.sha256`）

| 场景 | 文件 |
| --- | --- |
| 标题栏 pills | `tA-00-initial.png`、`tA-01-pill-{Search,MCP,Settings,Magic,Export}.png`、`tA-02-escape-then-search.png` |
| 标题栏拖动 | `tA-03-after-drag.png` |
| 标题栏双击（窗口未变） | `tA2-00-before.png`、`tA2-01-after-dblclick.png`、`tA2-02-after-dblclick2.png`（同 sha `ab3626e2…`）、`tA3-00-before.png`、`tA3-01-after-double-clicks.png` |
| 未保存面板 | `tB-00-dirty.png`、`tB-01-quit-panel.png`、`tB-02-after-cancel.png`、`tB-03-quit-panel2.png`、`tB-04-save-panel.png` |
| 字幕块右键菜单 | `tC-00-selected.png`、`tC-01-menu.png`、`tC-02-after-delete.png`、`tC-03-after-undo.png`、`tC-04-menu-again.png`、`tC-05-edit-focus.png`、`tC-06-after-escape.png` |
| FontPicker | `tD-00-panel.png`、`tD-01-font-open.png`、`tD-02-after-pick.png` |
| 色板 | `tE-00-panel-top.png`、`tE-01-scrolled.png`、`tE-02-palette-open.png`、`tE-03-after-pick.png` |
| 字幕文本框 | `tF-01-field-focus.png` … `tF-06-after-commit.png`、`tF2-01-typed-after-click.png`、`tF2-02-after-escape.png`、`tF3-01-typed.png`、`tF3-02-escape1.png`、`tF3-03-escape2.png` |
| 字幕滑杆 | `tG-00-before.png`、`tG-01-drag-live.png`、`tG-02-released.png` |
| tooltip | `tH-00-before.png`、`tH-01-tooltip-mute.png`、`tH-01b-tooltip-solo.png`、`tH-02-tooltip-hide.png`、`tH-03-tooltip-zoom.png`、`tH-04-after-away.png` |
| TabStrip 溢出 | `tI-00-single.png`、`tI-01-many-tabs.png`、`tI-02-overflow-menu.png`、`tI-03-switched.png` |

## 5. 命令与复跑

全部工具在 `tools/`（`lib.sh` 是公共函数；`winctl.swift` 由 `wave4-wincontrols/unlock-verify/tools/winctl.swift` 扩展而来，
增加 `move / rclick / press / moveheld / release / scroll / clickmod` 并显式清鼠标 flags；`appctl.swift` 隐藏/激活进程；
`probe-mouse.swift` 原样取自 unlock-verify）。临时目录 `/Volumes/DataExt/tmp/macos-mouse11`：

```bash
T=/Volumes/DataExt/tmp/macos-mouse11
# 1) 工具编译（一次性）
swiftc -O docs/evidence/p2/macos-mouse11/tools/winctl.swift -o "$T/bin/winctl"
swiftc -O docs/evidence/p2/macos-mouse11/tools/appctl.swift -o "$T/bin/appctl"
# 2) 夹具（见 tools/fixture-make-captions.txt；假 whisper、clip.mp4、model.bin 在 $T/fixture）
EDITROOM_SETTINGS_PATH="$T/fixture/mouse11.settings.json" \
  "$APP" --size 1480x940 --import "$T/fixture/clip.mp4" --append \
  --script "$T/fixture/make-captions.txt"          # rc 0，写出 $T/fixture/captions.room
# 3) 每个场景（tools/ 目录下；— 或一次跑全部）
./diagnosis.sh > logs/diagnosis.log
for t in tA-titlebar tA2-dblclick tA3-dblclick-positions tB-unsaved tC-caption-menu \
         tD-font tE-palette tF-caption-text tF2-click-caret tF3-escape-twice \
         tG-slider tH-tooltip tI-tabs probe-zoom; do ./$t.sh > logs/$t.log 2>&1; done
```

说明：`lib.sh` 的 `launch` 用 `EDITROOM_SETTINGS_PATH`（文件式设置）+ `--open <room> --size 1200x800`；
`ensure_front` 用 AppleScript `set frontmost` 并检查前台 unix id；`orchestrate.sh` 只是顺序执行各场景并记录进度。
场景 `tA` 运行中曾被另一会话的窗口抢前台而中断（`logs/tA.log` 只跑到拖动），双击项由 `tA2`/`tA3` 单独补测。

## 6. 未验证 / 残余

- §1–§6 是**初验轮**（18:27–18:55）的记录：那一轮无应用代码改动、未编译。**之后本分支改了应用代码**
  （`crates/editroom-app/src/content.rs`：标题栏双击缩放 `aed789f`/`92f91dd`），跑了干净树全门禁并 merge 了 main
  （§7 + `gates/`）。
- 所有鼠标事件是 `.cghidEventTap` 合成事件（经 WindowServer 正常投递路径，探针与真 app 均证实送达），**没有真人手点**。
- issue 38 清单里的 Wave 6 控件（轨道头 M/S/眼/锁的**点击**、gain pill 拖动、fade/gain 拖动、两条分隔条、marker 拖动、
  inspector 滑杆/色轮、导出裁剪框）在 Linux Xvfb 上 17/17 验证过；本轮在 macOS 真窗口只做了其中 tooltip 相关的 hover
  与标题栏/面板/字幕 UI，**没有把 Wave 6 清单逐项在 macOS 重跑**。
- issue 41 的“文件夹激活同步 / Locate / Reload 真窗口实拍”未在本轮做。
- Window 尺寸固定 1200×800（屏幕 1470×956）；最小宽度 1080、最大化/全屏下的标题栏与溢出布局未逐档截图。
- 双击缩放缺陷已修复并加了 TestWindow 测试（§7）；**修复后的真窗口复验已于 2026-12-22 09:18 解锁会话完成并全部通过**（见 §7 末尾与 `postfix/`）。

## 7. 修复：标题栏双击缩放（issue 32 残余）

- 提交：`aed789f`（fix + 测试 + `tools/tJ-titlebar-zoom.sh`）、`92f91dd`（helper 改私有以免 API 快照漂移）、
  `09c2364`（`merge: main (4b6187d/5250be9, team/unlocked11 captures and gates) into team/macos-mouse11 (issue 32)`，
  带 `Co-Authored-By: Claude Bot` 尾行；解决 `docs/issues/README.md` 冲突：保留本分支 32/38/41/44 行与 main 的
  22/33/43/44 更新）
- 根因与修法：`crates/editroom-app/src/content.rs` `title_bar()` 根 div 原来没有任何双击处理。现在：
  - `title_bar()` 根 div 加 `.id("title-bar")` + `on_mouse_down(Left)`：`titlebar_double_click_core(event.click_count, event.modifiers)`
    （`click_count == 2 && !modifiers.modified()`）成立时调用 `request_titlebar_double_click(window)` →
    `Window::titlebar_double_click()`（GPUI 0.3.0，macOS 按 `AppleActionOnDoubleClick` 执行 Zoom / Minimize / None；
    其它平台是文档化的 no-op，所以代码非 macOS 也安全）。
  - 标题栏上的控件（Search/MCP/Settings pills、Magic、Export、多标签 tab chip、tab 关闭 ×、`+`、以及已自行
    `stop_propagation` 的 “N more tabs”）挂 `titlebar_control_guard`：**仅在普通双击的 mouse-down 上
    `stop_propagation()`**（单击/右键/拖动/控件自己的 click 不变；GPUI 同一元素上 click 监听先于 mouse_down
    监听执行，所以控件的两次 click 仍照常触发、只是不会冒泡到条上的缩放）。单标签模式下的居中标题 chip（项目
    标题文字，没有左键动作）不设 guard，按原生标题文字习惯双击缩放。
  - 修饰键：⌘/⌃/⌥/⇧ 参与的双击不是标题栏手势，不缩放（`modified()` 判定，含 fn）。
- 测试（`crates/editroom-app/src/content.rs` mod tests）：
  - `titlebar_double_click_is_a_plain_second_click_only`（纯函数：click_count 0/1/2/3 × 5 种修饰键）。
  - `titlebar_double_click_zooms_on_the_blank_bar_and_not_on_controls`（`#[gpui::test]` 真实 TestWindow 派发
    click_count=1/2 的 mouse-down/up 事件对）：空白条单击不缩放、普通双击恰好请求 1 次缩放、⇧ 双击不缩放；Search pill
    上双击：请求不增（不缩放）且 pill 自己的两次 click 生效（面板开→关）、单击仍打开 Search；多标签 tab chip 上双击：
    不缩放且 `active_tab` 切到 1（自己的 click 生效）。TestWindow 平台的 `titlebar_double_click` 是 no-op，所以用
    `#[cfg(test)]` 线程局部计数 `TEST_TITLEBAR_ZOOMS` 观测请求。
- **红→绿**：修复前标题栏根 div 无双击监听，`titlebar_zoom_requests()` 恒为 0（真窗口侧 `tA2` 三张稳定几何截图同
  sha `ab3626e2…`、bounds 不变即“红”）；临时把标题栏根的 `on_mouse_down` 监听去掉后
  `titlebar_double_click_zooms_on_the_blank_bar_and_not_on_controls` 失败（`assertion left: 0, right: 1`
  "a plain double-click on the bar asks for the title-bar zoom"，`logs/red-green-titlebar.log`）；恢复后该测试与
  `titlebar_double_click_is_a_plain_second_click_only` 均通过（“绿”）。
- 门禁（干净树，`CARGO_JOBS=3 LOG_DIR=docs/evidence/p2/macos-mouse11/gates scripts/gates.sh`；
  `gates/summary.txt` 第 1 行：`gates @ 2026-12-21 19:56:30 +0800 · HEAD 3d28c86 · uncommitted files: 0`）：
  build=0 / test=0（1454 passed / 0 failed / 10 ignored，含两个新测试）/ clippy=0 / fmt=0 /
  build-evidence=0 / clippy-evidence=0 / api-snapshot=0 / dup-ledger=0 / dup-selftest=0 / smoke=0
  → **GATES GREEN**。日志在 `gates/`。门禁期间与 unlocked11 的编译有重叠（`-j 3`，共享机器负载），已记录。
  （评审 P2-1 后重做了 merge 提交 `09c2364`（`merge:` 前缀 + `Co-Authored-By: Claude Bot` 尾行）并重跑本门禁；
  更早一轮 `c962e4f` 的 10/10 门禁日志已被本轮覆盖。）
- 关于 `tA3-dblclick-positions.log` 第一个位置：那次运行启动后第一个双击发生时窗口还在启动定位稳定中
  （首查 1186×791，随后稳定到 1200×801），所以 x=400 那次 bounds 变化是首帧 settle 而不是缩放；稳定几何下的
  “修复前双击不变”证据是 `tA2`（三张同 sha `ab3626e2…`，窗口 `135 95 1200 801`）与探针/对照（`probe-zoom.log`）。
- **真窗口复验状态：已完成（2026-12-22 09:18，解锁会话）**。会话在 2026-12-21 19:16:34 曾自动锁定（修复后的二进制 19:23 才产出），Owner 于 2026-12-22 解锁后，用修复后的二进制
  `/Volumes/DataExt/tmp/cargo-targets/macos-mouse11-fe3fba9d/debug/editroom-app`（sha256 `ce3b419e…`）按原命令跑
  `cd docs/evidence/p2/macos-mouse11/tools && APP=… ./orchestrate.sh tJ-titlebar-zoom.sh tA-titlebar.sh`（rc=0，会话 unlocked，`postfix/run.log`）；结果日志与截图入库 `postfix/logs/`、`postfix/shots/`：
  - 空白标题栏 x=200 / 400 / 700 双击：bounds `135 95 1200 801` → `0 33 1470 923`，再双击恢复 `135 95 1200 801`（x3 处均如此，`tJ-01-zoomed-x*`/`tJ-02-restored-x*`）
  - ⇧ 双击空白条：bounds 不变（`tJ-03`）
  - Search pill 双击：bounds 不变（不缩放，pill 自身两次 click 生效）；之后单击仍打开 Search 面板（`tJ-04`/`tJ-05`）
  - 两个 tab 时双击 tab chip：bounds 不变（不缩放）；单击仍切换 tab（`tJ-06`–`tJ-08`）
  - 标题栏拖动仍移动窗口：`135 95 1200 801` → `35 150 1200 801`（`tJ-09`）
  - 回归 `tA-titlebar.sh`：5 个 pill（Search/MCP/Settings/Magic/Export）点击均打开对应面板、标题栏拖动仍生效（`postfix/logs/tA-titlebar.log`、`postfix/shots/tA-*`；初验轮 `shots/tA-*` 保留未覆盖）。
  - 说明：`tools/lib.sh` 的 `EV` 原先写死为 worktree 路径，本次改为按脚本相对路径计算，主检出可直接复跑。
