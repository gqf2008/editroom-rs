# PLATFORM — 跨平台构建、验证与打包

本文记录 editroom-rs 在 macOS / Linux / Windows 上的**实际验证状态**与打包方式。
口径：只有命令真的跑过并留下退出码的才写「已验证」；只做了依赖解析或源码核对的写「仅配置检查」；
其余写「未验证」。证据在 [`docs/evidence/p2/platform/`](evidence/p2/platform/)。

## 0. 状态矩阵

| 平台 | 构建 | 测试 | clippy / fmt | 开窗 / 冒烟 | 打包 | 结论 |
| --- | --- | --- | --- | --- | --- | --- |
| **macOS**（Apple M4，Darwin 27.2.0，Rust 1.100.0，FFmpeg 8.1） | ✅ 已验证 | ✅ 已验证 | ✅ 已验证 | ✅ `scripts/smoke.sh` 离屏渲染（P1 + P2 重跑） | ✅ 自包含 LGPL FFmpeg 8.1.4 app/DMG；Developer ID hardened runtime；**已公证 + staple**（`notarize16`，app 与签名 DMG 均 `source=Notarized Developer ID`） | 基线平台 |
| **Linux**（colima VM + Ubuntu 24.04 arm64 容器，glibc 2.39，Rust 1.100.0，自建 FFmpeg 8.1.4 LGPL，2026-12-22 `linux-polish16` AppImage + 随包库许可全文 / `release-linux15` 复核修订） | ✅ 已验证（`ldd` 无缺失、无 GPL 库；release 构建通过；暂存副本 `strip --strip-debug`） | ⚠ 上次全量 Linux 容器门禁 **1034 passed / 0 failed**（2026-12-19；本轮未重跑全量 Linux 测试；macOS 1493 passed / 0 failed） | ✅ fmt / clippy / clippy-evidence（同上历史轮；本轮 macOS 10 项全 0） | ✅ `scripts/smoke.sh` X11 抓新窗口（YMAX=235）；Wayland headless cage 截图非空白；weston 无 `wl_seat` | ✅ `package-linux.sh`：**34,293,163 B** tar.gz（sha256 `a6f10bd0…97acac`）与 **34,775,424 B** AppImage（sha256 `c7d9ce0c…a1fa0ee`，固定 SHA-256 appimagetool，ELF 校验）；23 库含 OpenH264；9 个许可/来源文件 + `third-party/` 15 个 Ubuntu 包 copyright 全文与 `INDEX.txt`（23 行 = 15 包 + 7 个 FFmpeg 源码构建库，无缺口，fail-closed）；CLI `$ORIGIN/../lib` 与库 `$ORIGIN` RUNPATH；干净无 FFmpeg Ubuntu 中直接 CLI、AppRun 导出、强制 libopenh264 重编码全过；AppImage 在干净无网络容器 `--appimage-extract-and-run`/`APPIMAGE_EXTRACT_AND_RUN=1` 导出 exit 0、stdout 0（FUSE 直接运行未验证） | 见 §3.2，证据 `docs/evidence/p2/linux-polish16/`、历史 `docs/evidence/p2/release-linux15/`、`wave4-platform/` |
| **Linux**（Ubuntu 22.04 真机，Rust 1.100.0，FFmpeg CLI 4.4.2） | ❌ 缺系统开发库（`ffmpeg-sys-next` 找不到 `libavutil.pc`） | ❌ 同构建；`editroom-project` 58 个测试 ✅ | fmt ✅；clippy ❌（`alsa-sys` 找不到 `alsa.pc`） | ❌ 构建失败，未到 Xvfb | ⚠ 脚本在 172 上跑到 `cargo build` 失败（exit 101），未产出 AppDir | 环境阻塞，见 §1 |
| **Windows**（`x86_64-pc-windows-msvc` / 交叉 `x86_64-pc-windows-gnu`） | ⚠ 仅配置/交叉 check（`cargo metadata`；`editroom-project`、`editroom-audio`、`editroom-settings` 的 windows-gnu `cargo check` ✅；另用临时交叉检查 crate 对改动的 `sysinfo.rs`/`util.rs`/`history.rs`/`ffmpeg.rs`/整个 `editroom-analysis` 做了 windows-gnu `cargo check` ✅；`editroom-app` 仍停缺 Windows FFmpeg 前缀；见 §2.4/§2.5） | ❌ 未验证（**未在 Windows 实机验证**） | ❌ 未验证 | ❌ 未验证 | ⚠ `package-windows.ps1` 已补严格自包含预检、全部 FFmpeg bin DLL/CLI、许可/NOTICE、SHA256 清单；仍是未运行草稿，实机清单见 `docs/WINDOWS-VALIDATION.md` | 见 §2（**全部未在 Windows 实机验证**） |

证据文件：

- `docs/evidence/p2/platform/linux.log` — `scripts/linux-verify.sh` 的汇总输出（远端机器/时间/工具链/每条门禁退出码/失败摘要/测试计数）。
- `docs/evidence/p2/platform/windows-check.log` — 本机能做的 Windows 目标检查命令与退出码。
- `docs/evidence/p2/platform/macos-package.log` — macOS release 构建、`Editroom.app`、DMG、签名校验、打包后的运行冒烟。
- `docs/evidence/p2/wave3-platform/`、`docs/evidence/p2/wave4-platform/` — colima 容器里的 Linux 门禁 / 打包 / Wayland / Xvfb E2E 与 Windows 交叉检查（Wave 4 的汇总见 `wave4-platform/REPORT.md`）。

## 1. Linux（172 真机）

### 1.1 主机与范围

- 主机：`ssh tap-gpu-01`（`~/.ssh/config` 已配；HostName `172.19.68.217`；远端 hostname `tap-ai-002`），Ubuntu 22.04.4 LTS，内核 `5.15.0-113-generic`，80 核，`/` 约 47–52 GB 可用。
- 主机上已有别的服务在跑；本任务**不 sudo、不动现有服务/端口/进程**，只在 `$HOME/editroom-linux/` 下工作：
  - `$HOME/editroom-linux/src` — 由本 worktree rsync 过去（不含 `.git` / `target` / `.media`）；
  - `$HOME/editroom-linux/target` — `CARGO_TARGET_DIR`；
  - `$HOME/editroom-linux/logs` — 每条门禁的原始日志与 `rc.txt`；
  - Rust 1.100.0 用 rustup 装在用户目录 `$HOME/.rustup` + `$HOME/.cargo`（已有 rustup/cargo，默认 stable 1.100.1；
    因 `rust-toolchain.toml` 钉 1.100.0，脚本补装了 `1.100.0` 与 `rustfmt`/`clippy` 组件）。
- 并发：所有 cargo 命令 `-j 8`（`CARGO_BUILD_JOBS=8`）；没有用满 80 核。
- 测试素材在远端用 `scripts/gen-test-media.sh --demo` 生成（远端 `/usr/bin/ffmpeg` 4.4.2 可用，退出码 0）。

### 1.2 一键脚本

```bash
scripts/linux-verify.sh                                  # 默认 LINUX_HOST=tap-gpu-01、REMOTE_DIR='$HOME/editroom-linux'
LINUX_HOST=tap-gpu-01 REMOTE_DIR='$HOME/editroom-linux' CARGO_JOBS=8 scripts/linux-verify.sh
SKIP_SYNC=1 scripts/linux-verify.sh                      # 跳过 rsync，复用已同步源码
LOG_FILE=docs/evidence/p2/platform/linux.log scripts/linux-verify.sh
```

脚本做的事（见脚本头注）：rsync 源码 → 记录系统事实 → 缺则安装 Rust 1.100.0 → 逐条跑
`cargo fetch` / `fmt` / `build` / `test` / `clippy` / `gen-test-media.sh --demo` / `xvfb-run -a scripts/smoke.sh`，
并额外跑纯 Rust 的 `editroom-project` 的 build/test/clippy 与 `cargo metadata`。
每条命令的退出码由命令本身捕获（不经管道）写入 `rc.txt`，再汇总进 `LOG_FILE`；
**任一门禁非 0 时脚本退出码为 1**（本次 `VERIFY_RC=1`）。脚本幂等：可重复运行，覆盖远端日志与本地汇总；
rsync `--delete` 只作用于 `$REMOTE_DIR/src`，不影响 `target`/`logs`。

### 1.3 本次结果（2026-12-18，`docs/evidence/p2/platform/linux.log`）

| 门禁 | 退出码 | 说明 |
| --- | --- | --- |
| `cargo fetch` | 0 | 网络可用，依赖下载成功 |
| `cargo fmt --all -- --check` | 0 | —— |
| `cargo build --workspace -j 8` | **101** | `ffmpeg-sys-next v9.1.1` 自定义构建脚本失败：`error: FFmpeg not found.` / `Package libavutil was not found` |
| `cargo test --workspace -j 8` | **101** | 同上（构建阶段即失败，测试未开始） |
| `cargo clippy --workspace --all-targets -j 8 -- -D warnings` | **101** | `alsa-sys v0.4.0` 构建脚本失败：`Package alsa was not found`（cpal 的 ALSA 后端） |
| `scripts/gen-test-media.sh --demo` | 0 | 远端 FFmpeg 4.4.2 生成全部测试/演示素材成功 |
| `xvfb-run -a scripts/smoke.sh` | **101** | `editroom-app` 构建失败（同 `ffmpeg-sys-next`），未到开窗；主机有 `xvfb-run`/`Xvfb` |
| `cargo build -p editroom-project -j 8` | 0 | 纯 Rust crate |
| `cargo test -p editroom-project -j 8` | 0 | **58 passed**（21 + 20 + 5 + 12，0 failed） |
| `cargo clippy -p editroom-project --all-targets -j 8 -- -D warnings` | 0 | —— |
| `cargo metadata --format-version 1 --no-deps` | 0 | 依赖解析成功 |

### 1.4 缺的系统包（未安装：**没有 sudo**，仅记录）

`pkg-config --modversion libavcodec libavformat libavutil libswscale libswresample` 全部 MISSING；
`alsa`、`xkbcommon` 也没有 `.pc`。要在这台 Ubuntu 22.04 上构建，需要以下 apt 包（需 Owner/机器管理员授权安装）：

```bash
sudo apt-get install -y \
  build-essential pkg-config clang libclang-dev \
  libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libswresample-dev \
  libasound2-dev \
  libxkbcommon-dev libxkbcommon-x11-dev \
  libx11-dev libxcb1-dev libgl1-mesa-dev
```

依据：

- `ffmpeg-sys-next 9.1.1`：用 pkg-config 探测 `libavutil` / `libavcodec` / `libavformat` / `libswscale` / `libswresample`
  且用 bindgen 生成绑定（需要 libclang；主机已有 `clang 14` / `libclang1-14`，但构建在 pkg-config 阶段就失败了）。
  本仓库只开 `codec`、`format`、`software-scaling`、`software-resampling` 特性，不需要 `libavfilter-dev`/`libavdevice-dev`。
- `alsa-sys 0.4.0`（经 `cpal 0.18.2`，Linux 默认 ALSA 后端）：pkg-config 探测 `alsa` → `libasound2-dev`。
- `xkbcommon 0.8.0`（经 `gpui_platform_linux` 的 `x11` 特性）源码里是 `#[link(name = "xkbcommon")]` 与
  `#[link(name = "xkbcommon-x11")]`（无 dlopen），链接阶段需要 `libxkbcommon-dev`、`libxkbcommon-x11-dev`。
  （这条是源码核对；因构建在前面阶段失败，**链接阶段尚未实际走到**。）
- `wayland-backend` 在 GPUI 里开着 `dlopen` 特性，`wayland-sys` 不链接系统库，运行期才 dlopen；
  主机已有 `libwayland-client0`。`libx11-dev`、`libxcb1-dev`、`libgl1-mesa-dev`、`libfontconfig-dev`、
  `libfreetype-dev` 主机已装（供参考）。
- **FFmpeg 版本注意**：Ubuntu 22.04 的 `libav*-dev` 是 FFmpeg **4.4.2**，而本项目在 macOS 上针对 FFmpeg **8.1**
  开发与验证（`ffmpeg-next` 声明兼容 FFmpeg 3.4–8.0）。即使装了 apt 包，也建议按 `docs/ARCHITECTURE.md §8`
  构建一份 **LGPL-only 的 FFmpeg 8.x** 到 `$HOME/editroom-linux/ffmpeg`，再
  `PKG_CONFIG_PATH=$HOME/editroom-linux/ffmpeg/lib/pkgconfig`（或 `FFMPEG_DIR=`）后重跑脚本：
  这样既满足 8.x 的一致性，也满足发布包的 LGPL 要求。**该方案未在 172 上执行过**。
- 装完 dev 包后，Xvfb 下开窗还依赖 wgpu 能找到软件渲染设备（例如 Mesa lavapipe / `mesa-vulkan-drivers`），
  主机当前**没有验证过**；这是下一步要试的项，不在此下结论。

后续步骤：装好上述包（或备好 FFmpeg 8 前缀）后直接重跑 `scripts/linux-verify.sh`；
所有门禁退出码应全部为 0，届时把 `linux.log` 更新为通过版本。

### 1.5 Linux：colima 容器验证（2026-12-18 续做，证据 `docs/evidence/p2/wave3-platform/`）

- 脚本：`scripts/linux-colima.sh`（新增）。
  `COLIMA_HOME=/Volumes/DataExt/tmp/colima CARGO_JOBS=4 LINK_JOBS=1 LOG_FILE=docs/evidence/p2/wave3-platform/linux-colima.log
  scripts/linux-colima.sh`；`scripts/linux-colima.sh --selftest` 只验门禁裁决逻辑（10 个负向/正向夹具）。
  最低配置（profile 缺失时脚本以此创建）：**4 vCPU / 6 GiB / 20 GiB root + 40 GiB 数据盘**（`colima start --cpu 4
  --memory 6 --disk 40`）。VM 数据/镜像/构建产物全在外盘（`COLIMA_HOME=/Volumes/DataExt/tmp/colima`；
  `/Volumes/DataExt/tmp/editroom-linux/vm/{src,target}`），容器 `editroom-linux`（Ubuntu 24.04 arm64，Rust 1.100.0，
  `colima stop/start` 后由脚本自动 `docker start`）。`COLIMA_HOME`/`LINUX_DIR` 拒绝 `..` 并经 `pwd -P` 校验为
  `/Volumes/DataExt/` 之下的真实路径。
- FFmpeg：产品链接 **LGPL-only 8.1.4**（`/opt/ffmpeg`，`--disable-gpl --disable-nonfree --disable-version3`，
  `ldd` 无 x264/x265，tarball SHA-256 在脚本内硬编码并 `sha256sum -c` 校验）；另有**仅测试用** CLI
  `/usr/local/bin/ffmpeg`（`/opt/ffmpeg-test`，含 libopenh264 + 仅作片源生成器的 libx264/libx265/libvpx/libopus），
  `locate_ffmpeg()` 先找到它。apt GPL `ffmpeg`（`/usr/bin`）只给 `gen-test-media.sh` 生成测试素材。容器内还装
  `python3-pil`（`analysis` clip_tagger 测试）、CJK 字体、`imagemagick`+`x11-utils`（Xvfb 抓图）。
  **残余供应链风险**：`ubuntu:24.04` 镜像与 `sh.rustup.rs` 安装脚本未按摘要固定。
- 门禁裁决：外层独立断言 8 个期望门禁（`cargo-fetch fmt build test clippy clippy-evidence gen-media smoke`）在
  `rc.txt` 各有且仅有一行、rc=0、无未知/畸形行，且 `summary.txt` 有 `=== end ===` 结束标记；缺失/重复/为空/
  提前退出均判红（`--selftest` 覆盖）。远端门禁子命令 stdin 重定向自 `/dev/null`（否则会吃掉 `bash -s` 的脚本余下行）。
- 结果（`linux-colima.log`，run14，HEAD 含 merge main 8e4c5fb）：`fetch` 0（1s）/ `fmt` 0（1s）/ `build --workspace -j 1`
  0（142s）/ `test --workspace --no-fail-fast -j 1` **101（998 passed, 2 failed）**（112s）/ `clippy --all-targets -j 4
  -- -D warnings` 0（6s）/ `clippy -p editroom-app --features evidence --all-targets -j 4 -- -D warnings` 0（1s）/
  `gen-test-media.sh --demo` 0 / `xvfb-run -a scripts/smoke.sh` **4**（124s）；裁决打印 `verify: gate test exit=101`、
  `verify: gate smoke exit=4` → 脚本退出 1。
  - 失败 1 `editroom-mcp util::tests::paths_equal_is_case_sensitive_on_linux`：scratch 在 virtiofs（宿主 APFS，
    大小写不敏感）上；`linux-colima-test-ext4.log`（HEAD `d45cf94`，容器内 `CARGO_TARGET_DIR=/tmp/mcp-ext4` 跑同一
    测试二进制）→ **1 passed**。
  - 失败 2 `editroom-render text::tests::latin_shaping_applies_kerning_and_fi_ligature`（merge main 带入）——**已修**：
    原测试用 ab_glyph `h_advance`（按字体行高缩放，DejaVu 0.859× em）当 nominal，与 swash `.size(100)`（px/em）的
    shaped 不同口径（nominal=117.53 vs shaped=130.42；kerning 本身已生效）。改为同一 `shape_line`/同一字体分别量
    `"A"`、`"V"` 之和与 `"AV"` 比较（保留 `fi` ligature 断言）。验证：host 与 Linux 容器 `cargo test -p editroom-render
    --lib -j 2` 均 **156 passed, 0 failed**，host `clippy -p editroom-render --all-targets -D warnings` rc 0；未重跑
    整轮 8 门禁（据此全量应为 999/1000，唯一余项为上面的挂载属性）。
  - `smoke.sh` 失败原因：GPUI 0.3.0 Linux 平台未实现 `Window::render_to_image`（`gpui-0.3.0/src/platform.rs:1552`
    默认 bail）；窗口实际已在 Xvfb 下打开并渲染（`scripts/linux-xvfb-capture.sh`：xwininfo 见
    `"editroom-rs" 1480x940+62+30`，`import -window root` 1600×1000，YMAX=235 YAVG=62.23，非空白，截图
    `linux-xvfb-demo.jpg`）。
- 6 GiB VM 限制：build/test 并行链接大二进制会被 OOM（`ld terminated with signal 9`）；用 `LINK_JOBS=1`（串行链接）。
- 本路修复（随分支提交）：`crates/editroom-app/src/main.rs` Linux 下未用 `window` 参数（非 evidence clippy 唯一 1 处
  红）；`capture.rs`/`script.rs` 的同类问题是 evidence 特性代码里的静态发现并修复（由 `clippy-evidence` 门禁覆盖）；
  `crates/editroom-analysis/src/tags.rs` `kill_process_group()` 的 `kill -KILL -<pid>` 在 Ubuntu procps-ng 4.0.4 上
  会 SIGKILL 自己的进程组 → 纯函数 `kill_process_group_args` 产出 `kill -KILL -- -<pid>` + 单测断言 argv（Linux 验证
  暴露的真 bug）。
- 复用结论：复用 `scripts/linux-verify.sh` 的约定（门禁名、`rc.txt`、summary、`LOG_FILE`、命令自身退出码），
  不复用其 ssh 实现（传输/容器/FFmpeg 构建都不同）；`scripts/gen-test-media.sh` 与 `scripts/smoke.sh` 原样作为门禁；
  `scripts/linux-xvfb-capture.sh` 单独成脚本（smoke 的读回帧只存在于 macOS GPUI）。详见 REPORT.md §1。
- 未验证：`scripts/package-linux.sh`/AppImage 未跑；Xvfb 下 E2E 脚本未跑；Wayland 未测；全量测试未整体在 ext4 target
  下复跑。

### 1.6 Linux：Wave 4（2026-12-19，`team/platform-parity4`，证据 `docs/evidence/p2/wave4-platform/REPORT.md`）

- **`scripts/smoke.sh` 在 Linux 转绿**：gpui 0.3.0 的 Linux 平台不实现 `Window::render_to_image`，`--capture` 永远
  拿不到帧；Linux 分支改为从 X server 取证（`scripts/lib/x11-capture.sh`：`xwininfo` 等一个新的 `editroom-rs` 窗口（精确标题、
  忽略启动前已有的窗口 id）→ `import -window <id>` 连抓直到三次非空白且相同 → ffmpeg `signalstats` `YMAX >= 32` →
  无 `decode failed`），退出码沿用 macOS 语义，
  无 `DISPLAY` 时自己 `exec xvfb-run`。容器内 `SMOKE OK: window appeared after 1s, root grab settled after 8s and
  is non-blank (YMAX=235 YAVG=60.0876)`。macOS 路径未变。
- **colima 完整 8 门禁全 0**（`COLIMA_HOME=/Volumes/DataExt/tmp/colima CARGO_JOBS=4 LINK_JOBS=1
  LOG_FILE=docs/evidence/p2/wave4-platform/linux-colima.log scripts/linux-colima.sh`）：HEAD `38a3a87` 时
  **1009 passed / 0 failed**；合入 main `f694124` + 评审修改后最终 HEAD `faf8d16` 重跑（run4，1m19.5s）
  **1034 passed / 0 failed**，8 条 `exit=0`，裁决 `all 8 gates present exactly once and exit 0`。门禁的
  `FFMPEG_BIN` 改指测试用 FFmpeg 8.1.4 CLI（`/usr/local/bin/ffmpeg`；当时 apt 6.1.1 的 `-colorspace bt709` 只写标签，
  旧 mid-stream 色彩切换 fixture 会解码出偏色；issue 19 起 fixture 用 `scale=out_color_matrix` 固定转换矩阵，
  FFmpeg 6.x 仍未验证——若验证通过可简化这项 FFMPEG_BIN 限制）。run1 的唯一红灯 `paths_equal_is_case_sensitive_on_linux` 是 virtiofs
  大小写折叠卷属性（该卷上两个拼写同 inode），测试改为探测卷属性后打印原因跳过（大小写敏感卷断言不变；容器 ext4
  `/tmp` 上该测试 1 passed）。
- **打包**：`scripts/package-linux.sh` 补了 LGPL ffmpeg/ffprobe CLI 捆绑（来自链接的 FFmpeg 前缀或
  `FFMPEG_CLI_PREFIX`，GPL 构建拒绝）、`ldd` 无缺失校验、AppRun 无头导出校验、Xvfb 窗口非空白校验。容器内（另编了
  `/opt/ffmpeg-cli`：`--disable-gpl --disable-nonfree --enable-libopenh264`）rc 0：
  `Editroom-0.1.0-linux-aarch64.tar.gz` 74,565,945 字节（sha256 `a50eeb0a…`），AppDir 327M（`ldd usr/lib` 无
  x264/x265），无头导出 `h264 320x180` exit 0（StreamCopy remux；包内 CLI `-c:v libopenh264` 直接编码另测 exit 0），
  打包窗口 Xvfb 根抓图 `YMAX=224`（`linux-package-window.jpg`）。**AppImage 未产出**（容器无 `appimagetool`）。
  限制：打包的 CLI 依赖系统 `libopenh264.so.7`（未收进 AppDir）；release 二进制带 303 MB debuginfo。
- **Wayland**：`scripts/linux-wayland-capture.sh`；headless **cage**（wlroots）+ grim 截图 1280×720
  `YMAX=235 YAVG=60.90`（非空白）；headless **weston 13**（backend 名是 `headless`）能让 app 连上 compositor，但
  GPUI 0.3.0 panic（`Wayland compositor does not provide wl_seat`——headless weston 不建 seat）。
- **Xvfb 下 E2E**：e2e 脚本在 Linux 上把 `shot`/`compare-shot`/`key cmd-` 翻译后运行（X 根抓图 / shell 比较 /
  `ctrl-`），macOS 路径不变。`scripts/e2e-p2.sh` rc 0（89 步，8 张截图，导出 1,660,346 字节，compare-shot 1.776）；
  `scripts/e2e-wave3.sh` 在容器内（无声卡）第 37 步 `audio_scrub.device` 失败——app 在设备打开失败后 `device` 恒为
  `unavailable`（`editor.rs` 的开关关闭重置条件 `scrub.is_some()`），把这两行断言按无声卡实际值改掉的诊断跑
  206/206 步通过（LUT 导出像素差 73.711/255）。原脚本未放宽断言。
- **Linux 发现的 app 侧小问题（非本路文件，仅记录）**：`content.rs` `command_for_keystroke` 在非 macOS 把 `cmd`
  映射为 control，但脚本驱动 `script_key` 原样传解析结果 → `key cmd-k` 在 Linux 无效；`editor.rs`/`scrub.rs` 无声卡
  时关开关不重置 `device`/`status`。

## 2. Windows

**结论：仅做了配置层面的检查，没有任何 Windows 上的构建、运行或打包验证。** 证据见
`docs/evidence/p2/platform/windows-check.log`。

### 2.1 目标与工具链

- target：`x86_64-pc-windows-msvc`（需要 MSVC 链接器 + Windows SDK，即 Visual Studio Build Tools 2022）。
- Rust：仓库钉的 `1.100.0`，并加装目标：
  `rustup target add x86_64-pc-windows-msvc --toolchain 1.100.0`；组件 `rustfmt`、`clippy` 同 `rust-toolchain.toml`。
- FFmpeg：**LGPL-only** 的共享库构建（不能带 `--enable-gpl` / `--enable-nonfree`，见 `docs/ARCHITECTURE.md §8`），
  提供 headers、导入库（`avcodec.lib` 等）和运行期 DLL（`avcodec-*.dll`、`avformat-*.dll`、`avutil-*.dll`、
  `swscale-*.dll`、`swresample-*.dll`）。`ffmpeg-sys-next` 按以下顺序找 FFmpeg：
  1. 环境变量 `FFMPEG_DIR`（指向前缀根目录）；2. vcpkg；3. pkg-config。
  另外 `ffmpeg-sys-next` 的构建脚本用 bindgen，需要 libclang（装 LLVM，设置 `LIBCLANG_PATH`）。
- `cpal 0.18.2` 在 Windows 走 WASAPI（`windows` crate），不需要额外系统开发包（Cargo 未启用 `asio` 特性）。

### 2.2 GPUI 0.3.0 的平台配置（按 crates.io 源码核对）

核对对象：`~/.cargo/registry/src/.../gpui_platform-0.3.0/Cargo.toml`、`gpui_platform_windows-0.3.0/Cargo.toml`、
`gpui_platform_linux-0.3.0/Cargo.toml`。

- `gpui_platform` 门面在 `target_os = "windows"` 时依赖 `gpui_platform_windows = "=0.3.0"`（默认特性开启），
  并给 `gpui` 打开 `windows-manifest` 特性；`gpui_platform_windows` 的默认特性是 `gpui/default` + `d3d11`
  （即 `gpui_renderer_d3d11`，D3D11 渲染器）。**所以 `editroom-app` 在 Windows 上不需要再加任何特性**。
- `gpui_platform` 的 `font-kit` 特性只映射到 `gpui_platform_macos/font-kit`（`font-kit = ["gpui_platform_macos/font-kit"]`），
  在 Windows 上是 no-op；Windows 的字体/文本由 `gpui_platform_windows` 走 DirectWrite（其 `windows 0.62`
  依赖打开了 `Win32_Graphics_DirectWrite`、`Win32_UI_Input_Ime`、`Win32_Graphics_Dwm` 等）。工作区里
  `gpui_platform = { features = ["font-kit"] }` 对 Windows 无害、也不起作用，不需要单独处理。
- `editroom-app` 的 `[target.'cfg(target_os = "linux")'.dependencies]` 里那两个 `x11`/`wayland` 特性只在 Linux 生效，
  Windows 不受影响。
- 已解析的 Windows 依赖（`cargo metadata --filter-platform x86_64-pc-windows-msvc`）：`gpui_platform_windows 0.3.0`、
  `gpui_renderer_d3d11 0.3.0`、`accesskit_windows 0.34.0`、`windows 0.62.2`、`cpal 0.18.2`、`ffmpeg-sys-next 9.1.1` 等。
- 风险（未验证）：`editroom-app` 的 `evidence` 特性 = `gpui_platform/test-support`，而 `gpui_platform` 的
  `test-support` 列了 `gpui_renderer_wgpu/test-support`（Linux 专用可选依赖）；它在 Windows 上是否可解析/编译未经验证。

### 2.3 本次能做的检查（`windows-check.log`）

- `cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc` → 退出码 0（依赖解析成功）。
- `cargo check -p editroom-project --target x86_64-pc-windows-msvc -j 4` → 退出码 0（纯 Rust 的基础 crate 可以针对
  Windows 目标通过类型检查；**不是链接、不是运行**）。
- `cargo check -p editroom-app --target x86_64-pc-windows-msvc -j 4` → 退出码 **101**：在 `ffmpeg-sys-next 9.1.1`
  的构建脚本处失败（`FFMPEG_DIR` 未设、pkg-config 拒绝交叉编译、找不到 `libavutil`）；失败时 GPUI 的
  Windows crate 仍在编译。本机是 macOS，没有 Windows 版 FFmpeg 的 headers/导入库，因此这**不是**代码问题的
  证据，但也不能算 Windows 构建验证。
- **未验证**：在真实 Windows 上构建/链接/测试/开窗/打包；这些必须在一台 Windows 机器（或 Windows CI）上补。

### 2.4 2026-12-18 续做交叉检查（`docs/evidence/p2/wave3-platform/windows-crosscheck.log`）

- `cargo check --target x86_64-pc-windows-gnu -p editroom-project -p editroom-audio -p editroom-settings` → exit 0；
  `-p editroom-app` → exit 101（`ffmpeg-sys-next` 找不到 FFmpeg 前缀；环境限制，不是代码结论）。
- 静态核对发现（**均未在 Windows 上验证**，详见 `windows-crosscheck.log`）：
  `spikes/a-video-to-gpui/src/sysinfo.rs` 无条件使用 `libc::rusage/getrusage/RUSAGE_SELF`（libc Windows 无此符号，
  `cargo build --workspace` 在 Windows 会编译失败）；`editroom-export/src/ffmpeg.rs` 的 `locate_ffmpeg`/`ffprobe_path`
  只找无 `.exe` 的 `ffmpeg`/`ffprobe` 与 Unix 路径且不查 PATH，`package-windows.ps1` 也不拷贝 `ffmpeg.exe`/`ffprobe.exe`；
  `cli.rs` 默认导出目录 / `magic/history.rs` / `mcp/util.rs` 的 `~` 展开只看 `$HOME`；
  `analysis/src/tags.rs` 非 Unix 的 `kill_process_group` 是空操作；多个测试文件整文件 `#![cfg(unix)]`。
- `scripts/package-windows.ps1` 仍未在任何 PowerShell 上运行。

### 2.5 2026-12-19 续做：Windows 静态修复 + 交叉检查（`docs/evidence/p2/wave4-platform/REPORT.md` §6；**未在 Windows 实机验证**）

- `spikes/a-video-to-gpui/src/sysinfo.rs`：Windows 用 kernel32 `GetProcessTimes`（两函数 `unsafe extern "system"`，
  不新增 `windows-sys` 依赖）替代 `libc::getrusage`；删掉 Windows 上编不过的 `timeval` 桩。
- `crates/editroom-export/src/ffmpeg.rs`：`locate_ffmpeg()` 增加 `PATH` 兜底与 `.exe` 名字（Unix 原有 4 个候选顺序不变，末尾新增 PATH；
  Windows 按 `;` 切；PATH 只取绝对项），`ffprobe_path` 保留 `.exe`（`ffmpeg.exe` → `ffprobe.exe`）；纯函数 + 3 个新单测。
- 路径：`editroom-magic::history::home_dir()`（Windows `%USERPROFILE%` 再退 `$HOME`）、magic 历史默认
  `%LOCALAPPDATA%\editroom\magic-history.json`；`editroom-mcp` 的 `~` 展开与 `editroom-app` 默认导出目录改用它。
  公共 API 快照 +1 行 `pub fn home_dir`。`editroom-settings::path` 的同类解析仍是私有（无法不改文件复用）。
- `crates/editroom-analysis/src/tags.rs`：非 Unix 的 `kill_process_group` 不再空操作 —— Windows 上子进程用
  `CREATE_NEW_PROCESS_GROUP`，超时 `taskkill /PID <pid> /T /F`（孤儿孙进程覆盖不到，已在注释里写明差异）。
- `scripts/package-windows.ps1`：把 `bin\ffmpeg.exe`/`ffprobe.exe` 拷到 `Editroom.exe` 旁；GPL/nonfree 的 CLI 不捆。
- `#![cfg(unix)]` 整文件测试（analysis 的 4 个集成测试）逐个评估：都依赖 `#!/bin/sh` 假 CLI 夹具，暂不能放开。
- 宿主机 `cargo check --target x86_64-pc-windows-gnu`：`editroom-project`、`editroom-audio`、`editroom-settings` rc 0；
  另建临时交叉检查 workspace 对改动文件与整个 `editroom-analysis` 做 windows-gnu check rc 0。依赖
  `editroom-media`/`ffmpeg-sys-next` 的 crate 在宿主机仍无法交叉 check（缺 Windows FFmpeg 头/导入库）。
- **未验证**：Windows 真机上的构建/链接/测试/运行/打包；`package-windows.ps1` 从未执行。

## 3. 打包

### 3.1 macOS：自包含 LGPL FFmpeg + Developer ID 签名、公证与装订

```bash
# 1. 固定版本源码、自建 LGPL-only 共享库与 ffmpeg/ffprobe（外盘）。
scripts/build-ffmpeg-lgpl.sh   --prefix /Volumes/DataExt/tmp/editroom-ffmpeg-lgpl/macos-arm64 --jobs 3

# 2. 用同一前缀编译并打包；签名身份由调用者从本机钥匙串选择，不入库。
CARGO_JOBS=3 scripts/package-macos.sh   --ffmpeg-prefix /Volumes/DataExt/tmp/editroom-ffmpeg-lgpl/macos-arm64   --sign-identity "$MACOS_DEVELOPER_ID_APPLICATION"   --verify-media /absolute/path/to/clip-a.mp4
```

`build-ffmpeg-lgpl.sh` 还支持 `--version`、`--source-dir`、`--openh264-source-dir`、
`--ffmpeg-sha256` 与 `--jobs`。默认源码为 FFmpeg **8.1.4**（ffmpeg.org，tarball SHA-256
`8155bdaf…0f04bac`）和 OpenH264 **2.7.0**（Cisco 上游，tarball SHA-256 `5178775c…54924d`）；
下载、中间源码、构建日志和安装前缀都在外盘。configure 显式禁用 GPL / nonfree / version3、静态库、
文档、debug 与列出的 GPL/nonfree 编码器，`--disable-autodetect` 阻断 Homebrew 第三方库自动探测；
唯一显式第三方库是 BSD 许可的 OpenH264，另启用 Apple VideoToolbox / AudioToolbox。
OpenH264 与 FFmpeg 都以 `MACOSX_DEPLOYMENT_TARGET=13.0`、
`-mmacosx-version-min=13.0` 构建（CFLAGS/CXXFLAGS/LDFLAGS 与 FFmpeg extra flags），安装后逐个检查
`ffmpeg`/`ffprobe`/共享库的 `LC_BUILD_VERSION minos` 必须为 13.0；构建后保存
`ffmpeg -buildconf`、`-version`、编码器列表、依赖与 minos 记录，并安装上游 LGPL、
FFmpeg LICENSE、OpenH264 LICENSE 和带源码 URL/SHA-256 的 `FFmpeg-NOTICE.txt`。

`package-macos.sh` 的 `--ffmpeg-prefix` 是必需的构建参数（`FFMPEG_PREFIX` 仅作环境回退），防止无参数时
又捡回 Homebrew。脚本以该前缀设置 `FFMPEG_DIR` 与受限的 pkg-config 搜索路径，构建 release app，然后：

1. 把 `ffmpeg`/`ffprobe` 放到 `Contents/MacOS/`（已核对 `editroom-export/src/ffmpeg.rs` 的
   `locate_ffmpeg()` 首先查主程序旁，`ffprobe` 也取同目录）；递归 `otool -L` 收集该前缀下的
   `libavcodec/libavformat/libavutil/libswscale/libswresample/libavfilter/libavdevice` 及 OpenH264
   到 `Contents/Frameworks/`。任何其它非 `/usr/lib`、`/System/Library` 的绝对依赖都 fail-closed。
2. 将库 id 和依赖改成 `@rpath/<basename>`，主程序与 CLI 加
   `LC_RPATH=@executable_path/../Frameworks`，dylib 加 `@loader_path`；保存最终 `otool` 和 rpath 记录。
3. 在签名前放好图标、Info.plist、仓库根 `LICENSE`、AppIcon `LICENSE-Editroom.txt` 与
   `Contents/Resources/FFmpeg/` 许可/源码说明；缺任一强制文件或 OpenH264 许可就失败。
   主程序通过链接参数也从 11.0 改到 13.0，并逐个断言所有捆绑 Mach-O 的 minos 等于
   Info.plist 的 `LSMinimumSystemVersion=13.0`（有更新的就直接失败）。按
   dylib → CLI → app 的顺序用调用者给定 Developer ID 做 hardened runtime + secure timestamp 签名；
   任一签名失败会把**整个包**一致回退 ad-hoc 并写明，随后必须
   `codesign --verify --deep --strict` 通过。
4. 可选 `--verify-media` 用 `env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME=<临时目录>` 执行包内 app 的
   `--new --import <fixture> --append --export out.mp4`，要求 stdout 为空，再用包内 ffprobe 验证视频流。
   DMG 在 `$CARGO_TARGET_DIR/dist/`，创建后必须 `hdiutil verify`，并打印字节数与 SHA-256。
   脚本不会调用 notarytool、staple、推送、打 tag 或发布。

评审修订后的干净树（`b020e4c`）重跑：app 52 MiB（`du -sk` 53,508 KiB），DMG **25,138,687 字节**，
SHA-256 `c73c4b10bca3183271871ffaa4bd58d1d38186fe60eb4be4444cae71a5fc210c`；`hdiutil verify` VALID。
Info.plist 的 min 为 13.0，主程序/CLI/8 个 dylib 共 **11/11** Mach-O 实测 `minos=13.0`；
`Resources/LICENSE`、`LICENSE-Editroom.txt` 与 OpenH264 BSD 许可均非空且在签名前。
`codesign --verify --deep --strict` rc 0，CodeDirectory 含 `runtime` 且有 secure timestamp（19:11:56）；
`spctl -a -vv` rc **3 / Unnotarized Developer ID**（当时；如实保留，未声称公证）。
`scripts/package-macos.sh --selftest` 的参数缺值/空值负向测试通过，GPL 前缀与缺 OpenH264 许可也按预期失败。隔离导出 rc 0、stdout 0 B，
包内 OpenH264 与 VideoToolbox 各编码 1 秒/30 帧成功；解锁会话中包内 app 真窗口完成解码绘制。
完整命令、原始 `otool` / buildconf / codesign / spctl / DMG / 导出与窗口证据见
[`docs/evidence/p2/release-macos15/REPORT.md`](evidence/p2/release-macos15/REPORT.md)。
**边界**：这是本机 arm64 上的自包含包；`release-macos15` 的 Developer ID 签名本身不等于公证。隔离环境仍在同一台开发机，
不能替代一台从未安装 Homebrew 的实体 Mac；未做 x86_64 包、Linux/Windows 改动或对外发布。

**公证与装订（2026-12-22，`team/notarize16`，Owner 授权；证据
[`docs/evidence/p2/notarize16/REPORT.md`](evidence/p2/notarize16/REPORT.md)）**：
工具是独立脚本 `scripts/notarize-macos.sh`（`scripts/package-macos.sh` 默认流程不变，仍不上传、不公证；
公证上传只在显式调用该脚本时发生）。脚本用 `--identity` 给 DMG 加 Developer ID 签名（未签名 DMG 会被
`spctl` 判 `rejected / no usable signature`），凭据从 `--apple-id-file`/`--team-id-file`/`--password-file`
（或 `NOTARY_*_FILE` 环境变量）或 `--keychain-profile` 读取，绝不打印；日志全部脱敏；失败退出非 0。
流程：提交 DMG → Accepted 后 staple DMG 与 app → 用 stapled app 重建 DMG → 重新签名并再次提交 → staple 最终 DMG →
`stapler validate`、`spctl`、`codesign`、`hdiutil` 全部检查。`--preflight` 仅做本地检查、`--selftest` 做参数与脱敏自测。

```bash
scripts/notarize-macos.sh   --dmg "$CARGO_TARGET_DIR/dist/Editroom-0.1.0-macos-arm64.dmg"   --app "$CARGO_TARGET_DIR/dist/Editroom.app"   --identity "$MACOS_DEVELOPER_ID_APPLICATION"   --apple-id-file <file> --team-id-file <file> --password-file <file>
```

实际结果：两次提交均 `Accepted`（`37c8196e-1818-4422-b167-3540d6806a91` 与
`3b46418d-82db-47aa-87b1-cf1173f90e66`）；最终 DMG **25,151,708 B**，SHA-256
`4ed63b8523a54d7e46d6747175f44c330fae1320fc94c6035b597afed8e08158`；app 与 DMG 的 `stapler validate` rc 0，
`codesign --verify --deep --strict` rc 0，`hdiutil verify` rc 0，
`spctl -a -vv -t exec Editroom.app` → `accepted` / `source=Notarized Developer ID`，
`spctl -a -t open --context context:primary-signature -v <dmg>` → `accepted` / `source=Notarized Developer ID`
（不带 `-t open` 的 `spctl -a -vv <dmg>` 对磁盘映像返回「not an app」，属预期）。从 DMG 挂载拷出的 app 再次通过
`validate`/`spctl`/`codesign`，隔离 `env -i` 导出 rc 0（stdout 0 B，424,162 B，h264 1280×720 + aac 12 s）。
没有创建或复用钥匙串 profile，没有改系统设置；没有在第二台干净 Mac 上做带 quarantine 的断网双击实测，
也没有 macOS 13 真机或 x86_64 包 —— 见 `REPORT.md` §5。

### 3.2 Linux：`scripts/package-linux.sh` + AppImage

```bash
# 通用 dpkg/Ubuntu 24.04 主机：FFMPEG_CLI_PREFIX 指向带 --enable-libopenh264 的 FFmpeg 8.1.4 LGPL 前缀
CARGO_JOBS=4 CARGO_TARGET_DIR=<外盘>/target FFMPEG_CLI_PREFIX=/path/to/ffmpeg-lgpl-cli scripts/package-linux.sh
# 在 scripts/linux-colima.sh 容器内（/opt/ffmpeg 无 libopenh264，发布 CLI 在 /opt/ffmpeg-cli；PKG_CONFIG_PATH 需显式给）：
PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig FFMPEG_CLI_PREFIX=/opt/ffmpeg-cli \
  CARGO_JOBS=4 CARGO_TARGET_DIR=<外盘 LINUX_DIR>/vm/target scripts/package-linux.sh
APPIMAGETOOL=/path/to/appimagetool APPIMAGETOOL_SHA256=<sha256> scripts/package-linux.sh   # 有 appimagetool 时顺便出 AppImage（SHA-256 必填）
REQUIRE_APPIMAGE=1 scripts/package-linux.sh                   # 没有 appimagetool 就判失败
```

流程：`cargo build --release -p editroom-app` → 组装 `Editroom-<ver>-<arch>.AppDir/`：
`usr/bin/editroom-app`、`AppRun`（设置 `LD_LIBRARY_PATH=$here/usr/lib` 并 exec）、`editroom-app.desktop`、
`editroom-app.png` 与 `usr/share/icons/hicolor/256x256/apps/editroom-app.png`（256×256，拷贝自
`crates/editroom-app/assets/app-icon/AppIcon.appiconset/icon_256x256@1x.png`，不再是 python 占位图）、
`usr/lib/`（对 AppRun 入口与 `usr/bin/ffmpeg`/`ffprobe` 分别跑 `ldd`：只有动态加载器、libc/libm/
libpthread/libdl/librt、libgcc_s/libstdc++ 等脚本明确列出的基础系统库留在系统；其余共享库——包括系统前缀的
`libopenh264.so.7`——全部收进 AppDir，并递归扫描新收库的依赖。FFmpeg 统一取通过 LGPL 守卫的 CLI 前缀，
避免 App/CLI 两个前缀的同 soname 不同构建混用；`ldd-<arch>.txt`、`ldd-bundled-<arch>.txt` 与
`bundled-libraries-<arch>.txt` 记录解析和来源；manifest 与实际 `usr/lib` 集合必须一致）→ 暂存副本
`strip --strip-debug`（target 的 release 二进制保留 debuginfo）→ `patchelf` 将 `usr/bin/ffmpeg`/`ffprobe`
RUNPATH 改为 `$ORIGIN/../lib`、所有随包 `usr/lib/*.so*` 改为 `$ORIGIN`（直接 CLI 与传递依赖无需 AppRun
`LD_LIBRARY_PATH`）→ 在 `usr/share/licenses/editroom/` 写入并 fail-closed 校验 9 个文件：`Editroom-LICENSE`、
`AppIcon-LICENSE.txt`、`FFmpeg-LICENSE`、`FFmpeg-COPYING.LGPLv2.1`、`FFmpeg-SOURCE-OFFER.txt`（8.1.4、源码 SHA-256、
CLI configure 行）、`OpenH264-COPYING`、`OpenH264-SOURCE-OFFER.txt`、`THIRD-PARTY-NOTICES.txt`（由 manifest 为 23 个
库生成许可名清单，未知库名判失败）、`third-party/INDEX.txt`；同时对 manifest 里每个随包库用 `dpkg -S`（`readlink -f`
后的真实路径）+ `dpkg-query -W` 找所属 Ubuntu 包，把 `/usr/share/doc/<pkg>/copyright`（缺失时查
`LICENSE`/`LICENSE.txt`/`LICENSE.md`/`copyright.gz`）原样复制到
`usr/share/licenses/editroom/third-party/<pkg>/copyright`，`third-party/INDEX.txt` 记录
soname → 包名/版本/版权文件/随包来源与版权文件 sha256；7 个 FFmpeg 运行时库来自钉死的 LGPL 源码构建，索引指向
`FFmpeg-LICENSE`/`FFmpeg-COPYING.LGPLv2.1`/`FFmpeg-SOURCE-OFFER.txt`；任一随包库找不到所属包、版权文件为空或索引缺行
即 fail-closed → 先跑第 6 步 AppDir 验证（ldd/许可索引/包内 ffmpeg+ffprobe 无头导出/Xvfb 窗口；`SKIP_VERIFY=1` 显式跳过）通过后再产出归档 → `tar -czf` 成 `Editroom-<ver>-linux-<arch>.tar.gz` → 若 `appimagetool` 在 PATH 或 `APPIMAGETOOL`
指定则（先校验可执行、打印 sha256、`APPIMAGETOOL_SHA256` **必需**——未设置/非 64 位十六进制/不符即失败，绝不运行未校验工具）`ARCH=<arch> appimagetool <AppDir>
<Editroom-<ver>-<arch>.AppImage>`；失败时删除半成品并报错，成功后校验 ELF 魔数（`7f 45 4c 46`）与大小合理
（≥1 MiB 且 ≤ 2×AppDir 体积），打印大小与 sha256，并在未设 `SKIP_VERIFY=1` 时对 AppImage 自身跑 `--appimage-extract-and-run` 无头导出校验（失败删 AppImage 并报错）；旧 AppImage/tar.gz 在每次运行开始即清除，避免残留上次产物；没有 `appimagetool` 则打印获取与运行命令（脚本不自动下载，
`REQUIRE_APPIMAGE=1` 才判失败）。

**固定版本 appimagetool（不随仓库、不自动下载）**：验证用 aarch64 工具固定为 AppImageKit `continuous` release 的
asset `https://github.com/AppImage/AppImageKit/releases/download/continuous/appimagetool-aarch64.AppImage`
（2023-03-08 构建，6,115,712 B，sha256
`a48972e5ae91c944c5a7c80214e7e0a42dd6aa3ae979d8756203512a74ff574d`；SHA-1
`17d08c58364207033e1874ea9c0023041d720162` 与同 release 的 `.zsync` 头一致；自报
`appimagetool, continuous build (commit 5735cc5), build <local dev build> built on 2023-03-08 22:51:59 UTC`）。
之所以不用最后一个固定 tag release 12（2019，6,263,984 B，sha256 `c9d05831…`）：它的 runtime 链接未版本化的
`libz.so`，生成的 AppImage 在干净 `ubuntu:24.04`（只有 `libz.so.1`，无 `zlib1g-dev`）上启动即报
`error while loading shared libraries: libz.so`（实测见 `docs/evidence/p2/linux-polish16/`）；`continuous`
runtime 链接 `libz.so.1`，且 `APPIMAGE_EXTRACT_AND_RUN=1`/`--appimage-extract-and-run` 不污染 stdout。
`continuous` 是移动 tag，因此以记录的 SHA-256 固定；脚本要求 `APPIMAGETOOL_SHA256` 必需（未设置、格式错误或不符都 fail-closed，不运行未校验工具）。下载到外盘后以
`APPIMAGETOOL=<path> APPIMAGETOOL_SHA256=<sha256>` 传给脚本即可。容器无 FUSE 时可用
`APPIMAGE_EXTRACT_AND_RUN=1` 或 `--appimage-extract-and-run` 运行 appimagetool 与生成的 AppImage。
运行基线是构建机 Ubuntu 24.04 的 **glibc 2.39**；随包 ELF 引用的最高版本符号为 `GLIBC_2.39`、`GLIBCXX_3.4`、
`CXXABI_1.3.9`、`GCC_4.2.0`。glibc/loader、`libstdc++`、`libgcc_s`、`libmvec` 等基础系统库不随包，目标系统须提供
不低于这些版本的运行库。aarch64 Ubuntu 24.04 已验证；x86_64 打包与更老 glibc/GLIBCXX 发行版需要另行验证。

**状态（2026-12-22 `team/linux-polish16`，证据 `docs/evidence/p2/linux-polish16/`）**：同一 colima /
Ubuntu 24.04 arm64 容器（`COLIMA_HOME=/Volumes/DataExt/tmp/colima-editroom-release15`，`editroom-linux` 容器；仅补装
`file` 供 appimagetool 调用）内打包 rc 0：`Editroom-0.1.0-linux-aarch64.tar.gz` **34,293,163 字节**，sha256
`a6f10bd0e524614c0c66b42d3e6b3afd9bb9041051440933bc16f2be6b97acac`（tar 81 条，其中 42 条在
`usr/share/licenses/editroom/`）；AppDir 88M、`usr/lib` 23 个库，`editroom-app` 暂存副本 strip
314,366,152 → **54,743,192 B**；`ldd`/直接 CLI/无头导出（h264 320×180、2.0 s、65,197 B）/Xvfb 窗口（YMAX=227）verify 全过。
**AppImage 已产出**：用固定 SHA-256 的 appimagetool（`continuous` release，见上）生成
`Editroom-0.1.0-aarch64.AppImage` **34,775,424 字节**，sha256
`c7d9ce0cfa7d8003a73e656afcfc6f19810536fbdec1d45ad24898c14a1fa0ee`，ELF 魔数校验通过；在干净无网络
`ubuntu:24.04`（无 ffmpeg/ffprobe/OpenH264/FUSE）里 `--appimage-extract-and-run` 与 `APPIMAGE_EXTRACT_AND_RUN=1`
两条路径导出均 exit 0、**stdout 0 B**、输出 h264 320×180 2.0 s 65,197 B（与 AppDir 导出一致）；解包后的 `AppRun`
直接运行同样 exit 0 / stdout 0 B；直接 FUSE 运行因容器无 `/dev/fuse`、`libfuse.so.2` 失败（FUSE 仍属未验证）。
**第三方许可全文**：23 个随包库的 `third-party/INDEX.txt` 覆盖 23 行 = 15 个 Ubuntu 包（逐库 `dpkg -S` 真实路径 +
`dpkg-query -W`，`/usr/share/doc/<pkg>/copyright` 原样复制到 `third-party/<pkg>/copyright`，无缺口）+ 7 个来自钉死
LGPL 源码的 FFmpeg 运行时库（指向 `FFmpeg-LICENSE`/`FFmpeg-COPYING.LGPLv2.1`/`FFmpeg-SOURCE-OFFER.txt`）；
verify 断言 INDEX 精确覆盖 manifest 的 23 个 soname 且引用文件非空。干净容器 AppDir 11 步 rc 全 0（导出 65,197 B、
强制重编码 1920×1080 2,887,801 B，`Reencode { video_encoder: "libopenh264" }`）。仍待：法务审核（OpenH264 专利
条款等）、真实实体机/其它架构/发行版、Wayland、FUSE 直接运行、Windows 实机（macOS 公证与 v0.1.0 发布见 §3.1 与 `docs/RELEASE.md`）。

**历史状态（2026-12-22 `team/release-linux15` 复核修订后，证据 `docs/evidence/p2/release-linux15/`）**：独立 colima + Ubuntu 24.04
arm64 容器内打包 rc 0：`Editroom-0.1.0-linux-aarch64.tar.gz` **34,272,979 字节**，sha256
`f40bfa4e1aa5b8214bf1800fe0ef9350e7998a335e7b09b8cc68757b51ba3084`；AppDir 88M，`editroom-app` 在暂存副本经
`strip --strip-debug` 从 314,366,120 降到 **54,743,160 B**（target release 仍带 debuginfo）。`usr/lib` 23 个库含
`libopenh264.so.7`（Ubuntu 2.4.1+dfsg-1）。三个入口 `ldd` 无 `not found`、所有非基础库解析到 AppDir；直接
`ldd usr/bin/ffmpeg`/`ffprobe` 无 `LD_LIBRARY_PATH` 也自包含（CLI RUNPATH `$ORIGIN/../lib`，23 个库均 `$ORIGIN`）。
FFmpeg 统一用 `/opt/ffmpeg-cli`（`scripts/linux-colima.sh` 3a 记录可复现构建：同一钉死源码、`--disable-gpl
--disable-nonfree --disable-version3 --disable-static --enable-shared ... --enable-ffmpeg --enable-ffprobe
--enable-libopenh264`，并安装 `COPYING.LGPLv2.1`/`LICENSE.md` 到前缀）；包内 `-buildconf` 无 GPL/nonfree。
GPL 守卫对 CLI/链接前缀配置与 `libavcodec` 内嵌标记 fail-closed（Ubuntu GPL `/usr/bin/ffmpeg` 负向测试 package
exit 1），扩展拒绝 postproc/fdk-aac/xavs/vidstab 等 soname。包内含 8 个许可/来源文件（FFmpeg LGPLv2.1/LICENSE/
源码 offer、OpenH264 BSD-2-Clause copyright/来源 offer、Editroom MIT、AppIcon license、23 库第三方 notices）。
**干净无 FFmpeg `ubuntu:24.04` 无网络容器**（系统确认无 ffmpeg/ffprobe/OpenH264）11 步全 exit 0：直接 CLI
`ffmpeg`/`ffprobe -version` 与 `-c:v libopenh264` 编码成功；AppRun 无头导出 exit 0（h264 320×180、2.0 s、65,197 B、
stdout 0 B）；`--select 0 --split 1` 强制重编码走 **`Reencode { video_encoder: "libopenh264" }`**，输出 h264 1920×1080、
2.0 s、2,887,801 B；包内 buildconf 仅 LGPL/OpenH264。Xvfb 窗口 1480×940、抓图 `YMAX=227 YAVG=59.3034` 非空白；
`_NET_WM_ICON` 原始 65,538 个 CARDINAL 与源 256×256 PNG 逐像素一致；`.desktop`/根/hicolor 图标逐字节等于源 PNG。
**AppImage 未产出**（容器 PATH 无 `appimagetool`，apt 无候选，未下载未固定二进制；运行需 FUSE 未验证）。未验证：
真实不装 FFmpeg 的实体机、其它发行版/架构、x86_64 打包、老于 glibc 2.39 的系统、Wayland 与真实桌面双击；本轮未重跑
Linux 全量 workspace 测试（macOS 最终门禁 10/10 exit 0、1493 passed / 0 failed）；Linux release 的 7 条 `dead_code`
警告记入 issue 46。详见 `REPORT.md`。

**历史状态（2026-12-19 Wave 4，`team/platform-parity4`，§1.6）**：在 colima 容器里**实际跑通**（rc 0）：
`Editroom-0.1.0-linux-aarch64.tar.gz` 74,565,945 字节，AppDir 327M；`usr/lib` 是 LGPL FFmpeg 8.1.4（`ldd` 无
x264/x265）；`usr/bin/` 另带 LGPL 的 `ffmpeg`/`ffprobe` CLI（`FFMPEG_CLI_PREFIX=/opt/ffmpeg-cli`，
`--disable-gpl --disable-nonfree --enable-libopenh264`；不设时脚本从链接的 FFmpeg 前缀推，GPL 构建拒绝捆绑）；
校验：`ldd` 无 `not found`（二进制与 CLI）、`AppRun --new --import <clip> --append --export out.mp4` 无头导出
exit 0（h264 320x180，StreamCopy remux；包内 CLI 另测 `-c:v libopenh264` exit 0）、打包窗口在 Xvfb 下开窗并
抓到非空白根窗口图（`linux-package-window.jpg`，`YMAX=224`）。**AppImage 未产出**（容器无 `appimagetool`，
未下载未固定的二进制）；运行期需要 FUSE（未验证）。**限制**：打包的 CLI 动态依赖系统的 `libopenh264.so.7`
（`/lib/aarch64-linux-gnu/`，系统前缀未收进 AppDir）；release 二进制带 303 MB debuginfo。图标已在
`team/app-icon9` 换成真实 AppIcon（256 px，另加 hicolor 目录），但**该轮的 `package-linux.sh` 改动没有在容器里重跑**。
早期 172 真机尝试（退出码 101，缺系统开发库）记录保留在上方 / `docs/evidence/p2/platform/linux.log`。

### 3.3 Windows：`scripts/package-windows.ps1`（自包含打包草稿，未运行）

**状态：只做了脚本/文档静态审阅；从未在 Windows 或任何 PowerShell 运行时执行。**
原生 Windows x64 前置条件：Visual Studio Build Tools 2022（MSVC 链接器、资源编译器、Windows SDK）、Rust
`1.100.0` + `x86_64-pc-windows-msvc`、LLVM/libclang、`pwsh`，以及带 headers/import libraries/共享 DLL/CLI 的
LGPL-only FFmpeg 8.x MSVC 前缀（配置要求 `--disable-gpl --disable-nonfree --enable-libopenh264`；
`FFMPEG_DIR`/pkg-config 供 `ffmpeg-sys-next` 找到它）。完整清单见脚本头注、§2 与
[`docs/WINDOWS-VALIDATION.md`](WINDOWS-VALIDATION.md)。

调用示例：

```powershell
pwsh -File scripts/package-windows.ps1 -FfmpegDir C:\deps\ffmpeg-lgpl -Jobs 4
```

脚本先在 cargo 构建前 fail-closed 预检：`-FfmpegDir`/`FFMPEG_DIR` 必须给出；`bin\` 必须同时有
`avcodec`/`avformat`/`avutil`/`swscale`/`swresample`/`avfilter`/`avdevice` 七类 DLL 与
`ffmpeg.exe`/`ffprobe.exe`；两个 CLI 都必须能运行并报告不含 `--enable-gpl`/`--enable-nonfree` 的
configuration；ffmpeg configuration 还必须含 `--enable-libopenh264`（Windows 没有 VideoToolbox，
缺软件 H.264 回退直接拒绝）。已知 GPL/nonfree DLL 文件名（x264/x265、libvmaf、libpostproc、libfdk-aac 等）直接拒绝，
该正则不会误伤 BSD 许可的 `libopenh264`。`LICENSE`/`LICENSE.md`、`COPYING.LGPLv2.1`、
`COPYING.LGPLv3` 任一缺失也拒绝打包；仓库根 MIT `LICENSE`、图标 `AppIcon.ico` 和上游
`LICENSE-Editroom.txt` 同样在 cargo 前强制预检。通过后才运行
`cargo build --release -p editroom-app --target x86_64-pc-windows-msvc`，并在
`$CARGO_TARGET_DIR\dist\Editroom\` 组装 `Editroom.exe`、`Editroom.ico`、FFmpeg `bin\` 的**全部 DLL**
（覆盖 CLI 的 avfilter/avdevice/OpenH264 等依赖）、两个 CLI、仓库 `LICENSE`、
`AppIcon-LICENSE.txt`（Wonder Assembly LLC MIT）与 FFmpeg 许可文本、生成的
`FFmpeg-NOTICE.txt`（实际版本/configuration + 官方源码 URL，不虚构版权行）和
`MANIFEST-SHA256.csv`（每个 payload 文件的字节数与 SHA256）。最后生成
`Editroom-<version>-windows-x64.zip` 与 `.zip.sha256`； staged 文件缺失会非零退出，不再仅警告后继续出包。

图标必须区分两种文件：Explorer/任务栏/Alt-Tab 的 exe 图标来自
`crates/editroom-app/build.rs` 在**原生 Windows 构建**中通过 `embed-resource`（固定 `=3.0.12`）编译
`AppIcon.rc`/`AppIcon.ico` 后嵌入的资源；旁边的松散 `Editroom.ico` 只供快捷方式/“更改图标”和参考，
**不能替代嵌入资源**。build.rs 的 `cfg!(windows)` 指宿主平台，从 macOS/Linux 交叉编译不会嵌入图标。
实机必须分别核对资源管理器、任务栏与 Alt-Tab 图标。

干净机器验收要求：只把 zip 复制到没有安装 FFmpeg、Path 不含 FFmpeg 的 Windows x64 VM/新用户，
解压后双击 exe 开窗，检查直接和传递 DLL 的实际解析路径、`ffmpeg.exe -buildconf`，完成导入、30 秒预览、
MP4/WAV 导出，并保存日志、截图与结果模板。逐项步骤见
[`docs/WINDOWS-VALIDATION.md`](WINDOWS-VALIDATION.md)；本路报告见
[`docs/evidence/p2/release-windows15/REPORT.md`](evidence/p2/release-windows15/REPORT.md)。
**以上构建、脚本运行、图标嵌入、双击运行、依赖解析与导出全部未实机验证**；也不含 MSI/Inno Setup 安装器。

### 3.4 应用图标（AppIcon）

图标素材：原版 Editroom 的 `Assets.xcassets/AppIcon.appiconset/`（MIT，Copyright (c) 2026 Wonder Assembly LLC）
逐字节拷贝到 `crates/editroom-app/assets/app-icon/AppIcon.appiconset/`（含 `Contents.json` 的尺寸/2x 映射）；
来源、许可与派生文件（`icon_48x48.png`、`AppIcon.ico`）见该目录的 `README.md` 与 `LICENSE-Editroom.txt`。

各入口：

- macOS `.app`：`Contents/Resources/AppIcon.icns` + `CFBundleIconFile=AppIcon`（`scripts/package-macos.sh`，
  脚本内 `iconutil -c icns` 从 iconset 生成，可复现）。
- macOS 运行时 Dock（`cargo run -p editroom-app`，非 bundle）：启动时调用
  `editroom-platform::set_macos_dock_icon_png`（`-[NSApplication setApplicationIconImage:]`，内嵌 512 px PNG）。
  该调用需要 `unsafe`/Objective-C，放在新 crate `crates/editroom-platform`，`editroom-app` 保持
  `#![forbid(unsafe_code)]`；非 macOS 为 no-op。
- X11 窗口图标：`WindowOptions.icon`（GPUI 0.3.0 仅 X11 读取），内嵌 256 px PNG（`app_icon::window_icon`）；
  Wayland/macOS 忽略该字段。
- Linux 包：256 px PNG → AppDir `editroom-app.png` + `usr/share/icons/hicolor/256x256/apps/editroom-app.png`。
- Windows：`AppIcon.ico`（16/32/48/64/128/256，`scripts/gen-app-icon-ico.py` 生成，`--check` 可验证）放在
  `Editroom.exe` 旁；原生 Windows 构建由 `build.rs` 嵌入 exe。

验证证据：`docs/evidence/p2/app-icon9/REPORT.md`（macOS 打包实跑、icns 反解、plist/codesign/DMG、运行时 Dock
图标与未验证项）。

### 3.5 macOS 外部终止：`applicationShouldTerminate:` 运行时钩子（issue 26，2026-12-22）

- **问题**：GPUI 0.3.0 的 macOS app delegate（`GPUIApplicationDelegate`）没有实现 `applicationShouldTerminate:`，
  Dock Quit / 注销 / 关机 / `NSRunningApplication.terminate()` / `NSApp terminate:` 会被 AppKit 直接终止，绕过未保存面板。
- **做法**（D-020）：`editroom-platform` 的 `termination.rs` 在运行时用 `object_getClass` + `class_addMethod`
  给实际 delegate 类补 `applicationShouldTerminate:`（编码 `Q@:@`，64 位），不改 delegate 对象/其它方法；
  `editroom-app` 在启动闭包里注册 handler（`cx.to_async()`）。干净 → `NSTerminateNow`；脏 → 复用 `PendingAction::QuitApp`
  的未保存面板并返回 `NSTerminateLater`，Cancel → `replyToApplicationShouldTerminate:NO`，Save/Discard → 下一拍前台任务里
  `replyToApplicationShouldTerminate:YES`；`quit_app` 自己发起的 `NSApp terminate:` 用一次性标志直通（不再问第二次）。
  干净外部退出在返回 `NSTerminateNow` 前同样 `print_stats_and_shutdown`（`--stats` 打一次、与 `quit_app` 一致）。
  标签切换（`switch_tab`）/关闭当前标签（`remove_tab_at`）丢掉待答的退出面板时立即 `reconcile_external_termination`
  回 NO（不只依赖下一帧 `render`）。`request_external_termination` 在第一个脏 Workspace 返回 Defer 即停
  （目前只开一个 Workspace 窗口）。安装失败/上游已实现只记 stderr 警告并退让，不影响启动。非 macOS 无操作。
- **已验证（macOS 真窗口，2026-12-22 16:52–16:53 解锁会话，`docs/evidence/p2/appquit14/REPORT.md`）**：
  `NSRunningApplication.terminate()`（与 Dock Quit/注销/关机同一 `kAEQuitApplication` AppleEvent 路径）——
  干净工程（带 `--stats`）rc 0 直接退出无面板、`--stats` 只打 1 行；脏工程（`--open room --import clip --append`）进程保持、
  未保存面板出现（截图中心亮度 59.29→48.83、变化 203k px）；鼠标点 Cancel 留窗且截图与终止前逐字节相同；
  再次外部终止 + ⌘D Discard → rc 0、文件 sha 不变；外部终止 + Enter Save → 文件写出（assets 1→2、clips 2→4）后 rc 0；
  启动日志打印钩子安装成功。
  回归：⌘Q 脏面板 + Escape Cancel + ⌘D Discard rc 0（不二次询问）、⌘Q Save、红按钮脏面板、Quit 菜单脏面板全部 PASS。
  单测：`editroom-platform` 状态机（Allow/Defer/Cancel、reply 恰好一次、重入拒绝、一次性 self-quit、panic→Cancel）+
  `editroom-app` 9 条外部终止/安全网单测（干净直通、脏延迟+切到脏标签、替换既有提示、Cancel 清标志、安全网与 Save As 保持、
  用户切标签/关当前标签回 NO、退出流程内部切标签不误取消；app 单测 329→338）。
- **未验证/限制**：没有真的从 Dock 图标右键 Quit 或执行注销/关机（只验证了同一 AppleEvent 路径的 `terminate()`）；
  外部终止下的未命名工程 Save As 对话框、多标签逐个 Save 的真实窗口路径未测（有 `plan_exit` 跨标签与 Save As armed 单测）；
  **窗口最小化/被完全遮挡时的外部终止是明确限制**：脏工程的外部终止返回 `NSTerminateLater` 并只把面板画在窗口里，
  不可见窗口不会显示面板，AppKit 会一直等待 reply（进程保持、不丢数据，不悬挂状态机）直到窗口恢复后作答或进程被杀；
  没有尝试强行激活/还原窗口。`request_external_termination` 在第一个脏 Workspace 返回 Defer 即停（目前只开一个 Workspace 窗口，
  多窗口未支持/未验证）；Linux/Windows 的外部终止不经此钩子（未验证）；依赖 GPUI 0.3.0 的 delegate 形态，升级 GPUI 需复核（上游若实现该 selector 钩子自动让位）；
  应用没有自定义 Dock menu（`applicationDockMenu:` 未被 app 设置），只保证 delegate 类其它方法未改动。

## 4. 未验证项（汇总）

- Linux：AppImage 的 FUSE 直接运行未验证（干净 `ubuntu:24.04` 容器无 `/dev/fuse`/`libfuse.so.2`；已验证
  `--appimage-extract-and-run` 与 `APPIMAGE_EXTRACT_AND_RUN=1` 两条路径导出 exit 0、stdout 0 B，见
  `docs/evidence/p2/linux-polish16/`）；Wayland 下的输入事件与真实 Wayland 桌面
  （headless weston 无 `wl_seat` 承载不了 GPUI；headless cage 已截图）；真实不装 FFmpeg 的 Linux 实体机、其它发行版/架构
  未验证（只在干净 `ubuntu:24.04` 无 FFmpeg 容器中验证 AppRun；构建基线 glibc 2.39，x86_64 打包与更老 glibc
  未验证）；e2e-wave3 在**无声卡**容器里按原脚本第 37 步
  失败（诊断跑改两行断言后 206/206 通过）；Linux 全量 workspace 门禁未在本轮容器环境重跑（Rust 源未改；宿主 macOS
  门禁见 `docs/evidence/p2/linux-polish16/gates/`）；`linux-polish16` 的 AppImage 工具是 AppImageKit `continuous`
  release 的移动 tag asset（以 SHA-256 固定校验，非不可变固定 tag；最后一个固定 tag release 12 的 runtime 链接未版本化
  `libz.so`，在干净 Ubuntu 上无法启动，实测记录在 `release12-runtime-libz-failure.log`）。
- Windows：真实机器上的构建/链接/测试/运行/打包全流程；`evidence` 特性（`test-support`）在 Windows 上的解析；
  `package-windows.ps1` 从未运行（本机也没有 `pwsh`，仅文本静态审阅）；自包含包的干净机器 DLL 解析、
  双击开窗、图标、导入/预览/MP4/WAV 导出与 GPL 负向夹具全部按 `docs/WINDOWS-VALIDATION.md` 待执行；
  `GetProcessTimes` FFI、`taskkill /T /F`、`%USERPROFILE%`/`%LOCALAPPDATA%` 路径只有 windows-gnu
  `cargo check` 与宿主机单测。
- macOS：自包含包已在同机 `env -i` 下完成 headless 导出、两种 H.264 编码与真窗口解码；
  **已公证并 staple**（2026-12-22 `notarize16`：app 与签名 DMG 均 `source=Notarized Developer ID`），
  但未在第二台干净的实体 Mac 上做带 quarantine 的断网双击实测，未在从未安装 Homebrew 的实体 Mac 或 x86_64 上验证；
  FFmpeg/OpenH264/图标的许可与源码提供文本已随包，macOS 13+（minos=13.0）为声明最低版本但只在 macOS 27.2.1 arm64 上验证；
  外部终止钩子的问题见 §3.5（Dock 图标 Quit / 注销 / 关机的字面路径未执行，只验证了同一 AppleEvent 的
  `NSRunningApplication.terminate()`；外部终止下未命名工程 Save As 与多标签逐个 Save 未真窗口覆盖）。
- 应用图标：Linux 打包与 X11 窗口图标已在容器重跑/核对（256 px 原始 `_NET_WM_ICON` 像素与源图一致）；Wayland 的窗口
  图标被 GPUI 忽略（按设计，无操作）；真实 Wayland 桌面与 Windows 的 `.ico`/exe 嵌入仍未实机验证。
- 三平台发布合规：Linux 包已在 `usr/share/licenses/editroom/` 附带 Editroom/AppIcon/FFmpeg/OpenH264 许可、源码
  获取信息、23 个随包库的第三方 notices，以及 `third-party/<pkg>/copyright` 全文（15 个 Ubuntu 包）+ `third-party/INDEX.txt`
  （23 行：16 个 dpkg 系统库映射到 15 包、7 个 FFmpeg 源码构建库指向 FFmpeg 文本；原件/哈希见
  `docs/evidence/p2/linux-polish16/`）；macOS 包已自带 LGPL FFmpeg 许可与源码提供说明
  并已完成公证/装订（`notarize16`）；Windows 发布包仍未实机验证；OpenH264 专利条款、Linux 全量 Rust 依赖声明与最终法律
  审核仍需发布前确认（Ubuntu copyright 文件是各包上游许可声明的打包来源，不替代法务结论）。
- 跨路遗留（非本路文件）：`content.rs` 脚本 `cmd` 键在非 macOS 不匹配、`editor.rs`/`scrub.rs` 无声卡关开关不重置、
  `render` 的两个私有 `ffprobe_path` 不认 `.exe`、`editroom-settings::path` 的 home 解析私有。
