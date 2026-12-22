# issue 38 / 41 — macOS 真窗口复验（Wave 6 交互 17 项 + 链接文件夹）

- 日期：2026-12-22（两个解锁窗口：10:08–10:23 首轮，10:23:41 锁屏；12:07 Owner 解锁后 12:08–12:12 最终轮）
- 分支：`team/macos-parity12`（基于 `main` `507fac0`；**无产品代码改动**）
- 机器 / 会话：Mac16,12 · macOS 27.2.1 · 主显示器 1470×956 pt（Retina 2x）· 窗口 1200×800 正常模式
  （`--open <room> --size 1200x800`，内容窗口 1200×801 at (135,95)）
- 二进制：`/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94/debug/editroom-app`
  （repo target 的 main 门禁构建，evidence 特性，mtime 2026-12-21 20:00；构建于 merge `99b29b1` 之后、
  docs-only 的 `main` 提交 `507fac0` 之前/同代码——与 `507fac0` 代码等价；sha256
  `0037b01c9b5010b36ee011751881837908e871a1991ecef328e6bd9b8c8a494d`）
- 最终结果：**Wave 6 17/17 项 PASS**（`logs/w6-verify.log`，18 条断言，全部 attempt 1）；
  **issue 41 全部 11 条断言 PASS**（`logs/folder-verify.log`）。未发现产品缺陷。
- 证据：本目录 `tools/`、`logs/`（`w6-verify.log`、`folder-verify.log`、`lock.log`、
  `shots.sha256`、`shots-partial-1022.sha256`、`w6-partial-1022.log`）、`shots/`（最终轮 40 张
  2400×1602 真窗口 `screencapture -l` PNG，单张 < 1 MB；`shots/w6-partial-1022/` 是首轮锁屏前快照）
- 夹具（`/Volumes/DataExt/tmp/macos-parity12/`，不入库）：`fixture/clip1.mp4`（320×180 30 fps 4 s）、
  `clip2.mp4`（2 s）、`tone.wav`（48 kHz 立体声 3 s）、`pristine.room`（clip1 fadeIn=1.0 +
  marker `Cue` @1.0 s）、`fixture/B-roll/`（`a.mp4`/`b.mp4`/`Drone/c.wav`）、`orig/B-roll/`（原始副本）、
  `folder-base.room`（链接文件夹 B-roll，含 bookmark+relativePath）、`folder-nobookmark.room`
  （去掉 bookmark/relativePath，缺失态确定）；设置文件隔离
  `EDITROOM_SETTINGS_PATH=fixture/parity12.settings.json`（`app.language=en`，文件式设置，非环境变量开关）

## 0. 会话锁屏时间线与运行窗口

| 时间 (+0800) | 状态 / 动作 |
| --- | --- |
| 10:08–10:23 | 首次解锁窗口：准备工具/夹具/坐标探针；10:15–10:23 同机其他前台应用（`Feishu` 22022、`tty7-app` 81905/81917、`desk-ui-rune` 74892）周期性抢焦点导致合成事件丢失；10:21:36–10:22:06 首轮归档（**13/17 有效通过 + #17 为旧脚本空断言**，见下；`logs/w6-partial-1022.log`） |
| 10:23:41 | `ioreg IOConsoleUsers` → `CGSSessionScreenIsLocked = true`；锁屏即停上屏操作（`logs/lock.log`、`logs/w6-partial-1022.log`、`shots/w6-partial-1022/`） |
| 12:07 | Owner 解锁（会话恢复解锁） |
| 12:08:00–12:09:30 | `tools/w6-verify.sh` 最终轮：**PASS=18 FAIL=0**，测前/测后 `lock=unlocked`（`logs/w6-verify.log`） |
| 12:11:05–12:12:11 | `tools/folder-verify.sh` 最终轮：**PASS=11 FAIL=0**，测前/测后 `lock=unlocked`（`logs/folder-verify.log`） |
| 12:12:30 | 收尾复查仍 `unlocked`，无残留 `editroom-app` 进程 |

### 首轮 13/17 有效通过（#17 空断言）与 3 项 FAIL 的根因

首轮 `logs/w6-partial-1022.log` 中 `PASS export crop drag ends on release => borders []` 是**旧脚本的空断言**
（`B1==B2` 都是检测失败的空列表时也打印 PASS），因此首轮有效通过是 **13/17** 而不是 14/17（#16 检测不到
白线、#17 为空断言）。当前 `w6-verify.sh` 已要求裁剪框白线至少 2 条、相对前帧位移 +40±1 且松手后列表与
松手前相同才判 PASS（最终轮 `[255 368] → [295 408] = [295 408]`）。

### 首轮 3 项 FAIL 的根因与修复（均为测试工具/环境，非产品缺陷）

1. **A1 M 首击丢失**：其他应用抢焦点后 AppleScript 置前只让应用 active，窗口成为 key 的**首个鼠标点击
   被 AppKit 吞掉**。**推断**（依据：首轮日志里 A1 M 丢失而同轮后续点击正常；探针脚本
   `tools/probe-focus3.sh` / `tools/probe-firstclick.sh` 可复跑复核该现象，其当场终端输出未归档）。
   `lib.sh` 增加 `wake()` 与动作前 `raise_app`；`w6-verify.sh` 分组共享新会话 + 重试（见 §1）。
2. **横向分隔条 −29.5 pt（请求 −30）**：Retina 合成指针坐标的 0.5 pt 舍入（首轮发丝线 440.0→410.5）；
   最终轮同一脚本实测片段顶 597→567（恰好 −30，发丝线 440→410），PASS。
3. **导出裁剪框拖动被锁屏截断**（首轮 10:22:05 只移了 +1.5 pt）：最终轮拖动 +40 白线 255/368 →
   295/408，松手后保持不变，PASS。

首轮另一个观察：`lib.sh:wait_window` 原取窗口列表首项，启动瞬时有 1202×803 过渡窗口导致坐标偏 1 px；
已改为只接受 1200×801 内容窗口。

## 1. 方法

- 输入：`.cghidEventTap` 合成鼠标（`tools/winctl.swift`，`hid`，显式清 flags；源自
  `docs/evidence/p2/macos-mouse11/tools/winctl.swift`），键盘 ⌘S/⎋/↩ 用 `postToPid`。
- `winctl.swift` 增加 `fastdrag`（约 0.2 s：按下→4 步移动→抬起）；每次点击/拖动后补发 `leftMouseUp`，
  避免焦点被抢时丢失 mouse-up 卡在拖动状态；点击/拖动前 `raise_app`（AppleScript `set frontmost` +
  校验前台 unix id）；开窗后 `wake` 点空白标题栏 (400,24) 消耗 AppKit 首次点击。
- 坐标：窗口点 1:1（截图 2400×1602 = 1200×801 pt ×2）；像素断言用 `tools/pix.py`（PIL 2×2 BOX 缩放：
  `vboundary` 媒体|预览分隔线列、`cliptop` V1 片段色带顶行、`cropborders` 导出裁剪框白线列、
  `pdiff` 检查器区域差、`ldiff` 媒体面板区域差）。
- 断言以 `⌘S` 落盘后的 `.room` JSON 为主（`qp`），颜色/裁剪框/面板出现等无 JSON 的用截图像素。
- `w6-verify.sh`：**分组共享新会话**（每组复制一份 `pristine.room` 开正常模式窗口：items 1–4 共用
  `w6h`、6–7 共用 `w6i`、11–13 共用 `w6s`、16–17 共用 `w6e`；5/8/9/10/14/15 各自独立会话），
  动作 → ⌘S → 断言；失败按 `for attempt` 循环重跑：1–4 在会话内对未满足项最多补点 5 轮，
  5/6–7/8/9/10/14/15 最多 3 次尝试（2 次重试），11–13/16–17 最多 2 次尝试（1 次重试），每次打印
  实际值；最终轮所有断言均 attempt 1。
- `folder-verify.sh`：每个场景重建 `B-roll`（`reset_broll` 从 `orig/B-roll` 拷贝）、独立 room 副本；
  `act_sync` = 先切前台到其他应用（`tty7-app`/`Feishu`）再 `raise_app` 把本窗口切回前台，触发
  `observe_window_activation` → `on_window_activated_core` → `backend.sync_folders()`；脚本现在记录
  所选 `other` 与前后 `front_id`。**推断**：首次 F3 用 `appctl hide/unhide` 未触发同步，是因为
  `NSRunningApplication.activate` 在本会话不会真正置前（`tools/probe-activate.sh` 可复跑复核，输出未
  归档）；改用焦点切换后 F3 通过（该通过本身由焦点切换产生）。Locate 对话框为应用内自绘
  路径输入（非系统文件面板），打开即聚焦字段，`typekeys`（postToPid US keycode）输入后 `↩`(36) 提交。

## 2. Part 1 — Wave 6 交互 17 项 macOS 真窗口结果（`logs/w6-verify.log`，全部 attempt 1）

坐标（1200×800 点）：时间线 x0=176、168 px/s；轨道头 M/S/眼/锁 A1 (51,684)、A2 S (75,739)、
V1 眼 (135,619)、V2 锁 (158,565)；增益药丸 (132,684)；检查器 Exposure 旋钮 (1045,378)、Shadows 色轮
(938,262)；淡入手柄 (344,602)；A1 增益线 (300,673)；标记旗标 (347,496)/名字标签 (362,497)；
分隔条 (252,300)/(600,440)；`+ Video` (40,524)、`+ Audio` (40,780)；Export 胶囊 (1150,24)、分辨率 `>`
(1050,329)、裁剪框中心 (311,306)。

| # | 操作 | 断言 | 实测 | 证据（`shots/`） | 结果 |
| --- | --- | --- | --- | --- | --- |
| 1 | 点 A1 轨道头 M | `audioTracks[0].muted == true` | true | `w6-01-track-keys.png` | PASS |
| 2 | 点 A2 轨道头 S | `audioTracks[1].solo == true` | true | 同上 | PASS |
| 3 | 点 V1 轨道头眼睛 | `videoTracks[0].hidden == true` | true | 同上 | PASS |
| 4 | 点 V2 轨道头锁 | `videoTracks[1].locked == true` | true | 同上 | PASS |
| 5 | A1 增益药丸拖 +20 px | `gainDB == 3.0` | 3.0 | `w6-02-gain-pill.png`（显示 3.0） | PASS |
| 6 | 选中 V1 clip0，拖 Exposure 滑块 +33 px | `0.2 < exposure < 2.0` 且非 0 | 0.9397590361445785（真实鼠标松手提交，P0-1 回归） | `w6-03-inspector-grade.png` | PASS |
| 7 | 拖 Shadows 色轮 (+12,−23) | `abs(shadows.y) > 0.2` | \|shadows.y\| = 0.774193525314331 | 同上 | PASS |
| 8 | V1 clip0 淡入手柄拖 +30 px（fadeIn 1.0） | `fadeIn == 35/30` | 1.1666666666666667（`snap_frame` 30 fps） | `w6-04-fade-drag.png` | PASS |
| 9 | A1 tone 增益线拖 +15 px 向下 | `abs(gainDB + 26.9) < 0.2` | −26.9 | `w6-05-gain-line.png` | PASS |
| 10a | 单击标尺标记 `Cue` 旗标 | 检查器区域与初始帧差 > 1.0（标记面板出现；**不断言 playhead seek**） | diff = 11.152（MARKER 面板、名称输入、6 色点、删除） | `w6-06-before.png` → `w6-06-marker-panel.png` | PASS |
| 10b | 按住标记名字标签拖到 2.0 s | `markers[0].time == 2.0` | 2.0 | `w6-07-marker-drag.png`（气泡 0:02） | PASS |
| 11 | 媒体\|预览竖向分隔条拖 +40 px | 分隔线列 +40 | 252 → 292 | `w6-08-before-vsplit.png`/`w6-09-after-vsplit.png` | PASS |
| 12 | 上区\|时间线横向分隔条拖 −30 px | V1 片段顶行 −30 | 597 → 567 | `w6-10-before-hsplit.png`/`w6-11-after-hsplit.png` | PASS |
| 13 | 松手后移动指针 | 片段顶行不变 | 567 = 567 | `w6-12-after-hsplit-move.png` | PASS |
| 14 | 点 `+ Video` 区 | `len(videoTracks) == 3` | 3 | `w6-13-add-video-track.png` | PASS |
| 15 | 点 `+ Audio` 区 | `len(audioTracks) == 3` | 3 | `w6-13b-add-audio-track.png` | PASS |
| 16 | 导出面板 Resolution→Vertical 9:16，拖裁剪框 +40 px | 白线列 255/368 → 295/408 | [255 368] → [295 408] | `w6-14-export-open.png`、`w6-15-export-vertical.png`、`w6-16-export-crop-drag.png` | PASS |
| 17 | 松手后移动指针 | 白线列与松手后相同 | [295 408] = [295 408] | `w6-17-export-crop-after-move.png` | PASS |

说明：10a 的断言只有检查器像素差 > 1.0（面板出现），没有断言 playhead 是否跳到标记时间；归档日志
`logs/w6-verify.log` 该行的历史文案是 `opens panel + seeks`，脚本与报告已改为只写 panel（未重跑）。

## 3. Part 2 — issue 41 链接文件夹真窗口结果（`logs/folder-verify.log`，11/11 PASS）

| 场景 | 操作（窗口点 + 磁盘动作） | 断言 / 实测 | 证据（`shots/`） | 结果 |
| --- | --- | --- | --- | --- |
| F1 | 打开 `folder-base.room`；磁盘加 `new.mp4`、删未使用的 `b.mp4`；右键文件夹磁贴 (60,170) → 菜单 → 点 Reload Folder from Disk (170,215) | 保存 JSON `assets` = `['a','c','new']`：新增 new、移除 b、保留 a 与 Drone/c；toast “Folder reloaded from disk” | `f1-00-initial.png`、`f1-01-menu.png`（Open/Reload Folder from Disk/Show in Finder/Delete Folder）、`f1-02-reloaded.png`、`f1-03-folder-open.png` | PASS ×3 |
| F2 | `folder-nobookmark.room`；进入 B-roll 文件夹 (60,170)；`cp -R B-roll moved/broll2` 并删除原目录；焦点切换触发窗口激活 sync | 媒体面板区域差 38.4 → 缺失 banner（`! "B-roll" can't be found [Locate…]`）与缺失/Offline 磁贴；JSON 路径仍为旧路径 | `f2-00-top.png`、`f2-01-inside.png`、`f2-02-missing-banner.png` | PASS ×2 |
| F2 续 | 返回顶层 (26,74) → 缺失磁贴；右键 (60,170) 看到 Locate…/Open/Delete Folder（无 Reload）；进入文件夹 → 点 banner `Locate…` (206,150) → 对话框输入 `/volumes/dataext/tmp/macos-parity12/moved/broll2` → `↩` | `folders[0].path` = `/volumes/dataext/.../moved/broll2`；资产路径随迁（`.../moved/broll2/{a.mp4,Drone/c.wav,b.mp4}`）；banner 消失、toast “Folder located at …/broll2”、资产 Online | `f2-03-top-missing.png`、`f2-04-menu-missing.png`、`f2-05-banner-again.png`、`f2-06-locate-dialog.png`、`f2-07-typed.png`、`f2-08-located.png` | PASS ×2 |
| F2b | 顶层即缺失（打开工程时 `syncFolders`）→ 右键缺失磁贴 (60,170) → 点 Locate… 行 (170,189) → 输入 `.../moved/broll3` → `↩` | `folders[0].path` = `/volumes/dataext/.../moved/broll3`（toast/磁贴恢复） | `f2b-00-top-missing.png`、`f2b-01-menu-missing.png`、`f2b-02-dialog.png`、`f2b-03-typed.png`、`f2b-04-located.png` | PASS |
| F3 | 运行中向 B-roll 加 `d.mp4`、删 `b.mp4`；切前台到其他应用再切回本窗口（窗口激活 → `syncFolders` 后台作业） | 保存 JSON `assets` = `['a','c','d']`：新增 d、移除 b、保留 a/c | `f3-00-initial.png`、`f3-01-synced.png` | PASS ×3 |

说明：
- Locate 路径输入使用全小写（`/volumes/dataext/...`，APFS 默认大小写不敏感；规避合成键入 Shift 大写
  与输入法风险）。对话框原样保存输入的路径字符串，功能正常（资产 Online、banner 消失、路径随迁）。
- `f2b-01-menu-missing.png` 底部出现一条 pre-existing 的离线缩略图警告 toast
  （`thumbnail of .../B-roll/b.mp4: media file not found`），不影响菜单/Locate。
- 断言收紧（评审后修改脚本，未重跑）：F1/F3 原为子串匹配，`folder-verify.sh` 已改为精确集合比较；
  归档日志 `logs/folder-verify.log` 打印了完整列表（F1 `['a', 'c', 'new']`、F3 `['a', 'c', 'd']`）且与
  期望一致。F2/F2b 资产路径也改为精确集合断言（期望 `.../moved/broll2/{Drone/c.wav,a.mp4,b.mp4}` 与
  `.../moved/broll3/...`）；归档轮 F2b 只断言了 `folders[0].path`（资产迁移以截图 `f2b-04-located.png`
  为准），未来轮次由脚本校验。`act_sync` 现在打印所选 `other` 与前后 `front_id`。
- 缺失后的离线状态、Locate 后的 relink 与资产路径迁移均与代码一致：
  `library.rs:149` `folder_menu_items`、`content.rs:4664/4694/4708`（start_locate/reload/activation sync）、
  `content.rs:3078` Locate 提交、`editroom-editor/src/folders.rs:964` `plan_locate`。

## 4. 缺陷与修复

**未发现可确认的产品缺陷**（无产品代码改动）。首轮 3 项 FAIL 与 F3 首次失败均定位为测试环境/工具原因
（AppKit 首次点击吞掉、Retina 0.5 pt 坐标舍入、锁屏截断事件、`NSRunningApplication.activate` 不置前），
已在 `tools/lib.sh`、`tools/winctl.swift`、`tools/w6-verify.sh`、`tools/folder-verify.sh` 修正并复跑通过。

## 5. 产物与复跑命令

```bash
T=/Volumes/DataExt/tmp/macos-parity12
swiftc -O docs/evidence/p2/macos-parity12/tools/winctl.swift -o "$T/bin/winctl"   # 已编译
swiftc -O docs/evidence/p2/macos-parity12/tools/appctl.swift -o "$T/bin/appctl"
cd docs/evidence/p2/macos-parity12/tools
./w6-verify.sh        # 日志 logs/w6-verify.log；截图 shots/w6-*.png；解锁会话、尽量无前台抢焦点
./folder-verify.sh    # 日志 logs/folder-verify.log；截图 shots/f1/f2/f2b/f3-*.png
```

夹具重建：`pristine.room`（`--import clip1/clip2/tone --append --script` 后 python 写 fadeIn=1.0 +
marker Cue@1.0s）、`folder-base.room`（`--import $T/fixture/B-roll --script` save）、
`folder-nobookmark.room`（去 bookmark/relativePath）、`orig/B-roll` 原始副本。

## 6. 截图 / 日志清单

- 最终轮 `shots/`（40 张，2400×1602，均 < 1 MB；sha256 见 `logs/shots.sha256`）：
  - Wave 6：`w6-00-initial`、`w6-01-track-keys`、`w6-02-gain-pill`、`w6-03-inspector-grade`、
    `w6-04-fade-drag`、`w6-05-gain-line`、`w6-06-before`、`w6-06-marker-panel`、`w6-07-marker-drag`、
    `w6-08-before-vsplit`、`w6-09-after-vsplit`、`w6-10-before-hsplit`、`w6-11-after-hsplit`、
    `w6-12-after-hsplit-move`、`w6-13-add-video-track`、`w6-13b-add-audio-track`、`w6-14-export-open`、
    `w6-15-export-vertical`、`w6-16-export-crop-drag`、`w6-17-export-crop-after-move`
  - 文件夹：`f1-00-initial`、`f1-01-menu`、`f1-02-reloaded`、`f1-03-folder-open`、`f2-00-top`、
    `f2-01-inside`、`f2-02-missing-banner`、`f2-03-top-missing`、`f2-04-menu-missing`、
    `f2-05-banner-again`、`f2-06-locate-dialog`、`f2-07-typed`、`f2-08-located`、`f2b-00-top-missing`、
    `f2b-01-menu-missing`、`f2b-02-dialog`、`f2b-03-typed`、`f2b-04-located`、`f3-00-initial`、`f3-01-synced`
- 首轮锁屏前归档：`shots/w6-partial-1022/`（19 张，sha 见 `logs/shots-partial-1022.sha256`）、
  `logs/w6-partial-1022.log`、`logs/lock.log`
- 工具：`tools/{lib.sh,winctl.swift,appctl.swift,pix.py,w6-verify.sh,folder-verify.sh,probe-*.sh}`
  （原 `diagnosis.sh` 复制自 mouse11、引用其 `probe-mouse.swift` 与截图，在本目录不可独立运行，已移除）

## 7. 未验证 / 残余

- 全程为 `.cghidEventTap` 合成输入（非真人手点）；真窗口会话期间同机其他应用抢焦点，脚本以
  `wake`/`raise_app`/逐项重试保证可复现，但极端抢焦点下仍可能丢事件需重跑。
- issue 41：real-window `Reload Folder from Disk` 只测了**增/删文件**（add `new.mp4` / delete `b.mp4`），
  未在真窗口测改名/移动（rename/move）分支（`adoptReplacements` 同名换格式等分支由
  `crates/editroom-editor/tests/folders.rs` 单测覆盖）；未单独测激活同步的「切 tab 触发文件夹状态刷新」
  分支（本轮测的是窗口激活 sync 与菜单 Reload/Locate）；未测 macOS bookmark 在文件夹整体移动（保留
  inode）后自动找回的路径（unit tests 覆盖；本轮缺失场景用去 bookmark 夹具保证确定性）；归档轮 F2b
  只断言了文件夹路径（资产迁移仅截图证据，脚本已补精确集合断言）；`Locate` 使用的是应用内自绘路径
  对话框（非系统文件面板），在中文输入法下 `typekeys` 输入大写路径未实测（用全小写路径验证）。
- 探针脚本（`probe-*.sh`）的当场终端输出未归档；报告中涉及它们的结论均标注为推断，可在解锁会话复跑。
- 纯证据/文档改动，无产品代码改动：未跑编译类门禁（build/clippy/test/evidence build/smoke）；
  已跑廉价检查 `cargo fmt --all -- --check`、`scripts/api-snapshot.sh --check`、
  `scripts/dup-ledger.py --check`（均 rc 0）。
