# Wave 3 E — 平台与真上屏

## 续做记录（2026-12-18 21:35–23:45 CST，team/platform3e；已 `git merge main` 到 8e4c5fb）

### 1. Linux 验证（colima VM + Ubuntu 24.04 容器）— build/两套 clippy 通过；合并 main 后测试 998/1000（run14），修复 render kerning 测试后 999/1000（推算，未重跑整轮）

**环境**：colima 0.10.1（macOS Virtualization.framework；profile **4 vCPU / 6 GiB / 20 GiB root + 40 GiB 数据盘**，
profile 缺失时脚本用 `colima start --cpu 4 --memory 6 --disk 40` 创建，已存在则复用）；VM 数据在**外盘**
`/Volumes/DataExt/tmp/colima`（`COLIMA_HOME` 指定，10 GB）；容器 `editroom-linux`（Ubuntu 24.04.5 arm64，Rust 1.100.0，
uid 501 = 宿主 uid；`colima stop/start` 后容器会停在 Exited，脚本会自动 `docker start`）；源码与构建产物在**外盘**
`/Volumes/DataExt/tmp/editroom-linux/vm/{src,target}`（virtiofs 挂载，容器内同路径）；
`PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig`。`COLIMA_HOME`/`LINUX_DIR` 由脚本守卫：拒绝 `..`、`pwd -P` 解析后必须严格
位于 `/Volumes/DataExt/` 之下（不能是根本身）。

**FFmpeg**
- 产品链接：**LGPL-only FFmpeg 8.1.4** 源码编译到 `/opt/ffmpeg`：
  `--disable-gpl --disable-nonfree --disable-version3 --enable-shared`（configure 原文见 `linux-colima.log`）；
  libavcodec 62.28.104 / libavformat 62.12.104 / libavutil 60.26.104 / libswscale 9.5.104 / libswresample 6.3.104；
  `ldd libavcodec.so.* libavformat.so.* | grep -ci x264|x265` = **0**。tarball `ffmpeg-8.1.4.tar.xz` 的 SHA-256 在脚本里
  硬编码为 `8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac`，下载后 `sha256sum -c -` 不符即失败
  （`/opt/ffmpeg/src/SHA256SUMS`）。**残余供应链风险**：`ubuntu:24.04` 基础镜像与 `sh.rustup.rs` 安装脚本未按摘要固定
  （生产构建应改用 digest 固定镜像与校验过的 rustup-init）。
- 测试用 CLI（**不链接进产品**）：`/usr/local/bin/ffmpeg`(+`ffprobe`) → `/opt/ffmpeg-test/bin/*`，8.1.4，
  `--enable-gpl --enable-libx264 --enable-libx265 --enable-libopenh264 --enable-libvpx --enable-libopus`：
  `editroom-export` 的 `locate_ffmpeg()` 在 `/usr/local/bin` 找到它；导出 planner 只用其中的 `libopenh264`（代码拒绝
  x264/x265），libx264/libx265 只给测试片源生成器用（AGENTS.md §11）；`/usr/bin/ffmpeg`（apt 6.1.1 GPL）仍用于
  `gen-test-media.sh`（`FFMPEG_BIN=/usr/bin/ffmpeg`）。容器内另有 `fonts-noto-cjk`（render 文本测试）、
  `python3-pil`（合并后 `analysis` 的 `clip_tagger` 测试跑 `scripts/analysis-clip-tagger.py` 需要 PIL）、
  `imagemagick`+`x11-utils`（`scripts/linux-xvfb-capture.sh` 用，按需安装）。

**一键脚本（本路新增）** `scripts/linux-colima.sh`：
```bash
COLIMA_HOME=/Volumes/DataExt/tmp/colima CARGO_JOBS=4 LINK_JOBS=1 \
  LOG_FILE=docs/evidence/p2/wave3-platform/linux-colima.log scripts/linux-colima.sh
scripts/linux-colima.sh --selftest      # 只验门禁裁决逻辑的负向夹具（无需 VM）
```
启动/复用 colima → 复用或启动容器（缺则建 base image：Ubuntu 24.04 + dev 库 + Rust 1.100.0）→ 构建 LGPL FFmpeg（若缺）
与测试 CLI → 安装 python3-pil（若缺）→ rsync 源码到外盘 → 容器内逐门禁跑
`cargo fetch` / `fmt` / `build` / `test --no-fail-fast` / `clippy` / `clippy-evidence` /
`gen-test-media.sh --demo` / `xvfb-run -a scripts/smoke.sh`，每条门禁自己的退出码+耗时写入 `rc.txt` 与汇总
（`linux-colima.log`）。
**裁决（P1-1 修复）**：不再只 grep `exit=[1-9]`。外层 `verify_gate_results` 独立断言期望门禁列表
（`cargo-fetch fmt build test clippy clippy-evidence gen-media smoke`，8 个）在 `rc.txt` 中**各有且仅有一行**、
rc 为数字且等于 0、无格式错误/未知行，且 `summary.txt` 以 `=== end ===` 结尾（远端提前退出或缺行即失败）；
`--selftest` 用 10 个夹具（good / 缺门禁 / 重复 / 非 0 / 空 rc / 无结束标记 / summary 为空 / 多余行 / rc 文件为空 /
文件缺失）验证该裁决——缺行等全部判红（本机 selftest 全 PASS，rc 0）。run14 实测：test/smoke 非 0 时脚本打印
`verify: gate test exit=101` / `verify: gate smoke exit=4` 并 `SCRIPT_RC=1`（不假绿）。

**最终门禁**（`linux-colima.log`；run14，容器 UTC 15:41 = CST 23:41，HEAD 含 merge main 8e4c5fb）：

| 门禁 | 退出码 | 耗时 | 说明 |
| --- | --- | --- | --- |
| `cargo fetch` | 0 | 1s | |
| `cargo fmt --all -- --check` | 0 | 1s | |
| `cargo build --workspace -j 1` | 0 | 142s | 全 workspace 编译+链接通过（含 GPUI Linux x11/wayland、cpal/ALSA、ffmpeg-next 对 FFmpeg 8.1.4） |
| `cargo test --workspace --no-fail-fast -j 1` | **101** | 112s | **998 passed, 2 failed**（run14；失败 2 随后已修，见下，未重跑整轮） |
| `cargo clippy --workspace --all-targets -j 4 -- -D warnings` | 0 | 6s | 修 main.rs 的 1 处 Linux-only warning 后转绿 |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 4 -- -D warnings` | 0 | 1s | 新增门禁；覆盖 evidence 特性代码（capture.rs/script.rs 的 warning 已修） |
| `scripts/gen-test-media.sh --demo` | 0 | 0s | 素材由 apt GPL `ffmpeg` CLI 生成（测试数据） |
| `xvfb-run -a scripts/smoke.sh` | **4** | 124s | 窗口在 Xvfb 下打开并解码完成（`ready=true, decode failures=0`），但 GPUI 0.3.0 Linux 后端不实现 `Window::render_to_image`（见下） |

**两个失败测试**（合并 main 8e4c5fb 后；修复前 run13 是 3 个——`clip_tagger` 缺 PIL 已通过容器内装 `python3-pil`
解决，现 3/3 通过）：
1. `editroom-mcp` `util::tests::paths_equal_is_case_sensitive_on_linux` —— scratch 目录跟随 `CARGO_TARGET_DIR`
   （本环境是 virtiofs → 宿主 APFS，大小写不敏感），在 ext4 上断言成立。**已按评审要求重跑并留日志**：
   `linux-colima-test-ext4.log`（HEAD `d45cf94`，容器内 `CARGO_TARGET_DIR=/tmp/mcp-ext4`，同一测试二进制，
   `util::tests::paths_equal_is_case_sensitive_on_linux --exact` → **1 passed, test_rc=0**）。挂载属性，不是 Linux 代码缺陷。
2. `editroom-render` `text::tests::latin_shaping_applies_kerning_and_fi_ligature`（main 的 B 路合并带入的测试）——
   **已修（跨平台测试口径修复）**：原测试的 `nominal` 用 ab_glyph `ScaleFont::h_advance`，其
   `h_scale_factor = scale / height_unscaled` 按字体行高缩放（DejaVu 2384/2048 = 1.164），而 `shape_line`（swash
   `.size(100)`）是 px/em，两种口径差 0.859×，导致 `nominal=117.53` 而 shaped=130.42（kerning 实际已生效：em 名义
   136.82，DejaVu AV kern -131/2048 em = -6.40）。现在 `nominal` 改为用同一 `shape_line`/同一字体分别对 `"A"`、`"V"`
   求 advance 之和，再与 `"AV"` 的 shaped 比较；`fi` ligature 断言保留。**验证**：host
   `cargo test -p editroom-render --lib -j 2 -- latin_shaping` → 1 passed；host `cargo test -p editroom-render --lib
   -j 2` → **156 passed, 0 failed**；容器内 Linux（DejaVu 字体）同样跑 `cargo test -p editroom-render --lib -j 2`
   → **156 passed, 0 failed**（`latin_shaping` 1 passed）；host `cargo clippy -p editroom-render --all-targets -j 2 --
   -D warnings` rc 0。整轮 8 门禁未重跑；据此推算合并后全量为 999/1000（唯一余项即上面第 1 个挂载属性）。
   其余测试（compose 导出、声音导出、格式矩阵、MCP flow、tagger/transcript、contact sheet、render、editor、app CLI
   等）在 run14 全部通过。

**真实窗口证据（补充 smoke）**：`scripts/linux-xvfb-capture.sh`（新增，可复跑）：容器内 Xvfb 1600×1000 跑
`editroom-app --demo` → `xwininfo -root -tree` 等到 `"editroom-rs" 1480x940+62+30` → `import -window root` →
要求 `signalstats YMAX >= 32`。最新一次（HEAD `d45cf94`，`linux-xvfb-capture.log`）
`window_found=1`、1600×1000 176,843 字节、`YMAX=235 YAVG=62.23` → **NON-BLANK**，1600px JPEG 为 `linux-xvfb-demo.jpg`。
结论：**GPUI Linux X11 窗口能开、能渲染**；`scripts/smoke.sh`（要求 `--capture` 读回一帧）在 Linux 上失败的根因是
GPUI 0.3.0 平台层没有实现 `render_to_image`（`gpui-0.3.0/src/platform.rs:1552` 默认 `bail!("render_to_image not
implemented for this platform")`，只有 macOS 平台与 test 平台实现），不是本仓库代码。
重跑：`COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-xvfb-capture.sh docs/evidence/p2/wave3-platform`
（需先用 `scripts/linux-colima.sh` 起过 VM/容器并编译过 `editroom-app`；脚本按需在容器内装 imagemagick/x11-utils）。

**失败与修复记录**（详细命令/输出在 `/Volumes/DataExt/tmp/editroom-linux/logs/`）：
1. `docker exec` 未加 `-i` → 远端 `bash -s` 读到空 stdin、空跑 exit 0；脚本已加 `-i`。
2. 6 GiB VM 上 `cargo build --workspace -j 4`（及 `-j 2`）链接被 `SIGKILL`：`ld terminated with signal 9 [Killed]`
   （同时链接 editroom-app 与 spike-b-audio 两个大二进制）→ 脚本新增 `LINK_JOBS`，build/test 用 `-j 1`（串行链接）
   通过；`clippy`/`clippy-evidence`/`smoke` 仍 `-j 4`。
3. Linux-only 编译警告导致 `clippy -D warnings` 判红（**评审更正**）：非 evidence 构建只有 **1 处** —
   `crates/editroom-app/src/main.rs:274`（闭包参数 `window` 只在 `#[cfg(target_os = "macos")]` 内使用）；另 **2 处**
   是 evidence 特性代码的静态发现并修复（`capture.rs:351`、`script.rs:481`，两处均在 `#[cfg(feature = "evidence")]`
   代码块内，由新增的 `clippy-evidence` 门禁覆盖）。三处均加 `#[cfg(not(target_os = "macos"))] let _ = window;`。
4. 远端脚本从 stdin 读（`bash -s`），`cargo test` 的子进程继承了 stdin，吃掉后续 clippy/gen-media 两行（表现：rc.txt
   缺门禁）→ `run_gate` 对子命令加 `< /dev/null`。
5. 导出/格式矩阵测试先因「`/usr/bin/ffmpeg` 既无 h264_videotoolbox 也无 libopenh264」全部失败（46 failed），再因测试
   片源 `-c:v libx264` 失败 → 建 test-only CLI（libopenh264 → +libx264/libx265/libvpx/libopus）+ CJK 字体。
6. **Linux 真 bug（已修，P2-5）**：`crates/editroom-analysis/src/tags.rs` `kill_process_group()` 执行
   `kill -KILL -<pid>`；Ubuntu 24.04 的 procps-ng 4.0.4 把 `-<pid>` 当选项，结果 **SIGKILL 了自己的进程组**
   （`cargo test` / 容器 shell 被杀，`docker exec` 退 137；run8/run9 可复现两次，且用 `/usr/bin/kill -KILL -<session
   pgid>` 最小复现）→ 现在由纯函数 `kill_process_group_args(pid)` 生成 `["kill","-KILL","--","-<pid>"]`，
   `kill_process_group()` 用它 spawn，单测
   `kill_process_group_argv_ends_options_before_the_group_id` 断言该 argv（`cargo test -p editroom-analysis` 通过）；
   stale 注释同步更新。macOS BSD kill 同样接受 `--`（`/bin/kill -KILL -- -999999` rc=1 验证）。这一条在 macOS 上
   被 BSD kill 的解析掩盖，是 Linux 验证才暴露的。
7. `colima stop` → `colima start` 后容器仍在但 Exited，`docker inspect` 成功 `docker exec` 失败 → 脚本检测
   `.State.Running` 并 `docker start`；另在 profile 缺失时按最低配置 `--cpu 4 --memory 6 --disk 40` 创建。
8. 合并 main 后新测试 `clip_tagger` 报 `No module named 'PIL'` → 脚本/容器装 `python3-pil`（现 `clip_tagger` 3/3 通过）。
9. 门禁裁决假绿隐患（P1-1）：见上「裁决」——已改为独立断言 8 门禁各一行 + 结束标记 + `--selftest` 负向夹具。
10. 合并 main 后 `editroom-render` 的 `latin_shaping_applies_kerning_and_fi_ligature` 在 Linux 失败（测试把 ab_glyph
    行高口径的 `h_advance` 与 swash px/em 的 shaped advance 相比）→ 改为同 shaper 同字体比较 `"A"+"V"` 与 `"AV"`
    （保留 ligature 断言）；host 与 Linux 容器 `editroom-render --lib` 均 156 passed。

**前检索 / 复用结论（P2-8）**：
- 候选 `scripts/linux-verify.sh`（ssh 到 tap-gpu-01 的既有 Linux 验证脚本，含 `run_gate`/`rc.txt`/summary 的结构）：
  **复用其结构约定**（门禁名、`rc.txt` 制表符列、summary 与 `LOG_FILE` 契约、退出码由命令自身捕获），**不复用其
  实现**：传输层不同（ssh+rsync 远程主机 vs colima VM+容器+外盘挂载），且它没有 Docker/FFmpeg 构建、外盘目录守卫、
  并行链接限制、clippy-evidence 门禁；把它参数化成双后端需要大改一个已交付脚本，风险高于收益，故另起
  `scripts/linux-colima.sh`；两者都只有约 15 行门禁循环，若将来出现第三个 Linux 目标再抽共享
  `scripts/lib/`（目前无该共享门禁库；`scripts/lib/target-dir.sh` 仅用于宿主 cargo target 选择，容器内显式
  `CARGO_TARGET_DIR` 无需它）。
- `scripts/gen-test-media.sh`、`scripts/smoke.sh`：**原样复用**作为门禁命令（未改动）。
- `scripts/linux-xvfb-capture.sh`（新增）与 `smoke.sh` 分工：smoke 的读回帧路径只存在于 macOS GPUI；Linux 抓图走 X11
  `import`，故单独成脚本，避免在 smoke.sh 里按平台分叉。
- 代码侧：`kill_process_group` 改为同文件纯函数 + 单测，未引入近似重复实现；`libc::kill` 未采用（避免新增依赖面）。

**未验证 / 限制**：`scripts/smoke.sh` 在 Linux 上因 GPUI 局限仍失败；未跑 `scripts/package-linux.sh`/AppImage；
未在 Xvfb 下跑 E2E 脚本；Wayland 未测；全量测试在 ext4 target 下未整体复跑（单测已用 ext4 验证）；render kerning
测试修复后未重跑整轮 8 门禁（只重跑了 `editroom-render --lib` 在 host 与 Linux 容器，均为 156 passed）。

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
  在锁屏守卫处直接 exit 1，未运行（不伪造）。`onscreen-probe-locked.log` 只保留
  `CGSSessionScreenIsLocked`/`CGSSessionScreenLockedTime` 两项，其余会话字段（用户名/会话 UUID 等）已脱敏。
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
  （**2026-12-19 更正**：见下方更新块与 `docs/evidence/p2/wave3-onscreen/REPORT.md` §0/§1——1000×1000 不是权限占位图；
  测量时默认输出是 ToDesk Virtual Audio。）

> **2026-12-19 更新（`team/onscreen4`）**：解锁会话已跑完，证据在 `docs/evidence/p2/wave3-onscreen/REPORT.md`。
> 6 张真实 editor 窗口 PNG（2940×1846，`shots/`）；Spike A `realtime` 30.0 fps（1080p/4K）、`max` 1080p 60.0 / 4K 58.4–58.5 fps、
> `upload` 60.0 fps；Spike B `live` 60 Hz：mean +4.02 ms（含 4.17 ms 设计 lead）、p95 4.14 / max 9.39 ms / drift −0.12 ms。
> 两处更正/修复：① 19:09 的 1000×1000 / 21,435 B 不是权限占位图，而是 GPUI 的 500×500 pt 辅助窗口截图（1470×33 辅助窗口
> 则是 15,164 B 2940×66）；`scripts/onscreen-capture.sh` 的 `window_info` 已改为取 onscreen 且面积最大的 layer-0 窗口，
> 04 magic 提示改 `0:05 Intro` 避开已有的 `2:Intro` 标记。② 测量时系统默认输出设备是 ToDesk Virtual Audio（非内置扬声器），
> `live` 在该虚拟设备的 cpal 输出时钟上测得；可听内置扬声器路径与绝对延迟物理校准（§9 U2 / issue 3）仍未做。

### 4. 磁盘与清理（2026-12-18 23:43 CST）

- `COLIMA_HOME=/Volumes/DataExt/tmp/colima colima stop` 已执行（`The instance colima has shut down`）；VM 数据保留在
  外盘 `/Volumes/DataExt/tmp/colima`（**10G**，含磁盘/镜像/已装 FFmpeg 与 cargo 目标缓存），下次 `colima start`
  可直接复用（脚本会自动 `docker start` 容器）。容器及其中 `/opt/ffmpeg`（产品链接的 LGPL-only 库）、
  `/opt/ffmpeg-test`（测试 CLI）、`/usr/local/bin/ffmpeg` 都在 VM 磁盘里。
- 外盘占用：`/Volumes/DataExt/tmp/editroom-linux` **22G**（`vm/target` 约 21G + logs 数 MB）；
  `/Volumes/DataExt/tmp/cargo-targets/platform3e-b377bf0b`（本路 Windows 交叉 check 的 target）818M；
  `/Volumes/DataExt/tmp/cargo-targets` 总量约 377G（其它历史任务，未动）。
- `df -h`（结束时）：内盘 `/` 26Gi 可用；外盘 `/Volumes/DataExt` 587Gi 可用。本任务所有编译/镜像/target 均在外盘；
  本路宿主验证复用了共享外盘 target `/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94`（host 上
  `cargo test -p editroom-analysis`、`cargo clippy -p editroom-analysis`、`cargo clippy -p editroom-app [--features
  evidence]` 均 rc 0）。
- 已删除临时物：`/Volumes/DataExt/tmp/probe.png`、`probe.jpg`、`xvfb-root.jpg`。`/Volumes/DataExt/tmp/editroom-linux/logs/`
  保留原始 FFmpeg 构建日志、各次门禁日志与宿主检查日志（`run*-*`、`ffmpeg*-build.log`、
  `windows-check-gnu-*.log`、`host-*-cli*py.log`），均在外盘、不入库。

---

## 上一轮记录（2026-12-18 19:15 CST，team/platform-onscreen3，已并 main d7ced85）

## 当前状态（2026-12-18 19:15 CST）

- **真上屏截屏**：`scripts/onscreen-capture.sh` 已写（真实窗口、非 `--demo`、非离屏），在**已解锁**会话（`CGSSessionScreenIsLocked` 不存在）中实跑一次（`onscreen-capture-attempt.log`）：
  - 工程由真实媒体经 app CLI 建立并保存成功（`real-media.room`，4 素材）；
  - 01/02 截图得到 **1000×1000 占位图**（macOS Screen Recording 权限未授予该进程时的典型结果），03/04 窗口找不到（`screencapture -l` 报 `could not create image from window`）；
    （**2026-12-19 更正**：1000×1000 / 21,435 B 是 GPUI 500×500 pt 辅助窗口的真截图，不是权限占位图；见 `docs/evidence/p2/wave3-onscreen/REPORT.md` §0/§1。）
  - 结论：本会话未取得真实 editor 窗口上屏截图；需给终端/运行进程授予「屏幕录制」权限后在解锁会话重跑本脚本。**未验证**。
- **真上屏 present 帧率 / 可听设备时钟音画同步**：未做（同受截屏/上屏验证环境限制；`docs/evidence/p2/e2e/playback.*` 为 `silent:true` 墙钟口径）。
- **Linux（colima 一次性环境）**：WIP 阶段已用 `COLIMA_HOME=/Volumes/DataExt/tmp/colima` 启动并构建镜像（外盘 9.4G，单会话中已 `colima stop`）；容器内 FFmpeg 8.x LGPL 构建、workspace build/test/clippy、Xvfb smoke 均**未跑完**；`scripts/linux-verify.sh` 的 colima 模式待续。
- **Windows**：无真机，仅做交叉检查与 `scripts/package-windows.ps1` 草稿（见 `docs/PLATFORM.md`），**未在 Windows 实机验证**。
- **未完成**：Linux 全量构建/Xvfb smoke、真上屏截图/帧率/可听同步、Windows 实机（需 Owner 提供机器）。
