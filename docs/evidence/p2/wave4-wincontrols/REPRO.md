# 复现命令（真实窗口窗口控制证据）

前提：macOS 解锁会话；`--features evidence` 的构建（或 `cargo build -p editroom-app`）。
二进制路径按各自 worktree 的 target dir 替换（本 worktree：`/Volumes/DataExt/tmp/cargo-targets/wincontrols-f7a873bc/debug/editroom-app`）。

窗口信息 / 合成事件辅助：`tools/winctl.swift`（读 `CGWindowList`，打印 `id onscreen x y w h owner`）。

```bash
APP=<target>/debug/editroom-app
# 1) 干净窗口，看原生红黄绿（左上 52pt 栏内）
"$APP" --new --size 1200x800 & AP=$!
sleep 4
swift tools/winctl.swift info $AP
screencapture -x -o -l <windowid> A-titlebar-clean.png

# 2) AX 三个原生按钮（close/full screen/minimize）
osascript -e 'tell application "System Events" to tell process "editroom-app" to get {name, role, description, position, size} of (UI elements of window 1 whose role is "AXButton")'

# 3) 黄 → 最小化（onscreen 1→0），AX 取消最小化 → 1
osascript -e 'tell application "System Events" to tell process "editroom-app" to click (first UI element of window 1 whose description is "minimize button")'
"$APP" info $AP
osascript -e 'tell application "System Events" to tell process "editroom-app" to set value of attribute "AXMinimized" of window 1 to false'

# 4) 绿 → 缩放/全屏（bounds 1200x801@(135,95) → 1470x923@(0,33)）
osascript -e 'tell application "System Events" to tell process "editroom-app" to click (first UI element of window 1 whose description is "full screen button")'

# 5) 红（干净）→ 关闭窗口 + 进程退出码 0
osascript -e 'tell application "System Events" to tell process "editroom-app" to click (first UI element of window 1 whose description is "close button")'

# 6) Quit 菜单（干净）→ 退出码 0；菜单项 AXMenuItemCmdChar=Q（⌘Q）
osascript -e 'tell application "System Events" to tell process "editroom-app" to click menu item "Quit editroom-rs" of menu 1 of menu bar item "editroom-app" of menu bar 1'

# 7) 脏工程（--new --import .media/clip-a.mp4 --append）：红按钮被拒并弹面板；
#    Escape（CGEvent.postToPid 键盘）取消，编辑保留
"$APP" --new --import .media/clip-a.mp4 --append --size 1200x800 & AP=$!
# ... AX click close button ...
# CGEvent keyboard postToPid(keycode 53) -> Escape
```

说明：本会话 HID tap / session tap 的合成鼠标事件不被 AppKit 测试窗口接收（最小 AppKit 探针也收不到
mouseDown），所以 winctl.swift 的 click/drag 子命令在本会话只移动光标；键盘 `CGEvent.postToPid` 可达 GPUI。
