# issue 38 / 41 — macOS 真窗口复验（Wave 6 交互 17 项 + 链接文件夹）

- 日期：2026-12-22 10:08–10:23（+0800，解锁会话；10:23:41 起锁屏，按任务要求停在上屏操作）
- 分支：`team/macos-parity12`（基于 `main` `507fac0`）
- 机器 / 会话：Mac16,12 · macOS 27.2.1 · 主显示器 1470×956 pt（Retina 2x）· 窗口 1200×800 正常模式
  （`--open <room> --size 1200x800`，CGWindow 内容窗口 1200×801 at (135,95)）
- 二进制：`/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94/debug/editroom-app`
  （main 门禁构建，evidence 特性；sha256 `0037b01c9b5010b36ee011751881837908e871a1991ecef328e6bd9b8c8a494d`；
  本分支**没有**代码改动，无需重编）
- 证据：本目录 `tools/`（`lib.sh`、`winctl.swift`、`appctl.swift`、`pix.py`、`w6-verify.sh`、
  `folder-verify.sh`）、`logs/`（`w6-partial-1022.log`、`lock.log`、`w6-verify.log` 复跑时生成）、
  `shots/`（`w6-*.png` 2400×1602 真窗口 `screencapture -l`，单张 < 1 MB；`shots/w6-partial-1022/`
  是锁前最后一轮的截图快照）
- 夹具：`/Volumes/DataExt/tmp/macos-parity12/`（不入库）：`fixture/clip1.mp4`（320×180 30 fps 4 s）、
  `clip2.mp4`（2 s）、`tone.wav`（48 kHz 立体声 3 s）、`pristine.room`（clip1 fadeIn=1.0 + marker
  `Cue` @1.0 s）、`fixture/B-roll/`（`a.mp4`/`b.mp4`/`Drone/c.wav`）、`folder-base.room`（链接文件夹
  B-roll，含 bookmark + relativePath）、`folder-nobookmark.room`（同上去掉 bookmark/relativePath，
  缺失态不会被 bookmark 自动找回）；设置文件隔离 `EDITROOM_SETTINGS_PATH=fixture/parity12.settings.json`
  （`app.language=en`，文件式设置，不是环境变量开关）

## 0. 会话锁屏时间线（按任务要求锁屏即停）

| 时间 (+0800) | 状态 / 动作 |
| --- | --- |
| 10:08–10:17 | 会话解锁；准备工具/夹具，探针截图量坐标（1200×800：时间线 x0=176、168 px/s，V2 565 / V1 619 / A1 684 / A2 739，+Video (35,524)、+Audio (40,780)，分隔条 x=252 / y=440，导出裁剪框白线 255/368） |
| 10:15–10:23 | 同机其他前台应用周期性抢焦点：`Feishu`(22022)、`tty7-app`(81905/81917)、`desk-ui-rune`(74892)。表现为合成点击/拖动丢事件。已用「每个动作前重新激活 + 校验前台 unix id」和「空白标题栏 wake 点击消耗 AppKit 首次点击」缓解 |
| 10:21:36–10:22:06 | 归档的最后一轮 `w6-verify.sh`（`logs/w6-partial-1022.log`、`shots/w6-partial-1022/`）：14/17 PASS，3 项 FAIL（见 §2） |
| ~10:22:0x | `probe-crop.sh` 无法把窗口置前（`raise_app` 持续失败，窗口 1176×785 未稳定），随即 `NSWorkspace.frontmost = loginwindow (606)` |
| 10:23:41 | `ioreg IOConsoleUsers` → `CGSSessionScreenIsLocked = true`；此后每 ~15–20 s 复查均锁定（`logs/lock.log`）。**停止所有上屏操作**，转向离线准备（`--script` 离屏夹具/布局测量可运行，不能替代真窗口验证） |

> 未在锁屏后继续发送任何合成鼠标/键盘，也未改动系统设置或终止其他进程。

## 1. 方法

- 输入：`.cghidEventTap` 合成鼠标（`tools/winctl.swift`，`hid` 模式，显式清 flags；源自
  `docs/evidence/p2/macos-mouse11/tools/winctl.swift`），键盘 ⌘S/⎋/↩ 用 `postToPid`；
  点击/拖动前用 AppleScript `set frontmost` 把本窗口置前并校验 `frontmost unix id == APP_PID`。
- 新增 `fastdrag`（`winctl.swift`）：约 0.2 s 完成按下→4 步移动→抬起；每次拖动后补发一个
  `leftMouseUp` 防止焦点被抢导致丢失 mouse-up 卡在拖动状态。
- 窗口几何：`lib.sh:wait_window` 只接受 1200×801 内容窗口（启动瞬间还会出现一个 1202×803 的过渡
  窗口，曾导致坐标偏移 1 px）。
- 坐标 1:1 为窗口点（截图 2400×1602 ÷ 2）；像素断言用 `tools/pix.py`（`PIL` 2×2 BOX 缩放定量：
  `vboundary` 媒体|预览分隔线列、`cliptop` V1 片段像素带顶行、`cropborders` 导出裁剪框白线列、
  `pdiff` 面板像素差）。
- 每次都先 `⌘S` 落盘再由 `verify.room` JSON 断言（颜色/裁剪框等无 JSON 的用截图像素）。
- `w6-verify.sh` 重写为**每一项独立新会话 + 重试**（`fresh_room` 复制 `pristine.room` → 正常模式开窗 →
  `wake` → 动作 → `⌘S` → 断言；失败重来最多 3 次），并记录每次尝试的实际值。**该重写版尚未跑过**（写完
  时已锁屏）。

## 2. Part 1 — Wave 6 交互 17 项 macOS 真窗口结果

归档证据：`logs/w6-partial-1022.log`、`shots/w6-partial-1022/*.png`（坐标见 §1 与各行）。
对照 Linux 清单 `docs/evidence/p2/wave6-ui/verify.sh` / `REPORT.md`。

| # | 项 | macOS 操作坐标（1200×800 点） | 断言 | 实测（最后归档轮） | 结果 |
| --- | --- | --- | --- | --- | --- |
| 1 | A1 轨道头 M | click (51,684) | `audioTracks[0].muted == true` | 该轮首个点击被 AppKit 激活吞掉，`muted=false`；独立探针 `probe-firstclick`（先点空白标题栏再点 M）与 `probe-focus3`（第二次点击）均得到 `muted=true` | **FAIL（待干净重跑）** |
| 2 | A2 轨道头 S | click (75,739) | `audioTracks[1].solo == true` | true | PASS |
| 3 | V1 轨道头眼睛 | click (135,619) | `videoTracks[0].hidden == true` | true | PASS |
| 4 | V2 轨道头锁 | click (158,565) | `videoTracks[1].locked == true` | true | PASS |
| 5 | A1 增益药丸拖 +20 px | drag (132,684)→(152,684) | `audioTracks[0].gainDB == 3.0` | 3.0（`w6-02-gain-pill.png` 显示 3.0） | PASS |
| 6 | 检查器 Exposure 滑块（选中 V1 clip0 后） | click (500,620)；drag (1045,378)→(1078,378) | `0.2 < exposure < 2.0` 且非 0 | exposure = 0.9157（`w6-03-inspector-grade.png` 显示 +0.92；真实鼠标松手提交，P0-1 回归） | PASS |
| 7 | 检查器 Shadows 色轮 | drag (938,262)→(950,239) | `abs(shadows.y) > 0.2` | shadows = {x: 0.3548, y: −0.8065} | PASS |
| 8 | V1 clip0 淡入手柄拖 +30 px（fadeIn 1.0） | drag (344,602)→(374,602) | `fadeIn == 35/30` | 1.1666666666666667 = 35/30（`snap_frame` 30 fps） | PASS |
| 9 | A1 tone 增益线拖 +15 px 向下 | drag (300,673)→(300,688) | `abs(gainDB + 26.9) < 0.2` | −26.9 | PASS |
| 10a | 单击标尺标记 `Cue` 旗标 → 开标记面板 + seek | click (347,496) | 检查器区域 before/after 像素差 > 1.0（面板出现） | diff = 11.37（`w6-00-initial.png` 与 `w6-06-marker-panel.png` 检查器区域差，MARKER 面板、名称输入、6 色点、删除） | PASS |
| 10b | 按住标记名字标签拖到 2.0 s | drag (362,497)→(512,497) | `markers[0].time == 2.0` | 2.0（`w6-07-marker-drag.png` 气泡 0:02） | PASS |
| 11 | 媒体\|预览竖向分隔条拖 +40 px | drag (252,300)→(292,300) | 分隔线像素列 +40 | 252 → 292 | PASS |
| 12 | 上区\|时间线横向分隔条拖 −30 px | drag (600,440)→(600,410) | V1 片段色带顶行 −30 | 597 → 568（full-res 发丝线行 880–881 → 821–822，即 440.0 → 410.5 = **−29.5 pt**；见下） | FAIL（0.5 pt 坐标舍入；脚本容差 29–30，待干净重跑） |
| 13 | 松手后移动指针不粘滞 | move (700,300)、(600,200) | 片段顶行不变 | 568 = 568 | PASS |
| 14 | 点 `+ Video` 区 | click (40,524) | `len(videoTracks) == 3` | 3 | PASS |
| 15 | 点 `+ Audio` 区 | click (40,780) | `len(audioTracks) == 3` | 3 | PASS |
| 16 | 导出面板 Resolution → Vertical 9:16，拖裁剪框 +40 px | click Export (1150,24)；click 分辨率 `>` (1050,329)；drag 中线 (311,306)→(351,306) | 白线列 255/368 → 295/408（+40） | 该轮 10:22:05 正逢锁屏开始：拖动只送达部分事件，白线只移 3 device px（255/368 → 256.5/369.5 = +1.5 pt），裁剪中心字段仍显示 0.50 | FAIL（锁屏截断；待干净重跑） |
| 17 | 导出裁剪框松手不粘滞 | move (700,100)、(600,150) | 白线列与松手后相同 | 同 16 帧（未变化） | PASS（无变化；16 重跑后需一并复验） |

**对 3 项 FAIL 的判断（未确认是产品缺陷）**

1. **#1 A1 M**：该轮点击是 `shot w6-00-initial` 之后的第一次输入；同机其他应用抢焦点后，
   AppleScript 置前只让应用 active，窗口成为 key window 的**首个鼠标点击被 AppKit 吞掉**
   （`probe-focus3`：同坐标第一次 `muted=false`、第二次 `muted=true`；加上空白标题栏 wake 点击
   `probe-firstclick` 第一次即 `muted=true`）。`w6-verify.sh` 重写版为每项加 `wake` + 逐项重试循环
   （已确认到状态为 True 才结束），锁屏前未及运行。
2. **#12 横向分隔条**：指针从 440→410（−30 pt）后发丝线从 440.0→410.5 pt（−29.5 pt），V1 片段顶
   597→568（−29）。差 0.5 pt 与 Retina 合成指针坐标的 0.5 pt 舍入一致（同一脚本竖向拖 40 pt 得到
   恰好 +40）；松手后不粘滞（#13 PASS）。`state::set_timeline_height` 的计算是
   `start_height - (y - start_y)`（`crates/editroom-app/src/state.rs:853`），属测试坐标精度而非逻辑缺陷；
   脚本容差已写 29–30 并打印原值。
3. **#16 导出裁剪框**：`w6-16-export-crop-drag.png` 与前帧的差异只有预览框白线（设备列 510–511 →
   513–514）且裁剪中心仍显示 0.50；与 10:22:0x 锁屏开始（display link 暂停/事件丢弃）一致。代码路径
   （`export_overlay` 不 `.occlude()`、`on_reframe_down`/`reframe_move_core` 经 root move/up）有
   `TestWindow` 单测 `export_crop_drag_moves_and_ends_on_root_mouse_up`；Linux Xvfb 17/17 已验证派发
   层；本项需解锁后干净重跑确认真窗口值（脚本 `w6-verify.sh` items 16–17，retry ×3）。

**结论**：归档证据下 14/17 PASS；#1/#12/#16 在解锁会话用 `tools/w6-verify.sh` 干净重跑前不能宣称通过
（#12 预期按 29–30 容差通过并记录 29.5；#1/#16 待新证据）。未发现可复现的产品缺陷（无代码改动）。

## 3. Part 2 — issue 41 链接文件夹真窗口验证（**未完成：锁屏阻塞**）

已完成的准备（均可在解锁会话直接跑）：

- 夹具：
  - `folder-base.room`：`--import /Volumes/DataExt/tmp/macos-parity12/fixture/B-roll --script save` 生成；
    `project.folders[0] = {path: ".../fixture/B-roll", relativePath "B-roll", bookmark(NSURL base64)}`，
    资产 `a`（a.mp4 4 s）、`b`（b.mp4 2 s）、`c`（Drone/c.wav 3 s）。
  - `folder-nobookmark.room`：同上去掉 `bookmark` 与 `relativePath`，使磁盘文件夹不在时缺失态确定
    （不会被 macOS bookmark 按 inode 自动找回）。
  - `orig/B-roll/` 原始副本（每个场景 `reset_broll` 重建）。
- 离屏布局测量（`--script shot`，2400×1602，与真窗口同布局，锁屏下可跑）：
  - 文件夹磁贴：网格左上 `x=12..120, y=137..240`（图标区 12..120×137..198，名称 y≈212、计数/“Missing”
    y≈232；缺失时图标为暗底 “!”、副标题 “Missing”）；右键/左键点 (60,170)。
  - 媒体面板头 44 pt（y 52..96），搜索框块至 y≈132；缺失 banner（进入缺失文件夹后）约 `x=12..240,
    y=132..168`，Locate 按钮约 (206,150)；头部返回 “‹” 按钮约 (26,74)。
  - 右键菜单卡片锚定指针、宽 220、行高 26（分隔 9、上下 padding 6）：在 (60,170) 右键时
    - 文件夹正常菜单：Open（中心 y≈189）、**Reload Folder from Disk（y≈215）**、Show in Finder（241）、
      分隔、Delete Folder（272）；x 取 170。
    - 缺失文件夹菜单：**Locate…（y≈189）**、分隔、Open（224）、分隔、Delete Folder（259）；无 Reload。
  - Locate 对话框（`DialogKind::LocateFolder`，应用内自绘，不是系统面板）：打开即聚焦路径输入框，
    `typekeys` 输入后 `↩`（keycode 36）提交、`⎋`(53) 取消。
- 脚本 `tools/folder-verify.sh`（**未实跑**，坐标/交互以真窗口截图为准，可能需微调）覆盖：
  - **F1 Reload Folder from Disk**：右键文件夹 → 菜单截图 → 点 Reload（增 `new.mp4`、删未使用的
    `b.mp4` 之后）→ 期望 `assets` 含 a/new/Drone c、不含 b；再点开文件夹截图。
  - **F2 缺失 + banner + Locate**：进入文件夹后把 B-roll 复制到 `moved/broll2` 并删除原目录 →
    `appctl hide/unhide` 触发窗口激活 `syncFolders` → 期望缺失 banner；保存 JSON 路径仍为旧路径 →
    返回顶层 → 缺失磁贴截图 → 右键菜单截图（含 Locate…/Open/Delete，无 Reload）→ 进入文件夹 →
    点 banner Locate → 对话框截图 → 输入小写路径 `/volumes/dataext/tmp/macos-parity12/moved/broll2`
    （APFS 大小写不敏感，避免 IME/Shift 大小写输入风险）→ `↩` → 期望 `folders[0].path` 变为新路径、
    资产路径随迁（`/moved/broll2/a.mp4` 等）、banner 消失（截图/JSON）。
  - **F2b 顶层缺失 + 右键菜单 Locate…**：缺失态开窗（打开工程时 `syncFolders`）→ 顶层缺失磁贴 →
    右键菜单 → 点 Locate… 行 → 对话框 → 输入 `.../moved/broll3` → `↩` → 期望重链成功。
  - **F3 激活同步**：运行中向文件夹加 `d.mp4`、删 `b.mp4`，`hide/unhide` 后期望 `assets` 加入 d、
    去掉 b、保留 a/c（同步到素材库；若打开文件夹截图可见列表变化）。
- 验证要点（来自代码）：`crates/editroom-app/src/library.rs:149` `folder_menu_items`（缺失顺序
  Locate…/Open/Delete；正常 Open/Reload/Show in Finder/Delete）；`content.rs:4664` `start_locate_folder_core`；
  `content.rs:4694` `reload_folder_core`；`content.rs:4708` `on_window_activated_core`（`observe_window_activation`
  → `backend.sync_folders()`，`content.rs:6640`）；`content.rs:3078` Locate 提交（`relocate_open_folder`）；
  `editroom-editor/src/folders.rs:964` `plan_locate`（要求目标存在且原路径缺失，资产按前缀迁移）。
- **未做**：上述任何真窗口步骤（F1/F2/F2b/F3 的点击、对话框输入、截图、JSON 断言）；激活同步的
  “切 tab 触发刷新” 分支未验。解锁后先跑 `tools/folder-verify.sh`（必要时先做单步探针校准坐标）。

## 4. 产物与复跑命令

```bash
T=/Volumes/DataExt/tmp/macos-parity12
# 工具（已编译到 $T/bin/winctl、$T/bin/appctl；如重编：）
swiftc -O docs/evidence/p2/macos-parity12/tools/winctl.swift -o "$T/bin/winctl"
swiftc -O docs/evidence/p2/macos-parity12/tools/appctl.swift -o "$T/bin/appctl"
# Wave 6 17 项（真窗口，解锁会话；需要可上屏、尽量无其他前台抢焦点）
cd docs/evidence/p2/macos-parity12/tools && ./w6-verify.sh    # 日志：../../logs/w6-verify.log
# 链接文件夹（未实跑）
./folder-verify.sh                                              # 日志：../../logs/folder-verify.log
```

锁屏下可离线复验的夹具/布局命令（已跑过，rc 0）：
`EDITROOM_SETTINGS_PATH=$T/fixture/parity12.settings.json $APP --size 1200x800 --import $T/fixture/B-roll --script init-folder.txt`
与 `--open runs/fx-missing.room --script fixture/folder-shot2.txt`（`assert folders.0.missing=true`）。

## 5. 截图 / 日志清单

- `shots/w6-partial-1022/`：`w6-00-initial`、`w6-01-track-keys`、`w6-02-gain-pill`、
  `w6-03-inspector-grade`、`w6-04-fade-drag`、`w6-05-gain-line`、
  `w6-06-marker-panel`、`w6-07-marker-drag`、`w6-08-before-vsplit`、`w6-09-after-vsplit`、
  `w6-10-before-hsplit`、`w6-11-after-hsplit`、`w6-12-after-hsplit-move`、`w6-13-add-video-track`、
  `w6-13b-add-audio-track`、`w6-14-export-open`、`w6-15-export-vertical`、`w6-16-export-crop-drag`、
  `w6-17-export-crop-after-move`（19 张，2400×1602，均 < 1 MB；sha256 见 `logs/shots-partial-1022.sha256`）
- `logs/w6-partial-1022.log`、`logs/lock.log`（锁屏时间线/复查记录）
- `tools/` 脚本（见上）与 `tools/pix.py`

## 6. 未验证 / 残余

- Wave 6 清单 #1 A1 M、#12 横向分隔条（期望按 29–30 容差）、#16 导出裁剪框拖动：需解锁后干净重跑
  （脚本已就绪）。
- issue 41 全部真窗口项（F1 Reload、F2 banner+Locate、F2b 右键菜单 Locate、F3 激活同步）未实跑；
  脚本坐标来自布局测量/代码公式，首次运行可能需要按截图微调；`typekeys` 路径输入在中文输入法下的
  行为未实测（已用全小写路径规避 Shift 大写；若输入被 IME 干扰需改用对话框字段点击/其他方式）。
- 全程是 `.cghidEventTap` 合成输入，没有真人手点；锁屏前的焦点争用（Feishu/tty7-app/desk-ui-rune）
  会丢事件，所有结果均标注了尝试轮次/证据文件。
- 纯证据/文档改动，无产品代码改动：未跑编译类门禁（fmt/clippy/test/evidence build/smoke），
  仅跑廉价检查（`cargo fmt --all -- --check`、`scripts/api-snapshot.sh --check`、
  `scripts/dup-ledger.py --check`）。
