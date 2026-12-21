# issue 38 — Wave 6/7 界面交互的真窗口真实输入验证（Linux Xvfb + xdotool/XTEST）

- 日期：2026-12-21
- 验证对象：干净 `main` `ec2dc44275b1bc1b221cbd935420371441e048ac`（Wave 6 + issue 34–37 全部合并后）
- 证据：本目录 `verify.sh`（容器内驱动的交互与断言）、`prep.sh`（生成测试片源/工程与 pristine 夹具）、`verify.log`（脚本运行中的断言记录）、`verify-run.log`（容器内构建 + prep + verify 的完整输出）、`shots/*.png`（1600×1000 X11 根窗口 `import` 截图）
- 结果：**17 / 17 项断言 PASS**

## 1. 为什么用 Linux X11 真输入而不是 macOS 合成鼠标

本轮要验证的是 **GPUI 真实事件派发路径**（`rendered_frame.hit_test` → 元素 listener 的 capture/bubble 顺序 → 应用层的 mouse-down/move/up 状态机）以及 Wave 6/7 新接线的控件，而不是 `--script` 模式（脚本直调 core 函数，会绕过 hit-test 与派发——Wave 6 的 P0 就是这样漏过 E2E 的）。macOS 上本机处于 ToDesk 远控会话中，`ToDesk_Session` 在 session 事件 tap 点装了 defaultTap（`docs/evidence/p2/wave4-wincontrols/unlock-verify/input-diagnosis.txt`），本轮再次实测三种合成注入都到不了 GPUI 窗口：

- `CGEvent.postToPid`（左键 down/up ± `mouseEventWindowUnderMousePointer` 字段，投递进程内事件队列）→ 窗口不响应（点击播放/设置胶囊/原生最小化按钮均无变化或仅失活）；
- `CGEvent.post(tap: .cgAnnotatedSessionEventTap)`（含带 window id 字段）→ 无响应；
- `CGEvent.post(tap: .cghidEventTap)` → 被 ToDesk tap 丢弃。

不终止 Owner 的远控会话（会断开远控），因此改用仓库已有的 colima Linux 容器 + Xvfb：在真实 X11 窗口里用 `xdotool` 的 XTEST 合成指针事件（X server 视为真实输入），驱动**同一份 `editroom-app` 二进制**（Linux 构建为 `cargo build -p editroom-app --features evidence`，源码由 `main` rsync）。GPUI 的命中测试、捕获/冒泡派发、以及应用层所有 `on_mouse_*`/`on_click` 处理器都是跨平台同一份代码；本验证覆盖的是这层。macOS 原生窗口层（NSView/AppKit 事件转换）的人工复验仍记录为待办（与 issue 32 同因）。

## 2. 环境与复现

- 宿主：macOS（arm64）上的 colima VM（4 CPU / 6 GiB），Ubuntu 24.04 容器 `editroom-linux`，Xvfb `:99` 1600×1000×24（无 GPU，llvmpipe），应用窗口 `--size 1480x940`（`xwininfo`：1480x940+62+30）。
- 依赖：容器内 `/usr/local/bin/ffmpeg`（仅测试片源生成）、`xdotool`（XTEST）、`x11-utils`（xwininfo）、`imagemagick`（import）、`python3-pil`。
- 源码同步与构建（宿主执行）：
  ```bash
  export COLIMA_HOME=/Volumes/DataExt/tmp/colima DOCKER_HOST=unix:///Volumes/DataExt/tmp/colima/default/docker.sock
  LINUX_DIR=/Volumes/DataExt/tmp/editroom-linux
  docker start editroom-linux
  rsync -a --delete --exclude '.git' --exclude 'target' --exclude '.media' --exclude '.worktrees' ./ "$LINUX_DIR/vm/src/"
  docker exec -i -e CARGO_TARGET_DIR=$LINUX_DIR/vm/target -e CARGO_BUILD_JOBS=3 \
    -e PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig -e HOME=/home/builder \
    -e PATH=/home/builder/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    editroom-linux bash -c "cd $LINUX_DIR/vm/src && cargo build -p editroom-app --features evidence -j 3"
  # 首次需要 xdotool：
  docker exec -u root editroom-linux bash -c 'apt-get install -y --no-install-recommends xdotool'
  ```
- 夹具与交互（容器内）：`prep.sh` 用 ffmpeg 生成 `clip1.mp4`（320×180 30 fps 4 s）、`clip2.mp4`（2 s）、`tone.wav`（48 kHz 立体声 3 s），用 `editroom-app --import … --append --script` 保存 `base.room`，再写出 `pristine.room`（clip1 加 `fadeIn=1.0`、marker `Cue` @1.0 s）。`verify.sh` 在 Xvfb `:99` 上分三个会话启动交互窗口（非 `--script`），用 `xdotool mousemove / mousedown / mouseup / click / key ctrl+s` 操作，按 `Ctrl+S` 落盘后读回 `verify.room` JSON 断言；截图用 `import -window root`。
  ```bash
  docker exec editroom-linux bash /Volumes/DataExt/tmp/editroom-linux/vm/verify/prep.sh
  docker exec editroom-linux bash /Volumes/DataExt/tmp/editroom-linux/vm/verify/verify.sh
  ```
- 注意：`--script` 模式下真实指针被忽略（`script_mode` 守卫），所以交互会话全部以 `--open verify.room` 正常模式启动；保存用 `Ctrl+S`（Linux 上 GPUI 把 `cmd` 绑定映射为 Ctrl）。

## 3. 逐项结果（17/17 PASS，摘自 `verify.log`）

| # | 操作（真实 X11 指针/键盘） | 断言（保存后的 `verify.room` JSON / 像素测量） |
| --- | --- | --- |
| 1 | 点击 A1 轨道头 `M` | `audioTracks[0].muted == true` |
| 2 | 点击 A2 轨道头 `S` | `audioTracks[1].solo == true` |
| 3 | 点击 V1 轨道头眼睛 | `videoTracks[0].hidden == true` |
| 4 | 点击 V2 轨道头锁 | `videoTracks[1].locked == true` |
| 5 | 在 A1 增益药丸上按住水平拖 +20 px | `audioTracks[0].gainDB == 3.0`（0.15 dB/pt，松手一次提交） |
| 6 | 选中 V1 clip0，拖检查器 Exposure 滑块（+33 px） | `clips[0].grade.exposure = 0.94`（P0-1 修复：真实鼠标松手提交） |
| 7 | 拖 Shadows 色轮旋钮 | `clips[0].grade.shadows = {x: 0.517, y: -0.742}` |
| 8 | 拖 V1 clip0 淡入手柄 +30 px | `clips[0].fadeIn = 1.1333`（`snap_frame` 30 fps：34/30） |
| 9 | 拖 A1 tone 片段增益线向下 15 px | `clips[2].gainDB = -26.9` |
| 10 | 单击标尺标记 `Cue`（开面板）后按住名字标签拖到 2.0 s | `markers[0].time = 2.0`（单击截图见 `shots/06-marker-panel.png`：MARKER 面板、名称输入、6 色点、删除、列表） |
| 11 | 拖媒体\|预览分隔条 +40 px | 库/预览边界像素列 314 → 354（`08/09` 截图测量） |
| 12 | 拖上区\|时间线分隔条 −30 px | V1 片段色带顶 766 → 736（`10/11`） |
| 13 | 松手后移动指针（不按键） | 片段顶仍 736（无粘滞拖动，`12`） |
| 14 | 点击 `+ Video` 区 | `videoTracks` 2 → 3 |
| 15 | 点击 `+ Audio` 区 | `audioTracks` 2 → 3 |
| 16 | 导出面板切 Resolution = Vertical 9:16 后拖裁剪框 +40 px | 裁剪框白色竖线 457/570 → 497/610（`15/16` 截图测量；issue 7 回归） |
| 17 | 松手后移动指针 | 裁剪框仍在 497/610（`17`，拖动结束不粘滞） |

说明：
- 第 10 项：播放头落在标记上时点击距播放头 ≤6 px 的旗标会抓播放头（原版 `TimelineCanvas.swift:547-551` 同规则：近播放头取播放头，标记可由其名字点选/拖动），所以拖动从标记名字标签（x=470）起手。
- 第 14/15 项分别在新会话中执行：加一条视频轨后 `+ Audio` 区被挤出可见高度（与原版垂直滚动布局一致），避免坐标漂移。
- 本机最终构建的轨道头列已按 `YLayout` 对齐（issue 35 的 P1 修复），坐标以 00-initial 截图像素测量为准（V2 y=733、V1 y=788、A1 y=852、A2 y=907、+Video y=694、+Audio y=949）。

## 4. 未覆盖 / 残余

- **macOS 原生窗口层**：本轮为 Linux X11 后端 + XTEST 真实输入；macOS AppKit/NSView 的窗口事件路径未用真实鼠标复验（ToDesk 阻塞，只能人工在解锁且无远控会话的会话里点验）。
- **字幕 UI 的鼠标交互**不在 issue 38 清单内（由 issue 35 的离屏 `scripts/e2e-captions-ui.sh` + core 测试覆盖；真窗口鼠标同样受 ToDesk 限制）。
- 无 GPU/llvmpipe、Xvfb 无窗口管理器；窗口未最小化/遮挡，不涉及 macOS display link 行为。
- 测试片源为 320×180/30 fps 小素材，只验证交互与数据落盘，不评估渲染性能。
