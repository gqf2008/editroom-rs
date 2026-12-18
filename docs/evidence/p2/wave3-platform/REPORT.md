# Wave 3 E — 平台与真上屏

## 续做记录（2026-12-18 21:35–23:10 CST，team/platform3e，基于 main 3d2bf04）

### 1. Linux 验证（colima VM + Ubuntu 24.04 容器）— 已跑通 build/clippy/fmt，测试 918/919

**环境**：colima 0.10.1（macOS Virtualization.framework，profile 4 vCPU / 6 GiB / 20 GiB root + 40 GiB 数据盘）；
VM 数据在**外盘** `/Volumes/DataExt/tmp/colima`（`COLIMA_HOME` 指定，9–10 GB）；容器 `editroom-linux`（Ubuntu 24.04.5
arm64，Rust 1.100.0，uid 501 = 宿主 uid）；源码与构建产物在**外盘** `/Volumes/DataExt/tmp/editroom-linux/vm/{src,target}`
（virtiofs 挂载，容器内同路径）；`PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig`。

**FFmpeg**
- 产品链接：**LGPL-only FFmpeg 8.1.4** 源码编译到 `/opt/ffmpeg`：
  `--disable-gpl --disable-nonfree --disable-version3 --enable-shared`（configure 原文见 `linux-colima.log`）；
  libavcodec 62.28.104 / libavformat 62.12.104 / libavutil 60.26.104 / libswscale 9.5.104 / libswresample 6.3.104；
  `ldd libavcodec.so.* libavformat.so.* | grep -ci x264|x265` = **0**。tarball sha256
  `8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac`（`/opt/ffmpeg/src/SHA256SUMS`）。
- 测试用 CLI（**不链接进产品**）：`/usr/local/bin/ffmpeg`(+`ffprobe`) → `/opt/ffmpeg-test/bin/*`，8.1.4，
  `--enable-gpl --enable-libx264 --enable-libx265 --enable-libopenh264 --enable-libvpx --enable-libopus`：
  `editroom-export` 的 `locate_ffmpeg()` 在 `/usr/local/bin` 找到它；导出 planner 只用其中的 `libopenh264`（代码拒绝
  x264/x265），libx264/libx265 只给测试片源生成器用（AGENTS.md §11）；`/usr/bin/ffmpeg`（apt 6.1.1 GPL）仍用于
  `gen-test-media.sh`（`FFMPEG_BIN=/usr/bin/ffmpeg`）。安装 Noto CJK 字体（`fonts-noto-cjk`）供 render 文本测试。

**一键脚本（本路新增）** `scripts/linux-colima.sh`：
```bash
COLIMA_HOME=/Volumes/DataExt/tmp/colima CARGO_JOBS=4 LINK_JOBS=1 \
  LOG_FILE=docs/evidence/p2/wave3-platform/linux-colima.log scripts/linux-colima.sh
```
启动/复用 colima → 复用/构建 base image（Ubuntu 24.04 + dev 库 + Rust 1.100.0）→ 构建 LGPL FFmpeg（若缺）与测试 CLI
→ rsync 源码到外盘 → 容器内逐门禁跑 `cargo fetch` / `fmt` / `build` / `test --no-fail-fast` / `clippy` /
`gen-test-media.sh --demo` / `xvfb-run -a scripts/smoke.sh`，每条门禁自己的退出码+耗时写入 `rc.txt` 与汇总
（`linux-colima.log`）。**退出码 0 仅当所有门禁 0**。

**最终门禁**（`linux-colima.log`；容器 UTC 15:06 = CST 23:06）：

| 门禁 | 退出码 | 耗时 | 说明 |
| --- | --- | --- | --- |
| `cargo fetch` | 0 | 1s | |
| `cargo fmt --all -- --check` | 0 | 0s | |
| `cargo build --workspace -j 1` | 0 | 142s | 全 workspace 编译+链接通过（含 GPUI Linux x11/wayland、cpal/ALSA、ffmpeg-next 对 FFmpeg 8.1.4） |
| `cargo test --workspace --no-fail-fast -j 1` | **101** | 114s | **918 passed, 1 failed**（见下） |
| `cargo clippy --workspace --all-targets -j 4 -- -D warnings` | 0 | 8s | 修复 3 处 Linux-only warning 后转绿 |
| `scripts/gen-test-media.sh --demo` | 0 | 0s | 素材由 apt GPL `ffmpeg` CLI 生成（测试数据） |
| `xvfb-run -a scripts/smoke.sh` | **4** | 133s | 窗口在 Xvfb 下打开并解码完成（`ready=true, decode failures=0`），但 GPUI 0.3.0 Linux 后端不实现 `Window::render_to_image`（见下） |

**唯一失败测试**：`editroom-mcp` `util::tests::paths_equal_is_case_sensitive_on_linux` —— 测试在
`CARGO_TARGET_DIR`（本环境是 virtiofs → 宿主 APFS，大小写不敏感）里建 `Clip.MP4` 再断言与 `clip.mp4` 不相等；在
Linux ext4 上该断言成立，在大小写不敏感挂载上失败。**该测试二进制以 `CARGO_TARGET_DIR=/tmp/mcp-ext4`（容器内 ext4）
重跑单测：1 passed（rc 0）** → 失败是挂载文件系统属性，不是 Linux 代码缺陷。其余 918 个测试（含 compose 导出、
声音导出、格式矩阵、MCP flow、tagger/transcript、contact sheet、render、editor、app CLI 等）全部通过。

**真实窗口证据（补充 smoke）**：`linux-xvfb-capture.log` + `linux-xvfb-demo.jpg`：在 Xvfb 1600×1000 下跑
`editroom-app --demo`，`xwininfo -root -tree` 见 `"editroom-rs" 1480x940+62+30`，`import -window root` 截得
1600×1000 非空白图（YAVG 62.35、YMAX 235、SATAVG 25.4；缩略图/时间线/预览/检查器齐全，见 jpg）。
结论：**GPUI Linux X11 窗口能开、能渲染**；`scripts/smoke.sh`（要求 `--capture` 读回一帧）在 Linux 上失败的根因是
GPUI 0.3.0 平台层没有实现 `render_to_image`（`gpui-0.3.0/src/platform.rs:1552` 默认 `bail!("render_to_image not
implemented for this platform")`，只有 macOS 平台与 test 平台实现），不是本仓库代码。Linux 的冒烟需要换用 X11 抓图路径
或等 GPUI 支持（**未实现**；本次只留下手工命令与证据）。

**失败与修复记录**（详细命令/输出在 `/Volumes/DataExt/tmp/editroom-linux/logs/`）：
1. `docker exec` 未加 `-i` → 远端 `bash -s` 读到空 stdin、空跑 exit 0；脚本已加 `-i`。
2. 6 GiB VM 上 `cargo build --workspace -j 4`（及 `-j 2`）链接被 `SIGKILL`：`ld terminated with signal 9 [Killed]`
   （同时链接 editroom-app 与 spike-b-audio 两个大二进制）→ 脚本新增 `LINK_JOBS`，build/test 用 `-j 1`（串行链接）
   通过；`clippy`/`smoke` 仍 `-j 4`。
3. Linux-only 编译警告导致 `clippy -D warnings` 判红：`crates/editroom-app/src/{main.rs:274, capture.rs:351,
   script.rs:481}` 闭包参数 `window` 只在 `#[cfg(target_os = "macos")]` 内使用 → 加
   `#[cfg(not(target_os = "macos"))] let _ = window;`；clippy 转绿。
4. 远端脚本从 stdin 读（`bash -s`），`cargo test` 的子进程继承了 stdin，吃掉后续 clippy/gen-media 两行（表现：rc.txt
   缺门禁）→ `run_gate` 对子命令加 `< /dev/null`。
5. 导出/格式矩阵测试先因「`/usr/bin/ffmpeg` 既无 h264_videotoolbox 也无 libopenh264」全部失败（46 failed），再因测试
   片源 `-c:v libx264` 失败 → 建 test-only CLI（libopenh264 → +libx264/libx265/libvpx/libopus）+ CJK 字体，最终
   只剩 1 个挂载属性失败。
6. **Linux 真 bug（已修）**：`crates/editroom-analysis/src/tags.rs` `kill_process_group()` 执行
   `kill -KILL -<pid>`；Ubuntu 24.04 的 procps-ng 4.0.4 把 `-<pid>` 当选项，结果 **SIGKILL 了自己的进程组**
   （`cargo test` / 容器 shell 被杀，`docker exec` 退 137；run8/run9 可复现两次，且用 `/usr/bin/kill -KILL -<session
   pgid>` 最小复现）→ 改为 `kill -KILL -- -<pid>`（macOS BSD kill 同样接受 `--`，本机 `kill -KILL -- -999999`
   rc=1；容器内 `--` 用法只杀目标组）。修复后 tagger 超时测试通过、全量测试不再中途被杀。这一条在 macOS 上被 BSD
   kill 的解析掩盖，是 Linux 验证才暴露的。

**未验证 / 限制**：`scripts/smoke.sh` 在 Linux 上因 GPUI 局限仍失败；未跑 `scripts/package-linux.sh`/AppImage；
未在 Xvfb 下跑 E2E 脚本；Wayland 未测；VM 里只链接一次（未跨命令行验证链接 OOM 的确切内存边界）；全量测试在
ext4 target 下未整体复跑（单测已用 ext4 验证）。

### 2. Windows 交叉检查（**未在 Windows 实机验证**）

详情与行号见 `windows-crosscheck.log`。要点：
- **GPUI Windows 后端**：`gpui_platform_windows 0.3.0` 默认特性 `gpui/default` + `d3d11`（D3D11 渲染器）、DirectWrite
  文本；`font-kit` 在 Windows 是 no-op；`x11`/`wayland` 只在 Linux；`evidence` 特性不用于 Windows release。
  Cargo.lock 已含 `gpui_platform_windows`/`gpui_renderer_d3d11`/`windows 0.62.2` 等，`cargo metadata --filter-platform
  x86_64-pc-windows-msvc` 解析成功（前一轮记录）。
- **本次 `cargo check --target x86_64-pc-windows-gnu`**（1.100.0 的 gnu/msvc target 已装，无新下载）：
  `editroom-project`、`editroom-audio`、`editroom-settings` 通过（exit 0，16.2s）；`editroom-app` 在
  `ffmpeg-sys-next 9.1.1` 构建脚本处失败（`FFmpeg not found`，宿主机无 Windows FFmpeg 头/导入库，pkg-config 不支持
  交叉编译）——环境限制，不是代码结论；其余依赖 editroom-media 的 crate 同理无法检查。
- **静态覆盖到的平台问题（未经验证，建议后续处理）**：
  1. `spikes/a-video-to-gpui/src/sysinfo.rs:43-50` 无条件用 `libc::rusage/getrusage/RUSAGE_SELF`（libc 0.2.191 的
     Windows 模块没有这些）→ `cargo build --workspace` 在 Windows 会在该 spike 编译失败（产品 crate 不用 rusage）。
  2. `crates/editroom-export/src/ffmpeg.rs:71-98` `locate_ffmpeg()`/`ffprobe_path()` 只找无 `.exe` 后缀的
     `ffmpeg`/`ffprobe` 与 Unix 路径，不查 PATH → Windows 上找不到 `ffmpeg.exe`；`package-windows.ps1` 也不拷贝
     `ffmpeg.exe/ffprobe.exe`（只复制 avcodec 等 DLL）。
  3. `editroom-app/src/cli.rs:173-190` 默认导出目录、`editroom-magic/src/history.rs:48-75` 历史文件、
     `editroom-mcp/src/util.rs:31-43` `~` 展开只看 `$HOME`（Windows 通常只有 `USERPROFILE`/`APPDATA`）。
  4. `editroom-analysis/src/tags.rs:1020-1034` 非 Unix 的 `kill_process_group` 为空操作（超时不会杀子进程）。
  5. 多个测试文件整文件 `#![cfg(unix)]`（analysis 的三个集成测试等）在 Windows 上变成空测试；`editroom-app` CLI
     测试片源用 `-c:v libx264`（无则跳过）。
  6. `scripts/package-windows.ps1` 从未在 Windows/PowerShell 上执行；缺 ffmpeg CLI、无 MSVC 运行库/依赖走查。

### 3. 真上屏：仍锁屏，未测（探测输出留档）

- 2026-12-18 21:36 +0800 探测：`ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - -` 含
  `CGSSessionScreenIsLocked: true`（`CGSSessionScreenLockedTime: 1797594697`）→ **locked**，`scripts/onscreen-capture.sh`
  在锁屏守卫处直接 exit 1，未运行（不伪造）。
- `screencapture -x /Volumes/DataExt/tmp/probe.png` 退出 0、**106,971 字节、2940×1912**，但 `ffmpeg signalstats`:
  `YMIN=YLOW=YAVG=YHIGH=YMAX=16, U/V=128, SATAVG=0` → **全黑**（锁屏时只有尺寸没有画面）；md5
  `754cfe8faf78df248b5079e92323965d`。记录：`onscreen-probe-locked.log` + `onscreen-probe-locked.jpg`。
- 可听输出设备虽存在（`system_profiler SPAudioDataType`：`MacBook Air扬声器` 默认输出 48000 Hz 2ch），但上屏
  present 帧率（Spike A `realtime`/`max`/`upload`）、Spike B `live` 与可听设备时钟音画同步都要求未锁屏，**未测**；
  `docs/evidence/p2/e2e/playback.*` 仍是 `silent:true` 墙钟口径，不能外推。
- 解锁后重跑：
  ```bash
  scripts/onscreen-capture.sh docs/evidence/p2/wave3-platform/screens
  spikes/a-video-to-gpui/run_all.sh          # realtime / max / upload
  spikes/b-audio-sync/run_all.sh             # live
  ```
  （同时需给运行进程授予「屏幕录制」权限——19:09 解锁时曾得到 1000×1000 占位图，见 `onscreen-capture-attempt.log`。）

### 4. 磁盘与清理（2026-12-18 23:10 CST）

- `COLIMA_HOME=/Volumes/DataExt/tmp/colima colima stop` 已执行（`The instance colima has shut down`，随后 `colima
  status` 报 not running）；VM 数据保留在外盘 `/Volumes/DataExt/tmp/colima`（**10G**，含磁盘/镜像/已装 FFmpeg 与
  cargo 目标缓存），下次 `colima start` 可直接复用。容器 `editroom-linux` 及其中 `/opt/ffmpeg`（产品链接的 LGPL-only
  库）、`/opt/ffmpeg-test`（测试 CLI）、`/usr/local/bin/ffmpeg` 都在 VM 磁盘里。
- 外盘占用：`/Volumes/DataExt/tmp/editroom-linux` **17G**（`vm/target` 16G + 源码 26M + logs 1.9M）；
  `/Volumes/DataExt/tmp/cargo-targets/platform3e-b377bf0b`（本路 Windows 交叉 check 的 target）818M；
  `/Volumes/DataExt/tmp/cargo-targets` 总量约 377G（其它历史任务，未动）。
- `df -h`（结束时）：内盘 `/` 26Gi 可用（会话开始 29Gi 可用；本任务所有编译/镜像/target 均在外盘，期间内盘变化来自
  其它会话与 harness；`/private/tmp/claude-501` 133M 为 harness 目录，未清）；外盘 `/Volumes/DataExt` 597Gi 可用。
- 已删除本次临时物：`/Volumes/DataExt/tmp/probe.png`、`probe.jpg`、`xvfb-root.jpg`（已把缩小的 JPEG 与日志复制进
  `docs/evidence/p2/wave3-platform/`）。`/Volumes/DataExt/tmp/editroom-linux/logs/` 保留原始 FFmpeg 构建日志、各次
  门禁日志（`run6..run11-*`、`ffmpeg*-build.log`、`windows-check-gnu-*.log`）供复核，均在外盘、不入库。

---

## 上一轮记录（2026-12-18 19:15 CST，team/platform-onscreen3，已并 main d7ced85）

## 当前状态（2026-12-18 19:15 CST）

- **真上屏截屏**：`scripts/onscreen-capture.sh` 已写（真实窗口、非 `--demo`、非离屏），在**已解锁**会话（`CGSSessionScreenIsLocked` 不存在）中实跑一次（`onscreen-capture-attempt.log`）：
  - 工程由真实媒体经 app CLI 建立并保存成功（`real-media.room`，4 素材）；
  - 01/02 截图得到 **1000×1000 占位图**（macOS Screen Recording 权限未授予该进程时的典型结果），03/04 窗口找不到（`screencapture -l` 报 `could not create image from window`）；
  - 结论：本会话未取得真实 editor 窗口上屏截图；需给终端/运行进程授予「屏幕录制」权限后在解锁会话重跑本脚本。**未验证**。
- **真上屏 present 帧率 / 可听设备时钟音画同步**：未做（同受截屏/上屏验证环境限制；`docs/evidence/p2/e2e/playback.*` 为 `silent:true` 墙钟口径）。
- **Linux（colima 一次性环境）**：WIP 阶段已用 `COLIMA_HOME=/Volumes/DataExt/tmp/colima` 启动并构建镜像（外盘 9.4G，单会话中已 `colima stop`）；容器内 FFmpeg 8.x LGPL 构建、workspace build/test/clippy、Xvfb smoke 均**未跑完**；`scripts/linux-verify.sh` 的 colima 模式待续。
- **Windows**：无真机，仅做交叉检查与 `scripts/package-windows.ps1` 草稿（见 `docs/PLATFORM.md`），**未在 Windows 实机验证**。
- **未完成**：Linux 全量构建/Xvfb smoke、真上屏截图/帧率/可听同步、Windows 实机（需 Owner 提供机器）。
