# Issue 27 — 解锁会话真窗口复验（窗口控制按钮 / 关窗退出流程）

分支：`test/verify-win27`（worktree `.worktrees/verify27`，基于 main `f7f2241`）。
**未改应用代码；未发现真 bug。**

- 时间：2026-12-20 17:53–18:08（+0800）
- 机器 / 系统：Mac16,12，macOS 27.2.1（26B131）
- 会话：解锁（`ioreg -n Root -d1 -a | plutil …` 无 `CGSSessionScreenIsLocked`），主显示器 1470×956 pt
  （Retina 2x：1200×801 pt 窗口截图为 2400×1602 px）。测试期间 `caffeinate -d -i -u -t 3600` 保活；
  不改系统设置；不改/不杀 ToDesk、PixPin 或别的会话的进程；每次启动 app 用独立
  `EDITROOM_SETTINGS_PATH`（`{"app.language": "en"}`）。
- 二进制：`/Volumes/DataExt/tmp/cargo-targets/verify27-15c75bbe/debug/editroom-app`
  （`cargo build -p editroom-app --features evidence -j 2`，6m13s，exit 0；sha256
  `43a0cf1bb103dc8b293d2d027fe6eaf58c4c4749f60193bdf68488556867e8eb`）。
- 环境快照：`00-environment.txt`（**已脱敏**：设备 ID / 对端 IP:端口 / 用户名 / 其它会话命令行都用
  占位符替换，由 `tools/env-snapshot.sh` 生成；原 17:53 快照中的这些字段在评审 P1-1 后移除）。
  输入投递诊断：`input-diagnosis.txt`（脚本 `tools/input-diagnosis.sh`）。
- 评审后改动（commit 见分支日志）：`00-environment.txt` 脱敏；T5/T4/T3e 重跑（`tools/lib.sh` 的
  `wait_exit` 加 exit-file 重试、AX 助手改按 `$APP_PID` 的 unix id 定位、T4 删除悬空引用、
  T3 夹具生成命令与缺文件即退、T3e 不再打印文件属主）；REPORT/NOTES 的措辞按评审 P2 修正。

## 0. 逐项结果

| # | issue 27 项 | 方法 | 结果 | 证据 |
| --- | --- | --- | --- | --- |
| 1a | 最小化（黄）→ ⌘Q，干净工程 | AXPress 黄按钮 → `CGEvent.postToPid` ⌘Q（keycode 12 + cmd） | **PASS**：进程立即退出，exit 0 | `T1-minimize-quit.txt` |
| 1b | 最小化（黄）→ Quit 菜单，干净工程 | AXPress 黄 → AX 按 app 菜单 `Quit editroom-rs` | **PASS**：exit 0（窗口 onscreen 1→0 已先确认） | 同上 |
| 1c | 最小化（黄）→ ⌘Q，脏工程 | AXPress 黄 → postToPid ⌘Q | **PASS**：进程保持；还原窗口后见面板 “Untitled has unsaved changes. Save them before quitting editroom-rs?”（Cancel/Discard/Save） | `T1c-dirty-minimized-cmdq-panel.png` |
| 1d | 最小化（黄）→ Quit 菜单，脏工程 | 同 1c 换菜单 | **PASS**：PNG 与 1c 逐字节相同（sha256 `ff9e32df…`） | `T1d-dirty-minimized-menu-panel.png` |
| 2a | 窗口被不透明窗口完全遮挡 → Quit 菜单，干净 | 自写全屏不透明 cover 窗口（`tools/cover.swift`）覆盖并把 editroom-app 变非活跃 → 直接 AX 对进程菜单栏 Quit 项 `AXPress`（`tools/axquit.swift`） | **PASS**：exit 0；frontmost=cover、z-order cover 在 editroom-app 之上已由日志记录 | `T2-occluded-quit.txt` |
| 2b | 完全遮挡 → ⌘Q，干净 | 同上 → postToPid ⌘Q（非活跃 app 也送达 GPUI） | **PASS**：exit 0 | 同上 |
| 2c | 完全遮挡 → Quit 菜单，脏 | 同上 | **PASS**：进程保持；移开 cover、activate 后截图见同一 “quitting editroom-rs” 面板 | `T2c-dirty-occluded-menu-panel.png` |
| 2d | 完全遮挡 → ⌘Q，脏 | 同上 | **PASS**：PNG 与 1c 逐字节相同 | `T2d-dirty-occluded-cmdq-panel.png` |
| 3a | 未保存面板 Save（已保存 `.room`）→ 保存后退出 | `--open saved.room --import clip-b.mp4 --append`（有路径、脏）→ ⌘Q → 面板 → **Enter**（与 Save 按钮同一个 `confirm_save_core`） | **PASS**：`.room` media refs 1→2、sha256 `9e8d0087…`→`a1807f34…`、进程 exit 0 | `T3-panel-save-discard.txt`、`T3a-saved-dirty-before.png`、`T3a-saved-panel.png` |
| 3b | 未保存面板 Save（未命名）→ Save As | `--new --import … --append`（脏、无路径）→ ⌘Q → 面板 → Enter → Save As 对话框 → 键入路径 → Enter | **PASS**：写出 `/Volumes/DataExt/tmp/verify27/runs/untitled-saved-room`（无 `.room` 后缀；3267 B，1 media ref），进程 exit 0 | `T3e-saveas-type-save.txt`、`T3e-saveas-typed.png`、`T3b-saveas-dialog.png` |
| 3c | 面板 Cancel / Escape | ⌘Q → 面板 → postToPid Escape | **PASS**：面板关闭（截图与无面板状态逐字节相同）、窗口与进程在、标题仍 `Untitled •` | `T3-panel-save-discard.txt`、`T3c-panel.png`、`T3c-after-cancel.png` |
| 3d | 面板 **Discard / Save 的鼠标真点击** | 合成鼠标点击（annotated / session / hid 三个 tap）+ System Events `click at` | **未做到**：合成鼠标点击在本机不可送达任何 AppKit 窗口（见 §1）。点击前后截图逐字节相同、进程保持 | `T3-panel-save-discard.txt`（t3d）、`T3d-panel-before-click.png` / `T3d-panel-after-clicks.png`（同为 `ff9e32df…`） |
| 4 | 标题栏空白处拖动 / 双击缩放 / pills（Search/MCP/Settings/Magic/Export）点击 | CGEvent 拖动、双击、5 个 pill 点击（hid + annotated 各一次） | **未做到**：同上，事件不送达。窗口 bounds 始终 `135,95 1200×801`；5 张 pill 后截图与干净基线 `T5-titlebar-clean.png` 逐字节相同（sha256 `2a1ea8a5…`，无面板打开） | `T4-titlebar-pills.txt`、`T4-pill-*-after-click.png` |
| 5 | 原生红黄绿按钮仍在、可点 | AX 枚举 + `AXPress`；黄→最小化/还原、绿→全屏/`AXFullScreen=false`、红（干净）→关窗、红（脏）→拒关+面板 | **PASS**：三按钮 `close/full screen/minimize` @ (150,112)/(196,112)/(173,112) 16×16；黄：on-screen 窗口 1→0，`AXMinimized=false` 后 0→1；绿：主窗 (135,95,1200×801)→(0,33,1470×923) 并出现第二层窗口 (0,33,1470×32)（全屏标题栏条），`AXFullScreen=true`，`AXFullScreen=false` 还原为 (135,95,1200×801)；红（干净）→ **进程退出 rc=0**（窗口随之消失，`runs/t5.exit`=0）；红（脏）→ 窗口在 + 面板 “…Save them before closing the window?” | `T5-native-buttons.txt`、`T5b-dirty-red-button.txt`、`T5-titlebar-clean.png`、`T5b-dirty-close-panel.png` |

结论：issue 27 中**能通过可用的输入方式（AX、postToPid 键盘）驱动的项全部 PASS**；只有**依赖鼠标
点击/拖动/双击**的 2 项（3d 的 Discard·Save 鼠标点击、4 的标题栏拖动/双击/pills 点击）**未做到**，
原因是本机当前会话里合成鼠标点击被丢弃（§1；因果为排除法推断，见 §1 措辞），不是 app 的问题。
无新 bug、无代码改动。

逐字节重复的 PNG（保留原件，sha256 记在此处，便于评审 P2-7 核对）：
- `ff9e32df33f8e66835ed3f36f04de7dd5660fb09385ec0406aac53ca82643b72`（366 KB × 8）：
  `T1c-dirty-minimized-cmdq-panel.png`、`T1d-dirty-minimized-menu-panel.png`、
  `T2c-dirty-occluded-menu-panel.png`、`T2d-dirty-occluded-cmdq-panel.png`、`T3b-untitled-panel.png`、
  `T3c-panel.png`、`T3d-panel-before-click.png`、`T3d-panel-after-clicks.png`（同一 “Untitled • +
  quitting editroom-rs” 面板）。
- `c681e7634283d20b28d6762f681438c846f60981841f3edee19834e544460c00`（371 KB × 2）：
  `T3b-after-saveas-escape.png`、`T3c-after-cancel.png`（面板已取消的干净状态）。
- `2a1ea8a59f7482719f66090d616d148b719627550d551d35f4354f05c12f9977`（231 KB × 6）：
  5 张 `T4-pill-*-after-click.png` 与干净基线 `T5-titlebar-clean.png`。

## 1. 合成输入诊断（为什么鼠标点击不送达；`input-diagnosis.txt`）

上一轮（锁屏前）作者报告“CGEvent 合成鼠标事件不被任何 AppKit 窗口接收（键盘 postToPid 可达 GPUI）”。
这次先诊断，原始输出见 `input-diagnosis.txt`，结论如下：

1. **不是权限问题**：Swift 下 `AXIsProcessTrusted=true`、`CGPreflightPostEventAccess=true`、
   `CGPreflightListenEventAccess=true`；主显示器 `CGDisplayBounds=(0,0,1470,956)`。
2. **本机有 ToDesk 远控会话**：`ToDesk_Session`（pid 92434）16:35:11 启动（16:35:16 屏幕解锁），
   有 2 条到远端的 ESTABLISHED TCP；`CGGetEventTapList` 显示它在
   `tapPoint=1 (kCGSessionEventTap)` 装了 **options=0（defaultTap，可修改/吞事件）** 的 tap：
   `mask=239075582`（鼠标：左/右键按下放开、mouseMoved、drag、mouseEntered、scroll、other…）和
   `mask=7168`（keyDown/keyUp/flagsChanged）。此外 ToDesk/PixPin 还有 3 个键盘 mask 的 defaultTap。
3. **最小 AppKit 探针**（`tools/probe-mouse.swift`，一个 400×300 的 NSWindow+NSView，`mouseDown:` 与
   `NSEvent.addLocalMonitorForEvents(.any)` 打日志；窗口置前台 active/key）实测：
   - 在 `.cghidEventTap` 或 `.cgSessionEventTap` 发 mouseMoved + leftMouseDown + leftMouseUp（窗口内容中心
     全局 (500,506)）：**NSView 收不到 mouseDown，本地 monitor 也看不到点击**（只有光标移动引起的
     mouseEntered）。换 `CGEventSource(nil / .hidSystemState / .combinedSessionState)`、清 `flags`、
     `eventSourceStateID=1`、伪造 `eventSourceUnixProcessID`（0 / ToDesk_Session 92434）、设置
     `mouseEventWindowUnderMousePointer*` 字段、`postToPid` 鼠标事件 —— 全部同样送不到。
   - 在 `.cgAnnotatedSessionEventTap` 发同样的鼠标事件：本地 monitor **能看到** `type=1/2`
     （mouseDown/Up）和 `type=5`，但 **`winNum=0`** → `NSApplication` 不把它分发给任何 `NSWindow`
     （view 的 `mouseDown:` 不调用）。在 annotated tap 处装一个 defaultTap 把
     `kCGMouseEventWindowUnderMousePointer` / `…ThatCanHandleThisEvent` 改写成目标窗口号，
     `NSEvent.windowNumber` 仍是 0。
   - 键盘：`CGEvent.postToPid` 可达（探针 `KEYDOWN code=53`）；GPUI 里 ⌘Q / Escape / Enter / 键入路径
     都是靠它验证的。**键盘经 cghid/session tap 注入是否同样被吞未做矩阵测试**（只测了绕开 tap 的
     postToPid）。
4. **丢在哪一级**：在 session tap 点（tapPoint 1）装 listen-only tap 能看到 cghid 注入的鼠标事件
   （`TAP saw type=5/1/2 flags=536870912`）；在 annotated tap 点（tapPoint 2）的 listen-only tap 对
   cghid 注入的事件**什么都看不到**，只有直接注入 annotated 点的才看到。即事件在 tapPoint 1 与 2
   之间消失。tap 列表里 tapPoint 1 上**唯一带鼠标 mask 的 defaultTap** 是 `ToDesk_Session`
   （其余 defaultTap 的 mask 都只有键盘/滚轮位）——**这是排除法推断，不是对照证明**：没有做“停掉/
   绕过 ToDesk tap 后复测”的对照（不能动 Owner 的远控会话）。
5. 其它尝试：`IOHIDUserDeviceCreateWithProperties` 返回 nil（需要 entitlement
   `com.apple.developer.hid.virtual.device`）；System Events `click at {x,y}` 对探针只做 AX 命中
   （返回 window 元素，不产生 mouseDown），对 editroom-app 报 `AppleEvent处理程序失败 (-10000)`
   （GPUI 自绘 UI 没有 AX 元素，`gpui_platform_macos` 只有 `update_accessibility_focus`）。
   测试期间探针日志还看到远控侧的真实点击以正确 windowNumber 到达窗口（别人在操作机器的鼠标）——
   能过所述 tap 链的输入可以到达 AppKit 窗口。
6. 结论：合成鼠标不可达不是权限问题；**最可能的原因（推断，未做停 tap 对照）**是 ToDesk 远控会话
   期间 session 级 defaultTap 吞掉了本地 CGEvent 注入的鼠标事件（tapPoint 1→2 之间丢失，而该点唯一
   带鼠标 mask 的 defaultTap 是 ToDesk_Session）；annotated tap 注入能进 NSApplication 但
   windowNumber=0 到不了 NSWindow。要“真点击”需要在 **ToDesk 远控会话结束（该 defaultTap 不在）的
   解锁会话**里复跑，或用真实指针人工点一次。本次未杀 ToDesk（Owner 的远控连接，且非本任务可动）、
   未改系统设置。

## 2. 各项方法与原始输出摘要

原始日志都在本目录，下面是关键行。

### 2.1 最小化 → Quit（`T1-minimize-quit.txt`）
```
t1a-clean-cmdq: AFTER MINIMIZE onscreen: 71048 0 … (AXMinimized=true, frontmost=editroom-app)
                post ⌘Q via CGEvent.postToPid (keycode 12 + cmd) → exited rc=0
t1b-clean-menu: AXPress Quit menu → exited rc=0
t1c-dirty-cmdq: post ⌘Q → process alive=yes; restore → 71066 1 135 95 1200 801; PNG 见面板
t1d-dirty-menu: AXPress Quit → process alive=yes; restore → PNG 同 1c
```
`T1c/T1d` PNG sha256 同为 `ff9e32df33f8e66835ed3f36f04de7dd5660fb09385ec0406aac53ca82643b72`（就是
`T1c-dirty-minimized-cmdq-panel.png`：标题 `Untitled •`，面板 “Unsaved Changes / Untitled has unsaved
changes. Save them before quitting editroom-rs? / Cancel / Discard / Save”）。

### 2.2 完全遮挡 → Quit（`T2-occluded-quit.txt`）
cover 窗口（`tools/cover.swift`：无边框、不透明整屏 1470×956）激活后 `frontmost=cover`，z-order：
`z=6 owner=cover … 0,0 1470x956; z=7 owner=editroom-app … 135,95 1200x801`（cover 在前、完全盖住）。
```
t2a-clean-menu: AX Press Quit → pressed Quit editroom-rs rc=0 → exited rc=0
t2b-clean-cmdq: postToPid ⌘Q → exited rc=0
t2c-dirty-menu: AX Press Quit → alive=yes; 移开 cover+activate → 截图同 1c 面板
t2d-dirty-cmdq: postToPid ⌘Q → alive=yes; 移开 cover+activate → 截图同 1c 面板
```
（这两条正是评审 P1-1 修复的路径：`active_window()` 不是 Workspace 时走 `main.rs` 的全局 `Quit`
回退，再进 `Workspace::quit_from_menu`；干净立即 `quit_app`，脏只抬面板、不等 render 帧。）

### 2.3 未保存面板 Save / Cancel（`T3-panel-save-discard.txt`、`T3e-saveas-type-save.txt`）
- 3a 已保存工程：`--open …/saved.room --import clip-b.mp4 --append`（标题 `saved •`）→ ⌘Q → 面板
  “saved has unsaved changes. Save them before quitting editroom-rs?” → Enter →
  `.room` 从 3267 B / 1 media ref / sha `9e8d0087…` 变为 5358 B / 2 media refs / sha `a1807f34…`，进程 exit 0。
- 3b 未命名工程：⌘Q → 面板 → Enter 打开 **Save Project As** 对话框（`T3b-saveas-dialog.png`）→
  postToPid 真实键码键入路径 → Enter → 写出 3267 B（1 media ref；文件名 `untitled-saved-room`，无
  `.room` 后缀）→ 进程 exit 0。
  （第一次尝试用 `keyboardSetUnicodeString` 输入，GPUI 按键码/布局取字符，全变成 `a`，在 cwd 写出了
  `aaaa…`；已删除。改用真实键码后，中文输入法把 `.` 打成 `。`，最终用无标点的路径名成功——系统输入法，
  与 app 无关。）
- 3c Cancel：面板打开后 Escape → 面板关闭，进程在，标题仍 `Untitled •`。
- 3d 面板 Discard/Save 的鼠标点击：见 §1/§0——**未做到**（点击前后截图逐字节相同）。
  Discard 按钮在面板里没有键盘路径（`handle_key_core` 在面板打开时只认 Escape / Enter），所以 **Discard
  分支在真窗口仍未验证**（仍由 `content::tests` 的 Workspace 级退出测试覆盖）。

### 2.4 标题栏拖动 / 双击 / pills（`T4-titlebar-pills.txt`）— 未做到
窗口 `135,95 1200×801`，标题栏空白处取 (385,121)：
- 拖动 (+100,+60)（hid、annotated tap 各一次）：`window now: … 1 135 95 1200 801`（没动）。
- 双击（count=2, hid）：bounds 不变。
- 依次点 Search (947,119)、MCP (1005,119)、Settings (1083,119)、Magic (1192,119)、Export (1285,119)
  （hid + annotated 各一次）：5 张截图 sha256 全为 `2a1ea8a5…`，与干净基线 `T5-titlebar-clean.png`
  逐字节相同（无面板打开，仍是空编辑器）。
原因见 §1。坐标是根据 2400×1602 截图量的（×0.5 得 pt，加窗口 origin）。

### 2.5 原生三按钮（`T5-native-buttons.txt`，评审后重跑；`T5b-dirty-red-button.txt`）
```
BEFORE window: 71454 1 135 95 1200 801
AX buttons: …, AXButton, AXButton, AXButton, close button, full screen button, minimize button,
            150,112, 196,112, 173,112, 16,16 16,16 16,16
minimize AXPress → on-screen 列表为空 (onscreen=0), AXMinimized=true → AXMinimized=false → 71454 1 …
full screen AXPress → 71464 1 0 33 1470 32 + 71454 1 0 33 1470 923; AXFullScreen=true
AXFullScreen=false → 71454 1 135 95 1200 801; AXFullScreen=false
close (clean) AXPress → RESULT: exited rc=0; exit file …/runs/t5.exit: 0; 之后 on-screen 列表为空
close (dirty) AXPress → alive=yes, 71263 1 135 95 1200 801, 面板 “…Save them before closing the window?”
```
说明：绿按钮全屏时出现两个 layer-0 窗口——主窗 `1470×923@(0,33)` 与全屏标题栏条 `1470×32@(0,33)`。
视图：`T5-titlebar-clean.png`（原生红黄绿在 52pt 栏内；标题 `Untitled`；pills `Search MCP Settings
Magic Export`）、`T5b-dirty-close-panel.png`（closing the window 文案）。
（评审 P2-1：第一次入库的 T5 日志打印 `exited rc=(no exit file)`——`wait_exit` 未读到 exit 文件，
原因未查明（轮询/落盘时序）；与 REPORT 的 “exit 0” 不一致（`runs/t5.exit` 当时确为 0）。评审后已给
`tools/lib.sh` 的 `wait_exit` 加 1s exit-file 重试并重跑 T5，上表是重跑后的日志，`exited rc=0` 与
exit 文件一致。）

## 3. 复跑

工具编译（一次性；产物在 `/Volumes/DataExt/tmp/verify27/`，不进仓库）：

```bash
T=/Volumes/DataExt/tmp/verify27; mkdir -p "$T"
cd .worktrees/verify27/docs/evidence/p2/wave4-wincontrols/unlock-verify
swiftc -O tools/winctl.swift   -o "$T/winctl"     # 窗口信息 / postToPid 键鼠 / 合成点击拖动
swiftc -O tools/cover.swift    -o "$T/cover"      # T2 的不透明全屏遮挡窗口
swiftc -O tools/axquit.swift   -o "$T/axquit"     # T2 直接 AX 按进程菜单栏 Quit 项
```

T3 的夹具（app 自己写出的 `.room`；T3a 需要）：

```bash
APP=/Volumes/DataExt/tmp/cargo-targets/verify27-15c75bbe/debug/editroom-app
R=/Volumes/DataExt/tmp/verify27/runs; mkdir -p "$R"
printf 'save %s\nassert-exists %s\n' "$R/saved.room" "$R/saved.room" > "$R/build-project.txt"
printf '{\n  "app.language": "en"\n}\n' > "$R/build.settings.json"
EDITROOM_SETTINGS_PATH="$R/build.settings.json" "$APP" --new \
    --import /Volumes/DataExt/GitHub/editroom-rs/.media/clip-a.mp4 --append \
    --script "$R/build-project.txt"
```
（`tools/T3-panel-save-discard.sh` 头注有同样命令，并在 `saved.room` 缺失时直接报错退出。）

跑：

```bash
cd tools
export APP=/Volumes/DataExt/tmp/cargo-targets/verify27-15c75bbe/debug/editroom-app
./env-snapshot.sh          > ../00-environment.txt 2>&1   # 脱敏环境快照
./input-diagnosis.sh       > ../input-diagnosis.txt 2>&1
./T5-native-buttons.sh     > ../T5-native-buttons.txt 2>&1
./T1-minimize-quit.sh      > ../T1-minimize-quit.txt 2>&1
./T2-occluded-quit.sh      > ../T2-occluded-quit.txt 2>&1
./T3-panel-save-discard.sh > ../T3-panel-save-discard.txt 2>&1
./T3e-saveas-type-save.sh  > ../T3e-saveas-type-save.txt 2>&1
./T5b-dirty-red-button.sh  > ../T5b-dirty-red-button.txt 2>&1
./T4-titlebar-pills.sh     > ../T4-titlebar-pills.txt 2>&1
```
`tools/lib.sh` 的 AX 助手按 `$APP_PID`（unix id）定位进程，不会命中别的会话的 editroom-app 实例。
`T3a` 的 “room before/after” 见 `T3-panel-save-discard.txt`。

## 4. 新发现 bug / 修复

- **无**。没有改任何应用代码。
- 既有观察（非本次窗口修复引入、未改；已作为建议 issue 行写进 `FULL-PARITY-NOTES.md`）：
  - Save As 对话框接受相对路径，`Editor::prepare_save`（`crates/editroom-editor/src/project_io.rs:95`）
    用 `std::path::absolute` 相对进程 cwd 解析（T3e 第一次尝试的 `aaaa…` 落在了 app 的 cwd；Finder 启动的
    app cwd 通常是 `/`）。
  - 未保存面板里 Discard 没有键盘快捷方式（面板打开时 `handle_key_core` 只处理 Escape/Enter）。

## 5. 未验证项（如实）

- **3d**：未保存面板 **Discard** 的真点击（以及 Save 的真点击——Save 只通过 Enter 验证了同一个
  `confirm_save_core` 路径；按钮本身的鼠标命中未验）。
- **4**：标题栏空白处**拖动**、**双击缩放**、**pills 点击**（Search/MCP/Settings/Magic/Export）。
  它们的动作逻辑（`TogglePanel`）在既有 e2e/单测里覆盖，但真窗口鼠标路径未验。
- 以上两项需要：**无 ToDesk 远控会话的解锁会话**（session 级 defaultTap 不在，cghid 注入可送达）或
  真实指针人工点一次。复跑时先看 `CGGetEventTapList` 里 ToDesk_Session 的 defaultTap 是否还在。
- 不在 issue 27 范围、本次未复测：多标签逐标签询问、红/⌘Q 在已打开面板时的保守行为（单测覆盖）、
  Dock 菜单/注销等外部 `NSApp terminate:` 已知限制（issue 26）。
- `docs/issues/README.md` 的 issue 27 状态由 Leader 回填（本分支未改），建议见 `FULL-PARITY-NOTES.md`。
